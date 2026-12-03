//! 网卡配置切换的进度弹窗（仿 netsetman）。
//!
//! 托盘右键切换配置时主窗口通常不开，配置页里的状态文字看不到；
//! 这里用一个独立置顶小窗反馈：应用中显示进度条，结束后显示结果并在数秒后自动关闭。
//! 弹窗只负责展示，不执行任何配置操作。

use std::time::Duration;

use fc_ui::components::progress::{ProgressBar, ProgressSize, ProgressVariant};
use fc_ui::theme::{Theme, use_theme};
use gpui::*;

use crate::network_adapter::AdapterProfile;

/// 弹窗尺寸（逻辑像素）。
const POPUP_WIDTH: f32 = 340.0;
const POPUP_HEIGHT: f32 = 150.0;
/// 距屏幕可视区域右下角的边距。
const EDGE_MARGIN: f32 = 12.0;
/// 进度条推进间隔。
const PROGRESS_TICK: Duration = Duration::from_millis(40);
/// 成功结果的展示时长。
const RESULT_HOLD: Duration = Duration::from_secs(4);
/// 失败结果的展示时长（留出阅读错误信息的时间）。
const FAILURE_HOLD: Duration = Duration::from_secs(8);

/// 应用阶段。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    /// 正在应用，进度条推进中。
    Running,
    /// 应用完成，携带服务返回的说明。
    Done(String),
    /// 应用失败，携带错误信息。
    Failed(String),
}

/// 网卡配置切换弹窗视图。
pub struct NetApplyPopup {
    profile: SharedString,
    adapter: SharedString,
    /// 应用中已经历的秒数，用来推进进度条。
    elapsed: f32,
    phase: Phase,
}

impl NetApplyPopup {
    fn new(profile: String, adapter: String, cx: &mut Context<Self>) -> Self {
        let view = Self {
            profile: profile.into(),
            adapter: adapter.into(),
            elapsed: 0.0,
            phase: Phase::Running,
        };
        // 应用期间按固定节拍推进进度条；结束后由 finish() 置为完成态，循环自行退出。
        cx.spawn(|this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                loop {
                    Timer::after(PROGRESS_TICK).await;
                    let running = this
                        .update(&mut cx, |view, cx| view.tick(cx))
                        .unwrap_or(false);
                    if !running {
                        break;
                    }
                }
            }
        })
        .detach();
        view
    }

    // @Description: 推进一帧进度；返回是否仍在应用中
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        if self.phase != Phase::Running {
            return false;
        }
        self.elapsed += PROGRESS_TICK.as_secs_f32();
        cx.notify();
        true
    }

    /// 进度条显示值：应用中按指数逼近 1（永远到不了），结束后拉满。
    fn progress(&self) -> f32 {
        if self.phase == Phase::Running {
            1.0 - (-self.elapsed / 3.0).exp()
        } else {
            1.0
        }
    }
}

impl Render for NetApplyPopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = use_theme(cx);
        let (status_label, status_color, variant, message): (
            SharedString,
            Hsla,
            ProgressVariant,
            SharedString,
        ) = match &self.phase {
            Phase::Running => (
                "应用中".into(),
                theme.tokens.muted_foreground,
                ProgressVariant::Default,
                "正在应用并等待系统确认…".into(),
            ),
            Phase::Done(message) => (
                "已生效".into(),
                rgb(0x4caf50).into(),
                ProgressVariant::Success,
                message.clone().into(),
            ),
            Phase::Failed(error) => (
                "失败".into(),
                theme.tokens.destructive,
                ProgressVariant::Destructive,
                format!("应用失败：{error}").into(),
            ),
        };

        div()
            .size_full()
            .p_2()
            .child(
                div()
                    .w_full()
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.tokens.border)
                    .bg(theme.tokens.popover)
                    .shadow_md()
                    .p_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.tokens.foreground)
                                    .child("网卡配置"),
                            )
                            .child(div().text_xs().text_color(status_color).child(status_label)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child(format!("「{}」→ {}", self.profile, self.adapter)),
                    )
                    .child(ProgressBar::new(self.progress()).variant(variant).size(ProgressSize::Sm))
                    .child(
                        div()
                            .id("net-popup-message")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child(message),
                    ),
            )
    }
}

