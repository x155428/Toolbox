//! `RichNoteEditor` 组件。
//!
//! # 架构
//!
//! ```text
//! ┌────────────────────────────────────────────────┐
//! │ RichNoteEditor (Entity)                        │
//! │                                                │
//! │  ┌──────────────────────────────────────────┐  │
//! │  │ 滚动容器（overflow_y_scroll，带内边距）    │  │
//! │  │  ┌────────────────────────────────────┐  │  │
//! │  │  │ 内容区（width=100%, height=内容高） │  │  │
//! │  │  │  ┌──────────────────────────────┐  │  │  │
//! │  │  │  │ 文本层（TextareaState）       │  │  │  │
//! │  │  │  └──────────────────────────────┘  │  │  │
//! │  │  │  ┌────────┐  ┌────────┐            │  │  │
//! │  │  │  │ 图片 A  │  │ 图片 B  │   ...      │  │  │
//! │  │  │  └────────┘  └────────┘            │  │  │
//! │  │  └────────────────────────────────────┘  │  │
//! │  └──────────────────────────────────────────┘  │
//! └────────────────────────────────────────────────┘
//! ```
//!
//! # 关键设计决策
//!
//! **1. 文本层用 `TextareaState` 实体，不用 `Textarea` 组件**
//!
//! `Textarea` 硬编码了边框、背景色、内边距和校验页脚，与需求「无边框、
//! 无背景、全透明」直接冲突。而 `TextareaState` 自身实现了 `Render`，
//! 直接渲染实体得到的就是纯净的文本元素，没有任何装饰。
//!
//! 键盘编辑能力由 `wire_actions` 挂载：它注册 `Textarea` 键位上下文与
//! 全套编辑动作（方向键、退格、复制粘贴等）。**不能只渲染实体**，
//! 否则敲键盘不会有任何反应。
//!
//! **2. 只读与编辑共用同一渲染路径**
//!
//! 两者都是 `TextareaState`，区别只是 `disabled` 标志。`disabled = true`
//! 时它不注册输入处理器、不挂编辑动作，于是既不能输入也不能删改，
//! 但排版与绘制完全不变——切换模式时文字不会跳动。
//!
//! **3. 图片是绝对定位的兄弟节点，不是文本的子孙**
//!
//! 图片放在文本层之上，用 `absolute` 定位。这样图片能压住文字，
//! 而文字排版完全不受影响——这正是需求的核心诉求。
//!
//! **4. 高度 = max(文本真实排版高度, 图片最低点)**
//!
//! 文本高度由 `layout::TextLayout` 用真实排版测量得出（含自动换行），
//! 图片最低点由锚点位置 + 偏移 + 高度算出。取两者最大值，
//! 保证「图片在文本末尾之后」时滚动区也正确扩展。
//!
//! **5. 视觉参考 Velotype**
//!
//! 内容列居中并限制最大宽度，正文 17px / 1.6 倍行高，四周 24px 留白；
//! 图片为圆角浮动对象，选中时只出现蓝色描边与右下角控制点。
//! 组件只读取已安装主题的 tokens，不自行决定主题。

use std::rc::Rc;
use std::time::{Duration, Instant};

use fc_ui::components::textarea::wire_actions;
use fc_ui::components::textarea_state::TextareaEvent;
use fc_ui::components::textarea_state::TextareaState;
use fc_ui::theme::{Theme, use_theme};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, AsyncApp, AsyncWindowContext, Context, Entity, ExternalPaths, FocusHandle,
    Focusable, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels, Render, ScrollHandle, Size,
    StatefulInteractiveElement as _, Styled, StyledImage as _, Timer, WeakEntity, Window, div, img,
    point, px, size,
};

use crate::clipboard;
use crate::document::{
    AssetId, AssetStore, ImageObject, NoteDocument, is_supported_image, remap_anchors,
};
use crate::layout::{FONT_FAMILY, FONT_SIZE, LINE_HEIGHT, TextLayout};
use crate::theme as velo;

/// 居中内容列的最大宽度。参考 Velotype 的阅读宽度。
const MAX_CONTENT_WIDTH: f32 = 760.0;
/// 内容区四周内边距。对应 Velotype 的 `editor_padding`。
const CONTENT_PADDING_X: f32 = 24.0;
/// 内容区上下内边距。
const CONTENT_PADDING_Y: f32 = 24.0;
/// 底部余量，避免最后一行紧贴容器底边。
const BOTTOM_GAP: f32 = 32.0;
/// 图片最大显示宽度上限（像素）。超过则等比缩小。
const MAX_IMAGE_WIDTH: f32 = 720.0;
/// 图片最大显示高度上限。对应 Velotype 的 `image_root_max_height`。
const MAX_IMAGE_HEIGHT: f32 = 420.0;
/// 缩放时的最小尺寸，防止拖成 0 导致无法再选中。
const MIN_IMAGE_SIZE: f32 = 48.0;
/// 缩放手柄边长。
const HANDLE_SIZE: f32 = 10.0;
/// 图片圆角。对应 Velotype 的 `image_radius`。
const IMAGE_RADIUS: f32 = 12.0;
/// 空文档占位提示。
const PLACEHOLDER: &str = "开始书写…";
/// 撤销栈上限，避免长时间编辑占用无限内存。
const HISTORY_LIMIT: usize = 100;
/// 连续文字输入合并成一次撤销的静默间隔。
const TEXT_COALESCE: Duration = Duration::from_millis(800);
/// 图片拖动期间兜底轮询光标位置的间隔（毫秒）。
const DRAG_POLL_MS: u64 = 8;

/// 文档变更回调：用户编辑（输入、图片增删改、层级调整、撤销重做）后触发。
///
/// 适合接自动保存：回调拿到的是当前文档与资源快照，不需要再回读组件。
pub type ChangeHandler = Rc<dyn Fn(&NoteDocument, &AssetStore, &mut App)>;

/// 自动保存配置。
///
/// 组件只负责在最末一次编辑后等待 `delay_ms` 静默期，
/// 再触发 [`RichNoteEditorProps::on_auto_save`]；真正的落盘由宿主完成。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoSaveOptions {
    /// 是否启用自动保存回调。
    pub enabled: bool,
    /// 静默期，单位毫秒；期间继续编辑会顺延。
    pub delay_ms: u64,
}

impl Default for AutoSaveOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_ms: 800,
        }
    }
}

/// 一次可撤销的文档快照。
#[derive(Clone)]
struct HistoryEntry {
    document: NoteDocument,
    at: Instant,
    /// 连续文字输入可以合并，图片/层级等操作每次单独入栈。
    text: bool,
}

/// 当前拖拽状态。
///
/// 只存「上一次的鼠标位置」，位移由相邻两次位置相减得到。
/// GPUI 的 `MouseMoveEvent` 没有 delta 字段，必须自己记录。
#[derive(Clone, Copy, Debug)]
enum DragMode {
    /// 移动图片本体。
    Move {
        image_id: u64,
        /// 上一次鼠标的屏幕坐标。
        last_x: f32,
        last_y: f32,
    },
    /// 拖动右下角手柄缩放。
    Resize {
        image_id: u64,
        /// 按下时的宽度，缩放基于它计算比例。
        start_width: f32,
        /// 上一次鼠标的屏幕 x 坐标。
        last_x: f32,
    },
}

