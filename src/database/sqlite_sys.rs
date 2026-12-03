//! SQLite 动态加载绑定。
//!
//! 设计要点：
//! - 每个 sqlite3_* 函数单独用 OnceLock 缓存函数指针
//! - 彻底移除任何"含函数指针字段"的结构体（Rust 2024 edition 中函数指针必须 non-null）
//! - 运行时加载 sqlite3.dll，搜索顺序：
//!   配置的自定义路径 → `lib/`（可执行文件同级，开发环境再回退数据根目录）
//!   → `<exe>/` → `<exe>/db/`（旧位置兼容） → PATH

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use libloading::{Library, Symbol};

// ---- SQLite 返回码 ----

pub const SQLITE_OK: i32 = 0;
pub const SQLITE_ROW: i32 = 100;
pub const SQLITE_DONE: i32 = 101;
pub const SQLITE_INTEGER: i32 = 1;
pub const SQLITE_REAL: i32 = 2;
pub const SQLITE_TEXT: i32 = 3;
pub const SQLITE_NULL: i32 = 5;

// ---- 不透明句柄 ----

#[repr(C)]
pub struct Sqlite3 {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct Sqlite3Stmt {
    _opaque: [u8; 0],
}

// ---- 每个函数用独立 OnceLock 缓存指针 ----

// 声明 sqlite3_errmsg 指针类型方便重用
type FnSqlite3Errmsg = unsafe extern "system" fn(*mut Sqlite3) -> *const i8;

static LIB: OnceLock<Library> = OnceLock::new();
static INIT_ERR: OnceLock<String> = OnceLock::new();

// 函数指针类型
type FnOpen = unsafe extern "system" fn(*const i8, *mut *mut Sqlite3) -> i32;
type FnClose = unsafe extern "system" fn(*mut Sqlite3) -> i32;
type FnExec = unsafe extern "system" fn(*mut Sqlite3, *const i8, *const std::ffi::c_void, *mut std::ffi::c_void, *mut *mut i8) -> i32;
type FnPrepare = unsafe extern "system" fn(*mut Sqlite3, *const i8, i32, *mut *mut Sqlite3Stmt, *mut *const i8) -> i32;
type FnStep = unsafe extern "system" fn(*mut Sqlite3Stmt) -> i32;
type FnFinalize = unsafe extern "system" fn(*mut Sqlite3Stmt) -> i32;
type FnBindInt64 = unsafe extern "system" fn(*mut Sqlite3Stmt, i32, i64) -> i32;
type FnBindDouble = unsafe extern "system" fn(*mut Sqlite3Stmt, i32, f64) -> i32;
type FnBindText = unsafe extern "system" fn(*mut Sqlite3Stmt, i32, *const i8, i32, Option<unsafe extern "system" fn(*mut std::ffi::c_void)>) -> i32;
type FnBindNull = unsafe extern "system" fn(*mut Sqlite3Stmt, i32) -> i32;
type FnColumnCount = unsafe extern "system" fn(*mut Sqlite3Stmt) -> i32;
type FnColumnType = unsafe extern "system" fn(*mut Sqlite3Stmt, i32) -> i32;
type FnColumnText = unsafe extern "system" fn(*mut Sqlite3Stmt, i32) -> *const i8;
type FnColumnInt64 = unsafe extern "system" fn(*mut Sqlite3Stmt, i32) -> i64;
type FnColumnDouble = unsafe extern "system" fn(*mut Sqlite3Stmt, i32) -> f64;
type FnLastInsertRowid = unsafe extern "system" fn(*mut Sqlite3) -> i64;
type FnChanges64 = unsafe extern "system" fn(*mut Sqlite3) -> i64;

// 用 usize 暂存（非 null），真正转换时显式 transmute
static SQLITE3_OPEN: OnceLock<usize> = OnceLock::new();
static SQLITE3_CLOSE: OnceLock<usize> = OnceLock::new();
static SQLITE3_EXEC: OnceLock<usize> = OnceLock::new();
static SQLITE3_PREPARE_V2: OnceLock<usize> = OnceLock::new();
static SQLITE3_STEP: OnceLock<usize> = OnceLock::new();
static SQLITE3_FINALIZE: OnceLock<usize> = OnceLock::new();
static SQLITE3_BIND_INT64: OnceLock<usize> = OnceLock::new();
static SQLITE3_BIND_DOUBLE: OnceLock<usize> = OnceLock::new();
static SQLITE3_BIND_TEXT: OnceLock<usize> = OnceLock::new();
static SQLITE3_BIND_NULL: OnceLock<usize> = OnceLock::new();
static SQLITE3_COLUMN_COUNT: OnceLock<usize> = OnceLock::new();
static SQLITE3_COLUMN_TYPE: OnceLock<usize> = OnceLock::new();
static SQLITE3_COLUMN_TEXT: OnceLock<usize> = OnceLock::new();
static SQLITE3_COLUMN_INT64: OnceLock<usize> = OnceLock::new();
static SQLITE3_COLUMN_DOUBLE: OnceLock<usize> = OnceLock::new();
static SQLITE3_LAST_INSERT_ROWID: OnceLock<usize> = OnceLock::new();
static SQLITE3_CHANGES64: OnceLock<usize> = OnceLock::new();
static SQLITE3_ERRMSG: OnceLock<usize> = OnceLock::new();

// ---- DLL 搜索与加载 ----

fn exe_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut d = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    // 向上追溯，跳过 target/<profile>/，直到找到第一个 db/ 子目录
    for _ in 0..6 {
        // 先检查当前目录是否有 db/
        if d.join("db").is_dir() {
            break;
        }
        // 如果当前目录名是 target 或 profile 名，继续向上
        let name = d.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let skip = matches!(name, "target" | "debug" | "release");
        if skip {
            if let Some(parent) = d.parent() {
                d = parent.to_path_buf();
            } else {
                break;
            }
            continue;
        }
        // 非 target/debug/release 但又没有 db/，也尝试向上
        if let Some(parent) = d.parent() {
            d = parent.to_path_buf();
        } else {
            break;
        }
    }
    d
}

