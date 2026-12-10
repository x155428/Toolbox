#![cfg_attr(windows, windows_subsystem = "windows")]

//! fc-gpui 应用入口：窗口 + 系统托盘。
//!
//! 托盘行为：
//! - 左键单击 / 双击：显示并激活主窗口
//! - 右键菜单「退出」：结束进程
//! - 关闭主窗口后进程常驻托盘（`QuitMode::Explicit`）
//!
//! 数据库初始化：
//! - 程序启动时先检查 `<exe_dir>/db/workspace.db` 是否存在
//! - 不存在则弹出 Windows 原生模态消息框，提示用户初始化
//! - 初始化完成后写入默认种子目录，再启动 GPUI

mod database;
mod environment;
mod everything;
mod file_server;
mod ftp_client;
#[cfg(windows)]
mod icon_extractor;
#[cfg(windows)]
mod icon_resolver;
mod http_server;
mod icon_manager;
#[cfg(windows)]
mod icon_worker;
#[cfg(windows)]
mod lnk_parser;
mod logging;
mod memory_trim;
mod network_adapter;
#[cfg(windows)]
mod perf_monitor;
mod paths;
mod reminder;
mod service_client;
#[cfg(windows)]
mod shell_watcher;
#[cfg(windows)]
mod win_file_info;
mod system;
mod app;

use std::borrow::Cow;

use crate::database::settings_repo;

use gpui::{
    App, AppContext, Application, AssetSource, Bounds, Global, QuitMode, Result, SharedString,
    TrayIconEvent, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowOptions, px, size,
};

/// 主窗口句柄，供托盘菜单回调唤出窗口，内存整理结果也回写到它。
pub(crate) struct MainWindow(pub(crate) WindowHandle<app::ToolboxApp>);

impl Global for MainWindow {}

/// 托盘图标（32×32、32bpp 的 ICO，构建期嵌入）。
const TRAY_ICON: &[u8] = include_bytes!("../assets/icon.ico");

/// 内嵌的 SVG 图标资源。
///
/// fc-ui 的图标组件默认按 `assets/icons/<name>.svg` 路径向 GPUI 的
/// `AssetSource` 取资源；这里把常用图标直接编进二进制，避免运行目录
/// 不同导致树形目录、右键菜单的图标缺失。
struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let file_name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let bytes: &'static [u8] = match file_name {
            "arrow-right.svg" => include_bytes!("../assets/icons/arrow-right.svg"),
            "arrow-down.svg" => include_bytes!("../assets/icons/arrow-down.svg"),
            "chevron-right.svg" => include_bytes!("../assets/icons/chevron-right.svg"),
            "chevron-down.svg" => include_bytes!("../assets/icons/chevron-down.svg"),
            "plus.svg" => include_bytes!("../assets/icons/plus.svg"),
            "search.svg" => include_bytes!("../assets/icons/search.svg"),
            "x.svg" => include_bytes!("../assets/icons/x.svg"),
            "trash.svg" => include_bytes!("../assets/icons/trash.svg"),
            "lock.svg" => include_bytes!("../assets/icons/lock.svg"),
            "unlock.svg" => include_bytes!("../assets/icons/unlock.svg"),
            "folder.svg" => include_bytes!("../assets/icons/folder.svg"),
            "file.svg" => include_bytes!("../assets/icons/file.svg"),
            "link.svg" => include_bytes!("../assets/icons/link.svg"),
            "check.svg" => include_bytes!("../assets/icons/check.svg"),
            "settings.svg" => include_bytes!("../assets/icons/settings.svg"),
            "sun.svg" => include_bytes!("../assets/icons/sun.svg"),
            "moon.svg" => include_bytes!("../assets/icons/moon.svg"),
            "level-urgent.svg" => include_bytes!("../assets/icons/level-urgent.svg"),
            "level-important.svg" => include_bytes!("../assets/icons/level-important.svg"),
            "level-normal.svg" => include_bytes!("../assets/icons/level-normal.svg"),
            "bell.svg" => include_bytes!("../assets/icons/bell.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

// ---- Windows 原生消息框（用于 GPUI 启动前的模态提示） ----

/// user32!MessageBoxW 的按钮组合：是 / 否。
const MB_YESNO: u32 = 0x00000004;
/// 信息图标。
const MB_ICONINFORMATION: u32 = 0x00000040;
/// 错误图标。
const MB_ICONERROR: u32 = 0x00000010;
/// 模态：使消息框成为前台窗口。
const MB_SYSTEMMODAL: u32 = 0x00001000;
/// IDYES：用户点击「是」。
const IDYES: i32 = 6;
/// MB_OK：仅「确定」按钮。
const MB_OK: u32 = 0x00000000;

// @Description: Windows user32!MessageBoxW FFI 声明
#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(
        hwnd: *mut std::ffi::c_void,
        lptext: *const u16,
        lpcaption: *const u16,
        utype: u32,
    ) -> i32;
}

