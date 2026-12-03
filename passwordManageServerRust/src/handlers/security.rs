use axum::body::Bytes;
use axum::extract::{Extension, Query, State};
use axum::http::Method;
use axum::response::Response;
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::crypto::b64_encode;
use crate::db;
use crate::middleware::Username;
use crate::models::{MailAlertConfig, MailGlobalConfig, TotpRequestData, WhitelistConfig};
use crate::response::{fail_code, ok, ok_no_data};
use crate::state::AppState;
use crate::utils::{dpapi_decrypt, dpapi_encrypt, normalize_whitelist, qr_code_png, totp_uri};

use super::{decrypt_request, parse_json};

#[derive(Deserialize)]
pub struct ModParam {
    // 前端使用 ?mod=xxx，与 Go 版 r.URL.Query().Get("mod") 一致
    #[serde(default, rename = "mod")]
    mod_: Option<String>,
}

pub async fn set_totp(
    State(state): State<AppState>,
    Extension(user): Extension<Username>,
    body: Bytes,
) -> Response {
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return fail_code(500, format!("解密数据失败: {}", e)),
    };
    let req: TotpRequestData = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解析请求数据失败: {}", e)),
    };
    let db = state.db.lock().await;
    if let Err(e) = db::ensure_totp_columns(&db) {
        return fail_code(500, format!("数据库异常: {}", e));
    }
    if !req.enabled {
        if let Err(e) = db::set_totp_enabled(&db, &user.0, false) {
            return fail_code(500, format!("切换Totp状态失败: {}", e));
        }
        return ok("已禁用TOTP功能", Some(json!({
            "qrCode": "", "secretKey": "", "enabled": false,
            "setupStatus": false, "refreshPeriod": "", "digits": "",
            "appName": "", "username": ""
        })));
    }
    let complete = !req.secret_key.is_empty()
        && !req.app_name.is_empty()
        && !req.username.is_empty()
        && req.digits != 0
        && req.refresh_period != 0;
    // 注意：WHERE 条件必须使用当前会话用户（Go 版 currentUsername），
    // req.username 只写入 totp_username 列。
    if let Err(e) = db::set_totp_settings(
        &db,
        &user.0,
        &req.secret_key,
        req.refresh_period,
        req.digits,
        &req.app_name,
        &req.username,
        complete,
    ) {
        return fail_code(500, format!("更新TOTP设置失败: {}", e));
    }
    if !complete {
        return ok("TOTP参数缺失！", Some(json!({
            "qrCode": null, "secretKey": null, "enabled": null,
            "setupStatus": false, "refreshPeriod": null, "digits": null,
            "appName": null, "username": null
        })));
    }
    let uri = totp_uri(
        &req.app_name,
        &req.username,
        &req.secret_key,
        req.digits,
        req.refresh_period,
    );
    let png = match qr_code_png(&uri) {
        Ok(v) => v,
        Err(e) => return fail_code(500, format!("生成二维码失败: {}", e)),
    };
    if let Err(e) = db::set_totp_setup_status(&db, &user.0, true) {
        return fail_code(500, format!("更新TOTP设置失败: {}", e));
    }
    ok(
        "TOTP设置成功",
        Some(json!({
            "qrCode": b64_encode(&png),
            "secretKey": req.secret_key,
            "enabled": true,
            "setupStatus": true,
            "refreshPeriod": req.refresh_period,
            "digits": req.digits,
            "appName": req.app_name,
            "username": req.username
        })),
    )
}

pub async fn get_security_settings(
    State(state): State<AppState>,
    Extension(user): Extension<Username>,
    Query(params): Query<ModParam>,
) -> Response {
    let mod_name = params.mod_.unwrap_or_default();
    match mod_name.as_str() {
        "totp" => {
            let db = state.db.lock().await;
            match db::get_totp_all(&db, &user.0) {
                Ok(Some(set)) => ok(
                    "Success",
                    Some(json!({"totpset": serde_json::to_value(set).unwrap_or(Value::Null)})),
                ),
                Ok(None) => ok(
                    "获取TOTP设置成功",
                    Some(json!({"totpset": {
                        "enabled": false, "setupStatus": false, "secretKey": "",
                        "refreshPeriod": 30, "digits": 6,
                        "appName": "PasswordManager", "username": user.0
                    }})),
                ),
                Err(e) => fail_code(500, format!("查询TOTP设置失败: {}", e)),
            }
        }
        "mailAlert" => {
            let blob = {
                let db = state.db.lock().await;
                db::get_mail_blob(&db, &user.0)
            };
            let blob = match blob {
                Ok(Some(v)) => v,
                Ok(None) => return fail_code(500, "邮件告警配置查询失败"),
                Err(e) => return fail_code(500, format!("邮件告警配置查询失败: {}", e)),
            };
            let storage: Value = match serde_json::from_slice(&blob) {
                Ok(v) => v,
                Err(_) => return fail_code(500, "邮件告警配置解析失败"),
            };
            let encrypt_secret = storage
                .get("encryptSecret")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let enabled = storage.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let data = storage.get("data").cloned().unwrap_or(Value::Null);
            let config_value = if encrypt_secret {
                let text = data.as_str().unwrap_or("").trim_matches('"');
                let bytes = match base64::engine::general_purpose::STANDARD
                    .decode(text.as_bytes())
                    .ok()
                    .and_then(|b| dpapi_decrypt(&b).ok())
                {
                    Some(v) => v,
                    None => return fail_code(500, "DPAPI 解密失败"),
                };
                match serde_json::from_slice::<Value>(&bytes) {
                    Ok(v) => v,
                    Err(_) => return fail_code(500, "JSON 解析失败"),
                }
            } else {
                data
            };
            let mut result = config_value;
            let Some(obj) = result.as_object_mut() else {
                // Go 版结构体反序列化失败时返回错误
                return fail_code(500, "邮件告警配置解析失败");
            };
            obj.insert("encryptSecret".into(), json!(encrypt_secret));
            obj.insert("enabled".into(), json!(enabled));
            ok("Success", Some(result))
        }
        "ipWhitelist" => {
            let db = state.db.lock().await;
            match db::get_whitelist(&db, &user.0) {
                Ok(Some((enabled, ips, action))) => ok(
                    "Success",
                    Some(json!({
                        "enabled": enabled,
                        "whitelist": ips.split(',').map(|s| json!(s)).collect::<Vec<_>>(),
                        "actionOutsideWhitelist": action
                    })),
                ),
                // Go 版查询不到记录时同样返回 500
                Ok(None) => fail_code(500, "白名单配置查询失败: sql: no rows in result set"),
                Err(e) => fail_code(500, format!("白名单配置查询失败: {}", e)),
            }
        }
        other => fail_code(400, format!("不支持的模块: {}", other)),
    }
}

