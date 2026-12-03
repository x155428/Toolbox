//! Windows 系统级操作：开机自启（注册表 Run 键）、全局热键（RegisterHotKey）。

use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

// ---- Windows 常量 ----
// Windows 头文件中 HKEY_CURRENT_USER 为 ((HKEY)(ULONG_PTR)((LONG)0x80000001))，
// 在 64 位下需要按有符号 32 位扩展。
const HKEY_CURRENT_USER: *mut std::ffi::c_void = 0xFFFF_FFFF_8000_0001u64 as *mut _;
const REG_SZ: u32 = 1;
// 与专业 C++ 实现保持一致：使用 KEY_WRITE（STANDARD_RIGHTS_WRITE | KEY_SET_VALUE | KEY_CREATE_SUB_KEY）
const KEY_WRITE: u32 = 0x0002_0006;
const REG_OPTION_NON_VOLATILE: u32 = 0;
const ERROR_SUCCESS: u32 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
const WM_HOTKEY: u32 = 0x0312;
const PM_REMOVE: u32 = 0x0001;

type WndProc = unsafe extern "system" fn(*mut std::ffi::c_void, u32, usize, isize) -> isize;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<WndProc>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut std::ffi::c_void,
    h_icon: *mut std::ffi::c_void,
    h_cursor: *mut std::ffi::c_void,
    hbr_background: *mut std::ffi::c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: *mut std::ffi::c_void,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: *mut std::ffi::c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
}

// ---- advapi32 FFI ----
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        h_key: *mut std::ffi::c_void,
        lp_sub_key: *const u16,
        ul_options: u32,
        sam_desired: u32,
        phk_result: *mut *mut std::ffi::c_void,
    ) -> u32;
    fn RegCreateKeyExW(
        h_key: *mut std::ffi::c_void,
        lp_sub_key: *const u16,
        reserved: u32,
        lp_class: *const u16,
        options: u32,
        sam_desired: u32,
        lp_security: *mut std::ffi::c_void,
        phk_result: *mut *mut std::ffi::c_void,
        lpdw_disposition: *mut u32,
    ) -> u32;
    fn RegSetValueExW(
        h_key: *mut std::ffi::c_void,
        lp_value_name: *const u16,
        reserved: u32,
        dw_type: u32,
        lp_data: *const u8,
        cb_data: u32,
    ) -> u32;
    fn RegDeleteValueW(h_key: *mut std::ffi::c_void, lp_value_name: *const u16) -> u32;
    fn RegCloseKey(h_key: *mut std::ffi::c_void) -> u32;
}

// ---- user32 FFI ----
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lp_wnd_class: *const WndClassExW) -> u16;
    fn DefWindowProcW(
        hwnd: *mut std::ffi::c_void,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize;
    fn RegisterHotKey(hwnd: *mut std::ffi::c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: *mut std::ffi::c_void, id: i32) -> i32;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        hwnd_parent: *mut std::ffi::c_void,
        h_menu: *mut std::ffi::c_void,
        h_instance: *mut std::ffi::c_void,
        lp_param: *mut std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
    fn PeekMessageW(
        lp_msg: *mut Msg,
        hwnd: *mut std::ffi::c_void,
        msg_filter_min: u32,
        msg_filter_max: u32,
        w_remove_msg: u32,
    ) -> i32;
    fn TranslateMessage(lp_msg: *const Msg) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> isize;
}

// ---- kernel32 FFI ----
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> *mut std::ffi::c_void;
    fn GetLastError() -> u32;
}

