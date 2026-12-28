//! Toolbars Spec의 표본이 공용 그리기로 정본 상태를 그리는지 본다.

use super::*;
use crate::catalog::components::primitives::painted::paint;
use crate::i18n::t;

fn texts_of(view: &ToolbarsView, frame: ToolbarsFrame<'_>) -> Vec<String> {
    let th = crate::host_shell::latte_theme();
    let p = paint(|ui| pane(ui, &th, "probe", "en", view, frame.clone()));
    p.texts.iter().map(|t| t.text.clone()).collect()
}

/// 기본: Toolbar 1 · Left sidebar가 골라졌고 항목 행 넷(Tools에는 Menu 태그)과 Add item이 그려진다.
#[test]
fn the_default_view_draws_toolbar_ones_rows() {
    let texts = texts_of(&default_view(), ToolbarsFrame::default());
    let chosen = format!(
        "{} · {}",
        tasty_i18n::fill_args(t("settings.bars.widget_toolbar"), &["1"]),
        t("settings.bars.edge_left")
    );
    for wanted in [
        chosen.as_str(),
        t("sidebar.tools_button"),
        t("button.plugins"),
        t("accounts_window.title"),
        t("button.settings"),
        t("settings.toolbars.kind_menu"),
        t("settings.toolbars.add_item"),
    ] {
        assert!(texts.iter().any(|x| x == wanted), "{wanted} in {texts:?}");
    }
}

/// Add item을 열어 둔 프레임은 Tools의 "Already in this toolbar" 툴팁을 연다.
#[test]
fn the_add_item_frame_opens_the_reason_tooltip() {
    let texts = texts_of(
        &default_view(),
        ToolbarsFrame {
            toolbar: Some(1),
            add_open: true,
            tip: Some("tools"),
            ..Default::default()
        },
    );
    assert!(
        texts
            .iter()
            .any(|x| x == t("settings.toolbars.reason_in_toolbar"))
    );
    assert!(texts.iter().any(|x| x == t("sidebar.collapse_button")));
}

/// 빈 도구 모음은 no_items, 놓인 도구 모음이 없으면 no_toolbars 안내다.
#[test]
fn an_empty_toolbar_and_no_toolbar_say_so() {
    let empty = texts_of(
        &two(&[]),
        ToolbarsFrame {
            toolbar: Some(2),
            ..Default::default()
        },
    );
    assert!(empty.iter().any(|x| x == t("settings.toolbars.no_items")));
    let none = texts_of(&no_toolbar(), ToolbarsFrame::default());
    assert!(none.iter().any(|x| x == t("settings.toolbars.no_toolbars")));
    assert!(!none.iter().any(|x| x == t("settings.toolbars.add_item")));
}

#[test]
fn clipped_frame_does_not_pin_a_menu_to_the_viewport() {
    let th = crate::host_shell::latte_theme();
    let painted = paint(|ui| {
        ui.add_space(ui.clip_rect().height() + th.spacing_lg.value());
        pane(
            ui,
            &th,
            "offscreen",
            "en",
            &default_view(),
            ToolbarsFrame {
                toolbar: Some(1),
                add_open: true,
                tip: Some("tools"),
                ..Default::default()
            },
        );
    });
    assert!(
        !painted
            .texts
            .iter()
            .any(|text| text.text == crate::i18n::t("settings.toolbars.reason_in_toolbar"))
    );
}
