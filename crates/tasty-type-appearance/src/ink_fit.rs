//! 파생 잉크의 최소 대비 맞춤.
//!
//! 사용자 색에서 band 분기나 color-mix로 만든 잉크가 page가 허용한 바탕 칸에서 등급에 못 미치면,
//! 정본 값을 band 극(다크는 white, 라이트는 black)으로 가장 적게 섞어 모든 칸이 등급을 넘게 한다.
//! 그 극으로 안 되면 반대 극을 찾고, 둘 다 안 되면 정본 값을 둔다.
//!
//! 대비는 page 측정과 같은 8비트 산술로 잰다. 반투명 층은 sRGB source-over로 합성하고 채널마다
//! 반올림한다. 소수 알파 층(state overlay·tint·scrim 등)은 토큰이 주는 알파 그대로와 n/255로 반올림한
//! 알파 두 가지로 합성하고, 칸은 두 바탕 모두에서 등급을 넘어야 통과다(page `RULES.md` measure.alpha).
//! egui의 premultiplied 경로나 터미널의 f32 합성과 바이트까지 같다고 약속하지 않는다.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::color::{HexColor, PremulColor};
pub use crate::generated_ink_grounds::InkTarget;
use crate::generated_ink_grounds::{GROUNDS, MEASUREMENTS};
use crate::state_ink::{BLACK, CSS_TRANSPARENT, SEARCH_MATCH_ACTIVE_SELECTED_LATTE_PERCENT, WHITE};
use crate::theme::{
    PRESET_SPLIT_ZONE_FILL_PERCENT, TINT_FILL_ALPHA, Theme, ThemeColors, whole_percent,
};

/// 섞는 극.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pole {
    /// `primitive.color-white`
    White,
    /// `primitive.color-black`
    Black,
}

impl Pole {
    const fn color(self) -> HexColor {
        match self {
            Pole::White => WHITE,
            Pole::Black => BLACK,
        }
    }

    const fn opposite(self) -> Self {
        match self {
            Pole::White => Pole::Black,
            Pole::Black => Pole::White,
        }
    }

    /// band 극. 다크는 white, 라이트는 black 쪽으로 대비를 늘린다.
    pub(crate) const fn for_band(is_light: bool) -> Self {
        if is_light { Pole::Black } else { Pole::White }
    }
}

/// 합성 알파의 단위 분모. 알파 바이트(n/255)와 토큰 알파(알파 바이트 × 정수 퍼센트)를 모두 이 분모의
/// 정수로 나타내 합성을 유리수로 정확히 계산한다.
const ALPHA_UNIT: u32 = 255 * 100;

/// 알파 바이트 `n`(n/255)을 [`ALPHA_UNIT`] 단위로 바꾼다.
const fn byte_alpha(n: u8) -> u32 {
    n as u32 * 100
}

/// `top`을 불투명 `ground` 위에 sRGB source-over로 합성한다. 채널마다 반올림(.5는 올림)한다.
pub(crate) fn over(top: HexColor, ground: HexColor) -> HexColor {
    over_alpha(top, byte_alpha(top.a()), ground)
}

/// `top`의 채널을 알파 `a`([`ALPHA_UNIT`] 단위, 0..=`ALPHA_UNIT`)로 불투명 `ground` 위에 합성한다.
/// `top`의 알파 바이트는 보지 않는다. 정수로 계산해 정확히 반 단계인 채널은 올린다(page measure.composite).
#[allow(clippy::disallowed_methods)] // reason: 대비 판정용 합성 결과. 그리는 색이 아니다.
fn over_alpha(top: HexColor, a: u32, ground: HexColor) -> HexColor {
    let a = a.min(ALPHA_UNIT);
    let ch = |t: u8, g: u8| {
        let sum = u32::from(t) * a + u32::from(g) * (ALPHA_UNIT - a);
        u8::try_from((2 * sum + ALPHA_UNIT) / (2 * ALPHA_UNIT)).unwrap_or(u8::MAX)
    };
    HexColor::from_rgb(
        ch(top.r(), ground.r()),
        ch(top.g(), ground.g()),
        ch(top.b(), ground.b()),
    )
}

