//! 바뀌는 값 가운데 섹션에 없어서 바뀌는 것을 센다.

use std::collections::{BTreeMap, BTreeSet};

use tasty_account_doc::{Document, KeyToken, Modifiers, ReadSection, Section};
use tasty_host_plugin::host_actions::is_inheritable;
use tasty_host_plugin::registry_state::ShortcutOverride;
use tasty_settings::{KeybindingSettings, PluginSettingValue, Settings, SwitchAxis};
use toml::Value;

use crate::import::{child, leaves};
use crate::{DroppedValue, InstalledPlugins, PluginShortcuts};

const ACTIONS: &str = "keybindings.actions";
const NUMBER_SWITCH: &str = "keybindings.number_switch";
/// 문서의 `number_switch`에 자리가 있는 축. 윈도우 축은 문서에 없어 가져와도 바뀌지 않는다.
const SHARED_AXES: [SwitchAxis; 3] = [SwitchAxis::Tab, SwitchAxis::Workspace, SwitchAxis::Category];

/// 섹션에 없어서 바뀌는 값의 수. 둘은 겹치지 않는다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Missing {
    /// 기본값이 되는 값.
    pub(crate) reset: usize,
    /// 기본 키의 일부나 전부를 섹션의 다른 동작이 쓰고 있어, 기본 키를 모두 얻지 못하는 동작.
    pub(crate) default_taken: usize,
}

/// 저장하는 꼴의 값에서 본, 섹션을 적용하기 전과 달라진 자리.
pub(crate) struct Written<'a> {
    pub(crate) before: &'a BTreeMap<String, Value>,
    /// 달라진 자리와 새 값.
    pub(crate) changed: &'a BTreeMap<String, Option<Value>>,
}

/// 섹션에 없는 값의 자리. 문서의 경로다.
pub(crate) fn lacking(read: &ReadSection, document: &Document) -> Vec<String> {
    let mut out = read.defaulted.clone();
    match &read.section {
        // 문서 읽기는 이 값이 없다는 것을 따로 적지 않는다. 언어 코드가 없는 것은 빠진 값이 아니라 기기의 언어를
        // 따른다는 뜻이라 넣지 않는다.
        Section::TerminalInput(section)
            if section.rules.is_empty() && !holds(document, "terminal_input", "rules") =>
        {
            out.push("terminal_input.rules".to_owned());
        }
        Section::Keybindings(section) => {
            let missing = KeybindingSettings::binding_fields()
                .filter(|(id, _)| !section.actions.contains_key(*id));
            out.extend(missing.map(|(id, _)| child(ACTIONS, id)));
        }
        _ => {}
    }
    // 섹션에 있지만 쓸 수 없는 값은 버린 값으로 이미 센다.
    out.retain(|path| !read.dropped.iter().any(|value| under(&value.path, path)));
    out
}

fn holds(document: &Document, section: &str, key: &str) -> bool {
    let table = document.as_str().parse::<toml::Table>().ok();
    table.is_some_and(|table| table.get(section).is_some_and(|s| s.get(key).is_some()))
}

/// `path`가 `root`이거나 그 아래인지.
fn under(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

/// 문서의 자리에 있는 설정의 자리.
fn settings_paths(path: &str) -> Vec<String> {
    match path {
        // 동작은 하나씩 적혀 있다. 따로 정하지 않은 터미널 글꼴은 기본 글꼴을 따를 뿐 기본값으로 돌아가지 않는다.
        ACTIONS | "appearance.terminal_font" => Vec::new(),
        "keybindings.mac" | "keybindings.mac.alt_key" => vec!["general.mac_alt_key".to_owned()],
        "keybindings.modifiers" | "keybindings.modifiers.explorer_drag_flip" => {
            vec!["keybindings.explorer_drag_flip_modifier".to_owned()]
        }
        NUMBER_SWITCH => SHARED_AXES
            .iter()
            .flat_map(|axis| {
                let name = axis.modifier_field_id().trim_end_matches("_modifier");
                ["modifier", "slot_keys", "next_key", "prev_key"]
                    .map(|part| format!("keybindings.{name}_{part}"))
            })
            .collect(),
        _ => {
            let flat = [ACTIONS, NUMBER_SWITCH]
                .iter()
                .find_map(|table| path.strip_prefix(table)?.strip_prefix('.'));
            vec![flat.map_or_else(|| path.to_owned(), |name| format!("keybindings.{name}"))]
        }
    }
}

/// 배열 한 칸 안의 자리(칸의 번호, 칸 안의 이름).
type Slot<'a> = (usize, &'a str);

