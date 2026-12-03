//! 文本排版测量。
//!
//! 需求明确要求「高度随内容动态增长」且「文字自动换行」。
//! 这两条无法用「逻辑行数 × 固定行高」实现——一段 200 字的单行文本
//! 在窄容器里会折成 10 行，按行数算只会得到 1 行的高度，滚动区就不够。
//!
//! 因此这里直接调用 GPUI 的文本排版引擎 `shape_text`，
//! 得到每一行真实的换行结果与像素高度。这与 `TextareaState` 内部
//! 绘制文字时用的是同一套排版，所以测量值与绘制值天然一致。

use gpui::{Pixels, Point, SharedString, TextRun, Window, WrappedLine, point, px};

/// 正文字号。对应 Velotype 的 `text_size`。
pub const FONT_SIZE: f32 = 17.0;
/// 行高。对应 Velotype 的 `text_line_height = 1.6`。
pub const LINE_HEIGHT: f32 = FONT_SIZE * 1.6;
/// 正文使用的字体族。与渲染层保持一致，否则测量值会偏移。
pub const FONT_FAMILY: &str = "Microsoft YaHei UI";

/// 一行（逻辑行）的排版结果。
struct LineEntry {
    /// 该行首个字符在全文中的字符索引。
    char_start: usize,
    /// 该行结束处的字符索引（不含换行符）。
    char_end: usize,
    /// 该行顶部相对文本块顶部的 y 偏移。
    y: f32,
    /// GPUI 的换行排版结果，用于精确取字符坐标。
    line: WrappedLine,
}

/// 文本块的排版结果。
pub struct TextLayout {
    lines: Vec<LineEntry>,
    /// 整个文本块的总高度（已包含所有自动换行）。
    pub total_height: f32,
    /// 最长一行的自然宽度。关闭自动换行时用它扩展内容区宽度。
    pub max_line_width: f32,
    /// 行高，取坐标时要用同一个值。
    line_height: Pixels,
}

impl TextLayout {
    /// 空排版：还没测量过宽度时使用，保证不 panic。
    pub fn empty() -> Self {
        Self {
            lines: Vec::new(),
            total_height: LINE_HEIGHT,
            max_line_width: 0.0,
            line_height: px(LINE_HEIGHT),
        }
    }

    /// 对给定文本做真实排版。
    ///
    /// `wrap_width` 为 `Some` 时按该宽度自动换行；为 `None` 时关闭自动换行，
    /// 每个逻辑行都按自然宽度排版，不会因容器宽度折行。
    pub fn build(
        text: &str,
        wrap_width: Option<Pixels>,
        font_size: f32,
        line_height_px: f32,
        window: &Window,
    ) -> Self {
        let line_height = px(line_height_px);
        let font = gpui::font(FONT_FAMILY);
        let runs = [TextRun {
            // 单 run 覆盖全文；len 必须等于文本字节数
            len: text.len(),
            font,
            color: gpui::transparent_black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }];

        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(text.to_string()),
                px(font_size),
                &runs,
                wrap_width.map(|width| width.max(px(1.0))),
                None,
            )
            .unwrap_or_default();

        let mut lines = Vec::with_capacity(shaped.len().max(1));
        let mut y = 0.0_f32;
        let mut char_cursor = 0_usize;
        let mut max_line_width = 0.0_f32;

        for line in shaped.iter() {
            let char_len = line.text.chars().count();
            max_line_width = max_line_width.max(f32::from(line.width()));
            // size() 已包含该逻辑行折行后的总高度
            let height = f32::from(line.size(line_height).height);
            lines.push(LineEntry {
                char_start: char_cursor,
                char_end: char_cursor + char_len,
                y,
                line: line.clone(),
            });
            y += height;
            // +1 对应被 split 掉的 '\n'
            char_cursor += char_len + 1;
        }

        // 空文本（或排版结果为空）时至少保留一行高度，避免高度为 0
        if lines.is_empty() {
            y = line_height_px;
        }

        Self {
            lines,
            total_height: y.max(line_height_px),
            max_line_width,
            line_height,
        }
    }

    /// 字符索引 → 文本块内的像素坐标（左上角为原点）。
    ///
    /// 用于把图片锚点定位到具体文字位置。
    pub fn point_for_char(&self, char_index: usize) -> Point<Pixels> {
        if self.lines.is_empty() {
            return point(px(0.0), px(0.0));
        }

        // 找到包含该字符的行；超出末尾时贴到最后一行末尾
        let entry = self
            .lines
            .iter()
            .find(|entry| char_index >= entry.char_start && char_index <= entry.char_end)
            .or_else(|| self.lines.last())
            .expect("lines 非空");

        // 行内字符索引 → 行内字节索引（避免 UTF-8 边界 panic）
        let local_chars = char_index.saturating_sub(entry.char_start);
        let local_byte = entry
            .line
            .text
            .char_indices()
            .nth(local_chars)
            .map(|(byte, _)| byte)
            .unwrap_or(entry.line.text.len());

        match entry.line.position_for_index(local_byte, self.line_height) {
            Some(p) => point(p.x, px(entry.y) + p.y),
            // 该行没有字形（空行）时，退化为行首位置
            None => point(px(0.0), px(entry.y)),
        }
    }
}
