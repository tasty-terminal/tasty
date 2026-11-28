//! 파생 잉크의 최소 대비 맞춤.
//!
//! 사용자 색에서 band 분기나 color-mix로 만든 잉크가 page가 허용한 바탕 칸에서 등급에 못 미치면,
//! 정본 값을 band 극(다크는 white, 라이트는 black)으로 가장 적게 섞어 모든 칸이 등급을 넘게 한다.
//! 그 극으로 안 되면 반대 극을 찾고, 둘 다 안 되면 정본 값을 둔다.
//!
//! 대비는 page 측정과 같은 8비트 산술로 잰다. 반투명 층은 sRGB source-over로 합성하고 채널마다
//! 반올림한다. egui의 premultiplied 경로나 터미널의 f32 합성과 바이트까지 같다고 약속하지 않는다.

use crate::color::HexColor;
pub use crate::generated_ink_grounds::InkTarget;
use crate::generated_ink_grounds::{CELLS, GROUNDS, PROTECTED};
use crate::state_ink::{BLACK, CSS_TRANSPARENT, WHITE};
use crate::theme::{Theme, mix_srgb_premultiplied};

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

/// `top`을 불투명 `ground` 위에 sRGB source-over로 합성한다. 채널마다 반올림(.5는 올림)한다.
#[allow(clippy::disallowed_methods)] // reason: 대비 판정용 합성 결과. 그리는 색이 아니다.
pub(crate) fn over(top: HexColor, ground: HexColor) -> HexColor {
    let a = f64::from(top.a()) / 255.0;
    let ch = |t: u8, g: u8| (f64::from(t) * a + f64::from(g) * (1.0 - a) + 0.5).floor() as u8;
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

/// 극 쪽으로 `t`%만큼 옮긴 후보. `t`는 1..=100이다.
pub(crate) fn toward(v: HexColor, t: u8, pole: Pole) -> HexColor {
    mix_srgb_premultiplied(v, 100 - t, pole.color())
}

/// 맞춘 결과: 값, 옮긴 비율, 극.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fit {
    pub value: HexColor,
    pub t: u8,
    pub pole: Pole,
}

