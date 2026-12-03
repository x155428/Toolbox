#![allow(unused_imports)]
//! 中栏「文件服务器」页：FTP / TFTP 共享目录配置与启停。
//!
//! 实际服务器运行在独立线程（见 `src/file_server.rs`），这里只做交互：
//! 选择共享根目录与日志目录、填写监听地址与端口，分别启动 / 停止 FTP 与 TFTP。

use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::input::{Input, InputSize};
use fc_ui::theme::Theme;
use gpui::*;

use crate::app::file_dialog;
use crate::app::*;
use crate::file_server::{self, FileServerConfig};

impl ToolboxApp {
    // @Description: 打开文件服务器页
    pub(crate) fn open_file_server(&mut self, cx: &mut Context<Self>) {
        self.switch_center_view(CenterView::FileServer, cx);
    }

    // @Description: 汇总当前表单配置；端口非法时返回错误提示
    fn read_file_config(&self, cx: &App) -> Result<FileServerConfig, String> {
        let ftp_port = self
            .file_ftp_port_input
            .read(cx)
            .content()
            .trim()
            .parse::<u16>()
            .map_err(|_| "FTP 端口不合法，应为 1 ~ 65535".to_string())?;
        let tftp_port = self
            .file_tftp_port_input
            .read(cx)
            .content()
            .trim()
            .parse::<u16>()
            .map_err(|_| "TFTP 端口不合法，应为 1 ~ 65535".to_string())?;
        Ok(FileServerConfig {
            root: self.file_root_input.read(cx).content().trim().to_string(),
            ip: self.file_ip_input.read(cx).content().trim().to_string(),
            ftp_port,
            tftp_port,
            log_dir: self.file_log_dir_input.read(cx).content().trim().to_string(),
            ftp_user: self.file_ftp_user_input.read(cx).content().trim().to_string(),
            ftp_password: self.file_ftp_password_input.read(cx).content().to_string(),
        })
    }

    // @Description: 启动 FTP 服务器；配置先落库，启动失败也不丢失输入
    fn start_ftp_server(&mut self, cx: &mut Context<Self>) {
        if self.ftp_server.is_some() {
            self.ftp_status = "FTP 服务器已在运行，请先停止".into();
            cx.notify();
            return;
        }
        let config = match self.read_file_config(cx) {
            Ok(config) => config,
            Err(e) => {
                self.ftp_status = e.into();
                cx.notify();
                return;
            }
        };
        let _ = file_server::save_config(&self.db, &config);
        match file_server::start_ftp(config) {
            Ok(server) => {
                let url = server.url.clone();
                self.ftp_server = Some(server);
                self.ftp_status = format!("运行中：{url}").into();
                self.set_status_left(format!("FTP 服务器已启动 {url}"), cx);
            }
            Err(e) => self.ftp_status = format!("启动失败：{e}").into(),
        }
        cx.notify();
    }

    fn stop_ftp_server(&mut self, cx: &mut Context<Self>) {
        let Some(mut server) = self.ftp_server.take() else {
            self.ftp_status = "FTP 服务器未运行".into();
            cx.notify();
            return;
        };
        let url = server.url.clone();
        server.stop();
        self.ftp_status = format!("已停止：{url}").into();
        self.set_status_left("FTP 服务器已停止", cx);
        cx.notify();
    }

    // @Description: 启动 TFTP 服务器
    fn start_tftp_server(&mut self, cx: &mut Context<Self>) {
        if self.tftp_server.is_some() {
            self.tftp_status = "TFTP 服务器已在运行，请先停止".into();
            cx.notify();
            return;
        }
        let config = match self.read_file_config(cx) {
            Ok(config) => config,
            Err(e) => {
                self.tftp_status = e.into();
                cx.notify();
                return;
            }
        };
        let _ = file_server::save_config(&self.db, &config);
        match file_server::start_tftp(config) {
            Ok(server) => {
                let url = server.url.clone();
                self.tftp_server = Some(server);
                self.tftp_status = format!("运行中：{url}").into();
                self.set_status_left(format!("TFTP 服务器已启动 {url}"), cx);
            }
            Err(e) => self.tftp_status = format!("启动失败：{e}").into(),
        }
        cx.notify();
    }

    fn stop_tftp_server(&mut self, cx: &mut Context<Self>) {
        let Some(mut server) = self.tftp_server.take() else {
            self.tftp_status = "TFTP 服务器未运行".into();
            cx.notify();
            return;
        };
        let url = server.url.clone();
        server.stop();
        self.tftp_status = format!("已停止：{url}").into();
        self.set_status_left("TFTP 服务器已停止", cx);
        cx.notify();
    }

