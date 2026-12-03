use anyhow::{anyhow, Context, Result};
use chrono::Local;
use hmac::{Hmac, Mac};
use image::{codecs::png::PngEncoder, ImageEncoder, Luma};
use ipnet::IpNet;
use lettre::message::{header::ContentType, Mailbox};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use qrcode::QrCode;
use serde_json::{json, Value};
use sha1::Sha1;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use zeroize::Zeroizing;
use zxcvbn::zxcvbn;

use crate::crypto::{aes_decrypt, b64_decode, random_bytes};
use crate::db;
use crate::models::MailGlobalConfig;
use crate::state::AppState;

const B32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// 可执行文件所在目录；取不到时回退到当前工作目录
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// 解析资源路径：相对路径基于可执行文件目录，绝对路径原样返回
pub fn resolve_from_exe<P: AsRef<Path>>(path: P) -> PathBuf {
    let path = path.as_ref();
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        exe_dir().join(path)
    }
}

pub fn base32_decode(input: &str) -> Result<Vec<u8>> {
    let clean: Vec<u8> = input
        .to_ascii_uppercase()
        .bytes()
        .filter(|b| *b != b'=' && !b.is_ascii_whitespace())
        .collect();
    let mut bits = String::new();
    for b in clean {
        let idx = B32_ALPHABET
            .iter()
            .position(|x| *x == b)
            .ok_or_else(|| anyhow!("Base32 字符非法"))?;
        bits.push_str(&format!("{:05b}", idx));
    }
    let mut out = Vec::new();
    for chunk in bits.as_bytes().chunks(8) {
        if chunk.len() < 8 {
            break;
        }
        let s = std::str::from_utf8(chunk).unwrap();
        out.push(u8::from_str_radix(s, 2)?);
    }
    Ok(out)
}

pub fn base32_encode(data: &[u8]) -> String {
    let mut bits = String::new();
    for b in data {
        bits.push_str(&format!("{:08b}", b));
    }
    let mut out = String::new();
    for chunk in bits.as_bytes().chunks(5) {
        if chunk.len() < 5 {
            break;
        }
        let idx = usize::from_str_radix(std::str::from_utf8(chunk).unwrap(), 2).unwrap();
        out.push(B32_ALPHABET[idx] as char);
    }
    out
}

pub fn generate_totp(secret: &str, interval: i64, digits: i64) -> Result<String> {
    if interval <= 0 {
        return Err(anyhow!("TOTP 刷新周期不能为 0"));
    }
    let key = base32_decode(secret)?;
    let counter = (chrono::Utc::now().timestamp() / interval) as u64;
    let mut mac = Hmac::<Sha1>::new_from_slice(&key).map_err(|e| anyhow!("HMAC 初始化失败: {}", e))?;
    mac.update(&counter.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[19] & 0x0f) as usize;
    let code = (((hash[offset] & 0x7f) as u32) << 24)
        | ((hash[offset + 1] as u32) << 16)
        | ((hash[offset + 2] as u32) << 8)
        | hash[offset + 3] as u32;
    let digit_count = digits.clamp(1, 9) as u32;
    let modulus = 10u32.pow(digit_count);
    Ok(format!("{:0width$}", code % modulus, width = digit_count as usize))
}

pub fn generate_totp_secret() -> String {
    base32_encode(&random_bytes(20))
}

pub fn totp_uri(issuer: &str, account: &str, secret: &str, digits: i64, period: i64) -> String {
    let secret = secret.trim().trim_end_matches('=').to_ascii_uppercase();
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&digits={}&period={}",
        issuer, account, secret, issuer, digits, period
    )
}

pub fn qr_code_png(uri: &str) -> Result<Vec<u8>> {
    let code = QrCode::new(uri).map_err(|e| anyhow!("生成二维码失败: {}", e))?;
    let image = code
        .render::<Luma<u8>>()
        .quiet_zone(false)
        .module_dimensions(5, 5)
        .build();
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::L8,
        )
        .map_err(|e| anyhow!("编码二维码 PNG 失败: {}", e))?;
    Ok(out)
}

fn score_password(password: &str) -> (i32, &'static str) {
    let score = i32::from(u8::from(zxcvbn(password, &[]).score()));
    let label = match score {
        0 => "非常弱",
        1 => "弱",
        2 => "一般",
        3 => "强",
        _ => "非常强",
    };
    (score, label)
}

