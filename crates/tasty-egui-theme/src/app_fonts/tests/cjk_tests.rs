//! 정본 CJK 범위(`vendor/RULES.md` 8절 "CJK ranges")의 출처 판정. 어느 면이 글자를 그리는지는 체인의 등록
//! 순서대로 각 면을 그 `FontData.index`로 열어 cmap을 보고, 그 면의 `tweak.skip_chars`와 epaint
//! `ignore_character`의 내장 이름 규칙(포크 저장소 `egui-fix/crates/epaint/src/text/font.rs`)에 걸리면 건너뛰어 처음 매핑이 있는
//! 면으로 정한다. `Font::characters()`는 같은 글리프를 가진 코드포인트를 하나만 내므로 쓰지 않는다. 판정이
//! epaint와 같은 답을 내는지는 렌더링 연결 시험이 폭으로 잇는다.
//!
//! 필수 시험은 시스템 글꼴에 기대지 않는다: CJK 칸에는 단정할 글자를 실제로 가진 번들 바이트를 다른 scale로
//! 넣고, 먼저 그 입력이 글자를 매핑하는지 확인한다. 카탈로그 전수는 Noto CJK 경로를 받는 ignored 시험이다.

use std::sync::Arc;

use super::*;
use crate::ui_language::{CJK_RANGES, in_cjk_ranges};

/// 시험이 시스템 CJK 칸에 넣는 고정 입력의 이름과 scale. 출처를 폭으로도 가를 수 있게 scale을 다르게 둔다.
const CJK_SLOT: &str = "system_cjk";
const CJK_SCALE: f32 = 0.5;
fn probe_theme() -> tasty_type_appearance::theme::Theme {
    tasty_type_appearance::theme::Theme::with_colors_and_zoom(
        tasty_themes::mocha_fallback_colors(),
        false,
        1.0,
    )
}
/// 폭을 비교하는 측정 크기. 폭 차이가 반올림에 묻히지 않도록 큰 글꼴 크기를 빌려 쓴다.
fn width_probe_size() -> f32 {
    probe_theme().font_size_brand_display.value()
}
/// 글리프 유무만 보는 측정 크기. 크기와 무관하므로 본문 크기를 빌려 쓴다.
fn glyph_probe_size() -> f32 {
    probe_theme().font_size_body.value()
}

const EXCLUDING: [&str; 2] = ["ja", "zh-Hans"];
const KEEPING: [&str; 2] = ["en", "ko"];

/// epaint 내장 이름 규칙(포크 `font.rs` `ignore_character`의 이름 판정 부분).
fn builtin_ignores(name: &str, c: char) -> bool {
    let builtin = [
        "Hack",
        "Ubuntu-Light",
        "NotoEmoji-Regular",
        "emoji-icon-font",
    ];
    if !builtin.contains(&name) {
        return false;
    }
    if name == "emoji-icon-font" && ('Ｓ'..='Ｙ').contains(&c) {
        return true;
    }
    matches!(
        c,
        '\u{534d}' | '\u{5350}' | '\u{E0FF}' | '\u{EFFD}' | '\u{F0FF}' | '\u{F200}'
    )
}

fn maps(data: &egui::FontData, c: char) -> bool {
    let face =
        ttf_parser::Face::parse(data.font.as_ref().as_ref(), data.index).expect("font parses");
    face.glyph_index(c).is_some_and(|g| g.0 != 0)
}

/// `family`에서 `c`를 그리는 면의 이름. 없으면 대체 문자다.
fn source(defs: &egui::FontDefinitions, family: &egui::FontFamily, c: char) -> Option<String> {
    defs.families[family]
        .iter()
        .find(|name| {
            let data = &defs.font_data[name.as_str()];
            !data.tweak.skip_chars.iter().any(|r| r.contains(&c))
                && !builtin_ignores(name, c)
                && maps(data, c)
        })
        .cloned()
}

/// 앱 구성에서 시스템 CJK 칸을 빼고 `bytes`(그 면 번호)를 CJK 칸으로 넣는다. 세 family 끝에 붙인다.
fn with_cjk_slot(language: &str, data: Option<egui::FontData>) -> egui::FontDefinitions {
    let mut defs = app_font_definitions(language, None).fonts;
    for key in crate::SYSTEM_CJK_FONT_KEYS {
        defs.font_data.remove(*key);
        for names in defs.families.values_mut() {
            names.retain(|name| name != key);
        }
    }
    if let Some(data) = data {
        defs.font_data.insert(CJK_SLOT.to_owned(), Arc::new(data));
        for family in [
            egui::FontFamily::Proportional,
            egui::FontFamily::Monospace,
            ui_bold_family(),
        ] {
            defs.families
                .get_mut(&family)
                .expect("family")
                .push(CJK_SLOT.to_owned());
        }
    }
    defs
}

