//! Windows 剪贴板图片读取。
//!
//! 为什么需要这个模块：
//!
//! GPUI 自带的 `read_from_clipboard` 只识别已注册的图片格式（PNG/JPEG 等），
//! 但 Windows 上大量程序复制图片时**只提供 `CF_DIB`**（Chrome、Word、
//! 截图工具、微信截图等）。只查 `CF_BITMAP` 会漏掉这些最常见的来源。
//!
//! 读取顺序（先精确后兜底）：
//! 1. `CF_DIB`（Device Independent Bitmap，绝大多数程序的选择）
//! 2. `CF_BITMAP`（GDI 位图句柄，少数老程序）
//! 3. `CF_HDROP`（文件列表：资源管理器里 Ctrl+C 复制图片时只有这一种）
//!
//! 两者都转成 PNG 字节，交给 GPUI 统一处理。
//!
//! 关于 `IsClipboardFormatAvailable` 的坑：
//! 在 `windows` 0.62 里它返回 `windows_core::Result<()>`，
//! 格式不存在时返回 `Err`（HRESULT 由 `GetLastError` 构造）。
//! 因此**只能**用 `is_ok()` 判断，绝不能当成 `Result<BOOL>` 去调 `as_bool()`。

use std::io::Cursor;
use std::path::PathBuf;

use image::{DynamicImage, RgbaImage};
use windows::Win32::{
    Foundation::HGLOBAL,
    Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        GetDIBits, GetObjectW, HBITMAP, HDC, HGDIOBJ,
    },
    System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    },
    System::Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    UI::Shell::{DragQueryFileW, HDROP},
};

use crate::document::is_supported_image;

/// `CF_DIB`：设备无关位图（裸 BITMAPINFOHEADER + 像素数据）。
const CF_DIB: u32 = 8;
/// `CF_BITMAP`：GDI 位图句柄。
const CF_BITMAP: u32 = 2;
/// `CF_HDROP`：文件列表（资源管理器里 Ctrl+C 复制文件时只有这一种格式）。
const CF_HDROP: u32 = 15;

/// 尝试从剪贴板取图片，返回 PNG 编码后的字节。
///
/// 返回 `None` 表示剪贴板里没有可用的图片，调用方应当回退到纯文本粘贴。
pub fn read_clipboard_image_png() -> Option<Vec<u8>> {
    // SAFETY: 剪贴板访问必须在同一线程内成对调用 Open/Close，
    // 这里用闭包保证即使中途 return 也会 Close。
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = read_dib_png().or_else(|| read_bitmap_png());
        let _ = CloseClipboard();
        result
    }
}

/// 读取剪贴板里的图片**文件**路径。
///
/// 在资源管理器里 Ctrl+C 复制图片时，剪贴板里是 `CF_HDROP`（文件列表）
/// 加上一段路径文本，没有位图数据。如果只按文本粘贴，用户拿到的是一串路径，
/// 所以这里把其中的图片文件挑出来，交给调用方按图片插入。
///
/// 返回空表示剪贴板里没有图片文件，调用方应回退到纯文本粘贴。
pub fn read_clipboard_image_paths() -> Vec<PathBuf> {
    // SAFETY: 与位图读取一样，Open/Close 必须在同一线程内成对调用。
    unsafe {
        if OpenClipboard(None).is_err() {
            return Vec::new();
        }
        let paths = read_hdrop_paths();
        let _ = CloseClipboard();
        paths
            .into_iter()
            .filter(|path| is_supported_image(path))
            .collect()
    }
}

/// 读取 `CF_HDROP` 里的全部文件路径。
unsafe fn read_hdrop_paths() -> Vec<PathBuf> {
    if !has_format(CF_HDROP) {
        return Vec::new();
    }
    let Ok(handle) = GetClipboardData(CF_HDROP) else {
        return Vec::new();
    };
    if handle.is_invalid() {
        return Vec::new();
    }
    let hdrop = HDROP(handle.0);

    // ifile = u32::MAX 时返回文件数量。
    let count = DragQueryFileW(hdrop, u32::MAX, None);
    let mut paths = Vec::with_capacity(count as usize);
    for index in 0..count {
        let len = DragQueryFileW(hdrop, index, None) as usize;
        if len == 0 {
            continue;
        }
        // 返回值是不含结尾 NUL 的字符数，多留一位给 NUL。
        let mut buffer = vec![0u16; len + 1];
        let written = DragQueryFileW(hdrop, index, Some(&mut buffer)) as usize;
        if written == 0 {
            continue;
        }
        paths.push(PathBuf::from(String::from_utf16_lossy(&buffer[..written])));
    }
    paths
}

