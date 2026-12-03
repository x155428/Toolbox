//! 配置回写。
//!
//! 面板中「固化」直接把界面当前值写盘，不生成备份。
//! 写盘采用「先写临时文件 + 校验可解析 + 原子替换」的流程，
//! 避免写坏配置导致下次启动失败。

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use toml::{Table, Value};

use crate::config::Config;

fn set_str(table: &mut Table, key: &str, value: &str) {
    table.insert(key.to_string(), Value::String(value.to_string()));
}

fn set_int(table: &mut Table, key: &str, value: i64) {
    table.insert(key.to_string(), Value::Integer(value));
}

fn set_bool(table: &mut Table, key: &str, value: bool) {
    table.insert(key.to_string(), Value::Boolean(value));
}

fn sub<'a>(root: &'a mut Table, name: &str) -> &'a mut Table {
    if !root.contains_key(name) {
        root.insert(name.to_string(), Value::Table(Table::new()));
    }
    root.get_mut(name)
        .and_then(Value::as_table_mut)
        .expect("刚刚插入的一定是 table")
}

fn sub_sub<'a>(root: &'a mut Table, parent: &str, name: &str) -> &'a mut Table {
    let parent = sub(root, parent);
    if !parent.contains_key(name) {
        parent.insert(name.to_string(), Value::Table(Table::new()));
    }
    parent
        .get_mut(name)
        .and_then(Value::as_table_mut)
        .expect("刚刚插入的一定是 table")
}

/// 把配置渲染成 TOML 文本（保留文件里原有的其它键）。
pub fn render(existing: &str, cfg: &Config) -> Result<String> {
    let mut root: Table = if existing.trim().is_empty() {
        Table::new()
    } else {
        toml::from_str(existing).context("解析现有配置文件失败")?
    };

    {
        let server = sub(&mut root, "server");
        set_str(server, "host", &cfg.server.host);
        set_int(server, "port", cfg.server.port as i64);
        set_int(server, "read_timeout", cfg.server.read_timeout as i64);
        set_int(server, "write_timeout", cfg.server.write_timeout as i64);
    }

    {
        let cors = sub(&mut root, "cors");
        cors.insert(
            "allowed_origins".into(),
            Value::Array(
                cfg.cors
                    .allowed_origins
                    .iter()
                    .map(|s| Value::String(s.clone()))
                    .collect(),
            ),
        );
        cors.insert(
            "allowed_methods".into(),
            Value::Array(
                cfg.cors
                    .allowed_methods
                    .iter()
                    .map(|s| Value::String(s.clone()))
                    .collect(),
            ),
        );
        cors.insert(
            "allowed_headers".into(),
            Value::Array(
                cfg.cors
                    .allowed_headers
                    .iter()
                    .map(|s| Value::String(s.clone()))
                    .collect(),
            ),
        );
    }

    {
        let database = sub(&mut root, "database");
        set_str(database, "type", &cfg.database.db_type);
        let sqlite = sub_sub(&mut root, "database", "sqlite");
        set_str(sqlite, "sqliteDbPath", &cfg.database.sqlite.sqlite_db_path);
    }

    {
        let ssl = sub(&mut root, "ssl");
        set_str(ssl, "certificate_file", &cfg.ssl.certificate_file);
        set_str(ssl, "private_key_file", &cfg.ssl.private_key_file);
    }

    {
        let session = sub(&mut root, "session");
        set_str(session, "domain", &cfg.session.domain);
        set_str(session, "path", &cfg.session.path);
        set_int(session, "max_age", cfg.session.max_age);
        set_bool(session, "secure", cfg.session.secure);
        set_bool(session, "http_only", cfg.session.http_only);
        set_str(session, "same_site", &cfg.session.same_site);
        set_int(
            session,
            "cleanup_expired_sessions_time",
            cfg.session.cleanup_expired_sessions_time as i64,
        );
    }

    {
        let user_key = sub(&mut root, "userKey");
        set_str(user_key, "aesKeyBase64", &cfg.user_key.aes_key_base64);
    }

    let rendered = toml::to_string_pretty(&Value::Table(root)).context("序列化配置失败")?;
    // 写盘前先自检：必须能被自己的解析器读回
    let parsed: Config = toml::from_str(&rendered).context("回写内容无法被解析，已取消保存")?;
    if parsed.server.port != cfg.server.port {
        return Err(anyhow!("回写内容校验失败（端口不一致），已取消保存"));
    }
    Ok(rendered)
}

/// 把配置写回磁盘。
pub fn save(path: &Path, cfg: &Config) -> Result<PathBuf> {
    let existing = if path.exists() {
        fs::read_to_string(path).with_context(|| format!("读取配置失败: {}", path.display()))?
    } else {
        String::new()
    };
    let rendered = render(&existing, cfg)?;

    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("配置文件路径非法: {}", path.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("创建目录失败: {}", parent.display()))?;

    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, rendered.as_bytes())
        .with_context(|| format!("写入临时文件失败: {}", tmp.display()))?;

    fs::rename(&tmp, path).with_context(|| format!("替换配置文件失败: {}", path.display()))?;

    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_preserves_unknown_keys_and_updates_known() {
        let existing = r#"
[server]
host = "old-host"
port = 1

[logging]
level = "debug"
"#;
        let mut cfg = Config::default();
        cfg.server.host = "new-host".into();
        cfg.server.port = 8443;
        cfg.ssl.certificate_file = "./crt/a.crt".into();

        let out = render(existing, &cfg).unwrap();
        assert!(out.contains("new-host"));
        assert!(out.contains("8443"));
        assert!(out.contains("./crt/a.crt"));
        // 未知的 [logging] 段必须保留
        assert!(out.contains("[logging]"));
        assert!(out.contains("level = \"debug\""));
    }

    #[test]
    fn rendered_output_round_trips() {
        let cfg = Config::default();
        let out = render("", &cfg).unwrap();
        let parsed: Config = toml::from_str(&out).unwrap();
        assert_eq!(parsed.server.port, cfg.server.port);
        assert_eq!(parsed.ssl.private_key_file, cfg.ssl.private_key_file);
        assert_eq!(parsed.session.max_age, cfg.session.max_age);
    }

    #[test]
    fn save_overwrites_without_backup_and_keeps_parseable() {
        let dir = std::env::temp_dir().join(format!("pwdm-save-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sysConf.toml");
        fs::write(&path, "[server]\nhost = \"a\"\nport = 1\n").unwrap();

        let mut cfg = Config::default();
        cfg.server.host = "b".into();
        cfg.server.port = 9999;
        let saved = save(&path, &cfg).unwrap();
        assert_eq!(saved, path);

        let text = fs::read_to_string(&path).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.server.host, "b");
        assert_eq!(parsed.server.port, 9999);
        // 不生成备份，也不残留临时文件
        assert!(!path.with_extension("toml.bak").exists());
        assert!(!path.with_extension("toml.tmp").exists());
        fs::remove_dir_all(&dir).ok();
    }
}
