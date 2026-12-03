//! Everything SDK 动态库封装。
//!
//! 通过 libloading 运行时加载 Everything64.dll，避免静态链接依赖。
//! 使用前需要 Everything 客户端在后台运行。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use libloading::{Library, Symbol};

const EVERYTHING_REQUEST_FULL_PATH_AND_FILE_NAME: u32 = 0x0000_0004;
const EVERYTHING_SORT_NAME_ASCENDING: u32 = 0x0000_0001;

// Everything SDK 的 Everything_SetSearchW 是 void 函数，不是 BOOL。
type SetSearchW = unsafe extern "system" fn(*const u16);
type SetRequestFlags = unsafe extern "system" fn(u32);
type SetSort = unsafe extern "system" fn(u32);
type SetMax = unsafe extern "system" fn(u32);
type QueryW = unsafe extern "system" fn(i32) -> i32;
type GetNumResults = unsafe extern "system" fn() -> u32;
type GetResultFullPathNameW = unsafe extern "system" fn(u32, *mut u16, u32) -> u32;
type GetLastError = unsafe extern "system" fn() -> u32;

enum QueryError {
    Code(u32),
    Message(String),
}

#[derive(Clone, Debug)]
pub(crate) struct EverythingResult {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

pub(crate) struct EverythingClient {
    lib: Library,
    client_exe: Option<PathBuf>,
    client_started: AtomicBool,
}

impl EverythingClient {
    /// 从配置路径加载 Everything64.dll。
    /// 只加载 64 位 SDK；配置可传 DLL 文件、Everything.exe、安装目录或留空。
    /// 留空时默认在 `lib/` 目录下查找（可放自带 SDK），找不到再尝试常见安装位置。
    pub fn load(configured: &str) -> Result<Arc<Self>, String> {
        let candidates = if configured.trim().is_empty() {
            default_dll_candidates()
        } else {
            vec![resolve_dll_path(configured)?]
        };

        let mut last_error = None;
        for candidate in candidates {
            unsafe {
                match Library::new(&candidate) {
                    Ok(lib) => {
                        let client_exe = resolve_client_exe(&candidate);
                        return Ok(Arc::new(Self {
                            lib,
                            client_exe,
                            client_started: AtomicBool::new(false),
                        }));
                    }
                    Err(e) => last_error = Some(format!("加载 {:?} 失败: {e}", candidate)),
                }
            }
        }
        Err(last_error.unwrap_or_else(|| "未找到 Everything64.dll".into()))
    }

    /// 执行查询；遇到 IPC 错误时自动拉起 Everything 客户端并重试。
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<EverythingResult>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }

