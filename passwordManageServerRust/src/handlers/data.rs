use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::header::{HeaderMap, HeaderValue, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use chrono::Local;
use serde::Deserialize;
use serde_json::{json, Value};
use zeroize::Zeroizing;


use crate::db::{self, DbConn, RecordQuery};
use crate::models::{DeleteRecordsRequest, InputData};
use crate::response::{fail_code, ok, ok_no_data, ApiBody};
use crate::state::AppState;
use crate::utils::{analyze_password_strength, decode_encrypted_json, decrypt_record_field};
use crate::xlsx::build_xlsx;

use super::{decrypt_request, parse_json};

#[derive(Deserialize)]
pub struct QueryParams {
    #[serde(default)]
    page: Option<String>,
    #[serde(default, rename = "pageSize")]
    page_size: Option<String>,
    #[serde(default, rename = "appName")]
    app_name: Option<String>,
    #[serde(default, rename = "userName")]
    user_name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    tags: Option<String>,
}

fn parse_positive(value: Option<String>, default: i64) -> i64 {
    match value.and_then(|v| v.trim().parse::<i64>().ok()) {
        Some(v) if v > 0 => v,
        _ => default,
    }
}

#[derive(Deserialize)]
pub struct IdParam {
    id: Option<String>,
}

fn check_body_size(headers: &HeaderMap, max: usize) -> Option<Response> {
    if let Some(len) = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
    {
        if len > max {
            return Some(fail_code(413, "请求数据最大20M！"));
        }
    }
    None
}

pub async fn save_secret(
    State(state): State<AppState>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(resp) = check_body_size(&headers, 20 * 1024 * 1024) {
        return resp;
    }
    if body.is_empty() {
        return fail_code(400, "请求数据为空！");
    }
    if method != Method::POST {
        return fail_code(405, "仅支持POST请求");
    }
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(_) => return fail_code(400, "服务端解密失败"),
    };
    let value: Value = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "解析数据失败"),
    };
    let data: InputData = match serde_json::from_value(value.clone()) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "解析数据失败"),
    };
    // 与 Go 版一致：仅当 id 字段存在且能解析为整数时才按更新处理；
    // id 为 null / 其它类型时按新增处理。
    let id = match value.get("id") {
        Some(Value::Number(n)) => n.as_i64(),
        _ => None,
    };
    let result = {
        let db = state.db.lock().await;
        match id {
            Some(id) => db::update_record(&db, id, &data).map_err(|e| format!("更新数据出错: {}", e)),
            None => db::insert_record(&db, &data).map_err(|e| format!("保存数据出错: {}", e)),
        }
    };
    if let Err(msg) = result {
        return fail_code(500, msg);
    }
    if analyze_password_strength(&state).await.is_err() {
        return fail_code(500, "数据已保存，但服务端无主密钥，分析密钥强度失败");
    }
    ok_no_data("Success")
}

pub async fn query_data(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Response {
    let page = parse_positive(params.page.clone(), 1);
    let page_size = parse_positive(params.page_size.clone(), 10);
    let tags: Vec<String> = params
        .tags
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let query = RecordQuery {
        page,
        page_size,
        app_name: params.app_name.unwrap_or_default(),
        user_name: params.user_name.unwrap_or_default(),
        url: params.url.unwrap_or_default(),
        tags,
    };
    let db = state.db.lock().await;
    match db::query_records(&db, &query) {
        Ok((records, total)) => {
            let data: Value = if records.is_empty() {
                Value::Null
            } else {
                serde_json::to_value(records).unwrap_or(Value::Null)
            };
            ok("Success", Some(json!({"data": data, "total": total})))
        }
        Err(_) => fail_code(500, "查询失败！"),
    }
}

pub async fn delete_records(
    State(state): State<AppState>,
    body: Bytes,
) -> Response {
    let req: DeleteRecordsRequest = match parse_json(&body) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "解析请求出错"),
    };
    if req.ids.is_empty() {
        return fail_code(400, "请求数据异常！");
    }
    let db = state.db.lock().await;
    if let Err(e) = db::delete_records(&db, &req.ids) {
        return fail_code(500, format!("删除失败: {}", e));
    }
    ok_no_data("Success")
}

pub async fn download_key_file(
    State(state): State<AppState>,
    method: Method,
    Query(params): Query<IdParam>,
) -> Response {
    if method != Method::GET {
        return fail_code(405, "只允许 GET 请求");
    }
    let Some(id_str) = params.id else {
        return fail_code(400, "缺少id参数");
    };
    let Ok(id) = id_str.parse::<i64>() else {
        return fail_code(502, "id参数格式错误");
    };
    let record = {
        let db = state.db.lock().await;
        db::get_key_file_record(&db, id)
    };
    let (key_file, chose_encrypt, key) = match record {
        Ok(Some(v)) => v,
        Ok(None) => return fail_code(502, "未找到对应记录"),
        Err(_) => return fail_code(502, "查询失败"),
    };
    // Go 版：key_file 为 NULL 时直接返回“key_file值为空”
    let Some(key_file) = key_file else {
        return fail_code(502, "key_file值为空");
    };
    ok(
        "Success",
        Some(json!({
            "key_file": key_file,
            "chose_encrypt": chose_encrypt,
            "key": key
        })),
    )
}

