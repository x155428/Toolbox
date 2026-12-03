//! 基于 Win32 API / WMI 的网卡配置实现。
//!
//! 设计目标：
//! - IP / 网关 / DNS 三项各有独立开关：禁用的项完全不碰，修改一项不重置其他项；
//! - 网卡以 GUID 作为持久标识（友好名称只用于展示，并兼容没有 GUID 的旧配置）；
//! - 每项修改前保存配置层快照，任一步失败只回滚本次已修改的项，回滚失败单独报告；
//! - 每项修改后轮询读取「配置层 + 实际层」，与配置逐项核对；
//! - WMI 返回码按方法分别解读（0 成功、1 成功需重启、EnableStatic 的 81 亦视为已生效）。
//!
//! 涉及的 Windows API 行为均以微软官方文档为准：
//! - Win32_NetworkAdapterConfiguration.SetGateways / EnableStatic / EnableDHCP 的参数与返回码；
//! - GetInterfaceDnsSettings（只填 Version、Flags 置空，用完必须 FreeInterfaceDnsSettings）；
//! - SetInterfaceDnsSettings（Flags 只放要改的项、其余字段清零）。

use std::net::Ipv4Addr;
use std::str::FromStr;
use std::time::{Duration, Instant};

use windows::core::{BSTR, GUID, PWSTR};
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    ConvertInterfaceLuidToGuid, FreeInterfaceDnsSettings, FreeMibTable, GetAdaptersAddresses,
    GetInterfaceDnsSettings, GetIpForwardTable2, GetIpInterfaceEntry, GetUnicastIpAddressTable,
    InitializeIpInterfaceEntry, SetInterfaceDnsSettings, SetIpInterfaceEntry,
    DNS_INTERFACE_SETTINGS, DNS_INTERFACE_SETTINGS_VERSION1, DNS_SETTING_NAMESERVER,
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST,
    IP_ADAPTER_ADDRESSES_LH, MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW,
    MIB_UNICASTIPADDRESS_TABLE,
};
use windows::Win32::NetworkManagement::Ndis::{
    IF_OPER_STATUS, IfOperStatusDown, IfOperStatusDormant, IfOperStatusLowerLayerDown,
    IfOperStatusNotPresent, IfOperStatusTesting, IfOperStatusUnknown, IfOperStatusUp,
};
use windows::Win32::Networking::WinSock::{
    AF_INET, IpDadStateDuplicate, IpDadStateInvalid, IpPrefixOriginDhcp, IpPrefixOriginManual,
    NL_DAD_STATE, NL_PREFIX_ORIGIN, SOCKADDR_INET,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CoUninitialize,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, EOLE_AUTHENTICATION_CAPABILITIES,
    RPC_C_AUTHN_LEVEL_CALL, RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Ole::{
    SafeArrayCreateVector, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayGetVartype, SafeArrayPutElement,
};
use windows::Win32::System::Rpc::RPC_C_AUTHN_WINNT;
use windows::Win32::System::Variant::{
    VariantClear, VARENUM, VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_EMPTY, VT_I4, VT_NULL,
    VT_VARIANT,
};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator,
    WBEM_GENERIC_FLAG_TYPE,
};

/// 核对的最长等待时间（地址挂载、路由生效、DHCP 状态切换都有延迟）。
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);
/// 轮询间隔。
const CONFIRM_POLL_INTERVAL: Duration = Duration::from_millis(250);
/// WMI SetGateways 的网关跳数范围（微软文档：1 ~ 9999，默认 1）。
const METRIC_MIN: u32 = 1;
const METRIC_MAX: u32 = 9999;
/// WMI SetGateways 最多接受的网关数（超过返回 69）。
const GATEWAY_MAX_COUNT: usize = 5;
/// IF_TYPE_SOFTWARE_LOOPBACK：自动选择网卡时排除回环接口。
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

/// 仅包含当前请求涉及的字段；IP（含网关、接口跃点数）/ DNS 分组由各自的开关独立控制，
/// 网关与接口跃点数属于静态 IP 配置的一部分（仅在 ip_enabled 且手动模式下生效）。
#[derive(Clone, Debug)]
pub(crate) struct ApplyParams {
    /// 网卡友好名称：仅用于展示与兼容没有 GUID 的旧配置（按名称匹配）。
    pub adapter: String,
    /// 网卡 GUID：配置文件中的持久标识，优先于友好名称。
    pub adapter_guid: String,
    pub ip_enabled: bool,
    /// IPv4 模式：true = DHCP，false = 手动配置。
    pub dhcp: bool,
    pub ip: String,
    pub mask: String,
    /// 网关地址列表；仅静态 IP 模式下生效，空列表表示无网关（清空）。
    pub gateways: Vec<String>,
    /// 接口跃点数（MIB_IPINTERFACE_ROW.Metric）；None = 自动跃点（UseAutomaticMetric=TRUE）。
    /// 仅静态 IP 模式下生效。
    pub metric: Option<u32>,
    pub dns_enabled: bool,
    /// DNS 模式：true = 自动获取，false = 手动配置。
    pub dns_dhcp: bool,
    pub dns1: String,
    pub dns2: String,
}

/// 校验后的本次配置（只含启用的项）。
#[derive(Debug)]
struct Plan {
    /// 静态 IP 与前缀长度（ip_enabled 且非 DHCP 时有效）。
    ip: Option<(Ipv4Addr, u8)>,
    /// 网关地址列表；仅静态 IP 模式下有效，空列表表示无网关（清空）。
    gateways: Vec<Ipv4Addr>,
    /// 接口跃点数（None = 自动跃点）；仅静态 IP 模式下有效。
    metric: Option<u32>,
    /// 手动 DNS（dns_enabled 且非自动时有效）。
    dns: Vec<Ipv4Addr>,
}

#[derive(Clone)]
struct InterfaceInfo {
    index: u32,
    guid: GUID,
    name: String,
    if_type: u32,
    oper_status: IF_OPER_STATUS,
}

/// WMI 方法调用结果：传输层失败为 Err；方法已执行则按返回码分级。
#[derive(Debug)]
enum WmiOutcome {
    Ok,
    /// 成功，但系统提示需要重启才完全生效。
    OkRebootRequired,
    /// 成功，但带文档注明的注意事项（如 EnableStatic 返回 81）。
    OkWithNote(&'static str),
    /// 失败或未知状态，携带说明。
    Failed(String),
}

/// WMI 方法的入参类型。
enum WmiParam {
    Strings(Vec<String>),
    U16s(Vec<u16>),
}

/// 本次修改前的项快照，用于失败回滚。
enum ItemSnapshot {
    /// IP：原模式与原静态地址（含掩码）。
    Ip {
        dhcp: bool,
        static_addresses: Vec<(Ipv4Addr, String)>,
    },
    /// 网关：配置层原列表（按原文，含非 IPv4 条目；空表示原本没有网关）。
    Gateways(Vec<String>),
    /// 接口跃点数：原自动跃点开关与跃点值。
    InterfaceMetric { use_automatic: bool, metric: u32 },
    /// DNS：配置层原状态。
    Dns(DnsConfig),
}

/// 接口配置层的 DNS 设置。
#[derive(Clone, Debug)]
struct DnsConfig {
    /// true = 自动获取（没有静态配置的 DNS 服务器）。
    auto: bool,
    /// 手动配置的 DNS 服务器列表。
    servers: Vec<String>,
}

/// 网卡上一条 IPv4 单播地址的回读快照。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ipv4Row {
    address: Ipv4Addr,
    /// 前缀长度（掩码位数）。
    prefix: u8,
    /// 地址来源（Manual = 静态配置，Dhcp = DHCP 下发）。
    prefix_origin: NL_PREFIX_ORIGIN,
    dad_state: NL_DAD_STATE,
}

/// 单个变更项的核对结果。
struct Verified {
    /// 变更项文字，如 "IPv4=192.168.1.10/24"。
    item: String,
    /// 是否已与网卡现状核对一致。
    matched: bool,
    /// 补充说明（如 DHCP 尚未取到地址、需重启生效）。
    note: Option<String>,
}

/// 核对探针的结果：是否一致，以及网卡上的实际值（不一致时报给用户）。
struct Probe {
    matched: bool,
    actual: String,
}

