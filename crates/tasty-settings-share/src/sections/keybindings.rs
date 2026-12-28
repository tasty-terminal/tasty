use std::collections::BTreeMap;

use tasty_account_doc::sections::{
    DesktopKeybindings, Keybindings, MacAltKey, NumberSwitch, PluginCommand, SubEvent,
    SubEventAction as DocAction, SwitchAxis as DocAxis, SwitchModifier,
};
use tasty_account_doc::{KeyToken, Modifiers, Problem, SectionError, actions};
use tasty_host_plugin::registry_state::ShortcutOverride;
use tasty_settings::keybindings::{SubEventAction, SubEventSlot};
use tasty_settings::{KeybindingSettings, Settings, SwitchAxis, SwitchStep};

use super::error;
use crate::PluginShortcuts;

/// 플러그인 명령이 따르는 동작 가운데 앱과 문서의 이름이 다른 것(앱의 이름, 문서의 이름).
const INHERITED_NAMES: [(&str, &str); 3] = [
    ("clipboard.copy", "copy"),
    ("clipboard.paste", "paste"),
    ("clipboard.cut", "cut"),
];

/// 앱에는 있지만 문서의 동작 목록(`tasty_account_doc::actions`)에는 아직 없는 동작. 문서는 모르는 동작이 든 섹션을
/// 거절하므로 내보내지 않고, 가져올 때는 이 기기의 키를 남긴다. 목록에 오르면 여기서 지운다.
pub(crate) const NOT_IN_DOCUMENT: [&str; 1] = ["open_accounts"];

/// 문서와 주고받는 동작.
pub(crate) fn shared_actions() -> impl Iterator<Item = &'static str> {
    KeybindingSettings::binding_fields()
        .map(|(id, _)| *id)
        .filter(|id| !NOT_IN_DOCUMENT.contains(id))
}

/// 문서에 쓸 수 없는 키 이름이 하나라도 있으면 섹션을 만들지 않고 그 자리를 알린다.
pub(crate) fn to_doc(
    settings: &Settings,
    shortcuts: &PluginShortcuts,
) -> Result<Keybindings, SectionError> {
    let keys = &settings.keybindings;
    let modifiers = |text: &str, key: &str| {
        text.parse::<Modifiers>()
            .map_err(|_| error(format!("keybindings.{key}"), Problem::NotAllowed))
    };
    Ok(Keybindings {
        actions: actions_to_doc(keys)?,
        desktop: Some(DesktopKeybindings {
            // 문서에는 윈도우 전환 축의 자리가 없다. 내보내지 않고, 가져올 때 이 기기의 값을 남긴다.
            number_switch: NumberSwitch {
                tab: axis_to_doc(SwitchAxis::Tab, keys)?,
                workspace: axis_to_doc(SwitchAxis::Workspace, keys)?,
                category: axis_to_doc(SwitchAxis::Category, keys)?,
            },
            explorer_drag_flip: modifiers(
                &keys.explorer_drag_flip_modifier,
                "modifiers.explorer_drag_flip",
            )?,
            mac_alt_key: MacAltKey::from_name(&settings.general.mac_alt_key)
                .unwrap_or(MacAltKey::Command),
            sub_events: Some(sub_events_to_doc(&keys.sub_events)?),
            plugin_commands: commands_to_doc(shortcuts)?,
        }),
    })
}

fn token(text: &str, path: impl FnOnce() -> String) -> Result<KeyToken, SectionError> {
    text.parse().map_err(|_| error(path(), Problem::NotAllowed))
}

/// 빈 문자열은 키가 없는 자리다.
fn optional_token(
    text: &str,
    path: impl FnOnce() -> String,
) -> Result<Option<KeyToken>, SectionError> {
    if text.is_empty() {
        return Ok(None);
    }
    token(text, path).map(Some)
}

