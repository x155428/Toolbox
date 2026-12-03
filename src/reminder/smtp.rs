//! 内置 SMTP 客户端（rustls + 系统根证书），供邮件提醒使用。
//!
//! 支持隐式 TLS（465，默认）与 STARTTLS（587），认证方式为 AUTH LOGIN。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use zeroize::Zeroize;

use crate::paths;

/// TLS 模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum TlsMode {
    /// 隐式 TLS（常见端口 465）。
    #[default]
    Ssl,
    /// 明文连接后升级 TLS（常见端口 587）。
    StartTls,
    /// 不加密（仅用于内网测试）。
    None,
}

impl TlsMode {
    pub(crate) const ALL: [Self; 3] = [Self::Ssl, Self::StartTls, Self::None];

    pub(crate) fn setting_value(self) -> &'static str {
        match self {
            Self::Ssl => "ssl",
            Self::StartTls => "starttls",
            Self::None => "none",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "starttls" => Self::StartTls,
            "none" | "plain" => Self::None,
            _ => Self::Ssl,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ssl => "SSL/TLS",
            Self::StartTls => "STARTTLS",
            Self::None => "不加密",
        }
    }
}

/// SMTP 配置（密码已从 DPAPI 解密，使用后需 zeroize）。
pub(crate) struct SmtpSettings {
    pub server: String,
    pub port: u16,
    pub tls: TlsMode,
    pub user: String,
    pub pass: String,
    pub from: String,
}

impl Drop for SmtpSettings {
    fn drop(&mut self) {
        self.pass.zeroize();
    }
}

/// 从工具箱配置（toolbox.ini）读取 SMTP 配置；密码走 DPAPI 解密。
pub(crate) fn load_settings() -> Result<SmtpSettings, String> {
    let server = paths::read_ini("smtp_server")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "未配置 SMTP 服务器".to_string())?;
    let port = paths::read_ini("smtp_port")
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(465);
    let tls = paths::read_ini("smtp_tls")
        .map(|s| TlsMode::parse(&s))
        .unwrap_or_default();
    let user = paths::read_ini("smtp_user").unwrap_or_default();
    let pass = match paths::read_ini("smtp_password") {
        Some(encoded) => super::dpapi::unprotect(&encoded).unwrap_or_default(),
        None => String::new(),
    };
    let from = paths::read_ini("smtp_from")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| user.clone());
    if from.trim().is_empty() {
        return Err("未配置发件人邮箱".to_string());
    }
    Ok(SmtpSettings {
        server,
        port,
        tls,
        user,
        pass,
        from,
    })
}

/// 发送一封纯文本邮件。阻塞调用，必须在后台线程执行。
pub(crate) fn send(settings: &SmtpSettings, to: &str, subject: &str, body: &str) -> Result<(), String> {
    let addr = format!("{}:{}", settings.server, settings.port);
    let tcp = TcpStream::connect(&addr).map_err(|e| format!("连接 SMTP 服务器失败：{e}"))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(15)));

    let mut stream: Box<dyn Stream> = match settings.tls {
        TlsMode::Ssl => Box::new(tls_connect(tcp, &settings.server)?),
        _ => Box::new(tcp),
    };

    expect(&mut *stream, 220, "服务器问候")?;
    cmd(&mut *stream, &format!("EHLO {}", local_host()), &[250])?;

    if settings.tls == TlsMode::StartTls {
        cmd(&mut *stream, "STARTTLS", &[220])?;
        let plain = stream;
        let tcp = plain.into_tcp()?;
        stream = Box::new(tls_connect(tcp, &settings.server)?);
        cmd(&mut *stream, &format!("EHLO {}", local_host()), &[250])?;
    }

    if !settings.user.trim().is_empty() {
        let mut user_b64 = STANDARD.encode(settings.user.as_bytes());
        let mut pass_b64 = STANDARD.encode(settings.pass.as_bytes());
        let result = (|| -> Result<(), String> {
            cmd(&mut *stream, "AUTH LOGIN", &[334])?;
            cmd(&mut *stream, &user_b64, &[334])?;
            cmd(&mut *stream, &pass_b64, &[235])?;
            Ok(())
        })();
        user_b64.zeroize();
        pass_b64.zeroize();
        result?;
    }

    cmd(&mut *stream, &format!("MAIL FROM:<{}>", settings.from), &[250])?;
    cmd(&mut *stream, &format!("RCPT TO:<{}>", to), &[250, 251])?;
    cmd(&mut *stream, "DATA", &[354])?;

    let message = build_message(&settings.from, to, subject, body);
    stream
        .write_all(message.as_bytes())
        .map_err(|e| format!("发送邮件正文失败：{e}"))?;
    stream
        .flush()
        .map_err(|e| format!("发送邮件正文失败：{e}"))?;
    expect(&mut *stream, 250, "邮件投递")?;
    let _ = cmd(&mut *stream, "QUIT", &[221]);
    Ok(())
}

