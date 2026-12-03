//! 运行时编排。
//!
//! 结构：
//! - 常驻后台线程，内部创建并持有一个 tokio 多线程运行时；
//! - 服务通过 [`server::bind`] + [`server::serve`] 在该运行时里跑；
//! - GUI 通过 [`RuntimeCommand`] 下发「重启 / 停止」，「重启」会重新读取配置文件
//!   并再次应用命令行覆盖（参数依然优先），然后重新绑定端口；
//! - [`RuntimeState`] 是只读共享快照，界面可随时无锁等待地读取。

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};

use crate::config::{self, CliOverrides, LoadedConfig, Origin};
use crate::server::{self, ServerHandle};

/// 服务对外呈现的状态。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ServerStatus {
    #[default]
    Starting,
    Running,
    Stopped,
    Failed(String),
}

/// GUI → 后台线程的指令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeCommand {
    /// 重新读取配置文件并重启（命令行覆盖依然优先）
    Restart,
    /// 用界面上编辑好的配置重启（不落盘，仅本次运行生效）
    RestartWith(Box<crate::config::Config>),
    Stop,
}

/// 后台线程发布、界面只读的状态。
#[derive(Debug, Default)]
pub struct RuntimeState {
    pub status: ServerStatus,
    pub handle: Option<ServerHandle>,
    pub address: String,
    pub config_path: String,
    pub config_found: bool,
    pub db_path: String,
    pub cli_enabled: bool,
    pub cli_items: Vec<String>,
    pub keys: Vec<(String, Origin)>,
    /// 当前真正生效的配置
    pub active: crate::config::Config,
}

/// 重启所需的信息：配置文件路径 + 命令行覆盖，二者可重放。
#[derive(Debug, Clone)]
pub struct ConfigPlan {
    pub path: PathBuf,
    pub overrides: CliOverrides,
}

impl ConfigPlan {
    pub fn load(&self) -> Result<LoadedConfig> {
        config::load_with_overrides(self.path.clone(), &self.overrides)
    }
}

/// 后台服务运行器；drop 时通知停止并等待线程收尾。
pub struct ServerRuntime {
    state: Arc<Mutex<RuntimeState>>,
    commands: Sender<RuntimeCommand>,
    thread: Option<JoinHandle<()>>,
}

impl ServerRuntime {
    /// 启动后台服务线程。`loaded` 已在主线程按「配置文件 + 命令行」合并完成。
    pub fn start(
        plan: ConfigPlan,
        loaded: LoadedConfig,
        shared: Arc<Mutex<RuntimeState>>,
    ) -> Result<Self> {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<RuntimeCommand>();
        let state_for_thread = shared.clone();

        let thread = std::thread::Builder::new()
            .name("password-manage-server".into())
            .spawn(move || {
                if let Err(e) = run_loop(plan, loaded, state_for_thread, cmd_rx) {
                    eprintln!("[-] 服务线程异常退出: {:#}", e);
                }
            })
            .context("启动服务线程失败")?;

        Ok(Self {
            state: shared,
            commands: cmd_tx,
            thread: Some(thread),
        })
    }

    pub fn command_sender(&self) -> Sender<RuntimeCommand> {
        self.commands.clone()
    }

    /// 取一份当前状态快照（非阻塞）。
    pub fn snapshot(&self) -> RuntimeState {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        RuntimeState {
            status: guard.status.clone(),
            handle: guard.handle.clone(),
            address: guard.address.clone(),
            config_path: guard.config_path.clone(),
            config_found: guard.config_found,
            db_path: guard.db_path.clone(),
            cli_enabled: guard.cli_enabled,
            cli_items: guard.cli_items.clone(),
            keys: guard.keys.clone(),
            active: guard.active.clone(),
        }
    }

