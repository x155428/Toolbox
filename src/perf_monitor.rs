//! 高性能系统性能采集：独立后台线程按固定间隔采样 CPU 与内存占用。
//!
//! 只调用两个轻量系统接口（`GetSystemTimes` / `GlobalMemoryStatusEx`），
//! 单次采样开销在微秒级，1 秒一次不会对主线程与 UI 帧率产生影响。
//! 采样结果存放在共享内存中，UI 侧按版本号拉取，避免线程间阻塞。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

/// 采样间隔
const SAMPLE_INTERVAL: Duration = Duration::from_millis(1000);

/// 一次采样结果（百分比，0 ~ 100）
#[derive(Clone, Copy, Debug, Default)]
pub struct PerfSample {
    pub cpu: f32,
    pub mem: f32,
}

/// 性能采集器：持有后台线程的停止标志与最新采样值。
pub struct PerfMonitor {
    running: Arc<AtomicBool>,
    sample: Arc<Mutex<PerfSample>>,
    revision: Arc<AtomicU64>,
}

impl PerfMonitor {
    /// 启动采集线程。
    pub fn start() -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let sample = Arc::new(Mutex::new(PerfSample::default()));
        let revision = Arc::new(AtomicU64::new(0));

        let thread_running = running.clone();
        let thread_sample = sample.clone();
        let thread_revision = revision.clone();
        let _ = std::thread::Builder::new()
            .name("perf-monitor".into())
            .spawn(move || run(thread_running, thread_sample, thread_revision));

        Self {
            running,
            sample,
            revision,
        }
    }

    /// 通知采集线程退出（最多等待一个采样间隔）。
    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }

    /// 读取最新采样值与版本号；版本号未变化说明没有新数据。
    pub fn latest(&self) -> (PerfSample, u64) {
        let sample = *self.sample.lock().unwrap_or_else(|e| e.into_inner());
        (sample, self.revision.load(Ordering::Relaxed))
    }
}

impl Drop for PerfMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(running: Arc<AtomicBool>, sample: Arc<Mutex<PerfSample>>, revision: Arc<AtomicU64>) {
    // CPU 使用率需要两次采样的差值，先建立基准
    let mut prev = system_times();
    loop {
        std::thread::sleep(SAMPLE_INTERVAL);
        if !running.load(Ordering::Relaxed) {
            break;
        }
        let current = system_times();
        let cpu = match (prev, current) {
            (Some((prev_idle, prev_kernel, prev_user)), Some((idle, kernel, user))) => {
                // kernel 时间已包含 idle，故总时间 = kernel + user
                let idle_delta = idle.saturating_sub(prev_idle);
                let total_delta = kernel.saturating_sub(prev_kernel) + user.saturating_sub(prev_user);
                if total_delta == 0 {
                    0.0
                } else {
                    ((total_delta - idle_delta) as f32 / total_delta as f32 * 100.0)
                        .clamp(0.0, 100.0)
                }
            }
            _ => 0.0,
        };
        prev = current;

        let mem = memory_load().unwrap_or(0.0);
        *sample.lock().unwrap_or_else(|e| e.into_inner()) = PerfSample { cpu, mem };
        revision.fetch_add(1, Ordering::Relaxed);
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

fn system_times() -> Option<(u64, u64, u64)> {
    unsafe {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()?;
        Some((
            filetime_to_u64(idle),
            filetime_to_u64(kernel),
            filetime_to_u64(user),
        ))
    }
}

fn memory_load() -> Option<f32> {
    unsafe {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        GlobalMemoryStatusEx(&mut status).ok()?;
        Some(status.dwMemoryLoad as f32)
    }
}
