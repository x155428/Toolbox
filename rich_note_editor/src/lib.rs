//! RichNoteEditor：GPUI 图文混合编辑器组件。
//!
//! 组件以**连续文本**为唯一编辑基底，图片是锚定在字符位置上的**浮动对象**。
//! 图片不参与文字排版，不产生文字环绕；拖动图片不会改变文字位置。
//!
//! # 快速使用
//!
//! ```ignore
//! use rich_note_editor::{NoteDocument, RichNoteEditor, RichNoteEditorProps};
//!
//! let editor = cx.new(|cx| {
//!     RichNoteEditor::new(
//!         RichNoteEditorProps {
//!             document: NoteDocument::default(),
//!             read_only: false,
//!             auto_wrap: true,
//!         },
//!         cx,
//!     )
//! });
//!
//! // 从文件插入图片，锚点为当前光标
//! editor.update(cx, |editor, cx| {
//!     editor.insert_image_path(std::path::Path::new("photo.png"), cx);
//! });
//! ```
//!
//! 组件不创建窗口、不决定主题、不负责业务持久化。调用方负责：
//!
//! - 把 [`RichNoteEditor`] 放进自己的容器；
//! - 安装自己的 `fc-ui` 主题（或使用 [`velotype_dark`]）；
//! - 通过 [`RichNoteEditorProps::on_change`] 接自动保存，持久化 [`NoteDocument`] 与 [`AssetStore`]；
//! - 需要时用 `set_background` / `set_minimal` / `set_click_through` 调整整体配置。
//!
//! 完整 API 说明见 crate 根目录的 `README.md`。

// Windows 剪贴板模块里保留 C 风格 unsafe 函数，2024 edition 下显式放开检查。
#![allow(unsafe_op_in_unsafe_fn)]

// 内部实现模块保持私有，只通过下方 re-export 暴露稳定 API。
mod clipboard;
mod document;
mod editor;
mod layout;
// 主题是可选能力，调用方可以直接使用 theme 模块里的 token。
pub mod theme;

pub use clipboard::{
    has_clipboard_image, read_clipboard_image_paths, read_clipboard_image_png,
    read_clipboard_images,
};
pub use document::{AssetId, AssetStore, ImageObject, NoteDocument, is_supported_image};
pub use editor::{AutoSaveOptions, ChangeHandler, RichNoteEditor, RichNoteEditorProps};
pub use theme::velotype_dark;

// 常用主题 token，便于调用方在自己的外壳里保持一致视觉。
pub use theme::{
    ACCENT, EDITOR_BACKGROUND, IMAGE_BORDER, SELECTION, STATUS_BAR_BACKGROUND, SURFACE,
    TEXT_DEFAULT, TEXT_DIM, TEXT_MUTED,
};