fn luminance(c: HexColor) -> f64 {
    let lin = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG 2 대비. 반투명 잉크는 불투명 바탕 위에 합성한 뒤 잰다.
pub(crate) fn contrast(ink: HexColor, ground: HexColor) -> f64 {
    let ink = if ink.a() < u8::MAX {
        over(ink, ground)
    } else {
        ink
    };
    let (a, b) = (luminance(ink), luminance(ground));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// 대비가 그 칸의 등급 이상인지.
pub(crate) fn passes(ratio: f64, grade: f64) -> bool {
    ratio >= grade
}

/// 모든 칸이 각자의 등급 이상인지. 칸은 (불투명 바탕, 등급)이다.
pub(crate) fn fits(ink: HexColor, cells: &[(HexColor, f64)]) -> bool {
    cells
        .iter()
        .all(|&(g, grade)| passes(contrast(ink, g), grade))
}

/// 극 쪽으로 `t`%만큼 옮긴 후보. `t`는 1..=100이다. sRGB 채널만 극의 채널과 `t`%로 섞어 8비트로
/// 반올림(.5는 올림)하고 알파는 `v`의 것을 그대로 둔다(page `RULES.md` §11 R1 1단계). 불투명 잉크에서는
/// `color-mix(in srgb, v (100 − t)%, 극)`과 같다.
#[allow(clippy::disallowed_methods)] // reason: 대비 판정용 후보 색. 정본 값을 극 쪽으로 옮긴 결과다.
pub(crate) fn toward(v: HexColor, t: u8, pole: Pole) -> HexColor {
    let (keep, step) = (u32::from(100 - t), u32::from(t));
    let p = u32::from(pole.color().r());
    let ch = |c: u8| {
        let mixed = (2 * (u32::from(c) * keep + p * step) + 100) / 200;
        u8::try_from(mixed).unwrap_or(u8::MAX)
    };
    HexColor::from_rgba(ch(v.r()), ch(v.g()), ch(v.b()), v.a())
}

/// 맞춘 결과: 값, 옮긴 비율, 극.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fit {
    pub value: HexColor,
    pub t: u8,
    pub pole: Pole,
}

/// 정본 `v`가 모든 칸을 통과하지 못할 때 가장 작은 `t`를 찾는다. band 극을 먼저, 그다음 반대 극을 본다.
/// 어느 극으로도 안 되면 `None`이다.
pub(crate) fn search(v: HexColor, cells: &[(HexColor, f64)], is_light: bool) -> Option<Fit> {
    let first = Pole::for_band(is_light);
    [first, first.opposite()].into_iter().find_map(|pole| {
        (1..=100u8).find_map(|t| {
            let value = toward(v, t, pole);
            fits(value, cells).then_some(Fit { value, t, pole })
        })
    })
}

/// 대상 접근자를 정본 함수와 공개 접근자로 나눈다. 공개 접근자는 맞춘 값이 있으면 그 값,
/// 없으면 정본 함수의 값을 돌려준다. 맞춤 계산은 정본 함수만 부른다.
macro_rules! fitted_inks {
    ($($name:ident => $canonical:ident, $target:ident;)*) => {
        impl $crate::theme::Theme {
            $(
                #[doc = concat!(
                    "`Theme::", stringify!($canonical), "`의 값을 page 등급에 맞춘 값. ",
                    "맞출 필요가 없거나 맞출 수 없으면 정본 값이다."
                )]
                #[inline]
                pub fn $name(&self) -> $crate::color::HexColor {
                    self.fitted_ink($crate::ink_fit::InkTarget::$target)
                        .unwrap_or_else(|| self.$canonical())
                }
            )*
        }
    };
}
pub(crate) use fitted_inks;

/// 칸 표가 바탕 층이나 보호 칸 잉크를 읽는 함수.
pub type Read = fn(&Theme) -> HexColor;

/// 소수 알파 층의 정본 알파를 읽는 함수. (색, 정수 퍼센트)를 돌려주고, 토큰 알파는 색의 알파 × 퍼센트다.
/// 채널은 색의 채널이다(`color-mix(in srgb, 색 비율, transparent)`·`rgba(…, 비율)`).
pub type MixRead = fn(&Theme) -> (HexColor, u8);

/// 바탕 레시피의 층 하나.
#[derive(Clone, Copy)]
pub enum Layer {
    /// Theme 접근자·필드를 그대로 읽는다.
    Read(Read),
    /// 소수 알파 층. 그리는 값(알파 n/255)과 토큰이 주는 알파를 함께 읽는다.
    Mix(Read, MixRead),
    /// 바탕이기도 한 대상 잉크. 바탕은 보정 전 정본 값을 읽는다(page `RULES.md` §11 Order).
    Target(InkTarget),
}

const TARGET_COUNT: usize = InkTarget::ALL.len();

/// 바탕 사슬을 따라갈 최대 깊이. page 바탕의 부모 사슬은 짧다.
const MAX_GROUND_DEPTH: usize = 16;

/// 대상 하나의 맞춤 결과.
#[derive(Debug, Clone, PartialEq)]
pub enum InkFitOutcome {
    /// 정본이 미달이라 극 쪽으로 옮겼다.
    Fitted {
        /// 공개 접근자가 돌려주는 값.
        value: HexColor,
        /// 극 쪽으로 옮긴 비율(%).
        t: u8,
        /// 옮긴 극.
        pole: Pole,
    },
    /// 어느 극으로도 맞출 수 없어 정본을 둔다. 정본이 등급 미만인 칸의 바탕 id를 담는다.
    Failed {
        /// 정본이 두 알파 중 하나라도 등급 미만인 칸의 page 바탕 id(칸 순서).
        below: Vec<&'static str>,
    },
}

