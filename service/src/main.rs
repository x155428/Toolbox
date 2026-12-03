//! Toolbox 高权限服务。
//!
//! 以 LocalSystem 运行，通过命名管道接收工具箱进程的请求，在 SYSTEM 权限下
//! 修改网卡配置、读写环境变量（注册表），并把结果回传给客户端。
//!
//! 协议：长度前缀（u32 LE）+ JSON；请求/响应均为一条消息。

mod envvars;
mod hosts;
mod netcfg;

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_OVERLAPPED, FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
    PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Services::{
    RegisterServiceCtrlHandlerW, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_SHUTDOWN,
    SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS,
    SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW,
    SERVICE_WIN32_OWN_PROCESS, SetServiceStatus, StartServiceCtrlDispatcherW,
};
use windows::Win32::System::Threading::{
    CreateEventW, INFINITE, QueryFullProcessImageNameW, SetEvent, WaitForMultipleObjects,
};
use windows::core::HSTRING;

const SERVICE_NAME: &str = "ToolboxService";
const PIPE_NAME: &str = r"\\.\pipe\ToolboxService";
/// CREATE_NO_WINDOW：避免 netsh / control 弹出黑色控制台窗口。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_MESSAGE: usize = 1024 * 1024;

static STOP_EVENT: AtomicIsize = AtomicIsize::new(0);
static STATUS_HANDLE: AtomicIsize = AtomicIsize::new(0);

fn handle_from_isize(value: isize) -> HANDLE {
    HANDLE(value as *mut core::ffi::c_void)
}

fn status_handle_from_isize(value: isize) -> SERVICE_STATUS_HANDLE {
    SERVICE_STATUS_HANDLE(value as *mut core::ffi::c_void)
}

fn is_valid(handle: HANDLE) -> bool {
    !handle.is_invalid() && handle.0 as isize != 0
}

fn is_valid_status(handle: SERVICE_STATUS_HANDLE) -> bool {
    !handle.is_invalid() && handle.0 as isize != 0
}

/// Win32 错误可能以 HRESULT 形式返回（0x8007xxxx），取低 16 位还原错误码。
fn win32_code(error: &windows::core::Error) -> u32 {
    error.code().0 as u32 & 0xFFFF
}

fn close(handle: HANDLE) {
    if is_valid(handle) {
        unsafe {
            let _ = CloseHandle(handle);
        }
    }
}

#[derive(Debug, Deserialize)]
struct Request {
    #[serde(default)]
    action: String,
    #[serde(default)]
    profile: Option<ProfilePayload>,
    #[serde(default)]
    env: Option<EnvPayload>,
    #[serde(default)]
    hosts_text: Option<String>,
}

/// 环境变量请求：作用域（user / system）+ 变量名 + 值。
#[derive(Debug, Deserialize)]
struct EnvPayload {
    #[serde(default)]
    scope: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: String,
}

#[derive(Debug, Deserialize)]
struct ProfilePayload {
    /// 网卡友好名称：仅用于展示
    #[serde(default)]
    adapter: String,
    /// 网卡 GUID：配置文件中的持久标识，优先于友好名称
    #[serde(default)]
    adapter_guid: String,
    #[serde(default = "default_true")]
    ip_enabled: bool,
    #[serde(default)]
    dhcp: bool,
    #[serde(default)]
    ip: String,
    #[serde(default)]
    mask: String,
    /// 网关地址列表；仅静态 IP 模式下生效，空列表 = 无网关
    #[serde(default)]
    gateways: Vec<String>,
    /// 接口跃点数（缺失 = 自动）
    #[serde(default)]
    metric: Option<u32>,
    #[serde(default = "default_true")]
    dns_enabled: bool,
    #[serde(default = "default_true")]
    dns_dhcp: bool,
    #[serde(default)]
    dns1: String,
    #[serde(default)]
    dns2: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize)]
struct Response {
    ok: bool,
    message: String,
    /// 结构化数据（如环境变量列表）；普通操作不返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<serde_json::Value>,
}

impl Response {
    fn success(message: impl Into<String>) -> Self {
        Self { ok: true, message: message.into(), data: None }
    }

