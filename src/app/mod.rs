//! 弹性无边框三栏布局（fc-gpui + fc-ui）。
//!
//! - 左 / 中 / 右三栏，默认比例 1 : 3 : 1，分隔条可拖拽调节
//! - 顶部标题栏、底部状态栏贯穿三块
//! - 左栏多级目录：搜索框、新建按钮、节点右键菜单（新建 / 重命名 / 删除，最多三层）
//! - 目录数据持久化在 SQLite（catalog_node 表），启动时从数据库加载
//! - 整体透明度可调，默认 75%

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fc_ui::components::input_state::InputState;
use fc_ui::components::resizable::ResizableState;
use fc_ui::components::select::{Select, SelectOption};
use fc_ui::components::slider::SliderState;
use fc_ui::components::textarea_state::TextareaState;
use fc_ui::navigation::status_bar::{StatusBar, StatusItem};
use fc_ui::overlays::dialog::Dialog;
use gpui::*;

use crate::database::note_repo;
use crate::database::resource_repo::{self, Resource, ResourceEntry};
use crate::environment::{EnvScope, EnvSnapshot};
use crate::icon_manager::IconManager;
use crate::logging;
use crate::network_adapter::{AdapterInfo, AdapterProfile};
use crate::database::settings_repo;
use crate::database::sqlite_sys::Connection;

use rich_note_editor::{RichNoteEditor, RichNoteEditorProps};

mod actions;
mod file_dialog;
mod record_content;
mod net_popup;
mod sticky;
pub(crate) mod tree;
mod tree_dnd;
mod tree_model;
mod ui;
mod ui_state;

