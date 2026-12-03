//! Windows DPAPI 加解密：SMTP 密码等敏感信息不落明文。
//!
//! 加密结果以 base64 存入 `toolbox.ini`，仅当前 Windows 用户可解密。

use base64::{Engine as _, engine::general_purpose::STANDARD};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

/// 加密字符串，返回 base64 编码的 DPAPI blob。
pub(crate) fn protect(plain: &str) -> Result<String, String> {
    let bytes = plain.as_bytes();
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("DPAPI 加密失败：{e}"))?;
    }
    let blob = unsafe {
        std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
    };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut core::ffi::c_void)));
    }
    Ok(STANDARD.encode(blob))
}

/// 解密 base64 编码的 DPAPI blob。
pub(crate) fn unprotect(encoded: &str) -> Result<String, String> {
    let mut bytes = STANDARD
        .decode(encoded.trim())
        .map_err(|e| format!("DPAPI 密文解析失败：{e}"))?;
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("DPAPI 解密失败：{e}"))?;
    }
    let blob =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut core::ffi::c_void)));
    }
    String::from_utf8(blob).map_err(|e| format!("DPAPI 明文编码错误：{e}"))
}
