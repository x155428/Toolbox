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
    // @Description: 中栏配置面板：分常规 / 热键 / 提醒 / 日志 / 搜索 / 依赖六个板块，
    //               配置项名称左对齐、控件右对齐，内容超出时可上下滚动
    // @param cx 视图上下文
    // @param theme 主题
    // @return 配置面板元素
    pub(crate) fn config_center_panel(
        &self,
        cx: &mut Context<Self>,
        theme: &Theme,
    ) -> AnyElement {
        let this_slider = cx.entity();
        let this_auto_start = cx.entity();
        let this_hotkey_record = cx.entity();
        let this_hotkey_record_click = this_hotkey_record.clone();
        let this_hotkey_confirm = cx.entity();
        let this_everything_path = cx.entity();
        let this_everything_max = cx.entity();
        let this_everything_reload = cx.entity();
        let this_sqlite_path = cx.entity();

        // ---- 常规板块 ----
        let general_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("常规"),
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
                    .gap_4()
                    // 透明度：名称左对齐，百分比右对齐，滑块独占一行
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .w_full()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(theme.tokens.foreground)
                                            .child("透明度"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child(format!("{:.0}%", self.opacity * 100.0)),
                                    ),
                            )
                            .child(
                                Slider::new(self.slider_state.clone())
                                    .w_full()
                                    .on_change(move |value, _window, cx| {
                                        let this = this_slider.clone();
                                        this.update(cx, |this, cx| {
                                            this.apply_opacity(value, cx);
                                        });
                                    }),
                            ),
                    )
                    // 开机自启：名称左对齐，开关右对齐
                    .child(
                        Toggle::new("auto-start")
                            .checked(self.auto_start)
                            .label_side(LabelSide::Left)
                            .label("开机自启")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_auto_start.clone();
                                this.update(cx, |this, cx| {
                                    this.set_auto_start(*checked, cx);
                                });
                            }),
                    ),
            );

        // ---- 热键板块 ----
        let hotkey_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("热键"),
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
                    .gap_4()
                    .child({
                        let hotkey_recording = self.hotkey_recording;
                        let hotkey_display: SharedString = if hotkey_recording {
                            self.hotkey_draft
                                .as_ref()
                                .map(|(_, label)| label.clone())
                                .unwrap_or_else(|| "请按下组合键…".into())
                        } else {
                            self.hotkey_label.clone()
                        };
                        div()
                            .flex()
                            .items_center()
                            .w_full()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme.tokens.foreground)
                                    .child("显示 / 隐藏面板"),
                            )
                            .child(
                                div()
                                    .id("hotkey-input")
                                    .flex_1()
                                    .h(px(32.))
                                    .px_3()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(if hotkey_recording {
                                        theme.tokens.ring
                                    } else {
                                        theme.tokens.border
                                    })
                                    .bg(theme.tokens.input)
                                    .flex()
                                    .items_center()
                                    .track_focus(&self.hotkey_input_focus)
                                    .on_key_down(move |event, _window, cx| {
                                        this_hotkey_record.update(cx, |this, cx| {
                                            this.record_hotkey(event, cx);
                                        });
                                    })
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.tokens.foreground)
                                            .child(hotkey_display),
                                    ),
                            )
                            .child(
                                Button::new(
                                    "hotkey-toggle",
                                    if hotkey_recording { "确认" } else { "录入" },
                                )
                                .variant(if hotkey_recording {
                                    ButtonVariant::Default
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, window, cx| {
                                    if hotkey_recording {
                                        this_hotkey_confirm.update(cx, |this, cx| {
                                            this.confirm_hotkey_recording(cx);
                                        });
                                    } else {
                                        this_hotkey_record_click.update(cx, |this, cx| {
                                            this.begin_hotkey_recording(window, cx);
                                        });
                                    }
                                }),
                            )
                    }),
            );

        // ---- 面板板块 ----
        // 拆到独立方法中构建：单个渲染函数里堆放过多元素会让栈帧超过 1MB，
        // 进函数时 chkstk 探测即栈溢出，点了「配置」整个程序直接退出。
        let panel_section = self.config_panel_section(theme, cx);

        // ---- 贴屏板块 ----
        let sticky_section = self.config_sticky_section(theme, cx);

        // ---- 提醒 · 邮件（SMTP）板块 ----
        let this_smtp_save = cx.entity();
        let smtp_row = |label: &'static str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .w_full()
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.tokens.foreground)
                        .child(label),
                )
                .child(div().w(px(240.)).child(control))
        };
        let reminder_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("提醒 · 邮件"),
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
                    .child(smtp_row(
                        "SMTP 服务器",
                        Input::new(&self.smtp_server_input)
                            .placeholder("smtp.example.com")
                            .w_full()
                            .into_any_element(),
                    ))
                    .child(smtp_row(
                        "端口",
                        Input::new(&self.smtp_port_input)
                            .placeholder("465")
                            .w_full()
                            .into_any_element(),
                    ))
                    .child(smtp_row("加密方式", self.smtp_tls_select.clone().into_any_element()))
                    .child(smtp_row(
                        "账号",
                        Input::new(&self.smtp_user_input)
                            .placeholder("登录邮箱账号")
                            .w_full()
                            .into_any_element(),
                    ))
                    .child(smtp_row(
                        "密码 / 授权码",
                        Input::new(&self.smtp_password_input)
                            .placeholder("留空表示不修改")
                            .w_full()
                            .into_any_element(),
                    ))
                    .child(smtp_row(
                        "发件人",
                        Input::new(&self.smtp_from_input)
                            .placeholder("默认同账号")
                            .w_full()
                            .into_any_element(),
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("密码使用 Windows DPAPI 加密保存在 toolbox.ini；仅当前用户可解密。"),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child(
                                Button::new("smtp-save", "保存邮件配置")
                                    .variant(ButtonVariant::Default)
                                    .size(ButtonSize::Sm)
                                    .on_click(move |_, _window, cx| {
                                        let this = this_smtp_save.clone();
                                        this.update(cx, |this, cx| this.save_smtp_settings(cx));
                                    }),
                            ),
                    ),
            );

        // ---- 日志板块 ----
        let log_path = crate::logging::file_path();
        let log_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("日志"),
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
                            .w_full()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme.tokens.foreground)
                                    .child("日志等级"),
                            )
                            .child(self.log_level_select.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child(format!("日志目录：{}", log_path.display())),
                    )
                    .child(
                        Button::new("open-log-dir", "打开日志目录")
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Sm)
                            .on_click(move |_event, _window, _cx| {
                                let _ = crate::logging::open_log_dir();
                            }),
                    ),
            );

        // ---- Everything 全局搜索板块 ----
        let everything_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("Everything 全局搜索"),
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
                            .text_size(px(13.))
                            .text_color(theme.tokens.foreground)
                            .child("Everything64.dll 路径"),
                    )
                    .child(
                        Input::new(&self.everything_path_input)
                            .size(InputSize::Sm)
                            .placeholder("留空默认使用 lib/Everything64.dll，或填写 Everything 安装目录 / DLL 路径以复用已安装版本")
                            .w_full()
                            .on_change(move |value, cx| {
                                let this = this_everything_path.clone();
                                this.update(cx, |this, cx| this.set_everything_path(&value, cx));
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme.tokens.foreground)
                                    .child("最大返回结果数"),
                            )
                            .child(
                                Input::new(&self.everything_max_input)
                                    .size(InputSize::Sm)
                                    .w(px(96.))
                                    .on_change(move |value, cx| {
                                        let this = this_everything_max.clone();
                                        this.update(cx, |this, cx| {
                                            this.set_everything_max_results(&value, cx)
                                        });
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child(self.search_status.clone()),
                    )
                    .child(
                        Button::new("reload-everything", "重新加载")
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Sm)
                            .on_click(move |_event, _window, cx| {
                                let this = this_everything_reload.clone();
                                this.update(cx, |this, cx| this.reload_everything(cx));
                            }),
                    ),
            );

        // ---- 依赖库板块 ----
        let lib_dir = crate::paths::lib_dir();
        let deps_section = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("依赖库"),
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
                            .text_size(px(13.))
                            .text_color(theme.tokens.foreground)
                            .child("sqlite3.dll 路径"),
                    )
                    .child(
                        Input::new(&self.sqlite_dll_input)
                            .size(InputSize::Sm)
                            .placeholder("留空使用 lib/ 自带版本，或填写已有 sqlite3.dll 路径")
                            .w_full()
                            .on_change(move |value, cx| {
                                let this = this_sqlite_path.clone();
                                this.update(cx, |this, cx| {
                                    this.set_sqlite_dll_path(&value, cx)
                                });
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child(format!(
                                "默认在 lib 目录查找（{}），修改后重启生效",
                                lib_dir.display()
                            )),
                    )
                    .child(
                        Button::new("open-lib-dir", "打开 lib 目录")
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Sm)
                            .on_click(move |_event, _window, _cx| {
                                let dir = crate::paths::lib_dir();
                                let _ = std::fs::create_dir_all(&dir);
                                let _ = std::process::Command::new("explorer")
                                    .current_dir(std::env::temp_dir())
                                    .arg(dir)
                                    .spawn();
                            }),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .size_full()
            // 中栏宽度固定，禁止子元素撑开导致横向溢出
            .min_w_0()
            // 关键：允许配置面板在纵向被压缩到可用高度以内，
            // 否则滚动容器会继承内容的最小高度，窗口变小时无法正确计算滚动范围
            .min_h_0()
            .bg(theme.tokens.background)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(52.))
                    .px_4()
                    .bg(theme.tokens.card)
                    .border_b_1()
                    .border_color(theme.tokens.border)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.tokens.foreground)
                            .child("配置"),
                    ),
            )
            .child(
                // 配置内容区：内容超出高度时可上下滚动
                div()
                    .id("config-scroll")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_6()
                            .w_full()
                            .px_6()
                            .py_4()
                            .child(general_section)
                            .child(hotkey_section)
                            .child(panel_section)
                            .child(sticky_section)
                            .child(reminder_section)
                            .child(log_section)
                            .child(everything_section)
                            .child(deps_section),
                    ),
            )
            .into_any_element()
    }

    // @Description: 面板板块。独立成方法（不内联）以缩小 config_center_panel
    //               的栈帧，避免一次构建整页元素树导致栈溢出。
    #[inline(never)]
    fn config_panel_section(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let this_show_on_startup = cx.entity();
        let this_hide_on_launch = cx.entity();
        let this_resource_double_click = cx.entity();
        let this_main_always_on_top = cx.entity();
        let this_hide_on_blur = cx.entity();
        let this_hide_on_close = cx.entity();
        let this_perf_enabled = cx.entity();

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("面板"),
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
                    .gap_4()
                    .child(
                        Toggle::new("show-on-startup")
                            .checked(self.show_on_startup)
                            .label_side(LabelSide::Left)
                            .label("程序启动时显示面板")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_show_on_startup.clone();
                                this.update(cx, |this, cx| this.set_show_on_startup(*checked, cx));
                            }),
                    )
                    .child(
                        Toggle::new("hide-on-launch")
                            .checked(self.hide_on_launch)
                            .label_side(LabelSide::Left)
                            .label("项目运行后关闭面板")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_hide_on_launch.clone();
                                this.update(cx, |this, cx| this.set_hide_on_launch(*checked, cx));
                            }),
                    )
                    .child(
                        Toggle::new("resource-double-click-to-open")
                            .checked(self.resource_double_click_to_open)
                            .label_side(LabelSide::Left)
                            .label("双击资源打开")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_resource_double_click.clone();
                                this.update(cx, |this, cx| {
                                    this.set_resource_double_click_to_open(*checked, cx)
                                });
                            }),
                    )
                    .child(
                        Toggle::new("main-always-on-top")
                            .checked(self.main_always_on_top)
                            .label_side(LabelSide::Left)
                            .label("主窗口置顶")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_main_always_on_top.clone();
                                this.update(cx, |this, cx| this.set_main_always_on_top(*checked, cx));
                            }),
                    )
                    .child(
                        Toggle::new("hide-on-blur")
                            .checked(self.hide_on_blur)
                            .label_side(LabelSide::Left)
                            .label("失焦后关闭面板")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_hide_on_blur.clone();
                                this.update(cx, |this, cx| this.set_hide_on_blur(*checked, cx));
                            }),
                    )
                    .child(
                        Toggle::new("hide-on-close")
                            .checked(self.hide_on_close)
                            .label_side(LabelSide::Left)
                            .label("关闭时隐藏面板（不退出程序）")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_hide_on_close.clone();
                                this.update(cx, |this, cx| this.set_hide_on_close(*checked, cx));
                            }),
                    )
                    // 采集性能：开启后后台线程实时采集 CPU / 内存并显示在状态栏
                    .child(
                        Toggle::new("perf-enabled")
                            .checked(self.perf_enabled)
                            .label_side(LabelSide::Left)
                            .label("采集性能")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_perf_enabled.clone();
                                this.update(cx, |this, cx| this.set_perf_enabled(*checked, cx));
                            }),
                    ),
            )
            .into_any_element()
    }

    // @Description: 贴屏板块。整体透明度作用于整窗，背景透明度只作用于背景，
    //               内容（文字 / 图片）始终清晰。默认背景透明度为 0。
    #[inline(never)]
    fn config_sticky_section(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let this_sticky_opacity = cx.entity();
        let this_sticky_bg_opacity = cx.entity();
        let this_sticky_movable = cx.entity();
        let this_sticky_click_through = cx.entity();

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("贴屏"),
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
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.tokens.foreground)
                                    .child("整体透明度"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.tokens.muted_foreground)
                                    .child(format!("{:.0}%", self.sticky_opacity * 100.0)),
                            ),
                    )
                    .child(
                        Slider::new(self.sticky_opacity_slider.clone())
                            .w_full()
                            .on_change(move |value, _window, cx| {
                                let this = this_sticky_opacity.clone();
                                this.update(cx, |this, cx| this.set_sticky_opacity(value, cx));
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.tokens.foreground)
                                    .child("背景透明度"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.tokens.muted_foreground)
                                    .child(format!(
                                        "{:.0}%",
                                        self.sticky_background_opacity * 100.0
                                    )),
                            ),
                    )
                    .child(
                        Slider::new(self.sticky_background_opacity_slider.clone())
                            .w_full()
                            .on_change(move |value, _window, cx| {
                                let this = this_sticky_bg_opacity.clone();
                                this.update(cx, |this, cx| {
                                    this.set_sticky_background_opacity(value, cx)
                                });
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("整体透明度作用于整个贴屏；背景透明度只改背景，内容保持清晰。"),
                    )
                    // 激活热键：按住后贴屏进入可操作状态（默认 Ctrl）
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .w_full()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme.tokens.foreground)
                                    .child("激活热键"),
                            )
                            .child(
                                div()
                                    .w(px(120.))
                                    .child(self.sticky_activation_key_select.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("按住激活键后显示标题与关闭键，可移动、缩放、滚动；松开恢复。"),
                    )
                    .child(
                        Toggle::new("sticky-movable")
                            .checked(self.sticky_movable)
                            .label_side(LabelSide::Left)
                            .label("贴屏可移动")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_sticky_movable.clone();
                                this.update(cx, |this, cx| this.set_sticky_movable(*checked, cx));
                            }),
                    )
                    .child(
                        Toggle::new("sticky-click-through")
                            .checked(self.sticky_click_through)
                            .label_side(LabelSide::Left)
                            .label("贴屏点击穿透")
                            .size(ToggleSize::Sm)
                            .w_full()
                            .justify_between()
                            .on_click(move |checked, _window, cx| {
                                let this = this_sticky_click_through.clone();
                                this.update(cx, |this, cx| {
                                    this.set_sticky_click_through(*checked, cx)
                                });
                            }),
                    ),
            )
            .into_any_element()
    }
}
