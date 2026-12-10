#![allow(unused_imports)]
use std::collections::HashSet;
use gpui::prelude::*;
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
use fc_ui::virtual_list::vlist_uniform;
use crate::icon_manager::IconManager;
use crate::app::*;
use super::super::app_tree::{ResourceDragItem, TreeDragPreview};
use crate::database::{
    catalog_repo, catalog_repo::CatalogNode,
    resource_repo::{self, Resource, ResourceEntry, ResourceType},
    settings_repo, sqlite_sys::Connection,
};

const CARD_WIDTH: Pixels = px(96.);
const CARD_HEIGHT: Pixels = px(92.);
const GRID_GAP: Pixels = px(16.);
const GRID_PADDING_X: Pixels = px(24.);
const GRID_PADDING_TOP: Pixels = px(24.);
const ROW_EXTENT: Pixels = px(108.);

fn resource_kind(rtype: &str) -> NodeKind {
    match rtype {
        "folder" => NodeKind::Folder,
        "file" => NodeKind::File,
        "app" => NodeKind::App,
        "shortcut" => NodeKind::App,
        _ => NodeKind::Url,
    }
}

/// 单击模式只在第一次点击触发；双击模式忽略第一次点击，第二次及以后触发。
fn should_open_resource(double_click: bool, click_count: usize) -> bool {
    if double_click {
        click_count >= 2
    } else {
        click_count == 1
    }
}

/// 资源卡片左右半区的排序落点：左半区插到目标之前，右半区插到目标之后。
fn resource_reorder_zone(
    target_entry_id: i64,
    after: bool,
    this_reorder: Entity<ToolboxApp>,
) -> AnyElement {
    div()
        .absolute()
        .top(px(0.))
        .left(if after { px(48.) } else { px(0.) })
        .w(px(48.))
        .h(CARD_HEIGHT)
        .drag_over::<ResourceDragItem>(|style, _, _, _| {
            style
                .bg(gpui::rgba(0x5b8cff30))
                .border_1()
                .border_color(gpui::rgb(0x5b8cff))
                .rounded_md()
        })
        .on_drop::<ResourceDragItem>(move |drag, _, cx| {
            this_reorder.update(cx, |this, cx| {
                this.reorder_resource_entry(drag.entry_id, target_entry_id, after, cx);
            });
        })
        .into_any_element()
}

fn render_resource_card(
    idx: usize,
    entry: &ResourceEntry,
    res: &Resource,
    theme: &Theme,
    app: &mut App,
    icons: Entity<IconManager>,
    high_priority: bool,
    double_click_to_open: bool,
    enable_reorder: bool,
    drag_active: bool,
    this_open: Entity<ToolboxApp>,
    this_menu: Entity<ToolboxApp>,
    this_reorder: Entity<ToolboxApp>,
) -> AnyElement {
    let display = entry.display_name.as_deref().unwrap_or(&res.name);
    let kind = resource_kind(&res.rtype);
    let entry_id = entry.id;
    let resource_id = res.id;
    let rtype = res.rtype.clone();
    let path = res.path.clone();
    let url = res.url.clone();
    let target_path = res.target_path.clone();
    let launch_args = res.launch_args.clone();
    let name = display.to_string();
    let drag_entry_id = entry_id;
    let drag_label: SharedString = name.clone().into();
    let icon_path = match res.rtype.as_str() {
        // app：优先取目标路径，再取自身路径
        "app" => res
            .target_path
            .as_deref()
            .or(res.path.as_deref())
            .map(str::to_string),
        // shortcut：快捷方式本身的路径（SHGetFileInfo 自动解析 lnk 图标）
        "shortcut" => res.path.as_deref().map(str::to_string),
        _ => res
            .path
            .as_deref()
            .or(res.target_path.as_deref())
            .map(str::to_string),
    };
    let icon_path = icon_path.map(|p| crate::paths::resolve_resource_path_string(&p));
    let cached_icon = icons.update(app, |manager, cx| {
        manager.get_or_request(resource_id, &res.rtype, icon_path.as_deref(), high_priority, cx)
    });
    let icon_child: AnyElement = if let Some(image) = cached_icon {
        gpui::img(image)
            .w(px(48.))
            .h(px(48.))
            .object_fit(gpui::ObjectFit::Contain)
            .into_any_element()
    } else {
        Icon::new(kind.icon())
            .size(px(40.))
            .color(theme.tokens.foreground)
            .into_any_element()
    };

    let card = div()
        .id(format!("resource-card-{}", entry_id))
        .relative()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .p_2()
        .w(CARD_WIDTH)
        .h(CARD_HEIGHT)
        .rounded_md()
        .hover(|mut style| {
            style.background = Some(theme.tokens.accent.opacity(0.35).into());
            style
        })
        .cursor_pointer();
    let card = if enable_reorder {
        card.on_drag(
            ResourceDragItem {
                entry_id: drag_entry_id,
                label: drag_label,
            },
            |drag, cursor_offset, _window, cx| {
                cx.new(|_| TreeDragPreview::new(drag.label.clone(), cursor_offset))
            },
        )
    } else {
        card
    };
    let mut card = card
        // 打开动作必须等鼠标抬起后再执行：若放在 mousedown 中，ShellExecute 或
        // 随后的隐藏窗口会抢在 mouseup 派发前发生，GPUI 收不到释放事件，
        // 导致鼠标一直保持按下/选中状态。
        .on_click(move |event, _window, cx| {
            if should_open_resource(double_click_to_open, event.click_count()) {
                this_open.update(cx, |this, cx| this.open_resource_by_index(idx, cx));
            }
        })
        .on_mouse_down(MouseButton::Right, move |event, _window, cx| {
            let position = event.position;
            this_menu.update(cx, |this, cx| {
                this.open_resource_menu(
                    position,
                    entry_id,
                    resource_id,
                    rtype.clone(),
                    path.clone(),
                    url.clone(),
                    target_path.clone(),
                    launch_args.clone(),
                    name.clone(),
                    cx,
                );
            });
        })
        .child(icon_child)
        .child(
            div()
                .text_xs()
                .text_color(theme.tokens.foreground)
                .text_ellipsis()
                .w_full()
                .text_center()
                .child(display.to_string()),
        );

    if drag_active && enable_reorder {
        card = card
            .child(resource_reorder_zone(entry_id, false, this_reorder.clone()))
            .child(resource_reorder_zone(entry_id, true, this_reorder));
    }
    card.into_any_element()
}

