//! 창 egui 패스 하나는 한 테마로 그린다. 전역 테마를 바꾸므로 새 프로세스에서 혼자 돈다.

use crate::adapters::ui::popup::key_input::window_input_test_support::WindowInput;
use crate::adapters::ui::popup::{PopupScope, PopupState};
use crate::gfx::gpu::text_selection::HeldPastes;
use crate::intent::OpenRequest;
use crate::test_support::rerun_alone;
use crate::theme::{mutate_theme, theme};

const POPUP: &str = "pass_theme_probe";

/// 팝업 본문을 그리는 사이에 다른 스레드가 테마를 바꾼다. 본문과 그 뒤의 그리기는 패스가 시작할 때의 테마를 읽고, 다음
/// 패스는 바뀐 테마를 읽는다.
#[test]
fn a_theme_written_during_a_pass_shows_from_the_next_pass() {
    if rerun_alone(
        module_path!(),
        "a_theme_written_during_a_pass_shows_from_the_next_pass",
    ) {
        return;
    }
    let (mut state, _session) = crate::state::tests::test_state();
    state.popups.register(PopupState::new(
        POPUP,
        "test",
        egui::vec2(200.0, 100.0),
        PopupScope::Window,
    ));
    state
        .popups
        .open_request(
            &OpenRequest::new(POPUP, PopupScope::Window).centered(),
            true,
        )
        .expect("the popup opens");
    let ctx = tasty_egui_theme::new_context();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let mut input = WindowInput::default();
    let mut held = HeldPastes::default();
    let before = theme().is_light;

    let mut first = Vec::new();
    input
        .run_pass(
            &mut state,
            &ctx,
            screen,
            &mut held,
            &mut |_| {},
            |ctx, state| {
                state.popups.draw(
                    ctx,
                    &mut |_, _| {
                        first.push(theme().is_light);
                        std::thread::spawn(move || mutate_theme(|t| t.is_light = !before))
                            .join()
                            .expect("the writer thread");
                        first.push(theme().is_light);
                    },
                    None,
                    &[],
                );
                first.push(theme().is_light);
            },
        )
        .1
        .textures_delta
        .clear();
    assert!(first.len() >= 3, "the popup body was not drawn: {first:?}");
    assert!(
        first.iter().all(|seen| *seen == before),
        "one pass read two themes: {first:?}"
    );

    let mut next = Vec::new();
    input
        .run_pass(&mut state, &ctx, screen, &mut held, &mut |_| {}, |_, _| {
            next.push(theme().is_light)
        })
        .1
        .textures_delta
        .clear();
    assert!(!next.is_empty());
    assert!(next.iter().all(|seen| *seen != before), "{next:?}");
}
