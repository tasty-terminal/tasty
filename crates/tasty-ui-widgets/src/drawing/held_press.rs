//! 포인터 버튼을 누르고 있는지의 판정. egui 는 `Event::PointerButton` 으로만 눌림을 지우므로 뗌을 받지 못한 버튼은
//! 눌린 채로 남는다. 그런 묵은 눌림은 누르고 있는 것으로 보지 않는다.

const BUTTONS: [egui::PointerButton; egui::NUM_POINTER_BUTTONS] = [
    egui::PointerButton::Primary,
    egui::PointerButton::Secondary,
    egui::PointerButton::Middle,
    egui::PointerButton::Extra1,
    egui::PointerButton::Extra2,
];

/// 이번 패스의 포인터 눌림. 묵은 눌림과 그 뗌은 세지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerPress {
    /// 어느 버튼이든 누른 패스부터 떼기 전 패스까지 참이다.
    pub held: bool,
    /// 이번 프레임에 뗀 버튼이 있다. egui 가 프레임을 다시 그리면(`request_discard`) 뗌 사건은 첫 패스에만 있지만 그
    /// 프레임의 모든 패스에서 참이다.
    pub released: bool,
}

/// 버튼 하나를 패스마다 이어 본 기록.
#[derive(Clone, Copy, Default)]
struct Track {
    /// 마지막 누름의 순번. 누를 때마다 는다.
    press: u64,
    /// 마지막 누름의 뗌이 오지 않을 수 있다.
    stale: bool,
    /// 이번 프레임에 뗀, 묵지 않은 누름의 순번.
    released: Option<u64>,
}

impl Track {
    /// `button` 의 사건을 순서대로 읽는다. 포인터가 창을 떠나거나 창이 포커스를 잃으면 뗌이 오지 않을 수 있어 그 눌림이
    /// 묵는다. 같은 패스에 돌아와도 새로 누르기 전까지 묵은 채로 남는다.
    fn follow(&mut self, events: &[egui::Event], button: egui::PointerButton) {
        for event in events {
            match event {
                egui::Event::PointerGone | egui::Event::WindowFocused(false) => self.stale = true,
                egui::Event::PointerButton {
                    button: changed,
                    pressed,
                    ..
                } if *changed == button => {
                    if *pressed {
                        self.press += 1;
                    } else if !self.stale {
                        self.released = Some(self.press);
                    }
                    self.stale = false;
                }
                _ => {}
            }
        }
    }
}

/// 컨텍스트 하나의 기록. `pass` 는 마지막으로 읽은 패스다.
#[derive(Clone, Copy, Default)]
struct Watch {
    pass: Option<u64>,
    buttons: [Track; BUTTONS.len()],
}

fn watch_id() -> egui::Id {
    egui::Id::unique("pointer_press_watch")
}

/// 이번 패스의 사건을 기록에 한 번만 더한다.
fn observe(ctx: &egui::Context) -> Watch {
    let pass = ctx.cumulative_pass_nr();
    let mut watch: Watch = ctx.data(|d| d.get_temp(watch_id())).unwrap_or_default();
    if watch.pass == Some(pass) {
        return watch;
    }
    watch.pass = Some(pass);
    let redrawn = ctx.output(|o| o.num_completed_passes) > 0;
    ctx.input(|i| {
        let lost = !i.focused || i.pointer.latest_pos().is_none();
        for (track, button) in watch.buttons.iter_mut().zip(BUTTONS) {
            if !redrawn {
                track.released = None;
            }
            track.follow(&i.raw.events, button);
            track.stale = i.pointer.button_down(button) && (track.stale || lost);
            if !i.focused {
                track.released = None;
            }
        }
    });
    ctx.data_mut(|d| d.insert_temp(watch_id(), watch));
    watch
}

/// 이 컨텍스트의 모든 패스에서 포인터 버튼을 이어 보게 한다. 창은 컨텍스트를 만들 때 부른다. [`pointer_press`] 를 묻는
/// 위젯이 없는 화면에서 뗌을 잃은 눌림도 알기 위해서다. 여러 번 불러도 한 번만 등록한다.
pub fn watch_pointer_presses(ctx: &egui::Context) {
    let key = watch_id().with("registered");
    if ctx.data(|d| d.get_temp::<()>(key)).is_some() {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, ()));
    ctx.on_begin_pass(
        "pointer_press_watch",
        std::sync::Arc::new(|ctx| {
            observe(ctx);
        }),
    );
}

/// 포인터를 누르고 있는지와 이번 프레임에 뗐는지. 포인터가 창을 떠나거나(터치 취소 포함) 창이 포커스를 잃은 눌림은 뗌이
/// 오지 않을 수 있어 묵은 것으로 보고, 돌아와도 그 버튼을 새로 누르기 전까지 세지 않는다. 호출부만 아는 같은 상태는
/// `lost` 로 넘긴다. 묵은 눌림은 버튼마다 따로 기억하므로 다른 버튼을 눌렀다 떼도 뗌을 잃은 버튼은 묵은 채로 남는다.
///
/// `lost` 였던 누름은 `key` 로 기억한다. 한 패스에 여러 번 불러도 답이 같다. `lost` 의 조건이 다르면 `key` 도 달라야
/// 한다. 처음 부르기 전의 패스까지 이어 보려면 [`watch_pointer_presses`] 를 먼저 불러 둔다.
pub fn pointer_press(ctx: &egui::Context, key: egui::Id, lost: bool) -> PointerPress {
    watch_pointer_presses(ctx);
    let watch = observe(ctx);
    // 버튼마다 `lost` 였던 마지막 누름의 순번.
    let mut dropped: [Option<u64>; BUTTONS.len()] =
        ctx.data(|d| d.get_temp(key)).unwrap_or_default();
    let mut press = PointerPress {
        held: false,
        released: false,
    };
    ctx.input(|i| {
        for ((track, button), dropped) in watch.buttons.iter().zip(BUTTONS).zip(&mut dropped) {
            let down = i.pointer.button_down(button);
            press.released |= track.released.is_some() && track.released != *dropped;
            if down && lost {
                *dropped = Some(track.press);
            }
            press.held |= down && !track.stale && *dropped != Some(track.press);
        }
    });
    ctx.data_mut(|d| d.insert_temp(key, dropped));
    press
}

/// hover일 때만 그리는 버튼을 이번 패스에도 그려야 하는지. 포인터가 버튼 위에 있거나, 버튼을 누르고 있거나, 방금 뗐으면
/// 참이다.
///
/// 이런 버튼을 담은 칸의 `hovered()`만 보고 그리면 클릭을 잃는다. egui는 떼는 패스에 클릭된 위젯만 hover로 보므로 칸의
/// hover가 꺼지고, 그 패스에 버튼을 등록하지 않으면 클릭을 받을 곳이 없다.
pub fn hover_button_in_use(ctx: &egui::Context, button: egui::Id) -> bool {
    ctx.read_response(button)
        .is_some_and(|r| r.hovered() || r.is_pointer_button_down_on() || r.clicked())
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
        ctx.run_pass(raw, |ctx| {
            let key = egui::Id::unique("press");
            let first = pointer_press(ctx, key, lost);
            assert_eq!(pointer_press(ctx, key, lost), first, "asked twice");
            press = Some(first);
        })
        .textures_delta
        .clear();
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
            let ctx = tasty_egui_theme::new_context();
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
            let ctx = tasty_egui_theme::new_context();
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
        let ctx = tasty_egui_theme::new_context();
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
