use axum::extract::State;
use axum::http::header::{HeaderMap, HeaderValue, ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_EXPOSE_HEADERS, ACCESS_CONTROL_REQUEST_HEADERS, ACCESS_CONTROL_REQUEST_METHOD, ORIGIN, VARY};
use axum::http::{Method, Request, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use ipnet::IpNet;
use regex::Regex;
use std::collections::HashSet;
use std::net::IpAddr;
use std::str::FromStr;

use crate::response::fail;
use crate::session::{cookie_value, session_cookie, set_cookie};
use crate::state::AppState;

#[derive(Clone, Debug)]
pub struct ClientIp(pub IpAddr);

#[derive(Clone, Debug)]
pub struct Username(pub String);

fn public_routes() -> HashSet<&'static str> {
    [
        "/stats",
        "/getAesKey",
        "/register",
        "/recoverPassword",
        "/login",
        "/loginAlert",
        "/verifyTotp",
    ]
    .into_iter()
    .collect()
}

fn api_limit(path: &str) -> Option<(f64, usize)> {
    match path {
        "/stats"
        | "/register"
        | "/loginAlert"
        | "/verifyTotp"
        | "/deleteRecords"
        | "/downloadKeyFile"
        | "/setTotp"
        | "/setLoginAlertSettings"
        | "/setWhitelistSettings"
        | "/importByFile" => Some((0.5, 5)),
        "/recoverPassword" => Some((0.2, 5)),
        "/login" => Some((0.01, 5)),
        _ => None,
    }
}

fn non_private(ip: &str) -> Option<IpAddr> {
    let ip = IpAddr::from_str(ip).ok()?;
    const PRIVATE_NETS: &[&str] = &[
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "100.64.0.0/10",
        "0.0.0.0/8",
        "::1/128",
        "fc00::/7",
        "fe80::/10",
    ];
    for net in PRIVATE_NETS {
        if IpNet::from_str(net).map(|n| n.contains(&ip)).unwrap_or(false) {
            return None;
        }
    }
    Some(ip)
}

