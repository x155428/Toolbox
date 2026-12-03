use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::header::HeaderMap;
use axum::http::{HeaderName, Method};
use axum::response::Response;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::crypto::{
    aes_decrypt, aes_encrypt, b64_decode, b64_encode, bcrypt_hash, bcrypt_verify,
    build_key_file, derive_ecdh_aes_key, encrypt_outer_response, generate_ecdh_keypair,
    generate_rsa_keypair, master_key_from_rsa, parse_rsa_public_key_pem, public_key_pem,
};
use crate::db;
use crate::middleware::{ClientIp, Username};
use crate::models::{
    ChangeMasterKeyRequest, EncryptedUserData, LoginRequest, RegisterRequest, UpdatePasswordRequest,
};
use crate::response::{business_error, fail_code, ok, ok_no_data};
use crate::session::{cookie_value, delete_cookie, expire_cookie, session_cookie, set_cookie};
use crate::state::AppState;
use crate::utils::{decode_encrypted_json, generate_totp, ip_in_whitelist, send_login_alert};

use super::{decrypt_request, parse_json};

pub async fn get_aes_key(State(state): State<AppState>, body: Bytes) -> Response {
    let req: Value = match parse_json(&body) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "请求异常！"),
    };
    let Some(client_pub) = req.get("clientPublicKeyBase64").and_then(Value::as_str) else {
        return fail_code(400, "请求异常！");
    };
    if client_pub.is_empty() {
        return fail_code(400, "请求异常！");
    }
    let (secret, server_pub) = match generate_ecdh_keypair() {
        Ok(v) => v,
        Err(_) => return fail_code(500, "服务端异常！"),
    };
    let key = match derive_ecdh_aes_key(client_pub, &secret) {
        Ok(k) => Zeroizing::new(k),
        Err(_) => return fail_code(400, "服务端异常！"),
    };
    state.set_tmp_key(key).await;
    ok("ok", Some(json!(server_pub)))
}

fn encrypted_user_data(user: &EncryptedUserData) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(user)?;
    Ok(json)
}

async fn sync_user_config(state: &AppState, username: &str) {
    let db = state.db.lock().await;
    if let Ok(Some(blob)) = db::get_mail_blob(&db, username) {
        if let Ok(storage) = serde_json::from_slice::<Value>(&blob) {
            let encrypt_secret = storage
                .get("encryptSecret")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(data) = storage.get("data") {
                let config_bytes = if encrypt_secret {
                    let text = data.as_str().unwrap_or("").trim_matches('"');
                    b64_decode(text)
                        .ok()
                        .and_then(|c| crate::utils::dpapi_decrypt(&c).ok())
                } else {
                    serde_json::to_vec(data).ok()
                };
                if let Some(bytes) = config_bytes {
                    if let Ok(config) = serde_json::from_slice::<crate::models::MailGlobalConfig>(&bytes) {
                        *state.mail.write().await = config;
                    }
                }
            }
        }
    }
    if let Ok(Some((enabled, ips, action))) = db::get_whitelist(&db, username) {
        *state.whitelist.write().await = crate::models::WhitelistConfig {
            enabled,
            whitelist: ips.split(',').map(|s| s.to_string()).collect(),
            action_outside_whitelist: action,
        };
    }
}

