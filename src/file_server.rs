//! FTP / TFTP 文件服务器。
//!
//! 两种协议都在独立线程的 Tokio 运行时中运行，不阻塞 UI：
//! - FTP：TCP 控制连接 + 数据连接，账号密码登录；支持 PASV / EPSV 被动模式与 PORT 主动模式，
//!   登录后可浏览、下载、上传、删除、改名；
//! - TFTP：UDP 简单文件传输，无认证，支持读（RRQ）与写（WRQ），固定 512 字节数据块。
//!
//! 端口绑定、根目录校验等错误在启动时直接返回给界面；访问明细写入日志目录下的
//! `ftp_access.log` / `tftp_access.log`。FTP 密码使用 Windows DPAPI 加密后保存。

use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncSeekExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::oneshot;

use crate::database::settings_repo;
use crate::database::sqlite_sys::Connection;
use crate::http_server::sanitize;
use crate::logging;
use crate::reminder::dpapi;

/// 配置在 user_settings 表中的键。
const CONFIG_KEY: &str = "file_server_config";
/// TFTP 数据块大小（经典协议默认值）。
const TFTP_BLOCK: usize = 512;
/// TFTP 单次等待超时与重试次数。
const TFTP_TIMEOUT: Duration = Duration::from_secs(3);
const TFTP_RETRIES: usize = 4;

fn default_ip() -> String {
    "127.0.0.1".to_string()
}

fn default_ftp_port() -> u16 {
    2121
}

fn default_tftp_port() -> u16 {
    69
}

fn default_ftp_user() -> String {
    "toolbox".to_string()
}

/// 落库结构：FTP 密码只保存 DPAPI 密文。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredConfig {
    #[serde(default)]
    root: String,
    #[serde(default = "default_ip")]
    ip: String,
    #[serde(default = "default_ftp_port")]
    ftp_port: u16,
    #[serde(default = "default_tftp_port")]
    tftp_port: u16,
    #[serde(default)]
    log_dir: String,
    #[serde(default = "default_ftp_user")]
    ftp_user: String,
    /// DPAPI 加密后的密码（base64）。
    #[serde(default)]
    ftp_password: String,
}

impl Default for StoredConfig {
    fn default() -> Self {
        Self {
            root: String::new(),
            ip: default_ip(),
            ftp_port: default_ftp_port(),
            tftp_port: default_tftp_port(),
            log_dir: String::new(),
            ftp_user: default_ftp_user(),
            ftp_password: String::new(),
        }
    }
}

/// 内存中的配置（FTP 密码为明文，仅在进程内使用）。
#[derive(Clone, Debug)]
pub(crate) struct FileServerConfig {
    pub(crate) root: String,
    pub(crate) ip: String,
    pub(crate) ftp_port: u16,
    pub(crate) tftp_port: u16,
    pub(crate) log_dir: String,
    pub(crate) ftp_user: String,
    pub(crate) ftp_password: String,
}

impl Default for FileServerConfig {
    fn default() -> Self {
        Self {
            root: String::new(),
            ip: default_ip(),
            ftp_port: default_ftp_port(),
            tftp_port: default_tftp_port(),
            log_dir: String::new(),
            ftp_user: default_ftp_user(),
            ftp_password: String::new(),
        }
    }
}

// @Description: 读取文件服务器配置；密码失败时按空密码处理
pub(crate) fn load_config(conn: &Connection) -> FileServerConfig {
    let stored: StoredConfig = settings_repo::get_setting(conn, CONFIG_KEY)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let ftp_password = if stored.ftp_password.is_empty() {
        String::new()
    } else {
        dpapi::unprotect(&stored.ftp_password).unwrap_or_default()
    };
    FileServerConfig {
        root: stored.root,
        ip: stored.ip,
        ftp_port: stored.ftp_port,
        tftp_port: stored.tftp_port,
        log_dir: stored.log_dir,
        ftp_user: stored.ftp_user,
        ftp_password,
    }
}

// @Description: 保存配置；FTP 密码经 DPAPI 加密后落库
pub(crate) fn save_config(conn: &Connection, config: &FileServerConfig) -> Result<(), String> {
    let encrypted = if config.ftp_password.is_empty() {
        String::new()
    } else {
        dpapi::protect(&config.ftp_password)?
    };
    let stored = StoredConfig {
        root: config.root.clone(),
        ip: config.ip.clone(),
        ftp_port: config.ftp_port,
        tftp_port: config.tftp_port,
        log_dir: config.log_dir.clone(),
        ftp_user: config.ftp_user.clone(),
        ftp_password: encrypted,
    };
    let json = serde_json::to_string(&stored).map_err(|e| format!("文件服务器配置序列化失败: {e}"))?;
    settings_repo::set_setting(conn, CONFIG_KEY, &json)
}

