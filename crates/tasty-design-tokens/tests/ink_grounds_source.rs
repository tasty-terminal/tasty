//! 파생 잉크 칸 표(`generated_ink_grounds.rs`)를 생성기를 거치지 않고 page 원본 JSON과 대조한다.
//! 원본의 matrix·components 칸을 DTCG 순수 별칭과 잉크 별칭 표로 접어 (접근자, 바탕, 등급) 쌍을 만들고,
//! 대상 접근자 쌍이 생성 표의 칸과 같은지, 고정색 보호 칸이 생성 표와 같은지 본다.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use tasty_design_tokens::dtcg::{INK_ALIASES, INK_FIT_NON_TARGETS, INK_FIT_TARGETS};
use tasty_design_tokens::{DTCG_JSON, GROUND_INK_JSON};
use tasty_themes::{MOCHA_TOML_TEXT, ThemeFile, mocha_fallback_colors};
use tasty_type_appearance::generated_ink_grounds::{CELLS, GROUNDS, PROTECTED};
use tasty_type_appearance::ink_fit::Layer;
use tasty_type_appearance::theme::Theme;

/// 앱 접근자가 없는 사용자 필드 잉크. 대상이 아니고 원본 집계에서도 뺀다.
const FIELD_INKS: [&str; 3] = [
    "search_match_active_fg",
    "surface_terminal_focused_fg",
    "surface_terminal_unfocused_fg",
];
/// 대상에서 뺀 잉크(`theme.rs` `text_on_accent` 문서).
const EXCLUDED: &str = "text_on_accent";
/// page 토큰 이름과 앱 접근자 이름이 다른 잉크 토큰.
const RENAMED: [(&str, &str); 1] = [("accent-attached", "border-attached")];
/// 순수 별칭을 따라갈 최대 깊이.
const MAX_ALIAS_DEPTH: usize = 16;

/// 원본에서 센 값(핀 `dtcg/SOURCE` a7d460b, 계획 E7).
const SOURCE_ACCESSORS: usize = 58;
const SOURCE_PAIRS: usize = 1_010;
const FIT_ACCESSORS: usize = 44;
const FIT_PAIRS: usize = 710;
const SUCCESS_INK_CELLS: usize = 48;
const BORDER_CONTROL_CELLS: usize = 6;

type Pair = (String, String, String);

fn rules() -> Value {
    serde_json::from_str(GROUND_INK_JSON).expect("ground-ink rules must parse")
}

fn tokens() -> Value {
    serde_json::from_str(DTCG_JSON).expect("vendor json must parse")
}

/// 앱이 아는 잉크 접근자 이름(대상, 대상 밖, 제외).
fn known() -> BTreeSet<&'static str> {
    INK_FIT_TARGETS
        .iter()
        .copied()
        .chain(INK_FIT_NON_TARGETS.iter().map(|(n, _)| *n))
        .chain([EXCLUDED])
        .collect()
}

/// page 토큰을 앱 접근자 이름까지 접는다. 앱이 아는 이름에 닿으면 멈추고, 아니면 DTCG 순수 별칭
/// `{semantic.x}`·`{component.x}`를 따라간다. 따라갈 별칭이 없으면 `None`이다.
fn fold(tokens: &Value, known: &BTreeSet<&str>, token: &str) -> Option<String> {
    let aliases: BTreeMap<&str, &str> = INK_ALIASES.iter().copied().collect();
    let mut name = token.to_string();
    for _ in 0..MAX_ALIAS_DEPTH {
        if let Some((_, to)) = RENAMED.iter().find(|(from, _)| *from == name) {
            name = (*to).to_string();
        }
        let mut snake = name.replace('-', "_");
        while let Some(to) = aliases.get(snake.as_str()) {
            snake = (*to).to_string();
        }
        if known.contains(snake.as_str()) {
            return Some(snake);
        }
        let value = ["semantic", "component"]
            .iter()
            .find_map(|tier| tokens[tier][&name]["$value"].as_str())?;
        let inner = value.strip_prefix('{')?.strip_suffix('}')?;
        let (tier, next) = inner.split_once('.')?;
        if tier == "primitive" {
            return None;
        }
        name = next.to_string();
    }
    None
}

fn grade_key(grade: f64) -> String {
    format!("{grade:.2}")
}

