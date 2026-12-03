//! FTP 客户端：可视化浏览 / 上传 / 下载 / 改名 / 删除。
//!
//! 与 `file_server` 的服务端实现互为对照，这里只做客户端一侧：
//! - **阻塞式**实现，配合界面层的 `background_spawn` 使用（每次操作提交到后台线程），
//!   因此不需要在这里维护 Tokio 运行时，也不会阻塞 UI；
//! - 复用服务端同样的被动模式（PASV / EPSV）思路，另外支持 PORT 主动模式；
//! - 每次操作都新建一次连接（登录 → 执行 → 退出），避免长连接在界面空闲时被服务端超时断开，
//!   也让「连接失败」这类错误能直接、及时地反馈给用户。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

/// 连接与读写超时。
const IO_TIMEOUT: Duration = Duration::from_secs(15);
/// 单条响应行最大长度，防止异常服务端撑爆内存。
const MAX_LINE: u64 = 64 * 1024;
/// 单次 LIST 允许接收的最大条目数。
///
/// 极端目录（如把整个盘符共享出来）可能返回几十万条，`Vec<RemoteEntry>`
/// 会吃掉大量内存；超过上限时截断并标记，由界面提示用户。
pub(crate) const MAX_LIST_ENTRIES: usize = 200_000;
/// 递归操作的最大深度，防止异常服务端结构导致无限下钻。
pub(crate) const MAX_RECURSION_DEPTH: usize = 32;
/// 一次递归操作最多处理的文件数，超过即中止并报错。
pub(crate) const MAX_BATCH_FILES: usize = 5_000;

/// 数据连接方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransferMode {
    /// 被动模式：由服务器监听，客户端连接（PASV / EPSV）。
    Passive,
    /// 主动模式：由客户端监听，服务器回连（PORT）。
    Active,
}

/// 一个远端目录项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteEntry {
    /// 名字（不含路径）。
    pub(crate) name: String,
    /// 是否为目录。
    pub(crate) is_dir: bool,
    /// 字节数；目录为 0。
    pub(crate) size: u64,
    /// `LIST` 给出的原始修改时间文本（如 `Nov 28 04:59`）。
    pub(crate) modified: String,
}

/// 连接参数。
#[derive(Clone, Debug)]
pub(crate) struct ConnectOptions {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) mode: TransferMode,
}

impl ConnectOptions {
    /// 解析连接地址：接受 `host`、`host:port`、`ftp://host:port` 三种写法。
    pub(crate) fn parse_host(&self) -> Result<(String, u16), String> {
        let raw = self.host.trim();
        if raw.is_empty() {
            return Err("请填写服务器地址".into());
        }
        // 去掉可能附带的协议前缀与结尾斜杠
        let mut text = raw;
        for prefix in ["ftp://", "FTP://"] {
            if let Some(rest) = text.strip_prefix(prefix) {
                text = rest;
                break;
            }
        }
        let text = text.trim_end_matches('/');
        let (host, port) = match text.rsplit_once(':') {
            // 形如 host:port；排除 IPv6 裸地址（含多个冒号）被误切
            Some((host, port)) if !host.contains(':') => match port.parse::<u16>() {
                Ok(port) => (host.to_string(), port),
                Err(_) => return Err(format!("端口不合法：{port}")),
            },
            _ => (text.to_string(), self.port),
        };
        if host.trim().is_empty() {
            return Err("请填写服务器地址".into());
        }
        Ok((host.trim().to_string(), port))
    }
}

/// 控制连接会话。
pub(crate) struct FtpClient {
    reader: BufReader<TcpStream>,
    /// 控制连接写入端；与 reader 共用同一条流，这里单独持有克隆句柄。
    writer: TcpStream,
    mode: TransferMode,
    /// 控制连接对端地址（主动模式回连时用作目标 IP）。
    peer: SocketAddr,
}

