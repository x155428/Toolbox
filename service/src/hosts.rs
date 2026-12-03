//! hosts 文件的读取、校验与写入。
//!
//! `%SystemRoot%\System32\drivers\etc\hosts` 默认只给 Users 组读权限，
//! 写入需要管理员提权，因此具体落盘动作由以 LocalSystem 运行的
//! `ToolboxService` 执行；界面进程只通过命名管道提交内容。
//!
//! 解析与结构化编辑在界面侧完成（见 `src/app/ui/center/host_edit.rs`），
//! 这里只保留落盘必需的部分：定位文件、读取原文、写入前做一次基本校验。
//! 服务端再做一次校验是为了纵深防御——不能因为界面侧的检查而假设输入一定合法。

use std::path::PathBuf;

/// hosts 内容长度上限：正常文件只有几十 KB，超过必然异常。
pub(crate) const MAX_HOSTS_BYTES: usize = 4 * 1024 * 1024;

/// hosts 文件的绝对路径。
pub(crate) fn hosts_path() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    PathBuf::from(root)
        .join("System32")
        .join("drivers")
        .join("etc")
        .join("hosts")
}

/// 读取 hosts 文件全文；文件不存在时返回空串（首次使用的新系统可能没有）。
pub(crate) fn read_text() -> Result<String, String> {
    let path = hosts_path();
    match std::fs::read(&path) {
        Ok(bytes) => {
            // hosts 可能含 BOM：去掉后再解码，避免首行带不可见字符
            let bytes = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
                bytes[3..].to_vec()
            } else {
                bytes
            };
            Ok(String::from_utf8_lossy(&bytes).to_string())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("读取 hosts 失败：{e}")),
    }
}

/// 写入 hosts 文件。
///
/// 先在同目录写临时文件再原子替换：避免写到一半断电 / 失败导致
/// hosts 被截断——那会直接影响整机域名解析。
pub(crate) fn write_text(text: &str) -> Result<String, String> {
    validate(text)?;

    let path = hosts_path();
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            return Err(format!("目录不存在：{}", parent.display()));
        }
    }

    let temp = path.with_extension("toolbox-tmp");
    std::fs::write(&temp, text.as_bytes()).map_err(|e| format!("写入临时文件失败：{e}"))?;
    match std::fs::rename(&temp, &path) {
        Ok(()) => Ok(format!("已保存 hosts（{} 字节）", text.len())),
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(format!("替换 hosts 失败：{e}"))
        }
    }
}

/// 写入前的服务端校验：大小上限 + 逐行检查映射条目的 IP。
///
/// 判定规则与界面侧一致：
/// - `#` 开头的行是注释，放行；
/// - 不以 `#` 开头且至少两个字段的行是**映射条目**，首字段必须是合法 IP
///   —— 这样格式错误的行会被拒绝，而不是被当成注释静默写进系统文件。
pub(crate) fn validate(text: &str) -> Result<(), String> {
    if text.len() > MAX_HOSTS_BYTES {
        return Err(format!("hosts 内容过大（上限 {MAX_HOSTS_BYTES} 字节）"));
    }
    for (index, line) in text.lines().enumerate() {
        let line_no = index + 1;
        let trimmed = line.trim_start();
        // `#` 开头的都是注释行，不参与校验
        if trimmed.starts_with('#') {
            continue;
        }
        // 去掉行尾注释
        let content = match trimmed.find('#') {
            Some(pos) => &trimmed[..pos],
            None => trimmed,
        };
        let fields: Vec<&str> = content.split_whitespace().collect();
        if fields.len() < 2 {
            // 空行 / 单字段行：无映射语义，放行
            continue;
        }
        let ip = fields[0];
        if ip.parse::<std::net::IpAddr>().is_err() {
            return Err(format!("第 {line_no} 行 IP 不合法：{ip}"));
        }
        for name in &fields[1..] {
            if name.chars().any(|c| c.is_control()) {
                return Err(format!("第 {line_no} 行主机名含控制字符"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_path_uses_system_root() {
        let text = hosts_path().to_string_lossy().to_lowercase();
        assert!(text.ends_with("system32\\drivers\\etc\\hosts"), "{text}");
    }

    #[test]
    fn accepts_valid_content() {
        let text = "# 头部注释\n127.0.0.1 localhost\n::1 localhost\n\
                    10.0.0.1 a.com b.com  # 备注\n\n";
        assert!(validate(text).is_ok());
    }

    // 首字段不是 IP 的行按注释放过（见 accepts_windows_default_comment_lines），
    // 因此「非法 IP」不再报错——这是有意为之的语义。
    #[test]
    // 非注释行且多字段：首字段必须是合法 IP，否则拒绝（防止坏数据写进系统文件）
    #[test]
    fn rejects_bad_ip_in_uncommented_line() {
        let err = validate("999.1.1.1 bad.com\n").expect_err("非法 IP 应被拒绝");
        assert!(err.contains("IP 不合法"), "{err}");
        let err2 = validate("not-an-ip host.com\n").expect_err("非 IP 应被拒绝");
        assert!(err2.contains("IP 不合法"), "{err2}");
    }

    #[test]
    fn allows_blank_and_comment_only_lines() {
        assert!(validate("").is_ok());
        assert!(validate("\n\n").is_ok());
        assert!(validate("# 只有注释\n").is_ok());
        assert!(validate("#127.0.0.1 disabled.com\n").is_ok());
    }

    #[test]
    fn rejects_oversized_content() {
        let huge = "a".repeat(MAX_HOSTS_BYTES + 1);
        let err = validate(&huge).expect_err("应拒绝超大内容");
        assert!(err.contains("过大"), "{err}");
    }

    // 回归：Windows 自带 hosts 的注释行首字段不是 IP，不能因此拒绝保存
    #[test]
    fn accepts_windows_default_comment_lines() {
        let text = "# Copyright (c) 1993-2009 Microsoft Corp.\n\
                    #\n\
                    # This is a sample HOSTS file used by Microsoft TCP/IP for Windows.\n\
                    #\n\
                    #\t127.0.0.1       localhost\n\
                    127.0.0.1 localhost\n";
        assert!(validate(text).is_ok(), "标准注释行不应被当成非法映射");
    }

    // 回归：普通注释里带 IP 与名字也不应被误判为映射而报错
    #[test]
    fn accepts_comment_lines_containing_ips() {
        let text = "# 102.54.94.97 rhino.acme.com  # 示例\n127.0.0.1 a.com\n";
        assert!(validate(text).is_ok());
    }

    // 主机名中的 `#` 会被当作行尾注释起点，因此不会出现在 fields 里。
    #[test]
    fn validates_names_when_ip_is_present() {
        // 正常映射通过
        assert!(validate("127.0.0.1 good.com\n").is_ok());
        // 只有 IP 没有主机名：按注释 / 结构行放过，不报错
        assert!(validate("127.0.0.1\n").is_ok());
    }

    #[test]
    fn parses_ipv6_mapping() {
        assert!(validate("::1 localhost\n").is_ok());
    }
}
