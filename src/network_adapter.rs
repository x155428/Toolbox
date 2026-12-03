//! 网卡配置：预配置数据模型、Windows 网卡枚举与高权限服务调用。
//!
//! 预配置存储于 `user_settings` 表（`network_profiles` 为 JSON 数组，
//! `network_active_profile` 为当前预配置 id），托盘菜单通过全局状态刷新。
//!
//! 设计约定（与服务端 ToolboxService 对应）：
//! - IP / 网关 / DNS 三个分组由各自的开关独立控制：关闭的分组完全不修改，
//!   修改一项不重置其他项；
//! - 网卡以 GUID 作为持久标识（友好名称只用于展示，并兼容只有名称的旧配置）；
//! - 网关为空列表且开关开启表示「清空网关」，开关关闭表示「不修改网关」；
//! - 应用统一交给高权限服务（WMI / Win32）执行；不再回退 netsh——独立的网关
//!   语义与「空值不覆盖」无法用 netsh 可靠实现，且服务模块要求不使用外部命令。

use std::net::Ipv4Addr;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::str::FromStr;
use std::sync::RwLock;

use gpui::{App, Global, TrayMenuItem};
use serde::{Deserialize, Serialize};
use windows::Win32::NetworkManagement::IpHelper::{
    ConvertInterfaceLuidToGuid, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, GetAdaptersAddresses,
    IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

use crate::database::settings_repo;
use crate::database::sqlite_sys::Connection;
use crate::service_client::{self, ServiceError};

const PROFILES_KEY: &str = "network_profiles";
const ACTIVE_KEY: &str = "network_active_profile";
const DEFAULT_PROFILE_ID: &str = "builtin-dhcp";
/// CREATE_NO_WINDOW：避免打开适配器窗口时弹出控制台。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
/// WMI SetGateways 最多接受的网关数（超过返回 69）。
const GATEWAY_MAX_COUNT: usize = 5;
/// 接口跃点数的有效范围（与 Windows 适配器高级设置一致：1 ~ 9999）。
pub(crate) const METRIC_MIN: u32 = 1;
pub(crate) const METRIC_MAX: u32 = 9999;

fn default_enabled() -> bool {
    true
}

/// 一份网卡预配置（模仿 netsetman 的配置槽位）。
/// 网关属于静态 IP 配置的一部分：仅在 ip_enabled 且手动模式下生效，空列表 = 无网关。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AdapterProfile {
    pub id: String,
    pub name: String,
    /// 网卡 GUID（持久标识）；为空表示自动选择第一块已连接网卡
    #[serde(default)]
    pub adapter_guid: String,
    /// 网卡友好名称：仅用于展示，并兼容只有名称的旧配置
    #[serde(default)]
    pub adapter: String,
    /// 是否应用 IPv4 地址配置
    #[serde(default = "default_enabled")]
    pub ip_enabled: bool,
    /// IPv4 模式：true = DHCP，false = 手动配置
    pub dhcp: bool,
    pub ip: String,
    pub mask: String,
    /// 网关地址列表；仅静态 IP 模式下生效，空列表 = 无网关（清空）
    #[serde(default)]
    pub gateways: Vec<String>,
    /// 接口跃点数（None = 自动跃点）；仅静态 IP 模式下生效
    #[serde(default)]
    pub metric: Option<u32>,
    /// 是否应用 DNS 配置
    #[serde(default = "default_enabled")]
    pub dns_enabled: bool,
    /// DNS 模式：true = DHCP，false = 手动配置
    #[serde(default = "default_enabled")]
    pub dns_dhcp: bool,
    pub dns1: String,
    pub dns2: String,
}

impl AdapterProfile {
    pub(crate) fn new() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            adapter_guid: String::new(),
            adapter: String::new(),
            ip_enabled: true,
            dhcp: true,
            ip: String::new(),
            mask: "255.255.255.0".into(),
            gateways: Vec::new(),
            metric: None,
            dns_enabled: true,
            dns_dhcp: true,
            dns1: String::new(),
            dns2: String::new(),
        }
    }
}

