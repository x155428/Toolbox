//! .lnk 快捷方式解析：通过 IShellLinkW + IPersistFile 读取快捷方式指向的目标路径与启动参数。
//!
//! 仅 Windows 可用；非 Windows 平台编译为空实现。

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::path::PathBuf;

use windows::core::{GUID, HSTRING, Interface};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoInitializeEx, CoUninitialize,
    COINIT_APARTMENTTHREADED, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkW, SLR_NO_UI, SLR_UPDATE, SHGFP_TYPE_CURRENT};

/// CLSID_ShellLink（{00021401-0000-0000-C000-000000000046}）。
/// 注意：不能用 `GUID::from_u128`，它按大端解析会把 Data1 截断；
/// 也不能用 000214F9，那是 IID_IShellLinkW，CoCreateInstance 会报「没有注册类」。
const CLSID_SHELL_LINK: GUID = GUID {
    data1: 0x0002_1401,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

/// 解析出的快捷方式信息。
#[derive(Debug, Clone)]
pub struct LnkInfo {
    /// 快捷方式指向的目标路径（已解析）。
    pub target_path: String,
    /// 快捷方式内保存的启动参数（可能为空）。
    pub launch_args: Option<String>,
}

/// 解析 .lnk 快捷方式，返回目标路径与启动参数。
/// 路径不存在或非 .lnk / 解析失败时返回 None。
///
/// 关键点：必须先通过 `IPersistFile::Load` 载入 .lnk 文件，
/// 直接用 `IShellLinkW::SetPath` 只会覆盖目标路径，读不到文件内保存的数据。
pub fn parse_lnk(lnk_path: &str) -> Option<LnkInfo> {
    let p = PathBuf::from(lnk_path);
    if !p.is_file() {
        return None;
    }

    unsafe {
        // COM 初始化（进程内可能已初始化，失败不致命）
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let info = read_lnk(lnk_path);
        if initialized {
            CoUninitialize();
        }
        info
    }
}

unsafe fn read_lnk(lnk_path: &str) -> Option<LnkInfo> {
    // 创建 IShellLinkW 实例
    let shell_link: IShellLinkW =
        CoCreateInstance(&CLSID_SHELL_LINK, None, CLSCTX_INPROC_SERVER).ok()?;

    // 通过 IPersistFile 载入 .lnk（只读）
    let persist: IPersistFile = shell_link.cast().ok()?;
    let wide = HSTRING::from(lnk_path);
    persist.Load(&wide, STGM_READ).ok()?;

    // 解析目标（SLR_NO_UI | SLR_UPDATE：无界面、更新目标信息）
    let _ = shell_link.Resolve(
        HWND(std::ptr::null_mut()),
        (SLR_NO_UI.0 | SLR_UPDATE.0) as u32,
    );

    // 读取目标路径
    let mut target_buf = vec![0u16; 4096];
    shell_link
        .GetPath(&mut target_buf, std::ptr::null_mut(), SHGFP_TYPE_CURRENT.0 as u32)
        .ok()?;
    let target_path = wide_to_string(&target_buf);
    if target_path.is_empty() {
        return None;
    }

    // 读取启动参数（可能为空）
    let mut args_buf = vec![0u16; 4096];
    let launch_args = if shell_link.GetArguments(&mut args_buf).is_ok() {
        let args = wide_to_string(&args_buf);
        if args.trim().is_empty() { None } else { Some(args) }
    } else {
        None
    };

    Some(LnkInfo {
        target_path,
        launch_args,
    })
}

/// 将以 NUL 结尾的宽字符缓冲区转为 String。
fn wide_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if len == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len])
}
