//! 메뉴가 열린 채 저널 게시로 보류된 키는 그사이 창을 다시 그려도 그 메뉴가 받는다.
use super::{S, open_rig};
use crate::adapters::ui::menus::fallback_menu::{ID, Menu};
use crate::model::popup_kind::PopupScope;
use crate::platform::native_menu::MenuItem;

#[test]
#[ignore = "requires the isolated X11 E2E display and a GPU adapter"]
fn keys_held_while_a_menu_is_open_reach_it_after_a_redraw() {
    let _home = crate::test_support::IsolatedHome::new();
    let mut rig = open_rig(S);
    let ctx = rig.main_view().base.gpu.egui_ctx.clone();
    // 열린 뒤 그린 패스 수가 짝수든 홀수든 같아야 한다.
    for drawn in 2..4 {
        rig.take_trace();
        rig.frame();
        let items = [1, 2, 3].map(|id| MenuItem::new(id, format!("Row {id}")));
        let (menu, pos) = Menu::new(&ctx, &items, egui::pos2(200.0, 200.0));
        rig.state().dialogs.fallback_menu = Some(menu);
        let request = crate::intent::OpenRequest::new(ID, PopupScope::Window)
            .at(pos)
            .focused();
        // intent-exempt: 연 뒤에 그리는 패스 수를 정하려고 시험 준비가 메뉴를 그 자리에서 연다.
        rig.state()
            .popups
            .open_request(&request, true)
            .expect("the menu opens");
        for _ in 0..drawn {
            rig.take_trace();
            rig.frame();
        }
        for name in ["Down", "Tab", "Return"] {
            assert!(rig.state().popups.is_open(ID), "before {name}");
            let held = rig.held_key(name);
            rig.resume_after_a_redraw(held);
            // 창은 앞 키가 끝날 때까지 다음 키를 붙잡으므로 키가 메뉴에 닿기까지 몇 패스가 걸린다.
            for _ in 0..4 {
                rig.take_trace();
                rig.frame();
            }
        }
        let menu = rig.state().dialogs.fallback_menu.as_ref();
        assert_eq!(menu.and_then(|m| m.choice), Some(2), "drawn={drawn}");
        assert!(!rig.state().popups.is_open(ID));
    }
}
