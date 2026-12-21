use std::time::Duration;

use tasty_type_geometry::length::LogicalPx;

use super::FieldErrorState::{self, Clear, Due, Held, Shown};
use super::{field_error_state, paint_field_error_line};
use crate::controls::control::Ground;
use crate::controls::input::Input;
use crate::controls::toggle::checkbox;

const NO_BOX: [FieldErrorState; 2] = [Clear, Due];
const BOX: [FieldErrorState; 2] = [Held, Shown];
const ANY: [bool; 2] = [false, true];

/// (지난 상태들, active, pointer_held, rejected, 다음 상태)
type Row = (
    [FieldErrorState; 2],
    &'static [bool],
    &'static [bool],
    &'static [bool],
    FieldErrorState,
);

/// 디자인 전이표의 행 순서 그대로다.
const TABLE: [Row; 10] = [
    (NO_BOX, &[true], &ANY, &ANY, Clear),
    (BOX, &[true], &ANY, &ANY, Held),
    (NO_BOX, &[false], &[true], &[true], Due),
    (NO_BOX, &[false], &[true], &[false], Clear),
    (BOX, &[false], &[true], &[true], Shown),
    (BOX, &[false], &[true], &[false], Held),
    (NO_BOX, &[false], &[false], &[true], Shown),
    (BOX, &[false], &[false], &[true], Shown),
    (NO_BOX, &[false], &[false], &[false], Clear),
    (BOX, &[false], &[false], &[false], Clear),
];

#[test]
fn every_row_of_the_transition_table_holds() {
    let mut cases = 0;
    for (lasts, actives, helds, rejecteds, next) in TABLE {
        for last in lasts {
            for &active in actives {
                for &held in helds {
                    for &rejected in rejecteds {
                        assert_eq!(
                            last.step(active, held, rejected),
                            next,
                            "{last:?} active={active} held={held} rejected={rejected}"
                        );
                        cases += 1;
                    }
                }
            }
        }
    }
    // 네 상태와 세 입력의 모든 조합이다. 표에 빠진 조합이 있으면 이 수가 달라진다.
    assert_eq!(cases, 4 * 8);
}

#[test]
fn each_state_draws_what_the_design_says() {
    assert_eq!(Clear.line("x"), None);
    assert!(!Clear.invalid());
    assert_eq!(Due.line("x"), None);
    assert!(Due.invalid());
    assert!(Held.line("x").is_some_and(|l| !l.ink));
    assert!(!Held.invalid());
    assert!(Shown.line("x").is_some_and(|l| l.ink));
    assert!(Shown.invalid());
}

fn input(events: Vec<egui::Event>, focused: bool) -> egui::RawInput {
    egui::RawInput {
        events,
        focused,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    }
}

fn button(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    button_of(egui::PointerButton::Primary, pos, pressed)
}

fn button_of(button: egui::PointerButton, pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

struct Rig {
    ctx: egui::Context,
    value: String,
    rejected: bool,
    checked: bool,
    /// 마지막 프레임의 상태와 체크박스 영역.
    state: FieldErrorState,
    check: egui::Rect,
    repaint_now: bool,
    /// 프레임마다 첫 패스를 버리고 다시 그리게 한다.
    redraw_frame: bool,
    /// 마지막 프레임을 그린 횟수.
    passes: usize,
}

impl Rig {
    fn new(rejected: bool) -> Self {
        let ctx = tasty_egui_theme::new_context();
        // 창과 같이 컨텍스트를 만들 때 등록한다.
        crate::drawing::held_press::watch_pointer_presses(&ctx);
        Self {
            ctx,
            value: String::new(),
            rejected,
            checked: false,
            state: Clear,
            check: egui::Rect::NOTHING,
            repaint_now: false,
            redraw_frame: false,
            passes: 0,
        }
    }

    /// 본체 행과 같은 순서로 입력, 오류 줄, 아래 체크박스를 그린다.
    fn frame(&mut self, raw: egui::RawInput) {
        let th = tasty_themes::mocha_fallback();
        let id = egui::Id::unique("field");
        let Self {
            ctx,
            value,
            rejected,
            checked,
            state,
            check,
            repaint_now,
            redraw_frame,
            passes,
        } = self;
        *passes = 0;
        let mut out = ctx.run_pass(raw, |ctx| {
            *passes += 1;
            if *redraw_frame && *passes == 1 {
                ctx.request_discard("test");
            }
            ctx.root_ui(|root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let response = Input::new().id(id).show(ui, &th, value);
                    *state = field_error_state(ctx, id, response.has_focus(), *rejected);
                    if let Some(line) = state.line("the file is not a usable font") {
                        paint_field_error_line(ui, &th, LogicalPx(0.0), line);
                    }
                    *check = checkbox(ui, &th, checked, "below", true, Ground::Panel).rect;
                })
            });
        });
        out.textures_delta.clear();
        *repaint_now = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| v.repaint_delay == Duration::ZERO);
    }

    /// 판정이 자리 잡은 뒤 입력에 포커스를 넣는다.
    fn settle_and_focus(&mut self) {
        self.frame(input(vec![], true));
        self.frame(input(vec![], true));
        self.ctx
            .memory_mut(|m| m.request_focus(egui::Id::unique("field")));
        self.frame(input(vec![], true));
        self.frame(input(vec![], true));
    }

    /// 아래 체크박스를 눌렀다 떼며 세 프레임의 (상태, y)를 돌려준다.
    fn click_below(&mut self) -> [(FieldErrorState, f32); 3] {
        let at = self.check.center();
        self.frame(input(button(at, true), true));
        let press = (self.state, self.check.top());
        self.frame(input(button(at, false), true));
        let release = (self.state, self.check.top());
        assert!(
            self.repaint_now,
            "egui must ask for the frame the deferred box needs"
        );
        self.frame(input(vec![], true));
        [press, release, (self.state, self.check.top())]
    }
}

