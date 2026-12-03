pub mod auth;
pub mod avatar;
pub mod data;
pub mod security;
pub mod settings;

use anyhow::{Context, Result};
use axum::extract::Request;
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

use crate::crypto::{aes_decrypt, parse_outer};
use crate::middleware::{ClientIp, Username};
use crate::state::AppState;

pub fn username(req: &Request) -> String {
    req.extensions()
        .get::<Username>()
        .map(|u| u.0.clone())
        .unwrap_or_default()
}

pub fn client_ip(req: &Request) -> String {
    req.extensions()
        .get::<ClientIp>()
        .map(|ip| ip.0.to_string())
        .unwrap_or_default()
}

pub async fn decrypt_request(state: &AppState, body: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let key = state.tmp_key().await;
    let (iv, encrypted) = parse_outer(body)?;
    let plaintext = aes_decrypt(&key, &iv, &encrypted)?;
    Ok(Zeroizing::new(plaintext))
}

pub fn parse_json<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).context("解析 JSON 数据失败")
}
