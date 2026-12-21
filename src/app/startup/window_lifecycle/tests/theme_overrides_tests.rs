//! 앱을 켤 때는 저장된 테마의 파일을 다시 병합하고, 새 창은 이번 실행에서 마지막으로 제출한 설정의 색을 그대로 쓴다. 어느 쪽도
//! 테마를 바꾸는 것이 아니므로 사용자가 고친 색이 남아야 한다(`docs/design/systems/theme.md`). 전역 테마와 테마 목록
//! 캐시를 쓰므로 새 프로세스에서 혼자 돈다. 설정 창을 연 채 새 창을 여는 순서는 `unsaved_theme_tests`가 본다.

use super::{boot_apply_theme, normalize_window_settings};
use crate::settings::Settings;
use crate::test_support::{IsolatedHome, rerun_alone};
use crate::theme::{PartialSurfaceTheme, theme};
use tasty_utils::local_path::LocalPathExt as _;

/// 플러그인이 선언할 surface 종류. 테마 파일에는 없다.
const KIND: &str = "chart";

/// 테마 `id`를 쓰고 crust와 surface 두 종류의 바탕을 고친 설정을 저장한 뒤 읽은 값.
fn saved_with_own_colors(id: &str) -> Settings {
    let mut settings = Settings::default();
    let appearance = &mut settings.appearance;
    appearance.theme = id.to_string();
    let own = appearance.theme_base.red;
    appearance.theme_overrides.crust = Some(own);
    for kind in ["terminal", KIND] {
        appearance.theme_overrides.surface_themes.insert(
            kind.to_string(),
            PartialSurfaceTheme {
                focused_bg: Some(own),
                ..Default::default()
            },
        );
    }
    settings.save().expect("save the settings");
    let loaded = Settings::load();
    assert_eq!(
        loaded.appearance.theme_overrides, settings.appearance.theme_overrides,
        "the file must hold the edited colors"
    );
    loaded
}

/// 고친 색이 설정과 화면에 모두 있는지 본다.
fn assert_own_colors(settings: &Settings, before: &Settings, case: &str) {
    assert_eq!(
        settings.appearance.theme_overrides, before.appearance.theme_overrides,
        "{case}: settings"
    );
    let own = before.appearance.theme_overrides.crust.expect("edited");
    assert_eq!(theme().crust, own, "{case}: crust on screen");
    assert_eq!(
        theme().surface("terminal").focused_bg,
        own,
        "{case}: terminal background on screen"
    );
}

/// 앱을 다시 켜면 밖에서 고친 테마 파일의 색은 새로 읽고, 사용자가 고친 색은 그 위에 남는다. 플러그인이 뒤에 선언한
/// 기본색은 사용자가 고친 칸을 덮지 않는다.
#[test]
fn starting_the_app_keeps_the_users_own_colors() {
    if rerun_alone(
        module_path!(),
        "starting_the_app_keeps_the_users_own_colors",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let file = tasty_themes::themes_dir()
        .expect("home")
        .join_local("ocean.toml");
    std::fs::create_dir_all(file.parent().expect("dir")).expect("themes dir");
    std::fs::write(&file, "[palette]\nbase = \"#101010\"\n").expect("theme file");
    let mut before = saved_with_own_colors("ocean");
    assert_eq!(boot_apply_theme(&mut before.clone()), None);
    std::fs::write(&file, "[palette]\nbase = \"#303030\"\n").expect("edited theme file");

    let mut settings = before.clone();
    assert_eq!(boot_apply_theme(&mut settings), None);

    assert_eq!(settings.appearance.theme, "ocean");
    assert_eq!(settings.appearance.theme_base.base.to_hex(), "#303030");
    assert_own_colors(&settings, &before, "started");
    settings.save().expect("the start saves the settings");
    before = Settings::load();
    assert_own_colors(&settings, &before, "saved by the start");

    let (own, declared) = (
        settings.appearance.theme_base.red,
        settings.appearance.theme_base.green,
    );
    tasty_themes::add_plugin_surface_default(
        KIND,
        PartialSurfaceTheme {
            focused_bg: Some(declared),
            unfocused_bg: Some(declared),
            ..Default::default()
        },
    );
    assert_eq!(theme().surface(KIND).focused_bg, own);
    assert_eq!(theme().surface(KIND).unfocused_bg, declared);
}

/// 실행 중 새 창을 열어도 설정과 화면의 고친 색이 그대로다.
#[test]
fn opening_a_window_keeps_the_users_own_colors() {
    if rerun_alone(
        module_path!(),
        "opening_a_window_keeps_the_users_own_colors",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let before = saved_with_own_colors("mocha");

    let (settings, missing, _) = normalize_window_settings(before.clone(), true);

    assert_eq!(missing, None);
    assert_own_colors(&settings, &before, "new window");
}

/// 저장된 테마의 파일이 없으면 Mocha로 바뀐다. 테마가 바뀌는 것이므로 고친 색을 비운다.
#[test]
fn a_missing_theme_is_replaced_without_the_users_own_colors() {
    if rerun_alone(
        module_path!(),
        "a_missing_theme_is_replaced_without_the_users_own_colors",
    ) {
        return;
    }
    let _home = IsolatedHome::new();
    let before = saved_with_own_colors("ghost");
    let mut started = before.clone();
    assert_eq!(boot_apply_theme(&mut started), Some("ghost".to_string()));
    let (window, missing, changed) = normalize_window_settings(before, true);
    assert_eq!(missing, Some("ghost".to_string()));
    assert!(changed);
    for settings in [started, window] {
        assert_eq!(settings.appearance.theme, "mocha");
        assert!(settings.appearance.theme_overrides.is_empty());
    }
}
