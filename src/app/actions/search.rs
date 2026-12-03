use std::thread;

#[cfg(not(windows))]
use std::process::Command;

#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR};
#[cfg(windows)]
use windows::Win32::UI::Shell::ShellExecuteW;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use gpui::{AppContext, AsyncApp, Context, WeakEntity, Window};

use crate::app::*;

impl ToolboxApp {
    // @Description: 统一搜索栏输入处理：/m 菜单、/f 文件、/c 命令，默认按菜单搜索
    pub(crate) fn apply_search(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.query == value {
            return;
        }
        self.query = value.to_string();
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_selected = 0;
        self.search_scroll_handle.scroll_to_item(0);

        // 输入被清空时立即收起下拉框并让搜索框失焦
        if value.trim().is_empty() {
            self.clear_search(cx);
            return;
        }

        let (command, payload) = parse_search_command(value);
        match command {
            "f" => self.run_file_search(&payload, cx),
            "c" => self.set_command_preview(&payload),
            _ => self.run_menu_search(&payload),
        }
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 搜索框重新获得焦点时，若已有结果则恢复下拉框
    pub(crate) fn open_search_results(&mut self, cx: &mut Context<Self>) {
        if self.query.trim().is_empty() || self.search_results.is_empty() {
            return;
        }
        self.search_overlay_open = true;
        cx.notify();
    }

    pub(crate) fn set_search_focused(&mut self, focused: bool, cx: &mut Context<Self>) {
        if self.search_focused == focused {
            return;
        }
        self.search_focused = focused;
        cx.notify();
    }

    // @Description: 点击非搜索区域时退出搜索模式
    pub(crate) fn clear_search_if_active(&mut self, cx: &mut Context<Self>) {
        if !self.search_focused && self.query.is_empty() && !self.search_overlay_open {
            return;
        }
        self.clear_search(cx);
    }

    // @Description: 清空统一搜索栏、收起结果并让输入框失焦
    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.query.clear();
        self.menu_query.clear();
        self.search_results.clear();
        self.search_status = "输入 /m 菜单、/f 文件、/c 命令".into();
        self.search_overlay_open = false;
        self.search_focused = false;
        self.search_selected = 0;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.status_left = self.search_status.clone();

        let state = self.global_search.clone();
        let handle = self.window_handle;
        let _ = cx.update_window(handle, |_, window, app| {
            // 延迟到当前 InputState 更新结束，避免 onChange 中重入同一个 Entity。
            window.defer(app, move |window, cx| {
                state.update(cx, |state, cx| state.set_value("", window, cx));
                window.blur(cx);
            });
        });

        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 有 Window 可用时立即清空并失焦，避免光标/聚焦特效延迟一帧
    pub(crate) fn clear_search_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search(cx);
        let state = self.global_search.clone();
        state.update(cx, |state, cx| state.set_value("", window, cx));
        window.blur(cx);
    }

