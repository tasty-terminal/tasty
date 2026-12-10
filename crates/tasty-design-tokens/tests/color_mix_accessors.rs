//! 생성기가 건너뛰는 color-mix 토큰의 수기 접근자가 DTCG 식과 같은 색을 내는지 본다.
//! DTCG 값을 별칭과 `var(--tasty-…)` 참조까지 따라가 srgb color-mix로 계산하고, Mocha·Latte 내장 테마의
//! 접근자 값과 비교한다. 중첩 식은 page 정본 계산기처럼 안쪽 결과를 반올림하지 않고 정확한 유리수로
//! 섞은 뒤 마지막에 한 번만 8비트로 반올림한다. 계산기 자체는 page `ground-ink-rules.json` 값과 대조한다.

use std::collections::HashMap;

use serde_json::Value;
use tasty_design_tokens::dtcg::{self, ThemeMode, Tier, TokenSet};
use tasty_design_tokens::{DTCG_JSON, GROUND_INK_JSON};
use tasty_themes::{LATTE_TOML_TEXT, MOCHA_TOML_TEXT, ThemeFile, mocha_fallback_colors};
use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::ink_fit::{InkFitOutcome, InkTarget};
use tasty_type_appearance::theme::Theme;

fn theme(toml: &str, light: bool) -> Theme {
    let file = ThemeFile::parse(toml).expect("embedded theme must parse");
    let (partial, _) = file.to_partial();
    let mut colors = mocha_fallback_colors();
    colors.apply_partial(&partial);
    Theme::with_colors(colors, light)
}

/// `var(--tasty-<name>)`가 가리키는 토큰 경로. 이름은 계층 접두 없이 쓰므로 세 계층에서 찾는다.
fn var_path(set: &TokenSet, name: &str) -> String {
    ["semantic", "component", "primitive"]
        .iter()
        .map(|tier| format!("{tier}.{name}"))
        .find(|path| set.get(path).is_some())
        .unwrap_or_else(|| panic!("var(--tasty-{name}) has no token"))
}

fn resolve(set: &TokenSet, path: &str, mode: ThemeMode) -> String {
    set.resolve(path, mode)
        .unwrap_or_else(|e| panic!("{path} ({mode:?}): {e}"))
}

/// 괄호 밖의 쉼표로 나눈다.
fn split_top_level(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut parts) = (0usize, 0usize, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(s[start..].trim());
    parts
}

/// `55%` 또는 `calc(var(--tasty-<number token>) * 100%)`를 정수 퍼센트로 읽는다. 정본 비율은 모두 정수
/// 퍼센트라, 계산을 정수로 해 정확한 .5를 그대로 다룬다. 정수 퍼센트가 아니면 멈춘다.
fn ratio(set: &TokenSet, s: &str, mode: ThemeMode) -> u64 {
    let value: f64 = if let Some(pct) = s.strip_suffix('%').filter(|p| !p.contains('(')) {
        pct.trim().parse::<f64>().expect("percentage")
    } else {
        let name = s
            .strip_prefix("calc(var(--tasty-")
            .and_then(|rest| rest.strip_suffix(") * 100%)"))
            .unwrap_or_else(|| panic!("unsupported ratio {s:?}"));
        let n: f64 = resolve(set, &var_path(set, name), mode)
            .parse()
            .unwrap_or_else(|_| panic!("{name} is not a number"));
        n * 100.0
    };
    let pct = value.round();
    assert!(
        (value - pct).abs() < 1e-9 && (0.0..=100.0).contains(&pct),
        "ratio {s:?} is not a whole percentage"
    );
    pct as u64
}

/// 정본 식에 넣을 사용자 테마 색. primitive 이름 → 색, 또는 테마 필드인 토큰의 전체 경로 → 그 필드 값.
/// 비어 있으면 DTCG 값을 쓴다.
type Inputs = HashMap<&'static str, HexColor>;

/// `path` 토큰의 `mode` 값을 계산한다. `inputs`에 `path`(테마 필드인 토큰의 전체 경로)가 있으면 그 값을
/// 먼저 돌려준다. 아니면 별칭과 var 참조를 따라가다 `inputs`에 있는 primitive를 만나면 DTCG 값 대신 그 색을 쓴다.
fn design_color(set: &TokenSet, path: &str, mode: ThemeMode, inputs: &Inputs) -> HexColor {
    design_exact(set, path, mode, inputs).round()
}

/// [`design_color`]의 반올림 전 값. color-mix의 항으로 들어가는 토큰은 이 값으로 섞는다.
fn design_exact(set: &TokenSet, path: &str, mode: ThemeMode, inputs: &Inputs) -> Exact {
    if let Some(input) = inputs.get(path) {
        return Exact::from(*input);
    }
    let token = set
        .get(path)
        .unwrap_or_else(|| panic!("{path} has no token"));
    if token.tier == Tier::Primitive
        && let Some(input) = inputs.get(token.name.as_str())
    {
        return Exact::from(*input);
    }
    let raw = match (mode, &token.latte) {
        (ThemeMode::Latte, Some(latte)) => latte.as_str(),
        _ => token.value.as_str(),
    };
    match dtcg::alias_target(raw) {
        Some(target) => design_exact(set, target, mode, inputs),
        None => exact_with(set, raw, mode, inputs),
    }
}

/// 반올림하지 않은 색. 알파를 곱한 채널(단위 1/255²)과 알파(단위 1/255)를 같은 분모 `den`으로 나눈 값이다.
/// 비율은 정수 퍼센트라 한 번 섞을 때마다 분모가 100배가 된다.
#[derive(Clone, Copy, Debug)]
struct Exact {
    premul: [u128; 3],
    alpha: u128,
    den: u128,
}

impl From<HexColor> for Exact {
    fn from(c: HexColor) -> Self {
        let a = u128::from(c.a());
        Exact {
            premul: [c.r(), c.g(), c.b()].map(|x| u128::from(x) * a),
            alpha: a,
            den: 1,
        }
    }
}