// @Description: 调用 Windows 原生模态消息框。返回是否点击了「是」。
// @param text 消息内容
// @param caption 标题
// @param flags MessageBox 标志位
// @return true 表示用户点击「是」
fn native_message_box(text: &str, caption: &str, flags: u32) -> bool {
    let wide_text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_caption: Vec<u16> = caption.encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide_text.as_ptr(),
            wide_caption.as_ptr(),
            flags | MB_SYSTEMMODAL,
        )
    };
    result == IDYES
}

// @Description: Windows kernel32 命名互斥量 FFI。用于单例锁：
//               CreateMutexW 以会话命名空间「Local\<name>」创建命名互斥量，
//               仅有一个进程能持有成功创建它的句柄；再次启动时 GetLastError 返回 ERROR_ALREADY_EXISTS。
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *mut std::ffi::c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut std::ffi::c_void;
    fn GetLastError() -> u32;
    fn CloseHandle(h_object: *mut std::ffi::c_void) -> i32;
}

/// 命名互斥量已被其他进程持有的错误码。
const ERROR_ALREADY_EXISTS: u32 = 183;

// @Description: 单例锁。通过 Windows 命名互斥量实现进程级单例：
//               进程持有锁期间其他实例无法再次创建同名互斥量；
//               进程退出时内核自动释放句柄，不会留下锁文件导致死锁。
// @return Ok(句柄) 表示当前为首个实例并成功持有锁；Err(()) 表示已有实例正在运行
fn single_instance_lock() -> Result<*mut std::ffi::c_void, ()> {
    const MUTEX_NAME: &str = "Local\\toolbox_app_single_instance";
    let wide: Vec<u16> = MUTEX_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 1, wide.as_ptr()) };
    if handle.is_null() {
        return Err(());
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(handle) };
        return Err(());
    }
    Ok(handle)
}

// @Description: 数据库预检查。在 GPUI 启动前执行：
//               - 数据库已存在 → 打开连接直接返回
//               - 数据库不存在 → 弹框让用户选择初始化或退出
//               - 初始化只建表，不写入任何示例目录
// @return Some(连接) 表示继续启动应用；None 表示用户取消或初始化失败
fn preflight_database() -> Option<database::sqlite_sys::Connection> {
    use database::{db_exists, db_path, init_database};

    let path = db_path();
    eprintln!("[preflight] db_path = {}", path.display());
    eprintln!("[preflight] db_exists = {}", db_exists());

    if db_exists() {
        eprintln!("[preflight] db 已存在，打开连接");
        return match init_database() {
            Ok(conn) => Some(conn),
            Err(e) => {
                eprintln!("[preflight] init_database FAILED: {}", e);
                native_message_box(
                    &format!("数据库打开失败：{e}\n\n程序无法继续，是否退出？"),
                    "错误",
                    MB_YESNO | MB_ICONERROR,
                );
                None
            }
        };
    }

    // 数据库文件不存在：弹出模态提示框
    eprintln!("[preflight] 弹出初始化 MessageBox...");
    let should_init = native_message_box(
        "未找到本地数据库文件，是否立即初始化？\n\n\
         点击「是」将创建空数据库（不会生成示例目录）。\n\
         点击「否」将退出程序。",
        "数据库初始化",
        MB_YESNO | MB_ICONINFORMATION,
    );
    eprintln!("[preflight] 用户选择: should_init={}", should_init);

    if !should_init {
        return None;
    }

    // 执行初始化
    match init_database() {
        Ok(conn) => {
            eprintln!("[preflight] init_database OK（空数据库，无示例目录）");
            Some(conn)
        }
        Err(e) => {
            eprintln!("[preflight] init_database FAILED: {}", e);
            native_message_box(
                &format!("数据库初始化失败：{e}\n\n程序无法继续，是否退出？"),
                "错误",
                MB_YESNO | MB_ICONERROR,
            );
            None
        }
    }
}