pub async fn import_by_file(
    State(state): State<AppState>,
    method: Method,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return fail_code(405, "仅支持POST方法");
    }
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解密数据失败: {}", e)),
    };
    let records: Vec<InputData> = match parse_json(&plaintext) {
        Ok(v) => v,
        // 用 {:#} 输出完整错误链，便于定位是哪个字段不合法
        Err(e) => return fail_code(400, format!("解析 JSON 数据失败: {:#}", e)),
    };
    let db = state.db.lock().await;
    if let Err(e) = db::batch_insert_records(&db, &records) {
        return fail_code(500, format!("保存数据出错: {}", e));
    }
    ok_no_data("Success")
}

/// 导出时把 key_file 中用记录密钥加密的 content 解密为 Base64 明文，
/// 便于导入端用新的记录密钥重新加密；解析或解密失败时保留原值。
fn plain_key_file(raw: &str, record_key: &[u8]) -> String {
    let raw = raw.trim();
    if raw.is_empty() || raw == "null" {
        return String::new();
    }
    let Ok(mut value) = serde_json::from_str::<Value>(raw) else {
        return raw.to_string();
    };
    let (iv, data) = match value.get("content") {
        Some(Value::Object(map)) => (
            map.get("iv").and_then(Value::as_str).unwrap_or_default().to_string(),
            map.get("data").and_then(Value::as_str).unwrap_or_default().to_string(),
        ),
        _ => (String::new(), String::new()),
    };
    if iv.is_empty() || data.is_empty() {
        return value.to_string();
    }
    let decrypted = (|| -> Result<Vec<u8>> {
        Ok(crate::crypto::aes_decrypt(
            record_key,
            &crate::crypto::b64_decode(&iv)?,
            &crate::crypto::b64_decode(&data)?,
        )?)
    })();
    if let Ok(plain) = decrypted {
        value["content"] = Value::String(crate::crypto::b64_encode(&plain));
    }
    value.to_string()
}

fn export_rows(db: &DbConn, user_key: &[u8]) -> Result<Vec<Vec<String>>> {
    let mut rows = vec![vec![
        "name".to_string(),
        "username".to_string(),
        "password".to_string(),
        "url".to_string(),
        "notes".to_string(),
        "tags".to_string(),
        "key_file".to_string(),
    ]];
    let mut last = 0i64;
    loop {
        let batch = db::iter_export_records(db, last, 1000)?;
        if batch.is_empty() {
            break;
        }
        for (rowid, row) in batch {
            last = rowid;
            let result = (|| -> Result<Vec<String>> {
                let get_str = |k: &str| row.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                let get_bool = |k: &str| row.get(k).and_then(Value::as_bool).unwrap_or(false);
                // 与 Go 版 queryWorker 一致：先解密 key（失败则整行跳过），再解析 chose_encrypt
                let key_raw = get_str("key");
                let key_hex = decode_encrypted_json(&key_raw, user_key)?;
                let record_key = Zeroizing::new(hex::decode(
                    String::from_utf8_lossy(&key_hex).as_bytes(),
                )?);
                let chose_raw = get_str("chose_encrypt");
                let algo = String::from_utf8_lossy(&decode_encrypted_json(&chose_raw, user_key)?)
                    .to_string();
                // 与 Go 版 decryptWorker 一致：
                // - AES-GCM：所有字段都用记录密钥解密，解密失败则整行丢弃
                // - 其它算法：只把 password 替换为占位文本，其余字段保留数据库原文（不解密）
                if algo != "AES-GCM" {
                    return Ok(vec![
                        get_str("app_name"),
                        get_str("username"),
                        format!("[不支持的加密方法: {}]", algo),
                        get_str("url"),
                        get_str("notes"),
                        get_str("tags"),
                        get_str("key_file"),
                    ]);
                }
                let decrypt_field_with_record_key = |name: &str, enc_flag: &str| -> Result<String> {
                    let raw = get_str(name);
                    if !get_bool(enc_flag) || raw.is_empty() {
                        return Ok(raw);
                    }
                    Ok(
                        String::from_utf8_lossy(&decode_encrypted_json(&raw, &record_key)?)
                            .to_string(),
                    )
                };
                let password_raw = get_str("password");
                let password = if password_raw.is_empty() {
                    String::new()
                } else {
                    String::from_utf8_lossy(&decrypt_record_field(
                        &password_raw,
                        &record_key,
                        true,
                    )?)
                    .to_string()
                };
                Ok(vec![
                    decrypt_field_with_record_key("app_name", "is_app_name_encrypted")?,
                    decrypt_field_with_record_key("username", "is_username_encrypted")?,
                    password,
                    decrypt_field_with_record_key("url", "is_url_encrypted")?,
                    decrypt_field_with_record_key("notes", "is_notes_encrypted")?,
                    decrypt_field_with_record_key("tags", "is_tags_encrypted")?,
                    plain_key_file(&get_str("key_file"), &record_key),
                ])
            })();
            match result {
                Ok(row) => rows.push(row),
                Err(e) => eprintln!("[-] 导出跳过记录 {}: {}", rowid, e),
            }
        }
    }
    Ok(rows)
}

