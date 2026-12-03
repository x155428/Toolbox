#![allow(unused_imports)]
//! 中栏「环境变量管理」页：用户 / 系统变量列表 + 编辑表单。
//!
//! 注册表读写全部交给高权限服务（见 `src/environment.rs`），
//! 这里只做交互：读取是后台任务，保存 / 删除同样不阻塞 UI 线程。

use std::collections::HashSet;

use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::icon::Icon;
use fc_ui::components::icon_button::IconButton;
use fc_ui::components::input::{Input, InputSize};
use fc_ui::components::textarea::Textarea;
use fc_ui::components::textarea_state::TextareaState;
use fc_ui::theme::{Theme, use_theme};
use fc_ui::virtual_list::vlist_uniform;
use gpui::*;

use crate::environment::{self, EnvScope, EnvVar, EnvSnapshot};
use crate::app::*;

/// 表单输入框占位文本（重建输入实体时保持一致）。
const ENV_NAME_PLACEHOLDER: &str = "变量名，如 JAVA_HOME";
const ENV_VALUE_PLACEHOLDER: &str = "变量值，如 C:\\Program Files\\Java\\bin";
/// 条目列表行高（虚拟列表的固定行高，留出输入框焦点框的空间）。
const ENV_ENTRY_ROW: f32 = 40.0;
/// 条目列表最多同时显示的行数，超出后列表内部滚动。
const ENV_ENTRY_MAX_VISIBLE: usize = 8;

impl ToolboxApp {
    // @Description: 打开环境变量管理页并读取一次变量
    pub(crate) fn open_env_vars(&mut self, cx: &mut Context<Self>) {
        self.switch_center_view(CenterView::EnvironmentVars, cx);
        self.env_selected = None;
        self.env_status = "".into();
        self.reset_env_form(cx);
        self.reload_env_vars(cx);
    }

