//! 中栏「文件服务器 → 客户端」页：可连接的 FTP 文件浏览器。
//!
//! 交互参照资源管理器：上排是连接表单，连接后顶部显示路径面包屑，
//! 中间是文件列表（单击选中、双击进入目录），底部是操作按钮。
//! 所有耗时的网络操作都提交到后台线程，完成后回主线程刷新界面。

use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::icon::Icon;
use fc_ui::components::input::{Input, InputSize};
use fc_ui::theme::{Theme, use_theme};
use fc_ui::virtual_list::vlist_uniform;
use gpui::prelude::FluentBuilder as _;
use gpui::*;

use crate::app::*;
use crate::ftp_client::{self, ConnectOptions, RemoteEntry, TransferMode};
use crate::logging;

/// 列表行高（与文件列表渲染保持一致）。
const ROW_H: f32 = 30.0;
/// 文件名列最小宽度，保证窄窗口下仍可读。
const NAME_COL_MIN: f32 = 180.0;

impl ToolboxApp {
    // @Description: 切换文件服务器子页（服务器配置 / 客户端浏览）
    pub(crate) fn set_file_server_tab(
        &mut self,
        tab: FileServerTab,
        cx: &mut Context<Self>,
    ) {
        if self.file_server_tab == tab {
            return;
        }
        self.file_server_tab = tab;
        cx.notify();
    }

    // @Description: 按当前表单构造连接参数
    fn ftp_client_options(&self, cx: &App) -> Result<ConnectOptions, String> {
        let host = self.ftp_client_host_input.read(cx).content().trim().to_string();
        if host.is_empty() {
            return Err("请填写服务器地址".into());
        }
        let port_text = self
            .ftp_client_port_input
            .read(cx)
            .content()
            .trim()
            .to_string();
        let port = port_text
            .parse::<u16>()
            .map_err(|_| "端口不合法，应为 1 ~ 65535".to_string())?;
        if port == 0 {
            return Err("端口范围应为 1 ~ 65535".into());
        }
        Ok(ConnectOptions {
            host,
            port,
            user: self
                .ftp_client_user_input
                .read(cx)
                .content()
                .trim()
                .to_string(),
            password: self.ftp_client_password_input.read(cx).content().to_string(),
            mode: self.ftp_client_mode,
        })
    }