/// 将 Rust 字符串转为宽字符序列（含结尾 0）
fn to_wide(s: &str) -> Vec<u16> {
    use std::ffi::OsStr;
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 开机自启注册表路径
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// 注册表值名
const APP_NAME: &str = "ToolboxApp";

/// 设置开机自启。
/// 使用 HKCU Run 键，不需要管理员权限。
/// @param enabled true=开机自启 false=取消
/// @return 操作是否成功
pub fn set_auto_start(enabled: bool) -> bool {
    crate::logging::info(
        "autostart",
        format!("requested={enabled}, exe={:?}", std::env::current_exe()),
    );
    match set_auto_start_inner(enabled) {
        Ok(()) => {
            crate::logging::info("autostart", format!("success, enabled={enabled}"));
            true
        }
        Err(error) => {
            crate::logging::error("autostart", format!("failed, enabled={enabled}: {error}"));
            false
        }
    }
}

fn set_auto_start_inner(enabled: bool) -> Result<(), String> {
    let sub_key: Vec<u16> = to_wide(RUN_KEY);
    let value_name: Vec<u16> = to_wide(APP_NAME);

    unsafe {
        let mut key: *mut std::ffi::c_void = null_mut();

        if enabled {
            // 与专业 C++ 实现一致：RegCreateKeyExW + KEY_WRITE，lpDisposition 传 NULL。
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_key.as_ptr(),
                0,
                null_mut(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                null_mut(),
                &mut key,
                null_mut(),
            );
            if status != ERROR_SUCCESS {
                let msg = format!(
                    "RegCreateKeyExW failed: code={status}, key=HKCU\\{RUN_KEY}, access=0x{:X}",
                    KEY_WRITE
                );
                eprintln!("[system] {msg}");
                return Err(msg);
            }
            crate::logging::info("autostart", "Run key ready with KEY_WRITE");

            let exe_path = std::env::current_exe()
                .map_err(|e| format!("current_exe failed: {e}"))?;
            let command = format!("\"{}\"", exe_path.to_string_lossy());
            let exe_wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
            let data_bytes: Vec<u8> = exe_wide
                .iter()
                .flat_map(|c| c.to_le_bytes().to_vec())
                .collect();
            crate::logging::info(
                "autostart",
                format!("writing {} bytes to registry value {APP_NAME}", data_bytes.len()),
            );
            let status = RegSetValueExW(
                key,
                value_name.as_ptr(),
                0,
                REG_SZ,
                data_bytes.as_ptr(),
                data_bytes.len() as u32,
            );
            RegCloseKey(key);
            if status != ERROR_SUCCESS {
                let msg = format!(
                    "RegSetValueExW failed: code={status}, name={APP_NAME}, command={command}"
                );
                eprintln!("[system] {msg}");
                return Err(msg);
            }
            crate::logging::info("autostart", format!("registry value written: {command}"));
            Ok(())
        } else {
            // 关闭自启：打开现有键删除值，申请 KEY_WRITE 权限。
            let status = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                sub_key.as_ptr(),
                0,
                KEY_WRITE,
                &mut key,
            );
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            if status != ERROR_SUCCESS {
                let msg = format!(
                    "RegOpenKeyExW failed: code={status}, key=HKCU\\{RUN_KEY}, access=0x{:X}",
                    KEY_WRITE
                );
                eprintln!("[system] {msg}");
                return Err(msg);
            }

            let status = RegDeleteValueW(key, value_name.as_ptr());
            RegCloseKey(key);
            if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
                crate::logging::info(
                    "autostart",
                    format!("registry value removed or absent: {APP_NAME}"),
                );
                Ok(())
            } else {
                let msg = format!(
                    "RegDeleteValueW failed: code={status}, name={APP_NAME}"
                );
                eprintln!("[system] {msg}");
                Err(msg)
            }
        }
    }
}

/// 一个全局热键组合。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeyCombo {
    pub modifiers: u32,
    pub vk: u32,
}

enum HotkeyRequest {
    Set {
        combo: HotkeyCombo,
        reply: Sender<Result<(), i32>>,
    },
}

/// 全局热键管理器。
/// 后台线程持有一个隐藏窗口，动态注册/替换当前热键，并返回注册结果用于冲突检测。
pub struct GlobalHotkey {
    pressed: Arc<AtomicBool>,
    request_tx: Sender<HotkeyRequest>,
}

impl GlobalHotkey {
    /// 创建全局热键管理器并注册初始组合。
    ///
    /// 返回值第二项是初始注册结果：`Err(1409)` 表示组合已被其它程序占用，
    /// 调用方可以据此回退到备用组合，而不是让热键静默失效。
    pub fn new(initial: HotkeyCombo) -> (Self, Result<(), i32>) {
        let pressed = Arc::new(AtomicBool::new(false));
        let (request_tx, request_rx) = mpsc::channel();
        let (init_tx, init_rx) = mpsc::channel();
        let pressed_clone = pressed.clone();
        std::thread::spawn(move || unsafe {
            run_hotkey_thread(pressed_clone, request_rx, initial, init_tx);
        });
        // 线程只做窗口类注册与 RegisterHotKey，通常几毫秒内返回；
        // 等待结果可以让调用方在窗口创建前就决定是否回退。
        let initial_result = init_rx.recv().unwrap_or(Err(-1));
        (
            Self {
                pressed,
                request_tx,
            },
            initial_result,
        )
    }

