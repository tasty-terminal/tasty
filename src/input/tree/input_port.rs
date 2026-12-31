//! Input assigned while visiting a node. The view executes the assigned editor against
//! its clipboard and GPU, and the frame receives the same egui owner.
use crate::adapters::ui::input::key_route::{KeyEnd, KeyReceiver};
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use tasty_model::NodeKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SurfacePort {
    pub(crate) id: u32,
    pub(crate) key: Option<NodeKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputPort {
    None,
    Widget,
    Tutorial,
    SettingsLatch,
    Popup(PopupNode),
    EguiSurface(SurfacePort),
    Surface(SurfacePort),
}

impl InputPort {
    pub(crate) fn for_receiver(receiver: KeyReceiver, visited: Option<SurfacePort>) -> Self {
        let surface = |id| {
            visited
                .filter(|s| s.id == id)
                .unwrap_or(SurfacePort { id, key: None })
        };
        match receiver {
            KeyReceiver::Popup(id) => Self::Popup(PopupNode::Host(id)),
            KeyReceiver::PluginPopup(id) => Self::Popup(PopupNode::Plugin(id)),
            KeyReceiver::EguiSurface(id) => Self::EguiSurface(surface(id)),
            KeyReceiver::Surface(id)
            | KeyReceiver::Shortcut {
                end: KeyEnd::Surface(id),
            } => Self::Surface(surface(id)),
            KeyReceiver::HtmlAddress(_)
            | KeyReceiver::Stage
            | KeyReceiver::Notice(_)
            | KeyReceiver::Window => Self::Widget,
            KeyReceiver::Tutorial => Self::Tutorial,
            KeyReceiver::SettingsRequest => Self::SettingsLatch,
            KeyReceiver::Drop | KeyReceiver::Shortcut { end: KeyEnd::Drop } => Self::None,
        }
    }

    #[cfg(feature = "gui")]
    pub(crate) fn feeds_egui(self) -> bool {
        matches!(
            self,
            Self::Widget | Self::Tutorial | Self::Popup(_) | Self::EguiSurface(_)
        )
    }
}

/// Operations available to the receiving editor after the event path has settled.
#[cfg(feature = "gui")]
pub(crate) trait NodeEditor {
    fn host(&mut self, typing: bool, input_surface: bool) -> crate::gfx::gpu::edit_keys::EguiKey;
    fn egui_surface(&mut self, surface: SurfacePort) -> crate::gfx::gpu::edit_keys::EguiKey;
    fn popup(&mut self, id: u64) -> Option<crate::gfx::gpu::edit_keys::EguiKey>;
    fn surface(&mut self, port: SurfacePort) -> Option<crate::gfx::gpu::edit_keys::EguiKey>;
}

#[cfg(feature = "gui")]
impl InputPort {
    pub(crate) fn edit(self, editor: &mut impl NodeEditor) -> crate::gfx::gpu::edit_keys::EguiKey {
        match self {
            Self::SettingsLatch => crate::gfx::gpu::edit_keys::EguiKey::Free,
            Self::Popup(PopupNode::Plugin(id)) => {
                editor.popup(id).unwrap_or_else(|| editor.host(true, false))
            }
            Self::Surface(port) => editor
                .surface(port)
                .unwrap_or_else(|| editor.host(false, false)),
            Self::EguiSurface(port) => editor.egui_surface(port),
            Self::Widget | Self::Tutorial | Self::Popup(PopupNode::Host(_)) => {
                editor.host(true, false)
            }
            Self::None => editor.host(false, false),
        }
    }
}
