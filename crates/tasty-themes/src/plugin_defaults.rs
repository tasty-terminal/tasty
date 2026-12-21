//! Plugin 이 manifest 에 선언한 surface 기본 색상의 전역 저장소.
//!
//! 우선순위 (높음 → 낮음):
//! 1. 사용자 theme TOML 의 `[surfaces.<kind>]`
//! 2. plugin manifest 의 `[surface_kinds.default_colors]`
//! 3. `FALLBACK_SURFACE`
//!
//! 사용자가 명시한 필드는 플러그인 기본색보다 우선한다.

use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::AtomicBool;

use tasty_type_appearance::theme::{PartialSurfaceTheme, Theme};

/// plugin 이 hello 직후 등록한 default 색. kind → partial.
/// 같은 kind 로 두 번 호출되면 마지막 값으로 교체.
static PLUGIN_DEFAULTS: RwLock<BTreeMap<String, PartialSurfaceTheme>> =
    RwLock::new(BTreeMap::new());

/// 활성 파일이 명시한 값만 보존한다. 빠진 필드는 소유자 교체 때 다시 계산한다.
pub(crate) type UserFields = BTreeMap<String, PartialSurfaceTheme>;
#[derive(Clone)]
struct UserColors {
    /// 화면에 적용한 설정의 테마 파일에서 온 값.
    file: UserFields,
    overrides: UserFields,
}
static USER_DEFINED_KINDS: RwLock<UserColors> = RwLock::new(UserColors {
    file: BTreeMap::new(),
    overrides: BTreeMap::new(),
});

/// poison 뒤에도 사용자 정의 종류를 보존해 플러그인 색상이 덮어쓰지 않도록 한다.
/// 복구 시 최초 한 번 로그를 남긴다.
pub(crate) const DEFAULTS_WHAT: &str = "the plugin surface default store";
pub(crate) static DEFAULTS_POISON_REPORTED: AtomicBool = AtomicBool::new(false);

fn read_user_defined() -> UserColors {
    tasty_utils::poison::recover_read(
        USER_DEFINED_KINDS.read(),
        DEFAULTS_WHAT,
        &DEFAULTS_POISON_REPORTED,
    )
    .clone()
}

fn merge(theme: &mut Theme, kind: &str, manifest: &PartialSurfaceTheme, user: &UserColors) {
    if theme.apply_manifest_fields(kind, manifest) {
        return;
    }
    let mut colors = tasty_type_appearance::theme::SurfaceTheme::default();
    colors.apply_partial(manifest);
    if let Some(fields) = user.file.get(kind) {
        colors.apply_partial(fields);
    }
    if let Some(fields) = user.overrides.get(kind) {
        colors.apply_partial(fields);
    }
    theme.surface_themes.insert(kind.to_owned(), colors);
}

/// 한 번 수락한 선언은 모든 이전 필드를 교체한다. 빈 선언도 이전 값을 비운다.
pub fn add_plugin_surface_default(kind: &str, partial: PartialSurfaceTheme) {
    {
        let mut store = tasty_utils::poison::recover_write(
            PLUGIN_DEFAULTS.write(),
            DEFAULTS_WHAT,
            &DEFAULTS_POISON_REPORTED,
        );
        if partial.is_empty() && !store.contains_key(kind) {
            return;
        }
        store.insert(kind.to_owned(), partial.clone());
    }
    let user = read_user_defined();
    crate::global::mutate_theme(|theme| {
        merge(theme, kind, &partial, &user);
        theme.refit_inks();
    });
}

/// 화면에 설치하는 설정의 surface 색을 기록한다. 나중에 등록하는 플러그인 기본색도 이 기록과 합친다.
/// `file`이 `None`이면 테마 파일을 아직 병합하지 않은 설정이므로 기록한 파일 값을 남긴다.
pub(crate) fn record_installed(file: Option<&UserFields>, overrides: &UserFields) {
    let mut installed = tasty_utils::poison::recover_write(
        USER_DEFINED_KINDS.write(),
        DEFAULTS_WHAT,
        &DEFAULTS_POISON_REPORTED,
    );
    if let Some(file) = file {
        installed.file.clone_from(file);
    }
    installed.overrides.clone_from(overrides);
}

