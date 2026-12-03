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

/// 创建不带失焦校验的输入框状态，避免 fc-ui 默认显示 “Valid input”。
pub(crate) fn plain_input_state(cx: &mut Context<InputState>) -> InputState {
    let mut state = InputState::new(cx);
    state.validate_on_blur = false;
    state
}

/// 提醒设置表单状态（对话框内单选/复选，需跨帧保持）。
#[derive(Clone, Copy)]
pub(crate) struct ReminderFormState {
    pub(crate) channel: crate::reminder::ReminderChannel,
    pub(crate) frequency: crate::reminder::ReminderFrequency,
    pub(crate) unit: crate::reminder::IntervalUnit,
    /// 周几位掩码：周一=1<<0 … 周日=1<<6。
    pub(crate) weekdays: u8,
}

impl Default for ReminderFormState {
    fn default() -> Self {
        Self {
            channel: crate::reminder::ReminderChannel::Dialog,
            frequency: crate::reminder::ReminderFrequency::Times,
            unit: crate::reminder::IntervalUnit::Minute,
            weekdays: 0,
        }
    }
}

/// 右键菜单来源区域（左栏空白 vs 中栏空白 → 菜单不同）
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuOrigin {
    /// 左栏（菜单树）空白处：右键 → 新建分组
    LeftPanel,
    /// 中栏（资源工作区）空白处：右键 → 添加资源
    CenterPanel,
}

/// 右键菜单作用对象。
#[derive(Clone)]
pub(crate) enum MenuTarget {
    /// 空白处右键（左栏 / 中栏来源不同，菜单内容也不同）
    Root { origin: MenuOrigin },
    /// 某个具体节点（左侧树里的分组节点）。
    Node {
        id: String,
        depth: usize,
        can_create: bool,
        /// 是否为资源节点（资源节点不显示「新建分组」）。
        is_resource: bool,
    },
    /// 右侧便签（记录表）。
    Note {
        note_id: i64,
        title: String,
    },
    /// 中栏便签内的单条记录。
    NoteRecord {
        record_id: i64,
        title: String,
    },
    /// 中栏记录表（列表空白 / 表头）：整表导出与导入。
    RecordList,
    /// 中间工作区的资源卡片（resource_entry 绑定，不是 resource 本体）。
    Resource {
        entry_id: i64,
        resource_id: i64,
        rtype: String,
        path: Option<String>,
        url: Option<String>,
        target_path: Option<String>,
        launch_args: Option<String>,
        name: String,
    },
    /// 网卡配置页左侧配置列表中的某一项。
    NetworkProfile {
        id: String,
        name: String,
    },
    /// 客户端列表中的某个文件 / 目录项。
    FtpClientEntry {
        index: usize,
        name: String,
        is_dir: bool,
    },
    /// 客户端列表空白处（上传 / 新建 / 刷新）。
    FtpClientBlank,
}

/// 中栏视图模式（需求③：兼顾展示资源、修改配置、便签编辑区）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CenterView {
    /// 默认：当前选中菜单的资源卡片网格。
    Resources,
    /// 配置面板（需求⑥：平时隐藏，点配置按钮时显示）。
    Config,
    /// 便签记录编辑。
    Notes,
    /// 网卡配置：多个预配置槽位，可由托盘右键菜单快速切换。
    NetworkProfiles,
    /// 环境变量管理：用户 / 系统变量的增删改（经高权限服务）。
    EnvironmentVars,
    /// HTTP 服务器：静态 Web 部署配置与启停。
    HttpServer,
    /// 文件服务器：FTP / TFTP 共享目录与启停。
    FileServer,
    /// Host 编辑：hosts 映射条目的增删改（经高权限服务落盘）。
    HostEdit,
}

/// 文件服务器页的两个子页：本机服务器配置 / FTP 客户端浏览。
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FileServerTab {
    /// 服务器：FTP / TFTP 共享与启停。
    #[default]
    Server,
    /// 客户端：连接远端 FTP 后像文件浏览器一样操作。
    Client,
}

impl FileServerTab {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Server => "服务器",
            Self::Client => "客户端",
        }
    }
}

