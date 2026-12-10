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
    // @Description: 拖拽移动目录节点：先解析受控移动，再在事务中同步数据库
    pub(crate) fn move_tree_node(
        &mut self,
        source_id: &str,
        target_id: &str,
        position: TreeDropPosition,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let Some(mv) = resolve_drop_target(&self.tree_items, source_id, target_id, position) else {
            self.status_left = "无法移动到该位置：可能形成循环或超过三层".into();
            self.refresh_status_bar(cx);
            return;
        };

        let Ok(node_id) = mv.source_id.parse::<i64>() else {
            self.status_left = "移动失败：节点 id 无效".into();
            self.refresh_status_bar(cx);
            return;
        };
        let parent_id = match mv.target_parent_id.as_deref() {
            Some(id) => match id.parse::<i64>() {
                Ok(id) => Some(id),
                Err(_) => {
                    self.status_left = "移动失败：父节点 id 无效".into();
                    self.refresh_status_bar(cx);
                    return;
                }
            },
            None => None,
        };

        match catalog_repo::move_node(&self.db, node_id, parent_id, mv.target_index) {
            Ok(()) => {
                self.status_left = "目录已移动".into();
                let expand_parent = mv.target_parent_id.clone();
                self.reload_tree(cx);
                if let Some(parent) = expand_parent {
                    self.expanded.insert(parent);
                    cx.notify();
                }
                crate::logging::info(
                    "catalog",
                    format!("tree node moved: {} -> {:?}@{}", mv.source_id, mv.target_parent_id, mv.target_index),
                );
            }
            Err(e) => {
                self.status_left = format!("目录移动失败：{e}").into();
                crate::logging::error("catalog", format!("tree node move failed: {e}"));
                self.refresh_status_bar(cx);
            }
        }
    }

    // @Description: 打开「清空全部菜单」确认对话框（需求②：移除冗余的"新建"按钮，改为清空按钮）
    // @param cx 视图上下文
    pub(crate) fn begin_clear_all(&mut self, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        self.context_menu = None;
        self.clear_dialog = None;

        let this = cx.entity();
        let this_cancel = this.clone();
        let this_confirm = this.clone();
        let this_close = this.clone();

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("清空全部菜单")
                .description("将删除所有菜单及其下绑定的资源。\n资源实体本身保留（以便复用），但所有绑定关系将被清除。\n此操作不可撤销。")
                .size(DialogSize::Sm)
                .show_close_button(false)
                .footer(move |_window, _cx| {
                    let this_cancel = this_cancel.clone();
                    let this_confirm = this_confirm.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("clear-all-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this_cancel.update(cx, |this, cx| this.close_clear_dialog(cx));
                                }),
                        )
                        .child(
                            Button::new("clear-all-confirm", "清空")
                                .variant(ButtonVariant::Destructive)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this_confirm.update(cx, |this, cx| this.clear_all_data(cx));
                                }),
                        )
                })
                .on_close(move |_window, cx| {
                    this_close.update(cx, |this, cx| this.close_clear_dialog(cx));
                })
        });

        self.clear_dialog = Some(dialog);
        // 无输入框，Enter 直接执行确认。
        self.dialog_enter = Some(std::rc::Rc::new(move |this, _window, cx| {
            this.clear_all_data(cx);
        }));
        cx.notify();
    }

    // @Description: 关闭清空确认对话框
    // @param cx 视图上下文
    pub(crate) fn close_clear_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog_enter = None;
        if self.clear_dialog.take().is_some() {
            cx.notify();
        }
    }

    // @Description: 执行清空全部菜单（外键 CASCADE 自动清 resource_entry）
    // @param cx 视图上下文
    pub(crate) fn clear_all_data(&mut self, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        match catalog_repo::clear_all_nodes(&self.db) {
            Ok(changes) => {
                self.clear_dialog = None;
                self.dialog_enter = None;
                self.selected = None;
                self.status_left = format!("已清空全部菜单（删除 {} 个节点）", changes).into();
                self.reload_tree(cx);
            }
            Err(e) => {
                eprintln!("[toolbox] 清空菜单失败: {e}");
                self.status_left = format!("清空失败：{e}").into();
                self.refresh_status_bar(cx);
            }
        }
    }


    // @Description: 打开新建分组对话框
    // @param parent 父节点 id（None 表示根目录）
    // @param cx 视图上下文
    pub(crate) fn begin_create_group(&mut self, parent: Option<String>, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        if let Some(parent_id) = parent.as_deref() {
            if find_item(&self.tree_items, parent_id).is_none()
                || !can_create_child(&self.tree_items, parent_id)
            {
                return;
            }
        }

        self.context_menu = None;
        self.dialog_enter = None;

        let parent_label = parent
            .as_deref()
            .and_then(|id| find_item(&self.tree_items, id))
            .map(|item| item.label.clone());
        let parent_depth = parent
            .as_deref()
            .and_then(|id| depth_of(&self.tree_items, id))
            .unwrap_or(0);
        let new_depth = parent_depth + 2;
        let description = match &parent_label {
            Some(label) => format!(
                "在「{}」下新建子分组（第 {} 层，最多 {} 层）",
                label, new_depth, MAX_DEPTH
            ),
            None => format!("在根目录下新建分组（第 1 层，最多 {} 层）", MAX_DEPTH),
        };
        let default_name = unique_child_name(&self.tree_items, parent.as_deref(), "新建分组");
        let input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("输入分组名称")
                .select_on_focus(true)
                .value(default_name)
        });

        let this = cx.entity();
        let input_body = input.clone();
        let input_footer = input.clone();
        let this_enter = this.clone();
        let this_create = this.clone();
        let this_cancel = this.clone();
        let this_close = this.clone();
        let parent_enter = parent.clone();
        let parent_create = parent.clone();

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("新建分组")
                .description(description)
                .size(DialogSize::Sm)
                .show_close_button(false)
                .child(move |_window, _cx| {
                    let input = input_body.clone();
                    let this = this_enter.clone();
                    let parent = parent_enter.clone();
                    Input::new(&input)
                        .placeholder("输入分组名称")
                        .on_enter(move |value, cx| {
                            let name = value.to_string();
                            this.update(cx, |this, cx| {
                                this.create_group(parent.clone(), &name, cx)
                            });
                        })
                })
                .footer(move |_window, _cx| {
                    let input = input_footer.clone();
                    let this_create = this_create.clone();
                    let this_cancel = this_cancel.clone();
                    let parent = parent_create.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("group-dialog-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this_cancel.update(cx, |this, cx| this.close_dialog(cx));
                                }),
                        )
                        .child(
                            Button::new("group-dialog-create", "创建")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    let name = input.read(cx).content().to_string();
                                    this_create.update(cx, |this, cx| {
                                        this.create_group(parent.clone(), &name, cx)
                                    });
                                }),
                        )
                })
                .on_close(move |_window, cx| {
                    this_close.update(cx, |this, cx| this.close_dialog(cx));
                })
        });

        self.pending_focus = Some(input.read(cx).focus_handle(cx));
        self.group_dialog = Some(GroupDialogState { dialog });
        cx.notify();
    }

    // @Description: 打开删除确认对话框
    // @param id 待删除的节点 id
    // @param cx 视图上下文
    pub(crate) fn begin_delete_node(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let Some(item) = find_item(&self.tree_items, &id) else {
            return;
        };
        let label = item.label.clone();
        let title = match item.kind {
            NodeKind::Group => "删除分组",
            _ => "删除资源",
        };
        let descendant_count = count_nodes(std::slice::from_ref(item)).saturating_sub(1);
        let description = if descendant_count > 0 {
            format!(
                "确定删除「{}」及其 {} 个子项吗？此操作不可撤销。",
                label, descendant_count
            )
        } else {
            format!("确定删除「{}」吗？此操作不可撤销。", label)
        };

        self.context_menu = None;

        let this = cx.entity();
        let this_cancel = this.clone();
        let this_confirm = this.clone();
        let this_close = this.clone();
        let target = id.clone();

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title(title)
                .description(description)
                .size(DialogSize::Sm)
                .show_close_button(false)
                .footer(move |_window, _cx| {
                    let this_cancel = this_cancel.clone();
                    let this_confirm = this_confirm.clone();
                    let target = target.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("delete-dialog-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this_cancel.update(cx, |this, cx| this.close_dialog(cx));
                                }),
                        )
                        .child(
                            Button::new("delete-dialog-confirm", "删除")
                                .variant(ButtonVariant::Destructive)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    let target = target.clone();
                                    this_confirm
                                        .update(cx, |this, cx| this.delete_node(&target, cx));
                                }),
                        )
                })
                .on_close(move |_window, cx| {
                    this_close.update(cx, |this, cx| this.close_dialog(cx));
                })
        });

        self.group_dialog = Some(GroupDialogState { dialog });
        // 无输入框，Enter 直接执行删除确认。
        let target_enter = id.clone();
        self.dialog_enter = Some(std::rc::Rc::new(move |this, _window, cx| {
            this.delete_node(&target_enter, cx);
        }));
        cx.notify();
    }

    // @Description: 打开重命名对话框
    // @param id 待重命名的节点 id
    // @param cx 视图上下文
    pub(crate) fn begin_rename_node(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let Some(item) = find_item(&self.tree_items, &id) else {
            return;
        };
        let label = item.label.clone();

        self.context_menu = None;
        self.dialog_enter = None;

        let this = cx.entity();
        let this_cancel = this.clone();
        let this_confirm = this.clone();
        let this_close = this.clone();
        let this_enter = this.clone();
        let target = id.clone();
        let input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("输入新的名称")
                .select_on_focus(true)
                .value(label)
        });

        let input_body = input.clone();
        let input_footer = input.clone();
        let target_enter = target.clone();
        let target_confirm = target.clone();

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("重命名")
                .description("输入新的分组名称")
                .size(DialogSize::Sm)
                .show_close_button(false)
                .child(move |_window, _cx| {
                    let input = input_body.clone();
                    let this = this_enter.clone();
                    let target = target_enter.clone();
                    Input::new(&input)
                        .placeholder("输入新的名称")
                        .on_enter(move |value, cx| {
                            let name = value.to_string();
                            this.update(cx, |this, cx| {
                                this.rename_node(&target, &name, cx)
                            });
                        })
                })
                .footer(move |_window, _cx| {
                    let input = input_footer.clone();
                    let this_confirm = this_confirm.clone();
                    let this_cancel = this_cancel.clone();
                    let target = target_confirm.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("rename-dialog-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this_cancel.update(cx, |this, cx| this.close_dialog(cx));
                                }),
                        )
                        .child(
                            Button::new("rename-dialog-confirm", "确定")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    let name = input.read(cx).content().to_string();
                                    this_confirm.update(cx, |this, cx| {
                                        this.rename_node(&target, &name, cx)
                                    });
                                }),
                        )
                })
                .on_close(move |_window, cx| {
                    this_close.update(cx, |this, cx| this.close_dialog(cx));
                })
        });

        self.pending_focus = Some(input.read(cx).focus_handle(cx));
        self.group_dialog = Some(GroupDialogState { dialog });
        cx.notify();
    }


    // @Description: 关闭当前对话框（分组对话框或编辑资源对话框）
    // @param cx 视图上下文
    pub(crate) fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog_enter = None;
        let had_group = self.group_dialog.take().is_some();
        let had_edit = self.edit_dialog.take().is_some();
        if had_group || had_edit {
            self.pending_focus = None;
            cx.notify();
        }
    }


    // @Description: 新建分组（写入数据库后重新加载目录树）
    // @param parent 父节点 id（None 表示根目录）
    // @param name 用户输入的名称
    // @param cx 视图上下文
    pub(crate) fn create_group(&mut self, parent: Option<String>, name: &str, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        if let Some(parent_id) = parent.as_deref() {
            if !can_create_child(&self.tree_items, parent_id) {
                return;
            }
        }

        let fallback = unique_child_name(&self.tree_items, parent.as_deref(), "新建分组");
        let trimmed = name.trim();
        let label = if trimmed.is_empty() {
            fallback
        } else {
            trimmed.to_string()
        };

        // 父节点对应的数据库 id；根目录为 None，拖入的文件夹等非数据库节点无法持久化
        let parent_db_id = match parent.as_deref() {
            Some(pid) => pid.parse::<i64>().ok(),
            None => None,
        };
        let can_persist = parent.is_none() || parent_db_id.is_some();

        if can_persist {
            let inserted = catalog_repo::next_sort_order(&self.db, parent_db_id)
                .and_then(|sort_order| {
                    catalog_repo::insert_node(&self.db, parent_db_id, &label, None, sort_order)
                });
            match inserted {
                Ok(id) => {
                    self.selected = Some(id.to_string());
                    self.status_left = format!("已新建分组「{}」", label).into();
                    self.group_dialog = None;
                    self.pending_focus = None;
                    self.context_menu = None;
                    self.reload_tree(cx);
                }
                Err(e) => {
                    eprintln!("[toolbox] 新建分组失败: {e}");
                    self.status_left = format!("新建分组失败：{e}").into();
                    self.refresh_status_bar(cx);
                    cx.notify();
                }
            }
            return;
        }

        // 非数据库父节点（拖入的文件夹）：仅内存创建
        let id = self.next_group_id();
        let item = TreeItem {
            id: id.clone(),
            label: label.clone(),
            children: Vec::new(),
            kind: NodeKind::Group,
        };

        let inserted = match parent.as_deref() {
            Some(parent_id) => insert_child(&mut self.tree_items, parent_id, &item),
            None => {
                self.tree_items.push(item);
                true
            }
        };
        if !inserted {
            return;
        }

        if let Some(parent_id) = parent.as_deref() {
            self.expanded.insert(parent_id.to_string());
        }
        self.selected = Some(id);
        self.group_dialog = None;
        self.pending_focus = None;
        self.context_menu = None;
        self.status_left = format!("已新建分组「{}」", label).into();
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 删除节点（目录分组级联删除，资源入口仅解除绑定）
    // @param id 目标节点 id（目录为纯数字，资源入口为 res: 前缀）
    // @param cx 视图上下文
    pub(crate) fn delete_node(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        // 资源入口：仅删除绑定关系，不删除资源实体
        if let Some(entry_id_str) = id.strip_prefix("res:") {
            let entry_id = match entry_id_str.parse::<i64>() {
                Ok(id) => id,
                Err(_) => {
                    self.close_dialog(cx);
                    return;
                }
            };
            match resource_repo::delete_entry(&self.db, entry_id) {
                Ok(_) => {
                    self.group_dialog = None;
                    self.pending_focus = None;
                    self.context_menu = None;
                    self.status_left = "已删除资源绑定".into();
                    self.reload_tree(cx);
                }
                Err(e) => {
                    eprintln!("[toolbox] 删除资源绑定失败: {e}");
                    self.status_left = format!("删除失败：{e}").into();
                    self.refresh_status_bar(cx);
                    cx.notify();
                }
            }
            return;
        }

        let node_id = match id.parse::<i64>() {
            Ok(id) => id,
            Err(_) => {
                // 非数据库节点（拖入的路径）：仅内存删除
                let Some(removed) = remove_node(&mut self.tree_items, id) else {
                    self.close_dialog(cx);
                    return;
                };
                let mut removed_ids = Vec::new();
                collect_ids(&removed, &mut removed_ids);
                for removed_id in &removed_ids {
                    self.expanded.remove(removed_id);
                }
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|selected| removed_ids.contains(selected))
                {
                    self.selected = None;
                }
                self.group_dialog = None;
                self.pending_focus = None;
                self.context_menu = None;
                self.status_left = format!("已删除「{}」", removed.label).into();
                self.refresh_status_bar(cx);
                cx.notify();
                return;
            }
        };

        match catalog_repo::delete_node(&self.db, node_id) {
            Ok(_) => {
                self.group_dialog = None;
                self.pending_focus = None;
                self.context_menu = None;
                self.status_left = format!("已删除节点（id={node_id}）").into();
                self.reload_tree(cx);
            }
            Err(e) => {
                eprintln!("[toolbox] 删除节点失败: {e}");
                self.status_left = format!("删除失败：{e}").into();
                self.refresh_status_bar(cx);
                cx.notify();
            }
        }
    }

    // @Description: 重命名节点（目录分组更新名称，资源入口更新显示名称）
    // @param id 目标节点 id（目录为纯数字，资源入口为 res: 前缀）
    // @param name 新名称
    // @param cx 视图上下文
    pub(crate) fn rename_node(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let trimmed = name.trim();
        if trimmed.is_empty() {
            self.close_dialog(cx);
            return;
        }

        // 资源入口：更新显示名称（不修改真实文件名）
        if let Some(entry_id_str) = id.strip_prefix("res:") {
            let entry_id = match entry_id_str.parse::<i64>() {
                Ok(id) => id,
                Err(_) => {
                    self.close_dialog(cx);
                    return;
                }
            };
            match resource_repo::update_entry_display_name(&self.db, entry_id, trimmed) {
                Ok(_) => {
                    self.group_dialog = None;
                    self.pending_focus = None;
                    self.context_menu = None;
                    self.status_left = format!("已重命名为「{}」", trimmed).into();
                    self.reload_tree(cx);
                }
                Err(e) => {
                    eprintln!("[toolbox] 重命名失败: {e}");
                    self.status_left = format!("重命名失败：{e}").into();
                    self.refresh_status_bar(cx);
                    cx.notify();
                }
            }
            return;
        }

        let node_id = match id.parse::<i64>() {
            Ok(id) => id,
            Err(_) => {
                // 非数据库节点（拖入的路径）：仅内存修改
                if let Some(item) = find_item_mut(&mut self.tree_items, id) {
                    item.label = trimmed.to_string();
                }
                self.group_dialog = None;
                self.pending_focus = None;
                self.status_left = format!("已重命名为「{}」", trimmed).into();
                self.refresh_status_bar(cx);
                cx.notify();
                return;
            }
        };

        match catalog_repo::update_node_name(&self.db, node_id, trimmed) {
            Ok(_) => {
                self.group_dialog = None;
                self.pending_focus = None;
                self.context_menu = None;
                self.status_left = format!("已重命名为「{}」", trimmed).into();
                self.reload_tree(cx);
                // reload_tree 只刷新子 Entity，父视图需显式重绘才能关闭对话框
                cx.notify();
            }
            Err(e) => {
                eprintln!("[toolbox] 重命名失败: {e}");
                self.status_left = format!("重命名失败：{e}").into();
                self.refresh_status_bar(cx);
                cx.notify();
            }
        }
    }

}
