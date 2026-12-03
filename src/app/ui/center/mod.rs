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

mod config;
mod env_vars;
mod file_client;
mod file_server;
mod host_edit;
mod http_server;
mod network_profiles;
mod notes;
mod resources;

impl ToolboxApp {
    // @Description: Center view router: resource grid / config panel / notes / network profiles
    pub(crate) fn center_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = use_theme(cx);
        match self.center_view {
            CenterView::Config => self.config_center_panel(cx, &theme),
            CenterView::Notes => self.notes_center_panel(window, cx, &theme),
            CenterView::Resources => self.resources_panel(cx, &theme),
            CenterView::NetworkProfiles => self.network_profiles_panel(window, cx, &theme),
            CenterView::EnvironmentVars => self.env_vars_panel(cx, &theme),
            CenterView::HttpServer => self.http_server_panel(cx, &theme),
            CenterView::FileServer => self.file_server_panel(cx, &theme),
            CenterView::HostEdit => self.host_edit_panel(cx, &theme),
        }
    }
}