impl ToolboxApp {
    // @Description: Center resource workspace (empty state + virtualized card grid + drop target)
    pub(crate) fn resources_panel(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_root_menu = cx.entity();

        let group_name = self
            .selected
            .as_deref()
            .and_then(|id| find_item(&self.tree_items, id))
            .map(|item| item.label.clone())
            .unwrap_or_else(|| "未选择分组".to_string());

        let has_group = self.selected_catalog_id().is_some();

        let resources = self.resource_snapshot.clone();
        // 列数直接从中栏实际分栏宽度计算，窗口/分隔条变化时 h_resizable
        // 会更新 panel bounds 并触发重新渲染，不再依赖 on_resize 状态回写。
        let sizes = self.resizable_state.read(cx).sizes().clone();
        let center_width = sizes.get(1).copied().unwrap_or(px(768.));
        let available = center_width - GRID_PADDING_X * 2.0;
        let columns = ((available + GRID_GAP) / (CARD_WIDTH + GRID_GAP))
            .floor()
            .max(1.0) as usize;
        let row_count = (resources.len() + columns - 1) / columns;
        let this_open = cx.entity();
        let this_menu = cx.entity();
        let this_reorder = cx.entity();
        let icons = self.icons.clone();
        let double_click_to_open = self.resource_double_click_to_open;
        let enable_reorder = !self.layout_locked;


        let content: AnyElement = if !has_group {
            // 未选择分组：引导
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_center()
                .child(
                    Icon::new("folder")
                        .size(px(48.))
                        .color(theme.tokens.muted_foreground),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.tokens.foreground)
                        .child("请先在左侧选择一个分组"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child("拖拽文件 / 文件夹到这里即可添加资源"),
                )
                .into_any_element()
        } else if resources.is_empty() {
            // 空分组：拖拽提示
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_center()
                .child(
                    Icon::new("download")
                        .size(px(48.))
                        .color(theme.tokens.muted_foreground),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.tokens.foreground)
                        .child("将文件、文件夹或快捷方式拖到此处"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(format!("即可添加到分组「{}」", group_name)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child("或在空白处右键 → 添加资源"),
                )
                .into_any_element()
        } else {
            // 有资源：按行虚拟化的图标网格，只渲染可见行 + overscan
            let grid = vlist_uniform(
                "resource-virtual-grid",
                row_count,
                ROW_EXTENT,
                move |visible_rows, _window, app| {
                    let theme = use_theme(app);
                    let visible: Vec<usize> = visible_rows.collect();
                    let visible_mid = visible
                        .get(visible.len() / 2)
                        .copied()
                        .unwrap_or(0);
                    let mut rows = Vec::with_capacity(visible.len());
                    for row in visible {
                        let high_priority = row.abs_diff(visible_mid) <= 2;
                        let start = row * columns;
                        let end = (start + columns).min(resources.len());
                        let cards: Vec<AnyElement> = (start..end)
                            .map(|idx| {
                                let (entry, res) = &resources[idx];
                                render_resource_card(
                                    idx,
                                    entry,
                                    res,
                                    &theme,
                                    app,
                                    icons.clone(),
                                    high_priority,
                                    double_click_to_open,
                                    enable_reorder,
                                    app.has_active_drag(),
                                    this_open.clone(),
                                    this_menu.clone(),
                                    this_reorder.clone(),
                                )
                            })
                            .collect();
                        rows.push(
                            div()
                                .id(format!("resource-row-{row}"))
                                .flex()
                                .w_full()
                                .h(ROW_EXTENT)
                                .items_start()
                                .gap_4()
                                .children(cards),
                        );
                    }
                    rows
                },
            )
            .track_scroll(&self.resource_scroll_handle)
            .overscan(3);

            div()
                .id("resource-grid-host")
                .size_full()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .pl(GRID_PADDING_X)
                        .pr(GRID_PADDING_X)
                        .pt(GRID_PADDING_TOP)
                        .child(grid),
                )
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.tokens.background)
            .child(
                // 工作区主体：拖拽目标 + 右键菜单
                div()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .on_drop(cx.listener(move |_this, paths: &ExternalPaths, window, cx| {
                        // Windows COM 的 DoDragDrop 回调期间 GPUI 不允许 Entity lease
                        // 必须用 defer_in 把实际处理延迟到 COM 栈弹出之后
                        let path_bufs: Vec<std::path::PathBuf> = paths.paths().to_vec();
                        cx.defer_in(window, move |this, _w, cx| {
                            if !this.ensure_layout_editable(cx) {
                                return;
                            }
                            // 构造一个 ExternalPaths 来复用现有逻辑
                            // 但 ExternalPaths 不支持构造，直接在这里内联处理
                            if let Some(catalog_id) = this.selected_catalog_id() {
                                let mut added = 0i64;
                                for path in &path_bufs {
                                    let identity = path.to_string_lossy().to_string();
                                    // Windows API 精确判定类型（快捷方式 / 可执行 / 目录）
                                    let rtype = ToolboxApp::classify_path(&identity, path);
                                    let identity_key = format!("{}:{}", rtype.as_str(), identity);
                                    let name = path
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("未命名")
                                        .to_string();
                                    // 快捷方式：IShellLinkW 解析目标文件与启动参数
                                    let (target_path, launch_args) =
                                        ToolboxApp::shortcut_details(rtype, &identity);
                                    let resource_id = match resource_repo::insert_or_get_resource(
                                        &this.db, rtype, &identity_key, &name,
                                        Some(&identity), None,
                                        target_path.as_deref(),
                                    ) {
                                        Ok(id) => id,
                                        Err(e) => {
                                            eprintln!("[toolbox] 添加资源失败: {e}");
                                            continue;
                                        }
                                    };
                                    // 写入启动参数 / 目标文件（仅快捷方式 / 应用）
                                    // 已存在的旧记录若缺失目标数据，也需要补齐
                                    if rtype == ResourceType::Shortcut || rtype == ResourceType::App {
                                        let _ = resource_repo::update_launch_args(
                                            &this.db, resource_id, launch_args.as_deref(),
                                        );
                                    }
                                    if let Some(tp) = target_path.as_deref() {
                                        let _ = resource_repo::update_target_path(
                                            &this.db, resource_id, Some(tp),
                                        );
                                    }
                                    this.invalidate_resource_icon(resource_id, cx);
                                    let sort_order =
                                        resource_repo::next_entry_sort_order(&this.db, catalog_id)
                                            .unwrap_or(0);
                                    match resource_repo::insert_entry(
                                        &this.db, catalog_id, resource_id, None, sort_order,
                                    ) {
                                        Ok(changes) if changes > 0 => added += 1,
                                        Ok(_) => {}
                                        Err(e) => eprintln!("[toolbox] 绑定资源失败: {e}"),
                                    }
                                }
                                if added > 0 {
                                    this.status_left =
                                        format!("已添加 {} 个资源到当前分组", added).into();
                                } else {
                                    this.status_left =
                                        "未新增资源（可能已存在于当前分组）".into();
                                }
                            } else {
                                this.status_left = "请先在左侧选择一个分组".into();
                            }
                            // 延迟 reload_tree（内部 refresh_status_bar + refresh_resources）
                            this.reload_tree(cx);
                        });
                    }))
                    .on_mouse_down(MouseButton::Right, move |event, _window, cx| {
                        let position = event.position;
                        this_root_menu
                            .update(cx, |this, cx| this.open_root_menu(position, MenuOrigin::CenterPanel, cx));
                    })
                    .child(content),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::should_open_resource;

    #[test]
    fn resource_open_mode_respects_click_count() {
        assert!(should_open_resource(false, 1));
        assert!(!should_open_resource(false, 2));
        assert!(!should_open_resource(true, 1));
        assert!(should_open_resource(true, 2));
        assert!(should_open_resource(true, 3));
    }
}