/// 正在运行的服务器句柄。
pub(crate) struct RunningFileServer {
    /// 访问地址（ftp://ip:port 或 tftp://ip:port）。
    pub(crate) url: String,
    /// 访问日志文件路径。
    pub(crate) log_path: PathBuf,
    stop_tx: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RunningFileServer {
    // @Description: 停止服务器并等待后台线程退出（幂等）
    pub(crate) fn stop(&mut self) {
        if let Some(stop_tx) = self.stop_tx.take() {
            let _ = stop_tx.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RunningFileServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动前校验得到的公共参数。
struct Common {
    root: PathBuf,
    ip: IpAddr,
    log_path: PathBuf,
}

fn prepare_common(config: &FileServerConfig, log_name: &str) -> Result<Common, String> {
    let root_text = config.root.trim();
    if root_text.is_empty() {
        return Err("请先选择共享根目录".into());
    }
    let root = fs::canonicalize(root_text).map_err(|e| format!("共享根目录不可用：{e}"))?;
    if !root.is_dir() {
        return Err("共享根目录不是文件夹".into());
    }
    let ip: IpAddr = config
        .ip
        .trim()
        .parse()
        .map_err(|_| "监听 IP 不合法（如 127.0.0.1 / 0.0.0.0）".to_string())?;
    let dir_text = config.log_dir.trim();
    let dir = if dir_text.is_empty() {
        logging::log_dir().join("file")
    } else {
        PathBuf::from(dir_text)
    };
    fs::create_dir_all(&dir).map_err(|e| format!("日志目录不可用：{e}"))?;
    Ok(Common {
        root,
        ip,
        log_path: dir.join(log_name),
    })
}

fn display_url(scheme: &str, ip: &str, port: u16) -> String {
    let host = if ip.contains(':') {
        format!("[{ip}]")
    } else {
        ip.to_string()
    };
    format!("{scheme}://{host}:{port}")
}

// @Description: 启动 FTP 服务器（账号密码登录，登录后可读写）
pub(crate) fn start_ftp(config: FileServerConfig) -> Result<RunningFileServer, String> {
    if config.ftp_user.trim().is_empty() {
        return Err("请填写 FTP 用户名".into());
    }
    if config.ftp_password.is_empty() {
        return Err("请填写 FTP 密码".into());
    }
    if config.ftp_port == 0 {
        return Err("FTP 端口范围应为 1 ~ 65535".into());
    }
    let common = prepare_common(&config, "ftp_access.log")?;
    let addr = SocketAddr::new(common.ip, config.ftp_port);
    let listener = std::net::TcpListener::bind(addr)
        .map_err(|e| format!("监听 {addr} 失败：{e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞监听失败：{e}"))?;

    let url = display_url("ftp", config.ip.trim(), config.ftp_port);
    let settings = Arc::new(FtpSettings {
        root: common.root,
        user: config.ftp_user.clone(),
        pass: config.ftp_password.clone(),
        log: Arc::new(ServerLog {
            path: common.log_path.clone(),
        }),
    });
    // 每次启动覆盖旧的访问日志，避免日志无限增长
    let _ = fs::write(&common.log_path, b"");

    let (stop_tx, stop_rx) = oneshot::channel();
    let thread_url = url.clone();
    let thread = std::thread::Builder::new()
        .name("ftp-server".to_string())
        .spawn(move || run_ftp(listener, settings, thread_url, stop_rx))
        .map_err(|e| format!("创建 FTP 服务器线程失败：{e}"))?;

    Ok(RunningFileServer {
        url,
        log_path: common.log_path,
        stop_tx: Some(stop_tx),
        thread: Some(thread),
    })
}

// @Description: 启动 TFTP 服务器（无认证，可读可写）
pub(crate) fn start_tftp(config: FileServerConfig) -> Result<RunningFileServer, String> {
    if config.tftp_port == 0 {
        return Err("TFTP 端口范围应为 1 ~ 65535".into());
    }
    let common = prepare_common(&config, "tftp_access.log")?;
    let addr = SocketAddr::new(common.ip, config.tftp_port);
    let socket =
        std::net::UdpSocket::bind(addr).map_err(|e| format!("监听 {addr} 失败：{e}"))?;
    socket
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞监听失败：{e}"))?;

    let url = display_url("tftp", config.ip.trim(), config.tftp_port);
    let settings = Arc::new(TftpSettings {
        root: common.root,
        bind_ip: common.ip,
        log: Arc::new(ServerLog {
            path: common.log_path.clone(),
        }),
    });
    // 每次启动覆盖旧的访问日志，避免日志无限增长
    let _ = fs::write(&common.log_path, b"");

    let (stop_tx, stop_rx) = oneshot::channel();
    let thread_url = url.clone();
    let thread = std::thread::Builder::new()
        .name("tftp-server".to_string())
        .spawn(move || run_tftp(socket, settings, thread_url, stop_rx))
        .map_err(|e| format!("创建 TFTP 服务器线程失败：{e}"))?;

    Ok(RunningFileServer {
        url,
        log_path: common.log_path,
        stop_tx: Some(stop_tx),
        thread: Some(thread),
    })
}

// =============================== 日志 ===============================

/// 按行追加的访问日志。
struct ServerLog {
    path: PathBuf,
}

impl ServerLog {
    fn write(&self, line: &str) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            use std::io::Write;
            let _ = writeln!(file, "{line}");
        }
    }

    fn event(&self, peer: SocketAddr, action: &str, detail: &str) {
        self.write(&format!(
            "{} {} {action} {detail}",
            logging::timestamp(),
            peer.ip()
        ));
    }
}

// =============================== FTP ===============================

struct FtpSettings {
    root: PathBuf,
    user: String,
    pass: String,
    log: Arc<ServerLog>,
}

fn run_ftp(
    listener: std::net::TcpListener,
    settings: Arc<FtpSettings>,
    url: String,
    stop_rx: oneshot::Receiver<()>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            logging::error("ftp", format!("创建 Tokio 运行时失败: {e}"));
            return;
        }
    };
    runtime.block_on(async move {
        let listener = match TcpListener::from_std(listener) {
            Ok(listener) => listener,
            Err(e) => {
                logging::error("ftp", format!("接管监听套接字失败: {e}"));
                return;
            }
        };
        logging::info("ftp", format!("FTP 服务器已启动: {url}"));
        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, peer)) => {
                        let settings = Arc::clone(&settings);
                        tokio::spawn(async move { ftp_session(stream, peer, settings).await });
                    }
                    Err(e) => logging::warn("ftp", format!("接受连接失败: {e}")),
                }
            }
        });
        let _ = stop_rx.await;
        accept_task.abort();
        logging::info("ftp", format!("FTP 服务器已停止: {url}"));
    });
}

/// 数据连接方式：被动（服务器监听）或主动（服务器连接客户端）。
enum DataEndpoint {
    Passive(TcpListener),
    Active(SocketAddr),
}

/// 单条 FTP 控制连接的会话状态。
struct FtpSession {
    root: PathBuf,
    user: String,
    pass: String,
    /// 当前虚拟工作目录（相对根目录的各段）。
    cwd: Vec<String>,
    logged_in: bool,
    pending_user: Option<String>,
    rename_from: Option<Vec<String>>,
    /// PASV / EPSV / PORT 建立的数据连接端点。
    data: Option<DataEndpoint>,
    /// REST 指定的续传起点（仅对下一次 RETR 生效）。
    rest_offset: u64,
    local_ip: IpAddr,
    log: Arc<ServerLog>,
    peer: SocketAddr,
}

