//! 贴屏便签：脱离主窗口的独立展示窗口。
//!
//! - 独立置顶小窗（不入任务栏），默认出现在主屏右上角，使用默认尺寸；
//!   内容按自然宽度等比缩小适配窗口，内容过宽也不会把窗口撑大
//! - 默认不开启点击穿透；未激活时不显示标题 / 关闭键，也不能操作
//! - 按住激活键（默认 Ctrl，可配置）才进入可操作状态：显示标题与关闭键、
//!   可拖动移动、滚轮滚动内容、拖右下角缩放
//! - 边框与阴影只在按住激活键时显示，未激活时只看到内容，不留下窗口轮廓
//! - 若开启了点击穿透，按住激活键时临时关闭穿透，保证能正常操作；松开即恢复
//! - 内容使用封装好的富文本编辑器只读展示（支持图片）
//! - 内容只做只读展示，真正编辑仍在主窗口的编辑器里进行
//! - 透明度分两级：整体透明度作用于整个贴屏；背景透明度只作用于背景色，
//!   内容（文字 / 图片）始终清晰。背景由编辑器组件按「背景色 + 背景透明度」绘制

use std::rc::Rc;
use std::time::Duration;

use fc_ui::components::button::ButtonVariant;
use fc_ui::components::icon_button::IconButton;
use fc_ui::theme::{Theme, use_theme};
use rich_note_editor::{AssetStore, NoteDocument, RichNoteEditor, RichNoteEditorProps};

use crate::database::note_repo;
use crate::app::*;

/// 贴屏窗口的默认宽度（逻辑像素）。
pub(crate) const STICKY_WIDTH: f32 = 280.0;
/// 贴屏窗口的默认高度（逻辑像素）。
pub(crate) const STICKY_HEIGHT: f32 = 320.0;
/// 手动缩放时的最小 / 最大尺寸。
const STICKY_MIN_W: f32 = 200.0;
const STICKY_MIN_H: f32 = 160.0;
const STICKY_MAX_W: f32 = 720.0;
const STICKY_MAX_H: f32 = 1000.0;
/// 内容等比缩放的下限：内容过宽时仍要勉强可读，不再继续缩小字号。
const STICKY_MIN_CONTENT_SCALE: f32 = 0.5;
/// 默认距屏幕边缘的留白（贴屏固定在右上角）。
const STICKY_MARGIN: f32 = 24.0;
/// 默认距屏幕顶部的距离。
const STICKY_TOP: f32 = 24.0;
/// 多个贴屏窗口之间的间距。
const STICKY_GAP: f32 = 12.0;
/// 激活键状态轮询间隔（毫秒）。
const ACTIVATION_POLL_MS: u64 = 50;
/// 拖动窗口时轮询系统光标的间隔（毫秒）：与屏幕刷新率接近，足够跟手。
const DRAG_POLL_MS: u64 = 8;
/// 右下角缩放手柄边长。
const GRIP_SIZE: f32 = 16.0;
/// 卡片四周内边距（与 `p_3` 一致），用于换算内容可用宽度。
const STICKY_PADDING: f32 = 12.0;
/// 给定窗口逻辑宽度时，编辑器可用的宿主宽度。
/// 边框只在激活态出现且仅 1px，实际内容宽度由 prepaint 精确回填。
fn sticky_host_width(window_width: f32) -> f32 {
    window_width.max(1.0)
}

/// 贴屏激活键：按住它时贴屏窗口进入可操作状态。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StickyActivationKey {
    #[default]
    Ctrl,
    Alt,
    Shift,
    Win,
}

