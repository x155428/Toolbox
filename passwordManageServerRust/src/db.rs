use anyhow::{anyhow, Context, Result};
use rusqlite::{params, params_from_iter, types::ValueRef, Connection, OptionalExtension, Row};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::models::{EncString, InputData, NullInt64, NullString, QueryData, TotpAllSet};

pub type DbConn = Connection;

pub fn open_db(path: &str) -> Result<Connection> {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let conn = Connection::open(path)
        .with_context(|| format!("打开数据库失败: {}", path))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

pub fn initialize_db(conn: &Connection, init_sql_path: &str) -> Result<()> {
    if Path::new(init_sql_path).exists() {
        let sql = fs::read_to_string(init_sql_path)?;
        conn.execute_batch(&sql)
            .context("执行数据库初始化脚本失败")?;
    }
    ensure_input_data(conn)?;
    ensure_sessions_table(conn)?;
    Ok(())
}

pub fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let sql = "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1";
    let count: i64 = conn.query_row(sql, params![table], |r| r.get(0))?;
    Ok(count > 0)
}

pub fn column_names(conn: &Connection, table: &str) -> Result<HashSet<String>> {
    let sql = format!("PRAGMA table_info('{}')", table.replace('\'', "''"));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    let mut out = HashSet::new();
    for row in rows {
        out.insert(row?.to_ascii_lowercase());
    }
    Ok(out)
}

pub fn ensure_columns(conn: &Connection, table: &str, definitions: &[&str]) -> Result<()> {
    if !table_exists(conn, table)? {
        return Ok(());
    }
    let existing = column_names(conn, table)?;
    for def in definitions {
        let name = def.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            || !name.chars().next().unwrap().is_ascii_alphabetic()
        {
            return Err(anyhow!("非法列名: {}", name));
        }
        if !existing.contains(&name) {
            conn.execute(&format!("ALTER TABLE {} ADD COLUMN {}", table, def), [])?;
        }
    }
    Ok(())
}

pub fn ensure_input_data(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "input_data")? {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS input_data (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                app_name TEXT,
                is_app_name_encrypted BOOLEAN,
                username TEXT,
                is_username_encrypted BOOLEAN,
                input_type TEXT,
                password TEXT,
                key_file TEXT,
                url TEXT,
                is_url_encrypted BOOLEAN,
                notes TEXT,
                is_notes_encrypted BOOLEAN,
                tags TEXT,
                is_tags_encrypted BOOLEAN,
                strength TEXT,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                chose_encrypt TEXT,
                key TEXT,
                count INTEGER
            );",
        )?;
    }
    ensure_columns(
        conn,
        "input_data",
        &[
            "strength TEXT",
            "created_at DATETIME DEFAULT CURRENT_TIMESTAMP",
            "updated_at DATETIME DEFAULT CURRENT_TIMESTAMP",
            "count INTEGER",
        ],
    )
}

pub fn ensure_sessions_table(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY,
            data BLOB NOT NULL,
            expires_at DATETIME NOT NULL
        );",
    )?;
    Ok(())
}

pub fn ensure_user_meta_table(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "userMeta_data")? {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS userMeta_data (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username TEXT UNIQUE,
                password_hash TEXT,
                public_key TEXT,
                nonce BLOB,
                ciphertext BLOB
            );",
        )?;
    }
    ensure_totp_columns(conn)?;
    ensure_avatar_columns(conn)?;
    ensure_columns(conn, "userMeta_data", &["alertMailSets BLOB"])
}

pub fn ensure_totp_columns(conn: &Connection) -> Result<()> {
    ensure_columns(
        conn,
        "userMeta_data",
        &[
            "totp_enabled INTEGER DEFAULT 0",
            "totp_secret TEXT",
            "totp_refresh_period INTEGER DEFAULT 30",
            "totp_digits INTEGER DEFAULT 6",
            "totp_app_name TEXT DEFAULT 'PasswordManager'",
            "totp_username TEXT",
            "totp_setup_status INTEGER DEFAULT 0",
        ],
    )
}

pub fn ensure_avatar_columns(conn: &Connection) -> Result<()> {
    ensure_columns(
        conn,
        "userMeta_data",
        &["avatar_path TEXT", "avatar_size INTEGER"],
    )
}

