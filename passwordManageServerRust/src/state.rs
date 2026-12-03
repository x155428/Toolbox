use crate::config::Config;
use crate::db::DbConn;
use crate::models::{MailGlobalConfig, WhitelistConfig};
use crate::rate::RateLimiter;
use crate::session::SessionStore;
use anyhow::{anyhow, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{oneshot, Mutex, RwLock};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

#[derive(Debug, Clone, Serialize, Zeroize, ZeroizeOnDrop)]
pub struct TmpCfg {
    #[serde(rename = "systemName")]
    pub system_name: String,
    pub timeout: i64,
    #[serde(rename = "weatherApiKey")]
    pub weather_api_key: String,
}

pub struct LoginStatus {
    pub authed: Arc<AtomicBool>,
    stop: Option<oneshot::Sender<()>>,
}

impl LoginStatus {
    /// 仅停止超时清理定时器，保持“密码已认证”状态（对应 Go 版 verifyTotp 中的 close(StopClearCh)）
    fn cancel_timer(&mut self) {
        self.stop.take();
    }

    fn stop(&mut self) {
        self.authed.store(false, Ordering::SeqCst);
        self.cancel_timer();
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<DbConn>>,
    pub db_path: String,
    pub init_sql_path: String,
    pub cfg: Arc<RwLock<Config>>,
    pub session_store: Arc<SessionStore>,
    pub rate: Arc<RateLimiter>,
    pub tmp_key: Arc<RwLock<Zeroizing<Vec<u8>>>>,
    pub user_key: Arc<RwLock<Zeroizing<String>>>,
    pub tmp_cfg: Arc<RwLock<TmpCfg>>,
    pub mail: Arc<RwLock<MailGlobalConfig>>,
    pub whitelist: Arc<RwLock<WhitelistConfig>>,
    pub login_status: Arc<Mutex<HashMap<String, LoginStatus>>>,
}

impl AppState {
    pub async fn tmp_key(&self) -> Zeroizing<Vec<u8>> {
        self.tmp_key.read().await.clone()
    }

    pub async fn set_tmp_key(&self, key: Zeroizing<Vec<u8>>) {
        *self.tmp_key.write().await = key;
    }

    pub async fn user_key(&self) -> Zeroizing<String> {
        self.user_key.read().await.clone()
    }

    pub async fn set_user_key(&self, key: String) {
        *self.user_key.write().await = Zeroizing::new(key);
    }

    pub async fn clear_user_key(&self) {
        self.user_key.write().await.zeroize();
    }

    pub async fn user_key_bytes(&self) -> Result<Zeroizing<Vec<u8>>> {
        let hex_key = self.user_key().await;
        if hex_key.is_empty() {
            return Err(anyhow!("服务端密钥为空"));
        }
        let bytes = hex::decode(hex_key.as_str()).map_err(|e| anyhow!("用户密钥格式错误: {}", e))?;
        Ok(Zeroizing::new(bytes))
    }

    pub async fn session_config(&self) -> crate::config::SessionConfig {
        self.cfg.read().await.session.clone()
    }

    pub async fn set_session_max_age(&self, age: i64) {
        {
            let mut cfg = self.cfg.write().await;
            cfg.session.max_age = age;
            let mut tmp = self.tmp_cfg.write().await;
            tmp.timeout = age;
        }
        self.session_store.set_max_age(age).await;
    }

    /// 标记密码认证通过；`start_timer` 为真时启动 1 分钟自动清理（仅启用 TOTP 时）
    pub async fn mark_password_authed(&self, username: &str, start_timer: bool) {
        let (tx, rx) = oneshot::channel::<()>();
        {
            let mut map = self.login_status.lock().await;
            if let Some(old) = map.remove(username) {
                let mut old = old;
                old.stop();
            }
            map.insert(
                username.to_string(),
                LoginStatus {
                    authed: Arc::new(AtomicBool::new(true)),
                    stop: Some(tx),
                },
            );
        }
        if !start_timer {
            return;
        }
        let state = self.clone();
        let username = username.to_string();
        tokio::spawn(async move {
            tokio::select! {
                _ = rx => {}
                _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {
                    state.init_sync_user_config_cleanup(&username).await;
                }
            }
        });
    }

    pub async fn is_password_authed(&self, username: &str) -> bool {
        let map = self.login_status.lock().await;
        map.get(username)
            .map(|s| s.authed.load(Ordering::SeqCst))
            .unwrap_or(false)
    }

    /// 对应 Go 版 initSyncUserConfigCleanup：
    /// 只有当存在该用户的登录状态记录时，才清理登录状态、白名单与全局邮件配置
    pub async fn init_sync_user_config_cleanup(&self, username: &str) {
        let existed = {
            let mut map = self.login_status.lock().await;
            match map.remove(username) {
                Some(mut status) => {
                    status.stop();
                    true
                }
                None => false,
            }
        };
        if !existed {
            return;
        }
        *self.whitelist.write().await = Default::default();
        *self.mail.write().await = Default::default();
    }

    /// 对应 Go 版 verifyTotp 成功后 close(status.StopClearCh)：只停止定时器，保留认证状态
    pub async fn stop_login_timer(&self, username: &str) {
        let mut map = self.login_status.lock().await;
        if let Some(status) = map.get_mut(username) {
            status.cancel_timer();
        }
    }
}
