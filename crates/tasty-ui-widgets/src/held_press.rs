//! 포인터 버튼을 누르고 있는지의 판정. egui 는 `Event::PointerButton` 으로만 눌림을 지우므로 뗌을 받지 못한 버튼은
//! 눌린 채로 남는다. 그런 묵은 눌림은 누르고 있는 것으로 보지 않는다.

const BUTTONS: [egui::PointerButton; egui::NUM_POINTER_BUTTONS] = [
    egui::PointerButton::Primary,
    egui::PointerButton::Secondary,
    egui::PointerButton::Middle,
    egui::PointerButton::Extra1,
    egui::PointerButton::Extra2,
];

/// 버튼마다 지금 눌림이 묵은 것인지.
type Stale = [bool; BUTTONS.len()];

/// 이번 패스의 포인터 눌림. 묵은 눌림과 그 뗌은 세지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerPress {
    /// 어느 버튼이든 누른 패스부터 떼기 전 패스까지 참이다.
    pub held: bool,
    /// 이번 패스에 뗀 버튼이 있다.
    pub released: bool,
}

/// `button` 의 사건을 순서대로 읽어 `(끝에 묵었는지, 묵지 않은 뗌이 있었는지)` 를 정한다. 포인터가 창을 떠나거나 창이 포커스를
/// 잃으면 뗌이 오지 않을 수 있어 그 눌림이 묵는다. 같은 패스에 돌아와도 새로 누르기 전까지 묵은 채로 남는다.
fn follow(events: &[egui::Event], button: egui::PointerButton, was_stale: bool) -> (bool, bool) {
    let mut stale = was_stale;
    let mut released = false;
    for event in events {
        match event {
            egui::Event::PointerGone | egui::Event::WindowFocused(false) => stale = true,
            egui::Event::PointerButton {
                button: changed,
                pressed,
                ..
            } if *changed == button => {
                released |= !pressed && !stale;
                stale = false;
            }
            _ => {}
        }
    }
    (stale, released)
}