/// 客户端：目录缓存（LRU + 全局条目上限）。
///
/// FTP 的 `LIST` 没有分页，单次必然整目录返回；这里用缓存 + 上限把
/// 「来回切目录重复 LIST」和「超大目录累积占内存」两件事都挡住。
pub(crate) struct FtpDirCache {
    map: std::collections::HashMap<String, std::rc::Rc<Vec<crate::ftp_client::RemoteEntry>>>,
    /// LRU 顺序：队尾是最近使用。
    order: std::collections::VecDeque<String>,
    /// 当前累计条目数，用于全局预算控制。
    total_entries: usize,
}

/// 缓存最多保留的目录数。
const FTP_CACHE_MAX_DIRS: usize = 32;
/// 缓存累计条目预算（约 20 万条，单条约 100B，约 20MB 上限）。
const FTP_CACHE_MAX_ENTRIES: usize = 200_000;

impl Default for FtpDirCache {
    fn default() -> Self {
        Self {
            map: std::collections::HashMap::new(),
            order: std::collections::VecDeque::new(),
            total_entries: 0,
        }
    }
}

impl FtpDirCache {
    // @Description: 读缓存并把该目录移到 LRU 队尾
    pub(crate) fn get(
        &mut self,
        dir: &str,
    ) -> Option<std::rc::Rc<Vec<crate::ftp_client::RemoteEntry>>> {
        let hit = self.map.get(dir)?.clone();
        self.touch(dir);
        Some(hit)
    }

    // @Description: 写入缓存，必要时按 LRU 淘汰
    pub(crate) fn insert(
        &mut self,
        dir: String,
        entries: std::rc::Rc<Vec<crate::ftp_client::RemoteEntry>>,
    ) {
        // 覆盖旧值时先扣掉旧条目数
        if let Some(old) = self.map.get(&dir) {
            self.total_entries = self.total_entries.saturating_sub(old.len());
            self.order.retain(|key| key != &dir);
        }
        self.total_entries += entries.len();
        self.map.insert(dir.clone(), entries);
        self.order.push_back(dir);
        self.evict();
    }

    // @Description: 让某个目录失效（变更操作后调用）
    pub(crate) fn invalidate(&mut self, dir: &str) {
        if let Some(old) = self.map.remove(dir) {
            self.total_entries = self.total_entries.saturating_sub(old.len());
            self.order.retain(|key| key != dir);
        }
    }

    // @Description: 让某目录及其父目录失效（增删改会影响父目录的列表）
    pub(crate) fn invalidate_with_parent(&mut self, dir: &str) {
        self.invalidate(dir);
        if let Some(parent) = crate::ftp_client::parent_remote(dir) {
            self.invalidate(&parent);
        }
    }

    // @Description: 清空全部缓存（断开 / 重连时调用）
    pub(crate) fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.total_entries = 0;
    }

    /// 当前缓存的目录数与条目数（仅供测试断言）。
    #[cfg(test)]
    pub(crate) fn stats(&self) -> (usize, usize) {
        (self.map.len(), self.total_entries)
    }
    fn touch(&mut self, dir: &str) {
        self.order.retain(|key| key != dir);
        self.order.push_back(dir.to_string());
    }

    // @Description: 超出目录数或条目预算时从队头淘汰
    fn evict(&mut self) {
        while self.order.len() > FTP_CACHE_MAX_DIRS || self.total_entries > FTP_CACHE_MAX_ENTRIES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.map.remove(&oldest) {
                self.total_entries = self.total_entries.saturating_sub(removed.len());
            }
        }
    }
}

/// Host 编辑：页面编辑模式。
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HostEditMode {
    /// 结构化条目列表（默认）。
    #[default]
    List,
    /// 原始文本编辑。
    Text,
}

/// Host 编辑：列表中的一行。
///
/// 与 service 的解析结构对应，但这里额外保存原始行，
/// 保证未改动的结构行（空行 / 注释）写回时原样保留。
#[derive(Clone, Debug)]
pub(crate) struct HostRow {
    /// IP 地址；空表示这是空行或纯注释行。
    pub(crate) ip: String,
    /// 主机名列表。
    pub(crate) names: Vec<String>,
    /// 行尾备注（不含 `#`）。
    pub(crate) comment: String,
    /// 是否被 `#` 注释掉。
    pub(crate) disabled: bool,
    /// 原始行文本。
    pub(crate) raw: String,
}

