//! 앱 글꼴 구성. 본체 부팅, 본체의 종류별 글꼴 갱신, 갤러리가 같은 함수로 `FontDefinitions`를 만든다.
//!
//! 순서: egui 기본 구성 → Monospace 맨 앞에 번들 D2Coding → Proportional 맨 앞에 D2Coding Regular, 굵은
//! family 맨 앞에 D2Coding Bold → 시스템 CJK를 끝에 → 언어팩 글꼴을 끝에. 굵은 family의 꼬리는
//! Proportional 체인의 첫 면 뒤와 같다. 경고는 결과를 받은 호출자가 낸다.
//!
//! D2Coding이 UI 면이고 뒤 면은 D2Coding에 없는 글자만 그린다는 것이 디자인 정본이다(tasty-page
//! `vendor/README.md` Type·Caveats "D2Coding is the UI face too").

use std::path::Path;
use std::sync::Arc;

use crate::LocaleFontError;

/// Monospace 맨 앞에 두는 번들 D2Coding Regular의 이름.
pub const D2CODING_MONO_FONT_KEY: &str = "d2coding";

/// Proportional 맨 앞에 두는 번들 D2Coding Regular의 이름. Monospace의 이름과 바이트는 같지만 tweak을 따로 가질
/// 수 있게 이름을 나눈다.
pub const D2CODING_UI_FONT_KEY: &str = "d2coding-ui";

/// 굵은 family 맨 앞에 두는 번들 D2Coding Bold의 이름.
pub const D2CODING_UI_BOLD_FONT_KEY: &str = "d2coding-ui-bold";

/// 정본 CJK 범위를 거르는 언어에서 Proportional·굵은 family의 이모지 면을 바꿔 넣는 이름(원본 이름, 새 이름).
/// 원본 이름은 Monospace도 쓰므로 같은 바이트·같은 tweak에 범위만 더한 면을 새 이름으로 등록한다. 새 이름은
/// epaint의 내장 이름 규칙(`ignore_character`)을 받지 않는데, 그 규칙이 이 두 면에 거는 글자(U+534D, U+5350,
/// Ｓ–Ｙ)는 모두 정본 범위라 범위로 빠지고, Ubuntu 전용 PUA 넷은 두 면에 없다.
pub const EMOJI_UI_FONT_KEYS: [(&str, &str); 2] = [
    ("NotoEmoji-Regular", "NotoEmoji-Regular-ui"),
    ("emoji-icon-font", "emoji-icon-font-ui"),
];

/// 디자인 굵기 600·700을 그리는 family의 이름.
pub const UI_BOLD_FAMILY: &str = "tasty-ui-bold";

/// 디자인 굵기 600·700을 그리는 family.
pub fn ui_bold_family() -> egui::FontFamily {
    egui::FontFamily::Name(UI_BOLD_FAMILY.into())
}

/// 디자인 굵기(`font-weight` 토큰 값)를 그리는 UI family. 정본은 tasty-page `vendor/README.md` Type과
/// `vendor/RULES.md` 8절 2번이다: 400·500은 D2Coding Regular(Proportional), 600·700은 D2Coding Bold(굵은 family).
/// 그 프레임의 글꼴에 굵은 family가 없으면(앱 글꼴을 설치하지 않은 컨텍스트, 글자를 이미 배치한 뒤 설치한 프레임)
/// Proportional이다.
/// 등록하지 않은 이름 family는 epaint가 패닉하므로 이 판정이 필요하다.
pub fn ui_family_for_weight(ctx: &egui::Context, weight: u16) -> egui::FontFamily {
    let bold = ui_bold_family();
    if weight >= tasty_design_tokens::generated::semantic::FONT_WEIGHT_SEMIBOLD
        && ctx.fonts_mut(|fonts| fonts.families().contains(&bold))
    {
        bold
    } else {
        egui::FontFamily::Proportional
    }
}

/// 언어팩 글꼴 파일과 그 안의 글꼴 번호.
#[derive(Debug, Clone, Copy)]
pub struct LocalePackFont<'a> {
    pub path: &'a Path,
    pub face: u32,
}

/// [`app_font_definitions`]의 결과.
pub struct AppFonts {
    pub fonts: egui::FontDefinitions,
    /// 시스템 CJK 글꼴을 하나라도 붙였는가.
    pub has_cjk: bool,
    /// 언어팩 글꼴을 붙이지 못한 이유. 이때 구성은 언어팩 없이 그대로다.
    pub locale_pack_error: Option<LocaleFontError>,
}