// @Description: 应用入口：单例检查 → 数据库预检查 → 初始化主题与 fc-ui → 注册系统托盘 → 打开主窗口
fn main() {
    logging::init(logging::LogLevel::Off);
    // 让 CWD 离开程序目录：否则从面板启动的子进程会继承它并锁住程序目录，
    // 导致程序退出后仍无法删除/覆盖更新。所有路径解析都基于 exe_dir()，不受影响。
    paths::detach_cwd_from_exe_dir();
    // 单例检查：防止多开。若已有实例在运行，弹窗提示后直接退出，不再初始化数据库与 GPUI。
    let Ok(_instance_lock) = single_instance_lock() else {
        native_message_box(
            "工具箱已经在运行中，请勿重复启动。",
            "已启动",
            MB_OK | MB_ICONINFORMATION,
        );
        return;
    };

    // GPUI 启动前的数据库预检查
    let Some(db) = preflight_database() else {
        return;
    };

    let log_level = settings_repo::get_setting(&db, "log_level")
        .ok()
        .and_then(|s| logging::LogLevel::parse(&s))
        .unwrap_or_default();
    logging::set_level(log_level);
    logging::info("main", "application started");
    logging::info(
        "main",
        format!("log level: {}, file: {}", log_level.as_str(), logging::file_path().display()),
    );

    Application::new()
        // 内嵌图标资源，保证 SVG 图标在任意运行目录下都能显示
        .with_assets(EmbeddedAssets)
        // 关掉窗口后不退出，交给托盘菜单决定何时结束进程
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx: &mut App| {
            install_app_theme(cx);
            fc_ui::init(cx);

            setup_tray(cx);

            // 初始化全局热键，默认 Alt+Space，可通过配置页录入修改
            let (mut hotkey_combo, mut hotkey_label) = settings_repo::get_setting(&db, "hotkey")
                .ok()
                .and_then(|s| app::hotkey_from_string(&s))
                .unwrap_or((
                    system::HotkeyCombo { modifiers: 0x0001, vk: 0x20 },
                    "Alt + Space".to_string(),
                ));
            let (hotkey, initial_registration) = system::GlobalHotkey::new(hotkey_combo);
            let mut hotkey_notice: Option<String> = None;
            if let Err(code) = initial_registration {
                // Alt+Space 常被系统窗口菜单、输入法或其它工具占用（RegisterHotKey 返回 1409）。
                // 注册失败时热键会完全无响应，这里自动退到不易冲突的组合并写回设置。
                const FALLBACKS: [(system::HotkeyCombo, &str); 2] = [
                    (
                        system::HotkeyCombo { modifiers: 0x0003, vk: 0x20 },
                        "Ctrl + Alt + Space",
                    ),
                    (
                        system::HotkeyCombo { modifiers: 0x0006, vk: 0x20 },
                        "Ctrl + Shift + Space",
                    ),
                ];
                let mut resolved = None;
                for (combo, label) in FALLBACKS {
                    if combo == hotkey_combo {
                        continue;
                    }
                    if hotkey.set_hotkey(combo).is_ok() {
                        resolved = Some((combo, label.to_string()));
                        break;
                    }
                }
                match resolved {
                    Some((combo, label)) => {
                        hotkey_combo = combo;
                        hotkey_label = label.clone();
                        if let Err(e) = settings_repo::set_setting(&db, "hotkey", &label) {
                            crate::logging::warn("hotkey", format!("回退热键写库失败：{e}"));
                        }
                        let msg = format!(
                            "原热键已被其它程序占用（错误 {code}），已自动切换为 {label}。"
                        );
                        crate::logging::warn("hotkey", msg.clone());
                        hotkey_notice = Some(msg);
                    }
                    None => {
                        let msg = format!(
                            "全局热键注册失败（错误 {code}），请在配置页录入一个未被占用的组合。"
                        );
                        crate::logging::warn("hotkey", msg.clone());
                        hotkey_notice = Some(msg);
                    }
                }
            }
            let hotkey = std::sync::Arc::new(hotkey);
            let hotkey_for_poll = hotkey.clone();
            cx.spawn(|cx: &mut gpui::AsyncApp| {
                let app = cx.clone();
                async move {
                    loop {
                        gpui::Timer::after(std::time::Duration::from_millis(100)).await;
                        if hotkey_for_poll.was_pressed() {
                            let _ = app.update(|cx| toggle_main_window(cx));
                        }
                    }
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
            let show_on_startup = settings_repo::get_bool_setting(&db, "show_on_startup", true);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // 最小尺寸：保证三栏布局与资源编辑弹窗能完整显示
                window_min_size: Some(size(px(1024.), px(640.))),
                // 无边框：不使用系统标题栏
                titlebar: None,
                window_background: WindowBackgroundAppearance::Transparent,
                focus: true,
                show: show_on_startup,
                ..Default::default()
            };

            let handle = cx
                .open_window(options, |window, cx| {
                    cx.new(|cx| {
                        app::ToolboxApp::new(
                            window,
                            cx,
                            db,
                            hotkey,
                            hotkey_combo,
                            hotkey_label.clone().into(),
                        )
                    })
                })
                .expect("failed to open window");

            cx.set_global(MainWindow(handle));
            cx.activate(true);

            // 热键回退或注册失败时用系统通知告知用户，避免快捷键静默失效。
            if let Some(notice) = hotkey_notice {
                if let Err(e) = cx.show_notification("全局热键", &notice) {
                    crate::logging::warn("hotkey", format!("系统通知发送失败：{e}"));
                }
            }
        });
}

// @Description: 让 fc-ui 内置组件（输入框、菜单、对话框）与应用的深色配色一致
// @param cx 应用上下文
fn install_app_theme(cx: &mut App) {
    let mut theme = fc_ui::theme::Theme::dark();
    let tokens = &mut theme.tokens;
    tokens.background = gpui::rgb(0x222329).into();
    tokens.foreground = gpui::rgb(0xe8e8ee).into();
    tokens.card = gpui::rgb(0x26272d).into();
    tokens.card_foreground = gpui::rgb(0xf2f2f6).into();
    tokens.popover = gpui::rgb(0x2b2c33).into();
    tokens.popover_foreground = gpui::rgb(0xf2f2f6).into();
    tokens.muted = gpui::rgb(0x2e2f37).into();
    tokens.muted_foreground = gpui::rgb(0x9a9aa5).into();
    tokens.accent = gpui::rgb(0x3a3c46).into();
    tokens.accent_foreground = gpui::rgb(0xffffff).into();
    tokens.primary = gpui::rgb(0xf2f2f6).into();
    tokens.primary_foreground = gpui::rgb(0x17181c).into();
    tokens.secondary = gpui::rgb(0x34363f).into();
    tokens.secondary_foreground = gpui::rgb(0xf2f2f6).into();
    tokens.destructive = gpui::rgb(0xff5c5c).into();
    tokens.destructive_foreground = gpui::rgb(0xffffff).into();
    tokens.border = gpui::rgb(0x3a3b42).into();
    tokens.input = gpui::rgb(0x2c2d34).into();
    tokens.ring = gpui::rgb(0x5b8cff).into();
    fc_ui::theme::install_theme(cx, theme);
}

// @Description: 注册托盘图标、提示文字与右键菜单
// @param cx 应用上下文
fn setup_tray(cx: &mut App) {
    // Windows 后端只有在首次设置图标时才真正创建托盘，因此图标必须先于菜单设置
    cx.set_tray_icon(Some(TRAY_ICON));
    cx.set_tray_tooltip(memory_trim::DEFAULT_TOOLTIP);

    // 菜单由 network_adapter 统一构建：包含网卡预配置子菜单（Toggle 项）与退出入口
    network_adapter::sync_tray(cx, &[], None);

    cx.on_tray_icon_event(|event, cx| {
        if matches!(event, TrayIconEvent::LeftClick | TrayIconEvent::DoubleClick) {
            show_main_window(cx);
        }
    });

    cx.on_tray_menu_action(|id, cx| {
        let id = id.to_string();
        match id.as_str() {
            "show" => show_main_window(cx),
            "memory-trim" => memory_trim::trim_in_background(cx),
            "quit" => cx.quit(),
            "net-open-adapters" => {
                let _ = network_adapter::open_adapters();
            }
            "net-open-config" => {
                show_main_window(cx);
                let Some(handle) = cx.try_global::<MainWindow>().map(|main| main.0.clone()) else {
                    return;
                };
                let _ = handle.update(cx, |app, window, cx| app.open_network_profiles(window, cx));
            }
            _ if id.starts_with("netprof:") => {
                let profile_id = id["netprof:".len()..].to_string();
                let Some(handle) = cx.try_global::<MainWindow>().map(|main| main.0.clone()) else {
                    return;
                };
                let _ = handle.update(cx, |app, _window, cx| {
                    app.apply_network_profile_from_tray(&profile_id, cx)
                });
            }
            _ => {}
        }
    });
}

// @Description: 显示并激活主窗口
// @param cx 应用上下文
fn show_main_window(cx: &mut App) {
    let Some(handle) = cx.try_global::<MainWindow>().map(|main| main.0.clone()) else {
        return;
    };
    // 窗口可能是隐藏状态（启动时显示关闭 / 热键隐藏），必须先 show 再 activate
    let _ = handle.update(cx, |_, window, _| {
        if !window.is_window_visible() {
            window.show_window();
        }
        window.activate_window();
    });
}

// @Description: 切换主窗口显示/隐藏状态（全局热键 Alt+Space 触发）
// @param cx 应用上下文
pub fn toggle_main_window(cx: &mut App) {
    let Some(handle) = cx.try_global::<MainWindow>().map(|main| main.0.clone()) else {
        return;
    };
    let _ = handle.update(cx, |_, window, _| {
        if window.is_window_visible() {
            window.hide_window();
        } else {
            window.show_window();
            window.activate_window();
        }
    });
}
