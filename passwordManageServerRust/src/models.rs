use base64::Engine;
use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Value};
use std::fmt;
use zeroize::{Zeroize, ZeroizeOnDrop};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EncString {
    #[default]
    Null,
    Raw(String),
    Encrypted { iv: String, data: String },
}

impl EncString {
    /// 与 Go 版 queryData 保持一致：从数据库读出的文本（包括字面量 "null"）
    /// 一律按普通字符串回传，只有 SQL NULL 才序列化为 JSON null。
    pub fn from_db(value: &str) -> Self {
        EncString::Raw(value.to_string())
    }

    pub fn from_db_opt(value: Option<&str>) -> Self {
        match value {
            Some(v) => EncString::Raw(v.to_string()),
            None => EncString::Null,
        }
    }

    pub fn db_value(&self) -> String {
        match self {
            EncString::Null => "null".to_string(),
            EncString::Raw(s) => s.clone(),
            EncString::Encrypted { iv, data } => {
                json!({ "iv": iv, "data": data }).to_string()
            }
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            EncString::Raw(s) => Some(s),
            _ => None,
        }
    }

    pub fn plain_or_decrypted(&self, key: &[u8], encrypted: bool) -> anyhow::Result<Vec<u8>> {
        match self {
            EncString::Raw(s) => {
                if encrypted {
                    let v: Value = serde_json::from_str(s)?;
                    let iv = v
                        .get("iv")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("缺少 iv"))?;
                    let data = v
                        .get("data")
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow::anyhow!("缺少 data"))?;
                    let iv = base64::engine::general_purpose::STANDARD.decode(iv)?;
                    let data = base64::engine::general_purpose::STANDARD.decode(data)?;
                    crate::crypto::aes_decrypt(key, &iv, &data)
                } else {
                    Ok(s.as_bytes().to_vec())
                }
            }
            EncString::Encrypted { iv, data } => {
                let iv = base64::engine::general_purpose::STANDARD.decode(iv)?;
                let data = base64::engine::general_purpose::STANDARD.decode(data)?;
                crate::crypto::aes_decrypt(key, &iv, &data)
            }
            EncString::Null => Ok(Vec::new()),
        }
    }
}

impl Serialize for EncString {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            EncString::Null => serializer.serialize_none(),
            EncString::Raw(s) => serializer.serialize_str(s),
            EncString::Encrypted { iv, data } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("iv", iv)?;
                map.serialize_entry("data", data)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for EncString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct EncStringVisitor;

        impl<'de> Visitor<'de> for EncStringVisitor {
            type Value = EncString;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("string, null or {iv,data} object")
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(EncString::Raw(v.to_string()))
            }

            fn visit_string<E>(self, v: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(EncString::Raw(v))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(EncString::Null)
            }

            fn visit_none<E>(self) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(EncString::Null)
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut iv = String::new();
                let mut data = String::new();
                while let Some(k) = map.next_key::<String>()? {
                    match k.as_str() {
                        "iv" => iv = map.next_value()?,
                        "data" => data = map.next_value()?,
                        _ => {
                            let _: Value = map.next_value()?;
                        }
                    }
                }
                Ok(EncString::Encrypted { iv, data })
            }
        }

        deserializer.deserialize_any(EncStringVisitor)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyFileContent {
    #[serde(default)]
    pub iv: String,
    #[serde(default)]
    pub data: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyFile {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    #[serde(rename = "type")]
    pub file_type: String,
    #[serde(default)]
    pub content: KeyFileContent,
    #[serde(default)]
    #[serde(rename = "fileHash")]
    pub file_hash: String,
}

/// 兼容 keyFile 的三种传法：对象、JSON 字符串（导出文件里的单元格文本）、null。
fn de_opt_key_file<'de, D>(deserializer: D) -> Result<Option<KeyFile>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            let text = text.trim();
            if text.is_empty() || text == "null" {
                return Ok(None);
            }
            serde_json::from_str::<KeyFile>(text)
                .map(Some)
                .map_err(de::Error::custom)
        }
        Some(other) => serde_json::from_value::<KeyFile>(other)
            .map(Some)
            .map_err(de::Error::custom),
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputData {
    #[serde(default)]
    pub app_name: EncString,
    #[serde(default)]
    pub is_app_name_encrypted: bool,
    #[serde(default)]
    pub username: EncString,
    #[serde(default)]
    pub is_username_encrypted: bool,
    #[serde(default)]
    pub input_type: String,
    #[serde(default)]
    pub password: EncString,
    /// 兼容三种写法：对象、JSON 字符串、null；同时接受 key_file 旧字段名。
    #[serde(default, alias = "key_file", deserialize_with = "de_opt_key_file")]
    pub key_file: Option<KeyFile>,
    #[serde(default)]
    pub url: EncString,
    #[serde(default)]
    pub is_url_encrypted: bool,
    #[serde(default)]
    pub notes: EncString,
    #[serde(default)]
    pub is_notes_encrypted: bool,
    #[serde(default)]
    pub tags: EncString,
    #[serde(default)]
    pub is_tags_encrypted: bool,
    #[serde(default, rename = "choseCrypto")]
    pub chose_encrypt: EncString,
    #[serde(default)]
    pub key: EncString,
}

