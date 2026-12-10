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

fn menu_size_hint(state: &ContextMenuState) -> Size<Pixels> {
    match &state.target {
        MenuTarget::Note { .. } => return size(px(128.0), px(108.0)),
        MenuTarget::NoteRecord { .. } => return size(px(128.0), px(182.0)),
        _ => {}
    }
    let (normal_rows, separator_rows) = match &state.target {
        MenuTarget::Root { .. } => (1, 0),
        MenuTarget::FtpClientEntry { .. } => (3, 1),
        MenuTarget::FtpClientBlank => (4, 1),
        MenuTarget::NetworkProfile { .. } => (3, 1),
        MenuTarget::Node { is_resource, .. } => {
            if *is_resource { (2, 1) } else { (3, 1) }
        }
        MenuTarget::Note { .. } | MenuTarget::NoteRecord { .. } => (2, 1),
        MenuTarget::RecordList => (2, 0),
        MenuTarget::Resource { rtype, path, .. } => {
            let normal = 1
                + if rtype == "app" { 1 } else { 0 }
                + if path.is_some() { 1 } else { 0 }
                // 快捷方式额外两项「定位目标文件」「转换为真实资源」
                + if rtype == "shortcut" { 2 } else { 0 }
                + 3;
            (normal, 1)
        }
    };
    let height = px(12.0) + px(normal_rows as f32 * 32.0) + px(separator_rows as f32 * 10.0);
    size(px(220.0), height)
}

fn clamped_menu_position(state: &ContextMenuState, window: &Window) -> Point<Pixels> {
    let viewport = window.viewport_size();
    let menu_size = menu_size_hint(state);
    let mut position = state.position;
    if position.x + menu_size.width > viewport.width {
        position.x = (viewport.width - menu_size.width).max(px(0.0));
    }
    if position.y + menu_size.height > viewport.height {
        position.y = (position.y - menu_size.height).max(px(0.0));
    }
    position
}

