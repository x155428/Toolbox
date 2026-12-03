//! 配置表单模型。
//!
//! 面板里的每个配置项对应一个 [`Field`]，普通态以文本展示运行时值，
//! 编辑态显示为输入框。「应用」按界面值重启服务，「固化」按界面值写入配置文件。

use crate::config::Config;

/// 一个可编辑配置项的类型，决定校验与回填方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Port,
    Integer,
    Boolean,
    /// 逗号分隔的列表
    List,
}

/// 配置项所属分组，用于界面分区展示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldGroup {
    Server,
    Ssl,
    Database,
    Cors,
    Session,
}

impl FieldGroup {
    pub fn title(&self) -> &'static str {
        match self {
            FieldGroup::Server => "服务器",
            FieldGroup::Ssl => "证书",
            FieldGroup::Database => "数据库",
            FieldGroup::Cors => "跨域",
            FieldGroup::Session => "会话",
        }
    }

    pub const ALL: [FieldGroup; 5] = [
        FieldGroup::Server,
        FieldGroup::Ssl,
        FieldGroup::Database,
        FieldGroup::Cors,
        FieldGroup::Session,
    ];
}

/// 单个配置项定义。
#[derive(Debug, Clone)]
pub struct Field {
    /// 与配置文件对应的键路径，同时作为界面控件 id
    pub key: &'static str,
    pub label: &'static str,
    pub group: FieldGroup,
    pub kind: FieldKind,
    /// 界面上展示的当前文本值
    pub value: String,
}

fn list_to_text(items: &[String]) -> String {
    items.join(", ")
}

fn text_to_list(text: &str) -> Vec<String> {
    text.split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// 按配置内容生成一张表单。
pub fn build_fields(cfg: &Config) -> Vec<Field> {
    let mut fields = Vec::new();

    let mut push = |key: &'static str,
                    label: &'static str,
                    group: FieldGroup,
                    kind: FieldKind,
                    value: String| {
        fields.push(Field {
            key,
            label,
            group,
            kind,
            value,
        });
    };

    push(
        "server.host",
        "监听地址",
        FieldGroup::Server,
        FieldKind::Text,
        cfg.server.host.clone(),
    );
    push(
        "server.port",
        "监听端口",
        FieldGroup::Server,
        FieldKind::Port,
        cfg.server.port.to_string(),
    );
    push(
        "server.read_timeout",
        "读超时（秒）",
        FieldGroup::Server,
        FieldKind::Integer,
        cfg.server.read_timeout.to_string(),
    );
    push(
        "server.write_timeout",
        "写超时（秒）",
        FieldGroup::Server,
        FieldKind::Integer,
        cfg.server.write_timeout.to_string(),
    );

    push(
        "ssl.certificate_file",
        "证书路径",
        FieldGroup::Ssl,
        FieldKind::Text,
        cfg.ssl.certificate_file.clone(),
    );
    push(
        "ssl.private_key_file",
        "私钥路径",
        FieldGroup::Ssl,
        FieldKind::Text,
        cfg.ssl.private_key_file.clone(),
    );

    push(
        "database.sqlite.sqliteDbPath",
        "数据库路径",
        FieldGroup::Database,
        FieldKind::Text,
        cfg.database.sqlite.sqlite_db_path.clone(),
    );

    push(
        "cors.allowed_origins",
        "允许来源（逗号分隔）",
        FieldGroup::Cors,
        FieldKind::List,
        list_to_text(&cfg.cors.allowed_origins),
    );

    push(
        "session.domain",
        "Cookie 域名",
        FieldGroup::Session,
        FieldKind::Text,
        cfg.session.domain.clone(),
    );
    push(
        "session.path",
        "Cookie 路径",
        FieldGroup::Session,
        FieldKind::Text,
        cfg.session.path.clone(),
    );
    push(
        "session.max_age",
        "有效期（秒）",
        FieldGroup::Session,
        FieldKind::Integer,
        cfg.session.max_age.to_string(),
    );
    push(
        "session.secure",
        "仅 HTTPS（secure）",
        FieldGroup::Session,
        FieldKind::Boolean,
        cfg.session.secure.to_string(),
    );
    push(
        "session.http_only",
        "HttpOnly",
        FieldGroup::Session,
        FieldKind::Boolean,
        cfg.session.http_only.to_string(),
    );
    push(
        "session.same_site",
        "SameSite（None/Lax/Strict）",
        FieldGroup::Session,
        FieldKind::Text,
        cfg.session.same_site.clone(),
    );
    push(
        "session.cleanup_expired_sessions_time",
        "会话清理间隔（秒）",
        FieldGroup::Session,
        FieldKind::Integer,
        cfg.session.cleanup_expired_sessions_time.to_string(),
    );

    fields
}

/// 校验单个文本值，返回错误信息。
pub fn validate(kind: FieldKind, value: &str) -> Option<String> {
    let text = value.trim();
    match kind {
        FieldKind::Text => {
            if text.is_empty() && false {
                // 允许留空（如 Cookie 域名）
                return None;
            }
            None
        }
        FieldKind::List => None,
        FieldKind::Port => match text.parse::<u16>() {
            Ok(0) => Some("端口不能为 0".into()),
            Ok(_) => None,
            Err(_) => Some("端口必须是 1-65535 的整数".into()),
        },
        FieldKind::Integer => match text.parse::<i64>() {
            Ok(v) if v < 0 => Some("不能是负数".into()),
            Ok(_) => None,
            Err(_) => Some("必须是整数".into()),
        },
        FieldKind::Boolean => match text.to_ascii_lowercase().as_str() {
            "true" | "false" | "1" | "0" | "yes" | "no" => None,
            _ => Some("请填 true 或 false".into()),
        },
    }
}

fn parse_bool(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    )
}

