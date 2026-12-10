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
    // @Description: 打开配置面板（点击设置按钮）；再次点击会收起，切回默认资源视图
    // @param cx 视图上下文
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        // 已经在 Config 视图 → 切回默认 Resources（toggle 收起）
        let target = if self.center_view == CenterView::Config {
            CenterView::Resources
        } else {
            CenterView::Config
        };
        self.switch_center_view(target, cx);
    }

    // @Description: 切换明亮/黑暗主题
    // @param cx 视图上下文
    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_is_dark = !self.theme_is_dark;
        let theme = if self.theme_is_dark {
            Self::build_dark_theme()
        } else {
            Self::build_light_theme()
        };
        fc_ui::theme::install_theme(cx, theme);
        crate::logging::info("settings", format!("theme switched: dark={}", self.theme_is_dark));
        cx.notify();
    }

    // @Description: 设置开机自启（写入/删除 Windows 注册表 Run 键）
    // @param enabled 是否启用开机自启
    // @param cx 视图上下文
    pub(crate) fn set_auto_start(&mut self, enabled: bool, cx: &mut Context<Self>) {
        crate::logging::info("settings", format!("set_auto_start requested: {enabled}"));
        let ok = crate::system::set_auto_start(enabled);
        if ok {
            self.auto_start = enabled;
            let _ = settings_repo::set_bool_setting(&self.db, "auto_start", enabled);
            self.status_left = if enabled {
                "已开启开机自启".into()
            } else {
                "已关闭开机自启".into()
            };
            crate::logging::info("settings", format!("set_auto_start succeeded: {enabled}"));
        } else {
            self.status_left = if enabled {
                "开机自启设置失败".into()
            } else {
                "取消开机自启失败".into()
            };
            crate::logging::error("settings", format!("set_auto_start failed: {enabled}"));
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 设置程序启动时是否显示面板
    // @param enabled 是否显示
    // @param cx 视图上下文
    pub(crate) fn set_show_on_startup(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.show_on_startup = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "show_on_startup", enabled);
        crate::logging::info("settings", format!("show_on_startup = {enabled}"));
        cx.notify();
    }

    // @Description: 设置项目运行后是否关闭面板
    // @param enabled 是否关闭
    // @param cx 视图上下文
    pub(crate) fn set_hide_on_launch(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.hide_on_launch = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "hide_on_launch", enabled);
        crate::logging::info("settings", format!("hide_on_launch = {enabled}"));
        cx.notify();
    }

    // @Description: 设置失焦后是否关闭面板
    // @param enabled 是否关闭
    // @param cx 视图上下文
    pub(crate) fn set_hide_on_blur(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.hide_on_blur = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "hide_on_blur", enabled);
        crate::logging::info("settings", format!("hide_on_blur = {enabled}"));
        cx.notify();
    }

    // @Description: 设置关闭窗口时是否隐藏面板（不退出程序）
    // @param enabled 是否隐藏
    // @param cx 视图上下文
    pub(crate) fn set_hide_on_close(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.hide_on_close = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "hide_on_close", enabled);
        crate::logging::info("settings", format!("hide_on_close = {enabled}"));
        cx.notify();
    }

    // @Description: 设置主窗口是否始终置顶（默认关闭，与普通窗口一致）
    // @param enabled 是否置顶
    // @param cx 视图上下文
    pub(crate) fn set_main_always_on_top(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.main_always_on_top = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "main_window_always_on_top", enabled);
        // 在主窗口自身的事件回调里调用 update_window 会失败（窗口正在被更新），
        // 这里只标记为待应用，由渲染阶段用真实窗口设置层级。
        self.main_topmost_applied = None;
        crate::logging::info("settings", format!("main_window_always_on_top = {enabled}"));
        self.status_left = if enabled {
            "主窗口已置顶".into()
        } else {
            "主窗口已取消置顶".into()
        };
        self.refresh_status_bar(cx);
        cx.notify();
    }

    pub(crate) fn set_sticky_opacity(&mut self, value: f32, cx: &mut Context<Self>) {
        self.sticky_opacity = value.clamp(0.1, 1.0);
        let _ = settings_repo::set_f32_setting(&self.db, "sticky_opacity", self.sticky_opacity);
        self.sync_sticky_style(cx);
        cx.notify();
    }

    // @Description: 设置贴屏「背景透明度」：只影响背景，不影响文字与图片
    // @param value 0.0-1.0，0 表示背景完全透明
    // @param cx 视图上下文
    pub(crate) fn set_sticky_background_opacity(&mut self, value: f32, cx: &mut Context<Self>) {
        self.sticky_background_opacity = value.clamp(0.0, 1.0);
        let _ = settings_repo::set_f32_setting(
            &self.db,
            "sticky_background_opacity",
            self.sticky_background_opacity,
        );
        self.sync_sticky_style(cx);
        cx.notify();
    }

    pub(crate) fn set_sticky_movable(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.sticky_movable = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "sticky_movable", enabled);
        self.sync_sticky_style(cx);
        cx.notify();
    }

    pub(crate) fn set_sticky_click_through(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.sticky_click_through = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "sticky_click_through", enabled);
        self.sync_sticky_style(cx);
        cx.notify();
    }

    // @Description: 设置贴屏激活热键（按住后显示标题/关闭键并允许移动、缩放、滚动）
    // @param key 激活键
    // @param cx 视图上下文
    pub(crate) fn set_sticky_activation_key(
        &mut self,
        key: StickyActivationKey,
        cx: &mut Context<Self>,
    ) {
        self.sticky_activation_key = key;
        let _ = settings_repo::set_setting(&self.db, "sticky_activation_key", key.setting_value());
        self.sync_sticky_style(cx);
        cx.notify();
    }

    // @Description: 设置资源项是否需要双击才触发打开
    // @param enabled true=双击打开，false=单击打开
    pub(crate) fn set_resource_double_click_to_open(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.resource_double_click_to_open = enabled;
        let _ = settings_repo::set_bool_setting(
            &self.db,
            "resource_double_click_to_open",
            enabled,
        );
        self.status_left = if enabled {
            "资源打开方式：双击".into()
        } else {
            "资源打开方式：单击".into()
        };
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 切换布局锁。锁定后资源与分组的增删改、移动、排序都不可执行。
    // @param locked 是否锁定
    pub(crate) fn set_layout_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.layout_locked = locked;
        let _ = settings_repo::set_bool_setting(&self.db, "layout_locked", locked);
        self.status_left = if locked {
            "布局已锁定：资源和分组暂不可变更".into()
        } else {
            "布局已解锁".into()
        };
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 写入类操作的统一守卫；锁定时提示并返回 false。
    // @return true 表示当前允许修改布局
    pub(crate) fn ensure_layout_editable(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.layout_locked {
            return true;
        }
        self.status_left = "布局已锁定，请先点击目录标题栏的锁按钮解锁".into();
        self.refresh_status_bar(cx);
        false
    }

    // @Description: 开关系统性能采集：开启时启动后台采集线程，关闭时结束线程并清空数据
    // @param enabled 是否采集
    // @param cx 视图上下文
    pub(crate) fn set_perf_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.perf_enabled = enabled;
        let _ = settings_repo::set_bool_setting(&self.db, "perf_enabled", enabled);
        if enabled {
            if self.perf_monitor.is_none() {
                self.perf_monitor = Some(Arc::new(crate::perf_monitor::PerfMonitor::start()));
            }
        } else {
            // 显式调用 stop，Drop 时再兜底，确保线程尽快退出
            if let Some(monitor) = self.perf_monitor.take() {
                monitor.stop();
            }
            self.perf = crate::perf_monitor::PerfSample::default();
        }
        crate::logging::info("settings", format!("perf_enabled = {enabled}"));
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 进入热键录入状态并聚焦录入框
    pub(crate) fn begin_hotkey_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hotkey_recording = true;
        self.hotkey_draft = None;
        self.status_left = "热键录入中：请按下组合键，然后点击确认".into();
        window.focus(&self.hotkey_input_focus);
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 记录一次按键组合（仅录入状态生效）
    pub(crate) fn record_hotkey(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if !self.hotkey_recording || event.is_held {
            return;
        }
        match hotkey_from_keystroke(&event.keystroke) {
            Some((combo, label)) => {
                self.hotkey_draft = Some((combo, label.clone().into()));
                self.status_left = format!("已录入：{label}，点击确认保存").into();
            }
            None => {
                self.hotkey_draft = None;
                self.status_left = "无效热键：请至少按下一个修饰键（Ctrl/Alt/Shift/Win）+ 普通键".into();
            }
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 确认热键：先做冲突检测，成功才保存，失败保持录入状态
    pub(crate) fn confirm_hotkey_recording(&mut self, cx: &mut Context<Self>) {
        let Some((combo, label)) = self.hotkey_draft.clone() else {
            self.status_left = "请先按下要设置的组合键".into();
            self.refresh_status_bar(cx);
            cx.notify();
            return;
        };
        match self.hotkey.set_hotkey(combo) {
            Ok(()) => {
                let _ = settings_repo::set_setting(&self.db, "hotkey", label.as_ref());
                self.hotkey_combo = combo;
                self.hotkey_label = label.clone();
                self.hotkey_recording = false;
                self.hotkey_draft = None;
                self.status_left = format!("热键已保存：{label}").into();
                crate::logging::info("settings", format!("hotkey saved: {label}"));
            }
            Err(code) => {
                self.status_left = format!("热键冲突或注册失败（{code}），请重新录入").into();
                crate::logging::warn("settings", format!("hotkey conflict: {label}, code={code}"));
                self.show_hotkey_conflict_dialog(label.as_ref(), code, cx);
            }
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 弹出热键冲突提示
    fn show_hotkey_conflict_dialog(
        &mut self,
        label: &str,
        code: i32,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity();
        let description = format!(
            "组合键「{label}」已被系统或其他程序占用（错误码 {code}）。\n请重新按下一个组合键，然后点击确认。"
        );
        let dialog = cx.new(|cx| {
            Dialog::new(cx)
                .title("热键冲突")
                .description(description)
                .size(DialogSize::Sm)
                .show_close_button(true)
                .on_close(move |_window, cx| {
                    this.update(cx, |this, cx| this.close_settings_dialog(cx));
                })
        });
        self.settings_dialog = Some(dialog);
    }

    // @Description: 关闭通用设置对话框
    pub(crate) fn close_settings_dialog(&mut self, cx: &mut Context<Self>) {
        self.settings_dialog = None;
        cx.notify();
    }

    // @Description: 设置自定义 sqlite3.dll 路径（保存在 toolbox.ini，重启后生效）
    // @param value dll 路径，留空表示使用 lib 目录下的自带版本
    // @param cx 视图上下文
    pub(crate) fn set_sqlite_dll_path(&mut self, value: &str, cx: &mut Context<Self>) {
        self.sqlite_dll_path = value.to_string();
        match crate::paths::write_ini("sqlite_dll", value) {
            Ok(()) => self.status_left = "sqlite3.dll 路径已保存，重启后生效".into(),
            Err(e) => self.status_left = format!("保存失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 保存邮件提醒的 SMTP 配置；密码用 DPAPI 加密写入 toolbox.ini
    // @param cx 视图上下文
    pub(crate) fn save_smtp_settings(&mut self, cx: &mut Context<Self>) {
        let read = |entity: &Entity<InputState>| entity.read(cx).content.trim().to_string();
        let server = read(&self.smtp_server_input);
        let port = read(&self.smtp_port_input)
            .parse::<u16>()
            .unwrap_or(465);
        let user = read(&self.smtp_user_input);
        let password = read(&self.smtp_password_input);
        let from = read(&self.smtp_from_input);
        match crate::reminder::save_smtp_config(&server, port, self.smtp_tls, &user, &password, &from)
        {
            Ok(()) => {
                if !password.is_empty() {
                    self.smtp_password_input
                        .update(cx, |state, _| state.content = SharedString::default());
                }
                self.status_left = "邮件提醒配置已保存".into();
            }
            Err(e) => self.status_left = format!("保存邮件配置失败：{e}").into(),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 设置日志等级
    // @param level 日志等级
    // @param cx 视图上下文
    pub(crate) fn set_log_level(
        &mut self,
        level: crate::logging::LogLevel,
        cx: &mut Context<Self>,
    ) {
        let old = crate::logging::level();
        let message = format!("log level: {} -> {}", old.as_str(), level.as_str());
        if old >= level {
            crate::logging::info("settings", &message);
        }
        self.log_level = level;
        let _ = settings_repo::set_setting(&self.db, "log_level", level.as_str());
        crate::logging::set_level(level);
        if old < level {
            crate::logging::info("settings", &message);
        }
        self.status_left = format!("日志等级：{}", level.label()).into();
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 应用透明度到窗口
    // @param opacity 透明度 0.0-1.0
    // @param cx 视图上下文
    pub(crate) fn apply_opacity(&mut self, opacity: f32, cx: &mut Context<Self>) {
        // 步进为 1%，做两位小数取整，避免浮点误差累积成 0.70000005 这类值
        self.opacity = (opacity.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        let _ = settings_repo::set_f32_setting(&self.db, "opacity", self.opacity);
        crate::logging::info("settings", format!("opacity = {:.2}", self.opacity));
        cx.notify();
    }

    // @Description: 构建深色主题配色
    pub(crate) fn build_dark_theme() -> fc_ui::theme::Theme {
        let mut theme = fc_ui::theme::Theme::dark();
        let tokens = &mut theme.tokens;
        tokens.background = gpui::rgb(0x222329).into();
        tokens.foreground = gpui::rgb(0xe8e8ee).into();
        tokens.card = gpui::rgb(0x26272d).into();
        tokens.card_foreground = gpui::rgb(0xf2f2f6).into();
        tokens.popover = gpui::rgb(0x2b2c33).into();
        tokens.popover_foreground = gpui::rgb(0xf2f2f6).into();
        tokens.muted = gpui::rgb(0x2e2f37).into();
        tokens.muted_foreground = gpui::rgb(0x9a9aa5).into();
        tokens.accent = gpui::rgb(0x3a3c46).into();
        tokens.accent_foreground = gpui::rgb(0xffffff).into();
        tokens.primary = gpui::rgb(0xf2f2f6).into();
        tokens.primary_foreground = gpui::rgb(0x17181c).into();
        tokens.secondary = gpui::rgb(0x34363f).into();
        tokens.secondary_foreground = gpui::rgb(0xf2f2f6).into();
        tokens.destructive = gpui::rgb(0xff5c5c).into();
        tokens.destructive_foreground = gpui::rgb(0xffffff).into();
        tokens.border = gpui::rgb(0x3a3b42).into();
        tokens.input = gpui::rgb(0x2c2d34).into();
        tokens.ring = gpui::rgb(0x5b8cff).into();
        theme
    }

    // @Description: 构建明亮主题配色
    pub(crate) fn build_light_theme() -> fc_ui::theme::Theme {
        let mut theme = fc_ui::theme::Theme::light();
        let tokens = &mut theme.tokens;
        tokens.background = gpui::rgb(0xf5f5f7).into();
        tokens.foreground = gpui::rgb(0x1a1a1e).into();
        tokens.card = gpui::rgb(0xffffff).into();
        tokens.card_foreground = gpui::rgb(0x1a1a1e).into();
        tokens.popover = gpui::rgb(0xffffff).into();
        tokens.popover_foreground = gpui::rgb(0x1a1a1e).into();
        tokens.muted = gpui::rgb(0xe8e8ec).into();
        tokens.muted_foreground = gpui::rgb(0x6b6b75).into();
        tokens.accent = gpui::rgb(0xe0e0e8).into();
        tokens.accent_foreground = gpui::rgb(0x1a1a1e).into();
        tokens.primary = gpui::rgb(0x1a1a1e).into();
        tokens.primary_foreground = gpui::rgb(0xffffff).into();
        tokens.secondary = gpui::rgb(0xe8e8ec).into();
        tokens.secondary_foreground = gpui::rgb(0x1a1a1e).into();
        tokens.destructive = gpui::rgb(0xff5c5c).into();
        tokens.destructive_foreground = gpui::rgb(0xffffff).into();
        tokens.border = gpui::rgb(0xd4d4dc).into();
        tokens.input = gpui::rgb(0xe8e8ec).into();
        tokens.ring = gpui::rgb(0x5b8cff).into();
        theme
    }

}
