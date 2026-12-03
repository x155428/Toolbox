//! 项目内封装的可拖拽目录树视图。
//! 参考 open-gpui-ui-components 的 controlled move 设计，
//! 但使用当前项目的 fc-gpui/fc-ui 类型，避免混用不同 GPUI fork。

#![allow(unused_imports)]
use std::collections::HashSet;
use std::sync::Arc;

use fc_ui::components::icon::Icon;
use fc_ui::theme::use_theme;
use gpui::prelude::*;
use gpui::*;

use crate::app::{NodeKind, TreeDropPosition, TreeItem};

#[derive(Clone)]
pub(crate) struct TreeDragItem {
    pub id: String,
    pub label: SharedString,
}

#[derive(Clone)]
pub(crate) struct ResourceDragItem {
    pub entry_id: i64,
    pub label: SharedString,
}

pub(crate) struct TreeDragPreview {
    label: SharedString,
    cursor_offset: Point<Pixels>,
}

impl TreeDragPreview {
    pub(crate) fn new(label: SharedString, cursor_offset: Point<Pixels>) -> Self {
        Self { label, cursor_offset }
    }
}

impl Render for TreeDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = use_theme(cx);
        // GPUI 会把预览放在 mouse_position - cursor_offset。
        // 这里把偏移补回来，让预览始终跟随鼠标，而不是落在原行左上角。
        div()
            .ml(self.cursor_offset.x)
            .mt(self.cursor_offset.y)
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .shadow_md()
            .text_sm()
            .text_color(theme.tokens.foreground)
            .child(self.label.clone())
    }
}

#[derive(Clone)]
struct FlatRow {
    item: TreeItem,
    level: usize,
}

fn flatten_items(
    items: &[TreeItem],
    expanded: &HashSet<String>,
    filter: &str,
    level: usize,
) -> Vec<FlatRow> {
    let filter_lower = filter.trim().to_ascii_lowercase();
    let mut rows = Vec::new();
    for item in items {
        let children = flatten_items(&item.children, expanded, filter, level + 1);
        let self_match = filter_lower.is_empty()
            || item.label.to_ascii_lowercase().contains(&filter_lower);
        if !self_match && children.is_empty() {
            continue;
        }
        rows.push(FlatRow { item: item.clone(), level });
        let should_expand = expanded.contains(&item.id) || (!filter_lower.is_empty() && !children.is_empty());
        if should_expand {
            rows.extend(children);
        }
    }
    rows
}

type SelectCallback = Arc<dyn Fn(&str, &mut Window, &mut App) + Send + Sync + 'static>;
type ToggleCallback = Arc<dyn Fn(&str, bool, &mut Window, &mut App) + Send + Sync + 'static>;
type RightClickCallback =
    Arc<dyn Fn(&str, &MouseDownEvent, &mut Window, &mut App) + Send + Sync + 'static>;
type DropCallback =
    Arc<dyn Fn(&str, &str, TreeDropPosition, &mut Window, &mut App) + Send + Sync + 'static>;
type ResourceDropCallback =
    Arc<dyn Fn(i64, &str, &mut Window, &mut App) + Send + Sync + 'static>;

/// 可拖拽的目录树视图。
#[derive(IntoElement)]
pub(crate) struct AppTreeView {
    items: Vec<TreeItem>,
    expanded: HashSet<String>,
    selected: Option<String>,
    filter: String,
    enable_drag: bool,
    on_select: SelectCallback,
    on_toggle: ToggleCallback,
    on_right_click: RightClickCallback,
    on_drop: DropCallback,
    on_resource_drop: ResourceDropCallback,
}

impl AppTreeView {
    pub fn new(
        items: Vec<TreeItem>,
        expanded: HashSet<String>,
        selected: Option<String>,
        filter: String,
        enable_drag: bool,
        on_select: SelectCallback,
        on_toggle: ToggleCallback,
        on_right_click: RightClickCallback,
        on_drop: DropCallback,
        on_resource_drop: ResourceDropCallback,
    ) -> Self {
        Self {
            items,
            expanded,
            selected,
            filter,
            enable_drag,
            on_select,
            on_toggle,
            on_right_click,
            on_drop,
            on_resource_drop,
        }
    }

