//! HTTP 静态 Web 服务器（Hyper + Tokio）。
//!
//! 用于把本地 Web 包目录作为站点根目录对外提供访问，适合前端部署、内网演示等场景。
//! 服务器运行在独立线程的 Tokio 运行时中，不阻塞 UI 线程；UI 只负责启停与状态展示。
//! 默认提供 HTTP 访问；同时配置了证书与私钥（PEM）时自动切换为 HTTPS。

use std::convert::Infallible;
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{self};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use percent_encoding::percent_decode_str;
use rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer,
};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::database::settings_repo;
use crate::database::sqlite_sys::Connection;
use crate::logging;

/// 配置在 user_settings 表中的键。
const CONFIG_KEY: &str = "http_server_config";
/// 访问日志文件名。
const ACCESS_LOG_FILE: &str = "access.log";

/// HTTP 服务器配置（持久化到 user_settings）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ServerConfig {
    /// Web 包根目录（站点根目录）。
    pub root: String,
    /// 监听地址，如 127.0.0.1 / 0.0.0.0。
    pub ip: String,
    /// 监听端口。
    pub port: u16,
    /// 日志目录；留空表示使用 log/http。
    pub log_dir: String,
    /// HTTPS 证书（PEM）；留空表示不启用 HTTPS。
    pub cert: String,
    /// HTTPS 私钥（PEM）。
    pub key: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            root: String::new(),
            ip: "127.0.0.1".to_string(),
            port: 8080,
            log_dir: String::new(),
            cert: String::new(),
            key: String::new(),
        }
    }
}

