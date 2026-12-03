//! 文档模型：文本 + 浮动图片。
//!
//! 设计要点（对应需求「数据模型」一节）：
//!
//! 1. **文本是唯一连续基底**：`text: String` 是全部文字，图片不参与排版。
//! 2. **锚点用字符索引而非字节索引**：避免 UTF-8 边界 panic。
//!    Rust 字符串按字节存储，中文字符占 3 字节，若用字节索引切片，
//!    一旦锚点落在多字节字符中间就会 panic。
//! 3. **偏移是相对锚点，不是绝对坐标**：图片位置 = 锚点在文档中的位置 + offset。
//!    这样文本增删后锚点移动，图片会跟着锚点走，而不是钉死在屏幕某处。
//! 4. **文档不保存图片二进制**：只保存 `asset_id` 引用，资源由 `AssetStore` 管理。

use std::collections::HashMap;
use std::sync::Arc;

use gpui::Image;

/// 图片资源标识：内容哈希，天然去重。
pub type AssetId = u64;

/// PNG 文件头，用于判断字节是否已经是 PNG（可跳过一次重编码）。
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// 只解析文件头读取宽高，不解码像素。
///
/// 大图（如 4K 截图）完整解码再重编码需要数秒，切换记录时会卡住界面；
/// 而插入图片只需要真实宽高来计算等比缩放。
fn image_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    Some((width as f32, height as f32))
}

/// 图片对象。
///
/// 字段分三类：
/// - **身份**：`id`（对象唯一）、`asset_id`（资源引用）
/// - **锚定**：`anchor`（字符索引）、`offset_x/y`（相对锚点的像素偏移）
/// - **显示**：`width/height`（当前显示尺寸）、`z_index`（层级）
#[derive(Clone, Debug)]
pub struct ImageObject {
    /// 对象唯一标识，删除/选中/拖动都靠它定位。
    pub id: u64,
    /// 资源引用，指向 `AssetStore` 里的解码结果。
    pub asset_id: AssetId,
    /// 文本锚点：字符索引（0 表示文档最开头）。
    pub anchor: usize,
    /// 相对锚点的水平偏移。
    pub offset_x: f32,
    /// 相对锚点的垂直偏移。
    pub offset_y: f32,
    /// 当前显示宽度（缩放后）。
    pub width: f32,
    /// 当前显示高度（缩放后）。
    pub height: f32,
    /// 原始像素宽（用于保持比例、限制最大尺寸）。
    pub natural_width: f32,
    /// 原始像素高。
    pub natural_height: f32,
    /// 层级：越大越靠上。选中时自动提到最顶层。
    pub z_index: i32,
}

impl ImageObject {
    /// 原始宽高比。恒为正，避免除零。
    pub fn aspect(&self) -> f32 {
        if self.natural_height > 0.0 {
            self.natural_width / self.natural_height
        } else {
            1.0
        }
    }
}

/// 文档：文本基底 + 浮动图片集合。
#[derive(Clone, Debug, Default)]
pub struct NoteDocument {
    /// 全部正文文字。编辑以它为唯一基底；图片不参与这段文本的排版。
    pub text: String,
    /// 浮动图片对象集合。对象锚定在 `text` 的字符位置上，不占文本空间。
    pub images: Vec<ImageObject>,
}

impl NoteDocument {
    /// 文本的字符数（不是字节数）。
    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    /// 把字符索引安全地夹到合法范围内。
    pub fn clamp_anchor(&self, anchor: usize) -> usize {
        anchor.min(self.char_len())
    }

    /// 字符索引 → 字节索引。
    ///
    /// 越界或落在字符中间时返回最近的合法边界，绝不 panic。
    pub fn byte_index(&self, char_index: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(self.text.len())
    }

    /// 下一个可用层级。
    pub fn next_z_index(&self) -> i32 {
        self.images.iter().map(|i| i.z_index).max().unwrap_or(0) + 1
    }

    /// 删除图片对象，返回是否真的删掉了。
    pub fn remove_image(&mut self, id: u64) -> bool {
        let before = self.images.len();
        self.images.retain(|image| image.id != id);
        self.images.len() != before
    }