fn extract_ip(headers: &HeaderMap, fallback: Option<IpAddr>) -> Option<IpAddr> {
    for name in [
        "cf-connecting-ip",
        "true-client-ip",
        "x-real-ip",
        "x-forwarded-for",
        "forwarded",
        "via",
    ] {
        let Some(value) = headers.get(name).and_then(|v| v.to_str().ok()) else {
            continue;
        };
        match name {
            "x-forwarded-for" => {
                for part in value.split(',') {
                    if let Some(ip) = non_private(part.trim()) {
                        return Some(ip);
                    }
                }
            }
            "forwarded" => {
                let re = Regex::new(r#"for="?([^";]+)"?"#).unwrap();
                if let Some(cap) = re.captures(value) {
                    if let Some(ip) = non_private(cap[1].trim()) {
                        return Some(ip);
                    }
                }
            }
            _ => {
                if let Some(ip) = non_private(value.trim()) {
                    return Some(ip);
                }
            }
        }
    }
    fallback
}

fn cors_origin_allowed(origin: &str, cfg: &crate::config::CorsConfig) -> bool {
    cfg.allowed_origins.iter().any(|o| o == origin)
}

fn apply_cors(headers: &mut HeaderMap, origin: &str, cfg: &crate::config::CorsConfig) {
    if !cors_origin_allowed(origin, cfg) {
        return;
    }
    if let Ok(value) = HeaderValue::from_str(origin) {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    headers.insert(ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    headers.insert(
        ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Link"),
    );
    headers.insert(VARY, HeaderValue::from_static("Origin"));
}

/// 预检请求：OPTIONS + Access-Control-Request-Method（与 rs/cors 判定一致）
fn is_preflight(req: &Request<axum::body::Body>) -> bool {
    req.method() == Method::OPTIONS && req.headers().contains_key(ACCESS_CONTROL_REQUEST_METHOD)
}

/// 对应 rs/cors 的 handlePreflight：origin / 请求方法 / 请求头任一不合法时不回任何 CORS 头。
fn preflight_response(req: &Request<axum::body::Body>, cfg: &crate::config::CorsConfig) -> Response {
    let mut resp = Response::new(axum::body::Body::empty());
    *resp.status_mut() = StatusCode::NO_CONTENT;

    let origin = req
        .headers()
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let method_ok = req
        .headers()
        .get(ACCESS_CONTROL_REQUEST_METHOD)
        .and_then(|v| v.to_str().ok())
        .map(|m| cfg.allowed_methods.iter().any(|a| a.eq_ignore_ascii_case(m)))
        .unwrap_or(false);
    let headers_ok = req
        .headers()
        .get(ACCESS_CONTROL_REQUEST_HEADERS)
        .and_then(|v| v.to_str().ok())
        .map(|list| {
            list.split(',')
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .all(|h| cfg.allowed_headers.iter().any(|a| a.eq_ignore_ascii_case(h)))
        })
        .unwrap_or(true);
    if !(cors_origin_allowed(origin, cfg) && method_ok && headers_ok) {
        return resp;
    }

    if let Ok(value) = HeaderValue::from_str(origin) {
        resp.headers_mut().insert(ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    resp.headers_mut()
        .insert(ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    resp.headers_mut().insert(
        ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Link"),
    );
    if let Ok(value) = HeaderValue::from_str(&cfg.allowed_methods.join(", ")) {
        resp.headers_mut().insert(ACCESS_CONTROL_ALLOW_METHODS, value);
    }
    if let Ok(value) = HeaderValue::from_str(&cfg.allowed_headers.join(", ")) {
        resp.headers_mut().insert(ACCESS_CONTROL_ALLOW_HEADERS, value);
    }
    resp.headers_mut()
        .append(VARY, HeaderValue::from_static("Origin"));
    resp.headers_mut().append(
        VARY,
        HeaderValue::from_static("Access-Control-Request-Method"),
    );
    resp.headers_mut().append(
        VARY,
        HeaderValue::from_static("Access-Control-Request-Headers"),
    );
    resp
}

pub async fn global_middleware(
    State(state): State<AppState>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let cfg = state.cfg.read().await.clone();

    // 预检请求由 CORS 层直接结束，不进入限流/鉴权（与 rs/cors 包裹 mux 的行为一致）
    if is_preflight(&req) {
        return preflight_response(&req, &cfg.cors);
    }

    let origin = req
        .headers()
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();

    // 对应 Go 版 `sysCors.Handler(mux)`：rs/cors 在进入内层 handler 之前就写好了
    // CORS 头，因此 401（会话异常/过期）、429（限流）、500 等提前返回的错误响应
    // 同样带 Access-Control-Allow-Origin；否则浏览器只会报 CORS 错误，掩盖真实状态码。
    let mut resp = dispatch(state, req, next).await;
    apply_cors(resp.headers_mut(), &origin, &cfg.cors);
    resp
}

// 找回密码仅允许回环地址访问：伪造 X-Forwarded-For 为 127.0.0.1 时，
// extract_ip 会因私网地址过滤而忽略该头，仍取 socket 对端地址。
fn recovery_request_allowed(path: &str, ip: IpAddr) -> bool {
    path != "/recoverPassword" || ip.is_loopback()
}

async fn dispatch(
    state: AppState,
    mut req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let fallback = req
        .extensions()
        .get::<ClientIp>()
        .map(|c| c.0);
    let ip = match extract_ip(req.headers(), fallback) {
        Some(ip) => ip,
        None => return fail(StatusCode::INTERNAL_SERVER_ERROR, "获取IP失败！"),
    };
    req.extensions_mut().insert(ClientIp(ip));

    if !state.rate.allow_ip(&ip.to_string(), 4.0, 20) {
        return fail(StatusCode::TOO_MANY_REQUESTS, "请求频率过快！");
    }
    let path = req.uri().path().to_string();
    if let Some((rate, burst)) = api_limit(&path) {
        if !state.rate.allow_api(&path, rate, burst) {
            return fail(StatusCode::TOO_MANY_REQUESTS, "请求频率过快！");
        }
    }

    // 需求：找回密码先过频率拦截，再限定只有本机可以访问
    if !recovery_request_allowed(&path, ip) {
        eprintln!("[rate_limit] 找回密码拒绝非本机访问: ip={} path={}", ip, path);
        return fail(StatusCode::FORBIDDEN, "找回密码仅允许在本机访问！");
    }

    let mut renew_session_id = None;
    if !public_routes().contains(path.as_str()) {
        let session_id = cookie_value(req.headers(), "sessionId");
        let Some(session_id) = session_id else {
            return fail(StatusCode::UNAUTHORIZED, "会话异常！");
        };
        let Ok(info) = state.session_store.get_info(&session_id).await else {
            return fail(StatusCode::UNAUTHORIZED, "会话异常！");
        };
        let Some(info) = info else {
            return fail(StatusCode::UNAUTHORIZED, "会话异常！");
        };
        if !state.session_store.is_valid(&session_id).await.unwrap_or(false) {
            return fail(StatusCode::UNAUTHORIZED, "会话过期！");
        }
        let username = info
            .get("username")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if username.is_empty() {
            return fail(StatusCode::UNAUTHORIZED, "会话异常！");
        }
        if state.session_store.renew(&session_id).await.is_err() {
            return fail(StatusCode::UNAUTHORIZED, "会话过期！");
        }
        req.extensions_mut().insert(Username(username));
        renew_session_id = Some(session_id);
    }

    let mut resp = next.run(req).await;
    if let Some(id) = renew_session_id {
        let cookie = session_cookie(&state.session_config().await, &id);
        set_cookie(resp.headers_mut(), cookie);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_only_allows_loopback() {
        assert!(recovery_request_allowed("/login", "192.168.1.10".parse().unwrap()));
        assert!(recovery_request_allowed("/recoverPassword", "127.0.0.1".parse().unwrap()));
        assert!(recovery_request_allowed("/recoverPassword", "::1".parse().unwrap()));
        assert!(!recovery_request_allowed("/recoverPassword", "192.168.1.10".parse().unwrap()));
    }
}