// @Description: 读取已保存的 HTTP 服务器配置，没有记录时返回默认值
pub(crate) fn load_config(conn: &Connection) -> ServerConfig {
    settings_repo::get_setting(conn, CONFIG_KEY)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

// @Description: 保存 HTTP 服务器配置
pub(crate) fn save_config(conn: &Connection, config: &ServerConfig) -> Result<(), String> {
    let json =
        serde_json::to_string(config).map_err(|e| format!("HTTP 配置序列化失败: {e}"))?;
    settings_repo::set_setting(conn, CONFIG_KEY, &json)
}

/// 正在运行的服务器句柄：停止时通知线程退出并等待其结束。
pub(crate) struct RunningServer {
    /// 访问地址（如 http://127.0.0.1:8080）。
    pub(crate) url: String,
    /// 访问日志文件路径。
    pub(crate) log_path: PathBuf,
    stop_tx: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RunningServer {
    // @Description: 停止服务器：通知后台线程退出并等待线程结束（幂等）
    pub(crate) fn stop(&mut self) {
        if let Some(stop_tx) = self.stop_tx.take() {
            let _ = stop_tx.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动前校验并转换出来的运行参数。
struct Prepared {
    root: PathBuf,
    addr: SocketAddr,
    tls: Option<Arc<rustls::ServerConfig>>,
    log_path: PathBuf,
}

// @Description: 启动 HTTP 服务器；绑定失败、目录非法等问题直接返回错误
// @param config 服务器配置
// @return 运行中的服务器句柄
pub(crate) fn start(config: ServerConfig) -> Result<RunningServer, String> {
    let prepared = prepare(&config)?;
    // 先在当前线程绑定端口：端口占用等问题可立即反馈到界面
    let listener = std::net::TcpListener::bind(prepared.addr)
        .map_err(|e| format!("监听 {} 失败：{e}", prepared.addr))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞监听失败：{e}"))?;

    let scheme = if prepared.tls.is_some() { "https" } else { "http" };
    let host = if config.ip.trim().contains(':') {
        format!("[{}]", config.ip.trim())
    } else {
        config.ip.trim().to_string()
    };
    let url = format!("{scheme}://{host}:{}", config.port);

    // 每次启动覆盖旧的访问日志，避免日志无限增长
    let _ = fs::write(&prepared.log_path, b"");

    let (stop_tx, stop_rx) = oneshot::channel();
    let thread_url = url.clone();
    let thread_log_path = prepared.log_path.clone();
    let thread = std::thread::Builder::new()
        .name("http-server".to_string())
        .spawn(move || {
            run(
                listener,
                prepared.root,
                prepared.tls,
                thread_log_path,
                thread_url,
                stop_rx,
            )
        })
        .map_err(|e| format!("创建服务器线程失败：{e}"))?;

    Ok(RunningServer {
        url,
        log_path: prepared.log_path,
        stop_tx: Some(stop_tx),
        thread: Some(thread),
    })
}

// @Description: 校验配置并加载根目录、TLS 与日志路径
fn prepare(config: &ServerConfig) -> Result<Prepared, String> {
    let root_text = config.root.trim();
    if root_text.is_empty() {
        return Err("请先选择 Web 包根目录".into());
    }
    let root = fs::canonicalize(root_text)
        .map_err(|e| format!("Web 包目录不可用：{e}"))?;
    if !root.is_dir() {
        return Err("Web 包根目录不是文件夹".into());
    }

    let ip: IpAddr = config
        .ip
        .trim()
        .parse()
        .map_err(|_| "监听 IP 不合法（如 127.0.0.1 / 0.0.0.0）".to_string())?;
    if config.port == 0 {
        return Err("端口范围应为 1 ~ 65535".into());
    }

    let tls = load_tls(config)?;
    let log_path = access_log_path(config)?;

    Ok(Prepared {
        root,
        addr: SocketAddr::new(ip, config.port),
        tls,
        log_path,
    })
}

// @Description: 计算访问日志文件路径；目录不存在时自动创建
fn access_log_path(config: &ServerConfig) -> Result<PathBuf, String> {
    let dir_text = config.log_dir.trim();
    let dir = if dir_text.is_empty() {
        logging::log_dir().join("http")
    } else {
        PathBuf::from(dir_text)
    };
    fs::create_dir_all(&dir).map_err(|e| format!("日志目录不可用：{e}"))?;
    Ok(dir.join(ACCESS_LOG_FILE))
}

// @Description: 加载 HTTPS 证书与私钥；两者都为空表示使用 HTTP
fn load_tls(config: &ServerConfig) -> Result<Option<Arc<rustls::ServerConfig>>, String> {
    let cert_text = config.cert.trim();
    let key_text = config.key.trim();
    if cert_text.is_empty() && key_text.is_empty() {
        return Ok(None);
    }
    if cert_text.is_empty() || key_text.is_empty() {
        return Err("启用 HTTPS 需要同时选择证书与私钥".into());
    }

    let cert_data = fs::read(cert_text).map_err(|e| format!("读取证书失败：{e}"))?;
    let certs: Vec<CertificateDer<'static>> = pem_blocks(&cert_data, "CERTIFICATE")
        .into_iter()
        .map(CertificateDer::from)
        .collect();
    if certs.is_empty() {
        return Err("证书文件中没有 CERTIFICATE 块（需 PEM 格式）".into());
    }

    let key_data = fs::read(key_text).map_err(|e| format!("读取私钥失败：{e}"))?;
    let key = if let Some(der) = first_pem_block(&key_data, "PRIVATE KEY") {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der))
    } else if let Some(der) = first_pem_block(&key_data, "RSA PRIVATE KEY") {
        PrivateKeyDer::Pkcs1(PrivatePkcs1KeyDer::from(der))
    } else if let Some(der) = first_pem_block(&key_data, "EC PRIVATE KEY") {
        PrivateKeyDer::Sec1(PrivateSec1KeyDer::from(der))
    } else {
        return Err("私钥文件中没有 PRIVATE KEY 块（需 PEM 格式）".into());
    };

    let _ = rustls::crypto::ring::default_provider().install_default();
    let tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("HTTPS 证书与私钥不匹配：{e}"))?;
    Ok(Some(Arc::new(tls)))
}

// @Description: 解析 PEM 中指定标签的 DER 块（忽略空白与换行）
fn pem_blocks(data: &[u8], label: &str) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(data);
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let mut rest: &str = &text;
    let mut blocks = Vec::new();
    while let Some(start) = rest.find(&begin) {
        let after_begin = &rest[start + begin.len()..];
        let Some(stop) = after_begin.find(&end) else {
            break;
        };
        let body: String = after_begin[..stop]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if let Ok(der) = STANDARD.decode(body.as_bytes()) {
            blocks.push(der);
        }
        rest = &after_begin[stop + end.len()..];
    }
    blocks
}

fn first_pem_block(data: &[u8], label: &str) -> Option<Vec<u8>> {
    pem_blocks(data, label).into_iter().next()
}

// @Description: 后台线程入口：创建 Tokio 运行时并阻塞运行 accept 循环
fn run(
    listener: std::net::TcpListener,
    root: PathBuf,
    tls: Option<Arc<rustls::ServerConfig>>,
    log_path: PathBuf,
    url: String,
    stop_rx: oneshot::Receiver<()>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            logging::error("http", format!("创建 Tokio 运行时失败: {e}"));
            return;
        }
    };

    runtime.block_on(async move {
        let listener = match tokio::net::TcpListener::from_std(listener) {
            Ok(listener) => listener,
            Err(e) => {
                logging::error("http", format!("接管监听套接字失败: {e}"));
                return;
            }
        };
        let acceptor = tls.map(tokio_rustls::TlsAcceptor::from);
        let root = Arc::new(root);
        let log = Arc::new(AccessLog { path: log_path });
        logging::info("http", format!("HTTP 服务器已启动: {url}"));

        // 接受连接放到独立任务，主任务只等待停止信号；
        // 不使用 tokio::select!，避免额外引入 tokio macros 特性。
        let accept_task = tokio::spawn(accept_loop(listener, acceptor, root, Arc::clone(&log)));

        let _ = stop_rx.await;
        accept_task.abort();

        logging::info("http", format!("HTTP 服务器已停止: {url}"));
    });
}