#[test]
fn a_click_below_an_emptied_field_lands_and_the_box_closes_after_it() {
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    assert_eq!(rig.state, Held);
    rig.rejected = false;
    let top = rig.check.top();

    let [press, release, next] = rig.click_below();
    assert_eq!(press, (Held, top));
    assert_eq!(release, (Held, top));
    assert!(rig.checked, "the click must land on the checkbox");
    assert_eq!(next.0, Clear);
    assert!(next.1 < top, "the row rises after the click");
}

#[test]
fn a_click_below_a_newly_rejected_field_lands_and_the_box_opens_after_it() {
    let mut rig = Rig::new(false);
    rig.settle_and_focus();
    assert_eq!(rig.state, Clear);
    rig.rejected = true;
    let top = rig.check.top();

    let [press, release, next] = rig.click_below();
    assert_eq!(press, (Due, top));
    assert_eq!(release, (Due, top));
    assert!(rig.checked, "the click must land on the checkbox");
    assert_eq!(next.0, Shown);
    assert!(next.1 > top, "the row drops after the click");
}

#[test]
fn losing_the_window_during_a_press_does_not_lock_the_box() {
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    rig.rejected = false;

    rig.frame(input(button(rig.check.center(), true), true));
    assert_eq!(rig.state, Held);
    // 뗌이 오지 않은 채 포커스를 잃어도, 돌아와도 칸이 잠기지 않는다.
    rig.frame(input(vec![], false));
    assert_eq!(rig.state, Clear);
    assert!(rig.ctx.input(|i| i.pointer.any_down()));
    rig.frame(input(vec![], true));
    assert_eq!(rig.state, Clear);
    rig.rejected = true;
    rig.frame(input(vec![], true));
    assert_eq!(
        rig.state, Shown,
        "a press from before the loss holds nothing"
    );
}

#[test]
fn a_keyboard_exit_moves_the_box_on_the_same_frame() {
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    rig.rejected = false;
    rig.ctx
        .memory_mut(|m| m.surrender_focus(egui::Id::unique("field")));
    rig.frame(input(vec![], true));
    assert_eq!(rig.state, Clear);
}

/// 오른쪽 버튼의 뗌을 잃은 채 왼쪽으로 아래 컨트롤을 클릭해도 뗌을 처리하는 프레임까지 줄이 움직이지 않는다.
#[test]
fn a_click_lands_while_another_button_has_lost_its_release() {
    use egui::PointerButton::Secondary;
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    rig.frame(input(button_of(Secondary, rig.check.center(), true), true));
    rig.frame(input(vec![], false));
    rig.frame(input(vec![], true));
    rig.settle_and_focus();
    assert_eq!(rig.state, Held);
    assert!(
        rig.ctx
            .input(|i| i.pointer.button_down(egui::PointerButton::Secondary))
    );
    rig.rejected = false;
    let top = rig.check.top();

    let [press, release, next] = rig.click_below();
    assert_eq!(press, (Held, top));
    assert_eq!(release, (Held, top));
    assert!(rig.checked, "the click must land on the checkbox");
    assert_eq!(next.0, Clear);
    assert!(next.1 < top, "the row rises after the click");
}

/// 잃었던 뗌이 늦게 와도 그 프레임을 누르고 있는 것으로 보지 않는다.
#[test]
fn a_late_release_of_a_lost_press_does_not_hold_the_box() {
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    let at = rig.check.center();
    rig.frame(input(button(at, true), true));
    rig.frame(input(vec![], false));
    assert_eq!(rig.state, Shown);
    rig.rejected = false;
    rig.frame(input(button(at, false), true));
    assert_eq!(rig.state, Clear);
}

