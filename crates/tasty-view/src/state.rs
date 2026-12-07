//! Common per-View values; OS/GPU objects remain in ViewBase.
use crate::repaint::RepaintGate;
use winit::keyboard::ModifiersState;
pub struct ViewState {
    /// Unique for this View incarnation, including replacement under the same OS window ID.
    identity: std::sync::Arc<()>,
    pub dirty: bool,
    pub repaint: RepaintGate,
    pub sync_hold: crate::sync_hold::SyncHold,
    pub focused: bool,
    pub modifiers: ModifiersState,
    pub close_requested: bool,
}
impl Default for ViewState {
    fn default() -> Self {
        Self {
            identity: std::sync::Arc::new(()),
            dirty: true,
            repaint: RepaintGate::new(),
            sync_hold: Default::default(),
            focused: true,
            modifiers: ModifiersState::empty(),
            close_requested: false,
        }
    }
}
impl ViewState {
    pub fn identity(&self) -> std::sync::Weak<()> {
        std::sync::Arc::downgrade(&self.identity)
    }
    pub fn matches_identity(&self, identity: &std::sync::Weak<()>) -> bool {
        self.identity().ptr_eq(identity)
    }
}