impl FtpSession {
    // @Description: 把客户端参数解析为虚拟路径（支持相对 / 绝对路径与 ..，但不会越出根目录）
    fn resolve(&self, arg: &str) -> Vec<String> {
        let text = arg.trim();
        let mut parts = if text.starts_with('/') {
            Vec::new()
        } else {
            self.cwd.clone()
        };
        for segment in text.split('/') {
            if segment.is_empty() || segment == "." {
                continue;
            }
            if segment == ".." {
                parts.pop();
                continue;
            }
            // 反斜杠与盘符一律视为非法名字
            if segment.contains('\\') || segment.contains(':') || segment.contains('\0') {
                continue;
            }
            parts.push(segment.to_string());
        }
        parts
    }

    fn path_of(&self, parts: &[String]) -> PathBuf {
        let mut path = self.root.clone();
        for segment in parts {
            path.push(segment);
        }
        path
    }

    fn virtual_path(parts: &[String]) -> String {
        if parts.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", parts.join("/"))
        }
    }

    // @Description: 建立数据连接（被动模式等待客户端接入 / 主动模式连接客户端）；超时返回 None
    async fn open_data(&mut self) -> Option<TcpStream> {
        let endpoint = self.data.take()?;
        match endpoint {
            DataEndpoint::Passive(listener) => {
                match tokio::time::timeout(Duration::from_secs(10), listener.accept()).await {
                    Ok(Ok((stream, _))) => Some(stream),
                    _ => None,
                }
            }
            DataEndpoint::Active(addr) => {
                match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr)).await
                {
                    Ok(Ok(stream)) => Some(stream),
                    _ => None,
                }
            }
        }
    }
}

async fn reply(writer: &mut tokio::net::tcp::OwnedWriteHalf, line: &str) -> std::io::Result<()> {
    writer.write_all(line.as_bytes()).await?;
    writer.write_all(b"\r\n").await?;
    writer.flush().await
}