impl FtpClient {
    // @Description: 连接并登录 FTP 服务器
    pub(crate) fn connect(options: &ConnectOptions) -> Result<Self, String> {
        let (host, port) = options.parse_host()?;
        let addr = format!("{host}:{port}");
        let stream = TcpStream::connect(&addr).map_err(|e| format!("连接 {addr} 失败：{e}"))?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        let peer = stream
            .peer_addr()
            .map_err(|e| format!("获取对端地址失败：{e}"))?;

        let writer = stream
            .try_clone()
            .map_err(|e| format!("复制控制连接失败：{e}"))?;
        let mut client = Self {
            reader: BufReader::new(stream),
            writer,
            mode: options.mode,
            peer,
        };

        // 220 欢迎
        let (code, text) = client.read_reply()?;
        if code != 220 {
            return Err(format!("服务器拒绝连接：{text}"));
        }

        // USER / PASS
        let user = if options.user.trim().is_empty() {
            "anonymous".to_string()
        } else {
            options.user.trim().to_string()
        };
        let (code, text) = client.command(&format!("USER {user}"))?;
        match code {
            331 | 332 => {
                let (code, text) = client.command(&format!("PASS {}", options.password))?;
                if !matches!(code, 230 | 202) {
                    return Err(format!("登录失败：{text}"));
                }
            }
            // 部分服务器对匿名登录直接返回 230
            230 => {}
            _ => return Err(format!("登录失败：{text}")),
        }

        // 二进制模式：文件大小与内容都按字节处理
        let _ = client.command("TYPE I");
        Ok(client)
    }

    // @Description: 发送命令并读取回复，返回状态码与文本
    fn command(&mut self, line: &str) -> Result<(u16, String), String> {
        self.writer
            .write_all(format!("{line}\r\n").as_bytes())
            .map_err(|e| format!("发送命令失败：{e}"))?;
        self.writer
            .flush()
            .map_err(|e| format!("发送命令失败：{e}"))?;
        self.read_reply()
    }

    // @Description: 读取一条完整回复（支持 `123-中间行` 多行响应）
    fn read_reply(&mut self) -> Result<(u16, String), String> {
        let mut all = String::new();
        loop {
            let mut line = String::new();
            let read = (&mut self.reader)
                .take(MAX_LINE)
                .read_line(&mut line)
                .map_err(|e| format!("读取响应失败：{e}"))?;
            if read == 0 {
                return Err("服务器已断开连接".into());
            }
            let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
            // 多行响应的续行形如 `123-...`，末行形如 `123 ...`
            let is_last = trimmed.len() >= 4
                && trimmed.as_bytes().get(3).is_some_and(|b| *b == b' ');
            if !all.is_empty() {
                all.push('\n');
            }
            all.push_str(&trimmed);
            if is_last {
                let code = trimmed
                    .get(0..3)
                    .and_then(|code| code.parse::<u16>().ok())
                    .ok_or_else(|| format!("无法解析服务器响应：{trimmed}"))?;
                return Ok((code, all));
            }
            // 极少数服务端不带第 4 位分隔符，按单行处理避免死读
            if trimmed.len() == 3 {
                let code = trimmed.parse::<u16>().map_err(|_| {
                    format!("无法解析服务器响应：{trimmed}")
                })?;
                return Ok((code, all));
            }
        }
    }

    // @Description: 建立数据连接（被动等待服务器 / 主动回连服务器）
    fn open_data(&mut self) -> Result<DataConnection, String> {
        match self.mode {
            TransferMode::Passive => self.open_passive(),
            TransferMode::Active => self.open_active(),
        }
    }

    fn open_passive(&mut self) -> Result<DataConnection, String> {
        // 优先 EPSV（兼容 IPv6，也避开 PASV 返回内网 IP 的老问题）
        let (code, text) = self.command("EPSV")?;
        if (200..300).contains(&code) {
            if let Some(port) = parse_epsv_port(&text) {
                let addr = SocketAddr::new(self.peer.ip(), port);
                let stream =
                    TcpStream::connect(addr).map_err(|e| format!("连接数据端口失败：{e}"))?;
                let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                return Ok(DataConnection::Stream(stream));
            }
        }

        // 回退 PASV
        let (code, text) = self.command("PASV")?;
        if !(200..300).contains(&code) {
            return Err(format!("服务器不支持被动模式：{text}"));
        }
        let addr = parse_pasv_addr(&text)
            .ok_or_else(|| format!("无法解析 PASV 响应：{text}"))?;
        // 服务器可能返回内网地址（NAT 场景）：改用控制连接对端 IP 更可靠
        let addr = SocketAddr::new(self.peer.ip(), addr.port());
        let stream = TcpStream::connect(addr).map_err(|e| format!("连接数据端口失败：{e}"))?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        Ok(DataConnection::Stream(stream))
    }

