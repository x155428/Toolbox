use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::{HeaderMap, CONTENT_TYPE};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};

use crate::models::SaveKeyRequest;
use crate::response::{fail_code, ok, ApiBody};
use crate::session::{cookie_value, session_cookie, set_cookie};
use crate::state::AppState;

use super::parse_json;

/// 模拟 Go `json.Unmarshal(raw, &struct{ X string })`：
/// raw 缺失（nil）或类型不符视为解析失败；JSON null、字段缺失/null 取零值。
fn go_struct_string(data: Option<&Value>, field: &str) -> Result<String, ()> {
    match data {
        None => Err(()),
        Some(Value::Null) => Ok(String::new()),
        Some(Value::Object(map)) => match map.get(field) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            Some(_) => Err(()),
        },
        Some(_) => Err(()),
    }
}

/// 模拟 Go `json.Unmarshal(raw, &struct{ X int })`。
fn go_struct_int(data: Option<&Value>, field: &str) -> Result<i64, ()> {
    match data {
        None => Err(()),
        Some(Value::Null) => Ok(0),
        Some(Value::Object(map)) => match map.get(field) {
            None | Some(Value::Null) => Ok(0),
            Some(Value::Number(n)) => n.as_i64().ok_or(()),
            Some(_) => Err(()),
        },
        Some(_) => Err(()),
    }
}

pub async fn setting(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let req: Value = match parse_json(&body) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "错误的请求体！"),
    };
    // Go 用 json.Decoder.Decode(&SettingRequest)：非对象/非 null 的 JSON 会解析失败，
    // 而 `null` 解码成功、字段保持零值。
    if !(req.is_object() || req.is_null()) {
        return fail_code(400, "错误的请求体！");
    }
    // Go 的 SettingRequest.SetType 是 string，类型不符会导致 Decode 失败
    let set_type = match req.get("setType") {
        None => "",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return fail_code(400, "错误的请求体！"),
    };
    let data = req.get("data");
    match set_type {
        "systemName" => {
            let name = match go_struct_string(data, "sysName") {
                Ok(v) => v,
                Err(_) => return fail_code(400, "数据解析失败！"),
            };
            state.tmp_cfg.write().await.system_name = name.clone();
            ok("Success", Some(json!(name)))
        }
        "security" => {
            // Go 版 json.Unmarshal 到 int 字段，缺少该字段时按 0 处理
            let timeout = match go_struct_int(data, "timeout") {
                Ok(v) => v,
                Err(_) => return fail_code(400, "系统安全解析失败！"),
            };
            state.set_session_max_age(timeout).await;
            // Go 版会调用 sessionStore.UpdateSession 重新下发按新 MaxAge 计算的 cookie
            let mut resp = ok("Success", Some(json!(timeout)));
            if let Some(id) = cookie_value(&headers, "sessionId") {
                if state.session_store.renew(&id).await.is_ok() {
                    let cfg = state.session_config().await;
                    set_cookie(resp.headers_mut(), session_cookie(&cfg, &id));
                }
            }
            resp
        }
        "weatherAPI" => {
            let key = match go_struct_string(data, "apiKey") {
                Ok(v) => v,
                Err(_) => return fail_code(400, "天气API解析失败！"),
            };
            state.tmp_cfg.write().await.weather_api_key = key.clone();
            // ---- 严格复刻 Go 版缺陷 ----
            // Go 的 weatherAPI 分支写了 SendSuccessResponse 但没有 return，
            // switch 结束后还会再走一次 SendSuccessResponse(w, "Success", nil)，
            // 因此响应体是两段 JSON 首尾相接（每段以 \n 结尾）。
            let first = serde_json::to_string(&ApiBody::success("Success", Some(json!(key))))
                .unwrap_or_default();
            let second = serde_json::to_string(&ApiBody::success("Success", None))
                .unwrap_or_default();
            let mut resp =
                axum::response::Response::new(axum::body::Body::from(format!("{}\n{}\n", first, second)));
            *resp.status_mut() = StatusCode::OK;
            resp.headers_mut().insert(
                CONTENT_TYPE,
                axum::http::HeaderValue::from_static("application/json"),
            );
            resp
        }
        _ => fail_code(400, "未知的设置类型！"),
    }
}

pub async fn save_key_to_cs(
    State(state): State<AppState>,
    method: Method,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return fail_code(405, "只允许 POST 请求");
    }
    let req: SaveKeyRequest = match parse_json(&body) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "解析数据失败"),
    };
    if req.aes_key.is_empty() || req.aes_key_base64.is_empty() {
        return fail_code(400, "密钥数据不能为空");
    }
    state.set_user_key(req.aes_key.clone()).await;
    ok("Success", Some(json!("密钥同步成功")))
}

pub async fn clear_key(State(state): State<AppState>, method: Method) -> Response {
    if method != Method::GET {
        return fail_code(405, "只允许 GET 请求");
    }
    state.clear_user_key().await;
    ok(
        "Success",
        Some(json!({
            "result": "success",
            "message": "服务端密钥配置已清除"
        })),
    )
}

pub async fn get_tmp_cfg(State(state): State<AppState>, method: Method) -> Response {
    if method != Method::GET {
        return fail_code(405, "只允许 GET 请求");
    }
    let cfg = state.tmp_cfg.read().await.clone();
    ok("Success", Some(serde_json::to_value(cfg).unwrap_or(Value::Null)))
}

pub async fn stats(State(state): State<AppState>) -> Response {
    let (ip_count, api_count) = state.rate.stats();
    ok(
        "Success",
        Some(json!({"ipCount": ip_count, "apiCount": api_count})),
    )
}
