//! 桌面外壳：系统托盘 + 状态/配置主面板。
//!
//! 面板布局：
//! - 顶部固定：运行状态（正常/异常）、配置文件路径、操作按钮；
//! - 下方滚动：命令行覆盖与配置文件综合后的运行时配置，只读展示。
//!
//! 交互约定：
//! - 「编辑」把下方配置切换为可编辑输入框；
//! - 「应用」按界面当前值自动重启服务（本次运行生效）；
//! - 「固化」按界面当前值写入配置文件，不生成备份；
//! - 关闭窗口只是隐藏到托盘，服务继续运行；
//! - 退出统一走窗口内「退出程序」或托盘右键「退出程序」。

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use fc_ui::components::input::{Input, InputSize, InputState};
use fc_ui::prelude::*;
use fc_ui::theme;
use gpui::{
    div, px, size, AnyElement, App, Application, Bounds, Context, QuitMode, SharedString,
    TrayIconEvent, TrayMenuItem, WeakEntity, Window, WindowBounds, WindowHandle, WindowOptions,
};

use crate::args::CliArgs;
use crate::config::{Config, Origin};
use crate::config_store;
use crate::runtime::{RuntimeCommand, RuntimeState, ServerStatus};
use crate::settings_form::{self, Field, FieldGroup};

const FONT_UI: &str = "Microsoft YaHei UI";
const TRAY_ICON: &[u8] = include_bytes!("../assets/tray.ico");

/// 界面可读取的运行信息快照。
#[derive(Debug, Clone, Default)]
pub struct UiSnapshot {
    pub status: ServerStatus,
    pub address: String,
    pub config_path: String,
    pub config_found: bool,
    pub cli_enabled: bool,
    pub cli_items: Vec<String>,
    pub db_path: String,
    pub uptime: Option<Duration>,
    pub connections: u64,
    pub tls_failures: u64,
    pub keys: Vec<(String, Origin)>,
    /// 当前真正生效的配置
    pub active: Config,
}

impl UiSnapshot {
    pub fn from_state(state: &RuntimeState) -> Self {
        Self {
            status: state.status.clone(),
            address: state.address.clone(),
            config_path: state.config_path.clone(),
            config_found: state.config_found,
            cli_enabled: state.cli_enabled,
            cli_items: state.cli_items.clone(),
            db_path: state.db_path.clone(),
            uptime: state.handle.as_ref().and_then(|h| h.uptime()),
            connections: state.handle.as_ref().map(|h| h.connections()).unwrap_or(0),
            tls_failures: state.handle.as_ref().map(|h| h.tls_failures()).unwrap_or(0),
            keys: state.keys.clone(),
            active: state.active.clone(),
        }
    }

    pub fn message(&self) -> String {
        match &self.status {
            ServerStatus::Running => "HTTPS 服务正常，正在接受请求。".into(),
            ServerStatus::Starting => "正在装配配置并绑定端口…".into(),
            ServerStatus::Stopped => "服务已停止。可点「重启服务」重新拉起。".into(),
            ServerStatus::Failed(reason) => format!("启动失败：{}", reason),
        }
    }

    fn is_healthy(&self) -> bool {
        matches!(self.status, ServerStatus::Running)
    }

    fn status_label(&self) -> &'static str {
        if self.is_healthy() {
            "正常"
        } else {
            "异常"
        }
    }

    fn status_color(&self) -> u32 {
        if self.is_healthy() {
            0x16a34a
        } else {
            0xdc2626
        }
    }

}

pub struct GuiContext {
    pub snapshot: UiSnapshot,
    pub commands: Sender<RuntimeCommand>,
    pub refresh: Arc<dyn Fn() -> UiSnapshot + Send + Sync>,
}

/// 主面板状态。
struct PanelView {
    runtime: UiSnapshot,
    refresh: Arc<dyn Fn() -> UiSnapshot + Send + Sync>,
    commands: Sender<RuntimeCommand>,

    /// 表单中每个配置项对应的输入框（仅在编辑态显示）
    inputs: Vec<(String, gpui::Entity<InputState>)>,
    /// 当前界面展示的配置：运行时生效值或编辑中的值
    draft: Config,
    /// 提交时的错误信息
    error: Option<String>,
    /// 操作结果提示
    notice: Option<String>,
    /// 是否处于编辑态
    editing: bool,
}