impl StickyActivationKey {
    pub(crate) const ALL: [Self; 4] = [Self::Ctrl, Self::Alt, Self::Shift, Self::Win];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
            Self::Shift => "Shift",
            Self::Win => "Win",
        }
    }

    /// 持久化到 user_settings 的取值。
    pub(crate) fn setting_value(self) -> &'static str {
        match self {
            Self::Ctrl => "ctrl",
            Self::Alt => "alt",
            Self::Shift => "shift",
            Self::Win => "win",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(Self::Ctrl),
            "alt" => Some(Self::Alt),
            "shift" => Some(Self::Shift),
            "win" | "windows" | "meta" => Some(Self::Win),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct StickyDrag {
    /// 每轮拖动递增的序号：轮询任务只处理自己这一轮拖动。
    seq: u64,
    /// 窗口原生句柄：轮询时不经过 GPUI，直接移动窗口。
    hwnd: isize,
    /// 按下时的屏幕光标位置（物理像素）。
    start_cursor: Point<DevicePixels>,
    /// 按下时的窗口原点（物理像素）。
    start_origin: Point<DevicePixels>,
}

impl StickyDrag {
    /// 由当前光标位置换算出窗口应处的原点。
    fn target_origin(&self, cursor: Point<DevicePixels>) -> Point<DevicePixels> {
        point(
            DevicePixels(self.start_origin.x.0 + cursor.x.0 - self.start_cursor.x.0),
            DevicePixels(self.start_origin.y.0 + cursor.y.0 - self.start_cursor.y.0),
        )
    }
}

struct StickyResize {
    /// 按下时的屏幕光标位置（物理像素）。
    start_cursor: Point<DevicePixels>,
    /// 按下时的窗口逻辑尺寸。
    start_size: Size<Pixels>,
}

/// 贴屏窗口的根视图。
pub struct StickyRecordView {
    title: SharedString,
    /// 富文本编辑器：只读展示，图片也能正常显示。
    editor: Entity<RichNoteEditor>,
    /// 待首次 / 更新时装入编辑器的内容。
    pending_document: Option<(NoteDocument, AssetStore)>,
    pub(crate) opacity: f32,
    /// 背景透明度：只作用于背景色，不影响文字 / 图片（默认 0 = 背景全透明）。
    pub(crate) background_opacity: f32,
    /// 已同步到编辑器的背景（h, s, l, a, 背景透明度），主题切换时用。
    bg_applied: Option<(f32, f32, f32, f32, f32)>,
    pub(crate) click_through: bool,
    pub(crate) movable: bool,
    /// 激活热键（默认 Ctrl）。
    pub(crate) activation_key: StickyActivationKey,
    /// 激活键是否按下：按下时进入可操作状态，并临时关闭点击穿透。
    active: bool,
    /// 已应用到窗口的点击穿透值，避免每帧重复设置。
    passthrough_applied: Option<bool>,
    /// 已应用到系统的窗口外观（描边 / 阴影）状态，避免每帧重复调用 DWM。
    dwm_chrome_applied: Option<bool>,
    /// 当前窗口的逻辑尺寸，缩放时以此为基准（避免读回滞后的窗口尺寸）。
    size: Size<Pixels>,
    /// 是否已测量过内容自然尺寸。
    content_measured: bool,
    /// 内容自然宽度（不换行时的最长行 / 图片宽度，含编辑器内边距），
    /// 用于计算等比缩放：窗口宽度 / 该值。
    natural_content_width: f32,
    drag: Option<StickyDrag>,
    /// 拖动序号：每轮拖动递增，供系统光标轮询任务判断自己是否还在当前这轮。
    drag_seq: u64,
    resize: Option<StickyResize>,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl StickyRecordView {
    pub(crate) fn new(
        title: impl Into<SharedString>,
        content: &str,
        opacity: f32,
        background_opacity: f32,
        click_through: bool,
        movable: bool,
        activation_key: StickyActivationKey,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let (document, assets) = decode_record_content(content);
        // 背景由编辑器组件负责：卡片本身保持透明，编辑器按
        // 「背景色 + 背景透明度」绘制，从而实现背景与内容的透明度分开调节。
        let background = use_theme(cx).tokens.popover;
        let editor = cx.new(|cx| {
            RichNoteEditor::new(
                RichNoteEditorProps {
                    read_only: true,
                    minimal: true,
                    background: Some(background),
                    background_opacity,
                    ..Default::default()
                },
                cx,
            )
        });
        // 首帧就告诉编辑器真实可用宽度：否则它会先按内容列上限（760）排版，
        // 窗口出现的第一帧里文字换行与图片尺寸都是错的（比例异常），
        // 要等下一次重新布局才恢复正常。
        editor.update(cx, |editor, cx| {
            editor.set_host_width(px(sticky_host_width(STICKY_WIDTH)), cx);
        });
        Self {
            title: title.into(),
            editor,
            pending_document: Some((document, assets)),
            opacity,
            background_opacity,
            bg_applied: Some((
                background.h,
                background.s,
                background.l,
                background.a,
                background_opacity,
            )),
            click_through,
            movable,
            activation_key,
            active: false,
            passthrough_applied: None,
            // 窗口创建时已按未激活状态关闭系统描边与阴影
            dwm_chrome_applied: Some(false),
            size: size(px(STICKY_WIDTH), px(STICKY_HEIGHT)),
            content_measured: false,
            natural_content_width: 0.0,
            drag: None,
            drag_seq: 0,
            resize: None,
            on_close: Rc::new(on_close),
        }
    }

    /// 轮询激活键状态。
    ///
    /// 贴屏未激活时不可操作，收不到鼠标/键盘事件，所以只能在这里
    /// 读取系统级按键状态，按键变化时切换可操作状态并重绘。
    pub(crate) fn watch_activation(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        cx.spawn(move |_this, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                loop {
                    Timer::after(Duration::from_millis(ACTIVATION_POLL_MS)).await;
                    let Some(key) = this
                        .update(&mut cx, |view, _| view.activation_key)
                        .ok()
                    else {
                        break;
                    };
                    let down = activation_key_down(key);
                    let updated = this.update(&mut cx, |view, cx| {
                        if view.active != down {
                            view.active = down;
                            // 松开激活键时清掉未完成的拖拽 / 缩放，避免下次激活误移动。
                            if !down {
                                view.drag = None;
                                view.resize = None;
                            }
                            cx.notify();
                        }
                    });
                    if updated.is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// 开始拖动窗口，并在拖动期间用系统光标位置驱动窗口移动。
    ///
    /// 只靠标题栏的 `on_mouse_move` 会「断触」：该事件只派发给光标下的元素，
    /// 鼠标移动过快时光标离开标题栏（甚至离开窗口），窗口就收不到移动事件，
    /// 停在原地与光标脱节。这里在拖动期间按固定间隔直接读系统光标位置，
    /// 光标在窗口外也能继续跟手；左键松开同样由轮询兜底（松开时若光标在
    /// 窗口外，同样收不到 `on_mouse_up`），并在结束时保留最后一帧位置。
    fn begin_drag(
        &mut self,
        hwnd: isize,
        cursor: Point<DevicePixels>,
        origin: Point<DevicePixels>,
        cx: &mut Context<Self>,
    ) {
        self.drag_seq = self.drag_seq.wrapping_add(1);
        let seq = self.drag_seq;
        self.drag = Some(StickyDrag {
            seq,
            hwnd,
            start_cursor: cursor,
            start_origin: origin,
        });

        let this = cx.entity().downgrade();
        cx.spawn(move |_this, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                // 已应用的位置：光标没动就不必重复移动窗口。
                let mut applied: Option<(i32, i32)> = None;
                loop {
                    Timer::after(Duration::from_millis(DRAG_POLL_MS)).await;
                    // 这轮拖动已被结束（松开 / 松开激活键 / 开始了新一轮）则退出。
                    let Ok(Some(drag)) =
                        this.update(&mut cx, |view, _| view.drag.filter(|drag| drag.seq == seq))
                    else {
                        break;
                    };
                    if let Some(cursor) = cursor_position() {
                        let target = drag.target_origin(cursor);
                        if applied != Some((target.x.0, target.y.0)) {
                            applied = Some((target.x.0, target.y.0));
                            move_hwnd_to(drag.hwnd, target);
                        }
                    }
                    if !left_button_down() {
                        this.update(&mut cx, |view, cx| {
                            if view.drag.is_some_and(|drag| drag.seq == seq) {
                                view.drag = None;
                                cx.notify();
                            }
                        })
                        .ok();
                        break;
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn set_content(&mut self, title: impl Into<SharedString>, content: &str) {
        self.title = title.into();
        self.pending_document = Some(decode_record_content(content));
        // 内容变了要重新测量自然宽度并重算缩放。
        self.content_measured = false;
    }

    pub(crate) fn set_style(
        &mut self,
        opacity: f32,
        background_opacity: f32,
        click_through: bool,
        movable: bool,
        activation_key: StickyActivationKey,
    ) {
        self.opacity = opacity;
        self.background_opacity = background_opacity;
        self.click_through = click_through;
        self.movable = movable;
        self.activation_key = activation_key;
    }

    /// 把当前窗口尺寸换算成编辑器可用宽度并立即重排。
    ///
    /// 窗口尺寸变化后不能只依赖下一帧的布局回填：放大时容器变宽，
    /// 缺少这次主动通知会导致文本仍按旧宽度换行（看起来内容没跟着放大）。
    fn sync_editor_width(&mut self, cx: &mut Context<Self>) {
        let window_width = f32::from(self.size.width);
        let host_width = sticky_host_width(window_width);
        // 窗口保持默认尺寸，内容等比缩小适配：原始内容太宽时不会把窗口撑大。
        // 只缩不放（上限 1）避免文字被过度放大；缩小有下限以保证基本可读。
        // 用户手动缩放窗口时，文字与图片仍共用同一系数一起变化。
        let scale = if self.natural_content_width > 1.0 {
            (host_width / self.natural_content_width).clamp(STICKY_MIN_CONTENT_SCALE, 1.0)
        } else {
            1.0
        };
        self.editor.update(cx, |editor, cx| {
            editor.set_host_width(px(host_width), cx);
            editor.set_content_scale(scale, cx);
        });
    }

    /// 背景色 / 背景透明度跟随主题与设置变化时同步给编辑器组件。
    ///
    /// 只在真正变化时下发，避免渲染期间反复 notify 造成持续重绘。
    fn sync_editor_background(&mut self, background: Hsla, cx: &mut Context<Self>) {
        let applied = (
            background.h,
            background.s,
            background.l,
            background.a,
            self.background_opacity,
        );
        if self.bg_applied == Some(applied) {
            return;
        }
        self.bg_applied = Some(applied);
        let background_opacity = self.background_opacity;
        self.editor.update(cx, |editor, cx| {
            editor.set_background(Some(background), cx);
            editor.set_background_opacity(background_opacity, cx);
        });
    }
}

/// 切换窗口的**系统外观**（DWM 描边 + 阴影）。
///
/// - `active = false`：关闭描边与阴影，未激活时贴屏只剩内容，没有窗口轮廓；
/// - `active = true`：恢复系统默认外观，按住激活键时保留正常的窗口投影。
///
/// 这些边线 / 阴影由桌面窗口管理器在非客户区绘制，和应用内的 `border`、
/// `shadow` 样式无关，所以只能通过 DWM 属性控制：
/// - `DWMWA_BORDER_COLOR`：描边颜色，`DWMWA_COLOR_NONE` 表示不画；
/// - `DWMWA_NCRENDERING_POLICY`：`DWMNCRP_DISABLED` 关闭非客户区渲染（阴影）。
///
/// 返回值表示是否有任一属性设置成功。Win11 22H2 及以上支持描边颜色；
/// 老系统会返回 `E_INVALIDARG`，此处静默忽略——老系统本身不画这圈边，
/// 也不影响其它功能，调用方记录状态后不再重复尝试即可。
fn apply_system_window_chrome(window: &Window, active: bool) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMNCRENDERINGPOLICY, DWMNCRP_DISABLED, DWMNCRP_USEWINDOWSTYLE, DWMWA_BORDER_COLOR,
        DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute,
    };

    // 注意：`Window` 自己也有一个同名方法（返回 AnyWindowHandle），
    // 这里必须显式调用 trait 上的实现才能拿到原生窗口句柄。
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return false;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);

    let border_color = if active {
        DWMWA_COLOR_DEFAULT
    } else {
        DWMWA_COLOR_NONE
    };
    let ncrp: DWMNCRENDERINGPOLICY = if active {
        DWMNCRP_USEWINDOWSTYLE
    } else {
        DWMNCRP_DISABLED
    };

    unsafe {
        let border_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_color as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok();
        let shadow_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            &ncrp as *const DWMNCRENDERINGPOLICY as *const core::ffi::c_void,
            std::mem::size_of::<DWMNCRENDERINGPOLICY>() as u32,
        )
        .is_ok();
        border_ok || shadow_ok
    }
}

/// 激活键当前是否按下。使用系统级按键状态，窗口无需焦点。
fn activation_key_down(key: StickyActivationKey) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
    };
    let vk = match key {
        StickyActivationKey::Ctrl => VK_CONTROL,
        StickyActivationKey::Alt => VK_MENU,
        StickyActivationKey::Shift => VK_SHIFT,
        StickyActivationKey::Win => VK_LWIN,
    };
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}

/// 取当前窗口对应的 Win32 句柄。
fn window_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// 把窗口移动到指定的屏幕物理坐标。
fn move_window_to(window: &Window, origin: Point<DevicePixels>) {
    if let Some(hwnd) = window_hwnd(window) {
        move_hwnd_to(hwnd, origin);
    }
}

/// 按原生句柄移动窗口：拖动时的光标轮询任务拿不到 `&mut Window`，
/// 只能直接操作句柄（与 [move_window_to] 走同一套 SetWindowPos 参数）。
fn move_hwnd_to(hwnd: isize, origin: Point<DevicePixels>) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindow, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    };
    let handle = HWND(hwnd as *mut core::ffi::c_void);
    unsafe {
        // 窗口可能在拖动途中被关闭，句柄失效时直接放弃。
        if !IsWindow(Some(handle)).as_bool() {
            return;
        }
        let _ = SetWindowPos(
            handle,
            None,
            origin.x.0,
            origin.y.0,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// 系统级左键是否仍按着：光标在窗口外也能读到，用于拖动兜底结束。
fn left_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

/// 把窗口缩放到指定的逻辑尺寸（保持左上角不动）。
///
/// 走 GPUI 的 `Window::resize`，让尺寸变化经过完整的窗口管线
/// （WM_SIZE → 更新 viewport → 重新布局）。直接用 SetWindowPos 改尺寸时，
/// GPUI 的 viewport 可能滞后，导致视图按旧尺寸渲染（缩小被裁切看似正常，
/// 放大后内容仍停留在旧宽度）。
fn resize_window_to(window: &mut Window, logical: Size<Pixels>) {
    window.resize(logical);
}

/// 当前屏幕光标的物理坐标。
fn cursor_position() -> Option<Point<DevicePixels>> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pos = POINT::default();
    unsafe { GetCursorPos(&mut pos).ok()? };
    Some(point(DevicePixels(pos.x), DevicePixels(pos.y)))
}

/// 窗口原点的物理坐标。
fn window_origin(window: &Window) -> Point<DevicePixels> {
    let scale = window.scale_factor();
    let origin = window.bounds().origin;
    point(
        DevicePixels((f32::from(origin.x) * scale).round() as i32),
        DevicePixels((f32::from(origin.y) * scale).round() as i32),
    )
}

impl ToolboxApp {
    /// 打开（或复用）指定记录的贴屏窗口，并同步内容与样式。
    ///
    /// 多条记录可以同时贴屏，每条记录各自持有一个独立窗口。
    pub(crate) fn open_sticky_window(&mut self, record_id: i64, cx: &mut Context<Self>) {
        let Ok(Some(record)) = note_repo::get_record(&self.db, record_id) else {
            return;
        };
        let title = record.title.clone();
        let content = record.content.clone();

        // 已有窗口：只刷新内容与样式，不重复创建。
        if let Some((_, view)) = self.sticky_windows.get(&record_id) {
            let view = view.clone();
            view.update(cx, |view, cx| {
                view.set_content(title, &content);
                view.set_style(
                    self.sticky_opacity,
                    self.sticky_background_opacity,
                    self.sticky_click_through,
                    self.sticky_movable,
                    self.sticky_activation_key,
                );
                cx.notify();
            });
            return;
        }

        let bounds = self.next_sticky_bounds(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            show: true,
            // PopUp：Windows 下带 WS_EX_TOPMOST，始终浮在其它窗口之上。
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            mouse_passthrough: self.sticky_click_through,
            ..Default::default()
        };

        let weak = cx.weak_entity();
        let on_close = move |window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |this, cx| {
                let _ = note_repo::set_record_pinned_screen(&this.db, record_id, false);
                this.sticky_windows.remove(&record_id);
                this.status_left = "记录已取消贴屏".into();
                this.refresh_status_bar(cx);
                cx.notify();
            });
            window.remove_window();
        };

        let opacity = self.sticky_opacity;
        let background_opacity = self.sticky_background_opacity;
        let click_through = self.sticky_click_through;
        let movable = self.sticky_movable;
        let activation_key = self.sticky_activation_key;
        let view = cx.new(move |cx| {
            StickyRecordView::new(
                title,
                &content,
                opacity,
                background_opacity,
                click_through,
                movable,
                activation_key,
                on_close,
                cx,
            )
        });
        view.update(cx, |view, cx| view.watch_activation(cx));
        let root = view.clone();
        match cx.open_window(options, move |window, _cx| {
            // 窗口创建后立刻关掉系统描边与阴影，避免出现一帧的默认轮廓。
            apply_system_window_chrome(window, false);
            root
        }) {
            Ok(handle) => {
                self.sticky_windows.insert(record_id, (handle, view));
            }
            Err(e) => {
                self.status_left = format!("贴屏窗口打开失败：{e}").into();
            }
        }
    }

    /// 计算新贴屏窗口的位置：主屏右侧自上而下依次排布，超出底部后向左换列。
    fn next_sticky_bounds(&self, cx: &mut Context<Self>) -> Bounds<Pixels> {
        let (screen_x, screen_y, screen_w, screen_h) = cx
            .primary_display()
            .map(|display| {
                let b = display.visible_bounds();
                (
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                )
            })
            .unwrap_or((0.0, 0.0, 1920.0, 1080.0));

        let row_height = STICKY_HEIGHT + STICKY_GAP;
        let usable_height = (screen_h - STICKY_TOP - STICKY_MARGIN).max(row_height);
        let rows_per_column = (usable_height / row_height).floor().max(1.0) as usize;

        let index = self.sticky_windows.len();
        let column = index / rows_per_column;
        let row = index % rows_per_column;

        let x = screen_x + screen_w
            - STICKY_WIDTH
            - STICKY_MARGIN
            - column as f32 * (STICKY_WIDTH + STICKY_GAP);
        let y = screen_y + STICKY_TOP + row as f32 * row_height;

        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(STICKY_WIDTH), px(STICKY_HEIGHT)),
        }
    }

    /// 关闭指定记录的贴屏窗口（不动数据库里的贴屏标记）。
    pub(crate) fn remove_sticky_window(&mut self, record_id: i64, cx: &mut Context<Self>) {
        if let Some((handle, _)) = self.sticky_windows.remove(&record_id) {
            cx.spawn(move |_this, cx: &mut AsyncApp| {
                let mut cx = cx.clone();
                async move {
                    let _ = handle.update(&mut cx, |_, window, _| window.remove_window());
                }
            })
            .detach();
        }
    }

    /// 贴屏记录内容变化后刷新窗口展示。
    pub(crate) fn sync_sticky_content(&mut self, record_id: i64, cx: &mut Context<Self>) {
        let Some((_, view)) = self.sticky_windows.get(&record_id) else {
            return;
        };
        let view = view.clone();
        let Ok(Some(record)) = note_repo::get_record(&self.db, record_id) else {
            return;
        };
        let title = record.title;
        let content = record.content;
        view.update(cx, |view, cx| {
            view.set_content(title, &content);
            cx.notify();
        });
    }

    /// 配置变化后同步所有贴屏窗口的样式。
    pub(crate) fn sync_sticky_style(&mut self, cx: &mut Context<Self>) {
        let opacity = self.sticky_opacity;
        let background_opacity = self.sticky_background_opacity;
        let click_through = self.sticky_click_through;
        let movable = self.sticky_movable;
        let activation_key = self.sticky_activation_key;
        let views: Vec<Entity<StickyRecordView>> = self
            .sticky_windows
            .values()
            .map(|(_, view)| view.clone())
            .collect();
        for view in views {
            view.update(cx, |view, cx| {
                view.set_style(
                    opacity,
                    background_opacity,
                    click_through,
                    movable,
                    activation_key,
                );
                cx.notify();
            });
        }
    }
}

