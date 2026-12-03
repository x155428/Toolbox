//! `RichNoteEditor` 可运行示例（Velotype 深色极简外观）。
//!
//! ```text
//! cargo run --example velotype_demo
//! ```
//!
//! 示例覆盖插入/粘贴/移动/缩放/删除图片、只读切换与状态栏。
//! 组件本身不依赖本文件。

use std::io::Cursor;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Application, Bounds, Context, Entity, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Render, SharedString, Styled, Subscription, Window,
    WindowBounds, WindowOptions, div, px, size,
};

use rich_note_editor::theme as velo;
use rich_note_editor::{
    AutoSaveOptions, ChangeHandler, NoteDocument, RichNoteEditor, RichNoteEditorProps,
};

const SAMPLE_TEXT: &str = "图文混排编辑器\n\
    这是一段可以正常编辑的文字。把光标放在任意位置，点击「插入图片」，图片就会锚定到光标所在字符处。\n\
    文字会自动换行，滚动区域的高度会随内容动态增长；图片超过文本末尾时，滚动区也会跟着扩展。\n\
    选中图片后可以拖动移动、拖右下角控制点等比缩放；按 Delete 键删除选中图片。\n\
    支持从剪贴板粘贴图片（Ctrl+V）以及把本地图片文件直接拖进编辑区。\n\
    最后再补几行文字，用来验证长文本下的换行与滚动是否自然：一行文字如果足够长，就会在内容列宽度内自动折行，\
    而整个内容区域的高度会精确等于所有可见行的高度加上图片所占的空间。";

fn main() {
    Application::new().run(|cx: &mut App| {
        fc_ui::init(cx);
        // 示例采用 Velotype 的深色极简外观；组件本身不强制主题。
        fc_ui::theme::install_theme(cx, rich_note_editor::velotype_dark());

        let bounds = Bounds::centered(None, size(px(1120.0), px(760.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: true,
            show: true,
            ..Default::default()
        };

        cx.open_window(options, |window, cx| cx.new(|cx| DemoApp::new(window, cx)))
            .expect("failed to open demo window");
        cx.activate(true);
    });
}

/// 示例根视图。
struct DemoApp {
    editor: Entity<RichNoteEditor>,
    readonly: bool,
    status: SharedString,
    _subscription: Subscription,
}

impl DemoApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let document = NoteDocument {
            text: SAMPLE_TEXT.to_string(),
            images: Vec::new(),
        };
        let app = cx.entity().downgrade();
        let on_auto_save: ChangeHandler = Rc::new(move |document, _assets, cx| {
            let _ = app.update(cx, |this, cx| {
                this.status = format!("已自动保存 · {} 字符", document.char_len()).into();
                cx.notify();
            });
        });
        let editor = cx.new(|cx| {
            RichNoteEditor::new(
                RichNoteEditorProps {
                    document,
                    auto_save: AutoSaveOptions {
                        enabled: true,
                        delay_ms: 800,
                    },
                    on_auto_save: Some(on_auto_save),
                    ..Default::default()
                },
                cx,
            )
        });

        let subscription = cx.observe(&editor, |this, editor, cx| {
            let state = editor.read(cx);
            let doc = state.document();
            this.status = format!(
                "{} 字符 · {} 张图片 · 光标 {} · {} · 换行{}",
                doc.char_len(),
                doc.images.len(),
                state.caret(),
                if this.readonly { "只读" } else { "编辑" },
                if state.auto_wrap() { "开" } else { "关" },
            )
            .into();
            cx.notify();
        });

        let status: SharedString = format!(
            "{} 字符 · 0 张图片 · 光标 {} · 编辑",
            SAMPLE_TEXT.chars().count(),
            SAMPLE_TEXT.chars().count(),
        )
        .into();

        let this = Self {
            editor,
            readonly: false,
            status,
            _subscription: subscription,
        };
        // 首帧聚焦到编辑区，用户可直接输入。
        this.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
        this
    }
}

