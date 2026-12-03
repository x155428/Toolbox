//! 图标后台 Worker：固定线程数、COM 初始化、高低优先级任务队列。

#![cfg(windows)]

use std::sync::{Arc, Mutex};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use gpui::RenderImage;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

pub(crate) struct IconTask {
    pub path: String,
    pub result_tx: Sender<Option<Arc<RenderImage>>>,
}

#[derive(Clone)]
pub(crate) struct IconWorkers {
    high_tx: Sender<IconTask>,
    low_tx: Sender<IconTask>,
}

impl IconWorkers {
    pub(crate) fn new(worker_count: usize) -> Self {
        let worker_count = worker_count.max(1);
        let (high_tx, high_rx) = mpsc::channel::<IconTask>();
        let (low_tx, low_rx) = mpsc::channel::<IconTask>();
        let high_rx = Arc::new(Mutex::new(high_rx));
        let low_rx = Arc::new(Mutex::new(low_rx));
        for _ in 0..worker_count {
            let high_rx = high_rx.clone();
            let low_rx = low_rx.clone();
            thread::spawn(move || worker_loop(high_rx, low_rx));
        }
        Self { high_tx, low_tx }
    }

    pub(crate) fn submit(&self, path: String, high_priority: bool, result_tx: Sender<Option<Arc<RenderImage>>>) {
        let task = IconTask { path, result_tx };
        let target = if high_priority { &self.high_tx } else { &self.low_tx };
        let _ = target.send(task);
    }
}

fn worker_loop(high_rx: Arc<Mutex<Receiver<IconTask>>>, low_rx: Arc<Mutex<Receiver<IconTask>>>) {
    // Worker 线程生命周期与进程一致，进程退出时由系统回收 COM apartment。
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };

    loop {
        let high = high_rx.lock().ok().and_then(|rx| rx.try_recv().ok());
        let task = match high {
            Some(task) => task,
            None => {
                // 阻塞等待代替 4ms 轮询：空闲时线程真正休眠，不再持续唤醒。
                let low = low_rx
                    .lock()
                    .ok()
                    .and_then(|rx| rx.recv_timeout(Duration::from_millis(100)).ok());
                match low {
                    Some(task) => task,
                    None => continue,
                }
            }
        };
        let result = crate::icon_extractor::extract_render_image(&task.path);
        let _ = task.result_tx.send(result);
    }
}