    fn success_with_data(message: impl Into<String>, data: serde_json::Value) -> Self {
        Self { ok: true, message: message.into(), data: Some(data) }
    }

    fn failure(message: impl Into<String>) -> Self {
        Self { ok: false, message: message.into(), data: None }
    }
}

fn main() {
    let console = std::env::args().any(|arg| arg.eq_ignore_ascii_case("--console"));
    if console {
        run_console();
        return;
    }
    if let Err(e) = run_as_service() {
        eprintln!("service dispatcher failed: {e:?}");
    }
}

fn run_console() {
    let stop = unsafe { CreateEventW(None, true, false, None) }.expect("CreateEventW failed");
    STOP_EVENT.store(stop.0 as isize, Ordering::SeqCst);
    println!("ToolboxService console mode. Pipe: {PIPE_NAME}");
    run_pipe_server(stop);
    close(stop);
}

fn run_as_service() -> windows::core::Result<()> {
    let name = HSTRING::from(SERVICE_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: windows::core::PWSTR::from_raw(name.as_ptr() as *mut u16),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }
}

unsafe extern "system" fn service_main(_argc: u32, _argv: *mut windows::core::PWSTR) {
    let name = HSTRING::from(SERVICE_NAME);
    let status_handle = match unsafe {
        RegisterServiceCtrlHandlerW(&name, Some(service_ctrl_handler))
    } {
        Ok(handle) => handle,
        Err(_) => return,
    };
    STATUS_HANDLE.store(status_handle.0 as isize, Ordering::SeqCst);

    update_status(status_handle, SERVICE_START_PENDING, 0, 1000);

    let stop = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(handle) => handle,
        Err(_) => {
            update_status(status_handle, SERVICE_STOPPED, 0, 0);
            return;
        }
    };
    STOP_EVENT.store(stop.0 as isize, Ordering::SeqCst);

    update_status(status_handle, SERVICE_RUNNING, SERVICE_ACCEPT_STOP, 0);
    run_pipe_server(stop);
    close(stop);

    STOP_EVENT.store(0, Ordering::SeqCst);
    STATUS_HANDLE.store(0, Ordering::SeqCst);
    update_status(status_handle, SERVICE_STOPPED, 0, 0);
}

unsafe extern "system" fn service_ctrl_handler(control: u32) {
    if control == SERVICE_CONTROL_STOP || control == SERVICE_CONTROL_SHUTDOWN {
        let stop = handle_from_isize(STOP_EVENT.load(Ordering::SeqCst));
        if is_valid(stop) {
            unsafe {
                let _ = SetEvent(stop);
            }
        }
        let status = status_handle_from_isize(STATUS_HANDLE.load(Ordering::SeqCst));
        if is_valid_status(status) {
            update_status(status, SERVICE_STOP_PENDING, 0, 3000);
        }
    }
}

fn update_status(handle: SERVICE_STATUS_HANDLE, state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE, controls: u32, wait_hint: u32) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: controls,
        dwWin32ExitCode: 0,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: wait_hint,
    };
    unsafe {
        let _ = SetServiceStatus(handle, &status);
    }
}

fn run_pipe_server(stop_event: HANDLE) {
    loop {
        let server = match create_pipe_instance() {
            Ok(handle) => handle,
            Err(e) => {
                eprintln!("create pipe failed: {e}");
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
        };

        let connect_event = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(handle) => handle,
            Err(_) => {
                close(server);
                continue;
            }
        };
        let mut overlapped = OVERLAPPED::default();
        overlapped.hEvent = connect_event;

        let mut connected = false;
        unsafe {
            match ConnectNamedPipe(server, Some(&mut overlapped)) {
                Ok(_) => connected = true,
                Err(err)
                    if win32_code(&err)
                        == windows::Win32::Foundation::ERROR_PIPE_CONNECTED.0 =>
                {
                    connected = true;
                }
                Err(err)
                    if win32_code(&err)
                        == windows::Win32::Foundation::ERROR_IO_PENDING.0 =>
                {
                    let wait = WaitForMultipleObjects(
                        &[connect_event, stop_event],
                        false,
                        INFINITE,
                    );
                    if wait.0 == WAIT_OBJECT_0.0 + 1 {
                        let _ = CancelIoEx(server, Some(&overlapped));
                        close(connect_event);
                        close(server);
                        return;
                    }
                    let mut transferred = 0u32;
                    match GetOverlappedResult(server, &overlapped, &mut transferred, true) {
                        Ok(()) => connected = true,
                        Err(e) => eprintln!("GetOverlappedResult failed: {e:?}"),
                    }
                }
                Err(e) => eprintln!("ConnectNamedPipe failed: {e:?}"),
            }
        }
        close(connect_event);

        if connected {
            if let Err(e) = handle_client(server) {
                eprintln!("handle_client failed: {e}");
            }
            unsafe {
                let _ = DisconnectNamedPipe(server);
            }
        }
        close(server);
    }
}

