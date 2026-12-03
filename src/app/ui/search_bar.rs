#![allow(unused_imports)]
use fc_ui::components::icon::Icon;
use fc_ui::components::input::{Input, InputSize, InputVariant};
use fc_ui::theme::Theme;
use gpui::*;

use crate::app::*;

impl ToolboxApp {
    // @Description: 顶栏内联搜索框：与结果下拉框联动，失焦/清空时自动收起
    pub(crate) fn search_field(
        &self,
        placeholder: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this_change = cx.entity();
        let this_enter = cx.entity();
        let this_focus = cx.entity();
        let this_blur = cx.entity();
        let this_clear = cx.entity();
        let state = self.global_search.clone();
        let has_query = !self.query.is_empty();

        let suffix = if has_query {
            div()
                .id("global-search-clear")
                .flex()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded_sm()
                .cursor_pointer()
                .hover(|mut style| {
                    style.background = Some(theme.tokens.muted.into());
                    style
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    this_clear.update(cx, |this, cx| this.clear_search_now(window, cx));
                    cx.stop_propagation();
                })
                .child(
                    Icon::new("x")
                        .size(px(12.))
                        .color(theme.tokens.muted_foreground),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let input = Input::new(&state)
            .variant(InputVariant::Default)
            .size(InputSize::Md)
            .placeholder(placeholder)
            .prefix(
                Icon::new("search")
                    .size(px(14.))
                    .color(theme.tokens.muted_foreground),
            )
            .w_full()
            .suffix(suffix)
            .on_change(move |value, cx| {
                this_change.update(cx, |this, cx| this.apply_search(&value, cx));
            })
            .on_enter(move |_, cx| {
                this_enter.update(cx, |this, cx| this.commit_search(cx));
            })
            .on_focus(move |_, cx| {
                this_focus.update(cx, |this, cx| {
                    this.set_search_focused(true, cx);
                    this.open_search_results(cx);
                });
            })
            .on_blur(move |_, cx| {
                this_blur.update(cx, |this, cx| {
                    this.set_search_focused(false, cx);
                    this.clear_search_if_active(cx);
                });
            });

        div()
            .id("global-search-host")
            .w_full()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
            })
            .child(input)
            .into_any_element()
    }
}
