//! 설정 창의 초안에서 마법사를 열고 닫은 뒤 초안의 테마와 사용자가 고친 색을 확인한다.

use super::setup_auth_tests::Window;
use super::*;
use tasty_settings::AppearanceSettings;

const MOCHA: &str = tasty_themes::BUILTIN_MOCHA_ID;
const LATTE: &str = tasty_themes::BUILTIN_LATTE_ID;

/// 초안의 테마를 바꾸고 파란색을 고친 뒤의 외관 설정. 고친 색은 두 테마의 파란색과 다르다.
fn edited(theme: &str) -> AppearanceSettings {
    let mut appearance = Settings::default().appearance;
    tasty_themes::apply_theme(&mut appearance, theme);
    appearance.theme_overrides.blue = Some(appearance.theme_base.red);
    appearance
}

/// 저장된 외관 설정이 `saved`이고 저장하지 않은 초안이 `draft`인 설정 창.
fn window(saved: AppearanceSettings, draft: AppearanceSettings) -> Window {
    let mut window = Window::open();
    window.settings.appearance = saved;
    window.pass(Vec::new());
    window.state.draft.as_mut().expect("draft").appearance = draft;
    window
}

/// 마법사에서 `picked`를 고르고(없으면 그대로 두고) 완료해 저장될 외관 설정을 돌려준다.
fn finish(window: &mut Window, picked: Option<&str>) -> AppearanceSettings {
    window.open_wizard();
    let setup = window.state.setup.as_mut().expect("wizard");
    setup.finish_for_test(picked);
    let (_, closed) = window.draw(Vec::new());
    assert_eq!(closed, Some(true));
    assert!(window.state.setup.is_none());
    window.settings.appearance.clone()
}

fn plain(theme: &str) -> AppearanceSettings {
    AppearanceSettings {
        theme_overrides: Default::default(),
        ..edited(theme)
    }
}

#[test]
fn finishing_with_the_drafts_theme_keeps_its_unsaved_colors() {
    let draft = edited(LATTE);
    for saved in [plain(MOCHA), plain(LATTE)] {
        let done = finish(&mut window(saved, draft.clone()), None);
        assert_eq!(done.theme, LATTE);
        assert!(done.theme_is_light);
        assert_eq!(done.theme_base.base, draft.theme_base.base);
        assert_eq!(done.theme_overrides, draft.theme_overrides);
    }
}

#[test]
fn finishing_with_the_saved_theme_drops_the_colors_edited_on_another_theme() {
    let done = finish(&mut window(plain(MOCHA), edited(LATTE)), Some(MOCHA));
    let mocha = plain(MOCHA);
    assert_eq!(done.theme, MOCHA);
    assert!(!done.theme_is_light);
    assert_eq!(done.theme_base.base, mocha.theme_base.base);
    assert_eq!(done.theme_overrides, mocha.theme_overrides);
}

#[test]
fn finishing_with_another_theme_takes_its_colors() {
    let done = finish(&mut window(edited(MOCHA), edited(MOCHA)), Some(LATTE));
    let latte = plain(LATTE);
    assert_eq!(done.theme, LATTE);
    assert!(done.theme_is_light);
    assert_eq!(done.theme_base.base, latte.theme_base.base);
    assert_eq!(done.theme_overrides, latte.theme_overrides);
}

#[test]
fn cancelling_keeps_the_draft_and_the_saved_theme() {
    let draft = edited(LATTE);
    let mut window = window(plain(MOCHA), draft.clone());
    window.open_wizard();
    window
        .state
        .setup
        .as_mut()
        .expect("wizard")
        .pick_theme_for_test(MOCHA);
    window.cancel_wizard();
    let kept = &window.state.draft.as_ref().expect("draft").appearance;
    assert_eq!(kept.theme, LATTE);
    assert_eq!(kept.theme_base.base, draft.theme_base.base);
    assert_eq!(kept.theme_overrides, draft.theme_overrides);
    assert_eq!(window.settings.appearance.theme, MOCHA);
}
