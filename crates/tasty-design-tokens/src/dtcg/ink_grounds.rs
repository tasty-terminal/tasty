//! 바탕·잉크 칸 규칙(`dtcg/ground-ink-rules.json`)에서 파생 잉크 대비 맞춤의 칸 표를 만든다.
//!
//! 잉크 토큰은 별칭을 따라 Theme 접근자 이름으로 접고, 수기 별칭 접근자는 [`INK_ALIASES`]로
//! 대상 접근자에 모은다. 대상([`INK_FIT_TARGETS`])의 허용 칸만 표에 넣는다. 대상 밖
//! 잉크([`INK_FIT_NON_TARGETS`])는 바탕이기도 한 대상 위에 놓일 때만 보호 칸으로 넣는다.
//! 대응을 찾지 못한 토큰이나 분류되지 않은 접근자는 오류로 돌려준다.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::accessor::{
    PREMULTIPLIED_SEMANTIC_COLORS, SEMANTIC_COLOR_ACCESSOR_GEN, SEMANTIC_COLOR_TO_THEME_ACCESSOR,
    chain_reaches_premultiplied,
};
use super::{Tier, Token, TokenSet, alias_target};

/// 대비를 맞추는 대상 잉크 접근자. 밝기 band 분기나 color-mix로 값을 만드는 접근자다.
pub const INK_FIT_TARGETS: &[&str] = &[
    "accent_success_ink",
    "accent_warning_glyph",
    "accent_danger_raised",
    "notify_warning_fg",
    "text_on_active",
    "accent_primary_on_active",
    "accent_warning_raised",
    "accent_attention_raised",
    "accent_info_raised",
    "text_muted",
    "accent_warning_on_active",
    "accent_success_on_active",
    "accent_danger_on_active",
    "accent_agent_on_active",
    "accent_attached_raised",
    "accent_attached_on_active",
    "border_control",
    "border_control_raised",
    "control_thumb",
    "text_on_active_hover",
    "text_quiet",
    "glyph_dim",
    "glyph_dim_raised",
    "status_idle",
    "accent_primary_raised",
    "accent_agent_raised",
    "accent_move_raised",
    "accent_primary_strong",
    "accent_info_strong",
    "accent_success_strong",
    "accent_warning_strong",
    "accent_attention_strong",
    "accent_danger_strong",
    "accent_agent_strong",
    "accent_attached_strong",
    "accent_info_on_active",
    "accent_attention_on_active",
    "accent_move_on_active",
    "vi_cursor_fg",
    "accent_data_strong",
    "search_match_active_unfocused_fg",
    "search_match_selected_fg",
    "text_secondary_raised",
    "text_muted_raised",
];

/// 등급 칸에 놓이지만 맞추지 않는 잉크 접근자와 그 사유.
pub const INK_FIT_NON_TARGETS: &[(&str, &str)] = &[
    ("text_primary", "사용자 필드"),
    ("text_secondary", "사용자 필드"),
    ("text_placeholder", "사용자 필드"),
    ("accent_primary", "사용자 필드"),
    ("accent_success", "사용자 필드"),
    ("accent_danger", "사용자 필드"),
    ("accent_agent", "사용자 필드"),
    ("border_attached", "사용자 필드"),
    ("accent_route", "사용자 필드의 별칭"),
    ("attention_completion", "사용자 필드의 별칭"),
    ("border_focus", "사용자 필드의 별칭"),
    ("control_thumb_raised", "고정색"),
    ("text_on_window_close", "고정색"),
    (
        "text_on_accent",
        "채움마다 필요한 극이 달라 값 하나로 맞출 수 없어 정본 값을 둔다",
    ),
    ("search_match_active_fg", "사용자 필드"),
    ("surface_terminal_focused_fg", "사용자 필드"),
    ("surface_terminal_unfocused_fg", "사용자 필드"),
];

