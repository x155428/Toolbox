//! Windows Shell 变化监听：关联变化清整代缓存，文件更新触发路径级缓存校验。

#![cfg(windows)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    SHCNE_ASSOCCHANGED, SHCNE_ATTRIBUTES, SHCNE_RENAMEITEM, SHCNE_UPDATEITEM, SHCNRF_InterruptLevel,
    SHCNRF_NewDelivery, SHChangeNotifyDeregister, SHChangeNotifyEntry, SHChangeNotifyRegister,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, RegisterClassExW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASS_STYLES, WNDCLASSEXW, WM_USER,
};
use windows::core::{PCWSTR, PWSTR};

const WM_SHELL_ASSOC_CHANGE: u32 = WM_USER + 0x100;
const WM_SHELL_FILE_CHANGE: u32 = WM_USER + 0x101;

static ASSOC_CHANGED: AtomicBool = AtomicBool::new(false);
static FILE_CHANGED: AtomicBool = AtomicBool::new(false);

pub(crate) fn take_assoc_changed() -> bool {
    ASSOC_CHANGED.swap(false, Ordering::SeqCst)
}

pub(crate) fn take_file_changed() -> bool {
    FILE_CHANGED.swap(false, Ordering::SeqCst)
}

pub(crate) fn start() {
    thread::spawn(watcher_thread);
}

fn watcher_thread() {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

    let class_name: Vec<u16> = "ToolboxShellNotifyClass"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hinstance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map(HINSTANCE::from)
        .unwrap_or_default();

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: WNDCLASS_STYLES::default(),
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: Default::default(),
        hCursor: Default::default(),
        hbrBackground: Default::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR::from_raw(class_name.as_ptr()),
        hIconSm: Default::default(),
    };

    if unsafe { RegisterClassExW(&wc) } == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            eprintln!("[shell-watcher] RegisterClassExW failed: {err:?}");
            return;
        }
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR::from_raw(class_name.as_ptr()),
            PWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            None,
        )
    };
    let Ok(hwnd) = hwnd else {
        eprintln!("[shell-watcher] CreateWindowExW failed: {:?}", hwnd.err());
        return;
    };

    let sources = SHCNRF_InterruptLevel | SHCNRF_NewDelivery;
    let entry = SHChangeNotifyEntry::default();
    let assoc_id = unsafe {
        SHChangeNotifyRegister(
            hwnd,
            sources,
            SHCNE_ASSOCCHANGED.0 as i32,
            WM_SHELL_ASSOC_CHANGE,
            1,
            &entry,
        )
    };
    let file_events = SHCNE_UPDATEITEM | SHCNE_ATTRIBUTES | SHCNE_RENAMEITEM;
    let file_id = unsafe {
        SHChangeNotifyRegister(
            hwnd,
            sources,
            file_events.0 as i32,
            WM_SHELL_FILE_CHANGE,
            1,
            &entry,
        )
    };
    if assoc_id == 0 {
        eprintln!(
            "[shell-watcher] assoc SHChangeNotifyRegister failed: {:?}",
            unsafe { GetLastError() }
        );
    }
    if file_id == 0 {
        eprintln!(
            "[shell-watcher] file SHChangeNotifyRegister failed: {:?}",
            unsafe { GetLastError() }
        );
    }
    if assoc_id == 0 && file_id == 0 {
        return;
    }

    loop {
        let mut msg = MSG::default();
        let ret = unsafe { GetMessageW(&mut msg, Some(hwnd), 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    if assoc_id != 0 {
        let _ = unsafe { SHChangeNotifyDeregister(assoc_id) };
    }
    if file_id != 0 {
        let _ = unsafe { SHChangeNotifyDeregister(file_id) };
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SHELL_ASSOC_CHANGE => ASSOC_CHANGED.store(true, Ordering::SeqCst),
        WM_SHELL_FILE_CHANGE => FILE_CHANGED.store(true, Ordering::SeqCst),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