impl HostRow {
    /// 是否为可编辑的映射条目。
    pub(crate) fn is_entry(&self) -> bool {
        !self.names.is_empty()
    }

    /// 渲染为一行文本。
    pub(crate) fn to_line(&self) -> String {
        let mut line = format!("{} {}", self.ip, self.names.join(" "));
        if !self.comment.trim().is_empty() {
            line.push_str(&format!("  # {}", self.comment.trim()));
        }
        if self.disabled {
            format!("#{line}")
        } else {
            line
        }
    }

    /// 列表中展示的名字部分。
    pub(crate) fn display_names(&self) -> String {
        self.names.join(", ")
    }
}

/// 客户端：批量任务类型（决定进度文案）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FtpBatchKind {
    Upload,
    Download,
}

impl FtpBatchKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Upload => "上传",
            Self::Download => "下载",
        }
    }
}

/// 客户端：鼠标点击时按下的修饰键（多选行为依据）。
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ClickModifiers {
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
    /// macOS 的 Command；Windows 下等同 Ctrl。
    pub(crate) cmd: bool,
}

impl ClickModifiers {
    /// 无修饰键时为单选
    pub(crate) fn is_plain(self) -> bool {
        !self.ctrl && !self.shift && !self.cmd
    }
}

/// 客户端：名称输入框当前要执行的动作。
#[derive(Clone, Debug)]
pub(crate) enum FtpNameAction {
    /// 在当前目录新建文件夹。
    Mkdir,
    /// 重命名条目，携带原名称。
    Rename(String),
}

/// 客户端已连接的摘要信息。
#[derive(Clone, Debug)]
pub(crate) struct FtpClientConnection {
    /// 当前连接的服务器地址（含端口），用于状态显示与重连。
    pub(crate) addr: String,
    /// 登录用户名。
    pub(crate) user: String,
    /// 传输模式。
    pub(crate) mode: crate::ftp_client::TransferMode,
}

/// 客户端表单预填值。
pub(crate) struct FtpClientFormDefaults {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: String,
}

impl FtpClientConnection {
    // @Description: 用本机服务器配置预填客户端表单，便于连自己验证共享目录
    pub(crate) fn form_defaults(
        config: &crate::file_server::FileServerConfig,
    ) -> FtpClientFormDefaults {
        // 监听 0.0.0.0 时连本机要用回环地址
        let host = match config.ip.trim() {
            "" | "0.0.0.0" | "::" => "127.0.0.1".to_string(),
            other => other.to_string(),
        };
        FtpClientFormDefaults {
            host,
            port: if config.ftp_port == 0 {
                2121
            } else {
                config.ftp_port
            },
            user: config.ftp_user.clone(),
            password: config.ftp_password.clone(),
        }
    }
}

/// 右栏上半部分切换按钮（需求⑤：便签 / 草稿 横向切换）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RightTab {
    Notes,
    Tools,
}

/// 右键菜单状态。
#[derive(Clone)]
pub(crate) struct ContextMenuState {
    pub(crate) position: Point<Pixels>,
    pub(crate) target: MenuTarget,
}

/// 统一搜索栏结果项。
#[derive(Clone, Debug)]
pub(crate) enum SearchResult {
    /// 菜单搜索结果：点击后选中对应目录节点。
    Menu { id: String, label: String, path: String },
    /// Everything 文件搜索结果：点击后打开对应路径。
    File { name: String, path: String, is_dir: bool },
    /// 命令执行结果提示。
    Command { text: String },
}

/// 当前打开的对话框。
pub(crate) struct GroupDialogState {
    pub(crate) dialog: Entity<Dialog>,
}

/// 编辑资源表单的字段级错误（None 表示该字段无错误）。
#[derive(Clone, Default)]
pub(crate) struct EditResourceErrors {
    pub(crate) name: Option<SharedString>,
    pub(crate) target: Option<SharedString>,
    pub(crate) display_name: Option<SharedString>,
    pub(crate) launch_args: Option<SharedString>,
    pub(crate) target_path: Option<SharedString>,
    pub(crate) general: Option<SharedString>,
}