/// 본문이 다른 접근자 하나를 부르는 수기 별칭 접근자 → 그 접근자.
pub const INK_ALIASES: &[(&str, &str)] = &[
    ("accent_remote_raised", "accent_info_raised"),
    ("accent_remote_strong", "accent_info_strong"),
    ("accent_remote_on_active", "accent_info_on_active"),
    ("accent_route_raised", "accent_attached_raised"),
    ("accent_route_on_active", "accent_attached_on_active"),
    ("accent_success_raised", "accent_success_ink"),
    ("scrollbar_thumb", "border_control"),
    ("scrollbar_thumb_hover", "text_muted_raised"),
    ("scrollbar_thumb_raised", "border_control_raised"),
    ("attention_completion_fg", "text_on_accent"),
    ("attention_needs_input_fg", "notify_warning_fg"),
];

/// 생성기 표(semantic 대응표·생성 component 접근자)로 읽지 못하는 토큰의 읽는 법.
#[derive(Clone, Copy)]
enum HandRead {
    /// `Theme`의 같은 이름 메서드.
    Method(&'static str),
    /// `Theme`의 필드.
    Field(&'static str),
    /// `Theme::surface(종류)`의 필드.
    Surface(&'static str, &'static str),
}

/// 수기 접근자·필드로 읽는 토큰. 토큰 이름(계층 없음) → 읽는 법.
const HAND_READS: &[(&str, HandRead)] = &[
    (
        "accent-agent-on-active",
        HandRead::Method("accent_agent_on_active"),
    ),
    (
        "accent-attached-on-active",
        HandRead::Method("accent_attached_on_active"),
    ),
    (
        "accent-attached-raised",
        HandRead::Method("accent_attached_raised"),
    ),
    (
        "accent-attached-strong",
        HandRead::Method("accent_attached_strong"),
    ),
    (
        "accent-attention-on-active",
        HandRead::Method("accent_attention_on_active"),
    ),
    (
        "accent-attention-raised",
        HandRead::Method("accent_attention_raised"),
    ),
    (
        "accent-attention-strong",
        HandRead::Method("accent_attention_strong"),
    ),
    (
        "accent-danger-on-active",
        HandRead::Method("accent_danger_on_active"),
    ),
    (
        "accent-primary-on-active",
        HandRead::Method("accent_primary_on_active"),
    ),
    (
        "accent-remote-on-active",
        HandRead::Method("accent_remote_on_active"),
    ),
    (
        "accent-route-on-active",
        HandRead::Method("accent_route_on_active"),
    ),
    (
        "accent-success-on-active",
        HandRead::Method("accent_success_on_active"),
    ),
    (
        "accent-warning-on-active",
        HandRead::Method("accent_warning_on_active"),
    ),
    (
        "attention-completion-fg",
        HandRead::Method("attention_completion_fg"),
    ),
    (
        "attention-needs-input-fg",
        HandRead::Method("attention_needs_input_fg"),
    ),
    (
        "attention-needs-input-fill",
        HandRead::Method("attention_needs_input_fill"),
    ),
    (
        "scrollbar-thumb-raised",
        HandRead::Method("scrollbar_thumb_raised"),
    ),
    (
        "search-match-active-unfocused-fg",
        HandRead::Method("search_match_active_unfocused_fg"),
    ),
    (
        "search-match-selected-fg",
        HandRead::Method("search_match_selected_fg"),
    ),
    (
        "search-match-active-selected-bg",
        HandRead::Method("search_match_active_selected_bg"),
    ),
    ("scrim-bg", HandRead::Method("scrim")),
    ("approval-danger-bg", HandRead::Method("approval_danger_bg")),
    ("tab-bg-hover", HandRead::Method("tab_bg_hover")),
    ("dag-cycle-bg", HandRead::Method("dag_cycle_bg")),
    (
        "dag-phase-awaiting-bg",
        HandRead::Method("dag_phase_awaiting_bg"),
    ),
    (
        "dag-runner-crashed-bg",
        HandRead::Method("dag_runner_crashed_bg"),
    ),
    (
        "dag-runner-stalled-bg",
        HandRead::Method("dag_runner_stalled_bg"),
    ),
    (
        "dag-status-failed-bg",
        HandRead::Method("dag_status_failed_bg"),
    ),
    (
        "dag-status-partially-failed-bg",
        HandRead::Method("dag_status_partially_failed_bg"),
    ),
    (
        "dag-status-running-bg",
        HandRead::Method("dag_status_running_bg"),
    ),
    (
        "dag-status-unknown-bg",
        HandRead::Method("dag_status_unknown_bg"),
    ),
    (
        "explorer-drop-target-bg",
        HandRead::Method("explorer_drop_target_bg"),
    ),
    (
        "explorer-marquee-bg",
        HandRead::Method("explorer_marquee_bg"),
    ),
    (
        "file-drop-overlay-bg",
        HandRead::Method("file_drop_overlay_bg"),
    ),
    ("plugin-avatar-bg", HandRead::Method("plugin_avatar_bg")),
    (
        "preset-split-zone-bg",
        HandRead::Method("preset_split_zone_bg"),
    ),
    ("selection-bg", HandRead::Field("selection_bg")),
    ("vi-cursor-bg", HandRead::Field("vi_cursor_bg")),
    ("search-match-bg", HandRead::Field("search_match_bg")),
    (
        "search-match-active-bg",
        HandRead::Field("search_match_active_bg"),
    ),
    (
        "search-match-active-fg",
        HandRead::Field("search_match_active_fg"),
    ),
    (
        "surface-terminal-focused-bg",
        HandRead::Surface("terminal", "focused_bg"),
    ),
    (
        "surface-terminal-focused-fg",
        HandRead::Surface("terminal", "focused_fg"),
    ),
    (
        "surface-terminal-unfocused-fg",
        HandRead::Surface("terminal", "unfocused_fg"),
    ),
];

/// 읽는 법 하나: `fn(&Theme) -> HexColor` 자리에 넣는 식과, 분류에 쓰는 접근자(또는 필드) 이름.
type Read = (String, String);

fn hand_read(name: &str) -> Option<Read> {
    let (_, read) = HAND_READS.iter().find(|(t, _)| *t == name)?;
    Some(match *read {
        HandRead::Method(m) => (format!("Theme::{m}"), m.to_string()),
        HandRead::Field(f) => (format!("|t| t.{f}"), f.to_string()),
        HandRead::Surface(kind, f) => (
            format!("|t| t.surface(\"{kind}\").{f}"),
            format!("surface_{kind}_{f}"),
        ),
    })
}

/// 메서드 이름 → 식. premultiplied 색은 straight로 돌린다.
fn method_read(name: &str, premul: bool) -> Read {
    let expr = if premul {
        format!("|t| t.{name}().unpremultiplied()")
    } else {
        format!("Theme::{name}")
    };
    (expr, name.to_string())
}

/// semantic 대응표로 읽는 법. 표의 식은 `name()`(메서드) 또는 필드 이름이다.
fn semantic_read(path: &str) -> Option<Read> {
    let premul = PREMULTIPLIED_SEMANTIC_COLORS.contains(&path);
    if let Some((_, f, _)) = SEMANTIC_COLOR_ACCESSOR_GEN
        .iter()
        .find(|(p, _, _)| *p == path)
    {
        return Some(method_read(f, premul));
    }
    let (_, expr) = SEMANTIC_COLOR_TO_THEME_ACCESSOR
        .iter()
        .find(|(p, _)| *p == path)?;
    Some(match expr.strip_suffix("()") {
        Some(m) => method_read(m, premul),
        None if premul => (
            format!("|t| t.{expr}.unpremultiplied()"),
            (*expr).to_string(),
        ),
        None => (format!("|t| t.{expr}"), (*expr).to_string()),
    })
}

/// 토큰 경로 하나를 그 자리에서 읽는 법(별칭을 더 따라가지 않는다).
fn read_here(set: &TokenSet, tok: &Token, generated: &BTreeSet<String>) -> Option<Read> {
    if let Some(r) = hand_read(&tok.name) {
        return Some(r);
    }
    if tok.tier == Tier::Semantic {
        return semantic_read(&tok.path());
    }
    let f = tok.name.replace('-', "_");
    generated
        .contains(&f)
        .then(|| method_read(&f, chain_reaches_premultiplied(set, tok)))
}

fn find_token<'a>(set: &'a TokenSet, token: &str) -> Option<&'a Token> {
    ["semantic", "component"]
        .iter()
        .find_map(|tier| set.get(&format!("{tier}.{token}")))
}

