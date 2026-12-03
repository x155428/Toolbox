//! 环境变量读写：系统变量（HKLM）与指定用户变量（HKU\<SID>）。
//!
//! 服务以 LocalSystem 运行，用户变量不能走 `HKEY_CURRENT_USER`
//! （那指向 SYSTEM 自己的配置单元），必须按调用方进程的用户 SID
//! 打开 `HKEY_USERS\<SID>\Environment`。

use serde::Serialize;
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_READ, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SAM_FLAGS,
    REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::core::{HSTRING, PWSTR};

/// 系统环境变量所在的注册表位置。
const SYSTEM_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
/// 关键变量：允许修改，但不允许删除 / 改名，避免把系统改坏。
const PROTECTED_NAME: &str = "path";
/// 环境变量名的长度上限（Windows 允许很长，这里给一个足够的缓冲）。
const MAX_NAME_CHARS: usize = 1024;

/// 一个环境变量。
#[derive(Debug, Serialize)]
pub(crate) struct EnvEntry {
    pub name: String,
    pub value: String,
    /// 是否为 REG_EXPAND_SZ（值里含 %VAR% 引用，展开由使用方负责）。
    pub expand: bool,
}

#[derive(Clone, Copy)]
enum Scope {
    User,
    System,
}

impl Scope {
    fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "user" => Ok(Self::User),
            "system" => Ok(Self::System),
            other => Err(format!("未知的环境变量作用域: {other}")),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::User => "用户",
            Self::System => "系统",
        }
    }
}

/// 读取用户变量与系统变量（各自按名称排序）。
pub(crate) fn list(sid: &str) -> Result<(Vec<EnvEntry>, Vec<EnvEntry>), String> {
    let user = read_scope(Scope::User, sid)?;
    let system = read_scope(Scope::System, sid)?;
    Ok((user, system))
}

/// 新建或修改变量；值含 `%NAME%` 时写成 REG_EXPAND_SZ，否则用 REG_SZ，
/// 修改已有变量时保持其原有类型。
pub(crate) fn set(sid: &str, scope: &str, name: &str, value: &str) -> Result<String, String> {
    let scope = Scope::parse(scope)?;
    let name = validate_name(name)?;
    validate_value(value)?;

    let key = open(scope, sid, KEY_READ | KEY_SET_VALUE)?;
    let result = (|| {
        let kind = existing_type(key, name).unwrap_or(if value.contains('%') {
            REG_EXPAND_SZ
        } else {
            REG_SZ
        });
        write_value(key, name, value, kind)
    })();
    unsafe {
        let _ = RegCloseKey(key);
    }
    result?;
    Ok(format!("已保存{}变量「{name}」", scope.label()))
}

/// 删除变量（Path 等关键变量不允许删除）。
pub(crate) fn delete(sid: &str, scope: &str, name: &str) -> Result<String, String> {
    let scope = Scope::parse(scope)?;
    let name = validate_name(name)?;
    if name.eq_ignore_ascii_case(PROTECTED_NAME) {
        return Err("Path 是关键变量，不允许删除（可直接修改值）".into());
    }

    let key = open(scope, sid, KEY_SET_VALUE)?;
    let result = (|| {
        let name_w = HSTRING::from(name);
        let status = unsafe { RegDeleteValueW(key, &name_w) };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!(
                "删除{}变量「{name}」失败（错误码 {}）",
                scope.label(),
                status.0
            ))
        }
    })();
    unsafe {
        let _ = RegCloseKey(key);
    }
    result?;
    Ok(format!("已删除{}变量「{name}」", scope.label()))
}

fn read_scope(scope: Scope, sid: &str) -> Result<Vec<EnvEntry>, String> {
    let key = open(scope, sid, KEY_READ)?;
    let result = read_values(key);
    unsafe {
        let _ = RegCloseKey(key);
    }
    let mut entries = result?;
    entries.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    Ok(entries)
}

fn open(scope: Scope, sid: &str, access: REG_SAM_FLAGS) -> Result<HKEY, String> {
    let (root, subkey) = match scope {
        Scope::System => (HKEY_LOCAL_MACHINE, HSTRING::from(SYSTEM_KEY)),
        Scope::User => {
            if sid.trim().is_empty() {
                return Err("无法确定当前用户的 SID".into());
            }
            (HKEY_USERS, HSTRING::from(format!(r"{sid}\Environment")))
        }
    };

    let mut key = HKEY::default();
    let status = unsafe { RegOpenKeyExW(root, &subkey, Some(0), access, &mut key) };
    if status == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(format!(
            "无法打开{}环境变量注册表键（错误码 {}）",
            scope.label(),
            status.0
        ))
    }
}

fn read_values(key: HKEY) -> Result<Vec<EnvEntry>, String> {
    let mut entries = Vec::new();
    let mut index = 0u32;

    loop {
        let mut name = vec![0u16; MAX_NAME_CHARS];
        let mut name_len = name.len() as u32;
        let mut kind_raw = 0u32;
        let mut data_len = 0u32;

        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut kind_raw),
                None,
                Some(&mut data_len),
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status != ERROR_SUCCESS {
            return Err(format!("枚举环境变量失败（错误码 {}）", status.0));
        }
        index += 1;

        let kind = REG_VALUE_TYPE(kind_raw);
        // 只处理字符串类型：其他类型（如 REG_MULTI_SZ）原样保留，不在 UI 中展示，
        // 避免写回时把系统需要的二进制格式改坏。
        if kind != REG_SZ && kind != REG_EXPAND_SZ {
            continue;
        }

        let name = String::from_utf16_lossy(&name[..name_len as usize]);
        let mut data = vec![0u8; data_len as usize];
        let mut real_len = data_len;
        let name_w = HSTRING::from(name.as_str());
        let status = unsafe {
            RegQueryValueExW(
                key,
                &name_w,
                None,
                None,
                Some(data.as_mut_ptr()),
                Some(&mut real_len),
            )
        };
        if status != ERROR_SUCCESS {
            // 单个值读取失败不影响其他变量。
            continue;
        }

        entries.push(EnvEntry {
            name,
            value: utf16_bytes_to_string(&data[..real_len as usize]),
            expand: kind == REG_EXPAND_SZ,
        });
    }

    Ok(entries)
}

