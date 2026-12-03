//! 配置加载与运行时参数覆盖。
//!
//! 优先级（高 → 低）：
//! 1. 命令行参数（仅对本次进程生效，绝不写回配置文件）
//! 2. 配置文件（默认 `<exe 目录>/conf/sysConf.toml`，可用 `-config` 指定）
//! 3. 内置默认值（[`Config::default`]）
//!
//! 因此「传参就用传参的值，其余字段继续走配置文件；不传参则全量使用配置文件」。

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub cors: CorsConfig,
    pub database: DatabaseConfig,
    pub ssl: SslConfig,
    pub session: SessionConfig,
    #[serde(rename = "userKey")]
    pub user_key: UserKeyConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub read_timeout: u64,
    pub write_timeout: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct CorsConfig {
    pub allowed_origins: Vec<String>,
    pub allowed_methods: Vec<String>,
    pub allowed_headers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    #[serde(rename = "type")]
    pub db_type: String,
    pub sqlite: SqliteConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SqliteConfig {
    #[serde(rename = "sqliteDbPath")]
    pub sqlite_db_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SslConfig {
    #[serde(rename = "certificate_file")]
    pub certificate_file: String,
    #[serde(rename = "private_key_file")]
    pub private_key_file: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SessionConfig {
    pub domain: String,
    pub path: String,
    #[serde(rename = "max_age")]
    pub max_age: i64,
    pub secure: bool,
    #[serde(rename = "http_only")]
    pub http_only: bool,
    #[serde(rename = "same_site")]
    pub same_site: String,
    #[serde(rename = "cleanup_expired_sessions_time")]
    pub cleanup_expired_sessions_time: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UserKeyConfig {
    #[serde(rename = "aesKeyBase64")]
    pub aes_key_base64: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server: ServerConfig::default(),
            cors: CorsConfig::default(),
            database: DatabaseConfig::default(),
            ssl: SslConfig::default(),
            session: SessionConfig::default(),
            user_key: UserKeyConfig::default(),
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".into(),
            port: 8444,
            read_timeout: 30,
            write_timeout: 30,
        }
    }
}

impl Default for CorsConfig {
    fn default() -> Self {
        Self {
            allowed_origins: Vec::new(),
            allowed_methods: vec!["GET".into(), "POST".into()],
            allowed_headers: vec![
                "Authorization".into(),
                "Content-Type".into(),
                "X-Requested-With".into(),
                "X-Forwarded-For".into(),
            ],
        }
    }
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            db_type: "sqlite".into(),
            sqlite: SqliteConfig::default(),
        }
    }
}

impl Default for SqliteConfig {
    fn default() -> Self {
        Self {
            sqlite_db_path: "./db/passwdManage.db".into(),
        }
    }
}

impl Default for SslConfig {
    fn default() -> Self {
        Self {
            certificate_file: "./crt/server.crt".into(),
            private_key_file: "./crt/server.key".into(),
        }
    }
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            domain: String::new(),
            path: "/".into(),
            max_age: 1200,
            secure: true,
            http_only: true,
            same_site: "None".into(),
            cleanup_expired_sessions_time: 10,
        }
    }
}

impl Default for UserKeyConfig {
    fn default() -> Self {
        Self {
            aes_key_base64: String::new(),
        }
    }
}

/// 一项配置最终取自哪里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// 命令行参数
    Cli,
    /// 配置文件
    File,
    /// 内置默认值（配置文件缺失该字段）
    Default,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Origin::Cli => "命令行参数",
            Origin::File => "配置文件",
            Origin::Default => "内置默认值",
        };
        f.write_str(text)
    }
}

/// 配置文件中实际出现过的键路径集合，用于区分「文件显式配置」与「默认值」。
#[derive(Debug, Clone, Default)]
pub struct ConfigKeys {
    keys: BTreeMap<String, Origin>,
}

impl ConfigKeys {
    fn from_toml(text: &str) -> Self {
        let value: toml::Value = match toml::from_str(text) {
            Ok(v) => v,
            Err(_) => return Self::default(),
        };
        let mut keys = BTreeMap::new();
        collect_keys(&value, String::new(), &mut keys);
        Self { keys }
    }

    fn mark_cli(&mut self, path: &str, overridden: bool) {
        if overridden {
            self.keys.insert(path.to_string(), Origin::Cli);
        }
    }

    /// 查询某个配置项的来源；文件与命令行都没有时视为默认值。
    pub fn origin(&self, path: &str) -> Origin {
        self.keys.get(path).copied().unwrap_or(Origin::Default)
    }

    /// 关键配置项的最终来源，用于面板直接展示「这条配置从哪来」。
    pub fn principal_origins(&self) -> Vec<(String, Origin)> {
        const FIELDS: &[&str] = &[
            "server.host",
            "server.port",
            "database.sqlite.sqliteDbPath",
            "ssl.certificate_file",
            "ssl.private_key_file",
            "session.max_age",
        ];
        FIELDS
            .iter()
            .map(|path| ((*path).to_string(), self.origin(path)))
            .collect()
    }

    /// 按插入顺序输出（用于面板展示），只返回存在记录的项。
    pub fn iter(&self) -> impl Iterator<Item = (&str, Origin)> {
        self.keys.iter().map(|(k, v)| (k.as_str(), *v))
    }
}

fn collect_keys(value: &toml::Value, prefix: String, out: &mut BTreeMap<String, Origin>) {
    match value {
        toml::Value::Table(table) => {
            for (key, child) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{}.{}", prefix, key)
                };
                match child {
                    toml::Value::Table(_) => collect_keys(child, path, out),
                    _ => {
                        out.insert(path, Origin::File);
                    }
                }
            }
        }
        _ => {
            if !prefix.is_empty() {
                out.insert(prefix, Origin::File);
            }
        }
    }
}

