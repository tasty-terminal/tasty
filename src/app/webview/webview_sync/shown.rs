//! Track what this window actually revealed. A new settings revision clears the
//! set after the change event, so visible documents can consume pending changes.
use std::collections::HashSet;

use super::{EngineRef, MainView, PluginManager, find_remote_surface};
use tasty_plugin_protocol::{EventScope, events::payloads::SurfaceShown};

fn newly_shown<'a>(
    previous: &'a mut HashSet<u32>,
    revealed: &'a [u32],
) -> impl Iterator<Item = u32> + 'a {
    previous.retain(|sid| revealed.contains(sid));
    revealed.iter().copied().filter(|sid| previous.insert(*sid))
}

pub(super) fn publish(
    view: &mut MainView,
    engine: &EngineRef<'_>,
    manager: &mut PluginManager,
    revealed: &[u32],
) {
    let added: Vec<_> = newly_shown(&mut view.webview_announced, revealed).collect();
    for surface_id in added {
        if let Some(remote) = find_remote_surface(view, engine, surface_id) {
            manager.emit_host_event(
                "surface.shown",
                &SurfaceShown {
                    surface_id,
                    kind: remote.kind_static.to_owned(),
                },
                EventScope::Surface,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_new_reveals_and_the_first_frame_after_changes_are_announced() {
        let mut previous = HashSet::new();
        let frame =
            |prev: &mut HashSet<u32>, ids: &[u32]| newly_shown(prev, ids).collect::<Vec<_>>();
        assert_eq!(frame(&mut previous, &[4, 7, 4]), [4, 7]);
        assert!(frame(&mut previous, &[7, 4]).is_empty());
        assert!(frame(&mut previous, &[7]).is_empty());
        assert_eq!(frame(&mut previous, &[7, 4]), [4]);
        previous.clear();
        assert_eq!(frame(&mut previous, &[7, 4]), [7, 4]);
        assert!(frame(&mut previous, &[]).is_empty());
        assert_eq!(frame(&mut previous, &[4]), [4]);
    }
}