/// 等价于 Go 的 sql.NullString 默认 JSON 编码：{"String": "...", "Valid": true}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NullString {
    #[serde(default)]
    pub string: String,
    #[serde(default)]
    pub valid: bool,
}

impl NullString {
    pub fn from_option(value: Option<String>) -> Self {
        match value {
            Some(s) => Self {
                string: s,
                valid: true,
            },
            None => Self::default(),
        }
    }
}

/// 等价于 Go 的 sql.NullInt64 默认 JSON 编码：{"Int64": 0, "Valid": false}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NullInt64 {
    #[serde(default)]
    pub int64: i64,
    #[serde(default)]
    pub valid: bool,
}

impl NullInt64 {
    pub fn from_option(value: Option<i64>) -> Self {
        match value {
            Some(v) => Self {
                int64: v,
                valid: true,
            },
            None => Self::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryData {
    pub id: i64,
    pub app_name: EncString,
    pub is_app_name_encrypted: bool,
    pub username: EncString,
    pub is_username_encrypted: bool,
    pub input_type: String,
    pub password: EncString,
    pub key_file: Option<KeyFile>,
    pub url: EncString,
    pub is_url_encrypted: bool,
    pub notes: EncString,
    pub is_notes_encrypted: bool,
    pub tags: EncString,
    pub is_tags_encrypted: bool,
    pub strength: NullString,
    #[serde(rename = "choseCrypto")]
    pub chose_encrypt: EncString,
    pub key: EncString,
    pub count: NullInt64,
}

#[cfg(test)]
mod tests {
    use super::InputData;

    #[test]
    fn input_data_accepts_key_file_variants() {
        let object = r#"{"keyFile":{"name":"a.key","size":2,"type":"t","content":{"iv":"i","data":"d"},"fileHash":"h"}}"#;
        let data: InputData = serde_json::from_str(object).unwrap();
        assert_eq!(data.key_file.unwrap().name, "a.key");

        let text = r#"{"key_file":"{\"name\":\"b.key\",\"size\":3,\"type\":\"t\",\"content\":{\"iv\":\"i\",\"data\":\"d\"},\"fileHash\":\"h\"}"}"#;
        let data: InputData = serde_json::from_str(text).unwrap();
        assert_eq!(data.key_file.unwrap().name, "b.key");

        let null_value: InputData = serde_json::from_str(r#"{"keyFile":null}"#).unwrap();
        assert!(null_value.key_file.is_none());

        let empty_text: InputData = serde_json::from_str(r#"{"key_file":""}"#).unwrap();
        assert!(empty_text.key_file.is_none());
    }
}

#[derive(Clone, Debug, Default, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRequest {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub custom_info: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Clone, Debug, Default, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePasswordRequest {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub old_password: String,
    #[serde(default)]
    pub new_password: String,
}

#[derive(Clone, Debug, Default, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct ChangeMasterKeyRequest {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub old_master_key: String,
}

#[derive(Clone, Debug, Default, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct SaveKeyRequest {
    #[serde(default)]
    pub aes_key: String,
    #[serde(default)]
    pub aes_key_base64: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteRecordsRequest {
    #[serde(default)]
    pub ids: Vec<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct TotpRequestData {
    #[serde(default)]
    pub secret_key: String,
    #[serde(default)]
    pub refresh_period: i64,
    #[serde(default)]
    pub app_name: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub digits: i64,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct TotpAllSet {
    pub secret_key: String,
    pub refresh_period: i64,
    pub app_name: String,
    pub username: String,
    pub digits: i64,
    pub enabled: bool,
    pub setup_status: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct MailGlobalConfig {
    pub from: String,
    pub nickname: String,
    pub secret: String,
    pub host: String,
    pub port: i64,
    #[serde(rename = "isSSL")]
    pub is_ssl: bool,
    pub to: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct MailAlertConfig {
    pub from: String,
    pub nickname: String,
    pub secret: String,
    pub host: String,
    pub port: i64,
    #[serde(rename = "isSSL")]
    pub is_ssl: bool,
    pub to: String,
    pub encrypt_secret: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertMailStorage {
    pub data: Value,
    pub encrypt_secret: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistConfig {
    pub enabled: bool,
    pub whitelist: Vec<String>,
    pub action_outside_whitelist: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedUserData {
    pub user_info: Vec<String>,
    pub user_passwd: String,
    pub aes_key: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvatarRequest {
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub data: String,
}

