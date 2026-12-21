//! Bars Spec의 표본이 공용 그리기로 정본 상태를 그리는지 본다.

use super::*;
use crate::catalog::components::primitives::painted::paint;

fn texts_of(view: &BarsView, frame: BarsFrame<'_>) -> Vec<String> {
    let th = crate::host_shell::latte_theme();
    let p = paint(|ui| pane(ui, &th, "probe", "en", view, frame.clone()));
    p.texts.iter().map(|t| t.text.clone()).collect()
}

/// 기본 배치: 왼쪽 사이드바가 골라졌고 네 위젯 행과 Add widget이 그려진다.
#[test]
fn the_default_view_draws_the_left_sidebar_rows() {
    let texts = texts_of(&default_view(), BarsFrame::default());
    for wanted in [
        crate::i18n::t("settings.bars.edge_left"),
        crate::i18n::t("settings.bars.widget_logo"),
        crate::i18n::t("settings.bars.widget_workspaces"),
        crate::i18n::t("settings.bars.widget_notifications"),
        crate::i18n::t("settings.bars.add_widget"),
    ] {
        assert!(texts.iter().any(|t| t == wanted), "{wanted} in {texts:?}");
    }
}

/// 꺼진 바를 고르면 bar_off 안내가, 켜진 빈 바를 고르면 no_widgets 안내가 나온다.
#[test]
fn an_off_bar_and_an_empty_bar_say_so() {
    let off = texts_of(
        &off_kept(),
        BarsFrame {
            edge: Some(BarEdge::Right),
            ..Default::default()
        },
    );
    assert!(
        off.iter()
            .any(|t| t == crate::i18n::t("settings.bars.bar_off"))
    );
    let empty = texts_of(
        &four(),
        BarsFrame {
            edge: Some(BarEdge::Bottom),
            ..Default::default()
        },
    );
    assert!(
        empty
            .iter()
            .any(|t| t == crate::i18n::t("settings.bars.no_widgets"))
    );
}

/// Add widget을 열어 둔 프레임은 Workspaces의 "Sidebars only" 툴팁을 연다.
#[test]
fn the_add_widget_frame_opens_the_reason_tooltip() {
    let texts = texts_of(
        &four(),
        BarsFrame {
            edge: Some(BarEdge::Top),
            add_open: true,
            tip: Some("workspaces"),
            ..Default::default()
        },
    );
    assert!(
        texts
            .iter()
            .any(|t| t == crate::i18n::t("settings.bars.reason_sidebars_only"))
    );
    assert!(texts.iter().any(|t| t == "k8s-lens"));
}

/// 다른 언어 표본은 그 언어의 문구로 그린다.
#[test]
fn the_languages_view_draws_each_language() {
    let th = crate::host_shell::latte_theme();
    let p = paint(|ui| {
        pane(
            ui,
            &th,
            "ko",
            "ko",
            &four(),
            BarsFrame {
                edge: Some(BarEdge::Top),
                ..Default::default()
            },
        )
    });
    let ko = crate::i18n::t_lang("ko", "settings.bars.edge_top");
    assert!(p.texts.iter().any(|t| t.text == ko), "{ko}");
}

/// Display 표본은 UI scale 머리글과 배율이 무엇을 키우는지 말하는 안내를 그린다.
#[test]
fn the_display_view_draws_the_ui_scale_note() {
    let th = crate::host_shell::latte_theme();
    let p = paint(|ui| display_note(ui, &th));
    let note = crate::i18n::t("settings.appearance.ui_scale_note");
    let heading = crate::i18n::t("settings.appearance.ui_scale_label").to_uppercase();
    assert!(p.texts.iter().any(|t| t.text == note), "the note");
    assert!(p.texts.iter().any(|t| t.text == heading), "the heading");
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
            &four(),
            BarsFrame {
                edge: Some(BarEdge::Top),
                add_open: true,
                tip: Some("workspaces"),
                ..Default::default()
            },
        );
    });
    assert!(
        !painted
            .texts
            .iter()
            .any(|text| text.text == crate::i18n::t("settings.bars.reason_sidebars_only"))
    );
}
