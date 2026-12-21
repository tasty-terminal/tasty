//! 원격 끊음·보류 표본이 키트와 같은 제목·본문으로 그려지는지 그린 글자로 잰다.

use super::*;
use crate::catalog::components::primitives::painted::{PaintedText, paint};
use RemoteRowPopupKind as K;

/// 글자 잉크 경계의 왼쪽 끝은 첫 글리프의 측면 여백만큼 다르다. 같은 열로 보는 허용치.
const SAME_COLUMN: f32 = 3.0;

/// `body` 글자 바로 위, 같은 왼쪽 열에 그려진 글자(상태 블록의 제목).
fn title_above<'a>(texts: &'a [PaintedText], body: &PaintedText) -> Option<&'a str> {
    texts
        .iter()
        .filter(|t| {
            (t.rect.min.x - body.rect.min.x).abs() < SAME_COLUMN
                && t.rect.max.y <= body.rect.min.y + 0.5
        })
        .max_by(|a, b| a.rect.max.y.total_cmp(&b.rect.max.y))
        .map(|t| t.text.as_str())
}

/// 그린 글자 가운데 `body` 를 찾아 그 위 제목과 함께 돌려준다. 같은 본문이 여럿이면 모두다.
fn titles_of(texts: &[PaintedText], body: &str) -> Vec<String> {
    texts
        .iter()
        .filter(|t| t.text == body)
        .map(|t| title_above(texts, t).unwrap_or_default().to_owned())
        .collect()
}

/// 한 표본만 그려 제목·본문을 잰다. 모든 언어에서 키트 문구(lang 파일)를 그대로 그린다.
#[test]
fn every_language_draws_the_remote_disconnect_and_the_hold_with_their_titles() {
    let theme = crate::host_shell::latte_theme();
    for lang in langs() {
        let tx = |key| t_lang(lang, key).to_owned();
        for (kind, shape, title, body) in [
            (
                K::Server,
                false,
                "remote.row.popup.user_title",
                "remote.row.popup.server_body",
            ),
            (
                K::Server,
                true,
                "remote.row.popup.user_title",
                "remote.row.popup.server_body",
            ),
            (
                K::Held,
                false,
                "remote.row.popup.idle_title",
                "remote.row.popup.held_body",
            ),
            (
                K::Held,
                true,
                "remote.row.popup.user_title",
                "remote.row.popup.held_body",
            ),
        ] {
            let painted = paint(|ui| popup_content(ui, &theme, Pop::new(kind, shape).lang(lang)));
            assert_eq!(
                titles_of(&painted.texts, &tx(body)),
                [tx(title)],
                "{lang} {kind:?} shape={shape}"
            );
        }
    }
}

/// 빈 workspace 와 마지막 화면 절이 원격 끊음·보류 표본을 그린다(첫 무대).
#[test]
fn both_popup_specs_draw_a_remote_disconnect_and_a_hold() {
    let theme = crate::host_shell::latte_theme();
    let tx = |key| t_lang("en", key).to_owned();
    let bare = paint(|ui| draw_bare(ui, &theme));
    assert_eq!(
        titles_of(&bare.texts, &tx("remote.row.popup.server_body")),
        [tx("remote.row.popup.user_title")]
    );
    assert_eq!(
        titles_of(&bare.texts, &tx("remote.row.popup.held_body"))[0],
        tx("remote.row.popup.idle_title")
    );
    let last = paint(|ui| draw_last_screen(ui, &theme));
    assert_eq!(
        titles_of(&last.texts, &tx("remote.row.popup.server_body"))[0],
        tx("remote.row.popup.user_title")
    );
    assert_eq!(
        titles_of(&last.texts, &tx("remote.row.popup.held_body")),
        [tx("remote.row.popup.user_title")]
    );
}