// @Description: 应用入口：定位网卡 → 校验 → 逐项「快照 → 修改 → 核对」；任一步失败只回滚本次已修改的项
pub(crate) fn apply_profile(params: &ApplyParams) -> Result<String, String> {
    // 先校验入参：字段本身有错时直接报错，不必枚举网卡、更不会碰系统配置
    let plan = validate_params(params)?;
    if !params.ip_enabled && !params.dns_enabled {
        return Ok("配置未启用 IP、DNS 任何一项，未修改任何网卡".into());
    }
    let interface = resolve_interface(params)?;
    let wmi = WmiSession::connect()?;

    let mut applied: Vec<(&'static str, ItemSnapshot)> = Vec::new();
    let mut changes: Vec<Verified> = Vec::new();
    let outcome = (|| -> Result<(), StepError> {
        if params.ip_enabled {
            let snapshot = snapshot_ip(&wmi, &interface).map_err(StepError::unmodified)?;
            let result = if params.dhcp {
                apply_ip_dhcp(&interface, &wmi)
            } else {
                apply_ip_static(&interface, &wmi, plan.ip.expect("已校验"))
            };
            settle_step("IP", snapshot, &mut applied, &mut changes, result)?;
            if !params.dhcp {
                // 网关与接口跃点数属于静态 IP 配置的一部分：随 IP 一起应用，空网关列表表示无网关（清空）
                let gateway_snapshot = wmi
                    .read_configured_gateways(interface.index)
                    .map_err(StepError::unmodified)?;
                settle_step(
                    "网关",
                    ItemSnapshot::Gateways(gateway_snapshot),
                    &mut applied,
                    &mut changes,
                    apply_gateways(&interface, &wmi, &plan.gateways),
                )?;
                let metric_snapshot =
                    snapshot_interface_metric(&interface).map_err(StepError::unmodified)?;
                settle_step(
                    "跃点数",
                    metric_snapshot,
                    &mut applied,
                    &mut changes,
                    apply_interface_metric(&interface, plan.metric),
                )?;
            }
        }
        if params.dns_enabled {
            let snapshot = read_dns_config(interface.guid).map_err(StepError::unmodified)?;
            let servers: Vec<Ipv4Addr> = if params.dns_dhcp { Vec::new() } else { plan.dns.clone() };
            settle_step(
                "DNS",
                ItemSnapshot::Dns(snapshot),
                &mut applied,
                &mut changes,
                apply_dns(&interface, &servers),
            )?;
        }
        Ok(())
    })();
    if let Err(error) = outcome {
        return Err(with_rollback(error.message, &applied, &interface, &wmi));
    }
    Ok(summarize(&changes, &interface.name))
}

// @Description: 汇总各变更项；全部核对一致时用「已应用并核对一致」开头
fn summarize(changes: &[Verified], adapter_name: &str) -> String {
    let summary: Vec<String> = changes
        .iter()
        .map(|change| match &change.note {
            Some(note) => format!("{}（{note}）", change.item),
            None => change.item.clone(),
        })
        .collect();
    let all_matched = changes.iter().all(|change| change.matched);
    let lead = if all_matched {
        "已应用并核对一致"
    } else {
        "已应用"
    };
    format!("{lead}：{} 到网卡「{adapter_name}」", summary.join("；"))
}

// ---- 入参校验 ----

// @Description: 校验启用的配置项：IP（含网关、接口跃点数）/ 掩码 / DNS 逐项检查；
//               网关与接口跃点数属于静态 IP 配置的一部分，仅在手动模式下校验
fn validate_params(params: &ApplyParams) -> Result<Plan, String> {
    let mut gateways: Vec<Ipv4Addr> = Vec::new();
    let mut metric: Option<u32> = None;
    let ip = if params.ip_enabled && !params.dhcp {
        let address = parse_ipv4(&params.ip)?;
        if !is_usable_host_address(address) {
            return Err(format!("IP 地址不可用：{}", params.ip.trim()));
        }
        let prefix = prefix_from_mask(&params.mask)?;
        // 静态地址不能落在网段地址 / 广播地址上（/31、/32 用于点对点或单机，没有这两个地址）
        if prefix <= 30 {
            let host = u32::from_be_bytes(address.octets());
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix as u32)
            };
            let network = host & mask;
            let broadcast = network | !mask;
            if host == network {
                return Err(format!("IP 地址不能是网段地址：{}", params.ip.trim()));
            }
            if host == broadcast {
                return Err(format!("IP 地址不能是广播地址：{}", params.ip.trim()));
            }
        }
        if params.gateways.len() > GATEWAY_MAX_COUNT {
            return Err(format!(
                "网关最多 {} 个，当前 {} 个",
                GATEWAY_MAX_COUNT,
                params.gateways.len()
            ));
        }
        for spec in &params.gateways {
            let gateway = parse_ipv4(spec)?;
            if !is_usable_host_address(gateway) {
                return Err(format!("网关地址不可用：{spec}"));
            }
            if gateways.contains(&gateway) {
                return Err(format!("网关重复：{gateway}"));
            }
            gateways.push(gateway);
        }
        if let Some(value) = params
            .metric
            .filter(|value| !(METRIC_MIN..=METRIC_MAX).contains(value))
        {
            return Err(format!(
                "跃点数 {value} 必须在 {METRIC_MIN}~{METRIC_MAX} 之间"
            ));
        }
        metric = params.metric;
        Some((address, prefix))
    } else {
        None
    };

    let mut dns: Vec<Ipv4Addr> = Vec::new();
    if params.dns_enabled && !params.dns_dhcp {
        if params.dns1.trim().is_empty() {
            return Err("手动配置 DNS 时请填写首选 DNS".into());
        }
        for text in [params.dns1.trim(), params.dns2.trim()] {
            if text.is_empty() {
                continue;
            }
            let address = parse_ipv4(text).map_err(|_| format!("DNS 地址不合法：{text}"))?;
            if !is_usable_host_address(address) {
                return Err(format!("DNS 地址不可用：{text}"));
            }
            if dns.contains(&address) {
                return Err(format!("DNS 重复：{address}"));
            }
            dns.push(address);
        }
    }

    Ok(Plan {
        ip,
        gateways,
        metric,
        dns,
    })
}

/// 可作为 IP / 网关 / DNS 的单播地址：排除未指定、组播、广播与回环。
fn is_usable_host_address(address: Ipv4Addr) -> bool {
    !address.is_unspecified() && !address.is_multicast() && !address.is_broadcast() && !address.is_loopback()
        && !address.is_link_local()
}

// ---- 网卡定位 ----

// @Description: 按 GUID（优先）或友好名称定位网卡；都没有时自动选第一块已连接网卡。
//               找不到或未连接时明确报错，不会退而选择其他网卡
fn resolve_interface(params: &ApplyParams) -> Result<InterfaceInfo, String> {
    let interfaces = list_interfaces()?;
    let picked = if !params.adapter_guid.trim().is_empty() {
        let wanted = parse_guid(&params.adapter_guid)?;
        interfaces
            .iter()
            .find(|item| item.guid == wanted)
            .ok_or_else(|| {
                format!(
                    "找不到 GUID 为 {} 的网卡（可能已被卸载、更换或在其他机器上创建），未修改任何配置",
                    guid_text(&wanted)
                )
            })?
    } else if !params.adapter.trim().is_empty() {
        let wanted = params.adapter.trim();
        let matches: Vec<&InterfaceInfo> = interfaces.iter().filter(|item| item.name == wanted).collect();
        match matches.len() {
            1 => matches[0],
            0 => {
                return Err(format!(
                    "找不到名为「{wanted}」的网卡（可能已被重命名或禁用），未修改任何配置"
                ))
            }
            other => {
                return Err(format!(
                    "存在 {other} 块名为「{wanted}」的网卡，无法确定目标；请在配置中重新选择网卡以绑定 GUID"
                ))
            }
        }
    } else {
        interfaces
            .iter()
            .find(|item| item.oper_status == IfOperStatusUp && item.if_type != IF_TYPE_SOFTWARE_LOOPBACK)
            .ok_or("未找到已连接的网卡，请在配置中指定网卡")?
    };
    if picked.oper_status != IfOperStatusUp {
        return Err(format!(
            "网卡「{}」当前未连接（状态 {}），未修改配置",
            picked.name,
            oper_status_text(picked.oper_status)
        ));
    }
    Ok(picked.clone())
}

// @Description: 枚举系统网卡（索引 / GUID / 友好名称 / 状态），已连接的排在前面
fn list_interfaces() -> Result<Vec<InterfaceInfo>, String> {
    let flags = GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    unsafe {
        let mut size: u32 = 15_000;
        for _ in 0..3 {
            let mut buffer = vec![0u64; size.div_ceil(8) as usize];
            let ptr = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let code = WIN32_ERROR(GetAdaptersAddresses(0, flags, None, Some(ptr), &mut size));
            if code == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if code != ERROR_SUCCESS {
                return Err(format!("枚举网卡失败（GetAdaptersAddresses {}）", code.0));
            }
            let mut interfaces = Vec::new();
            let mut current = ptr;
            while !current.is_null() {
                let item = &*current;
                let index = item.Anonymous1.Anonymous.IfIndex;
                let name = if item.FriendlyName.is_null() {
                    String::new()
                } else {
                    item.FriendlyName.to_string().unwrap_or_default()
                };
                if name.is_empty() {
                    current = item.Next;
                    continue;
                }
                let mut guid = GUID::zeroed();
                let status = ConvertInterfaceLuidToGuid(&item.Luid, &mut guid);
                if status != ERROR_SUCCESS {
                    return Err(format!("ConvertInterfaceLuidToGuid 失败（{}）", status.0));
                }
                interfaces.push(InterfaceInfo {
                    index,
                    guid,
                    name,
                    if_type: item.IfType,
                    oper_status: item.OperStatus,
                });
                current = item.Next;
            }
            // 与原自动选择行为保持一致：已连接且非回环的优先，其次按名称排序
            interfaces.sort_by(|a, b| {
                let rank = |item: &InterfaceInfo| {
                    item.oper_status == IfOperStatusUp && item.if_type != IF_TYPE_SOFTWARE_LOOPBACK
                };
                rank(b).cmp(&rank(a)).then_with(|| a.name.cmp(&b.name))
            });
            return Ok(interfaces);
        }
    }
    Err("枚举网卡失败：缓冲区反复溢出".into())
}

/// GUID 的 36 位标准文本（无花括号），与 windows-core 的 Debug 输出一致。
fn guid_text(guid: &GUID) -> String {
    format!("{guid:?}")
}

// @Description: 解析 GUID 文本：兼容带花括号与小写形式
fn parse_guid(text: &str) -> Result<GUID, String> {
    let bare = text.trim().trim_start_matches('{').trim_end_matches('}');
    GUID::try_from(bare).map_err(|_| format!("网卡 GUID「{text}」格式不合法"))
}

fn oper_status_text(status: IF_OPER_STATUS) -> &'static str {
    if status == IfOperStatusUp {
        "Up"
    } else if status == IfOperStatusDown {
        "Down"
    } else if status == IfOperStatusDormant {
        "Dormant"
    } else if status == IfOperStatusLowerLayerDown {
        "LowerLayerDown"
    } else if status == IfOperStatusNotPresent {
        "NotPresent"
    } else if status == IfOperStatusTesting {
        "Testing"
    } else if status == IfOperStatusUnknown {
        "Unknown"
    } else {
        "Other"
    }
}

// ---- 修改前快照 ----

// @Description: 读取网卡当前的 IPv4 单播地址快照
fn snapshot_ipv4(index: u32) -> Result<Vec<Ipv4Row>, String> {
    unsafe {
        let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
        let code = GetUnicastIpAddressTable(AF_INET, &mut table);
        if code != ERROR_SUCCESS {
            return Err(format!("GetUnicastIpAddressTable 失败（{}）", code.0));
        }
        let rows = table_rows((*table).Table.as_ptr(), (*table).NumEntries);
        let snapshot: Vec<Ipv4Row> = rows
            .iter()
            .filter(|row| row.InterfaceIndex == index)
            .filter_map(|row| {
                sockaddr_to_ipv4(&row.Address).map(|address| Ipv4Row {
                    address,
                    prefix: row.OnLinkPrefixLength,
                    prefix_origin: row.PrefixOrigin,
                    dad_state: row.DadState,
                })
            })
            .collect();
        FreeMibTable(table as *const std::ffi::c_void);
        Ok(snapshot)
    }
}

