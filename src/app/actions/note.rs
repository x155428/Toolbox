use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::checkbox::Checkbox;
use fc_ui::components::input::Input;
use fc_ui::components::select::{Select, SelectOption};
use fc_ui::components::toggle_group::{
    ToggleGroup, ToggleGroupItem, ToggleGroupSize, ToggleGroupVariant,
};
use fc_ui::overlays::dialog::{Dialog, DialogSize};
use fc_ui::theme::{Theme, use_theme};
use rich_note_editor::{AssetStore, ImageObject, NoteDocument};

use crate::database::note_repo::{self, NoteRecord};
use crate::reminder::popup::ReminderPopupView;
use crate::reminder::{IntervalUnit, ReminderChannel, ReminderFrequency, schedule};
use crate::app::*;

/// 记录等级下拉框选项（对应 note_record.reminder_level）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordLevel {
    Normal,
    Important,
    Urgent,
}

impl RecordLevel {
    pub(crate) const ALL: [Self; 3] = [Self::Normal, Self::Important, Self::Urgent];

    pub(crate) fn from_db(value: &str) -> Self {
        match value {
            "urgent" => Self::Urgent,
            "important" => Self::Important,
            _ => Self::Normal,
        }
    }

    pub(crate) fn as_db(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Important => "important",
            Self::Urgent => "urgent",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Normal => "一般",
            Self::Important => "重要",
            Self::Urgent => "紧急",
        }
    }

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Normal => 0,
            Self::Important => 1,
            Self::Urgent => 2,
        }
    }
}

impl ToolboxApp {
    pub(crate) fn select_note(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_record_before_switch(cx);
        self.active_note_id = Some(id);
        self.active_record_id = None;
        self.sync_record_level_select(cx);
        self.switch_center_view(CenterView::Notes, cx);
        // 有记录时默认聚焦第一条；没有记录则列表显示「暂无记录」。
        self.focus_first_record(id, window, cx);
        cx.notify();
    }

