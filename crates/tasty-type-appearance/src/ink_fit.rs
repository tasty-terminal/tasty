//! 파생 잉크의 최소 대비 맞춤.
//!
//! 사용자 색에서 band 분기나 color-mix로 만든 잉크가 page가 허용한 바탕 칸에서 등급에 못 미치면,
//! 정본 값을 band 극(다크는 white, 라이트는 black)으로 가장 적게 섞어 모든 칸이 등급을 넘게 한다.
//! 그 극으로 안 되면 반대 극을 찾고, 둘 다 안 되면 정본 값을 둔다.
//!
//! 대비는 page 측정과 같은 8비트 산술로 잰다. 반투명 층은 sRGB source-over로 합성하고 채널마다
//! 반올림한다. egui의 premultiplied 경로나 터미널의 f32 합성과 바이트까지 같다고 약속하지 않는다.

use crate::color::HexColor;
use crate::state_ink::{BLACK, WHITE};
use crate::theme::mix_srgb_premultiplied;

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