fn load_sqlite_dll() -> Result<&'static Library, String> {
    // 先检查 INIT_ERR：如果之前加载失败过，直接返回缓存的错误
    if let Some(err) = INIT_ERR.get() {
        return Err(err.clone());
    }
    // 已经加载过（可能是之前部分成功）
    if let Some(lib) = LIB.get() {
        return Ok(lib);
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    // 1. 用户配置的自定义路径（可从系统已安装的 SQLite 复用，修改后重启生效）
    if let Some(custom) = crate::paths::read_ini("sqlite_dll") {
        let custom = PathBuf::from(custom.trim().trim_matches('"'));
        if custom.is_dir() {
            candidates.push(custom.join("sqlite3.dll"));
        } else {
            candidates.push(custom);
        }
    }
    // 2. 自带的 lib 目录（统一放置位置）
    for dir in crate::paths::lib_dirs() {
        candidates.push(dir.join("sqlite3.dll"));
    }
    // 3. 兼容旧位置与 PATH
    candidates.push(exe_dir().join("sqlite3.dll"));
    candidates.push(exe_dir().join("db").join("sqlite3.dll"));
    candidates.push(PathBuf::from("sqlite3.dll"));

    let mut last_err: Option<String> = None;
    for path in &candidates {
        match unsafe { Library::new(path.as_os_str()) } {
            Ok(lib) => {
                eprintln!("[sqlite] loaded from: {}", path.display());
                let _ = LIB.set(lib);
                return Ok(LIB.get().unwrap());
            }
            Err(e) => last_err = Some(format!("{}: {}", path.display(), e)),
        }
    }

    let err = format!(
        "无法加载 sqlite3.dll。\n已尝试：{}\n\n请将 sqlite3.dll 放到 lib/ 目录下，或在配置页指定已有 SQLite 的路径。",
        candidates.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
    );
    if let Some(e) = last_err {
        let _ = INIT_ERR.set(format!("{err}\n最后错误：{e}"));
    } else {
        let _ = INIT_ERR.set(err.clone());
    }
    Err(err)
}