/// page 토큰(계층 없는 이름)을 처음 읽을 수 있는 접근자로 읽는다. 바탕 층에 쓴다.
fn first_read(set: &TokenSet, token: &str, generated: &BTreeSet<String>) -> Result<Read, String> {
    match find_token(set, token) {
        Some(tok) => read_here(set, tok, generated),
        None => hand_read(token),
    }
    .ok_or_else(|| format!("{token}: 읽는 접근자가 없다"))
}

/// page 토큰을 별칭 끝 접근자 이름으로 접는다. 생성 component 접근자는 별칭을 그대로 넘기므로 건너뛴다.
fn end_name(set: &TokenSet, token: &str) -> Result<String, String> {
    let Some(mut tok) = find_token(set, token) else {
        return hand_read(token)
            .map(|(_, n)| n)
            .ok_or_else(|| format!("{token}: 토큰도 수기 대응도 없다"));
    };
    for _ in 0..16 {
        let here = hand_read(&tok.name).or_else(|| {
            (tok.tier == Tier::Semantic)
                .then(|| semantic_read(&tok.path()))
                .flatten()
        });
        if let Some((_, name)) = here {
            return Ok(name);
        }
        match alias_target(&tok.value).and_then(|t| set.get(t)) {
            Some(next) if next.tier != Tier::Primitive => tok = next,
            _ => return Err(format!("{token}: {}에서 접근자를 찾지 못했다", tok.path())),
        }
    }
    Err(format!("{token}: 별칭 사슬이 끝나지 않는다"))
}

