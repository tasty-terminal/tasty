//! plugin 기본 surface 색이 들어오는 두 경로 뒤에 파생 잉크 대비를 다시 맞추는지 본다.
//! 두 경로 모두 같은 색으로 새로 만든 Theme과 맞춤 기록 전체가 같아야 한다.

use super::tests::reset;
use super::*;
use crate::global::{set_theme, theme};
use crate::state::tests::TestCtx;
use crate::state::{ThemeRuntime, install_global_with_runtime};
use crate::{mocha_fallback, mocha_fallback_colors};
use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::ink_fit::{InkFitEntry, InkFitOutcome};
use tasty_type_appearance::theme::Theme;

/// 터미널 focused 배경으로 넣는 plugin 기본색(Mocha `text`).
const FOCUSED_BG: &str = "#cdd6f4";
/// 위 바탕에서 맞춘 `accent_data_strong`. 정본 #94e2d5를 black 쪽으로 43% 옮긴 값이다.
const DATA_STRONG: &str = "#548179";
/// 바뀐 뒤 전체 기록: 맞춤 1 + 맞춤 실패 16.
const RECORDS: usize = 17;

fn focused_bg() -> HexColor {
    HexColor::from_hex(FOCUSED_BG).expect("hex")
}

fn terminal_default() -> PartialSurfaceTheme {
    PartialSurfaceTheme {
        focused_bg: Some(focused_bg()),
        ..PartialSurfaceTheme::default()
    }
}

/// 같은 색 집합을 생성자에 직접 넘겨 만든 비교용 Theme.
fn fresh() -> Theme {
    let mut colors = mocha_fallback_colors();
    colors
        .surface_themes
        .get_mut("terminal")
        .expect("mocha terminal surface")
        .focused_bg = focused_bg();
    Theme::with_colors(colors, false)
}

fn fitted(record: &[InkFitEntry]) -> usize {
    record
        .iter()
        .filter(|e| matches!(e.outcome, InkFitOutcome::Fitted { .. }))
        .count()
}

/// 전역 Theme이 새로 만든 Theme과 같은 맞춤 결과인지 본다.
fn assert_refitted(path: &str) {
    let (global, fresh) = (theme().clone(), fresh());
    assert_eq!(
        global.surface("terminal").focused_bg,
        focused_bg(),
        "{path}"
    );
    assert_eq!(global.ink_fit_record(), fresh.ink_fit_record(), "{path}");
    assert_eq!(global.ink_fit_record().len(), RECORDS, "{path}");
    assert_eq!(fitted(global.ink_fit_record()), 1, "{path}");
    assert_eq!(global.accent_data_strong().to_hex(), DATA_STRONG, "{path}");
}

/// (a) 등록 때 전역 Theme에 바로 합치는 경로.
#[test]
fn a_registered_surface_default_refits_the_global_theme() {
    let _guard = reset();
    let before = theme().clone();
    set_theme(mocha_fallback());
    assert_eq!(fitted(theme().ink_fit_record()), 0);
    add_plugin_surface_default("terminal", terminal_default());
    assert_refitted("add_plugin_surface_default");
    PLUGIN_DEFAULTS
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
    set_theme(before);
}

/// (b) 전역 Theme을 설치할 때 저장된 기본색을 합치는 경로.
#[test]
fn installing_a_theme_refits_after_the_stored_defaults() {
    let _guard = reset();
    let before = theme().clone();
    PLUGIN_DEFAULTS
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .insert("terminal".to_string(), terminal_default());
    install_global_with_runtime(&TestCtx::mocha(), ThemeRuntime::default());
    assert_refitted("install_global_with_runtime");
    PLUGIN_DEFAULTS
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
    set_theme(before);
}
