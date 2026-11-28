//! 맞춤 결과 기억. 맞춤은 입력(색 집합·밝기)의 순수 함수라, 같은 입력으로 Theme을 다시 만들면 재지 않고
//! 같은 결과를 쓴다. 다른 입력은 다시 잰다. 기억하는 결과 수에는 상한이 있다.
//!
//! 잰 횟수는 프로세스 전역이라 이 파일의 시험은 하나뿐이다(다른 시험이 같은 프로세스에서 Theme을 만들면
//! 횟수가 섞인다).
#![allow(clippy::disallowed_methods)] // reason: 서로 다른 입력을 만드는 시험 팔레트 색.

use tasty_themes::{MOCHA_TOML_TEXT, ThemeFile, mocha_fallback_colors};
use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::ink_fit::measured_count;
use tasty_type_appearance::theme::{Theme, ThemeColors};

fn mocha_colors() -> ThemeColors {
    let mut colors = mocha_fallback_colors();
    let file = ThemeFile::parse(MOCHA_TOML_TEXT).expect("theme toml");
    colors.apply_partial(&file.to_partial().0);
    colors
}

/// 성공 강조색만 회색 `level`로 바꾼 팔레트. 회색 #444444는 성공 글자를 옮기게 한다.
fn with_green(level: u8) -> ThemeColors {
    let mut c = mocha_colors();
    c.green = HexColor::from_rgb(level, level, level);
    c
}

/// 잰 횟수가 `f`를 부르는 동안 늘어난 양.
fn measured_by(f: impl FnOnce() -> Theme) -> (Theme, usize) {
    let before = measured_count();
    let th = f();
    (th, measured_count() - before)
}

/// 색 집합과 밝기는 그대로 두고 공개 overlay만 바꿔도 다시 잰다. 되돌리면 기억한 결과를 쓴다. `first`는
/// 같은 색·밝기로 처음 만든 Theme이다.
fn overlay_only_changes_refit(first: &Theme) {
    let mut th = Theme::with_colors(with_green(0x44), false);
    let (hover, active) = (th.hover_overlay, th.active_overlay);
    assert_ne!(hover, active);
    for change in [
        |t: &mut Theme| t.hover_overlay = t.active_overlay,
        |t: &mut Theme| t.active_overlay = t.hover_overlay,
    ] {
        change(&mut th);
        let before = measured_count();
        th.refit_inks();
        assert_eq!(measured_count() - before, 1);
        (th.hover_overlay, th.active_overlay) = (hover, active);
        let before = measured_count();
        th.refit_inks();
        assert_eq!(measured_count() - before, 0);
        assert_eq!(th.ink_fit_record(), first.ink_fit_record());
    }
}

#[test]
fn the_fit_is_remembered_by_its_input() {
    // 같은 입력 두 번: 처음만 잰다. 결과(기록과 공개 값)가 같다.
    let (first, n1) = measured_by(|| Theme::with_colors(with_green(0x44), false));
    let (second, n2) = measured_by(|| Theme::with_colors(with_green(0x44), false));
    assert_eq!((n1, n2), (1, 0));
    assert!(!first.ink_fit_record().is_empty());
    assert_eq!(first.ink_fit_record(), second.ink_fit_record());
    assert_eq!(first.accent_success_ink(), second.accent_success_ink());
    assert_ne!(
        first.accent_success_ink(),
        first.canonical_ink(tasty_type_appearance::ink_fit::InkTarget::AccentSuccessInk)
    );

    // 배율은 입력이 아니다.
    let (_, n) = measured_by(|| Theme::with_colors_and_zoom(with_green(0x44), false, 1.5));
    assert_eq!(n, 0);

    // 다른 색, 다른 밝기는 다시 잰다.
    let (other, n) = measured_by(|| Theme::with_colors(with_green(0x45), false));
    assert_eq!(n, 1);
    assert_ne!(other.ink_fit_record(), first.ink_fit_record());
    let (_, n) = measured_by(|| Theme::with_colors(with_green(0x44), true));
    assert_eq!(n, 1);

    // 밝기를 바꾸면 그 밝기의 입력으로 다시 맞춘다. 같은 밝기로 처음부터 만든 것과 같다.
    let mut flipped = Theme::with_colors(with_green(0x44), false);
    let before = measured_count();
    flipped.set_is_light(true);
    assert_eq!(measured_count() - before, 0);
    let light = Theme::with_colors(with_green(0x44), true);
    assert_eq!(flipped.ink_fit_record(), light.ink_fit_record());

    overlay_only_changes_refit(&first);

    // 상한: 다른 입력 네 개를 더 재면 처음 입력은 밀려나 다시 잰다. 다시 잰 결과도 같다.
    for level in 0x50..0x54 {
        let (_, n) = measured_by(|| Theme::with_colors(with_green(level), false));
        assert_eq!(n, 1, "{level:#x}");
    }
    let (again, n) = measured_by(|| Theme::with_colors(with_green(0x44), false));
    assert_eq!(n, 1);
    assert_eq!(again.ink_fit_record(), first.ink_fit_record());
    assert_eq!(again.accent_success_ink(), first.accent_success_ink());
}
