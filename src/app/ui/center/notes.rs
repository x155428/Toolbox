#![allow(unused_imports)]
use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::icon::Icon;
use fc_ui::components::icon_button::IconButton;
use fc_ui::components::input::Input;
use fc_ui::components::textarea::Textarea;
use fc_ui::theme::{Theme, use_theme};
use gpui::*;

use crate::database::note_repo;
use crate::app::*;

impl ToolboxApp {
    // @Description: 便签编辑区：左=当前便签的记录列表，右=选中记录后才出现的编辑器
    pub(crate) fn notes_center_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        theme: &Theme,
    ) -> AnyElement {
        let this_new = cx.entity();
        let this_reminder = cx.entity();
        let this_toggle = cx.entity();
        let this_select = cx.entity();
        let this_delete_row = cx.entity();
        let this_record_list = cx.entity();
        let record_list_note_id = self.active_note_id;
        let this_resize_start = cx.entity();
        let this_resize_move = cx.entity();
        let this_resize_end = cx.entity();

        let selected_note = self
            .active_note_id
            .and_then(|id| note_repo::get_note(&self.db, id).ok().flatten());
        let selected_record = self
            .active_record_id
            .and_then(|id| note_repo::get_record(&self.db, id).ok().flatten());
        let records = self
            .active_note_id
            .and_then(|id| note_repo::list_records(&self.db, id).ok())
            .unwrap_or_default();
        let selected_id = self.active_record_id;
        let has_records = !records.is_empty();

        let mut record_list = div()
            .id("note-record-list")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_2()
            .track_scroll(&self.note_record_list_scroll)
            .overflow_scroll();
        for record in records {
            let id = record.id;
            let record_title = record.title.clone();
            let is_selected = Some(id) == selected_id;
            let this_select_row = this_select.clone();
            let this_delete_row = this_delete_row.clone();
            // 等级图标使用固定色，不随明暗主题改变。
            let (level_icon, level_color) = match record.reminder_level.as_str() {
                "urgent" => ("level-urgent", rgb(0xef4444)),
                "important" => ("level-important", rgb(0xf59e0b)),
                _ => ("level-normal", rgb(0x60a5fa)),
            };
            let row = div()
                .id(format!("note-record-{id}"))
                .w_full()
                .flex_none()
                .h(px(36.))
                .px_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .rounded_sm()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    this_select_row.update(cx, |this, cx| this.select_record(id, window, cx));
                })
                .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                    let title = record_title.clone();
                    this_delete_row.update(cx, |this, cx| {
                        this.open_record_context_menu(event.position, id, title, cx);
                    });
                });
            let row = if is_selected {
                row.bg(theme.tokens.accent.opacity(0.35))
            } else {
                row.hover(|mut style| {
                    style.background = Some(theme.tokens.accent.opacity(0.18).into());
                    style
                })
            };
            record_list = record_list.child(
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(theme.tokens.foreground)
                        .text_ellipsis()
                        .child(record.title),
                )
                .child(
                    Icon::new(level_icon)
                        .size(px(14.))
                        .color(level_color.into()),
                ),
            );
        }
        if !has_records {
            record_list = record_list.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("暂无记录"),
            );
        }

        let note_title = selected_note
            .as_ref()
            .map(|note| note.title.clone())
            .unwrap_or_else(|| "未选择便签".into());
        // 提醒按钮显示当前状态：已设置时用实心按钮突出，未设置时用描边按钮。
        let has_reminder = selected_record
            .as_ref()
            .is_some_and(|record| record.reminder_at > 0);
        let reminder_label = if has_reminder { "已设提醒" } else { "设置提醒" };
        let read_only = self.record_editor_read_only;
        let mode_label = if self.record_editor_read_only {
            "编辑".to_string()
        } else {
            "保存".to_string()
        };

        let editor_pane: AnyElement = if selected_record.is_some() {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_none()
                        .h(px(44.))
                        .px_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .border_b_1()
                        .border_color(theme.tokens.border)
                        .bg(theme.tokens.card)
                        .child(
                            Button::new("note-toolbar-mode", mode_label)
                                .variant(if read_only {
                                    ButtonVariant::Secondary
                                } else {
                                    ButtonVariant::Default
                                })
                                .size(ButtonSize::Sm)
                                .on_click(move |_, window, cx| {
                                    let this = this_toggle.clone();
                                    this.update(cx, |this, cx| {
                                        if this.record_editor_read_only {
                                            this.toggle_editor_edit_mode(window, cx)
                                        } else {
                                            this.save_active_record_and_lock(window, cx)
                                        }
                                    });
                                }),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new("note-toolbar-reminder", reminder_label)
                                .variant(if has_reminder {
                                    ButtonVariant::Default
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .size(ButtonSize::Sm)
                                .icon("bell")
                                .on_click(move |_, window, cx| {
                                    let this = this_reminder.clone();
                                    this.update(cx, |this, cx| {
                                        this.begin_edit_reminder(window, cx)
                                    });
                                }),
                        )
                        .child(
                            div()
                                .w(px(96.))
                                .child(self.record_level_select.clone()),
                        )
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.record_rich_editor.clone()),
                )
                .into_any_element()
        } else {
            div().flex_1().min_w_0().into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.tokens.background)
            .child(
                div()
                    .flex_none()
                    .h(px(52.))
                    .px_4()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.tokens.border)
                    .bg(theme.tokens.card)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.tokens.foreground)
                            .child(note_title),
                    ),
            )
            .child({
                let list_pane = div()
                    .w(px(self.note_record_list_width))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .bg(theme.tokens.card)
                    .child(
                        div()
                            .flex_none()
                            .h(px(44.))
                            .px_3()
                            .flex()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(theme.tokens.border)
                            .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                                let Some(note_id) = record_list_note_id else {
                                    return;
                                };
                                this_record_list.update(cx, |this, cx| {
                                    this.open_record_list_context_menu(
                                        event.position,
                                        note_id,
                                        cx,
                                    )
                                });
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.tokens.foreground)
                                    .child("记录表"),
                            )
                            .child(
                                IconButton::new("plus")
                                    .variant(ButtonVariant::Default)
                                    .size(px(26.))
                                    .on_click(move |_, window, cx| {
                                        let this = this_new.clone();
                                        this.update(cx, |this, cx| {
                                            this.begin_create_record(window, cx)
                                        });
                                    }),
                            ),
                    )
                    .child(record_list);

                // 可拖拽竖线：调整记录表宽度，编辑区自动占据剩余空间。
                let resize_bar = div()
                    .id("note-record-resize")
                    .w(px(5.))
                    .flex_none()
                    .h_full()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .bg(if self.note_record_list_drag_x.is_some() {
                        theme.tokens.accent.opacity(0.5)
                    } else {
                        theme.tokens.border
                    })
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        this_resize_start.update(cx, |this, cx| {
                            this.begin_record_list_resize(f32::from(event.position.x), cx)
                        });
                        cx.stop_propagation();
                    });

                let mut split = div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(list_pane)
                    .child(resize_bar)
                    .child(editor_pane);
                if self.note_record_list_drag_x.is_some() {
                    split = split
                        .on_mouse_move(move |event, _, cx| {
                            this_resize_move.update(cx, |this, cx| {
                                this.update_record_list_resize(f32::from(event.position.x), cx)
                            });
                        })
                        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                            this_resize_end
                                .update(cx, |this, cx| this.end_record_list_resize(cx));
                        });
                }
                split
            })
            .into_any_element()
    }
}
