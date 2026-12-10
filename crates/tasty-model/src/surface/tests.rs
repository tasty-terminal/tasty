use crate::*;

// ---- Surface::source_cwd ----

#[test]
fn source_cwd_empty_surface_is_none() {
    let e = EmptySurface::new(1);
    assert_eq!(e.source_cwd(), None);
}

// ---- EmptySurface::reason ----

#[test]
fn empty_surface_reason_sits_beside_deferred() {
    let reason = EmptyReason {
        cause: EmptyCause::Removed,
        plugin_id: "p".into(),
        plugin_name: "P".into(),
    };
    let plugin = DeferredPlugin {
        kind: "markdown".into(),
        snapshot: serde_json::json!({}),
    };
    let both = EmptySurface::with_reason(1, reason.clone(), Some(plugin));
    assert_eq!(both.reason(), Some(&reason));
    assert_eq!(
        both.deferred_plugin().map(|p| p.kind.as_str()),
        Some("markdown")
    );
    let only = EmptySurface::with_reason(2, reason.clone(), None);
    assert_eq!(only.reason(), Some(&reason));
    assert!(!only.is_deferred());
    assert!(EmptySurface::new(3).reason().is_none());
    let tree = both.to_tree_json();
    assert_eq!(tree["type"], "Pending");
    assert_eq!(tree["empty_reason"], "plugin_removed");
    assert_eq!(tree["empty_reason_plugin_id"], "p");
    assert!(
        EmptySurface::new(3)
            .to_tree_json()
            .get("empty_reason")
            .is_none()
    );
}