fn create_pipe_instance() -> windows::core::Result<HANDLE> {
    // 仅本机访问：SYSTEM / Administrators / 交互用户 / 已认证用户 可完全控制。
    // 去掉 WD (World/Everyone) 防止任意匿名进程调用高权限接口；
    // 远程访问本来就被命名空间限制（\\.\pipe 仅本机）。
    //
    // 末尾的 S:(ML;;NW;;;LW) 是必须的：服务以 LocalSystem 运行，管道默认会被
    // 打上 System 完整性标签，普通（Medium 完整性）的 toolbox.exe 只能读不能写，
    // CreateFileW 申请 GENERIC_READ|GENERIC_WRITE 时会直接返回 ERROR_ACCESS_DENIED(5)，
    // 表现为「连接不到服务端」。显式把对象标签降到 Low 并保留 no-write-up，
    // 保证不同完整性级别的调用方都能收发；访问控制仍由上面 DACL 限定在本机用户。
    let sddl = HSTRING::from(
        "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;IU)(A;;GA;;;AU)S:(ML;;NW;;;LW)",
    );
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &sddl,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let pipe_name = HSTRING::from(PIPE_NAME);
    let pipe = unsafe {
        CreateNamedPipeW(
            &pipe_name,
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            8192,
            8192,
            0,
            Some(&attributes),
        )
    };
    if pipe.is_invalid() {
        Err(windows::core::Error::from_thread())
    } else {
        Ok(pipe)
    }
}

fn handle_client(pipe: HANDLE) -> Result<(), String> {
    // 先验证调用方进程路径——只有 toolbox.exe / toolbox_service.exe 合法。
    // 其他任意程序连上（即使绕过 SDDL）也会被直接拒绝。
    match validate_client_process(pipe) {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("[security] 非法进程尝试访问管道，已拒绝");
            let response = Response::failure("Access denied: caller process not whitelisted");
            let payload = serde_json::to_vec(&response).map_err(|e| e.to_string())?;
            let _ = write_message(pipe, &payload);
            let _ = unsafe { FlushFileBuffers(pipe) };
            return Ok(());
        }
        Err(e) => {
            eprintln!("[security] 无法验证调用方进程: {e}");
            let response = Response::failure(format!("Access denied: {e}"));
            let payload = serde_json::to_vec(&response).map_err(|e| e.to_string())?;
            let _ = write_message(pipe, &payload);
            let _ = unsafe { FlushFileBuffers(pipe) };
            return Ok(());
        }
    }

    let bytes = read_message(pipe)?;
    let response = match serde_json::from_slice::<Request>(&bytes) {
        Ok(request) => dispatch(&request, pipe),
        Err(e) => Response::failure(format!("请求格式错误: {e}")),
    };
    let payload = serde_json::to_vec(&response).map_err(|e| e.to_string())?;
    write_message(pipe, &payload)?;
    unsafe {
        let _ = FlushFileBuffers(pipe);
    }
    Ok(())
}