impl Exact {
    /// 분모를 `den`(이 값의 분모의 배수)으로 키운다.
    fn over(self, den: u128) -> Self {
        let k = den / self.den;
        Exact {
            premul: self.premul.map(|x| x * k),
            alpha: self.alpha * k,
            den,
        }
    }

    /// srgb color-mix: 앞 항 `p`%, 뒤 항 `100 - p`%로 알파를 곱한 값을 섞는다.
    fn mix(self, p: u64, other: Exact) -> Exact {
        let den = self.den.max(other.den);
        let (a, b) = (self.over(den), other.over(den));
        let (p, q) = (u128::from(p), u128::from(100 - p));
        Exact {
            premul: [0, 1, 2].map(|i| a.premul[i] * p + b.premul[i] * q),
            alpha: a.alpha * p + b.alpha * q,
            den: den * 100,
        }
    }

    /// 마지막 한 번의 반올림(.5는 올림). 섞은 알파가 0이면 CSS처럼 투명 검정이다.
    #[allow(clippy::disallowed_methods)] // reason: 정본 식 계산 결과를 조립하며 제품 색을 정의하지 않는다.
    fn round(self) -> HexColor {
        let round_div =
            |n: u128, d: u128| u8::try_from((2 * n + d) / (2 * d)).expect("8-bit result");
        if self.alpha == 0 {
            return HexColor::from_rgba(0, 0, 0, 0);
        }
        let ch = |i: usize| round_div(self.premul[i], self.alpha);
        HexColor::from_rgba(ch(0), ch(1), ch(2), round_div(self.alpha, self.den))
    }
}

/// color-mix 한 항: 색과 (있으면) 비율. 색은 `var(--tasty-…)`, `transparent`, 또는 hex다.
#[allow(clippy::disallowed_methods)] // reason: DTCG 식의 transparent 항을 계산값으로 조립하며 제품 색을 정의하지 않는다.
fn term(set: &TokenSet, s: &str, mode: ThemeMode, inputs: &Inputs) -> (Exact, Option<u64>) {
    if let Some(rest) = s.strip_prefix("transparent") {
        let r = rest.trim();
        return (
            Exact::from(HexColor::from_rgba(0, 0, 0, 0)),
            (!r.is_empty()).then(|| ratio(set, r, mode)),
        );
    }
    if s.starts_with('#') {
        let (hex, r) = s.split_once(' ').unwrap_or((s, ""));
        let r = r.trim();
        return (
            exact_with(set, hex, mode, inputs),
            (!r.is_empty()).then(|| ratio(set, r, mode)),
        );
    }
    let rest = s
        .strip_prefix("var(--tasty-")
        .unwrap_or_else(|| panic!("unsupported color term {s:?}"));
    let close = rest.find(')').expect("var closes");
    let color = design_exact(set, &var_path(set, &rest[..close]), mode, inputs);
    let r = rest[close + 1..].trim();
    (color, (!r.is_empty()).then(|| ratio(set, r, mode)))
}

/// DTCG 색 값 하나를 계산한다: hex, 또는 srgb color-mix(앞 항 비율 p, 뒤 항 1-p, 미리 곱한 alpha). 정수
/// 퍼센트와 정수 산술로 정확한 유리수 값을 구한 뒤 반올림한다(.5는 올림).
fn color(set: &TokenSet, raw: &str, mode: ThemeMode) -> HexColor {
    exact_with(set, raw, mode, &Inputs::new()).round()
}

/// [`color`]의 반올림 전 값. 정본 식의 primitive 자리에 `inputs`의 사용자 테마 색을 넣고, 항이 다른
/// color-mix 토큰이면 그 값도 반올림하지 않고 섞는다.
fn exact_with(set: &TokenSet, raw: &str, mode: ThemeMode, inputs: &Inputs) -> Exact {
    if raw.starts_with('#') {
        return Exact::from(HexColor::from_hex(raw).unwrap_or_else(|| panic!("bad hex {raw}")));
    }
    let inner = raw
        .strip_prefix("color-mix(")
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or_else(|| panic!("unsupported color {raw:?}"));
    let parts = split_top_level(inner);
    assert_eq!(parts.len(), 3, "{raw}");
    assert_eq!(parts[0], "in srgb", "{raw}");
    let (a, pa) = term(set, parts[1], mode, inputs);
    let (b, pb) = term(set, parts[2], mode, inputs);
    // 두 항 모두 비율이 있으면 CSS는 두 비율을 합이 1이 되게 정규화한다. 이 계산기는 한 항 비율만
    // 읽으므로 그런 식은 거짓 일치를 내지 않게 거부한다.
    let p = match (pa, pb) {
        (Some(p), None) => p,
        (None, Some(q)) => 100 - q,
        (None, None) => panic!("one term must carry the ratio: {raw}"),
        (Some(_), Some(_)) => {
            panic!("both terms carry a ratio, which this reader does not normalize: {raw}")
        }
    };
    a.mix(p, b)
}

type Accessor = fn(&Theme) -> HexColor;

fn assert_accessors_match(cases: &[(&str, Accessor)]) {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    for (mode, th) in [
        (ThemeMode::Mocha, theme(MOCHA_TOML_TEXT, false)),
        (ThemeMode::Latte, theme(LATTE_TOML_TEXT, true)),
    ] {
        for (path, accessor) in cases {
            let raw = resolve(&set, path, mode);
            assert_eq!(
                accessor(&th),
                color(&set, &raw, mode),
                "{path} {mode:?}: {raw}"
            );
        }
    }
}