// @Description: 接受连接并为每条连接启动处理任务
async fn accept_loop(
    listener: tokio::net::TcpListener,
    acceptor: Option<tokio_rustls::TlsAcceptor>,
    root: Arc<PathBuf>,
    log: Arc<AccessLog>,
) {
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(pair) => pair,
            Err(e) => {
                logging::warn("http", format!("接受连接失败: {e}"));
                continue;
            }
        };
        let root = Arc::clone(&root);
        let log = Arc::clone(&log);
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            match acceptor {
                Some(acceptor) => match acceptor.accept(stream).await {
                    Ok(tls_stream) => serve(TokioIo::new(tls_stream), peer, root, log).await,
                    Err(e) => log.write_line(&format!(
                        "{} {} TLS 握手失败: {e}",
                        logging::timestamp(),
                        peer.ip()
                    )),
                },
                None => serve(TokioIo::new(stream), peer, root, log).await,
            }
        });
    }
}

/// 访问日志：按行追加到日志目录下的 access.log。
struct AccessLog {
    path: PathBuf,
}

impl AccessLog {
    fn write_line(&self, line: &str) {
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

    fn request(&self, peer: SocketAddr, method: &str, path: &str, status: u16, size: u64) {
        self.write_line(&format!(
            "{} {} \"{method} {path}\" {status} {size}",
            logging::timestamp(),
            peer.ip()
        ));
    }
}

// @Description: 处理单条连接（HTTP 或已握手的 TLS 流）
async fn serve<I>(io: I, peer: SocketAddr, root: Arc<PathBuf>, log: Arc<AccessLog>)
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let service = service_fn(move |request: Request<hyper::body::Incoming>| {
        let root = Arc::clone(&root);
        let log = Arc::clone(&log);
        async move { handle(request, root, log, peer).await }
    });
    if let Err(e) = hyper::server::conn::http1::Builder::new()
        .keep_alive(true)
        .serve_connection(io, service)
        .await
    {
        logging::debug("http", format!("连接处理结束: {e}"));
    }
}