/// 由前缀长度还原点分十进制掩码（用于回滚时传给 EnableStatic）。
fn mask_from_prefix(prefix: u8) -> String {
    let bits = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix as u32) };
    Ipv4Addr::from(bits).to_string()
}

// @Description: IP 修改前快照：当前是否 DHCP（配置层 DHCPEnabled），以及现有静态地址（来源为 Manual）及其掩码
fn snapshot_ip(wmi: &WmiSession, interface: &InterfaceInfo) -> Result<ItemSnapshot, String> {
    let rows = snapshot_ipv4(interface.index)?;
    let static_addresses: Vec<(Ipv4Addr, String)> = rows
        .iter()
        .filter(|row| row.prefix_origin == IpPrefixOriginManual && is_present(row))
        .map(|row| (row.address, mask_from_prefix(row.prefix)))
        .collect();
    Ok(ItemSnapshot::Ip {
        dhcp: wmi.dhcp_enabled(interface.index)?,
        static_addresses,
    })
}

// ---- IP ----

// @Description: 静态 IP：EnableStatic → 核对「DHCP 已关闭 + 地址/前缀一致且来源为 Manual」
fn apply_ip_static(
    interface: &InterfaceInfo,
    wmi: &WmiSession,
    (address, prefix): (Ipv4Addr, u8),
) -> Result<Verified, StepError> {
    let mask = mask_from_prefix(prefix);
    let outcome = wmi
        .exec_method(
            interface.index,
            "EnableStatic",
            Some(vec![
                ("IPAddress", WmiParam::Strings(vec![address.to_string()])),
                ("SubnetMask", WmiParam::Strings(vec![mask])),
            ]),
        )
        .map_err(StepError::unmodified)?;
    let note = wmi_note(outcome).map_err(StepError::unmodified)?;
    let mut verified = verify_static_ip(wmi, interface.index, address, prefix)
        .map_err(StepError::modified)?;
    if let Some(text) = note {
        verified.note = Some(text);
    }
    Ok(verified)
}

// @Description: DHCP：EnableDHCP → 核对配置层确实切为自动获取；未取到租约只提示不算失败
fn apply_ip_dhcp(interface: &InterfaceInfo, wmi: &WmiSession) -> Result<Verified, StepError> {
    let note = wmi_note(
        wmi.exec_method(interface.index, "EnableDHCP", None)
            .map_err(StepError::unmodified)?,
    )
    .map_err(StepError::unmodified)?;
    let mut verified = verify_dhcp_enabled(wmi, interface.index).map_err(StepError::modified)?;
    if let Some(text) = note {
        verified.note = Some(text);
    }
    Ok(verified)
}

// @Description: 核对静态 IPv4 地址与掩码前缀是否已出现在网卡上且为手动来源，且配置层已关闭 DHCP；超时仍不一致则报出实际值
fn verify_static_ip(
    wmi: &WmiSession,
    index: u32,
    expected: Ipv4Addr,
    prefix: u8,
) -> Result<Verified, String> {
    let probe = poll_probe(|| {
        let rows = snapshot_ipv4(index)?;
        for row in rows.iter().filter(|row| row.address == expected) {
            if row.dad_state == IpDadStateDuplicate {
                return Err(format!(
                    "IP 地址 {expected} 与网络中其他主机冲突（重复地址检测失败）"
                ));
            }
        }
        let still_dhcp = wmi.dhcp_enabled(index)?;
        let matched = !still_dhcp
            && rows.iter().any(|row| {
                // Tentative / Preferred / Deprecated 都说明地址已挂到网卡上
                row.address == expected
                    && row.prefix == prefix
                    && row.prefix_origin == IpPrefixOriginManual
                    && is_present(row)
            });
        let mut actual = describe_ipv4(&rows);
        if still_dhcp {
            actual.push_str("，接口仍为 DHCP 模式");
        }
        Ok(Probe { matched, actual })
    })?;
    let item = format!("IPv4={expected}/{prefix}");
    if !probe.matched {
        return Err(format!("{item} 核对不一致：{}", probe.actual));
    }
    Ok(Verified {
        item,
        matched: true,
        note: None,
    })
}

// @Description: 核对配置层是否已切换为 DHCP 自动获取（WMI DHCPEnabled）；租约状态只作说明
fn verify_dhcp_enabled(wmi: &WmiSession, index: u32) -> Result<Verified, String> {
    let mut saw_apipa = false;
    let probe = poll_probe(|| {
        let enabled = wmi.dhcp_enabled(index)?;
        let rows = snapshot_ipv4(index)?;
        saw_apipa |= rows.iter().any(|row| row.address.is_link_local());
        // 说明里优先展示 DHCP 下发的租约；刚切换时旧的静态地址可能还挂在网卡上
        let lease = rows
            .iter()
            .find(|row| {
                is_present(row)
                    && !row.address.is_unspecified()
                    && !row.address.is_link_local()
                    && row.prefix_origin == IpPrefixOriginDhcp
            })
            .or_else(|| {
                rows.iter().find(|row| {
                    is_present(row) && !row.address.is_unspecified() && !row.address.is_link_local()
                })
            });
        Ok(Probe {
            matched: enabled,
            actual: lease
                .map(|row| {
                    let origin = if row.prefix_origin == IpPrefixOriginDhcp { "DHCP" } else { "Manual" };
                    format!("{}/{}（{origin}）", row.address, row.prefix)
                })
                .unwrap_or_default(),
        })
    })?;
    if !probe.matched {
        return Err("DHCP 核对不一致：接口仍处于静态地址模式（EnableDHCP 未生效）".into());
    }
    let note = if !probe.actual.is_empty() {
        format!("已启用 DHCP，当前地址 {}", probe.actual)
    } else if saw_apipa {
        "已启用 DHCP，尚未获取到地址（当前为 169.254 自动专用地址），请检查 DHCP 服务器".to_string()
    } else {
        "已启用 DHCP，尚未获取到地址".to_string()
    };
    Ok(Verified {
        item: "IPv4=DHCP".to_string(),
        matched: true,
        note: Some(note),
    })
}

// ---- 网关 ----

// @Description: 网关：静态模式下用 WMI SetGateways 写入网卡网关配置（支持多个网关，仅地址）；
//               空列表表示清空（地址数组与跃点数组同时传空）
fn apply_gateways(
    interface: &InterfaceInfo,
    wmi: &WmiSession,
    gateways: &[Ipv4Addr],
) -> Result<Verified, StepError> {
    // IP 步骤的核对已确认接口为静态模式（DHCP 已关闭），网关只会在此状态下写入
    if gateways.is_empty() {
        // 清空网关：地址数组与跃点数组同时传空（实测唯一可靠的清法）；是否生效以回读核对为准
        wmi_expect_ok(wmi.clear_gateways(interface.index)).map_err(StepError::unmodified)?;
    } else {
        let addresses: Vec<String> = gateways.iter().map(ToString::to_string).collect();
        wmi_expect_ok(wmi.set_gateways(interface.index, &addresses))
            .map_err(StepError::unmodified)?;
    }
    verify_gateways(interface, wmi, gateways).map_err(StepError::modified)
}

// @Description: 核对网关：配置层（DefaultIPGateway）与实际层（默认路由）都要与配置的地址一致；
//               配置层中的非 IPv4 条目（如 IPv6 网关）不参与比对
fn verify_gateways(
    interface: &InterfaceInfo,
    wmi: &WmiSession,
    expected: &[Ipv4Addr],
) -> Result<Verified, String> {
    let probe = poll_probe(|| {
        let configured: Vec<Ipv4Addr> = wmi
            .read_configured_gateways(interface.index)?
            .into_iter()
            .filter_map(|text| parse_ipv4(&text).ok())
            .collect();
        let active = default_routes(interface.index)?;
        let config_ok = same_addresses(&configured, expected);
        let active_ok = if expected.is_empty() {
            active.is_empty()
        } else {
            expected
                .iter()
                .all(|address| active.iter().any(|(hop, _)| hop == address))
        };
        let actual = format!(
            "配置层 {}，实际路由 {}",
            describe_addresses(&configured),
            describe_routes(&active)
        );
        Ok(Probe {
            matched: config_ok && active_ok,
            actual,
        })
    })?;
    let item = if expected.is_empty() {
        "网关=清空".to_string()
    } else {
        format!("网关={}", describe_addresses(expected))
    };
    if !probe.matched {
        return Err(format!("{item} 核对不一致：{}", probe.actual));
    }
    Ok(Verified {
        item,
        matched: true,
        note: None,
    })
}

// ---- 接口跃点数 ----

// @Description: 读取网卡 IPv4 接口参数：InitializeIpInterfaceEntry 初始化 → Family/InterfaceIndex → GetIpInterfaceEntry
fn get_ip_interface_row(index: u32) -> Result<MIB_IPINTERFACE_ROW, String> {
    unsafe {
        let mut row: MIB_IPINTERFACE_ROW = std::mem::zeroed();
        InitializeIpInterfaceEntry(&mut row);
        row.Family = AF_INET;
        row.InterfaceIndex = index;
        let code = GetIpInterfaceEntry(&mut row);
        if code != ERROR_SUCCESS {
            return Err(format!(
                "读取接口参数失败（GetIpInterfaceEntry {}）：{}",
                code.0,
                describe_win32(code)
            ));
        }
        Ok(row)
    }
}

// @Description: 修改接口跃点数：Get 当前行 → 只改 UseAutomaticMetric / Metric → SetIpInterfaceEntry；
//               IPv4 的 SitePrefixLength 不允许通过该函数修改，必须保持 0（微软文档明确要求）
fn set_interface_metric(index: u32, use_automatic: bool, metric: u32) -> Result<(), String> {
    unsafe {
        let mut row = get_ip_interface_row(index)?;
        row.UseAutomaticMetric = use_automatic;
        if !use_automatic {
            row.Metric = metric;
        }
        // IPv4：SitePrefixLength 必须为 0（微软文档明确要求）
        row.SitePrefixLength = 0;
        let code = SetIpInterfaceEntry(&mut row);
        if code != ERROR_SUCCESS {
            return Err(format!(
                "写入接口跃点数失败（SetIpInterfaceEntry {}）：{}",
                code.0,
                describe_win32(code)
            ));
        }
        Ok(())
    }
}