/// 检查某个剪贴板格式是否真的可用。
///
/// 关键点：`windows 0.62` 的返回值是 `Result<()>`，
/// 格式不存在时是 `Err`，所以用 `is_ok()` 判断。
fn has_format(format: u32) -> bool {
    unsafe { IsClipboardFormatAvailable(format).is_ok() }
}

/// 读取 `CF_DIB` 并转成 PNG。
///
/// DIB 的内存布局是 `BITMAPINFOHEADER` 紧跟像素数据，
/// 因此直接按 header 算出像素起点即可，不需要 GDI 句柄。
unsafe fn read_dib_png() -> Option<Vec<u8>> {
    if !has_format(CF_DIB) {
        return None;
    }

    let handle = GetClipboardData(CF_DIB).ok()?;
    let hglobal = HGLOBAL(handle.0);
    if hglobal.is_invalid() {
        return None;
    }

    // 剪贴板里的 HGLOBAL 需要 GlobalLock 才能拿到指针，
    // 同时必须拿到真实字节数，否则无法校验 DIB 头里声明的像素范围。
    let buffer_len = GlobalSize(hglobal) as usize;
    let ptr = GlobalLock(hglobal) as *const u8;
    if ptr.is_null() {
        return None;
    }

    let result = read_dib_from_ptr(ptr, buffer_len);
    let _ = GlobalUnlock(hglobal);
    result
}

