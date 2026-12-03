//! note / note_record 数据访问层。
//!
//! - note：右侧列表中的便签入口（记录表）
//! - note_record：便签内的具体记录，编辑与提醒以记录为单位

use std::time::{SystemTime, UNIX_EPOCH};

use super::sqlite_sys::{self, Connection, Param};

const NOTE_COLUMNS: &str = "id, title, pinned";

const RECORD_COLUMNS: &str = "id, note_id, title, content, reminder_at, reminder_level, \
    reminder_channels, reminder_repeat_kind, reminder_count, reminder_interval_value, \
    reminder_interval_unit, reminder_weekdays, reminder_fired, reminder_email_to, \
    reminder_email_subject, reminder_email_body";

#[derive(Debug, Clone)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub pinned: bool,
}

#[derive(Debug, Clone)]
pub struct NoteRecord {
    pub id: i64,
    pub note_id: i64,
    pub title: String,
    pub content: String,
    /// 下一次提醒时间（unix 秒）；0 表示不提醒。
    pub reminder_at: i64,
    pub reminder_level: String,
    /// 提醒通道位掩码：1 弹窗 / 2 系统通知 / 4 邮件。
    pub reminder_channels: i64,
    /// 频率类型：`times`（提醒多次）/ `weekly`（按周几周期）。
    pub reminder_repeat_kind: String,
    /// 提醒次数（0 表示不限；仅 `times` 使用）。
    pub reminder_count: i64,
    /// 间隔数值。
    pub reminder_interval_value: i64,
    /// 间隔单位：`minute` / `hour`。
    pub reminder_interval_unit: String,
    /// 周几位掩码：周一=1<<0 … 周日=1<<6。
    pub reminder_weekdays: i64,
    /// 已触发次数。
    pub reminder_fired: i64,
    pub reminder_email_to: Option<String>,
    pub reminder_email_subject: Option<String>,
    pub reminder_email_body: Option<String>,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn now_secs() -> i64 {
    now_ms() / 1000
}

fn map_note(row: &[Param]) -> Option<Note> {
    if row.len() < 3 {
        return None;
    }
    Some(Note {
        id: sqlite_sys::as_i64(&row[0]).unwrap_or(0),
        title: sqlite_sys::as_string(&row[1]).unwrap_or_default(),
        pinned: sqlite_sys::as_i64(&row[2]).unwrap_or(0) == 1,
    })
}

fn map_record(row: &[Param]) -> Option<NoteRecord> {
    if row.len() < 16 {
        return None;
    }
    Some(NoteRecord {
        id: sqlite_sys::as_i64(&row[0]).unwrap_or(0),
        note_id: sqlite_sys::as_i64(&row[1]).unwrap_or(0),
        title: sqlite_sys::as_string(&row[2]).unwrap_or_default(),
        content: sqlite_sys::as_string(&row[3]).unwrap_or_default(),
        reminder_at: sqlite_sys::as_i64(&row[4]).unwrap_or(0),
        reminder_level: sqlite_sys::as_string(&row[5]).unwrap_or_else(|| "normal".into()),
        reminder_channels: sqlite_sys::as_i64(&row[6]).unwrap_or(1),
        reminder_repeat_kind: sqlite_sys::as_string(&row[7])
            .unwrap_or_else(|| "times".into()),
        reminder_count: sqlite_sys::as_i64(&row[8]).unwrap_or(1),
        reminder_interval_value: sqlite_sys::as_i64(&row[9]).unwrap_or(0),
        reminder_interval_unit: sqlite_sys::as_string(&row[10])
            .unwrap_or_else(|| "minute".into()),
        reminder_weekdays: sqlite_sys::as_i64(&row[11]).unwrap_or(0),
        reminder_fired: sqlite_sys::as_i64(&row[12]).unwrap_or(0),
        reminder_email_to: sqlite_sys::as_opt_string(&row[13]),
        reminder_email_subject: sqlite_sys::as_opt_string(&row[14]),
        reminder_email_body: sqlite_sys::as_opt_string(&row[15]),
    })
}

// ---- 便签（记录表）----

pub fn list_notes(conn: &Connection) -> Result<Vec<Note>, String> {
    let rows = conn.query(
        &format!(
            "SELECT {NOTE_COLUMNS} FROM note \
             ORDER BY pinned DESC, sort_order ASC, updated_at DESC"
        ),
        &[],
    )?;
    Ok(rows.iter().filter_map(|row| map_note(row)).collect())
}

pub fn get_note(conn: &Connection, id: i64) -> Result<Option<Note>, String> {
    let rows = conn.query(
        &format!("SELECT {NOTE_COLUMNS} FROM note WHERE id = ?1"),
        &[Param::Int64(id)],
    )?;
    Ok(rows.first().and_then(|row| map_note(row)))
}

pub fn note_name_exists(conn: &Connection, title: &str) -> Result<bool, String> {
    let rows = conn.query(
        "SELECT COUNT(*) FROM note WHERE lower(trim(title)) = lower(trim(?1))",
        &[Param::from(title)],
    )?;
    Ok(rows
        .first()
        .and_then(|row| sqlite_sys::as_i64(&row[0]))
        .unwrap_or(0)
        > 0)
}

fn next_note_sort_order(conn: &Connection) -> Result<i64, String> {
    let rows = conn.query("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM note", &[])?;
    Ok(rows
        .first()
        .and_then(|row| sqlite_sys::as_i64(&row[0]))
        .unwrap_or(0))
}

pub fn create_note(conn: &Connection, title: &str) -> Result<i64, String> {
    if note_name_exists(conn, title)? {
        return Err(format!("便签「{title}」已存在"));
    }
    let now = now_ms();
    conn.execute(
        "INSERT INTO note(title, pinned, sort_order, created_at, updated_at)
         VALUES (?1, 0, ?2, ?3, ?3)",
        &[
            Param::from(title),
            Param::Int64(next_note_sort_order(conn)?),
            Param::Int64(now),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn rename_note(conn: &Connection, id: i64, title: &str) -> Result<i64, String> {
    let duplicate = conn.query(
        "SELECT COUNT(*) FROM note \
         WHERE id <> ?1 AND lower(trim(title)) = lower(trim(?2))",
        &[Param::Int64(id), Param::from(title)],
    )?;
    if duplicate
        .first()
        .and_then(|row| sqlite_sys::as_i64(&row[0]))
        .unwrap_or(0)
        > 0
    {
        return Err(format!("便签「{title}」已存在"));
    }
    conn.execute(
        "UPDATE note SET title = ?1, updated_at = ?2 WHERE id = ?3",
        &[Param::from(title), Param::Int64(now_ms()), Param::Int64(id)],
    )
}

pub fn delete_note(conn: &Connection, id: i64) -> Result<i64, String> {
    conn.execute("DELETE FROM note_record WHERE note_id = ?1", &[Param::Int64(id)])?;
    conn.execute("DELETE FROM note WHERE id = ?1", &[Param::Int64(id)])
}

pub fn set_note_pinned(conn: &Connection, id: i64, pinned: bool) -> Result<i64, String> {
    conn.execute(
        "UPDATE note SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::Int64(if pinned { 1 } else { 0 }),
            Param::Int64(now_ms()),
            Param::Int64(id),
        ],
    )
}

// ---- 记录 ----

pub fn list_records(conn: &Connection, note_id: i64) -> Result<Vec<NoteRecord>, String> {
    let rows = conn.query(
        &format!(
            "SELECT {RECORD_COLUMNS} FROM note_record WHERE note_id = ?1 \
             ORDER BY sort_order ASC, updated_at DESC"
        ),
        &[Param::Int64(note_id)],
    )?;
    Ok(rows.iter().filter_map(|row| map_record(row)).collect())
}

/// 列出到期待投递的提醒（由后台提醒线程调用）。
pub fn list_due_reminders(conn: &Connection, now: i64) -> Result<Vec<NoteRecord>, String> {
    let rows = conn.query(
        &format!(
            "SELECT {RECORD_COLUMNS} FROM note_record \
             WHERE reminder_enabled = 1 AND reminder_at > 0 AND reminder_at <= ?1"
        ),
        &[Param::Int64(now)],
    )?;
    Ok(rows.iter().filter_map(|row| map_record(row)).collect())
}

pub fn get_record(conn: &Connection, id: i64) -> Result<Option<NoteRecord>, String> {
    let rows = conn.query(
        &format!("SELECT {RECORD_COLUMNS} FROM note_record WHERE id = ?1"),
        &[Param::Int64(id)],
    )?;
    Ok(rows.first().and_then(|row| map_record(row)))
}

pub fn record_name_exists(
    conn: &Connection,
    note_id: i64,
    title: &str,
) -> Result<bool, String> {
    let rows = conn.query(
        "SELECT COUNT(*) FROM note_record \
         WHERE note_id = ?1 AND lower(trim(title)) = lower(trim(?2))",
        &[Param::Int64(note_id), Param::from(title)],
    )?;
    Ok(rows
        .first()
        .and_then(|row| sqlite_sys::as_i64(&row[0]))
        .unwrap_or(0)
        > 0)
}

fn next_record_sort_order(conn: &Connection, note_id: i64) -> Result<i64, String> {
    let rows = conn.query(
        "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM note_record WHERE note_id = ?1",
        &[Param::Int64(note_id)],
    )?;
    Ok(rows
        .first()
        .and_then(|row| sqlite_sys::as_i64(&row[0]))
        .unwrap_or(0))
}

pub fn create_record(conn: &Connection, note_id: i64, title: &str) -> Result<i64, String> {
    if record_name_exists(conn, note_id, title)? {
        return Err(format!("记录「{title}」已存在"));
    }
    let now = now_ms();
    conn.execute(
        "INSERT INTO note_record(note_id, title, content, sort_order, created_at, updated_at)
         VALUES (?1, ?2, '', ?3, ?4, ?4)",
        &[
            Param::Int64(note_id),
            Param::from(title),
            Param::Int64(next_record_sort_order(conn, note_id)?),
            Param::Int64(now),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn rename_record(conn: &Connection, id: i64, title: &str) -> Result<i64, String> {
    let Some(record) = get_record(conn, id)? else {
        return Ok(0);
    };
    let duplicate = conn.query(
        "SELECT COUNT(*) FROM note_record \
         WHERE note_id = ?1 AND id <> ?2 AND lower(trim(title)) = lower(trim(?3))",
        &[
            Param::Int64(record.note_id),
            Param::Int64(id),
            Param::from(title),
        ],
    )?;
    if duplicate
        .first()
        .and_then(|row| sqlite_sys::as_i64(&row[0]))
        .unwrap_or(0)
        > 0
    {
        return Err(format!("记录「{title}」已存在"));
    }
    conn.execute(
        "UPDATE note_record SET title = ?1, updated_at = ?2 WHERE id = ?3",
        &[Param::from(title), Param::Int64(now_ms()), Param::Int64(id)],
    )
}

pub fn delete_record(conn: &Connection, id: i64) -> Result<i64, String> {
    conn.execute("DELETE FROM note_record WHERE id = ?1", &[Param::Int64(id)])
}

/// 保存记录正文与级别（编辑内容用，不改动提醒计划）。
pub fn update_record_text(
    conn: &Connection,
    id: i64,
    title: &str,
    content: &str,
    reminder_level: &str,
) -> Result<i64, String> {
    conn.execute(
        "UPDATE note_record SET title = ?1, content = ?2, reminder_level = ?3, updated_at = ?4 \
         WHERE id = ?5",
        &[
            Param::from(title),
            Param::from(content),
            Param::from(reminder_level),
            Param::Int64(now_ms()),
            Param::Int64(id),
        ],
    )
}

/// 保存提醒计划：通道、绝对时间、频率、邮件内容。
///
/// `fire_at == 0` 表示关闭提醒；保存后已触发次数清零，等待后台线程推进。
#[allow(clippy::too_many_arguments)]
pub fn update_record_reminder_plan(
    conn: &Connection,
    id: i64,
    fire_at: i64,
    channels: i64,
    repeat_kind: &str,
    count: i64,
    interval_value: i64,
    interval_unit: &str,
    weekdays: i64,
    email_to: Option<&str>,
    email_subject: Option<&str>,
    email_body: Option<&str>,
) -> Result<i64, String> {
    conn.execute(
        "UPDATE note_record SET reminder_at = ?1, \
         reminder_channels = ?2, reminder_repeat_kind = ?3, reminder_count = ?4, \
         reminder_interval_value = ?5, reminder_interval_unit = ?6, reminder_weekdays = ?7, \
         reminder_fired = 0, reminder_email_to = ?8, reminder_email_subject = ?9, \
         reminder_email_body = ?10, reminder_enabled = ?11, updated_at = ?12 WHERE id = ?13",
        &[
            Param::Int64(fire_at),
            Param::Int64(channels),
            Param::from(repeat_kind),
            Param::Int64(count),
            Param::Int64(interval_value),
            Param::from(interval_unit),
            Param::Int64(weekdays),
            Param::from(email_to),
            Param::from(email_subject),
            Param::from(email_body),
            Param::Int64(if fire_at > 0 { 1 } else { 0 }),
            Param::Int64(now_ms()),
            Param::Int64(id),
        ],
    )
}

/// 后台提醒线程推进计划：下一次触发时间、已触发次数、是否继续启用。
pub fn update_reminder_state(
    conn: &Connection,
    id: i64,
    next_at: i64,
    fired: i64,
    enabled: bool,
) -> Result<i64, String> {
    conn.execute(
        "UPDATE note_record SET reminder_at = ?1, reminder_fired = ?2, reminder_enabled = ?3 \
         WHERE id = ?4",
        &[
            Param::Int64(next_at),
            Param::Int64(fired),
            Param::Int64(if enabled { 1 } else { 0 }),
            Param::Int64(id),
        ],
    )
}

pub fn set_record_pinned_screen(conn: &Connection, id: i64, pinned: bool) -> Result<i64, String> {
    conn.execute(
        "UPDATE note_record SET pinned_screen = ?1, updated_at = ?2 WHERE id = ?3",
        &[
            Param::Int64(if pinned { 1 } else { 0 }),
            Param::Int64(now_ms()),
            Param::Int64(id),
        ],
    )
}

/// 设置记录级别（普通 / 重要 / 紧急）。
pub fn set_record_level(conn: &Connection, id: i64, level: &str) -> Result<i64, String> {
    conn.execute(
        "UPDATE note_record SET reminder_level = ?1, updated_at = ?2 WHERE id = ?3",
        &[Param::from(level), Param::Int64(now_ms()), Param::Int64(id)],
    )
}
