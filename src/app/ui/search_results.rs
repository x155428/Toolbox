#![allow(unused_imports)]
use fc_ui::components::icon::Icon;
use fc_ui::theme::Theme;
use fc_ui::virtual_list::vlist_uniform;
use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::app::*;

const ROW_HEIGHT: Pixels = px(34.);
const MAX_VISIBLE_ROWS: usize = 10;

impl ToolboxApp {
    // @Description: 搜索框下方的实时结果下拉框：样式对齐 VS Code Quick Input
    pub(crate) fn search_results_overlay(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_results = cx.entity();
        let results = self.search_results.clone();
        let count = results.len();
        let selected = self.search_selected;
        let visible_rows = count.min(MAX_VISIBLE_ROWS).max(1);
        let list_height = px(34.0 * visible_rows as f32);
        let row_theme = theme.clone();

        let list = if count > 0 {
            let list = vlist_uniform(
                "global-search-results",
                count,
                ROW_HEIGHT,
                move |range, _, _| {
                    range
                        .map(|index| {
                            let this_row = this_results.clone();
                            let result = results[index].clone();
                            let (icon, title, subtitle, action_hint) = match &result {
                                SearchResult::Menu { label, path, .. } => {
                                    ("folder", label.clone(), path.clone(), "选中")
                                }
                                SearchResult::File { name, path, is_dir } => (
                                    if *is_dir { "folder" } else { "file" },
                                    name.clone(),
                                    path.clone(),
                                    "打开",
                                ),
                                SearchResult::Command { text } => {
                                    ("arrow-right", text.clone(), String::new(), "执行")
                                }
                            };
                            let row = div()
                                .id(format!("global-search-result-{index}"))
                                .w_full()
                                .h(ROW_HEIGHT)
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .cursor_pointer()
                                // 与资源卡片同理：文件打开可能隐藏窗口，必须等 mouseup
                                // 派发完成后再执行，避免 GPUI 残留按下/选中状态。
                                .on_click(move |_, _, cx| {
                                    this_row.update(cx, |this, cx| {
                                        this.activate_search_result(index, cx);
                                    });
                                    cx.stop_propagation();
                                });
                            let row = if index == selected {
                                row.bg(row_theme.tokens.accent)
                            } else {
                                row.hover(|mut style| {
                                    style.background =
                                        Some(row_theme.tokens.accent.opacity(0.35).into());
                                    style
                                })
                            };
                            row.child(
                                Icon::new(icon)
                                    .size(px(15.))
                                    .color(row_theme.tokens.foreground),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(row_theme.tokens.foreground)
                                            .text_ellipsis()
                                            .child(title),
                                    )
                                    .when(!subtitle.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(row_theme.tokens.muted_foreground)
                                                .text_ellipsis()
                                                .child(subtitle),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(row_theme.tokens.muted_foreground)
                                    .child(action_hint),
                            )
                        })
                        .collect()
                },
            )
            .track_scroll(&self.search_scroll_handle)
            .overscan(2);
            div().w_full().h(list_height).child(list)
        } else {
            div()
                .h(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.tokens.muted_foreground)
                .child("没有匹配结果")
        };

        div()
            .id("global-search-results-dropdown")
            .absolute()
            .top(px(52.))
            .left(relative(1.0 / 6.0))
            .w(relative(2.0 / 3.0))
            .max_h(px(416.))
            .mt_1()
            .flex()
            .flex_col()
            .gap_1()
            .overflow_hidden()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.popover)
            .shadow_md()
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child(self.search_status.clone())
                    .child(format!("{count} 条结果")),
            )
            .child(list)
            .child(
                div()
                    .flex_none()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .px_2()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("↑↓ 选择 · Enter 执行 · Esc 关闭"),
            )
            .into_any_element()
    }
}