/// 组件状态。
pub struct RichNoteEditor {
    /// 文档：文本 + 图片。
    document: NoteDocument,
    /// 图片资源仓库。
    assets: AssetStore,
    /// 文本编辑内核。
    text_state: Entity<TextareaState>,
    /// 外层滚动句柄。
    scroll_handle: ScrollHandle,
    /// 当前选中的图片 id。
    selected: Option<u64>,
    /// 当前拖拽状态。
    drag: Option<DragMode>,
    /// 只读模式。
    read_only: bool,
    /// 是否按内容列宽度自动换行。关闭后文本按最长行扩展并支持横向滚动。
    auto_wrap: bool,
    /// 上一次测量到的内容宽度，用于检测宽度变化后重排。
    measured_width: Pixels,
    /// 上一次文本排版结果，供图片锚点定位复用。
    layout_cache: Option<Rc<TextLayout>>,
    /// 上次布局用的文本快照，避免文本没变时重复排版。
    layout_text: String,
    /// 上次布局用的宽度。
    layout_width: Pixels,
    /// 光标所在字符索引。
    ///
    /// `TextareaState` 的选区字段是私有的，也没有公开 getter，
    /// 所以这里用「编辑增量」推导光标：一次编辑后光标必然落在
    /// 插入内容的末尾（= 公共前缀长度 + 插入长度）。
    /// 这对输入、粘贴、删除都成立，也是插入图片时最需要的场景。
    caret: usize,
    /// 下一次渲染时是否需要把光标滚入可视区。
    follow_caret: bool,
    /// 下一个图片对象 id。
    next_image_id: u64,
    /// 背景色（可带 alpha）。`None` 表示完全透明，由宿主决定底色。
    background: Option<Hsla>,
    /// 背景透明度（0.0–1.0）：只作用于背景色，不影响文字与图片。
    background_opacity: f32,
    /// 内容统一缩放：文字与图片共用同一基底与缩放系数，默认 1.0。
    content_scale: f32,
    /// 无感模式：隐藏占位提示与图片选中装饰，只保留内容。
    minimal: bool,
    /// 是否让宿主窗口点击穿透。
    click_through: bool,
    /// 已同步到窗口的点击穿透状态，避免每帧重复设置。
    click_through_applied: Option<bool>,
    /// 用户编辑后的变更回调。
    on_change: Option<ChangeHandler>,
    /// 自动保存配置。
    auto_save: AutoSaveOptions,
    /// 静默期结束后的自动保存回调。
    on_auto_save: Option<ChangeHandler>,
    /// 自动保存代际，用于判断静默期内是否又有编辑。
    auto_save_generation: u64,
    /// 是否已有自动保存任务在等待。
    auto_save_pending: bool,
    /// 由只读切回可编辑时，下一次渲染结束后自动聚焦正文。
    focus_on_edit: bool,
    /// 撤销栈，保存操作前的文档快照。
    undo_stack: Vec<HistoryEntry>,
    /// 重做栈，保存撤销前的文档快照。
    redo_stack: Vec<HistoryEntry>,
    /// 本次拖拽是否已经入栈，保证一次拖动只产生一步撤销。
    drag_dirty: bool,
    /// 拖拽代际：每轮拖动自增，旧的兜底轮询任务据此退出。
    drag_seq: u64,
    /// 撤销/重做后禁止与旧快照合并，避免新输入被并进更早的历史。
    history_barrier: bool,
    /// 选中图片后拦截 Delete / Backspace 的订阅，必须随组件一起存活。
    _key_sub: Option<gpui::Subscription>,
    /// 文档代际：整体替换文档（切换记录）时自增，用于丢弃过期的后台导入结果。
    document_generation: u64,
    /// 是否已有图片导入任务在后台执行。
    image_import_pending: bool,
}

/// 组件构造参数。对应需求「对外接口」一节。
pub struct RichNoteEditorProps {
    /// 初始文档：连续文本 + 浮动图片集合。
    pub document: NoteDocument,
    /// 是否以只读模式创建；创建后可用 [`RichNoteEditor::set_read_only`] 切换。
    pub read_only: bool,
    /// 是否自动换行，默认 `true`。
    pub auto_wrap: bool,
    /// 背景色（可带 alpha），默认透明。
    pub background: Option<Hsla>,
    /// 背景透明度（0.0–1.0），默认 `1.0`（背景完全不透明）。
    ///
    /// 与 `background` 配合：实际绘制时背景 alpha = `background` 的 alpha ×
    /// 本值。贴屏等需要「内容清晰、背景透明」的场景把它调到 0，
    /// 再单独用宿主的整体透明度控制整窗，两者互不影响。
    pub background_opacity: f32,
    /// 内容统一缩放（0.1–10.0），默认 `1.0`。
    ///
    /// 文字字号 / 行高、图片尺寸、图片偏移与内容高度都乘同一个系数，
    /// 文本层与图片层使用同一基底，缩放时不会出现「图片变了文字没变」。
    /// 贴屏把窗口宽度换算成该值即可实现整页等比缩放。
    pub content_scale: f32,
    /// 无感模式：只显示内容，隐藏占位提示与图片选中装饰。
    pub minimal: bool,
    /// 是否让宿主窗口点击穿透（创建后由首帧同步到窗口）。
    pub click_through: bool,
    /// 用户编辑后的变更回调（立即触发）。
    pub on_change: Option<ChangeHandler>,
    /// 自动保存开关与静默时长。
    pub auto_save: AutoSaveOptions,
    /// 静默期结束后的自动保存回调；未配置时不会触发。
    pub on_auto_save: Option<ChangeHandler>,
}

impl Default for RichNoteEditorProps {
    fn default() -> Self {
        Self {
            document: NoteDocument::default(),
            read_only: false,
            auto_wrap: true,
            background: None,
            background_opacity: 1.0,
            content_scale: 1.0,
            minimal: false,
            click_through: false,
            on_change: None,
            auto_save: AutoSaveOptions::default(),
            on_auto_save: None,
        }
    }
}

impl RichNoteEditor {
    /// 创建组件。
    pub fn new(props: RichNoteEditorProps, cx: &mut Context<Self>) -> Self {
        let initial_text = props.document.text.clone();
        let caret = initial_text.chars().count();
        let placeholder = if props.minimal { "" } else { PLACEHOLDER };
        let text_state = cx.new(|cx| {
            TextareaState::new(cx)
                .value(initial_text)
                .placeholder(placeholder)
                .disabled(props.read_only)
        });

        // 监听文本变化：把新文本同步进文档，并迁移图片锚点。
        // 注意 `TextareaEvent::Change` 不携带数据，必须自己读 `content()`。
        cx.subscribe(
            &text_state,
            |this: &mut Self, state, event: &TextareaEvent, cx| {
                if matches!(event, TextareaEvent::Change) {
                    let new_text = state.read(cx).content().to_string();
                    this.apply_text_change(new_text, cx);
                }
            },
        )
        .detach();

        // 选中图片后 Delete / Backspace 应删除图片。焦点在文本层时按键会先被
        // Input 自带的 delete 动作消费，所以必须在动作派发前拦截。
        let key_entity = cx.entity().downgrade();
        let key_sub = cx.intercept_keystrokes(move |event, window, cx| {
            let key = event.keystroke.key.to_ascii_lowercase();
            if key != "delete" && key != "backspace" {
                return;
            }
            let modifiers = &event.keystroke.modifiers;
            if modifiers.control || modifiers.platform || modifiers.alt {
                return;
            }
            let removed = key_entity
                .update(cx, |this, cx| {
                    if this.selected.is_none() || this.read_only {
                        return false;
                    }
                    // 只处理本窗口内获得焦点的编辑器，避免跨窗口误删。
                    if !this.text_state.read(cx).focus_handle(cx).is_focused(window) {
                        return false;
                    }
                    this.delete_selected(cx)
                })
                .unwrap_or(false);
            if removed {
                cx.stop_propagation();
            }
        });

        Self {
            document: props.document,
            assets: AssetStore::default(),
            text_state,
            scroll_handle: ScrollHandle::new(),
            selected: None,
            drag: None,
            read_only: props.read_only,
            auto_wrap: props.auto_wrap,
            measured_width: px(0.0),
            layout_cache: None,
            layout_text: String::new(),
            layout_width: px(0.0),
            caret,
            follow_caret: false,
            next_image_id: 1,
            background: props.background,
            background_opacity: props.background_opacity.clamp(0.0, 1.0),
            content_scale: props.content_scale.clamp(0.1, 10.0),
            minimal: props.minimal,
            click_through: props.click_through,
            click_through_applied: None,
            on_change: props.on_change,
            auto_save: props.auto_save,
            on_auto_save: props.on_auto_save,
            auto_save_generation: 0,
            auto_save_pending: false,
            focus_on_edit: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            drag_dirty: false,
            drag_seq: 0,
            history_barrier: false,
            _key_sub: Some(key_sub),
            document_generation: 0,
            image_import_pending: false,
        }
    }