/// 读取型 + 写入型流的统一抽象，便于在明文 / TLS 之间切换。
trait Stream: Read + Write + Send {
    /// 取出底层 TCP 连接（STARTTLS 升级用）。
    fn into_tcp(self: Box<Self>) -> Result<TcpStream, String>;
}

impl Stream for TcpStream {
    fn into_tcp(self: Box<Self>) -> Result<TcpStream, String> {
        Ok(*self)
    }
}

impl Stream for StreamOwned<ClientConnection, TcpStream> {
    fn into_tcp(self: Box<Self>) -> Result<TcpStream, String> {
        Ok(self.sock)
    }
}

fn init_crypto() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn tls_connect(tcp: TcpStream, server: &str) -> Result<StreamOwned<ClientConnection, TcpStream>, String> {
    init_crypto();
    let mut roots = RootCertStore::empty();
    let native = rustls_native_certs::load_native_certs();
    let _ = roots.add_parsable_certificates(native.certs);
    if roots.is_empty() {
        return Err("未找到系统根证书".to_string());
    }
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from(server.to_string())
        .map_err(|_| format!("SMTP 服务器名无效：{server}"))?;
    let conn = ClientConnection::new(Arc::new(config), name)
        .map_err(|e| format!("TLS 握手初始化失败：{e}"))?;
    Ok(StreamOwned::new(conn, tcp))
}

fn local_host() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".to_string())
}

fn cmd(stream: &mut dyn Stream, line: &str, expect_codes: &[u16]) -> Result<(u16, String), String> {
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.write_all(b"\r\n"))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送 SMTP 命令失败：{e}"))?;
    let reply = read_reply(stream)?;
    if !expect_codes.contains(&reply.0) {
        return Err(format!("SMTP 返回 {}：{}", reply.0, reply.1));
    }
    Ok(reply)
}

fn expect(stream: &mut dyn Stream, code: u16, stage: &str) -> Result<(), String> {
    let reply = read_reply(stream)?;
    if reply.0 != code {
        return Err(format!("{stage}失败：{} {}", reply.0, reply.1));
    }
    Ok(())
}

/// 读取一条完整（可能多行）SMTP 响应。
fn read_reply(stream: &mut dyn Stream) -> Result<(u16, String), String> {
    loop {
        let line = read_line(stream)?;
        let code = line.get(0..3).and_then(|s| s.parse::<u16>().ok()).unwrap_or(0);
        let continued = line.as_bytes().get(3) == Some(&b'-');
        if !continued {
            return Ok((code, line));
        }
    }
}

fn read_line(stream: &mut dyn Stream) -> Result<String, String> {
    let mut buf = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    loop {
        let n = stream
            .read(&mut byte)
            .map_err(|e| format!("读取 SMTP 响应失败：{e}"))?;
        if n == 0 {
            return Err("SMTP 连接已关闭".to_string());
        }
        buf.push(byte[0]);
        if byte[0] == b'\n' || buf.len() > 8192 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).trim_end().to_string())
}

/// 组装 MIME 邮件：主题与正文均用 base64（UTF-8）编码。
fn build_message(from: &str, to: &str, subject: &str, body: &str) -> String {
    let subject_b64 = STANDARD.encode(subject.as_bytes());
    let body_b64 = wrap76(&STANDARD.encode(body.as_bytes()));
    format!(
        "From: {from}\r\n\
         To: {to}\r\n\
         Subject: =?UTF-8?B?{subject_b64}?=\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=UTF-8\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         {body_b64}\r\n\
         .\r\n"
    )
}

fn wrap76(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 76 + 2);
    for chunk in text.as_bytes().chunks(76) {
        out.push_str(&String::from_utf8_lossy(chunk));
        out.push_str("\r\n");
    }
    out
}