/// 포커스를 가진 채 포인터만 창을 떠나 뗌을 잃은 왼쪽 누름은, 돌아와 오른쪽을 클릭한 뒤에도 줄을 붙잡지 않는다.
#[test]
fn a_press_that_left_the_window_does_not_lock_the_box() {
    use egui::PointerButton::Secondary;
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    rig.rejected = false;
    let at = rig.check.center();
    let top = rig.check.top();
    rig.frame(input(button(at, true), true));
    assert_eq!(rig.state, Held);
    rig.frame(input(vec![egui::Event::PointerGone], true));
    rig.frame(input(button_of(Secondary, at, true), true));
    rig.frame(input(button_of(Secondary, at, false), true));
    rig.frame(input(vec![], true));
    assert_eq!(rig.state, Clear);
    assert!(rig.check.top() < top, "the row rises");
}

/// 터치는 뗀 뒤 같은 패스에서 포인터가 사라진다. 온 뗌이므로 클릭이 컨트롤에 닿는다.
#[test]
fn a_touch_that_ends_in_the_release_pass_still_lands() {
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    rig.rejected = false;
    let at = rig.check.center();
    let top = rig.check.top();
    rig.frame(input(button(at, true), true));
    let mut end = button(at, false);
    end.push(egui::Event::PointerGone);
    rig.frame(input(end, true));
    assert_eq!((rig.state, rig.check.top()), (Held, top));
    rig.frame(input(vec![], true));
    assert_eq!(rig.state, Clear);
}

/// 입력란이 없는 화면(다른 설정 탭)을 한 프레임 그린다. 오류 줄의 상태를 묻지 않는다.
fn other_screen(rig: &Rig, events: Vec<egui::Event>) {
    rig.ctx
        .run_pass(input(events, true), |ctx| {
            ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |_| {}));
        })
        .textures_delta
        .clear();
}

/// 오류 줄이 없는 화면에서 뗌을 잃은 누름은, 줄이 있는 화면으로 돌아온 뒤 줄을 붙잡지 않는다. 줄을 한 번도 그리지 않은 채
/// 잃은 누름도 같다.
#[test]
fn a_press_lost_on_a_screen_without_the_line_does_not_lock_the_box() {
    use egui::PointerButton::{Primary, Secondary};
    for drawn_before in [true, false] {
        for lost in [Primary, Secondary] {
            let mut rig = Rig::new(drawn_before);
            let at = egui::pos2(300.0, 300.0);
            if drawn_before {
                rig.frame(input(vec![], true));
                rig.frame(input(vec![], true));
                assert_eq!(rig.state, Shown);
            } else {
                other_screen(&rig, vec![]);
            }
            other_screen(&rig, button_of(lost, at, true));
            other_screen(&rig, vec![egui::Event::PointerGone]);
            other_screen(&rig, vec![egui::Event::PointerMoved(at)]);
            assert!(rig.ctx.input(|i| i.pointer.button_down(lost)));
            rig.rejected = !drawn_before;
            rig.frame(input(vec![], true));
            let moved = if drawn_before { Clear } else { Shown };
            assert_eq!(rig.state, moved, "{lost:?} drawn_before={drawn_before}");
        }
    }
}

/// 뗌을 잃은 버튼을 오류 줄이 없는 화면에서 새로 눌렀으면, 누른 채 돌아온 프레임부터 줄이 움직이지 않는다.
#[test]
fn a_new_press_on_a_screen_without_the_line_holds_the_box() {
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    let at = rig.check.center();
    rig.frame(input(button(at, true), true));
    rig.frame(input(vec![egui::Event::PointerGone], true));
    other_screen(&rig, button(at, true));
    rig.rejected = false;
    rig.ctx
        .memory_mut(|m| m.surrender_focus(egui::Id::unique("field")));
    rig.frame(input(vec![], true));
    assert_eq!(rig.state, Held);
}

/// 뗌을 처리하는 프레임을 egui가 다시 그려도(`request_discard`) 줄은 그 프레임의 끝까지 움직이지 않는다. 다시 그린 패스에는
/// 뗌 사건이 없다.
#[test]
fn a_release_frame_drawn_twice_keeps_the_row_in_place() {
    let mut rig = Rig::new(true);
    rig.settle_and_focus();
    rig.rejected = false;
    let at = rig.check.center();
    let top = rig.check.top();
    rig.frame(input(button(at, true), true));
    rig.redraw_frame = true;
    rig.frame(input(button(at, false), true));
    assert_eq!(rig.passes, 2, "the frame is drawn twice");
    assert_eq!((rig.state, rig.check.top()), (Held, top));
    assert!(rig.checked, "the click must land on the checkbox");
    rig.redraw_frame = false;
    rig.frame(input(vec![], true));
    assert_eq!(rig.state, Clear);
    assert!(rig.check.top() < top, "the row rises after the click");
}