    // ── 对外接口 ────────────────────────────────────────────────

    /// 获取文档快照。
    pub fn document(&self) -> &NoteDocument {
        &self.document
    }

    /// 已缓存的图片资源数量。
    pub fn asset_count(&self) -> usize {
        self.assets.len()
    }

    /// 图片资源仓库（只读）。
    ///
    /// 文档只保存 `asset_id` 引用；调用方持久化时可用
    /// [`AssetStore::ids`] + [`AssetStore::bytes`] 逐张保存资源。
    pub fn assets(&self) -> &AssetStore {
        &self.assets
    }

    /// 当前选中的图片。
    pub fn selected_image(&self) -> Option<u64> {
        self.selected
    }

    /// 是否只读。
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// 是否开启自动换行。
    pub fn auto_wrap(&self) -> bool {
        self.auto_wrap
    }

    /// 切换自动换行。
    ///
    /// 开启时文本在内容列宽度内折行；关闭后文本保持自然行宽，
    /// 内容区按最长行扩展并支持横向滚动。切换会立即重排。
    pub fn set_auto_wrap(&mut self, auto_wrap: bool, cx: &mut Context<Self>) {
        if self.auto_wrap == auto_wrap {
            return;
        }
        self.auto_wrap = auto_wrap;
        self.invalidate_layout();
        self.follow_caret = true;
        cx.notify();
    }