    // @Description: 在后台线程执行一次 FTP 操作，完成后回主线程处理结果
    // @param task 需要 FtpClient 的闭包；返回 T
    // @param on_done 主线程回调，设置状态并刷新
    fn run_ftp_task<T, F, D>(&mut self, task: F, on_done: D, cx: &mut Context<Self>)
    where
        T: Send + 'static,
        F: FnOnce(&mut ftp_client::FtpClient) -> Result<T, String> + Send + 'static,
        D: FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    {
        if self.ftp_client_busy {
            self.ftp_client_status = "上一个操作还在进行中".into();
            cx.notify();
            return;
        }
        let options = match self.ftp_client_options(cx) {
            Ok(options) => options,
            Err(e) => {
                self.ftp_client_status = e.into();
                cx.notify();
                return;
            }
        };
        self.ftp_client_busy = true;
        cx.notify();

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_spawn(async move {
                        // 每次操作独立连接：登录 → 执行 → 退出
                        let mut client = ftp_client::FtpClient::connect(&options)?;
                        let outcome = task(&mut client);
                        client.quit();
                        outcome
                    })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.ftp_client_busy = false;
                    on_done(this, result, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // @Description: 在后台执行一次批量任务：共享一条连接，带进度与取消
    fn start_ftp_batch<F>(&mut self, kind: FtpBatchKind, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce(
                &mut ftp_client::FtpClient,
                &ftp_client::BatchProgress,
            ) -> Result<ftp_client::BatchOutcome, String>
            + Send
            + 'static,
    {
        if self.ftp_client_batch.is_some() {
            self.ftp_client_status = "已有批量任务在进行中".into();
            cx.notify();
            return;
        }
        let options = match self.ftp_client_options(cx) {
            Ok(options) => options,
            Err(e) => {
                self.ftp_client_status = e.into();
                cx.notify();
                return;
            }
        };

        let progress = ftp_client::BatchProgress::new();
        let progress_for_task = progress.clone();
        let progress_for_ui = progress.clone();
        self.ftp_client_batch = Some(progress_for_ui);
        self.ftp_client_batch_verb = kind.label().into();
        self.ftp_client_status = format!("{}进行中…", kind.label()).into();
        self.ftp_client_busy = true;
        cx.notify();

        // 定时刷新进度文字，让界面能持续看到进度变化
        let verb = kind.label();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_spawn(async move {
                        // 整批只建一次连接：登录 → 传完所有文件 → 退出
                        let mut client = ftp_client::FtpClient::connect(&options)?;
                        let outcome = work(&mut client, &progress_for_task);
                        client.quit();
                        outcome
                    })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.ftp_client_busy = false;
                    this.ftp_client_batch = None;
                    match result {
                        Ok(outcome) => {
                            let text = outcome.message(verb);
                            this.ftp_client_status = text.clone().into();
                            this.set_status_left(format!("FTP {text}"), cx);
                            // 传输成功会改变远端目录内容，让当前目录缓存失效后刷新
                            if outcome.ok > 0 {
                                let dir = this.ftp_client_dir.clone();
                                this.ftp_client_cache.invalidate(&dir);
                                this.ftp_client_refresh(cx);
                            }
                        }
                        Err(e) => {
                            this.ftp_client_status = format!("{}失败：{e}", verb).into();
                            logging::warn("ftp-client", format!("{verb}失败: {e}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // @Description: 取消当前批量任务
    pub(crate) fn ftp_client_cancel_batch(&mut self, cx: &mut Context<Self>) {
        let Some(progress) = self.ftp_client_batch.clone() else {
            return;
        };
        progress.cancel();
        self.ftp_client_status = "正在取消…".into();
        cx.notify();
    }

    // @Description: 连接服务器并列出根目录
    pub(crate) fn ftp_client_connect(&mut self, cx: &mut Context<Self>) {
        let options = match self.ftp_client_options(cx) {
            Ok(options) => options,
            Err(e) => {
                self.ftp_client_status = e.into();
                cx.notify();
                return;
            }
        };
        let (host, port) = match options.parse_host() {
            Ok(addr) => addr,
            Err(e) => {
                self.ftp_client_status = e.into();
                cx.notify();
                return;
            }
        };
        let summary = FtpClientConnection {
            addr: format!("{host}:{port}"),
            user: if options.user.trim().is_empty() {
                "anonymous".to_string()
            } else {
                options.user.trim().to_string()
            },
            mode: options.mode,
        };

        // 换了服务器，旧缓存全部作废
        self.ftp_client_cache.clear();
        self.ftp_client_status = format!("正在连接 {} …", summary.addr).into();
        self.run_ftp_task(
            move |client| client.list("/"),
            move |this, result, cx| match result {
                Ok(entries) => {
                    let entries = std::rc::Rc::new(entries);
                    this.ftp_client_cache.insert("/".to_string(), entries.clone());
                    this.ftp_client_conn = Some(summary.clone());
                    this.ftp_client_dir = "/".to_string();
                    this.ftp_client_entries = entries;
                    this.ftp_client_selected.clear();
                    this.ftp_client_anchor = None;
                    let count = this.ftp_client_entries.len();
                    this.ftp_client_status =
                        format!("已连接 {} · 根目录 {count} 项", summary.addr).into();
                    this.set_status_left(format!("FTP 已连接 {}", summary.addr), cx);
                }
                Err(e) => {
                    this.ftp_client_conn = None;
                    this.ftp_client_entries = std::rc::Rc::new(Vec::new());
                    this.ftp_client_status = format!("连接失败：{e}").into();
                    logging::warn("ftp-client", format!("连接 {} 失败: {e}", summary.addr));
                }
            },
            cx,
        );
    }

    // @Description: 断开连接（仅清理界面状态，连接本身按操作即连即断）
    pub(crate) fn ftp_client_disconnect(&mut self, cx: &mut Context<Self>) {
        let addr = self.ftp_client_conn.take().map(|conn| conn.addr);
        self.ftp_client_entries = std::rc::Rc::new(Vec::new());
        self.ftp_client_cache.clear();
        self.ftp_client_selected.clear();
        self.ftp_client_anchor = None;
        self.ftp_client_dir = "/".to_string();
        self.ftp_client_status = match addr {
            Some(addr) => format!("已断开 {addr}").into(),
            None => "未连接".into(),
        };
        self.set_status_left("FTP 客户端已断开", cx);
        cx.notify();
    }

    // @Description: 打开远端目录：命中缓存直接切换，否则后台 LIST
    pub(crate) fn ftp_client_open_dir(&mut self, dir: String, cx: &mut Context<Self>) {
        if self.ftp_client_conn.is_none() {
            self.ftp_client_status = "请先连接服务器".into();
            cx.notify();
            return;
        }
        let target = ftp_client::normalize_dir(&dir);

        // 缓存命中：不发请求，立即切换
        if let Some(cached) = self.ftp_client_cache.get(&target) {
            let count = cached.len();
            self.ftp_client_dir = target;
            self.ftp_client_entries = cached;
            self.ftp_client_selected.clear();
            self.ftp_client_anchor = None;
            self.ftp_client_status = format!("{} · {count} 项", self.ftp_client_dir).into();
            self.ftp_client_scroll.scroll_to_item(0);
            cx.notify();
            return;
        }

        let list_target = target.clone();
        self.ftp_client_status = format!("正在读取 {target} …").into();
        self.run_ftp_task(
            move |client| client.list(&list_target),
            move |this, result, _cx| match result {
                Ok(entries) => {
                    this.apply_dir_listing(target, entries);
                }
                Err(e) => this.ftp_client_status = format!("读取失败：{e}").into(),
            },
            cx,
        );
    }

    // @Description: 把一次 LIST 结果写入缓存并切换当前目录
    fn apply_dir_listing(&mut self, dir: String, entries: Vec<RemoteEntry>) {
        let entries = std::rc::Rc::new(entries);
        self.ftp_client_cache.insert(dir.clone(), entries.clone());
        let count = entries.len();
        self.ftp_client_dir = dir;
        self.ftp_client_entries = entries;
        self.ftp_client_selected.clear();
        self.ftp_client_anchor = None;
        self.ftp_client_status = format!("{} · {count} 项", self.ftp_client_dir).into();
        self.ftp_client_scroll.scroll_to_item(0);
    }

    // @Description: 刷新当前目录（强制跳过缓存）
    pub(crate) fn ftp_client_refresh(&mut self, cx: &mut Context<Self>) {
        let dir = self.ftp_client_dir.clone();
        self.ftp_client_cache.invalidate(&dir);
        self.ftp_client_open_dir(dir, cx);
    }

    // @Description: 进入上一级目录
    pub(crate) fn ftp_client_go_up(&mut self, cx: &mut Context<Self>) {
        // 连接后上级为根目录
        let target = ftp_client::parent_remote(&self.ftp_client_dir);
        match target {
            Some(parent) => self.ftp_client_open_dir(parent, cx),
            None => {
                self.ftp_client_status = "已在根目录".into();
                cx.notify();
            }
        }
    }

    // @Description: 双击列表项：目录进入，文件不做处理（下载走右键菜单）
    pub(crate) fn ftp_client_activate(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.ftp_client_entries.get(index).cloned() else {
            return;
        };
        if entry.is_dir {
            let target = ftp_client::join_remote(&self.ftp_client_dir, &entry.name);
            self.ftp_client_open_dir(target, cx);
        } else {
            self.ftp_client_status =
                format!("{}：右键可下载", entry.name).into();
            cx.notify();
        }
    }

    // @Description: 单击选中：单选 / Ctrl 切换 / Shift 范围
    // @param name 条目名；None 表示点击空白处清空选择
    pub(crate) fn ftp_client_click_select(
        &mut self,
        name: Option<&str>,
        modifiers: ClickModifiers,
        cx: &mut Context<Self>,
    ) {
        match name {
            None => {
                self.ftp_client_selected.clear();
                self.ftp_client_anchor = None;
            }
            Some(name) => {
                if modifiers.shift
                    && let Some(anchor) = self.ftp_client_anchor.clone()
                {
                    // 从锚点到当前做范围选择
                    let names: Vec<String> = self
                        .ftp_client_entries
                        .iter()
                        .map(|entry| entry.name.clone())
                        .collect();
                    if let (Some(from), Some(to)) = (
                        names.iter().position(|n| n == &anchor),
                        names.iter().position(|n| n == name),
                    ) {
                        let (start, end) = if from <= to { (from, to) } else { (to, from) };
                        self.ftp_client_selected =
                            names[start..=end].iter().cloned().collect();
                        cx.notify();
                        return;
                    }
                }
                if modifiers.ctrl || modifiers.cmd {
                    // 切换该条目，锚点跟随
                    if !self.ftp_client_selected.remove(name) {
                        self.ftp_client_selected.insert(name.to_string());
                    }
                    self.ftp_client_anchor = Some(name.to_string());
                } else {
                    self.ftp_client_selected.clear();
                    self.ftp_client_selected.insert(name.to_string());
                    self.ftp_client_anchor = Some(name.to_string());
                }
            }
        }
        cx.notify();
    }

    // @Description: 全选当前目录
    pub(crate) fn ftp_client_select_all(&mut self, cx: &mut Context<Self>) {
        self.ftp_client_selected = self
            .ftp_client_entries
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        cx.notify();
    }

    // @Description: 清空选择
    pub(crate) fn ftp_client_clear_selection(&mut self, cx: &mut Context<Self>) {
        self.ftp_client_selected.clear();
        self.ftp_client_anchor = None;
        cx.notify();
    }

    // @Description: 当前选中的条目（按列表顺序）
    fn ftp_client_selected_entries(&self) -> Vec<RemoteEntry> {
        self.ftp_client_entries
            .iter()
            .filter(|entry| self.ftp_client_selected.contains(&entry.name))
            .cloned()
            .collect()
    }

    // @Description: 右键前先确保该条目在选中集内（不在则改为只选它）
    pub(crate) fn ftp_client_prepare_menu_target(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.ftp_client_selected.contains(name) {
            self.ftp_client_selected.clear();
            self.ftp_client_selected.insert(name.to_string());
            self.ftp_client_anchor = Some(name.to_string());
            cx.notify();
        }
    }

    // @Description: 下载选中项（目录自动递归），弹出目标文件夹选择
    pub(crate) fn ftp_client_download(&mut self, cx: &mut Context<Self>) {
        let selected = self.ftp_client_selected_entries();
        if selected.is_empty() {
            self.ftp_client_status = "请先选中要下载的条目".into();
            cx.notify();
            return;
        }
        // 单个文件：保留「另存为」体验
        if selected.len() == 1 && !selected[0].is_dir {
            self.ftp_client_download_single(&selected[0].name, cx);
            return;
        }
        let Some(local_root) = crate::app::file_dialog::pick_folder("选择下载保存目录") else {
            return;
        };
        let dir = self.ftp_client_dir.clone();
        let names: Vec<String> = selected.iter().map(|entry| entry.name.clone()).collect();
        self.start_ftp_batch(
            FtpBatchKind::Download,
            move |client, progress| {
                // 先把每个选中项展开成「远端文件 + 本地相对路径」
                let mut jobs: Vec<(String, std::path::PathBuf)> = Vec::new();
                for name in &names {
                    let remote = ftp_client::join_remote(&dir, name);
                    // 先探测是文件还是目录：LIST 单文件通常失败或只返回一行
                    let is_file = match client.list(&remote) {
                        Ok(list) if list.len() <= 1 && !list.iter().any(|e| e.is_dir) => true,
                        Ok(_) => false,
                        Err(_) => true,
                    };
                    if is_file {
                        jobs.push((remote, local_root.join(name)));
                        continue;
                    }
                    // 目录：递归展开
                    let (_, files) = ftp_client::walk_remote(client, &remote, progress)?;
                    for relative in files {
                        if jobs.len() >= ftp_client::MAX_BATCH_FILES {
                            return Err(format!(
                                "文件数超过 {} 个上限，已中止；请分批下载",
                                ftp_client::MAX_BATCH_FILES
                            ));
                        }
                        let local = local_root.join(name).join(&relative);
                        jobs.push((ftp_client::join_remote(&remote, &relative), local));
                    }
                }
                if jobs.is_empty() {
                    return Ok(ftp_client::BatchOutcome::default());
                }
                progress
                    .total
                    .store(jobs.len(), std::sync::atomic::Ordering::Relaxed);

                let mut outcome = ftp_client::BatchOutcome::default();
                for (remote, local) in jobs {
                    if progress.is_cancelled() {
                        outcome.cancelled = true;
                        break;
                    }
                    progress.set_current(remote.clone());
                    match client.download(&remote, &local) {
                        Ok(size) => {
                            outcome.ok += 1;
                            outcome.bytes += size;
                            progress.finish_one(size);
                        }
                        Err(e) => {
                            outcome.failed += 1;
                            if outcome.first_error.is_none() {
                                outcome.first_error = Some(format!("{remote}: {e}"));
                            }
                        }
                    }
                }
                Ok(outcome)
            },
            cx,
        );
    }

    // @Description: 下载单个文件（另存为对话框）
    fn ftp_client_download_single(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(local) = crate::app::file_dialog::save_file(name) else {
            return;
        };
        let remote = ftp_client::join_remote(&self.ftp_client_dir, name);
        let display = name.to_string();
        self.ftp_client_status = format!("正在下载 {display} …").into();
        self.run_ftp_task(
            move |client| client.download(&remote, &local),
            move |this, result, cx| match result {
                Ok(size) => {
                    this.ftp_client_status =
                        format!("已下载 {display}（{}）", ftp_client::format_bytes(size)).into();
                    this.set_status_left(format!("FTP 下载完成 {display}"), cx);
                }
                Err(e) => this.ftp_client_status = format!("下载失败：{e}").into(),
            },
            cx,
        );
    }

    // @Description: 删除选中项（目录递归删除）
    pub(crate) fn ftp_client_delete(&mut self, cx: &mut Context<Self>) {
        let selected = self.ftp_client_selected_entries();
        if selected.is_empty() {
            self.ftp_client_status = "请先选中要删除的条目".into();
            cx.notify();
            return;
        }
        let dir = self.ftp_client_dir.clone();
        let names: Vec<String> = selected.iter().map(|entry| entry.name.clone()).collect();
        let count = names.len();
        self.ftp_client_status = format!("正在删除 {count} 项 …").into();
        self.run_ftp_task(
            move |client| {
                let mut ok = 0usize;
                let mut first_error: Option<String> = None;
                for name in &names {
                    let remote = ftp_client::join_remote(&dir, name);
                    // 先尝试按文件删除，失败再递归按目录删
                    if client.delete_file(&remote).is_ok() {
                        ok += 1;
                        continue;
                    }
                    match ftp_client::remove_remote_tree(client, &remote) {
                        Ok(()) => ok += 1,
                        Err(e) => {
                            if first_error.is_none() {
                                first_error = Some(format!("{name}: {e}"));
                            }
                        }
                    }
                }
                if ok == 0 && first_error.is_some() {
                    return Err(first_error.unwrap());
                }
                Ok(ok)
            },
            move |this, result, cx| match result {
                Ok(ok) => {
                    this.ftp_client_status = format!("已删除 {ok} 项").into();
                    this.ftp_client_cache.invalidate_with_parent(&this.ftp_client_dir.clone());
                    this.ftp_client_refresh(cx);
                }
                Err(e) => this.ftp_client_status = format!("删除失败：{e}").into(),
            },
            cx,
        );
    }

    // @Description: 上传本地文件或文件夹（文件夹递归）
    pub(crate) fn ftp_client_upload(&mut self, folder: bool, cx: &mut Context<Self>) {
        if self.ftp_client_conn.is_none() {
            self.ftp_client_status = "请先连接服务器".into();
            cx.notify();
            return;
        }
        let Some(local) = (if folder {
            crate::app::file_dialog::pick_folder("选择要上传的文件夹")
        } else {
            crate::app::file_dialog::pick_file("选择要上传的文件", "所有文件", "*.*")
        }) else {
            return;
        };
        let dir = self.ftp_client_dir.clone();

        if !folder {
            // 单文件走轻量路径
            let Some(name) = local.file_name().map(|n| n.to_string_lossy().to_string()) else {
                self.ftp_client_status = "无法读取本地文件名".into();
                cx.notify();
                return;
            };
            let remote = ftp_client::join_remote(&dir, &name);
            let display = name.clone();
            self.ftp_client_status = format!("正在上传 {display} …").into();
            self.run_ftp_task(
                move |client| client.upload(&local, &remote),
                move |this, result, cx| match result {
                    Ok(size) => {
                        this.ftp_client_status = format!(
                            "已上传 {display}（{}）",
                            ftp_client::format_bytes(size)
                        )
                        .into();
                        this.set_status_left(format!("FTP 上传完成 {display}"), cx);
                        this.ftp_client_cache.invalidate(&this.ftp_client_dir.clone());
                        this.ftp_client_refresh(cx);
                    }
                    Err(e) => this.ftp_client_status = format!("上传失败：{e}").into(),
                },
                cx,
            );
            return;
        }

        // 文件夹：整棵目录递归上传到当前远端目录下
        let Some(base_name) = local.file_name().map(|n| n.to_string_lossy().to_string()) else {
            self.ftp_client_status = "无法读取文件夹名".into();
            cx.notify();
            return;
        };
        self.start_ftp_batch(
            FtpBatchKind::Upload,
            move |client, progress| {
                let remote_root = ftp_client::join_remote(&dir, &base_name);
                // 先建顶层目录（已存在会失败，忽略）
                let _ = client.create_dir(&remote_root);
                let mut outcome = ftp_client::upload_batch_into(
                    client,
                    &remote_root,
                    &local,
                    progress,
                )?;
                if outcome.ok == 0 && outcome.failed == 0 && !outcome.cancelled {
                    outcome.ok = 0;
                }
                Ok(outcome)
            },
            cx,
        );
    }

    // @Description: 在当前目录新建文件夹
    pub(crate) fn ftp_client_create_dir(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim();
        if name.is_empty() {
            self.ftp_client_status = "请填写文件夹名称".into();
            cx.notify();
            return;
        }
        if name.contains('/') || name.contains('\\') {
            self.ftp_client_status = "名称不能包含 / 或 \\".into();
            cx.notify();
            return;
        }
        let remote = ftp_client::join_remote(&self.ftp_client_dir, name);
        let display = name.to_string();
        self.ftp_client_status = format!("正在新建 {display} …").into();
        self.run_ftp_task(
            move |client| client.create_dir(&remote),
            move |this, result, cx| match result {
                Ok(()) => {
                    this.ftp_client_status = format!("已新建文件夹 {display}").into();
                    this.ftp_client_refresh(cx);
                }
                Err(e) => this.ftp_client_status = format!("新建失败：{e}").into(),
            },
            cx,
        );
    }

    // @Description: 打开「新建文件夹」输入框
    pub(crate) fn begin_ftp_mkdir(&mut self, cx: &mut Context<Self>) {
        self.open_name_prompt(FtpNameAction::Mkdir, "新建文件夹", "输入文件夹名称后回车", cx);
    }

    // @Description: 打开「重命名」输入框，预填原名（仅单选时可用）
    pub(crate) fn prompt_ftp_rename(&mut self, cx: &mut Context<Self>) {
        let selected = self.ftp_client_selected_entries();
        match selected.len() {
            0 => {
                self.ftp_client_status = "请先选中要重命名的条目".into();
                cx.notify();
            }
            1 => {
                let name = selected[0].name.clone();
                self.open_name_prompt(FtpNameAction::Rename(name), "重命名", "输入新名称后回车", cx);
            }
            n => {
                self.ftp_client_status =
                    format!("重命名一次只能处理 1 项（当前选中 {n} 项）").into();
                cx.notify();
            }
        }
    }

    fn open_name_prompt(
        &mut self,
        action: FtpNameAction,
        title: &str,
        placeholder: &str,
        cx: &mut Context<Self>,
    ) {
        if self.ftp_client_name_input.is_some() {
            cx.notify();
            return;
        }
        let value = match &action {
            FtpNameAction::Rename(name) => name.clone(),
            FtpNameAction::Mkdir => String::new(),
        };
        let placeholder = placeholder.to_string();
        let input = cx.new(|cx| {
            plain_input_state(cx)
                .value(value)
                .placeholder(placeholder)
        });
        self.ftp_client_name_input = Some((action, input));
        self.ftp_client_status = format!("{title}：输入名称后回车确认").into();
        cx.notify();
    }

    // @Description: 取消名称输入
    pub(crate) fn cancel_ftp_name_prompt(&mut self, cx: &mut Context<Self>) {
        if self.ftp_client_name_input.take().is_some() {
            self.ftp_client_status = "已取消".into();
            cx.notify();
        }
    }

    // @Description: 确认名称输入（新建目录 / 重命名）
    pub(crate) fn confirm_ftp_name_prompt(&mut self, cx: &mut Context<Self>) {
        let Some((action, input)) = self.ftp_client_name_input.take() else {
            return;
        };
        let name = input.read(cx).content().trim().to_string();
        if name.is_empty() {
            self.ftp_client_status = "名称不能为空".into();
            cx.notify();
            return;
        }
        if name.contains('/') || name.contains('\\') {
            self.ftp_client_status = "名称不能包含 / 或 \\".into();
            cx.notify();
            return;
        }
        match action {
            FtpNameAction::Mkdir => self.ftp_client_create_dir(&name, cx),
            FtpNameAction::Rename(from) => self.ftp_client_rename(&from, &name, cx),
        }
    }

    // @Description: 重命名远端条目
    pub(crate) fn ftp_client_rename(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        if from == to {
            self.ftp_client_status = "名称未变化".into();
            cx.notify();
            return;
        }
        let source = ftp_client::join_remote(&self.ftp_client_dir, from);
        let target = ftp_client::join_remote(&self.ftp_client_dir, to);
        let (display_from, display_to) = (from.to_string(), to.to_string());
        self.ftp_client_status = format!("正在重命名 {display_from} …").into();
        self.run_ftp_task(
            move |client| client.rename(&source, &target),
            move |this, result, cx| match result {
                Ok(()) => {
                    this.ftp_client_status =
                        format!("已重命名 {display_from} → {display_to}").into();
                    this.ftp_client_refresh(cx);
                }
                Err(e) => this.ftp_client_status = format!("重命名失败：{e}").into(),
            },
            cx,
        );
    }

    // @Description: 客户端页：连接表单 + 面包屑 + 文件列表 + 操作栏
    pub(crate) fn ftp_client_panel(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let connect_form = self.ftp_client_connect_form(cx, theme);
        let toolbar = self.ftp_client_toolbar(cx, theme);
        let list = self.ftp_client_list(cx, theme);
        let name_prompt = self.ftp_client_name_prompt(cx, theme);
        let progress = self.ftp_client_progress(cx, theme);

        div()
            .flex()
            .flex_col()
            .gap_3()
            .flex_1()
            .min_h_0()
            .child(connect_form)
            .child(toolbar)
            .children(progress)
            .children(name_prompt)
            .child(list)
            .into_any_element()
    }

    // @Description: 连接表单：地址 / 端口 / 账号 + 连接按钮与传输模式
    fn ftp_client_connect_form(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let connected = self.ftp_client_conn.is_some();
        let busy = self.ftp_client_busy;

        let field = |label: &str, input: &Entity<InputState>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(label.to_string()),
                )
                .child(Input::new(input).size(InputSize::Sm).w_full())
        };

        let this_connect = cx.entity();
        let this_disconnect = cx.entity();
        // 已连接时显示「用户名 · 地址 · 模式」，便于确认连的是哪台服务器
        let connection_summary = self.ftp_client_conn.as_ref().map(|conn| {
            let mode = match conn.mode {
                TransferMode::Passive => "被动",
                TransferMode::Active => "主动",
            };
            format!("{} · {} · {mode}模式", conn.user, conn.addr)
        });

        let fields = div()
            .flex()
            .gap_3()
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(field("服务器地址", &self.ftp_client_host_input)),
            )
            .child(div().w(px(110.)).flex_none().child(field("端口", &self.ftp_client_port_input)))
            .child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .child(field("用户名", &self.ftp_client_user_input)),
            )
            .child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .child(field("密码", &self.ftp_client_password_input)),
            );

        let mode_buttons = div().flex().items_center().gap_1().children(
            [TransferMode::Passive, TransferMode::Active].map(|mode| self.ftp_mode_button(mode, cx)),
        );

        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Button::new("ftp-client-connect", if connected { "重新连接" } else { "连接" })
                    .variant(ButtonVariant::Default)
                    .size(ButtonSize::Sm)
                    .disabled(busy)
                    .on_click(move |_event, _window, cx| {
                        this_connect.update(cx, |this, cx| this.ftp_client_connect(cx));
                    }),
            )
            .child(
                Button::new("ftp-client-disconnect", "断开")
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::Sm)
                    .disabled(!connected || busy)
                    .on_click(move |_event, _window, cx| {
                        this_disconnect.update(cx, |this, cx| this.ftp_client_disconnect(cx));
                    }),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(theme.tokens.border))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("传输模式"),
            )
            .child(mode_buttons)
            .child(
                div()
                    .text_xs()
                    .text_color(Self::ftp_client_status_color(
                        &self.ftp_client_status,
                        connected,
                        theme,
                    ))
                    .child(self.ftp_client_status.clone()),
            )
            .when_some(connection_summary, |row, summary| {
                row.child(
                    div()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(summary),
                )
            });

        div()
            .flex_none()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(fields)
            .child(actions)
            .into_any_element()
    }