/// 从已加锁的 DIB 指针解析像素。
///
/// # Safety
/// `ptr` 必须指向至少 `buffer_len` 字节的有效内存。所有读取都先与 `buffer_len`
/// 校验，绝不信任 DIB 头里声明的尺寸。
unsafe fn read_dib_from_ptr(ptr: *const u8, buffer_len: usize) -> Option<Vec<u8>> {
    const HEADER_SIZE: usize = std::mem::size_of::<BITMAPINFOHEADER>();
    const BI_BITFIELDS: u32 = 3;
    const MAX_DIMENSION: u32 = 16384;
    const MAX_PIXELS: u64 = 64 * 1024 * 1024;

    if buffer_len < HEADER_SIZE {
        return None;
    }
    // DIB 头不一定按 8 字节对齐，用 read_unaligned 避免 UB。
    let header = std::ptr::read_unaligned(ptr as *const BITMAPINFOHEADER);
    if (header.biSize as usize) < HEADER_SIZE {
        return None;
    }

    let width = header.biWidth;
    let raw_height = header.biHeight;
    // biHeight 为负表示自上而下的 DIB（top-down），否则自下而上。
    let top_down = raw_height < 0;
    let height = raw_height.unsigned_abs();
    if width <= 0 || height == 0 || width as u32 > MAX_DIMENSION || height > MAX_DIMENSION {
        return None;
    }
    if width as u64 * height as u64 > MAX_PIXELS {
        return None;
    }

    let bit_count = header.biBitCount;
    if bit_count != 24 && bit_count != 32 {
        // 1/4/8 位调色板图需要额外处理调色板，这里只支持最常见的 24/32 位。
        return None;
    }
    if header.biPlanes != 1
        || !(header.biCompression == BI_RGB.0 || header.biCompression == BI_BITFIELDS)
    {
        return None;
    }

    let bytes_per_pixel = (bit_count / 8) as usize;
    // 每行按 4 字节对齐
    let row_stride = ((width as usize).checked_mul(bit_count as usize)?.div_ceil(32)) * 4;
    let pixel_bytes = row_stride.checked_mul(height as usize)?;

    // 像素起点：header 之后。BI_BITFIELDS 且 header 只有 40 字节时，
    // 后面跟颜色掩码。Windows CF_DIB 通常是 3 个 DWORD（12 字节），
    // 少数来源会多带一个 alpha 掩码（16 字节）。
    // 用 GlobalSize - biSizeImage 反推实际掩码长度，避免固定写死导致越界读。
    let mut pixel_offset = (header.biSize as usize).min(buffer_len);
    if header.biCompression == BI_BITFIELDS && header.biSize == HEADER_SIZE as u32 {
        let mask_len = if header.biSizeImage > 0
            && header.biSizeImage
                .checked_add(pixel_offset as u32)
                .is_some_and(|end| (end as usize) <= buffer_len)
        {
            buffer_len - header.biSizeImage as usize - pixel_offset
        } else {
            12
        }
        .clamp(12, 16);
        pixel_offset = pixel_offset.checked_add(mask_len)?;
    }

    let required = pixel_offset.checked_add(pixel_bytes)?;
    if required > buffer_len {
        return None;
    }
    // biSizeImage 若声明了更大的像素区，说明布局不符合预期，拒绝解析。
    if header.biSizeImage > 0
        && pixel_offset.checked_add(header.biSizeImage as usize)? > buffer_len
    {
        return None;
    }

    // 直接按行把 DIB 像素转成连续 RGBA 缓冲：逐像素 put_pixel 在大图上
    // 有可观的边界检查与坐标计算开销，是粘贴 4K 截图卡顿的主要来源之一。
    let pixel_count = width as usize * height as usize;
    let mut rgba = vec![0u8; pixel_count * 4];
    let mut any_alpha = false;
    for y in 0..height as usize {
        let src_row = if top_down { y } else { height as usize - 1 - y };
        let src_start = pixel_offset + src_row * row_stride;
        let dst_start = y * width as usize * 4;
        if bytes_per_pixel == 4 {
            for x in 0..width as usize {
                let s = src_start + x * 4;
                let d = dst_start + x * 4;
                rgba[d] = *ptr.add(s + 2);
                rgba[d + 1] = *ptr.add(s + 1);
                rgba[d + 2] = *ptr.add(s);
                let alpha = *ptr.add(s + 3);
                rgba[d + 3] = alpha;
                any_alpha |= alpha != 0;
            }
        } else {
            for x in 0..width as usize {
                let s = src_start + x * 3;
                let d = dst_start + x * 4;
                rgba[d] = *ptr.add(s + 2);
                rgba[d + 1] = *ptr.add(s + 1);
                rgba[d + 2] = *ptr.add(s);
                rgba[d + 3] = 255;
            }
        }
    }

    // 若整张图 alpha 全为 0，说明来源没有真正的透明通道，补成不透明。
    if bytes_per_pixel == 4 && !any_alpha {
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }

    let image = RgbaImage::from_raw(width as u32, height, rgba)?;
    encode_png(DynamicImage::ImageRgba8(image))
}

/// 读取 `CF_BITMAP` 并转成 PNG。作为 `CF_DIB` 不可用时的兜底。
unsafe fn read_bitmap_png() -> Option<Vec<u8>> {
    if !has_format(CF_BITMAP) {
        return None;
    }

    let handle = GetClipboardData(CF_BITMAP).ok()?;
    if handle.is_invalid() {
        return None;
    }
    let bitmap_handle = HBITMAP(handle.0);

    let mut bitmap = BITMAP::default();
    let written = GetObjectW(
        HGDIOBJ(bitmap_handle.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bitmap as *mut BITMAP as *mut core::ffi::c_void),
    );
    if written <= 0 || bitmap.bmWidth <= 0 || bitmap.bmHeight <= 0 {
        return None;
    }

    let width = bitmap.bmWidth as u32;
    let height = bitmap.bmHeight as u32;

    let dc = CreateCompatibleDC(None);
    if dc.is_invalid() {
        return None;
    }

    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        // 负高度：直接要自上而下的数据，省去手动翻转
        biHeight: -(height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };

    let mut buffer = vec![0u8; (width as usize) * (height as usize) * 4];
    let lines = GetDIBits(
        HDC(dc.0),
        bitmap_handle,
        0,
        height,
        Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
        &mut info,
        DIB_RGB_COLORS,
    );
    let _ = DeleteDC(dc);
    if lines <= 0 {
        return None;
    }

    // 同样整块重排，避免逐像素调用。
    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    for (src, dst) in buffer.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }
    let image = RgbaImage::from_raw(width, height, rgba)?;
    encode_png(DynamicImage::ImageRgba8(image))
}