fn percent_encode_utf8(input: &str) -> String {
    let mut out = String::new();
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

pub async fn export_all(
    State(state): State<AppState>,
    method: Method,
) -> Response {
    if method != Method::GET {
        return fail_code(405, "仅支持GET方法");
    }
    if state.user_key().await.is_empty() {
        return fail_code(400, "服务端无密钥！");
    }
    let key = match state.user_key_bytes().await {
        Ok(k) => k,
        Err(e) => return fail_code(400, format!("用户AES密钥格式错误: {}", e)),
    };
    let rows = {
        let db = state.db.lock().await;
        match export_rows(&db, &key) {
            Ok(rows) => rows,
            Err(e) => return fail_code(500, format!("文件刷新失败: {}", e)),
        }
    };
    // 与 Go 版一致：先写 xlsx 数据，再追加 JSON 结果（Go 的 Encode 会补一个换行）
    let mut body = match build_xlsx(&rows) {
        Ok(v) => v,
        Err(e) => return fail_code(500, format!("文件写入失败: {}", e)),
    };
    let json = serde_json::to_vec(&ApiBody::success("导出完成", None::<Value>)).unwrap_or_default();
    body.extend_from_slice(&json);
    body.push(b'\n');
    let date = Local::now().format("%Y%m%d");
    let mut resp = Response::new(axum::body::Body::from(body));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    );
    // Go 版直接下发 UTF-8 文件名 "密码导出记录_YYYYMMDD.xlsx"；
    // http crate 不允许非 ASCII 头部值，这里改用 RFC 5987 的 filename* 承载中文名。
    let filename = format!("密码导出记录_{}.xlsx", date);
    let header = format!(
        "attachment; filename=\"password_export_{}.xlsx\"; filename*=UTF-8''{}",
        date,
        percent_encode_utf8(&filename)
    );
    if let Ok(value) = HeaderValue::from_str(&header) {
        resp.headers_mut().insert(CONTENT_DISPOSITION, value);
    }
    resp
}

pub async fn update_stats(
    State(state): State<AppState>,
    method: Method,
) -> Response {
    if method != Method::GET {
        return fail_code(405, "只允许 GET 请求");
    }
    if state.user_key().await.is_empty() {
        return fail_code(400, "服务端密钥为空，功能不可用！");
    }
    match analyze_password_strength(&state).await {
        Ok(data) => ok("Success", Some(data)),
        Err(_) => fail_code(500, "统计数据更新失败"),
    }
}

#[cfg(test)]
mod tests {
    use super::plain_key_file;
    use serde_json::{json, Value};

    #[test]
    fn plain_key_file_decrypts_content() {
        let key = [7u8; 32];
        let (iv, cipher) = crate::crypto::aes_encrypt(&key, b"secret-file-bytes").unwrap();
        let raw = json!({
            "name": "a.key",
            "size": 17,
            "type": "text/plain",
            "content": {
                "iv": crate::crypto::b64_encode(&iv),
                "data": crate::crypto::b64_encode(&cipher)
            },
            "fileHash": "h"
        })
        .to_string();

        let out: Value = serde_json::from_str(&plain_key_file(&raw, &key)).unwrap();
        assert_eq!(out["name"], "a.key");
        let plain = crate::crypto::b64_decode(out["content"].as_str().unwrap()).unwrap();
        assert_eq!(plain, b"secret-file-bytes");
    }

    #[test]
    fn plain_key_file_keeps_empty_and_plain_values() {
        assert_eq!(plain_key_file("", &[0u8; 32]), "");
        assert_eq!(plain_key_file("null", &[0u8; 32]), "");
        let raw = r#"{"name":"b","content":""}"#;
        assert_eq!(
            serde_json::from_str::<Value>(&plain_key_file(raw, &[0u8; 32])).unwrap(),
            serde_json::from_str::<Value>(raw).unwrap()
        );
        // 解密失败时保留原值，避免导出直接丢数据
        let broken = json!({"content": {"iv": "bad", "data": "bad"}}).to_string();
        assert_eq!(
            serde_json::from_str::<Value>(&plain_key_file(&broken, &[0u8; 32])).unwrap(),
            serde_json::from_str::<Value>(&broken).unwrap()
        );
    }
}