    /// 尝试切换热键；Ok 表示无冲突并已生效，Err 为 RegisterHotKey 的错误码。
    pub fn set_hotkey(&self, combo: HotkeyCombo) -> Result<(), i32> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.request_tx
            .send(HotkeyRequest::Set {
                combo,
                reply: reply_tx,
            })
            .map_err(|_| -1)?;
        reply_rx.recv().unwrap_or(Err(-1))
    }

    /// 检查热键是否被按下（消费状态）。
    pub fn was_pressed(&self) -> bool {
        self.pressed.swap(false, Ordering::SeqCst)
    }
}

/// 热键隐藏窗口的消息过程。
unsafe extern "system" fn hotkey_wnd_proc(
    hwnd: *mut std::ffi::c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

/// 热键线程主循环：注册窗口类、创建隐藏窗口、动态注册/替换热键并处理消息
unsafe fn run_hotkey_thread(
    pressed: Arc<AtomicBool>,
    request_rx: Receiver<HotkeyRequest>,
    initial: HotkeyCombo,
    init_reply: Sender<Result<(), i32>>,
) {
    let h_instance = unsafe { GetModuleHandleW(null_mut()) };
    let class_name: Vec<u16> = to_wide("ToolboxHotkeyWindowClass");
    let window_name: Vec<u16> = to_wide("ToolboxHotkeyWindow");

    let wc = WndClassExW {
        cb_size: size_of::<WndClassExW>() as u32,
        style: 0,
        lpfn_wnd_proc: Some(hotkey_wnd_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance,
        h_icon: null_mut(),
        h_cursor: null_mut(),
        hbr_background: null_mut(),
        lpsz_menu_name: null_mut(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: null_mut(),
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_CLASS_ALREADY_EXISTS {
            eprintln!("[hotkey] RegisterClassExW failed: {err}");
            crate::logging::error("hotkey", format!("RegisterClassExW failed: {err}"));
            let _ = init_reply.send(Err(-1));
            return;
        }
        crate::logging::warn("hotkey", "window class already registered, reuse it");
    }

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            h_instance,
            null_mut(),
        )
    };
    if hwnd.is_null() {
        let err = unsafe { GetLastError() };
        eprintln!("[hotkey] CreateWindowExW failed: {err}");
        crate::logging::error("hotkey", format!("CreateWindowExW failed: {err}"));
        let _ = init_reply.send(Err(-1));
        return;
    }

    const HOTKEY_ID: i32 = 1;
    let mut current = initial;
    let mut registered = false;
    if unsafe { RegisterHotKey(hwnd, HOTKEY_ID, current.modifiers, current.vk) } == 0 {
        let err = unsafe { GetLastError() };
        crate::logging::warn("hotkey", format!("initial RegisterHotKey failed: {err}"));
        let _ = init_reply.send(Err(err as i32));
    } else {
        registered = true;
        crate::logging::info("hotkey", "initial hotkey registered");
        let _ = init_reply.send(Ok(()));
    }

    loop {
        while let Ok(request) = request_rx.try_recv() {
            let HotkeyRequest::Set { combo, reply } = request;
                if combo == current && registered {
                    let _ = reply.send(Ok(()));
                    continue;
                }
                let had_old = registered;
                if had_old {
                    unsafe { UnregisterHotKey(hwnd, HOTKEY_ID) };
                    registered = false;
                }
                if unsafe { RegisterHotKey(hwnd, HOTKEY_ID, combo.modifiers, combo.vk) } == 0 {
                    let err = unsafe { GetLastError() };
                    if had_old {
                        unsafe {
                            RegisterHotKey(hwnd, HOTKEY_ID, current.modifiers, current.vk);
                        }
                        registered = true;
                    }
                    crate::logging::warn("hotkey", format!("RegisterHotKey conflict: {err}"));
                    let _ = reply.send(Err(err as i32));
                } else {
                    current = combo;
                    registered = true;
                    crate::logging::info("hotkey", "hotkey changed successfully");
                    let _ = reply.send(Ok(()));
                }
        }

        let mut msg: Msg = unsafe { zeroed() };
        if unsafe { PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_HOTKEY && msg.w_param as i32 == HOTKEY_ID {
                pressed.store(true, Ordering::SeqCst);
            }
            unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        } else {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