    /// 把指定图片提到最顶层。
    pub fn bring_to_front(&mut self, id: u64) {
        let next = self.next_z_index();
        if let Some(image) = self.images.iter_mut().find(|i| i.id == id) {
            image.z_index = next;
        }
    }

    /// 把指定图片压到最底层。
    pub fn send_to_back(&mut self, id: u64) {
        let min = self
            .images
            .iter()
            .map(|image| image.z_index)
            .min()
            .unwrap_or(0);
        if let Some(image) = self.images.iter_mut().find(|i| i.id == id) {
            image.z_index = min - 1;
        }
    }

    /// 上移一层：与上面最近的一张图片交换层级。
    ///
    /// 返回是否真的发生了交换；已经在最顶层时返回 `false`。
    pub fn raise(&mut self, id: u64) -> bool {
        let Some(current) = self.image_z(id) else {
            return false;
        };
        let Some(next) = self
            .images
            .iter()
            .filter(|image| image.id != id && image.z_index > current)
            .map(|image| image.z_index)
            .min()
        else {
            return false;
        };
        for image in &mut self.images {
            if image.id != id && image.z_index == next {
                image.z_index = current;
            }
        }
        if let Some(image) = self.images.iter_mut().find(|image| image.id == id) {
            image.z_index = next;
        }
        true
    }

    /// 下移一层：与下面最近的一张图片交换层级。
    ///
    /// 返回是否真的发生了交换；已经在最底层时返回 `false`。
    pub fn lower(&mut self, id: u64) -> bool {
        let Some(current) = self.image_z(id) else {
            return false;
        };
        let Some(previous) = self
            .images
            .iter()
            .filter(|image| image.id != id && image.z_index < current)
            .map(|image| image.z_index)
            .max()
        else {
            return false;
        };
        for image in &mut self.images {
            if image.id != id && image.z_index == previous {
                image.z_index = current;
            }
        }
        if let Some(image) = self.images.iter_mut().find(|image| image.id == id) {
            image.z_index = previous;
        }
        true
    }

    /// 指定图片的层级。
    fn image_z(&self, id: u64) -> Option<i32> {
        self.images
            .iter()
            .find(|image| image.id == id)
            .map(|image| image.z_index)
    }

    /// 把图片移动到文档末尾之后。
    ///
    /// 需求要求「图片位于文本末尾之后时也计入总高度」，
    /// 所以这里把锚点设为末尾，并给出足够大的垂直偏移。
    pub fn push_image_after_text(&mut self, id: u64, extra_gap: f32) {
        let end = self.char_len();
        if let Some(image) = self.images.iter_mut().find(|i| i.id == id) {
            image.anchor = end;
            image.offset_y = extra_gap;
        }
    }

    /// 所有锚点重新夹到当前文本长度内（整体替换文本后调用）。
    pub fn clamp_all_anchors(&mut self) {
        let len = self.char_len();
        for image in &mut self.images {
            image.anchor = image.anchor.min(len);
        }
    }
}

/// 图片资源仓库：解码后的图片按内容哈希缓存，避免重复解码。
///
/// 需求「性能要求」明确要求「图片资源缓存，避免重复解码」。
///
/// 实现要点：**所有图片统一以 PNG 入库**。
/// 已经是 PNG 的字节原样保留（避免大图重编码），其余格式（剪贴板 DIB、BMP、
/// JPEG）转码成 PNG。这样渲染层只需要一种 `ImageFormat`，也不存在
/// 「某种格式忘了开 feature 就白屏」的隐患。
#[derive(Default, Clone)]
pub struct AssetStore {
    images: HashMap<AssetId, Arc<Image>>,
    /// 原始像素尺寸，避免每帧重新读图。
    sizes: HashMap<AssetId, (f32, f32)>,
}