/// 编码为 PNG。
///
/// 粘贴是交互操作，优先速度：`Fast` + 无滤波通常比默认压缩快数倍，
/// 代价只是文件略大（截图本身仍有 zlib 压缩）。
fn encode_png(image: DynamicImage) -> Option<Vec<u8>> {
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut output = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        Cursor::new(&mut output),
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::NoFilter,
    );
    image::ImageEncoder::write_image(
        encoder,
        rgba.as_raw(),
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )
    .ok()?;
    Some(output)
}

/// 把图片文件读成 PNG 字节（原本就是 PNG 则原样返回）。
///
/// 会做磁盘读取与解码/编码，属于耗时操作，请在后台线程调用。
pub fn load_image_file_png(path: &std::path::Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(bytes);
    }
    let decoded = image::load_from_memory(&bytes).ok()?;
    encode_png(decoded)
}

/// 剪贴板里可插入的全部图片（统一为 PNG 字节）。
///
/// 先取位图（截图 / 网页复制），没有再取文件列表里的图片文件
/// （资源管理器 Ctrl+C）。会做解码与编码，请在后台线程调用。
pub fn read_clipboard_images() -> Vec<Vec<u8>> {
    if let Some(png) = read_clipboard_image_png() {
        return vec![png];
    }
    read_clipboard_image_paths()
        .iter()
        .filter_map(|path| load_image_file_png(path))
        .collect()
}

/// 轻量探测：剪贴板里是否有可粘贴的图片。
///
/// 只检查格式是否存在（`CF_DIB` / `CF_BITMAP` / 文件列表里的图片扩展名），
/// 不读取数据也不解码，可以放心在按键处理里同步调用，
/// 用来决定是否拦截 Ctrl+V、不让文本粘贴把路径插进正文。
pub fn has_clipboard_image() -> bool {
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let found = has_format(CF_DIB)
            || has_format(CF_BITMAP)
            || read_hdrop_paths().iter().any(|path| is_supported_image(path));
        let _ = CloseClipboard();
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_dib(width: i32, height: i32, bit_count: u16, mask_len: usize) -> Vec<u8> {
        let row_stride = ((width as usize * bit_count as usize).div_ceil(32)) * 4;
        let pixel_bytes = row_stride * height.unsigned_abs() as usize;
        let mut buf = vec![0u8; 40 + mask_len + pixel_bytes];
        let header = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: width,
            biHeight: -height, // top-down，便于校验像素填充
            biPlanes: 1,
            biBitCount: bit_count,
            biCompression: 3, // BI_BITFIELDS
            biSizeImage: pixel_bytes as u32,
            ..Default::default()
        };
        unsafe { std::ptr::write_unaligned(buf.as_mut_ptr() as *mut BITMAPINFOHEADER, header) };
        for byte in &mut buf[40 + mask_len..] {
            *byte = 0x7f;
        }
        buf
    }

    #[test]
    fn dib_bitfields_three_masks_decode() {
        let buf = make_dib(61, 37, 32, 12);
        let png = unsafe { read_dib_from_ptr(buf.as_ptr(), buf.len()) }.expect("decode");
        let decoded = image::load_from_memory(&png).expect("valid png");
        assert_eq!((decoded.width(), decoded.height()), (61, 37));
    }

    #[test]
    fn dib_bitfields_four_masks_decode() {
        let buf = make_dib(61, 37, 32, 16);
        let png = unsafe { read_dib_from_ptr(buf.as_ptr(), buf.len()) }.expect("decode");
        let decoded = image::load_from_memory(&png).expect("valid png");
        assert_eq!((decoded.width(), decoded.height()), (61, 37));
    }

    #[test]
    fn truncated_dib_is_rejected_without_out_of_bounds_read() {
        let buf = make_dib(61, 37, 32, 12);
        let truncated = &buf[..buf.len() - 8];
        assert!(unsafe { read_dib_from_ptr(truncated.as_ptr(), truncated.len()) }.is_none());
    }
}