// @Description: 加载所有 sqlite3_* 函数指针到各个 OnceLock
fn load_all_fns() -> Result<(), String> {
    let lib = load_sqlite_dll()?;
    // 每个 static OnceLock 单独设置（libloading::Library::get 不可直接批量）
    // 只设置还未初始化的
    load_one(lib, &SQLITE3_OPEN, b"sqlite3_open\0")?;
    load_one(lib, &SQLITE3_CLOSE, b"sqlite3_close\0")?;
    load_one(lib, &SQLITE3_EXEC, b"sqlite3_exec\0")?;
    load_one(lib, &SQLITE3_PREPARE_V2, b"sqlite3_prepare_v2\0")?;
    load_one(lib, &SQLITE3_STEP, b"sqlite3_step\0")?;
    load_one(lib, &SQLITE3_FINALIZE, b"sqlite3_finalize\0")?;
    load_one(lib, &SQLITE3_BIND_INT64, b"sqlite3_bind_int64\0")?;
    load_one(lib, &SQLITE3_BIND_DOUBLE, b"sqlite3_bind_double\0")?;
    load_one(lib, &SQLITE3_BIND_TEXT, b"sqlite3_bind_text\0")?;
    load_one(lib, &SQLITE3_BIND_NULL, b"sqlite3_bind_null\0")?;
    load_one(lib, &SQLITE3_COLUMN_COUNT, b"sqlite3_column_count\0")?;
    load_one(lib, &SQLITE3_COLUMN_TYPE, b"sqlite3_column_type\0")?;
    load_one(lib, &SQLITE3_COLUMN_TEXT, b"sqlite3_column_text\0")?;
    load_one(lib, &SQLITE3_COLUMN_INT64, b"sqlite3_column_int64\0")?;
    load_one(lib, &SQLITE3_COLUMN_DOUBLE, b"sqlite3_column_double\0")?;
    load_one(lib, &SQLITE3_LAST_INSERT_ROWID, b"sqlite3_last_insert_rowid\0")?;
    load_one(lib, &SQLITE3_CHANGES64, b"sqlite3_changes64\0")?;
    load_one(lib, &SQLITE3_ERRMSG, b"sqlite3_errmsg\0")?;
    Ok(())
}

// @Description: 从 Library 加载一个符号（存为 usize），幂等
fn load_one(lib: &Library, lock: &OnceLock<usize>, name: &[u8]) -> Result<(), String> {
    if lock.get().is_some() {
        return Ok(());
    }
    let ptr = unsafe {
        // Library::get 是 unsafe：从加载的库中取符号
        let sym: Symbol<unsafe extern "system" fn()> = lib.get(name).map_err(|e| {
            let nm = String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]);
            format!("symbol {}: {}", nm, e)
        })?;
        *sym as usize
    };
    let _ = lock.set(ptr);
    Ok(())
}

// @Description: 获取一个 sqlite3_* 函数指针（返回类型 T）。
//               自动触发 load_all_fns；失败则 panic（初始化 DLL 是硬依赖）
macro_rules! get_fn {
    ($static:ident: $ty:ty) => {{
        // 确保已加载（幂等）
        if let Err(e) = load_all_fns() {
            panic!("[sqlite] {e}");
        }
        let raw = $static.get().expect(&format!(
            "sqlite3_{} 函数指针未加载（加载流程异常）",
            stringify!($static).trim_start_matches("SQLITE3_").to_ascii_lowercase()
        ));
        unsafe { std::mem::transmute::<usize, $ty>(*raw) }
    }};
}

// ---- Rust 安全封装 ----

pub struct Connection {
    ptr: *mut Sqlite3,
}

// @Description: 打开（或创建）数据库文件
pub fn open(path: &Path) -> Result<Connection, String> {
    load_all_fns()?;
    let f_open: FnOpen = get_fn!(SQLITE3_OPEN: FnOpen);

    let c_path = std::ffi::CString::new(path.to_string_lossy().as_ref())
        .map_err(|e| format!("path encode: {e}"))?;
    let mut ptr: *mut Sqlite3 = std::ptr::null_mut();
    let rc = unsafe { f_open(c_path.as_ptr(), &mut ptr) };
    if rc != SQLITE_OK {
        let msg = if !ptr.is_null() {
            let f_errmsg: FnSqlite3Errmsg = get_fn!(SQLITE3_ERRMSG: FnSqlite3Errmsg);
            let c = unsafe { f_errmsg(ptr) };
            if c.is_null() { "unknown".to_string() } else {
                unsafe { std::ffi::CStr::from_ptr(c) }.to_string_lossy().to_string()
            }
        } else { "unknown".to_string() };
        if !ptr.is_null() {
            let f_close: FnClose = get_fn!(SQLITE3_CLOSE: FnClose);
            unsafe { f_close(ptr) };
        }
        return Err(format!("sqlite3_open({}): {}", path.display(), msg));
    }
    Ok(Connection { ptr })
}

