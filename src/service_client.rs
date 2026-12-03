//! 与高权限服务 `ToolboxService` 通信的轻量客户端。
//!
//! 服务不可用时返回 `Unavailable`，调用方可以回退到进程内 netsh 逻辑。

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING, ReadFile, WriteFile,
};
use windows::Win32::System::Pipes::{PIPE_READMODE_MESSAGE, SetNamedPipeHandleState};
use windows::core::HSTRING;

use crate::environment::{EnvScope, EnvSnapshot};
use crate::network_adapter::AdapterProfile;

const PIPE_NAME: &str = r"\\.\pipe\ToolboxService";
const MAX_MESSAGE: usize = 1024 * 1024;

/// 服务调用错误：不可用时可回退本地执行，其他错误应直接展示给用户。
#[derive(Debug)]
pub(crate) enum ServiceError {
    Unavailable,
    Failed(String),
}

#[derive(Serialize)]
struct Request<'a> {
    action: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<&'a AdapterProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    env: Option<EnvRequest<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hosts_text: Option<&'a str>,
}

/// hosts 内容快照。
pub(crate) struct HostsSnapshot {
    /// 文件全文。
    pub(crate) text: String,
    /// 实际文件路径（由服务返回，便于界面展示）。
    pub(crate) path: String,
}

/// 环境变量请求参数：作用域 + 变量名 + 值（列表操作只用作用域）。
#[derive(Serialize)]
struct EnvRequest<'a> {
    scope: &'a str,
    name: &'a str,
    value: &'a str,
}

#[derive(Deserialize)]
struct Response {
    ok: bool,
    message: String,
    #[serde(default)]
    data: Option<serde_json::Value>,
}

/// 服务响应：文本说明 + 可选的结构化数据。
struct Reply {
    message: String,
    data: Option<serde_json::Value>,
}

struct PipeHandle(HANDLE);

