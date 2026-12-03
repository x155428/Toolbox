//! HTTPS 服务主体：配置装配、状态构建、监听与优雅停止。
//!
//! 服务被抽成可被 GUI 与无界面模式共同调用的函数，
//! 通过 [`ServerHandle`] 之后可以查询运行状态并在停止时释放端口。

use std::fs;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::http::Request;
use axum::middleware::from_fn_with_state;
use axum::Router;
use base64::Engine;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_rustls::TlsAcceptor;
use tower::Service;

use crate::config::{Config, LoadedConfig};
use crate::middleware::{global_middleware, ClientIp};
use crate::proxy::ProxyStream;
use crate::rate::RateLimiter;
use crate::session::SessionStore;
use crate::state::{AppState, TmpCfg};
use crate::{db, handlers, utils};

/// 服务运行期间的共享统计信息（供界面展示）。
#[derive(Debug, Default)]
pub struct ServerStats {
    pub connections: AtomicU64,
    pub tls_failures: AtomicU64,
    pub started_at: std::sync::Mutex<Option<Instant>>,
}

/// 服务句柄：用于获取地址、统计信息与触发停止。
#[derive(Clone)]
pub struct ServerHandle {
    pub address: String,
    pub cfg: Arc<Config>,
    pub stats: Arc<ServerStats>,
    stop: Arc<Notify>,
    stopped: Arc<AtomicBool>,
    state: AppState,
    /// 已绑定的监听器；交给 [`serve`] 后置空，避免重复绑定同一端口。
    listener: Arc<tokio::sync::Mutex<Option<TcpListener>>>,
    cert_path: Arc<String>,
    key_path: Arc<String>,
}

impl std::fmt::Debug for ServerHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerHandle")
            .field("address", &self.address)
            .field("stopped", &self.is_stopped())
            .field("connections", &self.connections())
            .finish()
    }
}

impl ServerHandle {
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.stop.notify_waiters();
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn app_state(&self) -> AppState {
        self.state.clone()
    }

    pub fn connections(&self) -> u64 {
        self.stats.connections.load(Ordering::Relaxed)
    }

    pub fn tls_failures(&self) -> u64 {
        self.stats.tls_failures.load(Ordering::Relaxed)
    }

    pub fn uptime(&self) -> Option<std::time::Duration> {
        self.stats
            .started_at
            .lock()
            .ok()
            .and_then(|g| *g)
            .map(|t| t.elapsed())
    }
}

fn build_router(state: AppState) -> Router {
    use handlers::{auth, avatar, data, security, settings};

    Router::new()
        .route("/stats", axum::routing::any(settings::stats))
        .route("/getAesKey", axum::routing::any(auth::get_aes_key))
        .route("/register", axum::routing::any(auth::register))
        .route("/recoverPassword", axum::routing::any(auth::recover_password))
        .route("/login", axum::routing::any(auth::login))
        .route("/loginAlert", axum::routing::any(security::login_alert))
        .route("/verifyTotp", axum::routing::any(auth::verify_totp))
        .route("/logout", axum::routing::any(auth::logout))
        .route("/saveSecret", axum::routing::any(data::save_secret))
        .route("/setting", axum::routing::any(settings::setting))
        .route("/checkSession", axum::routing::any(auth::check_session))
        .route("/queryData", axum::routing::any(data::query_data))
        .route("/saveKeyToCS", axum::routing::any(settings::save_key_to_cs))
        .route("/deleteRecords", axum::routing::any(data::delete_records))
        .route("/clearKey", axum::routing::any(settings::clear_key))
        .route("/updateStats", axum::routing::any(data::update_stats))
        .route(
            "/downloadKeyFile",
            axum::routing::any(data::download_key_file),
        )
        .route("/updatePassword", axum::routing::any(auth::update_password))
        .route("/getTmpCfg", axum::routing::any(settings::get_tmp_cfg))
        .route(
            "/changeMasterKey",
            axum::routing::any(auth::change_master_key),
        )
        .route(
            "/getAvatarAndUser",
            axum::routing::any(avatar::get_avatar_and_user),
        )
        .route("/updateAvatar", axum::routing::any(avatar::update_avatar))
        .route("/setTotp", axum::routing::any(security::set_totp))
        .route(
            "/setLoginAlertSettings",
            axum::routing::any(security::set_login_alert_settings),
        )
        .route(
            "/getSecuritySettings",
            axum::routing::any(security::get_security_settings),
        )
        .route("/enableTotp", axum::routing::any(security::enable_totp))
        .route(
            "/setWhitelistSettings",
            axum::routing::any(security::set_whitelist_settings),
        )
        .route("/importByFile", axum::routing::any(data::import_by_file))
        .route("/exportAll", axum::routing::any(data::export_all))
        .layer(DefaultBodyLimit::max(20 * 1024 * 1024))
        .layer(from_fn_with_state(state.clone(), global_middleware))
        .with_state(state)
}