    pub(crate) fn move_search_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.search_results.is_empty() {
            return;
        }
        let len = self.search_results.len() as isize;
        let next = (self.search_selected as isize + delta).rem_euclid(len) as usize;
        if next != self.search_selected {
            self.search_selected = next;
            self.search_scroll_handle.scroll_to_item(next);
            cx.notify();
        }
    }

    // @Description: 回车提交：优先提交当前高亮结果，否则按命令模式处理
    pub(crate) fn commit_search(&mut self, cx: &mut Context<Self>) {
        if !self.search_results.is_empty() {
            let index = self.search_selected.min(self.search_results.len() - 1);
            self.activate_search_result(index, cx);
            return;
        }
        let (command, payload) = parse_search_command(&self.query);
        if command == "c" {
            self.run_command_search(&payload, cx);
        }
        let status_left = self.status_left.clone();
        let search_status = self.search_status.clone();
        self.clear_search(cx);
        self.status_left = status_left;
        self.search_status = search_status;
        self.refresh_status_bar(cx);
        cx.notify();
    }

    fn set_command_preview(&mut self, command: &str) {
        let command = command.trim();
        self.menu_query.clear();
        if command.is_empty() {
            self.search_results.clear();
            self.search_status = "命令执行：输入命令后按回车".into();
            self.search_overlay_open = false;
        } else {
            self.search_results = vec![SearchResult::Command {
                text: format!("按回车执行：{command}"),
            }];
            self.search_status = "命令执行：按回车提交".into();
            self.search_overlay_open = true;
        }
        self.status_left = self.search_status.clone();
    }

    // @Description: 菜单搜索，复用当前目录树的匹配逻辑
    fn run_menu_search(&mut self, keyword: &str) {
        self.menu_query = keyword.to_string();
        self.search_overlay_open = !keyword.trim().is_empty();
        let needle = keyword.trim().to_ascii_lowercase();
        let mut results = Vec::new();
        if !needle.is_empty() {
            collect_menu_matches(&self.tree_items, &needle, &mut Vec::new(), &mut results);
        }
        self.search_results = results
            .into_iter()
            .map(|(id, label, path)| SearchResult::Menu { id, label, path })
            .collect();
        self.search_status = if needle.is_empty() {
            "菜单搜索：输入关键字".into()
        } else {
            format!("菜单搜索：{} 条结果", self.search_results.len()).into()
        };
        self.status_left = self.search_status.clone();
    }

    // @Description: 文件搜索，后台线程调用 Everything SDK，不阻塞 UI
    fn run_file_search(&mut self, keyword: &str, cx: &mut Context<Self>) {
        let needle = keyword.trim().to_string();
        self.menu_query.clear();
        self.search_overlay_open = true;
        self.search_results.clear();
        if needle.is_empty() {
            self.search_status = "文件搜索：输入关键字".into();
            self.status_left = self.search_status.clone();
            return;
        }

        let Some(client) = self.everything_client.clone() else {
            self.search_status = "Everything 未加载，请在配置页设置 Everything64.dll 路径".into();
            self.status_left = self.search_status.clone();
            return;
        };

        let generation = self.search_generation;
        let limit = self.everything_max_results as u32;
        self.search_status = "文件搜索中…".into();
        self.status_left = self.search_status.clone();

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_spawn(async move { client.search(&needle, limit) })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.on_file_search_done(generation, result, cx);
                });
            }
        })
        .detach();
    }

    fn on_file_search_done(
        &mut self,
        generation: u64,
        result: Result<Vec<crate::everything::EverythingResult>, String>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.search_generation {
            return;
        }
        match result {
            Ok(items) => {
                self.search_selected = 0;
                self.search_scroll_handle.scroll_to_item(0);
                self.search_results = items
                    .into_iter()
                    .map(|item| SearchResult::File {
                        name: item.name,
                        path: item.path,
                        is_dir: item.is_dir,
                    })
                    .collect();
                self.search_status = format!("文件搜索：{} 条结果", self.search_results.len()).into();
            }
            Err(e) => {
                self.search_results.clear();
                self.search_status = format!("Everything 查询失败：{e}").into();
                logging::warn("everything", format!("search failed: {e}"));
            }
        }
        self.status_left = self.search_status.clone();
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 命令执行：解析命令后在新线程启动，不等待执行结果
    fn run_command_search(&mut self, command: &str, _cx: &mut Context<Self>) {
        let command = command.trim().to_string();
        if command.is_empty() {
            self.search_results.clear();
            self.search_status = "命令执行：输入命令".into();
            self.status_left = self.search_status.clone();
            return;
        }

        let parts = split_command_line(&command);
        if parts.is_empty() {
            self.search_results.clear();
            self.search_status = "命令执行：解析失败".into();
            self.status_left = self.search_status.clone();
            return;
        }

        self.search_results = vec![SearchResult::Command {
            text: format!("已执行命令：{command}"),
        }];
        self.search_status = "命令已按 Win+R 方式启动".into();
        self.status_left = self.search_status.clone();
        self.search_overlay_open = true;

        thread::spawn(move || match shell_execute_open(&command) {
            Ok(()) => logging::info("command", format!("shell executed: {command}")),
            Err(e) => logging::warn("command", format!("shell execute failed: {command}: {e}")),
        });
    }

    // @Description: 点击或回车选中搜索结果
    pub(crate) fn activate_search_result(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(result) = self.search_results.get(index).cloned() else {
            return;
        };
        match result {
            SearchResult::Menu { id, label, .. } => {
                self.selected = Some(id);
                self.status_left = format!("已选择：{label}").into();
                self.center_view = CenterView::Resources;
                self.refresh_resources(cx);
            }
            SearchResult::File { path, is_dir, .. } => {
                let rtype = if is_dir { "folder" } else { "file" };
                self.open_resource_by_data(rtype, Some(path.as_str()), None, None, None, cx);
            }
            SearchResult::Command { .. } => {
                let (_, payload) = parse_search_command(&self.query);
                self.run_command_search(&payload, cx);
            }
        }
        let status_left = self.status_left.clone();
        let search_status = self.search_status.clone();
        self.clear_search(cx);
        self.status_left = status_left;
        self.search_status = search_status;
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 设置 Everything 路径，仅保存，点击重新加载后生效
    pub(crate) fn set_everything_path(&mut self, value: &str, cx: &mut Context<Self>) {
        self.everything_path = value.to_string();
        let _ = settings_repo::set_setting(&self.db, "everything_path", value);
        self.search_status = "路径已保存，点击重新加载生效".into();
        self.status_left = self.search_status.clone();
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 设置 Everything 最大返回结果数
    pub(crate) fn set_everything_max_results(&mut self, value: &str, cx: &mut Context<Self>) {
        let parsed = value
            .trim()
            .parse::<usize>()
            .unwrap_or(100)
            .clamp(1, 1000);
        self.everything_max_results = parsed;
        let _ = settings_repo::set_setting(
            &self.db,
            "everything_max_results",
            &parsed.to_string(),
        );
        self.search_status = format!("最大返回结果数：{parsed}").into();
        self.status_left = self.search_status.clone();
        self.refresh_status_bar(cx);
        cx.notify();
    }

    // @Description: 重新加载 Everything64.dll
    pub(crate) fn reload_everything(&mut self, cx: &mut Context<Self>) {
        match crate::everything::EverythingClient::load(&self.everything_path) {
            Ok(client) => {
                self.everything_client = Some(client);
                self.search_status = "Everything64.dll 已加载".into();
                logging::info("everything", "Everything64.dll reloaded");
            }
            Err(e) => {
                self.everything_client = None;
                self.search_status = format!("Everything64.dll 未加载：{e}").into();
                logging::warn("everything", format!("reload failed: {e}"));
            }
        }
        self.status_left = self.search_status.clone();
        self.refresh_status_bar(cx);
        cx.notify();
    }
}

/// 按 Win+R 的方式交给 Windows Shell 执行：支持程序名、路径、URL、文件关联。
#[cfg(windows)]
pub(crate) fn shell_execute_open(command: &str) -> Result<(), String> {
    let parts = split_command_line(command);
    let first = parts.first().ok_or_else(|| "命令为空".to_string())?;

    let (file, parameters) = if is_shell_builtin(first) {
        // dir / echo / start 等 cmd 内建命令没有独立 exe，交给 cmd /c。
        ("cmd".to_string(), format!("/c {}", command.trim()))
    } else {
        (
            first.clone(),
            parts[1..]
                .iter()
                .map(|arg| quote_command_argument(arg))
                .collect::<Vec<_>>()
                .join(" "),
        )
    };

    let operation = HSTRING::from("open");
    let file_wide = HSTRING::from(&file);
    let params_wide = HSTRING::from(parameters);
    // 避免子进程继承本程序 CWD 而锁住程序目录
    let dir_buf = crate::paths::launch_directory(&file);
    let dir_wide = HSTRING::from(dir_buf.to_string_lossy().as_ref());

    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::from_raw(operation.as_ptr()),
            PCWSTR::from_raw(file_wide.as_ptr()),
            PCWSTR::from_raw(params_wide.as_ptr()),
            PCWSTR::from_raw(dir_wide.as_ptr()),
            SW_SHOWNORMAL,
        )
    };

    let code = result.0 as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(shell_execute_error(code))
    }
}

