//! 图标身份解析：通过 Windows 文件关联查询“默认图标来源”，用于阶段 2 的共享缓存。
//! 当前不直接调用 IExtractIconW；图标像素仍由 icon_extractor 通过 SHGetFileInfoW 提取。

#![cfg(windows)]

use std::path::Path;

use windows::Win32::UI::Shell::{
    ASSOCF_INIT_FOR_FILE, ASSOCF_NONE, ASSOCSTR_DEFAULTICON, AssocQueryStringW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// 返回稳定图标身份字符串；无法解析时返回 None。
pub(crate) fn resolve_icon_identity(rtype: &str, path: &str) -> Option<String> {
    match rtype {
        "folder" => Some("shell:folder#0".into()),
        "app" => Some(format!("exe:{}", normalize_path(path))),
        "shortcut" => Some(format!("lnk:{}", normalize_path(path))),
        "file" => {
            let by_path = query_assoc(ASSOCF_INIT_FOR_FILE, ASSOCSTR_DEFAULTICON, path);
            let by_ext = Path::new(path)
                .extension()
                .and_then(|ext| ext.to_str())
                .and_then(|ext| query_assoc(ASSOCF_NONE, ASSOCSTR_DEFAULTICON, &format!(".{ext}")));
            by_path
                .or(by_ext)
                .map(|location| normalize_icon_location(&location))
        }
        _ => None,
    }
}

fn query_assoc(
    flags: windows::Win32::UI::Shell::ASSOCF,
    what: windows::Win32::UI::Shell::ASSOCSTR,
    assoc: &str,
) -> Option<String> {
    let wide = HSTRING::from(assoc);
    let assoc_ptr = PCWSTR::from_raw(wide.as_ptr());

    let mut len = 0u32;
    let hr = unsafe {
        AssocQueryStringW(
            flags,
            what,
            assoc_ptr,
            PCWSTR::null(),
            None,
            &mut len,
        )
    };
    if !hr.is_ok() || len == 0 {
        return None;
    }

    let mut buffer = vec![0u16; len as usize];
    let hr = unsafe {
        AssocQueryStringW(
            flags,
            what,
            assoc_ptr,
            PCWSTR::null(),
            Some(PWSTR::from_raw(buffer.as_mut_ptr())),
            &mut len,
        )
    };
    if !hr.is_ok() {
        return None;
    }

    unsafe { PCWSTR::from_raw(buffer.as_ptr()).to_string().ok() }
}

fn normalize_icon_location(location: &str) -> String {
    let location = location.trim().trim_matches('"');
    let (source, index) = match location.rfind(',') {
        Some(pos) if location[pos + 1..].trim().parse::<i32>().is_ok() => {
            (&location[..pos], location[pos + 1..].trim())
        }
        _ => (location, "0"),
    };
    format!("{}#{}", normalize_path(source), index)
}

fn normalize_path(path: &str) -> String {
    path.trim().trim_matches('"').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    #[test]
    fn resolves_txt_default_icon_identity() {
        let identity = super::resolve_icon_identity("file", r"C:\不存在\probe.txt");
        assert!(identity.is_some(), "txt default icon should resolve on Windows");
    }
}
