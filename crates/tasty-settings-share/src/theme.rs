//! 테마 섹션: 화면에 보이는 색, 내용이 같은 테마 찾기, 새 테마 파일의 내용.

use std::collections::{BTreeMap, BTreeSet};

use tasty_account_doc::sections::{Color, SurfaceColors, Theme, ThemeColors};
use tasty_settings::AppearanceSettings;
use tasty_themes::{
    BUILTIN_LATTE_ID, BUILTIN_MOCHA_ID, LATTE_TOML_TEXT, MOCHA_TOML_TEXT, PartialColors,
    PartialSurfaceTheme, SurfaceTheme, ThemeEntry, ThemeFile, new_id,
};
use tasty_type_appearance::color::HexColor;

use crate::Source;

/// 호스트가 직접 그리는 화면 종류. 플러그인의 기본색이 없어 테마가 정하지 않으면 앞서 쓰던 색이 보인다.
const TERMINAL: &str = "terminal";

/// 가져오기가 만들 테마 파일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTheme {
    /// 테마 id. 파일 이름은 `<id>.toml`이다.
    pub id: String,
    pub toml: String,
}

/// 가져오기가 고르는 테마.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedTheme {
    pub id: String,
    /// 사용자에게 보이는 이름.
    pub label: String,
    /// 이 기기에서 고친 색이 지워진다.
    pub clears_edited_colors: bool,
}

/// 새 테마 파일을 만들 수 없다. 테마 폴더에 남은 이름이 없는 때다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThemeRefused;

/// 문서와 앱에서 이름이 같은 필수 색 46개로 `$then!`을 부른다.
macro_rules! required_colors {
    ($then:ident) => {
        $then! {
            crust mantle base surface0 surface1 surface2 overlay0 overlay1 overlay2
            text subtext1 subtext0 placeholder
            blue green red yellow peach mauve teal sky lavender flamingo pink maroon rosewater
            selection_bg vi_cursor_bg search_match_bg search_match_active_bg
            ansi_black ansi_red ansi_green ansi_yellow
            ansi_blue ansi_magenta ansi_cyan ansi_white
            ansi_bright_black ansi_bright_red ansi_bright_green ansi_bright_yellow
            ansi_bright_blue ansi_bright_magenta ansi_bright_cyan ansi_bright_white
        }
    };
}

macro_rules! color_conversions {
    ($($name:ident)*) => {
        fn full_colors(colors: &tasty_themes::ThemeColors) -> ThemeColors {
            ThemeColors {
                $($name: color(colors.$name),)*
                search_match_active_fg: colors.search_match_active_fg.map(color),
            }
        }

        /// 필수 색이 하나라도 없으면 `None`이다.
        fn complete_colors(colors: &PartialColors) -> Option<ThemeColors> {
            Some(ThemeColors {
                $($name: color(colors.$name?),)*
                search_match_active_fg: colors.search_match_active_fg.map(color),
            })
        }

        fn partial_colors(theme: &Theme) -> PartialColors {
            PartialColors {
                $($name: Some(hex(theme.colors.$name)),)*
                search_match_active_fg: theme.colors.search_match_active_fg.map(hex),
                surface_themes: theme.surfaces.iter()
                    .map(|(kind, colors)| (kind.clone(), partial_surface(colors)))
                    .collect(),
            }
        }

        /// 두 테마에서 다른 색의 이름.
        fn changed_colors(a: &ThemeColors, b: &ThemeColors) -> Vec<&'static str> {
            let mut out = Vec::new();
            $(if a.$name != b.$name {
                out.push(stringify!($name));
            })*
            if a.search_match_active_fg != b.search_match_active_fg {
                out.push("search_match_active_fg");
            }
            out
        }
    };
}

required_colors!(color_conversions);

fn color(color: HexColor) -> Color {
    let HexColor { r, g, b, a } = color;
    Color { r, g, b, a }
}

fn hex(color: Color) -> HexColor {
    let Color { r, g, b, a } = color;
    HexColor { r, g, b, a }
}

fn surface(colors: &SurfaceTheme) -> SurfaceColors {
    SurfaceColors {
        focused_bg: color(colors.focused_bg),
        focused_fg: color(colors.focused_fg),
        unfocused_bg: color(colors.unfocused_bg),
        unfocused_fg: color(colors.unfocused_fg),
    }
}

