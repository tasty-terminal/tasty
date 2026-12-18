//! Routes are ranked by the feature, never by a plugin name. None means
//! publish an empty placeholder, leaving the source and its lifetime alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Independent,
    Mesh,
}
pub(super) const WORKSPACE: &[Route] = &[Route::Independent, Route::Mesh];
pub(super) fn choose(order: &[Route], independent: bool, mesh: bool) -> Option<Route> {
    order.iter().copied().find(|role| match role {
        Route::Independent => independent,
        Route::Mesh => mesh,
    })
}
#[test]
fn features_rank_only_their_supported_transports() {
    use Route::*;
    for (raw, mesh, workspace, other) in [
        (true, true, Some(Independent), Some(Mesh)),
        (true, false, Some(Independent), None),
        (false, true, Some(Mesh), Some(Mesh)),
        (false, false, None, None),
    ] {
        assert_eq!(choose(WORKSPACE, raw, mesh), workspace);
        assert_eq!(choose(&[Mesh], raw, mesh), other);
    }
}