async fn ftp_session(stream: TcpStream, peer: SocketAddr, settings: Arc<FtpSettings>) {
    let local_ip = stream
        .local_addr()
        .map(|addr| addr.ip())
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    let (read_half, mut writer) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut session = FtpSession {
        root: settings.root.clone(),
        user: settings.user.clone(),
        pass: settings.pass.clone(),
        cwd: Vec::new(),
        logged_in: false,
        pending_user: None,
        rename_from: None,
        data: None,
        rest_offset: 0,
        local_ip,
        log: Arc::clone(&settings.log),
        peer,
    };

    let _ = reply(&mut writer, "220 Toolbox FTP Server ready").await;
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let command_line = line.trim_end_matches(['\r', '\n']);
        if command_line.is_empty() {
            continue;
        }
        if command_line.len() > 4096 {
            let _ = reply(&mut writer, "500 Command line too long").await;
            break;
        }

        let upper = command_line.to_ascii_uppercase();
        let (command, arg) = match command_line.find(' ') {
            Some(pos) => (upper[..pos].to_string(), command_line[pos + 1..].to_string()),
            None => (upper, String::new()),
        };

        if !session.logged_in
            && !matches!(
                command.as_str(),
                "USER" | "PASS" | "QUIT" | "SYST" | "FEAT" | "NOOP" | "OPTS"
            )
        {
            let _ = reply(&mut writer, "530 Please login with USER and PASS").await;
            continue;
        }

        match command.as_str() {
            "USER" => {
                session.pending_user = Some(arg);
                session.logged_in = false;
                let _ = reply(&mut writer, "331 Please specify the password").await;
            }
            "PASS" => {
                let user_ok = session
                    .pending_user
                    .as_deref()
                    .is_some_and(|user| user == session.user);
                if user_ok && arg == session.pass {
                    session.logged_in = true;
                    let _ = reply(&mut writer, "230 User logged in, proceed").await;
                } else {
                    session.logged_in = false;
                    session
                        .log
                        .event(session.peer, "LOGIN-FAIL", session.pending_user.as_deref().unwrap_or(""));
                    let _ = reply(&mut writer, "530 Login incorrect").await;
                }
            }
            "QUIT" => {
                let _ = reply(&mut writer, "221 Goodbye").await;
                break;
            }
            "SYST" => {
                let _ = reply(&mut writer, "215 UNIX Type: L8").await;
            }
            "FEAT" => {
                let _ = writer
                    .write_all(
                        b"211-Features:\r\n UTF8\r\n SIZE\r\n EPSV\r\n PASV\r\n211 End\r\n",
                    )
                    .await;
                let _ = writer.flush().await;
            }
            "OPTS" => {
                let _ = reply(&mut writer, "200 OK").await;
            }
            "NOOP" => {
                let _ = reply(&mut writer, "200 OK").await;
            }
            "TYPE" => {
                let _ = reply(&mut writer, "200 Type set to I").await;
            }
            "PWD" | "XPWD" => {
                let path = FtpSession::virtual_path(&session.cwd);
                let _ = reply(&mut writer, &format!("257 \"{path}\" is current directory")).await;
            }
            "CWD" | "XCWD" => {
                let parts = session.resolve(&arg);
                let path = session.path_of(&parts);
                if tokio::fs::metadata(&path)
                    .await
                    .is_ok_and(|meta| meta.is_dir())
                {
                    session.cwd = parts;
                    let _ = reply(&mut writer, "250 Directory changed").await;
                } else {
                    let _ = reply(&mut writer, "550 Directory not found").await;
                }
            }
            "CDUP" | "XCUP" => {
                session.cwd.pop();
                let _ = reply(&mut writer, "250 Directory changed").await;
            }
            "PASV" => match bind_pasv(session.local_ip).await {
                Ok((listener, port)) => {
                    let IpAddr::V4(addr) = session.local_ip else {
                        let _ = reply(
                            &mut writer,
                            "522 PASV supports IPv4 only, use EPSV",
                        )
                        .await;
                        continue;
                    };
                    session.data = Some(DataEndpoint::Passive(listener));
                    let octets = addr.octets();
                    let _ = reply(
                        &mut writer,
                        &format!(
                            "227 Entering Passive Mode ({},{},{},{},{},{})",
                            octets[0],
                            octets[1],
                            octets[2],
                            octets[3],
                            port / 256,
                            port % 256
                        ),
                    )
                    .await;
                }
                Err(_) => {
                    let _ = reply(&mut writer, "425 Cannot open passive connection").await;
                }
            },
            "EPSV" => match bind_pasv(session.local_ip).await {
                Ok((listener, port)) => {
                    session.data = Some(DataEndpoint::Passive(listener));
                    let _ = reply(
                        &mut writer,
                        &format!("229 Entering Extended Passive Mode (|||{port}|)"),
                    )
                    .await;
                }
                Err(_) => {
                    let _ = reply(&mut writer, "425 Cannot open passive connection").await;
                }
            },
            "PORT" => match parse_port_command(&arg, session.peer) {
                Some(addr) => {
                    session.data = Some(DataEndpoint::Active(addr));
                    let _ = reply(&mut writer, "200 PORT command successful").await;
                }
                None => {
                    let _ = reply(&mut writer, "501 Invalid PORT command").await;
                }
            },
            "EPRT" => {
                let _ = reply(&mut writer, "502 EPRT not supported, use PORT or PASV").await;
            }
            "LIST" | "NLST" => {
                let names_only = command == "NLST";
                let target = {
                    let cleaned = arg.trim();
                    if cleaned.is_empty() || cleaned.starts_with('-') {
                        session.cwd.clone()
                    } else {
                        session.resolve(cleaned)
                    }
                };
                let path = session.path_of(&target);
                let listing = match build_listing(&path, names_only).await {
                    Some(text) => text,
                    None => {
                        let _ = reply(&mut writer, "550 Path not found").await;
                        continue;
                    }
                };
                let Some(mut data) = session.open_data().await else {
                    let _ = reply(&mut writer, "425 Use PASV or EPSV first").await;
                    continue;
                };
                let _ = reply(&mut writer, "150 Opening data connection").await;
                if data.write_all(listing.as_bytes()).await.is_ok() {
                    let _ = data.shutdown().await;
                    let _ = reply(&mut writer, "226 Transfer complete").await;
                } else {
                    let _ = reply(&mut writer, "426 Connection closed").await;
                }
            }
            "RETR" => {
                let parts = session.resolve(&arg);
                let path = session.path_of(&parts);
                let Some(mut file) = (match tokio::fs::File::open(&path).await {
                    Ok(file) => Some(file),
                    Err(_) => None,
                }) else {
                    let _ = reply(&mut writer, "550 File not found").await;
                    continue;
                };
                if session.rest_offset > 0 {
                    if file
                        .seek(std::io::SeekFrom::Start(session.rest_offset))
                        .await
                        .is_err()
                    {
                        session.rest_offset = 0;
                        let _ = reply(&mut writer, "550 Cannot seek file").await;
                        continue;
                    }
                }
                session.rest_offset = 0;
                let Some(mut data) = session.open_data().await else {
                    let _ = reply(&mut writer, "425 Use PASV or EPSV first").await;
                    continue;
                };
                let _ = reply(&mut writer, "150 Opening binary mode data connection").await;
                match tokio::io::copy(&mut file, &mut data).await {
                    Ok(size) => {
                        let _ = data.shutdown().await;
                        let _ = reply(&mut writer, "226 Transfer complete").await;
                        session.log.event(
                            session.peer,
                            "RETR",
                            &format!("{} {size}", FtpSession::virtual_path(&parts)),
                        );
                    }
                    Err(_) => {
                        let _ = reply(&mut writer, "426 Transfer aborted").await;
                    }
                }
            }
            "STOR" => {
                let parts = session.resolve(&arg);
                let path = session.path_of(&parts);
                if parts.is_empty() {
                    let _ = reply(&mut writer, "550 Invalid file name").await;
                    continue;
                }
                let Some(mut data) = session.open_data().await else {
                    let _ = reply(&mut writer, "425 Use PASV or EPSV first").await;
                    continue;
                };
                let mut file = match tokio::fs::File::create(&path).await {
                    Ok(file) => file,
                    Err(_) => {
                        let _ = reply(&mut writer, "550 Cannot create file").await;
                        continue;
                    }
                };
                let _ = reply(&mut writer, "150 Opening binary mode data connection").await;
                match tokio::io::copy(&mut data, &mut file).await {
                    Ok(size) => {
                        let _ = file.flush().await;
                        let _ = reply(&mut writer, "226 Transfer complete").await;
                        session.log.event(
                            session.peer,
                            "STOR",
                            &format!("{} {size}", FtpSession::virtual_path(&parts)),
                        );
                    }
                    Err(_) => {
                        let _ = reply(&mut writer, "426 Transfer aborted").await;
                    }
                }
            }
            "DELE" => {
                let parts = session.resolve(&arg);
                let path = session.path_of(&parts);
                if !parts.is_empty() && tokio::fs::remove_file(&path).await.is_ok() {
                    let _ = reply(&mut writer, "250 File deleted").await;
                    session
                        .log
                        .event(session.peer, "DELE", &FtpSession::virtual_path(&parts));
                } else {
                    let _ = reply(&mut writer, "550 Delete failed").await;
                }
            }
            "MKD" | "XMKD" => {
                let parts = session.resolve(&arg);
                let path = session.path_of(&parts);
                if !parts.is_empty() && tokio::fs::create_dir(&path).await.is_ok() {
                    let _ = reply(
                        &mut writer,
                        &format!("257 \"{}\" created", FtpSession::virtual_path(&parts)),
                    )
                    .await;
                } else {
                    let _ = reply(&mut writer, "550 Create directory failed").await;
                }
            }
            "RMD" | "XRMD" => {
                let parts = session.resolve(&arg);
                let path = session.path_of(&parts);
                if !parts.is_empty() && tokio::fs::remove_dir(&path).await.is_ok() {
                    let _ = reply(&mut writer, "250 Directory removed").await;
                } else {
                    let _ = reply(&mut writer, "550 Remove directory failed").await;
                }
            }
            "RNFR" => {
                let parts = session.resolve(&arg);
                if tokio::fs::metadata(session.path_of(&parts)).await.is_ok() {
                    session.rename_from = Some(parts);
                    let _ = reply(&mut writer, "350 Ready for destination name").await;
                } else {
                    let _ = reply(&mut writer, "550 File not found").await;
                }
            }
            "RNTO" => {
                let Some(from) = session.rename_from.take() else {
                    let _ = reply(&mut writer, "503 RNFR required first").await;
                    continue;
                };
                let to = session.resolve(&arg);
                if tokio::fs::rename(session.path_of(&from), session.path_of(&to))
                    .await
                    .is_ok()
                {
                    let _ = reply(&mut writer, "250 Rename successful").await;
                    session.log.event(
                        session.peer,
                        "RNTO",
                        &format!(
                            "{} -> {}",
                            FtpSession::virtual_path(&from),
                            FtpSession::virtual_path(&to)
                        ),
                    );
                } else {
                    let _ = reply(&mut writer, "550 Rename failed").await;
                }
            }
            "SIZE" => {
                let parts = session.resolve(&arg);
                match tokio::fs::metadata(session.path_of(&parts)).await {
                    Ok(meta) if meta.is_file() => {
                        let _ = reply(&mut writer, &format!("213 {}", meta.len())).await;
                    }
                    _ => {
                        let _ = reply(&mut writer, "550 File not found").await;
                    }
                }
            }
            "REST" => match arg.trim().parse::<u64>() {
                Ok(offset) => {
                    session.rest_offset = offset;
                    let _ = reply(
                        &mut writer,
                        &format!("350 Restart position accepted ({offset})"),
                    )
                    .await;
                }
                Err(_) => {
                    let _ = reply(&mut writer, "501 Invalid restart position").await;
                }
            },
            _ => {
                let _ = reply(&mut writer, "502 Command not implemented").await;
            }
        }
    }
}