fn tokens<'a>(
    list: impl IntoIterator<Item = &'a String>,
    path: &str,
) -> Result<Vec<KeyToken>, SectionError> {
    list.into_iter()
        .enumerate()
        .map(|(i, text)| token(text, || format!("{path}[{i}]")))
        .collect()
}

fn actions_to_doc(
    keys: &KeybindingSettings,
) -> Result<BTreeMap<String, Vec<KeyToken>>, SectionError> {
    shared_actions()
        .map(|id| {
            // 빈 문자열은 앱이 바인딩으로 보지 않는다.
            let bindings = keys.get_bindings(id).unwrap_or_default();
            let used = bindings.iter().filter(|text| !text.is_empty());
            let path = format!("keybindings.actions.{id}");
            Ok((id.to_owned(), tokens(used, &path)?))
        })
        .collect()
}

fn axis_to_doc<const N: usize>(
    axis: SwitchAxis,
    keys: &KeybindingSettings,
) -> Result<DocAxis<N>, SectionError> {
    let path = |key: &str| format!("keybindings.number_switch.{key}");
    let modifier = if axis.is_individual(keys) {
        SwitchModifier::Individual
    } else {
        let id = axis.modifier_field_id();
        let held = axis.modifier(keys).parse();
        SwitchModifier::Held(held.map_err(|_| error(path(id), Problem::NotAllowed))?)
    };
    let name = axis.modifier_field_id().trim_end_matches("_modifier");
    let mut slots = std::array::from_fn(|_| None);
    for (i, slot) in slots.iter_mut().enumerate() {
        let text = axis.slot(keys, i).unwrap_or_default();
        *slot = optional_token(text, || path(&format!("{name}_slot_keys[{i}]")))?;
    }
    Ok(DocAxis {
        modifier,
        slots,
        next: optional_token(axis.step(keys, SwitchStep::Next), || {
            path(&format!("{name}_next_key"))
        })?,
        prev: optional_token(axis.step(keys, SwitchStep::Prev), || {
            path(&format!("{name}_prev_key"))
        })?,
    })
}

fn sub_events_to_doc<const N: usize>(
    slots: &[SubEventSlot; N],
) -> Result<[SubEvent; N], SectionError> {
    let mut out = std::array::from_fn(|_| SubEvent::default());
    for (i, (event, slot)) in out.iter_mut().zip(slots).enumerate() {
        let SubEventSlot { combo, action, key } = slot;
        *event = SubEvent {
            combo: tokens(combo, &format!("keybindings.sub_events[{i}].combo"))?,
            action: match action {
                SubEventAction::SendKey => DocAction::SendKey,
                SubEventAction::NextTab => DocAction::NextTab,
                SubEventAction::PrevTab => DocAction::PrevTab,
            },
            key: optional_token(key, || format!("keybindings.sub_events[{i}].key"))?,
        };
    }
    Ok(out)
}

fn commands_to_doc(
    shortcuts: &PluginShortcuts,
) -> Result<BTreeMap<String, BTreeMap<String, PluginCommand>>, SectionError> {
    let mut plugins = BTreeMap::new();
    for (plugin, commands) in shortcuts {
        let mut out = BTreeMap::new();
        for (command, shortcut) in commands {
            let shortcut = match shortcut {
                ShortcutOverride::Key { value } => PluginCommand::Key(tokens(
                    value,
                    &format!("keybindings.plugin_commands.{plugin:?}.{command:?}.value"),
                )?),
                ShortcutOverride::Inherit { source } => {
                    let name = INHERITED_NAMES.iter().find(|(app, _)| app == source);
                    PluginCommand::Inherit(name.map_or(source.as_str(), |(_, doc)| doc).to_owned())
                }
                ShortcutOverride::None => PluginCommand::None,
            };
            out.insert(command.clone(), shortcut);
        }
        if !out.is_empty() {
            plugins.insert(plugin.clone(), out);
        }
    }
    Ok(plugins)
}

