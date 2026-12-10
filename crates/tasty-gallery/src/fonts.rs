//! 갤러리와 글자 폭 검사가 같은 폰트 구성을 사용하도록 설치 함수를 공유한다.

/// 본체와 같은 앱 글꼴 구성(`tasty_egui_theme::app_fonts`)을 갤러리의 실제 적용 언어로 설치한다.
/// 본체와 글꼴을 맞춰 너비 기반 말줄임을 비교한다. 설정을 읽지 않으므로 언어팩 폰트는 제외한다.
pub fn install(ctx: &egui::Context) {
    let built =
        tasty_egui_theme::app_fonts::app_font_definitions(crate::i18n::current_language(), None);
    if !built.has_cjk {
        tracing::warn!(
            "no system CJK font found; Korean/Japanese/Chinese labels will render as \u{25a1}"
        );
    }
    ctx.set_fonts(built.fonts);
}
