//! Windows 原生图标提取：从文件路径提取系统图标并转换为可显示图像。
//!
//! 主路径走 `IShellItemImageFactory::GetImage`（按目标尺寸请求高质量图标，
//! 保留原生 alpha）；`SHGetFileInfoW` 仅作为回退（固定 32×32）。
//!
//! 两个历史缺陷与对应处理：
//! 1. 不清晰：`SHGFI_LARGEICON` 固定返回 32×32，UI 按 48px 渲染会放大 1.5 倍。
//!    改为按 `ICON_TARGET_PX` 请求位图。
//! 2. 黑边：Windows 返回的 32bpp 图标在完全透明区域的 RGB 是 (0,0,0)。
//!    任何缩放（放大或缩小）都会把这些黑色混入边缘半透明像素，形成黑边。
//!    用 `bleed_alpha` 把边缘颜色向外扩散到透明区域即可消除。
//!
//! 颜色格式：GPUI 的纹理在 Windows 上优先使用 Bgra8Unorm，swizzle_upload_data
//! 对 Bgra8Unorm 直接上传、对 Rgba8Unorm 做 R↔B 交换。因此 GPUI 统一接收
//! **BGRA** 格式字节。本模块直接传递 Windows 原生 BGRA 数据，**不做 BGRA→RGBA**
//! 转换，避免 R↔B 通道被交换两次导致颜色失真。
//!
//! GPUI 的混合状态是 `SRC_ALPHA / INV_SRC_ALPHA` 且 shader 直通采样，
//! 即**非预乘 alpha**，因此这里输出必须是直通 alpha，不能做预乘。

#![cfg(windows)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::path::PathBuf;
use std::ptr;
use std::sync::Arc;

use gpui::RenderImage;
use image::Frame;

use windows::core::HSTRING;
use windows::Win32::Foundation::{HWND, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDIBits,
    GetObjectW, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON,
    SHGFI_LARGEICON, SHGetFileInfoW, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// 请求的图标边长（像素）。UI 以 48 逻辑像素显示，取 2 倍供 HiDPI 1:1 使用。
const ICON_TARGET_PX: i32 = 96;

unsafe extern "system" {
    fn GetDC(hWnd: HWND) -> windows::Win32::Graphics::Gdi::HDC;
    fn ReleaseDC(hWnd: HWND, hDC: windows::Win32::Graphics::Gdi::HDC) -> i32;
}

/// 从给定路径提取原生图标，返回 GPUI 可直接显示的内存图像。
pub fn extract_render_image(path: &str) -> Option<Arc<RenderImage>> {
    let (w, h, bgra) = extract_bgra(path)?;
    // RgbaImage 只是个容器，GPUI 通过 as_raw() 直接取到底层字节，
    // 字节序列是 BGRA（Windows 原生），恰好匹配 GPUI 的 Bgra8Unorm 纹理格式。
    let image = image::RgbaImage::from_raw(w, h, bgra)?;
    let frame = Frame::new(image);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

/// 提取图标为 (宽, 高, BGRA字节)。
fn extract_bgra(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let p = PathBuf::from(path);
    if !p.exists() {
        return None;
    }

    unsafe {
        // 主路径：按目标尺寸请求高质量图标，保留原生 alpha。
        if let Some(result) = via_image_factory(path) {
            return Some(result);
        }
        // 回退：SHGetFileInfo 固定 32×32，需要 AND mask 重建 alpha。
        via_shell_file_info(path)
    }
}

/// 主路径：`IShellItemImageFactory::GetImage` → HBITMAP → BGRA。
///
/// 调用方需已在该线程 `CoInitializeEx`（icon_worker 的 worker 线程已完成）。
/// Windows 返回的就是 BGRA，直接透传给 GPUI，GPUI 的 Bgra8Unorm 纹理可以直接消费。
unsafe fn via_image_factory(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let wide = HSTRING::from(path);
    let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&wide, None).ok()?;
    let hbm = factory
        .GetImage(
            SIZE {
                cx: ICON_TARGET_PX,
                cy: ICON_TARGET_PX,
            },
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
        )
        .ok()?;

    let mut bm = BITMAP::default();
    let got = GetObjectW(
        HGDIOBJ::from(hbm),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bm as *mut _ as *mut _),
    );
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        let _ = DeleteObject(HGDIOBJ::from(hbm));
        return None;
    }
    let (w, h) = (bm.bmWidth as u32, bm.bmHeight as u32);

    let hdc = GetDC(HWND(ptr::null_mut()));
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w as i32;
    bi.bmiHeader.biHeight = -(h as i32); // 负值 = top-down
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB.0;
    let lines = GetDIBits(
        hdc,
        hbm,
        0,
        h,
        Some(bgra.as_mut_ptr() as *mut _),
        &mut bi,
        DIB_RGB_COLORS,
    );
    let _ = ReleaseDC(HWND(ptr::null_mut()), hdc);
    let _ = DeleteObject(HGDIOBJ::from(hbm));
    if lines == 0 {
        return None;
    }

    // Windows 已返回 BGRA，直接使用（GPUI 的 Bgra8Unorm 纹理格式消费 BGRA）。

    // 部分图标没有 alpha 通道（整张全 0），此时视为完全不透明。
    if bgra.chunks_exact(4).all(|px| px[3] == 0) {
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
    } else {
        bleed_alpha_bgra(&mut bgra, w as usize, h as usize);
    }

    Some((w, h, bgra))
}

