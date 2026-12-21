//! 바 명령 표본: 팔레트 이름은 키 설정 라벨에서 끝 콜론을 뺀 것, Keybindings 행은 Toggle left sidebar만 기본 키이고
//! 나머지는 None 슬롯 하나, 문구 표는 네 언어의 번역 파일 값이다.

use super::*;
use crate::catalog::components::primitives::painted::paint;

/// 팔레트 이름은 영어 라벨에서 끝 콜론을 뺀 것이다(본체 팔레트 시험과 같은 값).
#[test]
fn the_palette_names_are_the_labels_less_their_colon() {
    assert_eq!(
        BAR_COMMANDS.map(palette_name),
        [
            "Toggle top bar",
            "Toggle bottom bar",
            "Toggle left sidebar",
            "Toggle right sidebar"
        ]
    );
    for field in BAR_COMMANDS {
        assert_eq!(
            label_key(field),
            format!("settings.keybindings.{field}_label")
        );
    }
}

/// 팔레트 Stage는 거른 네 명령을 그리고 Toggle left sidebar만 키캡(`Ctrl`·`Shift`·`B`)을 단다. 그 키캡은 본체 기본
/// 키이고, 나머지 셋은 기본 키가 없다.
#[test]
fn the_palette_stage_draws_the_four_commands() {
    let th = crate::host_shell::latte_theme();
    let painted = paint(|ui| palette(ui, &th));
    for field in BAR_COMMANDS {
        let name = palette_name(field);
        assert_eq!(
            painted.texts.iter().filter(|p| p.text == name).count(),
            1,
            "{name}"
        );
        let keys = KeybindingSettings::default()
            .get_bindings(field)
            .unwrap_or_default()
            .to_vec();
        if field == KEYED {
            assert_eq!(keys, ["ctrl+shift+b"], "{field}");
        } else {
            assert!(keys.is_empty(), "{field}: {keys:?}");
        }
    }
    for cap in KEYED_CAPS {
        assert_eq!(
            painted.texts.iter().filter(|p| p.text == cap).count(),
            1,
            "{cap}"
        );
    }
}

/// Keybindings › General 화면을 자른 칸: L1 탭(Keybindings 선택), L2 목록(General 선택), 두 명령의 주변 General 행이
/// 함께 보이고, 두 명령은 None 슬롯 하나씩이다. 라벨 열은 화면의 모든 행으로 잰 폭이고 칸 높이는 320이다.
#[test]
fn the_keybindings_view_is_the_general_screen_cut_to_its_top() {
    use crate::catalog::components::settings_pages::settings_control_metrics::{
        CROP_FIELDS, general_row_data, keybindings_general_crop,
    };
    let th = crate::host_shell::latte_theme();
    let mut seen = None;
    let painted = paint(|ui| seen = Some(keybindings_general_crop(ui, &th, 860.0)));
    let crop = seen.expect("drawn");
    assert_eq!(crop.crop.height(), 320.0);
    assert_eq!(crop.crop.width(), 860.0);
    let inside = |text: &str| {
        painted
            .texts
            .iter()
            .filter(|p| p.text == text && crop.crop.intersects(p.rect))
            .map(|p| p.rect)
            .collect::<Vec<_>>()
    };
    let keybindings = inside(t("settings.tab.keybindings"));
    assert_eq!(keybindings.len(), 1, "the L1 tab");
    assert!(keybindings[0].bottom() <= crop.l2.top());
    let general = inside(t("settings.keybindings.subtab.general"));
    assert!(
        general.iter().any(|r| crop.l2.contains_rect(*r)),
        "the L2 entry: {general:?}"
    );
    let rows = general_row_data(&CROP_FIELDS);
    let mut tops = Vec::new();
    for (label, _) in &rows {
        let drawn = inside(label);
        assert_eq!(drawn.len(), 1, "{label}");
        assert!(crop.content.contains_rect(drawn[0]), "{label}");
        tops.push(drawn[0].top());
    }
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
    let nones = inside("None");
    assert_eq!(nones.len(), BAR_COMMANDS.len() - 1, "{nones:?}");
    let half_row = th.kb_record_height().value() / 2.0;
    for field in BAR_COMMANDS.into_iter().filter(|f| *f != KEYED) {
        let row = inside(t(label_key(field)))[0];
        assert!(
            nones
                .iter()
                .any(|n| (n.center().y - row.center().y).abs() < half_row && n.left() > row.right()),
            "{field}: {row:?} {nones:?}"
        );
    }
    let measured = {
        let mut col = None;
        drop(paint(|ui| {
            let labels: Vec<tasty_ui_widgets::SettingsRow<'_>> = rows
                .iter()
                .map(|(label, _)| tasty_ui_widgets::SettingsRow::new(label))
                .collect();
            col = Some(tasty_ui_widgets::settings_label_column(ui, &th, &labels));
        }));
        col.expect("measured")
    };
    assert_eq!(crop.col, measured);
}

/// 문구 표의 값은 언어마다 그 언어의 번역 파일에서 읽는다(영어로 돌아가지 않는다).
#[test]
fn the_copy_table_reads_each_language() {
    for field in BAR_COMMANDS {
        let key = label_key(field);
        let en = t_lang("en", key);
        assert!(en.ends_with(':'), "{key}: {en}");
        for lang in translated_languages() {
            let value = t_lang(lang, key);
            assert!(!value.is_empty(), "{lang} {key}");
            assert_ne!(value, en, "{lang} {key}");
        }
    }
    let th = crate::host_shell::latte_theme();
    let painted = paint(|ui| copy_table(ui, &th));
    for field in BAR_COMMANDS {
        let key = label_key(field);
        for lang in langs() {
            let value = t_lang(lang, key);
            assert!(
                painted.texts.iter().any(|p| p.text == value),
                "{lang} {key}: {value}"
            );
        }
    }
}

/// 정본 View `sidebar-toggle-what-it-does`: 두 창 모두 오른쪽 사이드바가 서고, 왼쪽은 앞 창에서 열리고 뒤 창에서
/// 접힌다. 오른쪽 사이드바의 도구 모음은 Plugins·Settings·Collapse다: Plugins는 오른쪽 둘과 앞 창 왼쪽 하나, 왼쪽
/// 기본 사이드바의 워드마크는 앞 창에만 있다.
#[test]
fn the_sidebar_view_folds_the_left_sidebar_only() {
    let th = crate::host_shell::latte_theme();
    let painted = paint(|ui| sidebar_what_it_does(ui, &th));
    let count = |text: &str| painted.texts.iter().filter(|p| p.text == text).count();
    assert_eq!(
        count("Plugins"),
        2 + 1,
        "two right toolbars and the left one"
    );
    assert_eq!(count("Settings"), 2 + 1);
    let wordmarks = painted
        .texts
        .iter()
        .filter(|p| p.text.starts_with("tasty"))
        .count();
    assert_eq!(
        wordmarks, 1,
        "the left sidebar is open in the first window only"
    );
}
