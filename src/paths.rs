//! 运行路径与依赖库配置。
//!
//! - 依赖库（sqlite3.dll / Everything64.dll）默认放在 `lib/` 目录下查找：
//!   优先可执行文件同级的 `lib/`，开发环境再回退到数据根目录（含 `db/` 的目录）下的 `lib/`。
//! - `toolbox.ini` 保存需要在数据库打开之前读取的配置（如自定义 sqlite3.dll 路径），
//!   因为加载 SQLite 动态库时还无法读取数据库里的设置。

use std::fs;
use std::path::{Path, PathBuf};

/// 可执行文件所在目录。
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// 把资源路径解析为实际可访问路径：绝对路径原样返回，相对路径基于 exe 目录展开。
/// 支持 `./`、`../` 等 Windows 相对路径写法。
pub fn resolve_resource_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let path = Path::new(trimmed);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        exe_dir().join(path)
    }
}

/// 字符串形式的 [`resolve_resource_path`]，用于命令行参数与 Shell 调用。
pub fn resolve_resource_path_string(raw: &str) -> String {
    resolve_resource_path(raw).to_string_lossy().into_owned()
}

/// 让进程当前工作目录（CWD）脱离程序所在目录。
///
/// Windows 上进程的 CWD 会持有该目录的句柄。本程序常驻托盘，若 CWD 停在程序目录，
/// 从面板启动的子进程默认继承它，导致程序目录被所有已启动应用占用、无法删除或覆盖更新。
/// 本项目的路径解析一律基于 [`exe_dir`] / `current_exe()`，不依赖 CWD，因此切到系统临时目录是安全的。
pub fn detach_cwd_from_exe_dir() {
    let own_dir = exe_dir();
    let current = std::env::current_dir().unwrap_or_default();
    // 只有 CWD 落在程序目录（或其子目录）时才需要切换，避免影响用户从其它目录启动的场景。
    if current.starts_with(&own_dir) {
        let target = std::env::temp_dir();
        if target.is_dir() && target != current {
            match std::env::set_current_dir(&target) {
                Ok(()) => crate::logging::info(
                    "paths",
                    format!("CWD 已从程序目录切到临时目录: {}", target.display()),
                ),
                Err(e) => crate::logging::warn(
                    "paths",
                    format!("切换 CWD 失败，程序目录可能被占用: {e}"),
                ),
            }
        }
    }
}

/// 计算子进程的安全工作目录。
///
/// 对于指向磁盘上文件的目标，取其所在目录（更贴近「双击」行为）；
/// 目录本身、URL、程序名等无法取父目录的情况统一返回系统临时目录。
/// 关键是绝不返回本程序所在目录，避免子进程继承后锁住它。
#[cfg(windows)]
pub fn launch_directory(target: &str) -> std::path::PathBuf {
    let path = Path::new(target.trim());
    if path.is_file() {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            return parent.to_path_buf();
        }
    }
    std::env::temp_dir()
}

/// 数据根目录：向上追溯跳过 target/debug 等构建目录，直到找到包含 `db/` 的目录。
/// 打包运行时通常就是可执行文件所在目录。
pub fn data_root() -> PathBuf {
    let mut dir = exe_dir();
    for _ in 0..6 {
        if dir.join("db").is_dir() {
            break;
        }
        match dir.parent() {
            Some(parent) => dir = parent.to_path_buf(),
            None => break,
        }
    }
    dir
}

/// 依赖库查找目录：可执行文件同级 lib 优先，其次数据根目录下的 lib。
pub fn lib_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![exe_dir().join("lib")];
    let root_lib = data_root().join("lib");
    if !dirs.contains(&root_lib) {
        dirs.push(root_lib);
    }
    dirs
}

/// 当前生效的 lib 目录（优先已存在的），仅用于展示与放置文件。
pub fn lib_dir() -> PathBuf {
    lib_dirs()
        .into_iter()
        .find(|dir| dir.is_dir())
        .unwrap_or_else(|| exe_dir().join("lib"))
}

/// 依赖库配置文件名。
fn ini_path() -> PathBuf {
    data_root().join("toolbox.ini")
}

/// 读取配置项（`key=value` 行），不存在时返回 None。
pub fn read_ini(key: &str) -> Option<String> {
    let text = fs::read_to_string(ini_path()).ok()?;
    text.lines().find_map(|line| {
        let line = line.trim();
        let (k, v) = line.split_once('=')?;
        if k.trim().eq_ignore_ascii_case(key) {
            let v = v.trim();
            Some(v.to_string()).filter(|v| !v.is_empty())
        } else {
            None
        }
    })
}

/// 写入配置项；值为空时删除该项，其余行保持不变。
pub fn write_ini(key: &str, value: &str) -> Result<(), String> {
    let path = ini_path();
    let text = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| {
            !line
                .split_once('=')
                .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        })
        .map(|line| line.to_string())
        .collect();
    let value = value.trim();
    if !value.is_empty() {
        lines.push(format!("{key}={value}"));
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&path, lines.join("\r\n") + "\r\n")
        .map_err(|e| format!("写入 {} 失败: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_resource_path_kept_as_is() {
        let raw = if cfg!(windows) { r"C:\tools\app.exe" } else { "/tools/app.exe" };
        assert_eq!(resolve_resource_path(raw), Path::new(raw));
    }

    #[test]
    fn relative_resource_path_resolves_from_exe_dir() {
        let resolved = resolve_resource_path(r".\db\passwd.db");
        assert_eq!(resolved, exe_dir().join(r".\db\passwd.db"));
    }

    #[cfg(windows)]
    #[test]
    fn launch_directory_never_returns_exe_dir_for_non_file_targets() {
        // URL / 程序名 / 目录都不是「磁盘上的文件」，必须落到临时目录，
        // 否则子进程会继承工具目录并锁住它。
        let own_dir = exe_dir();
        for target in ["https://example.com", "notepad", "C:\\"] {
            assert_ne!(launch_directory(target), own_dir, "target={target}");
        }
    }

    #[test]
    fn parent_relative_resource_path_keeps_parent_segment() {
        let resolved = resolve_resource_path(r"..\shared\note.txt");
        assert_eq!(resolved, exe_dir().join(r"..\shared\note.txt"));
        assert!(resolved.to_string_lossy().contains(".."));
    }
}
