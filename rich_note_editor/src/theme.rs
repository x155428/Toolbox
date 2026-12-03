//! Velotype 风格主题。
//!
//! 颜色、字号与间距取自 Velotype（manyougz/velotype）内置深色主题，
//! 用于 Demo 展示组件在「干净、轻量、透明」编辑器里的观感。
//!
//! 组件本身不依赖这份主题：调用方可以安装它，也可以继续使用自己的
//! fc-ui 主题；`RichNoteEditor` 只读取 `Theme::tokens` 中已安装的值。

use fc_ui::theme::{Theme, ThemeTokens, ThemeVariant};
use gpui::{Hsla, rgb, rgba};

/// 编辑器背景（Velotype `editor_background`）。
pub const EDITOR_BACKGROUND: u32 = 0x191919;
/// 正文文字色（Velotype `text_default`）。
pub const TEXT_DEFAULT: u32 = 0xf0efed;
/// 次要文字色：占位符、图片说明（Velotype `text_placeholder` 附近）。
pub const TEXT_MUTED: u32 = 0xa1a1aa;
/// 最弱的文字色：状态栏。
pub const TEXT_DIM: u32 = 0x71717a;
/// 强调色：链接、光标、选中边框（Velotype `text_link`）。
pub const ACCENT: u32 = 0x60a5fa;
/// 选区底色（Velotype `selection`）。
pub const SELECTION: u32 = 0x1c3651;
/// 状态栏背景（Velotype `status_bar_background`）。
pub const STATUS_BAR_BACKGROUND: u32 = 0x1c1c1f;
/// 图片占位与描边色（Velotype `image_placeholder_border`）。
pub const IMAGE_BORDER: u32 = 0x52525b;
/// 次级面板背景（卡片、菜单）。
pub const SURFACE: u32 = 0x1d1d20;

/// 不透明色。
pub fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// 带 alpha 的颜色，`hex` 形如 `0xRRGGBBAA`。
pub fn alpha(hex: u32) -> Hsla {
    rgba(hex).into()
}

/// 强调色。
pub fn accent() -> Hsla {
    color(ACCENT)
}

/// 构建一份 Velotype 深色主题，供 Demo 或调用方直接安装。
pub fn velotype_dark() -> Theme {
    let mut tokens = ThemeTokens::dark();

    tokens.background = color(EDITOR_BACKGROUND);
    tokens.foreground = color(TEXT_DEFAULT);
    tokens.card = color(SURFACE);
    tokens.card_foreground = color(TEXT_DEFAULT);
    tokens.popover = color(0x18181b);
    tokens.popover_foreground = color(0xf4f4f5);
    tokens.muted = color(0x232326);
    tokens.muted_foreground = color(TEXT_MUTED);
    tokens.accent = color(0x27272a);
    tokens.accent_foreground = color(0xf4f4f5);
    // TextareaState 用 primary 绘制光标与选区，这里取 Velotype 的蓝色强调。
    tokens.primary = accent();
    tokens.primary_foreground = color(0x0b1220);
    tokens.secondary = color(0x27272a);
    tokens.secondary_foreground = color(0xf4f4f5);
    tokens.destructive = color(0xef4444);
    tokens.destructive_foreground = color(0xfef2f2);
    tokens.border = color(0x3f3f46);
    tokens.input = color(0x3f3f46);
    tokens.ring = accent();

    Theme {
        variant: ThemeVariant::Dark,
        tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn velotype_theme_uses_warm_dark_palette() {
        let theme = velotype_dark();
        assert_eq!(theme.tokens.background, color(EDITOR_BACKGROUND));
        assert_eq!(theme.tokens.foreground, color(TEXT_DEFAULT));
        assert_eq!(theme.tokens.primary, accent());
    }
}