    // @Description: 重启 FTP：停止后按当前表单配置重新启动
    fn restart_ftp_server(&mut self, cx: &mut Context<Self>) {
        if let Some(mut server) = self.ftp_server.take() {
            server.stop();
        }
        self.start_ftp_server(cx);
    }

    // @Description: 重启 TFTP：停止后按当前表单配置重新启动
    fn restart_tftp_server(&mut self, cx: &mut Context<Self>) {
        if let Some(mut server) = self.tftp_server.take() {
            server.stop();
        }
        self.start_tftp_server(cx);
    }

    fn file_status_color(status: &str, running: bool, theme: &Theme) -> Hsla {
        if status.starts_with("启动失败")
            || status.contains("不合法")
            || status.starts_with("请填写")
        {
            theme.tokens.destructive
        } else if running {
            theme.tokens.ring
        } else {
            theme.tokens.muted_foreground
        }
    }

    // @Description: 中栏文件服务器页：共享配置 + FTP / TFTP 两张控制卡片
    pub(crate) fn file_server_panel(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_ftp_start = cx.entity();
        let this_ftp_stop = cx.entity();
        let this_ftp_restart = cx.entity();
        let this_tftp_start = cx.entity();
        let this_tftp_stop = cx.entity();
        let this_tftp_restart = cx.entity();

        let ftp_running = self.ftp_server.is_some();
        let tftp_running = self.tftp_server.is_some();
        let (ftp_url, ftp_log) = match &self.ftp_server {
            Some(server) => (server.url.clone(), server.log_path.display().to_string()),
            None => (String::new(), String::new()),
        };
        let (tftp_url, tftp_log) = match &self.tftp_server {
            Some(server) => (server.url.clone(), server.log_path.display().to_string()),
            None => (String::new(), String::new()),
        };

        let labeled_input = |label: &str, input: &Entity<InputState>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(label.to_string()),
                )
                .child(Input::new(input).size(InputSize::Sm).w_full())
        };

        let path_row = |label: &str,
                        input: &Entity<InputState>,
                        button_id: &str,
                        picker: fn() -> Option<std::path::PathBuf>| {
            let input = input.clone();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .w_full()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .w_full()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&input).size(InputSize::Sm).w_full()),
                        )
                        .child(
                            Button::new(button_id.to_string(), "浏览")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click({
                                    let input = input.clone();
                                    move |_event, window, cx| {
                                        let Some(path) = picker() else { return };
                                        let text = path.display().to_string();
                                        input.update(cx, |input, cx| {
                                            input.set_value(text, window, cx)
                                        });
                                    }
                                }),
                        ),
                )
        };

        let shared_card = div()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(path_row(
                "共享根目录",
                &self.file_root_input,
                "file-root-browse",
                || file_dialog::pick_folder("选择共享根目录"),
            ))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(labeled_input("监听 IP", &self.file_ip_input)),
                    ),
            )
            .child(path_row(
                "日志目录（留空使用 log/file）",
                &self.file_log_dir_input,
                "file-log-browse",
                || file_dialog::pick_folder("选择日志目录"),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("FTP 与 TFTP 共用根目录与日志目录；两者可同时运行，也可只启动其中一个。"),
            );

        let mut ftp_card = div()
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
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("FTP 服务器（账号密码登录，可读写）"),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .w(px(140.))
                            .flex_none()
                            .child(labeled_input("端口", &self.file_ftp_port_input)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(labeled_input("用户名", &self.file_ftp_user_input)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(labeled_input("密码", &self.file_ftp_password_input)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("file-ftp-start", "启动")
                            .variant(ButtonVariant::Default)
                            .size(ButtonSize::Sm)
                            .disabled(ftp_running)
                            .on_click(move |_event, _window, cx| {
                                this_ftp_start
                                    .update(cx, |this, cx| this.start_ftp_server(cx));
                            }),
                    )
                    .child(
                        Button::new("file-ftp-stop", "停止")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .disabled(!ftp_running)
                            .on_click(move |_event, _window, cx| {
                                this_ftp_stop
                                    .update(cx, |this, cx| this.stop_ftp_server(cx));
                            }),
                    )
                    .child(
                        Button::new("file-ftp-restart", "重启")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .disabled(!ftp_running)
                            .on_click(move |_event, _window, cx| {
                                this_ftp_restart
                                    .update(cx, |this, cx| this.restart_ftp_server(cx));
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(Self::file_status_color(&self.ftp_status, ftp_running, theme))
                    .child(self.ftp_status.clone()),
            );

        if ftp_running {
            let mut info = div()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(theme.tokens.border)
                .bg(theme.tokens.background)
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .child("访问地址"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.tokens.foreground)
                                .child(ftp_url),
                        ),
                );
            if !ftp_log.is_empty() {
                info = info.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .child("访问日志"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .child(ftp_log),
                        ),
                );
            }
            ftp_card = ftp_card.child(info);
        }

        let mut tftp_card = div()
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
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("TFTP 服务器（UDP，无认证，可读可写）"),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .w(px(140.))
                            .flex_none()
                            .child(labeled_input("端口", &self.file_tftp_port_input)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("网络设备与 tftp 客户端默认使用 69 端口；普通用户即可绑定。"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("file-tftp-start", "启动")
                            .variant(ButtonVariant::Default)
                            .size(ButtonSize::Sm)
                            .disabled(tftp_running)
                            .on_click(move |_event, _window, cx| {
                                this_tftp_start
                                    .update(cx, |this, cx| this.start_tftp_server(cx));
                            }),
                    )
                    .child(
                        Button::new("file-tftp-stop", "停止")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .disabled(!tftp_running)
                            .on_click(move |_event, _window, cx| {
                                this_tftp_stop
                                    .update(cx, |this, cx| this.stop_tftp_server(cx));
                            }),
                    )
                    .child(
                        Button::new("file-tftp-restart", "重启")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .disabled(!tftp_running)
                            .on_click(move |_event, _window, cx| {
                                this_tftp_restart
                                    .update(cx, |this, cx| this.restart_tftp_server(cx));
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(Self::file_status_color(&self.tftp_status, tftp_running, theme))
                    .child(self.tftp_status.clone()),
            );

        if tftp_running {
            let mut info = div()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(theme.tokens.border)
                .bg(theme.tokens.background)
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .child("访问地址"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.tokens.foreground)
                                .child(tftp_url),
                        ),
                );
            if !tftp_log.is_empty() {
                info = info.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .child("访问日志"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .child(tftp_log),
                        ),
                );
            }
            tftp_card = tftp_card.child(info);
        }

        // 顶部子页切换：服务器配置 / 客户端浏览
        let tab_switch = self.file_server_tab_switch(cx, theme);

        // 客户端页自身含滚动列表，需要固定高度；服务器页配置较长，整页滚动
        let scrollable = self.file_server_tab == FileServerTab::Server;

        // 服务器页内容按自然高度排列交给外层滚动容器；若加上 flex_1/min_h_0，
        // 内容会被压缩到视口高度，外层永远检测不到溢出，滚轮就失效了
        let body = match self.file_server_tab {
            FileServerTab::Server => div()
                .flex()
                .flex_col()
                .gap_4()
                .child(shared_card)
                .child(ftp_card)
                .child(tftp_card)
                .into_any_element(),
            FileServerTab::Client => self.ftp_client_panel(cx, theme),
        };

        let mut content = div()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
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
                                    .child("文件服务器（FTP / TFTP）"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.tokens.muted_foreground)
                                    .child(if scrollable {
                                        "把共享根目录通过 FTP 或 TFTP 提供给内网设备；服务器在后台线程运行，不阻塞主程序。"
                                    } else {
                                        "连接任意 FTP 服务器后像文件浏览器一样浏览、上传与下载。"
                                    }),
                            ),
                    )
                    .child(tab_switch),
            )
            .child(body);

        // 仅客户端页需要内容填满高度；服务器页保持自然高度以产生可滚动溢出
        if !scrollable {
            content = content.flex_1().min_h_0();
        }

        let mut root = div()
            .id("file-server-scroll")
            .size_full()
            .bg(theme.tokens.background);

        if scrollable {
            // 滚动容器内不能把内容设为可收缩的 flex 子项（flex_shrink 默认 1），
            // 否则内容会被压缩到视口高度，检测不到溢出而无法滚动
            root = root.overflow_y_scroll();
        } else {
            // 客户端页需要内容撑满高度，内部列表自行滚动
            root = root.flex().flex_col().min_h_0();
        }
        root.child(content).into_any_element()
    }

    // @Description: 中栏顶部「服务器 / 客户端」切换按钮组
    fn file_server_tab_switch(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let mut group = div()
            .flex()
            .items_center()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .p_1();

        for tab in [FileServerTab::Server, FileServerTab::Client] {
            let active = self.file_server_tab == tab;
            let this = cx.entity();
            let id = match tab {
                FileServerTab::Server => "file-tab-server",
                FileServerTab::Client => "file-tab-client",
            };
            group = group.child(
                Button::new(id, tab.label())
                    .variant(if active {
                        ButtonVariant::Secondary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .size(ButtonSize::Sm)
                    .disabled(active)
                    .on_click(move |_event, _window, cx| {
                        this.update(cx, |this, cx| this.set_file_server_tab(tab, cx));
                    }),
            );
        }
        group.into_any_element()
    }
}
