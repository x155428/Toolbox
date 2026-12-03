//! 中栏「Host 编辑」页：hosts 映射条目的增删改。
//!
//! hosts 位于 `%SystemRoot%\System32\drivers\etc\hosts`，普通用户只有读权限，
//! 写入必须提权。因此这里的职责只有「操作入口」：
//! - 读取 / 保存都通过 `service_client` 发给 `ToolboxService` 执行；
//! - 本页只负责解析结果、呈现与表单校验。
//!
//! 提供两种编辑方式：结构化条目列表（默认）与原始文本，可随时切换。

use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::input::{Input, InputSize};
use fc_ui::components::textarea::Textarea;
use fc_ui::components::textarea_state::TextareaState;
use fc_ui::gpui_ext::*;
use fc_ui::theme::Theme;
use gpui::prelude::FluentBuilder as _;
use gpui::*;

use crate::app::*;
use crate::app::ui_state::{HostEditMode, HostRow};
use crate::logging;

impl ToolboxApp {
    // @Description: 打开 Host 编辑页
    pub(crate) fn open_host_edit(&mut self, cx: &mut Context<Self>) {
        self.switch_center_view(CenterView::HostEdit, cx);
        // 首次进入才加载，避免每次切换都打服务
        if self.host_entries.is_empty() && !self.host_busy {
            self.reload_hosts(cx);
        }
    }

