//! 统一分级日志。
//! 日志等级：关闭（Off）、错误（Error）、警告（Warn）、信息（Info）、调试（Debug）、追踪（Trace）。
//! 日志文件写在可执行文件所在目录下的 log/toolbox.log（目录不存在时自动创建），
//! 日志等级由配置页下拉框选择，持久化到 user_settings.log_level。
//! 所有日志统一按“时间 [等级] [模块] 内容”格式输出，并同步打印到标准错误，
//! 便于在终端按等级排查项目输出。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// 日志等级，数值越大越详细；关闭（Off）表示不输出任何日志。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    #[default]
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Off => "off",
            LogLevel::Error => "error",
            LogLevel::Warn => "warning",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
            LogLevel::Trace => "trace",
        }
    }

    /// 日志行中的等级标记（固定宽度，便于对齐）。
    pub fn tag(self) -> &'static str {
        match self {
            LogLevel::Off => "OFF",
            LogLevel::Error => "ERROR",
            LogLevel::Warn => "WARN",
            LogLevel::Info => "INFO",
            LogLevel::Debug => "DEBUG",
            LogLevel::Trace => "TRACE",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "disabled" => Some(LogLevel::Off),
            "error" => Some(LogLevel::Error),
            "warning" | "warn" => Some(LogLevel::Warn),
            "info" => Some(LogLevel::Info),
            "debug" => Some(LogLevel::Debug),
            "trace" => Some(LogLevel::Trace),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LogLevel::Off => "关闭（Off）",
            LogLevel::Error => "错误（Error）",
            LogLevel::Warn => "警告（Warn）",
            LogLevel::Info => "信息（Info）",
            LogLevel::Debug => "调试（Debug）",
            LogLevel::Trace => "追踪（Trace）",
        }
    }

    /// 配置页下拉框选项顺序：关闭、错误、警告、信息、调试、追踪。
    pub fn all() -> [LogLevel; 6] {
        [
            LogLevel::Off,
            LogLevel::Error,
            LogLevel::Warn,
            LogLevel::Info,
            LogLevel::Debug,
            LogLevel::Trace,
        ]
    }
}

static LEVEL: AtomicU8 = AtomicU8::new(LogLevel::Off as u8);
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

#[repr(C)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLocalTime(lp_system_time: *mut SystemTime);
}

/// 初始化日志路径与等级。应在程序启动时调用一次。
pub fn init(level: LogLevel) {
    let path = file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    // 每次启动覆写（清空）日志文件，保证一次运行对应一份干净日志，
    // 而非与历史日志续写混在一起
    let _ = fs::File::create(path);
    set_level(level);
}

/// 设置当前日志等级。
pub fn set_level(level: LogLevel) {
    LEVEL.store(level as u8, Ordering::Relaxed);
}

/// 当前日志等级。
pub fn level() -> LogLevel {
    match LEVEL.load(Ordering::Relaxed) {
        1 => LogLevel::Error,
        2 => LogLevel::Warn,
        3 => LogLevel::Info,
        4 => LogLevel::Debug,
        5 => LogLevel::Trace,
        _ => LogLevel::Off,
    }
}

/// 日志文件完整路径。
pub fn file_path() -> PathBuf {
    LOG_PATH
        .get()
        .cloned()
        .unwrap_or_else(|| {
            let path = log_dir().join("toolbox.log");
            let _ = LOG_PATH.set(path.clone());
            path
        })
}

/// 日志目录：可执行文件所在目录下的 log 文件夹，不存在时自动创建。
pub fn log_dir() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let dir = base.join("log");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// 在资源管理器中打开日志目录。
pub fn open_log_dir() -> bool {
    let dir = log_dir();
    let _ = fs::create_dir_all(&dir);
    Command::new("explorer")
        .current_dir(std::env::temp_dir())
        .arg(dir)
        .spawn()
        .is_ok()
}

pub fn error(target: &str, message: impl AsRef<str>) {
    write(LogLevel::Error, target, message.as_ref());
}

pub fn warn(target: &str, message: impl AsRef<str>) {
    write(LogLevel::Warn, target, message.as_ref());
}

pub fn info(target: &str, message: impl AsRef<str>) {
    write(LogLevel::Info, target, message.as_ref());
}

pub fn debug(target: &str, message: impl AsRef<str>) {
    write(LogLevel::Debug, target, message.as_ref());
}

pub fn trace(target: &str, message: impl AsRef<str>) {
    write(LogLevel::Trace, target, message.as_ref());
}

/// 统一分级输出：按“时间 [等级] [模块] 内容”格式写入日志文件，
/// 并同步打印到标准错误，实现项目输出的分级展示。
fn write(msg_level: LogLevel, target: &str, message: &str) {
    if msg_level > level() {
        return;
    }
    let line = format!(
        "{} [{:<5}] [{}] {}",
        timestamp(),
        msg_level.tag(),
        target,
        message
    );
    let path = file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
    // 项目输出：标准错误同样按等级输出
    eprintln!("{line}");
}

/// 本地时间戳（`YYYY-MM-DD HH:MM:SS.mmm`），供访问日志等复用。
pub(crate) fn timestamp() -> String {
    let mut st: SystemTime = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.year, st.month, st.day, st.hour, st.minute, st.second, st.milliseconds
    )
}