impl ToolboxApp {
    // @Description: 打开某个节点的右键菜单
    // @param id 节点 id
    // @param position 鼠标位置（窗口坐标）
    // @param cx 视图上下文
    pub(crate) fn open_node_menu(&mut self, id: String, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(item) = find_item(&self.tree_items, &id) else {
            return;
        };
        let depth = depth_of(&self.tree_items, &id).unwrap_or(0);
        let can_create = can_create_child(&self.tree_items, &id);
        let is_resource = !matches!(item.kind, NodeKind::Group);
        let label = item.label.clone();

        self.selected = Some(id.clone());
        self.status_left = format!("已选择：{}", label).into();
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::Node {
                id,
                depth,
                can_create,
                is_resource,
            },
        });
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 打开根容器（空白处）的右键菜单
    // @param position 鼠标位置（窗口坐标）
    // @param cx 视图上下文
    pub(crate) fn open_root_menu(
        &mut self,
        position: Point<Pixels>,
        origin: MenuOrigin,
        cx: &mut Context<Self>,
    ) {
        // 节点右键会先一步设置菜单，冒泡到这里时位置相同，直接忽略即可
        if let Some(menu) = &self.context_menu
            && menu.position == position
        {
            return;
        }
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::Root { origin },
        });
        cx.notify();
    }

    // @Description: 构建当前右键菜单
    // @param cx 视图上下文
    // @return 右键菜单元素
    pub(crate) fn build_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.context_menu.as_ref()?;
        let this = cx.entity();

        let mut menu = ContextMenu::new(clamped_menu_position(state, window));
        if matches!(
            state.target,
            MenuTarget::Note { .. } | MenuTarget::NoteRecord { .. }
        ) {
            menu = menu.w(px(128.0)).min_w(px(128.0));
        }

        match &state.target {
            MenuTarget::FtpClientEntry { index, name, is_dir } => {
                let index = *index;
                let is_dir = *is_dir;
                let entry_name = name.clone();
                let count = self.ftp_client_selected.len().max(1);

                // 下载：文件另存为，目录递归
                let this_download = this.clone();
                menu = menu.item(
                    ContextMenuItem::new(
                        "ctx-ftp-download",
                        if count > 1 {
                            format!("下载选中项（{count}）")
                        } else if is_dir {
                            "下载文件夹（递归）".to_string()
                        } else {
                            "下载".to_string()
                        },
                    )
                    .icon("arrow-down")
                    .on_click(move |_window, cx| {
                        let this = this_download.clone();
                        this.update(cx, |this, cx| this.ftp_client_download(cx));
                    }),
                );

                // 重命名：仅单选可用
                let this_rename = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-ftp-rename", "重命名")
                        .icon("check")
                        .disabled(count > 1)
                        .on_click(move |_window, cx| {
                            let this = this_rename.clone();
                            this.update(cx, |this, cx| this.prompt_ftp_rename(cx));
                        }),
                );

                menu = menu.item(ContextMenuItem::separator());

                // 删除：目录递归删除
                let this_delete = this.clone();
                menu = menu.item(
                    ContextMenuItem::new(
                        "ctx-ftp-delete",
                        if count > 1 {
                            format!("删除选中项（{count}）")
                        } else if is_dir {
                            "删除文件夹（递归）".to_string()
                        } else {
                            "删除".to_string()
                        },
                    )
                    .icon("trash")
                    .on_click(move |_window, cx| {
                        let this = this_delete.clone();
                        this.update(cx, |this, cx| this.ftp_client_delete(cx));
                    }),
                );

                let _ = (&entry_name, index);
            }
            MenuTarget::FtpClientBlank => {
                let this_upload_file = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-ftp-upload-file", "上传文件")
                        .icon("plus")
                        .on_click(move |_window, cx| {
                            let this = this_upload_file.clone();
                            this.update(cx, |this, cx| this.ftp_client_upload(false, cx));
                        }),
                );

                let this_upload_dir = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-ftp-upload-dir", "上传文件夹（递归）")
                        .icon("folder")
                        .on_click(move |_window, cx| {
                            let this = this_upload_dir.clone();
                            this.update(cx, |this, cx| this.ftp_client_upload(true, cx));
                        }),
                );

                menu = menu.item(ContextMenuItem::separator());

                let this_mkdir = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-ftp-mkdir", "新建文件夹")
                        .icon("plus")
                        .on_click(move |_window, cx| {
                            let this = this_mkdir.clone();
                            this.update(cx, |this, cx| this.begin_ftp_mkdir(cx));
                        }),
                );

                let this_refresh = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-ftp-refresh", "刷新")
                        .icon("arrow-right")
                        .on_click(move |_window, cx| {
                            let this = this_refresh.clone();
                            this.update(cx, |this, cx| this.ftp_client_refresh(cx));
                        }),
                );
            }
            MenuTarget::Root { origin } => {
                match origin {
                    MenuOrigin::LeftPanel => {
                        // 左栏空白处右键：新建根分组
                        let this_new = this.clone();
                        menu = menu.item(
                            ContextMenuItem::new("ctx-new-root", "新建分组")
                                .icon("plus")
                                .disabled(self.layout_locked)
                                .on_click(move |_window, cx| {
                                    let this = this_new.clone();
                                    this.update(cx, |this, cx| this.begin_create_group(None, cx));
                                }),
                        );
                    }
                    MenuOrigin::CenterPanel => {
                        // 中栏空白处右键：添加资源
                        let has_catalog = self.selected_catalog_id().is_some();
                        let this_add = this.clone();
                        menu = menu.item(
                            ContextMenuItem::new("ctx-add-resource", "添加资源")
                                .icon("plus")
                                .disabled(!has_catalog || self.layout_locked)
                                .on_click(move |_window, cx| {
                                    let this = this_add.clone();
                                    this.update(cx, |this, cx| this.begin_add_resource(cx));
                                }),
                        );
                    }
                }
            }
            MenuTarget::Node {
                id,
                depth,
                can_create,
                is_resource,
            } => {
                // 资源节点不显示「新建分组」
                if !*is_resource {
                    let (label, enabled) = if *can_create {
                        ("新建分组", true)
                    } else if depth + 1 >= MAX_DEPTH {
                        ("新建分组（已达三层上限）", false)
                    } else {
                        ("新建分组（仅分组可创建）", false)
                    };

                    let this_new = this.clone();
                    let parent = id.clone();
                    menu = menu.item(
                        ContextMenuItem::new("ctx-new-child", label)
                            .icon("plus")
                            .disabled(!enabled || self.layout_locked)
                            .on_click(move |_window, cx| {
                                let parent = parent.clone();
                                let this = this_new.clone();
                                this.update(cx, |this, cx| this.begin_create_group(Some(parent), cx));
                            }),
                    );
                }

                let this_rename = this.clone();
                let rename_target = id.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-rename-node", "重命名")
                        .icon("check")
                        .disabled(self.layout_locked)
                        .on_click(move |_window, cx| {
                            let target = rename_target.clone();
                            let this = this_rename.clone();
                            this.update(cx, |this, cx| this.begin_rename_node(target, cx));
                        }),
                );

                let this_delete = this.clone();
                let target = id.clone();
                menu = menu.item(ContextMenuItem::separator()).item(
                    ContextMenuItem::new("ctx-delete-node", "删除分组")
                        .icon("trash")
                        .disabled(self.layout_locked)
                        .on_click(move |_window, cx| {
                            let target = target.clone();
                            let this = this_delete.clone();
                            this.update(cx, |this, cx| this.begin_delete_node(target, cx));
                        }),
                );
            }
            MenuTarget::Note { note_id, title } => {
                let id = *note_id;
                let rename_title = title.clone();
                let this_rename = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-rename-note", "重命名")
                        .icon("check")
                        .on_click(move |_window, cx| {
                            let this = this_rename.clone();
                            let title = rename_title.clone();
                            this.update(cx, |this, cx| this.begin_rename_note(id, title, cx));
                        }),
                );
                let this_delete = this.clone();
                menu = menu.item(ContextMenuItem::separator()).item(
                    ContextMenuItem::new("ctx-delete-note", "删除")
                        .icon("trash")
                        .on_click(move |window, cx| {
                            let this = this_delete.clone();
                            this.update(cx, |this, cx| this.delete_note_by_id(id, window, cx));
                        }),
                );
            }
            MenuTarget::RecordList => {
                let this_export = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-export-note-md", "导出")
                        .icon("file")
                        .on_click(move |_window, cx| {
                            let this = this_export.clone();
                            this.update(cx, |this, cx| this.export_note_markdown(cx));
                        }),
                );
                let this_import = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-import-record-md", "导入")
                        .icon("file")
                        .on_click(move |window, cx| {
                            let this = this_import.clone();
                            this.update(cx, |this, cx| {
                                this.import_markdown_record(window, cx)
                            });
                        }),
                );
            }
            MenuTarget::NoteRecord { record_id, title } => {
                let id = *record_id;
                let rename_title = title.clone();
                let this_rename = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-rename-record", "重命名")
                        .icon("check")
                        .on_click(move |_window, cx| {
                            let this = this_rename.clone();
                            let title = rename_title.clone();
                            this.update(cx, |this, cx| this.begin_rename_record(id, title, cx));
                        }),
                );
                let this_export = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-export-note-md", "导出")
                        .icon("file")
                        .on_click(move |_window, cx| {
                            let this = this_export.clone();
                            this.update(cx, |this, cx| this.export_note_markdown(cx));
                        }),
                );
                let this_import = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-import-record-md", "导入")
                        .icon("file")
                        .on_click(move |window, cx| {
                            let this = this_import.clone();
                            this.update(cx, |this, cx| {
                                this.import_markdown_record(window, cx)
                            });
                        }),
                );
                let sticky_label = if self.sticky_windows.contains_key(&id) {
                    "取消贴屏"
                } else {
                    "贴屏"
                };
                let this_sticky = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-sticky-record", sticky_label)
                        .icon("check")
                        .on_click(move |_window, cx| {
                            let this = this_sticky.clone();
                            this.update(cx, |this, cx| this.toggle_sticky_record(id, cx));
                        }),
                );
                let this_delete = this.clone();
                menu = menu.item(ContextMenuItem::separator()).item(
                    ContextMenuItem::new("ctx-delete-record", "删除")
                        .icon("trash")
                        .on_click(move |window, cx| {
                            let this = this_delete.clone();
                            this.update(cx, |this, cx| {
                                this.delete_record_by_id(id, window, cx)
                            });
                        }),
                );
            }
            MenuTarget::Resource {
                entry_id,
                resource_id,
                rtype,
                path,
                url,
                target_path,
                launch_args,
                name,
            } => {
                let entry_id = *entry_id;
                let resource_id = *resource_id;
                // 1. 打开
                let this_open = this.clone();
                let rtype_open = rtype.clone();
                let path_open = path.clone();
                let url_open = url.clone();
                let tp_open = target_path.clone();
                let la_open = launch_args.clone();
                menu = menu.item(
                    ContextMenuItem::new("res-open", "打开")
                        .icon("external-link")
                        .on_click(move |_window, cx| {
                            let this = this_open.clone();
                            let rtype = rtype_open.clone();
                            let path = path_open.clone();
                            let url = url_open.clone();
                            let tp = tp_open.clone();
                            let la = la_open.clone();
                            this.update(cx, move |this, cx| {
                                this.open_resource_by_data(
                                    rtype.as_str(),
                                    path.as_deref(),
                                    url.as_deref(),
                                    tp.as_deref(),
                                    la.as_deref(),
                                    cx,
                                );
                            });
                        }),
                );

                // 2. 以管理员权限运行（app / shortcut 类型）
                let is_runnable = rtype == "app" || rtype == "shortcut";
                let path_admin = path.clone();
                let tp_admin = target_path.clone();
                let la_admin = launch_args.clone();
                let rtype_admin = rtype.clone();
                if is_runnable {
                    let this_admin = this.clone();
                    menu = menu.item(
                        ContextMenuItem::new("res-admin", "以管理员权限运行")
                            .icon("shield")
                            .on_click(move |_window, cx| {
                                let this = this_admin.clone();
                                let path = path_admin.clone();
                                let tp = tp_admin.clone();
                                let la = la_admin.clone();
                                let rt = rtype_admin.clone();
                                this.update(cx, move |this, cx| {
                                    this.run_as_admin(
                                        rt.as_str(),
                                        path.as_deref(),
                                        tp.as_deref(),
                                        la.as_deref(),
                                        cx,
                                    );
                                });
                            }),
                    );
                }

                // 3. 打开文件所在位置
                let has_path = path.is_some();
                let path_loc = path.clone();
                if has_path {
                    let this_loc = this.clone();
                    menu = menu.item(
                        ContextMenuItem::new("res-locate", "打开文件所在位置")
                            .icon("folder")
                            .on_click(move |_window, cx| {
                                let this = this_loc.clone();
                                let path = path_loc.clone();
                                this.update(cx, move |this, cx| {
                                    this.open_file_location(path.as_deref(), cx);
                                });
                            }),
                    );
                }

                // 3.1 定位目标文件（仅快捷方式：在资源管理器中选中 .lnk 指向的目标）
                if rtype == "shortcut" {
                    let this_target = this.clone();
                    let lnk_path = path.clone();
                    let tp_target = target_path.clone();
                    menu = menu.item(
                        ContextMenuItem::new("res-locate-target", "定位目标文件")
                            .icon("link")
                            .on_click(move |_window, cx| {
                                let this = this_target.clone();
                                let lnk = lnk_path.clone();
                                let tp = tp_target.clone();
                                this.update(cx, move |this, cx| {
                                    this.open_target_file_location(
                                        lnk.as_deref(),
                                        tp.as_deref(),
                                        cx,
                                    );
                                });
                            }),
                    );
                }

                // 3.2 转换为真实资源（仅快捷方式：按目标形态转成 app / folder / file）
                if rtype == "shortcut" {
                    let this_convert = this.clone();
                    let rid_convert = resource_id;
                    let path_convert = path.clone();
                    let tp_convert = target_path.clone();
                    let la_convert = launch_args.clone();
                    menu = menu.item(
                        ContextMenuItem::new("res-convert-real", "转换为真实资源")
                            .icon("file")
                            .disabled(self.layout_locked)
                            .on_click(move |_window, cx| {
                                let this = this_convert.clone();
                                let path = path_convert.clone();
                                let tp = tp_convert.clone();
                                let la = la_convert.clone();
                                this.update(cx, move |this, cx| {
                                    this.convert_shortcut_to_real(
                                        rid_convert,
                                        path.as_deref(),
                                        tp.as_deref(),
                                        la.as_deref(),
                                        cx,
                                    );
                                });
                            }),
                    );
                }

                menu = menu.item(ContextMenuItem::separator());

                // 编辑（修改资源名称、路径 / 网址；类型不可修改）
                let this_edit = this.clone();
                let resource_id_edit = resource_id;
                let entry_id_edit = entry_id;
                menu = menu.item(
                    ContextMenuItem::new("res-edit", "编辑")
                        .icon("settings")
                        .disabled(self.layout_locked)
                        .on_click(move |_window, cx| {
                            let this = this_edit.clone();
                            this.update(cx, |this, cx| {
                                this.begin_edit_resource(resource_id_edit, Some(entry_id_edit), cx);
                            });
                        }),
                );

                // 4. 重命名
                let this_rename = this.clone();
                let name_rename = name.clone();
                menu = menu.item(
                    ContextMenuItem::new("res-rename", "重命名")
                        .icon("check")
                        .disabled(self.layout_locked)
                        .on_click(move |_window, cx| {
                            let this = this_rename.clone();
                            let name = name_rename.clone();
                            this.update(cx, move |this, cx| {
                                this.begin_rename_resource(entry_id, name, cx);
                            });
                        }),
                );

                // 5. 删除（解绑 resource_entry，不是删 resource 本体）
                let this_delete = this.clone();
                menu = menu.item(
                    ContextMenuItem::new("res-delete", "删除")
                        .icon("trash")
                        .disabled(self.layout_locked)
                        .on_click(move |_window, cx| {
                            let this = this_delete.clone();
                            this.update(cx, move |this, cx| {
                                this.delete_resource_entry(entry_id, cx);
                            });
                        }),
                );
            }
            MenuTarget::NetworkProfile { id, name } => {
                let this_apply = this.clone();
                let apply_id = id.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-np-apply", "应用")
                        .icon("check")
                        .on_click(move |_window, cx| {
                            let this = this_apply.clone();
                            let id = apply_id.clone();
                            this.update(cx, |this, cx| {
                                this.apply_network_profile_from_tray(&id, cx)
                            });
                        }),
                );

                let this_rename = this.clone();
                let rename_id = id.clone();
                let rename_name = name.clone();
                menu = menu.item(
                    ContextMenuItem::new("ctx-np-rename", "重命名")
                        .icon("edit")
                        .on_click(move |window, cx| {
                            let this = this_rename.clone();
                            let id = rename_id.clone();
                            let name = rename_name.clone();
                            this.update(cx, |this, cx| {
                                this.begin_rename_network_profile(&id, &name, window, cx)
                            });
                        }),
                );

                let this_delete = this.clone();
                let delete_id = id.clone();
                menu = menu.item(ContextMenuItem::separator()).item(
                    ContextMenuItem::new("ctx-np-delete", "删除")
                        .icon("trash")
                        .on_click(move |window, cx| {
                            let this = this_delete.clone();
                            let id = delete_id.clone();
                            this.update(cx, |this, cx| {
                                this.delete_network_profile_by_id(&id, window, cx)
                            });
                        }),
                );
            }
        }

        let this_close = this.clone();
        menu = menu.on_close(move |_window, cx| {
            let this = this_close.clone();
            this.update(cx, |this, cx| {
                this.context_menu = None;
                cx.notify();
            });
        });

        Some(menu.into_any_element())
    }

}