/// 校验调用方进程的 exe 文件名是否在白名单内。
///
/// 允许的只有 toolbox.exe（主程序）和 toolbox_service.exe（服务自身，
/// 仅 console 模式调试时才会通过管道调自己）。任何其他进程一律拒绝。
fn validate_client_process(pipe: HANDLE) -> Result<bool, String> {
    use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::core::PWSTR;

    let mut pid = 0u32;
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) }
        .map_err(|e| format!("无法获取调用方进程: {e:?}"))?;

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| format!("无法打开调用方进程(pid={pid}): {e:?}"))?;

    let result = (|| -> Result<bool, String> {
        // 直接用固定 512 长度，跳过探测（Windows MAX_PATH=260，留有余量）
        let mut buf = vec![0u16; 512];
        let mut len = 512u32;
        unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .map_err(|e| format!("QueryFullProcessImageNameW: {e:?}"))?;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let name = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        // 白名单：主程序 + 服务自身（console 模式调试用）
        Ok(name == "toolbox.exe" || name == "toolbox_service.exe")
    })();

    unsafe {
        let _ = CloseHandle(process);
    }
    result
}

fn dispatch(request: &Request, pipe: HANDLE) -> Response {
    match request.action.as_str() {
        "ping" => Response::success("pong"),
        "wmi_probe" => match netcfg::probe_wmi() {
            Ok(message) => Response::success(message),
            Err(message) => Response::failure(message),
        },
        "apply_profile" => match &request.profile {
            Some(profile) => {
                let params = netcfg::ApplyParams {
                    adapter: profile.adapter.clone(),
                    adapter_guid: profile.adapter_guid.clone(),
                    ip_enabled: profile.ip_enabled,
                    dhcp: profile.dhcp,
                    ip: profile.ip.clone(),
                    mask: profile.mask.clone(),
                    gateways: profile.gateways.clone(),
                    metric: profile.metric,
                    dns_enabled: profile.dns_enabled,
                    dns_dhcp: profile.dns_dhcp,
                    dns1: profile.dns1.clone(),
                    dns2: profile.dns2.clone(),
                };
                match netcfg::apply_profile(&params) {
                    Ok(message) => Response::success(message),
                    Err(message) => Response::failure(message),
                }
            }
            None => Response::failure("缺少 profile 参数"),
        },
        // ---- 环境变量：读写注册表，用户变量写入「调用方用户」的配置单元 ----
        "env_list" => match client_user_sid(pipe) {
            Ok(sid) => match envvars::list(&sid) {
                Ok((user, system)) => Response::success_with_data(
                    format!("已读取 {} 个环境变量", user.len() + system.len()),
                    serde_json::json!({ "user": user, "system": system }),
                ),
                Err(message) => Response::failure(message),
            },
            Err(message) => Response::failure(message),
        },
        "env_set" | "env_delete" => {
            let Some(env) = &request.env else {
                return Response::failure("缺少 env 参数");
            };
            match client_user_sid(pipe) {
                Ok(sid) => {
                    let result = if request.action == "env_set" {
                        envvars::set(&sid, &env.scope, &env.name, &env.value)
                    } else {
                        envvars::delete(&sid, &env.scope, &env.name)
                    };
                    match result {
                        Ok(message) => Response::success(message),
                        Err(message) => Response::failure(message),
                    }
                }
                Err(message) => Response::failure(message),
            }
        }
        "open_adapters" => match open_adapters() {
            Ok(message) => Response::success(message),
            Err(message) => Response::failure(message),
        },
        // ---- hosts：写系统目录需要管理员权限，全部由服务代执行 ----
        "hosts_read" => match hosts::read_text() {
            Ok(text) => Response::success_with_data(
                format!("已读取 hosts（{} 字节）", text.len()),
                serde_json::json!({ "text": text, "path": hosts::hosts_path().display().to_string() }),
            ),
            Err(message) => Response::failure(message),
        },
        "hosts_write" => {
            let Some(text) = &request.hosts_text else {
                return Response::failure("缺少 hosts_text 参数");
            };
            // 具体校验（大小上限 + 逐行 IP / 主机名）在 hosts 模块内完成
            match hosts::write_text(text) {
                Ok(message) => Response::success(message),
                Err(message) => Response::failure(message),
            }
        }
        other => Response::failure(format!("未知操作: {other}")),
    }
}

