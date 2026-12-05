//! Borrowed plugin presentation data and instance-bound render outputs.
use crate::adapters::ui::popup::{PopupManager, PopupScope};
use crate::plugin::PluginManager;
use crate::plugin::manager::{BannerInstance, EguiMeshFrame, PopupInstance};
use tasty_plugin_protocol::{BannerSetContextParams, PopupSetContextParams, SharedBufferId};

#[derive(Clone, Copy)]
pub(crate) struct PluginDisplay<'a> {
    manager: &'a PluginManager,
}

impl<'a> PluginDisplay<'a> {
    pub(crate) fn new(manager: &'a PluginManager) -> Self {
        Self { manager }
    }
    pub(crate) fn attention_count(self) -> usize {
        self.manager.attention_count()
    }
    /// 창에서 소유하는 팝업의 범위와, 매니저에 남아 있는 해당 인스턴스의 표시 선언.
    pub(crate) fn local_popups<'view>(
        self,
        owner: &'view PopupManager,
    ) -> impl Iterator<Item = (u64, &'a PopupInstance, &'view PopupScope, u64)> + 'view
    where
        'a: 'view,
    {
        owner.plugin_popup_ids().filter_map(move |id| {
            Some((
                id,
                self.manager.popup_instance(id)?,
                owner.plugin_scope(id)?,
                owner.plugin_rank(id)?,
            ))
        })
    }
    pub(crate) fn banner_instances(self) -> impl Iterator<Item = (u64, &'a BannerInstance)> {
        self.manager.banner_instances()
    }
    pub(crate) fn needs_egui_mesh_bootstrap(
        self,
        plugin: &str,
        binding: &crate::plugin_bridge::host_cmd::MeshBinding,
    ) -> bool {
        self.manager.needs_egui_mesh_bootstrap(plugin, binding)
    }
    pub(crate) fn supports_edit_outcome(self, plugin: &str) -> bool {
        self.manager.supports_edit_outcome(plugin)
    }
    pub(crate) fn egui_mesh_frame(self, surface: u32) -> Option<&'a EguiMeshFrame> {
        self.manager.egui_mesh_frame(surface)
    }
    pub(crate) fn popup_mesh_frame(self, instance: u64) -> Option<&'a EguiMeshFrame> {
        self.manager.popup_mesh_frame(instance)
    }
    pub(crate) fn banner_mesh_frame(self, instance: u64) -> Option<&'a EguiMeshFrame> {
        self.manager.banner_mesh_frame(instance)
    }
    pub(crate) fn mesh_bytes(self, plugin: &str, buffer: SharedBufferId) -> Option<&'a [u8]> {
        let mapping = self.manager.plugin_buffer(plugin, buffer)?;
        // SAFETY: The manager borrow retains the mapping throughout rendering. The existing
        // mesh protocol's generation check does not exclude concurrent peer payload writes.
        Some(unsafe { mapping.as_slice() })
    }
}

/// The App rechecks the instance's plugin before delivering a frame's input or geometry.
/// Instance counters survive plugin reload; App never replaces an installed manager. A future
/// manager replacement must fence these queued outputs before resetting instance counters.
#[derive(Clone, Debug)]
pub(crate) enum PluginDisplayRequest {
    Popup {
        plugin: String,
        params: PopupSetContextParams,
    },
    Banner {
        plugin: String,
        params: BannerSetContextParams,
    },
}

impl PluginDisplayRequest {
    pub(crate) fn apply(&self, manager: &PluginManager) {
        match self {
            Self::Popup { plugin, params } => {
                if manager
                    .popup_instance(params.instance_id)
                    .is_some_and(|instance| instance.plugin_id == *plugin)
                {
                    manager.send_popup_set_context(plugin, params);
                }
            }
            Self::Banner { plugin, params } => {
                if manager
                    .banner_instances()
                    .any(|(id, instance)| id == params.instance_id && instance.plugin_id == *plugin)
                {
                    manager.send_banner_set_context(plugin, params);
                }
            }
        }
    }
}