impl Render for StickyRecordView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = use_theme(cx);

        // 未激活时不操作；若开启了点击穿透且未激活，则完全穿透到底层窗口。
        // 按住激活键时临时关闭穿透，保证能正常操作。
        let passthrough = self.click_through && !self.active;
        if self.passthrough_applied != Some(passthrough) {
            window.set_mouse_passthrough(passthrough);
            self.passthrough_applied = Some(passthrough);
        }

        // 系统描边与阴影同样只在按住激活键时出现：未激活时窗口没有轮廓，
        // 松开后重新关闭。只在状态切换时调用一次 DWM，老系统不支持时
        // 属性设置失败会被静默忽略，不影响内容显示。
        if self.dwm_chrome_applied != Some(self.active) {
            self.dwm_chrome_applied = Some(self.active);
            apply_system_window_chrome(window, self.active);
        }

        // 把最新内容装进富文本编辑器（窗口对象只在渲染阶段可用）。
        if let Some((document, assets)) = self.pending_document.take() {
            self.editor.update(cx, |editor, cx| {
                editor.set_document_with_assets(document, assets, window, cx);
            });
        }

        // 首帧测量内容自然宽度，据此把内容等比缩小到默认窗口内。
        // 窗口本身保持默认尺寸，避免原始内容很宽时初始窗口过大。
        if !self.content_measured {
            self.content_measured = true;
            self.natural_content_width = f32::from(
                self.editor.read(cx).measure_natural_size(window).width,
            )
            .max(1.0);
            self.sync_editor_width(cx);
        }

        // 背景（颜色 + 透明度）由编辑器组件绘制：主题切换 / 透明度调整时同步一次。
        self.sync_editor_background(theme.tokens.popover, cx);
        // 卡片本身的分区（标题栏 / 页脚）用同一背景，保证整块底色连续且只有一层。
        let background = theme.tokens.popover.opacity(self.background_opacity);

        let on_close = self.on_close.clone();
        let this_drag_down = cx.entity();
        let this_drag_move = cx.entity();
        let this_drag_up = cx.entity();
        let this_resize_down = cx.entity();
        let this_resize_move = cx.entity();
        let this_resize_up = cx.entity();
        let this_pinch = cx.entity();

        let movable = self.movable;
        // 只有按住激活键时才可操作；未激活时无标题、无关闭键。
        let operable = self.active;
        let draggable = operable && movable;
        let activation_label = self.activation_key.label();

        // 卡片本身不拦截鼠标事件，内容滚动交给编辑器自己处理；
        // 只挂 Pinch（Windows 下 Ctrl+滚轮会被平台转换为 Pinch）用于缩放。
        let mut card = div()
            .id("sticky-note-card")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_md()
            .opacity(self.opacity)
            .on_pinch(move |event, window, cx| {
                if !operable {
                    return;
                }
                this_pinch.update(cx, |view, cx| {
                    let factor = (event.delta * 0.12).exp();
                    let width =
                        (f32::from(view.size.width) * factor).clamp(STICKY_MIN_W, STICKY_MAX_W);
                    let height =
                        (f32::from(view.size.height) * factor).clamp(STICKY_MIN_H, STICKY_MAX_H);
                    view.size = size(px(width), px(height));
                    resize_window_to(window, view.size);
                    view.sync_editor_width(cx);
                    cx.notify();
                });
            });
        // 边框与阴影只在激活态绘制：未激活时元素上完全没有边线样式，
        // 而不是画一条透明边（透明边在某些渲染路径下仍会留下细线）。
        if operable {
            card = card
                .border_1()
                .border_color(theme.tokens.border)
                .shadow_md();
        }

        // 标题栏：仅按住激活键时显示，含标题、关闭按钮，并支持拖动移动窗口。
        let mut header = div()
            .id("sticky-header")
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(STICKY_PADDING))
            .pt(px(STICKY_PADDING))
            .bg(background)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.tokens.foreground)
                    .text_ellipsis()
                    .child(self.title.clone()),
            );
        if draggable {
            header = header
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    let Some(cursor) = cursor_position() else {
                        return;
                    };
                    let Some(hwnd) = window_hwnd(window) else {
                        return;
                    };
                    let origin = window_origin(window);
                    this_drag_down.update(cx, |view, cx| {
                        view.begin_drag(hwnd, cursor, origin, cx);
                        cx.notify();
                    });
                })
                // 光标还在标题栏内时同步移动，响应更即时；
                // 一旦光标离开，交给 `begin_drag` 里的系统光标轮询继续驱动。
                .on_mouse_move(move |_, window, cx| {
                    this_drag_move.update(cx, |view, _| {
                        let Some(drag) = view.drag else {
                            return;
                        };
                        let Some(cursor) = cursor_position() else {
                            return;
                        };
                        move_window_to(window, drag.target_origin(cursor));
                    });
                })
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    this_drag_up.update(cx, |view, cx| {
                        if view.drag.take().is_some() {
                            cx.notify();
                        }
                    });
                });
        }
        if operable {
            header = header.child(
                IconButton::new("x")
                    .variant(ButtonVariant::Ghost)
                    .size(px(22.))
                    .icon_size(px(14.))
                    .on_click(move |_, window, cx| {
                        (on_close)(window, cx);
                    }),
            );
        }
        // 未激活时不渲染标题栏：无标题、无关闭键。
        if operable {
            card = card.child(header);
        }
        card = card.child(
            // 内容交给封装好的富文本编辑器：与主窗口同一套渲染，图片可见、可滚动。
            // 背景也由编辑器绘制（背景色 + 背景透明度），卡片只负责边框与整体透明度。
            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(self.editor.clone()),
        );
        if operable {
            card = card.child(
                div()
                    .flex_none()
                    .px(px(STICKY_PADDING))
                    .pb(px(STICKY_PADDING))
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .bg(background)
                    .child(format!(
                        "拖动标题移动 · 滚轮滚动 · 右下角缩放 · 松开 {activation_label} 恢复"
                    )),
            );
        }

        // 未激活时盖一层透明遮罩，吞掉所有鼠标事件（点击、拖动、滚轮），
        // 实现「不可操作」；滚动交给 GPUI 的事件分发，遮罩在最上层可拦截。
        if !operable {
            card = card.child(
                div()
                    .id("sticky-inactive-mask")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_down(MouseButton::Right, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_move(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_up(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_mouse_up(MouseButton::Right, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_scroll_wheel(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_pinch(|_, _, cx| {
                        cx.stop_propagation();
                    }),
            );
        }

        // 右下角缩放手柄：必须最后添加，命中测试才会位于内容之上。
        if operable {
            card = card.child(
                div()
                    .id("sticky-resize-grip")
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(GRIP_SIZE))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(MouseButton::Left, move |_, _window, cx| {
                        let Some(cursor) = cursor_position() else {
                            return;
                        };
                        this_resize_down.update(cx, |view, cx| {
                            let start_size = view.size;
                            view.resize = Some(StickyResize {
                                start_cursor: cursor,
                                start_size,
                            });
                            cx.notify();
                        });
                        cx.stop_propagation();
                    })
                    .on_mouse_move(move |_, window, cx| {
                        this_resize_move.update(cx, |view, cx| {
                            let Some(resize) = &view.resize else {
                                return;
                            };
                            let Some(cursor) = cursor_position() else {
                                return;
                            };
                            let scale = window.scale_factor();
                            let dw = (cursor.x.0 - resize.start_cursor.x.0) as f32 / scale;
                            let dh = (cursor.y.0 - resize.start_cursor.y.0) as f32 / scale;
                            let width = (f32::from(resize.start_size.width) + dw)
                                .clamp(STICKY_MIN_W, STICKY_MAX_W);
                            let height = (f32::from(resize.start_size.height) + dh)
                                .clamp(STICKY_MIN_H, STICKY_MAX_H);
                            view.size = size(px(width), px(height));
                            resize_window_to(window, view.size);
                            view.sync_editor_width(cx);
                            cx.notify();
                        });
                    })
                    .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                        this_resize_up.update(cx, |view, cx| {
                            if view.resize.take().is_some() {
                                cx.notify();
                            }
                        });
                    }),
            );
        }
        card
    }
}