/// 系统网卡摘要。
#[derive(Clone, Debug)]
pub(crate) struct AdapterInfo {
    pub name: String,
    /// 接口 GUID（36 位无花括号文本），作为预配置的持久标识
    pub guid: String,
    pub up: bool,
}

/// 托盘菜单中的预配置摘要。
#[derive(Clone, Debug, Default)]
struct TrayProfile {
    id: String,
    name: String,
    active: bool,
}

#[derive(Default)]
struct NetworkTrayState(RwLock<Vec<TrayProfile>>);

impl Global for NetworkTrayState {}

// @Description: 从 user_settings 读取全部网卡预配置；首次使用时给出一个 DHCP 默认槽位
pub(crate) fn load_profiles(conn: &Connection) -> Vec<AdapterProfile> {
    match settings_repo::get_setting(conn, PROFILES_KEY) {
        Ok(raw) if !raw.trim().is_empty() => {
            serde_json::from_str(&raw).unwrap_or_else(|_| vec![default_dhcp_profile()])
        }
        _ => vec![default_dhcp_profile()],
    }
}

// @Description: 保存全部网卡预配置到 user_settings
pub(crate) fn save_profiles(conn: &Connection, profiles: &[AdapterProfile]) -> Result<(), String> {
    let json = serde_json::to_string(profiles).map_err(|e| format!("配置序列化失败: {e}"))?;
    settings_repo::set_setting(conn, PROFILES_KEY, &json)
}

fn default_dhcp_profile() -> AdapterProfile {
    AdapterProfile {
        id: DEFAULT_PROFILE_ID.into(),
        name: "自动获取 IP".into(),
        ..AdapterProfile::new()
    }
}

// @Description: 读取当前生效的预配置 id
pub(crate) fn load_active_id(conn: &Connection) -> Option<String> {
    settings_repo::get_setting(conn, ACTIVE_KEY).ok().filter(|s| !s.is_empty())
}

// @Description: 记录当前生效的预配置 id
pub(crate) fn save_active_id(conn: &Connection, id: Option<&str>) {
    let _ = settings_repo::set_setting(conn, ACTIVE_KEY, id.unwrap_or(""));
}

// @Description: 校验预配置字段；只校验已启用的分组，空字段不参与校验
pub(crate) fn validate_profile(profile: &AdapterProfile) -> Result<(), String> {
    if profile.name.trim().is_empty() {
        return Err("请输入配置名称".into());
    }
    if profile.ip_enabled && !profile.dhcp {
        let address = parse_ipv4(&profile.ip).map_err(|_| "IP 地址不合法".to_string())?;
        if !is_usable_host_address(address) {
            return Err(format!("IP 地址不可用：{}", profile.ip.trim()));
        }
        // 掩码必须是连续位掩码，且 IP 不能落在网段地址 / 广播地址上：
        // 这两类错误服务端会拒绝，提前在保存时拦截，避免「保存成功、应用失败」
        let prefix = mask_prefix(&profile.mask)
            .ok_or_else(|| "子网掩码不合法（需为连续掩码，如 255.255.255.0）".to_string())?;
        if let Some(reason) = address_conflict(address, prefix) {
            return Err(format!("{reason}：{}", profile.ip.trim()));
        }
        // 网关属于静态 IP 配置的一部分：空列表 = 无网关（清空）
        if profile.gateways.len() > GATEWAY_MAX_COUNT {
            return Err(format!("网关最多 {GATEWAY_MAX_COUNT} 个"));
        }
        let mut seen: Vec<Ipv4Addr> = Vec::new();
        for entry in &profile.gateways {
            if entry.trim().is_empty() {
                return Err("网关地址不能为空，请填写或删除空项".into());
            }
            let address = parse_ipv4(entry)
                .map_err(|_| format!("网关地址不合法：{}", entry.trim()))?;
            if !is_usable_host_address(address) {
                return Err(format!("网关地址不可用：{}", entry.trim()));
            }
            if seen.contains(&address) {
                return Err(format!("网关重复：{address}"));
            }
            seen.push(address);
        }
        // 接口跃点数：留空 = 自动跃点；填写则必须在 Windows 允许的范围内
        if let Some(metric) = profile.metric
            && !(METRIC_MIN..=METRIC_MAX).contains(&metric)
        {
            return Err(format!(
                "跃点数 {metric} 必须在 {METRIC_MIN}~{METRIC_MAX} 之间"
            ));
        }
    }
    if profile.dns_enabled && !profile.dns_dhcp {
        if profile.dns1.trim().is_empty() {
            return Err("手动配置 DNS 时请填写首选 DNS".into());
        }
        let dns1 = parse_ipv4(&profile.dns1).map_err(|_| "首选 DNS 不合法".to_string())?;
        if !is_usable_host_address(dns1) {
            return Err(format!("首选 DNS 不可用：{}", profile.dns1.trim()));
        }
        if !profile.dns2.trim().is_empty() {
            let dns2 = parse_ipv4(&profile.dns2).map_err(|_| "备用 DNS 不合法".to_string())?;
            if !is_usable_host_address(dns2) {
                return Err(format!("备用 DNS 不可用：{}", profile.dns2.trim()));
            }
            if dns1 == dns2 {
                return Err("首选 DNS 与备用 DNS 不能相同".into());
            }
        }
    }
    Ok(())
}

