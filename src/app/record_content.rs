//! 便签记录内容持久化：`NoteDocument` + `AssetStore` ↔ `note_record.content` TEXT。
//!
//! 格式 `richnote:v1` 每行一条记录：
//!
//! ```text
//! richnote:v1
//! text|hello%0Aworld
//! asset|123456|asset-123456.png
//! img|1|123456|5|12|0|320|180|640|360|1
//! ```
//!
//! 图片二进制由组件统一转码成 PNG，写入 `<db 目录>/note_images/`；
//! 内容里只记录文件名，避免把图片数据塞进 SQLite 的 TEXT 字段。

use std::path::{Path, PathBuf};

use rich_note_editor::{AssetStore, ImageObject, NoteDocument};

use crate::database::db_path;

const PREFIX: &str = "richnote:v1";
/// 图片文件目录。
const IMAGE_DIR: &str = "note_images";

fn image_dir() -> PathBuf {
    db_path().parent().unwrap_or_else(|| Path::new("")).join(IMAGE_DIR)
}

fn asset_file_name(asset_id: u64) -> String {
    format!("asset-{asset_id}.png")
}

/// 便签图片的磁盘路径（`db/note_images/asset-<id>.png`）。
pub(crate) fn note_image_path(asset_id: u64) -> PathBuf {
    image_dir().join(asset_file_name(asset_id))
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' | b'/' | b':' | b'\\' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn unescape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 序列化编辑器内容，供 `note_record.content` 保存。
pub(crate) fn encode_record_content(document: &NoteDocument, assets: &AssetStore) -> String {
    let mut lines = vec![
        PREFIX.to_string(),
        format!("text|{}", escape(&document.text)),
    ];

    // 文档实际引用的资源各写一次文件，内容里只留引用。
    // 没有资源时不创建目录，避免空记录也产生磁盘副作用。
    let dir = image_dir();
    let mut dir_ready = false;
    let mut written = std::collections::HashSet::new();
    for image in &document.images {
        if !written.insert(image.asset_id) {
            continue;
        }
        let Some(bytes) = assets.bytes(image.asset_id) else {
            continue;
        };
        if !dir_ready {
            if std::fs::create_dir_all(&dir).is_err() {
                break;
            }
            dir_ready = true;
        }
        let file_name = asset_file_name(image.asset_id);
        if std::fs::write(dir.join(&file_name), bytes).is_ok() {
            lines.push(format!("asset|{}|{}", image.asset_id, file_name));
        }
    }

    for image in &document.images {
        lines.push(format!(
            "img|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            image.id,
            image.asset_id,
            image.anchor,
            image.offset_x,
            image.offset_y,
            image.width,
            image.height,
            image.natural_width,
            image.natural_height,
            image.z_index
        ));
    }

    lines.join("\n")
}

/// 从 `note_record.content` 还原文档与图片资源。
pub(crate) fn decode_record_content(content: &str) -> (NoteDocument, AssetStore) {
    let Some(rest) = content.strip_prefix(PREFIX) else {
        return (NoteDocument::default(), AssetStore::default());
    };

    let mut document = NoteDocument::default();
    let mut files: Vec<(u64, String)> = Vec::new();
    let mut images: Vec<ImageObject> = Vec::new();

    for line in rest.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let parts: Vec<&str> = line.splitn(11, '|').collect();
        match parts[0] {
            "text" => document.text = unescape(parts.get(1).copied().unwrap_or("")),
            "asset" if parts.len() == 3 => {
                if let Ok(id) = parts[1].parse::<u64>() {
                    files.push((id, parts[2].to_string()));
                }
            }
            "img" if parts.len() == 11 => {
                let (Ok(id), Ok(asset_id), Ok(anchor), Ok(offset_x), Ok(offset_y), Ok(width), Ok(height), Ok(natural_width), Ok(natural_height), Ok(z_index)) = (
                    parts[1].parse::<u64>(),
                    parts[2].parse::<u64>(),
                    parts[3].parse::<usize>(),
                    parts[4].parse::<f32>(),
                    parts[5].parse::<f32>(),
                    parts[6].parse::<f32>(),
                    parts[7].parse::<f32>(),
                    parts[8].parse::<f32>(),
                    parts[9].parse::<f32>(),
                    parts[10].parse::<i32>(),
                ) else {
                    continue;
                };
                images.push(ImageObject {
                    id,
                    asset_id,
                    anchor,
                    offset_x,
                    offset_y,
                    width,
                    height,
                    natural_width,
                    natural_height,
                    z_index,
                });
            }
            _ => {}
        }
    }

    let dir = image_dir();
    let mut assets = AssetStore::default();
    let mut remap = std::collections::HashMap::new();
    for (stored_id, file_name) in files {
        let Ok(bytes) = std::fs::read(dir.join(file_name)) else {
            continue;
        };
        if let Some((actual_id, _, _)) = assets.insert(&bytes) {
            if actual_id != stored_id {
                remap.insert(stored_id, actual_id);
            }
        }
    }

    for mut image in images {
        if let Some(actual_id) = remap.get(&image.asset_id) {
            image.asset_id = *actual_id;
        }
        let Some((natural_width, natural_height)) = assets.size(image.asset_id) else {
            continue;
        };
        if image.natural_width <= 0.0 {
            image.natural_width = natural_width;
        }
        if image.natural_height <= 0.0 {
            image.natural_height = natural_height;
        }
        if image.width <= 0.0 || image.height <= 0.0 {
            let scale = (720.0 / natural_width)
                .min(420.0 / natural_height)
                .min(1.0);
            image.width = (natural_width * scale).max(48.0);
            image.height = (natural_height * scale).max(48.0);
        }
        document.images.push(image);
    }
    document.clamp_all_anchors();

    (document, assets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_keeps_text_and_image_fields() {
        let document = NoteDocument {
            text: "第一行\n第二行".into(),
            images: vec![ImageObject {
                id: 7,
                asset_id: 42,
                anchor: 3,
                offset_x: 12.5,
                offset_y: -4.0,
                width: 320.0,
                height: 180.0,
                natural_width: 640.0,
                natural_height: 360.0,
                z_index: 2,
            }],
        };
        let encoded = encode_record_content(&document, &AssetStore::default());
        // 字段顺序：id|asset|anchor|offset_x|offset_y|w|h|nw|nh|z
        assert!(
            encoded.contains("img|7|42|3|12.5|-4|320|180|640|360|2"),
            "{encoded}"
        );

        let (loaded, _) = decode_record_content(&encoded);
        assert_eq!(loaded.text, document.text);
        // 测试没有真实图片文件，加载时丢弃引用不到资源的图片
        assert!(loaded.images.is_empty());
    }

    #[test]
    fn text_is_percent_escaped() {
        let document = NoteDocument {
            text: "a|b\nc".into(),
            images: Vec::new(),
        };
        let encoded = encode_record_content(&document, &AssetStore::default());
        assert!(encoded.contains("text|a%7Cb%0Ac"), "{encoded}");
        let (loaded, _) = decode_record_content(&encoded);
        assert_eq!(loaded.text, "a|b\nc");
    }
}
