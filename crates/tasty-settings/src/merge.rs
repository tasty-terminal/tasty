//! 설정 창 저장을 위한 필드 단위 3-way 병합.
//!
//! 설정 창은 열 때의 설정(`opened`)을 복제해 편집한다. 창이 열린 동안 다른 경로(agent IPC 등)가
//! 현재 설정(`current`)을 바꿀 수 있으므로, 저장할 때 창의 결과(`edited`)를 그대로 쓰지 않고 필드마다
//! 고른다. 창이 바꾸지 않은 필드는 현재 값, 바꾼 필드는 창의 값이다. 양쪽이 같은 필드를 다르게
//! 바꿨으면 창(사용자) 값을 쓰고 충돌로 보고한다.
//!
//! 표·맵은 키마다 내려가 병합한다. 목록은 [`LIST_KEYS`] 에 키가 정해진 것만 항목 단위로 병합하고,
//! 나머지 목록은 값 하나로 다룬다.
//!
//! 각각은 유효한데 섞으면 규칙에 어긋나는 표([`keep_valid_tables`])는 한쪽의 것을 통째로 쓴다.
//!
//! 테마 id와 거기에 딸린 값([`THEME_KEYS`])은 양쪽의 id가 다르면 나누지 않고 id를 준 쪽의 것을 모두 쓴다. id가 같아도
//! 창이 테마를 새로 골랐으면 테마 파일에서 온 값([`THEME_FILE_KEYS`])은 창의 것을 모두 쓴다.

use toml::Value;

use crate::Settings;

/// 목록 항목을 구별하는 방법.
#[derive(Clone, Copy)]
enum ItemKey {
    /// 항목 표의 이 필드 값.
    Field(&'static str),
    /// 항목 값 전체(집합처럼 다룬다).
    Whole,
}

/// 항목 단위로 병합하는 목록의 경로와 키. `*` 는 목록 항목 하나를 뜻한다.
const LIST_KEYS: &[(&[&str], ItemKey)] = &[
    (&["terminal_input", "rules"], ItemKey::Field("app")),
    (&["scripts", "scripts"], ItemKey::Field("id")),
    (&["scripts", "scripts", "*", "triggers"], ItemKey::Whole),
    (&["keybindings", "script_bindings"], ItemKey::Whole),
];

/// 병합 결과와 충돌 경로들. 양쪽이 다르게 바꿔 창 값을 고른 필드와, 다른 테마가 골라져 버린 색이다.
pub struct MergeOutcome {
    pub settings: Settings,
    pub conflicts: Vec<String>,
}

/// `opened`(창을 열 때) · `edited`(창의 결과) · `current`(저장 시점)를 병합한다.
/// 직렬화·역직렬화에 실패하면 창의 결과를 그대로 쓰고 그 사유를 충돌 목록에 넣는다.
pub fn merge_settings_edit(
    opened: &Settings,
    edited: &Settings,
    current: &Settings,
) -> MergeOutcome {
    let encode = |s: &Settings| Value::try_from(s);
    let (o, mut e, mut c) = match (encode(opened), encode(edited), encode(current)) {
        (Ok(o), Ok(e), Ok(c)) => (o, e, c),
        (Err(err), _, _) | (_, Err(err), _) | (_, _, Err(err)) => {
            return MergeOutcome {
                settings: edited.clone(),
                conflicts: vec![format!("<encode failed: {err}>")],
            };
        }
    };
    let mut conflicts = Vec::new();
    let file_from_window = theme_from_window(opened, edited, current);
    keep_theme_whole(&o, &mut e, &mut c, file_from_window, &mut conflicts);
    let mut path = Vec::new();
    let merged = merge_value(Some(&o), Some(&e), Some(&c), &mut path, &mut conflicts)
        .unwrap_or_else(|| e.clone());
    match merged.try_into::<Settings>() {
        Ok(mut settings) => {
            carry_unserialized(opened, edited, current, &mut settings);
            keep_valid_tables(edited, current, &mut settings, &mut conflicts);
            MergeOutcome {
                settings,
                conflicts,
            }
        }
        Err(err) => MergeOutcome {
            settings: edited.clone(),
            conflicts: vec![format!("<decode failed: {err}>")],
        },
    }
}

/// 직렬화되지 않는 필드. 병합은 직렬화한 값을 비교하므로 이 필드들은 병합 결과에서 기본값이 된다.
/// [`carry_unserialized`] 가 잇고, 시험이 이 목록과 소스의 `serde` skip 사용을 대조한다.
#[cfg(test)]
const UNSERIALIZED_FIELDS: [&str; 5] = [
    "origin",
    "file_observation",
    "markdown_font",
    "explorer_font",
    "theme_file_surfaces",
];

/// [`UNSERIALIZED_FIELDS`] 를 창의 결과에서 잇는다. `origin` 은 저장 정책이고, 레거시 폰트 둘은 로드 때
/// 비워지지만 값이 남아 있으면 창의 사본 것을 쓴다. 테마 파일의 surface 색은 테마에 딸린 값이라 [`THEME_KEYS`]처럼
/// id를 준 쪽의 것을 쓴다([`theme_from_window`]).
fn carry_unserialized(
    opened: &Settings,
    edited: &Settings,
    current: &Settings,
    merged: &mut Settings,
) {
    merged.origin = edited.origin;
    merged.file_observation = edited.file_observation.clone();
    merged
        .appearance
        .markdown_font
        .clone_from(&edited.appearance.markdown_font);
    merged
        .appearance
        .explorer_font
        .clone_from(&edited.appearance.explorer_font);
    let source = if theme_from_window(opened, edited, current) {
        edited
    } else {
        current
    };
    merged
        .appearance
        .theme_file_surfaces
        .clone_from(&source.appearance.theme_file_surfaces);
}

/// 테마 파일에서 온 값(기본색, 밝기, surface 색)을 창의 것으로 쓰는가. 창이 테마를 새로 골랐거나, 양쪽의 테마가 같고
/// 창이 그 값 중 하나라도 바꿨을 때다. 세 값은 파일의 한 판에서 함께 읽은 것이라 하나씩 정하지 않는다.
fn theme_from_window(opened: &Settings, edited: &Settings, current: &Settings) -> bool {
    let (o, e, c) = (&opened.appearance, &edited.appearance, &current.appearance);
    e.theme != o.theme
        || (e.theme == c.theme
            && (e.theme_base != o.theme_base
                || e.theme_is_light != o.theme_is_light
                || e.theme_file_surfaces != o.theme_file_surfaces))
}

/// 실행 중 검사([`Settings::validate_runtime`])를 받는 표마다, 필드를 섞은 결과가 검사에 걸리면 창의 표를, 창의 표도
/// 걸리면 현재의 표를 통째로 쓴다. `task_pipeline`의 두 크기처럼 서로 견주는 필드를 양쪽이 하나씩 바꾼 때다.
fn keep_valid_tables(
    edited: &Settings,
    current: &Settings,
    merged: &mut Settings,
    conflicts: &mut Vec<String>,
) {
    macro_rules! keep_valid {
        ($($table:ident)*) => {$(
            if merged.$table.validate().is_err() {
                let source = if edited.$table.validate().is_ok() { edited } else { current };
                merged.$table = source.$table.clone();
                conflicts.push(stringify!($table).to_owned());
            }
        )*};
    }
    keep_valid!(task_pipeline agent performance anomaly_detection remote_attach);
}

/// 병합에서 같은 값인가. toml 값 비교와 같되 NaN 실수 둘은 같은 값이다(그렇지 않으면 편집하지 않은 NaN 이
/// 충돌로 분류돼 창의 옛 값이 지금 값을 덮는다).
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Float(x)), Some(Value::Float(y))) => x == y || (x.is_nan() && y.is_nan()),
        _ => a == b,
    }
}

