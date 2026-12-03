//! 内存整理：用 Windows 公开 API 压缩各进程的工作集，缓解物理内存占用。
//!
//! 只调用安全、可逆的系统接口：
//! - `EmptyWorkingSet`：把进程工作集中可换出的页面换出（脏页写 pagefile，
//!   只读代码页直接从镜像重新加载），不修改任何进程数据；
//! - `HeapCompact`：合并当前进程默认堆中的空闲块，降低自身堆碎片；
//! - `IsProcessCritical`：跳过系统关键进程，避免系统级卡顿。
//!
//! 不使用 `NtSetSystemInformation` 清空 standby list 之类的未文档化接口——
//! 那类操作会破坏系统缓存、影响其它程序，不属于「安全整理」。
//!
//! 遍历数百个进程并逐个调用系统接口耗时可达数百毫秒，因此整轮整理放在
//! GPUI 后台执行器（独立线程）运行，完成后回主线程更新托盘提示、状态栏与日志。

use std::mem::size_of;

use gpui::*;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapCompact};
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, IsProcessCritical, OpenProcess,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_VM_READ,
};
use windows::core::BOOL;

/// 托盘默认提示文字（与 `setup_tray` 保持一致）。
pub(crate) const DEFAULT_TOOLTIP: &str = "GPUI Toolbox";
/// 系统空闲/System 进程，不能也不需要整理。
const PID_IDLE: u32 = 0;
const PID_SYSTEM: u32 = 4;

/// 整理任务状态：同一时间只允许一轮，避免托盘重复点击叠加。
#[derive(Default)]
struct TrimState {
    running: bool,
}

impl Global for TrimState {}

/// 一轮整理的统计结果。
#[derive(Default)]
struct TrimReport {
    /// 成功清理工作集的进程数。
    trimmed: usize,
    /// 打不开或属于关键进程而跳过的进程数。
    skipped: usize,
    /// 本进程工作集前后差值（字节），其它进程无法可靠统计。
    self_freed: u64,
}

impl TrimReport {
    fn message(&self) -> String {
        let freed_mb = self.self_freed as f64 / (1024.0 * 1024.0);
        if self.trimmed == 0 {
            "内存整理完成：没有可整理的进程".to_string()
        } else if self.self_freed > 0 {
            format!(
                "内存整理完成：整理 {} 个进程，本程序释放 {freed_mb:.1} MB",
                self.trimmed
            )
        } else {
            format!("内存整理完成：整理 {} 个进程", self.trimmed)
        }
    }
}

/// 托盘菜单入口：在后台线程执行整理，不阻塞 UI。
pub(crate) fn trim_in_background(cx: &mut App) {
    if cx.try_global::<TrimState>().is_none() {
        cx.set_global(TrimState::default());
    }
    if cx.global::<TrimState>().running {
        return;
    }
    cx.global_mut::<TrimState>().running = true;
    cx.set_tray_tooltip("内存整理中…");
    crate::logging::info("memory", "开始内存整理");

    // background_spawn 把阻塞式的系统调用放到后台执行器线程池执行，
    // UI 线程只等待结果，不会卡住托盘菜单与窗口重绘。
    let task = cx.background_spawn(async move { trim_system() });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let report = task.await;
        let message = report.message();
        let skipped = report.skipped;
        let _ = cx.update(|cx| {
            cx.global_mut::<TrimState>().running = false;
            // 结果用系统通知展示：主窗口关闭、只留托盘时用户也能看到。
            if let Err(e) = cx.show_notification("内存整理", &message) {
                crate::logging::warn("memory", format!("系统通知发送失败：{e}"));
            }
            crate::logging::info("memory", format!("{message}（跳过 {skipped} 个进程）"));
            // 通知已承载结果，托盘提示恢复默认，避免一直停在「整理中」。
            cx.set_tray_tooltip(DEFAULT_TOOLTIP);
            // 主窗口若开着，同时把结果显示在左栏状态文字上。
            let main_handle = cx
                .try_global::<crate::MainWindow>()
                .map(|main| main.0.clone());
            if let Some(handle) = main_handle {
                let message = message.clone();
                let _ = handle.update(cx, |app, _window, cx| {
                    app.set_status_left(message, cx);
                });
            }
        });
    })
    .detach();
}

/// 同步执行一轮内存整理（只在后台线程调用）。
fn trim_system() -> TrimReport {
    let mut report = TrimReport::default();
    let current_pid = unsafe { GetCurrentProcessId() };

    // 自身进程：可精确统计整理前后的工作集差值。
    report.self_freed = trim_current_process();

    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return report;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_err() {
        let _ = unsafe { CloseHandle(snapshot) };
        return report;
    }
    loop {
        let pid = entry.th32ProcessID;
        if pid != PID_IDLE && pid != PID_SYSTEM && pid != current_pid {
            if trim_process(pid) {
                report.trimmed += 1;
            } else {
                report.skipped += 1;
            }
        }
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
            break;
        }
    }
    let _ = unsafe { CloseHandle(snapshot) };
    report
}

/// 清理单个进程的工作集；返回是否成功执行。
///
/// 优先申请「读统计 + 调工作集」的完整权限，失败再退化为最小权限：
/// 后者无法读取内存统计，但仍可清理工作集。打不开的进程（系统保护、
/// 其它用户会话等）直接跳过，不影响整理继续。
fn trim_process(pid: u32) -> bool {
    let full_access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_SET_QUOTA;
    let handle = unsafe { OpenProcess(full_access, false, pid) }.or_else(|_| unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
            false,
            pid,
        )
    });
    let Ok(handle) = handle else { return false };

    // 关键进程（csrss / wininit 等）清理后可能造成系统级卡顿，稳妥起见跳过。
    let critical = is_critical_process(handle);
    let trimmed = !critical && unsafe { EmptyWorkingSet(handle) }.is_ok();
    let _ = unsafe { CloseHandle(handle) };
    trimmed
}

fn is_critical_process(handle: HANDLE) -> bool {
    let mut critical = BOOL(0);
    unsafe { IsProcessCritical(handle, &mut critical) }.is_ok() && critical.as_bool()
}

/// 整理当前进程：先合并默认堆空闲块，再回收工作集，返回释放的字节数。
fn trim_current_process() -> u64 {
    let process = unsafe { GetCurrentProcess() };
    let before = working_set(process).unwrap_or(0);
    if let Ok(heap) = unsafe { GetProcessHeap() } {
        // HEAP_NO_SERIALIZE = 0：正常加锁，兼容多线程运行。
        unsafe { HeapCompact(heap, HEAP_FLAGS(0)) };
    }
    let _ = unsafe { EmptyWorkingSet(process) };
    let after = working_set(process).unwrap_or(before);
    before.saturating_sub(after)
}

/// 读取进程当前工作集大小（字节）。
fn working_set(handle: HANDLE) -> Option<u64> {
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    unsafe { GetProcessMemoryInfo(handle, &mut counters, counters.cb) }.ok()?;
    Some(counters.WorkingSetSize as u64)
}