fn builtin(name: &str) -> egui::FontData {
    egui::FontData::clone(&egui::FontDefinitions::default().font_data[name])
}

fn slot(mut data: egui::FontData) -> egui::FontData {
    data.tweak = egui::FontTweak {
        scale: CJK_SCALE,
        ..Default::default()
    };
    data
}

fn d2coding() -> egui::FontData {
    egui::FontData::from_static(tasty_font_assets::D2CODING_REGULAR_TTF)
}

fn families() -> [egui::FontFamily; 2] {
    [egui::FontFamily::Proportional, ui_bold_family()]
}

/// 범위 안 표본과 그 표본을 가진 고정 CJK 입력, 범위를 거르지 않는 언어에서의 출처(Proportional, 굵은 family).
fn samples() -> Vec<(char, egui::FontData, [&'static str; 2])> {
    let d2 = [D2CODING_UI_FONT_KEY, D2CODING_UI_BOLD_FONT_KEY];
    vec![
        ('\u{4E00}', d2coding(), d2),
        ('\u{FF08}', d2coding(), d2),
        ('\u{FF09}', d2coding(), d2),
        ('\u{FF1F}', d2coding(), d2),
        (
            '\u{3030}',
            builtin("NotoEmoji-Regular"),
            ["NotoEmoji-Regular"; 2],
        ),
        (
            '\u{303D}',
            builtin("NotoEmoji-Regular"),
            ["NotoEmoji-Regular"; 2],
        ),
        (
            '\u{FE5C}',
            builtin("emoji-icon-font"),
            ["emoji-icon-font"; 2],
        ),
    ]
}

/// 입력 통제: 각 고정 입력이 단정할 글자를 실제로 매핑하고, D2Coding은 〰 〽 ﹜를 갖지 않는다.
#[test]
fn the_fixed_inputs_hold_the_characters_they_stand_for() {
    for (c, data, _) in samples() {
        assert!(in_cjk_ranges(c), "{c:?}");
        assert!(maps(&data, c), "{c:?}");
    }
    for c in ['\u{3030}', '\u{303D}', '\u{FE5C}'] {
        assert!(!maps(&d2coding(), c), "{c:?}");
    }
}

/// ja·zh-Hans에서 범위 글자는 Proportional·굵은 family 모두 CJK 칸이 그리고, en·ko에서는 앞 면이 그린다.
#[test]
fn a_range_character_comes_from_the_cjk_font_only_in_ja_and_zh() {
    for (c, data, kept) in samples() {
        for language in EXCLUDING {
            let defs = with_cjk_slot(language, Some(slot(data.clone())));
            for family in families() {
                assert_eq!(
                    source(&defs, &family, c).as_deref(),
                    Some(CJK_SLOT),
                    "{language} {family:?} {c:?}"
                );
            }
        }
        for language in KEEPING {
            let defs = with_cjk_slot(language, Some(slot(data.clone())));
            for (family, want) in families().into_iter().zip(kept) {
                assert_eq!(
                    source(&defs, &family, c).as_deref(),
                    Some(want),
                    "{language} {family:?} {c:?}"
                );
            }
        }
    }
}

/// Monospace는 모든 언어에서 원본 D2Coding이 그린다.
#[test]
fn monospace_keeps_the_whole_of_d2coding_in_every_language() {
    for language in EXCLUDING.iter().chain(&KEEPING) {
        let defs = with_cjk_slot(language, Some(slot(d2coding())));
        for c in ['\u{4E00}', '\u{FF08}', '\u{FF1F}', '\u{3042}'] {
            assert_eq!(
                source(&defs, &egui::FontFamily::Monospace, c).as_deref(),
                Some(D2CODING_MONO_FONT_KEY),
                "{language} {c:?}"
            );
        }
    }
}

/// 범위 밖 글자(라틴, 한글, U+3200–33FF, 일반 구두점, 그림 문자)는 언어와 관계없이 같은 면이 그린다. 이모지 면은
/// 범위를 거르는 언어에서 새 이름이라 원본 이름으로 읽는다.
#[test]
fn a_character_outside_the_ranges_comes_from_the_same_face_in_every_language() {
    let read = |name: Option<String>| {
        name.map(|n| {
            EMOJI_UI_FONT_KEYS
                .iter()
                .find(|(_, renamed)| *renamed == n)
                .map_or(n.clone(), |(original, _)| (*original).to_owned())
        })
    };
    for c in [
        'A',
        '\u{AC00}',
        '\u{3200}',
        '\u{2026}',
        '\u{1F600}',
        '\u{25D1}',
        '\u{26A0}',
    ] {
        let en = with_cjk_slot("en", Some(slot(d2coding())));
        for language in EXCLUDING.iter().chain(&KEEPING) {
            let defs = with_cjk_slot(language, Some(slot(d2coding())));
            for family in families() {
                assert_eq!(
                    read(source(&defs, &family, c)),
                    read(source(&en, &family, c)),
                    "{language} {family:?} {c:?}"
                );
            }
        }
    }
    let en = with_cjk_slot("en", None);
    let p = egui::FontFamily::Proportional;
    assert_eq!(
        source(&en, &p, '\u{1F600}').as_deref(),
        Some("NotoEmoji-Regular")
    );
    assert_eq!(
        source(&en, &p, '\u{25D1}').as_deref(),
        Some(D2CODING_UI_FONT_KEY)
    );
    assert_eq!(
        source(&en, &p, '\u{26A0}').as_deref(),
        Some(D2CODING_UI_FONT_KEY)
    );
}

/// Ubuntu-Light는 범위 글자를 하나도 갖지 않아 거르지 않는다. egui가 이 면을 바꿔 범위 글자가 생기면 실패하고
/// 거르는 면을 넓혀야 한다.
#[test]
fn ubuntu_light_holds_no_range_character() {
    let data = builtin("Ubuntu-Light");
    let face =
        ttf_parser::Face::parse(data.font.as_ref().as_ref(), data.index).expect("Ubuntu-Light");
    let mut mapped = 0usize;
    let mut held = Vec::new();
    for table in face.tables().cmap.expect("cmap").subtables {
        if !table.is_unicode() {
            continue;
        }
        table.codepoints(|cp| {
            if let Some(c) = char::from_u32(cp)
                && table.glyph_index(cp).is_some_and(|g| g.0 != 0)
            {
                mapped += 1;
                if in_cjk_ranges(c) {
                    held.push(c);
                }
            }
        });
    }
    assert!(mapped > 100, "only {mapped} mapped characters read");
    assert!(held.is_empty(), "{held:?}");
}

/// 렌더링 연결: 판정한 면의 advance가 epaint가 그린 폭과 같다. CJK 칸은 다른 scale이라 출처가 폭으로 갈린다.
#[test]
fn the_judged_face_is_the_one_epaint_draws() {
    let width = |defs: egui::FontDefinitions, family: egui::FontFamily, c: char| {
        let mut fonts =
            egui::epaint::text::Fonts::new(egui::epaint::text::TextOptions::default(), defs);
        fonts
            .with_pixels_per_point(1.0)
            .glyph_width(&egui::FontId::new(width_probe_size(), family), c)
    };
    let alone = |data: egui::FontData, c: char| {
        let mut defs = egui::FontDefinitions::empty();
        defs.font_data.insert("only".to_owned(), Arc::new(data));
        defs.families
            .insert(egui::FontFamily::Proportional, vec!["only".to_owned()]);
        width(defs, egui::FontFamily::Proportional, c)
    };
    for (c, data, _) in samples() {
        for language in ["ja", "en"] {
            let defs = with_cjk_slot(language, Some(slot(data.clone())));
            for family in families() {
                let judged = source(&defs, &family, c).expect("a face draws it");
                let face = egui::FontData::clone(&defs.font_data[&judged]);
                let mut plain = face.clone();
                plain.tweak.skip_chars = &[];
                assert_eq!(
                    width(defs.clone(), family.clone(), c),
                    alone(plain, c),
                    "{language} {family:?} {c:?} judged {judged}"
                );
            }
        }
    }
}

/// CJK 면도 언어팩도 없는 ja·zh-Hans에서 범위 글자는 본문·굵은 family·`font-label` 모두 대체 문자다(미지원
/// 사례). 정본이 범위 안 D2Coding을 금지하므로 라벨도 원본 D2Coding으로 다시 그리지 않는다. Monospace는 그린다.
#[test]
fn without_a_cjk_font_a_range_character_is_the_replacement_in_ja_and_zh() {
    let label = egui::FontFamily::Name(egui::epaint::text::MONO_LINE_SANS_FAMILY.into());
    for language in EXCLUDING {
        let defs = with_cjk_slot(language, None);
        let mut fonts =
            egui::epaint::text::Fonts::new(egui::epaint::text::TextOptions::default(), defs);
        let mut has = |family: egui::FontFamily, c| {
            fonts.has_glyph(&egui::FontId::new(glyph_probe_size(), family), c)
        };
        for c in ['\u{4E00}', '\u{3042}', '\u{FF08}'] {
            for family in [
                egui::FontFamily::Proportional,
                ui_bold_family(),
                label.clone(),
            ] {
                assert!(!has(family.clone(), c), "{language} {family:?} {c:?}");
            }
            assert!(has(egui::FontFamily::Monospace, c), "{language} mono {c:?}");
        }
        // 범위 밖 글자는 라벨의 마지막 대체가 그대로 그린다.
        assert!(has(label.clone(), '\u{2502}'), "{language}");
    }
    // 범위를 거르지 않는 언어의 라벨 family(그 언어에서 쓰지 않지만 같은 구성)는 지금처럼 D2Coding이 그린다.
    let mut fonts = egui::epaint::text::Fonts::new(
        egui::epaint::text::TextOptions::default(),
        with_cjk_slot("en", None),
    );
    assert!(fonts.has_glyph(&egui::FontId::new(glyph_probe_size(), label), '\u{4E00}'));
}

/// 카탈로그 전수(필수 시험이 아니다). Noto Sans CJK 묶음 파일 경로를 `TASTY_TEST_NOTO_CJK_TTC`로 받아 ja는 JP(0번),
/// zh-Hans는 SC(2번) 면을 CJK 칸에 넣고, `[meta]`를 뺀 카탈로그 문자열의 범위 글자마다 출처를 본다. 경로가
/// 없으면 실패한다. 실행: `TASTY_TEST_NOTO_CJK_TTC=<Noto Sans CJK Regular 묶음 파일 경로>
/// cargo test -p tasty-egui-theme --lib -- --ignored the_catalog_range_characters`.
#[test]
#[ignore = "needs TASTY_TEST_NOTO_CJK_TTC (Noto Sans CJK collection); run on Linux by hand"]
fn the_catalog_range_characters_all_come_from_the_cjk_font() {
    let path = std::env::var("TASTY_TEST_NOTO_CJK_TTC").expect("TASTY_TEST_NOTO_CJK_TTC");
    let bytes: &'static [u8] =
        Box::leak(std::fs::read(&path).expect("Noto CJK").into_boxed_slice());
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lang");
    for (language, face) in [("ja", 0u32), ("zh-Hans", 2u32)] {
        let mut data = egui::FontData::from_static(bytes);
        data.index = face;
        let defs = with_cjk_slot(language, Some(data));
        let text = std::fs::read_to_string(format!("{root}/{language}.toml")).expect("catalog");
        let mut value: toml::Value = toml::from_str(&text).expect("catalog parses");
        if let Some(table) = value.as_table_mut() {
            table.remove("meta");
        }
        let mut strings = std::collections::HashMap::new();
        tasty_i18n::flatten_catalog_toml("", &value, &mut strings);
        let (mut total, mut with_range, mut missing, mut d2, mut mixed) = (0, 0, 0, 0, 0);
        for s in strings.values() {
            total += 1;
            let range: Vec<char> = s.chars().filter(|c| in_cjk_ranges(*c)).collect();
            if range.is_empty() {
                continue;
            }
            with_range += 1;
            for family in families() {
                let sources: std::collections::BTreeSet<Option<String>> =
                    range.iter().map(|c| source(&defs, &family, *c)).collect();
                missing += sources.iter().filter(|s| s.is_none()).count();
                d2 += sources
                    .iter()
                    .filter(|s| s.as_deref().is_some_and(|n| n.starts_with("d2coding")))
                    .count();
                if sources.iter().any(|s| s.as_deref() != Some(CJK_SLOT)) {
                    mixed += 1;
                }
            }
        }
        let counts = format!(
            "{language}: strings {total}, with range characters {with_range}, mixed {mixed}, \
             missing {missing}, d2coding {d2}"
        );
        assert!(with_range > 0, "{counts}");
        assert_eq!((mixed, missing, d2), (0, 0, 0), "{counts}");
    }
    assert!(CJK_RANGES.len() == 15);
}