    /// 宿主在窗口尺寸变化后主动告知可用宽度（宿主内容区宽度，未扣除编辑器内边距）。
    ///
    /// 贴屏等独立窗口调整大小时调用：立即按新宽度重排，不必等下一帧
    /// `on_children_prepainted` 回填测量值，避免放大时文本仍按旧宽度换行。
    pub fn set_host_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let content_width = (width - px(CONTENT_PADDING_X * 2.0)).max(px(1.0));
        if (f32::from(self.measured_width) - f32::from(content_width)).abs() > 0.5 {
            self.measured_width = content_width;
            self.invalidate_layout();
            cx.notify();
        }
    }

    /// 当前背景色；`None` 表示透明。
    pub fn background(&self) -> Option<Hsla> {
        self.background
    }

    /// 设置背景色，`None` 表示透明。
    ///
    /// 背景 alpha 小于 1 时，宿主窗口需要以透明背景创建才能看到效果。
    /// 只控制背景的透明度请用 [`Self::set_background_opacity`]，
    /// 它不会影响文字与图片。
    pub fn set_background(&mut self, background: Option<Hsla>, cx: &mut Context<Self>) {
        self.background = background;
        cx.notify();
    }

    /// 当前背景透明度（0.0–1.0）。
    pub fn background_opacity(&self) -> f32 {
        self.background_opacity
    }

    /// 设置背景透明度（0.0–1.0），只影响背景，不影响文字与图片。
    ///
    /// 实际背景 alpha = `background` 的 alpha × 本值：`0.0` 表示背景完全透明
    /// （内容仍按自身颜色绘制），`1.0` 表示背景按 `background` 原样绘制。
    /// 用于「整体透明度」与「背景透明度」分开调节的场景（如贴屏悬浮窗）。
    pub fn set_background_opacity(&mut self, opacity: f32, cx: &mut Context<Self>) {
        let opacity = opacity.clamp(0.0, 1.0);
        if (self.background_opacity - opacity).abs() < f32::EPSILON {
            return;
        }
        self.background_opacity = opacity;
        cx.notify();
    }

    /// 当前内容统一缩放系数。
    pub fn content_scale(&self) -> f32 {
        self.content_scale
    }

    /// 设置内容统一缩放（0.1–10.0）。
    ///
    /// 文字字号 / 行高、图片尺寸、图片偏移与内容高度共用这一系数，
    /// 文本层与图片层的基底保持一致，缩放时不会出现图片挤压变形、
    /// 文字不变小的失衡。缩放只影响显示，不改写文档内容。
    pub fn set_content_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = scale.clamp(0.1, 10.0);
        if (self.content_scale - scale).abs() < 1e-4 {
            return;
        }
        self.content_scale = scale;
        // 字号变了，文本必须重新排版，图片锚点也随之重算。
        self.invalidate_layout();
        cx.notify();
    }

    /// 测量内容在基础字号（scale = 1）下的自然尺寸，单位为逻辑像素，
    /// 已包含编辑器自身的内边距。
    ///
    /// 文本按不换行排版取最长行宽度，图片按文档尺寸参与计算，因此宿主可以
    /// 据此创建与内容匹配的窗口，避免把长内容挤进固定窄列。只测量，不改动
    /// 当前排版缓存。
    pub fn measure_natural_size(&self, window: &Window) -> Size<Pixels> {
        let layout = TextLayout::build(
            &self.document.text,
            None,
            FONT_SIZE,
            LINE_HEIGHT,
            window,
        );
        let mut content_width = layout.max_line_width;
        for image in &self.document.images {
            content_width = content_width.max(image.width);
        }
        let content_width = content_width.max(MIN_IMAGE_SIZE);

        let mut content_height = layout.total_height;
        for image in &self.document.images {
            let anchor = layout.point_for_char(image.anchor);
            let (_, display_h) = self.image_display_size_with_scale(image, content_width, 1.0);
            content_height = content_height.max(f32::from(anchor.y) + image.offset_y + display_h);
        }

        size(
            px(content_width + CONTENT_PADDING_X * 2.0),
            px(content_height + BOTTOM_GAP + CONTENT_PADDING_Y * 2.0),
        )
    }

    /// 是否处于无感模式。
    pub fn minimal(&self) -> bool {
        self.minimal
    }

    /// 切换无感模式：隐藏占位提示、图片选中描边与缩放手柄，只保留内容。
    pub fn set_minimal(&mut self, minimal: bool, cx: &mut Context<Self>) {
        if self.minimal == minimal {
            return;
        }
        self.minimal = minimal;
        self.text_state.update(cx, |state, _| {
            state.placeholder = if minimal {
                "".into()
            } else {
                PLACEHOLDER.into()
            };
        });
        cx.notify();
    }

    /// 是否让宿主窗口点击穿透。
    pub fn click_through(&self) -> bool {
        self.click_through
    }

    /// 设置宿主窗口点击穿透。
    ///
    /// 开启后窗口不再接收鼠标事件，需要宿主提供关闭入口（快捷键/托盘等）。
    pub fn set_click_through(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.click_through = enabled;
        self.click_through_applied = Some(enabled);
        window.set_mouse_passthrough(enabled);
        cx.notify();
    }

    /// 当前自动保存配置。
    pub fn auto_save(&self) -> AutoSaveOptions {
        self.auto_save
    }

    /// 设置自动保存开关与静默时长。
    ///
    /// 关闭后不再触发 `on_auto_save`；已挂起的等待会被取消。
    pub fn set_auto_save(&mut self, options: AutoSaveOptions, cx: &mut Context<Self>) {
        self.auto_save = options;
        if !options.enabled {
            self.auto_save_pending = false;
        }
        cx.notify();
    }

    /// 立即触发一次自动保存回调（若有），用于失焦/关闭前冲刷。
    ///
    /// 返回是否实际调用了 `on_auto_save`。
    pub fn flush_auto_save(&mut self, cx: &mut Context<Self>) -> bool {
        self.auto_save_pending = false;
        let Some(handler) = self.on_auto_save.clone() else {
            return false;
        };
        handler(&self.document, &self.assets, cx);
        true
    }

    /// 是否还有可撤销的操作。
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// 是否还有可重做的操作。
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// 撤销一步。返回是否实际撤销了。
    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.read_only {
            return false;
        }
        let Some(entry) = self.undo_stack.pop() else {
            return false;
        };
        let current = HistoryEntry {
            document: self.document.clone(),
            at: Instant::now(),
            text: false,
        };
        self.redo_stack.push(current);
        self.restore_document(entry.document, window, cx);
        true
    }

    /// 重做一步。返回是否实际重做了。
    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.read_only {
            return false;
        }
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        let current = HistoryEntry {
            document: self.document.clone(),
            at: Instant::now(),
            text: false,
        };
        self.undo_stack.push(current);
        self.restore_document(entry.document, window, cx);
        true
    }

    /// 把图片提到最顶层。已是最顶层时返回 `false`。
    pub fn bring_image_to_front(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(current) = self.image_z_index(id) else {
            return false;
        };
        if !self
            .document
            .images
            .iter()
            .any(|image| image.id != id && image.z_index > current)
        {
            return false;
        }
        self.push_history(false);
        self.document.bring_to_front(id);
        self.selected = Some(id);
        cx.notify();
        self.emit_change(cx);
        true
    }

    /// 把图片压到最底层。已是最底层时返回 `false`。
    pub fn send_image_to_back(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(current) = self.image_z_index(id) else {
            return false;
        };
        if !self
            .document
            .images
            .iter()
            .any(|image| image.id != id && image.z_index < current)
        {
            return false;
        }
        self.push_history(false);
        self.document.send_to_back(id);
        self.selected = Some(id);
        cx.notify();
        self.emit_change(cx);
        true
    }

    /// 图片上移一层。已在最顶层时返回 `false`。
    pub fn raise_image(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        self.shift_image_layer(id, true, cx)
    }

    /// 图片下移一层。已在最底层时返回 `false`。
    pub fn lower_image(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        self.shift_image_layer(id, false, cx)
    }

    fn shift_image_layer(&mut self, id: u64, up: bool, cx: &mut Context<Self>) -> bool {
        let Some(current) = self.image_z_index(id) else {
            return false;
        };
        let can_move = self.document.images.iter().any(|image| {
            image.id != id
                && if up {
                    image.z_index > current
                } else {
                    image.z_index < current
                }
        });
        if !can_move {
            return false;
        }
        self.push_history(false);
        if up {
            self.document.raise(id);
        } else {
            self.document.lower(id);
        }
        self.selected = Some(id);
        cx.notify();
        self.emit_change(cx);
        true
    }

    fn image_z_index(&self, id: u64) -> Option<i32> {
        self.document
            .images
            .iter()
            .find(|image| image.id == id)
            .map(|image| image.z_index)
    }

    /// 当前光标字符索引。
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// 设置只读。只切换权限，不换渲染路径。
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only == read_only {
            return;
        }
        self.read_only = read_only;
        // `disabled` 是公开字段：置 true 后 `TextareaState` 不再注册输入处理器，
        // 也不再挂编辑动作，从而真正禁止输入与删改。
        self.text_state.update(cx, |state, _| {
            state.disabled = read_only;
        });
        if read_only {
            // 只读时清掉选中与拖拽，避免残留控制点
            self.selected = None;
            self.drag = None;
        } else {
            // 切回可编辑：等下一帧渲染完成后主动聚焦，避免宿主忘记聚焦。
            self.focus_on_edit = true;
        }
        cx.notify();
    }

    /// 整体替换内容。锚点会按新文本重新夹紧，并清空撤销/重做历史。
    pub fn set_document(
        &mut self,
        document: NoteDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_document(document, window, cx);
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// 替换文档但保留撤销/重做历史。
    fn apply_document(
        &mut self,
        document: NoteDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = document.text.clone();
        self.document = document;
        // 文档被整体替换（切换记录）：此前发起的后台图片导入结果必须作废。
        self.document_generation = self.document_generation.wrapping_add(1);
        self.document.clamp_all_anchors();
        self.selected = None;
        self.drag = None;
        // 加载已有文档时不能从 1 重新计数，否则新图片会与旧图片 id 冲突。
        self.next_image_id = self
            .document
            .images
            .iter()
            .map(|image| image.id)
            .max()
            .unwrap_or(0)
            + 1;
        self.caret = text.chars().count();
        self.text_state.update(cx, |state, cx| {
            state.set_value(text, window, cx);
        });
        // 切换记录后从头阅读，避免沿用上一条记录的滚动位置。
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.invalidate_layout();
        cx.notify();
    }

    /// 同时替换文档与图片资源。
    ///
    /// 用于加载已保存内容：先从持久化数据重建 [`AssetStore`]，
    /// 再连同 [`NoteDocument`] 一起交给组件。
    pub fn set_document_with_assets(
        &mut self,
        document: NoteDocument,
        assets: AssetStore,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.assets = assets;
        self.set_document(document, window, cx);
    }

    /// 只登记图片资源，不插入文档。
    ///
    /// 适合加载阶段先重建资源缓存，之后再通过
    /// [`RichNoteEditor::insert_image_asset`] 或 `set_document_with_assets`
    /// 建立引用。
    pub fn register_image_bytes(&mut self, bytes: &[u8]) -> Option<AssetId> {
        self.assets.insert(bytes).map(|(id, _, _)| id)
    }

    /// 从文件登记图片资源，不插入文档。
    pub fn register_image_path(&mut self, path: &std::path::Path) -> Option<AssetId> {
        if !is_supported_image(path) {
            return None;
        }
        self.assets.insert_path(path).map(|(id, _, _)| id)
    }

    /// 从字节插入图片（PNG/JPEG/BMP 均可）。
    ///
    /// 插入位置取当前光标处的字符索引作为锚点。
    pub fn insert_image_bytes(&mut self, bytes: &[u8], cx: &mut Context<Self>) -> Option<u64> {
        // 只读模式先拒绝，避免白白解析一份资源。
        if self.read_only {
            return None;
        }
        let (asset_id, _, _) = self.assets.insert(bytes)?;
        self.insert_image_asset(asset_id, cx)
    }

    /// 从文件路径插入图片。非图片或解码失败返回 None。
    pub fn insert_image_path(
        &mut self,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if self.read_only || !is_supported_image(path) {
            return None;
        }
        let (asset_id, _, _) = self.assets.insert_path(path)?;
        self.insert_image_asset(asset_id, cx)
    }

    /// 用已入库的资源插入图片，锚点为当前光标。
    pub fn insert_image_asset(&mut self, asset_id: AssetId, cx: &mut Context<Self>) -> Option<u64> {
        // 只读模式下任何写入都必须被拒绝：文件拖入、粘贴、外部 API 调用都走这里。
        if self.read_only {
            return None;
        }
        let (natural_w, natural_h) = self.assets.size(asset_id)?;
        // 图片不能比当前内容列更宽，否则插入后立即越界。
        // 首帧尚未测量时按内容列上限处理，避免把图片压成最小尺寸。
        let column_width = if self.measured_width > px(1.0) {
            f32::from(self.measured_width)
        } else {
            MAX_CONTENT_WIDTH
        } / self.content_scale;
        let max_width = MAX_IMAGE_WIDTH.min(column_width);
        let (width, height) = fit_within(natural_w, natural_h, max_width, MAX_IMAGE_HEIGHT);

        // 需求要求「插入位置由当前文本光标位置决定」
        let anchor = self.document.clamp_anchor(self.caret);
        let id = self.next_image_id;
        self.next_image_id += 1;
        let z_index = self.document.next_z_index();

        self.push_history(false);
        self.document.images.push(ImageObject {
            id,
            asset_id,
            anchor,
            offset_x: 0.0,
            offset_y: 0.0,
            width,
            height,
            natural_width: natural_w,
            natural_height: natural_h,
            z_index,
        });

        self.selected = Some(id);
        self.follow_caret = true;
        self.invalidate_layout();
        cx.notify();
        self.emit_change(cx);
        Some(id)
    }

    /// 删除图片。
    pub fn delete_image(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self.read_only {
            return false;
        }
        if !self.document.images.iter().any(|image| image.id == id) {
            return false;
        }
        self.push_history(false);
        let removed = self.document.remove_image(id);
        if removed {
            if self.selected == Some(id) {
                self.selected = None;
            }
            if matches!(self.drag, Some(DragMode::Move { image_id, .. } | DragMode::Resize { image_id, .. }) if image_id == id)
            {
                self.drag = None;
            }
            self.invalidate_layout();
            cx.notify();
            self.emit_change(cx);
        }
        removed
    }

    /// 删除当前选中的图片。
    pub fn delete_selected(&mut self, cx: &mut Context<Self>) -> bool {
        match self.selected {
            Some(id) => self.delete_image(id, cx),
            None => false,
        }
    }

    /// 把图片移到文本末尾之后，用于验证「滚动区正确扩展」。
    pub fn move_image_after_text(&mut self, id: u64, gap: f32, cx: &mut Context<Self>) {
        if !self.document.images.iter().any(|image| image.id == id) {
            return;
        }
        self.push_history(false);
        self.document.push_image_after_text(id, gap);
        self.invalidate_layout();
        cx.notify();
        self.emit_change(cx);
    }

    /// 清空文档（文本与图片一起清掉）。
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.text.is_empty() && self.document.images.is_empty() {
            return;
        }
        self.push_history(false);
        self.apply_document(NoteDocument::default(), window, cx);
        self.emit_change(cx);
    }

    /// 从剪贴板粘贴图片。返回是否成功插入。
    ///
    /// 两条来源都要处理：
    /// 1. 截图 / 网页复制 → 剪贴板里有位图（`CF_DIB`）；
    /// 2. 资源管理器复制文件 → 剪贴板里只有文件路径（`CF_HDROP`），
    ///    直接按文本粘贴会得到一串路径，因此这里挑出图片文件按图片插入。
    pub fn paste_image_from_clipboard(&mut self, cx: &mut Context<Self>) -> bool {
        if self.read_only {
            return false;
        }
        if let Some(png_bytes) = clipboard::read_clipboard_image_png() {
            return self.insert_image_bytes(&png_bytes, cx).is_some();
        }
        let mut inserted = false;
        for path in clipboard::read_clipboard_image_paths() {
            inserted |= self.insert_image_path(&path, cx).is_some();
        }
        inserted
    }

    /// 让文本层获得焦点。
    pub fn focus(&self, window: &mut Window, cx: &App) {
        self.text_state.read(cx).focus_handle(cx).focus(window);
    }

    // ── 内部逻辑 ────────────────────────────────────────────────

    /// 记录一次可撤销的文档快照。
    ///
    /// `text = true` 时，静默窗口内的连续输入合并成一步撤销。
    fn push_history(&mut self, text: bool) {
        if text
            && !self.history_barrier
            && let Some(last) = self.undo_stack.last_mut()
            && last.text
            && last.at.elapsed() < TEXT_COALESCE
        {
            last.at = Instant::now();
            // 合并期间产生的新编辑同样会让重做栈失效。
            self.redo_stack.clear();
            return;
        }
        self.history_barrier = false;
        self.undo_stack.push(HistoryEntry {
            document: self.document.clone(),
            at: Instant::now(),
            text,
        });
        if self.undo_stack.len() > HISTORY_LIMIT {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// 用历史快照恢复文档。保留当前滚动位置，便于连续撤销。
    fn restore_document(
        &mut self,
        document: NoteDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let caret = self.caret;
        let offset = self.scroll_handle.offset();
        self.apply_document(document, window, cx);
        // apply_document 会把光标放到文末；撤销/重做要留在原来的编辑位置，
        // 否则视图会一路滚到底部，光标跑到窗口外面。
        self.caret = caret.min(self.document.text.chars().count());
        self.scroll_handle.set_offset(offset);
        self.follow_caret = true;
        // 撤销/重做之后的第一次输入必须单独成一步，不能并进旧快照。
        self.history_barrier = true;
        self.emit_change(cx);
    }

    /// 通知宿主文档已变化，并按配置调度自动保存。
    fn emit_change(&mut self, cx: &mut Context<Self>) {
        if let Some(handler) = self.on_change.as_ref() {
            handler(&self.document, &self.assets, cx);
        }
        if !self.auto_save.enabled || self.on_auto_save.is_none() {
            return;
        }
        self.auto_save_generation = self.auto_save_generation.wrapping_add(1);
        if self.auto_save_pending {
            return;
        }
        self.auto_save_pending = true;
        let delay = self.auto_save.delay_ms.max(50);
        let mut seen = self.auto_save_generation;
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                loop {
                    Timer::after(Duration::from_millis(delay)).await;
                    let Ok(Some(generation)) = this.update(&mut cx, |this, _| {
                        if !this.auto_save_pending || !this.auto_save.enabled {
                            return None;
                        }
                        Some(this.auto_save_generation)
                    }) else {
                        return;
                    };
                    // 静默期内还有编辑：顺延到下一个窗口。
                    if generation != seen {
                        seen = generation;
                        continue;
                    }
                    this.update(&mut cx, |this, cx| {
                        this.auto_save_pending = false;
                        if this.auto_save.enabled
                            && let Some(handler) = this.on_auto_save.as_ref()
                        {
                            handler(&this.document, &this.assets, cx);
                        }
                    })
                    .ok();
                    return;
                }
            }
        })
        .detach();
    }

    /// 文本内容变化：同步文档 + 迁移锚点 + 推导光标。
    fn apply_text_change(&mut self, new_text: String, cx: &mut Context<Self>) {
        if new_text == self.document.text {
            return;
        }
        self.push_history(true);
        let old_chars: Vec<char> = self.document.text.chars().collect();
        let new_chars: Vec<char> = new_text.chars().collect();
        let prefix = old_chars
            .iter()
            .zip(new_chars.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let max_suffix = old_chars.len().min(new_chars.len()) - prefix;
        let suffix = old_chars
            .iter()
            .rev()
            .zip(new_chars.iter().rev())
            .take(max_suffix)
            .take_while(|(a, b)| a == b)
            .count();

        // 光标落在插入内容的末尾
        self.caret = prefix + (new_chars.len() - prefix - suffix);
        self.follow_caret = true;
        // 文本被编辑：图片的选中态失效，避免 Delete/Backspace 误删图片。
        self.selected = None;

        remap_anchors(&mut self.document, &new_text);
        self.invalidate_layout();
        cx.notify();
        self.emit_change(cx);
    }

    fn invalidate_layout(&mut self) {
        self.layout_cache = None;
        self.layout_text.clear();
    }

    /// 确保排版缓存与当前文本、宽度、统一缩放一致。
    fn ensure_layout(&mut self, width: Pixels, window: &Window) -> Rc<TextLayout> {
        if let Some(cache) = self.layout_cache.as_ref()
            && self.layout_text == self.document.text
            && self.layout_width == width
        {
            return cache.clone();
        }

        // 文本层与图片层使用同一个 content_scale。文字按缩放后的字号排版，
        // 锚点坐标也随之缩放，因此图片锚点天然落在同一坐标系上。
        let scale = self.content_scale;
        let wrap_width = self.auto_wrap.then_some(width);
        let layout = Rc::new(TextLayout::build(
            &self.document.text,
            wrap_width,
            FONT_SIZE * scale,
            LINE_HEIGHT * scale,
            window,
        ));
        self.layout_text = self.document.text.clone();
        self.layout_width = width;
        self.layout_cache = Some(layout.clone());
        layout
    }

    /// 图片的绘制尺寸：文档尺寸 × 统一缩放，超宽时等比缩小到内容列宽。
    ///
    /// 只影响显示，不改写文档里的尺寸；等比缩放保证图片不会被挤压变形。
    fn image_display_size(&self, image: &ImageObject, column_width: f32) -> (f32, f32) {
        self.image_display_size_with_scale(image, column_width, self.content_scale)
    }

    /// 可指定缩放的版本，供「自然尺寸测量」在基础字号（scale = 1）下复用。
    fn image_display_size_with_scale(
        &self,
        image: &ImageObject,
        column_width: f32,
        scale: f32,
    ) -> (f32, f32) {
        let column_width = column_width.max(MIN_IMAGE_SIZE);
        let width = (image.width * scale).max(MIN_IMAGE_SIZE);
        let height = (image.height * scale).max(MIN_IMAGE_SIZE);
        if width <= column_width + 0.5 {
            return (width, height);
        }
        let fit = column_width / width;
        (column_width, (height * fit).max(MIN_IMAGE_SIZE))
    }

    /// 图片的绘制位置（内容区左上角为原点）。
    ///
    /// 锚点来自与文本层共用坐标系的排版结果；文档里保存的偏移按同一缩放
    /// 系数换算。越界夹取只发生在显示层，不写回文档，因此窗口放大后
    /// 图片会自动回到原来的相对位置。
    fn image_display_position(
        &self,
        image: &ImageObject,
        layout: &TextLayout,
        column_width: f32,
    ) -> (f32, f32) {
        let anchor = layout.point_for_char(image.anchor);
        let (display_w, _) = self.image_display_size(image, column_width);
        let x = (f32::from(anchor.x) + image.offset_x * self.content_scale)
            .clamp(0.0, (column_width - display_w).max(0.0));
        let y = (f32::from(anchor.y) + image.offset_y * self.content_scale).max(0.0);
        (x, y)
    }

    /// 内容总高度 = max(文本高度, 所有图片最低点) + 底部余量。
    /// 文本高度来自同一缩放排版，图片高度也用显示尺寸，两者基底一致。
    fn content_height(&self, layout: &TextLayout, column_width: f32) -> f32 {
        let mut height = layout.total_height;
        for image in &self.document.images {
            let (_, y) = self.image_display_position(image, layout, column_width);
            let (_, display_h) = self.image_display_size(image, column_width);
            height = height.max(y + display_h);
        }
        height + BOTTOM_GAP * self.content_scale
    }

    /// 输入后让光标保持在可视区内。
    ///
    /// `TextareaState` 自己管理内部滚动，但这里外层还有一个滚动容器，
    /// 所以根据真实排版结果计算光标坐标，再设置外层偏移。
    /// 关闭自动换行时还需要同时处理横向滚动。
    fn scroll_caret_into_view(
        &self,
        layout: &TextLayout,
        content_height: f32,
        content_width: f32,
    ) {
        let bounds = self.scroll_handle.bounds();
        let view_width = f32::from(bounds.size.width) - CONTENT_PADDING_X * 2.0;
        let view_height = f32::from(bounds.size.height) - CONTENT_PADDING_Y * 2.0;
        if view_height <= LINE_HEIGHT {
            return;
        }

        // 光标索引可能来自上一份文本（例如切换/撤销后还没同步），
        // 越界时贴到末行会让视图一直滚到底部，这里先夹紧。
        let caret_index = self.caret.min(self.document.text.chars().count());
        let caret = layout.point_for_char(caret_index);
        let caret_x = f32::from(caret.x);
        let caret_y = f32::from(caret.y);

        // GPUI 的滚动偏移向下 / 向右滚动时是负值，这里换算成正的滚动距离再计算。
        let offset = self.scroll_handle.offset();
        let offset_x = -f32::from(offset.x);
        let offset_y = -f32::from(offset.y);

        // 内容不足一屏：直接回到顶部，避免残留偏移把内容顶出可视区。
        if content_height <= view_height && content_width <= view_width {
            if offset_x.abs() > 0.5 || offset_y.abs() > 0.5 {
                self.scroll_handle
                    .set_offset(point(px(0.0), px(0.0)));
            }
            return;
        }

        // ── 纵向：保证光标行在可视区内 ──
        let margin_y = LINE_HEIGHT * 2.0;
        let max_scroll_y = (content_height - view_height).max(0.0);
        let mut target_y = offset_y;
        if caret_y + LINE_HEIGHT > offset_y + view_height - margin_y {
            target_y = caret_y + LINE_HEIGHT - view_height + margin_y;
        } else if caret_y < offset_y + margin_y {
            target_y = caret_y - margin_y;
        }
        target_y = target_y.clamp(0.0, max_scroll_y);

        // ── 横向：关闭自动换行时保证光标列在可视区内 ──
        let margin_x = 16.0;
        let max_scroll_x = (content_width - view_width).max(0.0);
        let mut target_x = offset_x;
        if caret_x > offset_x + view_width - margin_x {
            target_x = caret_x - view_width + margin_x;
        } else if caret_x < offset_x + margin_x {
            target_x = caret_x - margin_x;
        }
        target_x = target_x.clamp(0.0, max_scroll_x);

        if (target_x - offset_x).abs() > 0.5 || (target_y - offset_y).abs() > 0.5 {
            self.scroll_handle
                .set_offset(point(px(-target_x), px(-target_y)));
        }
    }

    /// 图片被点击：选中并提到最顶层。
    fn select_image(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.selected = Some(id);
        cx.notify();
    }

    /// 拖拽中：把屏幕坐标增量换算成文档坐标增量。
    ///
    /// 位移用「本次位置 - 上次位置」求得，天然抵消滚动偏移，
    /// 因此滚动状态下拖动依然精确。
    fn apply_drag(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        let content_width = if self.measured_width > px(1.0) {
            f32::from(self.measured_width)
        } else {
            MAX_CONTENT_WIDTH
        };
        let layout = self
            .layout_cache
            .clone()
            .unwrap_or_else(|| Rc::new(TextLayout::empty()));

        match drag {
            DragMode::Move {
                image_id,
                last_x,
                last_y,
            } => {
                // 屏幕位移换算回文档坐标：显示层统一乘了 content_scale。
                let dx = (x - last_x) / self.content_scale;
                let dy = (y - last_y) / self.content_scale;
                if dx == 0.0 && dy == 0.0 {
                    return;
                }
                if !self.drag_dirty {
                    self.push_history(false);
                    self.drag_dirty = true;
                }
                if let Some(image) = self.document.images.iter_mut().find(|i| i.id == image_id) {
                    let base = layout.point_for_char(image.anchor);
                    let (base_x, base_y) = (f32::from(base.x), f32::from(base.y));
                    let mut new_x = base_x + image.offset_x + dx;
                    let mut new_y = base_y + image.offset_y + dy;

                    // 边界约束：不得超出内容区左右边界与顶部
                    new_x = new_x.clamp(
                        0.0,
                        (content_width / self.content_scale - image.width).max(0.0),
                    );
                    new_y = new_y.max(0.0);

                    image.offset_x = new_x - base_x;
                    image.offset_y = new_y - base_y;
                }
                self.drag = Some(DragMode::Move {
                    image_id,
                    last_x: x,
                    last_y: y,
                });
                self.invalidate_layout();
                cx.notify();
            }
            DragMode::Resize {
                image_id,
                start_width,
                last_x,
            } => {
                let dx = x - last_x;
                if dx == 0.0 {
                    return;
                }
                if !self.drag_dirty {
                    self.push_history(false);
                    self.drag_dirty = true;
                }
                let Some(image) = self.document.images.iter_mut().find(|i| i.id == image_id) else {
                    return;
                };
                let aspect = image.aspect();
                // 以水平位移为准算新宽度，保持原图比例
                let max_w = MAX_IMAGE_WIDTH.min(content_width);
                let new_width = (start_width + dx).clamp(MIN_IMAGE_SIZE, max_w);
                image.width = new_width;
                image.height = (new_width / aspect).max(MIN_IMAGE_SIZE);

                self.drag = Some(DragMode::Resize {
                    image_id,
                    start_width: new_width,
                    last_x: x,
                });
                self.invalidate_layout();
                cx.notify();
            }
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        let dirty = self.drag_dirty;
        self.drag_dirty = false;
        if self.drag.take().is_some() && dirty {
            cx.notify();
            self.emit_change(cx);
        }
    }

    /// 拖动开始后启动光标轮询兜底。
    ///
    /// `on_mouse_move` 只在光标命中元素（`hitbox.is_hovered`）时才会执行：
    /// 鼠标移动过快时，指针一帧内就离开了图片、内容区甚至整个窗口，
    /// 该元素收不到移动事件，拖动会「断触」停在原地。这里在拖动期间按
    /// 固定间隔直接读系统光标位置并补发位移，光标在元素外、窗口外也能
    /// 继续跟手；左键松开同样由系统按键状态兜底（窗口外松手时
    /// `on_mouse_up` 可能被 hover 判定过滤掉）。
    fn watch_drag(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.drag_seq = self.drag_seq.wrapping_add(1);
        let seq = self.drag_seq;
        let this = cx.entity().downgrade();
        cx.spawn_in(window, move |_this, cx: &mut AsyncWindowContext| {
            let mut cx = cx.clone();
            async move {
                loop {
                    Timer::after(Duration::from_millis(DRAG_POLL_MS)).await;
                    let Ok(state) = cx.update(|window, cx| {
                        this.update(cx, |this, cx| {
                            // 拖动已结束，或已开始新一轮拖动：旧任务退出。
                            if this.drag_seq != seq || this.drag.is_none() {
                                return None;
                            }
                            if let Some((x, y)) = cursor_in_window(window) {
                                this.apply_drag(x, y, cx);
                            }
                            Some(left_button_down())
                        })
                        .ok()
                        .flatten()
                    }) else {
                        break;
                    };
                    match state {
                        None => break,
                        Some(true) => {}
                        Some(false) => {
                            let _ = this.update(&mut cx, |this, cx| {
                                if this.drag_seq == seq {
                                    this.end_drag(cx);
                                }
                            });
                            break;
                        }
                    }
                }
            }
        })
        .detach();
    }

    /// 处理文件拖入。只接受图片。
    ///
    /// 读文件与解码/转码都放到后台线程执行：拖入 4K 截图或一批 JPG 时，
    /// 若同步处理会把界面卡住数秒。真正插入只做文件头解析，开销很小。
    fn handle_dropped_paths(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        // 只读模式（含未激活的贴屏窗口）不允许通过拖入写入内容。
        if self.read_only || paths.is_empty() || self.image_import_pending {
            return;
        }
        let paths = paths.to_vec();
        let generation = self.document_generation;
        self.image_import_pending = true;
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let images = cx
                    .background_spawn(async move {
                        paths
                            .iter()
                            .filter_map(|path| crate::clipboard::load_image_file_png(path))
                            .collect::<Vec<_>>()
                    })
                    .await;
                let _ = this.update(&mut cx, |this, cx| {
                    this.image_import_pending = false;
                    // 文档已整体替换（切换了记录）：丢弃本次导入，避免写进别的记录。
                    if this.document_generation != generation {
                        cx.notify();
                        return;
                    }
                    for bytes in &images {
                        this.insert_image_bytes(bytes, cx);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 选中框颜色，跟随已安装主题的强调色。
    fn select_color() -> Hsla {
        velo::accent()
    }
}

/// 把原始尺寸等比缩放到给定上限内。小图不放大。
pub fn fit_within(natural_w: f32, natural_h: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    if natural_w <= 0.0 || natural_h <= 0.0 {
        return (MIN_IMAGE_SIZE, MIN_IMAGE_SIZE);
    }
    let scale = (max_w / natural_w).min(max_h / natural_h).min(1.0);
    (
        (natural_w * scale).max(MIN_IMAGE_SIZE),
        (natural_h * scale).max(MIN_IMAGE_SIZE),
    )
}

/// 系统光标在窗口内的逻辑坐标。
///
/// 直接读系统光标而不是 `MouseMoveEvent.position`：后者只在窗口收到
/// 鼠标消息时刷新，拖动时若指针被别处捕获就会滞后。`apply_drag` 只用
/// 相邻两次位置的增量，窗口边框带来的固定偏移不影响结果。
fn cursor_in_window(window: &Window) -> Option<(f32, f32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor).ok()? };
    let scale = window.scale_factor();
    let origin = window.bounds().origin;
    Some((
        cursor.x as f32 / scale - f32::from(origin.x),
        cursor.y as f32 / scale - f32::from(origin.y),
    ))
}

/// 系统级左键是否仍按着：窗口外松手时 GPUI 的 `on_mouse_up` 可能收不到。
fn left_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

impl Focusable for RichNoteEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.text_state.read(cx).focus_handle(cx)
    }
}

impl Render for RichNoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_theme: Theme = use_theme(cx);

        // 窗口级点击穿透由宿主（如 StickyNoteView）统一管理，
        // RichNoteEditor 不再自动设置 window.set_mouse_passthrough，避免覆盖外层状态。
        self.click_through_applied = Some(self.click_through);

        // 从只读切回可编辑后自动聚焦：在渲染完成后执行，确保文本层已在树上。
        if std::mem::take(&mut self.focus_on_edit) && !self.read_only {
            let handle = self.text_state.read(cx).focus_handle(cx);
            window.defer(cx, move |window, _cx| handle.focus(window));
        }

        // 只读模式不显示光标：TextareaState 置 disabled 只拦截输入，
        // 只要焦点还在文本层上仍会绘制闪烁光标，这里延迟把焦点移走。
        if self.read_only {
            let handle = self.text_state.read(cx).focus_handle(cx);
            if handle.is_focused(window) {
                window.defer(cx, move |window, cx| window.blur(cx));
            }
        }

        // 首次渲染还没有测量结果，先按内容列上限排版；随后由 prepaint 修正。
        let width = if self.measured_width > px(1.0) {
            self.measured_width
        } else {
            px(MAX_CONTENT_WIDTH)
        };
        let layout = self.ensure_layout(width, window);
        let content_height = self.content_height(&layout, f32::from(width));
        // 关闭自动换行时，内容区宽度取可视宽度与最长行宽度的较大值，
        // 这样既不会裁掉超长行，删掉长行后也不会残留多余的横向滚动范围。
        let content_width = if self.auto_wrap {
            f32::from(width)
        } else {
            let viewport_width =
                f32::from(self.scroll_handle.bounds().size.width) - CONTENT_PADDING_X * 2.0;
            // +1 是浮点/字形取整的容差，避免最长行刚好卡在边界时又被折一行。
            viewport_width.max(layout.max_line_width + 1.0).max(1.0)
        };

        // 输入后让外层滚动容器跟随光标。
        if self.follow_caret {
            self.follow_caret = false;
            self.scroll_caret_into_view(&layout, content_height, content_width);
        }

        let entity = cx.entity();
        let text_state = self.text_state.clone();

        // ── 文本层 ──
        // `wire_actions` 负责键位上下文与编辑动作；样式由我们接管，
        // 保证无边框、无背景、无额外内边距。
        //
        // 注意：fc-ui 的 TextareaState 在 IME 组字时会调用
        // `invalidate_layout_cache()`，把内部行数临时重置为 1，元素高度随之
        // 塌缩为一行。如果这里裁剪，输入时整段正文会只剩第一行（闪屏）。
        // 因此文本层和 wire_actions 都不做垂直裁剪，文本仍按真实排版绘制，
        // 外层滚动容器负责最终可视范围。
        let mut field = wire_actions(&text_state, window, cx);
        field.style().overflow = gpui::PointRefinement {
            x: Some(gpui::Overflow::Visible),
            y: Some(gpui::Overflow::Visible),
        };

        let text_layer = div().absolute().top(px(0.0)).left(px(0.0)).w_full().child(
            field
                .w_full()
                .font_family(FONT_FAMILY)
                .text_size(px(FONT_SIZE * self.content_scale))
                .line_height(px(LINE_HEIGHT * self.content_scale))
                .text_color(ui_theme.tokens.foreground)
                .child(text_state),
        );

        // ── 图片层 ──
        // 按 z_index 升序渲染，后渲染的覆盖先渲染的。
        let mut images = self.document.images.clone();
        images.sort_by_key(|image| image.z_index);

        let mut image_elements = Vec::with_capacity(images.len());
        for image in images {
            let Some(asset) = self.assets.get(image.asset_id).cloned() else {
                continue;
            };
            // 位置与尺寸都来自同一套缩放坐标：锚点跟随文字层排版，
            // 偏移和尺寸共用 content_scale，两层基底完全一致。
            let (x, y) = self.image_display_position(&image, &layout, f32::from(width));
            let (display_w, display_h) = self.image_display_size(&image, f32::from(width));
            let is_selected = self.selected == Some(image.id) && !self.read_only && !self.minimal;
            let image_id = image.id;
            let read_only = self.read_only;

            let mut element = div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(display_w))
                .h(px(display_h))
                .rounded(px(IMAGE_RADIUS))
                .overflow_hidden()
                // Velotype 的图片是圆角、无边框对象；只有选中时出现描边。
                .when(is_selected, |this| {
                    this.border_1().border_color(Self::select_color())
                })
                .on_mouse_down(MouseButton::Left, {
                    let entity = entity.clone();
                    let text_state = self.text_state.clone();
                    move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                        if read_only {
                            return;
                        }
                        // 保持文本层焦点：选中图片后 Delete/Backspace 由组件拦截删除。
                        let handle = text_state.read(cx).focus_handle(cx);
                        handle.focus(window);
                        entity.update(cx, |this, cx| {
                            this.select_image(image_id, cx);
                            this.drag_dirty = false;
                            this.drag = Some(DragMode::Move {
                                image_id,
                                last_x: f32::from(event.position.x),
                                last_y: f32::from(event.position.y),
                            });
                            // 快速拖动时指针会离开图片/窗口，靠轮询补上后续位移。
                            this.watch_drag(window, cx);
                        });
                        // 阻止冒泡：否则内容区会立刻清掉刚设好的选中态
                        cx.stop_propagation();
                    }
                })
                .child(img(asset).w_full().h_full().object_fit(ObjectFit::Fill));

            // 选中时显示删除按钮（右上角）与缩放手柄（右下角），都留在图片内部。
            if is_selected {
                element = element.child(
                    div()
                        .absolute()
                        .right(px(2.0))
                        .top(px(2.0))
                        .w(px(16.0))
                        .h(px(16.0))
                        .rounded(px(8.0))
                        .bg(gpui::black().opacity(0.66))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.0))
                        .text_color(gpui::white())
                        .child("×")
                        .on_mouse_down(MouseButton::Left, {
                            let entity = entity.clone();
                            move |_event: &MouseDownEvent, _window: &mut Window, cx: &mut App| {
                                entity.update(cx, |this, cx| {
                                    this.delete_image(image_id, cx);
                                });
                                cx.stop_propagation();
                            }
                        }),
                );
            }

            // 选中时显示右下角缩放手柄，手柄留在图片内部，避免越界。
            if is_selected {
                element = element.child(
                    div()
                        .absolute()
                        .right(px(2.0))
                        .bottom(px(2.0))
                        .w(px(HANDLE_SIZE))
                        .h(px(HANDLE_SIZE))
                        .rounded(px(HANDLE_SIZE / 2.0))
                        .bg(gpui::white())
                        .border_1()
                        .border_color(Self::select_color())
                        .on_mouse_down(MouseButton::Left, {
                            let entity = entity.clone();
                            move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                                entity.update(cx, |this, cx| {
                                    let Some(image) =
                                        this.document.images.iter().find(|i| i.id == image_id)
                                    else {
                                        return;
                                    };
                                    this.drag_dirty = false;
                                    this.drag = Some(DragMode::Resize {
                                        image_id,
                                        start_width: image.width,
                                        last_x: f32::from(event.position.x),
                                    });
                                    // 与移动图片一致：快速缩放时用轮询兜底。
                                    this.watch_drag(window, cx);
                                    cx.notify();
                                });
                                cx.stop_propagation();
                            }
                        }),
                );
            }

            image_elements.push(element);
        }

        // ── 内容区 ──
        // 点击空白处：取消选中并把焦点交回文本层，保证「点正文即可继续输入」。
        // 换行时内容列限制最大宽度；关闭换行时按最长行扩展，配合外层横向滚动。
        let mut content = div().relative().w_full().h(px(content_height));
        if self.auto_wrap {
            content = content.max_w(px(MAX_CONTENT_WIDTH));
        } else {
            content = content.min_w(px(content_width.max(1.0)));
        }
        let content = content
            .child(text_layer)
            .children(image_elements)
            .on_mouse_down(MouseButton::Left, {
                let entity = entity.clone();
                let text_state = self.text_state.clone();
                move |_event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                    let handle = text_state.read(cx).focus_handle(cx);
                    entity.update(cx, |this, cx| {
                        this.selected = None;
                        this.drag = None;
                        if !this.read_only {
                            handle.focus(window);
                        }
                        cx.notify();
                    });
                }
            });

        // 居中容器：换行时把内容列放到水平中间；关闭换行时左对齐，
        // 避免超宽内容向左侧溢出导致无法通过横向滚动看到。
        let centered = div()
            .w_full()
            .flex()
            .flex_col()
            .when(self.auto_wrap, |this| this.items_center())
            .when(!self.auto_wrap, |this| this.items_start())
            .on_children_prepainted({
                let entity = entity.clone();
                move |bounds: Vec<gpui::Bounds<Pixels>>, window: &mut Window, cx: &mut App| {
                    // 第一个子元素就是内容列：它的宽度即文本的换行宽度
                    let Some(first) = bounds.first() else { return };
                    let width = first.size.width;
                    let mut relayout = false;
                    entity.update(cx, |this, cx| {
                        // 亚像素级的宽度抖动不应触发重排，否则
                        // prepaint → notify → 再 prepaint 会形成持续重绘（闪屏）。
                        if (f32::from(this.measured_width) - f32::from(width)).abs() > 1.0 {
                            this.measured_width = width;
                            // 宽度变化 → 文本重排 → 图片锚点位置随之更新
                            this.invalidate_layout();
                            cx.notify();
                            relayout = true;
                        }
                    });
                    if relayout {
                        // 首次显示时这次 notify 可能落在首帧绘制流程里被丢弃，
                        // 内容就会停在按默认宽度（内容列上限）排版的错误比例上，
                        // 直到下一次交互才恢复。主动再排一帧，保证测量结果立即生效。
                        let entity = entity.clone();
                        window.on_next_frame(move |_window, cx| {
                            entity.update(cx, |_this, cx| cx.notify());
                        });
                    }
                }
            })
            .child(content);

        // ── 滚动容器 ──
        // 拖动/松开挂在滚动容器上：指针移出图片后事件依然能冒泡到这里，
        // 不会出现「拖快了就丢手」的问题。
        // 自动换行时只需纵向滚动；关闭换行后需要同时支持横向滚动。
        let scroll = div()
            .size_full()
            .px(px(CONTENT_PADDING_X))
            .py(px(CONTENT_PADDING_Y))
            .id("rich-note-editor-scroll")
            .track_scroll(&self.scroll_handle);
        let scroll = if self.auto_wrap {
            scroll.overflow_y_scroll()
        } else {
            scroll.overflow_scroll()
        };
        // 背景透明度只作用于背景色本身：文字层与图片层照常绘制，
        // 因此「整体透明度」与「背景透明度」可以分开调节。
        let scroll = match self.background {
            Some(background) if self.background_opacity > 0.0 => {
                scroll.bg(background.opacity(self.background_opacity))
            }
            _ => scroll,
        };
        scroll
            .on_key_down({
                let entity = entity.clone();
                move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                    let keystroke = &event.keystroke;
                    let key = keystroke.key.as_str();
                    let command = keystroke.modifiers.control || keystroke.modifiers.platform;
                    let shift = keystroke.modifiers.shift;
                    if command && key == "z" {
                        entity.update(cx, |this, cx| {
                            if shift {
                                this.redo(window, cx);
                            } else {
                                this.undo(window, cx);
                            }
                        });
                        cx.stop_propagation();
                    } else if command && key == "y" {
                        entity.update(cx, |this, cx| this.redo(window, cx));
                        cx.stop_propagation();
                    } else if key == "delete" {
                        entity.update(cx, |this, cx| {
                            this.delete_selected(cx);
                        });
                    }
                }
            })
            .on_mouse_move({
                let entity = entity.clone();
                move |event: &MouseMoveEvent, _window: &mut Window, cx: &mut App| {
                    let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                    entity.update(cx, |this, cx| {
                        if this.drag.is_some() {
                            this.apply_drag(x, y, cx);
                        }
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let entity = entity.clone();
                move |_: &MouseUpEvent, _window: &mut Window, cx: &mut App| {
                    entity.update(cx, |this, cx| this.end_drag(cx));
                }
            })
            .on_mouse_up_out(MouseButton::Left, {
                let entity = entity.clone();
                move |_: &MouseUpEvent, _window: &mut Window, cx: &mut App| {
                    entity.update(cx, |this, cx| this.end_drag(cx));
                }
            })
            .on_drop::<ExternalPaths>({
                let entity = entity.clone();
                move |paths: &ExternalPaths, _window: &mut Window, cx: &mut App| {
                    let paths = paths.paths().to_vec();
                    entity.update(cx, |this, cx| {
                        this.handle_dropped_paths(&paths, cx);
                    });
                }
            })
            .child(centered)
    }
}
