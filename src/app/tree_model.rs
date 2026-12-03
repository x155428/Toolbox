#![allow(unused_imports)]
use std::collections::HashSet;
use gpui::*;
use fc_ui::components::button::{Button, ButtonSize, ButtonVariant};
use fc_ui::components::icon::Icon;
use fc_ui::components::icon_button::IconButton;
use fc_ui::components::input::{Input, InputSize, InputVariant};
use fc_ui::components::input_state::InputState;
use fc_ui::components::resizable::{ResizableState, h_resizable, resizable_panel};
use fc_ui::components::select::{Select, SelectOption};
use fc_ui::components::slider::{Slider, SliderState};
use fc_ui::components::toggle::{LabelSide, Toggle, ToggleSize};
use fc_ui::navigation::status_bar::{StatusBar, StatusItem};
use fc_ui::navigation::tree::{TreeList, TreeNode};
use fc_ui::overlays::context_menu::{ContextMenu, ContextMenuItem};
use fc_ui::overlays::dialog::{Dialog, DialogSize};
use fc_ui::overlays::hover_card::{HoverCard, HoverCardPosition, HoverCardAlignment};
use fc_ui::theme::{Theme, use_theme};
use crate::app::*;
use crate::database::{
    catalog_repo, catalog_repo::CatalogNode,
    resource_repo::{self, Resource, ResourceEntry, ResourceType},
    settings_repo, sqlite_sys::Connection,
};

/// 目录允许的最大层级数（根分组为第 1 层）。
pub(crate) const MAX_DEPTH: usize = 3;

/// 默认透明度（75%）。
pub(crate) const DEFAULT_OPACITY: f32 = 0.90;

/// 目录节点类型，决定图标与能否继续创建子分组。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeKind {
    /// 目录分组（catalog_node），可继续创建子分组。
    Group,
    /// 资源：本地文件夹。
    Folder,
    /// 资源：本地普通文件。
    File,
    /// 资源：应用程序 / 快捷方式。
    App,
    /// 资源：网址。
    Url,
}

impl NodeKind {
    // @Description: 返回节点对应的图标名称
    pub(crate) fn icon(self) -> &'static str {
        match self {
            NodeKind::Group | NodeKind::Folder => "folder",
            NodeKind::File => "file",
            NodeKind::App | NodeKind::Url => "link",
        }
    }
}

/// 目录树节点数据模型。
#[derive(Clone)]
pub(crate) struct TreeItem {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) children: Vec<TreeItem>,
    pub(crate) kind: NodeKind,
}

impl TreeItem {
    // @Description: 构造一个分组节点
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn group(id: impl Into<String>, label: impl Into<String>, children: Vec<TreeItem>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            children,
            kind: NodeKind::Group,
        }
    }
}