    // @Description: 从服务读取 hosts 文件并解析
    pub(crate) fn reload_hosts(&mut self, cx: &mut Context<Self>) {
        if self.host_busy {
            return;
        }
        self.host_busy = true;
        self.host_status = "正在读取 hosts…".into();
        cx.notify();

        // 与「环境变量」页保持一致：阻塞式管道调用放进 background_spawn，
        // 结果回主线程后再刷新界面。
        cx.spawn(|this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_spawn(async { crate::service_client::read_hosts() })
                    .await;
                let _ = this.update(&mut cx, |this, cx| this.finish_hosts_load(result, cx));
            }
        })
        .detach();
    }

    fn finish_hosts_load(
        &mut self,
        result: Result<crate::service_client::HostsSnapshot, crate::service_client::ServiceError>,
        cx: &mut Context<Self>,
    ) {
        self.host_busy = false;
        match result {
            Ok(snapshot) => {
                self.host_path = snapshot.path;
                self.host_text = snapshot.text.clone();
                self.host_entries = parse_hosts_text(&snapshot.text);
                self.host_selected = None;
                let count = self.host_entries.iter().filter(|row| row.is_entry()).count();
                self.host_status = format!("已加载 {count} 条映射").into();
            }
            Err(crate::service_client::ServiceError::Unavailable) => {
                self.host_status = "服务不可用：请先安装并启动 ToolboxService".into();
                logging::warn("hosts", "service unavailable");
            }
            Err(crate::service_client::ServiceError::Failed(e)) => {
                self.host_status = format!("读取失败：{e}").into();
                logging::warn("hosts", format!("读取失败: {e}"));
            }
        }
        cx.notify();
    }

    // @Description: 保存 hosts（经服务写盘）
    pub(crate) fn save_hosts(&mut self, cx: &mut Context<Self>) {
        if self.host_busy {
            return;
        }
        // 按当前模式取内容：文本模式直接用编辑框，列表模式由条目渲染
        let text = match self.host_mode {
            HostEditMode::Text => self.host_text_input.read(cx).content().to_string(),
            HostEditMode::List => render_hosts_text(&self.host_entries),
        };
        if let Err(e) = validate_hosts_text(&text) {
            self.host_status = format!("内容有误：{e}").into();
            cx.notify();
            return;
        }

        self.host_busy = true;
        self.host_status = "正在保存…".into();
        cx.notify();

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_spawn(async move { crate::service_client::write_hosts(&text) })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.host_busy = false;
                    match result {
                        Ok(message) => {
                            this.host_status = message.into();
                            this.set_status_left("hosts 已保存", cx);
                            // 保存后重新读一遍，让两种模式都反映磁盘真实内容
                            this.reload_hosts(cx);
                        }
                        Err(crate::service_client::ServiceError::Unavailable) => {
                            this.host_status =
                                "服务不可用：请先安装并启动 ToolboxService".into();
                        }
                        Err(crate::service_client::ServiceError::Failed(e)) => {
                            this.host_status = format!("保存失败：{e}").into();
                            logging::warn("hosts", format!("保存失败: {e}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // @Description: 切换编辑模式，两种模式之间同步内容
    pub(crate) fn switch_host_mode(
        &mut self,
        mode: HostEditMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.host_mode == mode {
            return;
        }
        // 切到文本模式：把列表渲染成文本带过去
        if mode == HostEditMode::Text && self.host_mode == HostEditMode::List {
            let text = render_hosts_text(&self.host_entries);
            self.host_text_input
                .update(cx, |state, cx| state.set_value(text, window, cx));
        }        // 切到列表模式：把文本重新解析成条目
        if mode == HostEditMode::List && self.host_mode == HostEditMode::Text {
            let text = self.host_text_input.read(cx).content().to_string();
            match validate_hosts_text(&text) {
                Ok(()) => {
                    self.host_entries = parse_hosts_text(&text);
                    self.host_selected = None;
                    self.host_status = "已从文本同步".into();
                }
                Err(e) => {
                    // 文本有误时不切换，避免把坏内容带进列表
                    self.host_status = format!("文本有误，无法切换到列表：{e}").into();
                    cx.notify();
                    return;
                }
            }
        }
        self.host_mode = mode;
        cx.notify();
    }

    // @Description: 选中列表中的一条
    pub(crate) fn select_host_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.host_entries.get(index) else {
            return;
        };
        if !row.is_entry() {
            // 结构行（空行 / 注释）只选中，不回填表单
            self.host_selected = Some(index);
            cx.notify();
            return;
        }
        let (ip, names, comment) = (row.ip.clone(), row.names.join(" "), row.comment.clone());
        self.host_selected = Some(index);
        self.host_ip_input
            .update(cx, |state, cx| state.set_value(ip, window, cx));
        self.host_names_input
            .update(cx, |state, cx| state.set_value(names, window, cx));
        self.host_comment_input
            .update(cx, |state, cx| state.set_value(comment, window, cx));
        cx.notify();
    }

    // @Description: 清空表单（准备新增）
    pub(crate) fn reset_host_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host_selected = None;
        for input in [&self.host_ip_input, &self.host_names_input, &self.host_comment_input] {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    // @Description: 用表单内容新增或更新条目
    pub(crate) fn apply_host_form(&mut self, cx: &mut Context<Self>) {
        let ip = self.host_ip_input.read(cx).content().trim().to_string();
        let names_text = self.host_names_input.read(cx).content().trim().to_string();
        let comment = self.host_comment_input.read(cx).content().trim().to_string();

        if let Err(e) = validate_host_ip(&ip) {
            self.host_status = e.into();
            cx.notify();
            return;
        }
        let names: Vec<String> = names_text.split_whitespace().map(|s| s.to_string()).collect();
        if names.is_empty() {
            self.host_status = "请至少填写一个主机名".into();
            cx.notify();
            return;
        }
        for name in &names {
            if let Err(e) = validate_host_name(name) {
                self.host_status = e.into();
                cx.notify();
                return;
            }
        }

        match self.host_selected {
            // 更新现有条目
            Some(index) if self.host_entries.get(index).is_some_and(|row| row.is_entry()) => {
                let disabled = self.host_entries[index].disabled;
                let row = &mut self.host_entries[index];
                row.ip = ip;
                row.names = names;
                row.comment = comment;
                row.disabled = disabled;
                self.host_status = "已更新条目，记得保存".into();
            }
            // 新增条目
            _ => {
                self.host_entries.push(HostRow {
                    ip,
                    names,
                    comment,
                    disabled: false,
                    raw: String::new(),
                });
                self.host_status = "已新增条目，记得保存".into();
            }
        }
        self.host_selected = None;
        cx.notify();
    }

    // @Description: 删除选中的条目（只删结构化行，不删注释与空行）
    pub(crate) fn delete_host_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.host_entries.len() {
            return;
        }
        if !self.host_entries[index].is_entry() {
            self.host_status = "空行与注释行不可删除".into();
            cx.notify();
            return;
        }
        self.host_entries.remove(index);
        self.host_selected = None;
        self.host_status = "已删除条目，记得保存".into();
        cx.notify();
    }

    // @Description: 切换条目的启用 / 注释状态
    pub(crate) fn toggle_host_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.host_entries.get_mut(index) else {
            return;
        };
        if !row.is_entry() {
            return;
        }
        row.disabled = !row.disabled;
        cx.notify();
    }

    // @Description: Host 编辑页
    pub(crate) fn host_edit_panel(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        // 页面首次渲染时补一次加载：`open_host_edit` 只覆盖「点按钮进入」的路径，
        // 若程序重启后直接恢复到本页（或从其它入口切过来），这里保证数据会被读出来。
        if self.host_status == "未加载" && !self.host_busy {
            let this = cx.entity();
            cx.defer(move |cx| {
                this.update(cx, |this, cx| {
                    if !this.host_busy && this.host_status == "未加载" {
                        this.reload_hosts(cx);
                    }
                });
            });
        }
        let header = self.host_edit_header(cx, theme);
        let body = match self.host_mode {
            HostEditMode::List => self.host_list_body(cx, theme),
            HostEditMode::Text => self.host_text_body(cx, theme),
        };

        div()
            .id("host-edit-scroll")
            .size_full()
            .bg(theme.tokens.background)
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .child(header)
            // body 需要 flex_1 + min_h_0 才能把剩余高度传给子级滚动区
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    // @Description: 页头：标题 + 路径 + 模式切换 + 操作按钮
    fn host_edit_header(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_list = cx.entity();
        let this_text = cx.entity();
        let this_reload = cx.entity();
        let this_save = cx.entity();

        let mode_button = |mode: HostEditMode, id: &'static str, label: &'static str| {
            let active = self.host_mode == mode;
            Button::new(id, label)
                .variant(if active {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Ghost
                })
                .size(ButtonSize::Sm)
                .disabled(active || self.host_busy)
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Host 编辑"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.tokens.muted_foreground)
                                    .text_ellipsis()
                                    .child(if self.host_path.is_empty() {
                                        "读取中…".to_string()
                                    } else {
                                        self.host_path.clone()
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(
                                        mode_button(HostEditMode::List, "host-mode-list", "条目")
                                            .on_click(move |_event, window, cx| {
                                                this_list.update(cx, |this, cx| {
                                                    this.switch_host_mode(
                                                        HostEditMode::List,
                                                        window,
                                                        cx,
                                                    )
                                                });
                                            }),
                                    )
                                    .child(
                                        mode_button(HostEditMode::Text, "host-mode-text", "文本")
                                            .on_click(move |_event, window, cx| {
                                                this_text.update(cx, |this, cx| {
                                                    this.switch_host_mode(
                                                        HostEditMode::Text,
                                                        window,
                                                        cx,
                                                    )
                                                });
                                            }),
                                    ),
                            )
                            .child(
                                Button::new("host-reload", "重新读取")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Sm)
                                    .disabled(self.host_busy)
                                    .on_click(move |_event, _window, cx| {
                                        this_reload
                                            .update(cx, |this, cx| this.reload_hosts(cx));
                                    }),
                            )
                            .child(
                                Button::new("host-save", "保存")
                                    .variant(ButtonVariant::Default)
                                    .size(ButtonSize::Sm)
                                    .disabled(self.host_busy)
                                    .on_click(move |_event, _window, cx| {
                                        this_save.update(cx, |this, cx| this.save_hosts(cx));
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(Self::host_status_color(&self.host_status, theme))
                    .child(self.host_status.clone()),
            )
            .into_any_element()
    }

    fn host_status_color(status: &str, theme: &Theme) -> Hsla {
        if status.contains("失败")
            || status.contains("不可用")
            || status.contains("有误")
            || status.contains("请")
        {
            theme.tokens.destructive
        } else if status.contains("记得保存") || status.contains("已") {
            theme.tokens.ring
        } else {
            theme.tokens.muted_foreground
        }
    }

    // @Description: 条目模式：左侧列表 + 右侧表单
    fn host_list_body(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        let indices: Vec<usize> = (0..self.host_entries.len()).collect();

        if indices.is_empty() {
            rows.push(
                div()
                    .p_4()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child(if self.host_busy {
                        "加载中…"
                    } else {
                        "hosts 为空，可在右侧新增映射"
                    })
                    .into_any_element(),
            );
        }

        for index in indices {
            let Some(row) = self.host_entries.get(index) else {
                continue;
            };
            let selected = self.host_selected == Some(index);
            let is_entry = row.is_entry();
            let disabled = row.disabled;
            let ip = row.ip.clone();
            let names = row.display_names();
            let line_no = index + 1;
            let this_select = cx.entity();
            let this_toggle = cx.entity();
            let this_delete = cx.entity();

            let mut item = div()
                .id(("host-row", index))
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .h(px(38.))
                .px_2()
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
                .when(is_entry, |item| item.cursor_pointer())
                .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                    this_select.update(cx, |this, cx| this.select_host_row(index, window, cx));
                })
                .child(
                    div()
                        .flex_none()
                        .w(px(28.))
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(format!("{line_no}")),
                );

            if is_entry {
                item = item
                    .child(
                        div()
                            .flex_none()
                            .w(px(130.))
                            .text_xs()
                            .text_color(if disabled {
                                theme.tokens.muted_foreground
                            } else {
                                theme.tokens.foreground
                            })
                            .text_ellipsis()
                            .child(ip),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if disabled {
                                theme.tokens.muted_foreground
                            } else {
                                theme.tokens.foreground
                            })
                            .text_ellipsis()
                            .child(names),
                    )
                    .child(
                        Button::new(("host-toggle", index), if disabled { "启用" } else { "禁用" })
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .on_click(move |_event, _window, cx| {
                                this_toggle
                                    .update(cx, |this, cx| this.toggle_host_row(index, cx));
                            }),
                    )
                    .child(
                        Button::new(("host-delete", index), "删除")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .icon("trash")
                            .on_click(move |_event, _window, cx| {
                                this_delete
                                    .update(cx, |this, cx| this.delete_host_row(index, cx));
                            }),
                    );
            } else {
                // 空行 / 纯注释行：只展示，不可编辑
                let text = if row.raw.trim().is_empty() {
                    "（空行）".to_string()
                } else {
                    row.raw.clone()
                };
                item = item.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .text_ellipsis()
                        .child(text),
                );
            }
            rows.push(item.into_any_element());
        }

        // 滚动容器直接容纳行元素：中间再包一层 div 会让内容高度塌陷，
        // 容器拿不到真实滚动范围，表现为滚不动。
        let list = div()
            .id("host-row-list-scroll")
            .flex_1()
            .min_h_0()
            .px_1()
            .overflow_y_scroll()
            .children(rows);

        let editor = self.host_form(cx, theme);

        div()
            .flex()
            .gap_3()
            .flex_1()
            .min_h_0()
            .child(
                // 这层必须是 flex 列容器：否则内部 `flex_1` 的滚动区拿不到
                // 受限高度，会被内容撑开，表现为列表无法上下滚动。
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.tokens.border)
                    .bg(theme.tokens.card)
                    .p_2()
                    .child(list),
            )
            .child(editor)
            .into_any_element()
    }

    // @Description: 右侧新增 / 编辑表单
    fn host_form(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_apply = cx.entity();
        let this_reset = cx.entity();
        let editing = self
            .host_selected
            .and_then(|index| self.host_entries.get(index))
            .is_some_and(|row| row.is_entry());

        let field = |label: &str, input: &Entity<InputState>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(label.to_string()),
                )
                .child(Input::new(input).size(InputSize::Sm).w_full())
        };

        div()
            .flex_none()
            .w(px(300.))
            .flex()
            .flex_col()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .p_3()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if editing { "编辑条目" } else { "新增条目" }),
            )
            .child(field("IP 地址", &self.host_ip_input))
            .child(field("主机名（空格分隔多个）", &self.host_names_input))
            .child(field("备注（可选）", &self.host_comment_input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("host-apply", if editing { "更新" } else { "新增" })
                            .variant(ButtonVariant::Default)
                            .size(ButtonSize::Sm)
                            .disabled(self.host_busy)
                            .on_click(move |_event, _window, cx| {
                                this_apply.update(cx, |this, cx| this.apply_host_form(cx));
                            }),
                    )
                    .child(
                        Button::new("host-reset", "清空")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .on_click(move |_event, window, cx| {
                                this_reset.update(cx, |this, cx| this.reset_host_form(window, cx));
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("修改会先停留在界面上，点右上角「保存」才写入 hosts 文件。"),
            )
            .into_any_element()
    }

    // @Description: 文本模式：原始文本编辑
    fn host_text_body(&self, _cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                // flex_1 + min_h_0：让 Textarea 吃掉剩余高度并内部滚动，
                // 而不是把整个页面撑高。
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.tokens.border)
                    .bg(theme.tokens.card)
                    .p_2()
                    .child(
                        // Textarea 内部按宽度做软换行，长行不会横向溢出，
                        // 视觉上与 hosts 原文件的阅读方式一致。
                        Textarea::new(&self.host_text_input)
                            .auto_grow(false)
                            .rows(18)
                            .w_full()
                            .h_full(),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("直接编辑 hosts 全文；保存前会做基本格式检查。"),
            )
            .into_any_element()
    }
}

