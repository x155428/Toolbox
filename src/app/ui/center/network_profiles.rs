#![allow(unused_imports)]
use std::time::{SystemTime, UNIX_EPOCH};

use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::icon::Icon;
use fc_ui::components::input::{Input, InputSize, InputVariant};
use fc_ui::components::input_state::InputState;
use fc_ui::components::radio::{Radio, RadioGroup};
use fc_ui::components::select::{Select, SelectOption};
use fc_ui::components::toggle::{LabelSide, Toggle, ToggleSize};
use fc_ui::theme::Theme;
use gpui::*;
use gpui::InteractiveElement;

use crate::network_adapter::{self, AdapterProfile};
use crate::app::net_popup;
use crate::app::*;

impl ToolboxApp {
    fn np_field(
        &self,
        label: &str,
        input: &Entity<InputState>,
        theme: &Theme,
    ) -> AnyElement {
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
            .child(Input::new(input).w_full().size(InputSize::Sm))
            .into_any_element()
    }

    // @Description: 打开网卡配置工具，刷新网卡列表与预配置，并更新托盘菜单
    pub(crate) fn open_network_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.np_adapters = network_adapter::list_adapters();
        self.np_profiles = network_adapter::load_profiles(&self.db);
        self.fill_profile_adapter_names();
        self.np_active_id = network_adapter::load_active_id(&self.db);
        self.np_status = "".into();
        let first = self
            .np_active_id
            .as_ref()
            .or_else(|| self.np_profiles.first().map(|p| &p.id))
            .cloned();
        self.np_renaming_id = None;
        if let Some(id) = first {
            self.select_network_profile(&id, window, cx);
        } else {
            self.rebuild_adapter_select(cx);
        }
        network_adapter::sync_tray(cx, &self.np_profiles, self.np_active_id.as_deref());
        self.switch_center_view(CenterView::NetworkProfiles, cx);
    }

    // @Description: 选中配置槽位并回填编辑表单
    pub(crate) fn select_network_profile(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.np_profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.np_editing_id = Some(profile.id.clone());
        self.fill_network_form(&profile, window, cx);
        cx.notify();
    }

    fn fill_network_form(
        &mut self,
        profile: &AdapterProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 网关列表在表单里用逗号分隔展示；跃点数为接口跃点数，留空 = 自动
        let gateway_addresses = profile
            .gateways
            .iter()
            .map(|address| address.trim().to_string())
            .collect::<Vec<_>>()
            .join(",");
        let metric_text = profile
            .metric
            .map(|value| value.to_string())
            .unwrap_or_default();
        // 输入框存 GUID（持久标识）；旧配置只有友好名称时回填名称
        let adapter_value = if profile.adapter_guid.trim().is_empty() {
            profile.adapter.clone()
        } else {
            profile.adapter_guid.clone()
        };
        let fields = [
            (self.np_name_input.clone(), profile.name.clone()),
            (self.np_adapter_input.clone(), adapter_value),
            (self.np_ip_input.clone(), profile.ip.clone()),
            (self.np_mask_input.clone(), profile.mask.clone()),
            (self.np_gateway_input.clone(), gateway_addresses),
            (self.np_metric_input.clone(), metric_text),
            (self.np_dns1_input.clone(), profile.dns1.clone()),
            (self.np_dns2_input.clone(), profile.dns2.clone()),
        ];
        self.np_ip_enabled = profile.ip_enabled;
        self.np_dhcp = profile.dhcp;
        self.np_dns_enabled = profile.dns_enabled;
        self.np_dns_dhcp = profile.dns_dhcp;
        for (input, value) in fields {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.rebuild_adapter_select(cx);
    }

    // @Description: 根据当前网卡列表重建下拉框选项并选中配置中的网卡；
    //               选项值是 GUID（持久标识），旧配置存的友好名称会映射到同名网卡
    fn rebuild_adapter_select(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity();
        let adapter_input = self.np_adapter_input.clone();
        let current = adapter_input.read(cx).content().trim().to_string();

        let mut options = vec![SelectOption::new(
            String::new(),
            "自动选择（当前连接网卡）",
        )];
        for adapter in &self.np_adapters {
            let value = if adapter.guid.is_empty() { adapter.name.clone() } else { adapter.guid.clone() };
            let label = if adapter.up {
                adapter.name.clone()
            } else {
                format!("{}（未连接）", adapter.name)
            };
            options.push(SelectOption::new(value, label));
        }
        let selected = if current.is_empty() {
            None
        } else {
            let exact = options.iter().position(|option| option.value == current);
            exact
                .or_else(|| {
                    // 旧配置只存了友好名称：映射到当前同名网卡的 GUID
                    self.np_adapters
                        .iter()
                        .position(|adapter| adapter.name == current)
                        .map(|position| position + 1)
                })
                .or_else(|| {
                    options.push(SelectOption::new(
                        current.clone(),
                        format!("{current}（未检测到）"),
                    ));
                    Some(options.len() - 1)
                })
        };

        self.np_adapter_select = cx.new(|cx| {
            Select::new(cx)
                .options(options)
                .selected_index(selected)
                .placeholder("选择网卡")
                .on_change(move |value, window, cx| {
                    let adapter_input = adapter_input.clone();
                    adapter_input.update(cx, |input, cx| {
                        input.set_value(value.clone(), window, cx)
                    });
                    this.update(cx, |_, cx| cx.notify());
                })
                .w_full()
        });
    }

    /// 回填配置里缺失的网卡友好名称：旧配置只存 GUID 时，弹窗与列表也能显示网卡名
    fn fill_profile_adapter_names(&mut self) {
        for profile in &mut self.np_profiles {
            if !profile.adapter.trim().is_empty() || profile.adapter_guid.trim().is_empty() {
                continue;
            }
            if let Some(adapter) = self
                .np_adapters
                .iter()
                .find(|adapter| guid_eq(&adapter.guid, &profile.adapter_guid))
            {
                profile.adapter = adapter.name.clone();
            }
        }
    }

    // @Description: 重新枚举网卡（热插拔 / 新增虚拟网卡后无需重开页面）
    pub(crate) fn refresh_network_adapters(&mut self, cx: &mut Context<Self>) {
        self.np_adapters = network_adapter::list_adapters();
        self.rebuild_adapter_select(cx);
        self.np_status = format!("已刷新，检测到 {} 块网卡", self.np_adapters.len()).into();
        cx.notify();
    }

    /// 状态文字颜色：失败时用警示色，避免错误信息与普通提示混在一起。
    fn np_status_color(&self, theme: &Theme) -> Hsla {
        if self.np_status.starts_with("保存失败")
            || self.np_status.starts_with("应用失败")
            || self.np_status.starts_with("删除失败")
            || self.np_status.starts_with("重命名失败")
        {
            theme.tokens.destructive
        } else {
            theme.tokens.muted_foreground
        }
    }

    // @Description: 新建一个空白配置槽位
    pub(crate) fn new_network_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.np_editing_id = None;
        self.fill_network_form(&AdapterProfile::new(), window, cx);
        self.np_status = "新配置尚未保存".into();
        cx.notify();
    }

    // @Description: 配置列表右键菜单：打开「应用 / 重命名 / 删除」菜单
    pub(crate) fn open_network_profile_menu(
        &mut self,
        id: String,
        name: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.np_editing_id = Some(id.clone());
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::NetworkProfile { id, name },
        });
        cx.notify();
    }

    // @Description: 右键菜单「重命名」：在配置列表行内编辑名称
    pub(crate) fn begin_rename_network_profile(
        &mut self,
        id: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.np_renaming_id = Some(id.to_string());
        self.np_rename_input.update(cx, |input, cx| {
            input.set_value(name.to_string(), window, cx)
        });
        cx.notify();
    }

    // @Description: 提交配置列表行内重命名
    pub(crate) fn commit_network_profile_rename(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.np_renaming_id.clone() else {
            return;
        };
        let new_name = self.np_rename_input.read(cx).content().trim().to_string();
        self.np_renaming_id = None;
        if new_name.is_empty() {
            self.np_status = "配置名称不能为空".into();
            cx.notify();
            return;
        }
        if self.profile_name_taken(&new_name, &id) {
            self.np_status = format!("重命名失败：已存在名为「{new_name}」的配置").into();
            cx.notify();
            return;
        }
        // 先写库、成功后再更新内存
        let mut next = self.np_profiles.clone();
        let Some(profile) = next.iter_mut().find(|p| p.id == id) else {
            cx.notify();
            return;
        };
        profile.name = new_name.clone();
        if let Err(e) = network_adapter::save_profiles(&self.db, &next) {
            self.np_status = format!("重命名失败：{e}").into();
        } else {
            self.np_profiles = next;
            self.np_status = format!("已重命名为「{new_name}」").into();
            if self.np_editing_id.as_deref() == Some(id.as_str()) {
                // 替换输入实体，避免没有 Window 句柄时同步表单名称
                self.np_name_input =
                    cx.new(|cx| plain_input_state(cx).value(new_name.clone()));
            }
            network_adapter::sync_tray(cx, &self.np_profiles, self.np_active_id.as_deref());
        }
        cx.notify();
    }

    // @Description: 右键菜单「删除」：删除指定 id 的配置
    pub(crate) fn delete_network_profile_by_id(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.np_editing_id = Some(id.to_string());
        self.delete_network_profile(window, cx);
    }

    // @Description: 判断文本是否为 36 位 GUID（无花括号），用于区分「按 GUID 绑定」与「按名称匹配」的旧配置
    fn is_guid_text(value: &str) -> bool {
        let bytes = value.as_bytes();
        bytes.len() == 36
            && bytes.iter().filter(|byte| **byte == b'-').count() == 4
            && bytes.iter().all(|byte| byte.is_ascii_hexdigit() || *byte == b'-')
    }

    fn read_network_form(&self, cx: &App) -> Result<AdapterProfile, String> {
        let mut profile = AdapterProfile::new();
        profile.id = self.np_editing_id.clone().unwrap_or_default();
        profile.name = self.np_name_input.read(cx).content().trim().to_string();
        let adapter_value = self.np_adapter_input.read(cx).content().trim().to_string();
        if Self::is_guid_text(&adapter_value) {
            profile.adapter_guid = adapter_value.clone();
            profile.adapter = self
                .np_adapters
                .iter()
                .find(|adapter| adapter.guid == adapter_value)
                .map(|adapter| adapter.name.clone())
                .unwrap_or_default();
        } else if !adapter_value.is_empty() {
            // 旧配置只有友好名称：能唯一匹配到当前网卡时顺手升级为 GUID（网卡改名后仍可定位）
            let mut matches = self
                .np_adapters
                .iter()
                .filter(|adapter| adapter.name == adapter_value);
            match (matches.next(), matches.next()) {
                (Some(adapter), None) if !adapter.guid.is_empty() => {
                    profile.adapter_guid = adapter.guid.clone();
                    profile.adapter = adapter.name.clone();
                }
                // 匹配不到或有重名：保留名称，由服务端按名称匹配并给出明确错误
                _ => profile.adapter = adapter_value,
            }
        }
        profile.ip_enabled = self.np_ip_enabled;
        profile.dhcp = self.np_dhcp;
        profile.ip = self.np_ip_input.read(cx).content().to_string();
        profile.mask = self.np_mask_input.read(cx).content().to_string();
        // 网关支持多个：半角 / 全角逗号、分号都能分隔，粘贴多行时也按空白断开
        let addresses: Vec<String> = self
            .np_gateway_input
            .read(cx)
            .content()
            .split([',', '，', ';', '；', '\n', '\r', '\t'])
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect();
        profile.gateways = addresses;
        // 接口跃点数：留空 = 自动跃点；非数字直接报错，不再提示成「跃点数 0」
        let metric_text = self.np_metric_input.read(cx).content().trim().to_string();
        profile.metric = if metric_text.is_empty() {
            None
        } else {
            Some(metric_text.parse::<u32>().map_err(|_| {
                format!(
                    "跃点数必须是 {}~{} 的整数：{metric_text}",
                    network_adapter::METRIC_MIN,
                    network_adapter::METRIC_MAX
                )
            })?)
        };
        profile.dns_enabled = self.np_dns_enabled;
        profile.dns_dhcp = self.np_dns_dhcp;
        profile.dns1 = self.np_dns1_input.read(cx).content().trim().to_string();
        profile.dns2 = self.np_dns2_input.read(cx).content().trim().to_string();
        Ok(profile)
    }

    /// 配置名称是否已被其它配置占用（忽略大小写；托盘菜单里重名无法区分）。
    fn profile_name_taken(&self, name: &str, exclude_id: &str) -> bool {
        self.np_profiles
            .iter()
            .any(|p| p.id != exclude_id && p.name.trim().eq_ignore_ascii_case(name))
    }

    // @Description: 保存当前编辑的预配置，并同步托盘菜单
    pub(crate) fn save_network_profile(&mut self, cx: &mut Context<Self>) {
        let mut profile = match self.read_network_form(cx) {
            Ok(profile) => profile,
            Err(e) => {
                self.np_status = format!("保存失败：{e}").into();
                cx.notify();
                return;
            }
        };
        if let Err(e) = network_adapter::validate_profile(&profile) {
            self.np_status = format!("保存失败：{e}").into();
            cx.notify();
            return;
        }
        if self.profile_name_taken(&profile.name, &profile.id) {
            self.np_status = format!("保存失败：已存在名为「{}」的配置", profile.name).into();
            cx.notify();
            return;
        }
        if profile.id.is_empty() {
            profile.id = Self::new_profile_id(&self.np_profiles);
        }
        // 先写库、成功后再更新内存：写库失败时列表与数据库保持一致
        let mut next = self.np_profiles.clone();
        if let Some(existing) = next.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile.clone();
        } else {
            next.push(profile.clone());
        }
        if let Err(e) = network_adapter::save_profiles(&self.db, &next) {
            self.np_status = format!("保存失败：{e}").into();
            cx.notify();
            return;
        }
        self.np_profiles = next;
        self.np_editing_id = Some(profile.id);
        self.np_status = format!("已保存「{}」", profile.name).into();
        network_adapter::sync_tray(cx, &self.np_profiles, self.np_active_id.as_deref());
        cx.notify();
    }

    /// 生成不重复的配置 id（同一毫秒内连续新建也不会撞号）。
    fn new_profile_id(profiles: &[AdapterProfile]) -> String {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut id = format!("np-{millis}");
        let mut suffix = 1;
        while profiles.iter().any(|p| p.id == id) {
            id = format!("np-{millis}-{suffix}");
            suffix += 1;
        }
        id
    }

    // @Description: 删除当前选中的预配置
    pub(crate) fn delete_network_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.np_editing_id.clone() else {
            self.np_status = "请先选择要删除的配置".into();
            cx.notify();
            return;
        };
        // 先写库、成功后再更新内存与生效标记，避免删除失败时列表已经被移除
        let mut next_profiles = self.np_profiles.clone();
        next_profiles.retain(|p| p.id != id);
        if let Err(e) = network_adapter::save_profiles(&self.db, &next_profiles) {
            self.np_status = format!("删除失败：{e}").into();
            cx.notify();
            return;
        }
        self.np_profiles = next_profiles;
        if self.np_renaming_id.as_deref() == Some(id.as_str()) {
            self.np_renaming_id = None;
        }
        if self.np_active_id.as_deref() == Some(id.as_str()) {
            self.np_active_id = None;
            network_adapter::save_active_id(&self.db, None);
        }
        let next = self.np_profiles.first().map(|p| p.id.clone());
        self.np_editing_id = None;
        if let Some(next) = next {
            self.select_network_profile(&next, window, cx);
        } else {
            self.fill_network_form(&AdapterProfile::new(), window, cx);
        }
        self.np_status = "已删除配置".into();
        network_adapter::sync_tray(cx, &self.np_profiles, self.np_active_id.as_deref());
        cx.notify();
    }

    // @Description: 应用指定 id 的预配置（托盘右键菜单调用）
    pub(crate) fn apply_network_profile_from_tray(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.np_profiles.iter().any(|p| p.id == id) {
            // 托盘可能在窗口尚未打开时触发，从数据库重新加载
            self.np_profiles = network_adapter::load_profiles(&self.db);
        }
        if self.np_adapters.is_empty() {
            // 没打开过配置页时没有网卡列表；进度弹窗需要友好名称，这里补一次枚举
            self.np_adapters = network_adapter::list_adapters();
        }
        self.fill_profile_adapter_names();
        let Some(profile) = self.np_profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.apply_loaded_profile(&profile, cx);
    }

    // @Description: 后台线程应用指定配置；期间弹出进度小窗反馈，结束后回主线程更新状态
    fn apply_loaded_profile(&mut self, profile: &AdapterProfile, cx: &mut Context<Self>) {
        if self.np_applying_id.is_some() {
            self.np_status = "已有配置正在应用，请稍候".into();
            cx.notify();
            return;
        }
        let profile = profile.clone();
        self.np_applying_id = Some(profile.id.clone());
        self.np_status = format!("正在应用「{}」…", profile.name).into();
        // 托盘切换时主窗口不开，页面里的状态文字看不到：用独立置顶小窗显示进度与结果
        if let Some(old) = self.np_popup.take() {
            net_popup::close(old, cx);
        }
        self.np_popup = match net_popup::open(cx, &profile) {
            Ok(handle) => Some(handle),
            Err(e) => {
                crate::logging::warn("network", format!("进度弹窗打开失败：{e}"));
                None
            }
        };
        cx.notify();
        crate::logging::info("network", format!("开始应用配置「{}」", profile.name));

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                // 管道 / WMI 调用与回读等待都是阻塞操作，放到后台执行器，不占 UI 线程
                let task_profile = profile.clone();
                let result = cx
                    .background_spawn(async move { network_adapter::apply_profile(&task_profile) })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.finish_apply_profile(&profile, result, cx)
                });
            }
        })
        .detach();
    }

    // @Description: 应用结束后回到主线程：更新生效配置、状态文字、进度弹窗与托盘菜单
    fn finish_apply_profile(
        &mut self,
        profile: &AdapterProfile,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        self.np_applying_id = None;
        match &result {
            Ok(message) => {
                crate::logging::info(
                    "network",
                    format!("配置「{}」应用完成：{message}", profile.name),
                );
                self.np_active_id = Some(profile.id.clone());
                network_adapter::save_active_id(&self.db, Some(&profile.id));
                self.np_status = message.clone().into();
            }
            Err(e) => {
                crate::logging::warn("network", format!("配置「{}」应用失败：{e}", profile.name));
                self.np_status = format!("应用失败：{e}").into();
            }
        }
        network_adapter::sync_tray(cx, &self.np_profiles, self.np_active_id.as_deref());
        if let Some(handle) = self.np_popup.take() {
            net_popup::finish(handle, result, cx);
        } else {
            // 弹窗没开成时退回系统通知
            let title = format!("网卡配置「{}」", profile.name);
            let body = self.np_status.to_string();
            if let Err(e) = cx.show_notification(&title, &body) {
                crate::logging::warn("network", format!("系统通知发送失败：{e}"));
            }
        }
        cx.notify();
    }

    // @Description: 应用当前表单中的预配置：先把表单内容落库（已有配置同样保存），再交给后台应用
    pub(crate) fn apply_network_profile(&mut self, cx: &mut Context<Self>) {
        let mut profile = match self.read_network_form(cx) {
            Ok(profile) => profile,
            Err(e) => {
                self.np_status = format!("应用失败：{e}").into();
                cx.notify();
                return;
            }
        };
        if let Err(e) = network_adapter::validate_profile(&profile) {
            self.np_status = format!("应用失败：{e}").into();
            cx.notify();
            return;
        }
        if self.profile_name_taken(&profile.name, &profile.id) {
            self.np_status = format!("应用失败：已存在名为「{}」的配置", profile.name).into();
            cx.notify();
            return;
        }
        if profile.id.is_empty() {
            profile.id = Self::new_profile_id(&self.np_profiles);
        }

        // 「保存并应用」对已有配置也要保存：否则表单里的修改只应用、不落库，
        // 下次打开页面又被旧配置覆盖。写库失败则中止应用，避免界面与库不一致。
        let mut next = self.np_profiles.clone();
        if let Some(existing) = next.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile.clone();
        } else {
            next.push(profile.clone());
        }
        if let Err(e) = network_adapter::save_profiles(&self.db, &next) {
            self.np_status = format!("应用失败：保存配置失败：{e}").into();
            cx.notify();
            return;
        }
        self.np_profiles = next;
        self.np_editing_id = Some(profile.id.clone());
        network_adapter::sync_tray(cx, &self.np_profiles, self.np_active_id.as_deref());
        self.apply_loaded_profile(&profile, cx);
    }

    // @Description: 中栏网卡配置页：左侧配置槽位列表 + 右侧编辑区
    pub(crate) fn network_profiles_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        theme: &Theme,
    ) -> AnyElement {
        let this_new = cx.entity();
        let this_save = cx.entity();
        let this_delete = cx.entity();
        let this_apply = cx.entity();
        let this_refresh_adapters = cx.entity();
        let this_ip_enabled = cx.entity();
        let this_dhcp = cx.entity();
        let this_dns_enabled = cx.entity();
        let this_dns_mode = cx.entity();

        let profile_rows: Vec<AnyElement> = self
            .np_profiles
            .iter()
            .map(|profile| {
                let id = profile.id.clone();
                let name = profile.name.clone();
                let selected = self.np_editing_id.as_deref() == Some(id.as_str());
                let active = self.np_active_id.as_deref() == Some(id.as_str());
                let renaming = self.np_renaming_id.as_deref() == Some(id.as_str());
                let this_select = cx.entity();
                let this_menu = cx.entity();
                let this_commit_enter = cx.entity();
                let this_commit_button = cx.entity();
                let menu_id = id.clone();
                let menu_name = name.clone();
                let select_id = id.clone();

                let content = if renaming {
                    Input::new(&self.np_rename_input)
                        .size(InputSize::Sm)
                        .w_full()
                        .on_enter(move |_value, cx| {
                            let this = this_commit_enter.clone();
                            this.update(cx, |this, cx| this.commit_network_profile_rename(cx));
                        })
                        .into_any_element()
                } else {
                    div()
                        .text_sm()
                        .text_color(theme.tokens.foreground)
                        .child(name)
                        .into_any_element()
                };

                let trailing = if renaming {
                    Button::new(format!("np-rename-ok-{id}"), "确定")
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Sm)
                        .on_click(move |_event, _window, cx| {
                            let this = this_commit_button.clone();
                            this.update(cx, |this, cx| this.commit_network_profile_rename(cx));
                        })
                        .into_any_element()
                } else if active {
                    Icon::new("check")
                        .size(px(14.))
                        .color(theme.tokens.ring)
                        .into_any_element()
                } else {
                    div().into_any_element()
                };

                div()
                    .flex_none()
                    .h(px(34.))
                    .px_2()
                    .mb_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected { theme.tokens.ring } else { theme.tokens.border })
                    .bg(if selected { theme.tokens.accent } else { theme.tokens.background })
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                        let this = this_select.clone();
                        let id = select_id.clone();
                        this.update(cx, |this, cx| this.select_network_profile(&id, window, cx));
                    })
                    .on_mouse_down(MouseButton::Right, move |event, _window, cx| {
                        let this = this_menu.clone();
                        let id = menu_id.clone();
                        let name = menu_name.clone();
                        this.update(cx, |this, cx| {
                            this.open_network_profile_menu(id, name, event.position, cx)
                        });
                    })
                    .child(content)
                    .child(trailing)
                    .into_any_element()
            })
            .collect();

        let list = div()
            .flex_none()
            .w(px(248.))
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
                            .child("配置列表"),
                    )
                    .child(
                        Button::new("np-new", "")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Icon)
                            .icon("plus")
                            .on_click(move |_event, window, cx| {
                                this_new.update(cx, |this, cx| {
                                    this.new_network_profile(window, cx)
                                });
                            }),
                    ),
            )
            .child(
                div()
                    .id("np-profile-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .py_2()
                    .overflow_y_scroll()
                    .children(profile_rows),
            );

        let ip_fields = if self.np_ip_enabled && !self.np_dhcp {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .pl_4()
                .child(self.np_field("IP 地址", &self.np_ip_input, theme))
                .child(self.np_field("子网掩码", &self.np_mask_input, theme))
                .child(self.np_field(
                    "默认网关（多个用逗号 / 分号分隔，可留空）",
                    &self.np_gateway_input,
                    theme,
                ))
                .child(self.np_field(
                    "跃点数（接口跃点数，留空 = 自动）",
                    &self.np_metric_input,
                    theme,
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let dns_fields = if self.np_dns_enabled && !self.np_dns_dhcp {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .pl_4()
                .child(self.np_field("首选 DNS", &self.np_dns1_input, theme))
                .child(self.np_field("备用 DNS（可留空）", &self.np_dns2_input, theme))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        // IP 地址、子网掩码与网关同属一个板块（与 Windows 适配器对话框一致）：
        // 仅手动模式下出现配置项，DHCP 模式下本就没有网关
        let ip_gateway_section = div()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                Toggle::new("np-ip-enabled")
                    .checked(self.np_ip_enabled)
                    .label("IP地址")
                    .size(ToggleSize::Sm)
                    .on_click(move |checked, _window, cx| {
                        let this = this_ip_enabled.clone();
                        let checked = *checked;
                        this.update(cx, |this, cx| {
                            this.np_ip_enabled = checked;
                            cx.notify();
                        });
                    }),
            )
            .child(
                RadioGroup::horizontal("np-ip-mode")
                    .disabled(!self.np_ip_enabled)
                    .selected_index(Some(if self.np_dhcp { 0 } else { 1 }))
                    .on_change(move |index, _window, cx| {
                        let this = this_dhcp.clone();
                        let dhcp = *index == 0;
                        this.update(cx, |this, cx| {
                            this.np_dhcp = dhcp;
                            cx.notify();
                        });
                    })
                    .child(Radio::new("np-ip-dhcp").label("dhcp"))
                    .child(Radio::new("np-ip-manual").label("手动配置")),
            )
            .child(ip_fields);

        let dns_section = div()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                Toggle::new("np-dns-enabled")
                    .checked(self.np_dns_enabled)
                    .label("DNS服务器")
                    .size(ToggleSize::Sm)
                    .on_click(move |checked, _window, cx| {
                        let this = this_dns_enabled.clone();
                        let checked = *checked;
                        this.update(cx, |this, cx| {
                            this.np_dns_enabled = checked;
                            cx.notify();
                        });
                    }),
            )
            .child(
                RadioGroup::horizontal("np-dns-mode")
                    .disabled(!self.np_dns_enabled)
                    .selected_index(Some(if self.np_dns_dhcp { 0 } else { 1 }))
                    .on_change(move |index, _window, cx| {
                        let this = this_dns_mode.clone();
                        let dhcp = *index == 0;
                        this.update(cx, |this, cx| {
                            this.np_dns_dhcp = dhcp;
                            cx.notify();
                        });
                    })
                    .child(Radio::new("np-dns-dhcp").label("dhcp"))
                    .child(Radio::new("np-dns-manual").label("手动配置")),
            )
            .child(dns_fields);

        let form = div()
            .id("np-form-scroll")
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
                            .child("网卡配置（托盘右键快速切换）"),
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
                            .child(self.np_field("配置名称", &self.np_name_input, theme))
                            .child(
                                div()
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
                                                    .child("目标网卡"),
                                            )
                                            .child(
                                                Button::new("np-refresh-adapters", "刷新")
                                                    .variant(ButtonVariant::Ghost)
                                                    .size(ButtonSize::Sm)
                                                    .on_click(move |_event, _window, cx| {
                                                        this_refresh_adapters.update(
                                                            cx,
                                                            |this, cx| {
                                                                this.refresh_network_adapters(cx)
                                                            },
                                                        );
                                                    }),
                                            ),
                                    )
                                    .child(self.np_adapter_select.clone()),
                            )
                            .child(ip_gateway_section)
                            .child(dns_section),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("np-save", "保存配置")
                                    .variant(ButtonVariant::Default)
                                    .size(ButtonSize::Sm)
                                    .disabled(self.np_applying_id.is_some())
                                    .on_click(move |_event, _window, cx| {
                                        this_save.update(cx, |this, cx| {
                                            this.save_network_profile(cx)
                                        });
                                    }),
                            )
                            .child(
                                Button::new(
                                    "np-apply",
                                    if self.np_applying_id.is_some() {
                                        "应用中…"
                                    } else {
                                        "保存并应用"
                                    },
                                )
                                .variant(ButtonVariant::Secondary)
                                .size(ButtonSize::Sm)
                                .disabled(self.np_applying_id.is_some())
                                .on_click(move |_event, _window, cx| {
                                    this_apply.update(cx, |this, cx| {
                                        this.apply_network_profile(cx)
                                    });
                                }),
                            )
                            .child(
                                Button::new("np-delete", "删除")
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::Sm)
                                    .disabled(self.np_applying_id.is_some())
                                    .on_click(move |_event, window, cx| {
                                        this_delete.update(cx, |this, cx| {
                                            this.delete_network_profile(window, cx)
                                        });
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(self.np_status_color(theme))
                            .child(self.np_status.clone()),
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

/// 比较两个 GUID 文本：忽略大小写与花括号。
fn guid_eq(left: &str, right: &str) -> bool {
    fn normalize(text: &str) -> String {
        text.trim()
            .trim_matches(['{', '}'])
            .to_ascii_lowercase()
    }
    normalize(left) == normalize(right)
}