/// 取管道调用方进程的用户 SID。
///
/// 服务以 SYSTEM 运行，`HKEY_CURRENT_USER` 指向的是 SYSTEM 的配置单元；
/// 用户环境变量必须写进「操作者」自己的 `HKEY_USERS\<SID>\Environment`，
/// 因此按客户端进程令牌取 SID，而不是按服务自身令牌。
fn client_user_sid(pipe: HANDLE) -> Result<String, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let mut pid = 0u32;
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) }
        .map_err(|e| format!("无法获取调用方进程: {e:?}"))?;
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| format!("无法打开调用方进程: {e:?}"))?;

    let result = (|| {
        let mut token = HANDLE::default();
        unsafe { OpenProcessToken(process, windows::Win32::Security::TOKEN_QUERY, &mut token) }
            .map_err(|e| format!("无法打开调用方进程令牌: {e:?}"))?;
        let sid = unsafe { token_user_sid(token) };
        unsafe {
            let _ = CloseHandle(token);
        }
        sid
    })();

    unsafe {
        let _ = CloseHandle(process);
    }
    result
}

/// 从令牌里读出 `TokenUser` 并转成字符串 SID。
unsafe fn token_user_sid(token: HANDLE) -> Result<String, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_USER, TokenUser};
    use windows::core::PWSTR;

    let mut needed = 0u32;
    // 第一次调用只取所需长度，返回 ERROR_INSUFFICIENT_BUFFER 属于预期。
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return Err("无法读取调用方用户信息".into());
    }

    let mut buffer = vec![0u8; needed as usize];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
            needed,
            &mut needed,
        )
    }
    .map_err(|e| format!("无法读取调用方用户信息: {e:?}"))?;

    let user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
    let mut sid_string = PWSTR::null();
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid_string) }
        .map_err(|e| format!("无法转换用户 SID: {e:?}"))?;
    let value = unsafe { sid_string.to_string() }
        .map_err(|e| format!("无法转换用户 SID: {e:?}"))?;
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sid_string.0 as *mut core::ffi::c_void)));
    }
    Ok(value)
}

fn read_message(pipe: HANDLE) -> Result<Vec<u8>, String> {
    let mut length_bytes = [0u8; 4];
    read_exact(pipe, &mut length_bytes)?;
    let length = u32::from_le_bytes(length_bytes) as usize;
    if length == 0 || length > MAX_MESSAGE {
        return Err("请求长度非法".into());
    }
    let mut buffer = vec![0u8; length];
    read_exact(pipe, &mut buffer)?;
    Ok(buffer)
}

fn write_message(pipe: HANDLE, payload: &[u8]) -> Result<(), String> {
    if payload.len() > MAX_MESSAGE {
        return Err("响应长度非法".into());
    }
    let length = (payload.len() as u32).to_le_bytes();
    write_all(pipe, &length)?;
    write_all(pipe, payload)
}

fn read_exact(pipe: HANDLE, buffer: &mut [u8]) -> Result<(), String> {
    let mut offset = 0usize;
    while offset < buffer.len() {
        let mut read = 0u32;
        unsafe {
            ReadFile(pipe, Some(&mut buffer[offset..]), Some(&mut read), None)
                .map_err(|e| format!("读取管道失败: {e:?}"))?;
        }
        if read == 0 {
            return Err("管道已关闭".into());
        }
        offset += read as usize;
    }
    Ok(())
}

fn write_all(pipe: HANDLE, buffer: &[u8]) -> Result<(), String> {
    let mut offset = 0usize;
    while offset < buffer.len() {
        let mut written = 0u32;
        unsafe {
            WriteFile(pipe, Some(&buffer[offset..]), Some(&mut written), None)
                .map_err(|e| format!("写入管道失败: {e:?}"))?;
        }
        if written == 0 {
            return Err("管道写入失败".into());
        }
        offset += written as usize;
    }
    Ok(())
}

fn open_adapters() -> Result<String, String> {
    Command::new("control")
        .arg("ncpa.cpl")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法打开适配器窗口：{e}"))?;
    Ok("已打开网络连接适配器窗口".into())
}