/// 안으로 내려가지 않고 한 값으로 병합하는 표. 세 동등성 가드를 지난 뒤에는 창의 값 전체를 쓰고 충돌 하나를 보고한다.
const WHOLE_TABLES: &[&[&str]] = &[&["bars"]];

fn whole_value(path: &[String]) -> bool {
    WHOLE_TABLES
        .iter()
        .any(|table| table.len() == path.len() && table.iter().zip(path).all(|(a, b)| a == b))
}

/// `appearance`에서 테마를 바꾸면 함께 바뀌는 값(`tasty_themes::apply_theme`이 쓰는 필드). 고친 색은 그 테마 위에
/// 얹은 것이라 다른 테마의 id와 섞지 않는다.
const THEME_KEYS: [&str; 4] = ["theme", "theme_base", OVERRIDES_KEY, "theme_is_light"];
const OVERRIDES_KEY: &str = "theme_overrides";
/// [`THEME_KEYS`] 중 테마 파일에서 온 값. 같은 테마라도 파일의 다른 판에서 읽은 값은 섞지 않는다.
const THEME_FILE_KEYS: [&str; 2] = ["theme_base", "theme_is_light"];

/// 창(`e`)과 현재(`c`)의 테마가 다르면 id를 줄 쪽의 [`THEME_KEYS`]를 다른 쪽에도 넣어, 이어지는 병합이 그 값을 그대로
/// 고르게 한다. 창이 테마를 바꾸지 않았으면 현재, 바꿨으면 창이 준다. 다른 쪽에서 고쳤지만 쓰지 않는 색은 보고한다.
/// 테마가 같으면 `file_from_window`일 때 창의 [`THEME_FILE_KEYS`]를 통째로 쓴다.
fn keep_theme_whole(
    o: &Value,
    e: &mut Value,
    c: &mut Value,
    file_from_window: bool,
    conflicts: &mut Vec<String>,
) {
    let id = |v: &Value| v.get("appearance").and_then(|a| a.get("theme")).cloned();
    let (opened, edited, current) = (id(o), id(e), id(c));
    let from_window = edited != opened;
    if edited == current {
        if file_from_window {
            take_window_theme_file((!from_window).then_some(o), e, c, conflicts);
        }
        return;
    }
    if from_window && current != opened {
        conflicts.push("appearance.theme".into());
    }
    let (winner, loser) = if from_window { (e, c) } else { (c, e) };
    let (Some(winner), Some(loser)) = (
        winner.get("appearance").and_then(Value::as_table),
        loser.get_mut("appearance").and_then(Value::as_table_mut),
    ) else {
        return;
    };
    // 진 쪽도 테마를 바꿨으면 그때 색이 비워졌으므로 빈 색과 비교한다.
    let before = if from_window && current != opened {
        None
    } else {
        o.get("appearance").and_then(|a| a.get(OVERRIDES_KEY))
    };
    report_lost_colors(
        before,
        loser.get(OVERRIDES_KEY),
        winner.get(OVERRIDES_KEY),
        &mut vec!["appearance".into(), OVERRIDES_KEY.into()],
        conflicts,
    );
    for key in THEME_KEYS {
        match winner.get(key) {
            Some(value) => loser.insert(key.into(), value.clone()),
            None => loser.remove(key),
        };
    }
}