// @Description: 单个请求的静态文件处理：路径安全校验 → 目录首页 → 读文件 → MIME 响应
async fn handle(
    request: Request<hyper::body::Incoming>,
    root: Arc<PathBuf>,
    log: Arc<AccessLog>,
    peer: SocketAddr,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = request.method().clone();
    let head_only = method == Method::HEAD;
    let uri_path = request.uri().path().to_string();
    let accept_html = request
        .headers()
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/html"));

    if method != Method::GET && !head_only {
        log.request(peer, method.as_str(), &uri_path, 405, 0);
        return Ok(text_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "405 Method Not Allowed",
            head_only,
        ));
    }

    let decoded = match percent_decode_str(&uri_path).decode_utf8() {
        Ok(value) => value,
        Err(_) => {
            log.request(peer, method.as_str(), &uri_path, 400, 0);
            return Ok(text_response(
                StatusCode::BAD_REQUEST,
                "400 Bad Request",
                head_only,
            ));
        }
    };

    let Some(relative) = sanitize(decoded.as_ref()) else {
        log.request(peer, method.as_str(), &uri_path, 403, 0);
        return Ok(text_response(
            StatusCode::FORBIDDEN,
            "403 Forbidden",
            head_only,
        ));
    };

    let mut path = root.join(&relative);
    if relative.as_os_str().is_empty() {
        // 访问站点根目录时返回 index.html
        path = root.join("index.html");
    }
    let mut meta = tokio::fs::metadata(&path).await;
    if meta.as_ref().is_ok_and(|meta| meta.is_dir()) {
        path = path.join("index.html");
        meta = tokio::fs::metadata(&path).await;
    }
    // SPA history 路由：/recover 等前端路由在磁盘上没有文件，
    // 浏览器导航（Accept: text/html）统一回退到 index.html，由 vue-router 接管。
    if meta.as_ref().is_err() && wants_spa_fallback(&uri_path, accept_html) {
        path = root.join("index.html");
        meta = tokio::fs::metadata(&path).await;
    }

    match meta {
        Ok(meta) if meta.is_file() => match tokio::fs::read(&path).await {
            Ok(bytes) => {
                let size = bytes.len() as u64;
                let mime = mime_guess::from_path(&path).first_or_octet_stream();
                log.request(peer, method.as_str(), &uri_path, 200, size);
                let body = if head_only {
                    Bytes::new()
                } else {
                    Bytes::from(bytes)
                };
                Ok(Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, mime.as_ref())
                    .header(header::CONTENT_LENGTH, size.to_string())
                    .header(header::CACHE_CONTROL, "no-cache")
                    .body(Full::new(body))
                    .unwrap_or_else(|_| {
                        text_response(StatusCode::INTERNAL_SERVER_ERROR, "500", head_only)
                    }))
            }
            Err(e) => {
                log.request(peer, method.as_str(), &uri_path, 500, 0);
                logging::warn("http", format!("读取 {} 失败: {e}", path.display()));
                Ok(text_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "500 Internal Server Error",
                    head_only,
                ))
            }
        },
        _ => {
            log.request(peer, method.as_str(), &uri_path, 404, 0);
            Ok(text_response(StatusCode::NOT_FOUND, "404 Not Found", head_only))
        }
    }
}

// 只有浏览器页面导航才回退到 index.html；带扩展名的静态资源缺失时仍返回 404。
fn wants_spa_fallback(uri_path: &str, accept_html: bool) -> bool {
    accept_html && PathBuf::from(uri_path).extension().is_none()
}

/// 把 URL 路径转换为安全的相对路径：
/// 拒绝 `..`、反斜杠、盘符等可能逃出站点根目录的写法。
/// 根路径返回空路径（由调用方决定默认文件或目录行为），FTP / TFTP 也复用此函数。
pub(crate) fn sanitize(path: &str) -> Option<PathBuf> {
    let mut relative = PathBuf::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." || segment.contains('\\') || segment.contains(':') || segment.contains('\0')
        {
            return None;
        }
        relative.push(segment);
    }
    Some(relative)
}

fn text_response(status: StatusCode, message: &str, head_only: bool) -> Response<Full<Bytes>> {
    let body = if head_only {
        Bytes::new()
    } else {
        Bytes::from(message.to_string())
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CONTENT_LENGTH, message.len().to_string())
        .body(Full::new(body))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

#[cfg(test)]
mod tests {
    use super::{sanitize, wants_spa_fallback};

    fn normalized(path: &str) -> Option<String> {
        sanitize(path).map(|path| path.to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn sanitize_rejects_path_traversal() {
        assert_eq!(sanitize("/../secret.txt"), None);
        assert_eq!(sanitize("/assets/../../b"), None);
        assert_eq!(sanitize("/assets\\..\\b"), None);
        assert_eq!(sanitize("/C:/Windows/win.ini"), None);
    }

    #[test]
    fn sanitize_maps_root_and_nested_paths() {
        assert_eq!(normalized("/"), Some(String::new()));
        assert_eq!(normalized("//a//b//"), Some("a/b".to_string()));
        assert_eq!(normalized("/assets/app.js"), Some("assets/app.js".to_string()));
    }

    #[test]
    fn spa_fallback_only_for_html_navigation() {
        assert!(wants_spa_fallback("/recover", true));
        assert!(wants_spa_fallback("/manager/detail", true));
        assert!(!wants_spa_fallback("/recover", false));
        assert!(!wants_spa_fallback("/assets/missing.js", true));
    }
}
