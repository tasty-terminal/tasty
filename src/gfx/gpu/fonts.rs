use crate::font::D2CODING_FAMILY;

use super::GpuState;

impl GpuState {
    /// 기본 UI 글꼴, D2Coding 고정폭 글꼴과 시스템 CJK fallback을 등록한다.
    /// 테스트도 이 함수를 사용해 실제 앱과 같은 폰트의 폭을 잰다.
    pub(crate) fn setup_egui_fonts(ctx: &egui::Context) {
        let built = app_fonts();
        if !built.has_cjk {
            tracing::warn!(
                "no system CJK font found; UI may show □ for non-Latin/Hangul text outside D2Coding ({D2CODING_FAMILY})"
            );
        }
        ctx.set_fonts(built.fonts);
    }
}

/// 부팅이 환경에 넣은 실제 적용 언어(`TASTY_LOCALE`)와 언어팩 글꼴로 앱 글꼴 구성을 만든다.
/// 언어팩 글꼴은 설치 전에 파일을 다시 검증하고, 실패하면 경고하고 언어팩 없이 둔다.
pub(crate) fn app_fonts() -> tasty_egui_theme::app_fonts::AppFonts {
    let language = std::env::var(crate::boot::locale::LOCALE_ENV).unwrap_or_default();
    let path = crate::boot::locale::font_env_path();
    let pack = path
        .as_deref()
        .map(|path| tasty_egui_theme::app_fonts::LocalePackFont {
            path,
            face: tasty_egui_theme::locale_font_face_from_env(),
        });
    let built = tasty_egui_theme::app_fonts::app_font_definitions(&language, pack);
    if let (Some(path), Some(e)) = (&path, &built.locale_pack_error) {
        tracing::warn!(
            "locale font at {} could not be installed: {e}",
            path.display()
        );
    }
    built
}
