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

impl Render for ToolboxApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 主窗口置顶：在渲染阶段用真实窗口应用（WS_EX_TOPMOST）。
        // 启动时窗口尚未完全创建、切换配置时又处于本窗口的事件回调中，
        // 直接调 update_window 都不会生效，这里统一在此同步。
        if self.main_topmost_applied != Some(self.main_always_on_top) {
            Self::apply_window_topmost(window, self.main_always_on_top);
            self.main_topmost_applied = Some(self.main_always_on_top);
        }

        // 对话框打开后，把焦点交给名称输入框（在渲染完成后的下一帧执行）
        if let Some(handle) = self.pending_focus.take() {
            window.defer(cx, move |window, _cx| {
                window.focus(&handle);
            });
        }

        // 弹窗在本帧渲染时已从树上移除，此时再聚焦正文，避免焦点被弹窗的
        // 失焦回调恢复到原控件。
        if std::mem::take(&mut self.focus_record_editor_next) {
            let editor = self.record_rich_editor.clone();
            window.defer(cx, move |window, cx| {
                editor.update(cx, |editor, cx| editor.focus(window, cx));
            });
        }

        // 输入框内按下 Enter 时只登记动作；等事件派发结束、窗口可安全借用时再执行。
        if let Some(action) = self.pending_dialog_confirm.take() {
            let this = cx.entity();
            window.defer(cx, move |window, app| {
                this.update(app, |this, cx| action(this, window, cx));
            });
        }

        let theme = use_theme(cx);
        let context_menu = self.build_context_menu(window, cx);
        let dialog = self.group_dialog.as_ref().map(|state| state.dialog.clone());
        // 编辑资源对话框：实现对话框遮罩的渲染层，未挂载就会「点击编辑无反应」
        let edit_dialog = self.edit_dialog.clone();
        let settings = self.settings_dialog.clone();
        let search_active =
            self.search_focused || self.search_overlay_open || !self.query.is_empty();
        let search_results = if self.search_overlay_open {
            Some(self.search_results_overlay(cx, &theme))
        } else {
            None
        };
        let this_search_exit = cx.entity();
        let search_click_catcher = if search_active {
            Some(
                div()
                    .id("global-search-click-catcher")
                    .absolute()
                    .top(px(56.))
                    .left(px(0.))
                    .size_full()
                    .capture_any_mouse_down(move |event, window, cx| {
                        if event.button != MouseButton::Left {
                            return;
                        }
                        // 捕获阶段先让搜索框失焦，但不阻断事件；
                        // 点击会继续传给下层控件，行为与浏览器输入框一致。
                        this_search_exit.update(cx, |this, cx| this.clear_search_now(window, cx));
                    })
                    .into_any_element(),
            )
        } else {
            None
        };

        let this_root = cx.entity();
        let mut root = div()
            .id("toolbox-root")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // 无输入框的确认弹窗：Enter 等同点击确认按钮。
                if event.keystroke.key != "enter" || event.keystroke.modifiers.modified() {
                    return;
                }
                // 没有确认类弹窗时清掉可能残留的动作，避免误触发。
                if this.clear_dialog.is_none() && this.group_dialog.is_none() {
                    this.dialog_enter = None;
                    return;
                }
                let Some(action) = this.dialog_enter.clone() else {
                    return;
                };
                action(this, window, cx);
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                this_root.update(cx, |this, cx| {
                    if this.search_focused
                        || !this.query.is_empty()
                        || this.search_overlay_open
                    {
                        this.clear_search_now(window, cx);
                    }
                });
            })
            .flex()
            .flex_col()
            .size_full()
            // 不设根背景：GPUI 的 opacity 是逐图元 alpha，
            // 若根背景与子区域背景叠层会导致透明度不均，故由子区域各自承担单层背景。
            .text_color(theme.tokens.foreground)
            .opacity(self.opacity)
            .child(self.top_bar(cx))
            // 用独立弹性容器约束分栏高度：h_resizable 内部的 size_full()
            // 会按父容器高度解析，若直接作为根的子项，其 100% 高度会包含顶栏/状态栏，
            // 窗口缩小后中栏滚动区域偏高，导致配置页无法滚到底。
            .child(
                div()
                    .id("toolbox-main-wrap")
                    .flex_1()
                    .min_h_0()
                    .child(
                        h_resizable("toolbox-main", self.resizable_state.clone())
                            .child(
                                resizable_panel()
                                    // 1280 宽窗口下 256 : 768 : 256 即默认 1 : 3 : 1
                                    .size(px(256.))
                                    .size_range(px(160.)..px(700.))
                                    .min_h_0()
                                    .child(self.left_panel(cx)),
                            )
                            .child(
                                resizable_panel()
                                    .size(px(768.))
                                    .min_h_0()
                                    .child(self.center_panel(window, cx)),
                            )
                            .child(
                                resizable_panel()
                                    .size(px(256.))
                                    .size_range(px(160.)..px(700.))
                                    .min_h_0()
                                    .child(self.right_panel(cx)),
                            ),
                    ),
            )
            .child(div().flex_none().child(self.status_bar()));

        if let Some(search_click_catcher) = search_click_catcher {
            root = root.child(deferred(search_click_catcher).with_priority(0));
        }
        if let Some(search_results) = search_results {
            root = root.child(deferred(search_results).with_priority(0));
        }

        // 右键菜单与对话框都用 deferred 延迟绘制，优先级统一设为 0：
        // - 所有 deferred 都在 root 内容之后绘制，因此 0 已高于主页面
        // - 必须低于 fc-ui 内部浮层（Select 下拉框、tooltip 固定用 with_priority(1)），
        //   否则「添加资源」等对话框里的下拉选项会被遮罩盖住而看不见
        // sort_by_key 是稳定排序，同优先级按插入顺序绘制：菜单先、对话框后，
        // 保持「对话框压在菜单之上」的原有层级。
        if let Some(context_menu) = context_menu {
            root = root.child(deferred(context_menu).with_priority(0));
        }
        if let Some(dialog) = dialog {
            root = root.child(deferred(dialog).with_priority(0));
        }
        if let Some(edit_dialog) = edit_dialog {
            root = root.child(deferred(edit_dialog).with_priority(0));
        }
        if let Some(clear_dialog) = self.clear_dialog.clone() {
            root = root.child(deferred(clear_dialog).with_priority(0));
        }
        if let Some(settings) = settings {
            root = root.child(deferred(settings).with_priority(0));
        }
        if let Some(note_name_dialog) = self.note_name_dialog.clone() {
            root = root.child(deferred(note_name_dialog).with_priority(0));
        }
        if let Some(record_name_dialog) = self.record_name_dialog.clone() {
            root = root.child(deferred(record_name_dialog).with_priority(0));
        }
        if let Some(note_rename_dialog) = self.note_rename_dialog.clone() {
            root = root.child(deferred(note_rename_dialog).with_priority(0));
        }
        if let Some(record_rename_dialog) = self.record_rename_dialog.clone() {
            root = root.child(deferred(record_rename_dialog).with_priority(0));
        }
        if let Some(record_reminder_dialog) = self.record_reminder_dialog.clone() {
            root = root.child(deferred(record_reminder_dialog).with_priority(0));
        }
        if let Some(toast) = self.note_toast.clone() {
            let this_dismiss = cx.entity();
            let toast = div()
                .id("note-reminder-toast")
                .absolute()
                .bottom(px(52.))
                .right(px(20.))
                .max_w(px(360.))
                .p_3()
                .flex()
                .items_center()
                .gap_3()
                .rounded_md()
                .border_1()
                .border_color(theme.tokens.border)
                .bg(theme.tokens.popover)
                .shadow_md()
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .text_color(theme.tokens.foreground)
                        .child(toast),
                )
                .child(
                    fc_ui::components::button::Button::new("note-toast-close", "关闭")
                        .variant(fc_ui::components::button::ButtonVariant::Ghost)
                        .size(fc_ui::components::button::ButtonSize::Sm)
                        .on_click(move |_, _, cx| {
                            let this = this_dismiss.clone();
                            this.update(cx, |this, cx| this.dismiss_note_toast(cx));
                        }),
                );
            root = root.child(deferred(toast).with_priority(1));
        }
        root
    }
}
