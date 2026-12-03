# rich_note_editor API 参考

> 版本 0.1.0（`Cargo.toml`）· 本文档逐项核对源码编写，与源码 doc 注释同步维护。
> 集成指南与设计说明见 [README.md](../README.md)；`cargo doc` 生成的 HTML 参考在 `target/doc/`（构建产物，由源码注释自动渲染，请勿手改）。

## 0. 公开 API 总览

crate 只暴露 lib.rs 显式 re-export 的项；模块内 `pub` 但未 re-export 的项（如 `document::remap_anchors`、`editor::fit_within`、`clipboard::load_image_file_png`）**外部不可达**，见 §6。

| 分组 | 公开项 |
|---|---|
| 剪贴板 | `read_clipboard_image_png` `read_clipboard_image_paths` `read_clipboard_images` `has_clipboard_image` |
| 文档模型 | `AssetId` `NoteDocument` `ImageObject` `AssetStore` `is_supported_image` |
| 编辑器 | `RichNoteEditor` `RichNoteEditorProps` `AutoSaveOptions` `ChangeHandler` |
| 主题 | `theme` 模块（`velotype_dark` `color` `alpha` `accent` + 9 个颜色 token） |

---

## 1. 剪贴板

全部为 Windows 专有实现（`CF_DIB` → `CF_BITMAP` → `CF_HDROP` 三级兜底），统一输出 PNG 字节。

```rust
pub fn read_clipboard_image_png() -> Option<Vec<u8>>
```
读取剪贴板位图（截图 / 网页复制），转成 PNG 字节；无可用图片返回 `None`，调用方应回退纯文本粘贴。

```rust
pub fn read_clipboard_image_paths() -> Vec<PathBuf>
```
读取剪贴板中的图片**文件**路径（资源管理器 Ctrl+C 复制图片文件时剪贴板只有 `CF_HDROP` 文件列表）。已按扩展名过滤，只返回 `is_supported_image` 认可的图片。

```rust
pub fn read_clipboard_images() -> Vec<Vec<u8>>
```
剪贴板里可插入的全部图片（统一 PNG）：先取位图，没有再取文件列表里的图片文件。**会解码/编码，属耗时操作，请在后台线程调用**。

```rust
pub fn has_clipboard_image() -> bool
```
轻量探测：只检查格式是否存在，不读取不解码，可在按键处理里同步调用；用于决定是否拦截 `Ctrl+V`（避免文本粘贴把文件路径插进正文）。

组件内部已用这些函数处理 `Ctrl+V` 与文件拖入，宿主一般无需直接调用。

---

## 2. 文档模型

### 2.1 `AssetId`

```rust
pub type AssetId = u64;
```
图片资源标识 = 内容哈希（GPUI `Image::new` 按字节内容计算），相同图片天然去重；重建 `AssetStore` 后 id 与保存时一致。

### 2.2 `NoteDocument`

```rust
#[derive(Clone, Debug, Default)]
pub struct NoteDocument {
    /// 全部正文文字。编辑以它为唯一基底；图片不参与这段文本的排版。
    pub text: String,
    /// 浮动图片对象集合。对象锚定在 `text` 的字符位置上，不占文本空间。
    pub images: Vec<ImageObject>,
}
```

| 方法 | 说明 |
|---|---|
| `char_len(&self) -> usize` | 文本字符数（非字节数） |
| `clamp_anchor(&self, anchor: usize) -> usize` | 把字符索引夹到合法范围 |
| `byte_index(&self, char_index: usize) -> usize` | 字符索引 → UTF-8 字节索引；越界返回文本长度，**不 panic** |
| `next_z_index(&self) -> i32` | 下一个可用层级（当前最大 +1，空文档为 1） |
| `remove_image(&mut self, id: u64) -> bool` | 删除图片对象，返回是否真的删掉 |
| `bring_to_front(&mut self, id: u64)` | 提到最顶层 |
| `send_to_back(&mut self, id: u64)` | 压到最底层 |
| `raise(&mut self, id: u64) -> bool` | 上移一层（与上面最近一张交换层级）；已在顶层返回 `false` |
| `lower(&mut self, id: u64) -> bool` | 下移一层；已在底层返回 `false` |
| `push_image_after_text(&mut self, id: u64, extra_gap: f32)` | 锚点移到文本末尾，`extra_gap` 为额外垂直偏移 |
| `clamp_all_anchors(&mut self)` | 整体替换文本后把所有锚点夹回合法范围 |

### 2.3 `ImageObject`

