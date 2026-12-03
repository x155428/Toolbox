#![allow(unused_imports)]
//! 中栏「HTTP 服务器」页：静态 Web 部署的配置与启停。
//!
//! 实际服务器运行在独立线程（见 `src/http_server.rs`），这里只做交互：
//! 选择 Web 包目录 / 日志目录 / HTTPS 证书，填写监听地址与端口，启动或停止。

use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::input::{Input, InputSize};
use fc_ui::theme::Theme;
use gpui::*;

use crate::app::file_dialog;
use crate::app::*;
use crate::http_server::{self, ServerConfig};

impl ToolboxApp {
    // @Description: 打开 HTTP 服务器页
    pub(crate) fn open_http_server(&mut self, cx: &mut Context<Self>) {
        self.switch_center_view(CenterView::HttpServer, cx);
    }

    // @Description: 读取表单配置并启动服务器；配置先落库，启动失败也不丢失输入
    fn start_http_server(&mut self, cx: &mut Context<Self>) {
        if self.http_server.is_some() {
            self.http_status = "服务器已在运行，请先停止再重新启动".into();
            cx.notify();
            return;
        }

        let port_text = self.http_port_input.read(cx).content().trim().to_string();
        let port = match port_text.parse::<u16>() {
            Ok(port) => port,
            Err(_) => {
                self.http_status = "端口不合法，应为 1 ~ 65535".into();
                cx.notify();
                return;
            }
        };

        let config = ServerConfig {
            root: self.http_root_input.read(cx).content().trim().to_string(),
            ip: self.http_ip_input.read(cx).content().trim().to_string(),
            port,
            log_dir: self.http_log_dir_input.read(cx).content().trim().to_string(),
            cert: self.http_cert_input.read(cx).content().trim().to_string(),
            key: self.http_key_input.read(cx).content().trim().to_string(),
        };
        let _ = http_server::save_config(&self.db, &config);

        match http_server::start(config) {
            Ok(server) => {
                let url = server.url.clone();
                self.http_server = Some(server);
                self.http_status = format!("运行中：{url}").into();
                self.set_status_left(format!("HTTP 服务器已启动 {url}"), cx);
            }
            Err(e) => self.http_status = format!("启动失败：{e}").into(),
        }
        cx.notify();
    }

    // @Description: 停止服务器并等待后台线程退出
    fn stop_http_server(&mut self, cx: &mut Context<Self>) {
        let Some(mut server) = self.http_server.take() else {
            self.http_status = "服务器未运行".into();
            cx.notify();
            return;
        };
        let url = server.url.clone();
        server.stop();
        self.http_status = format!("已停止：{url}").into();
        self.set_status_left("HTTP 服务器已停止", cx);
        cx.notify();
    }

    // @Description: 重启服务器：停止后按当前表单配置重新启动
    fn restart_http_server(&mut self, cx: &mut Context<Self>) {
        if let Some(mut server) = self.http_server.take() {
            server.stop();
        }
        self.start_http_server(cx);
    }

    fn http_status_color(&self, theme: &Theme) -> Hsla {
        if self.http_status.starts_with("启动失败") || self.http_status.starts_with("端口不合法") {
            theme.tokens.destructive
        } else if self.http_server.is_some() {
            theme.tokens.ring
        } else {
            theme.tokens.muted_foreground
        }
    }

    // @Description: 中栏 HTTP 服务器页：配置表单 + 启停控制 + 运行信息
    pub(crate) fn http_server_panel(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let this_start = cx.entity();
        let this_stop = cx.entity();
        let this_restart = cx.entity();

        let running = self.http_server.is_some();
        let (url, log_path) = match &self.http_server {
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
                        button_label: &str,
                        button_id: &str,
                        picker: fn() -> Option<std::path::PathBuf>| {
            let input = input.clone();
            let picker = picker;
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
                            Button::new(button_id.to_string(), button_label)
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

        let root_field = path_row(
            "Web 包根目录",
            &self.http_root_input,
            "浏览",
            "http-root-browse",
            || file_dialog::pick_folder("选择 Web 包根目录"),
        );
        let log_field = path_row(
            "日志目录（留空使用 log/http）",
            &self.http_log_dir_input,
            "浏览",
            "http-log-browse",
            || file_dialog::pick_folder("选择日志目录"),
        );
        let cert_field = path_row(
            "HTTPS 证书（PEM，可选）",
            &self.http_cert_input,
            "选择",
            "http-cert-pick",
            || file_dialog::pick_file("选择证书", "证书文件 (*.pem;*.crt)", "*.pem;*.crt"),
        );
        let key_field = path_row(
            "HTTPS 私钥（PEM，可选）",
            &self.http_key_input,
            "选择",
            "http-key-pick",
            || file_dialog::pick_file("选择私钥", "私钥文件 (*.pem;*.key)", "*.pem;*.key"),
        );

        let mut card = div()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(root_field)
            .child(
                div()
                    .flex()
                    .gap_3()
                    .w_full()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(labeled_input("监听 IP", &self.http_ip_input)),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .flex_none()
                            .child(labeled_input("端口", &self.http_port_input)),
                    ),
            )
            .child(log_field)
            .child(cert_field)
            .child(key_field)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("证书与私钥都填写时启用 HTTPS；均为 PEM 格式。修改配置后需停止再重新启动才会生效。"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("http-start", "启动服务器")
                            .variant(ButtonVariant::Default)
                            .size(ButtonSize::Sm)
                            .disabled(running)
                            .on_click(move |_event, _window, cx| {
                                this_start.update(cx, |this, cx| this.start_http_server(cx));
                            }),
                    )
                    .child(
                        Button::new("http-stop", "停止服务器")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .disabled(!running)
                            .on_click(move |_event, _window, cx| {
                                this_stop.update(cx, |this, cx| this.stop_http_server(cx));
                            }),
                    )
                    .child(
                        Button::new("http-restart", "重启")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .disabled(!running)
                            .on_click(move |_event, _window, cx| {
                                this_restart
                                    .update(cx, |this, cx| this.restart_http_server(cx));
                            }),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(self.http_status_color(theme))
                    .child(self.http_status.clone()),
            );

        if running {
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
                                .child(url),
                        ),
                );
            if !log_path.is_empty() {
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
                                .child(log_path),
                        ),
                );
            }
            card = card.child(info);
        }

        div()
            .id("http-server-scroll")
            .size_full()
            .bg(theme.tokens.background)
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
                            .child("HTTP 服务器（静态 Web 部署）"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("把 Web 包目录作为站点根目录，在后台线程提供 HTTP / HTTPS 访问；不会阻塞主程序。"),
                    )
                    .child(card),
            )
            .into_any_element()
    }
}
