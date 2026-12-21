//! 맞춤이 재는 바탕 합성이 page 기록과 같은지 본다. page는 소수 알파 층을 토큰이 주는 알파 그대로
//! 합성해 `grounds[].values`와 대비를 기록한다(`RULES.md` measure.alpha). 앱은 그 합성과 그리는 값(n/255)
//! 합성 두 가지로 재고, 두 바탕 모두에서 등급을 넘어야 칸이 통과한다.
#![allow(clippy::disallowed_methods)] // reason: 대비 판정용 합성 색과 시험 팔레트 색을 만든다.

use serde_json::Value;
use tasty_themes::{LATTE_TOML_TEXT, MOCHA_TOML_TEXT, ThemeFile, mocha_fallback_colors};
use tasty_type_appearance::color::HexColor;
use tasty_type_appearance::generated_ink_grounds::{CELLS, GROUNDS};
use tasty_type_appearance::ink_fit::{InkFitOutcome, InkTarget, Layer};
use tasty_type_appearance::theme::Theme;

const RULES_JSON: &str = include_str!("../../../tasty-design-tokens/dtcg/ground-ink-rules.json");

fn rules() -> Value {
    serde_json::from_str(RULES_JSON).expect("ground-ink-rules.json")
}

fn builtin(toml: &str, is_light: bool) -> Theme {
    let mut colors = mocha_fallback_colors();
    let file = ThemeFile::parse(toml).expect("theme toml");
    colors.apply_partial(&file.to_partial().0);
    Theme::with_colors(colors, is_light)
}