fn complete_surface(colors: &PartialSurfaceTheme) -> Option<SurfaceColors> {
    Some(SurfaceColors {
        focused_bg: color(colors.focused_bg?),
        focused_fg: color(colors.focused_fg?),
        unfocused_bg: color(colors.unfocused_bg?),
        unfocused_fg: color(colors.unfocused_fg?),
    })
}

fn partial_surface(colors: &SurfaceColors) -> PartialSurfaceTheme {
    PartialSurfaceTheme {
        focused_bg: Some(hex(colors.focused_bg)),
        focused_fg: Some(hex(colors.focused_fg)),
        unfocused_bg: Some(hex(colors.unfocused_bg)),
        unfocused_fg: Some(hex(colors.unfocused_fg)),
    }
}

/// 지금 화면의 색. 테마 파일의 색에 사용자가 고친 색을 얹는다.
///
/// 화면 종류는 테마 파일과 사용자가 정한 것과 터미널만 담는다. 나머지는 플러그인의 기본색이다.
pub(crate) fn to_doc(source: &Source<'_>) -> Theme {
    let appearance = &with_theme_file(&source.settings.appearance, source.themes);
    visible(appearance, label_of(&appearance.theme, source.themes))
}

/// 테마의 이름. 이름이 없는 테마는 id다.
fn label_of(id: &str, themes: &[ThemeEntry]) -> String {
    themes
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.label.clone())
        .or_else(|| embedded(id).and_then(|file| file.label))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| id.to_owned())
}

/// 테마 파일을 아직 합치지 않은 설정(화면 없이 실행한 앱)에 파일의 색을 합친다. 화면이 있는 앱이 기동할 때 하는
/// 일과 같아서, 같은 설정은 어느 쪽에서 내보내도 같은 색이 된다.
fn with_theme_file(appearance: &AppearanceSettings, themes: &[ThemeEntry]) -> AppearanceSettings {
    let mut out = appearance.clone();
    if out.theme_file_surfaces.is_some() {
        return out;
    }
    let listed = themes.iter().find(|entry| entry.id == out.theme);
    let Some(file) = listed
        .map(|entry| entry.file.clone())
        .or_else(|| embedded(&out.theme))
    else {
        return out;
    };
    let (colors, is_light) = file.to_partial();
    out.theme_base.apply_partial(&colors);
    out.theme_is_light = is_light.unwrap_or(out.theme_is_light);
    out.theme_file_surfaces = Some(colors.surface_themes);
    out
}

fn visible(appearance: &AppearanceSettings, label: String) -> Theme {
    let mut colors = appearance.theme_base.clone();
    colors.apply_partial(&appearance.theme_overrides);
    let shown = tasty_themes::resolve(appearance).surface_themes;
    let overridden = appearance.theme_overrides.surface_themes.keys();
    let kinds: BTreeSet<&str> = match &appearance.theme_file_surfaces {
        Some(file) => file
            .keys()
            .chain(overridden)
            .map(String::as_str)
            .chain([TERMINAL])
            .collect(),
        // 합칠 테마 파일도 없으면 저장된 화면 색을 모두 담는다.
        None => shown.keys().map(String::as_str).collect(),
    };
    Theme {
        label,
        is_light: appearance.theme_is_light,
        colors: full_colors(&colors),
        surfaces: kinds
            .into_iter()
            .map(|kind| {
                let colors = shown.get(kind).cloned().unwrap_or_default();
                (kind.to_owned(), surface(&colors))
            })
            .collect(),
    }
}