pub async fn enable_totp(
    State(state): State<AppState>,
    Extension(user): Extension<Username>,
    method: Method,
    body: Bytes,
) -> Response {
    if method == Method::POST {
        // Go 版：JSON 解析成功即按解析结果写入（缺少 enabled 字段时按 false 处理），
        // 解析失败则忽略并继续查询。
        if let Ok(value) = serde_json::from_slice::<Value>(&body) {
            let enabled = value.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let db = state.db.lock().await;
            if let Err(e) = db::set_totp_enabled(&db, &user.0, enabled) {
                return fail_code(500, format!("更新TOTP启用状态失败: {}", e));
            }
        }
    }
    let db = state.db.lock().await;
    match db::get_totp_all(&db, &user.0) {
        Ok(Some(set)) => ok("Success", Some(serde_json::to_value(set).unwrap_or(Value::Null))),
        _ => fail_code(500, "查询数据库失败！"),
    }
}

pub async fn set_login_alert_settings(
    State(state): State<AppState>,
    Extension(user): Extension<Username>,
    method: Method,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return fail_code(405, "仅支持POST请求");
    }
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(_) => return fail_code(500, "数据解密失败"),
    };
    let req: MailAlertConfig = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "解析数据失败"),
    };
    let config = MailGlobalConfig {
        from: req.from.clone(),
        nickname: req.nickname.clone(),
        secret: req.secret.clone(),
        host: req.host.clone(),
        port: req.port,
        is_ssl: req.is_ssl,
        to: req.to.clone(),
    };
    let config_json = match serde_json::to_vec(&config) {
        Ok(v) => v,
        Err(_) => return fail_code(500, "数据序列化失败"),
    };
    let data = if req.encrypt_secret {
        match dpapi_encrypt(&config_json) {
            Ok(blob) => json!(b64_encode(&blob)),
            Err(_) => return fail_code(500, "DPAPI加密失败"),
        }
    } else {
        serde_json::from_slice::<Value>(&config_json).unwrap_or(Value::Null)
    };
    let storage = json!({
        "data": data,
        "encryptSecret": req.encrypt_secret,
        "enabled": req.enabled
    });
    let db = state.db.lock().await;
    if let Err(e) = db::set_mail_blob(&db, &user.0, &serde_json::to_vec(&storage).unwrap_or_default()) {
        return fail_code(500, format!("数据库操作失败: {}", e));
    }
    drop(db);
    *state.mail.write().await = config;
    ok("Success", Some(json!(req.enabled)))
}

pub async fn set_whitelist_settings(
    State(state): State<AppState>,
    Extension(user): Extension<Username>,
    body: Bytes,
) -> Response {
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return fail_code(500, format!("解密数据失败: {}", e)),
    };
    let mut config: WhitelistConfig = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解析解密数据失败: {}", e)),
    };
    if normalize_whitelist(&mut config.whitelist).is_err() {
        return fail_code(400, "IP格式错误");
    }
    if config.action_outside_whitelist != "alert" && config.action_outside_whitelist != "block" {
        return fail_code(400, "非法数据！");
    }
    let db = state.db.lock().await;
    if let Err(e) = db::save_whitelist(
        &db,
        &user.0,
        config.enabled,
        &config.whitelist.join(","),
        &config.action_outside_whitelist,
    ) {
        return fail_code(500, format!("数据保存失败: {}", e));
    }
    drop(db);
    *state.whitelist.write().await = config;
    ok_no_data("Success")
}

pub async fn login_alert() -> Response {
    ok_no_data("登录告警邮件发送成功")
}