    // @Description: 单个传输模式按钮
    fn ftp_mode_button(&self, mode: TransferMode, cx: &mut Context<Self>) -> Button {
        let active = self.ftp_client_mode == mode;
        let busy = self.ftp_client_busy;
        let this = cx.entity();
        let (id, label) = match mode {
            TransferMode::Passive => ("ftp-mode-passive", "被动"),
            TransferMode::Active => ("ftp-mode-active", "主动"),
        };
        Button::new(id, label)
            .variant(if active {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            })
            .size(ButtonSize::Sm)
            .disabled(active || busy)
            .on_click(move |_event, _window, cx| {
                this.update(cx, |this, cx| {
                    this.ftp_client_mode = mode;
                    cx.notify();
                });
            })
    }

    // @Description: 批量进度条（无任务时返回 None）
    fn ftp_client_progress(&self, cx: &mut Context<Self>, theme: &Theme) -> Option<AnyElement> {
        let progress = self.ftp_client_batch.clone()?;
        let (done, total, bytes, current) = progress.snapshot();
        let ratio = if total == 0 {
            0.0
        } else {
            (done as f32 / total as f32).clamp(0.0, 1.0)
        };
        let percent = (ratio * 100.0).round() as u32;
        let verb = self.ftp_client_batch_verb.clone();
        let summary = format!(
            "{verb}中 {done}/{total} · {} · {current}",
            ftp_client::format_bytes(bytes)
        );
        let this = cx.entity();

        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(theme.tokens.border)
                .bg(theme.tokens.card)
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(theme.tokens.muted_foreground)
                                .text_ellipsis()
                                .child(summary),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(theme.tokens.foreground)
                                .child(format!("{percent}%")),
                        )
                        .child(
                            Button::new("ftp-batch-cancel", "取消")
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::Sm)
                                .on_click(move |_event, _window, cx| {
                                    this.update(cx, |this, cx| this.ftp_client_cancel_batch(cx));
                                }),
                        ),
                )
                // 进度条本体：两层 div 叠出填充效果
                .child(
                    div()
                        .h(px(4.))
                        .w_full()
                        .rounded_full()
                        .bg(theme.tokens.muted)
                        .child(
                            div()
                                .h(px(4.))
                                .rounded_full()
                                .bg(theme.tokens.ring)
                                .w(relative(ratio)),
                        ),
                )
                .into_any_element(),
        )
    }

    // @Description: 操作栏：只保留导航与新建；下载/重命名/删除走右键菜单
    fn ftp_client_toolbar(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let connected = self.ftp_client_conn.is_some();
        let busy = self.ftp_client_busy;
        let selected_count = self.ftp_client_selected.len();

        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .child(self.ftp_action_button(
                "ftp-client-up",
                "上级",
                !connected || busy,
                |this, cx| this.ftp_client_go_up(cx),
                cx,
            ))
            .child(self.ftp_action_button(
                "ftp-client-refresh",
                "刷新",
                !connected || busy,
                |this, cx| this.ftp_client_refresh(cx),
                cx,
            ))
            .child(div().w(px(1.)).h(px(16.)).bg(theme.tokens.border))
            .child(self.ftp_action_button(
                "ftp-client-mkdir",
                "新建文件夹",
                !connected || busy,
                |this, cx| this.begin_ftp_mkdir(cx),
                cx,
            ))
            .child(self.ftp_action_button(
                "ftp-client-upload",
                "上传文件",
                !connected || busy,
                |this, cx| this.ftp_client_upload(false, cx),
                cx,
            ))
            .child(self.ftp_action_button(
                "ftp-client-upload-dir",
                "上传文件夹",
                !connected || busy,
                |this, cx| this.ftp_client_upload(true, cx),
                cx,
            ))
            .child(div().w(px(1.)).h(px(16.)).bg(theme.tokens.border))
            .child(self.ftp_action_button(
                "ftp-client-select-all",
                "全选",
                !connected || busy || self.ftp_client_entries.is_empty(),
                |this, cx| this.ftp_client_select_all(cx),
                cx,
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("右键可下载 / 重命名 / 删除"),
            );

        let bar = if selected_count > 0 {
            bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.ring)
                            .child(format!("已选 {selected_count} 项")),
                    )
                    .child(
                        Button::new("ftp-client-clear-sel", "清空选择")
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Sm)
                            .on_click({
                                let this = cx.entity();
                                move |_event, _window, cx| {
                                    this.update(cx, |this, cx| {
                                        this.ftp_client_clear_selection(cx)
                                    });
                                }
                            }),
                    ),
            )
        } else if connected {
            bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .text_ellipsis()
                            .child(format!("当前目录：{}", self.ftp_client_dir)),
                    ),
            )
        } else {
            bar
        };
        bar.into_any_element()
    }

    // @Description: 生成一个操作栏按钮
    fn ftp_action_button<F>(
        &self,
        id: &'static str,
        label: &'static str,
        disabled: bool,
        action: F,
        cx: &mut Context<Self>,
    ) -> Button
    where
        F: Fn(&mut Self, &mut Context<Self>) + 'static,
    {
        let this = cx.entity();
        Button::new(id, label)
            .variant(ButtonVariant::Ghost)
            .size(ButtonSize::Sm)
            .disabled(disabled)
            .on_click(move |_event, _window, cx| {
                this.update(cx, |this, cx| action(this, cx));
            })
    }

    // @Description: 名称输入栏（新建文件夹 / 重命名），无输入时为 None
    fn ftp_client_name_prompt(&self, cx: &mut Context<Self>, theme: &Theme) -> Option<AnyElement> {
        let (action, input) = self.ftp_client_name_input.clone()?;
        let hint = match action {
            FtpNameAction::Mkdir => "新建文件夹",
            FtpNameAction::Rename(_) => "重命名",
        };
        let this_ok = cx.entity();
        let this_cancel = cx.entity();

        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .rounded_md()
                .border_1()
                .border_color(theme.tokens.border)
                .bg(theme.tokens.card)
                .p_2()
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.tokens.muted_foreground)
                        .child(hint),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&input).size(InputSize::Sm).w_full()),
                )
                .child(
                    Button::new("ftp-client-name-ok", "确定")
                        .variant(ButtonVariant::Default)
                        .size(ButtonSize::Sm)
                        .on_click(move |_event, _window, cx| {
                            this_ok.update(cx, |this, cx| this.confirm_ftp_name_prompt(cx));
                        }),
                )
                .child(
                    Button::new("ftp-client-name-cancel", "取消")
                        .variant(ButtonVariant::Ghost)
                        .size(ButtonSize::Sm)
                        .on_click(move |_event, _window, cx| {
                            this_cancel.update(cx, |this, cx| this.cancel_ftp_name_prompt(cx));
                        }),
                )
                .into_any_element(),
        )
    }

    // @Description: 文件列表（表头 + 滚动区）
    fn ftp_client_list(&self, cx: &mut Context<Self>, theme: &Theme) -> AnyElement {
        let header = div()
            .flex()
            .flex_none()
            .h(px(28.))
            .px_3()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.background)
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("名称"),
            )
            .child(
                div()
                    .w(px(90.))
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("大小"),
            )
            .child(
                div()
                    .w(px(120.))
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child("修改时间"),
            );

        let connected = self.ftp_client_conn.is_some();
        let busy = self.ftp_client_busy;

        // 未连接 / 空目录：走静态提示，不建虚拟列表
        if !connected || self.ftp_client_entries.is_empty() {
            let hint = if !connected {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_5()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.tokens.foreground)
                            .child("未连接服务器"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.tokens.muted_foreground)
                            .child("填写地址与账号后点「连接」；也可先在上面启动本机 FTP 服务器，用 127.0.0.1 连自己验证共享目录。"),
                    )
                    .into_any_element()
            } else {
                div()
                    .p_4()
                    .text_xs()
                    .text_color(theme.tokens.muted_foreground)
                    .child(if busy { "加载中…" } else { "空目录" })
                    .into_any_element()
            };

            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .rounded_md()
                .border_1()
                .border_color(theme.tokens.border)
                .bg(theme.tokens.card)
                .overflow_hidden()
                .child(header)
                .child(hint)
                .into_any_element();
        }

        // 虚拟列表：只构建可见行 + overscan，滚出视口即释放
        let entries = self.ftp_client_entries.clone();
        let selected = std::rc::Rc::new(self.ftp_client_selected.clone());
        let dir = self.ftp_client_dir.clone();
        let this = cx.entity();
        let theme_for_rows = theme.clone();
        let dir_for_rows = dir.clone();

        let list = vlist_uniform(
            "ftp-client-vlist",
            entries.len(),
            px(ROW_H),
            move |visible, _window, app| {
                let theme = use_theme(app);
                let mut rows = Vec::with_capacity(visible.len());
                for index in visible {
                    let Some(entry) = entries.get(index) else {
                        continue;
                    };
                    rows.push(render_ftp_row(
                        index,
                        entry,
                        &dir_for_rows,
                        &selected,
                        &theme,
                        &this,
                    ));
                }
                let _ = &theme_for_rows;
                rows
            },
        )
        .track_scroll(&self.ftp_client_scroll)
        .overscan(6);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(theme.tokens.border)
            .bg(theme.tokens.card)
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .id("ftp-client-list-host")
                    .on_mouse_down(MouseButton::Right, {
                        let this = cx.entity();
                        move |event, _window, cx| {
                            let position = event.position;
                            this.update(cx, |this, cx| {
                                this.open_ftp_client_blank_menu(position, cx)
                            });
                        }
                    })
                    .child(list),
            )
            .into_any_element()
    }

    fn ftp_client_status_color(status: &str, connected: bool, theme: &Theme) -> Hsla {
        if status.contains("失败") || status.contains("不合法") || status.starts_with("请") {
            theme.tokens.destructive
        } else if connected {
            theme.tokens.ring
        } else {
            theme.tokens.muted_foreground
        }
    }

    // @Description: 打开列表项右键菜单
    pub(crate) fn open_ftp_client_menu(
        &mut self,
        position: Point<Pixels>,
        index: usize,
        mods: ClickModifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.ftp_client_entries.get(index).cloned() else {
            return;
        };
        // 右键未选中的条目时，先把它变成唯一选中项
        if !mods.is_plain() && !self.ftp_client_selected.contains(&entry.name) {
            self.prepare_single_selection(&entry.name, cx);
        } else {
            self.ftp_client_prepare_menu_target(&entry.name, cx);
        }
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::FtpClientEntry {
                index,
                name: entry.name,
                is_dir: entry.is_dir,
            },
        });
        cx.notify();
    }

    // @Description: 打开列表空白处右键菜单
    pub(crate) fn open_ftp_client_blank_menu(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = &self.context_menu
            && menu.position == position
        {
            return;
        }
        self.context_menu = Some(ContextMenuState {
            position,
            target: MenuTarget::FtpClientBlank,
        });
        cx.notify();
    }

    // @Description: 把单个条目设为唯一选中项
    fn prepare_single_selection(&mut self, name: &str, cx: &mut Context<Self>) {
        self.ftp_client_selected.clear();
        self.ftp_client_selected.insert(name.to_string());
        self.ftp_client_anchor = Some(name.to_string());
        cx.notify();
    }
}

