//! 기본 색과 사용자 변경분을 병합하고 테마 선택에 맞춰 설정을 갱신한다.

use crate::apply_context::ThemeApplyContext;
use crate::fallback::mocha_fallback_colors;
use crate::file::ThemeFile;
use crate::global::set_theme;
use crate::plugin_defaults::UserFields;
use crate::scan::{ThemeEntry, scan_themes};
use crate::store::{BUILTIN_LATTE_ID, BUILTIN_MOCHA_ID};
use tasty_type_appearance::theme::Theme;

/// 테마 색 파일과 별도로 설정에서 전달해야 하는 UI 배율·모션 설정.
/// 새 Theme를 설치할 때 이 값들도 함께 전달한다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeRuntime {
    /// host UI zoom 배율 (`appearance.ui_scale_factor()`).
    pub ui_zoom: f32,
    /// 접근성 "모션 감소"(`accessibility.reduced_motion`).
    pub reduced_motion: bool,
}

impl Default for ThemeRuntime {
    /// 설정을 모르는 문맥(테스트·부팅 이전)의 값 — 배율 1.0, 모션 감소 꺼짐.
    fn default() -> Self {
        Self {
            ui_zoom: 1.0,
            reduced_motion: false,
        }
    }
}

/// 두 레이어를 합쳐 실제 적용될 `Theme` 인스턴스를 만든다.
/// `theme_base` 위에 `theme_overrides` 의 `Some` 필드만 덮어쓴 결과.
pub fn resolve<C: ThemeApplyContext + ?Sized>(ctx: &C) -> Theme {
    resolve_with_runtime(ctx, ThemeRuntime::default())
}

/// `resolve()` 의 일반화 — 설정에서 오는 런타임 값([`ThemeRuntime`])을 반영한다.
pub fn resolve_with_runtime<C: ThemeApplyContext + ?Sized>(ctx: &C, rt: ThemeRuntime) -> Theme {
    let mut colors = ctx.theme_base().clone();
    colors.apply_partial(ctx.theme_overrides());
    let mut t = Theme::with_colors_and_zoom(colors, ctx.theme_is_light(), rt.ui_zoom);
    t.reduced_motion = rt.reduced_motion;
    t
}

/// 병합한 테마와 플러그인 기본 색을 전역에 설치한다. 사용자 정의 종류는 유지한다.
pub fn install_global<C: ThemeApplyContext + ?Sized>(ctx: &C) {
    install_global_with_runtime(ctx, ThemeRuntime::default())
}

/// 런타임 설정을 반영해 전역 테마를 설치한다.
pub fn install_global_with_runtime<C: ThemeApplyContext + ?Sized>(ctx: &C, rt: ThemeRuntime) {
    let mut t = resolve_with_runtime(ctx, rt);
    crate::plugin_defaults::record_overrides(&ctx.theme_overrides().surface_themes);
    crate::plugin_defaults::apply_plugin_defaults_to(&mut t);
    set_theme(t);
}

/// 캐시에서 테마를 찾아 기본 색에 병합하고 사용자 변경분을 비운다.
/// 기본 테마의 파일이 없으면 같은 테마의 내장 색을 쓴다. 그 밖의 없는 ID는 Mocha로 대체한다.
/// ID와 파일에 명시된 밝기 모드도 갱신한다. 전역 테마 설치는 별도로 호출해야 한다.
pub fn apply_theme<C: ThemeApplyContext + ?Sized>(ctx: &mut C, id: &str) {
    let entries = scan_themes();
    let resolved_id = apply_inner(
        ctx,
        id,
        /* allow_mocha_recursion */ true,
        &entries,
        crate::plugin_defaults::record_user_fields,
    );
    ctx.set_theme_id(&resolved_id);
    ctx.theme_overrides_mut().clear();
}