fn build_tls_config(cert_path: &str, key_path: &str) -> Result<rustls::ServerConfig> {
    let cert_file =
        File::open(cert_path).with_context(|| format!("打开证书失败: {}", cert_path))?;
    let key_file = File::open(key_path).with_context(|| format!("打开私钥失败: {}", key_path))?;
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut BufReader::new(cert_file))
        .collect::<std::result::Result<_, _>>()
        .context("解析证书失败")?;
    let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut BufReader::new(key_file))
        .context("解析私钥失败")?
        .ok_or_else(|| anyhow!("私钥为空"))?;
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("创建 TLS 配置失败")?;
    Ok(config)
}

/// 服务启动所需的全部入参，已经在主线程里从「配置文件 + 命令行」合并完成。
pub struct Prepared {
    pub config: Config,
    pub loaded: LoadedConfig,
    pub db_path: String,
    pub init_sql_path: String,
    pub cert_path: String,
    pub key_path: String,
    pub address: String,
    pub user_key_hex: String,
}

/// 解析数据库/证书/初始化脚本路径，并完成旧版数据库迁移。
pub fn prepare(loaded: LoadedConfig) -> Result<Prepared> {
    let cfg = loaded.config.clone();

    let user_key_hex = if cfg.user_key.aes_key_base64.is_empty() {
        String::new()
    } else {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(cfg.user_key.aes_key_base64.as_bytes())
            .context("解析 userKey.aesKeyBase64 失败")?;
        hex::encode(bytes)
    };

    // 数据库文件与初始化脚本统一落在可执行文件目录下的 db/ 中
    let db_path = utils::resolve_from_exe(&cfg.database.sqlite.sqlite_db_path)
        .to_string_lossy()
        .into_owned();
    let init_sql_path = utils::resolve_from_exe("./db/initDb.sql")
        .to_string_lossy()
        .into_owned();

    // 兼容旧版：exe 根目录下同名数据库自动搬到 db/，避免升级后误用空库
    if !Path::new(&db_path).exists() {
        if let Some(file_name) = Path::new(&cfg.database.sqlite.sqlite_db_path).file_name() {
            let legacy_db = utils::exe_dir().join(file_name);
            if legacy_db.exists() {
                if let Some(parent) = Path::new(&db_path).parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(&legacy_db, &db_path).with_context(|| {
                    format!("迁移旧数据库失败: {} -> {}", legacy_db.display(), db_path)
                })?;
                println!("[+] 已将旧数据库迁移到 {}", db_path);
            }
        }
    }

    let cert_path = utils::resolve_from_exe(&cfg.ssl.certificate_file)
        .to_string_lossy()
        .into_owned();
    let key_path = utils::resolve_from_exe(&cfg.ssl.private_key_file)
        .to_string_lossy()
        .into_owned();
    let address = format!("{}:{}", cfg.server.host, cfg.server.port);

    Ok(Prepared {
        config: cfg,
        loaded,
        db_path,
        init_sql_path,
        cert_path,
        key_path,
        address,
        user_key_hex,
    })
}