pub async fn register(State(state): State<AppState>, body: Bytes) -> Response {
    // 与 Go 版一致：先做单用户限制检查，再解析请求体
    {
        let db = state.db.lock().await;
        match db::user_count(&db) {
            Ok(count) if count > 0 => {
                return fail_code(400, "已有用户注册，目前单用户模式下不允许再次注册");
            }
            Ok(_) => {}
            Err(_) => return fail_code(500, "数据库查询失败"),
        }
    }
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return fail_code(500, format!("解密注册信息失败: {}", e)),
    };
    let req: RegisterRequest = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(e) => return fail_code(500, format!("解析 JSON 注册数据失败: {}", e)),
    };
    let (private, public) = match generate_rsa_keypair() {
        Ok(v) => v,
        Err(_) => return fail_code(500, "生成密钥对失败"),
    };
    let mut custom_info = req.custom_info.clone();
    let aes_key = match master_key_from_rsa(&public, &mut custom_info) {
        Ok(k) => Zeroizing::new(k),
        Err(_) => return fail_code(500, "生成 AES 密钥失败"),
    };
    let password_hash = bcrypt_hash(&req.password).unwrap_or_default();
    let user_data = EncryptedUserData {
        user_info: custom_info.clone(),
        user_passwd: req.password.clone(),
        aes_key: b64_encode(&aes_key),
    };
    let user_json = Zeroizing::new(encrypted_user_data(&user_data).unwrap_or_default());
    let (nonce, ciphertext) = match aes_encrypt(&aes_key, &user_json) {
        Ok(v) => v,
        Err(_) => return fail_code(500, "加密重要数据失败"),
    };
    let public_key = public_key_pem(&public).unwrap_or_default();
    {
        let db = state.db.lock().await;
        if let Err(e) = db::insert_user(
            &db,
            &req.username,
            &password_hash,
            &public_key,
            &nonce,
            &ciphertext,
        ) {
            return fail_code(500, format!("保存注册信息失败: {}", e));
        }
    }
    let pem = match build_key_file(&private, &public, &aes_key) {
        Ok(v) => Zeroizing::new(v),
        Err(_) => return fail_code(500, "生成密钥文件失败"),
    };
    let key = state.tmp_key().await;
    let (iv, encrypted_pem) = match encrypt_outer_response(&key, pem.as_bytes()) {
        Ok(v) => v,
        Err(_) => return fail_code(500, "AES 加密 PEM 数据失败"),
    };
    ok(
        "Success",
        Some(json!({
            "iv": iv,
            "encryptedPEM": encrypted_pem,
            "RegisterStatus": {"status": 200, "message": "注册成功"}
        })),
    )
}