impl Connection {
    // @Description: 执行不返回结果的 SQL（可含多条语句）
    pub fn exec_batch(&self, sql: &str) -> Result<(), String> {
        let f_exec: FnExec = get_fn!(SQLITE3_EXEC: FnExec);
        let c_sql = std::ffi::CString::new(sql).map_err(|e| format!("sql encode: {e}"))?;
        // 传 NULL 回调 + errmsg_ptr：不分配错误字符串
        let rc = unsafe {
            f_exec(
                self.ptr,
                c_sql.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != SQLITE_OK {
            return Err(format!("sqlite3_exec rc={}: {}", rc, self.errmsg()));
        }
        Ok(())
    }

    // @Description: 执行参数化 SQL，返回影响行数
    pub fn execute(&self, sql: &str, params: &[Param]) -> Result<i64, String> {
        let stmt = self.prepare(sql)?;
        stmt.bind(params)?;
        let f_step: FnStep = get_fn!(SQLITE3_STEP: FnStep);
        let f_finalize: FnFinalize = get_fn!(SQLITE3_FINALIZE: FnFinalize);
        let rc = unsafe { f_step(stmt.ptr) };
        unsafe { f_finalize(stmt.ptr) };
        std::mem::forget(stmt);
        if rc != SQLITE_DONE && rc != SQLITE_ROW {
            return Err(format!("sqlite3_step rc={}: {}", rc, self.errmsg()));
        }
        Ok(self.changes64())
    }

    // @Description: 执行查询，返回所有行（每行 Vec<Param>）
    //               列数由 sqlite3_column_count 确定，按真实列数读取
    pub fn query(&self, sql: &str, params: &[Param]) -> Result<Vec<Vec<Param>>, String> {
        let f_step: FnStep = get_fn!(SQLITE3_STEP: FnStep);
        let f_finalize: FnFinalize = get_fn!(SQLITE3_FINALIZE: FnFinalize);
        let f_column_count: FnColumnCount = get_fn!(SQLITE3_COLUMN_COUNT: FnColumnCount);
        let f_column_type: FnColumnType = get_fn!(SQLITE3_COLUMN_TYPE: FnColumnType);
        let f_column_text: FnColumnText = get_fn!(SQLITE3_COLUMN_TEXT: FnColumnText);
        let f_column_int64: FnColumnInt64 = get_fn!(SQLITE3_COLUMN_INT64: FnColumnInt64);
        let f_column_double: FnColumnDouble = get_fn!(SQLITE3_COLUMN_DOUBLE: FnColumnDouble);

        let stmt = self.prepare(sql)?;
        stmt.bind(params)?;

        // 真实的结果集列数
        let col_count = unsafe { f_column_count(stmt.ptr) };

        let mut rows = Vec::new();
        loop {
            let rc = unsafe { f_step(stmt.ptr) };
            match rc {
                SQLITE_ROW => {
                    let mut row = Vec::with_capacity(col_count as usize);
                    for col_idx in 0..col_count {
                        let t = unsafe { f_column_type(stmt.ptr, col_idx) };
                        let val = match t {
                            SQLITE_NULL => Param::Null,
                            SQLITE_INTEGER => {
                                let v = unsafe { f_column_int64(stmt.ptr, col_idx) };
                                Param::Int64(v)
                            }
                            SQLITE_REAL => {
                                let v = unsafe { f_column_double(stmt.ptr, col_idx) };
                                Param::Float(v)
                            }
                            SQLITE_TEXT => {
                                let c = unsafe { f_column_text(stmt.ptr, col_idx) };
                                if c.is_null() {
                                    Param::Null
                                } else {
                                    let s = unsafe { std::ffi::CStr::from_ptr(c) }
                                        .to_string_lossy()
                                        .to_string();
                                    Param::Text(s)
                                }
                            }
                            _ => Param::Null,
                        };
                        row.push(val);
                    }
                    rows.push(row);
                }
                SQLITE_DONE => break,
                other => {
                    unsafe { f_finalize(stmt.ptr) };
                    std::mem::forget(stmt);
                    return Err(format!("sqlite3_step rc={other}: {}", self.errmsg()));
                }
            }
        }
        unsafe { f_finalize(stmt.ptr) };
        std::mem::forget(stmt);
        Ok(rows)
    }

    fn prepare(&self, sql: &str) -> Result<Stmt, String> {
        let f_prepare: FnPrepare = get_fn!(SQLITE3_PREPARE_V2: FnPrepare);
        let c_sql = std::ffi::CString::new(sql).map_err(|e| format!("sql encode: {e}"))?;
        let mut ptr: *mut Sqlite3Stmt = std::ptr::null_mut();
        let rc = unsafe { f_prepare(self.ptr, c_sql.as_ptr(), -1, &mut ptr, std::ptr::null_mut()) };
        if rc != SQLITE_OK {
            return Err(format!("prepare rc={}: {}", rc, self.errmsg()));
        }
        Ok(Stmt { ptr })
    }

    pub fn last_insert_rowid(&self) -> i64 {
        let f: FnLastInsertRowid = get_fn!(SQLITE3_LAST_INSERT_ROWID: FnLastInsertRowid);
        unsafe { f(self.ptr) }
    }

    pub fn changes64(&self) -> i64 {
        let f: FnChanges64 = get_fn!(SQLITE3_CHANGES64: FnChanges64);
        unsafe { f(self.ptr) }
    }

    pub fn errmsg(&self) -> String {
        let f: FnSqlite3Errmsg = get_fn!(SQLITE3_ERRMSG: FnSqlite3Errmsg);
        let c = unsafe { f(self.ptr) };
        if c.is_null() {
            return String::new();
        }
        unsafe { std::ffi::CStr::from_ptr(c) }.to_string_lossy().to_string()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // 安全获取 sqlite3_close：加载失败则跳过
        unsafe {
            if let Some(ptr) = SQLITE3_CLOSE.get() {
                let f_close: FnClose = std::mem::transmute::<usize, FnClose>(*ptr);
                f_close(self.ptr);
            }
        }
    }
}

// ---- Stmt ----

pub struct Stmt {
    ptr: *mut Sqlite3Stmt,
}

impl Stmt {
    fn bind(&self, params: &[Param]) -> Result<(), String> {
        let f_bind_int64: FnBindInt64 = get_fn!(SQLITE3_BIND_INT64: FnBindInt64);
        let f_bind_double: FnBindDouble = get_fn!(SQLITE3_BIND_DOUBLE: FnBindDouble);
        let f_bind_text: FnBindText = get_fn!(SQLITE3_BIND_TEXT: FnBindText);
        let f_bind_null: FnBindNull = get_fn!(SQLITE3_BIND_NULL: FnBindNull);

        // SQLITE_TRANSIENT：让 sqlite3_bind_text 内部立即复制字符串，避免 CString drop 后的悬空指针
        let sqlite_transient: Option<unsafe extern "system" fn(*mut std::ffi::c_void)> =
            Some(unsafe { std::mem::transmute::<usize, unsafe extern "system" fn(*mut std::ffi::c_void)>(-1isize as usize) });

        for (i, p) in params.iter().enumerate() {
            let idx = (i + 1) as i32;
            match p {
                Param::Null => unsafe { f_bind_null(self.ptr, idx) },
                Param::Int(v) => unsafe { f_bind_int64(self.ptr, idx, *v as i64) },
                Param::Int64(v) => unsafe { f_bind_int64(self.ptr, idx, *v) },
                Param::Float(v) => unsafe { f_bind_double(self.ptr, idx, *v) },
                Param::Text(s) => {
                    let c = std::ffi::CString::new(s.as_str())
                        .map_err(|e| format!("param encode: {e}"))?;
                    unsafe { f_bind_text(self.ptr, idx, c.as_ptr(), -1, sqlite_transient) }
                }
            };
        }
        Ok(())
    }
}

impl Drop for Stmt {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                if let Some(ptr) = SQLITE3_FINALIZE.get() {
                    let f: FnFinalize = std::mem::transmute::<usize, FnFinalize>(*ptr);
                    f(self.ptr);
                }
            }
        }
    }
}

