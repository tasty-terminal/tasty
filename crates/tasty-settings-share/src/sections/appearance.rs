use std::collections::BTreeMap;

use tasty_account_doc::sections::{
    Appearance, Font, FontOverride, FontScaleMode, TabIndicator, UiScale,
};
use tasty_settings::{ActiveTabIndicator, AppearanceSettings, FontSettings};

use super::choice;

pub(crate) fn to_doc(settings: &AppearanceSettings, repaired: &mut Vec<String>) -> Appearance {
    let AppearanceSettings {
        // `theme` 섹션.
        theme: _,
        theme_base: _,
        theme_overrides: _,
        theme_is_light: _,
        theme_file_surfaces: _,
        background_opacity,
        ligatures,
        ui_scale,
        active_tab_indicator,
        tab_width,
        tab_font_size,
        default_font,
        terminal_font,
        plugin_font_overrides,
        // 로드할 때 `plugin_font_overrides`로 옮겨지는 옛 값.
        markdown_font: _,
        explorer_font: _,
    } = settings;
    Appearance {
        background_opacity: *background_opacity,
        ligatures: *ligatures,
        ui_scale: choice(
            UiScale::from_name(ui_scale),
            UiScale::Medium,
            "appearance.ui_scale",
            repaired,
        ),
        active_tab_indicator: match active_tab_indicator {
            ActiveTabIndicator::Underline => TabIndicator::Underline,
            ActiveTabIndicator::Fill => TabIndicator::Fill,
            ActiveTabIndicator::Dot => TabIndicator::Dot,
        },
        tab_width: *tab_width,
        tab_font_size: *tab_font_size,
        default_font: font_to_doc(default_font, repaired),
        terminal_font: override_to_doc(terminal_font, "appearance.terminal_font", repaired),
        plugin_font_overrides: BTreeMap::from_iter(plugin_font_overrides)
            .into_iter()
            .map(|(kind, font)| {
                let path = format!("appearance.plugin_font_overrides.{kind}");
                (kind.clone(), override_to_doc(font, &path, repaired))
            })
            .collect(),
    }
}

fn font_to_doc(font: &FontSettings, repaired: &mut Vec<String>) -> Font {
    let FontSettings {
        font_family,
        font_size,
        // 이 기기의 파일 경로.
        custom_font_path: _,
        line_height,
        font_scale_mode,
    } = font;
    Font {
        font_family: font_family.clone(),
        font_size: *font_size,
        line_height: *line_height,
        font_scale_mode: choice(
            FontScaleMode::from_name(font_scale_mode),
            FontScaleMode::Auto,
            "appearance.default_font.font_scale_mode",
            repaired,
        ),
    }
}

fn override_to_doc(
    font: &tasty_settings::FontOverride,
    path: &str,
    repaired: &mut Vec<String>,
) -> FontOverride {
    let tasty_settings::FontOverride {
        font_family,
        font_size,
        // 이 기기의 파일 경로.
        custom_font_path: _,
        line_height,
        font_scale_mode,
    } = font;
    let mode = font_scale_mode.as_deref().and_then(|name| {
        let known = FontScaleMode::from_name(name);
        if known.is_none() {
            repaired.push(format!("{path}.font_scale_mode"));
        }
        known
    });
    FontOverride {
        font_family: font_family.clone(),
        font_size: *font_size,
        line_height: *line_height,
        font_scale_mode: mode,
    }
}

pub(crate) fn apply(section: Appearance, settings: &mut AppearanceSettings) {
    settings.background_opacity = section.background_opacity;
    settings.ligatures = section.ligatures;
    settings.ui_scale = section.ui_scale.as_str().to_owned();
    settings.active_tab_indicator = match section.active_tab_indicator {
        TabIndicator::Underline => ActiveTabIndicator::Underline,
        TabIndicator::Fill => ActiveTabIndicator::Fill,
        TabIndicator::Dot => ActiveTabIndicator::Dot,
    };
    settings.tab_width = section.tab_width;
    settings.tab_font_size = section.tab_font_size;
    let font = section.default_font;
    settings.default_font = FontSettings {
        font_family: font.font_family,
        font_size: font.font_size,
        custom_font_path: std::mem::take(&mut settings.default_font.custom_font_path),
        line_height: font.line_height,
        font_scale_mode: font.font_scale_mode.as_str().to_owned(),
    };
    settings.terminal_font = override_from_doc(
        section.terminal_font,
        settings.terminal_font.custom_font_path.take(),
    );
    // 글꼴 파일 경로는 내보내지 않는 값이라 이 기기의 것을 남긴다. 문서에 없는 종류도 경로가 있으면 남는다.
    let mut paths: BTreeMap<_, _> = settings
        .plugin_font_overrides
        .drain()
        .filter_map(|(kind, font)| font.custom_font_path.map(|path| (kind, path)))
        .collect();
    for (kind, font) in section.plugin_font_overrides {
        let path = paths.remove(&kind);
        settings
            .plugin_font_overrides
            .insert(kind, override_from_doc(font, path));
    }
    for (kind, path) in paths {
        settings
            .plugin_font_overrides
            .insert(kind, override_from_doc(FontOverride::default(), Some(path)));
    }
}

fn override_from_doc(
    font: FontOverride,
    custom_font_path: Option<String>,
) -> tasty_settings::FontOverride {
    tasty_settings::FontOverride {
        font_family: font.font_family,
        font_size: font.font_size,
        custom_font_path,
        line_height: font.line_height,
        font_scale_mode: font.font_scale_mode.map(|m| m.as_str().to_owned()),
    }
}
