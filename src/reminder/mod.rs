//! 提醒模块：后台线程扫描到期提醒，并按通道投递。
//!
//! - 后台线程自行打开 SQLite 连接，每 2 秒检查一次，不阻塞主线程；
//! - 弹窗 / 系统通知通过 channel 交给主线程（GPUI 只能在主线程操作）；
//! - 邮件在后台线程内直接发送，密码从 DPAPI 取出，用后 zeroize。

pub(crate) mod dpapi;
pub(crate) mod popup;
pub(crate) mod schedule;
mod smtp;

pub(crate) use smtp::TlsMode;

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use crate::database::note_repo;

/// 提醒通道（需求要求单选）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ReminderChannel {
    /// 弹窗提醒（独立置顶窗口，更醒目）。
    #[default]
    Dialog,
    /// 系统通知提醒（托盘气泡）。
    System,
    /// 邮件提醒。
    Email,
}

impl ReminderChannel {
    /// 数据库位掩码：1 弹窗 / 2 系统通知 / 4 邮件。
    pub(crate) fn bits(self) -> i64 {
        match self {
            Self::Dialog => 1,
            Self::System => 2,
            Self::Email => 4,
        }
    }

    pub(crate) fn from_bits(bits: i64) -> Self {
        if bits & 4 != 0 {
            Self::Email
        } else if bits & 2 != 0 {
            Self::System
        } else {
            Self::Dialog
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Dialog => "弹窗提醒",
            Self::System => "系统通知",
            Self::Email => "邮件提醒",
        }
    }

    /// 稳定标识（用于单选组的值，不随展示文案变化）。
    pub(crate) fn setting_value(self) -> &'static str {
        match self {
            Self::Dialog => "dialog",
            Self::System => "system",
            Self::Email => "email",
        }
    }

    pub(crate) fn all() -> [Self; 3] {
        [Self::Dialog, Self::System, Self::Email]
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "dialog" | "1" => Some(Self::Dialog),
            "system" | "2" => Some(Self::System),
            "email" | "4" => Some(Self::Email),
            _ => None,
        }
    }
}

/// 提醒频率（需求要求二选一）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ReminderFrequency {
    /// 提醒多次：次数 + 间隔。
    #[default]
    Times,
    /// 周期提醒：按周几重复。
    Weekly,
}

impl ReminderFrequency {
    pub(crate) fn setting_value(self) -> &'static str {
        match self {
            Self::Times => "times",
            Self::Weekly => "weekly",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        if value == "weekly" {
            Self::Weekly
        } else {
            Self::Times
        }
    }
}

/// 间隔单位。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum IntervalUnit {
    #[default]
    Minute,
    Hour,
}

impl IntervalUnit {
    pub(crate) fn setting_value(self) -> &'static str {
        match self {
            Self::Minute => "minute",
            Self::Hour => "hour",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        if value == "hour" { Self::Hour } else { Self::Minute }
    }
}

/// 主线程需要投递的提醒事件（邮件不经过这里）。#[derive(Clone, Debug)]
pub(crate) struct ReminderEvent {
    pub title: String,
    pub body: String,
    pub level: String,
    pub channel: ReminderChannel,
}

/// 提醒服务句柄：持有事件接收端，供主线程轮询消费。
pub(crate) struct ReminderService {
    pub rx: Receiver<ReminderEvent>,
}

/// 启动后台提醒线程。
pub(crate) fn start() -> ReminderService {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("toolbox-reminder".to_string())
        .spawn(move || worker(tx))
        .ok();
    ReminderService { rx }
}

fn worker(tx: Sender<ReminderEvent>) {
    let conn = loop {
        match crate::database::connection::open_connection(&crate::database::db_path()) {
            Ok(conn) => break conn,
            Err(e) => {
                crate::logging::warn("reminder", format!("提醒线程打开数据库失败：{e}"));
                std::thread::sleep(Duration::from_secs(10));
            }
        }
    };
    loop {
        std::thread::sleep(Duration::from_secs(2));
        if let Err(e) = tick(&conn, &tx) {
            crate::logging::warn("reminder", format!("提醒检查失败：{e}"));
        }
    }
}

/// 扫描一次到期提醒：投递 → 推进计划。
fn tick(conn: &crate::database::sqlite_sys::Connection, tx: &Sender<ReminderEvent>) -> Result<(), String> {
    let due = note_repo::list_due_reminders(conn, note_repo::now_secs())?;
    for record in due {
        let fired = record.reminder_fired + 1;
        let next = schedule::next_fire(
            &record.reminder_repeat_kind,
            record.reminder_count,
            record.reminder_interval_value,
            &record.reminder_interval_unit,
            record.reminder_weekdays,
            fired,
            record.reminder_at,
        );

        let note_name = note_repo::get_note(conn, record.note_id)
            .ok()
            .flatten()
            .map(|note| note.title)
            .unwrap_or_default();
        let level_label = match record.reminder_level.as_str() {
            "urgent" => "紧急",
            "important" => "重要",
            _ => "一般",
        };
        let default_body = format!("{note_name}@{}#{level_label}", record.title);
        let channel = ReminderChannel::from_bits(record.reminder_channels);

        match channel {
            ReminderChannel::Email => {
                let to = record
                    .reminder_email_to
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let subject = record
                    .reminder_email_subject
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("便签提醒：{}", record.title));
                let body = record
                    .reminder_email_body
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| default_body.clone());
                match to {
                    Some(to) => match smtp::load_settings() {
                        Ok(settings) => {
                            if let Err(e) = smtp::send(&settings, to, &subject, &body) {
                                crate::logging::error(
                                    "reminder",
                                    format!("邮件提醒发送失败（{}）：{e}", record.title),
                                );
                            }
                        }
                        Err(e) => {
                            crate::logging::error(
                                "reminder",
                                format!("邮件提醒配置不可用（{}）：{e}", record.title),
                            );
                        }
                    },
                    None => {
                        crate::logging::warn(
                            "reminder",
                            format!("邮件提醒未配置收件人：{}", record.title),
                        );
                    }
                }
            }
            _ => {
                let _ = tx.send(ReminderEvent {
                    title: record.title.clone(),
                    body: default_body,
                    level: record.reminder_level.clone(),
                    channel,
                });
            }
        }

        note_repo::update_reminder_state(
            conn,
            record.id,
            next.unwrap_or(0),
            fired,
            next.is_some(),
        )?;
    }
    Ok(())
}

/// 保存 SMTP 配置到 toolbox.ini；密码用 DPAPI 加密，留空表示保留原密码。
pub(crate) fn save_smtp_config(
    server: &str,
    port: u16,
    tls: TlsMode,
    user: &str,
    password: &str,
    from: &str,
) -> Result<(), String> {
    crate::paths::write_ini("smtp_server", server)?;
    crate::paths::write_ini("smtp_port", &port.to_string())?;
    crate::paths::write_ini("smtp_tls", tls.setting_value())?;
    crate::paths::write_ini("smtp_user", user)?;
    crate::paths::write_ini("smtp_from", from)?;
    if !password.trim().is_empty() {
        let encoded = dpapi::protect(password)?;
        crate::paths::write_ini("smtp_password", &encoded)?;
    }
    Ok(())
}