// =============================== 解析与校验 ===============================

// @Description: 把 hosts 文本解析为行列表（保留空行与注释的原样内容）
///
/// 判定规则：
/// - `#` 开头的行是注释；其中若 `#` 之后仍是一条 `ip name...`，
///   标记为 `disabled` 的映射（可重新启用），否则是普通注释。
/// - 不以 `#` 开头且至少有两个字段的行一律算映射条目，**即使 IP 写错**
///   —— 这样格式错误的行会进入校验并报错，而不是被静默当成注释丢掉。
/// - 其余（空行、单字段行）按结构行原样保留。
pub(crate) fn parse_hosts_text(text: &str) -> Vec<HostRow> {
    text.lines()
        .map(|line| {
            let raw = line.trim_end_matches('\r').to_string();
            let trimmed = line.trim_start();
            let (hashed, body) = match trimmed.strip_prefix('#') {
                Some(rest) => (true, rest),
                None => (false, trimmed),
            };
            let (content, comment) = match body.find('#') {
                Some(pos) => (&body[..pos], body[pos + 1..].trim().to_string()),
                None => (body, String::new()),
            };
            let fields: Vec<&str> = content.split_whitespace().collect();

            // 注释行：只有 `#` 之后是合法 `ip name...` 才当作被禁用的映射
            if hashed {
                let is_disabled_mapping =
                    fields.len() >= 2 && fields[0].parse::<std::net::IpAddr>().is_ok();
                if !is_disabled_mapping {
                    return HostRow {
                        ip: String::new(),
                        names: Vec::new(),
                        comment: String::new(),
                        disabled: true,
                        raw,
                    };
                }
                return HostRow {
                    ip: fields[0].to_string(),
                    names: fields[1..].iter().map(|s| s.to_string()).collect(),
                    comment,
                    disabled: true,
                    raw,
                };
            }

            // 非注释行：字段不足视为结构行（空行等）
            if fields.len() < 2 {
                return HostRow {
                    ip: String::new(),
                    names: Vec::new(),
                    comment: String::new(),
                    disabled: false,
                    raw,
                };
            }

            // 非注释且有多个字段：无论 IP 是否合法都作为条目，交给校验去报错
            HostRow {
                ip: fields[0].to_string(),
                names: fields[1..].iter().map(|s| s.to_string()).collect(),
                comment,
                disabled: false,
                raw,
            }
        })
        .collect()
}

