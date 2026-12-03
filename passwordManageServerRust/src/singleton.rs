//! 单例守护。
//!
//! 用命名互斥体（`Global\...`）确保同一时间只有一个实例在跑：
//! - 桌面模式第二次启动：通过本地回环端口通知已在运行的实例把窗口显示出来，然后自己退出；
//! - `-headless` 模式第二次启动：直接提示已被占用并退出，避免误以为起了两个服务。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;

/// 应用唯一标识，用于互斥体名。
pub const APP_ID: &str = "xyrTools.passwordManageServer";

/// 激活通知端口范围（固定端口，避开业务端口）。
const ACTIVATE_PORT_BASE: u16 = 48700;
const ACTIVATE_PORT_COUNT: u16 = 10;

fn activation_ports() -> impl Iterator<Item = u16> {
    ACTIVATE_PORT_BASE..ACTIVATE_PORT_BASE + ACTIVATE_PORT_COUNT
}

/// 收到「第二个实例请求激活」时执行的钩子。
type ActivateHook = Box<dyn Fn() + Send + 'static>;

fn hook_slot() -> &'static Mutex<Option<ActivateHook>> {
    static SLOT: OnceLock<Mutex<Option<ActivateHook>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// 「需要唤回窗口」的跨线程标志。
///
/// gpui 的 `AsyncApp` 不是 `Send`，监听线程无法直接操作 UI，
/// 因此这里只置一个原子标志，由 GUI 线程的定时器取走并显示窗口。
fn activate_requested() -> &'static AtomicBool {
    static FLAG: AtomicBool = AtomicBool::new(false);
    &FLAG
}

/// 监听线程调用：标记「需要唤回窗口」。
pub fn request_activate() {
    activate_requested().store(true, Ordering::SeqCst);
}

/// GUI 线程调用：若存在待处理的唤回请求则取走并返回 true。
pub fn take_activate_request() -> bool {
    activate_requested().swap(false, Ordering::SeqCst)
}

/// 实际监听到的端口（第二个实例据此回连）。
fn bound_port() -> &'static AtomicU16 {
    static PORT: AtomicU16 = AtomicU16::new(0);
    &PORT
}

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(attrs: *mut std::ffi::c_void, initial: i32, name: *const u16) -> isize;
        fn CloseHandle(handle: isize) -> i32;
        fn GetLastError() -> u32;
    }

    const ERROR_ALREADY_EXISTS: u32 = 183;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    /// Ok(Some(handle)) 表示拿到锁；Ok(None) 表示已有实例；Err 表示互斥体无法创建。
    ///
    /// 普通用户进程未必能在 `Global\` 命名空间创建对象，失败时回退 `Local\`（当前会话），
    /// 避免权限问题让单例被静默跳过。
    pub fn create_mutex(name: &str) -> std::result::Result<Option<isize>, u32> {
        let mut last_error = 0;
        for prefix in ["Global", "Local"] {
            let wide_name = wide(&format!("{}\\{}", prefix, name));
            unsafe {
                let handle = CreateMutexW(std::ptr::null_mut(), 1, wide_name.as_ptr());
                if handle == 0 {
                    last_error = GetLastError();
                    continue;
                }
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    CloseHandle(handle);
                    return Ok(None);
                }
                return Ok(Some(handle));
            }
        }
        Err(last_error)
    }

    pub fn close_mutex(handle: isize) {
        if handle != 0 {
            unsafe {
                CloseHandle(handle);
            }
        }
    }
}

/// 单例守卫；drop 时释放互斥体并停止通知线程。
pub struct InstanceGuard {
    #[cfg(windows)]
    handle: isize,
    shutdown: Arc<AtomicBool>,
    activate_addr: Option<String>,
}