// @Description: 找回密码：用注册时填写的自定义信息重新推导主密钥，
//               解密服务端保存的用户数据并返回原密码（响应同样用临时密钥加密）。
pub async fn recover_password(
    State(state): State<AppState>,
    method: Method,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return fail_code(405, "只允许 POST 请求");
    }
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("请求数据异常：{}", e)),
    };
    let req: Value = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "请求数据解析失败"),
    };
    let Some(username) = req.get("username").and_then(Value::as_str) else {
        return business_error("用户名不能为空");
    };
    let mut custom_info: Vec<String> = req
        .get("customInfo")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if custom_info.is_empty() {
        return business_error("请填写注册时设置的自定义信息");
    }

    let meta = {
        let db = state.db.lock().await;
        db::get_user_meta(&db, username)
    };
    let Some(meta) = meta.ok().flatten() else {
        return business_error("用户名或验证信息错误");
    };
    let Ok(public) = parse_rsa_public_key_pem(&meta.public_key) else {
        return business_error("账户数据异常，无法找回");
    };
    let Ok(key) = master_key_from_rsa(&public, &mut custom_info) else {
        return business_error("账户数据异常，无法找回");
    };
    let Ok(decrypted) = aes_decrypt(&key, &meta.nonce, &meta.ciphertext) else {
        return business_error("验证信息不正确，请检查自定义信息是否与注册时一致");
    };
    let decrypted = Zeroizing::new(decrypted);
    let Ok(user_data) = serde_json::from_slice::<EncryptedUserData>(&decrypted) else {
        return business_error("账户数据异常，无法找回");
    };
    if user_data.user_passwd.is_empty() {
        return business_error("该账户没有可找回的密码，请使用密钥文件登录");
    }
    let tmp_key = state.tmp_key().await;
    let Ok((iv, encrypted_password)) =
        encrypt_outer_response(&tmp_key, user_data.user_passwd.as_bytes())
    else {
        return fail_code(500, "服务端加密失败");
    };
    ok(
        "Success",
        Some(json!({ "iv": iv, "encryptedPassword": encrypted_password })),
    )
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(client_ip): Extension<ClientIp>,
    body: Bytes,
) -> Response {
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return business_error(format!("解密请求数据失败: {}", e)),
    };
    let req_data: LoginRequest = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(e) => return business_error(format!("解析请求数据失败: {}", e)),
    };
    let hash = {
        let db = state.db.lock().await;
        db::get_password_hash(&db, &req_data.username)
    };
    let hash = match hash {
        Ok(Some(h)) => h,
        // Go 版对查询不到用户/查询异常统一返回“用户名或密码错误”
        Ok(None) | Err(_) => return business_error("用户名或密码错误"),
    };
    if !bcrypt_verify(&req_data.password, &hash) {
        return business_error("用户名或密码错误！");
    }

    sync_user_config(&state, &req_data.username).await;
    let totp_active = {
        let db = state.db.lock().await;
        db::totp_is_active(&db, &req_data.username).unwrap_or(false)
    };
    // Go 版无论是否启用 TOTP 都会把密码认证状态置为已认证，
    // 只有启用 TOTP 时才启动 1 分钟自动清理定时器
    state
        .mark_password_authed(&req_data.username, totp_active)
        .await;
    if totp_active {
        let mut resp = ok_no_data("TOTP");
        let cfg = state.session_config().await;
        set_cookie(resp.headers_mut(), delete_cookie(&cfg));
        return resp;
    }

    let ip = client_ip.0.to_string();
    let whitelist = state.whitelist.read().await.clone();
    if whitelist.enabled {
        let allowed = match ip_in_whitelist(&ip, &whitelist.whitelist) {
            Ok(v) => v,
            Err(_) => return fail_code(500, "检查白名单失败"),
        };
        if !allowed {
            match whitelist.action_outside_whitelist.as_str() {
                "block" => {
                    let mut resp = fail_code(403, "非法请求！");
                    let cfg = state.session_config().await;
                    set_cookie(resp.headers_mut(), delete_cookie(&cfg));
                    return resp;
                }
                "alert" => {
                    let s = state.clone();
                    let user = req_data.username.clone();
                    tokio::spawn(async move { send_login_alert(&s, &user, &ip).await });
                }
                _ => {}
            }
        }
    }

    let existing_id = cookie_value(&headers, "sessionId");
    if let Some(id) = existing_id {
        if state.session_store.is_valid(&id).await.unwrap_or(false) {
            if state.session_store.renew(&id).await.is_ok() {
                let mut resp = ok_no_data("ok");
                let cfg = state.session_config().await;
                set_cookie(resp.headers_mut(), session_cookie(&cfg, &id));
                return resp;
            }
        }
    }
    match state.session_store.create(&req_data.username).await {
        Ok(id) => {
            let mut resp = ok_no_data("Success");
            let cfg = state.session_config().await;
            set_cookie(resp.headers_mut(), session_cookie(&cfg, &id));
            resp
        }
        Err(_) => business_error("创建会话失败"),
    }
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Extension(user): Extension<Username>,
) -> Response {
    let Some(id) = cookie_value(&headers, "sessionId") else {
        let mut resp = fail_code(401, "session失效！");
        let cfg = state.session_config().await;
        set_cookie(resp.headers_mut(), delete_cookie(&cfg));
        return resp;
    };
    if let Err(e) = state.session_store.delete(&id).await {
        return fail_code(500, format!("获取session信息失败: {}", e));
    }
    // Go 版：清除登录标志（含白名单、全局邮件配置），再清除会话与密钥
    state.init_sync_user_config_cleanup(&user.0).await;
    state.clear_user_key().await;
    let mut resp = ok_no_data("ok");
    let cfg = state.session_config().await;
    set_cookie(resp.headers_mut(), delete_cookie(&cfg));
    resp.headers_mut().insert(
        HeaderName::from_static("clear-site-data"),
        axum::http::HeaderValue::from_static("*"),
    );
    resp
}

pub async fn check_session(Extension(user): Extension<Username>) -> Response {
    ok(
        "ok",
        Some(json!({"username": user.0, "isLogin": true})),
    )
}

#[derive(serde::Deserialize)]
struct TotpVerifyRequest {
    #[serde(default)]
    username: String,
    #[serde(default)]
    code: String,
}