    /// 把指定记录滚动到记录表可视区。
    pub(crate) fn focus_record_in_list(&mut self, record_id: i64, cx: &mut Context<Self>) {
        let Some(note_id) = self.active_note_id else {
            return;
        };
        if let Ok(records) = note_repo::list_records(&self.db, note_id)
            && let Some(index) = records.iter().position(|record| record.id == record_id)
        {
            self.note_record_list_scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    /// 选中指定便签的第一条记录。
    fn focus_first_record(&mut self, note_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let first = note_repo::list_records(&self.db, note_id)
            .ok()
            .and_then(|records| records.into_iter().next());
        if let Some(record) = first {
            self.select_record(record.id, window, cx);
        }
    }

    // ---- 记录表列表宽度拖拽 ----

    pub(crate) fn begin_record_list_resize(&mut self, x: f32, cx: &mut Context<Self>) {
        self.note_record_list_drag_x = Some(x);
        cx.notify();
    }

    pub(crate) fn update_record_list_resize(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(last) = self.note_record_list_drag_x else {
            return;
        };
        let delta = x - last;
        self.note_record_list_width =
            (self.note_record_list_width + delta).clamp(96.0, 420.0);
        self.note_record_list_drag_x = Some(x);
        cx.notify();
    }

    pub(crate) fn end_record_list_resize(&mut self, cx: &mut Context<Self>) {
        if self.note_record_list_drag_x.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn select_record(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_record_before_switch(cx);
        self.active_record_id = Some(id);
        self.sync_record_level_select(cx);
        if let Ok(Some(record)) = note_repo::get_record(&self.db, id) {
            self.active_note_id = Some(record.note_id);
            self.set_editor_read_only(true, cx);
            self.load_record_into_editor(&record, window, cx);
        }
        cx.notify();
    }

    fn load_record_into_editor(
        &mut self,
        record: &NoteRecord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self.record_title_input.clone();
        title.update(cx, |state, cx| state.set_value(record.title.clone(), window, cx));
        let (document, assets) = decode_record_content(&record.content);
        self.record_rich_editor.update(cx, |editor, cx| {
            editor.set_document_with_assets(document, assets, window, cx);
        });
    }

    fn editor_content(&self, cx: &Context<Self>) -> String {
        let editor = self.record_rich_editor.read(cx);
        encode_record_content(editor.document(), editor.assets())
    }

    /// 登记一个待执行的确认动作。
    ///
    /// `Input::on_enter` 回调里没有窗口，而且此时窗口仍在事件派发中，
    /// 不能嵌套借用；这里只记录动作，由根渲染在事件结束后统一执行。
    pub(crate) fn request_dialog_confirm(
        &mut self,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.pending_dialog_confirm = Some(Rc::new(action));
        cx.notify();
    }

    pub(crate) fn set_editor_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.record_editor_read_only = read_only;
        self.record_title_input.update(cx, |state, _| state.disabled = read_only);
        self.record_rich_editor.update(cx, |editor, cx| {
            editor.set_read_only(read_only, cx);
        });
    }

    pub(crate) fn focus_record_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.record_rich_editor.update(cx, |editor, cx| {
            editor.focus(window, cx);
        });
    }

    pub(crate) fn toggle_editor_edit_mode(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read_only = !self.record_editor_read_only;
        self.set_editor_read_only(read_only, cx);
        if !read_only {
            self.focus_record_editor(window, cx);
        }
        cx.notify();
    }

    /// 异步插入剪贴板图片，返回是否接管了本次 Ctrl+V。
    ///
    /// 主线程只做轻量探测；读剪贴板、解码、PNG 编码都放到后台线程，
    /// 避免大图（如 4K 截图）把界面卡住数秒。
    pub(crate) fn begin_paste_image(&mut self, cx: &mut Context<Self>) -> bool {
        if self.record_editor_read_only {
            return false;
        }
        // 已有一批图片在导入：吞掉这次按键，避免文本粘贴把路径插进正文。
        if self.image_import_pending {
            return true;
        }
        if !rich_note_editor::has_clipboard_image() {
            return false;
        }
        let record_id = self.active_record_id;
        let editor = self.record_rich_editor.clone();
        self.image_import_pending = true;
        self.status_left = "正在处理图片…".into();
        self.refresh_status_bar(cx);
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let images = cx
                    .background_spawn(async { rich_note_editor::read_clipboard_images() })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.image_import_pending = false;
                    // 处理期间切换了记录：丢弃，避免图片插进别的记录。
                    if this.active_record_id != record_id {
                        this.status_left = "已忽略：记录已切换".into();
                        this.refresh_status_bar(cx);
                        cx.notify();
                        return;
                    }
                    let mut inserted = 0;
                    for bytes in &images {
                        if editor
                            .update(cx, |editor, cx| editor.insert_image_bytes(bytes, cx))
                            .is_some()
                        {
                            inserted += 1;
                        }
                    }
                    this.status_left = if inserted > 0 {
                        format!("已插入 {inserted} 张图片")
                    } else {
                        "剪贴板中没有可插入的图片".to_string()
                    }
                    .into();
                    this.refresh_status_bar(cx);
                    cx.notify();
                });
            }
        })
        .detach();
        true
    }

    /// 切换便签/记录前落盘：编辑态下把当前内容保存一次，只读态无需处理。
    ///
    /// 项目不启用后台定时自动保存，写入只发生在显式「保存」和这里的切换时机，
    /// 避免编辑过程中反复把大图重写进磁盘。
    pub(crate) fn save_record_before_switch(&mut self, cx: &mut Context<Self>) {
        if self.record_editor_read_only || self.active_record_id.is_none() {
            return;
        }
        self.save_active_record(cx);
        // 切换后编辑器一律回到只读态，避免同一次切换里重复落盘（大图写入很贵）。
        self.set_editor_read_only(true, cx);
    }

    // ---- 便签（记录表）----

    pub(crate) fn begin_create_note(&mut self, cx: &mut Context<Self>) {
        self.dialog_enter = None;
        let this_confirm = cx.entity();
        let this_cancel = cx.entity();
        let this_close = cx.entity();
        let this_enter = this_confirm.clone();
        let input_body = self.note_name_input.clone();

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("新建便签")
                .description("名称不能与已有便签重复；确认后会创建记录表并打开编辑区")
                .size(DialogSize::Sm)
                .show_close_button(false)
                .child(move |_window, _cx| {
                    let this = this_enter.clone();
                    Input::new(&input_body).w_full().on_enter(move |_, cx| {
                        let this = this.clone();
                        this.update(cx, |this, cx| {
                            this.request_dialog_confirm(
                                |this, window, cx| this.confirm_create_note(window, cx),
                                cx,
                            );
                        });
                    })
                })
                .footer(move |_window, _cx| {
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child({
                            let value = this_cancel.clone();
                            Button::new("note-name-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, _, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| this.cancel_create_note(cx));
                                })
                        })
                        .child({
                            let value = this_confirm.clone();
                            Button::new("note-name-confirm", "确定")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, window, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| {
                                        this.confirm_create_note(window, cx)
                                    });
                                })
                        })
                })
                .on_close(move |_, cx| {
                    this_close.update(cx, |this, cx| this.cancel_create_note(cx));
                })
        });
        self.pending_focus = Some(self.note_name_input.read(cx).focus_handle(cx));
        self.note_name_dialog = Some(dialog);
        cx.notify();
    }

    pub(crate) fn cancel_create_note(&mut self, cx: &mut Context<Self>) {
        self.note_name_dialog = None;
        cx.notify();
    }

    pub(crate) fn confirm_create_note(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = {
            let trimmed = self.note_name_input.read(cx).content.trim();
            if trimmed.is_empty() {
                "新建便签".to_string()
            } else {
                trimmed.to_string()
            }
        };
        match note_repo::create_note(&self.db, &title) {
            Ok(note_id) => {
                let record_id = note_repo::create_record(&self.db, note_id, &title).ok();
                self.note_name_dialog = None;
                self.select_note(note_id, window, cx);
                if let Some(record_id) = record_id {
                    self.select_record(record_id, window, cx);
                    self.set_editor_read_only(false, cx);
                    self.focus_record_editor_next = true;
                }
                self.status_left = format!("已创建便签「{title}」").into();
            }
            Err(e) => self.status_left = format!("新建便签失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn open_note_context_menu(
        &mut self,
        position: Point<Pixels>,
        id: i64,
        title: String,
        cx: &mut Context<Self>,
    ) {
        self.active_note_id = Some(id);
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::Note { note_id: id, title },
        });
        cx.notify();
    }

    pub(crate) fn begin_rename_note(
        &mut self,
        id: i64,
        title: String,
        cx: &mut Context<Self>,
    ) {
        self.dialog_enter = None;
        self.rename_note_id = Some(id);
        let input = self.note_rename_input.clone();
        let handle = self.window_handle;
        let _ = cx.update_window(handle, |_, window, app| {
            window.defer(app, move |window, cx| {
                input.update(cx, |state, cx| state.set_value(title, window, cx));
            });
        });

        let this_confirm = cx.entity();
        let this_cancel = cx.entity();
        let this_enter = this_confirm.clone();
        let input_body = self.note_rename_input.clone();
        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("重命名便签")
                .description("便签名称不能与已有便签重复")
                .size(DialogSize::Sm)
                .show_close_button(false)
                .child(move |_window, _cx| {
                    let this = this_enter.clone();
                    Input::new(&input_body).w_full().on_enter(move |_, cx| {
                        let this = this.clone();
                        this.update(cx, |this, cx| this.confirm_rename_note(cx));
                    })
                })
                .footer(move |_window, _cx| {
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child({
                            let value = this_cancel.clone();
                            Button::new("note-rename-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, _, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| {
                                        this.note_rename_dialog = None;
                                        cx.notify();
                                    });
                                })
                        })
                        .child({
                            let value = this_confirm.clone();
                            Button::new("note-rename-confirm", "确定")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, _, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| this.confirm_rename_note(cx));
                                })
                        })
                })
        });
        self.pending_focus = Some(self.note_rename_input.read(cx).focus_handle(cx));
        self.note_rename_dialog = Some(dialog);
        cx.notify();
    }

    pub(crate) fn confirm_rename_note(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.rename_note_id else {
            return;
        };
        let title = self.note_rename_input.read(cx).content.trim().to_string();
        match note_repo::rename_note(&self.db, id, &title) {
            Ok(_) => {
                self.note_rename_dialog = None;
                self.rename_note_id = None;
                self.status_left = format!("便签已重命名为「{title}」").into();
            }
            Err(e) => self.status_left = format!("重命名失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn delete_note_by_id(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match note_repo::delete_note(&self.db, id) {
            Ok(_) => {
                if self.active_note_id == Some(id) {
                    let notes = note_repo::list_notes(&self.db).unwrap_or_default();
                    let next = notes.first().map(|note| note.id);
                    self.active_note_id = next;
                    self.active_record_id = None;
                    self.sync_record_level_select(cx);
                    if let Some(note_id) = next {
                        self.focus_first_record(note_id, window, cx);
                    }
                }
                // 便签删除会级联删除其记录，关闭这些记录对应的贴屏窗口。
                let stale: Vec<i64> = self
                    .sticky_windows
                    .keys()
                    .copied()
                    .filter(|record_id| matches!(note_repo::get_record(&self.db, *record_id), Ok(None)))
                    .collect();
                for record_id in stale {
                    self.remove_sticky_window(record_id, cx);
                }
                self.status_left = "便签已删除".into();
            }
            Err(e) => self.status_left = format!("删除便签失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn toggle_note_pin(&mut self, id: i64, cx: &mut Context<Self>) {
        let pinned = note_repo::get_note(&self.db, id)
            .ok()
            .flatten()
            .map(|note| note.pinned)
            .unwrap_or(false);
        match note_repo::set_note_pinned(&self.db, id, !pinned) {
            Ok(_) => {
                self.status_left = if pinned {
                    "已取消便签置顶".into()
                } else {
                    "已置顶便签".into()
                };
            }
            Err(e) => self.status_left = format!("置顶操作失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // ---- 记录 ----

    pub(crate) fn open_record_context_menu(
        &mut self,
        position: Point<Pixels>,
        record_id: i64,
        title: String,
        cx: &mut Context<Self>,
    ) {
        self.active_record_id = Some(record_id);
        self.sync_record_level_select(cx);
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::NoteRecord { record_id, title },
        });
        cx.notify();
    }

    /// 打开记录表（列表级）右键菜单：整表导出 / 导入。
    pub(crate) fn open_record_list_context_menu(
        &mut self,
        position: Point<Pixels>,
        note_id: i64,
        cx: &mut Context<Self>,
    ) {
        self.active_note_id = Some(note_id);
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::RecordList,
        });
        cx.notify();
    }

    pub(crate) fn begin_rename_record(
        &mut self,
        id: i64,
        title: String,
        cx: &mut Context<Self>,
    ) {
        self.dialog_enter = None;
        self.rename_record_id = Some(id);
        let input = self.record_rename_input.clone();
        let handle = self.window_handle;
        let _ = cx.update_window(handle, |_, window, app| {
            window.defer(app, move |window, cx| {
                input.update(cx, |state, cx| state.set_value(title, window, cx));
            });
        });

        let this_confirm = cx.entity();
        let this_cancel = cx.entity();
        let this_enter = this_confirm.clone();
        let input_body = self.record_rename_input.clone();
        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("重命名记录")
                .description("记录名称在当前便签内不能重复")
                .size(DialogSize::Sm)
                .show_close_button(false)
                .child(move |_window, _cx| {
                    let this = this_enter.clone();
                    Input::new(&input_body).w_full().on_enter(move |_, cx| {
                        let this = this.clone();
                        this.update(cx, |this, cx| {
                            this.request_dialog_confirm(
                                |this, window, cx| this.confirm_rename_record(window, cx),
                                cx,
                            );
                        });
                    })
                })
                .footer(move |_window, _cx| {
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child({
                            let value = this_cancel.clone();
                            Button::new("record-rename-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, _, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| {
                                        this.record_rename_dialog = None;
                                        cx.notify();
                                    });
                                })
                        })
                        .child({
                            let value = this_confirm.clone();
                            Button::new("record-rename-confirm", "确定")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, window, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| {
                                        this.confirm_rename_record(window, cx)
                                    });
                                })
                        })
                })
        });
        self.pending_focus = Some(self.record_rename_input.read(cx).focus_handle(cx));
        self.record_rename_dialog = Some(dialog);
        cx.notify();
    }

    pub(crate) fn confirm_rename_record(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.rename_record_id else {
            return;
        };
        let title = self.record_rename_input.read(cx).content.trim().to_string();
        match note_repo::rename_record(&self.db, id, &title) {
            Ok(_) => {
                self.record_rename_dialog = None;
                self.rename_record_id = None;
                if self.active_record_id == Some(id) {
                    self.record_title_input.update(cx, |state, cx| {
                        state.set_value(title.clone(), window, cx)
                    });
                }
                self.sync_sticky_content(id, cx);
                self.status_left = format!("记录已重命名为「{title}」").into();
            }
            Err(e) => self.status_left = format!("重命名失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn begin_create_record(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note_id) = self.active_note_id else {
            return;
        };
        self.dialog_enter = None;
        // 复用同一个输入框：每次打开都清空，避免带上一次的残留文本。
        let input = self.record_name_input.clone();
        input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        let this_confirm = cx.entity();
        let this_cancel = cx.entity();
        let this_enter = this_confirm.clone();
        let input_body = self.record_name_input.clone();

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("新建记录")
                .description("记录名称在当前便签内不能重复")
                .size(DialogSize::Sm)
                .show_close_button(false)
                .child(move |_window, _cx| {
                    let this = this_enter.clone();
                    Input::new(&input_body).w_full().on_enter(move |_, cx| {
                        let this = this.clone();
                        this.update(cx, |this, cx| {
                            this.request_dialog_confirm(
                                |this, window, cx| this.confirm_create_record(window, cx),
                                cx,
                            );
                        });
                    })
                })
                .footer(move |_window, _cx| {
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child({
                            let value = this_cancel.clone();
                            Button::new("record-name-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, _, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| {
                                        this.record_name_dialog = None;
                                        cx.notify();
                                    });
                                })
                        })
                        .child({
                            let value = this_confirm.clone();
                            Button::new("record-name-confirm", "确定")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, window, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| {
                                        this.confirm_create_record(window, cx)
                                    });
                                })
                        })
                })
        });
        self.pending_focus = Some(self.record_name_input.read(cx).focus_handle(cx));
        self.record_name_dialog = Some(dialog);
        let _ = note_id;
        cx.notify();
    }

    pub(crate) fn confirm_create_record(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note_id) = self.active_note_id else {
            return;
        };
        let title = {
            let trimmed = self.record_name_input.read(cx).content.trim();
            if trimmed.is_empty() {
                "新建记录".to_string()
            } else {
                trimmed.to_string()
            }
        };
        match note_repo::create_record(&self.db, note_id, &title) {
            Ok(id) => {
                self.record_name_dialog = None;
                self.select_record(id, window, cx);
                // 新记录追加在列表末尾：滚动到它，保证选中项可见。
                self.focus_record_in_list(id, cx);
                // 新记录内容必然为空：先自动保存一次初始内容，再直接进入编辑状态。
                self.set_editor_read_only(false, cx);
                self.save_active_record(cx);
                // 等弹窗真正移除后再聚焦，避免被弹窗的失焦回调抢走焦点。
                self.focus_record_editor_next = true;
                self.status_left = format!("已创建记录「{title}」").into();
            }
            Err(e) => self.status_left = format!("新建记录失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn delete_record_by_id(
        &mut self,
        id: i64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match note_repo::delete_record(&self.db, id) {
            Ok(_) => {
                if self.active_record_id == Some(id) {
                    self.active_record_id = None;
                    self.sync_record_level_select(cx);
                }
                self.remove_sticky_window(id, cx);
                self.status_left = "记录已删除".into();
            }
            Err(e) => self.status_left = format!("删除记录失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn save_active_record(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_record_id else {
            return;
        };
        let Some(record) = note_repo::get_record(&self.db, id).ok().flatten() else {
            return;
        };
        let title = self.record_title_input.read(cx).content.trim().to_string();
        let content = self.editor_content(cx);
        match note_repo::update_record_text(
            &self.db,
            id,
            &title,
            &content,
            &record.reminder_level,
        ) {
            Ok(_) => {
                self.status_left = format!("记录「{title}」已保存").into();
                self.sync_sticky_content(id, cx);
            }
            Err(e) => self.status_left = format!("保存失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn apply_note_filter(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.note_filter == value {
            return;
        }
        self.note_filter = value.to_string();
        cx.notify();
    }

    pub(crate) fn save_active_record_and_lock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_active_record(cx);
        self.set_editor_read_only(true, cx);
        window.blur(cx);
        cx.notify();
    }

    pub(crate) fn toggle_sticky_record(&mut self, id: i64, cx: &mut Context<Self>) {
        let will_pin = !self.sticky_windows.contains_key(&id);
        match note_repo::set_record_pinned_screen(&self.db, id, will_pin) {
            Ok(_) => {
                if will_pin {
                    self.open_sticky_window(id, cx);
                    self.status_left = "记录已贴屏".into();
                } else {
                    self.remove_sticky_window(id, cx);
                    self.status_left = "记录已取消贴屏".into();
                }
            }
            Err(e) => self.status_left = format!("贴屏失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 把当前选中记录的等级写库（下拉框选择走这里）。
    pub(crate) fn set_record_level(&mut self, level: RecordLevel, cx: &mut Context<Self>) {
        let Some(id) = self.active_record_id else {
            return;
        };
        match note_repo::set_record_level(&self.db, id, level.as_db()) {
            Ok(_) => {
                self.status_left = format!("级别已设为{}", level.label()).into();
            }
            Err(e) => {
                self.status_left = format!("设置级别失败：{e}").into();
                eprintln!("[toolbox] 设置记录等级失败: {e}");
            }
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 按当前选中记录重建等级下拉框状态。
    //               fc-ui 的 Select 只提供构造期 selected_index，记录切换时需要重建。
    pub(crate) fn sync_record_level_select(&mut self, cx: &mut Context<Self>) {
        let (record_id, level) = match self.active_record_id {
            Some(id) => match note_repo::get_record(&self.db, id).ok().flatten() {
                Some(record) => (Some(id), RecordLevel::from_db(&record.reminder_level)),
                None => (None, RecordLevel::Normal),
            },
            None => (None, RecordLevel::Normal),
        };
        // 已是目标状态时不重建，避免打断正在展开的下拉框
        if self.record_level_select_record_id == record_id
            && self.record_level_select.read(cx).selected_value() == Some(&level)
        {
            return;
        }

        let this = cx.entity();
        let select = cx.new(|cx| {
            Select::new(cx)
                .options(
                    RecordLevel::ALL
                        .into_iter()
                        .map(|level| SelectOption::new(level, level.label()))
                        .collect(),
                )
                .selected_index(Some(level.index()))
                .disabled(record_id.is_none())
                .on_change(move |level, _window, cx| {
                    this.update(cx, |this, cx| this.set_record_level(*level, cx));
                })
                .w_full()
        });
        self.record_level_select = select;
        self.record_level_select_record_id = record_id;
    }

    // ---- 提醒 ----

    pub(crate) fn begin_edit_reminder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_record_id else {
            return;
        };
        self.dialog_enter = None;
        if let Ok(Some(record)) = note_repo::get_record(&self.db, id) {
            self.record_reminder_form.update(cx, |form, cx| {
                form.channel = ReminderChannel::from_bits(record.reminder_channels);
                form.frequency = ReminderFrequency::parse(&record.reminder_repeat_kind);
                form.unit = IntervalUnit::parse(&record.reminder_interval_unit);
                form.weekdays = record.reminder_weekdays.clamp(0, 0x7f) as u8;
                cx.notify();
            });

            let count = if record.reminder_count > 0 {
                record.reminder_count.to_string()
            } else {
                String::new()
            };
            let interval = record.reminder_interval_value.to_string();
            let to = record.reminder_email_to.clone().unwrap_or_default();
            let subject = record.reminder_email_subject.clone().unwrap_or_default();
            let body = record.reminder_email_body.clone().unwrap_or_default();
            let count_input = self.record_reminder_count_input.clone();
            let interval_input = self.record_reminder_interval_input.clone();
            let to_input = self.record_reminder_email_to_input.clone();
            let subject_input = self.record_reminder_email_subject_input.clone();
            let body_input = self.record_reminder_email_body_input.clone();
            window.defer(cx, move |window, cx| {
                count_input.update(cx, |state, cx| state.set_value(count, window, cx));
                interval_input.update(cx, |state, cx| state.set_value(interval, window, cx));
                to_input.update(cx, |state, cx| state.set_value(to, window, cx));
                subject_input.update(cx, |state, cx| state.set_value(subject, window, cx));
                body_input.update(cx, |state, cx| state.set_value(body, window, cx));
            });

            // 已有提醒沿用原时间；否则默认「当前整点 + 1 小时」。
            let now = note_repo::now_secs();
            let fire_at = if record.reminder_at > 0 {
                record.reminder_at
            } else {
                schedule::local_from_unix(now)
                    .and_then(|local| {
                        schedule::unix_from_local(
                            local.year,
                            local.month,
                            local.day,
                            (local.hour + 1) % 24,
                            0,
                            0,
                        )
                    })
                    .unwrap_or(now + 3600)
            };
            let (date_text, time_text) = schedule::local_from_unix(fire_at)
                .map(|local| {
                    (
                        format!("{:04}-{:02}-{:02}", local.year, local.month, local.day),
                        format!("{:02}:{:02}", local.hour, local.minute),
                    )
                })
                .unwrap_or_default();
            let date_input = self.record_reminder_date_input.clone();
            let time_input = self.record_reminder_time_input.clone();
            window.defer(cx, move |window, cx| {
                date_input.update(cx, |state, cx| state.set_value(date_text, window, cx));
                time_input.update(cx, |state, cx| state.set_value(time_text, window, cx));
            });
        }

        let this_confirm = cx.entity();
        let this_cancel = cx.entity();
        let this_enter = this_confirm.clone();
        let app = cx.entity();
        let form = self.record_reminder_form.clone();
        let date_body = self.record_reminder_date_input.clone();
        let time_body = self.record_reminder_time_input.clone();
        let count_body = self.record_reminder_count_input.clone();
        let interval_body = self.record_reminder_interval_input.clone();
        let to_body = self.record_reminder_email_to_input.clone();
        let subject_body = self.record_reminder_email_subject_input.clone();
        let text_body = self.record_reminder_email_body_input.clone();

        let dialog = cx.new(move |cx| {
            let app_body = app.clone();
            Dialog::new(cx)
                .title("提醒设置")
                .description("提醒方式单选；到点由后台线程触发，不阻塞主线程")
                .size(DialogSize::Md)
                .show_close_button(false)
                .child(move |_window, cx| {
                    // 任意输入框内按 Enter 都等同点击「确定」。
                    let this = this_enter.clone();
                    let on_enter: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
                        let this = this.clone();
                        this.update(cx, |this, cx| this.confirm_reminder(cx));
                    });
                    reminder_form_body(
                        &form,
                        &date_body,
                        &time_body,
                        &count_body,
                        &interval_body,
                        &to_body,
                        &subject_body,
                        &text_body,
                        app_body.clone(),
                        on_enter,
                        cx,
                    )
                })
                .footer(move |_window, _cx| {
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child({
                            let value = this_cancel.clone();
                            Button::new("reminder-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, _, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| {
                                        this.record_reminder_dialog = None;
                                        cx.notify();
                                    });
                                })
                        })
                        .child({
                            let value = this_confirm.clone();
                            Button::new("reminder-confirm", "确定")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_, _, cx| {
                                    let this = value.clone();
                                    this.update(cx, |this, cx| this.confirm_reminder(cx));
                                })
                        })
                })
        });
        self.pending_focus = Some(self.record_reminder_count_input.read(cx).focus_handle(cx));
        self.record_reminder_dialog = Some(dialog);
        cx.notify();
    }

    pub(crate) fn confirm_reminder(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_record_id else {
            return;
        };
        let form = *self.record_reminder_form.read(cx);
        let read_input = |entity: &Entity<fc_ui::components::input_state::InputState>| {
            entity.read(cx).content.trim().to_string()
        };
        let count = read_input(&self.record_reminder_count_input)
            .parse::<i64>()
            .unwrap_or(1)
            .clamp(1, 9999);
        let interval = read_input(&self.record_reminder_interval_input)
            .parse::<i64>()
            .unwrap_or(1)
            .max(1);
        let option = |value: String| if value.is_empty() { None } else { Some(value) };
        let email_to = option(read_input(&self.record_reminder_email_to_input));
        let email_subject = option(read_input(&self.record_reminder_email_subject_input));
        let email_body = option(read_input(&self.record_reminder_email_body_input));

        let date_text = read_input(&self.record_reminder_date_input);
        let time_text = read_input(&self.record_reminder_time_input);
        let fire_at = if date_text.is_empty() && time_text.is_empty() {
            0
        } else {
            let (Some((year, month, day)), Some((hour, minute))) =
                (parse_date_text(&date_text), parse_time_text(&time_text))
            else {
                self.status_left = "提醒时间格式应为 YYYY-MM-DD 与 HH:MM".into();
                self.refresh_status_bar(cx);
                cx.notify();
                return;
            };
            let resolved = schedule::unix_from_local(year, month, day, hour, minute, 0)
                .and_then(|ts| schedule::local_from_unix(ts).map(|local| (ts, local)))
                .filter(|(_, local)| {
                    local.year == year
                        && local.month == month
                        && local.day == day
                        && local.hour == hour
                        && local.minute == minute
                })
                .map(|(ts, _)| ts);
            match resolved {
                Some(ts) => ts,
                None => {
                    self.status_left = format!("无效的提醒时间：{date_text} {time_text}").into();
                    self.refresh_status_bar(cx);
                    cx.notify();
                    return;
                }
            }
        };

        // 周期提醒至少选中一天，默认周一。
        let weekdays = if form.weekdays == 0 {
            1
        } else {
            form.weekdays as i64
        };
        let (repeat_kind, repeat_count, repeat_weekdays) = match form.frequency {
            ReminderFrequency::Times => (form.frequency.setting_value(), count, 0),
            ReminderFrequency::Weekly => ("weekly", 0, weekdays),
        };

        let result = note_repo::update_record_reminder_plan(
            &self.db,
            id,
            fire_at,
            form.channel.bits(),
            repeat_kind,
            repeat_count,
            interval,
            form.unit.setting_value(),
            repeat_weekdays,
            email_to.as_deref(),
            email_subject.as_deref(),
            email_body.as_deref(),
        );
        match result {
            Ok(_) => {
                self.record_reminder_dialog = None;
                self.status_left = match schedule::local_from_unix(fire_at) {
                    Some(local) if fire_at > 0 => format!(
                        "提醒已设置：{:04}-{:02}-{:02} {:02}:{:02}（{}）",
                        local.year,
                        local.month,
                        local.day,
                        local.hour,
                        local.minute,
                        form.channel.label()
                    )
                    .into(),
                    _ => "提醒已关闭".into(),
                };
            }
            Err(e) => self.status_left = format!("保存提醒失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    /// 把当前便签的全部记录导出为一个 Markdown 文件（图片复制到同名 `_images` 目录）。
    pub(crate) fn export_note_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(note_id) = self.active_note_id else {
            self.status_left = "请先选择一个便签".into();
            return;
        };
        let note = match note_repo::get_note(&self.db, note_id) {
            Ok(Some(note)) => note,
            Ok(None) => {
                self.status_left = "便签不存在，可能已被删除".into();
                return;
            }
            Err(e) => {
                self.status_left = format!("导出失败：{e}").into();
                return;
            }
        };
        let records = note_repo::list_records(&self.db, note_id).unwrap_or_default();
        if records.is_empty() {
            self.status_left = "当前便签没有记录可导出".into();
            self.refresh_status_bar(cx);
            cx.notify();
            return;
        }

        let default_name = format!("{}.md", sanitize_file_stem(&note.title));
        let Some(path) = file_dialog::save_markdown_file(&default_name) else {
            return;
        };

        // 图片放在与 md 同级的 `<文件名>_images` 目录，正文用相对路径引用。
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("便签")
            .to_string();
        let images_dir_name = format!("{stem}_images");
        let images_dir = path.with_file_name(&images_dir_name);
        let mut images_dir_ready = false;
        let mut images_written = 0;
        let mut images_missing = 0;

        let mut markdown = format!("# {}\n\n", note.title);
        for record in &records {
            let (document, _assets) = decode_record_content(&record.content);
            markdown.push_str(&format!("## {}\n\n", record.title));
            let text = document.text.trim();
            if !text.is_empty() {
                markdown.push_str(text);
                markdown.push_str("\n\n");
            }
            for image in &document.images {
                let source = note_image_path(image.asset_id);
                let Some(file_name) = source.file_name().map(|name| name.to_owned()) else {
                    images_missing += 1;
                    continue;
                };
                if !images_dir_ready {
                    if fs::create_dir_all(&images_dir).is_err() {
                        images_missing += 1;
                        continue;
                    }
                    images_dir_ready = true;
                }
                let target = images_dir.join(&file_name);
                if fs::copy(&source, &target).is_err() {
                    images_missing += 1;
                    continue;
                }
                images_written += 1;
                // 位置信息写进隐藏注释，看图软件会忽略，Toolbox 导入时用于还原位置。
                markdown.push_str(&format!(
                    "![]({}/{})\n<!-- toolbox-image anchor={} offset_x={} offset_y={} \
                     width={} height={} z_index={} -->\n\n",
                    images_dir_name,
                    file_name.to_string_lossy(),
                    image.anchor,
                    image.offset_x,
                    image.offset_y,
                    image.width,
                    image.height,
                    image.z_index
                ));
            }
        }

        match fs::write(&path, markdown) {
            Ok(_) => {
                self.status_left = if images_missing > 0 {
                    format!(
                        "已导出 Markdown：{}（含 {images_written} 张图片，{images_missing} 张缺失）",
                        path.display()
                    )
                    .into()
                } else {
                    format!(
                        "已导出 Markdown：{}（含 {images_written} 张图片）",
                        path.display()
                    )
                    .into()
                };
            }
            Err(e) => self.status_left = format!("导出失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    /// 选择一个 Markdown 文件，解析内容并覆盖当前选中的记录。
    pub(crate) fn import_markdown_record(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(record_id) = self.active_record_id else {
            self.status_left = "请先选择要覆盖的记录".into();
            return;
        };
        let record = match note_repo::get_record(&self.db, record_id) {
            Ok(Some(record)) => record,
            Ok(None) => {
                self.status_left = "记录不存在，可能已被删除".into();
                return;
            }
            Err(e) => {
                self.status_left = format!("导入失败：{e}").into();
                return;
            }
        };
        let Some(path) = file_dialog::pick_markdown_file() else {
            return;
        };
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.status_left = format!("读取失败：{e}").into();
                self.refresh_status_bar(cx);
                cx.notify();
                return;
            }
        };
        let text = String::from_utf8_lossy(&bytes)
            .trim_start_matches('\u{feff}')
            .to_string();
        let (_heading, body) = strip_markdown_heading(&text, &path);

        // 解析 `![](...)` 图片引用：能读到的图片写入资源库并转为文档图片，
        // 读不到的原样保留在正文里。
        let base_dir = path.parent().unwrap_or_else(|| Path::new(""));
        let mut assets = AssetStore::default();
        let (body, images) = extract_markdown_images(&body, base_dir, &mut assets);
        let mut document = NoteDocument {
            text: body,
            images,
        };
        document.clamp_all_anchors();
        let content = encode_record_content(&document, &assets);

        // 覆盖记录内容，保留原记录名与等级。
        if let Err(e) = note_repo::update_record_text(
            &self.db,
            record_id,
            &record.title,
            &content,
            &record.reminder_level,
        ) {
            self.status_left = format!("导入失败：{e}").into();
            self.refresh_status_bar(cx);
            cx.notify();
            return;
        }

        self.status_left = format!("已导入并覆盖记录「{}」", record.title).into();
        self.refresh_status_bar(cx);
        self.select_record(record_id, window, cx);
    }

    /// 消费后台提醒线程投递的事件：弹窗 / 系统通知。
    pub(crate) fn drain_reminder_events(&mut self, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        while let Ok(event) = self.reminder_rx.try_recv() {
            events.push(event);
        }
        if events.is_empty() {
            return;
        }
        for event in events {
            match event.channel {
                ReminderChannel::Dialog => {
                    self.open_reminder_popup(event.title, event.body, event.level, cx);
                }
                ReminderChannel::System => {
                    let title = format!("[{}] {}", level_label(&event.level), event.title);
                    if let Err(e) = cx.show_notification(&title, &event.body) {
                        crate::logging::warn("reminder", format!("系统通知发送失败：{e}"));
                    }
                    self.status_left = format!("系统通知：{}", event.title).into();
                }
                ReminderChannel::Email => {}
            }
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    /// 打开独立置顶的提醒弹窗（20 秒后自动关闭）。
    fn open_reminder_popup(
        &mut self,
        title: String,
        body: String,
        level: String,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.next_reminder_popup_bounds(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: true,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let view = cx.new(|cx| {
            ReminderPopupView::new(
                title.clone(),
                body,
                level,
                |window, _cx| window.remove_window(),
                cx,
            )
        });
        let root = view.clone();
        match cx.open_window(options, move |_window, _cx| root) {
            Ok(handle) => {
                cx.spawn(move |_this, cx: &mut AsyncApp| {
                    let mut cx = cx.clone();
                    async move {
                        Timer::after(Duration::from_secs(20)).await;
                        let _ = handle.update(&mut cx, |_, window, _| {
                            window.remove_window();
                        });
                    }
                })
                .detach();
            }
            Err(e) => {
                self.status_left = format!("提醒弹窗打开失败：{e}").into();
                self.note_toast = Some(format!("提醒：{title}").into());
            }
        }
    }

    /// 右下角堆叠位置：新弹窗依次向上错开。
    fn next_reminder_popup_bounds(&mut self, cx: &mut Context<Self>) -> Bounds<Pixels> {
        let (screen_x, screen_y, screen_w, screen_h) = cx
            .primary_display()
            .map(|display| {
                let b = display.visible_bounds();
                (
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                )
            })
            .unwrap_or((0.0, 0.0, 1920.0, 1080.0));

        let index = (self.reminder_popup_seq % 5) as f32;
        self.reminder_popup_seq = self.reminder_popup_seq.wrapping_add(1);
        let width = crate::reminder::popup::POPUP_WIDTH;
        let height = crate::reminder::popup::POPUP_HEIGHT;
        let x = screen_x + screen_w - width - 24.0;
        let y = screen_y + screen_h - height - 48.0 - index * (height + 12.0);
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(width), px(height)),
        }
    }

    pub(crate) fn dismiss_note_toast(&mut self, cx: &mut Context<Self>) {
        self.note_toast = None;
        cx.notify();
    }
}

/// 快捷时间按钮：`offset_secs > 0` 表示「现在 + N 秒」，为 0 表示「明天 09:00」。
fn quick_preset(
    label: &'static str,
    offset_secs: i64,
    date_input: &Entity<fc_ui::components::input_state::InputState>,
    time_input: &Entity<fc_ui::components::input_state::InputState>,
) -> AnyElement {
    let date = date_input.clone();
    let time = time_input.clone();
    Button::new(label, label)
        .variant(ButtonVariant::Ghost)
        .size(ButtonSize::Sm)
        .on_click(move |_, window, cx| {
            let now = note_repo::now_secs();
            let target = if offset_secs > 0 {
                now + offset_secs
            } else {
                schedule::local_from_unix(now + 86_400)
                    .and_then(|local| {
                        schedule::unix_from_local(local.year, local.month, local.day, 9, 0, 0)
                    })
                    .unwrap_or(now + 86_400)
            };
            if let Some(local) = schedule::local_from_unix(target) {
                let date_text = format!("{:04}-{:02}-{:02}", local.year, local.month, local.day);
                let time_text = format!("{:02}:{:02}", local.hour, local.minute);
                date.update(cx, |state, cx| state.set_value(date_text, window, cx));
                time.update(cx, |state, cx| state.set_value(time_text, window, cx));
            }
        })
        .into_any_element()
}

/// 解析 `YYYY-MM-DD`（也接受 `/` 分隔）。
fn parse_date_text(text: &str) -> Option<(i32, u32, u32)> {
    let normalized = text.trim().replace('/', "-");
    let mut parts = normalized.split('-');
    let year = parts.next()?.trim().parse::<i32>().ok()?;
    let month = parts.next()?.trim().parse::<u32>().ok()?;
    let day = parts.next()?.trim().parse::<u32>().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some((year, month, day))
}

/// 解析 `HH:MM`（也接受中文冒号）。
fn parse_time_text(text: &str) -> Option<(u32, u32)> {
    let normalized = text.trim().replace('：', ":");
    let mut parts = normalized.split(':');
    let hour = parts.next()?.trim().parse::<u32>().ok()?;
    let minute = parts.next()?.trim().parse::<u32>().ok()?;
    if parts.next().is_some() || hour > 23 || minute > 59 {
        return None;
    }
    Some((hour, minute))
}

/// 渲染提醒设置对话框主体：方式 / 时间 / 频率 / 邮件内容。
#[allow(clippy::too_many_arguments)]
fn reminder_form_body(
    form: &Entity<ReminderFormState>,
    date_input: &Entity<fc_ui::components::input_state::InputState>,
    time_input: &Entity<fc_ui::components::input_state::InputState>,
    count_input: &Entity<fc_ui::components::input_state::InputState>,
    interval_input: &Entity<fc_ui::components::input_state::InputState>,
    to_input: &Entity<fc_ui::components::input_state::InputState>,
    subject_input: &Entity<fc_ui::components::input_state::InputState>,
    body_input: &Entity<fc_ui::components::input_state::InputState>,
    app: Entity<ToolboxApp>,
    on_enter: Rc<dyn Fn(&mut App)>,
    cx: &mut App,
) -> AnyElement {
    let theme: Theme = use_theme(cx);
    let state = *form.read(cx);

    let section = |text: &'static str| {
        div()
            .text_xs()
            .text_color(theme.tokens.muted_foreground)
            .child(text)
    };

    // ---- 提醒方式（单选）----
    let channel_form = form.clone();
    let channel_app = app.clone();
    let channel_group = ToggleGroup::new()
        .variant(ToggleGroupVariant::Single)
        .size(ToggleGroupSize::Sm)
        .items(
            ReminderChannel::all()
                .into_iter()
                .map(|channel| {
                    ToggleGroupItem::new(channel.setting_value(), channel.label())
                })
                .collect(),
        )
        .value(state.channel.setting_value())
        .on_change(move |value, _window, cx| {
            let Some(channel) = ReminderChannel::parse(value) else {
                return;
            };
            channel_form.update(cx, |form, cx| {
                form.channel = channel;
                cx.notify();
            });
            channel_app.update(cx, |_, cx| cx.notify());
        });

    // ---- 提醒频率（二选一）----
    let freq_form = form.clone();
    let freq_app = app.clone();
    let frequency_group = ToggleGroup::new()
        .variant(ToggleGroupVariant::Single)
        .size(ToggleGroupSize::Sm)
        .items(vec![
            ToggleGroupItem::new("times", "提醒多次"),
            ToggleGroupItem::new("weekly", "周期提醒"),
        ])
        .value(state.frequency.setting_value())
        .on_change(move |value, _window, cx| {
            let frequency = ReminderFrequency::parse(value);
            freq_form.update(cx, |form, cx| {
                form.frequency = frequency;
                cx.notify();
            });
            freq_app.update(cx, |_, cx| cx.notify());
        });

    let mut body = div()
        .id("reminder-form")
        .w_full()
        // 内容较多（尤其邮件方式）时内部滚动，保证底部按钮始终可见。
        .max_h(px(340.))
        .overflow_y_scroll()
        .pr_1()
        .flex()
        .flex_col()
        .gap_3()
        .child(section("提醒方式"))
        .child(channel_group)
        .child(section("提醒时间"))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Input::new(date_input)
                                .placeholder("YYYY-MM-DD")
                                .w(px(140.)),
                        )
                        .child(
                            Input::new(time_input)
                                .placeholder("HH:MM")
                                .w(px(90.)),
                        )
                        .child(quick_preset("1 小时后", 3600, date_input, time_input))
                        .child(quick_preset("明天 09:00", 0, date_input, time_input)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child("可直接输入日期与时间；日期和时间都留空表示关闭提醒。"),
                ),
        )
        .child(section("提醒频率"))
        .child(frequency_group);

    if state.frequency == ReminderFrequency::Times {
        let unit_form = form.clone();
        let unit_app = app.clone();
        let unit_group = ToggleGroup::new()
            .variant(ToggleGroupVariant::Single)
            .size(ToggleGroupSize::Sm)
            .items(vec![
                ToggleGroupItem::new("minute", "分钟"),
                ToggleGroupItem::new("hour", "小时"),
            ])
            .value(state.unit.setting_value())
            .on_change(move |value, _window, cx| {
                let unit = IntervalUnit::parse(value);
                unit_form.update(cx, |form, cx| {
                    form.unit = unit;
                    cx.notify();
                });
                unit_app.update(cx, |_, cx| cx.notify());
            });

        let enter_count = on_enter.clone();
        let enter_interval = on_enter.clone();
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Input::new(count_input)
                                .placeholder("次数")
                                .w(px(90.))
                                .on_enter({
                                    let enter = enter_count.clone();
                                    move |_, cx| enter(cx)
                                }),
                        )
                        .child(
                            Input::new(interval_input)
                                .placeholder("间隔")
                                .w(px(90.))
                                .on_enter({
                                    let enter = enter_interval.clone();
                                    move |_, cx| enter(cx)
                                }),
                        )
                        .child(unit_group),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child("次数为 1 时等同于单次提醒；同一计划内按间隔重复催办。"),
                ),
        );
    } else {
        let mut row = div().flex().items_center().gap_3();
        for (index, label) in ["一", "二", "三", "四", "五", "六", "日"].iter().enumerate() {
            let weekday_form = form.clone();
            let weekday_app = app.clone();
            let bit = index as u8;
            row = row.child(
                Checkbox::new(SharedString::from(format!("reminder-weekday-{index}")))
                    .checked(state.weekdays & (1u8 << bit) != 0)
                    .label(*label)
                    .on_click(move |_, _window, cx| {
                        weekday_form.update(cx, |form, cx| {
                            form.weekdays ^= 1u8 << bit;
                            cx.notify();
                        });
                        weekday_app.update(cx, |_, cx| cx.notify());
                    }),
            );
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(row)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child("周期提醒按选中的星期重复，至少选择一天。"),
                ),
        );
    }

    if state.channel == ReminderChannel::Email {
        let enter_to = on_enter.clone();
        let enter_subject = on_enter.clone();
        let enter_body = on_enter.clone();
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(section("收件配置"))
                .child(
                    Input::new(to_input)
                        .placeholder("收件人邮箱")
                        .w_full()
                        .on_enter({
                            let enter = enter_to.clone();
                            move |_, cx| enter(cx)
                        }),
                )
                .child(
                    Input::new(subject_input)
                        .placeholder("邮件主题（留空则「便签提醒：记录名」）")
                        .w_full()
                        .on_enter({
                            let enter = enter_subject.clone();
                            move |_, cx| enter(cx)
                        }),
                )
                .child(
                    Input::new(body_input)
                        .placeholder("邮件内容（留空则「便签名@记录名#等级」）")
                        .w_full()
                        .on_enter({
                            let enter = enter_body.clone();
                            move |_, cx| enter(cx)
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child("发送账号与密码在配置页「提醒 · 邮件」中设置，密码以 DPAPI 加密保存。"),
                ),
        );
    }

    body.into_any_element()
}