/// 포인터를 누르고 있는지와 이번 패스에 뗐는지. 포인터가 창을 떠나거나(터치 취소 포함) 창이 포커스를 잃은 눌림은 뗌이 오지
/// 않을 수 있어 묵은 것으로 보고, 돌아와도 그 버튼을 새로 누르기 전까지 세지 않는다. 호출부만 아는 같은 상태는 `lost` 로
/// 넘긴다. 묵은 눌림은 버튼마다 따로 기억하므로 다른 버튼을 눌렀다 떼도 뗌을 잃은 버튼은 묵은 채로 남는다.
///
/// 지난 패스의 판정은 `key` 로 기억한다. 한 패스에 여러 번 불러도 답이 같다. `lost` 의 조건이 다르면 `key` 도 달라야 한다.
pub fn pointer_press(ctx: &egui::Context, key: egui::Id, lost: bool) -> PointerPress {
    let pass = ctx.cumulative_pass_nr();
    // `(패스, 그 패스 전의 판정, 그 패스의 판정)`
    let last: Option<(u64, Stale, Stale)> = ctx.data(|d| d.get_temp(key));
    let before = match last {
        Some((at, before, _)) if at == pass => before,
        Some((_, _, after)) => after,
        None => Stale::default(),
    };
    let mut press = PointerPress {
        held: false,
        released: false,
    };
    let after: Stale = ctx.input(|i| {
        let lost = lost || !i.focused || i.pointer.latest_pos().is_none();
        std::array::from_fn(|at| {
            let (stale, released) = follow(&i.raw.events, BUTTONS[at], before[at]);
            let down = i.pointer.button_down(BUTTONS[at]);
            let stale = down && (stale || lost);
            press.held |= down && !stale;
            press.released |= released && i.focused;
            stale
        })
    });
    ctx.data_mut(|d| d.insert_temp(key, (pass, before, after)));
    press
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::PointerButton::{Primary, Secondary};

    const HELD: PointerPress = PointerPress {
        held: true,
        released: false,
    };
    const RELEASED: PointerPress = PointerPress {
        held: false,
        released: true,
    };
    const NONE: PointerPress = PointerPress {
        held: false,
        released: false,
    };

    fn button(button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: egui::pos2(5.0, 5.0),
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// 한 패스를 돌려 판정을 돌려준다. 같은 패스에 다시 물어도 답이 같아야 한다.
    fn pass(
        ctx: &egui::Context,
        focused: bool,
        lost: bool,
        events: Vec<egui::Event>,
    ) -> PointerPress {
        let mut press = None;
        let raw = egui::RawInput {
            focused,
            events,
            ..Default::default()
        };
        let _full_output = ctx.run(raw, |ctx| {
            let key = egui::Id::new("press");
            let first = pointer_press(ctx, key, lost);
            assert_eq!(pointer_press(ctx, key, lost), first, "asked twice");
            press = Some(first);
        });
        press.expect("the pass ran")
    }

    /// 누른 뒤 뗌을 잃는 일 하나가 지나면, 돌아와도 새로 누르기 전까지 세지 않고 늦게 온 뗌도 세지 않는다.
    #[test]
    fn a_press_whose_release_is_lost_goes_stale_until_the_next_real_press() {
        let moved = || egui::Event::PointerMoved(egui::pos2(5.0, 5.0));
        let gone = || egui::Event::PointerGone;
        for (name, focused, lost, events) in [
            ("unfocused", false, false, vec![]),
            ("caller", true, true, vec![]),
            ("left", true, false, vec![gone()]),
            ("left and returned", true, false, vec![gone(), moved()]),
            (
                "blurred and returned",
                true,
                false,
                vec![
                    egui::Event::WindowFocused(false),
                    egui::Event::WindowFocused(true),
                ],
            ),
        ] {
            let ctx = egui::Context::default();
            let at = |focused, lost, events| pass(&ctx, focused, lost, events);
            assert_eq!(at(true, false, vec![button(Primary, true)]), HELD, "{name}");
            assert_eq!(at(true, false, vec![]), HELD, "{name}");
            assert_eq!(at(focused, lost, events), NONE, "{name}");
            assert_eq!(at(true, false, vec![moved()]), NONE, "{name}");
            assert_eq!(
                at(true, false, vec![button(Primary, false)]),
                NONE,
                "{name}"
            );
            assert_eq!(at(true, false, vec![button(Primary, true)]), HELD, "{name}");
            assert_eq!(
                at(true, false, vec![button(Primary, false)]),
                RELEASED,
                "{name}"
            );
            assert_eq!(at(true, false, vec![]), NONE, "{name}");
        }
    }

    /// 한 패스 안의 순서. 떠난 뒤 누른 것은 새 눌림이고, 뗀 뒤 떠난 것(터치 끝)은 온 뗌이다.
    #[test]
    fn the_order_inside_one_pass_decides() {
        let gone = || egui::Event::PointerGone;
        for (events, expected) in [
            (vec![button(Primary, true), gone()], NONE),
            (vec![gone(), button(Primary, true)], HELD),
            (
                vec![button(Primary, true), button(Primary, false)],
                RELEASED,
            ),
            (
                vec![button(Primary, true), button(Primary, false), gone()],
                RELEASED,
            ),
            (
                vec![button(Primary, true), gone(), button(Primary, false)],
                NONE,
            ),
        ] {
            let ctx = egui::Context::default();
            assert_eq!(
                pass(&ctx, true, false, events.clone()),
                expected,
                "{events:?}"
            );
        }
    }

    /// 왼쪽의 뗌을 잃은 뒤 다른 버튼을 눌렀다 떼도 왼쪽을 다시 누른 것으로 보지 않는다. 다른 버튼을 누르는 동안과
    /// 왼쪽을 새로 누른 뒤에는 누르고 있는 것이다.
    #[test]
    fn another_button_does_not_revive_a_press_whose_release_was_lost() {
        let ctx = egui::Context::default();
        let at = |focused, events| pass(&ctx, focused, false, events);
        assert_eq!(at(true, vec![button(Primary, true)]), HELD);
        assert_eq!(at(false, vec![]), NONE);
        assert_eq!(at(true, vec![]), NONE);
        assert_eq!(at(true, vec![button(Secondary, true)]), HELD);
        assert_eq!(at(true, vec![]), HELD);
        assert_eq!(at(true, vec![button(Secondary, false)]), RELEASED);
        assert_eq!(at(true, vec![]), NONE);
        assert_eq!(at(true, vec![button(Primary, true)]), HELD);
        assert_eq!(at(true, vec![]), HELD);
        assert_eq!(at(true, vec![button(Primary, false)]), RELEASED);
    }
}