pub fn decode_encrypted_json(raw: &str, key: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let value: Value = serde_json::from_str(raw)?;
    let iv = value
        .get("iv")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("缺少 iv"))?;
    let data = value
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("缺少 data"))?;
    Ok(Zeroizing::new(aes_decrypt(
        key,
        &b64_decode(iv)?,
        &b64_decode(data)?,
    )?))
}

pub fn decrypt_record_field(
    raw: &str,
    key: &[u8],
    encrypted: bool,
) -> Result<Zeroizing<Vec<u8>>> {
    if !encrypted {
        return Ok(Zeroizing::new(raw.as_bytes().to_vec()));
    }
    if raw.is_empty() || raw == "null" {
        return Ok(Zeroizing::new(Vec::new()));
    }
    decode_encrypted_json(raw, key)
}

pub async fn analyze_password_strength(state: &AppState) -> Result<Value> {
    let user_key = state.user_key_bytes().await?;
    {
        let db = state.db.lock().await;
        let mut last_rowid = 0i64;
        loop {
            let rows = db::iter_export_records(&db, last_rowid, 500)?;
            if rows.is_empty() {
                break;
            }
            for (rowid, row) in rows {
                last_rowid = rowid;
                let Some(input_type) = row.get("input_type").and_then(Value::as_str) else {
                    continue;
                };
                if input_type != "password" {
                    continue;
                }
                let password_raw = row.get("password").and_then(Value::as_str).unwrap_or("");
                if password_raw.is_empty() {
                    continue;
                }
                let result = (|| -> Result<()> {
                    let key_raw = row.get("key").and_then(Value::as_str).unwrap_or("");
                    let chose_raw = row.get("chose_encrypt").and_then(Value::as_str).unwrap_or("");
                    let key_hex = decode_encrypted_json(key_raw, &user_key)?;
                    let record_key = Zeroizing::new(hex::decode(
                        String::from_utf8_lossy(&key_hex).as_bytes(),
                    )?);
                    let chosen = decode_encrypted_json(chose_raw, &user_key)?;
                    let algorithm = String::from_utf8_lossy(&chosen).to_string();
                    let decrypted = if algorithm.is_empty() {
                        decrypt_record_field(password_raw, &user_key, true)?
                    } else if algorithm == "AES-GCM" {
                        decrypt_record_field(password_raw, &record_key, true)?
                    } else {
                        return Ok(());
                    };
                    let password = String::from_utf8_lossy(&decrypted);
                    let (score, label) = score_password(&password);
                    db::set_strength(&db, rowid, &format!("{} ({})", label, score))?;
                    Ok(())
                })();
                if let Err(e) = result {
                    eprintln!("[-] 强度分析跳过记录 {}: {}", rowid, e);
                }
            }
        }
    }
    strength_summary(state).await
}

pub async fn strength_summary(state: &AppState) -> Result<Value> {
    let db = state.db.lock().await;
    let (total, websites, counts) = db::strength_counts(&db)?;
    drop(db);
    let labels = ["非常弱", "弱", "一般", "强", "非常强"];
    let sum: i64 = counts.iter().sum();
    let strength: Vec<Value> = labels
        .iter()
        .zip(counts.iter())
        .map(|(label, count)| {
            let percentage = if sum == 0 {
                0.0
            } else {
                (*count as f64 / sum as f64) * 100.0
            };
            json!({ "label": label, "percentage": percentage })
        })
        .collect();
    Ok(json!({
        "stats": [
            {"title": "记录总数", "value": total.to_string()},
            {"title": "网站记录数量", "value": websites.to_string()},
            {"title": "弱口令", "value": counts[0].to_string()},
            {"title": "使用率最高", "value": "example.com"}
        ],
        "strength": strength
    }))
}

pub fn normalize_whitelist(list: &mut [String]) -> Result<()> {
    for item in list.iter_mut() {
        if item.is_empty() {
            return Err(anyhow!("IP 格式错误"));
        }
        if item.contains('/') {
            let net = IpNet::from_str(item).map_err(|_| anyhow!("IP 格式错误"))?;
            *item = format!("{}/{}", net.network(), net.prefix_len());
        } else {
            // 与 Go 版一致：普通 IP 只校验格式，保留用户原始写法
            IpAddr::from_str(item).map_err(|_| anyhow!("IP 格式错误"))?;
        }
    }
    Ok(())
}