// @Description: 渲染一行列表项（虚拟列表可见行调用）
fn render_ftp_row(
    index: usize,
    entry: &RemoteEntry,
    dir: &str,
    selected: &std::collections::HashSet<String>,
    theme: &Theme,
    this: &Entity<ToolboxApp>,
) -> AnyElement {
    let is_selected = selected.contains(&entry.name);
    let name = entry.name.clone();
    let name_for_menu = name.clone();
    let _ = dir;
    let this_select = this.clone();
    let this_activate = this.clone();
    let this_menu = this.clone();

    let size_text = if entry.is_dir {
        "—".to_string()
    } else {
        format_size(entry.size)
    };
    let is_dir = entry.is_dir;
    let modified = entry.modified.clone();

    div()
        .id(("ftp-row", index))
        .flex()
        .flex_none()
        .h(px(ROW_H))
        .w_full()
        .px_3()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .when(is_selected, |row| row.bg(theme.tokens.accent.opacity(0.4)))
        .hover(move |mut style| {
            if !is_selected {
                style.background = Some(theme.tokens.accent.opacity(0.2).into());
            }
            style
        })
        .on_mouse_down(MouseButton::Left, move |event, _window, cx| {
            // 双击进入目录
            if event.click_count >= 2 {
                let this = this_activate.clone();
                this.update(cx, |this, cx| this.ftp_client_activate(index, cx));
                return;
            }
            let mods = ClickModifiers {
                ctrl: event.modifiers.control,
                shift: event.modifiers.shift,
                cmd: event.modifiers.platform,
            };
            let name = name.clone();
            this_select.update(cx, |this, cx| {
                this.ftp_client_click_select(Some(&name), mods, cx)
            });
        })
        .on_mouse_down(MouseButton::Right, move |event, _window, cx| {
            let mods = ClickModifiers {
                ctrl: event.modifiers.control,
                shift: event.modifiers.shift,
                cmd: event.modifiers.platform,
            };
            let position = event.position;
            let this = this_menu.clone();
            this.update(cx, |this, cx| {
                this.open_ftp_client_menu(position, index, mods, cx)
            });
        })
        .child(
            div()
                .flex_1()
                .min_w(px(NAME_COL_MIN))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(if is_dir { "folder" } else { "file" })
                        .size(px(14.))
                        .color(if is_dir {
                            theme.tokens.ring
                        } else {
                            theme.tokens.muted_foreground
                        }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.tokens.foreground)
                        .text_ellipsis()
                        .child(name_for_menu),
                ),
        )
        .child(
            div()
                .w(px(90.))
                .flex_none()
                .text_xs()
                .text_color(theme.tokens.muted_foreground)
                .child(size_text),
        )
        .child(
            div()
                .w(px(120.))
                .flex_none()
                .text_xs()
                .text_color(theme.tokens.muted_foreground)
                .text_ellipsis()
                .child(modified),
        )
        .into_any_element()
    }

// @Description: 把字节数格式化为易读文本
fn format_size(bytes: u64) -> String {
    crate::ftp_client::format_bytes(bytes)
}