        match self.query_once(query, limit) {
            Ok(results) => Ok(results),
            Err(QueryError::Message(message)) => Err(message),
            Err(QueryError::Code(2)) => {
                crate::logging::info("everything", "IPC error, trying to start Everything client");
                if !self.ensure_client_running() {
                    return Err("Everything 客户端未运行，且未能自动启动。请在配置页检查 Everything.exe 位置".into());
                }
                let mut last_code = 2;
                for _ in 0..10 {
                    thread::sleep(Duration::from_millis(200));
                    match self.query_once(query, limit) {
                        Ok(results) => return Ok(results),
                        Err(QueryError::Code(code)) => last_code = code,
                        Err(QueryError::Message(message)) => return Err(message),
                    }
                }
                Err(format!(
                    "Everything 客户端已启动但暂未就绪（错误码 {last_code}）"
                ))
            }
            Err(QueryError::Code(code)) => Err(format!("Everything 查询失败: {code}")),
        }
    }

    fn query_once(&self, query: &str, limit: u32) -> Result<Vec<EverythingResult>, QueryError> {
        let wide_query: Vec<u16> = query.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let set_search = self
                .symbol::<SetSearchW>(b"Everything_SetSearchW\0")
                .map_err(QueryError::Message)?;
            set_search(wide_query.as_ptr());

            let set_flags = self
                .symbol::<SetRequestFlags>(b"Everything_SetRequestFlags\0")
                .map_err(QueryError::Message)?;
            set_flags(EVERYTHING_REQUEST_FULL_PATH_AND_FILE_NAME);

            let set_sort = self
                .symbol::<SetSort>(b"Everything_SetSort\0")
                .map_err(QueryError::Message)?;
            set_sort(EVERYTHING_SORT_NAME_ASCENDING);

            // 多取一些候选再做相关性排序，避免精确匹配被 SDK 默认顺序截断。
            let fetch_limit = limit.saturating_mul(4).clamp(limit.max(1), 2000);
            let set_max = self
                .symbol::<SetMax>(b"Everything_SetMax\0")
                .map_err(QueryError::Message)?;
            set_max(fetch_limit);

            let query_w = self
                .symbol::<QueryW>(b"Everything_QueryW\0")
                .map_err(QueryError::Message)?;
            if query_w(1) == 0 {
                return Err(QueryError::Code(self.last_error()));
            }

            let get_count = self
                .symbol::<GetNumResults>(b"Everything_GetNumResults\0")
                .map_err(QueryError::Message)?;
            let get_path = self
                .symbol::<GetResultFullPathNameW>(b"Everything_GetResultFullPathNameW\0")
                .map_err(QueryError::Message)?;

            let count = get_count().min(fetch_limit);
            let mut results = Vec::with_capacity(count as usize);
            for index in 0..count {
                let mut buffer = vec![0u16; 32_768];
                let len = get_path(index, buffer.as_mut_ptr(), buffer.len() as u32);
                if len == 0 || len as usize >= buffer.len() {
                    continue;
                }
                let path = String::from_utf16_lossy(&buffer[..len as usize]);
                if path.trim().is_empty() {
                    continue;
                }
                let path_buf = PathBuf::from(&path);
                let name = path_buf
                    .file_name()
                    .and_then(OsStr::to_str)
                    .unwrap_or(&path)
                    .to_string();
                let is_dir = path_buf.is_dir();
                results.push(EverythingResult { path, name, is_dir });
            }
            sort_results_by_relevance(&mut results, query);
            results.truncate(limit as usize);
            Ok(results)
        }
    }

    fn ensure_client_running(&self) -> bool {
        if self.client_started.load(Ordering::SeqCst) {
            return true;
        }
        if self
            .client_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return true;
        }

        let Some(exe) = self.client_exe.as_ref() else {
            self.client_started.store(false, Ordering::SeqCst);
            crate::logging::warn("everything", "Everything.exe not found");
            return false;
        };

        let mut command = Command::new(exe);
        command.current_dir(std::env::temp_dir());
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        match command.stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(_) => {
                crate::logging::info("everything", format!("started Everything client: {exe:?}"));
                true
            }
            Err(e) => {
                self.client_started.store(false, Ordering::SeqCst);
                crate::logging::warn("everything", format!("start Everything failed: {e}"));
                false
            }
        }
    }

    fn symbol<T>(&self, name: &[u8]) -> Result<Symbol<'_, T>, String> {
        unsafe {
            self.lib
                .get::<T>(name)
                .map_err(|e| format!("Everything SDK 缺少导出 {}: {e}", String::from_utf8_lossy(name)))
        }
    }

    fn last_error(&self) -> u32 {
        unsafe {
            self.lib
                .get::<GetLastError>(b"Everything_GetLastError\0")
                .map(|f| f())
                .unwrap_or(0)
        }
    }
}

/// 按文件名相关度排序：精确匹配 > 前缀匹配 > 名称包含 > 仅路径包含。
pub(crate) fn sort_results_by_relevance(results: &mut [EverythingResult], query: &str) {
    let needle = query.trim().to_ascii_lowercase();
    results.sort_by(|a, b| {
        relevance_rank(a, &needle)
            .cmp(&relevance_rank(b, &needle))
            .then_with(|| a.is_dir.cmp(&b.is_dir))
            .then_with(|| a.name.len().cmp(&b.name.len()))
            .then_with(|| a.path.len().cmp(&b.path.len()))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.path.to_ascii_lowercase().cmp(&b.path.to_ascii_lowercase()))
    });
}

fn relevance_rank(result: &EverythingResult, needle: &str) -> u8 {
    if needle.is_empty() {
        return 0;
    }
    let name = result.name.to_ascii_lowercase();
    if name == needle {
        0
    } else if name.starts_with(needle) {
        1
    } else if name.contains(needle) {
        2
    } else if result.path.to_ascii_lowercase().contains(needle) {
        3
    } else {
        4
    }
}