impl PanelView {
    /// 从输入框收集当前值，构造一份用于提交的配置。
    fn collected_config(&self, cx: &mut Context<Self>) -> Result<Config, Vec<String>> {
        // 各输入框的当前文本
        let mut texts: Vec<(String, String)> = Vec::with_capacity(self.inputs.len());
        for (key, input) in self.inputs.iter() {
            let text = input.read(cx).content().to_string();
            texts.push((key.clone(), text));
        }

        let fields: Vec<Field> = settings_form::build_fields(&self.draft)
            .into_iter()
            .map(|mut f| {
                if let Some((_, text)) = texts.iter().find(|(key, _)| key == f.key) {
                    f.value = text.clone();
                }
                f
            })
            .collect();

        let mut cfg = self.draft.clone();
        settings_form::apply_to_config(&fields, &mut cfg)?;
        Ok(cfg)
    }

    /// 输入框当前值与服务端生效值不一致时提示「待应用」。
    fn needs_restart(&self, cx: &mut Context<Self>) -> bool {
        settings_form::build_fields(&self.runtime.active)
            .iter()
            .any(|field| {
                self.inputs
                    .iter()
                    .find(|(key, _)| key == field.key)
                    .map(|(_, input)| input.read(cx).content().to_string() != field.value)
                    .unwrap_or(false)
            })
    }
}

impl Render for PanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::use_theme(cx);
        let tokens = theme.tokens.clone();
        let snap = self.runtime.clone();
        let status_color = gpui::rgb(snap.status_color());

        // ---------- 顶部：标题 + 状态灯 ----------
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("密码管理系统"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.muted_foreground)
                            .child(format!("服务地址 {}", snap.address)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(10.0)).rounded_full().bg(status_color))
                    .child(
                        div()
                            .text_sm()
                            .text_color(status_color)
                            .child(snap.status_label()),
                    ),
            );

        // ---------- 固定区：状态 + 配置文件路径 + 操作按钮 ----------
        let status_block = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.muted_foreground)
                            .child("状态"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(status_color)
                            .child(snap.status_label()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.muted_foreground)
                            .child(snap.message()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(tokens.muted_foreground)
                            .child("配置文件路径"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .child(format!(
                                "{}{}",
                                snap.config_path,
                                if snap.config_found {
                                    ""
                                } else {
                                    "（未找到，使用默认值）"
                                }
                            )),
                    ),
            )
            .when(self.needs_restart(cx), |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(gpui::rgb(0xd97706))
                        .child("配置已修改，点「应用」后生效"),
                )
            });

        // ---------- 滚动区：运行时配置（只读状态 / 编辑态输入框） ----------
        let mut config_children: Vec<AnyElement> = Vec::new();
        let fields = settings_form::build_fields(&self.draft);
        for group in FieldGroup::ALL {
            let mut rows: Vec<AnyElement> = Vec::new();
            for field in fields.iter().filter(|f| f.group == group) {
                let value = if self.editing {
                    self.inputs
                        .iter()
                        .find(|(key, _)| key == field.key)
                        .map(|(_, input)| Input::new(input).size(InputSize::Sm).into_any_element())
                        .unwrap_or_else(|| div().text_xs().child(field.value.clone()).into_any_element())
                } else {
                    div().text_xs().child(field.value.clone()).into_any_element()
                };
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(field.label),
                        )
                        .child(value)
                        .into_any_element(),
                );
            }
            if rows.is_empty() {
                continue;
            }
            config_children.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(tokens.radius_md)
                    .border_1()
                    .border_color(tokens.border)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(group.title()),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        let editing = self.editing;
        let error = self.error.clone();
        let notice = self.notice.clone();

        // 操作按钮固定在顶部，不随下方配置区滚动
        let actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("toggle-edit", if editing { "取消编辑" } else { "编辑" })
                    .variant(ButtonVariant::Default)
                    .size(ButtonSize::Sm)
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.editing {
                            this.cancel_edit(window, cx);
                        } else {
                            this.begin_edit(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("apply", "应用")
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Sm)
                    .disabled(!editing)
                    .on_click(cx.listener(|this, _, window, cx| this.apply_config(window, cx))),
            )
            .child(
                Button::new("solidify", "固化")
                    .variant(ButtonVariant::Secondary)
                    .size(ButtonSize::Sm)
                    .disabled(!editing)
                    .on_click(cx.listener(|this, _, window, cx| this.solidify(window, cx))),
            )
            .child(
                Button::new("quit", "退出程序")
                    .variant(ButtonVariant::Destructive)
                    .size(ButtonSize::Sm)
                    .on_click(|_, _, cx| cx.quit()),
            );

        let fixed_top = div().p_4().pb_2().child(
            Card::new().header(header).content(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(status_block)
                    .child(actions)
                    .when_some(error, |el, err| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(gpui::rgb(0xdc2626))
                                .child(format!("⚠ {}", err)),
                        )
                    })
                    .when_some(notice, |el, text| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(gpui::rgb(0x16a34a))
                                .child(format!("✓ {}", text)),
                        )
                    }),
            ),
        );

        let scroll_area = div().flex_1().overflow_hidden().px_4().pb_4().child(
            scrollable_vertical(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(config_children),
            )
            .always_show_scrollbars(),
        );

        div()
            .size_full()
            .bg(tokens.background)
            .text_color(tokens.foreground)
            .font_family(FONT_UI)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(fixed_top)
            .child(scroll_area)
    }
}

