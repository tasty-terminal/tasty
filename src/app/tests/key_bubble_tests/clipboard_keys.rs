//! 복사·붙여넣기 단축키가 실제로 아무것도 하지 않았으면 원래 키를 터미널로 넘기는지 앱 입구부터 본다. 실패를 보는 시험은
//! 창 클립보드를 읽기·쓰기가 모두 실패하는 시험 더블(`TerminalClipboard::unavailable`)로 바꾼다.

use winit::keyboard::KeyCode;

use super::rig::Step;
use super::{CTRL, T, open_rig_with};

fn unavailable() -> crate::clipboard::terminal::TerminalClipboard {
    crate::clipboard::terminal::TerminalClipboard::unavailable(
        crate::clipboard::error::ClipboardError::BackendUnavailable("fixture".into()),
    )
}

/// Given 터미널 T 포커스와 읽을 수 없는 클립보드, When 붙여넣기 바인딩 키, Then 실패 토스트가 뜨고 원래 키가 T 의 PTY
/// 로 간다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_paste_key_that_reads_nothing_reaches_the_terminal_after_its_failure_toast() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig_with(T, |kb| kb.paste = vec!["ctrl+f8".into()]);
    rig.main_view().clipboard = unavailable();

    let chord = rig.chord(&[CTRL, "F8"]);
    assert!(
        chord.press(KeyCode::F8).contains(&Step::SurfaceInput(T)),
        "{:?}",
        chord.0
    );
    assert_eq!(
        rig.state().toasts.messages(),
        vec![crate::i18n::t("toast.clipboard_unavailable")]
    );
}

/// Given 터미널 T 에 글자가 있는 선택과 쓸 수 없는 클립보드, When 복사 바인딩 키, Then 실패 토스트가 뜨고 원래 키가
/// T 의 PTY 로 간다(Ctrl+C 라면 SIGINT).
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_copy_key_whose_write_fails_reaches_the_terminal_after_its_failure_toast() {
    let _home = crate::test_support::IsolatedHome::new();
    let (state, mut session) = super::fixture(T);
    session
        .borrow_mut()
        .find_terminal_by_id_mut(T)
        .expect("terminal T")
        .feed_bytes(b"fixture");
    let epoch = session
        .read()
        .visible_terminal(T)
        .expect("terminal T")
        .with_content(|v| v.cut().epoch);
    session.borrow_mut().runtime.settings.keybindings.copy = vec!["ctrl+f8".into()];
    let (mgr, stub) = super::manager();
    let mut rig = super::Rig::open(state, session, mgr, stub);
    let point = |col| tasty_selection::SelectionPoint {
        epoch,
        col,
        absolute_row: 0,
    };
    let view = rig.main_view();
    view.clipboard = unavailable();
    view.presentation.selection.mouse = Some(tasty_selection::TextSelection {
        surface_id: T,
        anchor: point(0),
        cursor: point(6),
        mode: tasty_selection::SelectionMode::Normal,
        dragging: false,
    });

    let chord = rig.chord(&[CTRL, "F8"]);
    assert!(
        chord.press(KeyCode::F8).contains(&Step::SurfaceInput(T)),
        "{:?}",
        chord.0
    );
    assert_eq!(
        rig.state().toasts.messages(),
        vec![crate::i18n::t("toast.clipboard_unavailable")]
    );
}

/// Given 터미널 T 포커스, 선택 없음, 글자가 든 클립보드, 같은 키에 묶은 `copy`와 `paste`, When 그 키, Then 복사만
/// 판정해 아무것도 하지 않았으므로 같은 키의 붙여넣기로 넘어가지 않고 원래 키가 T 의 PTY 로 간다.
#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn a_copy_key_that_also_binds_paste_passes_without_pasting_when_nothing_is_selected() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig_with(T, |kb| {
        kb.copy = vec!["ctrl+f8".into()];
        kb.paste = vec!["ctrl+f8".into()];
    });
    let view = rig.main_view();
    assert!(
        view.copy_text(
            "pasteme",
            false,
            crate::clipboard::copy::CopyToast::Copied,
            Vec::new(),
            crate::adapters::ui::ToastScope::Window,
        ),
        "the E2E display's clipboard takes text"
    );
    // 붙여넣기가 실행됐다면 글자를 읽을 수 있는 클립보드다(이 시험이 붙여넣기를 놓치지 않는다는 전제).
    let content = match view.clipboard.start_paste(false) {
        crate::clipboard::terminal::PasteStart::Now(result) => result,
        #[cfg(target_os = "linux")]
        crate::clipboard::terminal::PasteStart::Pending => {
            let mut answer = None;
            assert!(tasty_utils::test_wait::holds_by(
                std::time::Instant::now() + std::time::Duration::from_secs(3),
                || {
                    answer = view.clipboard.poll_paste();
                    answer.is_some()
                }
            ));
            answer.unwrap()
        }
    };
    assert!(
        matches!(content, Ok(Some(crate::clipboard::context::PasteContent::Text(ref text))) if text == "pasteme"),
        "the clipboard reads back the text a paste would send"
    );

    let chord = rig.chord(&[CTRL, "F8"]);
    let steps = chord.press(KeyCode::F8);
    assert!(
        steps.contains(&Step::SurfaceInput(T)) && !steps.contains(&Step::User("paste")),
        "{:?}",
        chord.0
    );
    // 시험 준비의 복사 토스트 하나뿐이다. 누른 키는 토스트를 더하지 않는다.
    assert_eq!(
        rig.state().toasts.messages(),
        vec![crate::i18n::t("toast.copied")]
    );
}