// @Description: 跃点数（接口跃点数）：设置后回读核对；None = 自动跃点（UseAutomaticMetric=TRUE）
fn apply_interface_metric(
    interface: &InterfaceInfo,
    metric: Option<u32>,
) -> Result<Verified, StepError> {
    let (use_automatic, value) = match metric {
        Some(value) => (false, value),
        None => (true, 0),
    };
    set_interface_metric(interface.index, use_automatic, value).map_err(StepError::unmodified)?;
    verify_interface_metric(interface, metric).map_err(StepError::modified)
}

// @Description: 核对接口跃点数：自动 = UseAutomaticMetric 为真；手动 = 开关为假且 Metric 与配置一致
fn verify_interface_metric(
    interface: &InterfaceInfo,
    expected: Option<u32>,
) -> Result<Verified, String> {
    let probe = poll_probe(|| {
        let row = get_ip_interface_row(interface.index)?;
        let matched = match expected {
            None => row.UseAutomaticMetric,
            Some(value) => !row.UseAutomaticMetric && row.Metric == value,
        };
        let actual = if row.UseAutomaticMetric {
            format!("自动跃点（Metric={}）", row.Metric)
        } else {
            format!("手动跃点 {}", row.Metric)
        };
        Ok(Probe { matched, actual })
    })?;
    let item = match expected {
        Some(value) => format!("跃点数={value}"),
        None => "跃点数=自动".to_string(),
    };
    if !probe.matched {
        return Err(format!("{item} 核对不一致：接口当前为 {}", probe.actual));
    }
    Ok(Verified {
        item,
        matched: true,
        note: None,
    })
}

// @Description: 跃点数修改前快照：接口当前的自动跃点开关与跃点值
fn snapshot_interface_metric(interface: &InterfaceInfo) -> Result<ItemSnapshot, String> {
    let row = get_ip_interface_row(interface.index)?;
    Ok(ItemSnapshot::InterfaceMetric {
        use_automatic: row.UseAutomaticMetric,
        metric: row.Metric,
    })
}

// @Description: 网卡当前实际生效的默认路由（前缀长度 0）：(网关, 路由 metric)，去重
fn default_routes(index: u32) -> Result<Vec<(Ipv4Addr, u32)>, String> {
    unsafe {
        let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        let code = GetIpForwardTable2(AF_INET, &mut table);
        if code != ERROR_SUCCESS {
            return Err(format!("GetIpForwardTable2 失败（{}）", code.0));
        }
        let rows = table_rows((*table).Table.as_ptr(), (*table).NumEntries);
        let mut routes: Vec<(Ipv4Addr, u32)> = rows
            .iter()
            .filter(|row| row.InterfaceIndex == index && row.DestinationPrefix.PrefixLength == 0)
            .filter_map(|row| sockaddr_to_ipv4(&row.NextHop).map(|address| (address, row.Metric)))
            .collect();
        FreeMibTable(table as *const std::ffi::c_void);
        routes.sort();
        routes.dedup();
        Ok(routes)
    }
}

/// 不考虑顺序与重复，比较两组网关地址。
fn same_addresses(actual: &[Ipv4Addr], expected: &[Ipv4Addr]) -> bool {
    let normalize = |list: &[Ipv4Addr]| -> Vec<Ipv4Addr> {
        let mut items: Vec<Ipv4Addr> = list.to_vec();
        items.sort();
        items.dedup();
        items
    };
    normalize(actual) == normalize(expected)
}