/// 정본이 미달인 대상 하나의 기록. 정본이 모든 칸을 통과한 대상은 기록하지 않는다.
#[derive(Debug, Clone, PartialEq)]
pub struct InkFitEntry {
    /// 대상 접근자.
    pub target: InkTarget,
    /// 정본 식의 값.
    pub canonical: HexColor,
    /// 맞춘 결과.
    pub outcome: InkFitOutcome,
}

/// Theme에 두는 맞춤 결과. 대상별 공개 값과 기록이다.
#[derive(Debug, Clone)]
pub(crate) struct InkFit {
    values: [Option<HexColor>; TARGET_COUNT],
    record: Vec<InkFitEntry>,
    fields: std::collections::BTreeMap<&'static str, HexColor>,
    pub(crate) surfaces: std::collections::BTreeMap<String, crate::theme::SurfaceTheme>,
}

impl InkFit {
    pub(crate) const fn empty() -> Self {
        Self {
            values: [None; TARGET_COUNT],
            record: Vec::new(),
            fields: std::collections::BTreeMap::new(),
            surfaces: std::collections::BTreeMap::new(),
        }
    }
}

/// 대상의 정본 식 값. 공개 접근자가 아니라 정본 함수를 부른다.
fn canonical(target: InkTarget, theme: &Theme) -> HexColor {
    match target {
        InkTarget::AccentSuccessInk => theme.accent_success_ink_canonical(),
        InkTarget::AccentWarningGlyph => theme.accent_warning_glyph_canonical(),
        InkTarget::AccentDangerRaised => theme.accent_danger_raised_canonical(),
        InkTarget::NotifyWarningFg => theme.notify_warning_fg_canonical(),
        InkTarget::TextOnActive => theme.text_on_active_canonical(),
        InkTarget::AccentPrimaryOnActive => theme.accent_primary_on_active_canonical(),
        InkTarget::AccentWarningRaised => theme.accent_warning_raised_canonical(),
        InkTarget::AccentAttentionRaised => theme.accent_attention_raised_canonical(),
        InkTarget::AccentInfoRaised => theme.accent_info_raised_canonical(),
        InkTarget::TextMuted => theme.text_muted_canonical(),
        InkTarget::AccentWarningOnActive => theme.accent_warning_on_active_canonical(),
        InkTarget::AccentSuccessOnActive => theme.accent_success_on_active_canonical(),
        InkTarget::AccentDangerOnActive => theme.accent_danger_on_active_canonical(),
        InkTarget::AccentAgentOnActive => theme.accent_agent_on_active_canonical(),
        InkTarget::AccentAttachedRaised => theme.accent_attached_raised_canonical(),
        InkTarget::AccentAttachedOnActive => theme.accent_attached_on_active_canonical(),
        InkTarget::BorderControl => theme.border_control_canonical(),
        InkTarget::BorderControlRaised => theme.border_control_raised_canonical(),
        InkTarget::ControlThumb => theme.control_thumb_canonical(),
        InkTarget::TextOnActiveHover => theme.text_on_active_hover_canonical(),
        InkTarget::TextQuiet => theme.text_quiet_canonical(),
        InkTarget::GlyphDim => theme.glyph_dim_canonical(),
        InkTarget::GlyphDimRaised => theme.glyph_dim_raised_canonical(),
        InkTarget::StatusIdle => theme.status_idle_canonical(),
        InkTarget::AccentPrimaryRaised => theme.accent_primary_raised_canonical(),
        InkTarget::AccentAgentRaised => theme.accent_agent_raised_canonical(),
        InkTarget::AccentMoveRaised => theme.accent_move_raised_canonical(),
        InkTarget::AccentPrimaryStrong => theme.accent_primary_strong_canonical(),
        InkTarget::AccentInfoStrong => theme.accent_info_strong_canonical(),
        InkTarget::AccentSuccessStrong => theme.accent_success_strong_canonical(),
        InkTarget::AccentWarningStrong => theme.accent_warning_strong_canonical(),
        InkTarget::AccentAttentionStrong => theme.accent_attention_strong_canonical(),
        InkTarget::AccentDangerStrong => theme.accent_danger_strong_canonical(),
        InkTarget::AccentAgentStrong => theme.accent_agent_strong_canonical(),
        InkTarget::AccentAttachedStrong => theme.accent_attached_strong_canonical(),
        InkTarget::AccentInfoOnActive => theme.accent_info_on_active_canonical(),
        InkTarget::AccentAttentionOnActive => theme.accent_attention_on_active_canonical(),
        InkTarget::AccentMoveOnActive => theme.accent_move_on_active_canonical(),
        InkTarget::ViCursorFg => theme.vi_cursor_fg_canonical(),
        InkTarget::AccentDataStrong => theme.accent_data_strong_canonical(),
        InkTarget::SearchMatchActiveUnfocusedFg => {
            theme.search_match_active_unfocused_fg_canonical()
        }
        InkTarget::SearchMatchSelectedFg => theme.search_match_selected_fg_canonical(),
        InkTarget::TextSecondaryRaised => theme.text_secondary_raised_canonical(),
        InkTarget::TextMutedRaised => theme.text_muted_raised_canonical(),
        InkTarget::ControlThumbRaised => theme.control_thumb_raised_canonical(),
        InkTarget::TextOnWindowClose => theme.text_on_window_close_canonical(),
        InkTarget::TextOnAccent => theme.text_on_accent_canonical(),
    }
}

