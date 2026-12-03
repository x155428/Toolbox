// 带托盘 GUI 运行时不要创建控制台窗口；`-headless`/`-console` 仍保留标准输出便于排障。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod args;
mod config;
mod config_store;
mod crypto;
mod db;
mod gui;
mod handlers;
mod middleware;
mod models;
mod proxy;
mod rate;
mod response;
mod runtime;
mod server;
mod session;
mod settings_form;
mod singleton;
mod state;
mod utils;
mod xlsx;

use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};

use crate::args::CliArgs;
use crate::gui::UiSnapshot;
use crate::runtime::{ConfigPlan, RuntimeState, ServerRuntime};
use crate::singleton::InstanceGuard;

fn main() -> Result<()> {
    // rustls 需要在任何 TLS 使用之前安装加密后端
    rustls::crypto::ring::default_provider()
        .install_default()
        .ok();

    let cli = args::parse(std::env::args().skip(1))?;
    if cli.help {
        println!("{}", args::HELP);
        return Ok(());
    }

    // 0) 单例：已有实例时，桌面模式唤回它的窗口，无界面模式直接退出
    let guard = match InstanceGuard::acquire(!cli.headless)? {
        Some(guard) => guard,
        None => {
            let notified = InstanceGuard::notify_existing();
            if cli.headless {
                eprintln!("[-] 已有实例在运行，本次退出（无界面模式不重复占用端口）");
            } else if notified {
                println!("[+]程序已在运行，已唤回现有窗口");
            } else {
                eprintln!("[-] 程序已在运行（未能唤回窗口，请从系统托盘打开）");
            }
            return Ok(());
        }
    };
    if !cli.headless {
        guard.on_activate(|| crate::singleton::request_activate());
    }
    // GUI 启动回调是 FnOnce，返回后闭包捕获的值会被立即丢弃；
    // 把单例锁转移到进程生命周期，避免程序刚启动就失去互斥。
    guard.keep_for_process_lifetime();

    // 1) 配置文件 + 命令行合并：传参优先，其余全量取自配置文件
    let config_path = config::resolve_config_path(cli.config.as_deref());
    let plan = ConfigPlan {
        path: config_path.clone(),
        overrides: cli.overrides.clone(),
    };
    let loaded = plan
        .load()
        .with_context(|| format!("加载配置失败: {}", config_path.display()))?;
    let address = format!(
        "{}:{}",
        loaded.config.server.host, loaded.config.server.port
    );

    println!(
        "[+]配置文件：{}{}",
        config_path.display(),
        if loaded.file_found {
            ""
        } else {
            "（不存在，使用内置默认值）"
        }
    );
    if cli.overrides.any() {
        println!(
            "[+]命令行覆盖（仅本次运行有效）：{}",
            runtime::describe_overrides(&cli.overrides).join(" ")
        );
    }

    // 2) 心跳（与 Go 版行为保持一致）
    if cli.is_heartbeat {
        println!("[+]开启心跳检测！");
        utils::spawn_heartbeat(
            cli.heartbeat_address.clone(),
            cli.uuid.clone(),
            cli.name.clone(),
        );
    }

    if cli.headless {
        return run_headless(plan, loaded, address);
    }

    run_gui(cli, plan, loaded, address)
}

/// 无界面模式：阻塞运行 tokio 运行时，Ctrl+C 退出。
fn run_headless(
    _plan: ConfigPlan,
    loaded: crate::config::LoadedConfig,
    _address: String,
) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new().context("创建 tokio 运行时失败")?;
    runtime.block_on(async move {
        let prepared = server::prepare(loaded)?;
        let handle = server::bind(prepared).await?;
        println!("[+]HTTPS 服务器启动：{}", handle.address);
        println!("[+]无界面模式运行中；按 Ctrl+C 退出");

        let serving = handle.clone();
        let mut serve_task = tokio::spawn(async move {
            if let Err(e) = server::serve(serving).await {
                eprintln!("[-] 监听循环退出: {:#}", e);
            }
        });

        // 没有控制台（如被服务管理器或重定向启动）时 ctrl_c 会立刻报错，
        // 这时不应该退出进程，而是继续跟随监听循环。
        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);
        tokio::select! {
            result = &mut ctrl_c => match result {
                Ok(()) => {
                    println!("[-] 收到退出信号，正在关闭监听…");
                    handle.stop();
                }
                Err(e) => {
                    eprintln!("[!] 无法监听退出信号（{}），继续后台运行", e);
                    let _ = (&mut serve_task).await;
                }
            },
            _ = &mut serve_task => {}
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        Ok::<(), anyhow::Error>(())
    })?;
    Ok(())
}

/// 带托盘与主面板的模式：GUI 占主线程，服务在后台线程。
fn run_gui(
    cli: CliArgs,
    plan: ConfigPlan,
    loaded: crate::config::LoadedConfig,
    address: String,
) -> Result<()> {
    let shared = Arc::new(Mutex::new(RuntimeState {
        address,
        config_path: loaded.path.display().to_string(),
        config_found: loaded.file_found,
        cli_enabled: cli.overrides.any(),
        cli_items: runtime::describe_overrides(&cli.overrides),
        active: loaded.config.clone(),
        ..Default::default()
    }));

    let mut runtime = ServerRuntime::start(plan, loaded, shared.clone())?;
    let commands = runtime.command_sender();

    // 界面每秒调用一次，从共享状态取最新快照
    let refresh_closure: Arc<dyn Fn() -> UiSnapshot + Send + Sync> = {
        let shared = shared.clone();
        Arc::new(move || {
            let guard = shared.lock().unwrap_or_else(|e| e.into_inner());
            UiSnapshot::from_state(&guard)
        })
    };

    // 启动瞬间用运行器自身快照兜底，避免读到半初始化状态
    let snapshot = UiSnapshot::from_state(&runtime.snapshot());
    gui::run(
        gui::GuiContext {
            snapshot,
            commands,
            refresh: refresh_closure,
        },
        cli,
    )?;

    // GUI 退出后停掉服务，释放端口
    runtime.shutdown();
    Ok(())
}
