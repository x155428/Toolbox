#![allow(unused_imports)]
use std::collections::HashSet;
use gpui::*;
use gpui::prelude::FluentBuilder;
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

/// 提权启动结果：需要单独区分「用户点了 UAC 取消」，避免误报成功并隐藏主窗口。
pub(crate) enum AdminLaunchResult {
    Launched,
    Cancelled,
    Failed(String),
}

// @Description: 用 ShellExecute "open" 启动资源，等效 Win+R / 双击行为。
//               相比 `cmd /c start` 不会创建控制台进程，因此不再闪黑框。
#[cfg(windows)]
pub(crate) fn shell_open(target: &str, parameters: Option<&str>) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let operation = HSTRING::from("open");
    let file = HSTRING::from(target);
    let params = HSTRING::from(parameters.unwrap_or(""));
    // 显式指定子进程工作目录，避免继承本程序目录并锁住它
    let dir_buf = crate::paths::launch_directory(target);
    let dir = HSTRING::from(dir_buf.to_string_lossy().as_ref());

    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::from_raw(operation.as_ptr()),
            PCWSTR::from_raw(file.as_ptr()),
            PCWSTR::from_raw(params.as_ptr()),
            PCWSTR::from_raw(dir.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    check_shell_result(result.0 as isize)
}

#[cfg(not(windows))]
pub(crate) fn shell_open(target: &str, _parameters: Option<&str>) -> Result<(), String> {
    std::process::Command::new("xdg-open")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动失败：{e}"))
}