pub fn read_config_text(path: &Path) -> Result<String> {
    if !path.exists() {
        return Ok(String::new());
    }
    fs::read_to_string(path).with_context(|| format!("读取配置文件失败: {}", path.display()))
}

/// 加载结果：合并后的配置 + 键来源信息 + 实际使用的配置文件路径。
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    pub config: Config,
    pub keys: ConfigKeys,
    pub path: PathBuf,
    pub file_found: bool,
}

/// 默认配置文件路径：随 exe 走。
pub fn default_config_path() -> PathBuf {
    crate::utils::exe_dir().join("conf/sysConf.toml")
}

/// 解析配置文件路径：`-config` 显式指定时按原语义（相对当前工作目录）处理。
pub fn resolve_config_path(cli: Option<&str>) -> PathBuf {
    match cli.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => default_config_path(),
    }
}

/// 读取配置文件，再用命令行覆盖项逐字段合并。
pub fn load_with_overrides(path: PathBuf, overrides: &CliOverrides) -> Result<LoadedConfig> {
    let file_found = path.exists();
    let text = if file_found {
        read_config_text(&path)?
    } else {
        String::new()
    };
    let mut config: Config = if text.trim().is_empty() {
        Config::default()
    } else {
        toml::from_str(&text).map_err(|e| anyhow!("解析配置文件失败: {}", e))?
    };
    let mut keys = ConfigKeys::from_toml(&text);

    if let Some(host) = overrides.host.as_deref() {
        config.server.host = host.to_string();
        keys.mark_cli("server.host", true);
    }
    if let Some(port) = overrides.port {
        config.server.port = port;
        keys.mark_cli("server.port", true);
    }
    if let Some(db) = overrides.db_path.as_deref() {
        config.database.sqlite.sqlite_db_path = db.to_string();
        keys.mark_cli("database.sqlite.sqliteDbPath", true);
    }
    if let Some(cert) = overrides.cert_file.as_deref() {
        config.ssl.certificate_file = cert.to_string();
        keys.mark_cli("ssl.certificate_file", true);
    }
    if let Some(key) = overrides.key_file.as_deref() {
        config.ssl.private_key_file = key.to_string();
        keys.mark_cli("ssl.private_key_file", true);
    }
    if let Some(origins) = overrides.allowed_origins.as_deref() {
        config.cors.allowed_origins = origins.to_vec();
        keys.mark_cli("cors.allowed_origins", true);
    }
    if let Some(max_age) = overrides.session_max_age {
        config.session.max_age = max_age;
        keys.mark_cli("session.max_age", true);
    }
    if let Some(domain) = overrides.session_domain.as_deref() {
        config.session.domain = domain.to_string();
        keys.mark_cli("session.domain", true);
    }

    Ok(LoadedConfig {
        config,
        keys,
        path,
        file_found,
    })
}

/// 命令行传入的覆盖项；`None` 表示该字段未在命令行出现。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliOverrides {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub db_path: Option<String>,
    pub cert_file: Option<String>,
    pub key_file: Option<String>,
    pub allowed_origins: Option<Vec<String>>,
    pub session_max_age: Option<i64>,
    pub session_domain: Option<String>,
}

impl CliOverrides {
    /// 是否存在任意覆盖项（用于界面提示「当前为运行时覆盖」）。
    pub fn any(&self) -> bool {
        self.host.is_some()
            || self.port.is_some()
            || self.db_path.is_some()
            || self.cert_file.is_some()
            || self.key_file.is_some()
            || self.allowed_origins.is_some()
            || self.session_max_age.is_some()
            || self.session_domain.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_overrides_win_and_file_keeps_rest() {
        let dir = std::env::temp_dir().join(format!("pwdm-cfg-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sysConf.toml");
        fs::write(
            &path,
            r#"
[server]
host = "file-host"
port = 9999

[ssl]
certificate_file = "./file.crt"
private_key_file = "./file.key"
"#,
        )
        .unwrap();

        let overrides = CliOverrides {
            host: Some("cli-host".into()),
            port: Some(1234),
            ..Default::default()
        };
        let loaded = load_with_overrides(path.clone(), &overrides).unwrap();
        assert_eq!(loaded.config.server.host, "cli-host");
        assert_eq!(loaded.config.server.port, 1234);
        // 未在命令行出现的字段继续用配置文件
        assert_eq!(loaded.config.ssl.certificate_file, "./file.crt");
        assert_eq!(loaded.keys.origin("server.host"), Origin::Cli);
        assert_eq!(loaded.keys.origin("ssl.certificate_file"), Origin::File);
        assert_eq!(loaded.keys.origin("session.max_age"), Origin::Default);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn no_cli_means_full_file() {
        let dir = std::env::temp_dir().join(format!("pwdm-cfg-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sysConf.toml");
        fs::write(&path, "[server]\nhost = \"1.2.3.4\"\nport = 8080\n").unwrap();
        let loaded = load_with_overrides(path, &CliOverrides::default()).unwrap();
        assert_eq!(loaded.config.server.host, "1.2.3.4");
        assert_eq!(loaded.config.server.port, 8080);
        assert!(!CliOverrides::default().any());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_falls_back_to_defaults() {
        let path = std::env::temp_dir().join("pwdm-cfg-does-not-exist.toml");
        let loaded = load_with_overrides(path, &CliOverrides::default()).unwrap();
        assert!(!loaded.file_found);
        assert_eq!(loaded.config.server.port, 8444);
    }
}