impl PipeHandle {
    fn as_raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for PipeHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// @Description: 通过高权限服务应用网卡预配置
pub(crate) fn apply_profile(profile: &AdapterProfile) -> Result<String, ServiceError> {
    let request = Request {
        action: "apply_profile",
        profile: Some(profile),
        env: None,
        hosts_text: None,
    };
    call(&request).map(|reply| reply.message)
}

// @Description: 通过高权限服务读取用户 / 系统环境变量
pub(crate) fn list_env_vars() -> Result<EnvSnapshot, ServiceError> {
    let request = Request {
        action: "env_list",
        profile: None,
        env: Some(EnvRequest { scope: "user", name: "", value: "" }),
        hosts_text: None,
    };
    let reply = call(&request)?;
    let data = reply
        .data
        .ok_or_else(|| ServiceError::Failed("服务未返回环境变量数据".into()))?;
    serde_json::from_value(data)
        .map_err(|e| ServiceError::Failed(format!("环境变量数据格式错误: {e}")))
}

// @Description: 通过高权限服务写入环境变量（新建或修改）
pub(crate) fn set_env_var(
    scope: EnvScope,
    name: &str,
    value: &str,
) -> Result<String, ServiceError> {
    let request = Request {
        action: "env_set",
        profile: None,
        env: Some(EnvRequest {
            scope: scope.setting_value(),
            name,
            value,
        }),
        hosts_text: None,
    };
    call(&request).map(|reply| reply.message)
}

// @Description: 通过高权限服务删除环境变量
pub(crate) fn delete_env_var(scope: EnvScope, name: &str) -> Result<String, ServiceError> {
    let request = Request {
        action: "env_delete",
        profile: None,
        env: Some(EnvRequest {
            scope: scope.setting_value(),
            name,
            value: "",
        }),
        hosts_text: None,
    };
    call(&request).map(|reply| reply.message)
}

// @Description: 通过高权限服务读取 hosts 文件
pub(crate) fn read_hosts() -> Result<HostsSnapshot, ServiceError> {
    let request = Request {
        action: "hosts_read",
        profile: None,
        env: None,
        hosts_text: None,
    };
    let reply = call(&request)?;
    let data = reply
        .data
        .ok_or_else(|| ServiceError::Failed("服务未返回 hosts 内容".into()))?;
    let text = data
        .get("text")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    let path = data
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    Ok(HostsSnapshot { text, path })
}

// @Description: 通过高权限服务写入 hosts 文件
pub(crate) fn write_hosts(text: &str) -> Result<String, ServiceError> {
    let request = Request {
        action: "hosts_write",
        profile: None,
        env: None,
        hosts_text: Some(text),
    };
    call(&request).map(|reply| reply.message)
}

fn call(request: &Request<'_>) -> Result<Reply, ServiceError> {
    let payload = serde_json::to_vec(request)
        .map_err(|e| ServiceError::Failed(format!("请求序列化失败: {e}")))?;
    if payload.len() > MAX_MESSAGE {
        return Err(ServiceError::Failed("请求过大".into()));
    }

    let pipe = connect_pipe()?;

    unsafe {
        SetNamedPipeHandleState(pipe.as_raw(), Some(&PIPE_READMODE_MESSAGE), None, None)
            .map_err(|e| ServiceError::Failed(format!("设置管道模式失败: {e:?}")))?;
    }

    let length = (payload.len() as u32).to_le_bytes();
    write_all(pipe.as_raw(), &length)?;
    write_all(pipe.as_raw(), &payload)?;

    let mut length_bytes = [0u8; 4];
    read_exact(pipe.as_raw(), &mut length_bytes)?;
    let response_len = u32::from_le_bytes(length_bytes) as usize;
    if response_len == 0 || response_len > MAX_MESSAGE {
        return Err(ServiceError::Failed("服务响应长度非法".into()));
    }
    let mut response_bytes = vec![0u8; response_len];
    read_exact(pipe.as_raw(), &mut response_bytes)?;

    let response: Response = serde_json::from_slice(&response_bytes)
        .map_err(|e| ServiceError::Failed(format!("服务响应格式错误: {e}")))?;
    if response.ok {
        Ok(Reply {
            message: response.message,
            data: response.data,
        })
    } else {
        Err(ServiceError::Failed(response.message))
    }
}

fn connect_pipe() -> Result<PipeHandle, ServiceError> {
    let pipe_name = HSTRING::from(PIPE_NAME);
    // 服务刚启动或正在重启时管道可能短暂不可用，做一次短重试。
    for attempt in 0..10 {
        let result = unsafe {
            CreateFileW(
                &pipe_name,
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        match result {
            Ok(raw) => return Ok(PipeHandle(raw)),
            Err(e) => {
                let code = e.code().0 as u32 & 0xFFFF;
                // 诊断：记录完整 HRESULT 与 GetLastError，便于定位
                let last = unsafe { windows::Win32::Foundation::GetLastError() };
                crate::logging::warn(
                    "service",
                    format!(
                        "打开管道失败: attempt={attempt} code={code} hresult=0x{:08X} last={:?}",
                        e.code().0 as u32,
                        last
                    ),
                );
                if attempt < 9 && (code == 2 || code == 231) {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                }
                break;
            }
        }
    }
    Err(ServiceError::Unavailable)
}

fn read_exact(pipe: HANDLE, buffer: &mut [u8]) -> Result<(), ServiceError> {
    let mut offset = 0usize;
    while offset < buffer.len() {
        let mut read = 0u32;
        unsafe {
            ReadFile(pipe, Some(&mut buffer[offset..]), Some(&mut read), None)
                .map_err(|e| ServiceError::Failed(format!("读取服务响应失败: {e:?}")))?;
        }
        if read == 0 {
            return Err(ServiceError::Failed("服务连接已关闭".into()));
        }
        offset += read as usize;
    }
    Ok(())
}

fn write_all(pipe: HANDLE, buffer: &[u8]) -> Result<(), ServiceError> {
    let mut offset = 0usize;
    while offset < buffer.len() {
        let mut written = 0u32;
        unsafe {
            WriteFile(pipe, Some(&buffer[offset..]), Some(&mut written), None)
                .map_err(|e| ServiceError::Failed(format!("写入服务请求失败: {e:?}")))?;
        }
        if written == 0 {
            return Err(ServiceError::Failed("写入服务请求失败".into()));
        }
        offset += written as usize;
    }
    Ok(())
}