    // @Description: 后台读取全部环境变量，完成后回主线程刷新列表
    pub(crate) fn reload_env_vars(&mut self, cx: &mut Context<Self>) {
        if self.env_busy {
            return;
        }
        self.env_busy = true;
        self.env_status = "正在读取环境变量…".into();
        cx.notify();

        cx.spawn(|this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx.background_spawn(async { environment::list() }).await;
                let _ = this.update(&mut cx, |this, cx| this.finish_env_load(result, cx));
            }
        })
        .detach();
    }

    fn finish_env_load(&mut self, result: Result<EnvSnapshot, String>, cx: &mut Context<Self>) {
        self.env_busy = false;
        match result {
            Ok(snapshot) => {
                let user = snapshot.user.len();
                let system = snapshot.system.len();
                self.env_snapshot = snapshot;
                // 选中的变量可能在别处被删除 / 改名了
                if let Some(selected) = self.env_selected.clone() {
                    if self.env_snapshot.find(self.env_scope, &selected).is_none() {
                        self.env_selected = None;
                    }
                }
                self.env_status = format!("用户 {user} 项 · 系统 {system} 项").into();
            }
            Err(e) => self.env_status = format!("读取失败：{e}").into(),
        }
        cx.notify();
    }

    // @Description: 切换用户 / 系统变量，清空当前选中与表单
    fn set_env_scope(&mut self, scope: EnvScope, cx: &mut Context<Self>) {
        if self.env_scope == scope || self.env_busy {
            return;
        }
        self.env_scope = scope;
        self.env_selected = None;
        self.reset_env_form(cx);
        cx.notify();
    }

    // @Description: 选中一个变量并回填表单
    fn select_env_var(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(var) = self.env_snapshot.find(self.env_scope, name).cloned() else {
            return;
        };
        self.env_selected = Some(var.name.clone());
        self.env_name_input.update(cx, |input, cx| {
            input.set_value(var.name.clone(), window, cx)
        });
        self.env_value_input.update(cx, |input, cx| {
            input.set_value(var.value.clone(), window, cx)
        });
        // PATH 这类多值变量直接进入条目模式，一眼看到每一项并可排序
        self.env_entries_mode = environment::is_multi_value(&var.name, &var.value);
        // 换变量时条目列表从头开始显示
        self.env_entry_scroll = ScrollHandle::new();
        if self.env_entries_mode {
            self.rebuild_env_entries(environment::split_value(&var.value), cx);
        } else {
            self.env_entry_inputs.clear();
        }
        cx.notify();
    }

    // @Description: 清空表单进入新建状态
    fn begin_new_env_var(&mut self, cx: &mut Context<Self>) {
        if self.env_busy {
            return;
        }
        self.env_selected = None;
        self.reset_env_form(cx);
        self.env_status = "新建变量：填写名称与值后保存".into();
        cx.notify();
    }

    /// 重建输入实体（没有 Window 句柄时清空表单的安全做法）。
    fn reset_env_form(&mut self, cx: &mut Context<Self>) {
        self.env_name_input = cx.new(|cx| plain_input_state(cx).placeholder(ENV_NAME_PLACEHOLDER));
        self.env_value_input = cx.new(|cx| {
            TextareaState::new(cx).placeholder(ENV_VALUE_PLACEHOLDER)
        });
        self.env_entries_mode = false;
        self.env_entry_inputs.clear();
        self.env_entry_scroll = ScrollHandle::new();
    }

    fn apply_env_filter(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.env_filter == value {
            return;
        }
        self.env_filter = value.to_string();
        cx.notify();
    }

    // @Description: 读取条目模式下每一行的内容（顺序即保存顺序）
    fn env_entry_values(&self, cx: &App) -> Vec<String> {
        self.env_entry_inputs
            .iter()
            .map(|input| input.read(cx).content().to_string())
            .collect()
    }

    /// 用给定内容重建条目输入框；每行一个输入实体，虚拟列表按需渲染。
    fn rebuild_env_entries(&mut self, values: Vec<String>, cx: &mut Context<Self>) {
        self.env_entry_inputs = values
            .into_iter()
            .map(|value| {
                cx.new(|cx| {
                    plain_input_state(cx)
                        .placeholder("一个目录 / 值，如 C:\\Tools\\bin")
                        .value(value)
                })
            })
            .collect();
        cx.notify();
    }

    // @Description: 切换「条目 / 文本」编辑模式，切换时把内容同步到另一侧
    fn set_env_entries_mode(
        &mut self,
        entries: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.env_entries_mode == entries {
            return;
        }
        if entries {
            let text = self.env_value_input.read(cx).content().to_string();
            let mut values = environment::split_value(&text);
            // 从空值切过来时给一行空白，省去再点「添加条目」
            if values.is_empty() {
                values.push(String::new());
            }
            self.env_entries_mode = true;
            self.rebuild_env_entries(values, cx);
        } else {
            let joined = environment::join_value(&self.env_entry_values(cx));
            self.env_value_input
                .update(cx, |input, cx| input.set_value(joined, window, cx));
            self.env_entries_mode = false;
            self.env_entry_inputs.clear();
            cx.notify();
        }
    }

    // @Description: 在末尾追加一个空条目，滚动到该行并聚焦，便于直接输入
    fn add_env_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut values = self.env_entry_values(cx);
        values.push(String::new());
        let last = values.len() - 1;
        self.rebuild_env_entries(values, cx);
        self.env_entry_scroll.scroll_to_item(last);
        if let Some(input) = self.env_entry_inputs.get(last).cloned() {
            let handle = input.read(cx).focus_handle(cx);
            window.defer(cx, move |window, _| window.focus(&handle));
        }
    }

    // @Description: 上移 / 下移某一条目（delta = -1 / +1）
    fn move_env_entry(&mut self, index: usize, delta: isize, cx: &mut Context<Self>) {
        let mut values = self.env_entry_values(cx);
        let Some(target) = index.checked_add_signed(delta) else {
            return;
        };
        if target >= values.len() {
            return;
        }
        values.swap(index, target);
        self.rebuild_env_entries(values, cx);
    }

    // @Description: 删除某一条目
    fn remove_env_entry(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut values = self.env_entry_values(cx);
        if index >= values.len() {
            return;
        }
        values.remove(index);
        self.rebuild_env_entries(values, cx);
    }

    // @Description: 清理空条目与重复条目（忽略大小写），保持原顺序
    fn dedupe_env_entries(&mut self, cx: &mut Context<Self>) {
        let values = self.env_entry_values(cx);
        let before = values.len();
        let mut seen: HashSet<String> = HashSet::new();
        let kept: Vec<String> = values
            .into_iter()
            .filter(|value| {
                let key = value.trim().to_ascii_lowercase();
                !key.is_empty() && seen.insert(key)
            })
            .collect();
        let removed = before.saturating_sub(kept.len());
        if removed == 0 {
            self.env_status = "没有空条目或重复条目".into();
            cx.notify();
            return;
        }
        self.rebuild_env_entries(kept, cx);
        self.env_status = format!("已清理 {removed} 个空 / 重复条目").into();
        cx.notify();
    }

    // @Description: 保存当前表单（改名 = 写入新名 + 删除旧名），后台执行
    fn save_env_var(&mut self, cx: &mut Context<Self>) {
        if self.env_busy {
            return;
        }
        let name = self.env_name_input.read(cx).content().trim().to_string();
        if let Err(e) = environment::validate_name(&name) {
            self.env_status = e.into();
            cx.notify();
            return;
        }
        let value = if self.env_entries_mode {
            let joined = environment::join_value(&self.env_entry_values(cx));
            if joined.is_empty() {
                self.env_status = "条目为空：如需清空变量请切换到「文本」模式".into();
                cx.notify();
                return;
            }
            joined
        } else {
            self.env_value_input.read(cx).content().to_string()
        };

        let scope = self.env_scope;
        let old_name = self.env_selected.clone();
        self.env_busy = true;
        self.env_status = "正在保存…".into();
        cx.notify();

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let task_name = name.clone();
                let task_value = value.clone();
                let task_old = old_name.clone();
                let result = cx
                    .background_spawn(async move {
                        environment::save(scope, task_old.as_deref(), &task_name, &task_value)
                    })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.finish_env_save(result, scope, old_name, name, value, cx)
                });
            }
        })
        .detach();
    }

    fn finish_env_save(
        &mut self,
        result: Result<String, String>,
        scope: EnvScope,
        old_name: Option<String>,
        name: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        self.env_busy = false;
        match result {
            Ok(message) => {
                // 改名时旧变量已被服务删除，本地列表同步替换
                if let Some(old) = old_name.as_deref() {
                    if !old.eq_ignore_ascii_case(&name) {
                        self.env_snapshot.remove(scope, old);
                    }
                }
                self.env_snapshot.upsert(
                    scope,
                    EnvVar {
                        expand: value.contains('%'),
                        name: name.clone(),
                        value,
                    },
                );
                self.env_selected = Some(name);
                self.env_status = message.into();
            }
            Err(e) => self.env_status = format!("保存失败：{e}").into(),
        }
        cx.notify();
    }

    // @Description: 删除当前选中的变量，后台执行
    fn delete_env_var(&mut self, cx: &mut Context<Self>) {
        if self.env_busy {
            return;
        }
        let Some(name) = self.env_selected.clone() else {
            self.env_status = "请先选择要删除的变量".into();
            cx.notify();
            return;
        };

        let scope = self.env_scope;
        self.env_busy = true;
        self.env_status = "正在删除…".into();
        cx.notify();

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let task_name = name.clone();
                let result = cx
                    .background_spawn(async move { environment::delete(scope, &task_name) })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.finish_env_delete(result, scope, name, cx)
                });
            }
        })
        .detach();
    }

    fn finish_env_delete(
        &mut self,
        result: Result<String, String>,
        scope: EnvScope,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.env_busy = false;
        match result {
            Ok(message) => {
                self.env_snapshot.remove(scope, &name);
                self.env_selected = None;
                self.reset_env_form(cx);
                self.env_status = message.into();
            }
            Err(e) => self.env_status = format!("删除失败：{e}").into(),
        }
        cx.notify();
    }

    /// 状态文字颜色：失败时用警示色。
    fn env_status_color(&self, theme: &Theme) -> Hsla {
        if self.env_status.starts_with("读取失败")
            || self.env_status.starts_with("保存失败")
            || self.env_status.starts_with("删除失败")
        {
            theme.tokens.destructive
        } else {
            theme.tokens.muted_foreground
        }
    }

    /// 变量值编辑器：条目模式（PATH 等多值变量）与文本模式可切换。
    fn env_value_editor(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_entries = cx.entity();
        let this_text = cx.entity();
        let this_add = cx.entity();
        let this_dedupe = cx.entity();

        let mode_tabs = div()
            .flex()
            .gap_1()
            .child(
                Button::new("env-mode-entries", "条目")
                    .variant(if self.env_entries_mode {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .disabled(self.env_busy)
                    .on_click(move |_event, window, cx| {
                        this_entries.update(cx, |this, cx| {
                            this.set_env_entries_mode(true, window, cx)
                        });
                    }),
            )
            .child(
                Button::new("env-mode-text", "文本")
                    .variant(if self.env_entries_mode {
                        ButtonVariant::Ghost
                    } else {
                        ButtonVariant::Secondary
                    })
                    .size(ButtonSize::Sm)
                    .disabled(self.env_busy)
                    .on_click(move |_event, window, cx| {
                        this_text.update(cx, |this, cx| {
                            this.set_env_entries_mode(false, window, cx)
                        });
                    }),
            );

        let mut body = div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("变量值"),
                    )
                    .child(mode_tabs),
            );

        if self.env_entries_mode {
            let count = self.env_entry_inputs.len();
            body = body
                .child(self.env_entries_list(cx, theme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("env-entry-add", "添加条目")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .icon("plus")
                                .disabled(self.env_busy)
                                .on_click(move |_event, window, cx| {
                                    this_add
                                        .update(cx, |this, cx| this.add_env_entry(window, cx));
                                }),
                        )
                        .child(
                            Button::new("env-entry-dedupe", "去重")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .disabled(self.env_busy || count < 2)
                                .on_click(move |_event, _window, cx| {
                                    this_dedupe
                                        .update(cx, |this, cx| this.dedupe_env_entries(cx));
                                }),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .child(format!("共 {count} 条，按顺序用 ; 拼接")),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child("每行一个值，可用「上移 / 下移」调整顺序；「去重」会清掉空行与重复项。"),
                );
        } else {
            body = body.child(
                Textarea::new(&self.env_value_input)
                    .rows(10)
                    .auto_grow(false)
                    .w_full(),
            );
        }

        body.into_any_element()
    }

    /// 条目列表：固定行高的虚拟列表，只渲染可见行。
    fn env_entries_list(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let count = self.env_entry_inputs.len();
        if count == 0 {
            return div()
                .h(px(72.))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .border_1()
                .border_color(theme.tokens.border)
                .text_xs()
                .text_color(theme.tokens.muted_foreground)
                .child("暂无条目，点击下方「添加条目」开始")
                .into_any_element();
        }

        let inputs = self.env_entry_inputs.clone();
        let busy = self.env_busy;
        let this_up = cx.entity();
        let this_down = cx.entity();
        let this_delete = cx.entity();
        let row_extent = px(ENV_ENTRY_ROW);

        let list = vlist_uniform(
            "env-entry-list",
            count,
            row_extent,
            move |visible, _window, app| {
                let theme = use_theme(app);
                visible
                    .map(|index| {
                        let input = inputs[index].clone();
                        let first = index == 0;
                        let last = index + 1 == inputs.len();
                        let this_up = this_up.clone();
                        let this_down = this_down.clone();
                        let this_delete = this_delete.clone();
                        div()
                            .id(format!("env-entry-row-{index}"))
                            .h(row_extent)
                            .w_full()
                            .px_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(20.))
                                    .flex_none()
                                    .text_xs()
                                    .text_color(theme.tokens.muted_foreground)
                                    .child(format!("{}", index + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&input).size(InputSize::Sm).w_full()),
                            )
                            .child(
                                Button::new(format!("env-entry-up-{index}"), "上移")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Sm)
                                    .disabled(first)
                                    .on_click(move |_event, _window, cx| {
                                        this_up.update(cx, |this, cx| {
                                            this.move_env_entry(index, -1, cx)
                                        });
                                    }),
                            )
                            .child(
                                Button::new(format!("env-entry-down-{index}"), "下移")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Sm)
                                    .disabled(last)
                                    .on_click(move |_event, _window, cx| {
                                        this_down.update(cx, |this, cx| {
                                            this.move_env_entry(index, 1, cx)
                                        });
                                    }),
                            )
                            .child(
                                Button::new(format!("env-entry-delete-{index}"), "")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Icon)
                                    .icon("trash")
                                    .disabled(busy)
                                    .on_click(move |_event, _window, cx| {
                                        this_delete.update(cx, |this, cx| {
                                            this.remove_env_entry(index, cx)
                                        });
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect::<Vec<AnyElement>>()
            },
        )
        .track_scroll(&self.env_entry_scroll)
        .overscan(4);

        let visible_rows = count.min(ENV_ENTRY_MAX_VISIBLE) as f32;
        div()
            .w_full()
            .h(px(visible_rows * ENV_ENTRY_ROW + 8.0))
            .p(px(4.))
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.background)
            .child(list)
            .into_any_element()
    }

    // @Description: 中栏环境变量管理页：左列表（作用域 / 筛选）+ 右编辑表单
    pub(crate) fn env_vars_panel(
        &self,
        cx: &mut Context<Self>,
        theme: &Theme,
    ) -> AnyElement {
        let this_refresh = cx.entity();
        let this_new = cx.entity();
        let this_save = cx.entity();
        let this_delete = cx.entity();
        let this_filter = cx.entity();

        // ---- 作用域切换 ----
        let scope_tabs = {
            let mut row = div().flex().w_full().gap_1().flex_none();
            for scope in EnvScope::ALL {
                let this = cx.entity();
                let selected = self.env_scope == scope;
                row = row.child(
                    Button::new(
                        match scope {
                            EnvScope::User => "env-scope-user",
                            EnvScope::System => "env-scope-system",
                        },
                        scope.label(),
                    )
                    .variant(if selected {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .flex_1()
                    .justify_center()
                    .disabled(self.env_busy)
                    .on_click(move |_event, _window, cx| {
                        this.update(cx, |this, cx| this.set_env_scope(scope, cx));
                    }),
                );
            }
            row
        };

        // ---- 列表 ----
        let needle = self.env_filter.trim().to_ascii_lowercase();
        let vars = self.env_snapshot.vars(self.env_scope);
        let total = vars.len();
        let mut rows: Vec<AnyElement> = Vec::new();
        for var in vars {
            if !needle.is_empty() && !var.name.to_ascii_lowercase().contains(&needle) {
                continue;
            }
            let name = var.name.clone();
            let selected = self.env_selected.as_deref() == Some(name.as_str());
            let preview = preview_text(var);
            let expand = var.expand;
            let this_select = cx.entity();
            let select_name = name.clone();

            // 名称行：长名称截断，含 %VAR% 引用的变量在右侧标一个提示
            let mut name_row = div()
                .w_full()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(theme.tokens.foreground)
                        .text_ellipsis()
                        .child(name.clone()),
                );
            if expand {
                name_row = name_row.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.tokens.ring)
                        .child("%VAR%"),
                );
            }

            rows.push(
                div()
                    .id(format!("env-var-row-{name}"))
                    .flex_none()
                    .h(px(46.))
                    .px_2()
                    .py_1()
                    .mb_1()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(1.))
                    .rounded_md()
                    .border_1()
                    .border_color(if selected {
                        theme.tokens.ring
                    } else {
                        theme.tokens.border
                    })
                    .bg(if selected {
                        theme.tokens.accent
                    } else {
                        theme.tokens.background
                    })
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                        this_select.update(cx, |this, cx| {
                            this.select_env_var(&select_name, window, cx)
                        });
                    })
                    .child(name_row)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .text_ellipsis()
                            .child(preview),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .px_2()
                    .py_4()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child(if self.env_busy {
                        "正在读取…"
                    } else if total == 0 {
                        "暂无环境变量"
                    } else {
                        "没有匹配的变量"
                    })
                    .into_any_element(),
            );
        }

        let list = div()
            .flex_none()
            .w(px(272.))
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .child(
                div()
                    .flex_none()
                    .h(px(44.))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("环境变量"),
                    )
                    .child(
                        Button::new("env-refresh", "刷新")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .disabled(self.env_busy)
                            .on_click(move |_event, _window, cx| {
                                this_refresh.update(cx, |this, cx| this.reload_env_vars(cx));
                            }),
                    ),
            )
            .child(div().flex_none().px_2().pb_2().child(scope_tabs))
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .pb_2()
                    .child(
                        Input::new(&self.env_filter_input)
                            .size(InputSize::Sm)
                            .w_full()
                            .prefix(
                                Icon::new("search")
                                    .size(px(13.))
                                    .color(theme.tokens.muted_foreground),
                            )
                            .on_change(move |value, cx| {
                                this_filter.update(cx, |this, cx| {
                                    this.apply_env_filter(&value, cx)
                                });
                            }),
                    ),
            )
            .child(
                div()
                    .id("env-var-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child(format!("{}（共 {total} 项）", self.env_scope.label())),
            );

        // ---- 编辑表单 ----
        let selected_label = self
            .env_selected
            .as_ref()
            .map(|name| format!("正在编辑「{name}」"))
            .unwrap_or_else(|| "新建变量".to_string());

        let form = div()
            .id("env-form-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("环境变量管理（经高权限服务写入注册表）"),
                    )
                    .child(
                        div()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.tokens.border)
                            .bg(theme.tokens.card)
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child(selected_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child(self.env_scope.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .w_full()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child("变量名"),
                                    )
                                    .child(
                                        Input::new(&self.env_name_input)
                                            .size(InputSize::Sm)
                                            .w_full(),
                                    ),
                            )
                            .child(self.env_value_editor(cx, theme))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.tokens.muted_foreground)
                                    .child("值中可用 %其它变量% 引用；Path 等多值变量可切到「条目」逐项排序；关键变量允许修改，但不允许删除或改名。"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new(
                                    "env-save",
                                    if self.env_busy { "处理中…" } else { "保存" },
                                )
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .disabled(self.env_busy)
                                .on_click(move |_event, _window, cx| {
                                    this_save.update(cx, |this, cx| this.save_env_var(cx));
                                }),
                            )
                            .child(
                                Button::new("env-delete", "删除")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Sm)
                                    .disabled(self.env_busy || self.env_selected.is_none())
                                    .on_click(move |_event, _window, cx| {
                                        this_delete.update(cx, |this, cx| this.delete_env_var(cx));
                                    }),
                            )
                            .child(
                                Button::new("env-new", "新建")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Sm)
                                    .disabled(self.env_busy)
                                    .on_click(move |_event, _window, cx| {
                                        this_new.update(cx, |this, cx| this.begin_new_env_var(cx));
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(self.env_status_color(theme))
                            .child(self.env_status.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("提示：修改后新启动的程序立即生效；已运行的程序需要重启才能读到新值。"),
                    ),
            );

        div()
            .flex()
            .size_full()
            .bg(theme.tokens.background)
            .child(list)
            .child(form)
            .into_any_element()
    }
}

/// 列表里的值摘要：单行 + 截断，避免长 PATH 把行撑开。
fn preview_text(var: &EnvVar) -> String {
    let value = var.preview();
    if value.trim().is_empty() {
        return "（空值）".to_string();
    }
    if value.chars().count() > 120 {
        let mut text: String = value.chars().take(120).collect();
        text.push('…');
        text
    } else {
        value
    }
}
