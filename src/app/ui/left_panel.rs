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
use super::app_tree::AppTreeView;
use crate::database::{
    catalog_repo, catalog_repo::CatalogNode,
    resource_repo::{self, Resource, ResourceEntry, ResourceType},
    settings_repo, sqlite_sys::Connection,
};

impl ToolboxApp {
    // @Description: 左栏：多层级树形目录（搜索 / 新建 / 右键管理 / 拖拽添加）
    // @param cx 视图上下文
    // @return 左栏元素
    pub(crate) fn left_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = use_theme(cx);
        let (nodes, expanded) = self.tree_data();
        // 目录过滤由顶部统一搜索的 /m 指令驱动
        let query = self.menu_query.clone();
        let selected = self.selected.clone();
        let has_tree = !self.tree_items.is_empty();

        let this_select = cx.entity();
        let this_toggle = cx.entity();
        let this_node_menu = cx.entity();
        let this_drop = cx.entity();
        let this_resource_drop = cx.entity();
        let this_new = cx.entity();
        let this_clear = cx.entity();
        let this_lock = cx.entity();
        let this_root_menu = cx.entity();
        let this_header_menu = cx.entity();

        // 搜索过滤或布局锁定时禁用拖拽，避免可见位置与真实兄弟顺序不一致
        let enable_drag = query.is_empty() && !self.layout_locked;

        let lock_icon = if self.layout_locked { "lock" } else { "unlock" };
        let lock_variant = if self.layout_locked {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Ghost
        };
        let lock_tip = if self.layout_locked {
            "锁定中，点击解锁"
        } else {
            "锁定布局（禁止变更资源和分组）"
        };

        let tree = AppTreeView::new(
            nodes,
            expanded,
            selected,
            query.clone(),
            enable_drag,
            Arc::new(move |id, _window, cx| {
                let id = id.to_string();
                let this = this_select.clone();
                this.update(cx, |this, cx| {
                    let label = find_item(&this.tree_items, &id)
                        .map(|item| item.label.clone())
                        .unwrap_or_default();
                    this.selected = Some(id);
                    this.status_left = format!("已选择：{}", label).into();
                    if this.center_view != CenterView::Resources {
                        this.center_view = CenterView::Resources;
                    }
                    this.refresh_status_bar(cx);
                    this.refresh_resources(cx);
                });
            }),
            Arc::new(move |id, open, _window, cx| {
                let id = id.to_string();
                let this = this_toggle.clone();
                this.update(cx, |this, cx| {
                    if open {
                        this.expanded.insert(id);
                    } else {
                        this.expanded.remove(&id);
                    }
                    cx.notify();
                });
            }),
            Arc::new(move |id, event, _window, cx| {
                let id = id.to_string();
                let position = event.position;
                let this = this_node_menu.clone();
                this.update(cx, |this, cx| this.open_node_menu(id, position, cx));
            }),
            Arc::new(move |source, target, position, _window, cx| {
                let source = source.to_string();
                let target = target.to_string();
                let this = this_drop.clone();
                this.update(cx, |this, cx| {
                    this.move_tree_node(&source, &target, position, cx);
                });
            }),
            Arc::new(move |entry_id, target, _window, cx| {
                let target = target.to_string();
                let this = this_resource_drop.clone();
                this.update(cx, |this, cx| {
                    this.move_resource_to_catalog(entry_id, &target, cx);
                });
            }),
        );

        let tree_view: AnyElement = if !has_tree {
            div()
                .p_4()
                .text_xs()
                .text_color(theme.tokens.muted_foreground)
                .child("暂无分组，点击「新建」创建")
                .into_any_element()
        } else {
            tree.into_any_element()
        };

        // 顶部行：标题与「新建」同排；目录搜索已合并到顶部搜索栏
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .h(px(52.))
            .px_2()
            .bg(theme.tokens.card)
            .border_b_1()
            .border_color(theme.tokens.border)
            .on_mouse_down(MouseButton::Right, move |event, _window, cx| {
                let position = event.position;
                this_header_menu.update(cx, |this, cx| this.open_root_menu(position, MenuOrigin::LeftPanel, cx));
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.tokens.foreground)
                    .child("目录"),
            )
            .child(
                HoverCard::new()
                    .id("hover-card-layout-lock")
                    .position(HoverCardPosition::Top)
                    .alignment(HoverCardAlignment::Center)
                    .min_w(px(160.0))
                    .trigger(
                        Button::new("layout-lock", "")
                            .variant(lock_variant)
                            .size(ButtonSize::Icon)
                            .icon(lock_icon)
                            .aria_label(lock_tip)
                            .h(px(28.0))
                            .min_w(px(28.0))
                            .max_w(px(28.0))
                            .px(px(6.0))
                            .on_click(move |_event, _window, cx| {
                                let locked = !this_lock.read(cx).layout_locked;
                                this_lock.update(cx, |this, cx| this.set_layout_locked(locked, cx));
                            }),
                    )
                    .content(div().px_2().py_0().text_xs().child(lock_tip)),
            )
            .child(
                HoverCard::new()
                    .id("hover-card-new-root-group")
                    .position(HoverCardPosition::Top)
                    .alignment(HoverCardAlignment::Center)
                    .min_w(px(48.0))
                    .max_w(px(48.0))
                    .trigger(
                        Button::new("new-root-group", "")
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Icon)
                            .icon("plus")
                            .aria_label("新建")
                            .h(px(28.0))
                            .min_w(px(28.0))
                            .max_w(px(28.0))
                            .px(px(6.0))
                            .disabled(self.layout_locked)
                            .on_click(move |_event, _window, cx| {
                                this_new.update(cx, |this, cx| this.begin_create_group(None, cx));
                            }),
                    )
                    .content(div().px_2().py_0().text_xs().child("新建")),
            )
            .child(
                HoverCard::new()
                    .id("hover-card-clear-all")
                    .position(HoverCardPosition::Top)
                    .alignment(HoverCardAlignment::Center)
                    .min_w(px(48.0))
                    .max_w(px(48.0))
                    .trigger(
                        Button::new("clear-all", "")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Icon)
                            .icon("trash")
                            .aria_label("清空")
                            .h(px(28.0))
                            .min_w(px(28.0))
                            .max_w(px(28.0))
                            .px(px(6.0))
                            .disabled(self.layout_locked)
                            .on_click(move |_event, _window, cx| {
                                this_clear.update(cx, |this, cx| this.begin_clear_all(cx));
                            }),
                    )
                    .content(div().px_2().py_0().text_xs().child("清空")),
            );

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.tokens.card)
            .child(header)
            .child(
                div()
                    .id("tree-scroll")
                    .flex_1()
                    .min_h_0()
                    .py_1()
                    .overflow_y_scroll()
                    .on_mouse_down(MouseButton::Right, move |event, _window, cx| {
                        let position = event.position;
                        this_root_menu.update(cx, |this, cx| this.open_root_menu(position, MenuOrigin::LeftPanel, cx));
                    })
                    .child(tree_view),
            )
            .into_any_element()
    }

}