pub(crate) use record_content::*;
pub(crate) use sticky::*;
pub(crate) use tree::*;
pub(crate) use tree_dnd::*;
pub(crate) use tree_model::*;
pub(crate) use ui_state::*;
/// 应用主视图。
pub struct ToolboxApp {
    global_search: Entity<InputState>,
    // 顶部统一搜索：原始输入 / 菜单过滤词 / 结果 / 状态
    query: String,
    menu_query: String,
    search_results: Vec<SearchResult>,
    search_status: SharedString,
    search_overlay_open: bool,
    search_focused: bool,
    search_generation: u64,
    /// 当前键盘选中的搜索结果行
    search_selected: usize,
    /// 搜索结果下拉列表滚动句柄
    search_scroll_handle: ScrollHandle,
    slider_state: Entity<SliderState>,
    resizable_state: Entity<ResizableState>,
    status_bar: Entity<StatusBar>,
    tree_items: Vec<TreeItem>,
    // 当前选中菜单下的资源入口（用于中栏工作区渲染）
    resources: Vec<(ResourceEntry, Resource)>,
    // 渲染闭包使用的只读快照，避免每次 render 克隆全部资源
    resource_snapshot: Arc<Vec<(ResourceEntry, Resource)>>,
    // 虚拟化资源网格的滚动句柄：必须跨 render 保持，否则滚动位置会丢失
    resource_scroll_handle: ScrollHandle,
    // 图标管理器：内存缓存 + 后台提取
    icons: Entity<IconManager>,
    // SQLite 连接：菜单的增删改与资源的增删改直接落库
    db: Connection,
    expanded: HashSet<String>,
    opacity: f32,
    status_left: SharedString,
    selected: Option<String>,
    context_menu: Option<ContextMenuState>,
    group_dialog: Option<GroupDialogState>,
    edit_dialog: Option<Entity<Dialog>>,
    settings_dialog: Option<Entity<Dialog>>,
    clear_dialog: Option<Entity<Dialog>>,
    pending_focus: Option<FocusHandle>,
    group_seq: u64,
    // 中栏当前视图模式
    center_view: CenterView,
    // 右栏当前切换标签
    right_tab: RightTab,
    // 当前选中的便签
    active_note_id: Option<i64>,
    active_record_id: Option<i64>,
    record_editor_read_only: bool,
    // 右栏便签筛选
    note_filter: String,
    note_filter_input: Entity<InputState>,
    record_rich_editor: Entity<RichNoteEditor>,
    /// 是否已有图片粘贴任务在后台执行（避免并发重复插入）。
    image_import_pending: bool,
    /// 记录表列表宽度，默认 118px（原 236 的一半）。
    note_record_list_width: f32,
    /// 拖拽记录表分隔线时的上一个指针 x。
    note_record_list_drag_x: Option<f32>,
    /// 记录表列表滚动句柄，用于把新建的记录滚入可视区。
    note_record_list_scroll: ScrollHandle,
    /// 无输入框确认弹窗打开时，Enter 键应执行的动作。
    dialog_enter: Option<Rc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>>,
    /// 输入框内按 Enter 后，待下一帧执行的确认动作（此时可安全拿到窗口）。
    pending_dialog_confirm: Option<Rc<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>>,
    /// 新建记录/便签后，等弹窗真正从树上移除再聚焦编辑器。
    focus_record_editor_next: bool,
    record_title_input: Entity<InputState>,
    note_name_dialog: Option<Entity<Dialog>>,
    note_name_input: Entity<InputState>,
    record_name_dialog: Option<Entity<Dialog>>,
    record_name_input: Entity<InputState>,
    note_rename_dialog: Option<Entity<Dialog>>,
    note_rename_input: Entity<InputState>,
    record_rename_dialog: Option<Entity<Dialog>>,
    record_rename_input: Entity<InputState>,
    rename_note_id: Option<i64>,
    rename_record_id: Option<i64>,
    record_reminder_dialog: Option<Entity<Dialog>>,
    /// 提醒对话框表单状态：方式 / 频率 / 间隔单位 / 周几。
    record_reminder_form: Entity<ReminderFormState>,
    /// 记录等级下拉框状态（随选中记录重建）。
    record_level_select: Entity<Select<actions::note::RecordLevel>>,
    /// 等级下拉框当前对应的记录 id，用于检测记录切换。
    record_level_select_record_id: Option<i64>,
    /// 提醒时间：可直接输入的日期（YYYY-MM-DD）与时间（HH:MM）。
    record_reminder_date_input: Entity<InputState>,
    record_reminder_time_input: Entity<InputState>,
    record_reminder_count_input: Entity<InputState>,
    record_reminder_interval_input: Entity<InputState>,
    record_reminder_email_to_input: Entity<InputState>,
    record_reminder_email_subject_input: Entity<InputState>,
    record_reminder_email_body_input: Entity<InputState>,
    /// 后台提醒线程投递到主线程的事件（弹窗 / 系统通知）。
    reminder_rx: std::sync::mpsc::Receiver<crate::reminder::ReminderEvent>,
    /// 提醒弹窗堆叠序号（避免完全重叠）。
    reminder_popup_seq: u32,
    // ---- 提醒邮件（SMTP）配置 ----
    smtp_server_input: Entity<InputState>,
    smtp_port_input: Entity<InputState>,
    smtp_user_input: Entity<InputState>,
    smtp_password_input: Entity<InputState>,
    smtp_from_input: Entity<InputState>,
    smtp_tls: crate::reminder::TlsMode,
    smtp_tls_select: Entity<Select<crate::reminder::TlsMode>>,
    sticky_opacity: f32,
    /// 贴屏背景透明度：只影响背景（默认 0 = 背景完全透明），与整体透明度分开调节
    sticky_background_opacity: f32,
    sticky_movable: bool,
    sticky_click_through: bool,
    /// 贴屏激活热键（按住后进入可操作状态）
    sticky_activation_key: StickyActivationKey,
    /// 已贴屏的记录：记录 id → (贴屏窗口句柄, 根视图)。
    /// 支持多条记录同时贴屏，各自独立窗口。
    sticky_windows: HashMap<i64, (WindowHandle<StickyRecordView>, Entity<StickyRecordView>)>,
    sticky_opacity_slider: Entity<SliderState>,
    /// 配置页「背景透明度」滑块状态
    sticky_background_opacity_slider: Entity<SliderState>,
    /// 配置页贴屏激活热键下拉框状态
    sticky_activation_key_select: Entity<Select<StickyActivationKey>>,
    note_toast: Option<SharedString>,
    // 当前是否为深色主题
    theme_is_dark: bool,
    // 保持订阅存活，避免被立即丢弃
    _resizable_sub: Subscription,
    _activation_sub: Subscription,
    _search_key_sub: Subscription,
    _editor_key_sub: Subscription,
    _search_shortcut_sub: Subscription,
    // 主窗口句柄：供“运行后隐藏”等设置主动控制窗口显隐
    window_handle: AnyWindowHandle,
    // ---- 用户设置（持久化到 user_settings 表）----
    /// 开机自启（写入 Windows 注册表 Run 键）
    auto_start: bool,
    /// 程序启动时显示面板
    show_on_startup: bool,
    /// 项目运行后关闭面板
    hide_on_launch: bool,
    /// 主窗口始终置顶（默认关闭，与普通窗口一致）
    main_always_on_top: bool,
    /// 已应用到窗口的置顶状态，用于在渲染阶段同步层级
    main_topmost_applied: Option<bool>,
    /// 失焦后关闭面板
    hide_on_blur: bool,
    /// 关闭窗口时隐藏面板（不退出程序）
    hide_on_close: bool,
    /// 资源项是否需要双击才触发打开（关闭时为单击触发）
    resource_double_click_to_open: bool,
    /// 布局锁定：开启后禁止新增、删除、重命名、移动和排序资源或分组
    layout_locked: bool,
    /// 日志等级（Off / Error / Warning / Info）
    log_level: logging::LogLevel,
    /// 配置页日志等级下拉框状态
    log_level_select: Entity<Select<logging::LogLevel>>,
    /// 是否开启系统性能采集（配置项「采集性能」）
    perf_enabled: bool,
    /// 性能采集器：仅在开关开启时存在，关闭时随 Drop 结束采集线程
    perf_monitor: Option<Arc<crate::perf_monitor::PerfMonitor>>,
    /// 最近一次采样结果（百分比）
    perf: crate::perf_monitor::PerfSample,
    /// 全局热键管理器（与主线程轮询共享）
    hotkey: Arc<crate::system::GlobalHotkey>,
    /// 当前生效热键
    hotkey_combo: crate::system::HotkeyCombo,
    hotkey_label: SharedString,
    /// 是否处于热键录入状态
    hotkey_recording: bool,
    /// 已录入但尚未确认的热键
    hotkey_draft: Option<(crate::system::HotkeyCombo, SharedString)>,
    /// 热键录入框的焦点句柄
    hotkey_input_focus: FocusHandle,
    /// Everything SDK 路径配置与客户端
    everything_path: String,
    everything_path_input: Entity<InputState>,
    everything_max_results: usize,
    everything_max_input: Entity<InputState>,
    everything_client: Option<Arc<crate::everything::EverythingClient>>,
    /// 自定义 sqlite3.dll 路径（保存在 toolbox.ini，重启后生效）
    sqlite_dll_path: String,
    sqlite_dll_input: Entity<InputState>,
    // ---- 网卡配置（多预配置，托盘右键切换）----
    np_profiles: Vec<AdapterProfile>,
    np_adapters: Vec<AdapterInfo>,
    np_active_id: Option<String>,
    np_editing_id: Option<String>,
    np_ip_enabled: bool,
    np_dhcp: bool,
    np_dns_enabled: bool,
    np_dns_dhcp: bool,
    np_status: SharedString,
    np_name_input: Entity<InputState>,
    np_adapter_input: Entity<InputState>,
    np_adapter_select: Entity<Select<String>>,
    np_renaming_id: Option<String>,
    np_rename_input: Entity<InputState>,
    np_ip_input: Entity<InputState>,
    np_mask_input: Entity<InputState>,
    np_gateway_input: Entity<InputState>,
    np_metric_input: Entity<InputState>,
    np_dns1_input: Entity<InputState>,
    np_dns2_input: Entity<InputState>,
    /// 正在后台应用的配置 id；应用期间禁用「保存并应用」并阻止重复触发
    np_applying_id: Option<String>,
    /// 网卡配置切换的进度弹窗（托盘切换时主窗口不开，靠它反馈进度与结果）
    np_popup: Option<WindowHandle<net_popup::NetApplyPopup>>,
    // ---- 环境变量管理（经高权限服务读写注册表）----
    /// 当前查看的作用域（用户 / 系统）。
    env_scope: EnvScope,
    /// 最近一次从服务读到的全部变量。
    env_snapshot: EnvSnapshot,
    /// 当前选中的变量名（None = 正在新建）。
    env_selected: Option<String>,
    /// 列表筛选词（变量名包含匹配，忽略大小写）。
    env_filter: String,
    env_filter_input: Entity<InputState>,
    env_name_input: Entity<InputState>,
    env_value_input: Entity<TextareaState>,
    /// 值编辑模式：true = 多值条目列表（PATH 等），false = 文本域。
    env_entries_mode: bool,
    /// 条目模式下逐条输入框（与条目一一对应，虚拟列表按需渲染）。
    env_entry_inputs: Vec<Entity<InputState>>,
    /// 条目虚拟列表的滚动位置。
    env_entry_scroll: ScrollHandle,
    env_status: SharedString,
    /// 是否有环境变量请求正在进行（读取 / 保存 / 删除）。
    env_busy: bool,
    // ---- HTTP 服务器（静态 Web 部署）----
    /// Web 包根目录。
    http_root_input: Entity<InputState>,
    /// 监听 IP。
    http_ip_input: Entity<InputState>,
    /// 监听端口。
    http_port_input: Entity<InputState>,
    /// 访问日志目录（留空使用 log/http）。
    http_log_dir_input: Entity<InputState>,
    /// HTTPS 证书（PEM，可选）。
    http_cert_input: Entity<InputState>,
    /// HTTPS 私钥（PEM，可选）。
    http_key_input: Entity<InputState>,
    /// 运行中的服务器；None 表示已停止。
    http_server: Option<crate::http_server::RunningServer>,
    /// 启停状态提示。
    http_status: SharedString,
    // ---- 文件服务器（FTP / TFTP）----
    /// 共享根目录。
    file_root_input: Entity<InputState>,
    /// 监听 IP。
    file_ip_input: Entity<InputState>,
    /// FTP 端口。
    file_ftp_port_input: Entity<InputState>,
    /// TFTP 端口。
    file_tftp_port_input: Entity<InputState>,
    /// 访问日志目录（留空使用 log/file）。
    file_log_dir_input: Entity<InputState>,
    /// FTP 登录用户名。
    file_ftp_user_input: Entity<InputState>,
    /// FTP 登录密码（界面掩码显示，落库前 DPAPI 加密）。
    file_ftp_password_input: Entity<InputState>,
    /// 运行中的 FTP 服务器。
    ftp_server: Option<crate::file_server::RunningFileServer>,
    /// 运行中的 TFTP 服务器。
    tftp_server: Option<crate::file_server::RunningFileServer>,
    /// FTP 启停状态提示。
    ftp_status: SharedString,
    /// TFTP 启停状态提示。
    tftp_status: SharedString,
    /// 文件服务器页当前子页：服务器配置 / 客户端浏览。
    file_server_tab: FileServerTab,
    /// 客户端：服务器地址（host 或 host:port）。
    ftp_client_host_input: Entity<InputState>,
    /// 客户端：端口。
    ftp_client_port_input: Entity<InputState>,
    /// 客户端：用户名。
    ftp_client_user_input: Entity<InputState>,
    /// 客户端：密码。
    ftp_client_password_input: Entity<InputState>,
    /// 客户端：已连接的摘要信息；None 表示未连接。
    ftp_client_conn: Option<FtpClientConnection>,
    /// 客户端：当前远端目录。
    ftp_client_dir: String,
    /// 客户端：当前目录下的条目（Rc 共享，虚拟列表闭包按需取用）。
    ftp_client_entries: std::rc::Rc<Vec<crate::ftp_client::RemoteEntry>>,
    /// 客户端：多选集合（条目名）。
    ftp_client_selected: std::collections::HashSet<String>,
    /// 客户端：选择锚点，Shift 范围选择用。
    ftp_client_anchor: Option<String>,
    /// 客户端：目录缓存（LRU + 条目上限）。
    ftp_client_cache: crate::app::ui_state::FtpDirCache,
    /// 客户端：列表滚动位置。
    ftp_client_scroll: ScrollHandle,
    /// 客户端：状态提示。
    ftp_client_status: SharedString,
    /// 客户端：是否有操作在进行中（防止重复点击）。
    ftp_client_busy: bool,
    /// 客户端：传输模式（被动 / 主动）。
    ftp_client_mode: crate::ftp_client::TransferMode,
    /// 客户端：名称输入框（新建文件夹 / 重命名共用）；None 表示未在输入状态。
    ftp_client_name_input: Option<(crate::app::ui_state::FtpNameAction, Entity<InputState>)>,
    /// 客户端：当前批量任务的进度；None 表示没有批量任务在跑。
    ftp_client_batch: Option<Arc<crate::ftp_client::BatchProgress>>,
    /// 客户端：批量任务的名称（上传 / 下载），用于进度文案。
    ftp_client_batch_verb: SharedString,
    // ---- Host 编辑 ----
    /// hosts 文件原文（服务返回）。
    host_text: String,
    /// hosts 实际路径（服务返回，仅展示）。
    host_path: String,
    /// 结构化条目列表。
    host_entries: Vec<crate::app::ui_state::HostRow>,
    /// 选中的条目下标；None 表示未选中。
    host_selected: Option<usize>,
    /// 编辑模式：结构化列表 / 原始文本。
    host_mode: crate::app::ui_state::HostEditMode,
    /// 原始文本编辑框。
    host_text_input: Entity<fc_ui::components::textarea_state::TextareaState>,
    /// 新增 / 编辑表单：IP。
    host_ip_input: Entity<InputState>,
    /// 新增 / 编辑表单：主机名（可多个，空格分隔）。
    host_names_input: Entity<InputState>,
    /// 新增 / 编辑表单：备注。
    host_comment_input: Entity<InputState>,
    /// 状态提示。
    host_status: SharedString,
    /// 是否正在与服务通信。
    host_busy: bool,
}

