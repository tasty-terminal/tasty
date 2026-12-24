use super::*;
use crate::core::fs_list::FolderListing;

fn listing(entries: Vec<DirEntryInfo>) -> std::io::Result<FolderListing> {
    Ok(FolderListing {
        entries,
        folds_case: false,
    })
}

fn loaded(mode: FileChooserMode) -> LocalFileChooser {
    let mut ch = LocalFileChooser::default();
    ch.begin_at(
        "folder.test",
        mode,
        vec!["png".into()],
        PathBuf::from("/fixture"),
    );
    let s = ch.session.as_mut().unwrap();
    s.query = None;
    s.accept_read(listing(vec![
        DirEntryInfo {
            name: "sub".into(),
            is_dir: true,
            ..Default::default()
        },
        DirEntryInfo {
            name: "file.txt".into(),
            ..Default::default()
        },
    ]));
    ch
}
#[test]
fn folder_confirm_uses_selected_or_current_and_never_enters() {
    let mut ch = loaded(FileChooserMode::Folder);
    let s = ch.session.as_mut().unwrap();
    assert!(
        s.visible(&s.entries[1]),
        "folder mode ignores extension filters"
    );
    assert_eq!(
        s.apply(FilePickerAction::Confirm),
        Some(FileChooserOutcome::confirmed(PathBuf::from("/fixture")))
    );
    s.apply(FilePickerAction::Select("sub".into()));
    assert_eq!(
        s.apply(FilePickerAction::Confirm),
        Some(FileChooserOutcome::confirmed(
            PathBuf::from("/fixture").join_local("sub")
        ))
    );
    assert_eq!(s.current_dir, PathBuf::from("/fixture"));
    s.apply(FilePickerAction::Select("file.txt".into()));
    assert_eq!(s.selected, ["sub"]);
    assert_eq!(
        s.apply(FilePickerAction::ConfirmEntry("file.txt".into())),
        None
    );
    s.apply(FilePickerAction::Select("sub".into()));
    assert!(s.selected.is_empty());
    s.apply(FilePickerAction::Select("sub".into()));
    s.apply(FilePickerAction::ClearSelection);
    assert!(s.selected.is_empty());
}
#[test]
fn folder_double_click_enters_and_unread_or_failed_directory_cannot_confirm() {
    let mut ch = loaded(FileChooserMode::Folder);
    let s = ch.session.as_mut().unwrap();
    s.apply(FilePickerAction::NavigateInto("sub".into()));
    assert_eq!(s.current_dir, PathBuf::from("/fixture").join_local("sub"));
    assert!(s.selected.is_empty());
    assert_eq!(s.apply(FilePickerAction::Confirm), None);
    s.query = None;
    s.accept_read(Err(std::io::Error::from(
        std::io::ErrorKind::PermissionDenied,
    )));
    assert_eq!(s.apply(FilePickerAction::Confirm), None);
    s.accept_read(listing(vec![]));
    assert_eq!(
        s.apply(FilePickerAction::Confirm),
        Some(FileChooserOutcome::confirmed(
            PathBuf::from("/fixture").join_local("sub")
        ))
    );
}
#[test]
fn folder_outcome_is_consumer_owned_and_consumed_once_including_cancel() {
    let mut ch = loaded(FileChooserMode::Folder);
    let result = ch
        .session
        .as_mut()
        .unwrap()
        .apply(FilePickerAction::Confirm)
        .unwrap();
    ch.finish(result.clone(), false);
    assert!(ch.take_outcome("different").is_none());
    assert_eq!(ch.take_outcome("folder.test"), Some(result));
    assert!(ch.take_outcome("folder.test").is_none());
    ch = loaded(FileChooserMode::Folder);
    ch.cancel();
    assert_eq!(
        ch.take_outcome("folder.test"),
        Some(FileChooserOutcome::Cancelled)
    );
    assert!(ch.take_outcome("folder.test").is_none());
}

fn frame(ch: &mut LocalFileChooser, ctx: &egui::Context, key: egui::Key) {
    frame_with(ch, ctx, key, egui::Modifiers::NONE);
}