/// semantic `tint-*-border`와 그 별칭인 component `tag-*-border`.
#[test]
fn tint_border_accessors_match_the_design_mix() {
    assert_accessors_match(&[
        ("semantic.tint-primary-border", Theme::tint_primary_border),
        ("semantic.tint-info-border", Theme::tint_info_border),
        ("semantic.tint-success-border", Theme::tint_success_border),
        ("semantic.tint-warning-border", Theme::tint_warning_border),
        (
            "semantic.tint-attention-border",
            Theme::tint_attention_border,
        ),
        ("semantic.tint-danger-border", Theme::tint_danger_border),
        ("semantic.tint-attached-border", Theme::tint_attached_border),
        ("component.tag-info-border", Theme::tag_info_border),
        ("component.tag-success-border", Theme::tag_success_border),
        ("component.tag-warning-border", Theme::tag_warning_border),
        (
            "component.tag-attention-border",
            Theme::tag_attention_border,
        ),
        ("component.tag-danger-border", Theme::tag_danger_border),
        ("component.tag-attached-border", Theme::tag_attached_border),
    ]);
}

/// workflow block 티어 채움 `workflow-*-block-bg`(상태색 55% + surface-raised).
#[test]
fn workflow_block_fill_accessors_match_the_design_mix() {
    assert_accessors_match(&[
        (
            "component.workflow-status-waiting-block-bg",
            Theme::workflow_status_waiting_block_bg,
        ),
        (
            "component.workflow-status-ready-block-bg",
            Theme::workflow_status_ready_block_bg,
        ),
        (
            "component.workflow-status-running-block-bg",
            Theme::workflow_status_running_block_bg,
        ),
        (
            "component.workflow-status-succeeded-block-bg",
            Theme::workflow_status_succeeded_block_bg,
        ),
        (
            "component.workflow-status-failed-block-bg",
            Theme::workflow_status_failed_block_bg,
        ),
        (
            "component.workflow-status-cancelled-block-bg",
            Theme::workflow_status_cancelled_block_bg,
        ),
        (
            "component.workflow-status-skipped-block-bg",
            Theme::workflow_status_skipped_block_bg,
        ),
        (
            "component.workflow-status-unknown-block-bg",
            Theme::workflow_status_unknown_block_bg,
        ),
        (
            "component.workflow-status-partially-failed-block-bg",
            Theme::workflow_status_partially_failed_block_bg,
        ),
        (
            "component.workflow-phase-awaiting-block-bg",
            Theme::workflow_phase_awaiting_block_bg,
        ),
    ]);
}

/// 시험 입력 `sky 36%, transparent`의 기대 알파(0.36 × 255 반올림). 제품 계수가 아니라 계산기 시험의 기대값이다.
const SKY_36_ALPHA: u8 = 92;

/// 계산기가 비율과 바탕을 실제로 읽는지 본다. 앞 항만 쓰거나 비율을 무시하면 두 값이 같아진다.
#[test]
fn the_mix_reader_weighs_both_terms() {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    let mode = ThemeMode::Mocha;
    let a = color(
        &set,
        "color-mix(in srgb, var(--tasty-color-sky) 55%, var(--tasty-color-black))",
        mode,
    );
    let b = color(
        &set,
        "color-mix(in srgb, var(--tasty-color-sky) 45%, var(--tasty-color-black))",
        mode,
    );
    let sky = color(&set, &resolve(&set, "primitive.color-sky", mode), mode);
    assert_ne!(a, b);
    assert_ne!(a, sky);
    let clear = color(
        &set,
        "color-mix(in srgb, var(--tasty-color-sky) 36%, transparent)",
        mode,
    );
    assert_eq!(clear, sky.with_alpha(SKY_36_ALPHA));
}

/// 두 항 모두에 비율이 있는 식은 계산하지 않고 멈춘다. 뒤 비율을 버리면 정본이 50:50으로 바뀌어도
/// 55:45로 계산해 거짓 일치가 난다.
#[test]
#[should_panic(expected = "both terms carry a ratio")]
fn the_mix_reader_rejects_a_ratio_on_both_terms() {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    color(
        &set,
        "color-mix(in srgb, var(--tasty-color-sky) 55%, var(--tasty-color-black) 55%)",
        ThemeMode::Mocha,
    );
}

/// page `ground-ink-rules.json`의 토큰 값: (계층, 이름) → 테마 이름 → 값.
fn rules_values() -> HashMap<(String, String), HashMap<String, String>> {
    let rules: Value = serde_json::from_str(GROUND_INK_JSON).expect("rules json must parse");
    rules["tokens"]
        .as_array()
        .expect("rules tokens")
        .iter()
        .filter_map(|t| {
            let values = t["values"].as_object()?;
            let key = (
                t["tier"].as_str()?.to_string(),
                t["name"].as_str()?.to_string(),
            );
            let values = values
                .iter()
                .map(|(theme, v)| (theme.clone(), v.as_str().expect("color value").to_string()))
                .collect();
            Some((key, values))
        })
        .collect()
}

/// page 규칙 값(`#rrggbb`, `#rrggbbaa`, `#rrggbb@0.35`)이 반올림 전 색과 같은지 page `compare_color`처럼 본다.
/// 채널은 반올림한 값, `@` 뒤 알파는 정확한 소수, hex 알파는 반올림한 바이트, 알파가 없으면 정확히 1과 비교한다.
fn rules_value_matches(value: &str, c: Exact) -> bool {
    let (hex, alpha_text) = match value.split_once('@') {
        Some((hex, alpha)) => (hex, Some(alpha)),
        None => (value, None),
    };
    let want = HexColor::from_hex(hex).unwrap_or_else(|| panic!("bad rules color {value}"));
    let got = c.round();
    let rgb = (got.r(), got.g(), got.b()) == (want.r(), want.g(), want.b());
    let alpha = match alpha_text {
        Some(text) => {
            let (int, frac) = text.split_once('.').unwrap_or((text, ""));
            let digits: u128 = format!("{int}{frac}").parse().expect("decimal alpha");
            let scale = 10u128.pow(u32::try_from(frac.len()).expect("short fraction"));
            c.alpha * scale == digits * 255 * c.den
        }
        None if hex.len() == 7 => c.alpha == 255 * c.den,
        None => got.a() == want.a(),
    };
    rgb && alpha
}