impl PanelView {
    fn sync_inputs_from(&mut self, cfg: &Config, window: &mut Window, cx: &mut Context<Self>) {
        let fields = settings_form::build_fields(cfg);
        for field in fields {
            if let Some((_, input)) = self.inputs.iter().find(|(key, _)| key == field.key) {
                input.update(cx, |state, cx| {
                    state.set_value(field.value.clone(), window, cx);
                });
            }
        }
    }

    fn begin_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.draft.clone();
        self.sync_inputs_from(&current, window, cx);
        self.editing = true;
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.runtime.active.clone();
        self.draft = active.clone();
        self.editing = false;
        self.error = None;
        self.notice = None;
        self.sync_inputs_from(&active, window, cx);
        cx.notify();
    }

    fn apply_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.collected_config(cx) {
            Ok(cfg) => {
                self.draft = cfg.clone();
                let _ = self.commands.send(RuntimeCommand::RestartWith(Box::new(cfg)));
                self.editing = false;
                self.error = None;
                self.notice = Some("已应用，服务正在按界面配置重启".into());
                self.sync_inputs_from(&self.draft.clone(), window, cx);
                cx.notify();
            }
            Err(errors) => {
                self.error = Some(errors.join("；"));
                self.notice = None;
                cx.notify();
            }
        }
    }

    fn solidify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = match self.collected_config(cx) {
            Ok(cfg) => cfg,
            Err(errors) => {
                self.error = Some(errors.join("；"));
                self.notice = None;
                cx.notify();
                return;
            }
        };
        let path = std::path::PathBuf::from(&self.runtime.config_path);
        match config_store::save(&path, &cfg) {
            Ok(saved) => {
                self.draft = cfg;
                self.editing = false;
                self.error = None;
                self.notice = Some(format!("已写入 {}", saved.display()));
                self.sync_inputs_from(&self.draft.clone(), window, cx);
            }
            Err(e) => {
                self.error = Some(format!("固化失败：{:#}", e));
                self.notice = None;
            }
        }
        cx.notify();
    }
}

fn tray_menu_items() -> Vec<TrayMenuItem> {
    vec![
        TrayMenuItem::Action {
            label: "显示面板".into(),
            id: "show".into(),
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            label: "重启服务".into(),
            id: "restart".into(),
        },
        TrayMenuItem::Action {
            label: "打开配置目录".into(),
            id: "open_conf".into(),
        },
        TrayMenuItem::Separator,
        TrayMenuItem::Action {
            label: "退出程序".into(),
            id: "quit".into(),
        },
    ]
}

/// 托盘菜单可用 id（仅供测试校验菜单结构）。
#[cfg(test)]
pub fn tray_ids() -> Vec<String> {
    tray_menu_items()
        .into_iter()
        .filter_map(|item| match item {
            TrayMenuItem::Action { id, .. } => Some(id.to_string()),
            _ => None,
        })
        .collect()
}