// @Description: 网关地址列表的文字描述
fn describe_addresses(addresses: &[Ipv4Addr]) -> String {
    if addresses.is_empty() {
        return "无".to_string();
    }
    addresses
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn describe_routes(routes: &[(Ipv4Addr, u32)]) -> String {
    if routes.is_empty() {
        return "无".to_string();
    }
    routes
        .iter()
        .map(|(address, metric)| format!("{address}(metric {metric})"))
        .collect::<Vec<_>>()
        .join(", ")
}

// ---- DNS ----

// @Description: 读取接口配置层 DNS。GetInterfaceDnsSettings：只填 Version、Flags 必须为空；
//               返回的字符串由 FreeInterfaceDnsSettings 统一释放（微软文档要求）
fn read_dns_config(guid: GUID) -> Result<DnsConfig, String> {
    unsafe {
        let mut settings: DNS_INTERFACE_SETTINGS = std::mem::zeroed();
        settings.Version = DNS_INTERFACE_SETTINGS_VERSION1;
        let code = GetInterfaceDnsSettings(guid, &mut settings);
        if code != ERROR_SUCCESS {
            return Err(format!(
                "读取 DNS 配置失败（GetInterfaceDnsSettings {}）：{}",
                code.0,
                describe_win32(code)
            ));
        }
        let servers = if settings.NameServer.is_null() {
            Vec::new()
        } else {
            split_servers(&settings.NameServer.to_string().unwrap_or_default())
        };
        FreeInterfaceDnsSettings(&mut settings);
        // 配置层非空即为手动 DNS；为空即自动获取（实测 GetInterfaceDnsSettings 对
        // 自动获取返回空 NameServer，不依赖 Flags 位）
        Ok(DnsConfig {
            auto: servers.is_empty(),
            servers,
        })
    }
}

// @Description: 写入接口 DNS：全新结构体，Flags 只含 DNS_SETTING_NAMESERVER，其余字段清零（微软文档要求）；
//               servers 为空表示清除手动 DNS、恢复自动获取
fn write_dns_config(guid: GUID, servers: &[String]) -> Result<(), String> {
    let text = servers.join(",");
    let holder = if text.is_empty() {
        None
    } else {
        Some(BSTR::from(text.as_str()))
    };
    let mut settings: DNS_INTERFACE_SETTINGS = unsafe { std::mem::zeroed() };
    settings.Version = DNS_INTERFACE_SETTINGS_VERSION1;
    settings.Flags = DNS_SETTING_NAMESERVER as u64;
    settings.NameServer = holder
        .as_ref()
        .map(|value| PWSTR::from_raw(value.as_ptr() as *mut u16))
        .unwrap_or(PWSTR::null());
    let code = unsafe { SetInterfaceDnsSettings(guid, &settings) };
    if code != ERROR_SUCCESS {
        return Err(format!(
            "写入 DNS 配置失败（SetInterfaceDnsSettings {}）：{}",
            code.0,
            describe_win32(code)
        ));
    }
    Ok(())
}

// @Description: DNS：写入后核对。手动：配置层与实际生效都要与配置一致；自动：核对配置层为自动获取，实际 DNS 只作说明
fn apply_dns(interface: &InterfaceInfo, servers: &[Ipv4Addr]) -> Result<Verified, StepError> {
    let texts: Vec<String> = servers.iter().map(ToString::to_string).collect();
    write_dns_config(interface.guid, &texts).map_err(StepError::unmodified)?;
    let verified = if servers.is_empty() {
        verify_dns_auto(interface)
    } else {
        verify_dns_manual(interface, &texts)
    }
    .map_err(StepError::modified)?;
    Ok(verified)
}

fn verify_dns_manual(interface: &InterfaceInfo, expected: &[String]) -> Result<Verified, String> {
    let probe = poll_probe(|| {
        let config = read_dns_config(interface.guid)?;
        let effective = read_dns_servers(interface.index)?;
        let matched = !config.auto
            && same_server_set(&config.servers, expected)
            && expected.iter().all(|server| effective.contains(server));
        Ok(Probe {
            matched,
            actual: format!(
                "配置层 {}，实际生效 {}",
                if config.auto { "自动获取".to_string() } else { config.servers.join(", ") },
                if effective.is_empty() { "无".to_string() } else { effective.join(", ") }
            ),
        })
    })?;
    let item = format!("DNS={}", expected.join(","));
    if !probe.matched {
        return Err(format!("{item} 核对不一致：{}", probe.actual));
    }
    Ok(Verified {
        item,
        matched: true,
        note: None,
    })
}

fn verify_dns_auto(interface: &InterfaceInfo) -> Result<Verified, String> {
    let probe = poll_probe(|| {
        let config = read_dns_config(interface.guid)?;
        let actual = if config.auto {
            "自动获取".to_string()
        } else {
            format!("仍为手动 {}", config.servers.join(", "))
        };
        Ok(Probe {
            matched: config.auto,
            actual,
        })
    })?;
    if !probe.matched {
        return Err(format!("DNS=自动 核对不一致：配置层{}", probe.actual));
    }
    let effective = read_dns_servers(interface.index).unwrap_or_default();
    let note = if effective.is_empty() {
        "已切换为自动获取，当前 DHCP 未下发 DNS 服务器".to_string()
    } else {
        format!("已切换为自动获取，当前 DHCP 下发 {}", effective.join(", "))
    };
    Ok(Verified {
        item: "DNS=自动".to_string(),
        matched: true,
        note: Some(note),
    })
}

// @Description: 读取网卡当前实际生效的 IPv4 DNS 列表（含 DHCP 下发的服务器）
fn read_dns_servers(index: u32) -> Result<Vec<String>, String> {
    // 不能带 GAA_FLAG_SKIP_DNS_SERVER，否则拿不到 FirstDnsServerAddress
    let flags = GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    unsafe {
        let mut size: u32 = 15_000;
        for _ in 0..3 {
            let mut buffer = vec![0u64; size.div_ceil(8) as usize];
            let ptr = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let code = WIN32_ERROR(GetAdaptersAddresses(0, flags, None, Some(ptr), &mut size));
            if code == ERROR_BUFFER_OVERFLOW {
                continue;
            }
            if code != ERROR_SUCCESS {
                return Err(format!("枚举网卡失败（GetAdaptersAddresses {}）", code.0));
            }
            let mut current = ptr;
            while !current.is_null() {
                let item = &*current;
                if item.Anonymous1.Anonymous.IfIndex == index {
                    let mut servers: Vec<String> = Vec::new();
                    let mut dns = item.FirstDnsServerAddress;
                    while !dns.is_null() {
                        let entry = &*dns;
                        if !entry.Address.lpSockaddr.is_null() {
                            let sockaddr = entry.Address.lpSockaddr as *const SOCKADDR_INET;
                            if let Some(address) = sockaddr_to_ipv4(&*sockaddr) {
                                let text = address.to_string();
                                if !servers.contains(&text) {
                                    servers.push(text);
                                }
                            }
                        }
                        dns = entry.Next;
                    }
                    return Ok(servers);
                }
                current = item.Next;
            }
            return Ok(Vec::new());
        }
    }
    Err("枚举网卡失败：缓冲区反复溢出".into())
}

// @Description: NameServer 字符串允许逗号或空格分隔（微软文档）
fn split_servers(text: &str) -> Vec<String> {
    text.split([',', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToString::to_string)
        .collect()
}

// @Description: 核对用的服务器列表：去空白、排序、去重后比较，不关心顺序
fn same_server_set(actual: &[String], expected: &[String]) -> bool {
    let normalize = |list: &[String]| {
        let mut items: Vec<String> = list
            .iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .collect();
        items.sort();
        items.dedup();
        items
    };
    normalize(actual) == normalize(expected)
}

// ---- 失败回滚 ----

/// 单步失败：modified 表示本项是否已被实际修改（决定是否纳入回滚）。
struct StepError {
    modified: bool,
    message: String,
}

impl StepError {
    /// 本项未被修改（WMI 层失败 / 前置校验失败），无需回滚。
    fn unmodified(message: String) -> Self {
        Self {
            modified: false,
            message,
        }
    }

    /// 本项已被修改但未核对到一致，需要纳入回滚。
    fn modified(message: String) -> Self {
        Self {
            modified: true,
            message,
        }
    }
}

// @Description: 处理单步结果：成功则记入回滚清单与变更说明；本项已被修改但核对不一致时纳入回滚，
//               WMI 层失败（未被修改）则不回滚本项
fn settle_step(
    label: &'static str,
    snapshot: ItemSnapshot,
    applied: &mut Vec<(&'static str, ItemSnapshot)>,
    changes: &mut Vec<Verified>,
    result: Result<Verified, StepError>,
) -> Result<(), StepError> {
    match result {
        Ok(verified) => {
            applied.push((label, snapshot));
            changes.push(verified);
            Ok(())
        }
        Err(error) => {
            if error.modified {
                applied.push((label, snapshot));
            }
            Err(error)
        }
    }
}

// @Description: 组装失败信息：原始错误在前；只回滚本次已修改的项，回滚失败单独列出、不隐藏原始错误
fn with_rollback(
    primary: String,
    applied: &[(&'static str, ItemSnapshot)],
    interface: &InterfaceInfo,
    wmi: &WmiSession,
) -> String {
    if applied.is_empty() {
        return primary;
    }
    let mut failures = Vec::new();
    for (label, snapshot) in applied.iter().rev() {
        // WMI 在连续写入后偶发瞬态错误（如实测回滚恢复网关时的 71），重试几次再报告
        let mut last_error = String::new();
        let mut restored = false;
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(300));
            }
            match restore_item(snapshot, interface, wmi) {
                Ok(()) => {
                    restored = true;
                    break;
                }
                Err(e) => last_error = e,
            }
        }
        if !restored {
            failures.push(format!("{label}：{last_error}"));
        }
    }
    if failures.is_empty() {
        format!("{primary}（已恢复修改前的配置）")
    } else {
        format!("{primary}（回滚失败，请手动检查：{}）", failures.join("；"))
    }
}

// @Description: 把某一项恢复到快照状态；不触碰未修改的项
fn restore_item(snapshot: &ItemSnapshot, interface: &InterfaceInfo, wmi: &WmiSession) -> Result<(), String> {
    match snapshot {
        ItemSnapshot::Ip {
            dhcp,
            static_addresses,
        } => {
            if *dhcp {
                wmi_note(wmi.exec_method(interface.index, "EnableDHCP", None)?)?;
            } else {
                if static_addresses.is_empty() {
                    return Err("原静态地址列表为空，无法恢复".into());
                }
                let addresses: Vec<String> = static_addresses.iter().map(|(ip, _)| ip.to_string()).collect();
                let masks: Vec<String> = static_addresses.iter().map(|(_, mask)| mask.clone()).collect();
                wmi_note(wmi.exec_method(
                    interface.index,
                    "EnableStatic",
                    Some(vec![
                        ("IPAddress", WmiParam::Strings(addresses)),
                        ("SubnetMask", WmiParam::Strings(masks)),
                    ]),
                )?)?;
            }
        }
        ItemSnapshot::Gateways(original) => {
            // 按原文恢复（空列表 = 双空数组清空），保留配置层里的非 IPv4 条目
            if original.is_empty() {
                wmi_expect_ok(wmi.clear_gateways(interface.index))?;
            } else {
                wmi_expect_ok(wmi.set_gateways(interface.index, original))?;
            }
        }
        ItemSnapshot::InterfaceMetric { use_automatic, metric } => {
            set_interface_metric(interface.index, *use_automatic, *metric)?;
        }
        ItemSnapshot::Dns(config) => {
            write_dns_config(interface.guid, if config.auto { &[] } else { &config.servers })?;
        }
    }
    Ok(())
}

// ---- 核对基础设施 ----

// @Description: 取 MIB 表的真实行切片。windows crate 把变长数组声明为 `[ROW; 1]`，
//               直接 `.iter()` 只能看到第一行；系统实际按 NumEntries 连续排布在 Table 处。
unsafe fn table_rows<'a, ROW>(first: *const ROW, count: u32) -> &'a [ROW] {
    if first.is_null() || count == 0 {
        return &[];
    }
    // SAFETY: 调用方保证 first 指向系统 API 返回的 MIB 表 Table 字段，其后连续排布 count 行；
    // 返回的切片在 FreeMibTable 之前不再使用。
    unsafe { std::slice::from_raw_parts(first, count as usize) }
}

// @Description: 轮询核对直到一致或超时；超时返回最后一次探到的实际值，由调用方决定是否算失败
fn poll_probe(mut probe: impl FnMut() -> Result<Probe, String>) -> Result<Probe, String> {
    let deadline = Instant::now() + CONFIRM_TIMEOUT;
    loop {
        let last = probe()?;
        if last.matched {
            return Ok(last);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(last);
        }
        std::thread::sleep(CONFIRM_POLL_INTERVAL.min(deadline - now));
    }
}

// @Description: 地址是否已挂到网卡上：Tentative（重复地址检测中）/ Preferred / Deprecated 都算，
//               只有 Invalid（尚未生效）与 Duplicate（冲突）不算
fn is_present(row: &Ipv4Row) -> bool {
    row.dad_state != IpDadStateInvalid && row.dad_state != IpDadStateDuplicate
}

// @Description: 把网卡上的 IPv4 现状拼成一句说明，供核对不一致时展示
fn describe_ipv4(rows: &[Ipv4Row]) -> String {
    if rows.is_empty() {
        return "网卡上暂无 IPv4 地址".to_string();
    }
    let items: Vec<String> = rows.iter().map(|row| format!("{}/{}", row.address, row.prefix)).collect();
    format!("网卡 IPv4 为 {}", items.join(", "))
}

/// 把 Win32 错误码转成系统提供的可读文本（保留原始错误码）。
fn describe_win32(code: WIN32_ERROR) -> String {
    let error = windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(code.0));
    format!("{error}")
}

fn parse_ipv4(value: &str) -> Result<Ipv4Addr, String> {
    Ipv4Addr::from_str(value.trim()).map_err(|_| format!("IP 地址不合法: {value}"))
}

fn prefix_from_mask(mask: &str) -> Result<u8, String> {
    let ip = parse_ipv4(mask)?;
    let bits = u32::from_be_bytes(ip.octets());
    let prefix = bits.leading_ones() as u8;
    if bits.wrapping_shl(prefix as u32) != 0 {
        return Err("子网掩码不是连续位掩码".into());
    }
    Ok(prefix)
}

// @Description: 从 SOCKADDR_INET 读出 IPv4 地址；非 IPv4 返回 None
fn sockaddr_to_ipv4(value: &SOCKADDR_INET) -> Option<Ipv4Addr> {
    // SAFETY: SOCKADDR_INET 是按地址族区分成员的联合体，先读 si_family，
    // 再按该族读取对应成员；调用方传入的是系统 API 填好的有效结构。
    unsafe {
        if value.si_family != AF_INET {
            return None;
        }
        Some(Ipv4Addr::from(value.Ipv4.sin_addr.S_un.S_addr.to_ne_bytes()))
    }
}

/// WMI 调用结果转为说明文字；失败直接返回 Err。
fn wmi_note(outcome: WmiOutcome) -> Result<Option<String>, String> {
    match outcome {
        WmiOutcome::Ok => Ok(None),
        WmiOutcome::OkRebootRequired => Ok(Some("系统提示需重启后完全生效".to_string())),
        WmiOutcome::OkWithNote(text) => Ok(Some(text.to_string())),
        WmiOutcome::Failed(error) => Err(error),
    }
}

/// WMI 调用结果只区分成功 / 失败（回滚与网关写入路径使用）。
fn wmi_expect_ok(result: Result<WmiOutcome, String>) -> Result<(), String> {
    match result? {
        WmiOutcome::Failed(error) => Err(error),
        _ => Ok(()),
    }
}

// ---- WMI 会话 ----

struct ComGuard;

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

unsafe fn init_com_security() {
    // 每个进程只需调用一次；重复调用返回 RPC_E_TOO_LATE，可安全忽略。
    let _ = CoInitializeSecurity(
        None,
        -1,
        None,
        None,
        RPC_C_AUTHN_LEVEL_DEFAULT,
        RPC_C_IMP_LEVEL_IMPERSONATE,
        None,
        EOAC_NONE,
        None,
    );
}

// @Description: 微软文档列出的 Win32_NetworkAdapterConfiguration 方法返回码含义
fn wmi_return_meaning(code: u32) -> Option<&'static str> {
    Some(match code {
        0 => "成功，无需重启",
        1 => "成功，需要重启",
        64 => "此平台不支持该方法（SetGateways：网卡处于 DHCP 模式时不支持）",
        65 => "未知失败",
        66 => "子网掩码无效",
        67 => "处理返回的实例时出错",
        68 => "输入参数无效",
        69 => "指定的网关超过 5 个",
        70 => "IP 地址无效",
        71 => "网关 IP 地址无效",
        72 => "访问注册表出错",
        73 => "域名无效",
        74 => "主机名无效",
        75 => "未定义主/备用 WINS 服务器",
        76 => "文件无效",
        77 => "系统路径无效",
        78 => "文件复制失败",
        79 => "安全参数无效",
        80 => "无法配置 TCP/IP 服务",
        81 => "无法配置 DHCP 服务",
        82 => "无法续租 DHCP 租约",
        83 => "无法释放 DHCP 租约",
        84 => "网卡未启用 IP",
        85 => "网卡未启用 IPX",
        86 => "帧/网络号越界",
        87 => "帧类型无效",
        88 => "网络号无效",
        89 => "网络号重复",
        90 => "参数越界",
        91 => "访问被拒绝",
        92 => "内存不足",
        93 => "已存在",
        94 => "路径、文件或对象未找到",
        95 => "无法通知服务",
        96 => "无法通知 DNS 服务",
        97 => "接口不可配置",
        98 => "并非所有 DHCP 租约都能释放/续租",
        100 => "网卡未启用 DHCP",
        101 => "其他错误",
        2147786788 => "未获得写锁（INetCfgLock::AcquireWriteLock）",
        _ => return None,
    })
}

