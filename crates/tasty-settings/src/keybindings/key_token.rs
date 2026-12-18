//! The recorder stores modifier axes, independent of OS key labels.
use super::parse::{ParsedBinding, parse_binding};
use serde::{Deserialize, Serialize};

pub const SUB_EVENT_SLOT_COUNT: usize = 10;
pub const SUB_EVENT_FIELDS: [&str; SUB_EVENT_SLOT_COUNT] = [
    "sub_event_1",
    "sub_event_2",
    "sub_event_3",
    "sub_event_4",
    "sub_event_5",
    "sub_event_6",
    "sub_event_7",
    "sub_event_8",
    "sub_event_9",
    "sub_event_10",
];

/// The Alt and Extra axes are translated to physical modifiers by the receiver.
pub fn parse_key_token(token: &str) -> Option<ParsedBinding<'_>> {
    let spec = parse_binding(token)?;
    let key = spec.key;
    let single =
        key.chars().count() == 1 && !key.chars().any(|c| c.is_control() || c.is_whitespace());
    let named = matches!(
        key,
        "escape"
            | "tab"
            | "space"
            | "enter"
            | "backspace"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "up"
            | "down"
            | "left"
            | "right"
            | "minus"
    );
    let function = key.strip_prefix('f').is_some_and(|n| {
        !n.starts_with('0')
            && n.bytes().all(|b| b.is_ascii_digit())
            && matches!(n.parse::<u8>(), Ok(1..=24))
    });
    (single || named || function).then_some(spec)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubEventAction {
    #[default]
    SendKey,
    NextTab,
    PrevTab,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubEventSlot {
    pub combo: Vec<String>,
    pub action: SubEventAction,
    pub key: String,
}
impl SubEventSlot {
    pub fn empty_set() -> [Self; SUB_EVENT_SLOT_COUNT] {
        std::array::from_fn(|_| Self::default())
    }
    pub fn is_live(&self) -> bool {
        self.action != SubEventAction::SendKey || parse_key_token(&self.key).is_some()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorded_key_tokens_and_incomplete_slots() {
        for token in [
            "escape",
            "ctrl+tab",
            "alt+extra+shift+enter",
            "ctrl++",
            "shift+minus",
            "extra+;",
            "f24",
            "가",
        ] {
            assert!(parse_key_token(token).is_some(), "{token}");
        }
        for token in [
            "",
            " ",
            "ctrl",
            "ctrl+ctrl+a",
            "shift+",
            "f0",
            "f01",
            "f25",
            "cmd+a",
            "two keys",
        ] {
            assert!(parse_key_token(token).is_none(), "{token}");
        }
        let mut slot = SubEventSlot::default();
        assert!(!slot.is_live());
        slot.action = SubEventAction::NextTab;
        assert!(slot.is_live());
    }
}