fn open_config_dir() {
    let dir = crate::utils::exe_dir().join("conf");
    let target = if dir.exists() {
        dir
    } else {
        crate::utils::exe_dir()
    };
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(target).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = target;
    }
}

fn env_ms(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok())
}

/// 启动 GUI 主循环；该函数会阻塞直到用户退出。
pub fn run(ctx: GuiContext, _args: CliArgs) -> Result<()> {
    Application::new().run(move |cx: &mut App| {
        cx.set_quit_mode(QuitMode::Explicit);
        theme::install_theme(cx, theme::Theme::light());
        // 输入框需要初始化相关 action 才能响应键盘
        fc_ui::init(cx);

        cx.set_tray_icon(Some(TRAY_ICON));
        cx.set_tray_tooltip(&format!("密码管理系统 · {}", ctx.snapshot.address));
        cx.set_tray_menu(tray_menu_items());

        let hide_ms = env_ms("PWDMS_SMOKE_HIDE_MS");
        let show_ms = env_ms("PWDMS_SMOKE_SHOW_MS");
        let quit_ms = env_ms("PWDMS_SMOKE_QUIT_MS");

        let commands = ctx.commands.clone();
        let refresh = ctx.refresh.clone();
        let slot: Arc<Mutex<Option<WindowHandle<PanelView>>>> = Arc::new(Mutex::new(None));

        if hide_ms.is_some() || show_ms.is_some() || quit_ms.is_some() {
            let slot_for_smoke = slot.clone();
            let refresh_for_smoke = refresh.clone();
            let commands_for_smoke = commands.clone();
            cx.spawn(async move |async_cx| {
                if let Some(ms) = hide_ms {
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                    let existing = slot_for_smoke.lock().ok().and_then(|g| *g);
                    if let Some(handle) = existing {
                        let _ = handle.update(async_cx, |_, window, _| window.hide_window());
                    }
                    eprintln!("[smoke] 已隐藏窗口");
                }
                if let Some(ms) = show_ms {
                    let wait = ms.saturating_sub(hide_ms.unwrap_or(0));
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(wait))
                        .await;
                    async_cx
                        .update(|cx| {
                            show_window(
                                cx,
                                &slot_for_smoke,
                                refresh_for_smoke.clone(),
                                commands_for_smoke.clone(),
                            )
                        })
                        .ok();
                    eprintln!("[smoke] 已请求重新显示窗口");
                }
                if let Some(ms) = quit_ms {
                    let base = hide_ms.unwrap_or(0).max(show_ms.unwrap_or(0));
                    let wait = ms.saturating_sub(base);
                    async_cx
                        .background_executor()
                        .timer(Duration::from_millis(wait))
                        .await;
                    eprintln!("[smoke] 自动退出触发");
                    async_cx.update(|cx| cx.quit()).ok();
                }
            })
            .detach();
        }

        // 左键单击/双击托盘：显示面板
        {
            let slot = slot.clone();
            let refresh = refresh.clone();
            let commands = commands.clone();
            cx.on_tray_icon_event(move |event, cx| {
                if matches!(event, TrayIconEvent::LeftClick | TrayIconEvent::DoubleClick) {
                    show_window(cx, &slot, refresh.clone(), commands.clone());
                }
            });
        }

        // 右键菜单
        {
            let slot = slot.clone();
            let refresh = refresh.clone();
            let commands = commands.clone();
            cx.on_tray_menu_action(move |id, cx| match id.as_ref() {
                "show" => show_window(cx, &slot, refresh.clone(), commands.clone()),
                "restart" => {
                    let _ = commands.send(RuntimeCommand::Restart);
                    println!("[+]已请求重启服务");
                }
                "open_conf" => open_config_dir(),
                "quit" => {
                    println!("[-] 用户通过托盘退出程序");
                    cx.quit();
                }
                _ => {}
            });
        }

        show_window(cx, &slot, refresh.clone(), commands.clone());

        // 二次启动时唤回窗口：
        // 激活回调已在 main 中注册（只置原子标志，gpui 的 AsyncApp 不是 Send），
        // 这里由 GUI 线程的定时器轮询标志并把面板显示出来。
        {
            let slot_for_poll = slot.clone();
            let refresh_for_poll = refresh.clone();
            let commands_for_poll = commands.clone();
            cx.spawn(async move |async_cx| loop {
                async_cx
                    .background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if !crate::singleton::take_activate_request() {
                    continue;
                }
                let shown = async_cx
                    .update(|cx| {
                        show_window(
                            cx,
                            &slot_for_poll,
                            refresh_for_poll.clone(),
                            commands_for_poll.clone(),
                        );
                    })
                    .is_ok();
                if !shown {
                    break;
                }
            })
            .detach();
        }

        cx.activate(true);
    });
    Ok(())
}

