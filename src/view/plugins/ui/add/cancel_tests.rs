//! 취소 버튼은 취소가 지울 상태가 있거나 처리 중일 때만 보인다. 보이지 않아도 액션 바의 자리와 높이는 같다.

use super::tests::{key, preview, run_frames};
use super::*;
use crate::view::plugins::ui::text_probe::visible_text_rects;

const HEIGHT: f32 = 560.0;

fn screen() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(880.0, HEIGHT))
}

/// 그린 화면에서 취소 글자의 자리.
fn cancel_at(output: &egui::FullOutput) -> Option<egui::Pos2> {
    visible_text_rects(output, screen())
        .into_iter()
        .find(|(text, _)| text == t("button.cancel"))
        .map(|(_, rect)| rect.center())
}

fn cancel_is_visible(ui_state: &mut PluginsUiState) -> bool {
    cancel_at(&run_frames(ui_state, HEIGHT, &[vec![]]).1).is_some()
}

/// 취소가 지우는 상태 하나씩만 가진 화면.
fn clearable_states() -> [PluginsUiState; 5] {
    [
        PluginsUiState {
            add_path_input: "/tmp/p".into(),
            ..Default::default()
        },
        PluginsUiState {
            add_path_input: " ".into(),
            ..Default::default()
        },
        PluginsUiState {
            add_error: Some(AddError::Read("x".into())),
            ..Default::default()
        },
        PluginsUiState {
            add_preview: Some(preview(AddTrustState::Trusted, false)),
            ..Default::default()
        },
        PluginsUiState {
            reinstall: Some(("a".into(), "b".into())),
            ..Default::default()
        },
    ]
}

fn typed(text: &str) -> Vec<egui::Event> {
    vec![egui::Event::Text(text.into())]
}

/// 취소가 지우는 것이 하나도 남지 않았고 취소 버튼도 없다.
fn assert_cleared(state: &PluginsUiState, output: &egui::FullOutput, case: &str) {
    assert!(state.reinstall.is_none(), "{case}");
    assert!(state.add_preview.is_none(), "{case}");
    assert!(state.add_error.is_none(), "{case}");
    assert_eq!(state.add_path_input, "", "{case}");
    assert!(cancel_at(output).is_none(), "{case}: Cancel is still drawn");
}

#[test]
fn an_untouched_add_tab_has_no_cancel() {
    crate::i18n::init("en");
    assert!(!cancel_is_visible(&mut PluginsUiState::default()));
}

#[test]
fn cancel_shows_for_every_state_it_clears() {
    crate::i18n::init("en");
    for mut state in clearable_states() {
        assert!(cancel_is_visible(&mut state), "{state:?}");
        reset_add_state(&mut state);
        assert!(!cancel_is_visible(&mut state), "{state:?}");
    }
}

/// 네 상태가 비었어도 처리 중이면 진행 표시와 함께 남는다.
#[test]
fn a_busy_bar_keeps_cancel_and_the_progress_without_a_path() {
    crate::i18n::init("en");
    let mut state = PluginsUiState {
        add_in_flight: true,
        ..Default::default()
    };
    let (_, output) = run_frames(&mut state, HEIGHT, &[vec![]]);
    assert!(cancel_at(&output).is_some());
    assert!(
        visible_text_rects(&output, screen())
            .iter()
            .any(|(text, _)| text == t("plugins.add_adding"))
    );
}

/// 추가에 성공하면 입력 화면으로 돌아가고 취소할 것도 없다. 실패하면 판정과 취소가 남는다.
#[test]
fn cancel_goes_after_a_successful_add_and_stays_after_a_failed_one() {
    crate::i18n::init("en");
    for (installed, shown) in [(true, false), (false, true)] {
        let mut state = PluginsUiState {
            add_path_input: "/tmp/p".into(),
            add_preview: Some(preview(AddTrustState::Trusted, false)),
            add_in_flight: true,
            ..Default::default()
        };
        state.finish_add(installed);
        assert_eq!(
            cancel_is_visible(&mut state),
            shown,
            "installed {installed}"
        );
    }
}

