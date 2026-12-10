//! 갤러리는 번역을 초기화한 실제 적용 언어로 글꼴을 설치하고(정본 CJK 범위를 거를지) 라벨 글꼴을 고른다. 요청값(`TASTY_LOCALE`)과
//! 실제 적용 언어가 다른 경우(팩이 없는 `JA`는 영어로 내려간다)에 두 쪽이 같은 언어를 쓰는지 본다.
//! 언어는 프로세스마다 한 번 정해지므로 값마다 이 시험 파일을 새 프로세스로 다시 실행한다.

const WANT: &str = "GALLERY_LABEL_LANGUAGE_PROBE_WANT";

#[test]
fn the_gallery_labels_follow_the_language_it_loaded() {
    if let Ok(want) = std::env::var(WANT) {
        let (language, ui_sans) = want.split_once(':').expect("probe value");
        assert_eq!(tasty_gallery::i18n::current_language(), language);
        let family = tasty_ui_widgets::label_font_family();
        let expected = if ui_sans == "1" {
            egui::FontFamily::Name(egui::epaint::text::MONO_LINE_SANS_FAMILY.into())
        } else {
            egui::FontFamily::Monospace
        };
        assert_eq!(family, expected);
        // 글꼴 설치도 같은 언어다: 범위를 거르는 언어에서만 D2Coding UI 면이 정본 범위를 거른다.
        let fonts = tasty_gallery::fonts::font_build().fonts;
        let skips = &fonts.font_data[tasty_egui_theme::app_fonts::D2CODING_UI_FONT_KEY]
            .tweak
            .skip_chars;
        assert_eq!(!skips.is_empty(), ui_sans == "1");
        return;
    }
    let exe = std::env::current_exe().expect("test binary path");
    // 사용자 언어팩을 읽지 않도록 빈 홈 폴더를 쓴다.
    let home = tempfile::tempdir().expect("probe home");
    for (requested, want) in [
        ("JA", "en:0"),
        ("ja", "ja:1"),
        ("zh-Hans", "zh-Hans:1"),
        ("ko", "ko:0"),
    ] {
        let out = std::process::Command::new(&exe)
            .args([
                "--exact",
                "the_gallery_labels_follow_the_language_it_loaded",
            ])
            .env(WANT, want)
            .env("TASTY_LOCALE", requested)
            .env("TASTY_HOME", home.path())
            .output()
            .expect("run the test binary again");
        assert!(
            out.status.success(),
            "TASTY_LOCALE={requested}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