fn show_window(
    cx: &mut App,
    slot: &Arc<Mutex<Option<WindowHandle<PanelView>>>>,
    refresh: Arc<dyn Fn() -> UiSnapshot + Send + Sync>,
    commands: Sender<RuntimeCommand>,
) {
    let existing = slot.lock().ok().and_then(|g| *g);
    if let Some(handle) = existing {
        let ok = handle
            .update(cx, |view, window, cx| {
                view.runtime = (view.refresh)();
                window.show_window();
                window.activate_window();
                cx.notify();
            })
            .is_ok();
        if ok {
            return;
        }
        if let Ok(mut guard) = slot.lock() {
            *guard = None;
        }
    }

    let bounds = Bounds::centered(None, size(px(760.0), px(720.0)), cx);
    let snapshot = (refresh)();
    let handle = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(520.0), px(360.0))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(SharedString::from("密码管理系统")),
                ..Default::default()
            }),
            ..Default::default()
        },
        |_, cx| {
            cx.new(|cx| {
                build_panel(snapshot.clone(), refresh.clone(), commands.clone(), cx)
            })
        },
    );

    match handle {
        Ok(handle) => {
            handle
                .update(cx, |_view, window, cx| {
                    window.on_window_should_close(cx, |window, _cx| {
                        window.hide_window();
                        println!("[+]面板已隐藏到托盘，服务继续运行");
                        false
                    });
                })
                .ok();
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(handle);
            }
            cx.activate(true);
        }
        Err(e) => eprintln!("[-] 打开面板失败: {:#}", e),
    }
}

fn build_panel(
    snapshot: UiSnapshot,
    refresh: Arc<dyn Fn() -> UiSnapshot + Send + Sync>,
    commands: Sender<RuntimeCommand>,
    cx: &mut Context<PanelView>,
) -> PanelView {
    let mut inputs = Vec::new();
    let fields = settings_form::build_fields(&snapshot.active);
    for field in &fields {
        let value = field.value.clone();
        let input = cx.new(|cx| InputState::new(cx).value(value.clone()));
        inputs.push((field.key.to_string(), input));
    }

    let view = PanelView {
        runtime: snapshot.clone(),
        refresh: Arc::new(move || refresh()),
        commands,
        inputs,
        draft: snapshot.active.clone(),
        error: None,
        notice: None,
        editing: false,
    };
    start_ticker(cx);
    view
}

/// 每秒刷新展示数据；用户正在编辑时不覆盖其输入。
fn start_ticker(cx: &mut Context<PanelView>) {
    let weak: WeakEntity<PanelView> = cx.weak_entity();
    cx.spawn(async move |_, async_cx| loop {
        async_cx
            .background_executor()
            .timer(Duration::from_secs(1))
            .await;
        let updated = weak.update(async_cx, |view, cx| {
            let latest = (view.refresh)();
            let editing = view.editing;
            view.runtime = latest;
            // 编辑中保持界面数据不变；否则跟随服务端当前生效配置
            if !editing {
                view.draft = view.runtime.active.clone();
            }
            cx.notify();
        });
        if updated.is_err() {
            break;
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_has_quit_and_restart() {
        let ids = tray_ids();
        assert!(ids.iter().any(|id| id == "quit"));
        assert!(ids.iter().any(|id| id == "restart"));
        // 已移除无效的「打开管理页」
        assert!(!ids.iter().any(|id| id == "open_web"));
    }

    #[test]
    fn status_label_is_only_normal_or_abnormal() {
        let mut snap = UiSnapshot::default();
        assert_eq!(snap.status_label(), "异常");
        snap.status = ServerStatus::Running;
        assert_eq!(snap.status_label(), "正常");
    }

}