fn frame_with(
    ch: &mut LocalFileChooser,
    ctx: &egui::Context,
    key: egui::Key,
    modifiers: egui::Modifiers,
) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(480.0, 360.0),
        )),
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }],
        ..Default::default()
    };
    ctx.run_pass(input, |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                // 관리자 없이 그리므로 키 주인 통로는 시험이 정한다. Esc 취소는 관리자 중앙 단계 몫이라 여기서 생기지 않는다.
                let mut keys = crate::adapters::ui::popup::key_input::keys::PopupKeys::new(
                    ctx,
                    true,
                    crate::adapters::ui::popup::PopupKeyboard::Text,
                    &crate::adapters::ui::input::edit_key::EditBindings::default(),
                )
                .with_window_route(true);
                ch.draw(ui, &crate::theme::theme(), &mut keys);
            })
        });
    })
    .textures_delta
    .clear();
}
#[test]
fn folder_keyboard_skips_files_and_enter_confirms_while_right_enters() {
    let ctx = tasty_egui_theme::new_context();
    let mut ch = loaded(FileChooserMode::Folder);
    frame(&mut ch, &ctx, egui::Key::ArrowDown);
    frame(&mut ch, &ctx, egui::Key::ArrowDown);
    assert_eq!(ch.session.as_ref().unwrap().selected, ["sub"]);
    frame(&mut ch, &ctx, egui::Key::Enter);
    assert_eq!(
        ch.take_outcome("folder.test"),
        Some(FileChooserOutcome::confirmed(
            PathBuf::from("/fixture").join_local("sub")
        ))
    );
    ch = loaded(FileChooserMode::Folder);
    frame(&mut ch, &ctx, egui::Key::ArrowDown);
    frame(&mut ch, &ctx, egui::Key::ArrowRight);
    assert_eq!(
        ch.session.as_ref().unwrap().current_dir,
        PathBuf::from("/fixture").join_local("sub")
    );
    assert!(ch.take_outcome("folder.test").is_none());
    // 본문은 Esc 를 읽지 않는다. 취소는 선언대로 관리자 중앙 단계가 한다
    // (`escape_closes_the_separate_chooser_with_the_escape_reason`).
    frame(&mut ch, &ctx, egui::Key::Escape);
    assert!(ch.take_outcome("folder.test").is_none());
}

/// T-9b-5: Given egui 드롭다운이 열린 별도 창 폴더 선택, When Alt+↑ 를 누르면, Then 상위 폴더로 가지 않는다.
#[test]
fn alt_up_with_a_dropdown_open_does_nothing() {
    let ctx = tasty_egui_theme::new_context();
    let mut ch = loaded(FileChooserMode::Folder);
    egui::Popup::open_id(&ctx, egui::Id::unique("folder-test-dropdown"));
    frame_with(&mut ch, &ctx, egui::Key::ArrowUp, egui::Modifiers::ALT);
    assert_eq!(
        ch.session.as_ref().unwrap().current_dir,
        PathBuf::from("/fixture")
    );
}

/// 폴더 둘(`sub`·`sub2`)과 파일 하나를 읽은 폴더 선택기.
fn two_folders() -> LocalFileChooser {
    let mut ch = loaded(FileChooserMode::Folder);
    let s = ch.session.as_mut().unwrap();
    s.accept_read(listing(
        ["sub", "sub2"]
            .into_iter()
            .map(|name| DirEntryInfo {
                name: name.into(),
                is_dir: true,
                ..Default::default()
            })
            .chain(std::iter::once(DirEntryInfo {
                name: "file.txt".into(),
                ..Default::default()
            }))
            .collect(),
    ));
    ch
}

/// 고른 폴더를 다시 클릭해 선택을 풀면 행 포커스도 없다: 다음 → 는 무동작, ↓ 는 첫 폴더, ↑ 는 끝 폴더다(기점 동작).
#[test]
fn reclicking_the_selected_folder_leaves_keys_as_with_no_selection() {
    for (k, want_dir, want_sel) in [
        (egui::Key::ArrowRight, PathBuf::from("/fixture"), vec![]),
        (
            egui::Key::ArrowDown,
            PathBuf::from("/fixture"),
            vec!["sub".to_string()],
        ),
        (
            egui::Key::ArrowUp,
            PathBuf::from("/fixture"),
            vec!["sub2".to_string()],
        ),
    ] {
        let ctx = tasty_egui_theme::new_context();
        let mut ch = two_folders();
        frame(&mut ch, &ctx, egui::Key::ArrowDown);
        frame(&mut ch, &ctx, egui::Key::ArrowDown);
        let s = ch.session.as_mut().unwrap();
        assert_eq!(s.selected, ["sub2"], "↓↓ 가 sub2 를 고른다");
        s.apply(FilePickerAction::Select("sub2".into()));
        assert!(s.selected.is_empty(), "재클릭이 선택을 푼다");
        frame(&mut ch, &ctx, k);
        let s = ch.session.as_ref().unwrap();
        assert_eq!(s.current_dir, want_dir, "{k:?}");
        assert_eq!(s.selected, want_sel, "{k:?}");
    }
}