/// `ctx`가 이미 쓰는 테마를 다시 적용한다. 테마 파일의 색은 새로 병합하고, 테마를 바꾸는 것이 아니므로 사용자
/// 변경분은 남긴다. 그 테마가 없어 다른 테마로 대체되면 [`apply_theme`]처럼 비운다.
pub fn reapply_theme<C: ThemeApplyContext + ?Sized>(ctx: &mut C) {
    let id = ctx.theme_id().to_owned();
    let overrides = ctx.theme_overrides().clone();
    apply_theme(ctx, &id);
    if ctx.theme_id() == id {
        *ctx.theme_overrides_mut() = overrides;
    }
}

/// `apply_theme`과 같은 병합을 `ctx`에만 한다. 전역에 기록하는 사용자 정의 종류는 바꾸지 않으므로 고르기 전에
/// 그 테마로 그려 볼 때 쓴다.
pub fn preview_theme<C: ThemeApplyContext + ?Sized>(ctx: &mut C, id: &str) {
    let resolved_id =
        crate::scan::with_themes(|entries| apply_inner(ctx, id, true, entries, |_| {}));
    ctx.set_theme_id(&resolved_id);
    ctx.theme_overrides_mut().clear();
}

fn apply_inner<C: ThemeApplyContext + ?Sized>(
    ctx: &mut C,
    id: &str,
    allow_recursion: bool,
    entries: &[ThemeEntry],
    record_user_fields: fn(UserFields),
) -> String {
    if let Some(entry) = entries.iter().find(|e| e.id == id) {
        let (partial, is_light) = entry.file.to_partial();
        record_user_fields(entry.file.surfaces.clone());
        ctx.theme_base_mut().apply_partial(&partial);
        if let Some(l) = is_light {
            ctx.set_theme_is_light(l);
        }
        return id.to_string();
    }

    if matches!(id, BUILTIN_MOCHA_ID | BUILTIN_LATTE_ID) {
        // Runtime fallback is pure: preserve the file and use embedded colors immediately.
        let text = if id == BUILTIN_LATTE_ID {
            crate::LATTE_TOML_TEXT
        } else {
            crate::MOCHA_TOML_TEXT
        };
        let const_file = ThemeFile::parse(text).expect("embedded theme must be valid TOML");
        record_user_fields(const_file.surfaces.clone());
        let (partial, is_light) = const_file.to_partial();
        // 현재 기본 색을 내장 전체 색상으로 먼저 초기화한다.
        *ctx.theme_base_mut() = mocha_fallback_colors();
        ctx.theme_base_mut().apply_partial(&partial);
        if let Some(l) = is_light {
            ctx.set_theme_is_light(l);
        } else {
            ctx.set_theme_is_light(false);
        }
        return id.to_owned();
    }

    tracing::warn!("theme '{id}' not found; falling back to mocha");
    if allow_recursion {
        return apply_inner(ctx, BUILTIN_MOCHA_ID, false, entries, record_user_fields);
    }
    BUILTIN_MOCHA_ID.to_string()
}

#[cfg(test)]
// 테스트 더미 색 생성 — 정상 운영 경로 아님.
#[allow(clippy::disallowed_methods)]
pub(crate) mod tests {
    use super::*;
    use tasty_type_appearance::color::HexColor;
    use tasty_type_appearance::theme::{PartialColors, ThemeColors};

    /// 테스트용 ctx — `AppearanceSettings` 의 핵심 필드만 흉내낸다.
    pub(crate) struct TestCtx {
        id: String,
        base: ThemeColors,
        overrides: PartialColors,
        is_light: bool,
    }

    impl TestCtx {
        pub(crate) fn mocha() -> Self {
            Self {
                id: "mocha".to_string(),
                base: mocha_fallback_colors(),
                overrides: PartialColors::default(),
                is_light: false,
            }
        }
    }

    impl ThemeApplyContext for TestCtx {
        fn theme_id(&self) -> &str {
            &self.id
        }
        fn set_theme_id(&mut self, id: &str) {
            self.id = id.to_string();
        }
        fn theme_base(&self) -> &ThemeColors {
            &self.base
        }
        fn theme_base_mut(&mut self) -> &mut ThemeColors {
            &mut self.base
        }
        fn theme_overrides(&self) -> &PartialColors {
            &self.overrides
        }
        fn theme_overrides_mut(&mut self) -> &mut PartialColors {
            &mut self.overrides
        }
        fn theme_is_light(&self) -> bool {
            self.is_light
        }
        fn set_theme_is_light(&mut self, v: bool) {
            self.is_light = v;
        }
    }