// @Description: 按具体方法解读返回码。文档注明：EnableStatic 在适配器已是静态地址时返回 81，但设置仍已生效。
//               未知返回码按未知状态处理，不认定成功
fn classify_wmi(method: &str, code: u32) -> WmiOutcome {
    if code == 0 {
        return WmiOutcome::Ok;
    }
    if code == 1 {
        return WmiOutcome::OkRebootRequired;
    }
    if code == 81 && method == "EnableStatic" {
        return WmiOutcome::OkWithNote("适配器原已是静态地址，WMI 返回 81 但新配置已生效");
    }
    match wmi_return_meaning(code) {
        Some(meaning) => WmiOutcome::Failed(format!("WMI {method} 返回 {code}：{meaning}")),
        None => WmiOutcome::Failed(format!("WMI {method} 返回未知返回码 {code}（未认定成功）")),
    }
}

/// 一次 WMI 会话：连接 root\cimv2 一次，供本次请求内的多次方法调用与属性读取复用。
/// 字段顺序保证 IWbemServices 先于 COM 初始化守卫释放。
struct WmiSession {
    services: IWbemServices,
    _com: ComGuard,
}

impl WmiSession {
    fn connect() -> Result<Self, String> {
        unsafe {
            if let Err(e) = CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
                return Err(format!("CoInitializeEx 失败: {e:?}"));
            }
            init_com_security();
            let com = ComGuard;
            // WbemLocator 在本机注册为 InprocServer32；使用 LOCAL_SERVER 会返回
            // REGDB_E_CLASSNOTREG (0x80040154)。
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("创建 WMI Locator 失败: {e:?}"))?;
            // Inproc Locator 不是代理对象，不设置 CoSetProxyBlanket。
            let namespace = BSTR::from("root\\cimv2");
            let empty = BSTR::from("");
            let services = locator
                .ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
                .map_err(|e| format!("连接 WMI 命名空间失败: {e:?}"))?;
            CoSetProxyBlanket(
                &services,
                RPC_C_AUTHN_WINNT,
                0,
                None,
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOLE_AUTHENTICATION_CAPABILITIES(0),
            )
            .map_err(|e| format!("WMI Services 身份验证失败: {e:?}"))?;
            Ok(Self {
                services,
                _com: com,
            })
        }
    }

    // @Description: 找到网卡对应的 Win32_NetworkAdapterConfiguration 实例对象
    fn config_object(&self, index: u32) -> Result<IWbemClassObject, String> {
        unsafe {
            let query = BSTR::from(format!(
                "SELECT * FROM Win32_NetworkAdapterConfiguration WHERE InterfaceIndex = {index}"
            ));
            let language = BSTR::from("WQL");
            let enumerator: IEnumWbemClassObject = self
                .services
                .ExecQuery(&language, &query, WBEM_GENERIC_FLAG_TYPE(0), None)
                .map_err(|e| format!("查询网卡 WMI 对象失败: {e:?}"))?;
            let mut objects = [None];
            let mut returned = 0u32;
            let hr = enumerator.Next(-1, &mut objects, &mut returned);
            if hr.is_err() || returned == 0 || objects[0].is_none() {
                return Err("未找到网卡对应的 WMI 配置对象".into());
            }
            Ok(objects[0].clone().expect("已检查非空"))
        }
    }

    // @Description: 执行网卡配置方法并按方法解读返回码
    fn exec_method(
        &self,
        index: u32,
        method: &str,
        params: Option<Vec<(&str, WmiParam)>>,
    ) -> Result<WmiOutcome, String> {
        unsafe {
            let object = self.config_object(index)?;

            // IWbemClassObject 的系统属性名是 __PATH；Path_ 是脚本对象 SWbemObject 的属性名。
            let path_name = BSTR::from("__PATH");
            let mut path_variant = VARIANT::default();
            object
                .Get(&path_name, 0, &mut path_variant, None, None)
                .map_err(|e| format!("读取 WMI 对象路径失败: {e:?}"))?;
            let object_path = {
                let inner = &*path_variant.Anonymous.Anonymous;
                let bstr = &*inner.Anonymous.bstrVal;
                if inner.vt != VT_BSTR || bstr.is_empty() {
                    return Err("WMI 对象路径不是字符串".into());
                }
                bstr.clone()
            };
            let _ = VariantClear(&mut path_variant);
            if object_path.is_empty() {
                return Err("WMI 对象路径为空".into());
            }

            let in_params = match params {
                Some(entries) => {
                    // GetMethod 只能用于类定义，不能用于查询返回的实例对象。
                    let class_name = BSTR::from("Win32_NetworkAdapterConfiguration");
                    let mut class_object: Option<IWbemClassObject> = None;
                    self.services
                        .GetObject(
                            &class_name,
                            WBEM_GENERIC_FLAG_TYPE(0),
                            None,
                            Some(&mut class_object),
                            None,
                        )
                        .map_err(|e| format!("读取 WMI 类定义失败: {e:?}"))?;
                    let class_object = class_object.ok_or("未找到 WMI 类定义")?;

                    let method_name = BSTR::from(method);
                    let mut signature: Option<IWbemClassObject> = None;
                    class_object
                        .GetMethod(&method_name, 0, &mut signature, std::ptr::null_mut())
                        .map_err(|e| format!("读取 WMI 方法签名失败: {e:?}"))?;
                    let signature = signature.ok_or("WMI 方法签名不存在")?;
                    let instance = signature
                        .SpawnInstance(0)
                        .map_err(|e| format!("创建 WMI 参数实例失败: {e:?}"))?;
                    for (name, value) in entries {
                        let name_bstr = BSTR::from(name);
                        let mut variant = match value {
                            WmiParam::Strings(values) => bstr_array_variant(&values)?,
                            WmiParam::U16s(values) => i4_array_variant(&values)?,
                        };
                        let put = instance
                            .Put(&name_bstr, 0, &variant, 0)
                            .map_err(|e| format!("写入 WMI 参数 {name} 失败: {e:?}"));
                        free_variant(&mut variant);
                        put?;
                    }
                    Some(instance)
                }
                None => None,
            };

            let mut out_params: Option<IWbemClassObject> = None;
            let method_name = BSTR::from(method);
            let exec = match &in_params {
                Some(instance) => self.services.ExecMethod(
                    &object_path,
                    &method_name,
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    Some(instance),
                    Some(&mut out_params),
                    None,
                ),
                None => self.services.ExecMethod(
                    &object_path,
                    &method_name,
                    WBEM_GENERIC_FLAG_TYPE(0),
                    None,
                    None::<&IWbemClassObject>,
                    Some(&mut out_params),
                    None,
                ),
            };
            exec.map_err(|e| format!("WMI {method} 调用失败: {e:?}"))?;

            let out = out_params.ok_or("WMI 未返回执行结果")?;
            let return_name = BSTR::from("ReturnValue");
            let mut result = VARIANT::default();
            out.Get(&return_name, 0, &mut result, None, None)
                .map_err(|e| format!("读取 WMI 返回值失败: {e:?}"))?;
            let code = {
                let inner = &*result.Anonymous.Anonymous;
                inner.Anonymous.lVal as u32
            };
            let _ = VariantClear(&mut result);
            Ok(classify_wmi(method, code))
        }
    }

    // @Description: 尝试清空网关：地址数组与跃点数组同时传空。部分 Windows 版本接受并清空，
    //               部分版本静默忽略（实测）；是否真的清空以回读核对为准，失败时明确报错
    fn clear_gateways(&self, index: u32) -> Result<WmiOutcome, String> {
        self.exec_method(
            index,
            "SetGateways",
            Some(vec![
                ("DefaultIPGateway", WmiParam::Strings(Vec::new())),
                ("GatewayCostMetric", WmiParam::U16s(Vec::new())),
            ]),
        )
    }

    // @Description: 用 WMI SetGateways 写入网卡网关配置（持久化配置，Windows 自行维护活动路由）；
    //               只写本次配置的 IPv4 网关（回滚路径才会按原文恢复非 IPv4 条目）；
    //               不传 GatewayCostMetric，路由跃点交给 Windows 默认值（接口跃点数由 SetIpInterfaceEntry 单独控制）
    fn set_gateways(&self, index: u32, addresses: &[String]) -> Result<WmiOutcome, String> {
        self.exec_method(
            index,
            "SetGateways",
            Some(vec![("DefaultIPGateway", WmiParam::Strings(addresses.to_vec()))]),
        )
    }

    // @Description: 读取配置层「是否 DHCP 自动获取」（Win32_NetworkAdapterConfiguration.DHCPEnabled）
    fn dhcp_enabled(&self, index: u32) -> Result<bool, String> {
        unsafe {
            let object = self.config_object(index)?;
            let mut variant = VARIANT::default();
            object
                .Get(&BSTR::from("DHCPEnabled"), 0, &mut variant, None, None)
                .map_err(|e| format!("读取 WMI 属性 DHCPEnabled 失败: {e:?}"))?;
            let inner = &*variant.Anonymous.Anonymous;
            let enabled = inner.vt == VT_BOOL && inner.Anonymous.boolVal.as_bool();
            let _ = VariantClear(&mut variant);
            Ok(enabled)
        }
    }

    // @Description: 读取网卡配置层的网关列表（Win32_NetworkAdapterConfiguration.DefaultIPGateway，
    //               按原文保留含 IPv6 条目）
    fn read_configured_gateways(&self, index: u32) -> Result<Vec<String>, String> {
        unsafe {
            let object = self.config_object(index)?;
            self.read_string_array(&object, "DefaultIPGateway")
        }
    }

    unsafe fn read_string_array(&self, object: &IWbemClassObject, name: &str) -> Result<Vec<String>, String> {
        let mut variant = VARIANT::default();
        object
            .Get(&BSTR::from(name), 0, &mut variant, None, None)
            .map_err(|e| format!("读取 WMI 属性 {name} 失败: {e:?}"))?;
        let items = self.variant_strings(&variant);
        let _ = VariantClear(&mut variant);
        items
    }

    // @Description: 读取 VARIANT 中的 SAFEARRAY。注意元素类型取决于数组本身的 vartype：
    //               VT_ARRAY|VT_BSTR 的元素是裸 BSTR 指针、VT_ARRAY|VT_I4 的元素是裸 i32，
    //               只有 VT_ARRAY|VT_VARIANT 的元素才是 VARIANT（内存由 VariantClear 释放）
    unsafe fn variant_strings(&self, variant: &VARIANT) -> Result<Vec<String>, String> {
        let inner = &*variant.Anonymous.Anonymous;
        if inner.vt == VT_NULL || inner.vt == VT_EMPTY {
            return Ok(Vec::new());
        }
        if inner.vt.0 & VT_ARRAY.0 == 0 {
            return Err(format!("WMI 属性不是数组（vt={}）", inner.vt.0));
        }
        let array = inner.Anonymous.parray;
        let element_type = SafeArrayGetVartype(array).map_err(|e| format!("SafeArrayGetVartype 失败: {e:?}"))?;
        let lower = SafeArrayGetLBound(array, 1).map_err(|e| format!("SafeArrayGetLBound 失败: {e:?}"))?;
        let upper = SafeArrayGetUBound(array, 1).map_err(|e| format!("SafeArrayGetUBound 失败: {e:?}"))?;
        let mut items = Vec::new();
        for position in lower..=upper {
            if element_type == VT_BSTR {
                // 元素是数组持有的 BSTR 指针：只读内容，不接管内存
                let mut pointer: *mut u16 = std::ptr::null_mut();
                SafeArrayGetElement(array, &position, (&mut pointer as *mut *mut u16).cast())
                    .map_err(|e| format!("SafeArrayGetElement 失败: {e:?}"))?;
                if !pointer.is_null() {
                    let text = PWSTR::from_raw(pointer).to_string().unwrap_or_default();
                    if !text.trim().is_empty() {
                        items.push(text);
                    }
                }
            } else if element_type == VT_VARIANT {
                let mut element: VARIANT = std::mem::zeroed();
                SafeArrayGetElement(array, &position, (&mut element as *mut VARIANT).cast())
                    .map_err(|e| format!("SafeArrayGetElement 失败: {e:?}"))?;
                let converted = variant_string(&element);
                let _ = VariantClear(&mut element);
                items.push(converted.ok_or_else(|| format!("WMI 数组元素类型不支持（vt={element_type:?}）"))?);
            } else {
                return Err(format!("WMI 字符串数组元素类型不支持（vartype={element_type:?}）"));
            }
        }
        Ok(items)
    }

}

