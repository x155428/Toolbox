use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use elliptic_curve::ecdh::diffie_hellman;
use p521::SecretKey as P521SecretKey;
use pkcs8::{DecodePublicKey, EncodePublicKey, LineEnding};
use rand::rngs::OsRng;
use rsa::pkcs1::{DecodeRsaPublicKey, EncodeRsaPrivateKey};
use rsa::{RsaPrivateKey, RsaPublicKey};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn b64_encode(data: &[u8]) -> String {
    B64.encode(data)
}

pub fn b64_decode(s: &str) -> Result<Vec<u8>> {
    B64.decode(s).context("Base64 解码失败")
}

pub fn aes_encrypt(key: &[u8], plaintext: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| anyhow!("AES 密钥错误: {}", e))?;
    let mut iv = [0u8; 12];
    loop {
        use rand::RngCore;
        OsRng.fill_bytes(&mut iv);
        if iv.iter().any(|b| *b != 0) {
            break;
        }
    }
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&iv), plaintext)
        .map_err(|e| anyhow!("AES 加密失败: {}", e))?;
    Ok((iv.to_vec(), ciphertext))
}

pub fn aes_decrypt(key: &[u8], iv: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>> {
    if key.len() != 32 {
        return Err(anyhow!("AES 密钥长度错误"));
    }
    if ciphertext.len() < 16 {
        return Err(anyhow!("密文过短"));
    }
    if iv.len() != 12 {
        return Err(anyhow!("Nonce 长度不正确"));
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| anyhow!("AES 密钥错误: {}", e))?;
    cipher
        .decrypt(Nonce::from_slice(iv), ciphertext)
        .map_err(|e| anyhow!("AES 解密失败: {}", e))
}

pub fn generate_ecdh_keypair() -> Result<(P521SecretKey, String)> {
    let secret = P521SecretKey::random(&mut OsRng);
    let public = secret.public_key();
    let spki = public
        .to_public_key_der()
        .map_err(|e| anyhow!("编码 P-521 公钥失败: {}", e))?;
    Ok((secret, b64_encode(spki.as_bytes())))
}

pub fn derive_ecdh_aes_key(client_public_b64: &str, server_secret: &P521SecretKey) -> Result<Vec<u8>> {
    let der = b64_decode(client_public_b64)?;
    let client_public = p521::PublicKey::from_public_key_der(&der)
        .map_err(|e| anyhow!("解析客户端公钥失败: {}", e))?;
    let shared = diffie_hellman(server_secret.to_nonzero_scalar(), client_public.as_affine());
    let mut secret = shared.raw_secret_bytes().to_vec();
    if secret.len() < 66 {
        let mut padded = vec![0u8; 66 - secret.len()];
        padded.extend_from_slice(&secret);
        secret = padded;
    }
    if secret.len() >= 66 {
        secret[65] &= 0b1000_0000;
    }
    Ok(sha256(&secret).to_vec())
}

pub fn generate_rsa_keypair() -> Result<(RsaPrivateKey, RsaPublicKey)> {
    let private = RsaPrivateKey::new(&mut OsRng, 2048)
        .map_err(|e| anyhow!("生成 RSA 密钥失败: {}", e))?;
    let public = RsaPublicKey::from(&private);
    Ok((private, public))
}

pub fn master_key_from_rsa(public: &RsaPublicKey, custom_info: &mut Vec<String>) -> Result<Vec<u8>> {
    use rsa::pkcs1::EncodeRsaPublicKey;
    custom_info.sort();
    let pub_der = public
        .to_pkcs1_der()
        .map_err(|e| anyhow!("编码 RSA 公钥失败: {}", e))?;
    let pub_hash = sha256(pub_der.as_bytes());
    let info_json = serde_json::to_vec(custom_info)?;
    let info_hash = sha256(&info_json);
    let mut combined = [0u8; 52];
    combined[..20].copy_from_slice(&pub_hash[..20]);
    combined[20..].copy_from_slice(&info_hash);
    Ok(sha256(&combined).to_vec())
}

pub fn public_key_pem(public: &RsaPublicKey) -> Result<String> {
    let der = public
        .to_public_key_der()
        .map_err(|e| anyhow!("编码 RSA 公钥失败: {}", e))?;
    Ok(format!(
        "-----BEGIN RSA PUBLIC KEY-----\n{}-----END RSA PUBLIC KEY-----\n",
        wrap_pem_base64(der.as_bytes())
    ))
}

// 解析注册时写入的 RSA 公钥 PEM。
// 历史实现用 `to_public_key_der()`（SPKI）却套了 `RSA PUBLIC KEY` 标签，
// 所以不能只按标签选解析方式：先忽略标签取 DER，再依次尝试 SPKI / PKCS1。
pub fn parse_rsa_public_key_pem(pem: &str) -> Result<RsaPublicKey> {
    const BEGIN: &str = "-----BEGIN ";
    let start = pem.find(BEGIN).context("公钥 PEM 缺少 BEGIN 标记")?;
    let after_begin = &pem[start + BEGIN.len()..];
    let label_end = after_begin.find("-----").context("公钥 PEM 标签格式错误")?;
    let body_start = start + BEGIN.len() + label_end + 5;
    let end_rel = pem[body_start..]
        .find("-----END")
        .context("公钥 PEM 缺少 END 标记")?;
    let body: String = pem[body_start..body_start + end_rel]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let der = B64.decode(body.as_bytes()).context("公钥 PEM Base64 解码失败")?;

    if let Ok(key) = RsaPublicKey::from_public_key_der(&der) {
        return Ok(key);
    }
    if let Ok(key) = RsaPublicKey::from_pkcs1_der(&der) {
        return Ok(key);
    }
    Err(anyhow!("无法识别的 RSA 公钥格式"))
}

fn wrap_pem_base64(data: &[u8]) -> String {
    let encoded = b64_encode(data);
    let mut out = String::new();
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out
}

pub fn build_key_file(private: &RsaPrivateKey, public: &RsaPublicKey, aes_key: &[u8]) -> Result<String> {
    let private_pem = private
        .to_pkcs1_pem(LineEnding::LF)
        .map_err(|e| anyhow!("导出 RSA 私钥失败: {}", e))?;
    let public_der = public
        .to_public_key_der()
        .map_err(|e| anyhow!("编码 RSA 公钥失败: {}", e))?;
    let public_pem = format!(
        "-----BEGIN RSA PUBLIC KEY-----\n{}-----END RSA PUBLIC KEY-----\n",
        wrap_pem_base64(public_der.as_bytes())
    );
    Ok(format!(
        "{}\n{}\n-----BEGIN AES KEY-----\n{}\n-----END AES KEY-----\n",
        private_pem.as_str(),
        public_pem,
        b64_encode(aes_key)
    ))
}

pub fn json_bytes(value: &Value) -> Result<Vec<u8>> {
    match value {
        Value::String(s) => b64_decode(s),
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let n = item
                    .as_u64()
                    .ok_or_else(|| anyhow!("字节数组包含非法元素"))?;
                if n > 255 {
                    return Err(anyhow!("字节数组元素超出范围"));
                }
                out.push(n as u8);
            }
            Ok(out)
        }
        _ => Err(anyhow!("字段必须是 Base64 字符串或数字数组")),
    }
}