/// 섹션을 설정에 옮기고 플러그인 명령 단축키를 돌려준다. 스크립트 단축키와 윈도우 전환 키는 이 기기의 것을 남긴다.
pub(crate) fn apply(section: Keybindings, settings: &mut Settings) -> PluginShortcuts {
    let defaults = KeybindingSettings::default();
    let keys = &mut settings.keybindings;
    let filled = actions::fill_actions(
        &section.actions,
        &default_actions(&defaults),
        KeybindingSettings::may_use_same_keys,
    );
    for (id, tokens) in filled {
        keys.clear_field(&id);
        for token in tokens {
            keys.add_binding(&id, token.to_string());
        }
    }
    // 데스크톱으로 읽은 섹션에는 항상 있다.
    let Some(desktop) = section.desktop else {
        return PluginShortcuts::new();
    };
    axis_from_doc(SwitchAxis::Tab, desktop.number_switch.tab, keys);
    axis_from_doc(SwitchAxis::Workspace, desktop.number_switch.workspace, keys);
    axis_from_doc(SwitchAxis::Category, desktop.number_switch.category, keys);
    keys.explorer_drag_flip_modifier = desktop.explorer_drag_flip.to_string();
    keys.sub_events = desktop
        .sub_events
        .map_or(defaults.sub_events, |events| events.map(sub_event_from_doc));
    settings.general.mac_alt_key = desktop.mac_alt_key.as_str().to_owned();
    commands_from_doc(desktop.plugin_commands)
}

fn default_actions(defaults: &KeybindingSettings) -> BTreeMap<String, Vec<KeyToken>> {
    shared_actions()
        .map(|id| {
            let bindings = defaults.get_bindings(id).unwrap_or_default();
            let tokens = bindings.iter().filter_map(|text| text.parse().ok());
            (id.to_owned(), tokens.collect())
        })
        .collect()
}

fn axis_from_doc<const N: usize>(
    axis: SwitchAxis,
    from: DocAxis<N>,
    keys: &mut KeybindingSettings,
) {
    let text = |key: Option<KeyToken>| key.map(|k| k.to_string()).unwrap_or_default();
    let modifier = match from.modifier {
        SwitchModifier::Held(held) => held.to_string(),
        SwitchModifier::Individual => KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER.to_owned(),
    };
    axis.set_modifier(keys, &modifier);
    for (i, slot) in from.slots.into_iter().enumerate() {
        axis.set_slot(keys, i, &text(slot));
    }
    axis.set_step(keys, SwitchStep::Next, &text(from.next));
    axis.set_step(keys, SwitchStep::Prev, &text(from.prev));
}

fn sub_event_from_doc(event: SubEvent) -> SubEventSlot {
    SubEventSlot {
        combo: event.combo.iter().map(KeyToken::to_string).collect(),
        action: match event.action {
            DocAction::SendKey => SubEventAction::SendKey,
            DocAction::NextTab => SubEventAction::NextTab,
            DocAction::PrevTab => SubEventAction::PrevTab,
        },
        key: event.key.map(|k| k.to_string()).unwrap_or_default(),
    }
}

fn commands_from_doc(
    plugins: BTreeMap<String, BTreeMap<String, PluginCommand>>,
) -> PluginShortcuts {
    let shortcut = |command| match command {
        PluginCommand::Key(tokens) => ShortcutOverride::Key {
            value: tokens.iter().map(KeyToken::to_string).collect(),
        },
        PluginCommand::Inherit(source) => {
            let name = INHERITED_NAMES.iter().find(|(_, doc)| *doc == source);
            ShortcutOverride::Inherit {
                source: name.map_or(source, |(app, _)| (*app).to_owned()),
            }
        }
        PluginCommand::None => ShortcutOverride::None,
    };
    plugins
        .into_iter()
        .map(|(plugin, commands)| {
            let commands = commands.into_iter().map(|(id, c)| (id, shortcut(c)));
            (plugin, commands.collect())
        })
        .collect()
}
