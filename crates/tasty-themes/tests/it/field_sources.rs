//! 출처는 같은 RGBA라도 명시 여부에 따라 달라지며 설정과 전송을 거쳐도 보존된다.
use tasty_themes::{ThemeFile, mocha_fallback_colors};
use tasty_type_appearance::{
    color::HexColor,
    theme::{PartialColors, PartialSurfaceTheme, Theme, ThemeColors},
};

fn color(s: &str) -> HexColor {
    HexColor::from_hex(s).unwrap()
}

fn apply(colors: &mut ThemeColors, file: &str) {
    colors.apply_partial(&ThemeFile::parse(file).unwrap().to_partial().0);
}

#[test]
fn a_missing_search_ink_is_derived_but_a_transparent_override_is_explicit() {
    let mut base = mocha_fallback_colors().as_seed();
    apply(
        &mut base,
        "[palette]\nbase='#000000'\ntext='#ffffff'\n[terminal]\nsearch_match_active_bg='#000000'",
    );
    let theme = Theme::with_colors(base.clone(), false);
    assert_eq!(theme.search_match_active_fg, color("#ffffff"));
    let mut changed = base.clone();
    changed.apply_partial(&PartialColors {
        search_match_active_fg: Some(color("#12345600")),
        ..Default::default()
    });
    let sent = Theme::with_colors(changed, false).to_colors();
    let recovered: ThemeColors =
        serde_json::from_value(serde_json::to_value(sent).unwrap()).unwrap();
    assert_eq!(
        Theme::with_colors(recovered, false).active_match_ink(),
        color("#12345600")
    );
    assert_eq!(base.resolved_search_match_active_fg(), color("#ffffff"));
}

#[test]
fn explicit_fields_survive_partial_files_and_toml_while_missing_inks_follow_the_palette() {
    let mut colors = mocha_fallback_colors().as_seed();
    apply(
        &mut colors,
        "[surfaces.terminal]\nunfocused_fg='#000000'\n[terminal]\nsearch_match_active_fg='#220000'",
    );
    apply(
        &mut colors,
        "[palette]\ntext='#112233'\nsubtext0='#000000'\n[surfaces.terminal]\nunfocused_bg='#000000'",
    );
    let raw = toml::to_string(&colors).unwrap();
    let theme = Theme::with_colors(toml::from_str(&raw).unwrap(), false);
    assert_eq!(theme.surface("terminal").unfocused_fg, color("#000000"));
    assert_eq!(
        theme.surface_themes["markdown"].focused_fg,
        color("#112233")
    );
    assert_eq!(
        theme.surface_themes["markdown"].unfocused_fg,
        color("#000000")
    );
    assert_eq!(theme.active_match_ink(), color("#220000"));
    let mut unset = mocha_fallback_colors().as_seed();
    apply(
        &mut unset,
        "[palette]\nsubtext0='#000000'\n[surfaces.terminal]\nunfocused_bg='#000000'",
    );
    let theme = Theme::with_colors(unset, false);
    assert_ne!(theme.surface("terminal").unfocused_fg, color("#000000"));
    assert_eq!(
        theme.surface_themes["terminal"].unfocused_fg,
        color("#000000")
    );
}

#[test]
fn only_missing_surface_fields_are_supplied_by_the_manifest() {
    let mut colors = mocha_fallback_colors().as_seed();
    apply(
        &mut colors,
        "[palette]\ntext='#123456'\n[surfaces.markdown]\nfocused_bg='#443322'",
    );
    let mut theme = Theme::with_colors(colors, false);
    let manifest = PartialSurfaceTheme {
        focused_fg: Some(color("#123456")),
        focused_bg: Some(color("#654321")),
        ..Default::default()
    };
    assert!(theme.apply_manifest_fields("markdown", &manifest));
    theme.refit_inks();
    let mut sent = theme.to_colors();
    apply(&mut sent, "[palette]\ntext='#557799'");
    let mut restored = Theme::with_colors(sent, false);
    assert_eq!(
        restored.surface_themes["markdown"].focused_fg,
        color("#123456")
    );
    assert_eq!(restored.surface("markdown").focused_bg, color("#443322"));
    restored.apply_manifest_fields("markdown", &PartialSurfaceTheme::default());
    restored.refit_inks();
    assert_eq!(
        restored.surface_themes["markdown"].focused_fg,
        color("#557799")
    );
}

#[test]
fn aliases_share_fitted_inks_and_manifest_values_survive_a_brightness_change() {
    let mut colors = mocha_fallback_colors().as_seed();
    apply(
        &mut colors,
        "[palette]\nsubtext0='#000000'\nsubtext1='#102030'\n[surfaces.terminal]\nunfocused_bg='#000000'",
    );
    let mut theme = Theme::with_colors(colors, false);
    assert_eq!(theme.surface("terminal").unfocused_fg, theme.text_muted());
    assert_eq!(theme.surface("terminal").focused_fg, theme.text_primary());
    theme.apply_manifest_fields(
        "markdown",
        &PartialSurfaceTheme {
            unfocused_fg: Some(color("#320065")),
            ..Default::default()
        },
    );
    theme.set_is_light(true);
    assert_eq!(
        theme.surface_themes["terminal"].unfocused_fg,
        color("#102030")
    );
    let restored = Theme::with_colors(theme.to_colors(), true);
    assert_eq!(restored.surface("markdown").unfocused_fg, color("#320065"));
    assert_eq!(theme.surface("terminal"), restored.surface("terminal"));
}

#[test]
fn a_fitted_indicator_does_not_recolor_button_backgrounds() {
    let mut colors = mocha_fallback_colors().as_seed();
    colors.blue = colors.base;
    let theme = Theme::with_colors(colors.clone(), false);
    assert_ne!(theme.tab_indicator(), colors.blue);
    assert_eq!(theme.button_primary_bg(), colors.blue);
    assert_eq!(theme.tab_indicator(), theme.notification_item_info_glyph());
    let original = colors.blue;
    colors.apply_partial(&PartialColors {
        blue: Some(original),
        ..Default::default()
    });
    let given = Theme::with_colors(colors, false);
    assert_eq!(given.tab_indicator(), original);
    assert_eq!(given.button_primary_bg(), original);
}