/// 문서의 자리를 배열과 그 한 칸 안의 자리로 나눈다. 설정은 배열을 통째로 한 자리에 저장한다.
fn split_slot(path: &str) -> (&str, Option<Slot<'_>>) {
    let slot = path.split_once('[').and_then(|(list, rest)| {
        let (index, name) = rest.split_once("].")?;
        Some((list, (index.parse().ok()?, name)))
    });
    slot.map_or((path, None), |(list, slot)| (list, Some(slot)))
}

/// 자리가 배열의 한 칸 안이면 그 값, 아니면 `value` 그대로.
fn pick<'a>(value: Option<&'a Value>, slot: Option<Slot<'_>>) -> Option<&'a Value> {
    match slot {
        Some((index, name)) => value?.get(index)?.get(name),
        None => value,
    }
}

/// `lacking`의 자리에서 바뀌는 값을 센다. 자리가 표면 그 아래의 값을 하나씩 센다. 배열은 여러 칸이 바뀌어도 저장하는
/// 자리가 하나라 1이다.
pub(crate) fn count(lacking: &[String], written: &Written<'_>) -> Missing {
    let defaults = leaves(&Settings::default(), "");
    let mut out = Missing::default();
    let mut seen = BTreeSet::new();
    for doc_path in lacking {
        let is_action = under(doc_path, ACTIONS);
        let (doc_path, slot) = split_slot(doc_path);
        for root in settings_paths(doc_path) {
            for (path, after) in written
                .changed
                .iter()
                .filter(|(path, _)| under(path, &root))
            {
                let same = |a: Option<&Value>, b: Option<&Value>| {
                    // 단축키는 글자가 아니라 키로 견준다.
                    if under(path, "keybindings") {
                        let form = |v: Option<&Value>| v.map(|v| canonical(v, is_action));
                        form(a) == form(b)
                    } else {
                        a == b
                    }
                };
                // 새 배치에 없는 도구 모음은 기본값이 되는 것이 아니라 없어진다.
                let is_gone = after.is_none() && under(path, "bars.toolbars");
                let before = pick(written.before.get(path), slot);
                let after = pick(after.as_ref(), slot);
                if is_gone || same(before, after) || !seen.insert(path) {
                    continue;
                }
                if same(after, pick(defaults.get(path), slot)) {
                    out.reset += 1;
                } else if is_action {
                    out.default_taken += 1;
                }
            }
        }
    }
    out
}

/// 같은 키를 같은 글자로 적은 값. 동작에서 빈 글자는 단축키가 아니므로 뺀다.
fn canonical(value: &Value, is_action: bool) -> Value {
    let each = |value| canonical(value, is_action);
    match value {
        Value::String(text) => Value::String(canonical_key(text)),
        Value::Array(list) => Value::Array(
            list.iter()
                .filter(|item| !is_action || item.as_str() != Some(""))
                .map(each)
                .collect(),
        ),
        Value::Table(table) => {
            Value::Table(table.iter().map(|(k, v)| (k.clone(), each(v))).collect())
        }
        other => other.clone(),
    }
}

/// `-`와 `minus`는 같은 키다. 키가 아닌 글자는 그대로 둔다.
fn canonical_key(text: &str) -> String {
    if let Ok(modifiers) = text.parse::<Modifiers>() {
        return modifiers.to_string();
    }
    let Ok(token) = text.parse::<KeyToken>() else {
        return text.to_owned();
    };
    let text = token.to_string();
    match text.strip_suffix('-') {
        Some(held) if token.key() == Some("-") => format!("{held}minus"),
        _ => text,
    }
}

/// 플러그인의 값 가운데 화면에 말하는 수.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PluginCount {
    /// 바뀌는 값. 명령 하나는 저장하는 꼴에서 둘로 나뉘어도 1이다.
    pub(crate) changes: usize,
    /// 그 가운데 섹션에 없어 선언의 기본값으로 돌아가는 값.
    pub(crate) reset: usize,
}