// @Description: 把行列表渲染回 hosts 文本
pub(crate) fn render_hosts_text(rows: &[HostRow]) -> String {
    let mut text = String::new();
    for row in rows {
        if row.is_entry() {
            text.push_str(&row.to_line());
        } else {
            text.push_str(&row.raw);
        }
        text.push_str("\r\n");
    }
    text
}

// @Description: 校验 IP：接受 IPv4 / IPv6 字面量
pub(crate) fn validate_host_ip(ip: &str) -> Result<(), String> {
    if ip.trim().is_empty() {
        return Err("请填写 IP 地址".into());
    }
    if ip.parse::<std::net::IpAddr>().is_err() {
        return Err(format!("IP 地址不合法：{ip}"));
    }
    Ok(())
}

// @Description: 校验主机名：不允许空白与明显非法字符
pub(crate) fn validate_host_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("主机名不能为空".into());
    }
    if name.contains('#') || name.contains(char::is_whitespace) {
        return Err(format!("主机名不能包含空格或 #：{name}"));
    }
    Ok(())
}

// @Description: 保存前的整体校验：逐行检查映射条目的 IP 与主机名
pub(crate) fn validate_hosts_text(text: &str) -> Result<(), String> {
    for (index, row) in parse_hosts_text(text).iter().enumerate() {
        if !row.is_entry() {
            continue;
        }
        let line = index + 1;
        if let Err(e) = validate_host_ip(&row.ip) {
            return Err(format!("第 {line} 行：{e}"));
        }
        for name in &row.names {
            if let Err(e) = validate_host_name(name) {
                return Err(format!("第 {line} 行：{e}"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;

    #[test]
    fn parses_entries_and_structure() {
        let rows = parse_hosts_text("# 说明\n\n127.0.0.1 localhost\n");
        assert_eq!(rows.len(), 3);
        assert!(!rows[0].is_entry());
        assert!(!rows[1].is_entry());
        assert!(rows[2].is_entry());
        assert_eq!(rows[2].names, vec!["localhost"]);
    }

    #[test]
    fn renders_entries_and_keeps_structure() {
        let rows = vec![
            HostRow {
                ip: String::new(),
                names: Vec::new(),
                comment: String::new(),
                disabled: true,
                raw: "# 说明".into(),
            },
            HostRow {
                ip: "127.0.0.1".into(),
                names: vec!["a.com".into()],
                comment: "备注".into(),
                disabled: false,
                raw: String::new(),
            },
        ];
        let text = render_hosts_text(&rows);
        assert!(text.contains("# 说明"));
        assert!(text.contains("127.0.0.1 a.com  # 备注"));
    }

    #[test]
    fn round_trip_between_modes_is_stable() {
        let text = "127.0.0.1 localhost\r\n::1 localhost\r\n";
        let rows = parse_hosts_text(text);
        let again = parse_hosts_text(&render_hosts_text(&rows));
        assert_eq!(rows.len(), again.len());
        assert_eq!(again[0].ip, "127.0.0.1");
        assert_eq!(again[1].ip, "::1");
    }

    #[test]
    fn validates_ips() {
        assert!(validate_host_ip("127.0.0.1").is_ok());
        assert!(validate_host_ip("::1").is_ok());
        assert!(validate_host_ip("10.0.0.300").is_err());
        assert!(validate_host_ip("not-an-ip").is_err());
        assert!(validate_host_ip("").is_err());
    }

    #[test]
    fn validates_names() {
        assert!(validate_host_name("example.com").is_ok());
        assert!(validate_host_name("").is_err());
        assert!(validate_host_name("bad name").is_err());
        assert!(validate_host_name("bad#name").is_err());
    }

    #[test]
    fn rejects_bad_line_with_line_number() {
        let err = validate_hosts_text("127.0.0.1 good.com\n999.1.1.1 bad.com\n")
            .expect_err("非法 IP 应报错");
        assert!(err.contains("第 2 行"), "{err}");
    }

    #[test]
    fn accepts_valid_text() {
        let text = "# 头部注释\n127.0.0.1 localhost\n::1 localhost\n10.0.0.1 a.com b.com # 备注\n";
        assert!(validate_hosts_text(text).is_ok());
    }

    #[test]
    fn disabled_entry_renders_with_prefix() {
        let row = HostRow {
            ip: "10.0.0.1".into(),
            names: vec!["a.com".into()],
            comment: String::new(),
            disabled: true,
            raw: String::new(),
        };
        assert!(row.to_line().starts_with('#'));
    }
}