/// 전역 테마 설치 직전 파일과 manifest를 합친 뒤 파생 잉크를 다시 맞춘다.
pub fn apply_plugin_defaults_to(theme: &mut Theme) {
    let defaults = tasty_utils::poison::recover_read(
        PLUGIN_DEFAULTS.read(),
        DEFAULTS_WHAT,
        &DEFAULTS_POISON_REPORTED,
    );
    let user = read_user_defined();
    for (kind, partial) in defaults.iter() {
        merge(theme, kind, partial, &user);
    }
    if !defaults.is_empty() {
        theme.refit_inks();
    }
}

/// Shared only by tests that replace the active theme's process-wide kind set.
#[cfg(test)]
pub(crate) fn test_guard() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // reason: 테스트 fixture 의 합성 색상.
mod tests {
    use super::*;
    use crate::apply_context::ThemeApplyContext as _;
    use std::sync::MutexGuard;
    use tasty_type_appearance::color::HexColor;
    use tasty_type_appearance::theme::SurfaceTheme;

    /// 초기화 후 반환한 가드를 이름 있는 변수로 받아 검사 끝까지 유지해야 한다.
    pub(super) fn reset() -> MutexGuard<'static, ()> {
        let guard = test_guard();
        PLUGIN_DEFAULTS
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        record_user_fields(BTreeMap::new());
        guard
    }

    fn record_user_fields(file: UserFields) {
        record_installed(Some(&file), &BTreeMap::new());
    }

    fn red_partial() -> PartialSurfaceTheme {
        PartialSurfaceTheme {
            focused_bg: Some(HexColor::from_rgb(0xff, 0, 0)),
            focused_fg: Some(HexColor::from_rgb(0xff, 0xff, 0xff)),
            unfocused_bg: Some(HexColor::from_rgb(0x80, 0, 0)),
            unfocused_fg: Some(HexColor::from_rgb(0xcc, 0xcc, 0xcc)),
        }
    }

    fn green_partial() -> PartialSurfaceTheme {
        PartialSurfaceTheme {
            focused_bg: Some(HexColor::from_rgb(0, 0xff, 0)),
            focused_fg: Some(HexColor::from_rgb(0, 0, 0)),
            unfocused_bg: Some(HexColor::from_rgb(0, 0x80, 0)),
            unfocused_fg: Some(HexColor::from_rgb(0x33, 0x33, 0x33)),
        }
    }

    #[test]
    fn apply_to_theme_fills_unknown_kind() {
        let _guard = reset();
        let mut g = PLUGIN_DEFAULTS.write().unwrap_or_else(|p| p.into_inner());
        g.insert("foo".to_string(), red_partial());
        drop(g);

        let mut t = crate::mocha_fallback();
        apply_plugin_defaults_to(&mut t);

        let st = t.surface("foo");
        assert_eq!(st.focused_bg, HexColor::from_rgb(0xff, 0, 0));
    }

    #[test]
    fn apply_to_theme_skips_user_defined_kind() {
        let _guard = reset();
        let mut g = PLUGIN_DEFAULTS.write().unwrap_or_else(|p| p.into_inner());
        g.insert("foo".to_string(), red_partial());
        drop(g);

        record_user_fields(BTreeMap::from([("foo".to_string(), green_partial())]));

        let mut t = crate::mocha_fallback();
        t.surface_themes
            .insert("foo".to_string(), SurfaceTheme::default());
        apply_partial_to_user_seed(&mut t);

        apply_plugin_defaults_to(&mut t);

        let st = t.surface("foo");
        // 사용자 정의 색은 플러그인 기본색으로 덮어쓰지 않아야 한다.
        assert_eq!(st.focused_bg, HexColor::from_rgb(0, 0xff, 0));
    }

    #[test]
    fn partial_user_fields_survive_replacement_without_inheriting_old_manifest_fields() {
        let _guard = reset();
        let user = PartialSurfaceTheme {
            focused_bg: green_partial().focused_bg,
            ..Default::default()
        };
        record_user_fields(BTreeMap::from([("sample".to_owned(), user.clone())]));
        add_plugin_surface_default("sample", red_partial());
        let mut t = crate::mocha_fallback();
        apply_plugin_defaults_to(&mut t);
        let mut expected = SurfaceTheme::default();
        expected.apply_partial(&red_partial());
        expected.apply_partial(&user);
        assert_eq!(t.surface("sample"), &expected);
        add_plugin_surface_default("sample", PartialSurfaceTheme::default());
        apply_plugin_defaults_to(&mut t);
        let mut cleared = SurfaceTheme::default();
        cleared.apply_partial(&user);
        assert_eq!(t.surface("sample"), &cleared);
        assert_eq!(crate::global::theme().surface("sample"), &cleared);
    }

    #[test]
    fn runtime_changes_override_only_the_fields_being_edited() {
        let _guard = reset();
        let mut file = PartialSurfaceTheme {
            focused_fg: green_partial().focused_fg,
            ..Default::default()
        };
        record_user_fields(BTreeMap::from([("edit".into(), file.clone())]));
        record_installed(
            None,
            &BTreeMap::from([(
                "edit".into(),
                PartialSurfaceTheme {
                    focused_bg: green_partial().focused_bg,
                    ..Default::default()
                },
            )]),
        );
        add_plugin_surface_default("edit", red_partial());
        let mut expected = SurfaceTheme::default();
        expected.apply_partial(&red_partial());
        expected.apply_partial(&file);
        record_installed(None, &BTreeMap::new());
        let mut theme = crate::mocha_fallback();
        apply_plugin_defaults_to(&mut theme);
        assert_eq!(theme.surface("edit"), &expected);
        file.focused_bg = green_partial().focused_bg;
        expected.apply_partial(&file);
        assert_eq!(crate::global::theme().surface("edit"), &expected);
    }

    /// 설치한 설정이 든 파일 색을 쓰고, 파일을 병합하지 않은 설정은 앞서 설치한 파일 색을 남긴다.
    #[test]
    fn installing_settings_uses_the_file_colors_they_hold() {
        use crate::state::{install_global, tests::TestCtx};
        let _guard = reset();
        let shown = || crate::global::theme().surface("foo").focused_bg;
        let (red, green) = (red_partial().focused_bg, green_partial().focused_bg);
        add_plugin_surface_default("foo", red_partial());

        let mut ctx = TestCtx::mocha();
        ctx.set_theme_file_surfaces(BTreeMap::from([("foo".to_string(), green_partial())]));
        assert_eq!(Some(shown()), red, "not installed");
        install_global(&ctx);
        assert_eq!(Some(shown()), green);

        install_global(&TestCtx::mocha());
        assert_eq!(Some(shown()), green, "settings without a merged file");

        ctx.set_theme_file_surfaces(BTreeMap::new());
        install_global(&ctx);
        assert_eq!(Some(shown()), red, "a file without surface colors");
    }

    fn apply_partial_to_user_seed(t: &mut Theme) {
        if let Some(st) = t.surface_themes.get_mut("foo") {
            st.apply_partial(&green_partial());
        }
    }

    /// poison 복구가 보고되고 사용자 정의 종류의 우선순위도 유지되는지 확인한다.
    #[test]
    fn a_poisoned_default_store_keeps_the_user_priority_and_says_so() {
        let _guard = reset();
        record_user_fields(BTreeMap::from([("foo".to_string(), green_partial())]));
        add_plugin_surface_default("foo", red_partial());

        let panicked = std::thread::spawn(|| {
            let _held = USER_DEFINED_KINDS.write().expect("not poisoned yet");
            panic!("poison the user-defined kind set");
        })
        .join();
        assert!(panicked.is_err());
        assert!(
            USER_DEFINED_KINDS.read().is_err(),
            "the kind-set lock must be poisoned now"
        );

        let mut t = crate::mocha_fallback();
        t.surface_themes
            .insert("foo".to_string(), SurfaceTheme::default());
        apply_partial_to_user_seed(&mut t);
        apply_plugin_defaults_to(&mut t);

        assert_eq!(
            t.surface("foo").focused_bg,
            HexColor::from_rgb(0, 0xff, 0),
            "a poisoned kind set must not let the plugin default overwrite the user colour"
        );
        assert!(
            DEFAULTS_POISON_REPORTED.load(std::sync::atomic::Ordering::Relaxed),
            "the poison must have been reported once"
        );
    }
}

#[cfg(test)]
#[path = "plugin_defaults/tests/ink_refit_tests.rs"]
mod ink_refit_tests;