/// 가져온 테마를 고르고, 고른 테마와 새로 만들 파일을 돌려준다. 같은 테마가 있으면 새 파일은 없다. `files`는 테마 폴더에 있는 파일의 id다.
pub(crate) fn apply(
    theme: &Theme,
    themes: &[ThemeEntry],
    files: &BTreeSet<String>,
    appearance: &mut AppearanceSettings,
) -> Result<(SelectedTheme, Option<NewTheme>), ThemeRefused> {
    let colors = partial_colors(theme);
    let existing = same_theme(theme, themes);
    let (id, new) = match existing {
        Some(id) => (id, None),
        None => {
            let taken: BTreeSet<String> = files.iter().map(|id| id.to_lowercase()).collect();
            let id = new_id::from_label(&theme.label, |id| taken.contains(&id.to_lowercase()))
                .ok_or(ThemeRefused)?;
            let file = ThemeFile::from_partial(&theme.label, theme.is_light, &colors);
            let new = NewTheme {
                id: id.clone(),
                toml: file.to_toml().map_err(|_| ThemeRefused)?,
            };
            (id, Some(new))
        }
    };
    let selected = SelectedTheme {
        label: match &new {
            Some(_) => theme.label.clone(),
            None => label_of(&id, themes),
        },
        id: id.clone(),
        clears_edited_colors: !appearance.theme_overrides.is_empty(),
    };
    appearance.theme = id;
    appearance.theme_base.apply_partial(&colors);
    // 문서에 없으면 앞 테마의 값을 남기지 않고 화면이 도출하게 한다.
    appearance.theme_base.search_match_active_fg = colors.search_match_active_fg;
    appearance.theme_is_light = theme.is_light;
    appearance.theme_file_surfaces = Some(colors.surface_themes);
    appearance.theme_overrides.clear();
    Ok((selected, new))
}

/// `theme`과 내용이 같은 테마. 빠진 색은 앞 테마의 색이 남으므로 색이 다 있는 테마만 견준다. 화면 종류는 어느 것도
/// 필수가 아니어서, 문서에 없는 종류가 테마에도 없어야 같다. 고른 뒤 다른 테마로 바뀌는 id는 고르지 않는다.
fn same_theme(theme: &Theme, themes: &[ThemeEntry]) -> Option<String> {
    let listed = themes
        .iter()
        .filter(|entry| new_id::is_selectable(&entry.id))
        .filter_map(|entry| Some((entry.id.as_str(), complete(&entry.file)?)));
    let builtin = [BUILTIN_MOCHA_ID, BUILTIN_LATTE_ID]
        .into_iter()
        .filter(|id| !themes.iter().any(|entry| entry.id == *id))
        .filter_map(|id| Some((id, complete(&embedded(id)?)?)));
    listed
        .chain(builtin)
        .find(|(_, candidate)| candidate.same_content(theme))
        .map(|(id, _)| id.to_owned())
}

/// 파일이 없을 때 쓰는 내장 테마.
fn embedded(id: &str) -> Option<ThemeFile> {
    let text = match id {
        BUILTIN_MOCHA_ID => MOCHA_TOML_TEXT,
        BUILTIN_LATTE_ID => LATTE_TOML_TEXT,
        _ => return None,
    };
    ThemeFile::parse(text).ok()
}

fn complete(file: &ThemeFile) -> Option<Theme> {
    let (colors, is_light) = file.to_partial();
    let surfaces = colors
        .surface_themes
        .iter()
        .map(|(kind, colors)| Some((kind.clone(), complete_surface(colors)?)))
        .collect::<Option<BTreeMap<_, _>>>()?;
    Some(Theme {
        label: String::new(),
        is_light: is_light?,
        colors: complete_colors(&colors)?,
        surfaces,
    })
}

/// 가져오기로 화면에서 달라지는 것.
pub(crate) fn changes(
    before: &AppearanceSettings,
    after: &AppearanceSettings,
    themes: &[ThemeEntry],
) -> Vec<String> {
    let before = &with_theme_file(before, themes);
    let [a, b] = [before, after].map(|appearance| visible(appearance, String::new()));
    let mut out = Vec::new();
    if before.theme != after.theme {
        out.push("theme.id".to_owned());
    }
    if a.is_light != b.is_light {
        out.push("theme.is_light".to_owned());
    }
    let colors = changed_colors(&a.colors, &b.colors).into_iter();
    out.extend(colors.map(|name| format!("theme.colors.{name}")));
    let kinds: BTreeSet<_> = a.surfaces.keys().chain(b.surfaces.keys()).collect();
    out.extend(
        kinds
            .into_iter()
            .filter(|kind| a.surfaces.get(*kind) != b.surfaces.get(*kind))
            .map(|kind| format!("theme.surfaces.{kind}")),
    );
    out
}
