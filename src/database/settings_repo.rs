//! 用户设置持久化（key-value）。
//! 存储在 SQLite 的 user_settings 表中。
//! 用于保存：透明度、面板显示偏好、热键状态等。

use super::sqlite_sys::{self, Connection};

/// 获取/设置字符串设置
pub fn get_setting(conn: &Connection, key: &str) -> Result<String, String> {
    let rows = conn.query("SELECT value FROM user_settings WHERE key = ?", &[key.into()])?;
    match rows.first() {
        Some(row) => Ok(sqlite_sys::as_string(&row[0]).unwrap_or_default()),
        None => Err(format!("未找到设置: {key}")),
    }
}

/// 设置字符串值
pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO user_settings(key, value) VALUES (?1, ?2)",
        &[key.into(), value.into()],
    )
    .map(|_| ())
    .map_err(|e| format!("写入设置失败: {e}"))
}

/// 获取布尔设置
pub fn get_bool_setting(conn: &Connection, key: &str, default: bool) -> bool {
    match get_setting(conn, key) {
        Ok(v) => v.to_lowercase() == "true",
        Err(_) => default,
    }
}

/// 设置布尔值
pub fn set_bool_setting(conn: &Connection, key: &str, value: bool) -> Result<(), String> {
    set_setting(conn, key, if value { "true" } else { "false" })
}

/// 获取浮点数设置
pub fn get_f32_setting(conn: &Connection, key: &str, default: f32) -> f32 {
    match get_setting(conn, key) {
        Ok(v) => v.parse().unwrap_or(default),
        Err(_) => default,
    }
}

/// 设置浮点数
pub fn set_f32_setting(conn: &Connection, key: &str, value: f32) -> Result<(), String> {
    set_setting(conn, key, &value.to_string())
}