    fn open_active(&mut self) -> Result<DataConnection, String> {
        let listener =
            TcpListener::bind("0.0.0.0:0").map_err(|e| format!("创建本地监听失败：{e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("读取本地端口失败：{e}"))?
            .port();
        let IpAddr::V4(ip) = self.peer.ip() else {
            return Err("主动模式仅支持 IPv4，请改用被动模式".into());
        };
        let octets = ip.octets();
        let (code, text) = self.command(&format!(
            "PORT {},{},{},{},{},{}",
            octets[0],
            octets[1],
            octets[2],
            octets[3],
            port / 256,
            port % 256
        ))?;
        if !(200..300).contains(&code) {
            return Err(format!("服务器拒绝主动模式：{text}"));
        }
        Ok(DataConnection::Listener(listener))
    }

    // @Description: 列出目录内容；path 为 "/" 或 "a/b" 形式的远端路径
    pub(crate) fn list(&mut self, path: &str) -> Result<Vec<RemoteEntry>, String> {
        let mut data = self.open_data()?;
        let arg = if path.trim().is_empty() { "/" } else { path };
        let (code, text) = self.command(&format!("LIST {arg}"))?;
        if !matches!(code, 125 | 150) {
            return Err(format!("无法列出目录：{text}"));
        }
        let bytes = data.read_to_end()?;
        // 数据通道结束后服务器才发 226
        let (code, text) = self.read_reply()?;
        if !matches!(code, 226 | 250) {
            return Err(format!("目录列表未完成：{text}"));
        }

        let content = String::from_utf8_lossy(&bytes);
        let mut entries: Vec<RemoteEntry> = content
            .lines()
            .filter_map(parse_list_line)
            .filter(|entry| entry.name != "." && entry.name != "..")
            // 上限保护：超出部分直接丢弃，避免超大目录撑爆内存
            .take(MAX_LIST_ENTRIES)
            .collect();
        // 目录在前、名称不区分大小写
        entries.sort_by(|left, right| {
            right
                .is_dir
                .cmp(&left.is_dir)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        Ok(entries)
    }

    // @Description: 下载远端文件到本地路径
    pub(crate) fn download(&mut self, remote: &str, local: &Path) -> Result<u64, String> {
        let mut data = self.open_data()?;
        let (code, text) = self.command(&format!("RETR {remote}"))?;
        if !matches!(code, 125 | 150) {
            return Err(format!("无法下载：{text}"));
        }
        let mut bytes = Vec::new();
        data.read_to_end_into(&mut bytes)?;
        let (code, text) = self.read_reply()?;
        if !matches!(code, 226 | 250) {
            return Err(format!("下载未完成：{text}"));
        }
        if let Some(parent) = local.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建本地目录失败：{e}"))?;
        }
        std::fs::write(local, &bytes).map_err(|e| format!("写入本地文件失败：{e}"))?;
        Ok(bytes.len() as u64)
    }

    // @Description: 上传本地文件到远端路径
    pub(crate) fn upload(&mut self, local: &Path, remote: &str) -> Result<u64, String> {
        let bytes =
            std::fs::read(local).map_err(|e| format!("读取本地文件失败：{e}"))?;
        let mut data = self.open_data()?;
        let (code, text) = self.command(&format!("STOR {remote}"))?;
        if !matches!(code, 125 | 150) {
            return Err(format!("无法上传：{text}"));
        }
        data.write_all(&bytes)?;
        // 关闭数据连接，服务器才会判定传输结束
        data.finish()?;
        let (code, text) = self.read_reply()?;
        if !matches!(code, 226 | 250) {
            return Err(format!("上传未完成：{text}"));
        }
        Ok(bytes.len() as u64)
    }

    // @Description: 删除远端文件
    pub(crate) fn delete_file(&mut self, remote: &str) -> Result<(), String> {
        let (code, text) = self.command(&format!("DELE {remote}"))?;
        if (200..300).contains(&code) {
            Ok(())
        } else {
            Err(format!("删除失败：{text}"))
        }
    }

    // @Description: 删除远端空目录
    pub(crate) fn remove_dir(&mut self, remote: &str) -> Result<(), String> {
        let (code, text) = self.command(&format!("RMD {remote}"))?;
        if (200..300).contains(&code) {
            Ok(())
        } else {
            Err(format!("删除目录失败：{text}"))
        }
    }

    // @Description: 新建远端目录
    pub(crate) fn create_dir(&mut self, remote: &str) -> Result<(), String> {
        let (code, text) = self.command(&format!("MKD {remote}"))?;
        if (200..300).contains(&code) {
            Ok(())
        } else {
            Err(format!("新建目录失败：{text}"))
        }
    }

    // @Description: 重命名 / 移动远端条目
    pub(crate) fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let (code, text) = self.command(&format!("RNFR {from}"))?;
        if !matches!(code, 350) {
            return Err(format!("无法定位源文件：{text}"));
        }
        let (code, text) = self.command(&format!("RNTO {to}"))?;
        if (200..300).contains(&code) {
            Ok(())
        } else {
            Err(format!("重命名失败：{text}"))
        }
    }

    // @Description: 退出登录并关闭控制连接
    pub(crate) fn quit(&mut self) {
        let _ = self.command("QUIT");
    }
}

/// 数据连接：被动模式已连好，主动模式还需等待服务器回连。
enum DataConnection {
    Stream(TcpStream),
    Listener(TcpListener),
}

impl DataConnection {
    // @Description: 读取全部数据（主动模式先等待服务器回连）
    fn read_to_end(&mut self) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        self.read_to_end_into(&mut bytes)?;
        Ok(bytes)
    }

    fn read_to_end_into(&mut self, bytes: &mut Vec<u8>) -> Result<(), String> {
        match self {
            DataConnection::Stream(stream) => {
                stream
                    .read_to_end(bytes)
                    .map_err(|e| format!("读取数据连接失败：{e}"))?;
                Ok(())
            }
            DataConnection::Listener(listener) => {
                let _ = listener.set_nonblocking(false);
                let (mut stream, _) = listener
                    .accept()
                    .map_err(|e| format!("等待服务器连接失败：{e}"))?;
                stream
                    .read_to_end(bytes)
                    .map_err(|e| format!("读取数据连接失败：{e}"))?;
                Ok(())
            }
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self {
            DataConnection::Stream(stream) => stream
                .write_all(bytes)
                .map_err(|e| format!("写入数据连接失败：{e}")),
            DataConnection::Listener(listener) => {
                let _ = listener.set_nonblocking(false);
                let (mut stream, _) = listener
                    .accept()
                    .map_err(|e| format!("等待服务器连接失败：{e}"))?;
                stream
                    .write_all(bytes)
                    .map_err(|e| format!("写入数据连接失败：{e}"))
            }
        }
    }

    // @Description: 关闭数据连接，通知服务器传输结束
    fn finish(&mut self) -> Result<(), String> {
        match self {
            DataConnection::Stream(stream) => stream
                .shutdown(std::net::Shutdown::Write)
                .map_err(|e| format!("关闭数据连接失败：{e}")),
            DataConnection::Listener(_) => Ok(()),
        }
    }
}

impl Drop for FtpClient {
    fn drop(&mut self) {
        // 尽力发送 QUIT，失败也不影响（连接可能已被服务端关闭）
        let _ = self.writer.write_all(b"QUIT\r\n");
        let _ = self.writer.flush();
    }
}

// @Description: 解析 `229 Entering Extended Passive Mode (|||6446|)`
fn parse_epsv_port(text: &str) -> Option<u16> {
    let start = text.find('(')?;
    let end = text[start..].find(')')? + start;
    let inner = &text[start + 1..end];
    // 形如 |||6446|：分隔符由服务端自选，取最后一个分隔符之前的数字
    let digits: String = inner
        .trim_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        // 有些服务端写成 (!!!6446!)
        let numeric: String = inner.chars().filter(|c| c.is_ascii_digit()).collect();
        return numeric.parse::<u16>().ok();
    }
    digits.parse::<u16>().ok()
}

// @Description: 解析 `227 Entering Passive Mode (127,0,0,1,195,44)`
fn parse_pasv_addr(text: &str) -> Option<SocketAddr> {
    let start = text.find('(')?;
    let end = text[start..].find(')')? + start;
    let inner = &text[start + 1..end];
    let numbers: Vec<u16> = inner
        .split(',')
        .filter_map(|part| part.trim().parse::<u16>().ok())
        .collect();
    if numbers.len() != 6 {
        return None;
    }
    if numbers.iter().any(|value| *value > 255) {
        return None;
    }
    let ip = IpAddr::from([
        numbers[0] as u8,
        numbers[1] as u8,
        numbers[2] as u8,
        numbers[3] as u8,
    ]);
    let port = numbers[4] * 256 + numbers[5];
    if port == 0 {
        return None;
    }
    Some(SocketAddr::new(ip, port))
}

// @Description: 列出各行中每个 token 的字节区间（折叠连续空白，但不丢原始位置）
fn token_spans(line: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start: Option<usize> = None;
    for (index, ch) in line.char_indices() {
        if ch.is_whitespace() {
            if let Some(from) = start.take() {
                spans.push((from, index));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(from) = start {
        spans.push((from, line.len()));
    }
    spans
}

// @Description: 从第 nth 个 token 之后取剩余文本（保留名字中的空格）
fn rest_after(line: &str, spans: &[(usize, usize)], nth: usize) -> String {
    match spans.get(nth) {
        Some((_, end)) => line[*end..].trim().to_string(),
        None => String::new(),
    }
}

// @Description: 解析一行 LIST 输出（Unix 风格与 IIS 风格都支持）
fn parse_list_line(line: &str) -> Option<RemoteEntry> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() {
        return None;
    }
    let spans = token_spans(line);
    // Unix: drwxr-xr-x 1 ftp ftp 1024 Nov 28 04:59 name
    let first = line.chars().next()?;
    if matches!(first, 'd' | '-' | 'l' | 'b' | 'c' | 'p' | 's') && spans.len() >= 8 {
        let is_dir = first == 'd';
        let size = line[spans[4].0..spans[4].1].parse::<u64>().ok()?;
        let month = &line[spans[5].0..spans[5].1];
        let day = &line[spans[6].0..spans[6].1];
        let clock = &line[spans[7].0..spans[7].1];
        let name = rest_after(line, &spans, 7);
        if name.is_empty() {
            return None;
        }
        return Some(RemoteEntry {
            name: clean_name(&name),
            is_dir,
            size: if is_dir { 0 } else { size },
            modified: format!("{month} {day} {clock}"),
        });
    }

    // DOS / IIS: 11-28-26  04:59AM       <DIR>          name
    if spans.len() >= 3 {
        let date = &line[spans[0].0..spans[0].1];
        let clock = &line[spans[1].0..spans[1].1];
        let third = &line[spans[2].0..spans[2].1];
        let (is_dir, size) = if third.eq_ignore_ascii_case("<DIR>") {
            (true, 0)
        } else {
            match third.parse::<u64>() {
                Ok(size) => (false, size),
                // 不是 DOS 风格，放弃解析
                Err(_) => return None,
            }
        };
        let name = rest_after(line, &spans, 2);
        if name.is_empty() {
            return None;
        }
        return Some(RemoteEntry {
            name: clean_name(&name),
            is_dir,
            size,
            modified: format!("{date} {clock}"),
        });
    }
    None
}

// @Description: 去掉名字里的符号链接标记（`name -> target`）
fn clean_name(name: &str) -> String {
    match name.find(" -> ") {
        Some(pos) => name[..pos].trim().to_string(),
        None => name.trim().to_string(),
    }
}

// =============================== 批量 / 递归 ===============================

/// 批量进度：由后台线程更新，界面按需读取。
#[derive(Default)]
pub(crate) struct BatchProgress {
    /// 已完成文件数。
    pub(crate) done: std::sync::atomic::AtomicUsize,
    /// 计划文件总数（递归开始前统计）。
    pub(crate) total: std::sync::atomic::AtomicUsize,
    /// 已传输字节数。
    pub(crate) bytes: std::sync::atomic::AtomicU64,
    /// 最近一次操作的相对路径，用于状态栏展示。
    pub(crate) current: std::sync::Mutex<String>,
    /// 用户请求取消。
    pub(crate) cancelled: std::sync::atomic::AtomicBool,
}

impl BatchProgress {
    pub(crate) fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self::default())
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// 读取当前进度快照：(已完成, 总数, 字节数, 当前文件)
    pub(crate) fn snapshot(&self) -> (usize, usize, u64, String) {
        (
            self.done.load(std::sync::atomic::Ordering::Relaxed),
            self.total.load(std::sync::atomic::Ordering::Relaxed),
            self.bytes.load(std::sync::atomic::Ordering::Relaxed),
            self.current
                .lock()
                .map(|text| text.clone())
                .unwrap_or_default(),
        )
    }

    pub(crate) fn set_current(&self, text: String) {
        if let Ok(mut current) = self.current.lock() {
            *current = text;
        }
    }

    pub(crate) fn finish_one(&self, bytes: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        self.done.fetch_add(1, Relaxed);
        self.bytes.fetch_add(bytes, Relaxed);
    }
}

/// 批量结果汇总。
#[derive(Default, Debug)]
pub(crate) struct BatchOutcome {
    /// 成功传输的文件数。
    pub(crate) ok: usize,
    /// 失败的文件数与首个错误信息。
    pub(crate) failed: usize,
    pub(crate) first_error: Option<String>,
    /// 用户是否中途取消。
    pub(crate) cancelled: bool,
    /// 传输总字节数。
    pub(crate) bytes: u64,
}

impl BatchOutcome {
    /// 把汇总结果转成一句给用户看的说明。
    pub(crate) fn message(&self, verb: &str) -> String {
        let BatchOutcome {
            ok,
            failed,
            first_error,
            cancelled,
            bytes,
        } = self;
        let size = format_bytes(*bytes);
        let mut text = if *cancelled {
            format!("{verb}已取消：成功 {ok} 个（{size}）")
        } else if *failed == 0 {
            format!("{verb}完成：{ok} 个文件（{size}）")
        } else {
            format!("{verb}完成：成功 {ok} 个、失败 {failed} 个（{size}）")
        };
        if let Some(e) = first_error {
            text.push_str("；首个错误：");
            text.push_str(e);
        }
        text
    }
}

/// 递归扫描远端目录，返回「目录列表」与「文件列表」（相对指定目录的逐段路径）。
///
/// 目录顺序按深度优先，保证父目录先于子目录创建。
pub(crate) fn walk_remote(
    client: &mut FtpClient,
    root: &str,
    progress: &BatchProgress,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut dirs: Vec<String> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    // (当前目录相对路径, 深度)；根目录自身不加入 dirs（由调用方决定创建与否）
    let mut stack: Vec<(String, usize)> = vec![(String::new(), 0)];

    while let Some((relative, depth)) = stack.pop() {
        if progress.is_cancelled() {
            break;
        }
        if depth > MAX_RECURSION_DEPTH {
            return Err(format!("目录层级超过 {MAX_RECURSION_DEPTH} 层，已中止"));
        }
        let remote_dir = if relative.is_empty() {
            normalize_dir(root)
        } else {
            join_remote(root, &relative)
        };
        progress.set_current(remote_dir.clone());
        let entries = client.list(&remote_dir)?;
        for entry in entries {
            let child = if relative.is_empty() {
                entry.name.clone()
            } else {
                format!("{relative}/{}", entry.name)
            };
            if entry.is_dir {
                dirs.push(child.clone());
                stack.push((child, depth + 1));
            } else {
                if files.len() >= MAX_BATCH_FILES {
                    return Err(format!(
                        "文件数超过 {MAX_BATCH_FILES} 个上限，已中止；请分批操作"
                    ));
                }
                files.push(child);
            }
        }
    }
    // 深度优先弹栈得到的是「后序」，按深度排序保证父目录先建
    dirs.sort_by_key(|dir| dir.matches('/').count());
    Ok((dirs, files))
}

/// 把本地目录 local_root 的内容递归上传到已建好的远端 root。
pub(crate) fn upload_batch_into(
    client: &mut FtpClient,
    root: &str,
    local_root: &Path,
    progress: &BatchProgress,
) -> Result<BatchOutcome, String> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut outcome = BatchOutcome::default();

    let mut dirs: Vec<String> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    collect_local(local_root, "", 0, &mut dirs, &mut files, &mut outcome)?;
    dirs.sort_by_key(|dir| dir.matches('/').count());
    progress.total.store(files.len(), Relaxed);

    let base = normalize_dir(root);
    for relative in &dirs {
        if progress.is_cancelled() {
            outcome.cancelled = true;
            return Ok(outcome);
        }
        let _ = client.create_dir(&join_remote(&base, relative));
    }

    for relative in &files {
        if progress.is_cancelled() {
            outcome.cancelled = true;
            break;
        }
        progress.set_current(relative.clone());
        let local = join_local(local_root, relative);
        let remote = join_remote(&base, relative);
        match client.upload(&local, &remote) {
            Ok(size) => {
                outcome.ok += 1;
                outcome.bytes += size;
                progress.finish_one(size);
            }
            Err(e) => {
                outcome.failed += 1;
                if outcome.first_error.is_none() {
                    outcome.first_error = Some(format!("{relative}: {e}"));
                }
            }
        }
    }
    Ok(outcome)
}

/// 递归删除远端目录：先删文件，再自底向上删目录。
pub(crate) fn remove_remote_tree(client: &mut FtpClient, root: &str) -> Result<(), String> {
    let progress = BatchProgress::new();
    let (dirs, files) = walk_remote(client, root, &progress)?;
    for relative in &files {
        client.delete_file(&join_remote(root, relative))?;
    }
    // 目录按深度倒序，先删深层
    let mut dirs = dirs;
    dirs.sort_by_key(|dir| std::cmp::Reverse(dir.matches('/').count()));
    for relative in &dirs {
        client.remove_dir(&join_remote(root, relative))?;
    }
    client.remove_dir(&normalize_dir(root))
}

// @Description: 本地递归收集目录与文件（相对路径）
fn collect_local(
    base: &Path,
    prefix: &str,
    depth: usize,
    dirs: &mut Vec<String>,
    files: &mut Vec<String>,
    outcome: &mut BatchOutcome,
) -> Result<(), String> {
    if depth > MAX_RECURSION_DEPTH {
        return Err(format!("目录层级超过 {MAX_RECURSION_DEPTH} 层，已中止"));
    }
    let dir = if prefix.is_empty() {
        base.to_path_buf()
    } else {
        join_local(base, prefix)
    };
    let reader = std::fs::read_dir(&dir).map_err(|e| format!("读取 {prefix} 失败：{e}"))?;
    for entry in reader.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let child = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(child.clone());
            // 子目录读取失败只记错误，不中断整批
            if let Err(e) = collect_local(base, &child, depth + 1, dirs, files, outcome) {
                outcome.first_error.get_or_insert(e);
            }
        } else {
            if files.len() >= MAX_BATCH_FILES {
                return Err(format!(
                    "文件数超过 {MAX_BATCH_FILES} 个上限，已中止；请分批操作"
                ));
            }
            files.push(child);
        }
    }
    Ok(())
}

