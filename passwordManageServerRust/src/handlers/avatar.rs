use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::response::Response;
use base64::Engine;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::db;
use crate::middleware::Username;
use crate::models::AvatarRequest;
use crate::response::{fail_code, ok};
use crate::state::AppState;
use crate::utils::{image_extension, resolve_from_exe};

use super::parse_json;

fn safe_username(username: &str) -> String {
    username
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect()
}

pub async fn get_avatar_and_user(
    State(state): State<AppState>,
    Extension(user): Extension<Username>,
) -> Response {
    let meta = {
        let db = state.db.lock().await;
        db::get_user_meta(&db, &user.0)
    };
    let meta = match meta {
        Ok(Some(m)) => m,
        Ok(None) => {
            return ok(
                "Success",
                Some(json!({"username": user.0, "avatar": "", "size": 0})),
            );
        }
        Err(e) => return fail_code(500, format!("获取用户信息失败: {}", e)),
    };
    let mut avatar = String::new();
    if let Some(path) = meta.avatar_path.as_deref() {
        if !path.is_empty() {
            if let Ok(bytes) = fs::read(path) {
                avatar = base64::engine::general_purpose::STANDARD.encode(bytes);
            }
        }
    }
    ok(
        "Success",
        Some(json!({
            "username": user.0,
            "avatar": avatar,
            "size": meta.avatar_size.unwrap_or(0)
        })),
    )
}

pub async fn update_avatar(
    State(state): State<AppState>,
    Extension(user): Extension<Username>,
    body: Bytes,
) -> Response {
    let req: AvatarRequest = match parse_json(&body) {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解析请求数据失败: {}", e)),
    };
    if req.filename.is_empty() || req.data.is_empty() {
        return fail_code(400, "文件名或图片数据不能为空");
    }
    if let Err(e) = fs::create_dir_all(resolve_from_exe("avatars")) {
        return fail_code(500, format!("创建头像存储目录失败: {}", e));
    }
    let bytes = match base64::engine::general_purpose::STANDARD.decode(req.data.as_bytes()) {
        Ok(v) => v,
        Err(e) => return fail_code(400, format!("解码图片数据失败: {}", e)),
    };
    let Some(ext) = image_extension(&bytes) else {
        return fail_code(400, "不允许的文件类型！");
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let relative_path = format!("avatars/{}_{}.{}", safe_username(&user.0), now, ext);
    let path = resolve_from_exe(&relative_path);
    if let Err(e) = fs::write(&path, &bytes) {
        return fail_code(500, format!("保存图片文件失败: {}", e));
    }
    let result: Result<()> = async {
        let db = state.db.lock().await;
        db::ensure_avatar_columns(&db)?;
        if let Ok(Some(meta)) = db::get_user_meta(&db, &user.0) {
            if let Some(old) = meta.avatar_path {
                if !old.is_empty() && Path::new(&old).exists() {
                    let _ = fs::remove_file(old);
                }
            }
        }
        if !db::user_exists(&db, &user.0)? {
            return Err(anyhow::anyhow!("用户不存在"));
        }
        db::update_avatar(&db, &user.0, &relative_path, req.size)?;
        Ok(())
    }
    .await;
    match result {
        Ok(_) => ok("头像更新成功", None),
        Err(e) if e.to_string() == "用户不存在" => fail_code(404, "用户不存在"),
        Err(e) => fail_code(500, format!("更新头像信息失败: {}", e)),
    }
}