/// DTCG에서 값이나 Latte 값이 color-mix인 토큰 경로.
fn design_mix_paths(set: &TokenSet) -> Vec<String> {
    let mut paths: Vec<String> = set
        .iter()
        .filter(|t| {
            t.value.contains("color-mix(")
                || t.latte.as_deref().is_some_and(|l| l.contains("color-mix("))
        })
        .map(|t| t.path())
        .collect();
    paths.sort();
    paths
}

/// 계산기가 page 정본 계산과 같다. DTCG의 color-mix 토큰 전부를 Mocha·Latte에서 page `ground-ink-rules.json`
/// 값과 대조한다. 중첩 식(workflow block 채움이 raised 잉크 식을 섞는다)은 안쪽 결과를 반올림하면 page와 갈린다.
#[test]
fn the_mix_reader_matches_the_page_rules_values() {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    let rules = rules_values();
    let paths = design_mix_paths(&set);
    let mut bad = Vec::new();
    let mut checked = 0usize;
    for path in &paths {
        let (tier, name) = path.split_once('.').expect("tier.name");
        let values = rules
            .get(&(tier.to_string(), name.to_string()))
            .unwrap_or_else(|| panic!("{path} has no rules value"));
        for (mode, theme) in [(ThemeMode::Mocha, "mocha"), (ThemeMode::Latte, "latte")] {
            let want = values
                .get(theme)
                .unwrap_or_else(|| panic!("{path} has no {theme} rules value"));
            let got = design_exact(&set, path, mode, &Inputs::new());
            checked += 1;
            if !rules_value_matches(want, got) {
                bad.push(format!(
                    "{path} {theme}: reader {} rules {want}",
                    got.round().to_hex()
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(!paths.is_empty(), "no color-mix token was read");
    assert_eq!(checked, paths.len() * 2);
}

/// 사용자 테마의 완전히 투명한 강조색 `[accent] yellow`(알파 0).
const CLEAR_YELLOW: &str = "[accent]\nyellow = \"#f9e2af00\"\n";

/// 강조색이 완전히 투명하면 Tag 테두리는 정본 식처럼 투명 검정이다(강조색 RGB를 남기지 않는다).
#[test]
fn tint_border_of_a_clear_accent_is_transparent_black() {
    let th = user_theme(MOCHA_TOML_TEXT, false, CLEAR_YELLOW);
    let accent = th.accent_warning();
    assert_eq!(accent.a(), 0, "the user accent must stay clear");
    let expected = design_mix_with(
        "semantic.tint-warning-border",
        ThemeMode::Mocha,
        &[("accent-warning", accent)],
    );
    assert_eq!(expected.to_hex(), "#00000000");
    assert_eq!(th.tint_warning_border(), expected, "tint-warning-border");
    assert_eq!(th.tag_warning_border(), expected, "tag-warning-border");
}

/// 내장 테마 TOML 위에 사용자 테마 조각(`[accent]` 반투명 색 등)을 얹은 테마.
fn user_theme(base: &str, light: bool, overlay: &str) -> Theme {
    let mut colors = mocha_fallback_colors();
    for toml in [base, overlay] {
        let file = ThemeFile::parse(toml).expect("theme toml must parse");
        colors.apply_partial(&file.to_partial().0);
    }
    Theme::with_colors(colors, light)
}

/// 정본 식 `path`의 `var(--tasty-<name>)` 항을 사용자 테마 색으로 바꿔 계산한다.
fn design_mix_with(path: &str, mode: ThemeMode, vars: &[(&str, HexColor)]) -> HexColor {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    let mut raw = resolve(&set, path, mode);
    for (name, value) in vars {
        let var = format!("var(--tasty-{name})");
        assert!(raw.contains(&var), "{path}: {raw} has no {var}");
        raw = raw.replace(&var, &value.to_hex());
    }
    color(&set, &raw, mode)
}

/// 사용자 테마의 반투명 강조색 `[accent] yellow`(알파 128).
const TRANSLUCENT_YELLOW: &str = "[accent]\nyellow = \"#f9e2af80\"\n";
/// 사용자 테마의 반투명 강조색 `[accent] sky`(알파 128).
const TRANSLUCENT_SKY: &str = "[accent]\nsky = \"#89dceb80\"\n";
/// 알파 128 강조색을 `color-mix(… 36%, transparent)`로 낮춘 기대 알파(128 × 0.36 반올림).
const HALF_ALPHA_AT_TINT_BORDER: u8 = 46;
/// 알파 128 강조색 55%를 불투명 바탕에 섞은 기대 알파(128/255 × 0.55 + 0.45, × 255 반올림).
const HALF_ALPHA_AT_BLOCK_FILL: u8 = 185;

/// Tag 테두리는 반투명 강조색의 알파에 tint-border 비율을 곱한다(덮어쓰지 않는다).
#[test]
fn tint_border_multiplies_a_translucent_accent_alpha() {
    let th = user_theme(MOCHA_TOML_TEXT, false, TRANSLUCENT_YELLOW);
    let accent = th.accent_warning();
    assert_eq!(accent.a(), 128, "the user accent must stay translucent");
    let expected = design_mix_with(
        "semantic.tint-warning-border",
        ThemeMode::Mocha,
        &[("accent-warning", accent)],
    );
    assert_eq!(expected, accent.with_alpha(HALF_ALPHA_AT_TINT_BORDER));
    assert_eq!(th.tint_warning_border(), expected, "tint-warning-border");
    assert_eq!(th.tag_warning_border(), expected, "tag-warning-border");
}

/// workflow block 채움은 반투명 강조색의 알파를 color-mix 규칙대로 섞는다(바탕 알파를 그대로 쓰지 않는다).
#[test]
fn workflow_block_fill_mixes_a_translucent_accent_alpha() {
    let th = user_theme(MOCHA_TOML_TEXT, false, TRANSLUCENT_SKY);
    // block 채움은 보정 전 정본 잉크를 섞는다(공개 접근자는 바탕 대비로 옮긴 값일 수 있다).
    let accent = th.canonical_ink(InkTarget::AccentInfoRaised);
    let surface = th.surface_raised();
    assert_eq!(accent.a(), 128, "the user accent must stay translucent");
    assert_eq!(surface.a(), u8::MAX, "the block ground is opaque");
    let expected = design_mix_with(
        "component.workflow-status-ready-block-bg",
        ThemeMode::Mocha,
        &[("accent-info-raised", accent), ("surface-raised", surface)],
    );
    assert_eq!(expected.a(), HALF_ALPHA_AT_BLOCK_FILL);
    assert_eq!(th.workflow_status_ready_block_bg(), expected);
}

/// 정본 식 계산이 정확히 .5에 떨어지는 사용자 테마. 앞은 sky(알파 221)로 Ready block R이 120.5, 뒤는
/// sky(알파 1)와 surface0(알파 31)으로 알파가 14.5다. 정본 반올림은 둘 다 올린다.
const HALF_STEP_SKY: &str = "[accent]\nsky = \"#bcdcebdd\"\n";
const HALF_STEP_ALPHA: &str =
    "[accent]\nsky = \"#89dceb01\"\n[palette]\nsurface0 = \"#3132441f\"\n";
/// 위 두 입력의 정본 값(120.5 → 121, 14.5 → 15).
const HALF_STEP_RED: u8 = 121;
const HALF_STEP_ALPHA_BYTE: u8 = 15;
/// 불투명 두 색에서 R이 정확히 23.5인 사용자 테마(sky R 1, surface0 R 51). f32 보간은 23으로 내린다.
const HALF_STEP_OPAQUE: &str = "[accent]\nsky = \"#01dceb\"\n[palette]\nsurface0 = \"#333244\"\n";
/// 투명 sky와 알파 10 surface0으로 알파가 정확히 4.5인 사용자 테마. f64 비율 0.55로 계산하면 4로 내린다.
const HALF_STEP_FAINT_ALPHA: &str =
    "[accent]\nsky = \"#89dceb00\"\n[palette]\nsurface0 = \"#3132440a\"\n";
/// 위 두 입력의 정본 값(23.5 → 24, 4.5 → 5).
const HALF_STEP_OPAQUE_RED: u8 = 24;
const HALF_STEP_FAINT_ALPHA_BYTE: u8 = 5;
/// 강조색과 바탕이 모두 완전히 투명한 사용자 테마.
const CLEAR_SKY_AND_GROUND: &str =
    "[accent]\nsky = \"#89dceb00\"\n[palette]\nsurface0 = \"#31324400\"\n";

/// 사용자 테마의 Ready block 채움과 그 정본 식 계산값.
fn ready_block_against_design(overlay: &str) -> (HexColor, HexColor) {
    let th = user_theme(MOCHA_TOML_TEXT, false, overlay);
    let expected = design_mix_with(
        "component.workflow-status-ready-block-bg",
        ThemeMode::Mocha,
        &[
            (
                "accent-info-raised",
                th.canonical_ink(InkTarget::AccentInfoRaised),
            ),
            ("surface-raised", th.surface_raised()),
        ],
    );
    (th.workflow_status_ready_block_bg(), expected)
}

/// 정본 계산이 .5에 떨어지는 채널과 알파도 정본처럼 올린다.
#[test]
fn workflow_block_fill_rounds_half_steps_like_the_design_mix() {
    let (got, expected) = ready_block_against_design(HALF_STEP_SKY);
    assert_eq!(expected.r(), HALF_STEP_RED, "{}", expected.to_hex());
    assert_eq!(got, expected, "red half step");
    let (got, expected) = ready_block_against_design(HALF_STEP_ALPHA);
    assert_eq!(expected.a(), HALF_STEP_ALPHA_BYTE, "{}", expected.to_hex());
    assert_eq!(got, expected, "alpha half step");
}

/// 두 색이 불투명해도 정확한 .5 채널을 정본처럼 올린다(f32 보간은 23으로 내린다).
#[test]
fn workflow_block_fill_rounds_an_opaque_half_step_like_the_design_mix() {
    let (got, expected) = ready_block_against_design(HALF_STEP_OPAQUE);
    assert_eq!(expected.r(), HALF_STEP_OPAQUE_RED, "{}", expected.to_hex());
    assert_eq!(got, expected, "opaque red half step");
}

/// 정확히 4.5인 옅은 알파도 정본처럼 5로 올린다(f64 비율 0.55 계산은 4로 내린다).
#[test]
fn workflow_block_fill_rounds_a_faint_alpha_half_step_like_the_design_mix() {
    let (got, expected) = ready_block_against_design(HALF_STEP_FAINT_ALPHA);
    assert_eq!(
        expected.a(),
        HALF_STEP_FAINT_ALPHA_BYTE,
        "{}",
        expected.to_hex()
    );
    assert_eq!(got, expected, "faint alpha half step");
}

/// 강조색과 바탕이 모두 완전히 투명하면 block 채움은 정본 식처럼 투명 검정이다.
#[test]
fn workflow_block_fill_of_clear_inputs_is_transparent_black() {
    let (got, expected) = ready_block_against_design(CLEAR_SKY_AND_GROUND);
    assert_eq!(expected.to_hex(), "#00000000");
    assert_eq!(got, expected);
}

/// 생성기가 건너뛰는 color-mix 토큰과 그 수기 접근자 전부. 테마 필드인 `search-match-bg`·
/// `search-match-active-bg`는 접근자 식이 아니라 넣지 않는다.
const MIX_ACCESSORS: &[(&str, Accessor)] = &[
    (
        "semantic.search-match-active-selected-bg",
        Theme::search_match_active_selected_bg,
    ),
    ("semantic.text-on-active", Theme::text_on_active),
    ("semantic.accent-data-strong", Theme::accent_data_strong),
    ("semantic.accent-warning-glyph", Theme::accent_warning_glyph),
    ("semantic.accent-danger-raised", Theme::accent_danger_raised),
    (
        "semantic.accent-warning-raised",
        Theme::accent_warning_raised,
    ),
    (
        "semantic.accent-attention-raised",
        Theme::accent_attention_raised,
    ),
    ("semantic.accent-info-raised", Theme::accent_info_raised),
    (
        "semantic.accent-primary-on-active",
        Theme::accent_primary_on_active,
    ),
    (
        "semantic.accent-warning-on-active",
        Theme::accent_warning_on_active,
    ),
    (
        "semantic.accent-success-on-active",
        Theme::accent_success_on_active,
    ),
    (
        "semantic.accent-danger-on-active",
        Theme::accent_danger_on_active,
    ),
    (
        "semantic.accent-agent-on-active",
        Theme::accent_agent_on_active,
    ),
    (
        "semantic.accent-attached-on-active",
        Theme::accent_attached_on_active,
    ),
    (
        "semantic.accent-attached-raised",
        Theme::accent_attached_raised,
    ),
    ("semantic.accent-success-ink", Theme::accent_success_ink),
    ("semantic.notify-warning-fill", Theme::notify_warning_fill),
    ("semantic.border-control", Theme::border_control),
    ("semantic.text-on-active-hover", Theme::text_on_active_hover),
    (
        "semantic.accent-primary-raised",
        Theme::accent_primary_raised,
    ),
    ("semantic.accent-agent-raised", Theme::accent_agent_raised),
    ("semantic.accent-move-raised", Theme::accent_move_raised),
    (
        "semantic.accent-primary-strong",
        Theme::accent_primary_strong,
    ),
    ("semantic.accent-info-strong", Theme::accent_info_strong),
    (
        "semantic.accent-success-strong",
        Theme::accent_success_strong,
    ),
    (
        "semantic.accent-warning-strong",
        Theme::accent_warning_strong,
    ),
    (
        "semantic.accent-attention-strong",
        Theme::accent_attention_strong,
    ),
    ("semantic.accent-danger-strong", Theme::accent_danger_strong),
    ("semantic.accent-agent-strong", Theme::accent_agent_strong),
    (
        "semantic.accent-attached-strong",
        Theme::accent_attached_strong,
    ),
    (
        "semantic.accent-info-on-active",
        Theme::accent_info_on_active,
    ),
    (
        "semantic.accent-attention-on-active",
        Theme::accent_attention_on_active,
    ),
    (
        "semantic.accent-move-on-active",
        Theme::accent_move_on_active,
    ),
    ("semantic.accent-success-fill", Theme::accent_success_fill),
    ("semantic.tint-primary-bg", Theme::tint_primary_bg),
    ("semantic.tint-info-bg", Theme::tint_info_bg),
    ("semantic.tint-success-bg", Theme::tint_success_bg),
    ("semantic.tint-warning-bg", Theme::tint_warning_bg),
    ("semantic.tint-danger-bg", Theme::tint_danger_bg),
    ("semantic.tint-agent-bg", Theme::tint_agent_bg),
    ("semantic.tint-primary-border", Theme::tint_primary_border),
    ("semantic.tint-info-border", Theme::tint_info_border),
    ("semantic.tint-success-border", Theme::tint_success_border),
    ("semantic.tint-warning-border", Theme::tint_warning_border),
    (
        "semantic.tint-attention-border",
        Theme::tint_attention_border,
    ),
    ("semantic.tint-danger-border", Theme::tint_danger_border),
    ("semantic.tint-attached-border", Theme::tint_attached_border),
    ("component.plugin-avatar-bg", Theme::plugin_avatar_bg),
    (
        "component.plugin-avatar-border",
        Theme::plugin_avatar_border,
    ),
    (
        "component.preset-split-zone-bg",
        Theme::preset_split_zone_bg,
    ),
    (
        "component.workflow-status-running-bg",
        Theme::workflow_status_running_bg,
    ),
    (
        "component.workflow-status-failed-bg",
        Theme::workflow_status_failed_bg,
    ),
    (
        "component.workflow-status-unknown-bg",
        Theme::workflow_status_unknown_bg,
    ),
    (
        "component.workflow-status-partially-failed-bg",
        Theme::workflow_status_partially_failed_bg,
    ),
    (
        "component.workflow-phase-awaiting-bg",
        Theme::workflow_phase_awaiting_bg,
    ),
    (
        "component.workflow-status-waiting-block-bg",
        Theme::workflow_status_waiting_block_bg,
    ),
    (
        "component.workflow-status-ready-block-bg",
        Theme::workflow_status_ready_block_bg,
    ),
    (
        "component.workflow-status-running-block-bg",
        Theme::workflow_status_running_block_bg,
    ),
    (
        "component.workflow-status-succeeded-block-bg",
        Theme::workflow_status_succeeded_block_bg,
    ),
    (
        "component.workflow-status-failed-block-bg",
        Theme::workflow_status_failed_block_bg,
    ),
    (
        "component.workflow-status-cancelled-block-bg",
        Theme::workflow_status_cancelled_block_bg,
    ),
    (
        "component.workflow-status-skipped-block-bg",
        Theme::workflow_status_skipped_block_bg,
    ),
    (
        "component.workflow-status-unknown-block-bg",
        Theme::workflow_status_unknown_block_bg,
    ),
    (
        "component.workflow-status-partially-failed-block-bg",
        Theme::workflow_status_partially_failed_block_bg,
    ),
    (
        "component.workflow-phase-awaiting-block-bg",
        Theme::workflow_phase_awaiting_block_bg,
    ),
    (
        "component.workflow-runner-stalled-border",
        Theme::workflow_runner_stalled_border,
    ),
    (
        "component.workflow-runner-stalled-bg",
        Theme::workflow_runner_stalled_bg,
    ),
    (
        "component.workflow-runner-crashed-border",
        Theme::workflow_runner_crashed_border,
    ),
    (
        "component.workflow-runner-crashed-bg",
        Theme::workflow_runner_crashed_bg,
    ),
    ("component.workflow-cycle-bg", Theme::workflow_cycle_bg),
    (
        "component.workflow-cycle-border",
        Theme::workflow_cycle_border,
    ),
    (
        "component.explorer-drop-target-bg",
        Theme::explorer_drop_target_bg,
    ),
    (
        "component.file-drop-overlay-bg",
        Theme::file_drop_overlay_bg,
    ),
    (
        "component.file-drop-overlay-border",
        Theme::file_drop_overlay_border,
    ),
    ("component.explorer-marquee-bg", Theme::explorer_marquee_bg),
    (
        "component.explorer-marquee-border",
        Theme::explorer_marquee_border,
    ),
    ("component.approval-danger-bg", Theme::approval_danger_bg),
    ("component.tab-bg-hover", Theme::tab_bg_hover),
    (
        "component.fp-host-badge-border",
        Theme::fp_host_badge_border,
    ),
    (
        "component.tutorial-marker-glow-inner",
        Theme::tutorial_marker_glow_inner,
    ),
    (
        "component.tutorial-marker-glow-outer",
        Theme::tutorial_marker_glow_outer,
    ),
    (
        "component.tutorial-topic-selected-border",
        Theme::tutorial_topic_selected_border,
    ),
];

/// 이 표가 다루지 않는 color-mix 토큰과 그 사유. 표와 합쳐 DTCG의 color-mix 토큰 전부가 된다.
const MIX_TOKENS_WITHOUT_ACCESSOR: &[&str] = &[
    // 테마 필드(사용자 테마 TOML 값)라 정본 식이 아니라 사용자 값을 쓴다.
    "semantic.search-match-bg",
    "semantic.search-match-active-bg",
    // brand 채움·광채 계열은 정본(`dtcg/SOURCE` 커밋의 page)에서도 semantic.css 정의뿐이고 갤러리 화면이 쓰지
    // 않는다. 앱에도 그리는 자리가 없어 접근자를 두지 않는다. 쓰는 화면이 생기면 접근자를 만들고 위 표로 옮긴다.
    "semantic.brand-fill-hover",
    "semantic.brand-fill-press",
    "semantic.brand-wash",
    "semantic.brand-tint",
    "semantic.brand-glow",
    // 주소 칸 포커스·invalid 후광도 정본에서 components.css 정의뿐이고 갤러리 화면이 쓰지 않는다. 앱 주소 칸
    // (`html_address_bar`)은 공용 Input의 포커스·invalid 모양을 쓰므로 그리는 자리가 없다.
    "component.address-field-focus-halo",
    "component.address-field-invalid-halo",
];

/// DTCG의 color-mix 토큰이 위 두 표에 빠짐없이, 한 번씩 들어 있다.
#[test]
fn every_design_mix_token_is_listed_once() {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    let design = design_mix_paths(&set);
    let mut listed: Vec<String> = MIX_ACCESSORS
        .iter()
        .map(|(p, _)| (*p).to_string())
        .chain(MIX_TOKENS_WITHOUT_ACCESSOR.iter().map(|p| (*p).to_string()))
        .collect();
    listed.sort();
    assert_eq!(listed, design);
}

/// 사용자 테마 색을 정본 식의 primitive 자리에 넣는 대응: primitive 이름, 테마 TOML 절과 키, Theme 필드.
/// 내장 테마에서는 각 색이 DTCG primitive 값과 같다(`primitive_inputs_name_the_builtin_palette`).
type Field = fn(&Theme) -> HexColor;
const PALETTE: &[(&str, &str, &str, Field)] = &[
    ("color-neutral-0", "palette", "crust", |t| t.crust),
    ("color-neutral-100", "palette", "mantle", |t| t.mantle),
    ("color-neutral-200", "palette", "base", |t| t.base),
    ("color-neutral-300", "palette", "surface0", |t| t.surface0),
    ("color-neutral-400", "palette", "surface1", |t| t.surface1),
    ("color-neutral-500", "palette", "surface2", |t| t.surface2),
    ("color-neutral-600", "palette", "overlay0", |t| t.overlay0),
    ("color-neutral-700", "palette", "overlay1", |t| t.overlay1),
    ("color-neutral-800", "palette", "overlay2", |t| t.overlay2),
    ("color-neutral-900", "palette", "subtext0", |t| t.subtext0),
    ("color-neutral-1000", "palette", "subtext1", |t| t.subtext1),
    ("color-neutral-1100", "palette", "text", |t| t.text),
    ("color-blue", "accent", "blue", |t| t.blue),
    ("color-green", "accent", "green", |t| t.green),
    ("color-red", "accent", "red", |t| t.red),
    ("color-yellow", "accent", "yellow", |t| t.yellow),
    ("color-peach", "accent", "peach", |t| t.peach),
    ("color-mauve", "accent", "mauve", |t| t.mauve),
    ("color-teal", "accent", "teal", |t| t.teal),
    ("color-sky", "accent", "sky", |t| t.sky),
    ("color-lavender", "accent", "lavender", |t| t.lavender),
    ("color-flamingo", "accent", "flamingo", |t| t.flamingo),
    ("color-pink", "accent", "pink", |t| t.pink),
    ("color-maroon", "accent", "maroon", |t| t.maroon),
    ("color-rosewater", "accent", "rosewater", |t| t.rosewater),
];

fn primitive_inputs(th: &Theme) -> Inputs {
    PALETTE
        .iter()
        .map(|(name, _, _, field)| (*name, field(th)))
        .collect()
}

/// 테마 필드인 토큰(사용자 테마 TOML 값). 이 토큰을 별칭으로 읽는 식은 정본 식 대신 필드 값을 쓴다.
const THEME_FIELD_TOKENS: &[(&str, Field)] = &[("semantic.search-match-active-bg", |t| {
    t.search_match_active_bg
})];

/// 사용자 테마의 팔레트·강조색과 테마 필드 값.
fn user_inputs(th: &Theme) -> Inputs {
    let mut inputs = primitive_inputs(th);
    inputs.extend(
        THEME_FIELD_TOKENS
            .iter()
            .map(|(path, field)| (*path, field(th))),
    );
    inputs
}

/// 토큰 경로가 바탕 대비 보정 대상 잉크면 그 대상.
fn ink_target(path: &str) -> Option<InkTarget> {
    let name = path.rsplit('.').next()?.replace('-', "_");
    InkTarget::ALL.into_iter().find(|t| t.name() == name)
}

/// 보정 대상의 공개 값이 정본과 다르면 기록에 그 값으로 맞춘 항목이 있어야 한다.
fn unrecorded_fit(th: &Theme, target: InkTarget, public: HexColor) -> Option<String> {
    let recorded = th.ink_fit_record().iter().any(|entry| {
        entry.target == target
            && matches!(entry.outcome, InkFitOutcome::Fitted { value, .. } if value == public)
    });
    (public != th.canonical_ink(target) && !recorded).then(|| {
        format!(
            "{}: public {} differs from the canonical value without a fit record",
            target.name(),
            public.to_hex()
        )
    })
}

/// 표의 접근자 값이 정본 식 계산값과 다른 자리를 모은다. 바탕 대비 보정 대상은 정본 값을 비교하고,
/// 공개 값은 기록에 맞춘 값으로 남았는지 따로 본다.
fn mix_mismatches(th: &Theme, mode: ThemeMode, inputs: &Inputs) -> Vec<String> {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    MIX_ACCESSORS
        .iter()
        .flat_map(|(path, accessor)| {
            let want = design_color(&set, path, mode, inputs);
            let public = accessor(th);
            let target = ink_target(path);
            let got = target.map_or(public, |t| th.canonical_ink(t));
            let fit = target.and_then(|t| unrecorded_fit(th, t, public));
            let mix = (got != want).then(|| {
                format!(
                    "{path} {mode:?}: app {} design {}",
                    got.to_hex(),
                    want.to_hex()
                )
            });
            mix.into_iter().chain(fit)
        })
        .collect()
}

/// 내장 Mocha·Latte에서 모든 color-mix 접근자가 정본 식 계산값과 같다.
#[test]
fn every_mix_accessor_matches_the_design_mix_in_the_builtin_themes() {
    let mut bad = mix_mismatches(
        &theme(MOCHA_TOML_TEXT, false),
        ThemeMode::Mocha,
        &Inputs::new(),
    );
    bad.extend(mix_mismatches(
        &theme(LATTE_TOML_TEXT, true),
        ThemeMode::Latte,
        &Inputs::new(),
    ));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 내장 테마의 팔레트 색이 대응하는 DTCG primitive와 같다(대응표 자체의 시험).
#[test]
fn primitive_inputs_name_the_builtin_palette() {
    let set = dtcg::parse(DTCG_JSON).expect("vendor json must parse");
    for (mode, th) in [
        (ThemeMode::Mocha, theme(MOCHA_TOML_TEXT, false)),
        (ThemeMode::Latte, theme(LATTE_TOML_TEXT, true)),
    ] {
        for (name, input) in primitive_inputs(&th) {
            let path = format!("primitive.{name}");
            assert_eq!(
                design_color(&set, &path, mode, &Inputs::new()),
                input,
                "{path} {mode:?}"
            );
        }
    }
}

/// 내장 테마의 팔레트·강조색을 모두 반투명으로 바꾼 사용자 테마. 색마다 알파를 달리해 앞 항·뒤 항
/// 알파를 섞는 자리가 서로 다른 값을 낸다.
fn translucent_user_theme(base: &str, light: bool) -> Theme {
    let builtin = theme(base, light);
    let mut overlay = String::new();
    for section in ["palette", "accent"] {
        overlay.push_str(&format!("[{section}]\n"));
        for (i, (_, _, key, field)) in PALETTE
            .iter()
            .enumerate()
            .filter(|(_, (_, s, _, _))| *s == section)
        {
            let alpha = TRANSLUCENT_ALPHA_FIRST + TRANSLUCENT_ALPHA_STEP * i as u8;
            let color = field(&builtin).with_alpha(alpha).to_hex();
            overlay.push_str(&format!("{key} = \"{color}\"\n"));
        }
    }
    user_theme(base, light, &overlay)
}

/// 반투명 사용자 테마의 첫 색 알파와 색마다 더하는 폭(25색 → 40..=232).
const TRANSLUCENT_ALPHA_FIRST: u8 = 40;
const TRANSLUCENT_ALPHA_STEP: u8 = 8;

/// 팔레트·강조색이 모두 반투명인 사용자 테마에서도 모든 color-mix 접근자가 정본 식 계산값과 같다.
#[test]
fn every_mix_accessor_matches_the_design_mix_for_a_translucent_user_theme() {
    let mut bad = Vec::new();
    for (base, light, mode) in [
        (MOCHA_TOML_TEXT, false, ThemeMode::Mocha),
        (LATTE_TOML_TEXT, true, ThemeMode::Latte),
    ] {
        let th = translucent_user_theme(base, light);
        assert!(
            th.accent_info().a() < u8::MAX,
            "the user accent must stay translucent"
        );
        bad.extend(mix_mismatches(&th, mode, &user_inputs(&th)));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