/// 由点分子网掩码取前缀长度；非连续掩码返回 None（与服务的校验保持一致）。
fn mask_prefix(mask: &str) -> Option<u8> {
    let address = parse_ipv4(mask).ok()?;
    let bits = u32::from_be_bytes(address.octets());
    let prefix = bits.leading_ones() as u8;
    if bits.wrapping_shl(prefix as u32) != 0 {
        return None;
    }
    Some(prefix)
}

/// 静态地址是否落在网段地址 / 广播地址上（/31、/32 没有网络号与广播号，不检查）。
fn address_conflict(address: Ipv4Addr, prefix: u8) -> Option<&'static str> {
    if prefix > 30 {
        return None;
    }
    let bits = u32::from_be_bytes(address.octets());
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix as u32)
    };
    let network = bits & mask;
    let broadcast = network | !mask;
    if bits == network {
        Some("IP 地址不能是网段地址")
    } else if bits == broadcast {
        Some("IP 地址不能是广播地址")
    } else {
        None
    }
}

/// 可作为 IP / 网关 / DNS 的单播地址：排除未指定、组播、广播、回环与链路本地（APIPA）。
fn is_usable_host_address(address: Ipv4Addr) -> bool {
    !address.is_unspecified()
        && !address.is_multicast()
        && !address.is_broadcast()
        && !address.is_loopback()
        && !address.is_link_local()
}

fn parse_ipv4(value: &str) -> Result<Ipv4Addr, ()> {
    Ipv4Addr::from_str(value.trim()).map_err(|_| ())
}

// @Description: 枚举系统网卡（含友好名称、GUID 与连接状态）
pub(crate) fn list_adapters() -> Vec<AdapterInfo> {
    const AF_UNSPEC: u32 = 0;
    let flags = GAA_FLAG_SKIP_UNICAST
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;

    unsafe {
        let mut size: u32 = 15_000;
        for _ in 0..3 {
            // 用 u64 分配保证 IP_ADAPTER_ADDRESSES_LH 所需的 8 字节对齐
            let mut buffer = vec![0u64; size.div_ceil(8) as usize];
            let ptr = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let code = GetAdaptersAddresses(AF_UNSPEC, flags, None, Some(ptr), &mut size);
            if code == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if code != 0 {
                return Vec::new();
            }

            let mut current = ptr;
            let mut adapters = Vec::new();
            while !current.is_null() {
                let adapter = &*current;
                let name = read_wide(adapter.FriendlyName);
                if !name.is_empty() {
                    let mut guid = windows::core::GUID::zeroed();
                    let status = ConvertInterfaceLuidToGuid(&adapter.Luid, &mut guid);
                    let guid_text = if status.0 == 0 {
                        format!("{guid:?}")
                    } else {
                        String::new()
                    };
                    adapters.push(AdapterInfo {
                        name,
                        guid: guid_text,
                        up: adapter.OperStatus == IfOperStatusUp,
                    });
                }
                current = adapter.Next;
            }
            adapters.sort_by(|a, b| a.up.cmp(&b.up).reverse().then(a.name.cmp(&b.name)));
            return adapters;
        }
        Vec::new()
    }
}