// @Description: VARIANT 元素 → 字符串（VT_BSTR）
unsafe fn variant_string(element: &VARIANT) -> Option<String> {
    let inner = &*element.Anonymous.Anonymous;
    if inner.vt != VT_BSTR {
        return None;
    }
    let bstr = &*inner.Anonymous.bstrVal;
    if bstr.is_empty() {
        None
    } else {
        Some(bstr.to_string())
    }
}

// @Description: WMI 方法返回码 → 分级结果
fn free_variant(variant: &mut VARIANT) {
    unsafe {
        // VariantClear 会释放 SAFEARRAY 及其中 BSTR，不要重复 SafeArrayDestroy。
        let _ = VariantClear(variant);
    }
}

fn bstr_array_variant(values: &[String]) -> Result<VARIANT, String> {
    unsafe {
        let array = SafeArrayCreateVector(VT_BSTR, 0, values.len() as u32);
        if array.is_null() {
            return Err("创建 WMI 字符串数组失败".into());
        }
        for (index, value) in values.iter().enumerate() {
            let element = index as i32;
            let bstr = BSTR::from(value.as_str());
            SafeArrayPutElement(array, &element, bstr.as_ptr() as *const std::ffi::c_void)
                .map_err(|e| format!("写入 WMI 字符串数组失败: {e:?}"))?;
        }
        let mut variant = VARIANT::default();
        {
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VARENUM(VT_BSTR.0 | VT_ARRAY.0);
            inner.Anonymous.parray = array;
        }
        Ok(variant)
    }
}

// @Description: WMI 的 uint16[] 参数用 VT_ARRAY | VT_I4 传递（清空网关时传空数组）
fn i4_array_variant(values: &[u16]) -> Result<VARIANT, String> {
    unsafe {
        let array = SafeArrayCreateVector(VT_I4, 0, values.len() as u32);
        if array.is_null() {
            return Err("创建 WMI 整数数组失败".into());
        }
        for (index, value) in values.iter().enumerate() {
            let element = index as i32;
            let value = *value as i32;
            SafeArrayPutElement(array, &element, &value as *const i32 as *const std::ffi::c_void)
                .map_err(|e| format!("写入 WMI 整数数组失败: {e:?}"))?;
        }
        let mut variant = VARIANT::default();
        {
            let inner = &mut *variant.Anonymous.Anonymous;
            inner.vt = VARENUM(VT_I4.0 | VT_ARRAY.0);
            inner.Anonymous.parray = array;
        }
        Ok(variant)
    }
}