fn existing_type(key: HKEY, name: &str) -> Option<REG_VALUE_TYPE> {
    let name_w = HSTRING::from(name);
    let mut kind = REG_SZ;
    let status = unsafe { RegQueryValueExW(key, &name_w, None, Some(&mut kind), None, None) };
    if status == ERROR_SUCCESS && (kind == REG_SZ || kind == REG_EXPAND_SZ) {
        Some(kind)
    } else {
        None
    }
}

fn write_value(key: HKEY, name: &str, value: &str, kind: REG_VALUE_TYPE) -> Result<(), String> {
    let name_w = HSTRING::from(name);
    let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: wide 在调用期间保持存活，长度按字节数传入。
    let bytes = unsafe {
        std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * std::mem::size_of::<u16>())
    };
    let status = unsafe { RegSetValueExW(key, &name_w, None, kind, Some(bytes)) };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "写入环境变量「{name}」失败（错误码 {}）",
            status.0
        ))
    }
}

fn utf16_bytes_to_string(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

fn validate_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("变量名不能为空".into());
    }
    if name.contains('=') {
        return Err("变量名不能包含 =".into());
    }
    if name.contains('\0') {
        return Err("变量名不能包含空字符".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err("变量名过长".into());
    }
    Ok(name)
}

fn validate_value(value: &str) -> Result<(), String> {
    if value.contains('\0') {
        return Err("变量值不能包含空字符".into());
    }
    if value.len() > 32 * 1024 {
        return Err("变量值过长".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 只读校验：系统变量对普通用户可见，可直接枚举（不写注册表）。
    #[test]
    fn system_variables_can_be_enumerated() {
        let entries = read_scope(Scope::System, "").expect("读取系统环境变量失败");
        assert!(!entries.is_empty(), "系统环境变量不应为空");
        assert!(
            entries.iter().any(|entry| entry.name.eq_ignore_ascii_case("path")),
            "系统变量里应包含 Path"
        );
    }

    #[test]
    fn utf16_value_stops_at_first_nul() {
        let bytes = [b'a', 0, b'b', 0, 0, 0, b'c', 0];
        assert_eq!(utf16_bytes_to_string(&bytes), "ab");
    }

    #[test]
    fn name_validation_rejects_invalid_names() {
        assert!(validate_name("").is_err());
        assert!(validate_name("A=B").is_err());
        assert!(validate_name("  ").is_err());
        assert_eq!(validate_name(" JAVA_HOME ").unwrap(), "JAVA_HOME");
    }

    // 校验「按调用方进程取用户 SID」的链路：进程 / 令牌 / SID 转换。
    #[test]
    fn client_sid_resolves_for_current_process() {
        use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_MESSAGE, PIPE_TYPE_MESSAGE,
            PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        };

        let path = format!(
            r"\\.\pipe\toolbox_env_sid_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let name = HSTRING::from(path.as_str());
        let server = unsafe {
            CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                None,
            )
        };
        assert!(!server.is_invalid(), "创建测试管道失败");

        let client = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("连接测试管道失败");
        // 客户端可能先连上，ConnectNamedPipe 返回 ERROR_PIPE_CONNECTED 属于正常
        let _ = unsafe { ConnectNamedPipe(server, None) };

        let sid = super::super::client_user_sid(server).expect("获取调用方 SID 失败");
        assert!(sid.starts_with("S-1-"), "SID 格式异常: {sid}");

        drop(client);
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(server);
        }
    }

    // 管道协议端到端：env_list 请求 -> dispatch -> 响应 JSON。
    #[test]
    fn env_list_request_round_trips() {
        use std::io::{Read, Write};

        use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_MESSAGE, PIPE_TYPE_MESSAGE,
            PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        };

        let path = format!(
            r"\\.\pipe\toolbox_env_list_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let name = HSTRING::from(path.as_str());
        let server = unsafe {
            CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                8192,
                8192,
                0,
                None,
            )
        };
        assert!(!server.is_invalid(), "创建测试管道失败");

        let client = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("连接测试管道失败");
        let _ = unsafe { ConnectNamedPipe(server, None) };

        // HANDLE 不是 Send：把原始值带进线程，再还原成句柄
        let server_raw = server.0 as isize;
        let worker = std::thread::spawn(move || {
            let server = windows::Win32::Foundation::HANDLE(
                server_raw as *mut core::ffi::c_void,
            );
            super::super::handle_client(server)
        });

        let mut client = client;
        let request = br#"{"action":"env_list","env":{"scope":"user"}}"#;
        client
            .write_all(&(request.len() as u32).to_le_bytes())
            .unwrap();
        client.write_all(request).unwrap();

        let mut length = [0u8; 4];
        client.read_exact(&mut length).unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(length) as usize];
        client.read_exact(&mut body).unwrap();

        let response: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(response["ok"], true, "响应失败: {response}");
        assert!(
            response["data"]["user"].is_array(),
            "缺少用户变量列表: {response}"
        );
        assert!(
            response["data"]["system"].is_array(),
            "缺少系统变量列表: {response}"
        );

        worker
            .join()
            .expect("服务端处理线程失败")
            .expect("服务端处理请求失败");
        drop(client);
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(server);
        }
    }
}