/// `language`(실제 적용 언어 코드)와 언어팩 글꼴로 앱 글꼴 구성을 만든다.
pub fn app_font_definitions(language: &str, locale_pack: Option<LocalePackFont<'_>>) -> AppFonts {
    let mut fonts = egui::FontDefinitions::default();

    fonts.font_data.insert(
        D2CODING_MONO_FONT_KEY.to_owned(),
        Arc::new(egui::FontData::from_static(
            tasty_font_assets::D2CODING_REGULAR_TTF,
        )),
    );
    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .insert(0, D2CODING_MONO_FONT_KEY.to_owned());

    fonts.font_data.insert(
        D2CODING_UI_FONT_KEY.to_owned(),
        Arc::new(egui::FontData::from_static(
            tasty_font_assets::D2CODING_REGULAR_TTF,
        )),
    );
    fonts.font_data.insert(
        D2CODING_UI_BOLD_FONT_KEY.to_owned(),
        Arc::new(egui::FontData::from_static(
            tasty_font_assets::D2CODING_BOLD_TTF,
        )),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, D2CODING_UI_FONT_KEY.to_owned());

    if crate::ui_language::reads_the_cjk_ui_rule(language) {
        skip_the_cjk_ranges_before_the_cjk_font(&mut fonts);
    }

    let has_cjk = crate::install_system_cjk_fallback_for(&mut fonts, language);

    let locale_pack_error = locale_pack.and_then(|pack| {
        crate::install_locale_font_fallback(&mut fonts, pack.path, pack.face).err()
    });

    // 굵은 family는 첫 면만 Bold이고 나머지는 Proportional과 같은 꼬리(기본 면, 시스템 CJK, 언어팩)다.
    let tail: Vec<String> = fonts.families[&egui::FontFamily::Proportional]
        .iter()
        .skip(1)
        .cloned()
        .collect();
    fonts.families.insert(
        ui_bold_family(),
        std::iter::once(D2CODING_UI_BOLD_FONT_KEY.to_owned())
            .chain(tail)
            .collect(),
    );

    AppFonts {
        fonts,
        has_cjk,
        locale_pack_error,
    }
}

/// ja·zh에서 Proportional 체인의 첫 시스템 CJK 면 앞에 오는 면이 정본 범위 글자를 그리지 않게 한다
/// (`vendor/RULES.md` 8절 "CJK ranges"). D2Coding UI 면 둘은 tweak에 범위를 더하고, 이모지 면 둘은 범위를 더한
/// 새 이름으로 바꾼다. Ubuntu-Light는 범위 글자가 없어 그대로 둔다(시험이 0개임을 단정한다). 굵은 family는
/// 나중에 이 Proportional 꼬리를 받는다. Monospace는 바꾸지 않는다.
fn skip_the_cjk_ranges_before_the_cjk_font(fonts: &mut egui::FontDefinitions) {
    for key in [D2CODING_UI_FONT_KEY, D2CODING_UI_BOLD_FONT_KEY] {
        if let Some(data) = fonts.font_data.get_mut(key) {
            Arc::make_mut(data).tweak.skip_chars = crate::ui_language::CJK_RANGES;
        }
    }
    for (original, renamed) in EMOJI_UI_FONT_KEYS {
        let Some(data) = fonts.font_data.get(original) else {
            continue;
        };
        let mut data = egui::FontData::clone(data);
        data.tweak.skip_chars = crate::ui_language::CJK_RANGES;
        fonts.font_data.insert(renamed.to_owned(), Arc::new(data));
        for name in fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .iter_mut()
            .filter(|name| *name == original)
        {
            *name = renamed.to_owned();
        }
    }
}