impl ToolboxApp {
    // @Description: 创建主视图并初始化各组件状态；目录树从数据库加载
    // @param window 窗口
    // @param cx 视图上下文
    // @param db 已初始化的数据库连接
    // @return 主视图实例
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        db: Connection,
        hotkey: Arc<crate::system::GlobalHotkey>,
        hotkey_combo: crate::system::HotkeyCombo,
        hotkey_label: SharedString,
    ) -> Self {
        let window_handle = window.window_handle();
        let opacity = settings_repo::get_f32_setting(&db, "opacity", DEFAULT_OPACITY);
        let opacity = (opacity.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        // 失焦自动隐藏：窗口失去激活状态时按用户设置隐藏
        let activation_sub = cx.observe_window_activation(window, |this, window, _cx| {
            if !window.is_window_active() && this.hide_on_blur && window.is_window_visible() {
                window.hide_window();
            }
        });
        let app_view = cx.entity().downgrade();
        let icons = cx.new(|cx| IconManager::new(app_view, cx));

        // 搜索框获得焦点时，用应用级拦截处理 ↑/↓/Esc：
        // 这些键需要在 Input 自带的 action 之前处理，避免 Esc 先被输入框吞掉。
        let search_view = cx.entity().downgrade();
        let search_key_sub = cx.intercept_keystrokes(move |event, window, cx| {
            let view = search_view.clone();
            let search_focused = view
                .read_with(cx, |this, app| {
                    this.global_search.read(app).focus_handle(app).is_focused(window)
                })
                .unwrap_or(false);
            if !search_focused {
                return;
            }

            let key = event.keystroke.key.to_ascii_lowercase();
            match key.as_str() {
                "down" => {
                    let _ = view.update(cx, |this, cx| this.move_search_selection(1, cx));
                    cx.stop_propagation();
                }
                "up" => {
                    let _ = view.update(cx, |this, cx| this.move_search_selection(-1, cx));
                    cx.stop_propagation();
                }
                "escape" => {
                    let _ = view.update(cx, |this, cx| this.clear_search_now(window, cx));
                    cx.stop_propagation();
                }
                _ => {}
            }
        });

        let editor_view = cx.entity().downgrade();
        let editor_key_sub = cx.intercept_keystrokes(move |event, window, cx| {
            if !event.keystroke.modifiers.control
                || !event.keystroke.key.eq_ignore_ascii_case("v")
            {
                return;
            }
            let focused = editor_view
                .read_with(cx, |this, app| {
                    this.record_rich_editor
                        .read(app)
                        .focus_handle(app)
                        .is_focused(window)
                })
                .unwrap_or(false);
            if !focused {
                return;
            }
            // 先做轻量探测：剪贴板里确实有图片才接管 Ctrl+V，否则让文本粘贴照常继续。
            // 读取与编码都在后台线程完成（begin_paste_image），避免大图卡住界面。
            let read_only = editor_view
                .read_with(cx, |this, _| this.record_editor_read_only)
                .unwrap_or(true);
            if read_only {
                return;
            }
            let handled = editor_view
                .update(cx, |this, cx| this.begin_paste_image(cx))
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });

        // 全局搜索快捷键：Ctrl+Shift+P 聚焦搜索框（与搜索框占位提示一致）。
        // 用应用级拦截，避免按键先被当前焦点控件（编辑器、输入框）消费。
        let shortcut_view = cx.entity().downgrade();
        let search_shortcut_sub = cx.intercept_keystrokes(move |event, window, cx| {
            let modifiers = &event.keystroke.modifiers;
            let is_shortcut = modifiers.shift
                && event.keystroke.key.eq_ignore_ascii_case("p")
                && (modifiers.control || modifiers.platform);
            if !is_shortcut {
                return;
            }
            let focus = shortcut_view
                .read_with(cx, |this, app| {
                    this.global_search.read(app).focus_handle(app)
                })
                .ok();
            let Some(focus) = focus else { return };
            window.focus(&focus);
            cx.stop_propagation();
        });

        let global_search = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("搜索命令、菜单和文件（Ctrl+Shift+P）")
                .select_on_focus(true)
        });

        let slider_state = cx.new(|cx| {
            let mut state = SliderState::new(cx);
            state.set_min(0.0, cx);
            state.set_max(1.0, cx);
            state.set_step(0.01, cx);
            state.set_value(opacity, cx);
            state
        });

        let resizable_state = ResizableState::new(cx);

        let status_bar = cx.new(|_| {
            StatusBar::new()
                .left(vec![StatusItem::text("就绪")])
                .center(vec![])
                .right(vec![StatusItem::text("GPUI Toolbox")])
        });

        // 状态栏跟随分栏尺寸变化
        let resizable_sub = cx.subscribe(&resizable_state, |this, _, _event, cx| {
            this.update_status(cx);
        });

        // 性能采集轮询：每 500ms 检查一次采集线程是否产出了新样本，
        // 仅在版本号变化时刷新状态栏，避免无意义的重复渲染。
        cx.spawn(|this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let mut last_revision = 0u64;
                loop {
                    Timer::after(Duration::from_millis(500)).await;
                    let Ok(current) = this.read_with(&cx, |this, _| {
                        this.perf_monitor
                            .as_ref()
                            .map(|monitor| monitor.latest())
                    }) else {
                        // 视图已销毁，结束轮询
                        break;
                    };
                    // 采集开关关闭（或尚未产出样本）时重置基准
                    let Some((sample, revision)) = current else {
                        last_revision = 0;
                        continue;
                    };
                    if revision == last_revision {
                        continue;
                    }
                    last_revision = revision;
                    if this
                        .update(&mut cx, |this, cx| {
                            this.perf = sample;
                            this.refresh_status_bar(cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        // 提醒功能：后台线程负责扫描到期提醒并发送邮件；
        // 弹窗 / 系统通知通过 channel 投递，主线程每秒消费一次。
        let reminder_service = crate::reminder::start();
        cx.spawn(|this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                loop {
                    Timer::after(Duration::from_secs(1)).await;
                    if this
                        .update(&mut cx, |this, cx| this.drain_reminder_events(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
        .detach();

        // 目录树从数据库加载，保证与持久化数据一致
        let tree_items = load_tree_items(&db);
        let mut expanded = HashSet::new();
        collect_expanded(&tree_items, &mut expanded);

        let active_note_id = note_repo::list_notes(&db)
            .unwrap_or_default()
            .first()
            .map(|note| note.id);
        let active_record_id = None;
        let note_filter_input = cx.new(|cx| plain_input_state(cx).placeholder("筛选便签"));
        let record_rich_editor = cx.new(|cx| RichNoteEditor::new(RichNoteEditorProps::default(), cx));
        let record_title_input = cx.new(|cx| plain_input_state(cx).placeholder("便签标题"));
        let note_name_input = cx.new(|cx| plain_input_state(cx).placeholder("便签名称"));
        let record_name_input = cx.new(|cx| plain_input_state(cx).placeholder("记录名称"));
        let note_rename_input = cx.new(|cx| plain_input_state(cx).placeholder("便签名称"));
        let record_rename_input = cx.new(|cx| plain_input_state(cx).placeholder("记录名称"));
        let record_reminder_form = cx.new(|_| ReminderFormState::default());
        let record_level_select = cx.new(|cx| {
            Select::<actions::note::RecordLevel>::new(cx)
                .options(
                    actions::note::RecordLevel::ALL
                        .into_iter()
                        .map(|level| SelectOption::new(level, level.label()))
                        .collect(),
                )
                .selected_index(Some(0))
                .disabled(true)
                .w_full()
        });
        let record_level_select_record_id = None;
        let record_reminder_date_input =
            cx.new(|cx| plain_input_state(cx).placeholder("2026-11-26"));
        let record_reminder_time_input = cx.new(|cx| plain_input_state(cx).placeholder("09:30"));
        let record_reminder_count_input =
            cx.new(|cx| plain_input_state(cx).placeholder("提醒次数，如 3"));
        let record_reminder_interval_input =
            cx.new(|cx| plain_input_state(cx).placeholder("间隔，如 10"));
        let record_reminder_email_to_input =
            cx.new(|cx| plain_input_state(cx).placeholder("收件人邮箱"));
        let record_reminder_email_subject_input =
            cx.new(|cx| plain_input_state(cx).placeholder("邮件主题"));
        let record_reminder_email_body_input =
            cx.new(|cx| plain_input_state(cx).placeholder("邮件内容（留空则用默认内容）"));

        // 邮件提醒：SMTP 配置（密码用 DPAPI 加密保存，输入框留空表示不修改）
        let smtp_server = crate::paths::read_ini("smtp_server").unwrap_or_default();
        let smtp_port = crate::paths::read_ini("smtp_port").unwrap_or_else(|| "465".to_string());
        let smtp_user = crate::paths::read_ini("smtp_user").unwrap_or_default();
        let smtp_from = crate::paths::read_ini("smtp_from").unwrap_or_default();
        let smtp_tls = crate::paths::read_ini("smtp_tls")
            .map(|value| crate::reminder::TlsMode::parse(&value))
            .unwrap_or_default();
        let smtp_server_input =
            cx.new(|cx| plain_input_state(cx).value(smtp_server).placeholder("smtp.example.com"));
        let smtp_port_input = cx.new(|cx| plain_input_state(cx).value(smtp_port));
        let smtp_user_input = cx.new(|cx| plain_input_state(cx).value(smtp_user));
        let smtp_password_input =
            cx.new(|cx| plain_input_state(cx).placeholder("授权码 / 密码（留空不修改）"));
        let smtp_from_input = cx.new(|cx| plain_input_state(cx).value(smtp_from));
        let this_smtp_tls = cx.entity();
        let smtp_tls_select = cx.new(|cx| {
            Select::new(cx)
                .options(
                    crate::reminder::TlsMode::ALL
                        .into_iter()
                        .map(|mode| SelectOption::new(mode, mode.label()))
                        .collect(),
                )
                .selected_index(
                    crate::reminder::TlsMode::ALL
                        .iter()
                        .position(|mode| *mode == smtp_tls),
                )
                .on_change(move |mode, _window, cx| {
                    let mode = *mode;
                    this_smtp_tls.update(cx, |this, cx| {
                        this.smtp_tls = mode;
                        cx.notify();
                    });
                })
                .w_full()
        });

        // 从数据库加载用户设置
        let auto_start = settings_repo::get_bool_setting(&db, "auto_start", false);
        let show_on_startup = settings_repo::get_bool_setting(&db, "show_on_startup", true);
        let hide_on_launch = settings_repo::get_bool_setting(&db, "hide_on_launch", false);
        let hide_on_blur = settings_repo::get_bool_setting(&db, "hide_on_blur", false);
        let hide_on_close = settings_repo::get_bool_setting(&db, "hide_on_close", true);
        let main_always_on_top =
            settings_repo::get_bool_setting(&db, "main_window_always_on_top", false);
        let resource_double_click_to_open =
            settings_repo::get_bool_setting(&db, "resource_double_click_to_open", true);
        let layout_locked = settings_repo::get_bool_setting(&db, "layout_locked", false);
        let sticky_opacity = settings_repo::get_f32_setting(&db, "sticky_opacity", 0.9);
        // 背景透明度默认 0：背景完全透明，内容仍然清晰
        let sticky_background_opacity =
            settings_repo::get_f32_setting(&db, "sticky_background_opacity", 0.0);
        let sticky_movable = settings_repo::get_bool_setting(&db, "sticky_movable", true);
        // 贴屏默认不开启点击穿透
        let sticky_click_through =
            settings_repo::get_bool_setting(&db, "sticky_click_through", false);
        let sticky_activation_key = settings_repo::get_setting(&db, "sticky_activation_key")
            .ok()
            .and_then(|s| StickyActivationKey::parse(&s))
            .unwrap_or_default();
        let sticky_opacity_slider = cx.new(|cx| {
            let mut state = SliderState::new(cx);
            state.set_min(0.1, cx);
            state.set_max(1.0, cx);
            state.set_step(0.01, cx);
            state.set_value(sticky_opacity, cx);
            state
        });
        let sticky_background_opacity_slider = cx.new(|cx| {
            let mut state = SliderState::new(cx);
            state.set_min(0.0, cx);
            state.set_max(1.0, cx);
            state.set_step(0.01, cx);
            state.set_value(sticky_background_opacity, cx);
            state
        });
        let log_level = settings_repo::get_setting(&db, "log_level")
            .ok()
            .and_then(|s| logging::LogLevel::parse(&s))
            .unwrap_or_default();

        // 系统性能采集开关：开启时立即启动后台采集线程
        let perf_enabled = settings_repo::get_bool_setting(&db, "perf_enabled", false);
        let perf_monitor = if perf_enabled {
            Some(Arc::new(crate::perf_monitor::PerfMonitor::start()))
        } else {
            None
        };

        let this = cx.entity();
        let this_log = this.clone();
        let log_level_select = cx.new(|cx| {
            Select::new(cx)
                .options(
                    logging::LogLevel::all()
                        .into_iter()
                        .map(|level| SelectOption::new(level, level.label()))
                        .collect(),
                )
                .selected_index(logging::LogLevel::all().iter().position(|l| *l == log_level))
                .on_change(move |level, _window, cx| {
                    this_log.update(cx, |this, cx| this.set_log_level(*level, cx));
                })
                .w_full()
        });

        let this_sticky_key = this.clone();
        let sticky_activation_key_select = cx.new(|cx| {
            Select::new(cx)
                .options(
                    StickyActivationKey::ALL
                        .into_iter()
                        .map(|key| SelectOption::new(key, key.label()))
                        .collect(),
                )
                .selected_index(
                    StickyActivationKey::ALL
                        .iter()
                        .position(|key| *key == sticky_activation_key),
                )
                .on_change(move |key, _window, cx| {
                    let key = *key;
                    this_sticky_key
                        .update(cx, |this, cx| this.set_sticky_activation_key(key, cx));
                })
                .w_full()
        });

        let hotkey_input_focus = cx.focus_handle();

        let everything_path = settings_repo::get_setting(&db, "everything_path").unwrap_or_default();
        let everything_client = match crate::everything::EverythingClient::load(&everything_path) {
            Ok(client) => {
                logging::info("everything", "Everything SDK loaded");
                Some(client)
            }
            Err(e) => {
                logging::warn("everything", format!("Everything SDK 未加载: {e}"));
                None
            }
        };
        let everything_path_input = cx.new(|cx| plain_input_state(cx).value(everything_path.clone()));
        let everything_max_results = settings_repo::get_setting(&db, "everything_max_results")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(100)
            .clamp(1, 1000);
        let everything_max_input =
            cx.new(|cx| plain_input_state(cx).value(everything_max_results.to_string()));

        // sqlite3.dll 自定义路径：需在数据库打开前读取，因此保存在 toolbox.ini
        let sqlite_dll_path = crate::paths::read_ini("sqlite_dll").unwrap_or_default();
        let sqlite_dll_input = cx.new(|cx| plain_input_state(cx).value(sqlite_dll_path.clone()));

        // 网卡配置编辑表单：跨帧保持输入状态，避免 render 时重建导致输入丢失
        let np_name_input = cx.new(|cx| plain_input_state(cx).placeholder("配置名称"));
        let np_adapter_input = cx.new(|cx| plain_input_state(cx));
        let np_adapter_select = cx.new(|cx| {
            Select::<String>::new(cx)
                .options(vec![SelectOption::new(
                    String::new(),
                    "自动选择（当前连接网卡）",
                )])
                .selected_index(Some(0))
                .placeholder("选择网卡")
                .w_full()
        });
        let np_rename_input = cx.new(|cx| plain_input_state(cx).placeholder("配置名称"));
        let np_ip_input = cx.new(|cx| plain_input_state(cx).placeholder("192.168.1.100"));
        let np_mask_input = cx.new(|cx| plain_input_state(cx).value("255.255.255.0"));
        let np_gateway_input = cx.new(|cx| plain_input_state(cx).placeholder("192.168.1.1"));
        let np_metric_input = cx.new(|cx| plain_input_state(cx).placeholder("1"));
        let np_dns1_input = cx.new(|cx| plain_input_state(cx).placeholder("223.5.5.5"));
        let np_dns2_input = cx.new(|cx| plain_input_state(cx).placeholder("114.114.114.114"));

        // 环境变量管理：筛选框与编辑表单跨帧保持，避免输入时丢焦点
        let env_filter_input = cx.new(|cx| plain_input_state(cx).placeholder("筛选变量名"));
        let env_name_input = cx.new(|cx| plain_input_state(cx).placeholder("变量名，如 JAVA_HOME"));
        let env_value_input = cx.new(|cx| {
            TextareaState::new(cx).placeholder("变量值，如 C:\\Program Files\\Java\\bin")
        });

        // HTTP 服务器：从 user_settings 读取上次配置并回填输入框
        let http_config = crate::http_server::load_config(&db);
        let http_root_input = cx.new(|cx| {
            plain_input_state(cx)
                .value(http_config.root.clone())
                .placeholder("选择 Web 包根目录（含 index.html）")
        });
        let http_ip_input = cx.new(|cx| plain_input_state(cx).value(http_config.ip.clone()));
        let http_port_input =
            cx.new(|cx| plain_input_state(cx).value(http_config.port.to_string()));
        let http_log_dir_input = cx.new(|cx| {
            plain_input_state(cx)
                .value(http_config.log_dir.clone())
                .placeholder("留空使用 log/http")
        });
        let http_cert_input = cx.new(|cx| {
            plain_input_state(cx)
                .value(http_config.cert.clone())
                .placeholder("可选：HTTPS 证书（PEM）")
        });
        let http_key_input = cx.new(|cx| {
            plain_input_state(cx)
                .value(http_config.key.clone())
                .placeholder("可选：HTTPS 私钥（PEM）")
        });

        // 文件服务器（FTP / TFTP）：共享根目录、监听地址、端口与 FTP 账号
        let file_config = crate::file_server::load_config(&db);
        let file_root_input = cx.new(|cx| {
            plain_input_state(cx)
                .value(file_config.root.clone())
                .placeholder("选择共享根目录")
        });
        let file_ip_input = cx.new(|cx| plain_input_state(cx).value(file_config.ip.clone()));
        let file_ftp_port_input =
            cx.new(|cx| plain_input_state(cx).value(file_config.ftp_port.to_string()));
        let file_tftp_port_input =
            cx.new(|cx| plain_input_state(cx).value(file_config.tftp_port.to_string()));
        let file_log_dir_input = cx.new(|cx| {
            plain_input_state(cx)
                .value(file_config.log_dir.clone())
                .placeholder("留空使用 log/file")
        });
        let file_ftp_user_input =
            cx.new(|cx| plain_input_state(cx).value(file_config.ftp_user.clone()));
        let file_ftp_password_input = cx.new(|cx| {
            let mut state = plain_input_state(cx)
                .value(file_config.ftp_password.clone())
                .placeholder("FTP 登录密码");
            state.set_masked(true, cx);
            state
        });

        // 客户端表单预填「本机服务器」的常用值，便于连自己验证共享目录
        let ftp_client_default = FtpClientConnection::form_defaults(&file_config);

        // 窗口关闭请求（关闭按钮 / Alt+F4 / 任务栏关闭）统一按设置处理：
        // 勾选“关闭时隐藏”则隐藏窗口并拦截关闭，否则退出程序
        let this_close = cx.entity();
        window.on_window_should_close(cx, move |window, cx| {
            let hide_on_close = this_close.read(cx).hide_on_close;
            this_close.update(cx, |this, cx| this.close_window(window, cx));
            !hide_on_close
        });

        let mut app = Self {
            global_search,
            query: String::new(),
            menu_query: String::new(),
            search_results: Vec::new(),
            search_status: "输入 /m 菜单、/f 文件、/c 命令".into(),
            search_overlay_open: false,
            search_focused: false,
            search_generation: 0,
            search_selected: 0,
            search_scroll_handle: ScrollHandle::new(),
            slider_state,
            resizable_state,
            status_bar,
            tree_items,
            resources: Vec::new(),
            resource_snapshot: Arc::new(Vec::new()),
            resource_scroll_handle: ScrollHandle::new(),
            icons,
            db,
            expanded,
            opacity,
            status_left: "就绪".into(),
            selected: None,
            context_menu: None,
            group_dialog: None,
            edit_dialog: None,
            settings_dialog: None,
            clear_dialog: None,
            pending_focus: None,
            group_seq: 0,
            center_view: CenterView::Resources,
            right_tab: RightTab::Notes,
            active_note_id,
            active_record_id,
            record_editor_read_only: true,
            note_filter: String::new(),
            note_filter_input,
            record_rich_editor,
            image_import_pending: false,
            note_record_list_width: 118.0,
            note_record_list_drag_x: None,
            note_record_list_scroll: ScrollHandle::new(),
            dialog_enter: None,
            pending_dialog_confirm: None,
            focus_record_editor_next: false,
            record_title_input,
            note_name_dialog: None,
            note_name_input,
            record_name_dialog: None,
            record_name_input,
            note_rename_dialog: None,
            note_rename_input,
            record_rename_dialog: None,
            record_rename_input,
            rename_note_id: None,
            rename_record_id: None,
            record_reminder_dialog: None,
            record_reminder_form,
            record_level_select,
            record_level_select_record_id,
            record_reminder_date_input,
            record_reminder_time_input,
            record_reminder_count_input,
            record_reminder_interval_input,
            record_reminder_email_to_input,
            record_reminder_email_subject_input,
            record_reminder_email_body_input,
            reminder_rx: reminder_service.rx,
            reminder_popup_seq: 0,
            smtp_server_input,
            smtp_port_input,
            smtp_user_input,
            smtp_password_input,
            smtp_from_input,
            smtp_tls,
            smtp_tls_select,
            sticky_opacity,
            sticky_background_opacity,
            sticky_movable,
            sticky_click_through,
            sticky_activation_key,
            sticky_windows: HashMap::new(),
            sticky_opacity_slider,
            sticky_background_opacity_slider,
            sticky_activation_key_select,
            note_toast: None,
            theme_is_dark: true,
            // ---- 用户设置（持久化到 user_settings 表）----
            auto_start,
            show_on_startup,
            hide_on_launch,
            hide_on_blur,
            hide_on_close,
            resource_double_click_to_open,
            layout_locked,
            main_always_on_top,
            main_topmost_applied: None,
            log_level,
            log_level_select,
            perf_enabled,
            perf_monitor,
            perf: crate::perf_monitor::PerfSample::default(),
            hotkey,
            hotkey_combo,
            hotkey_label,
            hotkey_recording: false,
            hotkey_draft: None,
            hotkey_input_focus,
            everything_path,
            everything_path_input,
            everything_max_results,
            everything_max_input,
            everything_client,
            sqlite_dll_path,
            sqlite_dll_input,
            np_profiles: Vec::new(),
            np_adapters: Vec::new(),
            np_active_id: None,
            np_editing_id: None,
            np_ip_enabled: true,
            np_dhcp: true,
            np_dns_enabled: true,
            np_dns_dhcp: true,
            np_status: "".into(),
            np_name_input,
            np_adapter_input,
            np_adapter_select,
            np_renaming_id: None,
            np_rename_input,
            np_ip_input,
            np_mask_input,
            np_gateway_input,
            np_metric_input,
            np_dns1_input,
            np_dns2_input,
            np_applying_id: None,
            np_popup: None,
            env_scope: EnvScope::default(),
            env_snapshot: EnvSnapshot::default(),
            env_selected: None,
            env_filter: String::new(),
            env_filter_input,
            env_name_input,
            env_value_input,
            env_entries_mode: false,
            env_entry_inputs: Vec::new(),
            env_entry_scroll: ScrollHandle::new(),
            env_status: "".into(),
            env_busy: false,
            http_root_input,
            http_ip_input,
            http_port_input,
            http_log_dir_input,
            http_cert_input,
            http_key_input,
            http_server: None,
            http_status: "未启动".into(),
            file_root_input,
            file_ip_input,
            file_ftp_port_input,
            file_tftp_port_input,
            file_log_dir_input,
            file_ftp_user_input,
            file_ftp_password_input,
            ftp_server: None,
            tftp_server: None,
            ftp_status: "未启动".into(),
            tftp_status: "未启动".into(),
            file_server_tab: FileServerTab::default(),
            ftp_client_host_input: cx.new(|cx| {
                plain_input_state(cx)
                    .value(ftp_client_default.host.clone())
                    .placeholder("如 192.168.1.5 或 127.0.0.1:2121")
            }),
            ftp_client_port_input: cx.new(|cx| {
                plain_input_state(cx).value(ftp_client_default.port.to_string())
            }),
            ftp_client_user_input: cx.new(|cx| {
                plain_input_state(cx).value(ftp_client_default.user.clone())
            }),
            ftp_client_password_input: cx.new(|cx| {
                let mut state = plain_input_state(cx)
                    .value(ftp_client_default.password.clone())
                    .placeholder("FTP 登录密码");
                state.set_masked(true, cx);
                state
            }),
            ftp_client_conn: None,
            ftp_client_dir: "/".to_string(),
            ftp_client_entries: std::rc::Rc::new(Vec::new()),
            ftp_client_selected: std::collections::HashSet::new(),
            ftp_client_anchor: None,
            ftp_client_cache: crate::app::ui_state::FtpDirCache::default(),
            ftp_client_scroll: ScrollHandle::new(),
            ftp_client_status: "未连接".into(),
            ftp_client_busy: false,
            ftp_client_mode: crate::ftp_client::TransferMode::Passive,
            ftp_client_name_input: None,
            ftp_client_batch: None,
            ftp_client_batch_verb: "传输".into(),
            host_text: String::new(),
            host_path: String::new(),
            host_entries: Vec::new(),
            host_selected: None,
            host_mode: crate::app::ui_state::HostEditMode::default(),
            host_text_input: cx.new(|cx| {
                fc_ui::components::textarea_state::TextareaState::new(cx)
                    .placeholder("hosts 文件内容")
            }),
            host_ip_input: cx.new(|cx| {
                plain_input_state(cx).placeholder("如 127.0.0.1 或 ::1")
            }),
            host_names_input: cx.new(|cx| {
                plain_input_state(cx).placeholder("主机名，多个用空格分隔")
            }),
            host_comment_input: cx.new(|cx| {
                plain_input_state(cx).placeholder("可选备注")
            }),
            host_status: "未加载".into(),
            host_busy: false,
            _resizable_sub: resizable_sub,
            _activation_sub: activation_sub,
            _search_key_sub: search_key_sub,
            _editor_key_sub: editor_key_sub,
            _search_shortcut_sub: search_shortcut_sub,
            window_handle,
        };
        // 启动时载入网卡预配置并初始化托盘菜单（App 具备 set_tray_menu 能力）
        app.np_profiles = crate::network_adapter::load_profiles(&app.db);
        app.np_active_id = crate::network_adapter::load_active_id(&app.db);
        crate::network_adapter::sync_tray(cx, &app.np_profiles, app.np_active_id.as_deref());
        app.update_status(cx);
        app
    }

    // @Description: 取当前选中的分组 id（仅当选中的是目录分组且 id 为数字时返回）
    // @return 分组的数据库 id
    pub(crate) fn selected_catalog_id(&self) -> Option<i64> {
        let id = self.selected.as_deref()?;
        self.catalog_id_of(id)
    }

    // @Description: 按节点 id 取目录数据库 id（仅目录分组且 id 为数字时返回）
    // @param node_id 目录树节点 id
    // @return 分组的数据库 id
    pub(crate) fn catalog_id_of(&self, node_id: &str) -> Option<i64> {
        let item = find_item(&self.tree_items, node_id)?;
        if !matches!(item.kind, NodeKind::Group) {
            return None;
        }
        node_id.parse::<i64>().ok()
    }

    // @Description: 刷新当前选中分组的资源列表（从 database 重新加载 resource_entry）
    //               注意：只做 self.resources 赋值，不调 Entity.update / cx.notify
    //               ToolboxApp.update 闭包返回后 GPUI 自动 re-render
    // @param cx 视图上下文
    pub(crate) fn refresh_resources(&mut self, _cx: &mut Context<Self>) {
        let resources = match self.selected_catalog_id() {
            Some(id) => resource_repo::list_entries_for_catalog(&self.db, id).unwrap_or_default(),
            None => Vec::new(),
        };
        self.resource_snapshot = Arc::new(resources.clone());
        self.resources = resources;
    }

    // @Description: 分栏尺寸变化后刷新状态栏；中间区域保留为空占位。
    // @param cx 视图上下文
    pub(crate) fn update_status(&mut self, cx: &mut Context<Self>) {
        self.refresh_status_bar(cx);
    }

    // @Description: 重建底部状态栏内容
    // @param cx 视图上下文
    pub(crate) fn refresh_status_bar(&mut self, cx: &mut Context<Self>) {
        let left = self.status_left.clone();
        let total = count_nodes(&self.tree_items);

        // 性能数据：开关开启时始终显示实时 CPU / 内存占用，关闭时不渲染
        let mut right: Vec<StatusItem> = Vec::new();
        if let Some(item) = self.perf_status_item() {
            right.push(item);
        }

        self.status_bar.update(cx, |bar, _cx| {
            *bar = StatusBar::new()
                .left(vec![
                    StatusItem::text(left),
                    StatusItem::text(format!("{} 项", total)),
                ])
                .center(vec![])
                .right(right);
            // 注意：不在闭包内调 cx.notify()
            // Entity.update 返回后 GPUI 自动 re-render，手动 notify 会导致
            // invalidate_view 路径触发父 Entity 的二次 lease，造成 panic
        });
    }

    // @Description: 生成性能状态项；未开启采集时返回 None，开启时始终显示当前占用
    // @return 状态栏性能条目
    fn perf_status_item(&self) -> Option<StatusItem> {
        if !self.perf_enabled || self.perf_monitor.is_none() {
            return None;
        }
        let label: SharedString = format!("CPU {:.0}%  内存 {:.0}%", self.perf.cpu, self.perf.mem).into();
        Some(StatusItem::text(label).tooltip("系统实时占用：CPU / 内存使用率"))
    }

    // @Description: 处理窗口关闭请求：按“关闭时隐藏”设置决定隐藏窗口还是退出程序
    // @param window 主窗口
    // @param cx 应用上下文
    pub(crate) fn close_window(&mut self, window: &mut Window, cx: &mut App) {
        if self.hide_on_close {
            window.hide_window();
            crate::logging::info("window", "close requested: window hidden");
        } else {
            crate::logging::info("window", "close requested: quitting");
            cx.quit();
        }
    }

    // @Description: 隐藏主窗口（用于“项目运行后关闭面板”等设置）
    //               点击/双击打开资源时仍处于窗口事件派发栈内，直接 update_window
    //               会因窗口已被借用而失败；投递到下一异步帧执行，所有入口统一生效。
    // @param cx 视图上下文
    pub(crate) fn hide_main_window(&self, cx: &mut Context<Self>) {
        let handle = self.window_handle;
        cx.spawn(move |_: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let _ = cx.update_window(handle, |_, window, _| {
                    if window.is_window_visible() {
                        window.hide_window();
                    }
                });
            }
        })
        .detach();
    }

    // @Description: 设置窗口是否始终置顶（Win32 WS_EX_TOPMOST）
    // @param window 窗口
    // @param on_top true 置顶，false 恢复普通窗口层级
    pub(crate) fn apply_window_topmost(window: &Window, on_top: bool) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
        let insert_after = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    // @Description: 更新左栏状态文字
    // @param text 状态文字
    // @param cx 视图上下文
    pub(crate) fn set_status_left(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status_left = text.into();
        self.refresh_status_bar(cx);
    }

    // @Description: 按当前搜索词生成树节点与需要展开的目录 id
    // @return (树节点集合, 展开的目录 id 集合)
    pub(crate) fn tree_data(&self) -> (Vec<TreeItem>, HashSet<String>) {
        (self.tree_items.clone(), self.expanded.clone())
    }

    // ===================== 资源操作辅助方法 =====================


    // @Description: 从数据库重新加载目录树，展开状态保持，
    //               resources 与 StatusBar 同步刷新
    //               注意：refresh_status_bar 内的 StatusBar.update 闭包不再调 cx.notify()
    //               避免 invalidate_view 路径触发父 Entity 二次 lease
    // @param cx 视图上下文
    pub(crate) fn reload_tree(&mut self, cx: &mut Context<Self>) {
        self.tree_items = load_tree_items(&self.db);
        let mut expanded = HashSet::new();
        collect_expanded(&self.tree_items, &mut expanded);
        self.expanded = expanded;
        // 选中的节点若已被删除则清除选中
        if self
            .selected
            .as_ref()
            .is_some_and(|id| find_item(&self.tree_items, id).is_none())
        {
            self.selected = None;
        }
        self.refresh_status_bar(cx);
        self.refresh_resources(cx);
    }

    // @Description: 切换中栏视图模式（需求③⑥：菜单=资源网格 / 配置=配置面板 / 便签=占位）
    // @param view 目标视图
    // @param cx 视图上下文
    pub(crate) fn switch_center_view(&mut self, view: CenterView, cx: &mut Context<Self>) {
        if self.center_view != view {
            self.center_view = view;
            cx.notify();
        }
    }

    // @Description: 切换右栏上半部分标签（需求⑤：便签 / 草稿）
    // @param tab 目标标签
    // @param cx 视图上下文
    pub(crate) fn switch_right_tab(&mut self, tab: RightTab, cx: &mut Context<Self>) {
        if self.right_tab != tab {
            self.right_tab = tab;
            cx.notify();
        }
    }


    // @Description: 生成不重复的分组 id
    // @return 新分组 id
    pub(crate) fn next_group_id(&mut self) -> String {
        loop {
            self.group_seq += 1;
            let candidate = format!("group-{}", self.group_seq);
            if find_item(&self.tree_items, &candidate).is_none() {
                return candidate;
            }
        }
    }

}