pub fn ensure_whitelist_table(conn: &Connection) -> Result<()> {
    if !table_exists(conn, "globalWhiteList")? {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS globalWhiteList (
                username TEXT,
                whitelist_enabled INTEGER,
                whitelist_ips TEXT,
                whitelist_action TEXT
            );",
        )?;
    }
    ensure_columns(
        conn,
        "globalWhiteList",
        &[
            "username TEXT",
            "whitelist_enabled INTEGER",
            "whitelist_ips TEXT",
            "whitelist_action TEXT",
        ],
    )
}

pub fn user_count(conn: &Connection) -> Result<i64> {
    ensure_user_meta_table(conn)?;
    let count = conn.query_row("SELECT COUNT(*) FROM userMeta_data", [], |r| r.get(0))?;
    Ok(count)
}

pub fn user_exists(conn: &Connection, username: &str) -> Result<bool> {
    ensure_user_meta_table(conn)?;
    let exists: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM userMeta_data WHERE username=?1)",
        params![username],
        |r| r.get(0),
    )?;
    Ok(exists != 0)
}

pub fn insert_user(
    conn: &Connection,
    username: &str,
    password_hash: &str,
    public_key: &str,
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<()> {
    ensure_user_meta_table(conn)?;
    conn.execute(
        "INSERT INTO userMeta_data (username,password_hash,public_key,nonce,ciphertext) VALUES (?1,?2,?3,?4,?5)",
        params![username, password_hash, public_key, nonce, ciphertext],
    )?;
    Ok(())
}

fn value_bytes(value: ValueRef<'_>) -> Vec<u8> {
    match value {
        ValueRef::Blob(b) => b.to_vec(),
        ValueRef::Text(t) => t.to_vec(),
        ValueRef::Integer(i) => i.to_string().into_bytes(),
        ValueRef::Real(f) => f.to_string().into_bytes(),
        ValueRef::Null => Vec::new(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct UserMeta {
    pub username: String,
    pub password_hash: String,
    pub public_key: String,
    pub nonce: Vec<u8>,
    pub ciphertext: Vec<u8>,
    pub avatar_path: Option<String>,
    pub avatar_size: Option<i64>,
}

pub fn get_user_meta(conn: &Connection, username: &str) -> Result<Option<UserMeta>> {
    ensure_user_meta_table(conn)?;
    let sql = "SELECT username, password_hash, public_key, nonce, ciphertext, avatar_path, avatar_size FROM userMeta_data WHERE username=?1";
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query(params![username])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    Ok(Some(UserMeta {
        username: row.get(0)?,
        password_hash: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        public_key: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        nonce: value_bytes(row.get_ref(3)?),
        ciphertext: value_bytes(row.get_ref(4)?),
        avatar_path: row.get(5)?,
        avatar_size: row.get(6)?,
    }))
}

pub fn get_password_hash(conn: &Connection, username: &str) -> Result<Option<String>> {
    ensure_user_meta_table(conn)?;
    conn.query_row(
        "SELECT password_hash FROM userMeta_data WHERE username=?1",
        params![username],
        |r| r.get::<_, Option<String>>(0),
    )
    .optional()
    .map(|v| v.flatten())
    .map_err(Into::into)
}

pub fn update_register_info(
    conn: &Connection,
    username: &str,
    password_hash: &str,
    public_key: &str,
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<()> {
    ensure_user_meta_table(conn)?;
    conn.execute(
        "UPDATE userMeta_data SET password_hash=?1, public_key=?2, nonce=?3, ciphertext=?4 WHERE username=?5",
        params![password_hash, public_key, nonce, ciphertext, username],
    )?;
    Ok(())
}

pub fn update_avatar(conn: &Connection, username: &str, path: &str, size: i64) -> Result<()> {
    ensure_avatar_columns(conn)?;
    conn.execute(
        "UPDATE userMeta_data SET avatar_path=?1, avatar_size=?2 WHERE username=?3",
        params![path, size, username],
    )?;
    Ok(())
}

fn get_bool(row: &Row<'_>, index: usize) -> rusqlite::Result<bool> {
    Ok(row.get::<_, Option<i64>>(index)?.unwrap_or(0) != 0)
}

fn get_i64(row: &Row<'_>, index: usize, default: i64) -> rusqlite::Result<i64> {
    Ok(row.get::<_, Option<i64>>(index)?.unwrap_or(default))
}

fn get_string(row: &Row<'_>, index: usize, default: &str) -> rusqlite::Result<String> {
    Ok(row
        .get::<_, Option<String>>(index)?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string()))
}

pub fn get_totp_all(conn: &Connection, username: &str) -> Result<Option<TotpAllSet>> {
    ensure_totp_columns(conn)?;
    let sql = "SELECT totp_secret, totp_refresh_period, totp_app_name, totp_username, totp_digits, totp_enabled, totp_setup_status FROM userMeta_data WHERE username=?1";
    conn.query_row(sql, params![username], |row| {
        Ok(TotpAllSet {
            secret_key: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
            refresh_period: get_i64(row, 1, 30)?,
            app_name: get_string(row, 2, "PasswordManager")?,
            username: get_string(row, 3, username)?,
            digits: get_i64(row, 4, 6)?,
            enabled: get_bool(row, 5)?,
            setup_status: get_bool(row, 6)?,
        })
    })
    .optional()
    .map_err(Into::into)
}

pub fn set_totp_enabled(conn: &Connection, username: &str, enabled: bool) -> Result<()> {
    ensure_totp_columns(conn)?;
    conn.execute(
        "UPDATE userMeta_data SET totp_enabled=?1 WHERE username=?2",
        params![if enabled { 1 } else { 0 }, username],
    )?;
    Ok(())
}

pub fn set_totp_settings(
    conn: &Connection,
    username: &str,
    secret: &str,
    period: i64,
    digits: i64,
    app_name: &str,
    totp_username: &str,
    setup_status: bool,
) -> Result<()> {
    ensure_totp_columns(conn)?;
    conn.execute(
        "UPDATE userMeta_data SET totp_enabled=1, totp_secret=?1, totp_refresh_period=?2, totp_digits=?3, totp_app_name=?4, totp_setup_status=?5, totp_username=?6 WHERE username=?7",
        params![
            secret,
            period,
            digits,
            app_name,
            if setup_status { 1 } else { 0 },
            totp_username,
            username
        ],
    )?;
    Ok(())
}

pub fn set_totp_setup_status(conn: &Connection, username: &str, status: bool) -> Result<()> {
    ensure_totp_columns(conn)?;
    conn.execute(
        "UPDATE userMeta_data SET totp_setup_status=?1 WHERE username=?2",
        params![if status { 1 } else { 0 }, username],
    )?;
    Ok(())
}

pub fn get_totp_verify_params(conn: &Connection, username: &str) -> Result<Option<(String, i64, i64)>> {
    ensure_totp_columns(conn)?;
    conn.query_row(
        "SELECT totp_secret, totp_refresh_period, totp_digits FROM userMeta_data WHERE username=?1",
        params![username],
        |row| {
            Ok((
                row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                get_i64(row, 1, 30)?,
                get_i64(row, 2, 6)?,
            ))
        },
    )
    .optional()
    .map_err(Into::into)
}

pub fn totp_is_active(conn: &Connection, username: &str) -> Result<bool> {
    ensure_totp_columns(conn)?;
    let sql = "SELECT totp_enabled, totp_setup_status FROM userMeta_data WHERE username=?1";
    conn.query_row(sql, params![username], |row| {
        Ok(get_bool(row, 0)? && get_bool(row, 1)?)
    })
    .optional()
    .map(|v| v.unwrap_or(false))
    .map_err(Into::into)
}

pub fn get_mail_blob(conn: &Connection, username: &str) -> Result<Option<Vec<u8>>> {
    ensure_columns(conn, "userMeta_data", &["alertMailSets BLOB"])?;
    let value: Option<Option<Vec<u8>>> = conn
        .query_row(
            "SELECT alertMailSets FROM userMeta_data WHERE username=?1",
            params![username],
            |row| match row.get_ref(0)? {
                ValueRef::Null => Ok(None),
                v => Ok(Some(value_bytes(v))),
            },
        )
        .optional()?;
    Ok(value.flatten())
}

pub fn set_mail_blob(conn: &Connection, username: &str, data: &[u8]) -> Result<()> {
    ensure_columns(conn, "userMeta_data", &["alertMailSets BLOB"])?;
    conn.execute(
        "UPDATE userMeta_data SET alertMailSets=?1 WHERE username=?2",
        params![data, username],
    )?;
    Ok(())
}

pub fn get_whitelist(conn: &Connection, username: &str) -> Result<Option<(bool, String, String)>> {
    ensure_whitelist_table(conn)?;
    conn.query_row(
        "SELECT whitelist_enabled, whitelist_ips, whitelist_action FROM globalWhiteList WHERE username=?1",
        params![username],
        |row| {
            Ok((
                get_bool(row, 0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            ))
        },
    )
    .optional()
    .map_err(Into::into)
}

pub fn save_whitelist(
    conn: &Connection,
    username: &str,
    enabled: bool,
    ips: &str,
    action: &str,
) -> Result<()> {
    ensure_whitelist_table(conn)?;
    let exists: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM globalWhiteList WHERE username=?1)",
        params![username],
        |r| r.get(0),
    )?;
    if exists == 0 {
        conn.execute(
            "INSERT INTO globalWhiteList (username, whitelist_enabled, whitelist_ips, whitelist_action) VALUES (?1,?2,?3,?4)",
            params![username, if enabled { 1 } else { 0 }, ips, action],
        )?;
    } else {
        conn.execute(
            "UPDATE globalWhiteList SET whitelist_enabled=?1, whitelist_ips=?2, whitelist_action=?3 WHERE username=?4",
            params![if enabled { 1 } else { 0 }, ips, action, username],
        )?;
    }
    Ok(())
}

fn key_file_json(data: &Option<crate::models::KeyFile>) -> String {
    match data {
        Some(kf) => serde_json::to_string(kf).unwrap_or_else(|_| "null".to_string()),
        None => "null".to_string(),
    }
}

pub fn insert_record(conn: &Connection, data: &InputData) -> Result<()> {
    ensure_input_data(conn)?;
    conn.execute(
        "INSERT INTO input_data
         (app_name,is_app_name_encrypted,username,is_username_encrypted,input_type,password,key_file,url,is_url_encrypted,notes,is_notes_encrypted,tags,is_tags_encrypted,chose_encrypt,key)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
        params![
            data.app_name.db_value(),
            data.is_app_name_encrypted,
            data.username.db_value(),
            data.is_username_encrypted,
            data.input_type,
            data.password.db_value(),
            key_file_json(&data.key_file),
            data.url.db_value(),
            data.is_url_encrypted,
            data.notes.db_value(),
            data.is_notes_encrypted,
            data.tags.db_value(),
            data.is_tags_encrypted,
            data.chose_encrypt.db_value(),
            data.key.db_value(),
        ],
    )?;
    Ok(())
}

pub fn update_record(conn: &Connection, id: i64, data: &InputData) -> Result<()> {
    ensure_input_data(conn)?;
    conn.execute(
        "UPDATE input_data SET app_name=?1, is_app_name_encrypted=?2, username=?3, is_username_encrypted=?4,
         input_type=?5, password=?6, key_file=?7, url=?8, is_url_encrypted=?9, notes=?10,
         is_notes_encrypted=?11, tags=?12, is_tags_encrypted=?13, chose_encrypt=?14, key=?15
         WHERE id=?16",
        params![
            data.app_name.db_value(),
            data.is_app_name_encrypted,
            data.username.db_value(),
            data.is_username_encrypted,
            data.input_type,
            data.password.db_value(),
            key_file_json(&data.key_file),
            data.url.db_value(),
            data.is_url_encrypted,
            data.notes.db_value(),
            data.is_notes_encrypted,
            data.tags.db_value(),
            data.is_tags_encrypted,
            data.chose_encrypt.db_value(),
            data.key.db_value(),
            id,
        ],
    )?;
    Ok(())
}

pub fn batch_insert_records(conn: &Connection, records: &[InputData]) -> Result<()> {
    ensure_input_data(conn)?;
    let tx = conn.unchecked_transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO input_data
             (app_name,is_app_name_encrypted,username,is_username_encrypted,input_type,password,key_file,url,is_url_encrypted,notes,is_notes_encrypted,tags,is_tags_encrypted,chose_encrypt,key)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
        )?;
        for data in records {
            stmt.execute(params![
                data.app_name.db_value(),
                data.is_app_name_encrypted,
                data.username.db_value(),
                data.is_username_encrypted,
                data.input_type,
                data.password.db_value(),
                key_file_json(&data.key_file),
                data.url.db_value(),
                data.is_url_encrypted,
                data.notes.db_value(),
                data.is_notes_encrypted,
                data.tags.db_value(),
                data.is_tags_encrypted,
                data.chose_encrypt.db_value(),
                data.key.db_value(),
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn delete_records(conn: &Connection, ids: &[i64]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!("DELETE FROM input_data WHERE id IN ({})", placeholders);
    conn.execute(&sql, params_from_iter(ids.iter()))?;
    Ok(())
}

fn bool_from_db(row: &Row<'_>, index: usize) -> rusqlite::Result<bool> {
    Ok(row.get::<_, Option<i64>>(index)?.unwrap_or(0) != 0)
}

fn enc_from_db(row: &Row<'_>, index: usize) -> rusqlite::Result<EncString> {
    let v: Option<String> = row.get(index)?;
    Ok(EncString::from_db_opt(v.as_deref()))
}

#[derive(Debug, Clone, Default)]
pub struct RecordQuery {
    pub page: i64,
    pub page_size: i64,
    pub app_name: String,
    pub user_name: String,
    pub url: String,
    pub tags: Vec<String>,
}

pub fn query_records(conn: &Connection, q: &RecordQuery) -> Result<(Vec<QueryData>, i64)> {
    ensure_input_data(conn)?;
    let mut where_parts: Vec<String> = Vec::new();
    let mut params: Vec<rusqlite::types::Value> = Vec::new();

    if !q.app_name.is_empty() {
        where_parts.push("app_name LIKE ? AND is_app_name_encrypted = 0".into());
        params.push(format!("%{}%", q.app_name).into());
    }
    if !q.user_name.is_empty() {
        where_parts.push("username LIKE ? AND is_username_encrypted = 0".into());
        params.push(format!("%{}%", q.user_name).into());
    }
    if !q.url.is_empty() {
        where_parts.push("url LIKE ? AND is_url_encrypted = 0".into());
        params.push(format!("%{}%", q.url).into());
    }
    if !q.tags.is_empty() {
        let parts = vec!["tags LIKE ? AND is_tags_encrypted = 0"; q.tags.len()].join(" OR ");
        where_parts.push(format!("({})", parts));
        for tag in &q.tags {
            params.push(format!("%{}%", tag).into());
        }
    }
    let where_sql = if where_parts.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", where_parts.join(" AND "))
    };

    // 总数按同一过滤条件统计。
    // 注意：Go 版此处 countQuery 未拼 WHERE 却仍传入过滤参数，go-sqlite3 对 0 参数语句
    // 绑定多余参数会报 "column index out of range"，导致任何搜索都返回 500「查询失败！」。
    // 这里不再复刻该缺陷：带条件的查询正常返回过滤结果与过滤后的总数。
    let total: i64 = {
        let sql = format!("SELECT COUNT(*) FROM input_data{}", where_sql);
        conn.query_row(&sql, params_from_iter(params.iter()), |r| r.get(0))?
    };

    let offset = (q.page - 1) * q.page_size;
    let mut sql_params = params.clone();
    sql_params.push(q.page_size.into());
    sql_params.push(offset.into());
    let sql = format!(
        "SELECT id, app_name, is_app_name_encrypted, username, is_username_encrypted,
                input_type, password, key_file, url, is_url_encrypted,
                notes, is_notes_encrypted, tags, is_tags_encrypted, strength,
                chose_encrypt, key, count
         FROM input_data{} ORDER BY ROWID ASC LIMIT ? OFFSET ?",
        where_sql
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(sql_params.iter()), |row| {
        Ok(QueryData {
            id: row.get(0)?,
            app_name: enc_from_db(row, 1)?,
            is_app_name_encrypted: bool_from_db(row, 2)?,
            username: enc_from_db(row, 3)?,
            is_username_encrypted: bool_from_db(row, 4)?,
            input_type: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
            password: enc_from_db(row, 6)?,
            key_file: None,
            url: enc_from_db(row, 8)?,
            is_url_encrypted: bool_from_db(row, 9)?,
            notes: enc_from_db(row, 10)?,
            is_notes_encrypted: bool_from_db(row, 11)?,
            tags: enc_from_db(row, 12)?,
            is_tags_encrypted: bool_from_db(row, 13)?,
            strength: NullString::from_option(row.get::<_, Option<String>>(14)?),
            chose_encrypt: enc_from_db(row, 15)?,
            key: enc_from_db(row, 16)?,
            count: NullInt64::from_option(row.get::<_, Option<i64>>(17)?),
        })
    })?;
    let mut data = Vec::new();
    for row in rows {
        data.push(row?);
    }
    Ok((data, total))
}

/// 返回 (key_file, chose_encrypt, key)；key_file 为 None 时代表数据库中的 NULL，
/// 与 Go 版 `keyFile.Valid == false` 一致。
pub fn get_key_file_record(
    conn: &Connection,
    id: i64,
) -> Result<Option<(Option<String>, String, String)>> {
    let sql = "SELECT key_file, chose_encrypt, key FROM input_data WHERE id=?1";
    conn.query_row(sql, params![id], |row| {
        let key_file: Option<String> = row.get(0)?;
        let chose: Option<String> = row.get(1)?;
        let key: Option<String> = row.get(2)?;
        Ok((key_file, chose.unwrap_or_default(), key.unwrap_or_default()))
    })
    .optional()
    .map_err(Into::into)
}

#[derive(Debug, Clone)]
pub struct ReencryptRow {
    pub id: i64,
    pub chose_encrypt: Option<String>,
    pub key: Option<String>,
}

/// 主密钥轮换时按 id 分页读取原始密文字段。
/// chose_encrypt / key 为 None 表示数据库中为 NULL（Go 版扫描会失败并跳过整行）。
pub fn iter_reencrypt_rows(
    conn: &Connection,
    last_id: i64,
    limit: i64,
) -> Result<Vec<ReencryptRow>> {
    let sql = "SELECT id, chose_encrypt, key FROM input_data WHERE id > ?1 ORDER BY id ASC LIMIT ?2";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![last_id, limit], |row| {
        Ok(ReencryptRow {
            id: row.get(0)?,
            chose_encrypt: row.get(1)?,
            key: row.get(2)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn set_strength(conn: &Connection, id: i64, strength: &str) -> Result<()> {
    ensure_columns(conn, "input_data", &["strength TEXT"])?;
    conn.execute(
        "UPDATE input_data SET strength=?1 WHERE id=?2",
        params![strength, id],
    )?;
    Ok(())
}

pub fn strength_counts(conn: &Connection) -> Result<(i64, i64, [i64; 5])> {
    ensure_input_data(conn)?;
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM input_data", [], |r| r.get(0))?;
    let websites: i64 = conn.query_row(
        "SELECT COUNT(*) FROM input_data WHERE url IS NOT NULL AND url != '' AND password IS NOT NULL AND password != ''",
        [],
        |r| r.get(0),
    )?;
    let mut counts = [0i64; 5];
    let labels = ["非常弱", "弱", "一般", "强", "非常强"];
    for (i, label) in labels.iter().enumerate() {
        counts[i] = conn.query_row(
            "SELECT COUNT(*) FROM input_data WHERE strength LIKE ?1",
            params![format!("{}%", label)],
            |r| r.get(0),
        )?;
    }
    Ok((total, websites, counts))
}

pub fn iter_export_records(
    conn: &Connection,
    last_rowid: i64,
    limit: i64,
) -> Result<Vec<(i64, Value)>> {
    let sql = "SELECT rowid, app_name, is_app_name_encrypted, username, is_username_encrypted,
                      input_type, password, key_file, url, is_url_encrypted,
                      notes, is_notes_encrypted, tags, is_tags_encrypted, chose_encrypt, key
               FROM input_data WHERE rowid > ?1 ORDER BY rowid ASC LIMIT ?2";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![last_rowid, limit], |row| {
        let get_enc = |idx: usize| -> rusqlite::Result<String> {
            Ok(row.get::<_, Option<String>>(idx)?.unwrap_or_default())
        };
        let value = serde_json::json!({
            "app_name": get_enc(1)?,
            "is_app_name_encrypted": bool_from_db(row, 2)?,
            "username": get_enc(3)?,
            "is_username_encrypted": bool_from_db(row, 4)?,
            "input_type": row.get::<_, Option<String>>(5)?.unwrap_or_default(),
            "password": get_enc(6)?,
            "key_file": get_enc(7)?,
            "url": get_enc(8)?,
            "is_url_encrypted": bool_from_db(row, 9)?,
            "notes": get_enc(10)?,
            "is_notes_encrypted": bool_from_db(row, 11)?,
            "tags": get_enc(12)?,
            "is_tags_encrypted": bool_from_db(row, 13)?,
            "chose_encrypt": get_enc(14)?,
            "key": get_enc(15)?,
        });
        Ok((row.get::<_, i64>(0)?, value))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