fn level_label(level: &str) -> &'static str {
    match level {
        "urgent" => "紧急",
        "important" => "重要",
        _ => "一般",
    }
}

/// 把便签/记录标题转成可用的文件名（去掉 Windows 非法字符）。
fn sanitize_file_stem(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|ch| match ch {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => ch,
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.');
    if cleaned.is_empty() {
        "便签".to_string()
    } else {
        cleaned.to_string()
    }
}

/// 解析 Markdown 里的 `![alt](路径)` 图片引用，写入资源库并转为文档图片。
///
/// 图片路径相对 md 文件所在目录；读取失败的引用原样保留在正文中。
fn extract_markdown_images(
    text: &str,
    base_dir: &Path,
    assets: &mut AssetStore,
) -> (String, Vec<ImageObject>) {
    let mut out = String::new();
    let mut images = Vec::new();
    let mut rest = text;
    let mut next_id = 1u64;

    while let Some(start) = rest.find("![") {
        let Some(mid_offset) = rest[start + 2..].find("](") else {
            break;
        };
        let mid = start + 2 + mid_offset;
        let Some(end_offset) = rest[mid + 2..].find(')') else {
            break;
        };
        let end = mid + 2 + end_offset;
        let link = &rest[mid + 2..end];
        let target = link
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|ch| ch == '"' || ch == '\'');
        if target.is_empty() {
            out.push_str(&rest[..start + 2]);
            rest = &rest[start + 2..];
            continue;
        }

        let source = {
            let target_path = Path::new(target);
            if target_path.is_absolute() {
                target_path.to_path_buf()
            } else {
                base_dir.join(target_path)
            }
        };
        let inserted = fs::read(&source)
            .ok()
            .and_then(|bytes| assets.insert(&bytes));
        let Some((asset_id, natural_width, natural_height)) = inserted else {
            out.push_str(&rest[..end + 1]);
            rest = &rest[end + 1..];
            continue;
        };

        out.push_str(&rest[..start]);
        let scale = (720.0 / natural_width)
            .min(420.0 / natural_height)
            .min(1.0);
        let default_width = (natural_width * scale).max(48.0);
        let default_height = (natural_height * scale).max(48.0);
        let index = images.len() as f32;

        // 导入 Toolbox 导出的文件时，紧随图片的注释里带有原始位置。
        let after = &rest[end + 1..];
        let trimmed = after.trim_start();
        let mut consumed = 0;
        let mut meta = None;
        if trimmed.starts_with("<!--") {
            if let Some(close) = trimmed.find("-->") {
                meta = parse_toolbox_image_meta(&trimmed[..close + 3]);
                consumed = (after.len() - trimmed.len()) + close + 3;
            }
        }
        let (anchor, offset_x, offset_y, width, height, z_index) = match meta {
            Some(meta) => (
                meta.anchor,
                meta.offset_x,
                meta.offset_y,
                if meta.width > 0.0 { meta.width } else { default_width },
                if meta.height > 0.0 { meta.height } else { default_height },
                meta.z_index,
            ),
            None => (
                0,
                16.0 * index,
                16.0 * index,
                default_width,
                default_height,
                next_id as i32,
            ),
        };
        images.push(ImageObject {
            id: next_id,
            asset_id,
            anchor,
            offset_x,
            offset_y,
            width,
            height,
            natural_width,
            natural_height,
            z_index,
        });
        next_id += 1;
        rest = if consumed > 0 { &after[consumed..] } else { after };
    }

    out.push_str(rest);
    (out.trim().to_string(), images)
}
struct ImageMeta {
    anchor: usize,
    offset_x: f32,
    offset_y: f32,
    width: f32,
    height: f32,
    z_index: i32,
}