pub async fn verify_totp(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return business_error(format!("解密数据失败: {}", e)),
    };
    let req: TotpVerifyRequest = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(e) => return business_error(format!("请求体格式错误: {}", e)),
    };
    if !state.is_password_authed(&req.username).await {
        // Go 版此处使用 HttpOnly + Expires 的过期 Cookie
        let mut resp = business_error("请先密码认证");
        set_cookie(resp.headers_mut(), expire_cookie());
        return resp;
    }
    let params = {
        let db = state.db.lock().await;
        db::get_totp_verify_params(&db, &req.username)
    };
    let valid = match params {
        Ok(Some((secret, period, digits))) => {
            generate_totp(&secret, period, digits).map(|c| c == req.code).unwrap_or(false)
        }
        _ => false,
    };
    if !valid {
        return business_error("TOTP验证失败");
    }
    state.stop_login_timer(&req.username).await;
    let existing = cookie_value(&headers, "sessionId");
    if let Some(id) = existing {
        if state.session_store.is_valid(&id).await.unwrap_or(false) {
            if state.session_store.renew(&id).await.is_ok() {
                // Go 版 Save 会重新下发 cookie
                let mut resp = ok_no_data("ok");
                let cfg = state.session_config().await;
                set_cookie(resp.headers_mut(), session_cookie(&cfg, &id));
                return resp;
            }
        }
    }
    match state.session_store.create(&req.username).await {
        Ok(id) => {
            let mut resp = ok_no_data("Success");
            let cfg = state.session_config().await;
            set_cookie(resp.headers_mut(), session_cookie(&cfg, &id));
            resp
        }
        Err(_) => business_error("创建会话失败"),
    }
}

pub async fn update_password(
    State(state): State<AppState>,
    Extension(_user): Extension<Username>,
    method: Method,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return fail_code(405, "只允许 POST 请求");
    }
    if state.user_key().await.is_empty() {
        return fail_code(500, "主密钥未配置！");
    }
    let key = match state.user_key_bytes().await {
        Ok(k) => k,
        Err(_) => return fail_code(500, "服务端异常"),
    };
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return fail_code(500, format!("请求数据异常： {}", e)),
    };
    let req: UpdatePasswordRequest = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(_) => return fail_code(400, "请求数据解析失败"),
    };
    if req.username.is_empty() {
        return fail_code(400, "用户名不能为空");
    }
    if req.old_password.is_empty() {
        return fail_code(400, "旧密码不能为空");
    }
    if req.new_password.is_empty() {
        return fail_code(400, "新密码不能为空");
    }
    let hash = {
        let db = state.db.lock().await;
        db::get_password_hash(&db, &req.username)
    };
    let hash = match hash {
        Ok(Some(h)) => h,
        _ => return fail_code(500, "数据库查询失败"),
    };
    if !bcrypt_verify(&req.old_password, &hash) {
        return fail_code(500, "校验失败！");
    }
    let new_hash = match bcrypt_hash(&req.new_password) {
        Ok(h) => h,
        Err(_) => return fail_code(500, "服务端异常"),
    };
    let meta = {
        let db = state.db.lock().await;
        db::get_user_meta(&db, &req.username)
    };
    let meta = match meta {
        Ok(Some(m)) => m,
        _ => return fail_code(500, "数据库查询失败"),
    };
    let result = async {
        let decrypted = Zeroizing::new(aes_decrypt(&key, &meta.nonce, &meta.ciphertext)?);
        let mut user_data: EncryptedUserData = serde_json::from_slice(&decrypted)?;
        user_data.user_passwd = req.new_password.clone();
        let user_json = Zeroizing::new(serde_json::to_vec(&user_data)?);
        let (nonce, ciphertext) = aes_encrypt(&key, &user_json)?;
        let db = state.db.lock().await;
        db::update_register_info(
            &db,
            &req.username,
            &new_hash,
            &meta.public_key,
            &nonce,
            &ciphertext,
        )?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    match result {
        Ok(_) => ok("Success", Some(json!("密码更新成功"))),
        Err(_) => fail_code(500, "服务端异常"),
    }
}