    /// 主动停止并等待线程结束。
    pub fn shutdown(&mut self) {
        let _ = self.commands.send(RuntimeCommand::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ServerRuntime {
    fn drop(&mut self) {
        // 托盘退出时先停监听，避免端口残留占用
        self.shutdown();
    }
}

fn publish<F: FnOnce(&mut RuntimeState)>(state: &Arc<Mutex<RuntimeState>>, f: F) {
    if let Ok(mut guard) = state.lock() {
        f(&mut guard);
    }
}

fn run_loop(
    plan: ConfigPlan,
    loaded: LoadedConfig,
    state: Arc<Mutex<RuntimeState>>,
    commands: Receiver<RuntimeCommand>,
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .context("创建 tokio 运行时失败")?;

    // 把「配置来源」类信息一次性发布到状态里：先列关键项，再补上文件里出现过的其它键
    let keys: Vec<(String, Origin)> = {
        let principal = loaded.keys.principal_origins();
        let principal_names: std::collections::HashSet<String> =
            principal.iter().map(|(k, _)| k.clone()).collect();
        let mut rest: Vec<(String, Origin)> = loaded
            .keys
            .iter()
            .filter(|(k, _)| !principal_names.contains(*k))
            .map(|(k, o)| (k.to_string(), o))
            .collect();
        rest.sort_by(|a, b| a.0.cmp(&b.0));
        let mut v = principal;
        v.extend(rest);
        v
    };
    let base_keys = keys;
    publish(&state, |s| {
        s.config_path = loaded.path.display().to_string();
        s.config_found = loaded.file_found;
        s.cli_enabled = plan.overrides.any();
        s.cli_items = describe_overrides(&plan.overrides);
        s.keys = base_keys.clone();
        s.active = loaded.config.clone();
    });

    let mut current = loaded;

    'outer: loop {
        publish(&state, |s| s.status = ServerStatus::Starting);

        // 每一轮都基于最新配置装配并绑定端口，端口冲突能立刻反映到界面
        let prepared = match server::prepare(current.clone()) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("[-] 配置装配失败: {:#}", e);
                publish(&state, |s| {
                    s.status = ServerStatus::Failed(format!("配置装配失败: {}", e));
                    s.handle = None;
                });
                match wait_after_failure(&commands) {
                    Next::Restart => {
                        current = reload_or_keep(&plan, current);
                        continue 'outer;
                    }
                    Next::RestartWith(cfg) => {
                        current = with_override(cfg, current);
                        continue 'outer;
                    }
                    Next::Stop => break 'outer,
                }
            }
        };

        publish(&state, |s| {
            s.db_path = prepared.db_path.clone();
            s.address = prepared.address.clone();
            s.active = prepared.config.clone();
        });

        let handle = match runtime.block_on(server::bind(prepared)) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[-] 服务启动失败: {:#}", e);
                publish(&state, |s| {
                    s.status = ServerStatus::Failed(format!("启动失败: {}", e));
                    s.handle = None;
                });
                match wait_after_failure(&commands) {
                    Next::Restart => {
                        current = reload_or_keep(&plan, current);
                        continue 'outer;
                    }
                    Next::RestartWith(cfg) => {
                        current = with_override(cfg, current);
                        continue 'outer;
                    }
                    Next::Stop => break 'outer,
                }
            }
        };

        publish(&state, |s| {
            s.address = handle.address.clone();
            s.handle = Some(handle.clone());
            s.status = ServerStatus::Running;
        });
        println!("[+]HTTPS 服务器启动：{}", handle.address);

        let serving = handle.clone();
        let serve_task = runtime.spawn(async move {
            if let Err(e) = server::serve(serving).await {
                eprintln!("[-] 监听循环退出: {:#}", e);
            }
        });

        let next = wait_while_running(&commands, &handle);

        // 停掉当前实例并等待监听循环退出
        handle.stop();
        runtime.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(2), serve_task).await;
        });
        publish(&state, |s| s.handle = None);

        match next {
            Next::Stop => {
                publish(&state, |s| s.status = ServerStatus::Stopped);
                break 'outer;
            }
            Next::Restart => {
                println!("[+]正在重启服务…");
                current = reload_or_keep(&plan, current);
            }
            Next::RestartWith(cfg) => {
                println!("[+]正在按界面配置重启服务…");
                current = with_override(cfg, current);
            }
        }
    }

    Ok(())
}

/// 用界面提交的配置替换当前配置（保留路径等元信息）。
fn with_override(cfg: Box<crate::config::Config>, current: LoadedConfig) -> LoadedConfig {
    LoadedConfig {
        config: *cfg,
        // 界面提交的配置已经把命令行覆盖包含进去了，来源信息沿用上一次
        keys: current.keys,
        path: current.path,
        file_found: current.file_found,
    }
}

/// 重启意图。
enum Next {
    Stop,
    Restart,
    RestartWith(Box<crate::config::Config>),
}

