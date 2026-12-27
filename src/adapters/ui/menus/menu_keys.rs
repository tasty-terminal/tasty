//! 직접 그리는 메뉴의 키. 도구 메뉴와 우클릭 메뉴가 같은 바인딩 판정([`BasicKey`])으로 누름을 고르고, 공용
//! 본문(`tasty_ui_widgets::MenuBody`)에는 판정한 결과만 넘긴다. 배너 더보기 메뉴(`mouse_capture_menu`)는 본문을 따로
//! 그리고 바인딩 판정([`step`])과 egui 포커스 고정([`holds_egui_focus`])만 함께 쓴다.

use tasty_ui_widgets::{MenuBody, MenuMark, MenuPress, MenuRoom, MenuStep};

use crate::adapters::ui::chrome::sidebar::tools::TOOLS_MENU;
use crate::adapters::ui::input::key_route::RouteKey;
use crate::adapters::ui::popup::key_input::focus::PopupNode;
use crate::adapters::ui::popup::key_input::keys::{BasicKey, PopupKeys};
use crate::adapters::ui::popup::{PopupId, PopupInstanceId, PopupManager, menu_boxes};

const STEPS: [(BasicKey, MenuStep); 7] = [
    (BasicKey::Down, MenuStep::Next),
    (BasicKey::Tab, MenuStep::Next),
    (BasicKey::Up, MenuStep::Previous),
    (BasicKey::BackTab, MenuStep::Previous),
    (BasicKey::Expand, MenuStep::Run),
    (BasicKey::Right, MenuStep::Into),
    (BasicKey::Left, MenuStep::Back),
];

pub(crate) fn step(
    key: egui::Key,
    modifiers: egui::Modifiers,
    super_held: bool,
) -> Option<MenuStep> {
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

/// 이번 프레임의 키로 `body`를 움직이고 그린 뒤, 고른 행을 단계마다의 줄 번호로 돌려준다. 펼친 하위 상자는 팝업
/// 층이 이 메뉴의 자리로 알도록 보고한다.
pub(crate) fn show(
    ui: &mut egui::Ui,
    body: &MenuBody<'_>,
    room: egui::Rect,
    mark: &mut MenuMark,
    keys: &mut PopupKeys,
    instance: PopupInstanceId,
) -> Option<Vec<usize>> {
    let ctx = ui.ctx().clone();
    let room = MenuRoom {
        rect: room,
        clip: ctx.viewport_rect(),
    };
    let presses = take(keys, mark);
    let chosen = body.show(ui, &crate::theme::theme(), room, mark, &presses);
    menu_boxes::report(&ctx, instance, mark);
    chosen
}

/// 이번 프레임의 메뉴 조작 누름을 소비해 도착한 순서로 돌려준다. 키 주인이 아니면 비어 있다.
///
/// Esc는 하위 메뉴가 열렸을 때만 가장 안쪽 하위 메뉴를 접는다. 그 밖의 새 Esc는 팝업 층이 메뉴를 닫도록 남긴다.
/// 누르고 있어 되풀이된 Esc는 아무 일도 하지 않는다. 하위 메뉴를 접은 누름 하나가 메뉴까지 닫지 않는다.
fn take(keys: &mut PopupKeys, mark: &MenuMark) -> Vec<MenuPress> {
    let super_held = keys.super_held();
    let mut presses = keys.take_presses_with_repeat(
        |modifiers, key, repeat| {
            step(key, modifiers, super_held).map(|step| MenuPress { step, repeat })
        },
        |_| true,
    );
    let repeated = keys.escape_repeated();
    if mark.submenu_open() || repeated {
        let consumed = keys.consume(BasicKey::Escape);
        if consumed && !repeated {
            presses.push(MenuPress {
                step: MenuStep::Fold,
                repeat: false,
            });
        }
    }
    presses
}

/// 이 팝업이 여기의 키 바인딩으로 조작하는, 직접 그리는 메뉴인지.
pub(crate) fn is_menu(popups: &PopupManager, node: PopupNode) -> bool {
    let PopupNode::Host(instance) = node else {
        return false;
    };
    popups
        .instance(instance)
        .is_some_and(|popup| is_menu_popup(popup.id))
}

/// 이 팝업이 받는 키가 egui 포커스를 움직이지 않는지. 직접 그리는 메뉴와, 고른 행을 스스로 기억하는 배너 더보기
/// 메뉴다. 더보기 메뉴의 Esc 규칙은 일반 팝업과 같아서 [`is_menu_popup`]에는 넣지 않는다.
pub(crate) fn holds_egui_focus(popups: &PopupManager, node: PopupNode) -> bool {
    if is_menu(popups, node) {
        return true;
    }
    let PopupNode::Host(instance) = node else {
        return false;
    };
    popups.instance(instance).is_some_and(|popup| {
        popup.id == super::mouse_capture_menu::MOUSE_CAPTURE_BANNER_MENU_POPUP_ID
    })
}

/// `popup` 선언이 직접 그리는 메뉴인지.
pub(crate) fn is_menu_popup(popup: PopupId) -> bool {
    [TOOLS_MENU, super::super::menus::fallback_menu::ID].contains(&popup)
}