// @Description: 解析 PORT 命令（h1,h2,h3,h4,p1,p2）
// 忽略客户端上报的 IP，统一连接控制连接的对端地址，避免被用作 FTP bounce 跳板
fn parse_port_command(arg: &str, peer: SocketAddr) -> Option<SocketAddr> {
    let parts: Vec<&str> = arg.trim().split(',').map(str::trim).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut numbers = [0u16; 6];
    for (index, part) in parts.iter().enumerate() {
        let value = part.parse::<u16>().ok()?;
        if value > 255 {
            return None;
        }
        numbers[index] = value;
    }
    let port = numbers[4] * 256 + numbers[5];
    if port == 0 {
        return None;
    }
    Some(SocketAddr::new(peer.ip(), port))
}

async fn bind_pasv(local_ip: IpAddr) -> std::io::Result<(TcpListener, u16)> {
    let ip = if local_ip.is_unspecified() {
        IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
    } else {
        local_ip
    };
    let listener = TcpListener::bind(SocketAddr::new(ip, 0)).await?;
    let port = listener.local_addr()?.port();
    Ok((listener, port))
}

// @Description: 生成 FTP 目录列表；路径不存在返回 None
async fn build_listing(path: &PathBuf, names_only: bool) -> Option<String> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    if !meta.is_dir() {
        if names_only {
            return Some(format!("{}\r\n", file_name_of(path)));
        }
        return Some(list_line(&meta, &file_name_of(path)));
    }

    let mut entries: Vec<(String, fs::Metadata)> = Vec::new();
    let mut reader = tokio::fs::read_dir(path).await.ok()?;
    while let Ok(Some(entry)) = reader.next_entry().await {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Ok(meta) = entry.metadata().await {
            entries.push((name, meta));
        }
    }
    // 目录在前、名称不区分大小写排序，便于浏览
    entries.sort_by(|left, right| {
        let left_dir = left.1.is_dir();
        let right_dir = right.1.is_dir();
        right_dir
            .cmp(&left_dir)
            .then_with(|| left.0.to_lowercase().cmp(&right.0.to_lowercase()))
    });

    let mut text = String::new();
    for (name, meta) in entries {
        if names_only {
            text.push_str(&name);
            text.push_str("\r\n");
        } else {
            text.push_str(&list_line(&meta, &name));
        }
    }
    Some(text)
}

fn file_name_of(path: &PathBuf) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn list_line(meta: &fs::Metadata, name: &str) -> String {
    let is_dir = meta.is_dir();
    let permission = if is_dir { "drwxr-xr-x" } else { "-rw-r--r--" };
    let size = if is_dir { 0 } else { meta.len() };
    let date = meta
        .modified()
        .ok()
        .map(short_date)
        .unwrap_or_else(|| "Jan 01 00:00".to_string());
    format!("{permission} 1 ftp ftp {size:>12} {date} {name}\r\n")
}

/// 把修改时间格式化为 `Mon DD HH:MM`（FTP LIST 常用格式）。
///
/// `HttpDate` 的 Display 固定输出 29 字节的 RFC 1123 形式：
/// `Fri, 28 Nov 2026 04:59:09 GMT`
///  0123456789...
/// 其中星期 `0..3`、日 `5..7`、月 `8..11`、年 `12..16`、时刻 `17..22`。
fn short_date(time: SystemTime) -> String {
    let text = httpdate::HttpDate::from(time).to_string();
    match (text.get(5..7), text.get(8..11), text.get(17..22)) {
        (Some(day), Some(month), Some(clock)) => format!("{month} {day} {clock}"),
        _ => "Jan 01 00:00".to_string(),
    }
}

// =============================== TFTP ===============================

struct TftpSettings {
    root: PathBuf,
    bind_ip: IpAddr,
    log: Arc<ServerLog>,
}

fn run_tftp(
    socket: std::net::UdpSocket,
    settings: Arc<TftpSettings>,
    url: String,
    stop_rx: oneshot::Receiver<()>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            logging::error("tftp", format!("创建 Tokio 运行时失败: {e}"));
            return;
        }
    };
    runtime.block_on(async move {
        let socket = match UdpSocket::from_std(socket) {
            Ok(socket) => socket,
            Err(e) => {
                logging::error("tftp", format!("接管监听套接字失败: {e}"));
                return;
            }
        };
        logging::info("tftp", format!("TFTP 服务器已启动: {url}"));
        let recv_task = tokio::spawn(async move {
            let mut buffer = vec![0u8; 65536];
            loop {
                match socket.recv_from(&mut buffer).await {
                    Ok((size, peer)) => {
                        let packet = buffer[..size].to_vec();
                        let settings = Arc::clone(&settings);
                        tokio::spawn(async move {
                            tftp_request(packet, peer, settings).await;
                        });
                    }
                    Err(e) => logging::warn("tftp", format!("接收数据报失败: {e}")),
                }
            }
        });
        let _ = stop_rx.await;
        recv_task.abort();
        logging::info("tftp", format!("TFTP 服务器已停止: {url}"));
    });
}