unsafe fn read_wide(value: windows::core::PWSTR) -> String {
    if value.is_null() {
        String::new()
    } else {
        // SAFETY: 调用方保证 PWSTR 指向网卡结构体中有效的 UTF-16 字符串。
        unsafe { value.to_string().unwrap_or_default() }
    }
}

// @Description: 将预配置交给高权限服务应用。服务不可用时明确报错，不再回退 netsh：
//               独立网关与「空值不覆盖」语义 netsh 无法可靠实现
pub(crate) fn apply_profile(profile: &AdapterProfile) -> Result<String, String> {
    validate_profile(profile)?;
    match service_client::apply_profile(profile) {
        Ok(message) => Ok(message),
        Err(ServiceError::Failed(message)) => Err(message),
        Err(ServiceError::Unavailable) => Err(
            "Toolbox 高权限服务不可用：请以管理员身份运行 service\\install.bat 安装并启动服务后再应用配置"
                .to_string(),
        ),
    }
}

// @Description: 打开 Windows 网络连接适配器窗口（ncpa.cpl）
pub(crate) fn open_adapters() -> Result<String, String> {
    Command::new("control")
        .current_dir(std::env::temp_dir())
        .arg("ncpa.cpl")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法打开适配器窗口：{e}"))?;
    Ok("已打开网络连接适配器窗口".into())
}

// @Description: 更新托盘菜单使用的配置摘要并即时刷新菜单
pub(crate) fn sync_tray(cx: &mut App, profiles: &[AdapterProfile], active_id: Option<&str>) {
    if cx.try_global::<NetworkTrayState>().is_none() {
        cx.set_global(NetworkTrayState::default());
    }
    let summary: Vec<TrayProfile> = profiles
        .iter()
        .map(|p| TrayProfile {
            id: p.id.clone(),
            name: p.name.clone(),
            active: active_id == Some(p.id.as_str()),
        })
        .collect();
    if let Ok(mut state) = cx.global::<NetworkTrayState>().0.write() {
        *state = summary;
    }
    refresh_tray_menu(cx);
}

// @Description: 重建托盘菜单（在 GPUI 主线程调用）
pub(crate) fn refresh_tray_menu(cx: &mut App) {
    let Some(state) = cx.try_global::<NetworkTrayState>() else {
        return;
    };
    let profiles = state.0.read().map(|s| s.clone()).unwrap_or_default();
    let _ = state;

    let mut menu = vec![
        TrayMenuItem::Action { label: "显示主窗口".into(), id: "show".into() },
        TrayMenuItem::Separator,
    ];
    let mut net_items = vec![
        TrayMenuItem::Action {
            label: "打开适配器".into(),
            id: "net-open-adapters".into(),
        },
        TrayMenuItem::Action {
            label: "打开配置".into(),
            id: "net-open-config".into(),
        },
        TrayMenuItem::Separator,
    ];
    net_items.extend(profiles.iter().map(|p| TrayMenuItem::Toggle {
        label: p.name.clone().into(),
        checked: p.active,
        id: format!("netprof:{}", p.id).into(),
    }));
    menu.push(TrayMenuItem::Submenu {
        label: "网卡切配置".into(),
        items: net_items,
    });
    menu.push(TrayMenuItem::Separator);
    menu.push(TrayMenuItem::Action {
        label: "内存整理".into(),
        id: "memory-trim".into(),
    });
    menu.push(TrayMenuItem::Separator);
    menu.push(TrayMenuItem::Action { label: "退出".into(), id: "quit".into() });
    cx.set_tray_menu(menu);
}

#[cfg(test)]
mod tests {
    use super::*;