/// 원격 workspace 가 없다는 이유는 Connection failed 로 그리지 않는다. 앱처럼 Remote workspace closed
/// 로 그린다(빈 workspace 의 이유 목록·좁은 폭, 마지막 화면). 빈 workspace 의 두 표본은 시험 화면
/// 아래로 잘리므로 고르는 함수를 잰다.
#[test]
fn a_missing_remote_workspace_is_drawn_closed_never_failed() {
    for reason in [
        RemoteRowReason::ProfileMissing,
        RemoteRowReason::WorkspaceMissing,
        RemoteRowReason::Occupied,
    ] {
        let kind = reason_specimen(reason).1.kind;
        let want = if reason == RemoteRowReason::WorkspaceMissing {
            K::Closed
        } else {
            K::Failed
        };
        assert_eq!(kind, want, "{reason:?}");
    }
    assert_eq!(narrow_specimen().kind, K::Closed);
    let theme = crate::host_shell::latte_theme();
    let tx = |key| t_lang("en", key).to_owned();
    let missing = fill(&tx("remote.row.reason.workspace_missing"), NAME);
    let last = paint(|ui| draw_last_screen(ui, &theme));
    let titles = titles_of(&last.texts, &missing);
    assert!(
        !titles.is_empty(),
        "the last screen draws a closed specimen"
    );
    assert!(
        titles
            .iter()
            .all(|t| *t == tx("remote.row.popup.closed_title")),
        "{titles:?}"
    );
    assert!(
        last.texts
            .iter()
            .any(|t| t.text == tx("remote.row.menu.close_local")),
        "the closed specimen over the last screen draws Close locally"
    );
}

/// 시안 view `remote-row-marks-closed`는 closed 두 행을 비활성·활성 사이드바 행으로 그린다. 레일은 없다.
#[test]
fn the_closed_marks_view_draws_the_closed_rows_as_sidebar_rows() {
    let theme = crate::host_shell::latte_theme();
    let marks = paint(|ui| draw_marks(ui, &theme));
    for label in [
        "remote workspace closed · inactive rows",
        "remote workspace closed · active rows",
    ] {
        assert_eq!(
            marks
                .texts
                .iter()
                .filter(|t| t.text == label.to_uppercase())
                .count(),
            1,
            "{label}"
        );
    }
    assert!(
        !marks
            .texts
            .iter()
            .any(|t| t.text.to_lowercase().contains("rail")),
        "no rail specimen"
    );
}

/// 빈 workspace 절이 첫 연결 중에 사용자가 끊은 행을 Disconnected·user_body_stay 로 그린다(시안 kind="user").
#[test]
fn the_bare_spec_draws_the_user_s_disconnect_before_a_screen() {
    let theme = crate::host_shell::latte_theme();
    let tx = |key| t_lang("en", key).to_owned();
    let bare = paint(|ui| draw_bare(ui, &theme));
    assert_eq!(
        titles_of(&bare.texts, &tx("remote.row.popup.user_body_stay")),
        [tx("remote.row.popup.user_title")]
    );
}

/// 팝업 버튼을 그린 글자로 잰다: 모든 언어에서 종류·형상마다 기대한 문구가 한 번 그려지고, 그 잉크가
/// disabled ink 인지로 켜짐을 본다. closed 는 형상과 관계없이 행 메뉴의 Close locally 이고 켜져 있다.
/// 나머지 종류의 문구와 켜짐은 closed 버튼을 바꾸기 전과 같다.
#[test]
fn every_language_draws_close_locally_enabled_only_for_a_closed_row() {
    let theme = crate::host_shell::latte_theme();
    let disabled_ink = theme.button_disabled_fg().to_egui();
    let connect = |shape: bool| {
        if shape {
            "child_graph.reconnect"
        } else {
            "remote.row.popup.connect"
        }
    };
    let trying = |shape: bool| {
        if shape {
            "child_graph.reconnecting"
        } else {
            "remote.row.popup.connecting"
        }
    };
    for lang in langs() {
        for shape in [false, true] {
            for (kind, key, enabled) in [
                (K::Connecting, trying(shape), false),
                (K::Reconnecting, trying(shape), false),
                (K::Idle, connect(shape), true),
                (K::Failed, connect(shape), true),
                (K::GaveUp, connect(shape), true),
                (K::User, connect(shape), true),
                (K::Server, connect(shape), true),
                (K::Held, connect(shape), true),
                (K::Closed, "remote.row.menu.close_local", true),
            ] {
                let label = t_lang(lang, key);
                let painted =
                    paint(|ui| popup_content(ui, &theme, Pop::new(kind, shape).lang(lang)));
                let buttons: Vec<_> = painted.texts.iter().filter(|t| t.text == label).collect();
                assert_eq!(buttons.len(), 1, "{lang} {kind:?} shape={shape} {key}");
                assert_eq!(
                    buttons[0].color != disabled_ink,
                    enabled,
                    "{lang} {kind:?} shape={shape} {key}"
                );
            }
        }
    }
}