/// 未配置路径时的默认查找顺序：
/// `lib/`（可执行文件同级，开发环境回退数据根目录）→ 可执行文件目录 →
/// Everything 常见安装位置 → 系统 PATH。
fn default_dll_candidates() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = crate::paths::lib_dirs()
        .into_iter()
        .map(|dir| dir.join("Everything64.dll"))
        .collect();
    candidates.push(crate::paths::exe_dir().join("Everything64.dll"));
    candidates.push(PathBuf::from(r"C:\Program Files\Everything\Everything64.dll"));
    candidates.push(PathBuf::from("Everything64.dll"));
    candidates
}

fn resolve_dll_path(configured: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(configured.trim().trim_matches('"'));
    if path.extension().and_then(OsStr::to_str).is_some_and(|ext| ext.eq_ignore_ascii_case("dll")) {
        let is_everything64 = path
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.eq_ignore_ascii_case("Everything64.dll"));
        return if is_everything64 {
            Ok(path)
        } else {
            Err("仅支持加载 Everything64.dll".into())
        };
    }
    if path
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.eq_ignore_ascii_case("everything.exe"))
    {
        return Ok(path.parent().unwrap_or(Path::new("")).join("Everything64.dll"));
    }
    if path.is_dir() || path.extension().is_none() {
        return Ok(path.join("Everything64.dll"));
    }
    Ok(path
        .parent()
        .unwrap_or(Path::new(""))
        .join("Everything64.dll"))
}

/// 根据 Everything64.dll 的位置定位 Everything.exe。
/// 兼容 GeekDesk 插件目录结构：`.../EveryThing/lib/Everything64.dll`
/// 对应客户端 `.../EveryThing/64/Everything.exe`。
fn resolve_client_exe(dll_path: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    let mut current = dll_path.parent();
    for _ in 0..5 {
        let Some(dir) = current else { break };
        candidates.push(dir.join("Everything.exe"));
        candidates.push(dir.join("64").join("Everything.exe"));
        candidates.push(dir.join("32").join("Everything.exe"));
        candidates.push(dir.join("Plugins").join("Everything").join("Everything.exe"));
        candidates.push(
            dir.join("Plugins")
                .join("EveryThing")
                .join("64")
                .join("Everything.exe"),
        );
        candidates.push(
            dir.join("Plugins")
                .join("EveryThing")
                .join("32")
                .join("Everything.exe"),
        );
        current = dir.parent();
    }
    candidates.push(PathBuf::from(r"C:\Program Files\Everything\Everything.exe"));
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Everything\Everything.exe",
    ));
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::{resolve_dll_path, sort_results_by_relevance, EverythingResult};
    use std::path::PathBuf;

    #[test]
    fn resolves_everything_exe_to_sdk_dll() {
        let resolved = resolve_dll_path(r"C:\Program Files\Everything\Everything.exe").unwrap();
        assert_eq!(
            resolved,
            PathBuf::from(r"C:\Program Files\Everything\Everything64.dll")
        );
    }

    #[test]
    fn resolves_install_directory_to_sdk_dll() {
        let resolved = resolve_dll_path(r"D:\tools\Everything").unwrap();
        assert_eq!(
            resolved,
            PathBuf::from(r"D:\tools\Everything\Everything64.dll")
        );
    }

    #[test]
    fn resolves_explicit_dll_path() {
        let resolved = resolve_dll_path(r"D:\sdk\Everything64.dll").unwrap();
        assert_eq!(resolved, PathBuf::from(r"D:\sdk\Everything64.dll"));
    }

    #[test]
    fn empty_config_uses_path_lookup() {
        let resolved = resolve_dll_path("").unwrap();
        assert_eq!(resolved, PathBuf::from("Everything64.dll"));
    }

    #[test]
    fn sorts_file_results_by_relevance() {
        let mut results = vec![
            EverythingResult {
                path: r"D:\docs\report-2026.txt".into(),
                name: "report-2026.txt".into(),
                is_dir: false,
            },
            EverythingResult {
                path: r"D:\docs\note.txt".into(),
                name: "note.txt".into(),
                is_dir: false,
            },
            EverythingResult {
                path: r"D:\everything-config.txt".into(),
                name: "settings.json".into(),
                is_dir: false,
            },
            EverythingResult {
                path: r"D:\tools\Everything.exe".into(),
                name: "Everything.exe".into(),
                is_dir: false,
            },
        ];
        sort_results_by_relevance(&mut results, "everything");
        assert_eq!(results[0].name, "Everything.exe");
        assert_eq!(results[1].name, "settings.json");
        assert_eq!(results[2].name, "note.txt");
        assert_eq!(results[3].name, "report-2026.txt");
    }
}
