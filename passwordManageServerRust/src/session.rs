use anyhow::{anyhow, Context, Result};
use axum::http::header::{HeaderMap, HeaderValue, COOKIE, SET_COOKIE};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::config::SessionConfig;
use crate::db::DbConn;

pub struct SessionStore {
    pub db: Arc<tokio::sync::Mutex<DbConn>>,
    pub config: Arc<RwLock<SessionConfig>>,
}

impl SessionStore {
    pub fn new(db: Arc<tokio::sync::Mutex<DbConn>>, config: SessionConfig) -> Self {
        Self {
            db,
            config: Arc::new(RwLock::new(config)),
        }
    }

    async fn max_age(&self) -> i64 {
        self.config.read().await.max_age
    }

    fn now_rfc3339() -> String {
        Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
    }

    fn expires_at_rfc3339(seconds: i64) -> String {
        (Utc::now() + chrono::Duration::seconds(seconds))
            .to_rfc3339_opts(SecondsFormat::Nanos, true)
    }

    fn parse_expiry(s: &str) -> Result<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(s)
            .map(|d| d.with_timezone(&Utc))
            .map_err(|e| anyhow!("解析会话过期时间失败: {}", e))
    }

    pub async fn create(&self, username: &str) -> Result<String> {
        let id = Uuid::new_v4().to_string();
        let data = json!({
            "username": username,
            "loginTime": Self::now_rfc3339(),
        })
        .to_string();
        let expires = Self::expires_at_rfc3339(self.max_age().await);
        let db = self.db.lock().await;
        db.execute(
            "INSERT INTO sessions (id, data, expires_at) VALUES (?1,?2,?3)",
            params![id, data.as_bytes(), expires],
        )
        .context("创建会话失败")?;
        drop(db);
        Ok(id)
    }

    pub async fn get_info(&self, id: &str) -> Result<Option<Value>> {
        let db = self.db.lock().await;
        let raw: Option<Vec<u8>> = db
            .query_row("SELECT data FROM sessions WHERE id=?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        match raw {
            Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            None => Ok(None),
        }
    }

    pub async fn is_valid(&self, id: &str) -> Result<bool> {
        let db = self.db.lock().await;
        let expires: Option<String> = db
            .query_row(
                "SELECT expires_at FROM sessions WHERE id=?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(expires) = expires else {
            return Ok(false);
        };
        match Self::parse_expiry(&expires) {
            Ok(t) if t > Utc::now() => Ok(true),
            _ => {
                db.execute("DELETE FROM sessions WHERE id=?1", params![id])?;
                Ok(false)
            }
        }
    }

    pub async fn renew(&self, id: &str) -> Result<()> {
        if !self.is_valid(id).await? {
            return Err(anyhow!("会话过期"));
        }
        let db = self.db.lock().await;
        let data: Vec<u8> = db.query_row(
            "SELECT data FROM sessions WHERE id=?1",
            params![id],
            |r| r.get(0),
        )?;
        let expires = Self::expires_at_rfc3339(self.max_age().await);
        db.execute(
            "UPDATE sessions SET data=?1, expires_at=?2 WHERE id=?3",
            params![data, expires, id],
        )?;
        Ok(())
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        let db = self.db.lock().await;
        db.execute("DELETE FROM sessions WHERE id=?1", params![id])?;
        Ok(())
    }

    pub async fn set_max_age(&self, max_age: i64) {
        self.config.write().await.max_age = max_age;
    }

    pub async fn cleanup_loop(&self, interval_secs: u64) {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(interval_secs.max(1)));
        loop {
            ticker.tick().await;
            let now = Self::now_rfc3339();
            let db = self.db.lock().await;
            let _ = db.execute(
                "DELETE FROM sessions WHERE expires_at < ?1",
                params![now],
            );
        }
    }
}

pub fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    for value in headers.get_all(COOKIE).iter() {
        let Ok(text) = value.to_str() else { continue };
        for part in text.split(';') {
            let mut kv = part.splitn(2, '=');
            let Some(k) = kv.next() else { continue };
            let k = k.trim();
            let v = kv.next().unwrap_or("").trim();
            if k == name {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn same_site_attr(config: &SessionConfig) -> String {
    // 与 Go 版 LoadConfig 的映射保持一致：仅 None/Lax/Strict 三种取值生效
    match config.same_site.as_str() {
        "None" | "Lax" | "Strict" => format!("; SameSite={}", config.same_site),
        _ => String::new(),
    }
}

pub fn session_cookie(config: &SessionConfig, id: &str) -> HeaderValue {
    let mut value = format!("sessionId={}; Path=/; HttpOnly", id);
    // gorilla/sessions 中 MaxAge == 0 表示会话级 Cookie（不输出 Max-Age）
    if config.max_age != 0 {
        value.push_str(&format!("; Max-Age={}", config.max_age));
    }
    if config.secure {
        value.push_str("; Secure");
    }
    value.push_str(&same_site_attr(config));
    HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("sessionId="))
}

/// 对应 Go 版 `http.Cookie{Name:"sessionId", Value:"", Path:"/", MaxAge:-1}`
/// （登录 TOTP 分支、白名单拦截、登出均使用该形式）
pub fn delete_cookie(_config: &SessionConfig) -> HeaderValue {
    HeaderValue::from_static("sessionId=; Path=/; Max-Age=0")
}

/// 对应 Go 版 verifyTotp 未认证时下发的过期 Cookie：
/// `http.Cookie{Name:"sessionId", Value:"", Path:"/", HttpOnly:true, Expires:time.Unix(0,0)}`
pub fn expire_cookie() -> HeaderValue {
    HeaderValue::from_static(
        "sessionId=; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly",
    )
}

pub fn set_cookie(headers: &mut HeaderMap, value: HeaderValue) {
    headers.append(SET_COOKIE, value);
}