/// 与 Go 版 encryptField 一致：空字符串保持为空，否则用新主密钥重新加密为 {iv,data}
fn reencrypt_field(raw: &str, old_key: &[u8], new_key: &[u8]) -> Result<String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    let plain = decode_encrypted_json(raw, old_key)?;
    let (iv, data) = aes_encrypt(new_key, &plain)?;
    Ok(json!({"iv": b64_encode(&iv), "data": b64_encode(&data)}).to_string())
}

/// 对应 Go 版 updateSavedData / processBatch：
/// - 逐条独立处理 chose_encrypt 与 key（互不依赖，空值保持为空）
/// - 单个字段解密/加密失败只跳过该行，不影响其它行
/// - 每 500 条一个事务
async fn reencrypt_records(
    state: AppState,
    old_key: Zeroizing<Vec<u8>>,
    new_key: Zeroizing<Vec<u8>>,
) {
    const BATCH_SIZE: i64 = 500;
    let result = async {
        let mut last_id = 0i64;
        let mut total = 0usize;
        let mut updated = 0usize;
        let mut skipped = 0usize;
        loop {
            // 查询与写入分开加锁，避免长时间占用连接
            let rows = {
                let db = state.db.lock().await;
                db::iter_reencrypt_rows(&db, last_id, BATCH_SIZE)?
            };
            if rows.is_empty() {
                break;
            }
            let mut updates: Vec<(i64, String, String)> = Vec::with_capacity(rows.len());
            for row in rows {
                last_id = row.id.max(last_id);
                total += 1;
                // Go 版将 NULL 扫描到 string 会失败，整行跳过
                let (Some(chose_raw), Some(key_raw)) = (row.chose_encrypt, row.key) else {
                    eprintln!("[-] 主密钥轮换跳过记录 {}: 字段为空(NULL)", row.id);
                    skipped += 1;
                    continue;
                };
                let chose = match reencrypt_field(&chose_raw, &old_key, &new_key) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("[-] 解密 chose_encrypt 失败(id={}): {}", row.id, e);
                        skipped += 1;
                        continue;
                    }
                };
                let key = match reencrypt_field(&key_raw, &old_key, &new_key) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("[-] 解密 key 失败(id={}): {}", row.id, e);
                        skipped += 1;
                        continue;
                    }
                };
                updates.push((row.id, chose, key));
            }
            {
                let db = state.db.lock().await;
                let tx = db.unchecked_transaction()?;
                for (id, chose, key) in &updates {
                    // 与 Go 版一致：单条更新失败只跳过该条，事务最终仍然提交
                    match tx.execute(
                        "UPDATE input_data SET chose_encrypt=?1, \"key\"=?2, updated_at=CURRENT_TIMESTAMP WHERE id=?3",
                        rusqlite::params![chose, key, id],
                    ) {
                        Ok(_) => updated += 1,
                        Err(e) => eprintln!("[-] 更新记录失败(id={}): {}", id, e),
                    }
                }
                tx.commit()?;
            }
        }
        eprintln!(
            "[+] 数据库更新完成，共查询 {} 条，成功更新 {} 条，跳过 {} 条",
            total, updated, skipped
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if let Err(e) = result {
        eprintln!("[-] 主密钥轮换失败: {}", e);
    }
}