impl InstanceGuard {
    /// 尝试独占运行权。`listen_activation` 为真时同时启动激活通知监听（桌面模式）。
    pub fn acquire(listen_activation: bool) -> Result<Option<Self>> {
        #[cfg(windows)]
        let handle = match win::create_mutex(APP_ID)
            .map_err(|code| anyhow::anyhow!("创建单例互斥体失败（Windows 错误码 {}）", code))?
        {
            Some(h) => h,
            None => return Ok(None),
        };
        #[cfg(not(windows))]
        let handle = ();

        let shutdown = Arc::new(AtomicBool::new(false));
        let activate_addr = if listen_activation {
            start_activation_listener(shutdown.clone())
        } else {
            None
        };

        Ok(Some(Self {
            #[cfg(windows)]
            handle,
            #[cfg(not(windows))]
            _handle: handle,
            shutdown,
            activate_addr,
        }))
    }

    /// 注册「另一个实例请求激活」的回调；回调在监听线程里执行，需自行切回 UI 线程。
    pub fn on_activate<F>(&self, callback: F)
    where
        F: Fn() + Send + 'static,
    {
        if self.activate_addr.is_none() {
            return;
        }
        if let Ok(mut slot) = hook_slot().lock() {
            *slot = Some(Box::new(callback));
        }
    }

    /// 把守卫转移到进程生命周期：互斥体应由 Windows 在进程退出时自动关闭。
    ///
    /// gpui 的 `Application::run` 接收 `FnOnce`，启动回调返回后闭包捕获的值会被立即丢弃；
    /// 因此守卫不能在 GUI 回调里持有，必须在 `main` 中显式留在进程生命周期内。
    pub fn keep_for_process_lifetime(self) {
        std::mem::forget(self);
    }

    /// 第二个实例调用：通知已在运行的实例显示窗口。返回是否通知成功。
    pub fn notify_existing() -> bool {
        for port in activation_ports() {
            let addr = SocketAddr::from(([127, 0, 0, 1], port));
            // 没有实例监听时不能被回环连接拖住（防火墙可能直接丢包而不是拒绝）。
            let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) else {
                continue;
            };
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            if stream.write_all(b"activate").is_ok() {
                return true;
            }
        }
        false
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        bound_port().store(0, Ordering::SeqCst);
        #[cfg(windows)]
        win::close_mutex(self.handle);
    }
}

fn start_activation_listener(shutdown: Arc<AtomicBool>) -> Option<String> {
    for port in activation_ports() {
        let addr = format!("127.0.0.1:{}", port);
        let Ok(listener) = TcpListener::bind(&addr) else {
            continue;
        };
        let _ = listener.set_nonblocking(true);
        bound_port().store(port, Ordering::SeqCst);

        std::thread::Builder::new()
            .name("singleton-activate".into())
            .spawn(move || {
                while !shutdown.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let mut buf = [0u8; 16];
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                            if let Ok(n) = stream.read(&mut buf) {
                                if n >= 8 && &buf[..8] == b"activate" {
                                    if let Ok(slot) = hook_slot().lock() {
                                        if let Some(cb) = slot.as_ref() {
                                            cb();
                                        }
                                    }
                                }
                            }
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(120));
                        }
                        Err(_) => break,
                    }
                }
            })
            .ok();

        return Some(addr);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_ports_are_stable_and_local() {
        let ports: Vec<u16> = activation_ports().collect();
        assert_eq!(ports.len(), 10);
        assert_eq!(ports[0], 48700);
        assert_eq!(*ports.last().unwrap(), 48709);
    }

    #[test]
    fn activate_request_is_consumed_once() {
        // 取走一次后必须复位，避免每次都重复弹窗
        request_activate();
        assert!(take_activate_request());
        assert!(!take_activate_request());
    }

    #[test]
    fn second_acquire_is_rejected_while_first_held() {
        // 同一进程内第二次 acquire 也必须失败（模拟重复双击启动）
        let first = InstanceGuard::acquire(false).expect("首次应成功");
        assert!(first.is_some(), "首次应拿到单例锁");
        let second = InstanceGuard::acquire(false).expect("调用本身不应报错");
        assert!(second.is_none(), "已持有锁时第二次必须被拒绝");
        drop(first);
        // 释放后应能重新获取
        let third = InstanceGuard::acquire(false).expect("释放后应能再次获取");
        assert!(third.is_some());
    }
}