/// 绑定端口并装配状态；绑定失败会直接返回错误（例如端口被占用）。
pub async fn bind(prepared: Prepared) -> Result<ServerHandle> {
    let Prepared {
        config: cfg,
        loaded: _loaded,
        db_path,
        init_sql_path,
        cert_path,
        key_path,
        address,
        user_key_hex,
    } = prepared;

    let db_conn = db::open_db(&db_path)?;
    db::initialize_db(&db_conn, &init_sql_path)?;

    let db = Arc::new(tokio::sync::Mutex::new(db_conn));
    let session_store = Arc::new(SessionStore::new(db.clone(), cfg.session.clone()));
    let state = AppState {
        db,
        db_path: db_path.clone(),
        init_sql_path,
        cfg: Arc::new(tokio::sync::RwLock::new(cfg.clone())),
        session_store: session_store.clone(),
        rate: Arc::new(RateLimiter::new()),
        tmp_key: Arc::new(tokio::sync::RwLock::new(zeroize::Zeroizing::new(Vec::new()))),
        user_key: Arc::new(tokio::sync::RwLock::new(zeroize::Zeroizing::new(
            user_key_hex,
        ))),
        tmp_cfg: Arc::new(tokio::sync::RwLock::new(TmpCfg {
            system_name: "密码管理系统".into(),
            timeout: cfg.session.max_age,
            weather_api_key: String::new(),
        })),
        mail: Arc::new(tokio::sync::RwLock::new(Default::default())),
        whitelist: Arc::new(tokio::sync::RwLock::new(Default::default())),
        login_status: Arc::new(tokio::sync::Mutex::new(Default::default())),
    };

    let cleanup_store = session_store.clone();
    let cleanup_interval = cfg.session.cleanup_expired_sessions_time;
    tokio::spawn(async move { cleanup_store.cleanup_loop(cleanup_interval).await });

    // 与 Go 版一致：每分钟清理一次超过 1 分钟未使用的限流记录
    let rate_limiter = state.rate.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            rate_limiter.cleanup_idle(std::time::Duration::from_secs(60));
        }
    });

    // 先绑定端口，端口冲突能立即暴露给调用方
    let listener = TcpListener::bind(&address)
        .await
        .with_context(|| format!("监听失败: {}", address))?;
    // 证书在这里先校验一次，路径错误时可以直接反馈到界面，而不是等到首个连接
    build_tls_config(&cert_path, &key_path)?;

    let stats = Arc::new(ServerStats::default());
    if let Ok(mut guard) = stats.started_at.lock() {
        *guard = Some(Instant::now());
    }

    Ok(ServerHandle {
        address,
        cfg: Arc::new(cfg),
        stats,
        stop: Arc::new(Notify::new()),
        stopped: Arc::new(AtomicBool::new(false)),
        state,
        listener: Arc::new(tokio::sync::Mutex::new(Some(listener))),
        cert_path: Arc::new(cert_path),
        key_path: Arc::new(key_path),
    })
}

/// 真正跑起监听循环，直到 [`ServerHandle::stop`] 被调用。
pub async fn serve(handle: ServerHandle) -> Result<()> {
    let tls_config = build_tls_config(&handle.cert_path, &handle.key_path)?;
    let tls_acceptor = TlsAcceptor::from(Arc::new(tls_config));
    let app = build_router(handle.state.clone());

    let listener = handle
        .listener
        .lock()
        .await
        .take()
        .ok_or_else(|| anyhow!("监听器已被使用"))?;

    // 启动日志统一由调用方（runtime / headless）打印，这里不重复输出
    let stop = handle.stop.clone();
    let stats = handle.stats.clone();

    loop {
        let (stream, peer) = tokio::select! {
            biased;
            _ = stop.notified() => {
                println!("[-] 收到停止信号，正在关闭监听：{}", handle.address);
                break;
            }
            accepted = listener.accept() => match accepted {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[-] 接受连接失败: {}", e);
                    continue;
                }
            },
        };

        let acceptor = tls_acceptor.clone();
        let router = app.clone();
        let stats = stats.clone();
        tokio::spawn(async move {
            stats.connections.fetch_add(1, Ordering::Relaxed);
            let (proxy_stream, source_ip) = match ProxyStream::accept(stream, peer).await {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[-] PROXY protocol 解析失败: {}", e);
                    return;
                }
            };
            let tls_stream = match acceptor.accept(proxy_stream).await {
                Ok(v) => v,
                Err(e) => {
                    stats.tls_failures.fetch_add(1, Ordering::Relaxed);
                    eprintln!("[-] TLS 握手失败: {}", e);
                    return;
                }
            };
            let service = service_fn(move |req: Request<Incoming>| {
                let mut router = router.clone();
                let mut req = req.map(Body::new);
                req.extensions_mut().insert(ClientIp(source_ip));
                async move { router.call(req).await }
            });
            if let Err(e) = http1::Builder::new()
                .serve_connection(TokioIo::new(tls_stream), service)
                .await
            {
                eprintln!("[-] 请求处理失败: {}", e);
            }
        });
    }

    Ok(())
}

/// 兼容旧调用：一次性完成「装配 + 监听」直到停止。
pub async fn run(prepared: Prepared) -> Result<ServerHandle> {
    let handle = bind(prepared).await?;
    let running = handle.clone();
    tokio::spawn(async move {
        if let Err(e) = serve(running).await {
            eprintln!("[-] 服务异常退出: {}", e);
        }
    });
    Ok(handle)
}

/// 便于界面展示数据库文件名。
pub fn display_name(path: &str) -> PathBuf {
    Path::new(path)
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(path))
}
