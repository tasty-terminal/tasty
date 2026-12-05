//! A cross-branch event can only originate in the link table. No existing
//! binding uses a cross-branch link at this stage.
pub(super) struct LinkTarget(std::convert::Infallible);

impl LinkTarget {
    pub(super) fn finish(self) {
        match self.0 {}
    }
}