// @Description: 诊断用：确认 WbemLocator 能以正确的 CLSCTX 创建并连接 WMI，且能构造 EnableStatic 参数
pub(crate) fn probe_wmi() -> Result<String, String> {
    unsafe {
        if let Err(e) = CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
            return Err(format!("CoInitializeEx 失败: {e:?}"));
        }
        init_com_security();
        let _com = ComGuard;
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("创建 WMI Locator 失败: {e:?}"))?;
        let namespace = BSTR::from("root\\cimv2");
        let empty = BSTR::from("");
        let services = locator
            .ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
            .map_err(|e| format!("连接 WMI 命名空间失败: {e:?}"))?;
        let query = BSTR::from(
            "SELECT * FROM Win32_NetworkAdapterConfiguration WHERE IPEnabled = TRUE",
        );
        let language = BSTR::from("WQL");
        let enumerator = services
            .ExecQuery(&language, &query, WBEM_GENERIC_FLAG_TYPE(0), None)
            .map_err(|e| format!("WMI 查询失败: {e:?}"))?;
        let mut objects = [None];
        let mut returned = 0u32;
        let hr = enumerator.Next(-1, &mut objects, &mut returned);
        if hr.is_err() || returned == 0 {
            return Err("未查询到网卡 WMI 对象".into());
        }
        let object = objects[0].as_ref().ok_or("WMI 对象为空")?;

        let path_name = BSTR::from("__PATH");
        let mut path_variant = VARIANT::default();
        object
            .Get(&path_name, 0, &mut path_variant, None, None)
            .map_err(|e| format!("读取 WMI 对象路径失败: {e:?}"))?;
        let object_path = {
            let inner = &*path_variant.Anonymous.Anonymous;
            let bstr = &*inner.Anonymous.bstrVal;
            if inner.vt != VT_BSTR || bstr.is_empty() {
                return Err("WMI 对象路径不是字符串".into());
            }
            bstr.clone()
        };
        let _ = VariantClear(&mut path_variant);

        let class_name = BSTR::from("Win32_NetworkAdapterConfiguration");
        let mut class_object: Option<IWbemClassObject> = None;
        services
            .GetObject(
                &class_name,
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                Some(&mut class_object),
                None,
            )
            .map_err(|e| format!("读取 WMI 类定义失败: {e:?}"))?;
        let class_object = class_object.ok_or("未找到 WMI 类定义")?;

        let method_name = BSTR::from("EnableDHCP");
        let mut signature: Option<IWbemClassObject> = None;
        class_object
            .GetMethod(&method_name, 0, &mut signature, std::ptr::null_mut())
            .map_err(|e| format!("读取 EnableDHCP 方法签名失败: {e:?}"))?;
        // EnableDHCP 无入参，ppInSignature 为 NULL 是正常情况。

        let static_name = BSTR::from("EnableStatic");
        let mut static_signature: Option<IWbemClassObject> = None;
        class_object
            .GetMethod(&static_name, 0, &mut static_signature, std::ptr::null_mut())
            .map_err(|e| format!("读取 EnableStatic 方法签名失败: {e:?}"))?;
        let static_signature = static_signature.ok_or("EnableStatic 方法签名不存在")?;
        let static_instance = static_signature
            .SpawnInstance(0)
            .map_err(|e| format!("创建 EnableStatic 参数实例失败: {e:?}"))?;
        let ip_name = BSTR::from("IPAddress");
        let mask_name = BSTR::from("SubnetMask");
        let mut ip_variant = bstr_array_variant(&["192.0.2.10".to_string()])?;
        let put_ip = static_instance.Put(&ip_name, 0, &ip_variant, 0);
        free_variant(&mut ip_variant);
        put_ip.map_err(|e| format!("写入 IPAddress 参数失败: {e:?}"))?;
        let mut mask_variant = bstr_array_variant(&["255.255.255.0".to_string()])?;
        let put_mask = static_instance.Put(&mask_name, 0, &mask_variant, 0);
        free_variant(&mut mask_variant);
        put_mask.map_err(|e| format!("写入 SubnetMask 参数失败: {e:?}"))?;

        Ok(format!(
            "WMI 正常；对象路径长度 {}；EnableDHCP / EnableStatic 参数构造正常",
            object_path.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Networking::WinSock::{AF_INET6, IpDadStatePreferred, IpDadStateTentative};

    fn row(address: [u8; 4], prefix: u8, dad_state: NL_DAD_STATE) -> Ipv4Row {
        Ipv4Row {
            address: Ipv4Addr::from(address),
            prefix,
            prefix_origin: IpPrefixOriginManual,
            dad_state,
        }
    }

    fn example_params() -> ApplyParams {
        ApplyParams {
            adapter: String::new(),
            adapter_guid: String::new(),
            ip_enabled: true,
            dhcp: false,
            ip: "192.168.1.10".into(),
            mask: "255.255.255.0".into(),
            gateways: vec!["192.168.1.1".to_string()],
            metric: None,
            dns_enabled: true,
            dns_dhcp: false,
            dns1: "223.5.5.5".into(),
            dns2: String::new(),
        }
    }

    #[test]
    fn sockaddr_to_ipv4_rejects_non_ipv4() {
        let mut value: SOCKADDR_INET = Default::default();
        // 联合体字段写入是安全操作，读取才需要 unsafe
        value.si_family = AF_INET6;
        assert_eq!(sockaddr_to_ipv4(&value), None);
    }

    #[test]
    fn present_unless_invalid_or_duplicate() {
        // 重复地址检测中（Tentative）也算已挂到网卡上，避免 DAD 耗时导致误判
        assert!(is_present(&row([192, 168, 1, 10], 24, IpDadStateTentative)));
        assert!(is_present(&row([192, 168, 1, 10], 24, IpDadStatePreferred)));
        assert!(!is_present(&row([192, 168, 1, 10], 24, IpDadStateInvalid)));
        assert!(!is_present(&row([192, 168, 1, 10], 24, IpDadStateDuplicate)));
    }

    #[test]
    fn describe_lists_actual_addresses() {
        assert_eq!(describe_ipv4(&[]), "网卡上暂无 IPv4 地址");
        let rows = [
            row([10, 0, 0, 5], 24, IpDadStatePreferred),
            row([169, 254, 1, 2], 16, IpDadStateTentative),
        ];
        assert_eq!(describe_ipv4(&rows), "网卡 IPv4 为 10.0.0.5/24, 169.254.1.2/16");
    }

    #[test]
    fn server_set_ignores_order_and_blanks() {
        assert!(same_server_set(
            &["223.5.5.5".to_string(), "114.114.114.114".to_string()],
            &["114.114.114.114".to_string(), " 223.5.5.5 ".to_string(), String::new()],
        ));
        assert!(!same_server_set(
            &["223.5.5.5".to_string()],
            &["223.5.5.5".to_string(), "114.114.114.114".to_string()],
        ));
        assert!(same_server_set(&[], &[]));
    }

    #[test]
    fn server_text_splits_on_comma_or_space() {
        // 微软文档：NameServer 字符串允许逗号或空格分隔
        assert_eq!(
            split_servers("1.1.1.1, 2.2.2.2 3.3.3.3,,"),
            vec!["1.1.1.1".to_string(), "2.2.2.2".to_string(), "3.3.3.3".to_string()]
        );
    }

    #[test]
    fn mask_round_trips_prefix() {
        assert_eq!(mask_from_prefix(0), "0.0.0.0");
        assert_eq!(mask_from_prefix(24), "255.255.255.0");
        assert_eq!(mask_from_prefix(32), "255.255.255.255");
        assert_eq!(prefix_from_mask(&mask_from_prefix(16)).unwrap(), 16);
    }

    #[test]
    fn guid_text_parses_back() {
        let text = "{4D36E972-E325-11CE-BFC1-08002BE10318}";
        let guid = parse_guid(text).expect("braced guid");
        assert_eq!(guid_text(&guid), "4D36E972-E325-11CE-BFC1-08002BE10318");
        let lower = parse_guid("4d36e972-e325-11ce-bfc1-08002be10318").expect("lowercase guid");
        assert_eq!(lower, guid);
        assert!(parse_guid("not-a-guid").is_err());
    }

    #[test]
    fn wmi_codes_are_classified_per_method() {
        // 文档：EnableStatic 在适配器已是静态地址时返回 81 但设置已生效
        assert!(matches!(classify_wmi("EnableStatic", 81), WmiOutcome::OkWithNote(_)));
        assert!(matches!(classify_wmi("EnableDHCP", 81), WmiOutcome::Failed(_)));
        assert!(matches!(classify_wmi("SetGateways", 64), WmiOutcome::Failed(ref e) if e.contains("DHCP")));
        assert!(matches!(classify_wmi("EnableDHCP", 0), WmiOutcome::Ok));
        assert!(matches!(classify_wmi("EnableDHCP", 1), WmiOutcome::OkRebootRequired));
        // 未知返回码不认定成功
        assert!(matches!(classify_wmi("EnableDHCP", 4242), WmiOutcome::Failed(ref e) if e.contains("未知")));
    }

    #[test]
    fn validation_covers_each_config_item() {
        let mut params = example_params();
        let plan = validate_params(&params).expect("valid");
        assert_eq!(plan.ip, Some((Ipv4Addr::new(192, 168, 1, 10), 24)));
        // 跃点数留空 = 自动跃点
        assert_eq!(plan.gateways, vec![Ipv4Addr::new(192, 168, 1, 1)]);
        assert_eq!(plan.metric, None);
        assert_eq!(plan.dns, vec![Ipv4Addr::new(223, 5, 5, 5)]);

        // 只配置 DNS：IP 与网关字段即便为空也不参与校验
        params.ip_enabled = false;
        params.ip = String::new();
        params.mask = String::new();
        params.gateways.clear();
        let plan = validate_params(&params).expect("dns only");
        assert!(plan.ip.is_none() && plan.gateways.is_empty() && plan.dns.len() == 1);

        // 跃点数越界、网关重复、网关地址非法、掩码不连续、DNS 重复都要被拦下
        let mut bad = example_params();
        bad.metric = Some(0);
        assert!(validate_params(&bad).unwrap_err().contains("跃点数"));
        let mut bad = example_params();
        bad.gateways.push("192.168.1.2".to_string());
        assert!(validate_params(&bad).is_ok());
        let mut bad = example_params();
        bad.gateways.push("192.168.1.1".to_string());
        assert!(validate_params(&bad).unwrap_err().contains("重复"));
        let mut bad = example_params();
        bad.gateways = vec!["169.254.1.1".to_string()];
        assert!(validate_params(&bad).unwrap_err().contains("不可用"));
        let mut bad = example_params();
        bad.mask = "255.0.255.0".into();
        assert!(validate_params(&bad).unwrap_err().contains("连续"));
        let mut bad = example_params();
        bad.dns2 = "223.5.5.5".into();
        assert!(validate_params(&bad).unwrap_err().contains("重复"));
        let mut bad = example_params();
        bad.gateways = (1..=6).map(|i| format!("192.168.1.{i}")).collect();
        assert!(validate_params(&bad).unwrap_err().contains("最多"));
    }

    #[test]
    fn static_address_rejects_network_and_broadcast() {
        let mut params = example_params();
        params.ip = "192.168.1.0".into();
        assert!(validate_params(&params).unwrap_err().contains("网段地址"));

        params.ip = "192.168.1.255".into();
        assert!(validate_params(&params).unwrap_err().contains("广播地址"));

        // /31 用于点对点链路，没有网段地址与广播地址
        params.ip = "10.0.0.0".into();
        params.mask = "255.255.255.254".into();
        params.gateways.clear();
        assert!(validate_params(&params).is_ok());
    }

    #[test]
    fn snapshot_sees_loopback_address() {
        // 回环接口 IfIndex 恒为 1（127.0.0.1/8）：用真实系统表验证「按接口过滤 + 字节序 + 前缀」解析
        let rows = snapshot_ipv4(1).expect("GetUnicastIpAddressTable");
        assert!(
            rows.iter().any(|row| row.address == Ipv4Addr::new(127, 0, 0, 1) && row.prefix == 8),
            "loopback not found in {rows:?}"
        );
    }

    #[test]
    fn read_back_helpers_work_on_loopback() {
        // 只读：回环接口不应有默认路由；实际 DNS 列表读取不应报错
        assert!(default_routes(1).expect("GetIpForwardTable2").is_empty());
        let _ = read_dns_servers(1).expect("GetAdaptersAddresses");
    }

    /// 诊断用：打印本机全部网卡的 IPv4 / 默认路由 / DNS / 配置层状态（只读）。
    /// 运行：cargo test dump_adapters -- --ignored --nocapture
    #[test]
    #[ignore]
    fn dump_adapters() {
        for item in list_interfaces().expect("list") {
            let ipv4 = snapshot_ipv4(item.index).unwrap_or_default();
            let routes = default_routes(item.index).unwrap_or_default();
            let dns = read_dns_servers(item.index).unwrap_or_default();
            let config = read_dns_config(item.guid);
            println!(
                "[{}] {} | GUID {} | up={} | IPv4={ipv4:?} | 默认路由={routes:?} | 实际 DNS={dns:?} | 配置层 DNS={config:?}",
                item.index,
                item.name,
                guid_text(&item.guid),
                item.oper_status == IfOperStatusUp,
            );
        }
        if let Ok(wmi) = WmiSession::connect() {
            for item in list_interfaces().expect("list") {
                if item.oper_status == IfOperStatusUp {
                    println!(
                        "[{}] 配置层 DHCP={} 网关={:?}",
                        item.index,
                        wmi.dhcp_enabled(item.index).unwrap_or(false),
                        wmi.read_configured_gateways(item.index)
                    );
                }
            }
        }
    }
}