/// 명령 단축키의 수. `dropped`에 있는 명령은 버린 값으로 이미 세므로 돌아가는 값에 넣지 않는다.
pub(crate) fn plugin_shortcuts(
    before: &PluginShortcuts,
    after: &PluginShortcuts,
    dropped: &[DroppedValue],
    plugins: &dyn InstalledPlugins,
) -> PluginCount {
    compare(
        before,
        after,
        |id, command| plugins.command_default(id, command),
        same_shortcut,
        |id, command| {
            let path = child(&child("keybindings.plugin_commands", id), command);
            dropped.iter().any(|value| under(&value.path, &path))
        },
    )
}

/// 플러그인 설정값의 수.
pub(crate) fn plugin_settings(
    before: &Settings,
    after: &Settings,
    plugins: &dyn InstalledPlugins,
) -> PluginCount {
    compare(
        &before.plugin_settings,
        &after.plugin_settings,
        |id, key| plugins.setting_default(id, key),
        |a, b, _| same_setting(a, b),
        |_, _| false,
    )
}

/// 저장된 값이 없으면 선언의 기본값으로 보고 견준다. 선언이 없는 값은 저장된 그대로 견주며, 지워져도 돌아갈 기본값이
/// 없다.
fn compare<T: PartialEq>(
    before: &BTreeMap<String, BTreeMap<String, T>>,
    after: &BTreeMap<String, BTreeMap<String, T>>,
    default: impl Fn(&str, &str) -> Option<T>,
    same: impl Fn(&T, &T, &T) -> bool,
    is_dropped: impl Fn(&str, &str) -> bool,
) -> PluginCount {
    let names: BTreeSet<(&str, &str)> = [before, after]
        .into_iter()
        .flatten()
        .flat_map(|(id, values)| values.keys().map(move |key| (id.as_str(), key.as_str())))
        .collect();
    let mut out = PluginCount::default();
    for (id, key) in names {
        let (had, has) = (
            before.get(id).and_then(|values| values.get(key)),
            after.get(id).and_then(|values| values.get(key)),
        );
        let default = default(id, key);
        let is_same = match &default {
            Some(default) => same(had.unwrap_or(default), has.unwrap_or(default), default),
            None => had == has,
        };
        if is_same {
            continue;
        }
        out.changes += 1;
        if has.is_none() && default.is_some() && !is_dropped(id, key) {
            out.reset += 1;
        }
    }
    out
}

/// 정한 방식과 키가 같은지. 따를 수 없는 동작을 가리키면 선언의 기본값으로 동작한다.
fn same_shortcut(a: &ShortcutOverride, b: &ShortcutOverride, default: &ShortcutOverride) -> bool {
    let form = |shortcut: &ShortcutOverride| match shortcut {
        ShortcutOverride::Inherit { source } if !is_inheritable(source) => plain(default),
        other => plain(other),
    };
    form(a) == form(b)
}

/// 키를 견줄 수 있게 적은 단축키. 키가 하나도 없으면 쓰지 않게 한 것과 같다.
fn plain(shortcut: &ShortcutOverride) -> ShortcutOverride {
    let ShortcutOverride::Key { value } = shortcut else {
        return shortcut.clone();
    };
    let keys = value.iter().filter(|key| !key.is_empty());
    let value: Vec<_> = keys.map(|key| canonical_key(key)).collect();
    if value.is_empty() {
        ShortcutOverride::None
    } else {
        ShortcutOverride::Key { value }
    }
}

/// 정수와 실수로 달리 저장한 같은 수도 같은 값이다.
fn same_setting(a: &PluginSettingValue, b: &PluginSettingValue) -> bool {
    use PluginSettingValue::{Integer, Number};
    /// 2^63. 이보다 작은 정수 꼴의 실수는 `i64`로 그대로 옮겨진다.
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    match (a, b) {
        (Integer(int), Number(real)) | (Number(real), Integer(int)) => {
            real.fract() == 0.0 && (-LIMIT..LIMIT).contains(real) && *real as i64 == *int
        }
        (Number(a), Number(b)) => a == b || (a.is_nan() && b.is_nan()),
        _ => a == b,
    }
}

/// 플러그인의 값이 저장되는 자리인지.
pub(crate) fn is_plugin_value(path: &str) -> bool {
    under(path, "plugin_shortcuts") || under(path, "plugin_settings")
}
