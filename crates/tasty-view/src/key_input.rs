//! A key and the modifiers that belong to it. Synthetic keys never own a physical held key.
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey, SmolStr};

#[derive(Clone, Debug)]
pub struct KeyInput {
    pub logical: Key,
    pub physical: PhysicalKey,
    pub text: Option<SmolStr>,
    pub modifiers: ModifiersState,
}

impl KeyInput {
    pub fn recorded(token: &str, macos: bool) -> Option<Self> {
        let spec = tasty_settings::keybindings::parse_key_token(token)?;
        let command = tasty_key_match::alt_uses_command(macos);
        let mut modifiers = ModifiersState::empty();
        modifiers.set(ModifiersState::CONTROL, spec.ctrl);
        modifiers.set(ModifiersState::SHIFT, spec.shift);
        modifiers.set(
            ModifiersState::SUPER,
            if command { spec.alt } else { spec.extra },
        );
        modifiers.set(
            ModifiersState::ALT,
            if command { spec.extra } else { spec.alt },
        );
        let physical = tasty_key_match::recorded_physical_key(spec.key);
        let logical: Key = if let Some(named) = tasty_key_match::recorded_named_key(spec.key) {
            Key::Named(named)
        } else {
            let ch = if spec.key == "minus" {
                '-'
            } else {
                spec.key.chars().next()?
            };
            let shifted = if spec.shift { shifted_key(ch) } else { ch };
            Key::Character(shifted.to_string().into())
        };
        let text = match &logical {
            Key::Character(s) => Some(s.clone()),
            Key::Named(NamedKey::Space) => Some(" ".into()),
            Key::Named(NamedKey::Enter) => Some("\r".into()),
            Key::Named(NamedKey::Tab) => Some("\t".into()),
            _ => None,
        };
        Some(Self {
            logical,
            physical,
            text,
            modifiers,
        })
    }
}

fn shifted_key(ch: char) -> char {
    r#"`1234567890-=[]\;',./"#
        .chars()
        .zip(r#"~!@#$%^&*()_+{}|:"<>?"#.chars())
        .find_map(|(k, v)| (k == ch).then_some(v))
        .unwrap_or_else(|| ch.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorder_round_trip_preserves_the_key_and_modifier_axes() {
        for macos in [false, true] {
            for token in [
                "escape",
                "tab",
                "enter",
                "ctrl+alt+extra+shift+f24",
                "alt+;",
                "extra+shift+minus",
                "shift+=",
                "shift+1",
                "ctrl+a",
                "space",
            ] {
                let k = KeyInput::recorded(token, macos).unwrap();
                let back = tasty_key_match::record_any_key(
                    &k.physical,
                    &k.logical,
                    true,
                    false,
                    k.modifiers,
                    macos,
                );
                assert_eq!(back.as_deref(), Some(token));
            }
        }
    }
}