/// 접근자 이름을 대상으로 접는다. 대상이면 `Some(대상)`, 대상 밖이면 `None`, 분류가 없으면 오류.
fn classify(name: &str) -> Result<Option<&'static str>, String> {
    let base = INK_ALIASES
        .iter()
        .find(|(a, _)| *a == name)
        .map_or(name, |(_, b)| *b);
    if let Some(t) = INK_FIT_TARGETS.iter().find(|t| **t == base) {
        return Ok(Some(t));
    }
    if INK_FIT_NON_TARGETS.iter().any(|(n, _)| *n == base) {
        return Ok(None);
    }
    Err(format!("{name}: 대상·대상 밖 어느 목록에도 없다"))
}

/// page 바탕 하나: 맨 위 층과 부모.
struct Ground {
    id: String,
    top: Read,
    target: Option<&'static str>,
    parent: Option<String>,
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn grounds(
    set: &TokenSet,
    rules: &Value,
    generated: &BTreeSet<String>,
) -> Result<Vec<Ground>, String> {
    let list = rules["grounds"].as_array().ok_or("grounds 배열이 없다")?;
    list.iter()
        .map(|g| {
            let id = str_of(g, "id").ok_or("바탕 id가 없다")?.to_string();
            let token = str_of(g, "token").ok_or_else(|| format!("{id}: token이 없다"))?;
            let parents = g["parents"].as_array().map_or(&[][..], Vec::as_slice);
            if parents.len() > 1 {
                return Err(format!("{id}: 부모가 둘 이상이다"));
            }
            let parent = parents.first().and_then(Value::as_str).map(str::to_string);
            let target = classify(&end_name(set, token)?).unwrap_or(None);
            Ok(Ground {
                id,
                top: first_read(set, token, generated)?,
                target,
                parent,
            })
        })
        .collect()
}

/// 등급 있는 (잉크 토큰, 바탕 id, 등급) 칸 전부. matrix의 금지 칸과 등급 없는 역할은 뺀다.
fn graded_cells(rules: &Value) -> Result<Vec<(String, String, f64)>, String> {
    let grades: BTreeMap<&str, Option<f64>> = rules["roles"]
        .as_array()
        .ok_or("roles 배열이 없다")?
        .iter()
        .filter_map(|r| Some((str_of(r, "id")?, r["grade"].as_f64())))
        .collect();
    let mut out = Vec::new();
    let rows = [("matrix", "result"), ("components", "token")];
    for (key, ink_key) in rows {
        for c in rules[key]
            .as_array()
            .ok_or_else(|| format!("{key} 배열이 없다"))?
        {
            let (Some(ink), Some(ground)) = (str_of(c, ink_key), str_of(c, "ground")) else {
                continue;
            };
            let grade = str_of(c, "role").and_then(|r| grades.get(r).copied().flatten());
            if let (Some(g), false) = (grade, ink == "forbidden") {
                out.push((ink.to_string(), ground.to_string(), g));
            }
        }
    }
    Ok(out)
}

fn variant(name: &str) -> String {
    name.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// 바탕 id → 위층에서 뿌리까지의 바탕 id 사슬에 `target_id`가 있는지.
fn chain_has(grounds: &[Ground], index: &BTreeMap<&str, usize>, id: &str, target_id: &str) -> bool {
    let mut cur = Some(id);
    for _ in 0..16 {
        match cur {
            Some(c) if c == target_id => return true,
            Some(c) => cur = index.get(c).and_then(|i| grounds[*i].parent.as_deref()),
            None => return false,
        }
    }
    false
}

/// 표 본문: 대상 칸과 보호 칸.
struct Tables {
    cells: BTreeSet<(usize, usize, String)>,
    protected: BTreeSet<(String, usize, String)>,
}

fn tables(
    set: &TokenSet,
    rules: &Value,
    grounds: &[Ground],
    generated: &BTreeSet<String>,
) -> Result<Tables, String> {
    let index: BTreeMap<&str, usize> = grounds
        .iter()
        .enumerate()
        .map(|(i, g)| (g.id.as_str(), i))
        .collect();
    let ground_targets: Vec<&str> = grounds
        .iter()
        .filter(|g| g.target.is_some())
        .map(|g| g.id.as_str())
        .collect();
    let mut t = Tables {
        cells: BTreeSet::new(),
        protected: BTreeSet::new(),
    };
    let mut seen: BTreeSet<(String, usize, String)> = BTreeSet::new();
    for (ink, ground, grade) in graded_cells(rules)? {
        let gi = *index
            .get(ground.as_str())
            .ok_or_else(|| format!("{ground}: 바탕이 없다"))?;
        let grade = format!("{grade:?}");
        match classify(&end_name(set, &ink)?)? {
            Some(target) => {
                let ti = INK_FIT_TARGETS
                    .iter()
                    .position(|n| *n == target)
                    .unwrap_or(0);
                t.cells.insert((ti, gi, grade));
            }
            None => {
                let on_target = ground_targets
                    .iter()
                    .any(|g| chain_has(grounds, &index, &ground, g));
                // 같은 접근자에 닿는 별칭 토큰은 보호 칸 하나로 센다.
                if on_target && seen.insert((end_name(set, &ink)?, gi, grade.clone())) {
                    t.protected
                        .insert((first_read(set, &ink, generated)?.0, gi, grade));
                }
            }
        }
    }
    Ok(t)
}

const HEADER: &str = "//! Generated from `dtcg/ground-ink-rules.json` — DO NOT EDIT.\n\
//! 재생성: `cargo run -p tasty-design-tokens --bin generate`.\n\
//!\n\
//! 파생 잉크 대비 맞춤의 칸 표. 대상 잉크마다 page가 허용한 (바탕, 등급) 칸과 바탕 레시피,\n\
//! 바탕이기도 한 대상 위에 놓이는 대상 밖 잉크의 보호 칸을 담는다. 맞춤은 `ink_fit.rs`가 한다.\n\n\
use crate::ink_fit::{Layer, Read};\n\
use crate::theme::Theme;\n";

fn emit_targets(out: &mut String) {
    out.push_str("\n/// 대비를 맞추는 파생 잉크 접근자.\n");
    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum InkTarget {\n");
    for n in INK_FIT_TARGETS {
        out.push_str(&format!("    /// `{n}`\n    {},\n", variant(n)));
    }
    out.push_str("}\n\nimpl InkTarget {\n    /// 대상 전부. 순번은 `self as usize`와 같다.\n");
    out.push_str(&format!(
        "    pub const ALL: [InkTarget; {}] = [\n",
        INK_FIT_TARGETS.len()
    ));
    for n in INK_FIT_TARGETS {
        out.push_str(&format!("        InkTarget::{},\n", variant(n)));
    }
    out.push_str("    ];\n\n    /// 접근자 이름.\n    pub const fn name(self) -> &'static str {\n        match self {\n");
    for n in INK_FIT_TARGETS {
        out.push_str(&format!(
            "            InkTarget::{} => \"{n}\",\n",
            variant(n)
        ));
    }
    out.push_str("        }\n    }\n}\n");
}

/// 배열 원소인 튜플 한 줄. rustfmt처럼 내용이 60자를 넘으면 원소마다 줄을 나눈다.
fn tuple_row(items: &[String]) -> String {
    let flat = items.join(", ");
    if flat.len() <= 60 {
        return format!("    ({flat}),\n");
    }
    let mut out = "    (\n".to_string();
    for item in items {
        out.push_str(&format!("        {item},\n"));
    }
    out.push_str("    ),\n");
    out
}

fn emit_grounds(out: &mut String, grounds: &[Ground]) {
    let index: BTreeMap<&str, usize> = grounds
        .iter()
        .enumerate()
        .map(|(i, g)| (g.id.as_str(), i))
        .collect();
    out.push_str(
        "\n/// 바탕 레시피: page 바탕 id, 맨 위 층, 부모 바탕(`GROUNDS` 순번, 없으면 뿌리).\n",
    );
    out.push_str(&format!(
        "pub(crate) const GROUNDS: [(&str, Layer, Option<u16>); {}] = [\n",
        grounds.len()
    ));
    for g in grounds {
        let layer = match g.target {
            Some(t) => format!("Layer::Target(InkTarget::{})", variant(t)),
            None => format!("Layer::Read({})", g.top.0),
        };
        let parent = g
            .parent
            .as_deref()
            .and_then(|p| index.get(p))
            .map_or("None".to_string(), |i| format!("Some({i})"));
        out.push_str(&tuple_row(&[format!("\"{}\"", g.id), layer, parent]));
    }
    out.push_str("];\n");
}

fn emit_cells(out: &mut String, t: &Tables, ground_ids: &[&str]) {
    out.push_str("\n/// 대상 잉크 칸: 대상, 바탕(`GROUNDS` 순번), 등급.\n");
    out.push_str(&format!(
        "pub(crate) const CELLS: [(InkTarget, u16, f64); {}] = [\n",
        t.cells.len()
    ));
    for (ti, gi, grade) in &t.cells {
        let target = format!("InkTarget::{}", variant(INK_FIT_TARGETS[*ti]));
        out.push_str(&tuple_row(&[target, gi.to_string(), grade.clone()]));
    }
    out.push_str(
        "];\n\n/// 바탕이기도 한 대상 위의 대상 밖 잉크 칸: 잉크, 바탕(`GROUNDS` 순번), 등급.\n",
    );
    out.push_str(&format!(
        "pub(crate) const PROTECTED: [(Read, u16, f64); {}] = [\n",
        t.protected.len()
    ));
    for (expr, gi, grade) in &t.protected {
        // 원소마다 바탕 id 주석을 두면 원소가 하나여도 rustfmt가 세로 배치를 유지한다.
        out.push_str(&format!("    // {}\n", ground_ids[*gi]));
        out.push_str(&tuple_row(&[expr.clone(), gi.to_string(), grade.clone()]));
    }
    out.push_str("];\n");
}

/// 칸 표 파일 본문. `generated`는 생성기가 만드는 component 색 접근자 이름이다.
pub(super) fn generate_ink_grounds(
    set: &TokenSet,
    rules_json: &str,
    generated: &BTreeSet<String>,
) -> Result<String, String> {
    let rules: Value = serde_json::from_str(rules_json)
        .map_err(|e| format!("ground-ink-rules.json 파싱 실패: {e}"))?;
    let grounds = grounds(set, &rules, generated)?;
    let tables = tables(set, &rules, &grounds, generated)?;
    let mut out = HEADER.to_string();
    emit_targets(&mut out);
    emit_grounds(&mut out, &grounds);
    let ids: Vec<&str> = grounds.iter().map(|g| g.id.as_str()).collect();
    emit_cells(&mut out, &tables, &ids);
    Ok(out)
}