// ---- Param ----

#[derive(Debug, Clone)]
pub enum Param {
    Null,
    Int(i32),
    Int64(i64),
    Float(f64),
    Text(String),
}

impl From<i32> for Param { fn from(v: i32) -> Self { Param::Int(v) } }
impl From<i64> for Param { fn from(v: i64) -> Self { Param::Int64(v) } }
impl From<String> for Param { fn from(v: String) -> Self { Param::Text(v) } }
impl From<&str> for Param { fn from(v: &str) -> Self { Param::Text(v.to_string()) } }
impl From<Option<&str>> for Param {
    fn from(v: Option<&str>) -> Self {
        match v { Some(s) => Param::Text(s.to_string()), None => Param::Null }
    }
}
impl From<Option<String>> for Param {
    fn from(v: Option<String>) -> Self {
        match v { Some(s) => Param::Text(s), None => Param::Null }
    }
}
impl From<Option<i64>> for Param {
    fn from(v: Option<i64>) -> Self {
        match v { Some(i) => Param::Int64(i), None => Param::Null }
    }
}

pub fn as_i64(p: &Param) -> Option<i64> {
    match p { Param::Int(v) => Some(*v as i64), Param::Int64(v) => Some(*v), _ => None }
}
pub fn as_string(p: &Param) -> Option<String> {
    match p { Param::Text(s) => Some(s.clone()), _ => None }
}
pub fn as_opt_string(p: &Param) -> Option<String> {
    match p { Param::Null => None, Param::Text(s) => Some(s.clone()), _ => None }
}