    // @Description: JSON 往返保留三项独立开关与网关列表
    #[test]
    fn new_model_round_trips() {
        let profile = AdapterProfile {
            id: "np-3".into(),
            name: "测试".into(),
            adapter_guid: "4D36E972-E325-11CE-BFC1-08002BE10318".into(),
            adapter: "以太网".into(),
            ip_enabled: false,
            dhcp: false,
            ip: String::new(),
            mask: "255.255.255.0".into(),
            gateways: vec!["10.0.0.1".to_string(), "10.0.1.1".to_string()],
            metric: Some(20),
            dns_enabled: true,
            dns_dhcp: false,
            dns1: "223.5.5.5".into(),
            dns2: String::new(),
        };
        let text = serde_json::to_string(&profile).expect("serialize");
        let parsed: AdapterProfile = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(parsed, profile);
        // 只配置网关：IP 与 DNS 字段不参与校验
        assert!(validate_profile(&parsed).is_ok());
    }

    // @Description: 校验覆盖网关的地址、跳数范围、重复与数量上限；DNS 重复会被拦下
    #[test]
    fn validation_covers_gateways_and_dns() {
        let mut profile = AdapterProfile::new();
        profile.name = "测试".into();
        profile.ip_enabled = true;
        profile.dhcp = false;
        profile.ip = "192.168.1.10".into();
        profile.mask = "255.255.255.0".into();
        // 接口跃点数越界会被拦下（留空 = 自动跃点，合法）
        profile.metric = Some(0);
        assert!(validate_profile(&profile).unwrap_err().contains("跃点数"));
        profile.metric = Some(50);
        assert!(validate_profile(&profile).is_ok());
        let mut bad = profile.clone();
        bad.gateways = vec!["192.168.1.1".to_string(), "192.168.1.1".to_string()];
        assert!(validate_profile(&bad).unwrap_err().contains("重复"));
        let mut bad = profile.clone();
        bad.gateways = vec!["169.254.1.1".to_string()];
        assert!(validate_profile(&bad).unwrap_err().contains("不可用"));
        // 静态 IP + 空网关列表 = 无网关（清空），合法
        profile.gateways.clear();
        assert!(validate_profile(&profile).is_ok());
        // DHCP 模式：网关与跃点数不参与校验（本就没有网关配置）
        profile.dhcp = true;
        profile.gateways.push("不是 IP".to_string());
        profile.metric = Some(0);
        assert!(validate_profile(&profile).is_ok());
    }

    // @Description: 掩码必须是连续位掩码；IP 不能是网段地址或广播地址（/31、/32 除外）
    #[test]
    fn validation_rejects_bad_mask_and_network_address() {
        let mut profile = AdapterProfile::new();
        profile.name = "测试".into();
        profile.dhcp = false;
        profile.ip = "192.168.1.10".into();
        profile.mask = "255.255.255.0".into();
        assert!(validate_profile(&profile).is_ok());

        profile.mask = "255.0.255.0".into();
        assert!(validate_profile(&profile).unwrap_err().contains("子网掩码"));

        profile.mask = "255.255.255.0".into();
        profile.ip = "192.168.1.0".into();
        assert!(validate_profile(&profile).unwrap_err().contains("网段地址"));
        profile.ip = "192.168.1.255".into();
        assert!(validate_profile(&profile).unwrap_err().contains("广播地址"));

        // /31 用于点对点链路，没有网段地址与广播地址
        profile.ip = "10.0.0.0".into();
        profile.mask = "255.255.255.254".into();
        assert!(validate_profile(&profile).is_ok());
    }

    // @Description: 首选与备用 DNS 相同会被拦下（服务端同样会拒绝）
    #[test]
    fn validation_rejects_duplicate_dns() {
        let mut profile = AdapterProfile::new();
        profile.name = "测试".into();
        profile.ip_enabled = false;
        profile.dns_enabled = true;
        profile.dns_dhcp = false;
        profile.dns1 = "223.5.5.5".into();
        profile.dns2 = "223.5.5.5".into();
        assert!(validate_profile(&profile).unwrap_err().contains("不能相同"));

        profile.dns2 = "114.114.114.114".into();
        assert!(validate_profile(&profile).is_ok());
    }
}