/// 정본 `v`가 모든 칸을 통과하지 못할 때 가장 작은 `t`를 찾는다. band 극을 먼저, 그다음 반대 극을 본다.
/// `accept`가 거절한 후보는 쓰지 않는다. 어느 극으로도 안 되면 `None`이다.
pub(crate) fn search(
    v: HexColor,
    cells: &[(HexColor, f64)],
    is_light: bool,
    accept: impl Fn(HexColor) -> bool,
) -> Option<Fit> {
    let first = Pole::for_band(is_light);
    [first, first.opposite()].into_iter().find_map(|pole| {
        (1..=100u8).find_map(|t| {
            let value = toward(v, t, pole);
            (fits(value, cells) && accept(value)).then_some(Fit { value, t, pole })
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

/// 바탕 레시피의 층 하나.
#[derive(Clone, Copy)]
pub enum Layer {
    /// Theme 접근자·필드를 그대로 읽는다.
    Read(Read),
    /// 바탕이기도 한 대상 잉크. 먼저 맞춘 값(없으면 정본)을 쓴다.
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
    /// 어느 극으로도 맞출 수 없어 정본을 둔다. 정본이 등급 미만인 바탕 id를 담는다.
    Failed {
        /// 정본이 등급 미만인 page 바탕 id(칸 순서).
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
}

impl InkFit {
    pub(crate) const fn empty() -> Self {
        Self {
            values: [None; TARGET_COUNT],
            record: Vec::new(),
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
    }
}

/// 층 하나의 색. `pending`은 시험 중인 대상 후보다.
fn layer_color(
    theme: &Theme,
    layer: Layer,
    fit: &InkFit,
    pending: Option<(InkTarget, HexColor)>,
) -> HexColor {
    match layer {
        Layer::Read(read) => read(theme),
        Layer::Target(t) => match pending {
            Some((p, c)) if p == t => c,
            _ => fit.values[t as usize].unwrap_or_else(|| canonical(t, theme)),
        },
    }
}

/// 바탕 하나를 위층부터 처음 만나는 불투명 층까지 합성한다. 불투명 층이 없으면 `None`이다.
fn ground_color(
    theme: &Theme,
    ground: u16,
    fit: &InkFit,
    pending: Option<(InkTarget, HexColor)>,
) -> Option<HexColor> {
    let mut stack = [CSS_TRANSPARENT; MAX_GROUND_DEPTH];
    let mut depth = 0;
    let mut cur = Some(ground);
    while let Some(g) = cur {
        let (_, layer, parent) = GROUNDS[usize::from(g)];
        let top = layer_color(theme, layer, fit, pending);
        if top.a() == u8::MAX {
            return Some(
                stack[..depth]
                    .iter()
                    .rev()
                    .fold(top, |under, t| over(*t, under)),
            );
        }
        *stack.get_mut(depth)? = top;
        depth += 1;
        cur = parent;
    }
    None
}

/// `ground`의 부모 사슬에 `target`인 층이 있는지.
fn chain_has_target(ground: u16, target: InkTarget) -> bool {
    let mut cur = Some(ground);
    for _ in 0..MAX_GROUND_DEPTH {
        let Some(g) = cur else { return false };
        let (_, layer, parent) = GROUNDS[usize::from(g)];
        if matches!(layer, Layer::Target(t) if t == target) {
            return true;
        }
        cur = parent;
    }
    false
}

/// 바탕이기도 한 `target` 위의 보호 칸 중 정본 바탕에서 통과하던 칸.
fn protected_cells(theme: &Theme, target: InkTarget) -> Vec<(HexColor, u16, f64)> {
    let canonical_fit = InkFit::empty();
    PROTECTED
        .iter()
        .filter(|(_, g, _)| chain_has_target(*g, target))
        .filter_map(|&(ink, g, grade)| {
            let ground = ground_color(theme, g, &canonical_fit, None)?;
            passes(contrast(ink(theme), ground), grade).then_some((ink(theme), g, grade))
        })
        .collect()
}

/// 대상 하나를 맞춰 `fit`에 쓴다. 바탕은 지금까지 맞춘 값으로 잰다.
fn fit_target(theme: &Theme, fit: &mut InkFit, target: InkTarget, ground_target: bool) {
    let v = canonical(target, theme);
    let cells: Vec<(u16, HexColor, f64)> = CELLS
        .iter()
        .filter(|(t, _, _)| *t == target)
        .filter_map(|&(_, g, grade)| Some((g, ground_color(theme, g, fit, None)?, grade)))
        .collect();
    let measured: Vec<(HexColor, f64)> = cells.iter().map(|&(_, c, grade)| (c, grade)).collect();
    if fits(v, &measured) {
        return;
    }
    let keep = if ground_target {
        protected_cells(theme, target)
    } else {
        Vec::new()
    };
    let accept = |cand: HexColor| {
        keep.iter().all(|&(ink, g, grade)| {
            ground_color(theme, g, fit, Some((target, cand)))
                .is_some_and(|ground| passes(contrast(ink, ground), grade))
        })
    };
    let outcome = match search(v, &measured, theme.is_light, accept) {
        Some(found) => {
            fit.values[target as usize] = Some(found.value);
            InkFitOutcome::Fitted {
                value: found.value,
                t: found.t,
                pole: found.pole,
            }
        }
        None => InkFitOutcome::Failed {
            below: cells
                .iter()
                .filter(|&&(_, c, grade)| !passes(contrast(v, c), grade))
                .map(|&(g, _, _)| GROUNDS[usize::from(g)].0)
                .collect(),
        },
    };
    fit.record.push(InkFitEntry {
        target,
        canonical: v,
        outcome,
    });
}

/// 대상 전부를 두 단계로 맞춘다. 바탕이기도 한 대상을 먼저 맞추고, 다른 대상은 그 결과 위에서 잰다.
pub(crate) fn fit(theme: &Theme) -> InkFit {
    let mut fit = InkFit::empty();
    let ground_targets: Vec<InkTarget> = GROUNDS
        .iter()
        .filter_map(|(_, layer, _)| match layer {
            Layer::Target(t) => Some(*t),
            Layer::Read(_) => None,
        })
        .collect();
    for &t in &ground_targets {
        fit_target(theme, &mut fit, t, true);
    }
    for t in InkTarget::ALL {
        if !ground_targets.contains(&t) {
            fit_target(theme, &mut fit, t, false);
        }
    }
    fit
}

impl Theme {
    /// 파생 잉크 대비를 지금 색으로 다시 맞춘다. 색이나 밝기를 바꾼 뒤 부른다.
    pub fn refit_inks(&mut self) {
        self.ink_fit = fit(self);
    }

    /// 정본이 미달이던 대상의 맞춤 기록(맞춘 것과 맞추지 못한 것). 시험·진단용이다.
    pub fn ink_fit_record(&self) -> &[InkFitEntry] {
        &self.ink_fit.record
    }

    /// 대상의 정본 식 값. 공개 접근자는 맞춘 값이 있으면 그 값을 돌려준다.
    pub fn canonical_ink(&self, target: InkTarget) -> HexColor {
        canonical(target, self)
    }

    /// 대상의 맞춘 값. 정본이 모든 칸을 통과했거나 맞추지 못했으면 `None`이다.
    pub(crate) fn fitted_ink(&self, target: InkTarget) -> Option<HexColor> {
        self.ink_fit.values[target as usize]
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
    fn over_rounds_each_straight_channel() {
        // 알파 31(0x1f).
        let top = hex!("#89b4fa1f");
        let out = over(top, hex!("#1e1e2e"));
        assert_eq!((out.r(), out.g(), out.b(), out.a()), (43, 48, 71, 255));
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
        let dark = search(hex!("#777777"), &cells, false, |_| true).expect("dark fits");
        assert_eq!((dark.pole, dark.t), (Pole::White, 69));
        let light = search(hex!("#777777"), &cells, true, |_| true).expect("light fits");
        assert_eq!((light.pole, light.t), (Pole::Black, 61));
    }

    /// band 극이 끝까지 안 되면 반대 극에서 가장 작은 t를 고른다.
    #[test]
    fn the_opposite_pole_is_tried_after_the_band_pole() {
        let cells = [(hex!("#ffffff"), GRADE_NON_TEXT)];
        for (ink, t) in [(hex!("#aaaaaa"), 13), (hex!("#a8a8a8"), 12)] {
            let fit = search(ink, &cells, false, |_| true).expect("black fits");
            assert_eq!((fit.pole, fit.t), (Pole::Black, t), "{ink:?}");
        }
    }

    /// 고른 극에서 1..t의 앞선 후보는 모두 어느 칸에서 등급 미만이다.
    #[test]
    fn every_earlier_step_on_the_chosen_pole_fails() {
        let cells = [(hex!("#ffffff"), GRADE_NON_TEXT), (hex!("#eeeeee"), 4.5)];
        let v = hex!("#bbbbbb");
        let fit = search(v, &cells, true, |_| true).expect("fits");
        for t in 1..fit.t {
            assert!(!fits(toward(v, t, fit.pole), &cells), "t={t}");
        }
    }

    /// 검정과 중간 회색 바탕을 함께 통과하는 단일 불투명 색이 없으면 결과가 없다.
    #[test]
    fn no_fit_when_both_poles_fail() {
        let cells = [(hex!("#000000"), 4.5), (hex!("#777777"), 4.5)];
        assert_eq!(search(hex!("#89dceb"), &cells, false, |_| true), None);
    }

    /// 거절된 후보는 건너뛴다.
    #[test]
    fn rejected_candidates_are_skipped() {
        let cells = [(hex!("#777777"), GRADE_NON_TEXT)];
        let free = search(hex!("#777777"), &cells, false, |_| true).expect("fits");
        let guarded = search(hex!("#777777"), &cells, false, |c| c != free.value).expect("fits");
        assert!(guarded.t > free.t || guarded.pole != free.pole);
    }
}
