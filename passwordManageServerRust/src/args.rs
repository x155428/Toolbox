//! 命令行解析。
//!
//! 所有参数只影响本次进程运行，**不会写回配置文件**。
//! 同时支持 `-key value`、`-key=value`、`--key value`、`--key=value` 四种写法。

use anyhow::{anyhow, Result};

use crate::config::CliOverrides;

pub const HELP: &str = r#"密码管理系统（Rust 版）命令行参数

用法：
  passwordManageServer.exe [选项]

配置文件：
  -config, --config <路径>        指定配置文件（默认 <exe 目录>/conf/sysConf.toml）
  -conf                           等价于 -config

网络（覆盖配置文件的 [server]）：
  -ip, -host, --host <地址>       监听地址，覆盖 server.host
  -port, --port <端口>            监听端口，覆盖 server.port

数据库与证书（覆盖对应配置项）：
  -db, --db <路径>                覆盖 database.sqlite.sqliteDbPath
  -cert, --cert <路径>            覆盖 ssl.certificate_file
  -key, --key <路径>              覆盖 ssl.private_key_file

跨域与会话：
  -origins, --origins <列表>      覆盖 cors.allowed_origins，逗号分隔
  -sessionMaxAge, --sessionMaxAge <秒>   覆盖 session.max_age
  -sessionDomain, --sessionDomain <域名> 覆盖 session.domain

心跳（主控模式）：
  -uuid <标识>                   心跳标识
  -name <名称>                   心跳名称
  -heartbeatAddress <地址>       心跳目标地址
  -isHeartbeat <bool>            是否启用心跳

运行模式：
  -headless, --headless          不创建托盘与窗口，纯后台运行（服务/自启动场景）
  -console, --console            同上，保留控制台输出
  -h, -help, --help              显示本帮助并退出

说明：
  * 传参时：仅被参数覆盖的字段使用参数值，其余字段全部来自配置文件；
  * 不传参时：全部配置来自配置文件（缺省字段回落到内置默认值）；
  * 参数只对本次运行有效，不会修改或生成配置文件。
"#;

#[derive(Debug, Clone, Default)]
pub struct CliArgs {
    pub overrides: CliOverrides,
    pub config: Option<String>,
    pub uuid: String,
    pub name: String,
    pub heartbeat_address: String,
    pub is_heartbeat: bool,
    pub headless: bool,
    pub help: bool,
    /// 实际出现过的参数名，用于启动日志与界面展示
    pub seen: Vec<String>,
}

fn parse_bool(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "1" | "true" | "t" | "yes" | "y" | "on"
    )
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// 展开 `-k=v` 形式；返回 (键, 内联值)。
fn split_inline(arg: &str) -> (&str, Option<&str>) {
    let trimmed = arg.trim_start_matches('-');
    match trimmed.split_once('=') {
        Some((k, v)) => (k, Some(v)),
        None => (trimmed, None),
    }
}

pub fn parse<I: IntoIterator<Item = String>>(argv: I) -> Result<CliArgs> {
    let mut args = CliArgs::default();
    let mut iter = argv.into_iter();

    while let Some(arg) = iter.next() {
        let (key, inline) = split_inline(&arg);
        // 只取「需要一个值」的参数，其余在下面单独处理
        let takes_value = matches!(
            key,
            "config"
                | "conf"
                | "ip"
                | "host"
                | "port"
                | "db"
                | "dbPath"
                | "cert"
                | "certFile"
                | "key"
                | "keyFile"
                | "origins"
                | "sessionMaxAge"
                | "sessionDomain"
                | "uuid"
                | "name"
                | "heartbeatAddress"
                | "isHeartbeat"
        );

        let value: Option<String> = if takes_value {
            match inline {
                Some(v) => Some(v.to_string()),
                None => Some(
                    iter.next()
                        .ok_or_else(|| anyhow!("参数 -{} 缺少取值", key))?,
                ),
            }
        } else {
            None
        };

        match key {
            "config" | "conf" => {
                args.config = value.clone();
                args.seen.push(format!("-{}", key));
            }
            "ip" | "host" => {
                let v = value.unwrap();
                args.overrides.host = Some(v);
                args.seen.push(format!("-{}", key));
            }
            "port" => {
                let v = value.unwrap();
                let port = v
                    .parse::<u16>()
                    .map_err(|_| anyhow!("端口配置异常: {}", v))?;
                args.overrides.port = Some(port);
                args.seen.push("-port".into());
            }
            "db" | "dbPath" => {
                args.overrides.db_path = value;
                args.seen.push(format!("-{}", key));
            }
            "cert" | "certFile" => {
                args.overrides.cert_file = value;
                args.seen.push(format!("-{}", key));
            }
            "key" | "keyFile" => {
                args.overrides.key_file = value;
                args.seen.push(format!("-{}", key));
            }
            "origins" => {
                let list = split_list(&value.unwrap());
                args.overrides.allowed_origins = Some(list);
                args.seen.push("-origins".into());
            }
            "sessionMaxAge" => {
                let raw = value.unwrap();
                let age = raw
                    .parse::<i64>()
                    .map_err(|_| anyhow!("sessionMaxAge 配置异常: {}", raw))?;
                args.overrides.session_max_age = Some(age);
                args.seen.push("-sessionMaxAge".into());
            }
            "sessionDomain" => {
                args.overrides.session_domain = value;
                args.seen.push("-sessionDomain".into());
            }
            "uuid" => {
                args.uuid = value.unwrap();
                args.seen.push("-uuid".into());
            }
            "name" => {
                args.name = value.unwrap();
                args.seen.push("-name".into());
            }
            "heartbeatAddress" => {
                args.heartbeat_address = value.unwrap();
                args.seen.push("-heartbeatAddress".into());
            }
            "isHeartbeat" => {
                args.is_heartbeat = parse_bool(&value.unwrap());
                args.seen.push("-isHeartbeat".into());
            }
            "headless" | "service" => args.headless = true,
            "console" => {
                args.headless = true;
                args.seen.push("-console".into());
            }
            "h" | "help" => args.help = true,
            _ => {
                // 未知参数不阻断启动，仅提示，避免打包脚本里的多余参数导致起不来
                eprintln!("[!] 忽略未知参数: {}", arg);
            }
        }
    }

    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(items: &[&str]) -> CliArgs {
        parse(items.iter().map(|s| s.to_string())).unwrap()
    }

    #[test]
    fn parses_separate_and_inline_values() {
        let a = parse_str(&["-port", "8443", "--host=127.0.0.1", "-db", "./x.db"]);
        assert_eq!(a.overrides.port, Some(8443));
        assert_eq!(a.overrides.host.as_deref(), Some("127.0.0.1"));
        assert_eq!(a.overrides.db_path.as_deref(), Some("./x.db"));
        assert!(a.overrides.any());
    }

    #[test]
    fn empty_args_means_pure_config_file() {
        let a = parse_str(&[]);
        assert!(!a.overrides.any());
        assert!(a.config.is_none());
        assert!(!a.headless);
    }

    #[test]
    fn origins_split_by_comma() {
        let a = parse_str(&["-origins", "https://a.com,https://b.com"]);
        assert_eq!(
            a.overrides.allowed_origins.as_deref(),
            Some(&["https://a.com".into(), "https://b.com".into()][..])
        );
    }

    #[test]
    fn legacy_heartbeat_flags_kept() {
        let a = parse_str(&["-isHeartbeat", "true", "-uuid", "u1", "-name", "n1"]);
        assert!(a.is_heartbeat);
        assert_eq!(a.uuid, "u1");
        assert_eq!(a.name, "n1");
    }
}