// @Description: 在主屏右下角（托盘上方）打开进度弹窗；返回窗口句柄
pub(crate) fn open(
    cx: &mut App,
    profile: &AdapterProfile,
) -> Result<WindowHandle<NetApplyPopup>, String> {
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
    let x = screen_x + screen_w - POPUP_WIDTH - EDGE_MARGIN;
    let y = screen_y + screen_h - POPUP_HEIGHT - EDGE_MARGIN;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(x), px(y)),
            size: size(px(POPUP_WIDTH), px(POPUP_HEIGHT)),
        })),
        titlebar: None,
        focus: false,
        show: true,
        // PopUp：Windows 下带 WS_EX_TOPMOST，始终浮在其它窗口之上。
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let adapter = profile.adapter.trim();
    let adapter_label = if adapter.is_empty() {
        "自动选择网卡"
    } else {
        adapter
    };
    let view = cx.new(|cx| {
        NetApplyPopup::new(profile.name.clone(), adapter_label.to_string(), cx)
    });
    let root = view.clone();
    cx.open_window(options, move |_window, _cx| root)
        .map_err(|e| e.to_string())
}

// @Description: 按结果文字估算弹窗所需高度：卡片固定部分约 102px，文本区按显示宽度折行估算；
//               估算只是初值，文本区自身可滚动兜底
fn estimate_height(message: &str) -> f32 {
    const BASE: f32 = 102.0;
    const LINE_HEIGHT: f32 = 17.0;
    // 文本区可用宽度约 300px；12px 字号下每行约 50 个显示宽度单位（中文/全角计 2）
    const UNITS_PER_LINE: f32 = 50.0;
    let units: f32 = message
        .chars()
        .map(|ch| {
            let code = ch as u32;
            let wide = matches!(
                code,
                0x2E80..=0x9FFF
                    | 0xAC00..=0xD7AF
                    | 0xF900..=0xFAFF
                    | 0xFF01..=0xFF60
                    | 0xFFE0..=0xFFE6
            );
            if wide { 2.0 } else { 1.0 }
        })
        .sum();
    let lines = (units / UNITS_PER_LINE).ceil().max(1.0);
    (BASE + lines * LINE_HEIGHT + 8.0).clamp(POPUP_HEIGHT, 420.0)
}

// @Description: 写入结果，按内容加高窗口避免文字被遮挡，并在展示一段时间后自动关闭
pub(crate) fn finish(
    handle: WindowHandle<NetApplyPopup>,
    result: Result<String, String>,
    cx: &mut App,
) {
    let hold = if result.is_err() {
        FAILURE_HOLD
    } else {
        RESULT_HOLD
    };
    let phase = match result {
        Ok(message) => Phase::Done(message),
        Err(error) => Phase::Failed(error),
    };
    let needed_height = match &phase {
        Phase::Running => POPUP_HEIGHT,
        Phase::Done(message) | Phase::Failed(message) => estimate_height(message),
    };
    if let Err(e) = handle.update(cx, |view, window, cx| {
        view.phase = phase;
        if needed_height > POPUP_HEIGHT {
            window.resize(size(px(POPUP_WIDTH), px(needed_height)));
        }
        cx.notify();
    }) {
        crate::logging::warn("network", format!("更新进度弹窗失败：{e}"));
    }
    cx.spawn(move |cx: &mut AsyncApp| {
        let mut cx = cx.clone();
        async move {
            Timer::after(hold).await;
            let _ = handle.update(&mut cx, |_, window, _| window.remove_window());
        }
    })
    .detach();
}

// @Description: 立即关闭弹窗（开始新一次应用时替换旧的结果）
pub(crate) fn close(handle: WindowHandle<NetApplyPopup>, cx: &mut App) {
    cx.spawn(move |cx: &mut AsyncApp| {
        let mut cx = cx.clone();
        async move {
            let _ = handle.update(&mut cx, |_, window, _| window.remove_window());
        }
    })
    .detach();
}
