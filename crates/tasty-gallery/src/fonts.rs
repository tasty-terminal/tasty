//! 갤러리와 글자 폭 검사가 같은 폰트 구성을 사용하도록 설치 함수를 공유한다.

/// 갤러리 설명(제목, 사용 상황, 노트, 표, 묶음 이름)을 그리는 family. 디자인 정본에서 갤러리 설명은
/// `--tasty-font-prose`(시스템 sans)이고 표본만 앱 글꼴을 읽는다(tasty-page `vendor/README.md` Type).
/// 체인은 앱 Proportional 체인에서 D2Coding UI 면만 뺀 것이다(Ubuntu-Light, 이모지 두 면, 시스템 CJK).
/// ja·zh에서는 그 이모지 두 면이 정본 CJK 범위를 거르는 사본(`EMOJI_UI_FONT_KEYS`의 `-ui` 이름)이라,
/// 범위 글자는 이모지 면을 건너 시스템 CJK 글꼴이 그린다. 그 밖의 언어에서는 원래 이모지 면이다.
pub const PROSE_FAMILY: &str = "gallery-prose";

/// 설명을 그리는 family. 이 프레임의 글꼴에 prose family가 없으면(갤러리 글꼴을 설치하지 않은 컨텍스트)
/// Proportional이다. 등록하지 않은 이름 family는 epaint가 패닉한다.
pub fn prose_family(ctx: &egui::Context) -> egui::FontFamily {
    let prose = egui::FontFamily::Name(PROSE_FAMILY.into());
    if ctx.fonts_mut(|fonts| fonts.families().contains(&prose)) {
        prose
    } else {
        egui::FontFamily::Proportional
    }
}

/// 본체와 같은 앱 글꼴 구성(`tasty_egui_theme::app_fonts`)을 갤러리의 실제 적용 언어로 설치하고 설명용
/// prose family를 더한다. 본체와 글꼴을 맞춰 너비 기반 말줄임을 비교한다. 설정을 읽지 않으므로 언어팩
/// 폰트는 제외한다.
pub fn install(ctx: &egui::Context) {
    let built = font_build();
    if !built.has_cjk {
        tracing::warn!(
            "no system CJK font found; Korean/Japanese/Chinese labels will render as \u{25a1}"
        );
    }
    ctx.set_fonts(built.fonts);
}

/// [`install`]이 까는 구성. 언어는 번역이 실제로 읽은 언어다(라벨 글꼴과 같은 값).
pub fn font_build() -> tasty_egui_theme::app_fonts::AppFonts {
    let mut built =
        tasty_egui_theme::app_fonts::app_font_definitions(crate::i18n::current_language(), None);
    // 앱 Proportional 체인을 그대로 따르되 D2Coding UI 면만 뺀다. ja·zh의 범위 제외 이모지 사본은 남는다.
    let prose: Vec<String> = built.fonts.families[&egui::FontFamily::Proportional]
        .iter()
        .filter(|name| *name != tasty_egui_theme::app_fonts::D2CODING_UI_FONT_KEY)
        .cloned()
        .collect();
    built
        .fonts
        .families
        .insert(egui::FontFamily::Name(PROSE_FAMILY.into()), prose);
    built
}