impl Render for DemoApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.editor.clone();
        let auto_wrap = self.editor.read(cx).auto_wrap();
        let minimal = self.editor.read(cx).minimal();
        let auto_save = self.editor.read(cx).auto_save();

        let mut actions = Vec::new();
        actions.push(menu_button(
            "撤销",
            editor.clone(),
            Rc::new(|editor, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.undo(window, cx);
                });
            }),
        ));
        actions.push(menu_button(
            "重做",
            editor.clone(),
            Rc::new(|editor, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.redo(window, cx);
                });
            }),
        ));
        actions.push(menu_button(
            "插入图片",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                let bytes = sample_png();
                editor.update(cx, |editor, cx| {
                    editor.insert_image_bytes(&bytes, cx);
                });
            }),
        ));
        actions.push(menu_button(
            "粘贴图片",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.paste_image_from_clipboard(cx);
                });
            }),
        ));
        actions.push(menu_button(
            "移到末尾",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    if let Some(id) = editor.selected_image() {
                        editor.move_image_after_text(id, 24.0, cx);
                    }
                });
            }),
        ));
        actions.push(menu_button(
            if self.readonly {
                "切回编辑"
            } else {
                "切为只读"
            },
            editor.clone(),
            {
                let readonly = self.readonly;
                Rc::new(move |editor, _window, cx| {
                    editor.update(cx, |editor, cx| editor.set_read_only(!readonly, cx));
                })
            },
        ));
        actions.push(menu_button(
            if auto_wrap {
                "自动换行：开"
            } else {
                "自动换行：关"
            },
            editor.clone(),
            Rc::new(move |editor, _window, cx| {
                editor.update(cx, |editor, cx| editor.set_auto_wrap(!auto_wrap, cx));
            }),
        ));
        actions.push(menu_button(
            "置顶",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    if let Some(id) = editor.selected_image() {
                        editor.bring_image_to_front(id, cx);
                    }
                });
            }),
        ));
        actions.push(menu_button(
            "置底",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    if let Some(id) = editor.selected_image() {
                        editor.send_image_to_back(id, cx);
                    }
                });
            }),
        ));
        actions.push(menu_button(
            "上层",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    if let Some(id) = editor.selected_image() {
                        editor.raise_image(id, cx);
                    }
                });
            }),
        ));
        actions.push(menu_button(
            "下层",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    if let Some(id) = editor.selected_image() {
                        editor.lower_image(id, cx);
                    }
                });
            }),
        ));
        let auto_save_options = AutoSaveOptions {
            enabled: !auto_save.enabled,
            delay_ms: auto_save.delay_ms,
        };
        actions.push(menu_button(
            if auto_save.enabled {
                "自动保存：开"
            } else {
                "自动保存：关"
            },
            editor.clone(),
            Rc::new(move |editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.set_auto_save(auto_save_options, cx)
                });
            }),
        ));
        actions.push(menu_button(
            if minimal {
                "无感模式：开"
            } else {
                "无感模式：关"
            },
            editor.clone(),
            Rc::new(move |editor, _window, cx| {
                editor.update(cx, |editor, cx| editor.set_minimal(!minimal, cx));
            }),
        ));
        actions.push(menu_button(
            "删除图片",
            editor.clone(),
            Rc::new(|editor, _window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.delete_selected(cx);
                });
            }),
        ));
        actions.push(menu_button(
            "清空",
            editor,
            Rc::new(|editor, window, cx| {
                editor.update(cx, |editor, cx| editor.clear(window, cx));
            }),
        ));

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(velo::color(velo::EDITOR_BACKGROUND))
            .text_color(velo::color(velo::TEXT_DEFAULT))
            .font_family("Microsoft YaHei UI")
            // ── 顶栏：Velotype 风格的无边框菜单行 ──
            .child(
                div()
                    .h(px(32.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .px(px(10.0))
                    .text_size(px(12.0))
                    .text_color(velo::color(velo::TEXT_MUTED))
                    .child(
                        div()
                            .mr(px(10.0))
                            .text_color(velo::color(velo::TEXT_DEFAULT))
                            .child("RichNoteEditor"),
                    )
                    .children(actions),
            )
            // ── 编辑区：直接铺满，无卡片、无边框 ──
            .child(div().flex_1().min_h(px(0.0)).child(self.editor.clone()))
            // ── 状态栏：Velotype 的 28px 低对比度状态行 ──
            .child(
                div()
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .bg(velo::color(velo::STATUS_BAR_BACKGROUND))
                    .text_size(px(11.0))
                    .text_color(velo::color(velo::TEXT_DIM))
                    .child(self.status.clone())
                    .child("拖动图片 · 拖角缩放 · 拖入文件 · Ctrl+V 粘贴 · Delete 删除"),
            )
    }
}

/// 顶栏文字按钮。
fn menu_button(
    label: &'static str,
    editor: Entity<RichNoteEditor>,
    on_click: Rc<dyn Fn(Entity<RichNoteEditor>, &mut Window, &mut App) + 'static>,
) -> impl IntoElement {
    div()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .text_color(velo::color(velo::TEXT_MUTED))
        .cursor_pointer()
        .child(label)
        .on_mouse_up(MouseButton::Left, move |_event, window, cx| {
            on_click(editor.clone(), window, cx);
        })
}

/// 生成一张示例 PNG（渐变 + 网格），不依赖外部资源文件。
fn sample_png() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

    const W: u32 = 480;
    const H: u32 = 200;
    let mut image = RgbaImage::new(W, H);
    for y in 0..H {
        for x in 0..W {
            let r = (x * 255 / W) as u8;
            let g = (y * 255 / H) as u8;
            let b = (((x + y) * 255) / (W + H)) as u8;
            let grid = if x % 40 < 2 || y % 40 < 2 { 30 } else { 0 };
            image.put_pixel(
                x,
                y,
                Rgba([r.saturating_sub(grid), g.saturating_sub(grid), b, 255]),
            );
        }
    }
    let mut bytes = Vec::new();
    let mut cursor = Cursor::new(&mut bytes);
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .expect("encode sample png");
    bytes
}
