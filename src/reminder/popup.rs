//! 提醒弹窗：独立置顶小窗，用于「弹窗提醒」。

use std::rc::Rc;
use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::theme::{Theme, use_theme};
use gpui::*;

/// 弹窗尺寸（逻辑像素）。
pub(crate) const POPUP_WIDTH: f32 = 340.0;
pub(crate) const POPUP_HEIGHT: f32 = 168.0;

/// 提醒弹窗视图。
pub struct ReminderPopupView {
    title: SharedString,
    body: SharedString,
    level: String,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl ReminderPopupView {
    pub(crate) fn new(
        title: String,
        body: String,
        level: String,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            level,
            on_close: Rc::new(on_close),
        }
    }
}

impl Render for ReminderPopupView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme: Theme = use_theme(cx);
        let accent: Hsla = match self.level.as_str() {
            "urgent" => rgb(0xff5c5c).into(),
            "important" => rgb(0xffab40).into(),
            _ => rgb(0x5b8cff).into(),
        };
        let level_label = match self.level.as_str() {
            "urgent" => "紧急",
            "important" => "重要",
            _ => "一般",
        };
        let on_close = self.on_close.clone();

        div()
            .size_full()
            .p_3()
            .flex()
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
                    .overflow_hidden()
                    .child(div().flex_none().h(px(4.)).w_full().bg(accent))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .px_3()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.tokens.foreground)
                                            .child(self.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(accent)
                                            .child(level_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.tokens.muted_foreground)
                                    .child(self.body.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px_3()
                            .pb_2()
                            .flex()
                            .justify_end()
                            .child(
                                Button::new("reminder-popup-ack", "知道了")
                                    .variant(ButtonVariant::Default)
                                    .size(ButtonSize::Sm)
                                    .on_click(move |_, window, cx| {
                                        (on_close)(window, cx);
                                    }),
                            ),
                    ),
            )
    }
}