    #[test]
    fn an_empty_catalog_uses_embedded_mocha_without_a_file_repair() {
        let _guard = crate::plugin_defaults::test_guard();
        let mut ctx = TestCtx::mocha();
        ctx.is_light = true;
        assert_eq!(
            apply_inner(&mut ctx, "missing", true, &[], |_| {}),
            BUILTIN_MOCHA_ID
        );
        assert_eq!(ctx.base, mocha_fallback_colors());
        assert!(!ctx.is_light);
    }

    #[test]
    fn light_stays_light_without_a_latte_file() {
        let _guard = crate::plugin_defaults::test_guard();
        let mut ctx = TestCtx::mocha();
        assert_eq!(
            apply_inner(&mut ctx, BUILTIN_LATTE_ID, true, &[], |_| {}),
            BUILTIN_LATTE_ID
        );
        assert!(ctx.is_light);
        let mut colors = mocha_fallback_colors();
        colors.apply_partial(
            &ThemeFile::parse(crate::LATTE_TOML_TEXT)
                .unwrap()
                .to_partial()
                .0,
        );
        assert_eq!(ctx.base, colors);
    }

    /// 다시 적용하면 기본 색만 되돌아오고, 테마를 바꾸거나 없는 테마가 대체되면 사용자 변경분을 비운다.
    #[test]
    fn only_reapplying_the_same_theme_keeps_the_overrides() {
        let _guard = crate::plugin_defaults::test_guard();
        let own = HexColor::from_rgb(0, 0xff, 0);
        let edited = |id: &str| {
            let mut ctx = TestCtx::mocha();
            ctx.id = id.to_string();
            ctx.base.base = own;
            ctx.overrides.blue = Some(own);
            ctx
        };

        let mut same = edited(BUILTIN_MOCHA_ID);
        reapply_theme(&mut same);
        assert_eq!(same.id, BUILTIN_MOCHA_ID);
        assert_ne!(same.base.base, own);
        assert_eq!(same.overrides.blue, Some(own));

        let mut switched = edited(BUILTIN_MOCHA_ID);
        apply_theme(&mut switched, BUILTIN_LATTE_ID);
        assert!(switched.overrides.is_empty());

        let mut missing = edited("no-such-theme");
        reapply_theme(&mut missing);
        assert_eq!(missing.id, BUILTIN_MOCHA_ID);
        assert!(missing.overrides.is_empty());
    }

    /// 설정에서 전달한 모션 감소 값이 Theme에 반영되는지 확인한다.
    #[test]
    fn runtime_values_reach_the_resolved_theme() {
        let ctx = TestCtx::mocha();
        let t = resolve_with_runtime(
            &ctx,
            ThemeRuntime {
                ui_zoom: 1.0,
                reduced_motion: true,
            },
        );
        assert!(t.reduced_motion);
        assert!(!resolve(&ctx).reduced_motion);
    }

    #[test]
    fn resolve_overlays_overrides_on_base() {
        let mut ctx = TestCtx::mocha();
        ctx.overrides.blue = Some(HexColor::from_rgb(0, 0xff, 0));
        let t = resolve(&ctx);
        assert_eq!(t.blue, HexColor::from_rgb(0, 0xff, 0));
        assert_eq!(t.crust, mocha_fallback_colors().crust);
        assert!(!t.is_light);
    }

    #[test]
    fn resolve_respects_is_light() {
        let mut ctx = TestCtx::mocha();
        ctx.is_light = true;
        let t = resolve(&ctx);
        assert!(t.is_light);
        assert_eq!(t.hover_overlay.premultiplied_bytes()[0], 0);
    }

    // apply_theme의 전역 스캔 캐시는 이 단위 검사에서 실제 디스크와 격리하지 않는다.
}
