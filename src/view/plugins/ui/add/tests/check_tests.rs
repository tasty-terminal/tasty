//! 확인한 폴더를 창 스레드 밖에서 읽는 동안의 상태.
use super::*;

fn asked(path: &std::path::Path) -> PluginsUiState {
    PluginsUiState {
        add_path_input: path.to_string_lossy().into_owned(),
        add_check: Some(FolderCheck::Asked(path.to_owned())),
        ..Default::default()
    }
}

#[test]
fn a_confirmed_folder_is_read_on_a_worker_and_the_verdict_appears_when_it_ends() {
    let folder = tempfile::tempdir().unwrap();
    let ctx = tasty_egui_theme::new_context();
    let snapshot = PluginsSnapshot::default();
    let mut state = asked(folder.path());
    poll_folder_check(&ctx, &snapshot, &mut state);
    assert!(matches!(state.add_check, Some(FolderCheck::Reading(_))));
    assert!(state.add_error.is_none());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while state.add_check.is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the check did not end"
        );
        tasty_utils::time::sleep(std::time::Duration::from_millis(2));
        poll_folder_check(&ctx, &snapshot, &mut state);
    }
    assert!(matches!(state.add_error, Some(AddError::Read(_))));
}

#[test]
fn a_verdict_for_an_abandoned_path_is_dropped() {
    let folder = tempfile::tempdir().unwrap();
    let ctx = tasty_egui_theme::new_context();
    let mut state = asked(folder.path());
    poll_folder_check(&ctx, &PluginsSnapshot::default(), &mut state);
    reset_add_state(&mut state);
    assert!(state.add_check.is_none());
    poll_folder_check(&ctx, &PluginsSnapshot::default(), &mut state);
    assert!(state.add_error.is_none() && state.add_preview.is_none());
}