```rust
#[derive(Clone, Debug)]
pub struct ImageObject { /* 10 个公开字段 */ }
```

| 字段 | 说明 |
|---|---|
| `id: u64` | 对象唯一标识，删除/选中/拖动都靠它定位 |
| `asset_id: AssetId` | 资源引用，指向 `AssetStore` |
| `anchor: usize` | 文本锚点（**字符索引**，0 = 文档最开头） |
| `offset_x: f32` / `offset_y: f32` | 相对锚点的像素偏移（不是绝对坐标） |
| `width: f32` / `height: f32` | 当前显示尺寸（缩放后） |
| `natural_width: f32` / `natural_height: f32` | 原始像素尺寸，用于保持比例 |
| `z_index: i32` | 层级，越大越靠上；选中时自动置顶 |

`ImageObject::aspect() -> f32`：原始宽高比，恒为正（原始高非法时回退 1.0，避免除零）。

### 2.4 `AssetStore`

```rust
#[derive(Default, Clone)]
pub struct AssetStore { /* 私有字段 */ }
```
图片资源仓库：**所有输入统一以 PNG 入库**（本身是 PNG 的字节原样保留，其余格式转码），按内容哈希自动去重。只解析文件头取尺寸，不整图解码，切换记录不卡顿。

| 方法 | 说明 |
|---|---|
| `insert(&mut self, bytes: &[u8]) -> Option<(AssetId, f32, f32)>` | 入库，返回 `(id, 原始宽, 原始高)`；PNG/JPEG/BMP 均可 |
| `insert_path(&mut self, path: &Path) -> Option<(AssetId, f32, f32)>` | 从文件入库，非图片或读取失败返回 `None` |
| `get(&self, id: AssetId) -> Option<&Arc<Image>>` | 取解码后的 GPUI 图片对象（渲染层直接用；插入文档请走编辑器 API） |
| `bytes(&self, id: AssetId) -> Option<&[u8]>` | 取 PNG 编码字节，用于持久化 |
| `ids(&self) -> impl Iterator<Item = AssetId> + '_` | 遍历全部资源 id，配合 `bytes` 保存资源 |
| `size(&self, id: AssetId) -> Option<(f32, f32)>` | 原始像素尺寸，用于等比缩放计算 |
| `len(&self) -> usize` / `is_empty(&self) -> bool` | 资源数量 |

### 2.5 `is_supported_image`

```rust
pub fn is_supported_image(path: &Path) -> bool
```
按扩展名粗筛 png / jpg / jpeg / bmp / gif / webp；真正解码由 `AssetStore` 负责。

---

## 3. 编辑器

### 3.1 `ChangeHandler`

```rust
pub type ChangeHandler = Rc<dyn Fn(&NoteDocument, &AssetStore, &mut App)>;
```
文档变更回调：参数即当前文档与资源快照，无需回读组件。只在**用户编辑**后触发（文本输入、图片增删改、层级调整、撤销/重做、清空）；程序化 `set_document` / `set_document_with_assets` **不触发**，避免加载内容时误存盘。