/// 원본의 등급 있는 칸 전부를 접은 (접근자, 바탕, 등급) 쌍. 금지 칸과 사용자 필드 잉크는 뺀다.
fn source_pairs() -> BTreeSet<Pair> {
    let (rules, tokens, known) = (rules(), tokens(), known());
    let grades: BTreeMap<&str, f64> = rules["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .filter_map(|r| Some((r["id"].as_str()?, r["grade"].as_f64()?)))
        .collect();
    let mut pairs = BTreeSet::new();
    for (key, ink_key) in [("matrix", "result"), ("components", "token")] {
        for row in rules[key].as_array().expect("rows") {
            let (Some(ink), Some(ground)) = (row[ink_key].as_str(), row["ground"].as_str()) else {
                continue;
            };
            let Some(grade) = row["role"].as_str().and_then(|r| grades.get(r)) else {
                continue;
            };
            if ink == "forbidden" {
                continue;
            }
            let name = fold(&tokens, &known, ink)
                .unwrap_or_else(|| panic!("{ink} does not fold to an app accessor"));
            if !FIELD_INKS.contains(&name.as_str()) {
                pairs.insert((name, ground.to_string(), grade_key(*grade)));
            }
        }
    }
    pairs
}

fn generated_pairs() -> BTreeSet<Pair> {
    CELLS
        .iter()
        .map(|&(target, ground, grade)| {
            (
                target.name().to_string(),
                GROUNDS[usize::from(ground)].0.to_string(),
                grade_key(grade),
            )
        })
        .collect()
}

/// 원본 집계와 피팅 쌍: 대상 쌍을 정렬한 집합이 생성 표의 칸 집합과 같다.
#[test]
fn the_generated_cells_are_the_source_pairs_of_the_fitted_inks() {
    let source = source_pairs();
    let accessors: BTreeSet<&str> = source.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(accessors.len(), SOURCE_ACCESSORS, "{accessors:?}");
    assert_eq!(source.len(), SOURCE_PAIRS);

    let targets: BTreeSet<&str> = INK_FIT_TARGETS.iter().copied().collect();
    let fitted: BTreeSet<Pair> = source
        .into_iter()
        .filter(|(n, _, _)| targets.contains(n.as_str()))
        .collect();
    let fitted_names: BTreeSet<&str> = fitted.iter().map(|(n, _, _)| n.as_str()).collect();
    assert_eq!(fitted_names.len(), FIT_ACCESSORS);
    assert_eq!(fitted.len(), FIT_PAIRS);
    assert!(!fitted_names.contains(EXCLUDED));

    let generated = generated_pairs();
    let missing: Vec<_> = fitted.difference(&generated).collect();
    let extra: Vec<_> = generated.difference(&fitted).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "missing {missing:?}\nextra {extra:?}"
    );

    let count = |name: &str| fitted.iter().filter(|(n, _, _)| n == name).count();
    assert_eq!(count("accent_success_ink"), SUCCESS_INK_CELLS);
    assert_eq!(count("border_control"), BORDER_CONTROL_CELLS);
}

/// 생성 표의 바탕 id와 부모가 원본 `grounds`와 같다. `track`은 부모가 없다.
#[test]
fn the_generated_grounds_follow_the_source_parents() {
    let rules = rules();
    let source: Vec<(String, Option<String>)> = rules["grounds"]
        .as_array()
        .expect("grounds")
        .iter()
        .map(|g| {
            let parent = g["parents"]
                .as_array()
                .and_then(|p| p.first())
                .and_then(Value::as_str);
            (
                g["id"].as_str().expect("id").to_string(),
                parent.map(str::to_string),
            )
        })
        .collect();
    let generated: Vec<(String, Option<String>)> = GROUNDS
        .iter()
        .map(|(id, _, parent)| {
            (
                (*id).to_string(),
                parent.map(|p| GROUNDS[usize::from(p)].0.to_string()),
            )
        })
        .collect();
    assert_eq!(generated, source);
    let track = generated.iter().find(|(id, _)| id == "track");
    assert_eq!(track, Some(&("track".to_string(), None)));
}

fn mocha() -> Theme {
    let mut colors = mocha_fallback_colors();
    let file = ThemeFile::parse(MOCHA_TOML_TEXT).expect("theme toml");
    colors.apply_partial(&file.to_partial().0);
    Theme::with_colors(colors, false)
}

fn layer(id: &str) -> Layer {
    GROUNDS
        .iter()
        .find(|(g, _, _)| *g == id)
        .map(|(_, layer, _)| *layer)
        .unwrap_or_else(|| panic!("no ground {id}"))
}

/// 직접 color-mix component 바탕은 수기 접근자를 읽는다.
#[test]
fn direct_mix_grounds_read_their_hand_accessors() {
    let th = mocha();
    for (id, want) in [
        ("approval", th.approval_danger_bg()),
        ("tab-hover", th.tab_bg_hover()),
    ] {
        match layer(id) {
            Layer::Read(read) => assert_eq!(read(&th), want, "{id}"),
            Layer::Target(t) => panic!("{id} reads the target {}", t.name()),
        }
    }
}

