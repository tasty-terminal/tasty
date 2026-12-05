use super::*;
use crate::adapters::ui::input::key_level::KeyLevel;
use crate::adapters::ui::popup::command_palette::COMMAND_PALETTE_POPUP_ID;
use crate::adapters::ui::popup::{PopupCloseReason, PopupScope};
use crate::input::tree::links::test_link;
use crate::intent::OpenRequest;
use crate::state::focus_node::FocusNode;

#[test]
fn a_followup_starts_after_settlement_and_does_not_chain_again() {
    let (mut state, session) = crate::state::tests::test_state();
    let engine = session.read();
    let sid = state.focused_surface_id(&engine).expect("selected surface");
    let key = engine.node_of_surface(sid).unwrap().key();
    state.popups.refresh_layout(state.window_key.get(), &engine);
    for def in crate::adapters::ui::popup::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let branch = KeyPath::capture(&state, &engine, FocusNode::Surface(Some(sid)));
    let pick = |_| Some(key);
    let links = [test_link(KeyLevel::Window, &pick)];
    let mut entries = 0;
    let mut first_child = None;
    let outcome = dispatch_with_links(
        &branch,
        &mut state,
        LayoutAccess::Read(&engine),
        &links,
        |cx| {
            if cx.here() == Some(key) {
                entries += 1;
                if let Some(child) = first_child {
                    assert!(
                        cx.reach_own_popup(child).is_none(),
                        "prior close settled before the linked event"
                    );
                } else {
                    let request =
                        OpenRequest::new(COMMAND_PALETTE_POPUP_ID, PopupScope::Surface(sid))
                            .focused();
                    let child = cx.open_own(&request, true).expect("own popup");
                    let target = cx
                        .reach_own_popup(child)
                        .expect("new child is visible immediately");
                    cx.close(target, PopupCloseReason::Escape);
                    first_child = Some(child);
                }
            }
            Flow::Pass
        },
    );
    assert_eq!(outcome, Outcome::Finished(Flow::Pass));
    assert_eq!(entries, 2);
    assert!(
        state
            .popups
            .instance_for(COMMAND_PALETTE_POPUP_ID, &PopupScope::Surface(sid))
            .is_none()
    );
    assert_ne!(state.popups.focus(), first_child);
}