pub fn parse_outer(body: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let value: Value = serde_json::from_slice(body).context("解析加密请求失败")?;
    let iv = value
        .get("iv")
        .ok_or_else(|| anyhow!("缺少 iv"))?;
    let encrypted = value
        .get("encryptedData")
        .ok_or_else(|| anyhow!("缺少 encryptedData"))?;
    Ok((json_bytes(iv)?, json_bytes(encrypted)?))
}

pub fn encrypt_outer_response(key: &[u8], plaintext: &[u8]) -> Result<(String, String)> {
    let (iv, encrypted) = aes_encrypt(key, plaintext)?;
    Ok((b64_encode(&iv), b64_encode(&encrypted)))
}

pub fn random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    OsRng.fill_bytes(&mut buf);
    hex::encode(buf)
}

pub fn random_bytes(bytes: usize) -> Vec<u8> {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    OsRng.fill_bytes(&mut buf);
    buf
}

pub fn bcrypt_hash(password: &str) -> Result<String> {
    bcrypt::hash(password, bcrypt::DEFAULT_COST).map_err(|e| anyhow!("密码哈希生成失败: {}", e))
}

pub fn bcrypt_verify(password: &str, hash: &str) -> bool {
    bcrypt::verify(password, hash).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_public_key_pem_can_be_parsed_for_recovery() {
        let (_, public) = generate_rsa_keypair().unwrap();
        let stored = public_key_pem(&public).unwrap();
        assert!(stored.contains("BEGIN RSA PUBLIC KEY"));

        let parsed = parse_rsa_public_key_pem(&stored).unwrap();
        assert_eq!(
            parsed.to_public_key_der().unwrap().as_bytes(),
            public.to_public_key_der().unwrap().as_bytes()
        );

        let mut info = vec!["b".to_string(), "a".to_string()];
        let key = master_key_from_rsa(&parsed, &mut info).unwrap();
        let mut original_info = vec!["a".to_string(), "b".to_string()];
        let original_key = master_key_from_rsa(&public, &mut original_info).unwrap();
        assert_eq!(key, original_key);
    }
}