/// 창과 현재의 테마가 같다. 창의 [`THEME_FILE_KEYS`]를 현재에도 넣어 통째로 고르게 하고, 버리는 현재의 편집은 보고한다.
/// `opened`는 양쪽 모두 연 때의 테마 그대로일 때의 연 때 값이다. 그 값과 같은 현재 값은 편집이 아니다.
fn take_window_theme_file(
    opened: Option<&Value>,
    e: &Value,
    c: &mut Value,
    conflicts: &mut Vec<String>,
) {
    let before = |key: &str| {
        opened
            .and_then(|o| o.get("appearance"))
            .and_then(|a| a.get(key))
    };
    let (Some(window), Some(current)) = (
        e.get("appearance").and_then(Value::as_table),
        c.get_mut("appearance").and_then(Value::as_table_mut),
    ) else {
        return;
    };
    for key in THEME_FILE_KEYS {
        if same(window.get(key), current.get(key)) {
            continue;
        }
        if opened.is_none() || !same(current.get(key), before(key)) {
            conflicts.push(format!("appearance.{key}"));
        }
        match window.get(key) {
            Some(value) => current.insert(key.into(), value.clone()),
            None => current.remove(key),
        };
    }
}

/// 테마가 다른 쪽에서 와 쓰지 않는 색 편집을 찾는다. 편집 전 값(`before`)과 다르게 고친 값(`lost`)이 쓰는 값(`used`)과도
/// 다르면 그 경로를 더한다.
fn report_lost_colors(
    before: Option<&Value>,
    lost: Option<&Value>,
    used: Option<&Value>,
    path: &mut Vec<String>,
    conflicts: &mut Vec<String>,
) {
    if same(lost, before) || same(lost, used) {
        return;
    }
    let tables = [before, lost, used].map(|v| v.and_then(Value::as_table));
    if tables.iter().all(Option::is_none) {
        conflicts.push(render(path));
        return;
    }
    let keys: std::collections::BTreeSet<&String> =
        tables.iter().flatten().flat_map(|t| t.keys()).collect();
    for key in keys {
        let [before, lost, used] = tables.map(|t| t.and_then(|t| t.get(key)));
        path.push(key.clone());
        report_lost_colors(before, lost, used, path, conflicts);
        path.pop();
    }
}

/// 값 하나를 병합한다. `None` 은 그 필드가 없다는 뜻이다.
fn merge_value(
    o: Option<&Value>,
    e: Option<&Value>,
    c: Option<&Value>,
    path: &mut Vec<String>,
    conflicts: &mut Vec<String>,
) -> Option<Value> {
    if same(e, o) || same(e, c) {
        return c.cloned();
    }
    if same(c, o) {
        return e.cloned();
    }
    if whole_value(path) {
        // 서로를 참조하는 값(한 번만 놓는 위젯, 도구 모음 번호 ↔ 항목 목록)이 섞이지 않게 창의 값 전체를 쓴다.
        conflicts.push(render(path));
        return e.cloned();
    }
    match (e, c) {
        (Some(Value::Table(et)), Some(Value::Table(ct))) => {
            let empty = toml::map::Map::new();
            let ot = match o {
                Some(Value::Table(t)) => t,
                _ => &empty,
            };
            let keys = et.keys().chain(ct.keys()).chain(ot.keys());
            let mut out = toml::map::Map::new();
            let mut seen = std::collections::HashSet::new();
            for key in keys {
                if !seen.insert(key.clone()) {
                    continue;
                }
                path.push(key.clone());
                if let Some(v) = merge_value(ot.get(key), et.get(key), ct.get(key), path, conflicts)
                {
                    out.insert(key.clone(), v);
                }
                path.pop();
            }
            Some(Value::Table(out))
        }
        (Some(Value::Array(ea)), Some(Value::Array(ca))) if list_key(path).is_some() => {
            let key = list_key(path).expect("checked");
            let empty = Vec::new();
            let oa = match o {
                Some(Value::Array(a)) => a,
                _ => &empty,
            };
            Some(Value::Array(merge_list(oa, ea, ca, key, path, conflicts)))
        }
        _ => {
            conflicts.push(render(path));
            e.cloned()
        }
    }
}

/// 키로 항목을 맞춰 병합한다. 순서는 창의 결과를 따르고, 저장 시점에만 새로 생긴 항목은 뒤에 붙인다.
fn merge_list(
    o: &[Value],
    e: &[Value],
    c: &[Value],
    key: ItemKey,
    path: &mut Vec<String>,
    conflicts: &mut Vec<String>,
) -> Vec<Value> {
    let find = |list: &[Value], k: &Value| {
        list.iter()
            .find(|v| item_key(v, key).as_ref() == Some(k))
            .cloned()
    };
    let mut out = Vec::new();
    for item in e {
        let Some(k) = item_key(item, key) else {
            out.push(item.clone());
            continue;
        };
        let (before, now) = (find(o, &k), find(c, &k));
        path.push(format!("[{}]", key_label(&k)));
        path.push("*".into());
        if let Some(v) = merge_value(before.as_ref(), Some(item), now.as_ref(), path, conflicts) {
            out.push(v);
        }
        path.pop();
        path.pop();
    }
    // 창이 지운 항목: 저장 시점에 다른 경로가 바꿨으면 충돌이지만 창의 삭제를 따른다.
    for item in o {
        let Some(k) = item_key(item, key) else {
            continue;
        };
        if find(e, &k).is_none() && find(c, &k).is_some_and(|now| &now != item) {
            conflicts.push(format!("{}[{}]", render(path), key_label(&k)));
        }
    }
    // 창을 연 뒤 다른 경로가 더한 항목.
    for item in c {
        let Some(k) = item_key(item, key) else {
            continue;
        };
        if find(o, &k).is_none() && find(e, &k).is_none() {
            out.push(item.clone());
        }
    }
    out
}

/// 충돌 경로 표기. 항목 표시 `*` 는 빼고 `[키]` 는 앞 조각에 붙인다.
fn render(path: &[String]) -> String {
    let mut out = String::new();
    for part in path.iter().filter(|p| *p != "*") {
        if !out.is_empty() && !part.starts_with('[') {
            out.push('.');
        }
        out.push_str(part);
    }
    out
}

