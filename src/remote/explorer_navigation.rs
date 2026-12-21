//! Explorer navigation is owned by the active workspace grant. No file
//! operation, selection, scroll position or local presentation crosses here.
use crate::model::{ExplorerPanel, ExplorerTab};
use crate::runtime::engine::engine_access::{EngineMut, EngineRef};
use tasty_ipc::explorer_op::{ExplorerNavigation, Navigation};
#[cfg(test)]
use tasty_utils::local_path::LocalPathExt as _;

const MAX_TABS: usize = 128;
const MAX_BYTES: usize = 64 * 1024;

fn bounded(state: &Navigation) -> bool {
    !state.tabs.is_empty()
        && state.tabs.len() <= MAX_TABS
        && state.active < state.tabs.len()
        && state
            .tabs
            .iter()
            .flat_map(|(a, b)| [a, b])
            .all(|path| !path.is_empty() && !path.contains('\0'))
        && state
            .tabs
            .iter()
            .map(|(a, b)| a.len() + b.len())
            .sum::<usize>()
            <= MAX_BYTES
}

pub(crate) fn snapshot(panel: &ExplorerPanel, grant: u64) -> Option<Navigation> {
    if panel.tabs.len() > MAX_TABS {
        return None;
    }
    let tabs = panel
        .tabs
        .iter()
        .map(|tab| Some((tab.cwd.to_str()?.to_owned(), tab.root.to_str()?.to_owned())))
        .collect::<Option<Vec<_>>>()?;
    let state = Navigation {
        grant,
        active: panel.active,
        tabs,
    };
    bounded(&state).then_some(state)
}

pub(crate) fn descriptor(engine: &EngineRef<'_>, id: u32) -> Option<Navigation> {
    let grant = engine.live.occupancy.occupancy_of(id)?.granted_seq;
    let panel = engine
        .surface_object(id)?
        .as_any()
        .downcast_ref::<ExplorerPanel>()?;
    snapshot(panel, grant)
}

pub(crate) fn restore(id: u32, state: &Navigation) -> Option<ExplorerPanel> {
    if !bounded(state) {
        return None;
    }
    let tabs = state
        .tabs
        .iter()
        .map(|(cwd, root)| {
            let mut tab = ExplorerTab::new(cwd.into());
            tab.root = root.into();
            tab
        })
        .collect();
    Some(ExplorerPanel::from_tabs(id, tabs, state.active))
}

pub(crate) fn receive(engine: &mut EngineMut<'_>, client: u32, msg: &ExplorerNavigation) -> bool {
    let ExplorerNavigation::ExplorerNavigation {
        surface_id: id,
        state,
    } = msg;
    let occupancy = &engine.live.occupancy;
    let Some(ws) = occupancy.workspace_of_surface(*id) else {
        return false;
    };
    if occupancy.workspace_holder(ws) != Some(client)
        || !occupancy.workspace_attachment_ready(ws)
        || occupancy
            .occupancy_of(*id)
            .is_none_or(|lock| lock.granted_seq != state.grant)
        || engine
            .find_workspace_index_for_surface(*id)
            .and_then(|(idx, _)| engine.workspace_at(idx))
            .is_none_or(|workspace| workspace.id != ws || workspace.mirror)
        || !bounded(state)
        || state
            .tabs
            .iter()
            .flat_map(|(a, b)| [a, b])
            .any(|path| !std::path::Path::new(path).is_absolute())
    {
        return false;
    }
    let Some(panel) = engine
        .surface_object_mut(*id)
        .and_then(|s| s.as_any_mut().downcast_mut::<ExplorerPanel>())
    else {
        return false;
    };
    if snapshot(panel, state.grant).as_ref() == Some(state) {
        return true;
    }
    let Some(next) = restore(*id, state) else {
        return false;
    };
    *panel = ExplorerPanel {
        preview: panel.preview,
        show_hidden: panel.show_hidden,
        ..next
    };
    engine.mark_layout_dirty();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_live_workspace_grant_changes_tabs_and_release_keeps_the_result() {
        let (_, mut session, id, root) = crate::state::tests::explorer_fixture(false);
        let mut engine = session.borrow_mut();
        let (index, _) = engine.find_workspace_index_for_surface(id).unwrap();
        let ws = engine.workspace_at(index).unwrap().id;
        let grant = engine
            .live
            .occupancy
            .acquire_workspace(ws, &[], &[id], 71)
            .unwrap();
        let mut state = descriptor(&engine.as_ref(), id).unwrap();
        let path = root.join_local("docs").to_string_lossy().into_owned();
        state.tabs.push((root.to_string_lossy().into_owned(), path));
        state.active = 1;
        let msg = ExplorerNavigation::ExplorerNavigation {
            surface_id: id,
            state: state.clone(),
        };
        assert!(!receive(&mut engine, 72, &msg));
        assert!(receive(&mut engine, 71, &msg));
        assert_eq!(descriptor(&engine.as_ref(), id), Some(state.clone()));
        engine.live.occupancy.release_all_for_client(71);
        assert!(!receive(&mut engine, 71, &msg));
        let fresh = engine
            .live
            .occupancy
            .acquire_workspace(ws, &[], &[id], 71)
            .unwrap();
        assert_ne!(fresh.granted_seq, grant.granted_seq);
        assert!(!receive(&mut engine, 71, &msg));
        state.grant = fresh.granted_seq;
        assert_eq!(descriptor(&engine.as_ref(), id), Some(state));
    }

    #[test]
    fn malformed_navigation_is_rejected_before_tab_creation() {
        let mut state = Navigation {
            grant: 1,
            tabs: vec![],
            active: 0,
        };
        assert!(restore(1, &state).is_none());
        state.tabs = vec![("/".into(), "/".into()); MAX_TABS];
        assert!(bounded(&state));
        state.tabs.push(("/".into(), "/".into()));
        assert!(!bounded(&state));
        state.tabs.truncate(1);
        state.active = 1;
        assert!(!bounded(&state));
        state.active = 0;
        for invalid in [String::new(), "/a\0b".into(), "/".repeat(MAX_BYTES)] {
            state.tabs[0].1 = invalid;
            assert!(restore(1, &state).is_none());
        }
    }
}
