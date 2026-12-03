#![allow(unused_imports)]
use std::collections::HashSet;
use gpui::*;
use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::icon::Icon;
use fc_ui::components::icon_button::IconButton;
use fc_ui::components::input::{Input, InputSize, InputVariant};
use fc_ui::components::input_state::InputState;
use fc_ui::components::resizable::{ResizableState, h_resizable, resizable_panel};
use fc_ui::components::select::{Select, SelectOption};
use fc_ui::components::slider::{Slider, SliderState};
use fc_ui::components::toggle::{LabelSide, Toggle, ToggleSize};
use fc_ui::navigation::status_bar::{StatusBar, StatusItem};
use fc_ui::navigation::tree::{TreeList, TreeNode};
use fc_ui::overlays::context_menu::{ContextMenu, ContextMenuItem};
use fc_ui::overlays::dialog::{Dialog, DialogSize};
use fc_ui::overlays::hover_card::{HoverCard, HoverCardPosition, HoverCardAlignment};
use fc_ui::theme::{Theme, use_theme};
use crate::app::*;
use crate::database::{
    catalog_repo, catalog_repo::CatalogNode,
    resource_repo::{self, Resource, ResourceEntry, ResourceType},
    settings_repo, sqlite_sys::Connection,
};

impl ToolboxApp {
    // @Description: 顶部栏：应用名（左）+ 水平居中的全局搜索框（约占 2/3 宽）+ 主题 / 设置 / 关闭（右）
    // @param cx 视图上下文
    // @return 顶栏元素
    pub(crate) fn top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = use_theme(cx);
        let this_settings = cx.entity();
        let this_theme = cx.entity();
        let this_close = cx.entity();
        let this_exit_search = cx.entity();
        let global_search = self.search_field("/m 菜单 | /f 文件 | /c 命令", &theme, cx);

        div()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                this_exit_search.update(cx, |this, cx| {
                    if this.search_focused
                        || !this.query.is_empty()
                        || this.search_overlay_open
                    {
                        this.clear_search_now(window, cx);
                    }
                });
            })
            .flex_none()
            .flex()
            .items_center()
            .gap_3()
            .h(px(56.))
            .px_4()
            .bg(theme.tokens.card)
            .border_b_1()
            .border_color(theme.tokens.border)
            .child(
                // 左侧拖动区：应用名靠左，宽度由 flex_1 自动平衡，保证搜索框居中
                div()
                    .flex_1()
                    .flex()
                    .justify_start()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(22.))
                                    .rounded_md()
                                    .bg(gpui::rgb(0x5b8cff))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(gpui::rgb(0xffffff))
                                    .child("T"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.tokens.foreground)
                                    .child("GPUI Toolbox"),
                            ),
                    )
            )
            .child(
                // 全局搜索框：宽度占顶栏三分之二，两个 flex_1 空白区等宽，故水平居中
                div()
                    .flex_none()
                    .w(relative(2.0 / 3.0))
                    .child(global_search),
            )
            .child(
                // 右侧：空白拖动区 + 主题切换 / 设置 / 关闭 入口
                div()
                    .flex_1()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .child(
                        // 独立拖动区：避免 Drag 命中区域覆盖到按钮，导致按钮点击变成拖窗
                        div()
                            .flex_1()
                            .h_full()
                            .window_control_area(WindowControlArea::Drag),
                    )
                    .child(
                        {
                            let theme_icon = if self.theme_is_dark { "sun" } else { "moon" };
                            IconButton::new(theme_icon)
                                .variant(ButtonVariant::Ghost)
                                .size(px(32.))
                                .icon_size(px(16.))
                                .on_click(move |_event, _window, cx| {
                                    let this = this_theme.clone();
                                    this.update(cx, |this, cx| this.toggle_theme(cx));
                                })
                                .into_any_element()
                        }
                    )
                    .child(
                        IconButton::new("settings")
                            .variant(ButtonVariant::Ghost)
                            .size(px(32.))
                            .icon_size(px(16.))
                            .on_click(move |_event, _window, cx| {
                                let this = this_settings.clone();
                                this.update(cx, |this, cx| this.open_settings(cx));
                            }),
                    )
                    .child(
                        // 关闭按钮：按“关闭时隐藏”设置决定隐藏窗口或退出程序
                        IconButton::new("x")
                            .variant(ButtonVariant::Ghost)
                            .size(px(32.))
                            .icon_size(px(16.))
                            .on_click(move |_event, window, cx| {
                                let this = this_close.clone();
                                this.update(cx, |this, cx| this.close_window(window, cx));
                            }),
                    ),
            )
            .into_any_element()
    }

}