fn reload_or_keep(plan: &ConfigPlan, current: LoadedConfig) -> LoadedConfig {
    match plan.load() {
        Ok(reloaded) => {
            println!("[+]已重新读取配置：{}", reloaded.path.display());
            reloaded
        }
        Err(e) => {
            eprintln!("[-] 重启时读取配置失败，沿用上次配置: {:#}", e);
            current
        }
    }
}

/// 服务运行中等待指令。
fn wait_while_running(commands: &Receiver<RuntimeCommand>, handle: &ServerHandle) -> Next {
    loop {
        if handle.is_stopped() {
            return Next::Stop;
        }
        match commands.recv_timeout(Duration::from_millis(200)) {
            Ok(RuntimeCommand::Restart) => return Next::Restart,
            Ok(RuntimeCommand::RestartWith(cfg)) => return Next::RestartWith(cfg),
            Ok(RuntimeCommand::Stop) => return Next::Stop,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Next::Stop,
        }
    }
}

/// 启动失败后等待指令；失败状态也要允许托盘重启或退出。
fn wait_after_failure(commands: &Receiver<RuntimeCommand>) -> Next {
    match commands.recv() {
        Ok(RuntimeCommand::Restart) => Next::Restart,
        Ok(RuntimeCommand::RestartWith(cfg)) => Next::RestartWith(cfg),
        Ok(RuntimeCommand::Stop) | Err(_) => Next::Stop,
    }
}

/// 把命令行覆盖项转成界面展示用的短描述。
pub fn describe_overrides(overrides: &CliOverrides) -> Vec<String> {
    let mut items = Vec::new();
    if let Some(host) = &overrides.host {
        items.push(format!("-host {}", host));
    }
    if let Some(port) = overrides.port {
        items.push(format!("-port {}", port));
    }
    if let Some(db) = &overrides.db_path {
        items.push(format!("-db {}", db));
    }
    if let Some(cert) = &overrides.cert_file {
        items.push(format!("-cert {}", cert));
    }
    if let Some(key) = &overrides.key_file {
        items.push(format!("-key {}", key));
    }
    if let Some(origins) = &overrides.allowed_origins {
        items.push(format!("-origins {}", origins.join(",")));
    }
    if let Some(age) = overrides.session_max_age {
        items.push(format!("-sessionMaxAge {}", age));
    }
    if let Some(domain) = &overrides.session_domain {
        items.push(format!("-sessionDomain {}", domain));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_overrides_lists_only_given_args() {
        let overrides = CliOverrides {
            port: Some(8443),
            host: Some("127.0.0.1".into()),
            ..Default::default()
        };
        let text = describe_overrides(&overrides);
        assert!(text.iter().any(|s| s.contains("-port 8443")));
        assert!(text.iter().any(|s| s.contains("-host 127.0.0.1")));
        // 未传入的参数不应出现在描述里
        assert!(!text.iter().any(|s| s.contains("-cert")));
    }

    #[test]
    fn command_channel_delivers_restart_and_stop() {
        // 覆盖「重启 / 停止」指令的投递语义：FIFO、按序取用
        let (tx, rx) = std::sync::mpsc::channel::<RuntimeCommand>();
        tx.send(RuntimeCommand::Restart).unwrap();
        tx.send(RuntimeCommand::Stop).unwrap();
        assert_eq!(rx.recv().unwrap(), RuntimeCommand::Restart);
        assert_eq!(rx.recv().unwrap(), RuntimeCommand::Stop);
    }

    #[test]
    fn config_plan_reload_keeps_cli_priority() {
        // 重启时会用同一个 ConfigPlan 重新加载：命令行覆盖必须继续生效
        let dir = std::env::temp_dir().join(format!("pwdm-plan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sysConf.toml");
        std::fs::write(&path, "[server]\nhost = \"file-host\"\nport = 1111\n").unwrap();

        let plan = ConfigPlan {
            path,
            overrides: CliOverrides {
                port: Some(2222),
                ..Default::default()
            },
        };
        let first = plan.load().unwrap();
        assert_eq!(first.config.server.port, 2222);
        assert_eq!(first.config.server.host, "file-host");

        let again = plan.load().unwrap();
        assert_eq!(again.config.server.port, 2222, "重启后参数覆盖仍需生效");
        assert_eq!(again.config.server.host, "file-host");
        std::fs::remove_dir_all(&dir).ok();
    }
}
