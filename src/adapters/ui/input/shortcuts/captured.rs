//! 키가 도착했을 때 일치한 명령과 숫자 슬롯을 기록한다. 실행 시점에는 대상의 생존과 실행 가능 여부만 확인한다.
use winit::keyboard::{Key, ModifiersState};

use super::ExplorerKeyUse;
use super::numeric::NumericSwitch;
use crate::adapters::ui::input::key_level::{
    FieldLevel, KEYBINDING_LEVELS, KeyLevel, PathLevels, numeric_axis_level,
};
use crate::settings::KeybindingSettings;
use crate::state::display::WindowKeys;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HostCommands {
    pub(crate) levels: PathLevels,
    fields: Vec<(&'static str, KeyLevel)>,
    script: Option<String>,
    sub_event: Option<tasty_settings::keybindings::SubEventSlot>,
    numeric: Option<NumericSwitch>,
    window_control: Option<&'static str>,
    cancel_address: bool,
}

impl HostCommands {
    /// 창 종류로 이미 거른 설정(`state::display::bindings`)이나 메인 창의 설정에서 고른다.
    pub(crate) fn capture(
        kb: &KeybindingSettings,
        explorer: ExplorerKeyUse,
        categories: bool,
        key: &Key,
        mods: ModifiersState,
    ) -> Self {
        let window = WindowKeys {
            display: false,
            window_switch: true,
        };
        Self::capture_in(window, kb, explorer, categories, key, mods)
    }

    pub(crate) fn capture_in(
        window: WindowKeys,
        kb: &KeybindingSettings,
        explorer: ExplorerKeyUse,
        categories: bool,
        key: &Key,
        mods: ModifiersState,
    ) -> Self {
        let display = window.display;
        let mut commands = Self {
            cancel_address: explorer.cancels_address_check,
            ..Self::default()
        };
        if commands.cancel_address {
            commands.levels = commands.levels.with(KeyLevel::Surface);
        }
        for &(field, kind) in KEYBINDING_LEVELS {
            if !crate::state::display::action_available_in(display, field) {
                continue;
            }
            let Some(level) = kind.level() else { continue };
            if !matches!(kind, FieldLevel::Level(_) | FieldLevel::Explorer(_)) {
                continue;
            }
            if kb
                .get_bindings(field)
                .is_some_and(|keys| super::matches_any_binding(keys, key, mods))
            {
                commands.fields.push((field, level));
                if !matches!(kind, FieldLevel::Explorer(binding) if !explorer.accepts(binding)) {
                    commands.levels = commands.levels.with(level);
                }
            }
        }
        if !display
            && let Some(slot) = kb
                .sub_events
                .iter()
                .find(|s| s.is_live() && tasty_key_match::matches_any_binding(&s.combo, key, mods))
        {
            commands.sub_event = Some(slot.clone());
            commands.levels = commands.levels.with(KeyLevel::Window);
        }
        commands.window_control = super::window_control::window_control_action(
            kb,
            key,
            mods,
            super::window_control::OS_MENU_OWNS_FIRST,
        );
        if let Some(b) = kb
            .script_bindings
            .iter()
            .find(|b| tasty_key_match::matches_binding(&b.combo, key, mods))
        {
            commands.script = Some(b.script_id.clone());
            commands.levels = commands.levels.with(KeyLevel::Window);
        }
        commands.numeric = NumericSwitch::capture(kb, key, mods, categories, window.window_switch)
            .filter(|cmd| {
                !display
                    || matches!(
                        cmd.axis,
                        crate::adapters::ui::input::key_level::NumericAxis::Tab
                    )
            });
        if let Some(command) = commands.numeric {
            commands.levels = commands.levels.with(numeric_axis_level(command.axis));
        }
        commands
    }
    pub(crate) fn has(&self, field: &str) -> bool {
        self.fields.iter().any(|&(id, _)| id == field)
    }
    pub(crate) fn at(&self, level: KeyLevel) -> NodeCommands<'_> {
        NodeCommands {
            captured: self,
            level,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct NodeCommands<'a> {
    captured: &'a HostCommands,
    pub(crate) level: KeyLevel,
}

impl<'a> NodeCommands<'a> {
    pub(crate) fn sub_event(self) -> Option<&'a tasty_settings::keybindings::SubEventSlot> {
        self.captured
            .sub_event
            .as_ref()
            .filter(|_| self.level == KeyLevel::Window)
    }

    pub(crate) fn script_id(self) -> Option<&'a str> {
        self.captured
            .script
            .as_deref()
            .filter(|_| self.level == KeyLevel::Window)
    }
    pub(crate) fn window_control(self) -> Option<&'static str> {
        self.captured
            .window_control
            .filter(|_| self.level == KeyLevel::Window)
    }
    pub(crate) fn numeric(self) -> Option<NumericSwitch> {
        self.captured
            .numeric
            .filter(|n| numeric_axis_level(n.axis) == self.level)
    }
    pub(crate) fn cancels_address(self) -> bool {
        self.level == KeyLevel::Surface && self.captured.cancel_address
    }

    pub(crate) fn has(self, field: &str) -> bool {
        self.captured.fields.contains(&(field, self.level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_edits_do_not_retarget_a_captured_shortcut() {
        let mut kb = KeybindingSettings::default();
        let combo = vec!["f8".to_owned()];
        kb.new_tab.clone_from(&combo);
        kb.zoom_in.clone_from(&combo);
        kb.script_bindings.push(tasty_settings::ScriptBinding {
            combo: "f8".into(),
            script_id: "first".into(),
        });
        kb.tab_switch_modifier = KeybindingSettings::INDIVIDUAL_SWITCH_MODIFIER.into();
        kb.tab_switch_slot_keys[0] = "f8".into();
        let key = Key::Named(winit::keyboard::NamedKey::F8);
        let capture = |kb: &KeybindingSettings| {
            HostCommands::capture(kb, Default::default(), true, &key, ModifiersState::empty())
        };
        let original = capture(&kb);
        kb.new_tab.clear();
        kb.script_bindings[0].script_id = "second".into();
        kb.tab_switch_slot_keys.swap(0, 1);
        let later = capture(&kb);
        assert!(original.at(KeyLevel::Pane).has("new_tab"));
        assert!(!original.at(KeyLevel::Surface).has("new_tab"));
        assert!(original.at(KeyLevel::Surface).has("zoom_in"));
        assert!(!later.at(KeyLevel::Pane).has("new_tab"));
        assert_eq!(original.script.as_deref(), Some("first"));
        assert_eq!(later.script.as_deref(), Some("second"));
        assert_ne!(original.numeric.unwrap(), later.numeric.unwrap());
    }
}