### 3.2 `AutoSaveOptions`

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoSaveOptions {
    pub enabled: bool,   // 默认 false
    pub delay_ms: u64,   // 默认 800
}
```
组件只负责去抖：最末一次编辑后静默 `delay_ms` 才触发 `on_auto_save`，期间继续编辑则顺延；未配置 `on_auto_save` 时开关无效。落盘由宿主完成。

### 3.3 `RichNoteEditorProps`

```rust
pub struct RichNoteEditorProps { /* 11 个公开字段 */ }
```

| 字段 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `document` | `NoteDocument` | 空文档 | 初始文档 |
| `read_only` | `bool` | `false` | 只读模式创建；创建后可用 `set_read_only` 切换 |
| `auto_wrap` | `bool` | `true` | 自动换行；`false` 时按最长行扩展并支持横向滚动 |
| `background` | `Option<Hsla>` | `None` | 背景色；`None` = 完全透明 |
| `background_opacity` | `f32` | `1.0` | 背景透明度 0.0–1.0；实际 alpha = `background` 的 alpha × 本值，**只影响背景** |
| `content_scale` | `f32` | `1.0` | 文字与图片统一缩放 0.1–10.0 |
| `minimal` | `bool` | `false` | 无感模式：隐藏占位提示与图片选中装饰 |
| `click_through` | `bool` | `false` | 宿主窗口鼠标穿透（首帧同步到窗口） |
| `on_change` | `Option<ChangeHandler>` | `None` | 用户编辑回调（立即触发） |
| `auto_save` | `AutoSaveOptions` | 关闭 / 800ms | 自动保存去抖配置 |
| `on_auto_save` | `Option<ChangeHandler>` | `None` | 静默期结束回调 |

### 3.4 `RichNoteEditor`

实现 `Render` + `Focusable`，可作为 GPUI `Entity` 直接放进容器。构造：

```rust
pub fn new(props: RichNoteEditorProps, cx: &mut Context<Self>) -> Self
```

#### 文档

| 方法 | 返回值 | 说明 |
|---|---|---|
| `document(&self)` | `&NoteDocument` | 当前文档快照 |
| `set_document(&mut self, document, window, cx)` | `()` | 整体替换内容；锚点按新文本夹紧、清空撤销/重做历史、滚动回顶部，光标移到文末 |
| `set_document_with_assets(&mut self, document, assets, window, cx)` | `()` | 同时替换文档与资源，用于加载持久化内容 |
| `clear(&mut self, window, cx)` | `()` | 清空文本与图片（本身可撤销） |
| `caret(&self)` | `usize` | 当前光标字符索引 |

#### 只读 / 自动换行

| 方法 | 说明 |
|---|---|
| `is_read_only(&self) -> bool` / `set_read_only(&mut self, bool, cx)` | 切换只读；只读时清除选中与拖拽，切回可编辑后下一帧自动聚焦 |
| `auto_wrap(&self) -> bool` / `set_auto_wrap(&mut self, bool, cx)` | 切换换行并立即重排；**不修改文档内容与图片锚点** |

#### 宿主宽度与测量

| 方法 | 说明 |
|---|---|
| `set_host_width(&mut self, width: Pixels, cx)` | 宿主把容器实际内容宽度回填给组件（容器布局完成后调用），确保换行与缩放测量使用正确宽度 |
| `measure_natural_size(&self, window) -> Size<Pixels>` | 测量基础字号下的内容自然尺寸（文本按不换行取最长行、图片按文档尺寸计入），用于宿主自适应窗口；只测量，不改当前排版缓存 |

#### 外观

| 方法 | 说明 |
|---|---|
| `background(&self)` / `set_background(&mut self, Option<Hsla>, cx)` | 背景色，`None` 为透明 |
| `background_opacity(&self)` / `set_background_opacity(&mut self, f32, cx)` | 背景透明度（自动夹取 0.0–1.0），只影响背景 |
| `content_scale(&self)` / `set_content_scale(&mut self, f32, cx)` | 统一缩放（自动夹取 0.1–10.0）；只影响显示，不改写文档；超宽图片越界夹取只在绘制时生效、不写回 |

#### 无感模式与点击穿透

| 方法 | 说明 |
|---|---|
| `minimal(&self)` / `set_minimal(&mut self, bool, cx)` | 隐藏/恢复占位提示、选中描边与缩放手柄 |
| `click_through(&self)` / `set_click_through(&mut self, bool, window, cx)` | 切换**整个宿主窗口**鼠标穿透；开启后需宿主提供关闭入口（快捷键/托盘） |

#### 自动保存

| 方法 | 说明 |
|---|---|
| `auto_save(&self) -> AutoSaveOptions` / `set_auto_save(&mut self, options, cx)` | 运行时调整；关闭会取消挂起的等待 |
| `flush_auto_save(&mut self, cx) -> bool` | 立即触发一次 `on_auto_save`（失焦/关闭前冲刷）；返回是否实际触发 |

#### 撤销 / 重做

| 方法 | 说明 |
|---|---|
| `can_undo(&self)` / `can_redo(&self) -> bool` | 是否还有可撤销/重做操作 |
| `undo(&mut self, window, cx)` / `redo(&mut self, window, cx) -> bool` | 单步撤销/重做；只读时返回 `false` |

历史覆盖文本输入、图片插入/删除/移动/缩放、层级调整；连续文字输入在 800ms 静默窗口合并为一步；一次拖动/缩放只记一步；上限 100 步。快捷键 `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`。

#### 图片

| 方法 | 返回值 | 说明 |
|---|---|---|
| `insert_image_bytes(&mut self, bytes, cx)` | `Option<u64>` | 从字节插入（PNG/JPEG/BMP），锚点=当前光标；只读时返回 `None` |
| `insert_image_path(&mut self, path, cx)` | `Option<u64>` | 从文件插入；非图片或解码失败返回 `None` |
| `insert_image_asset(&mut self, asset_id, cx)` | `Option<u64>` | 用已入库资源插入；只读时返回 `None` |
| `register_image_bytes(&mut self, bytes)` | `Option<AssetId>` | 只登记资源不插入文档，供加载阶段重建缓存 |
| `register_image_path(&mut self, path)` | `Option<AssetId>` | 同上，来源为文件 |
| `delete_image(&mut self, id, cx)` / `delete_selected(&mut self, cx)` | `bool` | 删除指定/选中图片 |
| `selected_image(&self)` | `Option<u64>` | 当前选中图片 id |
| `raise_image` / `lower_image` | `bool` | 上/下移一层；已在顶/底层返回 `false` |
| `bring_image_to_front` / `send_image_to_back` | `bool` | 置顶/置底；已到位返回 `false` |
| `move_image_after_text(&mut self, id, gap, cx)` | `()` | 图片移到文本末尾之后，`gap` 为额外垂直间距 |
| `paste_image_from_clipboard(&mut self, cx)` | `bool` | 从 Windows 剪贴板取图插入（位图或图片文件列表）；只读返回 `false` |
| `asset_count(&self) -> usize` / `assets(&self) -> &AssetStore` | — | 已缓存资源数量 / 只读资源仓库 |

#### 焦点

```rust
pub fn focus(&self, window: &mut Window, cx: &App)
```
让文本层获得输入焦点（进入输入状态）。

---

## 4. 主题（`theme` 模块）

组件不写死颜色，全部读取已安装 fc-ui 主题的 tokens；`velotype_dark()` 提供一份 Velotype 风格深色参考主题。

| Token | 值 | 用途 |
|---|---|---|
| `EDITOR_BACKGROUND` | `0x191919` | 编辑器背景 |
| `TEXT_DEFAULT` | `0xf0efed` | 正文文字 |
| `TEXT_MUTED` | `0xa1a1aa` | 占位符、图片说明 |
| `TEXT_DIM` | `0x71717a` | 状态栏文字 |
| `ACCENT` | `0x60a5fa` | 链接、光标、选中边框 |
| `SELECTION` | `0x1c3651` | 选区底色 |
| `STATUS_BAR_BACKGROUND` | `0x1c1c1f` | 状态栏背景 |
| `IMAGE_BORDER` | `0x52525b` | 图片占位与描边 |
| `SURFACE` | `0x1d1d20` | 次级面板（卡片、菜单） |

```rust
pub fn color(hex: u32) -> Hsla            // 不透明色 0xRRGGBB
pub fn alpha(hex: u32) -> Hsla            // 带 alpha，0xRRGGBBAA
pub fn accent() -> Hsla                   // ACCENT 便捷色
pub fn velotype_dark() -> fc_ui::theme::Theme   // 完整深色主题
```

---

## 5. 行为约定

- **回调时机**：`on_change` 只在用户编辑后立即触发；`on_auto_save` 只在静默期结束时触发；程序化替换文档两者都不触发。任何状态变化（含外观配置切换）都会 `cx.notify()`，可用 GPUI `cx.observe` 观察。
- **panic 语义**：`byte_index` / `clamp_anchor` 越界不 panic（夹回合法边界）；公开 setter 对超范围数值自动夹取（透明度 0.0–1.0、缩放 0.1–10.0）。
- **只读语义**：所有写操作（文本、图片增删改、撤销/重做）在只读模式下被拒绝并返回 `false` / `None`；渲染路径与可编辑完全一致。
- **线程**：剪贴板 `OpenClipboard`/`CloseClipboard` 必须同线程成对调用（组件内部已保证）；`read_clipboard_images`、`load_image_file_png` 等解码/编码操作建议放后台线程。
- **持久化**：文档只存 `asset_id` 不存图片二进制；保存 = `NoteDocument`（serde 自由序列化公开字段）+ 逐资源 `AssetStore::bytes(id)`；加载 = 重建 `AssetStore` 后 `set_document_with_assets`（内容哈希不变，id 与保存时一致）。

## 6. 未导出的内部项（非公开 API）

以下项在模块内是 `pub`，但模块本身私有、未在 lib.rs re-export，**不构成对外承诺**，升级时可能变化：

| 项 | 所在模块 | 用途 |
|---|---|---|
| `mod layout` / `TextLayout` | 私有模块 | 文本真实排版与测量缓存 |
| `shift_anchor` / `remap_anchors` | `document` | 文本编辑后批量迁移图片锚点（公共前后缀定位替换区间） |
| `fit_within` | `editor` | 原始尺寸等比缩放到上限内（小图不放大） |
| `load_image_file_png` | `clipboard` | 图片文件读成 PNG 字节（`read_clipboard_images` 内部使用） |
