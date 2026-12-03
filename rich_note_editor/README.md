# RichNoteEditor

GPUI 图文混合编辑器组件。以连续文本为唯一编辑基底，图片作为锚定在字符位置上的浮动对象插入文档。

- **不参与排版**：图片不占文本空间，不产生文字环绕。
- **锚定而非钉死**：图片位置 = 文本锚点 + 相对偏移，文本增删后自动跟随。
- **自由移动**：图片可选中、拖动、等比缩放、删除，并受内容列边界约束。
- **只读复用**：编辑与只读共用同一份文档和渲染路径，只切换交互权限。
- **不绑定业务**：不创建窗口、不决定主题、不负责持久化。

---

## 0. 运行示例

```bash
cd rich_note_editor
cargo run --example velotype_demo
```

示例位于 [`examples/velotype_demo.rs`](examples/velotype_demo.rs)，覆盖插入/粘贴/移动/缩放/删除图片、图片层级、撤销/重做、自动保存、只读切换与状态栏，可直接用于调试组件行为。

---

## 1. 集成

### 1.1 添加依赖

```toml
[dependencies]
rich_note_editor = { path = "../rich_note_editor" }
fc-gpui = "0.13.0"
fc-ui = { version = "0.9.7", default-features = false, features = [
    "accessibility",
    "bundled-fonts",
    "image-format-png",
] }
```

组件 crate 内部已经依赖 `fc-gpui`、`fc-ui`、`image`、`windows`，调用方只需要保证 GPUI 与 fc-ui 已初始化。

### 1.2 初始化

```rust
fc_ui::init(cx);
// 可选：安装组件附带的 Velotype 深色参考主题。
// 不安装时组件会跟随调用方已安装主题的 tokens。
fc_ui::theme::install_theme(cx, rich_note_editor::velotype_dark());
```

### 1.3 创建组件

```rust
use rich_note_editor::{NoteDocument, RichNoteEditor, RichNoteEditorProps};

let document = NoteDocument {
    text: "正文内容".to_string(),
    images: Vec::new(),
};

let editor = cx.new(|cx| {
    RichNoteEditor::new(
        RichNoteEditorProps {
            document,
            ..Default::default()
        },
        cx,
    )
});
```

### 1.4 放入容器

组件宽度跟随父容器，高度由内容决定并在内部滚动。父容器需要有明确尺寸：

```rust
div()
    .flex_1()
    .min_h(px(0.0))
    .child(editor.clone())
```

组件默认**无边框、无背景**；如需底色或半透明背景，通过 `background` 参数设置。其余外观由调用方容器决定。

---

## 2. 数据模型

### 2.1 `NoteDocument`