fn item_key(item: &Value, key: ItemKey) -> Option<Value> {
    match key {
        ItemKey::Whole => Some(item.clone()),
        ItemKey::Field(field) => item.get(field).cloned(),
    }
}

fn key_label(k: &Value) -> String {
    match k {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `path` 에 해당하는 목록 키. 항목 단계는 `[키]` 와 `*` 두 조각으로 쌓이므로 `[..]` 조각은 건너뛴다.
fn list_key(path: &[String]) -> Option<ItemKey> {
    let shape: Vec<&str> = path
        .iter()
        .filter(|p| !p.starts_with('['))
        .map(String::as_str)
        .collect();
    LIST_KEYS
        .iter()
        .find(|(p, _)| *p == shape.as_slice())
        .map(|(_, key)| *key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_utils::local_path::LocalPathExt as _;

    fn merge(opened: &Settings, edited: &Settings, current: &Settings) -> MergeOutcome {
        merge_settings_edit(opened, edited, current)
    }

    fn rules(s: &Settings) -> Vec<(String, bool)> {
        s.terminal_input
            .rules
            .iter()
            .map(|r| (r.app.clone(), r.shift_enter_newline))
            .collect()
    }

    /// 양쪽이 서로 견주는 필드를 하나씩 바꾸면 각각 유효해도 섞은 값은 무효다. 창의 표를 통째로 쓴다.
    #[test]
    fn fields_that_are_only_valid_together_come_from_one_side() {
        let opened = Settings::default();
        let (mut edited, mut current) = (opened.clone(), opened.clone());
        edited.task_pipeline.report_append_bytes = 4096;
        current.task_pipeline.report_block_bytes = 2048;
        current.remote_transfer.max_mb += 1;
        for side in [&opened, &edited, &current] {
            assert_eq!(side.validate_runtime(), Ok(()));
        }
        let out = merge(&opened, &edited, &current);
        assert_eq!(out.settings.validate_runtime(), Ok(()));
        let pipeline = &out.settings.task_pipeline;
        assert_eq!(pipeline.report_append_bytes, 4096);
        assert_eq!(
            pipeline.report_block_bytes,
            opened.task_pipeline.report_block_bytes
        );
        assert_eq!(
            out.settings.remote_transfer.max_mb,
            current.remote_transfer.max_mb
        );
        assert_eq!(out.conflicts, ["task_pipeline"]);

        // 창의 표가 이미 무효였으면 현재의 표를 쓴다.
        edited.task_pipeline.report_block_bytes = 1024;
        let out = merge(&edited, &edited, &current);
        assert_eq!(out.settings.task_pipeline, current.task_pipeline);
        let mut again = edited.clone();
        again.task_pipeline.report_append_bytes = 8192;
        let out = merge(&edited, &again, &current);
        assert_eq!(out.settings.task_pipeline, current.task_pipeline);
    }

    /// 창이 바꾸지 않은 필드는 저장 시점 값, 바꾼 필드는 창의 값이다.
    #[test]
    fn fields_the_window_did_not_change_keep_their_current_values() {
        let opened = Settings::default();
        let mut current = opened.clone();
        current.remote_transfer.dir = "/agent".into();
        current.webhook.allow_external = !opened.webhook.allow_external;
        current.modifier_hint.pos = Some(Default::default());
        let mut edited = opened.clone();
        edited.origin = crate::SettingsOrigin::Unparsable;
        edited.general.shell = "/bin/window-shell".into();
        edited.remote_transfer.max_mb = opened.remote_transfer.max_mb + 7;

        let out = merge(&opened, &edited, &current);
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        let s = out.settings;
        assert_eq!(s.general.shell, "/bin/window-shell");
        assert_eq!(s.remote_transfer.dir, "/agent");
        assert_eq!(s.remote_transfer.max_mb, opened.remote_transfer.max_mb + 7);
        assert_eq!(s.webhook.allow_external, current.webhook.allow_external);
        assert_eq!(s.modifier_hint.pos, current.modifier_hint.pos);
        assert_eq!(
            s.origin,
            crate::SettingsOrigin::Unparsable,
            "the save policy is kept"
        );
    }

    /// 설정 창이 `[bars]`를 고치지 않았으면 창을 연 뒤 바뀐 바 설정은 저장에서 현재 값을 지킨다.
    #[test]
    fn bars_the_window_did_not_touch_keep_their_current_values() {
        let opened = Settings::default();
        let mut current = opened.clone();
        current.bars.right.on = true;
        current.bars.left.width = "wide".into();
        current.bars.right.width = "narrow".into();
        // 상·하 바와 모서리도 기본이 아닌 값으로 둔다(이 하위 표가 병합에서 빠지면 기본값으로 돌아간다).
        current.bars.top.on = true;
        current.bars.top.widgets = vec![crate::BarWidgetSettings::toolbar(
            2,
            crate::WidgetLength::Px(180),
        )];
        current.bars.bottom.on = true;
        current.bars.corners.top_left = "top".into();
        current.bars.corners.bottom_right = "bottom".into();
        assert_ne!(current.bars.top, opened.bars.top);
        assert_ne!(current.bars.corners, opened.bars.corners);
        let mut edited = opened.clone();
        edited.general.shell = "/bin/window-shell".into();

        let out = merge(&opened, &edited, &current);
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        assert_eq!(out.settings.bars, current.bars);
        assert_eq!(out.settings.general.shell, "/bin/window-shell");
    }

    fn with_plugin_value(base: &Settings, value: crate::PluginSettingValue) -> Settings {
        let mut s = base.clone();
        s.plugin_settings
            .entry("com.example.p".into())
            .or_default()
            .insert("n".into(), value);
        s
    }

    fn plugin_value(s: &Settings) -> &crate::PluginSettingValue {
        &s.plugin_settings["com.example.p"]["n"]
    }

    /// 창이 열린 동안 본체가 맞춘 플러그인 값은 창이 그 키를 건드리지 않았으면 Save 병합 뒤에 남는다. 창을 열 때와
    /// 창의 값이 둘 다 NaN 이어도 편집하지 않은 값으로 본다.
    #[test]
    fn a_value_conformed_while_the_window_was_open_survives_an_untouched_save() {
        use crate::PluginSettingValue::{Integer, Number};
        for old in [Number(150.0), Number(f64::NAN)] {
            let opened = with_plugin_value(&Settings::default(), old.clone());
            let current = with_plugin_value(&opened, Integer(10));
            let mut edited = opened.clone();
            edited.general.shell = "/bin/window-shell".into();

            let out = merge(&opened, &edited, &current);
            assert!(out.conflicts.is_empty(), "{old:?}: {:?}", out.conflicts);
            assert_eq!(plugin_value(&out.settings), &Integer(10), "{old:?}");
            assert_eq!(out.settings.general.shell, "/bin/window-shell");
        }
    }

    /// 사용자가 창에서 그 키를 고쳤으면 창 값이 이긴다(NaN 에서 고친 경우 포함).
    #[test]
    fn a_window_edit_of_the_conformed_key_still_wins() {
        use crate::PluginSettingValue::{Integer, Number};
        for old in [Number(150.0), Number(f64::NAN)] {
            let opened = with_plugin_value(&Settings::default(), old.clone());
            let current = with_plugin_value(&opened, Integer(10));
            let edited = with_plugin_value(&opened, Integer(7));
            let out = merge(&opened, &edited, &current);
            assert_eq!(plugin_value(&out.settings), &Integer(7), "{old:?}");
        }
        // 같은 NaN 을 셋 다 가지면 그대로 NaN 이다.
        let nan = with_plugin_value(&Settings::default(), Number(f64::NAN));
        let out = merge(&nan, &nan.clone(), &nan.clone());
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        assert!(matches!(plugin_value(&out.settings), Number(v) if v.is_nan()));
    }

    /// 창과 현재가 `[bars]`를 서로 다르게 바꾸면 하위 키마다 섞지 않고 창의 `[bars]` 전체를 쓰며 충돌 `bars` 하나를
    /// 보고한다. 창은 로고를 왼쪽에서 위로, 현재는 왼쪽에서 오른쪽으로 옮겼다: 키마다 섞으면 로고가 위와 오른쪽에
    /// 둘 남는다.
    #[test]
    fn bars_changed_on_both_sides_take_the_windows_whole_table() {
        let opened = Settings::default();
        let logo = opened.bars.left.widgets[0].clone();
        let mut edited = opened.clone();
        edited.bars.left.widgets.remove(0);
        edited.bars.top.on = true;
        edited.bars.top.widgets = vec![crate::BarWidgetSettings::new(
            crate::WidgetKind::Logo,
            crate::WidgetLength::Px(100),
        )];
        let mut current = opened.clone();
        current.bars.left.widgets.remove(0);
        current.bars.right.on = true;
        current.bars.right.widgets = vec![logo];

        let out = merge(&opened, &edited, &current);
        assert_eq!(out.conflicts, vec!["bars".to_string()]);
        assert_eq!(out.settings.bars, edited.bars);
        assert!(out.settings.bars.right.widgets.is_empty());

        // 양쪽이 같은 결과로 바꿨으면 충돌이 없다.
        let out = merge(&opened, &edited, &edited);
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        assert_eq!(out.settings.bars, edited.bars);
    }

    /// 양쪽이 같은 필드를 다르게 바꾸면 창 값을 쓰고 그 경로를 충돌로 보고한다.
    #[test]
    fn a_field_changed_on_both_sides_takes_the_windows_value_and_is_reported() {
        let opened = Settings::default();
        let mut current = opened.clone();
        current.remote_transfer.dir = "/agent".into();
        current.keybindings.quit = vec!["ctrl+alt+q".into()];
        let mut edited = opened.clone();
        edited.remote_transfer.dir = "/window".into();
        edited.keybindings.quit = vec!["ctrl+shift+q".into()];

        let out = merge(&opened, &edited, &current);
        assert_eq!(out.settings.remote_transfer.dir, "/window");
        assert_eq!(
            out.settings.keybindings.quit,
            vec!["ctrl+shift+q".to_string()]
        );
        assert_eq!(out.conflicts, ["keybindings.quit", "remote_transfer.dir"]);

        // 같은 값으로 바꿨으면 충돌이 아니다.
        current.remote_transfer.dir = "/window".into();
        current.keybindings.quit = edited.keybindings.quit.clone();
        assert!(merge(&opened, &edited, &current).conflicts.is_empty());
    }

    /// 입력 규칙은 앱 이름으로 맞춰 병합한다.
    #[test]
    fn input_rules_merge_per_app() {
        let mut opened = Settings::default();
        opened.terminal_input.set_rule("shared", false).unwrap();
        opened.terminal_input.set_rule("gone", true).unwrap();
        opened.terminal_input.set_rule("edited", false).unwrap();
        let mut current = opened.clone();
        current.terminal_input.set_rule("agent", true).unwrap();
        current.terminal_input.set_rule("shared", true).unwrap();
        let mut edited = opened.clone();
        edited.terminal_input.remove_rule("gone");
        edited.terminal_input.set_rule("edited", true).unwrap();
        edited.terminal_input.set_rule("window", true).unwrap();

        let out = merge(&opened, &edited, &current);
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        let mut got = rules(&out.settings);
        got.sort();
        assert_eq!(
            got,
            [
                ("agent".to_string(), true),
                ("edited".to_string(), true),
                ("shared".to_string(), true),
                ("window".to_string(), true),
            ]
        );

        // 창이 지운 규칙을 다른 경로가 바꿨으면 창의 삭제를 따르고 충돌로 보고한다.
        current.terminal_input.set_rule("gone", false).unwrap();
        let out = merge(&opened, &edited, &current);
        assert!(!rules(&out.settings).iter().any(|(app, _)| app == "gone"));
        assert_eq!(out.conflicts, ["terminal_input.rules[gone]"]);
    }

    /// 스크립트는 id 로 맞춘다. 창이 열린 동안 승인한 해시는 남고 창의 추가·삭제·이름 변경도 반영된다.
    #[test]
    fn scripts_merge_per_id_and_keep_hashes_approved_meanwhile() {
        let mut opened = Settings::default();
        let s = &mut opened.scripts;
        let kept = s.add("kept".into(), "/kept.lua".into(), "old".into());
        let renamed = s.add("renamed".into(), "/renamed.lua".into(), "old".into());
        let removed = s.add("removed".into(), "/removed.lua".into(), "old".into());
        let untouched = s.add("untouched".into(), "/untouched.lua".into(), "old".into());
        let mut current = opened.clone();
        for id in [&kept, &renamed, &removed] {
            current.scripts.update_hash(id, "approved".into());
        }
        let mut edited = opened.clone();
        edited.scripts.rename(&renamed, "new name".into());
        edited.scripts.remove(&removed);
        let added = edited
            .scripts
            .add("added".into(), "/added.lua".into(), "fresh".into());

        let out = merge(&opened, &edited, &current);
        let hash = |id: &str| out.settings.scripts.get(id).map(|e| e.sha256.clone());
        assert_eq!(hash(&kept).as_deref(), Some("approved"));
        assert_eq!(hash(&renamed).as_deref(), Some("approved"));
        assert_eq!(out.settings.scripts.get(&renamed).unwrap().name, "new name");
        assert_eq!(hash(&removed), None, "removed in the window");
        assert_eq!(hash(&untouched).as_deref(), Some("old"));
        assert_eq!(hash(&added).as_deref(), Some("fresh"));
        assert_eq!(out.conflicts, [format!("scripts.scripts[{removed}]")]);
    }

    /// 스크립트 트리거·단축키 바인딩은 항목 값으로 맞춘다.
    #[test]
    fn script_triggers_and_bindings_merge_as_sets() {
        let mut opened = Settings::default();
        let id = opened
            .scripts
            .add("s".into(), "/s.lua".into(), String::new());
        let event = |name: &str| crate::AutoTrigger::Event { name: name.into() };
        opened.scripts.add_trigger(&id, event("tab.create.post"));
        let mut current = opened.clone();
        current.scripts.add_trigger(&id, event("tab.delete.post"));
        current
            .keybindings
            .script_bindings
            .push(crate::ScriptBinding {
                script_id: id.clone(),
                combo: "ctrl+alt+1".into(),
            });
        let mut edited = opened.clone();
        edited
            .scripts
            .remove_trigger(&id, &event("tab.create.post"));
        edited.scripts.add_trigger(&id, event("pane.create.post"));
        edited
            .keybindings
            .script_bindings
            .push(crate::ScriptBinding {
                script_id: id.clone(),
                combo: "ctrl+alt+2".into(),
            });

        let out = merge(&opened, &edited, &current);
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        let triggers = &out.settings.scripts.get(&id).unwrap().triggers;
        assert_eq!(
            triggers,
            &[event("pane.create.post"), event("tab.delete.post")]
        );
        let combos: Vec<&str> = out
            .settings
            .keybindings
            .script_bindings
            .iter()
            .map(|b| b.combo.as_str())
            .collect();
        assert_eq!(combos, ["ctrl+alt+2", "ctrl+alt+1"]);
    }

    /// 직렬화되지 않는 필드는 병합 결과에서 기본값이 되지 않고 창의 결과를 잇는다.
    #[test]
    fn unserialized_fields_come_from_the_window() {
        let opened = Settings::default();
        let mut edited = opened.clone();
        edited.origin = crate::SettingsOrigin::ProtectedUnreadable;
        edited.appearance.markdown_font.font_family = Some("legacy-md".into());
        edited.appearance.explorer_font.font_family = Some("legacy-ex".into());
        let out = merge(&opened, &edited, &opened).settings;
        assert_eq!(out.origin, crate::SettingsOrigin::ProtectedUnreadable);
        let family = |f: &crate::FontOverride| f.font_family.clone();
        assert_eq!(
            family(&out.appearance.markdown_font).as_deref(),
            Some("legacy-md")
        );
        assert_eq!(
            family(&out.appearance.explorer_font).as_deref(),
            Some("legacy-ex")
        );
    }

    /// 테마 파일의 surface 색은 결과의 테마를 준 쪽에서 온다. 테마가 같으면 창이 업데이트했을 때만 창의 것이다.
    #[test]
    fn theme_file_surfaces_follow_the_theme_they_belong_to() {
        let with = |theme: &str, kind: &str| {
            let mut settings = Settings::default();
            settings.appearance.theme = theme.into();
            settings.appearance.theme_file_surfaces =
                Some([(kind.to_string(), Default::default())].into());
            settings
        };
        let opened = with("ocean", "opened");
        for (edited, current, expected) in [
            (&opened, &opened, "opened"),
            (&with("ocean", "window"), &opened, "window"),
            (&opened, &with("ocean", "elsewhere"), "elsewhere"),
            (
                &with("ocean", "window"),
                &with("ocean", "elsewhere"),
                "window",
            ),
            (
                &with("sand", "window"),
                &with("ocean", "elsewhere"),
                "window",
            ),
            (
                &with("ocean", "window"),
                &with("sand", "elsewhere"),
                "elsewhere",
            ),
            (
                &with("sand", "window"),
                &with("dusk", "elsewhere"),
                "window",
            ),
            // 창이 고른 새 판의 색이 연 때의 테마와 같다.
            (
                &with("sand", "opened"),
                &with("sand", "elsewhere"),
                "opened",
            ),
        ] {
            let out = merge(&opened, edited, current).settings.appearance;
            let surfaces = out.theme_file_surfaces.expect("kept");
            let case = format!("{} {}", edited.appearance.theme, current.appearance.theme);
            assert!(surfaces.contains_key(expected), "{case}: {surfaces:?}");
        }
    }

    /// `serde` 로 직렬화를 건너뛰는 필드는 병합이 잃으므로 [`UNSERIALIZED_FIELDS`] 와 같아야 한다.
    /// 새 skip 필드를 더했다면 목록과 [`carry_unserialized`] 를 함께 고친다.
    #[test]
    fn serde_skipped_fields_match_the_carried_list() {
        let mut found = std::collections::BTreeSet::new();
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join_local("src");
        for file in rust_files(&src) {
            let text = std::fs::read_to_string(&file).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                if !skips_serialization(line.trim()) {
                    continue;
                }
                let field = lines[i + 1..]
                    .iter()
                    .map(|l| l.trim())
                    .find(|l| !l.starts_with("#[") && !l.starts_with("//"))
                    .and_then(|l| l.trim_start_matches("pub ").split(':').next())
                    .map(|name| name.trim().to_string())
                    .unwrap_or_else(|| format!("{}:{}", file.display(), i + 1));
                found.insert(field);
            }
        }
        let expected: std::collections::BTreeSet<String> =
            UNSERIALIZED_FIELDS.iter().map(|s| s.to_string()).collect();
        assert_eq!(found, expected);
    }

    /// `#[serde(...)]` 속성이 직렬화나 역직렬화를 건너뛰는지. `skip_serializing_if` 는 값이 있으면 쓰므로 제외한다.
    fn skips_serialization(line: &str) -> bool {
        let Some(inner) = line
            .strip_prefix("#[serde(")
            .and_then(|rest| rest.strip_suffix(")]"))
        else {
            return false;
        };
        inner
            .split(',')
            .map(str::trim)
            .any(|token| matches!(token, "skip" | "skip_serializing" | "skip_deserializing"))
    }

    fn rust_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.extend(rust_files(&path));
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
        out
    }

    /// 테마를 바꾼 설정. `apply_theme`처럼 기본색과 밝기를 바꾸고 고친 색을 비운다.
    fn switched(from: &Settings, id: &str) -> Settings {
        let mut s = from.clone();
        let look = &mut s.appearance;
        look.theme = id.into();
        look.theme_base.base = look.theme_base.text;
        look.theme_is_light = !look.theme_is_light;
        look.theme_overrides.clear();
        s
    }

    /// 테마 id와 거기에 딸린 값이 모두 `from`의 것인지 본다.
    fn assert_theme_of(merged: &Settings, from: &Settings, case: &str) {
        let (m, f) = (&merged.appearance, &from.appearance);
        assert_eq!(m.theme, f.theme, "{case}");
        assert_eq!(m.theme_base, f.theme_base, "{case}");
        assert_eq!(m.theme_overrides, f.theme_overrides, "{case}");
        assert_eq!(m.theme_is_light, f.theme_is_light, "{case}");
    }

    /// 창에서 색을 고치는 동안 지금 값의 테마가 바뀌었으면 새 테마에 딸린 값을 모두 쓴다. 버린 색은 보고하고, 테마와
    /// 관계없는 외관 값은 필드마다 병합한다.
    #[test]
    fn colors_edited_in_the_window_do_not_land_on_a_theme_switched_elsewhere() {
        let mut opened = Settings::default();
        let colors = opened.appearance.theme_base.clone();
        opened.appearance.theme_overrides.mantle = Some(colors.green);
        let mut current = switched(&opened, "latte");
        current.appearance.tab_width += 10.0;
        let mut edited = opened.clone();
        edited.appearance.theme_overrides.crust = Some(colors.red);
        edited
            .appearance
            .theme_overrides
            .surface_themes
            .entry("terminal".into())
            .or_default()
            .focused_bg = Some(colors.red);
        edited.appearance.tab_font_size += 1.0;

        let out = merge(&opened, &edited, &current);
        assert_theme_of(&out.settings, &current, "switched elsewhere");
        assert_eq!(
            out.conflicts,
            [
                "appearance.theme_overrides.crust",
                "appearance.theme_overrides.surface_themes.terminal.focused_bg",
            ]
        );
        let look = &out.settings.appearance;
        assert_eq!(look.tab_width, current.appearance.tab_width);
        assert_eq!(look.tab_font_size, edited.appearance.tab_font_size);
    }

    /// 창에서 테마를 바꾸는 동안 지금 값의 색이 바뀌었으면 창의 테마에 딸린 값을 모두 쓰고 버린 색을 보고한다.
    #[test]
    fn colors_edited_elsewhere_do_not_land_on_a_theme_switched_in_the_window() {
        let opened = Settings::default();
        let mut current = opened.clone();
        current.appearance.theme_overrides.crust = Some(opened.appearance.theme_base.red);
        let edited = switched(&opened, "latte");

        let out = merge(&opened, &edited, &current);
        assert_theme_of(&out.settings, &edited, "switched in the window");
        assert_eq!(out.conflicts, ["appearance.theme_overrides.crust"]);

        // 양쪽이 서로 다른 테마로 바꿨으면 창의 테마를 쓴다. 테마를 바꾸며 비운 색은 버린 편집이 아니다.
        let mut opened = opened;
        opened.appearance.theme_overrides.crust = Some(opened.appearance.theme_base.red);
        let mut edited = switched(&opened, "latte");
        edited.appearance.theme_overrides.crust = Some(opened.appearance.theme_base.green);
        let mut current = switched(&opened, "ocean");
        current.appearance.theme_overrides.blue = Some(opened.appearance.theme_base.red);
        let out = merge(&opened, &edited, &current);
        assert_theme_of(&out.settings, &edited, "switched on both sides");
        assert_eq!(
            out.conflicts,
            ["appearance.theme", "appearance.theme_overrides.blue"]
        );

        // 바꾼 테마에 새로 넣은 색은 열 때의 값과 같아도 버린 편집이다.
        current.appearance.theme_overrides.crust = opened.appearance.theme_overrides.crust;
        let out = merge(&opened, &edited, &current);
        assert_theme_of(&out.settings, &edited, "the same color again");
        assert_eq!(
            out.conflicts,
            [
                "appearance.theme",
                "appearance.theme_overrides.blue",
                "appearance.theme_overrides.crust",
            ]
        );
    }

    /// 창과 현재가 같은 테마의 다른 판을 골랐으면 창의 기본색과 밝기를 통째로 쓴다. 연 때의 테마와 같은 색도 현재의
    /// 것으로 바꾸지 않는다. 사용자가 고친 색은 양쪽의 것이 남는다.
    #[test]
    fn a_theme_picked_again_in_the_window_is_not_mixed_with_the_current_edition() {
        let opened = Settings::default();
        let colors = opened.appearance.theme_base.clone();
        let mut current = switched(&opened, "sand");
        current.appearance.theme_base.crust = colors.red;
        current.appearance.theme_overrides.blue = Some(colors.green);
        let mut edited = opened.clone();
        edited.appearance.theme = "sand".into();
        edited.appearance.theme_base.mantle = colors.red;
        edited.appearance.theme_overrides.crust = Some(colors.red);

        let out = merge(&opened, &edited, &current);
        let look = &out.settings.appearance;
        assert_eq!(look.theme, "sand");
        assert_eq!(look.theme_base, edited.appearance.theme_base);
        assert_eq!(look.theme_is_light, edited.appearance.theme_is_light);
        assert_eq!(look.theme_overrides.blue, Some(colors.green));
        assert_eq!(look.theme_overrides.crust, Some(colors.red));
        assert_eq!(
            out.conflicts,
            ["appearance.theme_base", "appearance.theme_is_light"]
        );
    }

    /// 연 때의 테마를 창과 현재가 서로 다른 판으로 업데이트했다. 기본색, 밝기, surface 색 모두 창의 판을 쓴다.
    #[test]
    fn a_theme_updated_in_the_window_is_not_mixed_with_another_edition() {
        let opened = Settings::default();
        let colors = opened.appearance.theme_base.clone();
        let mut current = opened.clone();
        current.appearance.theme_base.crust = colors.red;
        let mut edited = opened.clone();
        edited.appearance.theme_base.mantle = colors.green;

        let out = merge(&opened, &edited, &current);
        assert_eq!(
            out.settings.appearance.theme_base,
            edited.appearance.theme_base
        );
        assert_eq!(out.conflicts, ["appearance.theme_base"]);

        // 창만 업데이트했으면 버린 편집이 없다.
        let out = merge(&opened, &edited, &opened);
        assert_eq!(
            out.settings.appearance.theme_base,
            edited.appearance.theme_base
        );
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    }

    /// 테마가 같으면 양쪽이 고친 서로 다른 색이 모두 남는다.
    #[test]
    fn different_colors_edited_on_the_same_theme_both_stay() {
        let opened = Settings::default();
        let colors = &opened.appearance.theme_base;
        let mut edited = opened.clone();
        edited.appearance.theme_overrides.crust = Some(colors.red);
        let mut current = opened.clone();
        current.appearance.theme_overrides.blue = Some(colors.green);

        let out = merge(&opened, &edited, &current);
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        let overrides = &out.settings.appearance.theme_overrides;
        assert_eq!(overrides.crust, Some(colors.red));
        assert_eq!(overrides.blue, Some(colors.green));
    }

    /// 창이 아무것도 바꾸지 않았으면 저장 시점 설정 그대로다.
    #[test]
    fn an_untouched_window_saves_the_current_settings() {
        let opened = Settings::default();
        let mut current = opened.clone();
        current.terminal_input.set_rule("agent", true).unwrap();
        current.general.shell = "/bin/agent".into();
        let out = merge(&opened, &opened, &current);
        assert!(out.conflicts.is_empty());
        assert_eq!(rules(&out.settings), rules(&current));
        assert_eq!(out.settings.general.shell, "/bin/agent");
    }

    /// 정수 변형 플러그인 설정은 toml 값 왕복을 거친 병합 뒤에도 정수 변형이다. 창이 바꾼 키는 창 값,
    /// 바꾸지 않은 키는 저장 시점 값이다(2^53 밖·i64 끝 포함).
    #[test]
    fn integer_plugin_settings_stay_integers_through_the_merge() {
        use crate::PluginSettingValue::{Integer, Number};
        let set = |s: &mut Settings, key: &str, v| s.set_plugin_setting("com.example.p", key, v);
        let get = |s: &Settings, key: &str| s.plugin_setting("com.example.p", key).cloned();
        let mut opened = Settings::default();
        set(&mut opened, "edited", Integer(1));
        set(&mut opened, "kept", Number(2.0));
        let mut edited = opened.clone();
        set(&mut edited, "edited", Integer(9_007_199_254_740_993));
        let mut current = opened.clone();
        set(&mut current, "kept", Integer(i64::MIN));
        let out = merge(&opened, &edited, &current);
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        assert_eq!(
            get(&out.settings, "edited"),
            Some(Integer(9_007_199_254_740_993))
        );
        assert_eq!(get(&out.settings, "kept"), Some(Integer(i64::MIN)));
    }
}
