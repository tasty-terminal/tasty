//! 팝업 내용의 Tab 이 끝을 지난 때의 알림과, 들어오고 나갈 때 내용의 포커스.

use egui::{Id, Key};
use tasty_plugin_protocol::{
    FocusExitWire, ModifiersWire, PopupSetContextParams, RawInputEventWire, RawInputWire,
};

use super::{EguiMeshPopup, MeshFrame};

const FORWARD: Option<FocusExitWire> = Some(FocusExitWire::Forward);
const BACKWARD: Option<FocusExitWire> = Some(FocusExitWire::Backward);

struct Page {
    popup: EguiMeshPopup,
    buttons: usize,
}

impl Page {
    fn new(buttons: usize) -> Self {
        let mut page = Self {
            popup: EguiMeshPopup::new(1),
            buttons,
        };
        page.pass(false, Vec::new());
        page
    }

    fn pass(&mut self, focused: bool, events: Vec<RawInputEventWire>) -> Option<MeshFrame> {
        let params = PopupSetContextParams {
            instance_id: 1,
            width_px: 200,
            height_px: 200,
            pixels_per_point: 1.0,
            raw_input: RawInputWire {
                focused,
                events,
                ..Default::default()
            },
            theme: None,
            need_full_textures: false,
        };
        let buttons = self.buttons;
        self.popup
            .run_frame_inner(&params, |ctx| draw(ctx, buttons))
    }

    /// Tab 한 번과 egui 가 늦춘 이동을 마치는 패스. 그동안의 알림을 돌려준다.
    fn tab(&mut self, shift: bool) -> Option<FocusExitWire> {
        self.pass(true, vec![tab(shift)]);
        let first = self.exit();
        self.pass(true, Vec::new());
        first.or(self.exit())
    }

    fn exit(&self) -> Option<FocusExitWire> {
        self.popup.core.focus_exit()
    }

    fn at(&self) -> Option<usize> {
        let id = self.popup.context().memory(|m| m.focused())?;
        (0..self.buttons).find(|n| button_id(*n) == id)
    }
}

fn button_id(n: usize) -> Id {
    Id::unique(("focus_edge_button", n))
}

fn draw(ctx: &egui::Context, buttons: usize) {
    ctx.root_ui(|ui| {
        for n in 0..buttons {
            let rect =
                egui::Rect::from_min_size(egui::pos2(0.0, n as f32 * 20.0), egui::vec2(50.0, 18.0));
            ui.interact(rect, button_id(n), egui::Sense::click());
        }
    });
}

fn tab(shift: bool) -> RawInputEventWire {
    RawInputEventWire::Key {
        key: Key::Tab.name().to_string(),
        pressed: true,
        repeat: false,
        modifiers: ModifiersWire {
            shift,
            ..Default::default()
        },
    }
}

#[test]
fn tab_reports_only_the_end_and_still_wraps() {
    let mut page = Page::new(2);
    assert_eq!((page.tab(false), page.at()), (None, Some(0)));
    assert_eq!((page.tab(false), page.at()), (None, Some(1)));
    assert_eq!((page.tab(false), page.at()), (FORWARD, Some(0)));
}

#[test]
fn shift_tab_reports_only_the_start_and_still_wraps() {
    let mut page = Page::new(3);
    assert_eq!((page.tab(true), page.at()), (None, Some(2)));
    assert_eq!((page.tab(true), page.at()), (None, Some(1)));
    assert_eq!((page.tab(true), page.at()), (None, Some(0)));
    assert_eq!((page.tab(true), page.at()), (BACKWARD, Some(2)));
}

/// 포커스를 받을 것이 없는 내용은 어느 쪽 Tab 이든 바로 지나간다.
#[test]
fn a_page_without_controls_is_left_at_once() {
    let mut page = Page::new(0);
    assert_eq!(page.tab(false), FORWARD);
    assert_eq!(page.tab(true), BACKWARD);
    let mut page = Page::new(0);
    assert_eq!(page.tab(true), BACKWARD);
}

#[test]
fn a_single_control_is_left_from_both_sides() {
    let mut page = Page::new(1);
    assert_eq!((page.tab(false), page.at()), (None, Some(0)));
    assert_eq!(page.tab(false), FORWARD);
    let mut page = Page::new(1);
    assert_eq!((page.tab(true), page.at()), (None, Some(0)));
    assert_eq!(page.tab(true), BACKWARD);
}

/// 호스트가 포커스를 가져가면 돌아간 위젯의 포커스가 남지 않고, 다시 들어오면 들어온 쪽 끝에서 시작한다.
#[test]
fn leaving_clears_the_focus_and_entering_starts_at_that_end() {
    for (out, back) in [(false, true), (true, false)] {
        let mut page = Page::new(3);
        while page.tab(out).is_none() {}
        page.pass(false, Vec::new());
        assert_eq!(page.at(), None);
        page.pass(false, Vec::new());
        assert_eq!(page.at(), None);
        page.pass(true, vec![tab(back)]);
        assert_eq!(page.exit(), None);
        page.pass(true, Vec::new());
        assert_eq!(page.at(), Some(if back { 2 } else { 0 }));
    }
}

/// 끝을 지난 직후 다시 그리기 전에 호스트가 포커스를 가져가도 같다.
#[test]
fn leaving_right_after_the_press_clears_the_focus() {
    let mut page = Page::new(2);
    page.tab(false);
    page.tab(false);
    page.pass(true, vec![tab(false)]);
    assert_eq!(page.exit(), FORWARD);
    page.pass(false, Vec::new());
    assert_eq!(page.at(), None);
}

/// 목록을 누르는 것처럼 Tab 없이 떠난 내용도 Tab 으로 다시 들어오면 처음부터다. 누름으로 돌아오면 자리를 지킨다.
#[test]
fn a_page_left_by_pointer_restarts_only_for_tab() {
    let mut page = Page::new(3);
    page.tab(false);
    page.tab(false);
    page.pass(false, Vec::new());
    assert_eq!(page.at(), Some(1));
    page.pass(true, Vec::new());
    assert_eq!(page.at(), Some(1));
    page.pass(false, Vec::new());
    page.pass(true, vec![tab(false)]);
    assert_eq!(page.at(), Some(0));
}

/// 그림이 그대로여도 알림을 실을 프레임은 보낸다. 다음 렌더는 다시 생략한다.
#[test]
fn an_exit_is_sent_even_when_nothing_changed() {
    let mut page = Page::new(0);
    while page.pass(true, Vec::new()).is_some() {}
    assert!(page.pass(true, vec![tab(false)]).is_some());
    assert!(page.pass(true, Vec::new()).is_none());
    assert_eq!(page.exit(), None);
}
