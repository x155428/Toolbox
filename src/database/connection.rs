//! 数据库连接管理。
//!
//! 路径计算 → 确保父目录存在 → 打开连接 → 执行迁移。

use std::path::{Path, PathBuf};

use super::schema::ensure_schema;
use super::sqlite_sys::{self, Connection};

/// 默认数据库文件名。
pub const DB_FILE_NAME: &str = "workspace.db";

// @Description: 计算数据库文件的绝对路径（向上追溯跳过 target/debug 等构建目录）
pub fn db_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut d = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    for _ in 0..6 {
        if d.join("db").is_dir() {
            break;
        }
        let name = d.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if matches!(name, "target" | "debug" | "release") {
            if let Some(parent) = d.parent() {
                d = parent.to_path_buf();
            } else { break; }
            continue;
        }
        if let Some(parent) = d.parent() {
            d = parent.to_path_buf();
        } else { break; }
    }
    d.join("db").join(DB_FILE_NAME)
}

// @Description: 检查数据库文件是否存在
pub fn db_exists() -> bool {
    db_path().is_file()
}

// @Description: 确保数据库父目录存在，不存在则递归创建
pub fn ensure_db_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录失败 {}: {}", parent.display(), e))?;
        }
    }
    Ok(())
}

// @Description: 打开数据库连接（自动启用 WAL + foreign_keys）
pub fn open_connection(path: &Path) -> Result<Connection, String> {
    let conn = sqlite_sys::open(path)?;
    conn.exec_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
    Ok(conn)
}

// @Description: 完整初始化流程：确保目录 → 打开连接 → 校验结构
pub fn init_database() -> Result<Connection, String> {
    let path = db_path();
    ensure_db_dir(&path)?;
    let conn = open_connection(&path)?;
    ensure_schema(&conn)?;
    Ok(conn)
}