#[cfg(not(windows))]
pub(crate) fn shell_execute_open(command: &str) -> Result<(), String> {
    let parts = split_command_line(command);
    let first = parts.first().ok_or_else(|| "命令为空".to_string())?;
    let mut process = Command::new(first);
    process.args(&parts[1..]);
    process
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("启动失败：{e}"))
}

fn quote_command_argument(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains(char::is_whitespace) && !arg.contains('"') {
        arg.to_string()
    } else {
        format!("\"{}\"", arg.replace('"', "\\\""))
    }
}

#[cfg(windows)]
fn shell_execute_error(code: isize) -> String {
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
        _ => format!("ShellExecute 失败，错误码 {code}"),
    }
}

fn parse_search_command(input: &str) -> (&str, String) {
    let trimmed = input.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim().to_string();
    match head.to_ascii_lowercase().as_str() {
        "/m" => ("m", rest),
        "/f" => ("f", rest),
        "/c" => ("c", rest),
        _ => ("m", trimmed.to_string()),
    }
}

fn collect_menu_matches(
    items: &[TreeItem],
    needle: &str,
    parents: &mut Vec<String>,
    out: &mut Vec<(String, String, String)>,
) {
    for item in items {
        parents.push(item.label.clone());
        if item.label.to_ascii_lowercase().contains(needle) {
            out.push((item.id.clone(), item.label.clone(), parents.join(" > ")));
        }
        collect_menu_matches(&item.children, needle, parents, out);
        parents.pop();
    }
}

fn split_command_line(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if chars.peek() == Some(&'"') {
                    current.push('"');
                    chars.next();
                } else {
                    current.push('\\');
                }
            }
            '"' => in_quotes = !in_quotes,
            ch if ch.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            ch => current.push(ch),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn is_shell_builtin(command: &str) -> bool {
    matches!(
        command.to_ascii_lowercase().as_str(),
        "dir" | "echo" | "cd" | "cls" | "copy" | "del" | "move" | "md" | "mkdir" | "rd"
            | "rmdir" | "set" | "start" | "type" | "where"
    )
}

#[cfg(test)]
mod tests {
    use super::{parse_search_command, quote_command_argument, split_command_line};

    #[test]
    fn parses_search_commands() {
        assert_eq!(parse_search_command("/m GeekDesk"), ("m", "GeekDesk".into()));
        assert_eq!(parse_search_command("/f readme"), ("f", "readme".into()));
        assert_eq!(parse_search_command("/c whoami"), ("c", "whoami".into()));
        assert_eq!(parse_search_command("GeekDesk"), ("m", "GeekDesk".into()));
    }

    #[test]
    fn quotes_command_arguments_with_spaces() {
        assert_eq!(quote_command_argument("plain"), "plain");
        assert_eq!(
            quote_command_argument(r"C:\Program Files\app.exe"),
            r#""C:\Program Files\app.exe""#
        );
    }

    #[test]
    fn splits_quoted_command_line() {
        assert_eq!(
            split_command_line(r#"app "C:\Program Files\a.exe" /flag"#),
            vec!["app", r"C:\Program Files\a.exe", "/flag"]
        );
    }
}