async fn tftp_request(packet: Vec<u8>, peer: SocketAddr, settings: Arc<TftpSettings>) {
    if packet.len() < 4 {
        return;
    }
    let opcode = u16::from_be_bytes([packet[0], packet[1]]);
    let child = match UdpSocket::bind(SocketAddr::new(settings.bind_ip, 0)).await {
        Ok(socket) => socket,
        Err(e) => {
            logging::warn("tftp", format!("创建传输套接字失败: {e}"));
            return;
        }
    };

    let Some((filename, _mode)) = parse_tftp_request(&packet) else {
        tftp_error(&child, peer, 4, "Invalid request").await;
        return;
    };
    let Some(relative) = sanitize(&filename) else {
        tftp_error(&child, peer, 2, "Access violation").await;
        return;
    };
    if relative.as_os_str().is_empty() {
        tftp_error(&child, peer, 2, "Access violation").await;
        return;
    }
    let path = settings.root.join(&relative);

    match opcode {
        1 => tftp_read(&child, peer, &path, &filename, &settings).await,
        2 => tftp_write(&child, peer, &path, &filename, &settings).await,
        _ => {}
    }
}

// @Description: 处理 RRQ（下载）
async fn tftp_read(
    socket: &UdpSocket,
    peer: SocketAddr,
    path: &PathBuf,
    filename: &str,
    settings: &TftpSettings,
) {
    let data = match tokio::fs::read(path).await {
        Ok(data) => data,
        Err(_) => {
            tftp_error(socket, peer, 1, "File not found").await;
            return;
        }
    };

    let mut offset = 0usize;
    let mut block: u16 = 1;
    loop {
        let end = (offset + TFTP_BLOCK).min(data.len());
        let chunk = &data[offset..end];
        let mut packet = Vec::with_capacity(4 + chunk.len());
        packet.extend_from_slice(&3u16.to_be_bytes());
        packet.extend_from_slice(&block.to_be_bytes());
        packet.extend_from_slice(chunk);

        if !send_expect_ack(socket, peer, block, &packet).await {
            logging::warn("tftp", format!("传输中断: {filename} block {block}"));
            return;
        }
        if chunk.len() < TFTP_BLOCK {
            break;
        }
        offset = end;
        block = block.wrapping_add(1);
    }
    settings
        .log
        .event(peer, "RRQ", &format!("{filename} {} bytes", data.len()));
}

// @Description: 处理 WRQ（上传）
async fn tftp_write(
    socket: &UdpSocket,
    peer: SocketAddr,
    path: &PathBuf,
    filename: &str,
    settings: &TftpSettings,
) {
    if let Some(parent) = path.parent() {
        if !parent.is_dir() {
            tftp_error(socket, peer, 2, "Directory not found").await;
            return;
        }
    }
    let mut file = match tokio::fs::File::create(path).await {
        Ok(file) => file,
        Err(_) => {
            tftp_error(socket, peer, 2, "Cannot create file").await;
            return;
        }
    };

    let mut last_ack: u16 = 0;
    send_ack(socket, peer, 0).await;
    let mut expected: u16 = 1;
    let mut timeouts = 0usize;
    let mut buffer = vec![0u8; 65536];
    let mut received: u64 = 0;

    loop {
        match tokio::time::timeout(TFTP_TIMEOUT, socket.recv_from(&mut buffer)).await {
            Ok(Ok((size, from))) => {
                if from.port() != peer.port() {
                    continue;
                }
                timeouts = 0;
                if size < 4 {
                    continue;
                }
                let opcode = u16::from_be_bytes([buffer[0], buffer[1]]);
                if opcode == 5 {
                    break;
                }
                if opcode != 3 {
                    continue;
                }
                let block = u16::from_be_bytes([buffer[2], buffer[3]]);
                if block == last_ack {
                    // 重复块：重发上一个 ACK
                    send_ack(socket, peer, last_ack).await;
                    continue;
                }
                if block != expected {
                    continue;
                }
                if file.write_all(&buffer[4..size]).await.is_err() {
                    tftp_error(socket, peer, 3, "Write failed").await;
                    break;
                }
                received += (size - 4) as u64;
                last_ack = block;
                send_ack(socket, peer, block).await;
                if size - 4 < TFTP_BLOCK {
                    break;
                }
                expected = expected.wrapping_add(1);
            }
            Ok(Err(_)) => break,
            Err(_) => {
                timeouts += 1;
                if timeouts > TFTP_RETRIES {
                    break;
                }
                send_ack(socket, peer, last_ack).await;
            }
        }
    }
    let _ = file.flush().await;
    settings
        .log
        .event(peer, "WRQ", &format!("{filename} {received} bytes"));
}

fn parse_tftp_request(packet: &[u8]) -> Option<(String, String)> {
    let fields: Vec<&[u8]> = packet[2..].split(|byte| *byte == 0).collect();
    if fields.len() < 2 {
        return None;
    }
    let filename = String::from_utf8(fields[0].to_vec()).ok()?;
    let mode = String::from_utf8_lossy(fields[1]).to_string();
    Some((filename, mode))
}

async fn send_ack(socket: &UdpSocket, peer: SocketAddr, block: u16) {
    let packet = [0u8, 4, (block >> 8) as u8, (block & 0xff) as u8];
    let _ = socket.send_to(&packet, peer).await;
}

async fn send_expect_ack(
    socket: &UdpSocket,
    peer: SocketAddr,
    block: u16,
    packet: &[u8],
) -> bool {
    let mut buffer = [0u8; 1024];
    for _ in 0..TFTP_RETRIES {
        if socket.send_to(packet, peer).await.is_err() {
            return false;
        }
        if let Ok(Ok((size, from))) =
            tokio::time::timeout(TFTP_TIMEOUT, socket.recv_from(&mut buffer)).await
        {
            if from.port() == peer.port()
                && size >= 4
                && buffer[0] == 0
                && buffer[1] == 4
                && u16::from_be_bytes([buffer[2], buffer[3]]) == block
            {
                return true;
            }
        }
    }
    false
}

