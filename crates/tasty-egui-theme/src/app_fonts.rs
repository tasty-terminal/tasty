//! 앱 글꼴 구성. 본체 부팅, 본체의 종류별 글꼴 갱신, 갤러리가 같은 함수로 `FontDefinitions`를 만든다.
//!
//! 순서: egui 기본 구성 → Monospace 맨 앞에 번들 D2Coding → 시스템 CJK를 두 family 끝에 →
//! 언어팩 글꼴을 두 family 끝에. 경고는 결과를 받은 호출자가 낸다.

use std::path::Path;
use std::sync::Arc;

use crate::LocaleFontError;

/// Monospace 맨 앞에 두는 번들 D2Coding Regular의 이름.
pub const D2CODING_MONO_FONT_KEY: &str = "d2coding";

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

    let has_cjk = crate::install_system_cjk_fallback_for(&mut fonts, language);

    let locale_pack_error = locale_pack.and_then(|pack| {
        crate::install_locale_font_fallback(&mut fonts, pack.path, pack.face).err()
    });

    AppFonts {
        fonts,
        has_cjk,
        locale_pack_error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// family별 이름 목록 전체와 글꼴마다 이름·바이트·면 번호·tweak을 비교한다.
    fn assert_same(got: &egui::FontDefinitions, want: &egui::FontDefinitions, case: &str) {
        assert_eq!(got.families, want.families, "{case}");
        let names = |d: &egui::FontDefinitions| d.font_data.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(got), names(want), "{case}");
        for (name, data) in &want.font_data {
            let other = &got.font_data[name];
            assert_eq!(other.font.as_ref(), data.font.as_ref(), "{case} {name}");
            assert_eq!(other.index, data.index, "{case} {name}");
            assert_eq!(other.tweak, data.tweak, "{case} {name}");
        }
    }

    #[test]
    fn the_shared_build_is_the_one_the_entry_points_built_by_hand() {
        for language in ["en", "ko", "ja", "zh-Hans", "zh-Hant", "JA", ""] {
            let built = app_font_definitions(language, None);
            let (want, has_cjk) = hand_built(language, None);
            assert_same(&built.fonts, &want, language);
            assert_eq!(built.has_cjk, has_cjk, "{language}");
            assert!(built.locale_pack_error.is_none(), "{language}");
        }
    }

    #[test]
    fn a_locale_pack_goes_last_and_a_broken_one_leaves_the_build_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let valid = dir.path().join("valid.ttf");
        std::fs::write(&valid, tasty_font_assets::D2CODING_REGULAR_TTF).unwrap();
        let broken = dir.path().join("broken.ttf");
        std::fs::write(&broken, b"not a font").unwrap();

        let built = app_font_definitions(
            "ko",
            Some(LocalePackFont {
                path: &valid,
                face: 0,
            }),
        );
        assert!(built.locale_pack_error.is_none());
        assert_same(
            &built.fonts,
            &hand_built("ko", Some((&valid, 0))).0,
            "valid pack",
        );
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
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
        assert_same(&built.fonts, &hand_built("ko", None).0, "broken pack");
    }
}