/// 고정색 보호 칸: 바탕이기도 한 대상 위에 놓이는 대상 밖 잉크 칸이 생성 표의 보호 칸과 같다.
#[test]
fn the_protected_cells_are_the_fixed_inks_on_a_ground_target() {
    let rules = rules();
    let parents: BTreeMap<String, Option<String>> = rules["grounds"]
        .as_array()
        .expect("grounds")
        .iter()
        .map(|g| {
            let parent = g["parents"]
                .as_array()
                .and_then(|p| p.first())
                .and_then(Value::as_str);
            (
                g["id"].as_str().expect("id").to_string(),
                parent.map(str::to_string),
            )
        })
        .collect();
    let ground_targets: BTreeSet<&str> = GROUNDS
        .iter()
        .filter(|(_, layer, _)| matches!(layer, Layer::Target(_)))
        .map(|(id, _, _)| *id)
        .collect();
    assert_eq!(
        ground_targets,
        BTreeSet::from(["track", "track-raised"]),
        "the grounds that are fitted inks"
    );
    let on_target = |ground: &str| {
        let mut cur = Some(ground.to_string());
        std::iter::from_fn(|| {
            let g = cur.take()?;
            cur = parents.get(&g).cloned().flatten();
            Some(g)
        })
        .take(MAX_ALIAS_DEPTH)
        .any(|g| ground_targets.contains(g.as_str()))
    };
    let targets: BTreeSet<&str> = INK_FIT_TARGETS.iter().copied().collect();
    let protected: BTreeSet<Pair> = source_pairs()
        .into_iter()
        .filter(|(n, g, _)| !targets.contains(n.as_str()) && on_target(g))
        .collect();
    let want = BTreeSet::from([(
        "control_thumb_raised".to_string(),
        "track-raised".to_string(),
        grade_key(3.0),
    )]);
    assert_eq!(protected, want);

    let th = mocha();
    let generated: Vec<(String, String)> = PROTECTED
        .iter()
        .map(|&(ink, g, grade)| {
            assert_eq!(ink(&th), th.control_thumb_raised(), "the protected ink");
            (GROUNDS[usize::from(g)].0.to_string(), grade_key(grade))
        })
        .collect();
    assert_eq!(
        generated,
        vec![("track-raised".to_string(), grade_key(3.0))]
    );
}

type Read = fn(&Theme) -> tasty_type_appearance::color::HexColor;

/// `INK_ALIASES`의 별칭 접근자와 그 사슬 끝 접근자.
const ALIAS_READS: [(&str, Read, Read); 11] = [
    (
        "accent_remote_raised",
        Theme::accent_remote_raised,
        Theme::accent_info_raised,
    ),
    (
        "accent_remote_strong",
        Theme::accent_remote_strong,
        Theme::accent_info_strong,
    ),
    (
        "accent_remote_on_active",
        Theme::accent_remote_on_active,
        Theme::accent_info_on_active,
    ),
    (
        "accent_route_raised",
        Theme::accent_route_raised,
        Theme::accent_attached_raised,
    ),
    (
        "accent_route_on_active",
        Theme::accent_route_on_active,
        Theme::accent_attached_on_active,
    ),
    (
        "accent_success_raised",
        Theme::accent_success_raised,
        Theme::accent_success_ink,
    ),
    (
        "scrollbar_thumb",
        Theme::scrollbar_thumb,
        Theme::border_control,
    ),
    (
        "scrollbar_thumb_hover",
        Theme::scrollbar_thumb_hover,
        Theme::text_muted_raised,
    ),
    (
        "scrollbar_thumb_raised",
        Theme::scrollbar_thumb_raised,
        Theme::border_control_raised,
    ),
    (
        "attention_completion_fg",
        Theme::attention_completion_fg,
        Theme::text_on_accent,
    ),
    (
        "attention_needs_input_fg",
        Theme::attention_needs_input_fg,
        Theme::notify_warning_fg,
    ),
];

/// 바탕·글자·강조색이 모두 거의 검정인 팔레트. 대상 대부분이 극 쪽으로 옮겨진다.
#[allow(clippy::disallowed_methods)] // reason: 시험용 거의 검정 팔레트.
fn near_black(light: bool) -> Theme {
    let mut c = mocha_fallback_colors();
    let fields = [
        &mut c.crust,
        &mut c.mantle,
        &mut c.base,
        &mut c.surface0,
        &mut c.surface1,
        &mut c.surface2,
        &mut c.overlay1,
        &mut c.subtext0,
        &mut c.subtext1,
        &mut c.text,
        &mut c.placeholder,
        &mut c.blue,
        &mut c.green,
        &mut c.red,
        &mut c.yellow,
        &mut c.sky,
        &mut c.mauve,
    ];
    for (r, f) in (1u8..).zip(fields) {
        *f = tasty_type_appearance::color::HexColor::from_rgb(r, 0, 0);
    }
    Theme::with_colors(c, light)
}

/// 잉크 별칭은 맞춘 뒤에도 사슬 끝 접근자와 같은 값을 돌려준다.
#[test]
fn ink_aliases_return_their_target_values() {
    let names: Vec<(&str, &str)> = INK_ALIASES.to_vec();
    let table: Vec<&str> = ALIAS_READS.iter().map(|(n, _, _)| *n).collect();
    assert_eq!(
        table,
        names.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        "the alias table follows INK_ALIASES"
    );
    let mut moved = 0;
    for light in [false, true] {
        let th = near_black(light);
        for ((name, alias, end), (_, to)) in ALIAS_READS.iter().zip(&names) {
            assert_eq!(alias(&th), end(&th), "{name} → {to} light={light}");
            let target = tasty_type_appearance::ink_fit::InkTarget::ALL
                .into_iter()
                .find(|t| t.name() == *to);
            moved += usize::from(target.is_some_and(|t| end(&th) != th.canonical_ink(t)));
        }
    }
    assert!(moved > 0, "some alias reads a moved ink");
}