// @Description: ShellExecute "runas" 提权启动。该调用会同步等待 UAC 对话框，
//               因此必须放到后台线程执行，避免阻塞 UI；返回码 1223 表示用户取消。
#[cfg(windows)]
pub(crate) fn shell_run_as_admin(target: &str, parameters: Option<&str>) -> AdminLaunchResult {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    const ERROR_CANCELLED: isize = 1223;

    let operation = HSTRING::from("runas");
    let file = HSTRING::from(target);
    let params = HSTRING::from(parameters.unwrap_or(""));
    // 提权进程同样不继承本程序目录
    let dir_buf = crate::paths::launch_directory(target);
    let dir = HSTRING::from(dir_buf.to_string_lossy().as_ref());

    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::from_raw(operation.as_ptr()),
            PCWSTR::from_raw(file.as_ptr()),
            PCWSTR::from_raw(params.as_ptr()),
            PCWSTR::from_raw(dir.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if code > 32 {
        AdminLaunchResult::Launched
    } else if code == ERROR_CANCELLED {
        AdminLaunchResult::Cancelled
    } else {
        AdminLaunchResult::Failed(shell_error_text(code))
    }
}

#[cfg(not(windows))]
pub(crate) fn shell_run_as_admin(target: &str, parameters: Option<&str>) -> AdminLaunchResult {
    match shell_open(target, parameters) {
        Ok(()) => AdminLaunchResult::Launched,
        Err(e) => AdminLaunchResult::Failed(e),
    }
}

#[cfg(windows)]
fn check_shell_result(code: isize) -> Result<(), String> {
    if code > 32 {
        Ok(())
    } else {
        Err(shell_error_text(code))
    }
}

#[cfg(windows)]
fn shell_error_text(code: isize) -> String {
    match code {
        0 => "系统内存不足".into(),
        2 => "找不到文件".into(),
        3 => "找不到路径".into(),
        5 => "访问被拒绝".into(),
        8 => "没有关联的应用程序".into(),
        26 => "文件共享冲突".into(),
        27 => "文件关联不完整".into(),
        28 => "DDE 操作忙".into(),
        29 => "DDE 操作失败".into(),
        30 => "DDE 操作超时".into(),
        31 => "DDE 回调丢失".into(),
        1223 => "用户取消了操作".into(),
        _ => format!("ShellExecute 失败，错误码 {code}"),
    }
}

impl ToolboxApp {
    // @Description: 资源路径/类型变化后使图标缓存失效。
    pub(crate) fn invalidate_resource_icon(&mut self, resource_id: i64, cx: &mut Context<Self>) {
        self.icons.update(cx, |icons, cx| icons.invalidate(resource_id, cx));
    }

    // @Description: 解析 .lnk；路径支持相对 exe 目录（含 ../）。
    fn parse_lnk_resolved(raw: &str) -> Option<crate::lnk_parser::LnkInfo> {
        let resolved = crate::paths::resolve_resource_path_string(raw);
        crate::lnk_parser::parse_lnk(&resolved)
    }

    // @Description: 打开资源右键菜单（中间工作区资源卡片右击）
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_resource_menu(
        &mut self,
        position: Point<Pixels>,
        entry_id: i64,
        resource_id: i64,
        rtype: String,
        path: Option<String>,
        url: Option<String>,
        target_path: Option<String>,
        launch_args: Option<String>,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::Resource {
                entry_id,
                resource_id,
                rtype,
                path,
                url,
                target_path,
                launch_args,
                name,
            },
        });
        cx.notify();
    }

    // @Description: 根据 resources 数组里的索引，打开资源（左键点击卡片）
    pub(crate) fn open_resource_by_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some((_entry, res)) = self.resources.get(idx) else {
            return;
        };
        // 先 clone 必要字段再调用，避免 immutable borrow 和 mutable borrow 冲突
        let rtype = res.rtype.clone();
        let path = res.path.clone();
        let url = res.url.clone();
        let target_path = res.target_path.clone();
        let launch_args = res.launch_args.clone();
        self.open_resource_by_data(
            &rtype,
            path.as_deref(),
            url.as_deref(),
            target_path.as_deref(),
            launch_args.as_deref(),
            cx,
        );
    }

    // @Description: 拖拽资源卡片到目录节点：把该资源入口移动到目标目录
    // @param entry_id 资源入口 id
    // @param target_node_id 目标目录树节点 id
    // @param cx 视图上下文
    pub(crate) fn move_resource_to_catalog(
        &mut self,
        entry_id: i64,
        target_node_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let Some(target_catalog_id) = self.catalog_id_of(target_node_id) else {
            self.status_left = "只能移动到目录分组中".into();
            self.refresh_status_bar(cx);
            return;
        };
        match resource_repo::move_entry(&self.db, entry_id, target_catalog_id) {
            Ok(moved) => {
                self.status_left = if moved {
                    "资源已移动到目标目录".into()
                } else {
                    "资源已在目标目录中".into()
                };
                self.refresh_resources(cx);
            }
            Err(e) => {
                self.status_left = format!("资源移动失败：{e}").into();
                eprintln!("[toolbox] 资源移动失败: {e}");
            }
        }
        self.refresh_status_bar(cx);
    }

    // @Description: 在同一分组内拖动资源卡片排序。
    //               先把源卡片从顺序中摘除，再按落点插入到目标卡片前/后。
    // @param source_entry_id 被拖动的资源入口 id
    // @param target_entry_id 落点资源入口 id
    // @param after 是否插入到目标之后
    pub(crate) fn reorder_resource_entry(
        &mut self,
        source_entry_id: i64,
        target_entry_id: i64,
        after: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let Some(catalog_id) = self.resources.first().map(|(entry, _)| entry.catalog_id) else {
            return;
        };
        if self
            .resources
            .iter()
            .any(|(entry, _)| entry.catalog_id != catalog_id)
        {
            return;
        }
        let Some(source_pos) = self
            .resources
            .iter()
            .position(|(entry, _)| entry.id == source_entry_id)
        else {
            return;
        };
        if !self
            .resources
            .iter()
            .any(|(entry, _)| entry.id == target_entry_id)
        {
            return;
        }
        if source_entry_id == target_entry_id {
            return;
        }

        let mut ordered: Vec<i64> = self.resources.iter().map(|(entry, _)| entry.id).collect();
        let source_id = ordered.remove(source_pos);
        let target_pos = ordered
            .iter()
            .position(|id| *id == target_entry_id)
            .unwrap_or(ordered.len());
        ordered.insert(if after { target_pos + 1 } else { target_pos }, source_id);

        match resource_repo::reorder_entries(&self.db, catalog_id, &ordered) {
            Ok(true) => {
                self.status_left = "资源顺序已更新".into();
                self.refresh_resources(cx);
            }
            Ok(false) => {}
            Err(e) => {
                self.status_left = format!("排序失败：{e}").into();
                self.refresh_status_bar(cx);
            }
        }
    }

    // @Description: 解析快捷方式的实际启动目标。
    //               优先使用库中保存的 target_path：即使 .lnk 被删除或移动，程序依旧能打开。
    //               保存的目标失效时回退到实时解析 .lnk（可跟随目标被移动后的新位置）。
    // @return (实际启动目标, 最终启动参数)
    fn resolve_shortcut_launch_target(
        path: Option<&str>,
        target_path: Option<&str>,
        launch_args: Option<&str>,
    ) -> Result<(String, Option<String>), String> {
        let saved_args = launch_args
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // 1. 库里已记录的目标：不依赖 .lnk 文件本身
        if let Some(tp) = target_path.map(str::trim).filter(|s| !s.is_empty()) {
            let resolved = crate::paths::resolve_resource_path_string(tp);
            if std::path::Path::new(&resolved).exists() {
                // 参数为空时补一次 .lnk 内的参数（兼容旧数据）
                let args = saved_args.or_else(|| {
                    path.and_then(Self::parse_lnk_resolved)
                        .and_then(|info| info.launch_args)
                });
                return Ok((resolved, args));
            }
        }

        // 2. 回退：实时解析 .lnk，拿到最新目标
        if let Some(lnk) = path {
            if let Some(info) = Self::parse_lnk_resolved(lnk) {
                let resolved = crate::paths::resolve_resource_path_string(&info.target_path);
                if std::path::Path::new(&resolved).exists() {
                    return Ok((resolved, saved_args.or(info.launch_args)));
                }
            }
        }

        // 3. 两处都不可用：明确提示，避免静默失败
        let detail = target_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(crate::paths::resolve_resource_path_string)
            .unwrap_or_else(|| path.unwrap_or("未知路径").to_string());
        Err(format!(
            "快捷方式目标不可用：{detail}。请编辑资源修正目标，或右键「转换为真实资源」"
        ))
    }

    // @Description: 根据类型与路径/网址打开资源（统一走 ShellExecute "open"，无控制台黑框）
    //               快捷方式：实际启动其目标文件，因此 .lnk 被删除/移动后仍可使用。
    pub(crate) fn open_resource_by_data(
        &mut self,
        rtype: &str,
        path: Option<&str>,
        url: Option<&str>,
        target_path: Option<&str>,
        launch_args: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        // 相对路径统一相对 exe 目录展开，路径本身仍按用户输入保存
        let resolved_path = path.map(crate::paths::resolve_resource_path_string);
        let resolved_target = target_path.map(crate::paths::resolve_resource_path_string);
        let path = resolved_path.as_deref();
        let target_path = resolved_target.as_deref();

        let result = match rtype {
            "url" => match url {
                Some(u) => shell_open(u, None),
                None => return,
            },
            "shortcut" => {
                match Self::resolve_shortcut_launch_target(path, target_path, launch_args) {
                    Ok((target, args)) => shell_open(&target, args.as_deref()),
                    Err(e) => Err(e),
                }
            }
            "app" => match path.or(target_path) {
                Some(p) => shell_open(p, launch_args),
                None => return,
            },
            // folder / file：交给系统文件关联打开
            _ => match path.or(target_path) {
                Some(p) => shell_open(p, None),
                None => return,
            },
        };

        let opened = result.is_ok();
        match result {
            Ok(_) => self.status_left = "已打开资源".into(),
            Err(e) => {
                self.status_left = format!("打开失败：{e}").into();
                eprintln!("[toolbox] 打开资源失败: {e}");
            }
        }
        self.refresh_status_bar(cx);
        if opened && self.hide_on_launch {
            self.hide_main_window(cx);
        }
    }

    // @Description: 判断路径是否为可执行文件（Windows API 精确判定，白名单过滤 .dll 等 PE 库）。
    fn is_executable(path: &str) -> bool {
        crate::win_file_info::is_executable(&crate::paths::resolve_resource_path_string(path))
    }

    // @Description: 依据 Windows API 精确判定资源类型
    //               .lnk → shortcut；PE 可执行 / 批处理脚本 → app；目录 → folder；其余 → file
    // @param identity 资源路径字符串（可为相对于 exe 的路径）
    // @param path 路径对象
    // @return 资源类型
    pub(crate) fn classify_path(identity: &str, path: &std::path::Path) -> ResourceType {
        let resolved = crate::paths::resolve_resource_path_string(identity);
        let is_dir = crate::win_file_info::is_directory(&resolved) || path.is_dir();
        if crate::win_file_info::is_shortcut(&resolved) {
            ResourceType::Shortcut
        } else if !is_dir && crate::win_file_info::is_executable(&resolved) {
            ResourceType::App
        } else if is_dir {
            ResourceType::Folder
        } else {
            ResourceType::File
        }
    }

    // @Description: 解析快捷方式的目标文件与启动参数（Windows IShellLinkW API）
    // @param rtype 资源类型
    // @param identity 快捷方式 .lnk 路径
    // @return (目标文件路径, 启动参数)
    pub(crate) fn shortcut_details(
        rtype: ResourceType,
        identity: &str,
    ) -> (Option<String>, Option<String>) {
        if rtype != ResourceType::Shortcut {
            return (None, None);
        }
        match Self::parse_lnk_resolved(identity) {
            Some(info) => (Some(info.target_path), info.launch_args),
            None => (None, None),
        }
    }

    // @Description: 校验资源类型与目标值是否兼容。
    //               使用 Windows API 查询实际文件属性（GetFileAttributesW / GetBinaryTypeW / SHGetFileInfoW），
    //               路径不存在时仅按扩展名判断。
    // @param rtype 资源类型
    // @param target 目标值（路径或网址）
    // @return Ok(()) 表示兼容，Err(提示文本) 表示不兼容
    fn validate_type_compatibility(rtype: ResourceType, target: &str) -> Result<(), String> {
        let trimmed = target.trim();
        let resolved = crate::paths::resolve_resource_path_string(trimmed);
        let exists = std::path::Path::new(&resolved).exists();
        match rtype {
            ResourceType::Folder => {
                if exists && !crate::win_file_info::is_directory(&resolved) {
                    return Err("该路径不是文件夹，请修改路径或选择「文件」类型".into());
                }
                Ok(())
            }
            ResourceType::File => {
                if exists && crate::win_file_info::is_directory(&resolved) {
                    return Err("该路径是文件夹，请修改路径或选择「文件夹」类型".into());
                }
                Ok(())
            }
            ResourceType::App => {
                if !Self::is_executable(trimmed) {
                    return Err(
                        "应用类型需要可执行文件路径（.exe / .bat / .cmd / .com），请修改路径或选择其他类型"
                            .into(),
                    );
                }
                // 文件存在但不是有效 PE 映像（被改名 / 已损坏）
                if exists && !crate::win_file_info::is_valid_pe(&resolved) {
                    return Err(format!(
                        "该文件不是有效的可执行程序：{}，请检查文件是否损坏或已被改名",
                        std::path::Path::new(trimmed)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(trimmed)
                    ));
                }
                Ok(())
            }
            ResourceType::Shortcut => {
                if !crate::win_file_info::is_shortcut(&resolved) {
                    return Err("快捷方式类型需要 .lnk 文件路径，请修改路径或选择其他类型".into());
                }
                // 存在则用 IShellLinkW 实际解析，确认快捷方式有效且能取到目标
                if exists && Self::parse_lnk_resolved(trimmed).is_none() {
                    return Err(
                        "无法解析该快捷方式（IShellLinkW 读取失败），请确认文件为有效的 .lnk".into(),
                    );
                }
                Ok(())
            }
            ResourceType::Url => {
                let lower = trimmed.to_ascii_lowercase();
                if !lower.starts_with("http://") && !lower.starts_with("https://") {
                    return Err("网址类型需要 http:// 或 https:// 开头的网址".into());
                }
                Ok(())
            }
        }
    }

    // @Description: 以管理员权限运行（app / shortcut 类型）。
    //               改用 ShellExecute "runas" 同步拿到 UAC 结果，并放到后台线程避免阻塞 UI；
    //               快捷方式同样启动其目标文件，因此 .lnk 被删除后仍可提权运行。
    //               修复点：只有 UAC 真正放行才显示成功并隐藏窗口，取消时给出明确提示。
    pub(crate) fn run_as_admin(
        &mut self,
        rtype: &str,
        path: Option<&str>,
        target_path: Option<&str>,
        launch_args: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let (exe, args) = if rtype == "shortcut" {
            match Self::resolve_shortcut_launch_target(path, target_path, launch_args) {
                Ok(pair) => pair,
                Err(e) => {
                    self.status_left = e.into();
                    self.refresh_status_bar(cx);
                    return;
                }
            }
        } else {
            let Some(p) = path.or(target_path) else {
                self.status_left = "无法运行：缺少目标路径".into();
                self.refresh_status_bar(cx);
                return;
            };
            (
                crate::paths::resolve_resource_path_string(p),
                launch_args
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            )
        };

        self.status_left = "正在等待管理员授权…".into();
        self.refresh_status_bar(cx);

        // ShellExecute "runas" 会同步等待 UAC 对话框，必须放到后台执行器
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let outcome = cx
                    .background_spawn(async move { shell_run_as_admin(&exe, args.as_deref()) })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    match outcome {
                        AdminLaunchResult::Launched => {
                            this.status_left = "已请求管理员权限".into();
                            // 仅启动成功才隐藏窗口：UAC 被取消时保持界面可见
                            if this.hide_on_launch {
                                this.hide_main_window(cx);
                            }
                        }
                        AdminLaunchResult::Cancelled => {
                            this.status_left = "已取消管理员授权，程序未启动".into();
                        }
                        AdminLaunchResult::Failed(msg) => {
                            this.status_left = format!("管理员运行失败：{msg}").into();
                            eprintln!("[toolbox] 管理员运行失败: {msg}");
                        }
                    }
                    this.refresh_status_bar(cx);
                });
            }
        })
        .detach();
    }

    // @Description: 打开文件所在位置（explorer /select,"path"）
    pub(crate) fn open_file_location(&mut self, path: Option<&str>, cx: &mut Context<Self>) {
        use std::process::Command;
        let Some(p) = path else {
            return;
        };
        let p = crate::paths::resolve_resource_path_string(p);
        // 如果 p 是文件夹，explorer 直接打开；如果是文件，/select 高亮它
        // （/select 与路径必须是同一个参数，否则 explorer 会按字面路径打开）
        let safe_cwd = std::env::temp_dir();
        let result = if std::path::Path::new(&p).is_dir() {
            Command::new("explorer").current_dir(&safe_cwd).arg(&p).spawn()
        } else {
            Command::new("explorer")
                .current_dir(&safe_cwd)
                .arg(format!("/select,{p}"))
                .spawn()
        };
        match result {
            Ok(_) => self.status_left = "已打开所在位置".into(),
            Err(e) => {
                self.status_left = format!("打开位置失败：{e}").into();
                eprintln!("[toolbox] 打开文件位置失败: {e}");
            }
        }
        self.refresh_status_bar(cx);
    }

    // @Description: 定位快捷方式的目标文件（在文件资源管理器中选中目标文件）
    //               优先使用库中保存的目标路径，缺失时用 IShellLinkW 实时解析 .lnk。
    // @param lnk_path 快捷方式自身路径
    // @param target_path 已保存的目标文件路径（可为空）
    // @param cx 视图上下文
    pub(crate) fn open_target_file_location(
        &mut self,
        lnk_path: Option<&str>,
        target_path: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        use std::process::Command;

        let resolved = target_path
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(crate::paths::resolve_resource_path_string)
            .or_else(|| {
                lnk_path
                    .and_then(Self::parse_lnk_resolved)
                    .map(|info| crate::paths::resolve_resource_path_string(&info.target_path))
            });

        let Some(target) = resolved else {
            self.status_left = "快捷方式未记录目标文件，无法定位".into();
            self.refresh_status_bar(cx);
            return;
        };

        let target_path_obj = std::path::Path::new(&target);
        if !target_path_obj.exists() {
            self.status_left = format!("目标文件不存在：{target}").into();
            self.refresh_status_bar(cx);
            return;
        }

        // 目标为目录时直接打开；为目标文件时在资源管理器中选中它
        let safe_cwd = std::env::temp_dir();
        let result = if target_path_obj.is_dir() {
            Command::new("explorer")
                .current_dir(&safe_cwd)
                .arg(&target)
                .spawn()
        } else {
            // explorer 要求 /select, 与路径连成一个参数
            Command::new("explorer")
                .current_dir(&safe_cwd)
                .arg(format!("/select,{target}"))
                .spawn()
        };

        match result {
            Ok(_) => self.status_left = format!("已定位目标文件：{target}").into(),
            Err(e) => {
                self.status_left = format!("定位目标文件失败：{e}").into();
                eprintln!("[toolbox] 定位目标文件失败: {e}");
            }
        }
        self.refresh_status_bar(cx);
    }

    // @Description: 把快捷方式转换为其目标对应的真实资源类型。
    //               目标为可执行文件 → app；目录 → folder；其余文件 → file。
    //               若目标资源已存在则合并入口，避免同一目标出现重复卡片。
    //               仅更新 resource 表已有列，不涉及表结构变化。
    pub(crate) fn convert_shortcut_to_real(
        &mut self,
        resource_id: i64,
        path: Option<&str>,
        target_path: Option<&str>,
        launch_args: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        // 1. 解析最终目标：最多跟随 3 层快捷方式，避免链式 lnk 死循环
        let mut current = target_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(crate::paths::resolve_resource_path_string)
            .or_else(|| path.map(crate::paths::resolve_resource_path_string));
        let mut args = launch_args
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        for _ in 0..3 {
            let Some(ref p) = current else { break };
            if !crate::win_file_info::is_shortcut(p) {
                break;
            }
            match Self::parse_lnk_resolved(p) {
                Some(info) => {
                    current = Some(crate::paths::resolve_resource_path_string(&info.target_path));
                    if args.is_none() {
                        args = info.launch_args;
                    }
                }
                None => break,
            }
        }
        let Some(target) = current else {
            self.status_left = "无法转换：缺少目标路径".into();
            self.refresh_status_bar(cx);
            return;
        };
        if !std::path::Path::new(&target).exists() {
            self.status_left = format!("无法转换：目标不存在 {target}").into();
            self.refresh_status_bar(cx);
            return;
        }

        // 2. 按目标实际形态决定类型
        let new_type = if crate::win_file_info::is_directory(&target) {
            ResourceType::Folder
        } else if Self::is_executable(&target) {
            ResourceType::App
        } else {
            ResourceType::File
        };
        let new_key = format!("{}:{}", new_type.as_str(), target);
        let new_name = std::path::Path::new(&target)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&target)
            .to_string();

        let db = &self.db;
        let existing = resource_repo::get_resource_by_identity_key(db, &new_key)
            .ok()
            .flatten()
            .filter(|r| r.id != resource_id);

        let outcome: Result<i64, String> = if let Some(same) = existing.as_ref() {
            // 目标资源已存在：把本快捷方式的所有入口合并过去
            if let Err(e) = resource_repo::with_transaction(db, || {
                for entry in resource_repo::list_entries_for_resource(db, resource_id)? {
                    if resource_repo::find_entry_by_catalog_and_resource(
                        db,
                        entry.catalog_id,
                        same.id,
                    )?
                    .is_some()
                    {
                        resource_repo::delete_entry(db, entry.id)?;
                    } else {
                        resource_repo::repoint_entry(db, entry.id, same.id)?;
                    }
                }
                if resource_repo::count_entries_for_resource(db, resource_id)? == 0 {
                    resource_repo::delete_resource(db, resource_id)?;
                }
                Ok(())
            }) {
                Err(e)
            } else {
                Ok(same.id)
            }
        } else {
            // 常规情况：就地改写资源实体，入口 / 排序 / 自定义名全部保留
            let type_args = match new_type {
                ResourceType::App => args.as_deref(),
                _ => None,
            };
            let type_target = match new_type {
                ResourceType::App => Some(target.as_str()),
                _ => None,
            };
            resource_repo::with_transaction(db, || {
                resource_repo::update_resource_details(
                    db,
                    resource_id,
                    new_type,
                    &new_name,
                    &new_key,
                    Some(&target),
                    None,
                    type_target,
                    type_args,
                )?;
                Ok(resource_id)
            })
        };

        match outcome {
            Ok(active_id) => {
                self.invalidate_resource_icon(resource_id, cx);
                if existing.is_some() {
                    self.invalidate_resource_icon(active_id, cx);
                }
                self.context_menu = None;
                self.status_left = format!("已转换为「{new_name}」").into();
                self.reload_tree(cx);
            }
            Err(e) => {
                self.status_left = format!("转换失败：{e}").into();
                eprintln!("[toolbox] 快捷方式转换失败: {e}");
                self.refresh_status_bar(cx);
            }
        }
    }

    // @Description: 删除资源绑定（resource_entry），不是删除 resource 本体
    pub(crate) fn delete_resource_entry(&mut self, entry_id: i64, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        match resource_repo::delete_entry(&self.db, entry_id) {
            Ok(_) => {
                self.status_left = "已解绑资源".into();
                self.reload_tree(cx);
            }
            Err(e) => {
                self.status_left = format!("删除资源失败：{e}").into();
                self.refresh_status_bar(cx);
            }
        }
    }

    // @Description: 重命名资源（修改 resource_entry.display_name）
    pub(crate) fn begin_rename_resource(
        &mut self,
        entry_id: i64,
        current_name: String,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        self.context_menu = None;
        self.settings_dialog = None;
        self.dialog_enter = None;

        let this = cx.entity();
        let this_cancel = this.clone();
        let this_confirm = this.clone();
        let this_close = this.clone();
        let this_enter = this.clone();

        // 输入框必须在 dialog 之外创建：放在 child 闭包里会随每次重绘重建，导致输入内容被清空
        let input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("新名称")
                .select_on_focus(true)
                .value(current_name)
        });

        let input_body = input.clone();
        let input_footer = input.clone();

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("重命名资源")
                .description("输入新的显示名称，留空则恢复为资源名称")
                .size(DialogSize::Sm)
                .show_close_button(false)
                .child(move |_window, _cx| {
                    let input = input_body.clone();
                    let this = this_enter.clone();
                    Input::new(&input)
                        .placeholder("新名称")
                        .w_full()
                        .on_enter(move |value, cx| {
                            let name = value.to_string();
                            this.update(cx, |this, cx| {
                                this.finish_rename_resource(entry_id, name, cx)
                            });
                        })
                        .into_any_element()
                })
                .footer(move |_window, _cx| {
                    let input = input_footer.clone();
                    let this_cancel = this_cancel.clone();
                    let this_confirm = this_confirm.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("res-rename-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    let this = this_cancel.clone();
                                    this.update(cx, |this, cx| this.close_settings_dialog(cx));
                                }),
                        )
                        .child(
                            Button::new("res-rename-ok", "确认")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    let name = input.read(cx).content().to_string();
                                    let this = this_confirm.clone();
                                    this.update(cx, |this, cx| {
                                        this.finish_rename_resource(entry_id, name, cx)
                                    });
                                }),
                        )
                })
                .on_close(move |_window, cx| {
                    this_close.update(cx, |this, cx| this.close_settings_dialog(cx));
                })
        });

        self.pending_focus = Some(input.read(cx).focus_handle(cx));
        self.settings_dialog = Some(dialog);
        cx.notify();
    }

    // @Description: 重命名资源完成（实际写库 + 关闭对话框）
    //               空名称清空自定义显示名称（回退到资源名称），避免写入空串。
    pub(crate) fn finish_rename_resource(
        &mut self,
        entry_id: i64,
        new_name: String,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let trimmed = new_name.trim();
        let display: Option<String> = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        match resource_repo::update_entry_display_name_opt(&self.db, entry_id, display.as_deref()) {
            Ok(_) => {
                self.settings_dialog = None;
                self.pending_focus = None;
                self.status_left = match &display {
                    Some(name) => format!("已重命名为「{}」", name).into(),
                    None => "已清空自定义名称（使用资源名称）".into(),
                };
                self.reload_tree(cx);
                // reload_tree 只刷新子 Entity，父视图需显式重绘才能关闭对话框并刷新卡片
                cx.notify();
            }
            Err(e) => {
                self.status_left = format!("重命名失败：{e}").into();
                self.refresh_status_bar(cx);
                cx.notify();
            }
        }
    }


    // @Description: 打开「编辑资源」对话框
    //               资源类型可编辑，UI 根据选择动态适配字段；保存前统一校验。
    // @param resource_id 资源实体 id
    // @param entry_id 当前入口 id（用于更新本分类显示名称，可为 None）
    // @param cx 视图上下文
    pub(crate) fn begin_edit_resource(
        &mut self,
        resource_id: i64,
        entry_id: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let Some(res) = resource_repo::get_resource_by_id(&self.db, resource_id)
            .ok()
            .flatten()
        else {
            self.set_status_left("资源不存在，无法编辑", cx);
            return;
        };
        self.context_menu = None;
        self.dialog_enter = None;

        let Some(initial_rtype) = ResourceType::from_db(&res.rtype) else {
            self.set_status_left("资源类型无法识别，无法编辑", cx);
            return;
        };

        // 入口显示名称：仅在编辑具体入口时读取
        let entry_display_name = match entry_id {
            Some(id) => resource_repo::get_entry_by_id(&self.db, id)
                .ok()
                .flatten()
                .and_then(|e| e.display_name),
            None => None,
        };
        // 引用该资源的入口数量（共享资源提示）
        let ref_count =
            resource_repo::count_entries_for_resource(&self.db, resource_id).unwrap_or(1);

        // 资源类型下拉框（可编辑）
        let rtype_select = cx.new(|cx| {
            Select::<ResourceType>::new(cx)
                .options(vec![
                    SelectOption::new(ResourceType::Folder, "文件夹"),
                    SelectOption::new(ResourceType::File, "文件"),
                    SelectOption::new(ResourceType::App, "应用 / 可执行文件"),
                    SelectOption::new(ResourceType::Shortcut, "快捷方式"),
                    SelectOption::new(ResourceType::Url, "网址"),
                ])
                .selected_index(Some(Self::rtype_to_index(initial_rtype)))
                .w_full()
        });

        let name_input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("资源名称")
                .value(res.name.clone())
                .select_on_focus(true)
        });
        let display_input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("留空则使用资源名称")
                .value(entry_display_name.clone().unwrap_or_default())
                .select_on_focus(true)
        });
        // 目标字段预填值：网址用 url，其余用 path（无则 target_path）
        let target_value = match initial_rtype {
            ResourceType::Url => res.url.clone().unwrap_or_default(),
            _ => res.path.clone().or(res.target_path.clone()).unwrap_or_default(),
        };
        let (target_placeholder_str, _) = Self::target_field_meta(initial_rtype);
        let target_input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder(target_placeholder_str)
                .value(target_value)
                .select_on_focus(true)
        });
        // 启动参数（app / shortcut 使用）
        let launch_args_input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("可为空")
                .value(res.launch_args.clone().unwrap_or_default())
                .select_on_focus(true)
        });
        // 目标文件（shortcut 使用：快捷方式指向的目标路径）
        let target_path_input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("快捷方式指向的目标路径")
                .value(res.target_path.clone().unwrap_or_default())
                .select_on_focus(true)
        });

        let form = cx.new(|_cx| EditResourceForm {
            snapshot: res,
            entry_id,
            ref_count,
            errors: EditResourceErrors::default(),
        });

        let theme = use_theme(cx);
        let this = cx.entity();
        let this_cancel = this.clone();
        let this_confirm = this.clone();
        let this_close = this.clone();
        let form_body = form.clone();
        let form_footer = form.clone();
        let rtype_select_body = rtype_select.clone();
        let rtype_select_footer = rtype_select.clone();
        let name_body = name_input.clone();
        let name_footer = name_input.clone();
        let display_body = display_input.clone();
        let display_footer = display_input.clone();
        let target_body = target_input.clone();
        let target_footer = target_input.clone();
        let launch_args_body = launch_args_input.clone();
        let launch_args_footer = launch_args_input.clone();
        let target_path_body = target_path_input.clone();
        let target_path_footer = target_path_input.clone();

        // 任意文本输入框内按 Enter 都等同点击「保存」。
        let form_enter = form.clone();
        let rtype_enter = rtype_select.clone();
        let name_enter = name_input.clone();
        let display_enter = display_input.clone();
        let target_enter = target_input.clone();
        let launch_args_enter = launch_args_input.clone();
        let target_path_enter = target_path_input.clone();
        let confirm_this_enter = this_confirm.clone();
        let confirm_enter = std::rc::Rc::new(move |cx: &mut App| {
            let form = form_enter.clone();
            let rtype = rtype_enter
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or(ResourceType::File);
            let name = name_enter.read(cx).content().to_string();
            let display = display_enter.read(cx).content().to_string();
            let target = target_enter.read(cx).content().to_string();
            let launch_args = launch_args_enter.read(cx).content().to_string();
            let target_path = target_path_enter.read(cx).content().to_string();
            confirm_this_enter.update(cx, move |this, cx| {
                this.finish_edit_resource(
                    form,
                    rtype,
                    name,
                    display,
                    target,
                    launch_args,
                    target_path,
                    cx,
                );
            });
        });

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("编辑资源")
                .description("修改资源的名称、类型与目标信息；保存前会校验类型与目标的兼容性")
                .size(DialogSize::Md)
                .show_close_button(false)
                .child(move |window, cx| {
                    let confirm = confirm_enter.clone();
                    let form = form_body.clone();
                    let form_state = form.read(cx);
                    let errors = form_state.errors.clone();
                    let show_display = form_state.entry_id.is_some();
                    // 根据窗口可视高度计算表单区最大高度，保证窄窗口下可滚动而不溢出
                    let viewport_h: f32 = window.viewport_size().height.into();
                    let max_body_h = (viewport_h * 0.85 - 240.0).max(160.0);
                    // 从下拉框读取当前选择的类型
                    let rtype = rtype_select_body
                        .read(cx)
                        .selected_value()
                        .copied()
                        .unwrap_or(ResourceType::File);
                    let (target_label, _) = Self::target_field_meta(rtype);
                    let name = name_body.clone();
                    let display = display_body.clone();
                    let target = target_body.clone();
                    let launch_args = launch_args_body.clone();
                    let target_path = target_path_body.clone();
                    let target_raw = target.read(cx).content().to_string();
                    // 路径不存在时给出非阻塞警告（网址不做文件系统检查）
                    let warning = match rtype {
                        ResourceType::Url => None,
                        _ if !target_raw.trim().is_empty()
                            && !std::path::Path::new(target_raw.trim()).exists() =>
                        {
                            Some("路径当前不存在，仍可保存；打开时会提示失败".into())
                        }
                        _ => None,
                    };

                    // 按类型决定是否显示启动参数 / 目标文件
                    let show_launch_args = matches!(rtype, ResourceType::App | ResourceType::Shortcut);
                    let show_target_path = rtype == ResourceType::Shortcut;

                    // 高度过窄时自适应：限定最大高度，超出则内部滚动
                    div()
                        .id("edit-resource-scroll")
                        .flex()
                        .flex_col()
                        .gap_3()
                        .min_h_0()
                        .max_h(px(max_body_h))
                        .overflow_y_scroll()
                        // 资源类型（可编辑下拉框）
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.tokens.muted_foreground)
                                        .child("资源类型"),
                                )
                                .child(rtype_select_body.clone()),
                        )
                        // 本分类入口显示名称
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.tokens.muted_foreground)
                                        .child("本分类入口显示名称"),
                                )
                                .child(Input::new(&display).w_full().on_enter({
                                    let confirm = confirm.clone();
                                    move |_, cx| confirm(cx)
                                }))
                                .when(show_display, |this| {
                                    this.child(Self::error_text(
                                        &errors.display_name,
                                        &theme,
                                    ))
                                }),
                        )
                        // 资源名称
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.tokens.muted_foreground)
                                        .child("名称"),
                                )
                                .child(Input::new(&name).placeholder("资源名称").w_full().on_enter({
                                    let confirm = confirm.clone();
                                    move |_, cx| confirm(cx)
                                }))
                                .child(Self::error_text(&errors.name, &theme)),
                        )
                        // 目标字段（按类型）
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.tokens.muted_foreground)
                                        .child(target_label),
                                )
                                .child(Input::new(&target).w_full().on_enter({
                                    let confirm = confirm.clone();
                                    move |_, cx| confirm(cx)
                                }))
                                .child(Self::warning_text(&warning, &theme))
                                .child(Self::error_text(&errors.target, &theme)),
                        )
                        // 目标文件（仅快捷方式）
                        .when(show_target_path, |this| {
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child("目标文件"),
                                    )
                                    .child(Input::new(&target_path).w_full().on_enter({
                                        let confirm = confirm.clone();
                                        move |_, cx| confirm(cx)
                                    }))
                                    .child(Self::error_text(&errors.target_path, &theme)),
                            )
                        })
                        // 启动参数（应用 / 快捷方式）
                        .when(show_launch_args, |this| {
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child("启动参数"),
                                    )
                                    .child(Input::new(&launch_args).w_full().on_enter({
                                        let confirm = confirm.clone();
                                        move |_, cx| confirm(cx)
                                    }))
                                    .child(Self::error_text(&errors.launch_args, &theme)),
                            )
                        })
                        // 共享资源提示
                        .child(Self::shared_resource_hint(form_state.ref_count, &theme))
                        // 通用错误
                        .child(Self::error_text(&errors.general, &theme))
                })
                .footer(move |_window, cx| {
                    let name = name_footer.read(cx).content().to_string();
                    let display = display_footer.read(cx).content().to_string();
                    let target = target_footer.read(cx).content().to_string();
                    let launch_args = launch_args_footer.read(cx).content().to_string();
                    let target_path = target_path_footer.read(cx).content().to_string();
                    let rtype = rtype_select_footer
                        .read(cx)
                        .selected_value()
                        .copied()
                        .unwrap_or(ResourceType::File);
                    let form = form_footer.clone();
                    let this_confirm = this_confirm.clone();
                    let this_cancel = this_cancel.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("edit-resource-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this_cancel.update(cx, |this, cx| this.close_dialog(cx));
                                }),
                        )
                        .child(
                            Button::new("edit-resource-confirm", "保存")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    let form = form.clone();
                                    let name = name.clone();
                                    let display = display.clone();
                                    let target = target.clone();
                                    let launch_args = launch_args.clone();
                                    let target_path = target_path.clone();
                                    let rtype = rtype;
                                    this_confirm.update(cx, move |this, cx| {
                                        this.finish_edit_resource(
                                            form,
                                            rtype,
                                            name,
                                            display,
                                            target,
                                            launch_args,
                                            target_path,
                                            cx,
                                        );
                                    });
                                }),
                        )
                })
                .on_close(move |_window, cx| {
                    this_close.update(cx, |this, cx| this.close_dialog(cx));
                })
        });

        self.pending_focus = Some(name_input.read(cx).focus_handle(cx));
        self.edit_dialog = Some(dialog);
        cx.notify();
    }

    // @Description: 资源类型到下拉框选项索引的映射
    fn rtype_to_index(rtype: ResourceType) -> usize {
        match rtype {
            ResourceType::Folder => 0,
            ResourceType::File => 1,
            ResourceType::App => 2,
            ResourceType::Shortcut => 3,
            ResourceType::Url => 4,
        }
    }

    // @Description: 按资源类型返回目标字段的标签与占位符
    // @param rtype 资源类型
    // @return (字段标签, 输入框占位符)
    fn target_field_meta(rtype: ResourceType) -> (&'static str, &'static str) {
        match rtype {
            ResourceType::Folder => ("文件夹路径", "D:\\Projects"),
            ResourceType::File => ("文件路径", "D:\\Docs\\README.md"),
            ResourceType::App => ("程序路径", "C:\\Program Files\\app.exe"),
            ResourceType::Shortcut => ("快捷方式路径", "C:\\Users\\...\\app.lnk"),
            ResourceType::Url => ("网址", "https://example.com"),
        }
    }

    // @Description: 渲染字段级错误文本（无错误时不占位）
    // @param msg 错误文本
    // @param theme 主题
    // @return 错误文本元素
    fn error_text(msg: &Option<SharedString>, theme: &Theme) -> AnyElement {
        div()
            .when(msg.is_some(), |this| {
                this.text_xs()
                    .text_color(theme.tokens.destructive)
                    .child(msg.clone().unwrap_or_else(|| SharedString::from("")))
            })
            .into_any_element()
    }

    // @Description: 渲染非阻塞警告文本（无警告时不占位）
    // @param msg 警告文本
    // @param theme 主题
    // @return 警告文本元素
    fn warning_text(msg: &Option<SharedString>, theme: &Theme) -> AnyElement {
        div()
            .when(msg.is_some(), |this| {
                this.text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child(msg.clone().unwrap_or_else(|| SharedString::from("")))
            })
            .into_any_element()
    }

    // @Description: 渲染共享资源提示（引用数 > 1 时显示）
    // @param ref_count 引用该资源的入口数量
    // @param theme 主题
    // @return 提示元素
    fn shared_resource_hint(ref_count: i64, theme: &Theme) -> AnyElement {
        div()
            .when(ref_count > 1, |this| {
                this.text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child(format!(
                        "此资源还被 {ref_count} 个分类引用，修改资源信息会同步生效"
                    ))
            })
            .into_any_element()
    }

    // @Description: 规范化目标值并做基础校验
    //               网址缺少协议时自动补 https://；路径可为绝对路径或相对 exe 目录的路径。
    // @param rtype 资源类型
    // @param raw 用户输入
    // @return 规范化后的目标值，或错误提示
    fn normalize_target(rtype: ResourceType, raw: &str) -> Result<String, &'static str> {
        match rtype {
            ResourceType::Folder => {
                if raw.trim().is_empty() {
                    return Err("请输入有效的文件夹路径");
                }
                Ok(raw.to_string())
            }
            ResourceType::File => {
                if raw.trim().is_empty() {
                    return Err("请输入有效的文件路径");
                }
                Ok(raw.to_string())
            }
            ResourceType::App => {
                if raw.trim().is_empty() {
                    return Err("请输入有效的程序路径");
                }
                Ok(raw.to_string())
            }
            ResourceType::Shortcut => {
                if raw.trim().is_empty() {
                    return Err("请输入有效的快捷方式路径");
                }
                Ok(raw.to_string())
            }
            ResourceType::Url => {
                if raw.is_empty() {
                    return Err("请输入网址");
                }
                let lower = raw.to_ascii_lowercase();
                if lower.starts_with("http://") || lower.starts_with("https://") {
                    Ok(raw.to_string())
                } else {
                    Ok(format!("https://{raw}"))
                }
            }
        }
    }

    // @Description: 计算资源在未自定义名称时的默认名称
    // @param res 资源快照
    // @param rtype 资源类型
    // @return 默认名称
    fn default_resource_name(res: &Resource, rtype: ResourceType) -> String {
        match rtype {
            ResourceType::Url => res.url.clone().unwrap_or_default(),
            _ => res
                .path
                .as_deref()
                .or(res.target_path.as_deref())
                .and_then(|p| {
                    std::path::Path::new(p)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(str::to_string)
                })
                .unwrap_or_default(),
        }
    }

    // @Description: 编辑资源完成：校验、规范化、事务写库并关闭对话框
    //               资源类型可编辑，保存前校验类型与目标的兼容性，不符合则拒绝保存并建议修改。
    // @param form 编辑表单状态
    // @param rtype 编辑后选择的资源类型
    // @param name 新资源名称
    // @param display_name 本分类入口显示名称（空表示清空自定义名）
    // @param target 路径或网址
    // @param launch_args 启动参数（应用 / 快捷方式）
    // @param target_path 目标文件（快捷方式指向的目标路径）
    // @param cx 视图上下文
    pub(crate) fn finish_edit_resource(
        &mut self,
        form: Entity<EditResourceForm>,
        rtype: ResourceType,
        name: String,
        display_name: String,
        target: String,
        launch_args: String,
        target_path: String,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let snapshot = form.read(cx).snapshot.clone();
        let entry_id = form.read(cx).entry_id;

        // ---- 字段校验 ----
        let mut errors = EditResourceErrors::default();

        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            errors.name = Some("请输入资源名称".into());
        } else if trimmed_name.chars().count() > 128 {
            errors.name = Some("名称长度不能超过 128 个字符".into());
        }

        let trimmed_display = display_name.trim();
        if trimmed_display.chars().count() > 128 {
            errors.display_name = Some("显示名称长度不能超过 128 个字符".into());
        }

        let normalized = Self::normalize_target(rtype, target.trim());
        let target_value = match normalized {
            Ok(v) => v,
            Err(msg) => {
                errors.target = Some(msg.into());
                String::new()
            }
        };

        // 快捷方式的目标文件校验（为空时用 IShellLinkW 从 .lnk 自动解析）
        let mut trimmed_target_path = target_path.trim().to_string();
        if rtype == ResourceType::Shortcut && trimmed_target_path.is_empty() {
            if let Some(info) = Self::parse_lnk_resolved(&target_value) {
                trimmed_target_path = info.target_path;
            }
        }
        let target_path_opt: Option<String> = if rtype == ResourceType::Shortcut {
            if trimmed_target_path.is_empty() {
                errors.target_path =
                    Some("未能从快捷方式解析出目标文件，请手动填写目标文件路径".into());
                None
            } else if trimmed_target_path.is_empty() {
                errors.target_path = Some("请填写目标文件路径".into());
                None
            } else {
                Some(trimmed_target_path.clone())
            }
        } else {
            None
        };

        // 启动参数校验（仅做长度限制）
        let trimmed_launch_args = launch_args.trim();
        if trimmed_launch_args.chars().count() > 512 {
            errors.launch_args = Some("启动参数长度不能超过 512 个字符".into());
        }

        if errors.name.is_some()
            || errors.target.is_some()
            || errors.display_name.is_some()
            || errors.target_path.is_some()
            || errors.launch_args.is_some()
        {
            form.update(cx, |f, _cx| {
                f.errors = errors;
            });
            return;
        }

        // ---- 类型与目标兼容性校验 ----
        if let Err(msg) = Self::validate_type_compatibility(rtype, &target_value) {
            form.update(cx, |f, _cx| {
                f.errors.general = Some(msg.into());
            });
            return;
        }

        // ---- 名称自动跟随：未自定义名称时随新目标更新 ----
        let old_default = Self::default_resource_name(&snapshot, rtype);
        let new_default = match rtype {
            ResourceType::Url => target_value.clone(),
            _ => std::path::Path::new(&target_value)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&target_value)
                .to_string(),
        };
        let final_name = if snapshot.name == old_default {
            new_default
        } else {
            trimmed_name.to_string()
        };

        // ---- identity_key 与重复检查 ----
        let identity_key = format!("{}:{}", rtype.as_str(), target_value);
        if let Some(existing) = resource_repo::get_resource_by_identity_key(&self.db, &identity_key)
            .ok()
            .flatten()
        {
            if existing.id != snapshot.id {
                form.update(cx, |f, _cx| {
                    f.errors.general = Some(
                        format!("该资源已存在：{}。请直接在分类中添加它。", existing.name).into(),
                    );
                });
                return;
            }
        }

        // ---- target_path 处理 ----
        // 快捷方式：使用编辑的目标文件；应用：旧值为空或与 path 相同则跟随新 path
        let new_target_path = match rtype {
            ResourceType::Shortcut => target_path_opt.clone(),
            ResourceType::App => match (snapshot.target_path.as_deref(), snapshot.path.as_deref()) {
                (Some(tp), Some(p)) if tp != p => Some(tp.to_string()),
                _ => Some(target_value.clone()),
            },
            _ => None,
        };

        // ---- launch_args 处理 ----
        // 仅应用 / 快捷方式保存启动参数；其他类型清空
        // 快捷方式未填写时用 IShellLinkW 从 .lnk 内保存的参数补齐
        let mut launch_args_final = trimmed_launch_args.to_string();
        if rtype == ResourceType::Shortcut && launch_args_final.is_empty() {
            if let Some(args) = Self::parse_lnk_resolved(&target_value)
                .and_then(|info| info.launch_args)
            {
                launch_args_final = args;
            }
        }
        let new_launch_args: Option<String> = match rtype {
            ResourceType::App | ResourceType::Shortcut => {
                if launch_args_final.is_empty() {
                    None
                } else {
                    Some(launch_args_final)
                }
            }
            _ => None,
        };

        let (path, url) = match rtype {
            ResourceType::Url => (None, Some(target_value.clone())),
            _ => (Some(target_value.clone()), None),
        };

        // 本分类显示名称：留空表示清空自定义名，回退到资源名称
        let display_opt = normalize_entry_display_name(&display_name, entry_id.is_some());

        // ---- 事务写入（UPDATE 含 type，类型可修改）----
        let res_id = snapshot.id;
        let db = &self.db;
        let result: Result<(), String> = resource_repo::with_transaction(db, || {
            resource_repo::update_resource_details(
                db,
                res_id,
                rtype,
                &final_name,
                &identity_key,
                path.as_deref(),
                url.as_deref(),
                new_target_path.as_deref(),
                new_launch_args.as_deref(),
            )?;
            if let Some(eid) = entry_id {
                // 传 None 时写入 NULL，UI 会回退显示资源名称。
                resource_repo::update_entry_display_name_opt(db, eid, display_opt.as_deref())?;
            }
            Ok(())
        });

        match result {
            Ok(_) => {
                self.invalidate_resource_icon(res_id, cx);
                self.edit_dialog = None;
                self.pending_focus = None;
                self.context_menu = None;
                self.status_left = format!("已保存资源「{}」", final_name).into();
                self.reload_tree(cx);
            }
            Err(e) => {
                eprintln!("[toolbox] 编辑资源失败: {e}");
                form.update(cx, |f, _cx| {
                    f.errors.general = Some(format!("保存失败：{e}").into());
                });
            }
        }
    }

    // @Description: 打开「添加资源」对话框（资源绑定到当前选中的分组）
    //               UI 根据选择的类型动态适配字段；保存前统一校验。
    // @param cx 视图上下文
    pub(crate) fn begin_add_resource(&mut self, cx: &mut Context<Self>) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let theme = use_theme(cx);
        // 目标分组：当前选中的目录分组
        let Some(catalog_id) = self.selected_catalog_id() else {
            self.set_status_left("请先在左侧选择一个分组，再添加资源", cx);
            return;
        };

        self.context_menu = None;
        self.dialog_enter = None;

        // 资源类型下拉框
        let select = cx.new(|cx| {
            Select::<ResourceType>::new(cx)
                .options(vec![
                    SelectOption::new(ResourceType::Folder, "文件夹"),
                    SelectOption::new(ResourceType::File, "文件"),
                    SelectOption::new(ResourceType::App, "应用 / 可执行文件"),
                    SelectOption::new(ResourceType::Shortcut, "快捷方式"),
                    SelectOption::new(ResourceType::Url, "网址"),
                ])
                .selected_index(Some(0))
                .w_full()
        });

        let input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("输入完整路径或网址")
                .select_on_focus(true)
        });
        // 启动参数（app / shortcut 使用）
        let launch_args_input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("可为空")
                .select_on_focus(true)
        });
        // 目标文件（shortcut 使用）
        let target_path_input = cx.new(|cx| {
            plain_input_state(cx)
                .placeholder("快捷方式指向的目标路径")
                .select_on_focus(true)
        });

        let this = cx.entity();
        let this_cancel = this.clone();
        let this_confirm = this.clone();
        let this_close = this.clone();
        let select_body = select.clone();
        let select_footer = select.clone();
        let input_body = input.clone();
        let input_footer = input.clone();
        let launch_args_body = launch_args_input.clone();
        let launch_args_footer = launch_args_input.clone();
        let target_path_body = target_path_input.clone();
        let target_path_footer = target_path_input.clone();

        // 任意输入框内按 Enter 都等同点击「添加」。
        let select_enter = select.clone();
        let input_enter = input.clone();
        let launch_args_enter = launch_args_input.clone();
        let target_path_enter = target_path_input.clone();
        let confirm_this_enter = this_confirm.clone();
        let catalog_enter = catalog_id.clone();
        let confirm_enter = std::rc::Rc::new(move |cx: &mut App| {
            let rtype = select_enter
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or(ResourceType::File);
            let target = input_enter.read(cx).content().to_string();
            let launch_args = launch_args_enter.read(cx).content().to_string();
            let target_path = target_path_enter.read(cx).content().to_string();
            let catalog_id = catalog_enter.clone();
            confirm_this_enter.update(cx, move |this, cx| {
                this.add_resource(
                    catalog_id,
                    rtype,
                    &target,
                    &launch_args,
                    &target_path,
                    cx,
                );
            });
        });

        let dialog = cx.new(move |cx| {
            Dialog::new(cx)
                .title("添加资源")
                .description("选择资源类型并输入路径 / 网址，将绑定到当前选中的分组")
                .size(DialogSize::Md)
                .show_close_button(false)
                .child(move |window, cx| {
                    let confirm = confirm_enter.clone();
                    let select = select_body.clone();
                    let input = input_body.clone();
                    let launch_args = launch_args_body.clone();
                    let target_path = target_path_body.clone();
                    // 根据窗口可视高度计算表单区最大高度，保证窄窗口下可滚动而不溢出
                    let viewport_h: f32 = window.viewport_size().height.into();
                    let max_body_h = (viewport_h * 0.85 - 240.0).max(160.0);
                    // 从下拉框读取当前选择的类型
                    let rtype = select
                        .read(cx)
                        .selected_value()
                        .copied()
                        .unwrap_or(ResourceType::File);
                    let (target_label, target_placeholder) = Self::target_field_meta(rtype);
                    let show_launch_args = matches!(rtype, ResourceType::App | ResourceType::Shortcut);
                    let show_target_path = rtype == ResourceType::Shortcut;

                    div()
                        .id("add-resource-scroll")
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .max_h(px(max_body_h))
                        .gap_3()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.tokens.muted_foreground)
                                        .child("资源类型"),
                                )
                                .child(select),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.tokens.muted_foreground)
                                        .child(target_label),
                                )
                                .child(
                                    Input::new(&input)
                                        .placeholder(target_placeholder)
                                        .w_full()
                                        .on_enter({
                                            let confirm = confirm.clone();
                                            move |_, cx| confirm(cx)
                                        }),
                                ),
                        )
                        // 目标文件（仅快捷方式）
                        .when(show_target_path, |this| {
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child("目标文件"),
                                    )
                                    .child(Input::new(&target_path).w_full().on_enter({
                                        let confirm = confirm.clone();
                                        move |_, cx| confirm(cx)
                                    })),
                            )
                        })
                        // 启动参数（应用 / 快捷方式）
                        .when(show_launch_args, |this| {
                            this.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.tokens.muted_foreground)
                                            .child("启动参数"),
                                    )
                                    .child(Input::new(&launch_args).w_full().on_enter({
                                        let confirm = confirm.clone();
                                        move |_, cx| confirm(cx)
                                    })),
                            )
                        })
                })
                .footer(move |_window, _cx| {
                    let select = select_footer.clone();
                    let input = input_footer.clone();
                    let launch_args = launch_args_footer.clone();
                    let target_path = target_path_footer.clone();
                    let this_confirm = this_confirm.clone();
                    let this_cancel = this_cancel.clone();
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("add-resource-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this_cancel.update(cx, |this, cx| this.close_dialog(cx));
                                }),
                        )
                        .child(
                            Button::new("add-resource-confirm", "添加")
                                .variant(ButtonVariant::Default)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    let rtype = select
                                        .read(cx)
                                        .selected_value()
                                        .copied()
                                        .unwrap_or(ResourceType::File);
                                    let target = input.read(cx).content().to_string();
                                    let launch_args = launch_args.read(cx).content().to_string();
                                    let target_path = target_path.read(cx).content().to_string();
                                    this_confirm.update(cx, |this, cx| {
                                        this.add_resource(
                                            catalog_id,
                                            rtype,
                                            &target,
                                            &launch_args,
                                            &target_path,
                                            cx,
                                        )
                                    });
                                }),
                        )
                })
                .on_close(move |_window, cx| {
                    this_close.update(cx, |this, cx| this.close_dialog(cx));
                })
        });

        self.pending_focus = Some(input.read(cx).focus_handle(cx));
        self.group_dialog = Some(GroupDialogState { dialog });
        cx.notify();
    }

    // @Description: 添加资源并绑定到指定分组（写入数据库后重新加载目录树）
    //               保存前校验类型与目标的兼容性，不符合则拒绝并提示。
    // @param catalog_id 目标分组 id
    // @param rtype 资源类型
    // @param target 路径或网址
    // @param launch_args 启动参数（应用 / 快捷方式，可为空）
    // @param target_path 目标文件（快捷方式指向的目标路径，可为空则自动解析）
    // @param cx 视图上下文
    pub(crate) fn add_resource(
        &mut self,
        catalog_id: i64,
        rtype: ResourceType,
        target: &str,
        launch_args: &str,
        target_path: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_layout_editable(cx) {
            return;
        }
        let trimmed = target.trim();
        if trimmed.is_empty() {
            self.status_left = "请输入路径或网址".into();
            self.refresh_status_bar(cx);
            return;
        }

        // ---- 类型与目标兼容性校验 ----
        if let Err(msg) = Self::validate_type_compatibility(rtype, trimmed) {
            self.status_left = format!("添加失败：{msg}").into();
            self.refresh_status_bar(cx);
            return;
        }

        // ---- 规范化目标值 ----
        let normalized = Self::normalize_target(rtype, trimmed);
        let target_value = match normalized {
            Ok(v) => v,
            Err(msg) => {
                self.status_left = format!("添加失败：{msg}").into();
                self.refresh_status_bar(cx);
                return;
            }
        };

        let identity_key = format!("{}:{}", rtype.as_str(), target_value);
        // 名称：网址用自身，路径取文件名
        let name = match rtype {
            ResourceType::Url => target_value.clone(),
            _ => std::path::Path::new(&target_value)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&target_value)
                .to_string(),
        };

        // 启动参数 / 目标文件：trim 后使用；快捷方式未填时用 IShellLinkW 解析 .lnk 内保存的数据
        let mut launch_args_owned = launch_args.trim().to_string();
        let mut target_path_owned = target_path.trim().to_string();
        if rtype == ResourceType::Shortcut && (launch_args_owned.is_empty() || target_path_owned.is_empty())
        {
            if let Some(info) = Self::parse_lnk_resolved(&target_value) {
                if launch_args_owned.is_empty() {
                    if let Some(args) = info.launch_args {
                        launch_args_owned = args;
                    }
                }
                if target_path_owned.is_empty() {
                    target_path_owned = info.target_path;
                }
            }
        }

        let launch_args_opt: Option<String> = match rtype {
            ResourceType::App | ResourceType::Shortcut => {
                if launch_args_owned.is_empty() {
                    None
                } else {
                    Some(launch_args_owned.clone())
                }
            }
            _ => None,
        };

        let (path, url, target_path_opt) = match rtype {
            ResourceType::Folder | ResourceType::File => {
                (Some(target_value.clone()), None, None)
            }
            ResourceType::App => {
                (Some(target_value.clone()), None, Some(target_value.clone()))
            }
            ResourceType::Shortcut => {
                let tp = if target_path_owned.is_empty() {
                    None
                } else {
                    Some(target_path_owned.clone())
                };
                (Some(target_value.clone()), None, tp)
            }
            ResourceType::Url => (None, Some(target_value.clone()), None),
        };

        let resource_id = match resource_repo::insert_or_get_resource(
            &self.db,
            rtype,
            &identity_key,
            &name,
            path.as_deref(),
            url.as_deref(),
            target_path_opt.as_deref(),
        ) {
            Ok(id) => id,
            Err(e) => {
                eprintln!("[toolbox] 添加资源失败: {e}");
                self.status_left = format!("添加资源失败：{e}").into();
                self.refresh_status_bar(cx);
                cx.notify();
                return;
            }
        };

        // 写入启动参数 / 目标文件（应用 / 快捷方式），并补齐已存在记录的缺失数据
        if matches!(rtype, ResourceType::App | ResourceType::Shortcut) {
            let _ = resource_repo::update_launch_args(
                &self.db,
                resource_id,
                launch_args_opt.as_deref(),
            );
        }
        if target_path_opt.is_some() {
            let _ = resource_repo::update_target_path(
                &self.db,
                resource_id,
                target_path_opt.as_deref(),
            );
        }

        self.invalidate_resource_icon(resource_id, cx);

        let sort_order = resource_repo::next_entry_sort_order(&self.db, catalog_id).unwrap_or(0);
        match resource_repo::insert_entry(&self.db, catalog_id, resource_id, None, sort_order) {
            Ok(changes) => {
                self.group_dialog = None;
                self.pending_focus = None;
                self.context_menu = None;
                if changes > 0 {
                    self.status_left = format!("已添加资源「{}」", name).into();
                } else {
                    self.status_left = format!("资源「{}」已存在于该分组", name).into();
                }
                self.reload_tree(cx);
            }
            Err(e) => {
                eprintln!("[toolbox] 绑定资源失败: {e}");
                self.status_left = format!("绑定资源失败：{e}").into();
                self.refresh_status_bar(cx);
                cx.notify();
            }
        }
    }

}

/// 编辑具体入口时，空白显示名归一化为 None，保存为 NULL 后回退到资源名称。
fn normalize_entry_display_name(display_name: &str, has_entry: bool) -> Option<String> {
    if !has_entry {
        return None;
    }
    let trimmed = display_name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_entry_display_name;

    #[test]
    fn blank_entry_display_name_falls_back_to_resource_name() {
        assert_eq!(normalize_entry_display_name("", true), None);
        assert_eq!(normalize_entry_display_name("   ", true), None);
        assert_eq!(normalize_entry_display_name("自定义名", true), Some("自定义名".into()));
        assert_eq!(normalize_entry_display_name("自定义名", false), None);
    }
}