/// (page 테마 키, 내장 Theme).
fn builtins() -> [(&'static str, Theme); 2] {
    [
        ("mocha", builtin(MOCHA_TOML_TEXT, false)),
        ("latte", builtin(LATTE_TOML_TEXT, true)),
    ]
}

fn hex(s: &str) -> HexColor {
    HexColor::from_hex(s).unwrap_or_else(|| panic!("{s}"))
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

fn contrast(a: HexColor, b: HexColor) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// page 바탕 id마다 (테마, 앱 토큰 알파 합성, 앱 n/255 합성, 정본 값).
fn ground_rows() -> Vec<(String, &'static str, HexColor, HexColor, HexColor)> {
    let rules = rules();
    let themes = builtins();
    let mut out = Vec::new();
    for g in rules["grounds"].as_array().expect("grounds") {
        let id = g["id"].as_str().expect("id");
        for (key, th) in &themes {
            let (token, rounded) = th
                .ink_ground(id)
                .unwrap_or_else(|| panic!("{id}: 칸 표에 없다"));
            let recorded = hex(g["values"][*key].as_str().expect("value"));
            out.push((id.to_string(), *key, token, rounded, recorded));
        }
    }
    out
}

/// 정본 값과 다른 행의 (바탕 id, 테마, 앱 값, 정본 값).
fn differ(pick: fn(HexColor, HexColor) -> HexColor) -> Vec<String> {
    ground_rows()
        .into_iter()
        .filter(|(_, _, t, r, rec)| pick(*t, *r) != *rec)
        .map(|(id, key, t, r, rec)| {
            format!("{id} {key} {} != {}", pick(t, r).to_hex(), rec.to_hex())
        })
        .collect()
}

/// 그 테마에서 사용자가 준 반투명 필드(`search_match_bg`·`search_match_active_bg`)를 맨 위에 둔 바탕.
/// 칸 표 층으로 가린다: 토큰 알파 읽기가 없는 반투명 층(`Layer::Read`)이거나, 토큰 알파 읽기가 준 필드를
/// 100% 그대로 돌려주는 층(다크의 선택 위 현재 매치)이다. 라이트의 선택 위 현재 매치는 노랑 80%라 아니다.
/// 앱은 준 값(n/255)으로만 재고, page는 내장 테마에서 같은 토큰을 노랑 × 비율(소수 알파)로 기록한다.
fn on_a_given_field(th: &Theme, id: &str) -> bool {
    let (_, layer, parent) = GROUNDS
        .iter()
        .find(|(g, _, _)| *g == id)
        .unwrap_or_else(|| panic!("{id}: 칸 표에 없는 바탕"));
    match layer {
        Layer::Read(_) => parent.is_some(),
        Layer::Mix(_, mix) => mix(th).1 == 100,
        Layer::Target(_) => false,
    }
}

/// `differ` 행(`<바탕 id> <테마> …`)이 준 필드 위 바탕인지.
fn row_on_a_given_field(row: &str) -> bool {
    let mut words = row.split(' ');
    let (id, key) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    let themes = builtins();
    let (_, th) = themes
        .iter()
        .find(|(k, _)| *k == key)
        .unwrap_or_else(|| panic!("{key}: 내장 테마가 아니다"));
    on_a_given_field(th, id)
}

/// 내장 Mocha·Latte의 바탕 105개를 토큰 알파로 합성하면 정본 `grounds[].values`와 같다. 다른 것은 준
/// 반투명 필드를 올린 바탕 8개뿐이다(테마 파일이 노랑 × 비율을 n/255 hex로 준다). n/255로만 합성하면
/// 소수 알파 층을 올린 바탕 76개가 채널 1단계씩 어긋난다(대조값).
#[test]
fn builtin_grounds_match_the_recorded_values() {
    let rows = ground_rows();
    assert_eq!(rows.len(), 210);
    let token = differ(|t, _| t);
    let unexplained: Vec<&String> = token
        .iter()
        .filter(|row| !row_on_a_given_field(row))
        .collect();
    assert!(unexplained.is_empty(), "{unexplained:#?}");
    assert_eq!(token.len(), 8, "{token:#?}");
    let rounded = differ(|_, r| r);
    assert_eq!(rounded.len(), 76, "{rounded:#?}");
    let rounded_layers = rounded
        .iter()
        .filter(|row| !row_on_a_given_field(row))
        .count();
    assert_eq!(rounded_layers, 76 - 8, "{rounded:#?}");
}

/// 기록된 대비(`matrix`·`components`)를 정본 잉크 값과 앱의 토큰 알파 바탕으로 다시 재면 기록과 같다.
/// 기록은 소수 둘째 자리라 0.005 안이면 같다. 반투명 잉크(`#rrggbb@알파`)와 준 반투명 필드 위 칸은 따로
/// 세고 재지 않는다.
#[test]
fn builtin_contrasts_match_the_recorded_contrast() {
    let rules = rules();
    let themes = builtins();
    let inks: std::collections::BTreeMap<&str, &Value> = rules["tokens"]
        .as_array()
        .expect("tokens")
        .iter()
        .filter_map(|t| Some((t["name"].as_str()?, &t["values"])))
        .collect();
    let (mut same, mut skipped, mut given, mut translucent) = (0usize, 0usize, 0usize, 0usize);
    let mut off_rounded = 0usize;
    let mut off = Vec::new();
    for (key, ink_key) in [("matrix", "result"), ("components", "token")] {
        for row in rules[key].as_array().expect("rows") {
            let (Some(ink), Some(ground)) = (row[ink_key].as_str(), row["ground"].as_str()) else {
                continue;
            };
            for (theme, th) in &themes {
                let (Some(rec), Some(value)) = (
                    row["contrast"][*theme].as_f64(),
                    inks.get(ink).and_then(|v| v[*theme].as_str()),
                ) else {
                    skipped += 1;
                    continue;
                };
                let (bg, rounded) = th
                    .ink_ground(ground)
                    .unwrap_or_else(|| panic!("{ground}: 칸 표에 없는 바탕"));
                if on_a_given_field(th, ground) {
                    given += 1;
                    continue;
                }
                if value.contains('@') {
                    translucent += 1;
                    continue;
                }
                let ratio = contrast(hex(value), bg);
                if (contrast(hex(value), rounded) - rec).abs() > 0.005 + 1e-9 {
                    off_rounded += 1;
                }
                if (ratio - rec).abs() <= 0.005 + 1e-9 {
                    same += 1;
                } else {
                    off.push(format!(
                        "{key} {theme} {value} on {ground}: {ratio:.4} vs {rec}"
                    ));
                }
            }
        }
    }
    assert!(off.is_empty(), "{off:#?}");
    // 잰 칸·건넌 칸 수(page 기록이 바뀌면 함께 바뀐다). 건넌 칸은 대비 기록이나 잉크 값이 없는 칸이다.
    assert_eq!(
        (same, skipped, given, translucent),
        (5005, 5454, 33, 70),
        "same, skipped, given, translucent"
    );
    // n/255 바탕으로만 재면 기록과 다른 칸(대조값).
    assert_eq!(off_rounded, 1022);
}

/// 맞춤 칸 하나의 (토큰 알파 바탕, n/255 바탕, 등급).
fn target_cells(th: &Theme, target: InkTarget) -> Vec<(HexColor, HexColor, f64)> {
    CELLS
        .iter()
        .filter(|(t, _, _)| *t == target)
        .filter_map(|&(_, g, grade)| {
            let (token, rounded) = th.ink_ground(GROUNDS[usize::from(g)].0)?;
            Some((token, rounded, grade))
        })
        .collect()
}

/// 다크 내장 팔레트에서 green만 #cbcbcb로 바꾸면 `accent_success_ink`의 정본 값은 n/255 tint 바탕에서는
/// 모든 칸을 통과하지만 토큰 알파(0.12) 바탕 한 칸 이상에서 미달이다. 맞춤은 이 값을 옮기고, 옮긴 값은
/// 두 알파 바탕 모두에서 등급을 넘는다.
#[test]
fn a_cell_that_passes_only_with_the_rounded_alpha_is_still_fitted() {
    let mut colors = mocha_fallback_colors();
    let file = ThemeFile::parse(MOCHA_TOML_TEXT).expect("theme toml");
    colors.apply_partial(&file.to_partial().0);
    colors.green = hex("#cbcbcb");
    let th = Theme::with_colors(colors, false);
    let target = InkTarget::AccentSuccessInk;
    let v = th.canonical_ink(target);
    assert_eq!(v.a(), u8::MAX);
    let cells = target_cells(&th, target);
    assert!(cells.iter().any(|(t, r, _)| t != r), "{cells:?}");
    assert!(cells.iter().all(|&(_, r, grade)| contrast(v, r) >= grade));
    assert!(cells.iter().any(|&(t, _, grade)| contrast(v, t) < grade));
    let entry = th
        .ink_fit_record()
        .iter()
        .find(|e| e.target == target)
        .expect("a record");
    let InkFitOutcome::Fitted { value, t, .. } = entry.outcome else {
        panic!("{:?}", entry.outcome);
    };
    assert!(t > 0);
    assert_eq!(th.accent_success_ink(), value);
    assert_ne!(value, v);
    assert!(
        cells
            .iter()
            .all(|&(tok, r, grade)| contrast(value, tok) >= grade && contrast(value, r) >= grade)
    );
}

/// 소수 알파 층의 그리는 값은 토큰 알파를 n/255로 반올림(.5는 올림)한 값이고 채널은 같다. 내장 두 테마와
/// U3 꼴의 사용자 팔레트에서 본다.
#[test]
fn the_painted_layer_is_the_token_alpha_rounded() {
    let mut user = mocha_fallback_colors();
    user.green = hex("#444444");
    user.blue = hex("#80808080");
    let mut themes: Vec<Theme> = builtins().into_iter().map(|(_, th)| th).collect();
    themes.push(Theme::with_colors(user.clone(), false));
    themes.push(Theme::with_colors(user, true));
    let mut mixes = 0usize;
    for th in &themes {
        for (id, layer, _) in GROUNDS {
            let Layer::Mix(read, mix) = layer else {
                continue;
            };
            mixes += 1;
            let (painted, (c, percent)) = (read(th), mix(th));
            let alpha = (u32::from(c.a()) * u32::from(percent) * 2 + 100) / 200;
            assert_eq!(u32::from(painted.a()), alpha, "{id}");
            if painted.a() > 0 {
                assert_eq!(
                    (painted.r(), painted.g(), painted.b()),
                    (c.r(), c.g(), c.b()),
                    "{id}"
                );
            }
        }
    }
    assert_eq!(mixes, 67 * 4);
}

/// 토큰 알파 합성이 정확히 반 단계인 채널을 올린다. blue `#a5a5a533`, crust `#282828`이면 `split-zone@crust`
/// 토큰 알파는 51/255 × 22%이고 채널은 정확히 45.5라 46(`#2e2e2e`)이다. n/255(11/255) 합성은 `#2d2d2d`다.
/// 4.5 등급 후보 `#949494`는 n/255 바탕에서는 통과하고 토큰 알파 바탕에서는 미달이다.
#[test]
fn an_exact_half_step_rounds_up_on_the_token_alpha_ground() {
    let mut colors = mocha_fallback_colors();
    colors.blue = hex("#a5a5a533");
    colors.crust = hex("#282828");
    let th = Theme::with_colors(colors, false);
    let (token, rounded) = th.ink_ground("split-zone@crust").expect("split zone");
    assert_eq!(
        (token.to_hex(), rounded.to_hex()),
        ("#2e2e2e".into(), "#2d2d2d".into())
    );
    let candidate = hex("#949494");
    assert!(
        contrast(candidate, rounded) >= 4.5,
        "{}",
        contrast(candidate, rounded)
    );
    assert!(
        contrast(candidate, token) < 4.5,
        "{}",
        contrast(candidate, token)
    );
}