/// 解析 `<!-- toolbox-image anchor=.. offset_x=.. -->` 注释。
fn parse_toolbox_image_meta(comment: &str) -> Option<ImageMeta> {
    let body = comment
        .strip_prefix("<!--")?
        .strip_suffix("-->")?
        .trim()
        .strip_prefix("toolbox-image")?;
    let mut meta = ImageMeta {
        anchor: 0,
        offset_x: 0.0,
        offset_y: 0.0,
        width: 0.0,
        height: 0.0,
        z_index: 0,
    };
    let mut found = false;
    for token in body.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "anchor" => {
                if let Ok(value) = value.parse() {
                    meta.anchor = value;
                    found = true;
                }
            }
            "offset_x" => {
                if let Ok(value) = value.parse() {
                    meta.offset_x = value;
                    found = true;
                }
            }
            "offset_y" => {
                if let Ok(value) = value.parse() {
                    meta.offset_y = value;
                    found = true;
                }
            }
            "width" => {
                if let Ok(value) = value.parse() {
                    meta.width = value;
                    found = true;
                }
            }
            "height" => {
                if let Ok(value) = value.parse() {
                    meta.height = value;
                    found = true;
                }
            }
            "z_index" => {
                if let Ok(value) = value.parse() {
                    meta.z_index = value;
                    found = true;
                }
            }
            _ => {}
        }
    }
    found.then_some(meta)
}

/// 取下 Markdown 首个非空行的 `# 标题`（若有），其余作为正文。
fn strip_markdown_heading(text: &str, path: &Path) -> (String, String) {
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(heading) = line.strip_prefix("# ") {
            let title = heading.trim().to_string();
            if !title.is_empty() {
                let body = text
                    .lines()
                    .enumerate()
                    .filter(|(line_index, _)| *line_index != index)
                    .map(|(_, line)| line)
                    .collect::<Vec<_>>()
                    .join("\n")
                    .trim()
                    .to_string();
                return (title, body);
            }
        }
        break;
    }
    let fallback = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("导入记录")
        .to_string();
    (fallback, text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::level_label;

    #[test]
    fn note_labels_are_localized() {
        assert_eq!(level_label("urgent"), "紧急");
        assert_eq!(level_label("important"), "重要");
        assert_eq!(level_label("normal"), "一般");
    }
}