/// 반투명 층을 어느 알파로 합성하는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alpha {
    /// 토큰이 주는 알파 그대로.
    Token,
    /// 알파를 n/255로 반올림한 값(그리는 값).
    Rounded,
}

/// 층 하나의 색과 합성 알파([`ALPHA_UNIT`] 단위). 바탕이기도 한 대상은 보정 전 정본 값이다.
fn layer_paint(theme: &Theme, layer: Layer, alpha: Alpha) -> (HexColor, u32) {
    let byte = |c: HexColor| (c, byte_alpha(c.a()));
    match (layer, alpha) {
        (Layer::Read(read) | Layer::Mix(read, _), Alpha::Rounded) | (Layer::Read(read), _) => {
            byte(read(theme))
        }
        (Layer::Mix(_, mix), Alpha::Token) => {
            let (c, percent) = mix(theme);
            (c, u32::from(c.a()) * u32::from(percent.min(100)))
        }
        (Layer::Target(t), _) => byte(canonical(t, theme)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bed {
    Token,
    Terminal,
    Markdown,
}

pub(crate) type FieldMeasurement = (&'static str, u16, f64, Option<u16>, Bed);
pub type Measurement = (InkTarget, u16, f64, Option<u16>, Bed);

fn ground_color(
    theme: &Theme,
    ground: u16,
    alpha: Alpha,
    mut host: Option<u16>,
    bed: Bed,
) -> Option<HexColor> {
    let mut stack = [(CSS_TRANSPARENT, 0); MAX_GROUND_DEPTH];
    let mut depth = 0;
    let mut g = ground;
    loop {
        let (id, layer, parent) = GROUNDS[usize::from(g)];
        let top = match (id, bed) {
            ("term" | "term-unfocused", Bed::Terminal | Bed::Markdown) => {
                let surface = theme.surface(if bed == Bed::Terminal {
                    "terminal"
                } else {
                    "markdown"
                });
                let color = if id == "term" {
                    surface.focused_bg
                } else {
                    surface.unfocused_bg
                };
                (color, byte_alpha(color.a()))
            }
            _ => layer_paint(theme, layer, alpha),
        };
        let next = parent.or_else(|| host.take());
        if next.is_none() || top.1 >= ALPHA_UNIT {
            return Some(
                stack[..depth]
                    .iter()
                    .rev()
                    .fold(top.0.with_alpha(u8::MAX), |under, &(c, a)| {
                        over_alpha(c, a, under)
                    }),
            );
        }
        *stack.get_mut(depth)? = top;
        depth += 1;
        g = next?;
    }
}

fn ground_colors(theme: &Theme, ground: u16, host: Option<u16>, bed: Bed) -> Vec<HexColor> {
    let mut out = Vec::with_capacity(2);
    for alpha in [Alpha::Token, Alpha::Rounded] {
        if let Some(c) = ground_color(theme, ground, alpha, host, bed)
            && !out.contains(&c)
        {
            out.push(c);
        }
    }
    out
}

fn follows_palette(theme: &Theme, field: &str) -> bool {
    theme
        .explicit_fields
        .as_ref()
        .is_some_and(|keys| !keys.contains(field) && !keys.manifest.contains(field))
}

/// 대상 하나를 맞춰 `fit`에 쓴다. 바탕은 보정 전 정본 값으로 잰다.
fn fit_target(theme: &Theme, fit: &mut InkFit, target: InkTarget) {
    let v = canonical(target, theme);
    // 칸마다 (바탕, 잴 색들, 등급). 소수 알파 바탕은 토큰 알파와 n/255 두 색을 모두 잰다.
    let mut cells: Vec<(u16, Vec<HexColor>, f64)> = MEASUREMENTS
        .iter()
        .filter(|(t, ..)| *t == target)
        .map(|&(_, g, grade, host, bed)| (g, ground_colors(theme, g, host, bed), grade))
        .collect();
    if target == InkTarget::TextMuted && follows_palette(theme, "surfaces.terminal.unfocused_fg") {
        cells.extend(
            crate::generated_ink_grounds::FIELD_MEASUREMENTS
                .iter()
                .filter(|r| r.0 == "surfaces.terminal.unfocused_fg")
                .map(|&(_, g, grade, host, bed)| (g, ground_colors(theme, g, host, bed), grade)),
        );
    }
    let measured: Vec<(HexColor, f64)> = cells
        .iter()
        .flat_map(|(_, colors, grade)| colors.iter().map(|&c| (c, *grade)))
        .collect();
    if fits(v, &measured) {
        return;
    }
    let outcome = match search(v, &measured, theme.is_light) {
        Some(found) => {
            fit.values[target as usize] = Some(found.value);
            InkFitOutcome::Fitted {
                value: found.value,
                t: found.t,
                pole: found.pole,
            }
        }
        None => InkFitOutcome::Failed {
            // 같은 등급과 바탕을 여러 host에서 측정해도 진단은 한 번만 남긴다.
            below: cells
                .iter()
                .filter(|(_, colors, grade)| {
                    colors.iter().any(|&c| !passes(contrast(v, c), *grade))
                })
                .map(|(g, _, grade)| (*g, grade.to_bits()))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|(g, _)| GROUNDS[usize::from(g)].0)
                .collect(),
        },
    };
    fit.record.push(InkFitEntry {
        target,
        canonical: v,
        outcome,
    });
}

/// 필드가 명시되지 않은 경우에만 원래 문맥별 칸을 모아 측정한다.
fn fit_fields(theme: &Theme, fit: &mut InkFit) {
    use crate::generated_ink_grounds::FIELD_MEASUREMENTS;
    let set = |name: &str| {
        theme
            .explicit_fields
            .as_ref()
            .is_none_or(|keys| keys.contains(name))
    };
    let manifest = |name: &str| {
        theme
            .explicit_fields
            .as_ref()
            .is_some_and(|keys| keys.manifest.contains(name))
    };
    let terminal = theme.surface("terminal");
    for (name, value) in [
        ("text", theme.text),
        ("subtext1", theme.subtext1),
        ("placeholder", theme.placeholder),
        ("blue", theme.blue),
        ("green", theme.green),
        ("red", theme.red),
        ("mauve", theme.mauve),
        ("lavender", theme.lavender),
        ("search_match_active_fg", theme.search_match_active_fg),
        ("surfaces.terminal.focused_fg", terminal.focused_fg),
        ("surfaces.terminal.unfocused_fg", terminal.unfocused_fg),
    ] {
        let explicit = if name == "search_match_active_fg" {
            theme.search_ink_set
        } else {
            set(name)
        };
        if explicit || (name.starts_with("surfaces.terminal.") && follows_palette(theme, name)) {
            continue;
        }
        let cells: Vec<_> = FIELD_MEASUREMENTS
            .iter()
            .filter(|r| {
                r.0 == name
                    || (name == "text"
                        && r.0 == "surfaces.terminal.focused_fg"
                        && follows_palette(theme, r.0))
            })
            .flat_map(|&(_, g, grade, host, bed)| {
                ground_colors(theme, g, host, bed)
                    .into_iter()
                    .map(move |c| (c, grade))
            })
            .collect();
        if !fits(value, &cells)
            && let Some(found) = search(value, &cells, theme.is_light)
        {
            fit.fields.insert(name, found.value);
        }
    }
    for kind in ["terminal", "markdown"] {
        let mut surface = theme.surface(kind).clone();
        let before = surface.clone();
        if kind == "terminal" {
            if follows_palette(theme, "surfaces.terminal.focused_fg") {
                surface.focused_fg = fit.fields.get("text").copied().unwrap_or(theme.text);
            } else if let Some(c) = fit.fields.get("surfaces.terminal.focused_fg") {
                surface.focused_fg = *c;
            }
            if follows_palette(theme, "surfaces.terminal.unfocused_fg") {
                surface.unfocused_fg =
                    fit.values[InkTarget::TextMuted as usize].unwrap_or(surface.unfocused_fg);
            } else if let Some(c) = fit.fields.get("surfaces.terminal.unfocused_fg") {
                surface.unfocused_fg = *c;
            }
        } else {
            if !set("surfaces.markdown.focused_fg") && !manifest("surfaces.markdown.focused_fg") {
                surface.focused_fg = fit.fields.get("text").copied().unwrap_or(theme.text);
            }
            if !set("surfaces.markdown.unfocused_fg") && !manifest("surfaces.markdown.unfocused_fg")
            {
                surface.unfocused_fg =
                    fit.values[InkTarget::TextMuted as usize].unwrap_or(surface.unfocused_fg);
            }
        }
        if surface != before {
            fit.surfaces.insert(kind.to_owned(), surface);
        }
    }
}

/// 대상 전부를 맞춘다. 바탕은 모두 정본 값이라 맞추는 순서는 결과를 바꾸지 않는다.
fn measure(theme: &Theme) -> InkFit {
    MEASURED.fetch_add(1, Ordering::Relaxed);
    let mut fit = InkFit::empty();
    for t in InkTarget::ALL {
        fit_target(theme, &mut fit, t);
    }
    fit_fields(theme, &mut fit);
    fit
}

/// 맞춤이 읽는 입력 전부: 색 집합(서피스 색 포함), 밝기, 밝기에서 도출한 overlay·구분선. 배율·모션
/// 설정은 색을 바꾸지 않아 넣지 않는다.
#[derive(PartialEq)]
struct FitKey {
    colors: ThemeColors,
    is_light: bool,
    overlays: [PremulColor; 3],
}

impl FitKey {
    fn of(theme: &Theme) -> Self {
        Self {
            colors: theme.to_colors(),
            is_light: theme.is_light,
            overlays: [theme.hover_overlay, theme.active_overlay, theme.separator],
        }
    }
}

/// 기억하는 맞춤 결과 수. plugin·gallery처럼 프레임마다 Theme을 새로 만드는 소비자는 같은 입력을
/// 되풀이하고, 다크·라이트 표본을 함께 그리는 화면도 몇 개뿐이다.
const FIT_CACHE_LEN: usize = 4;

/// 최근 맞춤 결과. 맨 앞이 가장 최근에 쓴 것이다. 결과는 입력의 순수 함수라 다시 써도 같다.
static FIT_CACHE: Mutex<Vec<(FitKey, InkFit)>> = Mutex::new(Vec::new());

/// 이 프로세스에서 실제로 잰 횟수. 기억한 결과를 쓴 호출은 세지 않는다.
static MEASURED: AtomicUsize = AtomicUsize::new(0);

fn cache() -> MutexGuard<'static, Vec<(FitKey, InkFit)>> {
    // 항목을 넣고 자르는 중에 패닉해도 남은 항목은 각자 온전한 (입력, 결과) 쌍이다.
    FIT_CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 입력이 최근 맞춤과 같으면 그 결과를, 아니면 새로 잰 결과를 돌려준다.
pub(crate) fn fit(theme: &Theme) -> InkFit {
    let key = FitKey::of(theme);
    {
        let mut cache = cache();
        if let Some(i) = cache.iter().position(|(k, _)| *k == key) {
            let hit = cache.remove(i);
            let out = hit.1.clone();
            cache.insert(0, hit);
            return out;
        }
    }
    // 재는 동안 잠그지 않는다. 같은 입력을 두 스레드가 함께 재도 결과가 같다.
    let out = measure(theme);
    let mut cache = cache();
    if !cache.iter().any(|(k, _)| *k == key) {
        cache.insert(0, (key, out.clone()));
        cache.truncate(FIT_CACHE_LEN);
    }
    out
}

/// 이 프로세스에서 맞춤을 실제로 잰 횟수. 같은 입력의 Theme을 다시 만들면 늘지 않는다. 시험·진단용이다.
pub fn measured_count() -> usize {
    MEASURED.load(Ordering::Relaxed)
}

impl Theme {
    /// 파생 잉크 대비를 지금 색으로 다시 맞춘다. 색이나 밝기를 바꾼 뒤 부른다.
    pub fn refit_inks(&mut self) {
        self.ink_fit = InkFit::empty();
        self.ink_fit = fit(self);
    }

    /// 바탕·파생식과 달리 잉크 사용처는 보정한 필드를 읽는다.
    pub fn field_ink(&self, name: &str, canonical: HexColor) -> HexColor {
        self.ink_fit.fields.get(name).copied().unwrap_or(canonical)
    }

    pub fn active_match_ink(&self) -> HexColor {
        self.field_ink("search_match_active_fg", self.search_match_active_fg)
    }

    /// 정본이 미달이던 대상의 맞춤 기록(맞춘 것과 맞추지 못한 것). 시험·진단용이다.
    pub fn ink_fit_record(&self) -> &[InkFitEntry] {
        &self.ink_fit.record
    }

    /// 대상의 정본 식 값. 공개 접근자는 맞춘 값이 있으면 그 값을 돌려준다.
    pub fn canonical_ink(&self, target: InkTarget) -> HexColor {
        canonical(target, self)
    }

    /// page 바탕 하나의 합성 색: (토큰 알파 합성, n/255 합성). 두 알파가 같은 바탕은 두 값이 같다.
    /// 없는 id이거나 불투명 층이 없으면 `None`이다. 시험·진단용이다.
    pub fn ink_ground(&self, id: &str) -> Option<(HexColor, HexColor)> {
        let g = GROUNDS.iter().position(|(gid, _, _)| *gid == id)?;
        let g = u16::try_from(g).ok()?;
        Some((
            ground_color(self, g, Alpha::Token, None, Bed::Token)?,
            ground_color(self, g, Alpha::Rounded, None, Bed::Token)?,
        ))
    }

    /// 대상의 맞춘 값. 정본이 모든 칸을 통과했거나 맞추지 못했으면 `None`이다.
    pub(crate) fn fitted_ink(&self, target: InkTarget) -> Option<HexColor> {
        self.ink_fit.values[target as usize]
    }
}

/// 소수 알파 바탕 층의 토큰 알파. 칸 표의 `Layer::Mix`가 부른다. 각 함수는 (색, 정수 퍼센트)를 돌려주고
/// 토큰 알파는 색의 알파 × 퍼센트다. 그리는 접근자는 이 알파를 n/255로 반올림한 값을 쓴다.
pub mod token_alpha {
    use super::{
        BLACK, HexColor, PRESET_SPLIT_ZONE_FILL_PERCENT,
        SEARCH_MATCH_ACTIVE_SELECTED_LATTE_PERCENT, TINT_FILL_ALPHA, Theme, WHITE, whole_percent,
    };

    /// `semantic.overlay-hover` = `primitive.alpha-white-8`(Latte `alpha-black-8`)의 알파 0.08(8%).
    const OVERLAY_HOVER: u8 = 8;
    /// `semantic.overlay-active` = `primitive.alpha-white-12`(Latte `alpha-black-12`)의 알파 0.12(12%).
    const OVERLAY_ACTIVE: u8 = 12;
    /// `semantic.scrim-bg` = `primitive.alpha-black-50`의 알파 0.5(50%).
    const SCRIM: u8 = 50;

    /// state overlay의 채널. 다크는 white, 라이트는 black이다.
    const fn overlay_ink(t: &Theme) -> HexColor {
        if t.is_light { BLACK } else { WHITE }
    }

    /// `semantic.overlay-hover`.
    pub fn overlay_hover(t: &Theme) -> (HexColor, u8) {
        (overlay_ink(t), OVERLAY_HOVER)
    }

    /// `semantic.overlay-active`.
    pub fn overlay_active(t: &Theme) -> (HexColor, u8) {
        (overlay_ink(t), OVERLAY_ACTIVE)
    }

    /// `semantic.scrim-bg`.
    pub fn scrim(_: &Theme) -> (HexColor, u8) {
        (BLACK, SCRIM)
    }

    fn tint(accent: HexColor) -> (HexColor, u8) {
        (accent, whole_percent(TINT_FILL_ALPHA))
    }

    /// `semantic.tint-primary-bg`. 강조색 × tint-fill-alpha 바탕(drop target·file drop·marquee)도 같다.
    pub fn tint_primary(t: &Theme) -> (HexColor, u8) {
        tint(t.accent_primary())
    }

    /// `semantic.tint-info-bg`.
    pub fn tint_info(t: &Theme) -> (HexColor, u8) {
        tint(t.accent_info())
    }

    /// `semantic.tint-success-bg`.
    pub fn tint_success(t: &Theme) -> (HexColor, u8) {
        tint(t.accent_success())
    }

    /// `semantic.tint-warning-bg`.
    pub fn tint_warning(t: &Theme) -> (HexColor, u8) {
        tint(t.accent_warning())
    }

    /// `semantic.tint-danger-bg`.
    pub fn tint_danger(t: &Theme) -> (HexColor, u8) {
        tint(t.accent_danger())
    }

    /// `semantic.tint-agent-bg`.
    pub fn tint_agent(t: &Theme) -> (HexColor, u8) {
        tint(t.accent_agent())
    }

    /// `component.preset-split-zone-bg`.
    pub fn preset_split_zone(t: &Theme) -> (HexColor, u8) {
        (t.accent_primary(), PRESET_SPLIT_ZONE_FILL_PERCENT)
    }

    /// `semantic.search-match-active-selected-bg`. 다크는 준 필드 그대로, 라이트는 노랑 80%다.
    pub fn search_match_active_selected(t: &Theme) -> (HexColor, u8) {
        if t.is_light {
            (t.yellow, SEARCH_MATCH_ACTIVE_SELECTED_LATTE_PERCENT)
        } else {
            (t.search_match_active_bg, 100)
        }
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // reason: 산술 시험의 합성 입력 색.
mod tests {
    use super::*;
    use crate::hex;

    const GRADE_NON_TEXT: f64 = 3.0;

    /// Mocha 강조색을 알파 31로 bg-panel에 올리면 8비트 straight 합성이 (43, 48, 71)이다.
    /// egui premultiplied 경로는 (43, 48, 70)이라 이 값으로 두 경로가 갈린다.
    #[test]
    fn component_backings_use_the_matching_bed_under_the_translucent_layer() {
        let mut c = crate::theme::tests::dummy_colors();
        c.blue = crate::hex!("#00000080");
        c.vi_cursor_bg = c.blue;
        let term = c.surface_themes.entry("terminal".into()).or_default();
        term.focused_bg = crate::hex!("#00000000");
        term.unfocused_bg = crate::hex!("#ffffff22");
        let md = c.surface_themes.entry("markdown".into()).or_default();
        md.focused_bg = crate::hex!("#ff000088");
        md.unfocused_bg = crate::hex!("#00ff0044");
        let theme = Theme::with_colors(c, false);
        let measured = |target, layer: &str| {
            MEASUREMENTS
                .iter()
                .filter(|&&(t, g, ..)| t == target && GROUNDS[g as usize].0 == layer)
                .flat_map(|&(_, g, _, host, bed)| ground_colors(&theme, g, host, bed))
                .collect::<Vec<_>>()
        };
        let cursor = measured(InkTarget::ViCursorFg, "term-cursor");
        assert!(cursor.contains(&crate::hex!("#000000")));
        assert!(cursor.contains(&crate::hex!("#7f7f7f")));
        let fills = measured(InkTarget::TextOnAccent, "fill-primary");
        assert!(fills.contains(&crate::hex!("#7f0000")));
        assert!(fills.contains(&crate::hex!("#007f00")));
    }

    #[test]
    fn over_rounds_each_straight_channel() {
        // 알파 31(0x1f).
        let top = hex!("#89b4fa1f");
        let out = over(top, hex!("#1e1e2e"));
        assert_eq!((out.r(), out.g(), out.b(), out.a()), (43, 48, 71, 255));
    }

    /// page `base+hover`(Mocha): bg-panel 위 white 0.08은 62.72 → 63이고, n/255(20/255)로 반올림한 알파는
    /// 62.39 → 62다. 두 합성이 갈리는 바탕이다.
    #[test]
    fn a_token_alpha_layer_rounds_after_compositing() {
        let base = hex!("#1e1e2e");
        assert_eq!(over_alpha(WHITE, 255 * 8, base), hex!("#30303f"));
        assert_eq!(over(hex!("#ffffff14"), base), hex!("#30303e"));
    }

    /// 불투명 잉크의 후보는 `color-mix(in srgb, v (100 − t)%, 극)`과 같다.
    #[test]
    fn toward_matches_color_mix_for_opaque_ink() {
        for v in [
            hex!("#89b4fa"),
            hex!("#010000"),
            hex!("#7f849c"),
            hex!("#ffffff"),
        ] {
            for pole in [Pole::White, Pole::Black] {
                for t in 1..=100u8 {
                    let mixed = crate::theme::mix_srgb_premultiplied(v, 100 - t, pole.color());
                    assert_eq!(toward(v, t, pole), mixed, "{v:?} {t} {pole:?}");
                }
            }
        }
    }

    /// 반투명 잉크는 채널만 극과 섞고 알파를 둔다. 채널은 .5를 올린다.
    #[test]
    fn toward_keeps_the_alpha_of_a_translucent_ink() {
        assert_eq!(
            toward(hex!("#89dceb80"), 50, Pole::White),
            hex!("#c4eef580")
        );
        // 1 × 50% = 0.5 → 1.
        assert_eq!(
            toward(hex!("#01000040"), 50, Pole::Black),
            hex!("#01000040")
        );
        assert_eq!(
            toward(hex!("#89dceb80"), 100, Pole::Black),
            hex!("#00000080")
        );
    }

    /// 계산한 비를 그대로 등급으로 주면 통과다(경계 포함).
    #[test]
    fn a_ratio_equal_to_the_grade_passes() {
        let r = contrast(hex!("#777777"), hex!("#ffffff"));
        assert!(passes(r, r));
        assert!(!passes(r, r + 1e-9));
    }

    /// 두 극이 모두 되는 입력에서는 band 극을 쓰고 가장 작은 t를 고른다.
    #[test]
    fn the_band_pole_wins_when_both_poles_fit() {
        let cells = [(hex!("#777777"), GRADE_NON_TEXT)];
        let dark = search(hex!("#777777"), &cells, false).expect("dark fits");
        assert_eq!((dark.pole, dark.t), (Pole::White, 69));
        let light = search(hex!("#777777"), &cells, true).expect("light fits");
        assert_eq!((light.pole, light.t), (Pole::Black, 61));
    }

    /// band 극이 끝까지 안 되면 반대 극에서 가장 작은 t를 고른다.
    #[test]
    fn the_opposite_pole_is_tried_after_the_band_pole() {
        let cells = [(hex!("#ffffff"), GRADE_NON_TEXT)];
        for (ink, t) in [(hex!("#aaaaaa"), 13), (hex!("#a8a8a8"), 12)] {
            let fit = search(ink, &cells, false).expect("black fits");
            assert_eq!((fit.pole, fit.t), (Pole::Black, t), "{ink:?}");
        }
    }

    /// 고른 극에서 1..t의 앞선 후보는 모두 어느 칸에서 등급 미만이다.
    #[test]
    fn every_earlier_step_on_the_chosen_pole_fails() {
        let cells = [(hex!("#ffffff"), GRADE_NON_TEXT), (hex!("#eeeeee"), 4.5)];
        let v = hex!("#bbbbbb");
        let fit = search(v, &cells, true).expect("fits");
        for t in 1..fit.t {
            assert!(!fits(toward(v, t, fit.pole), &cells), "t={t}");
        }
    }

    /// 검정과 중간 회색 바탕을 함께 통과하는 단일 불투명 색이 없으면 결과가 없다.
    #[test]
    fn no_fit_when_both_poles_fail() {
        let cells = [(hex!("#000000"), 4.5), (hex!("#777777"), 4.5)];
        assert_eq!(search(hex!("#89dceb"), &cells, false), None);
    }
}