/// 回退路径：`SHGetFileInfoW` + AND mask 重建 alpha（仅 32×32）。
unsafe fn via_shell_file_info(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let mut shfi = SHFILEINFOW::default();
    let flags = SHGFI_FLAGS(SHGFI_ICON.0 | SHGFI_LARGEICON.0);
    let wide = HSTRING::from(path);
    let hr = SHGetFileInfoW(
        &wide,
        FILE_FLAGS_AND_ATTRIBUTES(0),
        Some(&mut shfi),
        std::mem::size_of::<SHFILEINFOW>() as u32,
        flags,
    );
    if hr == 0 || shfi.hIcon.0.is_null() {
        return None;
    }
    let result = hicon_to_bgra(shfi.hIcon).ok();
    let _ = DestroyIcon(shfi.hIcon);
    result.map(|(w, h, mut bgra)| {
        bleed_alpha_bgra(&mut bgra, w as usize, h as usize);
        (w, h, bgra)
    })
}

/// 把不透明像素的颜色向外扩散到透明像素，消除缩放时混入的黑色。
///
/// 原理：图标完全透明区域的 RGB 通常是 (0,0,0)，缩放插值会把这些黑色
/// 按权重混入边缘半透明像素，视觉上就是「黑边」。预先给透明区域填上
/// 邻近的真实颜色后，插值结果才是正确的半透明色。
///
/// 像素格式为 BGRA（Windows 原生，直接透传 GPUI）。
fn bleed_alpha_bgra(pixels: &mut [u8], w: usize, h: usize) {
    const B: usize = 0;
    const G: usize = 1;
    const R: usize = 2;
    const A: usize = 3;

    let n = w * h;
    if n == 0 || pixels.len() < n * 4 {
        return;
    }
    let mut known: Vec<bool> = (0..n).map(|i| pixels[i * 4 + A] != 0).collect();
    if known.iter().all(|&k| k) || known.iter().all(|&k| !k) {
        return;
    }

    // 图标边缘最多几像素，4 轮足够覆盖。
    for _ in 0..4 {
        let mut next = known.clone();
        let mut changed = false;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if known[i] {
                    continue;
                }
                let mut sr = 0u32;
                let mut sg = 0u32;
                let mut sb = 0u32;
                let mut count = 0u32;
                for dy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for dx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let j = dy * w + dx;
                        if !known[j] {
                            continue;
                        }
                        sr += pixels[j * 4 + R] as u32;
                        sg += pixels[j * 4 + G] as u32;
                        sb += pixels[j * 4 + B] as u32;
                        count += 1;
                    }
                }
                if count > 0 {
                    pixels[i * 4 + R] = (sr / count) as u8;
                    pixels[i * 4 + G] = (sg / count) as u8;
                    pixels[i * 4 + B] = (sb / count) as u8;
                    next[i] = true;
                    changed = true;
                }
            }
        }
        known = next;
        if !changed {
            break;
        }
    }
}

/// HICON → ICONINFO → BGRA（回退路径专用）
unsafe fn hicon_to_bgra(hicon: HICON) -> Result<(u32, u32, Vec<u8>), String> {
    let mut ii = ICONINFO::default();
    GetIconInfo(hicon, &mut ii).map_err(|e| format!("GetIconInfo: {e}"))?;

    let hdc = GetDC(HWND(ptr::null_mut()));

    let (w, h) = if !ii.hbmMask.0.is_null() {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        let _ = GetDIBits(hdc, ii.hbmMask, 0, 0, None, &mut bi, DIB_RGB_COLORS);
        (
            bi.bmiHeader.biWidth as u32,
            (bi.bmiHeader.biHeight as i32).unsigned_abs(),
        )
    } else {
        (32, 32)
    };

    // 读 mask → AND bits
    let and_bits = if !ii.hbmMask.0.is_null() {
        let row_bytes = ((w + 31) / 32) as usize * 4;
        let total = row_bytes * (h as usize);
        let mut buf = vec![0u8; total];
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w as i32;
        bi.bmiHeader.biHeight = h as i32;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 1;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let _ = GetDIBits(
            hdc,
            ii.hbmMask,
            0,
            h,
            Some(buf.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        buf
    } else {
        Vec::new()
    };

    // 读 color → BGRA (top-down)
    let mut bgra: Vec<u8>;
    if !ii.hbmColor.0.is_null() {
        bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w as i32;
        bi.bmiHeader.biHeight = -(h as i32); // 负值 = top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let _ = GetDIBits(
            hdc,
            ii.hbmColor,
            0,
            h,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
    } else {
        bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    }

    // 应用 AND mask → alpha channel
    if !and_bits.is_empty() {
        let row_bytes = ((w + 31) / 32) as usize * 4;
        for y in 0..(h as usize) {
            for x in 0..(w as usize) {
                let byte_idx = y * row_bytes + (x / 8);
                let bit_idx = 7 - (x % 8);
                let transparent = (and_bits[byte_idx] >> bit_idx) & 1;
                let px = (y * w as usize + x) * 4;
                if transparent == 1 {
                    bgra[px + 3] = 0;
                } else if bgra[px + 3] == 0 {
                    bgra[px + 3] = 255;
                }
            }
        }
    }

    // 清理 GDI
    if !ii.hbmMask.0.is_null() {
        let _ = DeleteObject(HGDIOBJ::from(ii.hbmMask));
    }
    if !ii.hbmColor.0.is_null() {
        let _ = DeleteObject(HGDIOBJ::from(ii.hbmColor));
    }
    let _ = ReleaseDC(HWND(ptr::null_mut()), hdc);

    // Windows 返回的就是 BGRA，直接透传给 GPUI。
    Ok((w, h, bgra))
}