// @Description: 把远端相对路径映射为本地路径（`a/b.txt` → `base/a/b.txt`）
fn join_local(base: &Path, relative: &str) -> std::path::PathBuf {
    let mut path = base.to_path_buf();
    for segment in relative.split('/').filter(|s| !s.is_empty() && *s != ".") {
        // 拒绝越权路径段，避免写到目标目录之外
        if segment == ".." {
            continue;
        }
        path.push(segment);
    }
    path
}

// @Description: 字节数格式化，供批量结果展示
pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

// @Description: 规整远端路径：去掉多余分隔符，保证以 `/` 开头且不以 `/` 结尾
pub(crate) fn normalize_dir(path: &str) -> String {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if segments.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", segments.join("/"))
    }
}

// @Description: 拼接远端路径（dir 为目录，name 为条目名）
pub(crate) fn join_remote(dir: &str, name: &str) -> String {
    let dir = normalize_dir(dir);
    if dir == "/" {
        format!("/{}", name.trim_matches('/'))
    } else {
        format!("{}/{}", dir, name.trim_matches('/'))
    }
}

// @Description: 上一级远端路径；已在根目录时返回 None
pub(crate) fn parent_remote(path: &str) -> Option<String> {
    let normalized = normalize_dir(path);
    if normalized == "/" {
        return None;
    }
    match normalized.rfind('/') {
        Some(0) | None => Some("/".to_string()),
        Some(pos) => Some(normalized[..pos].to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unix_list_line() {
        let entry = parse_list_line("-rw-r--r-- 1 ftp ftp       1024 Nov 28 04:59 a.txt")
            .expect("应能解析 Unix 风格");
        assert_eq!(entry.name, "a.txt");
        assert!(!entry.is_dir);
        assert_eq!(entry.size, 1024);
        assert_eq!(entry.modified, "Nov 28 04:59");
    }

    #[test]
    fn parses_unix_dir_and_spaced_name() {
        let entry = parse_list_line("drwxr-xr-x 1 ftp ftp          0 Nov 28 04:59 my dir")
            .expect("应能解析目录");
        assert!(entry.is_dir);
        assert_eq!(entry.name, "my dir");
        assert_eq!(entry.size, 0);
    }

    #[test]
    fn parses_symlink_name() {
        let entry = parse_list_line(
            "lrwxrwxrwx 1 ftp ftp          7 Nov 28 04:59 link -> /target/file",
        )
        .expect("应能解析符号链接");
        assert_eq!(entry.name, "link");
        assert!(!entry.is_dir);
    }

    #[test]
    fn parses_dos_list_line() {
        let entry = parse_list_line("11-28-26  04:59AM       <DIR>          docs")
            .expect("应能解析 IIS 风格目录");
        assert!(entry.is_dir);
        assert_eq!(entry.name, "docs");

        let entry = parse_list_line("11-28-26  04:59AM                 2048 readme.md")
            .expect("应能解析 IIS 风格文件");
        assert!(!entry.is_dir);
        assert_eq!(entry.name, "readme.md");
        assert_eq!(entry.size, 2048);
    }

    #[test]
    fn rejects_garbage_list_line() {
        assert!(parse_list_line("").is_none());
        assert!(parse_list_line("total 42").is_none());
    }

    #[test]
    fn parses_pasv_reply() {
        let addr = parse_pasv_addr("227 Entering Passive Mode (127,0,0,1,195,44)")
            .expect("应能解析 PASV");
        assert_eq!(addr.port(), 195 * 256 + 44);
    }

    #[test]
    fn parses_epsv_reply() {
        assert_eq!(
            parse_epsv_port("229 Entering Extended Passive Mode (|||6446|)"),
            Some(6446)
        );
        assert_eq!(
            parse_epsv_port("229 Entering Extended Passive Mode (!!!6446!)"),
            Some(6446)
        );
        assert_eq!(parse_epsv_port("229 没有括号"), None);
    }

    #[test]
    fn normalizes_and_joins_paths() {
        assert_eq!(normalize_dir(""), "/");
        assert_eq!(normalize_dir("//a//b//"), "/a/b");
        assert_eq!(join_remote("/", "a.txt"), "/a.txt");
        assert_eq!(join_remote("/docs", "a.txt"), "/docs/a.txt");
        assert_eq!(join_remote("/docs/", "sub"), "/docs/sub");
    }

    #[test]
    fn walks_parent_paths() {
        assert_eq!(parent_remote("/"), None);
        assert_eq!(parent_remote("/docs"), Some("/".to_string()));
        assert_eq!(parent_remote("/docs/sub"), Some("/docs".to_string()));
    }

    #[test]
    fn parses_host_forms() {
        let make = |host: &str| ConnectOptions {
            host: host.to_string(),
            port: 2121,
            user: String::new(),
            password: String::new(),
            mode: TransferMode::Passive,
        };
        assert_eq!(
            make("192.168.1.5").parse_host().expect("纯地址"),
            ("192.168.1.5".to_string(), 2121)
        );
        assert_eq!(
            make("192.168.1.5:21").parse_host().expect("带端口"),
            ("192.168.1.5".to_string(), 21)
        );
        assert_eq!(
            make("ftp://192.168.1.5:2121/").parse_host().expect("带协议"),
            ("192.168.1.5".to_string(), 2121)
        );
        assert!(make("   ").parse_host().is_err());
        assert!(make("host:abc").parse_host().is_err());
    }

    #[test]
    fn maps_remote_path_to_local() {
        let base = Path::new("C:/downloads");
        assert_eq!(join_local(base, "a.txt"), base.join("a.txt"));
        assert_eq!(join_local(base, "docs/a.txt"), base.join("docs").join("a.txt"));
        // 越权段被丢弃，不会写到目标目录之外
        assert_eq!(join_local(base, "../../etc/passwd"), base.join("etc").join("passwd"));
        assert_eq!(join_local(base, "a//b/"), base.join("a").join("b"));
    }

    #[test]
    fn batch_progress_snapshot_and_cancel() {
        let progress = BatchProgress::new();
        progress.total.store(3, std::sync::atomic::Ordering::Relaxed);
        progress.finish_one(100);
        progress.finish_one(50);
        progress.set_current("docs/a.txt".to_string());
        let (done, total, bytes, current) = progress.snapshot();
        assert_eq!((done, total, bytes), (2, 3, 150));
        assert_eq!(current, "docs/a.txt");
        assert!(!progress.is_cancelled());
        progress.cancel();
        assert!(progress.is_cancelled());
    }

    #[test]
    fn batch_outcome_message_covers_states() {
        let ok = BatchOutcome {
            ok: 3,
            bytes: 2048,
            ..Default::default()
        };
        assert_eq!(ok.message("下载"), "下载完成：3 个文件（2.0 KB）");

        let mixed = BatchOutcome {
            ok: 2,
            failed: 1,
            first_error: Some("b.txt: 失败".into()),
            bytes: 10,
            ..Default::default()
        };
        let text = mixed.message("上传");
        assert!(text.contains("成功 2 个、失败 1 个"), "{text}");
        assert!(text.contains("首个错误"), "{text}");

        let cancelled = BatchOutcome {
            ok: 1,
            cancelled: true,
            ..Default::default()
        };
        assert!(cancelled.message("下载").contains("已取消"));
    }

    #[test]
    fn formats_byte_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn local_collect_walks_directories() {
        let base = std::env::temp_dir().join(format!(
            "toolbox-collect-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(base.join("sub/deep")).expect("创建测试目录");
        std::fs::write(base.join("a.txt"), b"a").expect("写入文件");
        std::fs::write(base.join("sub/b.txt"), b"b").expect("写入嵌套文件");
        std::fs::write(base.join("sub/deep/c.txt"), b"c").expect("写入深层文件");

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let mut outcome = BatchOutcome::default();
        collect_local(&base, "", 0, &mut dirs, &mut files, &mut outcome).expect("应能遍历");
        dirs.sort();
        files.sort();
        assert_eq!(dirs, vec!["sub".to_string(), "sub/deep".to_string()]);
        assert_eq!(
            files,
            vec!["a.txt".to_string(), "sub/b.txt".to_string(), "sub/deep/c.txt".to_string()]
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