impl AssetStore {
    /// 存入一张已编码的图片（PNG/JPEG/BMP 均可），返回资源 id 与原始尺寸。
    ///
    /// `Image::new` 内部按字节内容算哈希，因此相同图片天然复用同一 id。
    pub fn insert(&mut self, bytes: &[u8]) -> Option<(AssetId, f32, f32)> {
        // 只解析文件头取宽高：缩放必须基于真实尺寸，但没必要为此把整张大图
        // 解码成像素（4K 截图解码 + 再编码动辄几秒，切换记录时会明显卡顿）。
        let (width, height) = image_size(bytes)?;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }

        // 已经是 PNG 就直接沿用原始字节；重编码大图是切换记录卡顿的主因。
        // 其它格式仍统一转码成 PNG，保证下游只需一种格式。
        let png = if bytes.starts_with(PNG_MAGIC) {
            bytes.to_vec()
        } else {
            let decoded = image::load_from_memory(bytes).ok()?;
            let mut png = Vec::new();
            decoded
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .ok()?;
            png
        };

        let image = Arc::new(Image::new(gpui::ImageFormat::Png, png));
        let id = image.id();

        self.images.insert(id, image);
        self.sizes.insert(id, (width, height));
        Some((id, width, height))
    }

    /// 从文件路径载入。非图片或解码失败返回 None。
    pub fn insert_path(&mut self, path: &std::path::Path) -> Option<(AssetId, f32, f32)> {
        let bytes = std::fs::read(path).ok()?;
        self.insert(&bytes)
    }

    /// 取解码后的 GPUI 图片对象，供渲染层直接绘制。
    ///
    /// 一般无需直接调用；向文档插入图片请用编辑器的 `insert_image_*` 系列。
    pub fn get(&self, id: AssetId) -> Option<&Arc<Image>> {
        self.images.get(&id)
    }

    /// 取资源的编码字节（组件内部统一为 PNG），用于调用方持久化。
    pub fn bytes(&self, id: AssetId) -> Option<&[u8]> {
        self.get(id).map(|image| image.bytes.as_slice())
    }

    /// 遍历所有已缓存资源 id，配合 [`AssetStore::bytes`] 保存资源。
    pub fn ids(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.images.keys().copied()
    }

    /// 取资源的原始像素尺寸 `(width, height)`，用于等比缩放计算。
    pub fn size(&self, id: AssetId) -> Option<(f32, f32)> {
        self.sizes.get(&id).copied()
    }

    /// 已缓存的资源数量。
    pub fn len(&self) -> usize {
        self.images.len()
    }

    /// 是否没有任何缓存资源。
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }
}

/// 按扩展名判断是否可能是图片。只做粗筛，真正解码由 `AssetStore` 负责。
pub fn is_supported_image(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp")
    )
}

/// 锚点随编辑迁移。
///
/// 输入一次编辑（在 `start..end` 区间用 `new_len` 个字符替换），
/// 返回锚点的新位置。规则：
/// - 编辑区间在锚点之后 → 锚点不变
/// - 编辑区间在锚点之前 → 锚点整体平移
/// - 编辑区间覆盖锚点 → 锚点收缩到编辑区间起点（图片贴到新内容处，不丢失）
///
/// 用「编辑操作增量更新」而不是全文 diff：diff 在重复字符场景会误判，
/// 而编辑操作自带明确的区间信息，不存在歧义。
pub fn shift_anchor(anchor: usize, start: usize, end: usize, new_len: usize) -> usize {
    if anchor < start {
        // 编辑完全在锚点之后：锚点不动
        anchor
    } else if anchor > end {
        // 编辑完全在锚点之前：锚点 = 锚点 - 删除量 + 插入量
        anchor - (end - start) + new_len
    } else if start == end {
        // 纯插入，且插入点正好落在锚点上：新内容排在图片之后，图片不动。
        // 否则光标停在图片锚点处反复回车，会把图片一路推着往下走。
        anchor
    } else {
        // 锚点落在被替换区间内（含两端）：收拢到替换后的位置
        start + new_len
    }
}

