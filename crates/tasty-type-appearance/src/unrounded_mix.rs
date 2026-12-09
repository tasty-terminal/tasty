//! 반올림하기 전의 color-mix 값. 정본(CSS Color 5 color-mix와 page 토큰 계산기)은 다른 color-mix를 항으로
//! 받는 중첩 식에서 안쪽 결과를 8비트로 자르지 않고 섞은 뒤 마지막에 한 번 반올림한다. 앱도 그런 식은 안쪽
//! 값을 이 타입으로 넘겨 받아 같은 값을 낸다.

use crate::color::HexColor;

/// 알파를 곱한 채널(단위 1/255²)과 알파(단위 1/255)를 같은 분모 `den`으로 나눈 색. 비율은 정수 퍼센트라 한 번
/// 섞을 때마다 분모가 100배가 되며, u128은 열 겹이 넘는 중첩에서도 넘치지 않는다. 섞지 않은 색은 그 색을
/// 그대로 기억해 반올림해도 바뀌지 않는다(알파 0인 색의 채널도 남는다).
#[derive(Debug, Clone, Copy)]
pub(crate) struct UnroundedMix {
    premul: [u128; 3],
    alpha: u128,
    den: u128,
    plain: Option<HexColor>,
}

impl From<HexColor> for UnroundedMix {
    fn from(c: HexColor) -> Self {
        let a = u128::from(c.a());
        Self {
            premul: [c.r(), c.g(), c.b()].map(|x| u128::from(x) * a),
            alpha: a,
            den: 1,
            plain: Some(c),
        }
    }
}

impl UnroundedMix {
    /// 분모를 `den`(이 값의 분모의 배수)으로 키운다.
    fn over(self, den: u128) -> Self {
        let k = den / self.den;
        Self {
            premul: self.premul.map(|x| x * k),
            alpha: self.alpha * k,
            den,
            plain: self.plain,
        }
    }

    /// CSS `color-mix(in srgb, self percent%, other)`. 알파를 곱한 채널과 알파를 비율대로 섞는다.
    pub(crate) fn mix(self, percent: u8, other: Self) -> Self {
        let den = self.den.max(other.den);
        let (a, b) = (self.over(den), other.over(den));
        let p = u128::from(percent.min(100));
        let q = 100 - p;
        Self {
            premul: [0, 1, 2].map(|i| a.premul[i] * p + b.premul[i] * q),
            alpha: a.alpha * p + b.alpha * q,
            den: den * 100,
            plain: None,
        }
    }

    /// 8비트로 반올림한다(.5는 올림). 섞은 알파가 0이면 CSS처럼 투명 검정이다.
    #[allow(clippy::disallowed_methods)] // reason: 디자인 토큰 color-mix 식의 반올림 규칙 구현부
    pub(crate) fn round(self) -> HexColor {
        if let Some(c) = self.plain {
            return c;
        }
        if self.alpha == 0 {
            return crate::state_ink::CSS_TRANSPARENT;
        }
        let round_div = |n: u128, d: u128| ((2 * n + d) / (2 * d)) as u8;
        let ch = |i: usize| round_div(self.premul[i], self.alpha);
        HexColor::from_rgba(ch(0), ch(1), ch(2), round_div(self.alpha, self.den))
    }
}

#[cfg(test)]
mod tests {
    use super::UnroundedMix;
    use crate::state_ink::BLACK;

    /// 섞지 않은 색은 알파가 0이어도 채널까지 그대로 돌아온다.
    #[test]
    fn an_unmixed_color_rounds_to_itself() {
        for c in [crate::hex!("#89dceb00"), crate::hex!("#89dceb80"), BLACK] {
            assert_eq!(UnroundedMix::from(c).round(), c);
        }
    }

    /// 중첩 식은 마지막에 한 번만 반올림한다. 채널 3을 검정과 50%씩 세 번 섞으면 1.5 → 0.75 → 0.375라 0이다.
    /// 단계마다 반올림하면 2 → 1 → 0.5라 1이 된다.
    #[test]
    fn a_nested_mix_rounds_once() {
        let inner = UnroundedMix::from(crate::hex!("#030303")).mix(50, BLACK.into());
        let twice = inner.mix(50, BLACK.into()).mix(50, BLACK.into());
        assert_eq!(twice.round(), crate::hex!("#000000"));
        let step = |c: crate::color::HexColor| UnroundedMix::from(c).mix(50, BLACK.into()).round();
        let rounded_steps = step(step(step(crate::hex!("#030303"))));
        assert_eq!(rounded_steps, crate::hex!("#010101"));
    }
}
