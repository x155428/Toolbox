//! 数据库 Schema 定义与初始化。
//!
//! 只维护当前最新结构：旧版本数据库不再逐级迁移，代码也只读写这里声明的列。
//! 版本号仍写入 PRAGMA user_version，用于判断是否需要建表。

use super::sqlite_sys::Connection;

/// 当前 schema 版本号。
pub const SCHEMA_VERSION: i64 = 9;

/// 建表 SQL。
pub const SCHEMA_SQL: &str = r#"
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS catalog_node (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    parent_id INTEGER REFERENCES catalog_node(id)
        ON DELETE CASCADE,
    name TEXT NOT NULL,
    icon TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_catalog_parent
ON catalog_node(parent_id, sort_order);

CREATE TABLE IF NOT EXISTS resource (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    type TEXT NOT NULL
        CHECK(type IN ('folder', 'file', 'app', 'shortcut', 'url')),
    identity_key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    path TEXT,
    url TEXT,
    target_path TEXT,
    launch_args TEXT,
    working_dir TEXT,
    icon_cache_key TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    last_opened_at INTEGER,
    open_count INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_resource_type
ON resource(type);

CREATE TABLE IF NOT EXISTS resource_entry (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    catalog_id INTEGER NOT NULL
        REFERENCES catalog_node(id) ON DELETE CASCADE,
    resource_id INTEGER NOT NULL
        REFERENCES resource(id) ON DELETE RESTRICT,
    display_name TEXT,
    icon_override TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE(catalog_id, resource_id)
);

CREATE INDEX IF NOT EXISTS idx_entry_catalog
ON resource_entry(catalog_id, sort_order);

CREATE INDEX IF NOT EXISTS idx_entry_resource
ON resource_entry(resource_id);

CREATE TABLE IF NOT EXISTS user_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_settings_key
ON user_settings(key);

CREATE TABLE IF NOT EXISTS note (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_note_order
ON note(pinned DESC, sort_order, updated_at DESC);

CREATE TABLE IF NOT EXISTS note_record (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    note_id INTEGER NOT NULL REFERENCES note(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    reminder_at INTEGER NOT NULL DEFAULT 0,
    reminder_level TEXT NOT NULL DEFAULT 'normal',
    pinned_screen INTEGER NOT NULL DEFAULT 0,
    reminder_channels INTEGER NOT NULL DEFAULT 1,
    reminder_repeat_kind TEXT NOT NULL DEFAULT 'times',
    reminder_count INTEGER NOT NULL DEFAULT 1,
    reminder_interval_value INTEGER NOT NULL DEFAULT 0,
    reminder_interval_unit TEXT NOT NULL DEFAULT 'minute',
    reminder_weekdays INTEGER NOT NULL DEFAULT 0,
    reminder_fired INTEGER NOT NULL DEFAULT 0,
    reminder_email_to TEXT,
    reminder_email_subject TEXT,
    reminder_email_body TEXT,
    reminder_enabled INTEGER NOT NULL DEFAULT 1,
    UNIQUE(note_id, title)
);

CREATE INDEX IF NOT EXISTS idx_note_record_note
ON note_record(note_id, sort_order);
"#;

// @Description: 读取 user_version
pub fn read_user_version(conn: &Connection) -> Result<i64, String> {
    let rows = conn.query("PRAGMA user_version", &[])?;
    Ok(rows.first().and_then(|r| super::sqlite_sys::as_i64(&r[0])).unwrap_or(0))
}

// @Description: 写入 user_version
pub fn write_user_version(conn: &Connection, version: i64) -> Result<(), String> {
    conn.exec_batch(&format!("PRAGMA user_version = {version}"))
}

// @Description: 执行建表 SQL 并设置版本号
pub fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.exec_batch(SCHEMA_SQL)?;
    write_user_version(conn, SCHEMA_VERSION)?;
    Ok(())
}

// @Description: 保证库结构为最新版本（不做旧版本逐级迁移）
pub fn ensure_schema(conn: &Connection) -> Result<(), String> {
    if read_user_version(conn)? < SCHEMA_VERSION {
        init_schema(conn)?;
    }
    Ok(())
}
