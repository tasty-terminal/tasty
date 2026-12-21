//! 입력 몫 하나를 egui가 두 번 그릴 때의 키 주인. egui는 크기를 다시 재야 하면 같은 `run` 안에서 사건 없이 패스를 한 번
//! 더 돌린다.

use super::*;

const FIRST: PopupNode = PopupNode::Plugin(1);
const SECOND: PopupNode = PopupNode::Plugin(2);

fn press(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn owner(node: PopupNode) -> Option<PopupKeyOwner> {
    match node {
        PopupNode::Plugin(id) => Some(PopupKeyOwner::Plugin(id)),
        PopupNode::Host(_) => Some(PopupKeyOwner::Host),
    }
}

/// 다시 그린 패스도 같은 몫의 결속을 읽고, 뒤 몫의 결속과 넘긴 Esc는 다음 패스에 그대로 남는다.
#[test]
fn a_pass_drawn_twice_leaves_the_next_segment_for_the_next_pass() {
    let mut popups = PopupManager::new();
    popups.bind_input_key_owner(FIRST);
    let queue = [press(egui::Key::A)];
    assert!(popups.cut_key_frame(&queue, Incoming::Press, None, NodeChange::Same));
    popups.bind_input_key_owner(SECOND);
    popups.hand_escape_to_bound_owner(false, vec![(queue.len(), press(egui::Key::Escape))]);

    popups.begin_key_pass(false);
    for drawn in 0..2 {
        assert_eq!(popups.frame_bound_key_owner(), Some(FIRST), "{drawn}");
        let keys = popups.decide_frame_keys(None);
        assert_eq!((keys.owner, keys.bound), (owner(FIRST), true), "{drawn}");
        assert!(popups.take_handed_escape().is_empty(), "{drawn}");
        assert_eq!(popups.frame_bound_key_owner(), Some(FIRST), "{drawn}");
    }
    popups.close_key_pass();

    popups.begin_key_pass(false);
    assert_eq!(popups.frame_bound_key_owner(), Some(SECOND));
    assert_eq!(popups.decide_frame_keys(None).owner, owner(SECOND));
    assert!(!popups.take_handed_escape().is_empty());
    popups.close_key_pass();
    assert_eq!(popups.frame_bound_key_owner(), None);
}

/// 첫 그리기가 꺼내지 않은 넘긴 Esc는 다시 그린 패스의 주인이 받는다.
#[test]
fn an_escape_not_taken_by_the_first_drawing_is_there_for_the_second() {
    let mut popups = PopupManager::new();
    popups.bind_input_key_owner(FIRST);
    popups.hand_escape_to_bound_owner(false, vec![(0, press(egui::Key::Escape))]);
    popups.begin_key_pass(false);
    popups.decide_frame_keys(None);
    assert_eq!(popups.decide_frame_keys(None).owner, owner(FIRST));
    assert!(!popups.take_handed_escape().is_empty());
}
