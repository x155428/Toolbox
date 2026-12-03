//! Windows API 文件信息校验：通过 SHGetFileInfoW / GetFileAttributesW / GetBinaryTypeW
//! 准确获取文件属性、系统类型名与可执行性。
//!
//! 仅 Windows 可用；非 Windows 平台编译为空实现。

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::path::PathBuf;

use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_FLAGS_AND_ATTRIBUTES,
    GetBinaryTypeW, GetFileAttributesW,
};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_ATTRIBUTES, SHGFI_EXETYPE, SHGFI_FLAGS, SHGFI_TYPENAME, SHGetFileInfoW,
};

/// 文件类型信息，由 Windows API 查询得到。
#[derive(Debug, Clone)]
pub struct FileInfo {
    /// 是否为目录。
    pub is_dir: bool,
    /// 是否为快捷方式（.lnk）。
    pub is_lnk: bool,
    /// 是否为 PE 可执行映像（GetBinaryTypeW 成功）。
    pub is_binary: bool,
}

/// 通过 Windows API 查询文件信息。
/// 路径不存在或查询失败时返回 None。
pub fn query_file_info(path: &str) -> Option<FileInfo> {
    let p = PathBuf::from(path);
    if !p.exists() {
        return None;
    }

    let wide = HSTRING::from(path);

    unsafe {
        // 1) GetFileAttributesW：最权威的属性来源（不依赖 shell 扩展）
        let attributes = GetFileAttributesW(&wide);
        let is_dir = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        // 2) GetBinaryTypeW：微软推荐的 PE 可执行映像判定
        let mut binary_type: u32 = 0;
        let is_binary = !is_dir && GetBinaryTypeW(&wide, &mut binary_type).is_ok();

        // 3) SHGetFileInfoW：取系统显示的类型名（本地化），用于识别快捷方式
        let mut shfi = SHFILEINFOW::default();
        let flags = SHGFI_FLAGS(SHGFI_ATTRIBUTES.0 | SHGFI_EXETYPE.0 | SHGFI_TYPENAME.0);
        let result = SHGetFileInfoW(
            &wide,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        );
        let type_name = if result != 0 {
            wide_to_string(&shfi.szTypeName)
        } else {
            String::new()
        };
        let is_lnk = is_lnk_path(path) || type_name.contains("快捷方式") || {
            let lower = type_name.to_ascii_lowercase();
            lower.contains("shortcut")
        };

        Some(FileInfo {
            is_dir,
            is_lnk,
            is_binary,
        })
    }
}

/// 判断路径是否为目录（GetFileAttributesW）。
pub fn is_directory(path: &str) -> bool {
    if let Some(info) = query_file_info(path) {
        info.is_dir
    } else {
        std::path::Path::new(path).is_dir()
    }
}

/// 判断路径是否为可执行文件。
/// 先用可执行扩展名白名单筛掉 .dll 等 PE 库，再用 GetBinaryTypeW 确认是有效 PE 映像；
/// 批处理 / 命令脚本属于文本脚本，扩展名即可认定。
pub fn is_executable(path: &str) -> bool {
    let Some(ext) = extension_of(path) else {
        return false;
    };
    match ext.as_str() {
        "bat" | "cmd" => true,
        "exe" | "com" => match query_file_info(path) {
            // 文件存在：必须被识别为有效 PE 映像
            Some(info) => !info.is_dir && info.is_binary,
            // 路径不存在时仅按扩展名判断（用于编辑前的宽松校验）
            None => true,
        },
        _ => false,
    }
}

/// 判断文件是否为有效的 PE 可执行映像（GetBinaryTypeW 成功）。
/// 用于校验被改名 / 损坏的「伪 exe」。路径不存在时返回 false。
pub fn is_valid_pe(path: &str) -> bool {
    let p = PathBuf::from(path);
    if !p.exists() {
        return false;
    }
    let wide = HSTRING::from(path);
    unsafe {
        let mut binary_type: u32 = 0;
        GetBinaryTypeW(&wide, &mut binary_type).is_ok()
    }
}

/// 判断路径是否为快捷方式（.lnk）。
pub fn is_shortcut(path: &str) -> bool {
    if let Some(info) = query_file_info(path) {
        info.is_lnk
    } else {
        is_lnk_path(path)
    }
}

/// 扩展名是否为 .lnk。
fn is_lnk_path(path: &str) -> bool {
    extension_of(path).is_some_and(|e| e == "lnk")
}

/// 取小写扩展名。
fn extension_of(path: &str) -> Option<String> {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

/// 将以 NUL 结尾的宽字符缓冲区转为 String。
fn wide_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if len == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len])
}