    fn drop_zone(
        &self,
        target_id: String,
        position: TreeDropPosition,
        indent: Pixels,
        on_drop: DropCallback,
    ) -> AnyElement {
        let target_for_drop = target_id.clone();
        // Inside 使用整行热区并整行高亮；Before/After 覆盖上下边缘。
        // 边缘保留 10px，兼顾“同级中间插入”的可操作性与节点主体高亮。
        let (top, height, left) = match position {
            TreeDropPosition::Before => (px(0.), px(10.), indent),
            TreeDropPosition::Inside => (px(0.), px(32.), px(0.)),
            TreeDropPosition::After => (px(22.), px(10.), indent),
        };
        div()
            .absolute()
            .top(top)
            .left(left)
            .right(px(0.))
            .h(height)
            .drag_over::<TreeDragItem>(move |style, _, _, _| match position {
                TreeDropPosition::Before => {
                    style.border_t_2().border_color(gpui::rgb(0x5b8cff))
                }
                TreeDropPosition::After => {
                    style.border_b_2().border_color(gpui::rgb(0x5b8cff))
                }
                TreeDropPosition::Inside => style
                    .bg(gpui::rgba(0x5b8cff30))
                    .border_1()
                    .border_color(gpui::rgb(0x5b8cff))
                    .rounded_md(),
            })
            .on_drop::<TreeDragItem>(move |drag, window, cx| {
                on_drop(&drag.id, &target_for_drop, position, window, cx);
            })
            .into_any_element()
    }

    /// 资源卡片拖到目录节点：整行高亮，放开即移动资源入口。
    fn resource_drop_zone(
        &self,
        target_id: String,
        on_resource_drop: ResourceDropCallback,
    ) -> AnyElement {
        let target_for_resource = target_id;
        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .right(px(0.))
            .h(px(32.))
            .drag_over::<ResourceDragItem>(|style, _, _, _| {
                style
                    .bg(gpui::rgba(0x22c55e30))
                    .border_1()
                    .border_color(gpui::rgb(0x22c55e))
                    .rounded_md()
            })
            .on_drop::<ResourceDragItem>(move |drag, window, cx| {
                on_resource_drop(drag.entry_id, &target_for_resource, window, cx);
            })
            .into_any_element()
    }
}

impl RenderOnce for AppTreeView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = use_theme(cx);
        let rows = flatten_items(&self.items, &self.expanded, &self.filter, 0);
        // 目录搜索过滤时禁用树节点自身拖拽，但仍允许资源卡片拖入可见目录
        let drag_active = cx.has_active_drag();

        div()
            .flex()
            .flex_col()
            .w_full()
            .bg(gpui::transparent_black())
            .children(rows.into_iter().map(|row| {
                let id = row.item.id.clone();
                let label: SharedString = row.item.label.clone().into();
                let has_children = !row.item.children.is_empty();
                let is_expanded = self.expanded.contains(&id);
                let is_selected = self.selected.as_ref() == Some(&id);
                let indent = px((row.level as f32) * 16.0 + 8.0);

                let on_select = self.on_select.clone();
                let on_toggle = self.on_toggle.clone();
                let on_right_click = self.on_right_click.clone();
                let on_drop = self.on_drop.clone();
                let on_resource_drop = self.on_resource_drop.clone();
                let id_click = id.clone();
                let id_toggle = id.clone();
                let id_right = id.clone();
                let drag_id = id.clone();

                let mut element = div()
                    .id(format!("app-tree-row-{}", id))
                    .relative()
                    .w_full()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl(indent)
                    .pr_2()
                    .cursor(CursorStyle::PointingHand)
                    .bg(if is_selected {
                        theme.tokens.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if is_selected {
                        theme.tokens.accent_foreground
                    } else {
                        theme.tokens.primary
                    })
                    .when(!is_selected, |this| {
                        this.hover(|mut style| {
                            style.background = Some(theme.tokens.accent.opacity(0.5).into());
                            style
                        })
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        on_select(&id_click, window, cx);
                        if has_children {
                            on_toggle(&id_toggle, !is_expanded, window, cx);
                        }
                    })
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        on_right_click(&id_right, event, window, cx);
                    })
                    .when(self.enable_drag, |this| {
                        this.on_drag(
                            TreeDragItem {
                                id: drag_id,
                                label: label.clone(),
                            },
                            |drag, cursor_offset, _window, cx| {
                                let label = drag.label.clone();
                                cx.new(|_| TreeDragPreview { label, cursor_offset })
                            },
                        )
                    })
                    .child(
                        div()
                            .w(px(16.))
                            .h(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if has_children {
                                Icon::new(if is_expanded { "arrow-down" } else { "arrow-right" })
                                    .size(px(12.))
                            } else {
                                Icon::new("").size(px(12.))
                            }),
                    )
                    .child(Icon::new(row.item.kind.icon()).size(px(16.)))
                    .child(div().flex_1().text_sm().child(label.clone()));

                if drag_active {
                    // Inside 先渲染作为整行高亮，Before/After 后渲染覆盖上下边缘命中。
                    element = element
                        .child(self.drop_zone(id.clone(), TreeDropPosition::Inside, indent, on_drop.clone()))
                        .child(self.drop_zone(id.clone(), TreeDropPosition::Before, indent, on_drop.clone()))
                        .child(self.drop_zone(id.clone(), TreeDropPosition::After, indent, on_drop));
                    if matches!(row.item.kind, NodeKind::Group) {
                        element = element.child(self.resource_drop_zone(id.clone(), on_resource_drop));
                    }
                }
                element.into_any_element()
            }))
    }
}
