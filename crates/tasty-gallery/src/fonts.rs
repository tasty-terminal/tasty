//! 갤러리와 글자 폭 검사가 같은 폰트 구성을 사용하도록 설치 함수를 공유한다.

/// 갤러리 설명(제목, 사용 상황, 노트, 표, 묶음 이름)을 그리는 family. 디자인 정본에서 갤러리 설명은
/// `--tasty-font-prose`(시스템 sans)이고 표본만 앱 글꼴을 읽는다(tasty-page `vendor/README.md` Type).
/// 체인은 앱 Proportional 체인에서 D2Coding UI 면을 뺀 것, 곧 앱 글꼴이 D2Coding을 UI 면으로 쓰기 전의
/// Proportional 체인이다.
pub const PROSE_FAMILY: &str = "gallery-prose";

/// 설명을 그리는 family. 이 프레임의 글꼴에 prose family가 없으면(갤러리 글꼴을 설치하지 않은 컨텍스트)
/// Proportional이다. 등록하지 않은 이름 family는 epaint가 패닉한다.
pub fn prose_family(ctx: &egui::Context) -> egui::FontFamily {
    let prose = egui::FontFamily::Name(PROSE_FAMILY.into());
    if ctx.fonts(|fonts| fonts.families().contains(&prose)) {
        prose
    } else {
        egui::FontFamily::Proportional
    }
}

/// 본체와 같은 앱 글꼴 구성(`tasty_egui_theme::app_fonts`)을 갤러리의 실제 적용 언어로 설치하고 설명용
/// prose family를 더한다. 본체와 글꼴을 맞춰 너비 기반 말줄임을 비교한다. 설정을 읽지 않으므로 언어팩
/// 폰트는 제외한다.
pub fn install(ctx: &egui::Context) {
    let mut built =
        tasty_egui_theme::app_fonts::app_font_definitions(crate::i18n::current_language(), None);
    let prose: Vec<String> = built.fonts.families[&egui::FontFamily::Proportional]
        .iter()
        .filter(|name| *name != tasty_egui_theme::app_fonts::D2CODING_UI_FONT_KEY)
        .cloned()
        .collect();
    built
        .fonts
        .families
        .insert(egui::FontFamily::Name(PROSE_FAMILY.into()), prose);
    if !built.has_cjk {
        tracing::warn!(
            "no system CJK font found; Korean/Japanese/Chinese labels will render as \u{25a1}"
        );
    }
    ctx.set_fonts(built.fonts);
}