/// 把表单值写回配置对象；任何一项非法都会返回错误（不产生部分修改）。
pub fn apply_to_config(fields: &[Field], cfg: &mut Config) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();

    // 先整体校验
    let mut validated: Vec<(&Field, String)> = Vec::new();
    for field in fields {
        let value = field.value.trim().to_string();
        if let Some(err) = validate(field.kind, &value) {
            errors.push(format!("{}：{}", field.label, err));
        }
        validated.push((field, value));
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    for (field, value) in validated {
        match field.key {
            "server.host" => cfg.server.host = value,
            "server.port" => cfg.server.port = value.parse().unwrap_or(cfg.server.port),
            "server.read_timeout" => {
                cfg.server.read_timeout = value.parse().unwrap_or(cfg.server.read_timeout)
            }
            "server.write_timeout" => {
                cfg.server.write_timeout = value.parse().unwrap_or(cfg.server.write_timeout)
            }
            "ssl.certificate_file" => cfg.ssl.certificate_file = value,
            "ssl.private_key_file" => cfg.ssl.private_key_file = value,
            "database.sqlite.sqliteDbPath" => cfg.database.sqlite.sqlite_db_path = value,
            "cors.allowed_origins" => cfg.cors.allowed_origins = text_to_list(&value),
            "session.domain" => cfg.session.domain = value,
            "session.path" => cfg.session.path = value,
            "session.max_age" => cfg.session.max_age = value.parse().unwrap_or(cfg.session.max_age),
            "session.secure" => cfg.session.secure = parse_bool(&value),
            "session.http_only" => cfg.session.http_only = parse_bool(&value),
            "session.same_site" => {
                cfg.session.same_site = match value.as_str() {
                    "None" | "Lax" | "Strict" => value,
                    _ => "None".to_string(),
                }
            }
            "session.cleanup_expired_sessions_time" => {
                cfg.session.cleanup_expired_sessions_time =
                    value.parse().unwrap_or(cfg.session.cleanup_expired_sessions_time)
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_cover_all_editable_groups() {
        let cfg = Config::default();
        let fields = build_fields(&cfg);
        assert!(fields.iter().any(|f| f.key == "server.port"));
        assert!(fields.iter().any(|f| f.key == "ssl.certificate_file"));
        assert!(fields.iter().any(|f| f.key == "database.sqlite.sqliteDbPath"));
        assert!(fields.iter().any(|f| f.key == "session.max_age"));
    }

    #[test]
    fn fields_show_runtime_values() {
        let cfg = Config::default();
        let fields = build_fields(&cfg);
        let port = fields.iter().find(|f| f.key == "server.port").unwrap();
        assert_eq!(port.value, cfg.server.port.to_string());
    }

    #[test]
    fn invalid_values_are_rejected_without_partial_apply() {
        let cfg = Config::default();
        let mut fields = build_fields(&cfg);
        for f in fields.iter_mut() {
            if f.key == "server.port" {
                f.value = "abc".into();
            }
            if f.key == "server.host" {
                f.value = "changed-host".into();
            }
        }
        let mut target = cfg.clone();
        let err = apply_to_config(&fields, &mut target).unwrap_err();
        assert!(err.iter().any(|e| e.contains("监听端口")));
        // 校验失败时不允许写入任何字段
        assert_eq!(target.server.host, cfg.server.host);
    }

    #[test]
    fn valid_edit_is_applied() {
        let cfg = Config::default();
        let mut fields = build_fields(&cfg);
        for f in fields.iter_mut() {
            match f.key {
                "server.port" => f.value = "19000".into(),
                "session.max_age" => f.value = "600".into(),
                "session.secure" => f.value = "false".into(),
                "cors.allowed_origins" => f.value = "https://a.com, https://b.com".into(),
                _ => {}
            }
        }
        let mut target = cfg.clone();
        apply_to_config(&fields, &mut target).unwrap();
        assert_eq!(target.server.port, 19000);
        assert_eq!(target.session.max_age, 600);
        assert!(!target.session.secure);
        assert_eq!(target.cors.allowed_origins.len(), 2);
        assert_eq!(target.cors.allowed_origins[1], "https://b.com");
    }

}
