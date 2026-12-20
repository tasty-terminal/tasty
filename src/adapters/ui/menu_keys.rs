//! 직접 그리는 메뉴의 키. 도구 메뉴와 우클릭 메뉴가 같은 바인딩 판정([`BasicKey`])으로 누름을 고르고, 공용
//! 본문(`tasty_ui_widgets::MenuBody`)에는 판정한 결과만 넘긴다.

use tasty_ui_widgets::{MenuPress, MenuStep};

use crate::adapters::ui::input::key_route::RouteKey;
use crate::adapters::ui::popup::PopupManager;
use crate::adapters::ui::popup::focus::PopupNode;
use crate::adapters::ui::popup::keys::{BasicKey, PopupKeys};
use crate::adapters::ui::sidebar::tools::TOOLS_MENU;

const STEPS: [(BasicKey, MenuStep); 5] = [
    (BasicKey::Down, MenuStep::Next),
    (BasicKey::Tab, MenuStep::Next),
    (BasicKey::Up, MenuStep::Previous),
    (BasicKey::BackTab, MenuStep::Previous),
    (BasicKey::Expand, MenuStep::Run),
];

fn step(key: egui::Key, modifiers: egui::Modifiers, super_held: bool) -> Option<MenuStep> {
    STEPS
        .iter()
        .find(|(basic, _)| basic.matches_egui(key, modifiers, super_held))
        .map(|(_, step)| *step)
}

/// 메뉴가 열린 동안 조상의 단축키보다 먼저 판정하는 키(`PopupDef::keymap`).
pub(crate) fn keymap(key: RouteKey, _: Option<&crate::settings::KeybindingSettings>) -> bool {
    key.key
        .and_then(|k| step(k, key.modifiers, key.super_held))
        .is_some()
}

/// 이번 프레임의 메뉴 조작 누름을 소비해 도착한 순서로 돌려준다. 키 주인이 아니면 비어 있다.
pub(crate) fn take(keys: &mut PopupKeys) -> Vec<MenuPress> {
    let super_held = keys.super_held();
    keys.take_presses_with_repeat(
        |modifiers, key, repeat| {
            step(key, modifiers, super_held).map(|step| MenuPress { step, repeat })
        },
        |_| true,
    )
}

/// 이 팝업이 여기의 키 바인딩으로 조작하는, 직접 그리는 메뉴인지.
pub(crate) fn is_menu(popups: &PopupManager, node: PopupNode) -> bool {
    let PopupNode::Host(instance) = node else {
        return false;
    };
    popups
        .instance(instance)
        .is_some_and(|popup| [TOOLS_MENU, super::fallback_menu::ID].contains(&popup.id))
}
