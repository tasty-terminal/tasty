//! Child terminal graph target saved with its owning tab.
use super::surface_trait::Surface;

pub struct ChildGraphSurface {
    pub id: crate::SurfaceId,
    pub base: Option<crate::SurfaceId>,
    pub full_tree: Option<bool>,
}

impl Surface for ChildGraphSurface {
    crate::impl_surface_any!();
    fn kind(&self) -> &'static str {
        "child_graph"
    }
    fn type_name(&self) -> &'static str {
        "Child graph"
    }
    fn surface_id(&self) -> Option<crate::SurfaceId> {
        Some(self.id)
    }
    fn display_name(&self) -> String {
        self.type_name().into()
    }
    fn source_cwd(&self) -> Option<std::path::PathBuf> {
        None
    }
    fn to_tree_json(&self) -> serde_json::Value {
        serde_json::json!({"id": self.id, "kind": self.kind(), "type": self.type_name(), "base": self.base, "full_tree": self.full_tree})
    }
}
