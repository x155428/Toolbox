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
use fc_ui::virtual_list::vlist_uniform;
use crate::app::*;
use crate::database::{
    catalog_repo, catalog_repo::CatalogNode, note_repo,
    resource_repo::{self, Resource, ResourceEntry, ResourceType},
    settings_repo, sqlite_sys::Connection,
};

const NOTE_ROW_HEIGHT: Pixels = px(56.);

impl ToolboxApp {
    // @Description: 右栏：便签 / 工具共享列表区，当前仅实现便签列表交互
    pub(crate) fn right_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = use_theme(cx);
        let this_notes = cx.entity();
        let this_tools = cx.entity();

        let content = match self.right_tab {
            RightTab::Notes => self.notes_list_panel(cx, &theme),
            RightTab::Tools => self.tools_list_panel(cx, &theme),
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.tokens.card)
            .child(
                div()
                    .flex_none()
                    .h(px(40.))
                    .flex()
                    .border_b_1()
                    .border_color(theme.tokens.border)
                    .child(
                        Button::new("right-tab-notes", "便签")
                            .variant(if self.right_tab == RightTab::Notes {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .size(ButtonSize::Sm)
                            .icon("file")
                            .flex_1()
                            .rounded_none()
                            .border_r_0()
                            .on_click(move |_event, _window, cx| {
                                let this = this_notes.clone();
                                this.update(cx, |this, cx| {
                                    this.switch_right_tab(RightTab::Notes, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("right-tab-tools", "工具箱")
                            .variant(if self.right_tab == RightTab::Tools {
                                ButtonVariant::Secondary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .size(ButtonSize::Sm)
                            .icon("edit")
                            .flex_1()
                            .rounded_none()
                            .border_l_0()
                            .on_click(move |_event, _window, cx| {
                                let this = this_tools.clone();
                                this.update(cx, |this, cx| {
                                    this.switch_right_tab(RightTab::Tools, cx);
                                });
                            }),
                    ),
            )
            .child(content)
            .into_any_element()
    }

    fn notes_list_panel(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_filter = cx.entity();
        let this_new = cx.entity();
        let this_note = cx.entity();
        let this_pin = cx.entity();

        let filter = Input::new(&self.note_filter_input)
            .variant(InputVariant::Default)
            .size(InputSize::Sm)
            .placeholder("筛选便签")
            .prefix(Icon::new("search").size(px(13.)).color(theme.tokens.muted_foreground))
            .w_full()
            .on_change(move |value, cx| {
                this_filter.update(cx, |this, cx| this.apply_note_filter(&value, cx));
            });

        // 列表只展示便签名与记录数，不再展示记录内容
        let mut note_rows: Vec<(note_repo::Note, usize)> = note_repo::list_notes(&self.db)
            .unwrap_or_default()
            .into_iter()
            .map(|note| {
                let count = note_repo::list_records(&self.db, note.id)
                    .map(|records| records.len())
                    .unwrap_or(0);
                (note, count)
            })
            .collect();
        let needle = self.note_filter.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            note_rows.retain(|(note, _)| note.title.to_ascii_lowercase().contains(&needle));
        }

        let active_id = self.active_note_id;
        let list_theme = theme.clone();

        let list = if note_rows.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_center()
                .child(Icon::new("file").size(px(30.)).color(theme.tokens.muted_foreground))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.tokens.muted_foreground)
                        .child(if self.note_filter.trim().is_empty() {
                            "暂无便签"
                        } else {
                            "没有匹配的便签"
                        }),
                )
                .into_any_element()
        } else {
            let mut list = div()
                .id("note-list")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_1()
                .px_2()
                .py_2()
                .overflow_scroll();

            for (note, record_count) in note_rows {
                let id = note.id;
                let note_title = note.title.clone();
                let selected = Some(id) == active_id;
                let this_row = this_note.clone();
                let this_row_left = this_row.clone();
                let this_pin_row = this_pin.clone();
                let row = div()
                    .id(format!("note-row-{}", id))
                    .w_full()
                    .flex_none()
                    .h(NOTE_ROW_HEIGHT)
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_1()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        this_row_left.update(cx, |this, cx| {
                            this.select_note(id, window, cx);
                        });
                    })
                    .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                        let this = this_row.clone();
                        let title = note_title.clone();
                        this.update(cx, |this, cx| {
                            this.open_note_context_menu(event.position, id, title, cx);
                        });
                    });
                let row = if selected {
                    row.bg(list_theme.tokens.accent.opacity(0.35))
                } else {
                    row.hover(|mut style| {
                        style.background = Some(list_theme.tokens.accent.opacity(0.18).into());
                        style
                    })
                };
                let pin_id = id;
                list = list.child(
                    row.child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(list_theme.tokens.foreground)
                                    .text_ellipsis()
                                    .child(note.title),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(list_theme.tokens.muted_foreground)
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        this_pin_row.update(cx, |this, cx| {
                                            this.toggle_note_pin(pin_id, cx);
                                        });
                                        cx.stop_propagation();
                                    })
                                    .child(if note.pinned { "已置顶" } else { "置顶" }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_xs()
                            .text_color(list_theme.tokens.muted_foreground)
                            .child(format!("{record_count} 条记录")),
                    ),
                );
            }
            list.into_any_element()
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .h(px(44.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.tokens.border)
                    .child(filter)
                    .child(
                        IconButton::new("plus")
                            .variant(ButtonVariant::Ghost)
                            .size(px(28.))
                            .on_click(move |_, _, cx| {
                                let this = this_new.clone();
                                this.update(cx, |this, cx| this.begin_create_note(cx));
                            }),
                    ),
            )
            .child(
                div()
                    .id("note-list-host")
                    .flex_1()
                    .min_h_0()
                    .child(list),
            )
            .into_any_element()
    }

    // @Description: 右栏「工具箱」标签下的工具列表；点击在中间可用区域打开对应工具
    fn tools_list_panel(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_network = cx.entity();
        let this_env = cx.entity();
        let this_http = cx.entity();
        let this_file = cx.entity();
        let this_hosts = cx.entity();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .px_1()
                    .py_1()
                    .child("工具列表"),
            )
            .child(
                Button::new("tool-network-adapter", "网卡配置")
                    .variant(if self.center_view == CenterView::NetworkProfiles {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .icon("settings")
                    .w_full()
                    .justify_start()
                    .on_click(move |_event, window, cx| {
                        this_network.update(cx, |this, cx| {
                            this.open_network_profiles(window, cx)
                        });
                    }),
            )
            .child(
                Button::new("tool-environment-vars", "环境变量")
                    .variant(if self.center_view == CenterView::EnvironmentVars {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .icon("file")
                    .w_full()
                    .justify_start()
                    .on_click(move |_event, _window, cx| {
                        this_env.update(cx, |this, cx| this.open_env_vars(cx));
                    }),
            )
            .child(
                Button::new("tool-http-server", "HTTP 服务器")
                    .variant(if self.center_view == CenterView::HttpServer {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .icon("link")
                    .w_full()
                    .justify_start()
                    .on_click(move |_event, _window, cx| {
                        this_http.update(cx, |this, cx| this.open_http_server(cx));
                    }),
            )
            .child(
                Button::new("tool-file-server", "文件服务器")
                    .variant(if self.center_view == CenterView::FileServer {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .icon("folder")
                    .w_full()
                    .justify_start()
                    .on_click(move |_event, _window, cx| {
                        this_file.update(cx, |this, cx| this.open_file_server(cx));
                    }),
            )
            .child(
                Button::new("tool-host-edit", "Host 编辑")
                    .variant(if self.center_view == CenterView::HostEdit {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .icon("settings")
                    .w_full()
                    .justify_start()
                    .on_click(move |_event, _window, cx| {
                        this_hosts.update(cx, |this, cx| this.open_host_edit(cx));
                    }),
            )
            .into_any_element()
    }
}