/// 액션 바 위 구분선: 그린 가로 separator 선 가운데 가장 아래 것의 (왼쪽, 오른쪽, y).
fn bar_rule(output: &egui::FullOutput) -> (f32, f32, f32) {
    let ink = theme::theme().separator.to_egui_premultiplied();
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == ink && points[0].y == points[1].y =>
            {
                Some((points[0].x, points[1].x, points[0].y))
            }
            _ => None,
        })
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .expect("the action bar's top rule")
}

/// 버튼이 하나도 없어도 액션 바는 구분선과 높이를 그대로 둔다. 경로 첫 글자에서 본문이 움직이지 않는다.
#[test]
fn the_empty_bar_keeps_its_rule_and_height() {
    crate::i18n::init("en");
    let th = theme::theme().clone();
    let (_, empty) = run_frames(&mut PluginsUiState::default(), HEIGHT, &[vec![]]);
    let rule = bar_rule(&empty);
    for mut state in clearable_states() {
        // 재설치 제목 줄은 본문 위를 밀 뿐 바닥에 붙은 바는 그대로다.
        let (_, output) = run_frames(&mut state, HEIGHT, &[vec![]]);
        assert_eq!(bar_rule(&output), rule, "{state:?}");
    }
    let bar = th.spacing_md.value() * 2.0 + tasty_ui_widgets::ControlSize::Md.height(&th);
    let panel = f32::from(
        egui::Frame::central_panel(&egui::Style::default())
            .inner_margin
            .bottom,
    );
    assert!(
        (screen().bottom() - panel - bar - rule.2).abs() < 1.0,
        "rule at {}, bar height {bar}",
        rule.2
    );
}

/// 취소를 누르면 지우는 것이 모두 비고 버튼이 사라지며, 다음 글자는 경로 입력으로 들어간다.
#[test]
fn clicking_cancel_empties_the_tab_and_moves_the_focus_to_the_path() {
    crate::i18n::init("en");
    for mut state in clearable_states() {
        let case = format!("{state:?}");
        let at = cancel_at(&run_frames(&mut state, HEIGHT, &[vec![], vec![]]).1).expect(&case);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frames = [
            vec![],
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            vec![],
        ];
        let (actions, output) = run_frames(&mut state, HEIGHT, &frames);
        assert!(actions.is_empty(), "{case}: {actions:?}");
        assert_cleared(&state, &output, &case);

        // 같은 누름 뒤에 글자를 친다. 포커스는 egui 문맥에 있으므로 처음부터 다시 한 문맥에서 돈다.
        let mut again = clearable_states()
            .into_iter()
            .find(|s| format!("{s:?}") == case)
            .expect("the same state");
        let mut frames = frames.to_vec();
        frames.push(typed("x"));
        run_frames(&mut again, HEIGHT, &frames);
        assert_eq!(
            again.add_path_input, "x",
            "{case}: the path field has no focus"
        );
    }
}

/// 미인증 판정에서 Enter·Space·Esc 로 취소해도 포커스는 경로 입력으로 간다. 취소한 키가 글자로 들어가지 않는다.
#[test]
fn cancelling_by_key_also_moves_the_focus_to_the_path() {
    crate::i18n::init("en");
    let mut space = key(egui::Key::Space);
    space.insert(1, egui::Event::Text(" ".into()));
    for keys in [key(egui::Key::Enter), space, key(egui::Key::Escape)] {
        let case = format!("{keys:?}");
        let mut state = PluginsUiState {
            add_preview: Some(preview(AddTrustState::Unsigned, false)),
            add_path_input: "/tmp/p".into(),
            add_focus_pending: true,
            ..Default::default()
        };
        let (actions, output) = run_frames(&mut state, HEIGHT, &[vec![], keys, vec![], typed("x")]);
        assert!(actions.is_empty(), "{case}: {actions:?}");
        assert_eq!(state.add_path_input, "x", "{case}");
        assert!(state.add_preview.is_none(), "{case}");
        assert!(cancel_at(&output).is_some(), "{case}: a typed path");
    }
}