/// 编辑资源表单状态。
///
/// 对话框按类型只渲染相适应的字段；`snapshot` 保存编辑前的资源快照，
/// 用于校验、计算默认名称与判断显示名称是否被用户自定义过。
/// 输入框实体由对话框闭包直接持有，不在此处重复保存。
pub(crate) struct EditResourceForm {
    /// 编辑前的资源快照（含类型，类型在编辑中保持不变）。
    pub(crate) snapshot: Resource,
    /// 当前编辑的入口 id（用于更新本分类显示名称）。
    pub(crate) entry_id: Option<i64>,
    /// 引用该资源的入口数量（用于共享资源提示）。
    pub(crate) ref_count: i64,
    pub(crate) errors: EditResourceErrors,
}

/// 从 GPUI 按键事件构造可注册的全局热键组合。
/// 返回 (组合, 规范化显示文本)。单独按下修饰键返回 None。
pub(crate) fn hotkey_from_keystroke(keystroke: &Keystroke) -> Option<(crate::system::HotkeyCombo, String)> {
    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_WIN: u32 = 0x0008;

    let mut modifiers = 0u32;
    let mut parts: Vec<String> = Vec::new();
    if keystroke.modifiers.control {
        modifiers |= MOD_CONTROL;
        parts.push("Ctrl".into());
    }
    if keystroke.modifiers.alt {
        modifiers |= MOD_ALT;
        parts.push("Alt".into());
    }
    if keystroke.modifiers.shift {
        modifiers |= MOD_SHIFT;
        parts.push("Shift".into());
    }
    if keystroke.modifiers.platform {
        modifiers |= MOD_WIN;
        parts.push("Win".into());
    }
    if modifiers == 0 {
        return None;
    }

    let key = keystroke.key.trim().to_ascii_lowercase();
    if matches!(key.as_str(), "control" | "alt" | "shift" | "win" | "super" | "meta") {
        return None;
    }
    let vk = key_to_vk(&key)?;
    let key_label = key_label(&key);
    parts.push(key_label);
    Some((
        crate::system::HotkeyCombo { modifiers, vk },
        parts.join(" + "),
    ))
}

/// 从持久化字符串解析热键组合，例如 "ctrl+alt+q"。
pub(crate) fn hotkey_from_string(value: &str) -> Option<(crate::system::HotkeyCombo, String)> {
    let normalized: Vec<String> = value
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let mut modifiers = 0u32;
    let mut parts: Vec<String> = Vec::new();
    let mut key_token = None;
    for token in normalized.iter().map(|s| s.as_str()) {
        match token {
            "ctrl" | "control" => {
                modifiers |= 0x0002;
                parts.push("Ctrl".into());
            }
            "alt" => {
                modifiers |= 0x0001;
                parts.push("Alt".into());
            }
            "shift" => {
                modifiers |= 0x0004;
                parts.push("Shift".into());
            }
            "win" | "super" | "meta" => {
                modifiers |= 0x0008;
                parts.push("Win".into());
            }
            other => key_token = Some(other.to_string()),
        }
    }
    if modifiers == 0 {
        return None;
    }
    let key = key_token?;
    let vk = key_to_vk(&key.to_ascii_lowercase())?;
    parts.push(key_label(&key));
    Some((
        crate::system::HotkeyCombo { modifiers, vk },
        parts.join(" + "),
    ))
}

fn key_to_vk(key: &str) -> Option<u32> {
    if key == "space" || key == " " {
        return Some(0x20);
    }
    if let Ok(n) = key.parse::<u32>() {
        if n >= 1 && n <= 12 && key.starts_with('f') {
            return Some(0x70 + n - 1);
        }
    }
    if let Some(rest) = key.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=12).contains(&n) {
                return Some(0x70 + n - 1);
            }
        }
    }
    let bytes = key.as_bytes();
    if bytes.len() == 1 {
        let b = bytes[0];
        if b.is_ascii_alphanumeric() {
            return Some(b.to_ascii_uppercase() as u32);
        }
    }
    match key {
        "escape" | "esc" => Some(0x1B),
        "enter" | "return" => Some(0x0D),
        "tab" => Some(0x09),
        "backspace" => Some(0x08),
        "up" => Some(0x26),
        "down" => Some(0x28),
        "left" => Some(0x25),
        "right" => Some(0x27),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        "insert" => Some(0x2D),
        "delete" => Some(0x2E),
        _ => None,
    }
}

