//! Fresh address-probe responses replace an already displayed same-root listing once.
use super::*;
use tasty_utils::local_path::LocalPathExt as _;

fn entry(name: &str) -> DirEntryInfo {
    DirEntryInfo {
        path: Path::new("/srv").join_local(name),
        name: name.into(),
        ..Default::default()
    }
}

#[test]
fn successful_same_root_file_probe_applies_new_listing_and_reveals_file_once() {
    let ctx = tasty_egui_theme::new_context();
    let mut panel = ExplorerPanel::new(1, "/srv".into());
    let mut view = ExplorerView::default();
    view.sync(&panel, Some(7));
    let initial = view.drain_outbox().pop().unwrap();
    assert!(view.apply_remote_list_dir_result(
        initial.request_id,
        &panel,
        Ok(vec![entry("old.txt")])
    ));
    view.sync(&panel, Some(7));
    let previous_generation = view.entries_gen;
    assert!(
        view.address_action(&ctx, Some("/srv/notes.md"), Path::new("/srv"), true)
            .is_none()
    );
    let probe = view.drain_outbox().pop().unwrap();
    assert!(view.apply_remote_list_dir_result(
        probe.request_id,
        &panel,
        Ok(vec![entry("old.txt"), entry("notes.md")]),
    ));
    let Some(super::super::ExplorerAction::Navigate(dir)) =
        view.address_action(&ctx, None, Path::new("/srv"), true)
    else {
        panic!("successful file probe must navigate to its parent");
    };
    panel.active_tab_mut().navigate_to(dir);
    assert_eq!(panel.current_root(), Path::new("/srv"));
    assert_eq!(view.entries_gen, previous_generation);
    view.sync(&panel, Some(7));
    assert_eq!(view.entries_gen, previous_generation + 1);
    assert_eq!(view.take_reveal(), Some(PathBuf::from("/srv/notes.md")));
    assert!(view.selected.contains(Path::new("/srv/notes.md")));
    assert_eq!(view.selected.len(), 1);
    let entries_ptr = view.entries.as_ptr();
    for _ in 0..90 {
        view.sync(&panel, Some(7));
        assert_eq!(view.entries_gen, previous_generation + 1);
        assert_eq!(view.entries.as_ptr(), entries_ptr);
    }
    assert!(view.drain_outbox().is_empty());
    assert!(view.take_reveal().is_none());
}

#[test]
fn caching_another_folder_does_not_rebuild_the_current_listing() {
    let panel = ExplorerPanel::new(1, "/srv".into());
    let mut view = ExplorerView::default();
    view.sync(&panel, Some(7));
    let initial = view.drain_outbox().pop().unwrap();
    assert!(view.apply_remote_list_dir_result(
        initial.request_id,
        &panel,
        Ok(vec![entry("old.txt")])
    ));
    let generation = view.entries_gen;
    let entries_ptr = view.entries.as_ptr();
    view.cache_remote_listing("/elsewhere".into(), Vec::new());
    view.sync(&panel, Some(7));
    assert_eq!(view.entries_gen, generation);
    assert_eq!(view.entries.as_ptr(), entries_ptr);
}

#[test]
fn returning_to_a_remote_folder_replaces_listings_errors_and_stale_selection() {
    let mut panel = ExplorerPanel::new(1, "/srv".into());
    let mut view = ExplorerView::default();
    for (dir, result) in [
        ("/srv", Ok(vec![entry("before.txt")])),
        ("/else", Ok(Vec::new())),
        ("/srv", Ok(vec![entry("after.txt")])),
        ("/else", Err("permission denied".into())),
        ("/srv", Ok(Vec::new())),
        ("/else", Ok(Vec::new())),
    ] {
        if panel.current_root() != Path::new(dir) {
            panel.active_tab_mut().navigate_to(dir.into());
        }
        view.sync(&panel, Some(7));
        view.sync(&panel, Some(7));
        assert!(view.entries.is_empty() && view.selected.is_empty());
        let requests = view.drain_outbox();
        assert_eq!(requests.len(), 1);
        let req = &requests[0];
        assert_eq!(req.dir, Path::new(dir));
        assert!(view.apply_remote_list_dir_result(req.request_id, &panel, result.clone()));
        assert!(!view.apply_remote_list_dir_result(req.request_id, &panel, Err("stale".into())));
        view.sync(&panel, Some(7));
        assert!(view.drain_outbox().is_empty());
        if let Ok(list) = result {
            assert_eq!(view.state, LoadState::Ok);
            assert_eq!(view.entries.len(), list.len());
            if let Some(file) = list.first() {
                assert_eq!(view.entries[0].name, file.name);
                view.select_only(&file.path);
            }
        } else {
            assert_eq!(view.state, LoadState::NoPermission);
        }
    }
}

#[test]
fn a_tree_request_is_shared_only_while_pending() {
    for pending in [true, false] {
        let mut panel = ExplorerPanel::new(1, "/".into());
        let mut view = ExplorerView::default();
        view.sync(&panel, Some(7));
        let root = view.drain_outbox().pop().unwrap();
        view.request_tree_children(Path::new("/srv"), Some(7));
        let tree = view.drain_outbox().pop().unwrap();
        if !pending {
            assert!(view.apply_remote_list_dir_result(
                tree.request_id,
                &panel,
                Ok(vec![entry("old")])
            ));
        }
        panel.active_tab_mut().navigate_to("/srv".into());
        view.sync(&panel, Some(7));
        let requests = view.drain_outbox();
        assert_eq!(requests.len(), usize::from(!pending));
        let id = requests.first().unwrap_or(&tree).request_id;
        assert!(view.apply_remote_list_dir_result(id, &panel, Ok(vec![entry("fresh")])));
        assert!(view.apply_remote_list_dir_result(root.request_id, &panel, Ok(Vec::new())));
        assert_eq!(view.entries[0].name, "fresh");
    }
}
