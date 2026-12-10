//! UI 언어로 정하는 글꼴 규칙. 디자인 정본은 tasty-page `vendor/tokens/base.css`의 `:lang()` 규칙과
//! `vendor/RULES.md` 8절("Label family", "CJK ranges")이다.
//!
//! ja와 zh에서는 `font-ui`의 첫 면 D2Coding이 한자·가나·CJK 구두점·전각 형태([`CJK_RANGES`])를 그리지 않고
//! 그 언어의 CJK 글꼴이 그린다. 같은 언어에서 `font-label`은 `font-ui`를 읽는다. 두 규칙은 같은 언어 집합
//! ([`LABEL_UI_SANS_LANGUAGES`])과 같은 판정([`reads_the_cjk_ui_rule`])을 쓴다.

use std::ops::RangeInclusive;

/// `font-label`이 `font-ui`를 읽고 `font-ui`의 D2Coding이 [`CJK_RANGES`]를 그리지 않는 언어. 디자인 정본
/// `vendor/tokens/base.css`의 `:lang()` 규칙과 같은 집합이며 `label_font_languages_match_the_design_source`가
/// 대조한다.
pub const LABEL_UI_SANS_LANGUAGES: &[&str] = &["ja", "zh"];

/// 언어 코드가 위 규칙의 언어인가. CSS `:lang()`처럼 첫 부분을 대소문자 없이 비교한다. 앱 규칙은 첫 부분을
/// `-`와 `_` 둘 다로 자른다(언어 코드가 `_`를 허용한다). 그래서 `ja_JP`도 해당한다.
pub fn reads_the_cjk_ui_rule(language: &str) -> bool {
    let primary = language.split(['-', '_']).next().unwrap_or_default();
    LABEL_UI_SANS_LANGUAGES
        .iter()
        .any(|listed| primary.eq_ignore_ascii_case(listed))
}

/// ja·zh에서 UI 면 D2Coding이 그리지 않는 글자 범위. 정본 `vendor/RULES.md` 8절 "CJK ranges"의 15구간을
/// 같은 순서로 옮겼다: 부수, CJK 구두점, 가나, 한자와 그 확장, 호환 한자, 세로 형태, 작은 형태 변형, 전각·반각
/// 형태, 가나 보충.
pub const CJK_RANGES: &[RangeInclusive<char>] = &[
    '\u{2E80}'..='\u{2FFF}',
    '\u{3000}'..='\u{303F}',
    '\u{3040}'..='\u{30FF}',
    '\u{3100}'..='\u{312F}',
    '\u{3190}'..='\u{31FF}',
    '\u{3400}'..='\u{4DBF}',
    '\u{4E00}'..='\u{9FFF}',
    '\u{F900}'..='\u{FAFF}',
    '\u{FE10}'..='\u{FE1F}',
    '\u{FE30}'..='\u{FE4F}',
    '\u{FE50}'..='\u{FE6F}',
    '\u{FF00}'..='\u{FF9F}',
    '\u{FFE0}'..='\u{FFE6}',
    '\u{1AFF0}'..='\u{1B16F}',
    '\u{20000}'..='\u{3FFFF}',
];

/// `c`가 [`CJK_RANGES`] 안인가.
pub fn in_cjk_ranges(c: char) -> bool {
    CJK_RANGES.iter().any(|range| range.contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 정본 RULES 8절 "CJK ranges"의 15쌍을 제품 상수와 따로 옮긴 사본. 순서와 경계까지 같아야 한다.
    const DESIGN_RANGES: [(u32, u32); 15] = [
        (0x2E80, 0x2FFF),
        (0x3000, 0x303F),
        (0x3040, 0x30FF),
        (0x3100, 0x312F),
        (0x3190, 0x31FF),
        (0x3400, 0x4DBF),
        (0x4E00, 0x9FFF),
        (0xF900, 0xFAFF),
        (0xFE10, 0xFE1F),
        (0xFE30, 0xFE4F),
        (0xFE50, 0xFE6F),
        (0xFF00, 0xFF9F),
        (0xFFE0, 0xFFE6),
        (0x1AFF0, 0x1B16F),
        (0x20000, 0x3FFFF),
    ];

    #[test]
    fn the_ranges_are_the_design_ranges_in_order() {
        let ours: Vec<(u32, u32)> = CJK_RANGES
            .iter()
            .map(|r| (*r.start() as u32, *r.end() as u32))
            .collect();
        assert_eq!(ours, DESIGN_RANGES);
    }

    /// 구간마다 시작·끝은 안, 시작−1·끝+1은 이웃 구간이 붙어 있지 않으면 밖이다. 이웃이 붙은 곳
    /// (U+2FFF와 U+3000, U+FE4F와 U+FE50 등)은 양쪽 모두 안이다.
    #[test]
    fn every_range_edge_is_inside_and_every_outer_neighbour_outside_unless_another_range_holds_it()
    {
        let design_holds = |cp: u32| DESIGN_RANGES.iter().any(|(a, b)| (*a..=*b).contains(&cp));
        for (start, end) in DESIGN_RANGES {
            for cp in [start, end] {
                assert!(in_cjk_ranges(char::from_u32(cp).unwrap()), "U+{cp:04X}");
            }
            for cp in [start - 1, end + 1] {
                let c = char::from_u32(cp).unwrap();
                assert_eq!(in_cjk_ranges(c), design_holds(cp), "U+{cp:04X}");
            }
        }
        for (a, b) in [(0x2FFF, 0x3000), (0xFE4F, 0xFE50), (0x303F, 0x3040)] {
            assert!(in_cjk_ranges(char::from_u32(a).unwrap()), "U+{a:04X}");
            assert!(in_cjk_ranges(char::from_u32(b).unwrap()), "U+{b:04X}");
        }
        for outside in [
            'A',
            '\u{AC00}',
            '\u{3200}',
            '\u{33FF}',
            '\u{2026}',
            '\u{1F600}',
        ] {
            assert!(!in_cjk_ranges(outside), "{outside:?}");
        }
    }

    #[test]
    fn the_language_decides_by_its_first_part() {
        for code in [
            "ja", "ja-JP", "ja_JP", "JA", "zh", "zh-Hans", "zh-Hant", "zh-CN", "ZH_cn",
        ] {
            assert!(reads_the_cjk_ui_rule(code), "{code:?}");
        }
        for code in ["en", "ko", "ko-KR", "fr", "", "jav", "zhx"] {
            assert!(!reads_the_cjk_ui_rule(code), "{code:?}");
        }
    }
}