fn key_label(key: &str) -> String {
    match key {
        "space" | " " => "Space".into(),
        "escape" | "esc" => "Esc".into(),
        "enter" | "return" => "Enter".into(),
        "tab" => "Tab".into(),
        "backspace" => "Backspace".into(),
        "up" => "Up".into(),
        "down" => "Down".into(),
        "left" => "Left".into(),
        "right" => "Right".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        "insert" => "Insert".into(),
        "delete" => "Delete".into(),
        other if other.len() == 1 => other.to_ascii_uppercase().to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod client_cache_tests {
    use super::{FTP_CACHE_MAX_DIRS, FtpDirCache};
    use crate::ftp_client::RemoteEntry;
    use std::rc::Rc;

    fn entries(count: usize) -> Rc<Vec<RemoteEntry>> {
        Rc::new(
            (0..count)
                .map(|index| RemoteEntry {
                    name: format!("f{index}"),
                    is_dir: false,
                    size: 0,
                    modified: String::new(),
                })
                .collect(),
        )
    }

    #[test]
    fn cache_hit_returns_shared_entries() {
        let mut cache = FtpDirCache::default();
        cache.insert("/a".to_string(), entries(3));
        let hit = cache.get("/a").expect("应命中");
        assert_eq!(hit.len(), 3);
        // 未命中目录返回 None
        assert!(cache.get("/missing").is_none());
    }

    #[test]
    fn cache_evicts_oldest_when_over_dir_limit() {
        let mut cache = FtpDirCache::default();
        // 填满并超出目录上限
        for index in 0..(FTP_CACHE_MAX_DIRS + 5) {
            cache.insert(format!("/d{index}"), entries(1));
        }
        let (dirs, count) = cache.stats();
        assert_eq!(dirs, FTP_CACHE_MAX_DIRS, "目录数应被限制在上限");
        assert_eq!(count, FTP_CACHE_MAX_DIRS, "条目数应与保留目录一致");
        // 最早插入的目录应已被淘汰
        assert!(cache.get("/d0").is_none(), "最旧目录应被淘汰");
        assert!(cache.get("/d4").is_none(), "最早的 5 个目录都应被淘汰");
        // 最新插入的仍在
        assert!(cache.get(&format!("/d{}", FTP_CACHE_MAX_DIRS + 4)).is_some());
    }

    #[test]
    fn cache_lru_touch_protects_recent_dir() {
        let mut cache = FtpDirCache::default();
        for index in 0..FTP_CACHE_MAX_DIRS {
            cache.insert(format!("/d{index}"), entries(1));
        }
        // 访问最早的那个，使其变为最近使用
        assert!(cache.get("/d0").is_some());
        // 再插一个新目录，应淘汰 d1 而不是 d0
        cache.insert("/new".to_string(), entries(1));
        assert!(cache.get("/d0").is_some(), "刚访问过的目录不应被淘汰");
        assert!(cache.get("/d1").is_none(), "次旧目录应被淘汰");
    }

    #[test]
    fn invalidate_with_parent_removes_both() {
        let mut cache = FtpDirCache::default();
        cache.insert("/".to_string(), entries(2));
        cache.insert("/docs".to_string(), entries(3));
        cache.insert("/docs/sub".to_string(), entries(1));
        cache.invalidate_with_parent("/docs");
        assert!(cache.get("/docs").is_none());
        assert!(cache.get("/").is_none(), "父目录也应失效");
        assert!(cache.get("/docs/sub").is_some(), "子目录不受影响");
    }

    #[test]
    fn clear_resets_budget() {
        let mut cache = FtpDirCache::default();
        cache.insert("/a".to_string(), entries(10));
        cache.clear();
        assert_eq!(cache.stats(), (0, 0));
    }
}