#[cfg(test)]
#[path = "app_fonts/tests/cjk_tests.rs"]
mod cjk_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    /// 공유 함수 전에 세 진입점이 손으로 만들던 구성. 이 함수와 같아야 C1이 동작을 바꾸지 않은 것이다.
    fn hand_built(language: &str, pack: Option<(&Path, u32)>) -> (egui::FontDefinitions, bool) {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "d2coding".to_owned(),
            Arc::new(egui::FontData::from_static(
                tasty_font_assets::D2CODING_REGULAR_TTF,
            )),
        );
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "d2coding".to_owned());
        let has_cjk = crate::install_system_cjk_fallback_for(&mut fonts, language);
        if let Some((path, face)) = pack {
            // 옛 진입점은 언어팩 글꼴 설치가 실패하면 경고만 남기고 나머지 구성으로 계속했다. 그 흉내라
            // 결과를 보지 않는다(실패해도 구성은 언어팩 없는 것과 같다).
            let _ignored = crate::install_locale_font_fallback(&mut fonts, path, face);
        }
        (fonts, has_cjk)
    }

    /// 이 함수가 더하는 이름. 나머지는 손으로 만들던 구성과 같아야 한다.
    const ADDED: [&str; 4] = [
        D2CODING_UI_FONT_KEY,
        D2CODING_UI_BOLD_FONT_KEY,
        EMOJI_UI_FONT_KEYS[0].1,
        EMOJI_UI_FONT_KEYS[1].1,
    ];

    /// 범위를 더한 이모지 면 이름을 원본 이름으로 읽는다.
    fn original_name(name: &str) -> &str {
        EMOJI_UI_FONT_KEYS
            .iter()
            .find(|(_, renamed)| *renamed == name)
            .map_or(name, |(original, _)| original)
    }

    /// `got`이 `want`에 [`ADDED`]와 굵은 family만 더했는지 본다: family별 이름 목록 전체(D2Coding UI 면을 빼고
    /// 이모지 새 이름을 원본 이름으로 읽은 것), 글꼴마다 이름·바이트·면 번호·tweak.
    fn assert_adds_only(got: &egui::FontDefinitions, want: &egui::FontDefinitions, case: &str) {
        for (family, names) in &want.families {
            let kept: Vec<&str> = got.families[family]
                .iter()
                .filter(|name| {
                    ![D2CODING_UI_FONT_KEY, D2CODING_UI_BOLD_FONT_KEY].contains(&name.as_str())
                })
                .map(|name| original_name(name))
                .collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            assert_eq!(kept, names, "{case} {family:?}");
        }

        let mut families: Vec<String> = got
            .families
            .keys()
            .filter(|family| **family != ui_bold_family())
            .map(|family| format!("{family:?}"))
            .collect();
        let mut wanted: Vec<String> = want.families.keys().map(|f| format!("{f:?}")).collect();
        families.sort();
        wanted.sort();
        assert_eq!(families, wanted, "{case}");
        let names = |d: &egui::FontDefinitions| {
            d.font_data
                .keys()
                .filter(|name| !ADDED.contains(&name.as_str()))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(names(got), names(want), "{case}");
        for (name, data) in &want.font_data {
            let other = &got.font_data[name];
            assert_eq!(
                other.font.as_ref().as_ref(),
                data.font.as_ref().as_ref(),
                "{case} {name}"
            );
            assert_eq!(other.index, data.index, "{case} {name}");
            assert_eq!(other.tweak, data.tweak, "{case} {name}");
        }
    }

    /// 디자인 정본의 체인: Proportional은 D2Coding Regular가 첫 면, 굵은 family는 D2Coding Bold가 첫 면이고
    /// 꼬리가 Proportional과 같다. Monospace 첫 면은 그대로다. ja·zh(`skips`)에서는 D2Coding UI 면 둘과
    /// Proportional의 이모지 면 둘이 정본 범위를 거르고, Monospace는 어느 언어에서도 거르지 않는다.
    fn assert_ui_faces(fonts: &egui::FontDefinitions, case: &str) {
        let skips = crate::ui_language::reads_the_cjk_ui_rule(case);
        let ranges: &[std::ops::RangeInclusive<char>] = if skips {
            crate::ui_language::CJK_RANGES
        } else {
            &[]
        };
        let proportional = &fonts.families[&egui::FontFamily::Proportional];
        let bold = &fonts.families[&ui_bold_family()];
        assert_eq!(proportional[0], D2CODING_UI_FONT_KEY, "{case}");
        assert_eq!(bold[0], D2CODING_UI_BOLD_FONT_KEY, "{case}");
        assert_eq!(bold[1..], proportional[1..], "{case}");
        assert_eq!(
            fonts.families[&egui::FontFamily::Monospace][0],
            D2CODING_MONO_FONT_KEY,
            "{case}"
        );
        let ui = &fonts.font_data[D2CODING_UI_FONT_KEY];
        assert_eq!(
            ui.font.as_ref().as_ref(),
            tasty_font_assets::D2CODING_REGULAR_TTF
        );
        let bold = &fonts.font_data[D2CODING_UI_BOLD_FONT_KEY];
        assert_eq!(
            bold.font.as_ref().as_ref(),
            tasty_font_assets::D2CODING_BOLD_TTF
        );
        for data in [ui, bold] {
            assert_eq!(data.index, 0, "{case}");
            let want = egui::FontTweak {
                skip_chars: ranges,
                ..Default::default()
            };
            assert_eq!(data.tweak, want, "{case}");
        }
        for (original, renamed) in EMOJI_UI_FONT_KEYS {
            assert_eq!(
                proportional.iter().any(|n| n == renamed),
                skips,
                "{case} {renamed}"
            );
            assert_eq!(
                proportional.iter().any(|n| n == original),
                !skips,
                "{case} {original}"
            );
            if skips {
                let base = &fonts.font_data[original];
                let ui = &fonts.font_data[renamed];
                assert_eq!(
                    ui.font.as_ref().as_ref(),
                    base.font.as_ref().as_ref(),
                    "{case} {renamed}"
                );
                let want = egui::FontTweak {
                    skip_chars: ranges,
                    ..base.tweak.clone()
                };
                assert_eq!(ui.tweak, want, "{case} {renamed}");
            }
        }
        for name in &fonts.families[&egui::FontFamily::Monospace] {
            assert!(
                fonts.font_data[name].tweak.skip_chars.is_empty(),
                "{case} mono {name}"
            );
        }
    }

    #[test]
    fn the_shared_build_is_the_one_the_entry_points_built_by_hand() {
        for language in [
            "en", "ko", "ja", "zh-Hans", "zh-Hant", "zh-CN", "ja_JP", "JA", "",
        ] {
            let built = app_font_definitions(language, None);
            let (want, has_cjk) = hand_built(language, None);
            assert_adds_only(&built.fonts, &want, language);
            assert_ui_faces(&built.fonts, language);
            assert_eq!(built.has_cjk, has_cjk, "{language}");
            assert!(built.locale_pack_error.is_none(), "{language}");
        }
    }

    /// 정본 굵기 네 값: 400·500은 Proportional, 600·700은 굵은 family. 설치하지 않은 컨텍스트는 Proportional이다.
    /// egui는 그 패스에 배치한 글자가 없으면 `set_fonts`를 바로 적용하고, 있으면 다음 패스에 적용한다.
    #[test]
    fn a_design_weight_picks_the_family_once_the_bold_family_is_installed() {
        use tasty_design_tokens::generated::semantic::{
            FONT_WEIGHT_BOLD, FONT_WEIGHT_MEDIUM, FONT_WEIGHT_NORMAL, FONT_WEIGHT_SEMIBOLD,
        };
        let weights = [
            (FONT_WEIGHT_NORMAL, false),
            (FONT_WEIGHT_MEDIUM, false),
            (FONT_WEIGHT_SEMIBOLD, true),
            (FONT_WEIGHT_BOLD, true),
        ];
        let read = |ctx: &egui::Context| -> Vec<egui::FontFamily> {
            let mut got = Vec::new();
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                got = weights
                    .iter()
                    .map(|(w, _)| ui_family_for_weight(ctx, *w))
                    .collect();
            })
            .textures_delta
            .clear();
            got
        };
        let proportional = vec![egui::FontFamily::Proportional; weights.len()];

        let plain = crate::new_context();
        assert_eq!(read(&plain), proportional);
        assert_eq!(read(&plain), proportional);

        let want: Vec<egui::FontFamily> = weights
            .iter()
            .map(|(_, bold)| {
                if *bold {
                    ui_bold_family()
                } else {
                    egui::FontFamily::Proportional
                }
            })
            .collect();
        for text_first in [false, true] {
            let ctx = crate::new_context();
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                if text_first {
                    ctx.fonts_mut(|f| {
                        f.layout_no_wrap("a".into(), Default::default(), egui::Color32::WHITE)
                    });
                }
                ctx.set_fonts(app_font_definitions("en", None).fonts);
                let first: Vec<_> = weights
                    .iter()
                    .map(|(w, _)| ui_family_for_weight(ctx, *w))
                    .collect();
                let installed = if text_first { &proportional } else { &want };
                assert_eq!(&first, installed, "text laid out first: {text_first}");
            })
            .textures_delta
            .clear();
            assert_eq!(read(&ctx), want);
        }
    }

    #[test]
    fn a_locale_pack_goes_last_and_a_broken_one_leaves_the_build_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let valid = dir.path().join_local("valid.ttf");
        std::fs::write(&valid, tasty_font_assets::D2CODING_REGULAR_TTF).unwrap();
        let broken = dir.path().join_local("broken.ttf");
        std::fs::write(&broken, b"not a font").unwrap();

        let built = app_font_definitions(
            "ko",
            Some(LocalePackFont {
                path: &valid,
                face: 0,
            }),
        );
        assert!(built.locale_pack_error.is_none());
        assert_adds_only(
            &built.fonts,
            &hand_built("ko", Some((&valid, 0))).0,
            "valid pack",
        );
        assert_ui_faces(&built.fonts, "valid pack");
        for family in [
            egui::FontFamily::Proportional,
            egui::FontFamily::Monospace,
            ui_bold_family(),
        ] {
            assert_eq!(
                built.fonts.families[&family].last().map(String::as_str),
                Some("locale_pack")
            );
        }

        let built = app_font_definitions(
            "ko",
            Some(LocalePackFont {
                path: &broken,
                face: 0,
            }),
        );
        assert!(built.locale_pack_error.is_some());
        assert_adds_only(&built.fonts, &hand_built("ko", None).0, "broken pack");
    }
}