pub async fn change_master_key(
    State(state): State<AppState>,
    method: Method,
    body: Bytes,
) -> Response {
    if method != Method::POST {
        return fail_code(405, "只允许 POST 请求");
    }
    let plaintext = match decrypt_request(&state, &body).await {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解密请求数据失败: {}", e)),
    };
    let req: ChangeMasterKeyRequest = match parse_json(&plaintext) {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解析解密后的数据失败: {}", e)),
    };
    if req.old_master_key.is_empty() {
        return fail_code(400, "原主密钥不能为空");
    }
    let old_key = match hex::decode(&req.old_master_key) {
        Ok(k) => Zeroizing::new(k),
        Err(e) => return fail_code(400, format!("密钥格式错误: {}", e)),
    };
    let meta = {
        let db = state.db.lock().await;
        db::get_user_meta(&db, &req.username)
    };
    let meta = match meta {
        Ok(Some(m)) => m,
        _ => return fail_code(500, "获取用户信息失败"),
    };
    let decrypted = match aes_decrypt(&old_key, &meta.nonce, &meta.ciphertext) {
        Ok(v) => Zeroizing::new(v),
        Err(e) => return fail_code(401, format!("原主密钥不正确，解密失败: {}", e)),
    };
    let user_data: EncryptedUserData = match serde_json::from_slice(&decrypted) {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解析解密后的数据失败：{}", e)),
    };
    let old_hex = hex::encode(b64_decode(&user_data.aes_key).unwrap_or_default());
    if user_data.user_passwd != req.password || old_hex != req.old_master_key {
        return fail_code(401, "信息有误，验证失败");
    }
    let (private, public) = match generate_rsa_keypair() {
        Ok(v) => v,
        Err(_) => return fail_code(500, "生成密钥对失败"),
    };
    let mut info = user_data.user_info.clone();
    let new_key = match master_key_from_rsa(&public, &mut info) {
        Ok(k) => Zeroizing::new(k),
        Err(_) => return fail_code(500, "生成 AES 密钥失败"),
    };
    let new_hash = bcrypt_hash(&req.password).unwrap_or_default();
    let new_data = EncryptedUserData {
        user_info: info,
        user_passwd: req.password.clone(),
        aes_key: b64_encode(&new_key),
    };
    let new_data_json = Zeroizing::new(serde_json::to_vec(&new_data).unwrap_or_default());
    let (nonce, ciphertext) = match aes_encrypt(&new_key, &new_data_json) {
        Ok(v) => v,
        Err(_) => return fail_code(500, "加密重要数据失败"),
    };
    let public_key = public_key_pem(&public).unwrap_or_default();
    {
        let db = state.db.lock().await;
        if let Err(e) = db::update_register_info(
            &db,
            &req.username,
            &new_hash,
            &public_key,
            &nonce,
            &ciphertext,
        ) {
            return fail_code(500, format!("更新数据库失败: {}", e));
        }
    }
    let state_bg = state.clone();
    let new_key_for_bg = Zeroizing::new(new_key.to_vec());
    tokio::spawn(async move { reencrypt_records(state_bg, old_key, new_key_for_bg).await });
    let pem = match build_key_file(&private, &public, &new_key) {
        Ok(v) => Zeroizing::new(v),
        Err(_) => return fail_code(500, "生成密钥文件失败"),
    };
    let tmp = state.tmp_key().await;
    let (iv, encrypted_pem) = match encrypt_outer_response(&tmp, pem.as_bytes()) {
        Ok(v) => v,
        Err(_) => return fail_code(500, "AES 加密 PEM 数据失败"),
    };
    ok(
        "原主密钥验证成功",
        Some(json!({
            "iv": iv,
            "encryptedPEM": encrypted_pem,
            "RegisterStatus": {"status": 200, "message": "主密钥更新成功"}
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_info_order_does_not_affect_recovery() {
        let (_, public) = generate_rsa_keypair().unwrap();
        let mut register_info = vec!["second".to_string(), "first".to_string()];
        let key = master_key_from_rsa(&public, &mut register_info).unwrap();
        let data = EncryptedUserData {
            user_info: register_info.clone(),
            user_passwd: "recovered-secret".to_string(),
            aes_key: b64_encode(&key),
        };
        let (nonce, ciphertext) = aes_encrypt(&key, &serde_json::to_vec(&data).unwrap()).unwrap();

        let mut recover_info = vec!["first".to_string(), "second".to_string()];
        let recover_key = master_key_from_rsa(&public, &mut recover_info).unwrap();
        let decrypted = aes_decrypt(&recover_key, &nonce, &ciphertext).unwrap();
        let recovered: EncryptedUserData = serde_json::from_slice(&decrypted).unwrap();
        assert_eq!(recovered.user_passwd, "recovered-secret");

        let mut wrong_info = vec!["first".to_string()];
        let wrong_key = master_key_from_rsa(&public, &mut wrong_info).unwrap();
        assert!(aes_decrypt(&wrong_key, &nonce, &ciphertext).is_err());
    }
}