pub fn ip_in_whitelist(ip: &str, list: &[String]) -> Result<bool> {
    let parsed = IpAddr::from_str(ip).map_err(|_| anyhow!("IP 格式错误"))?;
    for item in list {
        if item.is_empty() {
            continue;
        }
        let matched = if item.contains('/') {
            let net = IpNet::from_str(item).map_err(|_| anyhow!("CIDR 格式错误"))?;
            net.contains(&parsed)
        } else {
            let candidate = IpAddr::from_str(item).map_err(|_| anyhow!("IP 格式错误"))?;
            candidate == parsed
        };
        if matched {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else if bytes.starts_with(&[0x49, 0x49, 0x2a, 0x00]) || bytes.starts_with(&[0x4d, 0x4d, 0x00, 0x2a]) {
        Some("tif")
    } else {
        None
    }
}

#[cfg(windows)]
#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[cfg(windows)]
#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        data_in: *const DataBlob,
        description: *const u16,
        entropy: *const DataBlob,
        reserved: *mut std::ffi::c_void,
        prompt: *mut std::ffi::c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;
    fn CryptUnprotectData(
        data_in: *const DataBlob,
        description_out: *mut *mut u16,
        entropy: *const DataBlob,
        reserved: *mut std::ffi::c_void,
        prompt: *mut std::ffi::c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(mem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

#[cfg(windows)]
pub fn dpapi_encrypt(data: &[u8]) -> Result<Vec<u8>> {
    let input = DataBlob {
        cb_data: data.len() as u32,
        pb_data: data.as_ptr() as *mut u8,
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(anyhow!("DPAPI 加密失败"));
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec() };
    unsafe {
        LocalFree(output.pb_data as *mut std::ffi::c_void);
    }
    Ok(bytes)
}

#[cfg(windows)]
pub fn dpapi_decrypt(data: &[u8]) -> Result<Vec<u8>> {
    let input = DataBlob {
        cb_data: data.len() as u32,
        pb_data: data.as_ptr() as *mut u8,
    };
    let mut output = DataBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(anyhow!("DPAPI 解密失败"));
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec() };
    unsafe {
        LocalFree(output.pb_data as *mut std::ffi::c_void);
    }
    Ok(bytes)
}

#[cfg(not(windows))]
pub fn dpapi_encrypt(_data: &[u8]) -> Result<Vec<u8>> {
    Err(anyhow!("DPAPI 仅支持 Windows"))
}

#[cfg(not(windows))]
pub fn dpapi_decrypt(_data: &[u8]) -> Result<Vec<u8>> {
    Err(anyhow!("DPAPI 仅支持 Windows"))
}

pub async fn send_mail(config: &MailGlobalConfig, subject: &str, body: &str) -> Result<()> {
    if config.from.is_empty() || config.secret.is_empty() || config.host.is_empty() {
        return Err(anyhow!("邮件配置不完整（From/Secret/Host 不能为空）"));
    }
    let port = if config.port == 0 {
        if config.is_ssl { 465 } else { 587 }
    } else {
        config.port as u16
    };

    let from_header = if config.nickname.is_empty() {
        config.from.clone()
    } else {
        format!("{} <{}>", config.nickname, config.from)
    };
    let from: Mailbox = from_header
        .parse()
        .with_context(|| format!("发件人地址格式错误: {}", from_header))?;

    let mut msg_builder = Message::builder()
        .from(from)
        .subject(subject)
        .header(ContentType::TEXT_HTML);
    for rcpt in config.to.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let mailbox: Mailbox = rcpt
            .parse()
            .with_context(|| format!("收件人地址格式错误: {}", rcpt))?;
        msg_builder = msg_builder.to(mailbox);
    }
    let email = msg_builder
        .body(body.to_string())
        .context("构建邮件内容失败")?;

    let tls_params = if config.is_ssl {
        TlsParameters::new(config.host.clone()).context("初始化 SMTP TLS 参数失败")?
    } else {
        TlsParameters::builder(config.host.clone())
            .dangerous_accept_invalid_certs(true)
            .build()
            .context("初始化 SMTP STARTTLS 参数失败")?
    };
    let tls = if config.is_ssl {
        Tls::Wrapper(tls_params)
    } else {
        Tls::Opportunistic(tls_params)
    };

    let mailer = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(config.host.as_str())
        .port(port)
        .tls(tls)
        .authentication(vec![Mechanism::Plain, Mechanism::Login])
        .credentials(Credentials::new(
            config.from.clone(),
            config.secret.clone(),
        ))
        .timeout(Some(Duration::from_secs(10)))
        .build();

    mailer.send(email).await.map_err(|e| {
        anyhow!(
            "邮件发送失败: {} (服务器={}, 用户={})",
            e,
            config.host,
            config.from
        )
    })?;
    Ok(())
}

pub async fn send_login_alert(state: &AppState, username: &str, ip: &str) {
    let config = state.mail.read().await.clone();
    let body = format!(
        "{}用户 {} 登录成功，登录IP为 {} 不在白名单中！",
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        username,
        ip
    );
    if let Err(e) = send_mail(&config, "登录告警", &body).await {
        eprintln!("[-] 登录告警邮件发送失败: {}", e);
    }
}

#[cfg(test)]
mod tests {
    use super::{score_password, send_mail};
    use crate::models::MailGlobalConfig;
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::Mutex;

    #[test]
    fn weak_password_scores_low() {
        assert!(score_password("password").0 <= 1);
        assert_eq!(score_password("").0, 0);
    }

    #[test]
    fn strong_password_scores_high() {
        assert!(score_password("vN7!qZ2#rT9@xL4$").0 >= 3);
    }

    #[tokio::test]
    async fn send_mail_plaintext_smtp() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(String::new()));
        let received_clone = received.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, mut writer) = tokio::io::split(stream);
            let mut reader = BufReader::new(reader);
            writer.write_all(b"220 mock ESMTP\r\n").await.unwrap();
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).await.unwrap() == 0 {
                    break;
                }
                let cmd = line.trim_end();
                if cmd.starts_with("EHLO") || cmd.starts_with("HELO") {
                    writer
                        .write_all(b"250-mock\r\n250 AUTH PLAIN LOGIN\r\n")
                        .await
                        .unwrap();
                } else if cmd.starts_with("AUTH") {
                    writer
                        .write_all(b"235 2.7.0 Authentication successful\r\n")
                        .await
                        .unwrap();
                } else if cmd.starts_with("MAIL FROM") || cmd.starts_with("RCPT TO") {
                    writer.write_all(b"250 OK\r\n").await.unwrap();
                } else if cmd == "DATA" {
                    writer
                        .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                        .await
                        .unwrap();
                    let mut data = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).await.unwrap() == 0 {
                            break;
                        }
                        if line == ".\r\n" || line == ".\n" {
                            break;
                        }
                        data.push_str(&line);
                    }
                    *received_clone.lock().await = data;
                    writer.write_all(b"250 OK\r\n").await.unwrap();
                } else if cmd == "QUIT" {
                    writer.write_all(b"221 Bye\r\n").await.unwrap();
                    break;
                } else {
                    writer.write_all(b"250 OK\r\n").await.unwrap();
                }
            }
        });

        let config = MailGlobalConfig {
            from: "sender@example.com".to_string(),
            nickname: "Tester".to_string(),
            secret: "secret".to_string(),
            host: "127.0.0.1".to_string(),
            port: port as i64,
            is_ssl: false,
            to: "a@example.com,b@example.com".to_string(),
        };
        send_mail(&config, "smoke subject", "<b>hello</b>")
            .await
            .unwrap();
        server.abort();
        let data = received.lock().await.clone();
        assert!(data.contains("hello"));
        assert!(data.contains("a@example.com"));
        assert!(data.contains("b@example.com"));
    }
}

pub fn spawn_heartbeat(address: String, uuid: String, name: String) {
    tokio::spawn(async move {
        let mut missed = 0;
        loop {
            let body = format!("{{\"uuid\": \"{}\", \"name\": \"{}\"}}", uuid, name);
            let request = format!(
                "POST /heartbeat HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                address,
                body.as_bytes().len(),
                body
            );
            let result = async {
                let mut stream = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    TcpStream::connect(address.as_str()),
                )
                .await
                .map_err(|_| anyhow!("连接超时"))??;
                stream.write_all(request.as_bytes()).await?;
                let mut response = Vec::new();
                stream.read_to_end(&mut response).await?;
                let text = String::from_utf8_lossy(&response);
                if text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200") {
                    Ok(())
                } else {
                    Err(anyhow!("响应异常"))
                }
            }
            .await;
            match result {
                Ok(_) => missed = 0,
                Err(_) => missed += 1,
            }
            if missed >= 2 {
                eprintln!("[-] 主控已失联，自毁！");
                std::process::exit(1);
            }
            tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        }
    });
}