async fn tftp_error(socket: &UdpSocket, peer: SocketAddr, code: u16, message: &str) {
    let mut packet = Vec::with_capacity(message.len() + 5);
    packet.extend_from_slice(&5u16.to_be_bytes());
    packet.extend_from_slice(&code.to_be_bytes());
    packet.extend_from_slice(message.as_bytes());
    packet.push(0);
    let _ = socket.send_to(&packet, peer).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> FtpSession {
        FtpSession {
            root: PathBuf::from("C:/root"),
            user: "toolbox".to_string(),
            pass: "secret".to_string(),
            cwd: Vec::new(),
            logged_in: false,
            pending_user: None,
            rename_from: None,
            data: None,
            rest_offset: 0,
            local_ip: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            log: Arc::new(ServerLog {
                path: PathBuf::new(),
            }),
            peer: SocketAddr::from(([127, 0, 0, 1], 12345)),
        }
    }

    #[test]
    fn ftp_resolve_clamps_at_root() {
        let session = session();
        assert_eq!(session.resolve("/a/b"), vec!["a".to_string(), "b".to_string()]);
        assert_eq!(session.resolve("/../x"), vec!["x".to_string()]);
        assert_eq!(session.resolve("a/../b"), vec!["b".to_string()]);
        assert!(session.resolve("/a\\b").is_empty());
        assert_eq!(session.resolve("/C:/x"), vec!["x".to_string()]);
    }

    #[test]
    fn ftp_port_command_parsing() {
        let peer = SocketAddr::from(([127, 0, 0, 1], 21000));
        assert_eq!(
            parse_port_command("127,0,0,1,8,1", peer),
            Some(SocketAddr::from(([127, 0, 0, 1], 2049)))
        );
        // 上报 IP 被忽略，固定连接控制连接对端
        assert_eq!(
            parse_port_command("10,0,0,2,8,1", peer),
            Some(SocketAddr::from(([127, 0, 0, 1], 2049)))
        );
        assert_eq!(parse_port_command("127,0,0,1,0,0", peer), None);
        assert_eq!(parse_port_command("127,0,0,1,8", peer), None);
        assert_eq!(parse_port_command("127,0,0,1,8,300", peer), None);
    }

    #[test]
    fn tftp_request_parsing() {
        let mut packet = vec![0, 1];
        packet.extend_from_slice(b"conf.bin\0octet\0");
        let (name, mode) = parse_tftp_request(&packet).expect("should parse");
        assert_eq!(name, "conf.bin");
        assert_eq!(mode, "octet");
        assert!(parse_tftp_request(&[0, 1, b'a']).is_none());
    }

    // LIST 输出的时间必须是 `Nov 28 04:59` 形式：日 / 月 / 时分都要取对位置。
    #[test]
    fn list_date_uses_month_day_clock() {
        let text = "Fri, 28 Nov 2026 04:59:09 GMT";
        let rendered = match (text.get(5..7), text.get(8..11), text.get(17..22)) {
            (Some(day), Some(month), Some(clock)) => format!("{month} {day} {clock}"),
            _ => panic!("httpdate 输出长度变化，short_date 切片需同步调整"),
        };
        assert_eq!(rendered, "Nov 28 04:59");
    }

    // 端到端校验：short_date 输出的三段都能被 FTP 客户端正常解析。
    #[test]
    fn short_date_matches_list_format() {
        let text = short_date(SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_000_000));
        let parts: Vec<&str> = text.split(' ').collect();
        assert_eq!(parts.len(), 3, "应为 `Mon DD HH:MM` 三段：{text}");
        let (month, day, clock) = (parts[0], parts[1], parts[2]);
        assert!(
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"
            ]
            .contains(&month),
            "月份不合法：{month}"
        );
        assert!(
            day.parse::<u32>().is_ok_and(|day| (1..=31).contains(&day)),
            "日期不合法：{day}"
        );
        let clock_parts: Vec<&str> = clock.split(':').collect();
        assert_eq!(clock_parts.len(), 2, "时刻应为 HH:MM：{clock}");
        assert!(
            clock_parts[0].parse::<u32>().is_ok_and(|hour| hour < 24),
            "小时不合法：{clock}"
        );
        assert!(
            clock_parts[1].parse::<u32>().is_ok_and(|minute| minute < 60),
            "分钟不合法：{clock}"
        );
    }

    // 端到端：真实启动 FTP 服务器，用真实客户端完成
    // 连接 → 列目录 → 上传 → 下载 → 改名 → 删目录 → 删除 的全流程。
    #[test]
    fn ftp_server_and_client_round_trip() {
        use crate::ftp_client::{ConnectOptions, FtpClient, TransferMode};

        // 独立临时目录，避免与其它测试互相干扰
        let base = std::env::temp_dir().join(format!(
            "toolbox-ftp-e2e-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let root = base.join("root");
        let log_dir = base.join("log");
        let local_download = base.join("downloaded.txt");
        fs::create_dir_all(&root).expect("创建共享根目录");
        fs::create_dir_all(&log_dir).expect("创建日志目录");
        fs::write(root.join("hello.txt"), b"hello ftp").expect("写入初始文件");

        // 端口交给系统分配，避免与其它测试 / 本机服务冲突
        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("探测空闲端口");
        let port = probe.local_addr().expect("读取端口").port();
        drop(probe);

        let config = FileServerConfig {
            root: root.display().to_string(),
            ip: "127.0.0.1".to_string(),
            ftp_port: port,
            tftp_port: 6969,
            log_dir: log_dir.display().to_string(),
            ftp_user: "tester".to_string(),
            ftp_password: "p@ss word".to_string(),
        };

        let mut server = match start_ftp(config) {
            Ok(server) => server,
            // 端口在被 drop 到 start_ftp 绑定之间可能被抢占：跳过而不是误报失败
            Err(e) if e.contains("监听") => {
                eprintln!("跳过：端口 {port} 不可用（{e}）");
                return;
            }
            Err(e) => panic!("启动 FTP 服务器失败：{e}"),
        };

        let options = ConnectOptions {
            host: "127.0.0.1".to_string(),
            port,
            user: "tester".to_string(),
            password: "p@ss word".to_string(),
            mode: TransferMode::Passive,
        };

        let result = (|| -> Result<(), String> {
            // 1. 列根目录
            let mut client = FtpClient::connect(&options)?;
            let entries = client.list("/")?;
            client.quit();
            assert!(
                entries.iter().any(|entry| entry.name == "hello.txt" && !entry.is_dir),
                "根目录应包含 hello.txt：{entries:?}"
            );

            // 2. 新建目录并上传
            let mut client = FtpClient::connect(&options)?;
            client.create_dir("/sub")?;
            let upload_src = base.join("upload.txt");
            fs::write(&upload_src, b"upload body").expect("写入待上传文件");
            let uploaded = client.upload(&upload_src, "/sub/upload.txt")?;
            assert_eq!(uploaded, 11, "上传字节数应为 11");

            // 3. 下载并校验内容
            let downloaded = client.download("/sub/upload.txt", &local_download)?;
            assert_eq!(downloaded, 11, "下载字节数应为 11");
            client.quit();
            assert_eq!(
                fs::read(&local_download).expect("读取下载文件"),
                b"upload body",
                "下载内容应与上传一致"
            );

            // 4. 改名
            let mut client = FtpClient::connect(&options)?;
            client.rename("/sub/upload.txt", "/sub/renamed.txt")?;
            let sub_entries = client.list("/sub")?;
            assert!(
                sub_entries.iter().any(|entry| entry.name == "renamed.txt"),
                "改名后的文件应存在：{sub_entries:?}"
            );

            // 5. 删除文件与目录
            client.delete_file("/sub/renamed.txt")?;
            client.remove_dir("/sub")?;
            let root_entries = client.list("/")?;
            assert!(
                !root_entries.iter().any(|entry| entry.name == "sub"),
                "sub 目录应已被删除：{root_entries:?}"
            );
            client.quit();
            Ok(())
        })();

        server.stop();
        let _ = fs::remove_dir_all(&base);
        result.expect("端到端流程应全部成功");
    }

    // 密码错误时必须拒绝登录，不能静默放行
    #[test]
    fn ftp_client_rejects_wrong_password() {
        use crate::ftp_client::{ConnectOptions, FtpClient, TransferMode};

        let base = std::env::temp_dir().join(format!(
            "toolbox-ftp-auth-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let root = base.join("root");
        fs::create_dir_all(&root).expect("创建共享根目录");

        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("探测空闲端口");
        let port = probe.local_addr().expect("读取端口").port();
        drop(probe);

        let config = FileServerConfig {
            root: root.display().to_string(),
            ip: "127.0.0.1".to_string(),
            ftp_port: port,
            tftp_port: 6970,
            log_dir: base.join("log").display().to_string(),
            ftp_user: "tester".to_string(),
            ftp_password: "right".to_string(),
        };
        let mut server = match start_ftp(config) {
            Ok(server) => server,
            Err(e) if e.contains("监听") => {
                eprintln!("跳过：端口 {port} 不可用（{e}）");
                return;
            }
            Err(e) => panic!("启动 FTP 服务器失败：{e}"),
        };

        let options = ConnectOptions {
            host: "127.0.0.1".to_string(),
            port,
            user: "tester".to_string(),
            password: "wrong".to_string(),
            mode: TransferMode::Passive,
        };
        let outcome = FtpClient::connect(&options);
        server.stop();
        let _ = fs::remove_dir_all(&base);
        assert!(outcome.is_err(), "错误密码应当登录失败");
    }

    // 端到端：递归批量下载 + 递归删除，验证多层级目录能完整走通。
    #[test]
    fn ftp_client_recursive_download_and_delete() {
        use crate::ftp_client::{
            BatchProgress, ConnectOptions, FtpClient, TransferMode, remove_remote_tree, walk_remote,
        };

        let base = std::env::temp_dir().join(format!(
            "toolbox-ftp-recur-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let root = base.join("root");
        let local_out = base.join("out");
        fs::create_dir_all(root.join("dir/sub")).expect("创建远端层级");
        fs::create_dir_all(&local_out).expect("创建本地下载目录");
        fs::write(root.join("dir/a.txt"), b"aaa").expect("写入 a");
        fs::write(root.join("dir/sub/b.txt"), b"bbbb").expect("写入 b");

        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("探测端口");
        let port = probe.local_addr().expect("读取端口").port();
        drop(probe);

        let config = FileServerConfig {
            root: root.display().to_string(),
            ip: "127.0.0.1".to_string(),
            ftp_port: port,
            tftp_port: 6971,
            log_dir: base.join("log").display().to_string(),
            ftp_user: "tester".to_string(),
            ftp_password: "pw".to_string(),
        };
        let mut server = match start_ftp(config) {
            Ok(server) => server,
            Err(e) if e.contains("监听") => {
                eprintln!("跳过：端口 {port} 不可用（{e}）");
                return;
            }
            Err(e) => panic!("启动 FTP 服务器失败：{e}"),
        };

        let options = ConnectOptions {
            host: "127.0.0.1".to_string(),
            port,
            user: "tester".to_string(),
            password: "pw".to_string(),
            mode: TransferMode::Passive,
        };

        let result = (|| -> Result<(), String> {
            let mut client = FtpClient::connect(&options)?;
            let progress = BatchProgress::new();

            // 1. 递归扫描远端目录
            let (dirs, files) = walk_remote(&mut client, "/dir", &progress)?;
            assert_eq!(files.len(), 2, "应找到 2 个文件：{files:?}");
            assert!(dirs.iter().any(|d| d == "sub"), "应包含子目录：{dirs:?}");

            // 2. 逐个下载并校验内容
            for relative in &files {
                let remote = crate::ftp_client::join_remote("/dir", relative);
                let local = local_out.join(relative);
                client.download(&remote, &local)?;
            }
            assert_eq!(fs::read(local_out.join("a.txt")).expect("读取本地 a"), b"aaa");
            assert_eq!(
                fs::read(local_out.join("sub/b.txt")).expect("读取本地 b"),
                b"bbbb"
            );

            // 3. 递归删除远端目录
            remove_remote_tree(&mut client, "/dir")?;
            let remaining = client.list("/")?;
            assert!(
                !remaining.iter().any(|e| e.name == "dir"),
                "dir 应已被递归删除：{remaining:?}"
            );
            client.quit();
            Ok(())
        })();

        server.stop();
        let _ = fs::remove_dir_all(&base);
        result.expect("递归下载与删除应成功");
    }
}