/// 根据文本内容的变化，批量迁移所有图片锚点。
///
/// `TextareaState` 只暴露最终内容（不暴露编辑区间），
/// 这里用「公共前缀 + 公共后缀」定位被替换的区间。
/// 单次连续编辑（输入、删除、粘贴）都能正确识别。
pub fn remap_anchors(document: &mut NoteDocument, new_text: &str) {
    let old_text = &document.text;
    if old_text == new_text {
        return;
    }

    let old_chars: Vec<char> = old_text.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();

    // 公共前缀长度
    let prefix = old_chars
        .iter()
        .zip(new_chars.iter())
        .take_while(|(a, b)| a == b)
        .count();

    // 公共后缀长度（不能与前缀重叠）
    let max_suffix = old_chars.len().min(new_chars.len()) - prefix;
    let suffix = old_chars
        .iter()
        .rev()
        .zip(new_chars.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();

    let start = prefix;
    let end = old_chars.len() - suffix;
    let new_len = new_chars.len() - prefix - suffix;

    for image in &mut document.images {
        image.anchor = shift_anchor(image.anchor, start, end, new_len);
    }

    document.text = new_text.to_string();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_with_anchor(text: &str, anchor: usize) -> NoteDocument {
        NoteDocument {
            text: text.into(),
            images: vec![ImageObject {
                id: 1,
                asset_id: 1,
                anchor,
                offset_x: 0.0,
                offset_y: 0.0,
                width: 10.0,
                height: 10.0,
                natural_width: 10.0,
                natural_height: 10.0,
                z_index: 1,
            }],
        }
    }

    #[test]
    fn byte_index_handles_multibyte() {
        let doc = NoteDocument {
            text: "中文abc".into(),
            images: vec![],
        };
        assert_eq!(doc.char_len(), 5);
        // 字符 2 是 'a'，字节位置是 6（两个中文各 3 字节）
        assert_eq!(doc.byte_index(2), 6);
        // 越界返回文本长度，不 panic
        assert_eq!(doc.byte_index(99), doc.text.len());
    }

    #[test]
    fn anchor_shifts_on_insert_before() {
        // 在位置 2 插入 3 个字符：锚点 5 → 8
        assert_eq!(shift_anchor(5, 2, 2, 3), 8);
    }

    #[test]
    fn anchor_stays_on_insert_after() {
        // 在位置 10 插入：锚点 5 不动
        assert_eq!(shift_anchor(5, 10, 10, 3), 5);
    }

    #[test]
    fn anchor_stays_on_insert_at_anchor() {
        // 在锚点所在位置插入（如光标停在图片锚点处按回车）：锚点不动，
        // 避免图片被新内容推着往下移动。
        assert_eq!(shift_anchor(5, 5, 5, 1), 5);
    }

    #[test]
    fn anchor_shifts_on_delete_before() {
        // 删除 1..3 共 2 个字符：锚点 5 → 3
        assert_eq!(shift_anchor(5, 1, 3, 0), 3);
    }

    #[test]
    fn anchor_collapses_when_overwritten() {
        // 删除 3..7：锚点 5 落在区间内 → 收拢到 3
        assert_eq!(shift_anchor(5, 3, 7, 0), 3);
    }

    #[test]
    fn remap_handles_insert_in_middle() {
        let mut doc = doc_with_anchor("abcdef", 5);
        remap_anchors(&mut doc, "abcXYZdef");
        // 在 c 之后插入 3 个字符，锚点 5 → 8
        assert_eq!(doc.images[0].anchor, 8);
    }

    #[test]
    fn remap_handles_delete_in_middle() {
        let mut doc = doc_with_anchor("abcdef", 5);
        remap_anchors(&mut doc, "adef");
        // 删掉 "bc"（2 个字符），锚点 5 → 3
        assert_eq!(doc.images[0].anchor, 3);
    }

    #[test]
    fn remap_handles_cjk_text() {
        let mut doc = doc_with_anchor("一二三四五", 4);
        remap_anchors(&mut doc, "一二三四五六");
        // 末尾追加，锚点不变
        assert_eq!(doc.images[0].anchor, 4);
        remap_anchors(&mut doc, "零一二三四五六");
        // 开头插入 1 个字符，锚点 4 → 5
        assert_eq!(doc.images[0].anchor, 5);
    }
}
