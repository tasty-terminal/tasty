//! 창을 덮지 않는 메뉴(Tools 메뉴, 접힌 레일의 카테고리 메뉴)가 열린 채 명령 팔레트 단축키를 누르면 그 메뉴를 닫고
//! 팔레트를 띄운다. 키가 단축키 단계까지 가는지는 창과 같은 단계 4 판정으로, 메뉴가 닫히고 팔레트가 뜨는지는 단축키가
//! 내는 intent(`keybinding.rs` toggle_command_palette)를 처리기로 반영해 함께 본다.

use super::popup::handle;
use super::{OpenRequest, UiIntent};
use crate::adapters::ui::input::key_nodes::path_receiver;
use crate::adapters::ui::input::key_route::KeyReceiver;
use crate::adapters::ui::popup::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::rail_category::RAIL_CATEGORY_POPUP_ID;
use crate::adapters::ui::popup::window_input_test_support::window_key_decision_of;
use crate::model::popup_kind::PopupScope;

/// 팔레트 단축키(기본 preset 의 Ctrl+Shift+P).
fn palette_key() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::P,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
    }
}

/// 메뉴 하나를 사용자 요청으로 연 장면에서 팔레트 단축키를 누른다. 단축키 단계에 닿는지 먼저 단정하고, 그 단축키가
/// 내는 intent 를 반영한 뒤 (메뉴가 열려 있는지, 팔레트가 열려 있는지)를 돌려준다.
fn press_palette_over(
    menu: crate::intent::DispatchedIntent,
    menu_id: &'static str,
) -> (bool, bool) {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_state();
    for def in crate::adapters::ui::popup::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let mut engine = session.borrow_mut();
    handle(&mut state, &mut engine, &menu);
    assert!(state.popups.is_open(menu_id), "{menu_id} 가 열린다");
    let read = engine.read();
    state.normalize_focus(&read);
    let decision = window_key_decision_of(&state, &read, &palette_key(), false);
    assert!(
        matches!(path_receiver(decision), Some(KeyReceiver::Shortcut { .. })),
        "{menu_id} 가 열린 채 누른 팔레트 단축키는 단축키 단계에 닿는다: {decision:?}"
    );
    drop(read);
    let toggle = UiIntent::TogglePopup(
        OpenRequest::new(COMMAND_PALETTE_POPUP_ID, PopupScope::Window)
            .centered()
            .focused(),
    )
    .from_user_shortcut("toggle_command_palette");
    handle(&mut state, &mut engine, &toggle);
    (
        state.popups.is_open(menu_id),
        state.popups.is_open(COMMAND_PALETTE_POPUP_ID),
    )
}

/// Given Tools 메뉴가 열린 창, When 팔레트 단축키를 누르면, Then Tools 메뉴는 닫히고 팔레트가 뜬다.
#[test]
fn the_palette_shortcut_closes_an_open_tools_menu() {
    let menu = UiIntent::OpenPopup(
        OpenRequest::new("tools_menu", PopupScope::Window)
            .at(egui::pos2(40.0, 400.0))
            .focused(),
    )
    .from_user_menu("tools_button");
    let (menu_open, palette_open) = press_palette_over(menu, "tools_menu");
    assert!(!menu_open, "Tools 메뉴가 닫힌다");
    assert!(palette_open, "팔레트가 뜬다");
}

/// Given 접힌 레일의 카테고리 메뉴가 열린 창, When 팔레트 단축키를 누르면, Then 그 메뉴는 닫히고 팔레트가 뜬다.
#[test]
fn the_palette_shortcut_closes_an_open_rail_category_menu() {
    let menu = UiIntent::ReopenPopup(
        OpenRequest::new(RAIL_CATEGORY_POPUP_ID, PopupScope::Window)
            .at(egui::pos2(58.0, 120.0))
            .focused()
            .with_payload(crate::adapters::ui::popup::PopupPayload::RailCategory(0)),
    )
    .from_user_menu("rail_category_button");
    let (menu_open, palette_open) = press_palette_over(menu, RAIL_CATEGORY_POPUP_ID);
    assert!(!menu_open, "레일 카테고리 메뉴가 닫힌다");
    assert!(palette_open, "팔레트가 뜬다");
}