```rust
pub struct NoteDocument {
    pub text: String,
    pub images: Vec<ImageObject>,
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `text` | `String` | 连续文本，也是唯一编辑基底 |
| `images` | `Vec<ImageObject>` | 浮动图片对象集合 |

| 方法 | 说明 |
|---|---|
| `char_len(&self) -> usize` | 文本字符数（非字节数） |
| `clamp_anchor(&self, anchor: usize) -> usize` | 把字符索引夹到合法范围 |
| `byte_index(&self, char_index: usize) -> usize` | 字符索引转 UTF-8 字节索引 |
| `next_z_index(&self) -> i32` | 下一个可用层级 |
| `remove_image(&mut self, id: u64) -> bool` | 删除图片对象 |
| `bring_to_front(&mut self, id: u64)` | 把图片提到最上层 |
| `push_image_after_text(&mut self, id: u64, extra_gap: f32)` | 把图片移到文本末尾之后 |
| `clamp_all_anchors(&mut self)` | 批量修正越界锚点 |

### 2.2 `ImageObject`

```rust
pub struct ImageObject {
    pub id: u64,
    pub asset_id: AssetId,
    pub anchor: usize,
    pub offset_x: f32,
    pub offset_y: f32,
    pub width: f32,
    pub height: f32,
    pub natural_width: f32,
    pub natural_height: f32,
    pub z_index: i32,
}
```

| 字段 | 说明 |
|---|---|
| `id` | 图片对象唯一标识 |
| `asset_id` | 图片资源引用（内容哈希） |
| `anchor` | 文本锚点，字符索引 |
| `offset_x` / `offset_y` | 相对锚点的像素偏移 |
| `width` / `height` | 当前显示尺寸 |
| `natural_width` / `natural_height` | 原始像素尺寸，用于保持比例 |
| `z_index` | 层级，越大越靠上 |

`ImageObject::aspect()` 返回原始宽高比，恒大于 0。

### 2.3 `AssetStore` 与 `AssetId`

```rust
pub type AssetId = u64;
```

图片资源独立于文档保存。所有输入图片统一以 PNG 入库（本身就是 PNG 的字节原样保留，避免大图重复编码），相同图片按内容哈希自动去重。

| 方法 | 说明 |
|---|---|
| `insert(&mut self, bytes: &[u8]) -> Option<(AssetId, f32, f32)>` | 从字节入库，返回 id 与原始尺寸 |
| `insert_path(&mut self, path: &Path) -> Option<(AssetId, f32, f32)>` | 从文件入库 |
| `get(&self, id) -> Option<&Arc<Image>>` | 取 GPUI 图片对象 |
| `bytes(&self, id) -> Option<&[u8]>` | 取 PNG 编码字节，用于持久化 |
| `ids(&self) -> impl Iterator<Item = AssetId>` | 遍历全部资源 id |
| `size(&self, id) -> Option<(f32, f32)>` | 取原始尺寸 |
| `len` / `is_empty` | 资源数量 |

`is_supported_image(path)` 按扩展名粗筛 PNG / JPG / JPEG / BMP / GIF / WebP。

---

## 3. API 参考

> 完整逐项参考（含全部公开项、默认值、线程与 panic 约定）见 [`doc/API.md`](doc/API.md)；
> `cargo doc` 生成的 HTML 版由源码 doc 注释渲染，产物在 `target/doc/`（构建产物，不纳入版本管理）。

### 3.1 `RichNoteEditorProps`

```rust
pub struct RichNoteEditorProps {
    pub document: NoteDocument,
    pub read_only: bool,
    pub auto_wrap: bool,
    pub background: Option<Hsla>,
    pub background_opacity: f32,
    pub content_scale: f32,
    pub minimal: bool,
    pub click_through: bool,
    pub on_change: Option<ChangeHandler>,
    pub auto_save: AutoSaveOptions,
    pub on_auto_save: Option<ChangeHandler>,
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `document` | `NoteDocument` | 初始文档 |
| `read_only` | `bool` | 是否以只读模式创建 |
| `auto_wrap` | `bool` | 是否自动换行，默认 `true` |
| `background` | `Option<Hsla>` | 背景色；`None` 表示完全透明 |
| `background_opacity` | `f32` | 背景透明度 0.0–1.0，默认 `1.0`（只影响背景，不影响文字与图片） |
| `content_scale` | `f32` | 文字与图片的统一缩放，0.1–10.0，默认 `1.0` |
| `minimal` | `bool` | 无感模式：隐藏占位提示与图片选中装饰 |
| `click_through` | `bool` | 是否让宿主窗口点击穿透 |
| `on_change` | `Option<ChangeHandler>` | 用户编辑后的变更回调（立即触发） |
| `auto_save` | `AutoSaveOptions` | 自动保存开关与静默时长 |
| `on_auto_save` | `Option<ChangeHandler>` | 静默期结束后的自动保存回调 |

```rust
pub type ChangeHandler = Rc<dyn Fn(&NoteDocument, &AssetStore, &mut App)>;

pub struct AutoSaveOptions {
    pub enabled: bool,   // 默认 false
    pub delay_ms: u64,   // 默认 800
}
```

实现了 `Default`，等价于空文档 + 编辑模式 + 自动换行开启 + 透明背景。

### 3.2 `RichNoteEditor`

构造函数：

```rust
pub fn new(props: RichNoteEditorProps, cx: &mut Context<Self>) -> Self
```

#### 文档

| 方法 | 返回值 | 说明 |
|---|---|---|
| `document(&self)` | `&NoteDocument` | 获取当前文档快照 |
| `set_document(&mut self, document, window, cx)` | `()` | 替换文本与图片，保留当前资源缓存；清空选中/拖拽并夹紧锚点 |
| `set_document_with_assets(&mut self, document, assets, window, cx)` | `()` | 同时替换文档与图片资源，适合加载持久化内容 |
| `clear(&mut self, window, cx)` | `()` | 清空文档与选中状态（本身可撤销） |

`set_document` / `set_document_with_assets` 用于加载内容，会清空撤销/重做历史。
| `caret(&self)` | `usize` | 当前光标字符索引 |

#### 只读模式

| 方法 | 说明 |
|---|---|
| `is_read_only(&self) -> bool` | 当前是否为只读 |
| `set_read_only(&mut self, read_only: bool, cx)` | 切换模式；只读时清除选中与拖拽 |

#### 自动换行

| 方法 | 返回值 | 说明 |
|---|---|---|
| `auto_wrap(&self)` | `bool` | 当前是否自动换行 |
| `set_auto_wrap(&mut self, auto_wrap, cx)` | `()` | 切换自动换行并立即重排 |

开启时文本在内容列宽度内折行（默认），内容列最大 760px 并居中。
关闭后文本按自然行宽排版，内容区扩展为最长行宽度、改为左对齐，外层滚动容器同时支持横向与纵向滚动；
再次开启会恢复按内容列折行。切换不会修改文档内容与图片锚点。

#### 自动保存

| 方法 | 返回值 | 说明 |
|---|---|---|
| `auto_save(&self)` | `AutoSaveOptions` | 当前开关与静默时长 |
| `set_auto_save(&mut self, options, cx)` | `()` | 运行时调整；关闭会取消挂起的等待 |
| `flush_auto_save(&mut self, cx)` | `bool` | 立即触发一次 `on_auto_save`，用于失焦/关闭前冲刷 |

组件只负责去抖与通知，不写磁盘：连续编辑时静默期顺延，`delay_ms` 内无新编辑才回调
`on_auto_save`，宿主在回调里完成持久化。未配置 `on_auto_save` 时开关不产生效果。

#### 编辑历史（撤销 / 重做）

| 方法 | 返回值 | 说明 |
|---|---|---|
| `can_undo(&self)` | `bool` | 是否还有可撤销的操作 |
| `can_redo(&self)` | `bool` | 是否还有可重做的操作 |
| `undo(&mut self, window, cx)` | `bool` | 撤销一步；只读时返回 `false` |
| `redo(&mut self, window, cx)` | `bool` | 重做一步；只读时返回 `false` |

- 历史记录覆盖：文本输入、图片插入/删除/移动/缩放、层级调整。
- 连续文字输入在 800ms 静默窗口内合并为一步，避免逐字撤销。
- 快捷键：`Ctrl+Z` 撤销、`Ctrl+Shift+Z` / `Ctrl+Y` 重做。
- `set_document` / `set_document_with_assets` 会清空历史；`clear` 本身可撤销。

#### 整体配置

| 方法 | 返回值 | 说明 |
|---|---|---|
| `background(&self)` | `Option<Hsla>` | 当前背景色 |
| `set_background(&mut self, background, cx)` | `()` | 设置背景色，`None` 为透明 |
| `background_opacity(&self)` | `f32` | 当前背景透明度 |
| `set_background_opacity(&mut self, opacity, cx)` | `()` | 设置背景透明度 0.0–1.0，只影响背景，不影响文字与图片 |
| `content_scale(&self)` | `f32` | 当前内容统一缩放系数 |
| `set_content_scale(&mut self, scale, cx)` | `()` | 设置文字 / 图片统一缩放，两层基底保持一致 |
| `measure_natural_size(&self, window)` | `Size<Pixels>` | 测量基础字号下的内容自然尺寸（含内边距），用于宿主自适应窗口 |
| `minimal(&self)` | `bool` | 是否处于无感模式 |
| `set_minimal(&mut self, minimal, cx)` | `()` | 隐藏/恢复占位提示、图片选中描边与缩放手柄 |
| `click_through(&self)` | `bool` | 是否让宿主窗口点击穿透 |
| `set_click_through(&mut self, enabled, window, cx)` | `()` | 立即切换窗口点击穿透 |

点击穿透作用于**整个宿主窗口**，适合把编辑器放进独立悬浮窗/桌面宠物窗口；
开启后窗口不再接收鼠标事件，需要宿主提供快捷键或托盘入口关闭。
背景 alpha 小于 1 时，宿主窗口需要以透明背景创建才能看到透明效果。

#### 图片

| 方法 | 返回值 | 说明 |
|---|---|---|
| `insert_image_bytes(&mut self, bytes, cx)` | `Option<u64>` | 从字节插入图片，锚点为当前光标，返回图片对象 id |
| `insert_image_path(&mut self, path, cx)` | `Option<u64>` | 从文件插入图片 |
| `insert_image_asset(&mut self, asset_id, cx)` | `Option<u64>` | 用已入库资源插入图片 |
| `register_image_bytes(&mut self, bytes)` | `Option<AssetId>` | 只登记资源，不插入文档 |
| `register_image_path(&mut self, path)` | `Option<AssetId>` | 从文件登记资源，不插入文档 |
| `delete_image(&mut self, id, cx)` | `bool` | 删除指定图片 |
| `delete_selected(&mut self, cx)` | `bool` | 删除当前选中图片 |
| `selected_image(&self)` | `Option<u64>` | 当前选中的图片对象 id |
| `raise_image(&mut self, id, cx)` | `bool` | 上移一层（与上面最近的一张交换层级） |
| `lower_image(&mut self, id, cx)` | `bool` | 下移一层（与下面最近的一张交换层级） |
| `bring_image_to_front(&mut self, id, cx)` | `bool` | 提到最顶层；已在顶层返回 `false` |
| `send_image_to_back(&mut self, id, cx)` | `bool` | 压到最底层；已在底层返回 `false` |
| `move_image_after_text(&mut self, id, gap, cx)` | `()` | 把图片移到文本末尾之后，`gap` 为额外垂直间距 |
| `paste_image_from_clipboard(&mut self, cx)` | `bool` | 从 Windows 剪贴板读取图片并插入 |
| `asset_count(&self)` | `usize` | 已缓存资源数量 |
| `assets(&self)` | `&AssetStore` | 只读资源仓库 |

#### 焦点

| 方法 | 说明 |
|---|---|
| `focus(&self, window, cx)` | 让编辑器进入输入状态 |

`RichNoteEditor` 实现了 `Render` 与 `Focusable`，可直接作为 GPUI Entity 使用。

### 3.3 剪贴板

```rust
pub fn read_clipboard_image_png() -> Option<Vec<u8>>
```

读取 Windows 剪贴板中的图片，统一转成 PNG 字节。组件内部已用该函数处理 `Ctrl+V`，一般无需直接调用。

---

## 4. 变更通知

### 4.1 `on_change` 回调（推荐用于自动保存）

```rust
let on_change: rich_note_editor::ChangeHandler =
    Rc::new(move |document, assets, cx| {
        // document / assets 已是当前快照，避免回调里再回读编辑器。
        let content = my_format::encode(document, assets);
        schedule_save(content, cx);
    });

RichNoteEditorProps {
    on_change: Some(on_change),
    ..Default::default()
}
```

只在**用户编辑**后触发：文本输入、图片增删改、层级调整、撤销/重做、清空。
程序化 `set_document` / `set_document_with_assets` 不会触发，避免加载内容时误触发保存。

如果希望组件自己做静默去抖，改用 `auto_save` + `on_auto_save`（见 3.2「自动保存」），
`on_change` 仍会立即触发，可按需二选一或同时使用。

### 4.2 Entity 观察

也可以使用 GPUI 的 Entity 观察机制，任何 `cx.notify()` 都会回调：

```rust
let subscription = cx.observe(&editor, |this, editor, cx| {
    let doc = editor.read(cx).document();
    this.status = format!("{} 字符 · {} 张图片", doc.char_len(), doc.images.len()).into();
    cx.notify();
});
```

以下操作会触发 `cx.notify()`：

- 文本输入、粘贴、删除；
- 插入/删除/移动/缩放图片；
- 图片层级调整、撤销/重做；
- 切换只读、自动换行、无感模式、背景；
- 替换文档；
- 容器宽度变化导致重排。

---

## 5. 持久化

文档只保存图片的 `asset_id`，不保存图片二进制。建议同时保存：

1. `NoteDocument`（文本 + 图片对象元数据）；
2. 每张图片资源的 PNG 字节。

### 5.1 保存

```rust
let editor = editor.read(cx);
let document = editor.document().clone();
let assets: Vec<(AssetId, Vec<u8>)> = editor
    .assets()
    .ids()
    .filter_map(|id| editor.assets().bytes(id).map(|bytes| (id, bytes.to_vec())))
    .collect();
```

`NoteDocument` 与 `ImageObject` 字段均为公开字段，可直接按业务格式序列化。

### 5.2 加载

```rust
let mut assets = AssetStore::default();
for (_, bytes) in saved_assets {
    // 内容哈希不变，重建后的 AssetId 与保存时一致。
    assets.insert(&bytes);
}

editor.update(cx, |editor, cx| {
    editor.set_document_with_assets(saved_document, assets, window, cx);
});
```

### 5.3 自动保存

两种接入方式：

1. **组件去抖**：设置 `auto_save = AutoSaveOptions { enabled: true, delay_ms: 800 }`，
   并提供 `on_auto_save`；静默期结束后回调，宿主直接序列化落盘。
2. **宿主去抖**：用 `on_change` 只记录「有改动」，宿主自己起定时器；适合需要按记录切换、
   额外合并状态（待办/提醒）的场景。

本仓库主应用使用第 2 种，实现位于 `src/app/actions/note.rs`：

```rust
// 1. on_change 里只记录代际与待保存记录 id，不直接写库。
// 2. 700ms 内没有新的编辑才真正保存；用户持续输入时不断顺延。
// 3. 切换记录前先 flush，避免丢掉最后一段输入。
```

不要在每次回调里同步写文件：图片资源需要重新编码/写盘，会造成输入卡顿。

---

## 6. 交互与视觉

### 6.1 编辑

- 点击正文即可输入，支持中文输入法与常规光标/选区操作。
- 文本自动换行，宽度跟随内容列；可通过 `auto_wrap` 关闭换行改为横向滚动。
- 滚动高度随文本与图片动态增长，输入后光标自动滚入可视区。
- `Ctrl+Z` 撤销，`Ctrl+Shift+Z` / `Ctrl+Y` 重做。

### 6.2 图片

- `Ctrl+V` 粘贴剪贴板图片。
- 从文件管理器拖入图片。
- 点击选中，显示描边与右下角控制点。
- 拖动移动；拖控制点等比缩放；`Delete` 删除选中图片。
- 层级：`raise_image` / `lower_image` 每次一层，`bring_image_to_front` / `send_image_to_back` 置顶/置底；按 `z_index` 升序绘制。
- 图片始终约束在内容列边界内；文本增删后锚点自动迁移。

### 6.3 只读

只读模式下禁止文字修改、图片插入/移动/缩放/删除，不显示控制点；保留完整排版与滚动。

### 6.4 自动换行

- 默认开启：文本在内容列宽度内折行，适合阅读型便签。
- 关闭后：每个逻辑行保持自然宽度，内容区随最长行扩展，可横向滚动查看超长行；光标移动时横向滚动会自动跟随。
- 通过构造参数 `auto_wrap` 或运行时 `set_auto_wrap` 切换；示例顶栏提供「自动换行：开/关」按钮。

### 6.5 默认版式

| 项目 | 值 |
|---|---|
| 内容列最大宽度 | 760px，居中 |
| 内容区内边距 | 24px |
| 正文字号 | 17px |
| 行高 | 1.6 倍（27.2px） |
| 图片圆角 | 12px |
| 图片最大显示尺寸 | 720 × 420 |
| 缩放最小尺寸 | 48px |

主题颜色全部来自已安装的 `fc-ui` 主题；组件自身不写死背景/边框。`velotype_dark()` 提供一份参考主题。

### 6.6 编辑历史

- 撤销/重做基于文档快照（文本 + 图片元数据），图片资源只增不删，因此旧快照始终可渲染。
- 文本输入按 800ms 静默窗口合并；图片操作每次一步；一次拖动/缩放只记一步。
- 历史上限 100 步；`set_document` 会清空历史。

### 6.7 自动保存

- `AutoSaveOptions { enabled, delay_ms }` 控制开关与静默时长，默认关闭、800ms。
- 静默期内继续编辑会顺延；`flush_auto_save` 可立即冲刷，适合失焦或窗口关闭前调用。
- 组件不落盘，只负责调度与回调；未提供 `on_auto_save` 时开关无效。

### 6.8 无感模式与背景

- `minimal = true`：隐藏占位提示、图片选中描边和缩放手柄，只保留内容与文字光标。
- `background = Some(Hsla)`：设置底色；`None` 表示完全透明。
- `background_opacity = 0.0…1.0`：**只**控制背景的透明度（实际背景 alpha =
  `background` 的 alpha × 本值），文字与图片不受影响。默认 `1.0`；
  贴屏这类「内容要清晰、背景要透明」的场景设为 `0.0`，再单独用宿主窗口的
  整体透明度控制整窗，两种透明度分开调节更灵活。
- `content_scale = 0.1…10.0`：**文字与图片共用的统一缩放**。文字字号 / 行高、
  图片尺寸 / 偏移、内容高度都按同一系数换算，两层基底完全一致；超宽图片只做
  等比缩小（不挤压变形），越界夹取只在绘制时生效、不写回文档，窗口放大后
  图片相对位置会自动还原。贴屏保持默认窗口尺寸，用 `measure_natural_size`
  测出内容自然宽度后按「窗口宽 / 内容宽」等比缩小（只缩不放，带下限）；
  用户手动缩放窗口时两层仍一起变化。
- `click_through`：把宿主窗口设为鼠标穿透，适合独立的桌面便签悬浮窗。

---

## 7. 与需求文档的对应关系

| 需求 | 实现 |
|---|---|
| 连续文本，不是多个 Textarea 拼接 | 单个 `TextareaState` |
| 图片独立对象、不参与排版 | `ImageObject` + 独立图片层 |
| 图片锚定与自由移动 | 字符锚点 + 相对偏移 |
| 图片不产生文字环绕 | 文本排版完全不读取图片 |
| 图片边界约束 | 拖动/缩放/宽度变化统一约束 |
| 高度随内容增长、垂直滚动 | 文本真实排版高度 + 图片最低点 |
| 图片层级调整 | `z_index` + 上/下一层、置顶/置底接口 |
| 撤销、重做 | 文档快照历史 + 文本输入合并 + 快捷键 |
| 自动保存 | 组件 `auto_save` 去抖回调，或宿主基于 `on_change` 自行去抖 |
| 只读模式 | 同一渲染路径，仅切换权限 |
| 背景透明度 | `background` + `background_opacity`（两者解耦，内容不受影响） |
| 无感模式 | `minimal` 隐藏占位与选中装饰 |
| 点击穿透 | 组件 `click_through` 切换宿主窗口穿透 |
| 组件可复用、不绑定业务 | 独立 crate，无窗口/业务依赖 |
| Windows 剪贴板与文件拖放 | `windows` + GPUI `on_drop` |

---

## 8. 已知边界

- **点击穿透是窗口级能力**：组件只能切换整个宿主窗口的鼠标穿透，不能只让编辑器区域穿透；嵌入式场景请由宿主自行处理。
- **图片资源为内存缓存**：组件不写磁盘；持久化由调用方完成。
- **Windows 专用剪贴板实现**：`read_clipboard_image_png` 依赖 Win32 API。
- **不含富文本/Markdown 语义**：第一版只提供连续纯文本编辑。
