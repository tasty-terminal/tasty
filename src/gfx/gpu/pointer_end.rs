//! 창이 포인터 사건을 더 받지 못하게 될 때 egui의 포인터 상태를 끝낸다.
use super::GpuState;
use crate::adapters::ui::popup::{PopupManager, key_input::frame_keys::InputCuts};

const BUTTONS: [egui::PointerButton; egui::NUM_POINTER_BUTTONS] = [
    egui::PointerButton::Primary,
    egui::PointerButton::Secondary,
    egui::PointerButton::Middle,
    egui::PointerButton::Extra1,
    egui::PointerButton::Extra2,
];

impl GpuState {
    /// 눌린 버튼을 클릭·끌기 끝·드롭 없이 풀고 포인터가 떠났다고 알린다([`end_pointer`]).
    pub(crate) fn end_egui_pointer(&mut self, popups: &mut PopupManager) {
        end_pointer(
            &self.egui_ctx,
            &mut self.egui_state.egui_input_mut().events,
            &mut self.egui_input_cuts,
            popups,
        );
    }
}

/// `events`(다음 패스들의 입력)와 그 뒤의 포인터를 끝낸다. 창은 큐를 끊은 자리(`cuts`)마다 패스 하나로 나눠 그리므로
/// 뗌을 큐 끝에 두면, 앞 몫에 남은 누름이 끌기를 시작하고 그 뗌이 끌기를 확정한다. 그래서 누름마다 같은 몫 안에서
/// 끝낸다. 이미 패스에 들어간 누름은 큐 맨 앞에서, 큐에서 기다리는 누름은 바로 뒤에서 뗀다. 먼저 눌려 있던 다른 버튼을
/// 같은 몫에서 뗐으면 그 뗌 뒤에서 떼어, 이미 끝난 클릭을 지우지 않는다([`end_of_press`]). 다른 사건의 순서와
/// 끊은 자리의 수는 그대로다. 큐의 자리를 함께 기억하는 키 관리자(`popups`)를 거쳐 끼운다
/// (`PopupManager::insert_input`).
pub(crate) fn end_pointer(
    ctx: &egui::Context,
    events: &mut Vec<egui::Event>,
    cuts: &mut InputCuts,
    popups: &mut PopupManager,
) {
    let (mut held, latest) = ctx.input(|i| {
        (
            BUTTONS.map(|b| i.pointer.button_down(b)),
            i.pointer.latest_pos(),
        )
    });
    // 뗌이 없는 누름의 자리.
    let mut waiting = [None; egui::NUM_POINTER_BUTTONS];
    for (at, event) in events.iter().enumerate() {
        if let egui::Event::PointerButton {
            pos,
            button,
            pressed,
            ..
        } = event
        {
            held[*button as usize] = false;
            waiting[*button as usize] = pressed.then_some((at, *pos, *button));
        }
    }
    let waiting: Vec<_> = waiting.into_iter().flatten().collect();
    if held.contains(&true) || !waiting.is_empty() {
        ctx.stop_dragging();
        egui::DragAndDrop::clear_payload(ctx);
    }
    let mut waiting: Vec<_> = waiting
        .into_iter()
        .map(|(at, pos, button)| {
            let segment = cuts.end_of_segment(at, events.len());
            let (end, pos) = end_of_press(events, at, segment).unwrap_or((at + 1, pos));
            (end, at, pos, button)
        })
        .collect();
    // 뒤에서부터 넣어 앞 자리가 밀리지 않는다.
    waiting.sort_unstable_by_key(|(end, at, ..)| std::cmp::Reverse((*end, *at)));
    for (end, at, pos, button) in waiting {
        // 다른 버튼의 뗌이 누른 자리를 비웠으므로 다시 눌러야 다음 이동이 거리로 재어진다.
        let again = (end > at + 1).then(|| pointer_button(pos, button, true));
        let moved = [beyond_click(ctx, pos), pointer_button(pos, button, false)];
        let events_end = again.into_iter().chain(moved).collect();
        popups.insert_input(events, cuts, end, events_end);
    }
    let held: Vec<_> = BUTTONS.into_iter().filter(|b| held[*b as usize]).collect();
    if let Some(first) = held.first() {
        let origin = press_origin(ctx, *first, latest.unwrap_or_default());
        let pos = latest.unwrap_or(origin);
        let mut end = vec![beyond_click(ctx, origin)];
        end.extend(held.iter().map(|b| pointer_button(pos, *b, false)));
        popups.insert_input(events, cuts, 0, end);
    }
    events.push(egui::Event::PointerGone);
}

/// 클릭 거리보다 먼 이동. egui는 그만큼 움직인 누름의 뗌을 클릭으로 세지 않는다.
fn beyond_click(ctx: &egui::Context, origin: egui::Pos2) -> egui::Event {
    let away = ctx.options(|o| o.input_options.max_click_dist) + 1.0;
    egui::Event::PointerMoved(origin + egui::vec2(away, 0.0))
}

/// `events`의 `at` 자리 누름 때 이미 눌려 있던 다른 버튼을 같은 몫(`segment` 앞) 안에서 뗐으면, 마지막 그 뗌의 뒤와 뗀
/// 좌표. 남은 누름을 그 자리와 좌표에서 끝낸다. egui는 패스의 마지막 좌표로 모든 클릭의 위젯을 정하므로 누른 좌표에서
/// 끝내면 이미 끝난 클릭이 그 좌표의 위젯에 간다.
fn end_of_press(events: &[egui::Event], at: usize, segment: usize) -> Option<(usize, egui::Pos2)> {
    let mut seen = [false; egui::NUM_POINTER_BUTTONS];
    let mut end = None;
    for (i, event) in events.iter().enumerate().take(segment).skip(at + 1) {
        let egui::Event::PointerButton {
            pos,
            button,
            pressed,
            ..
        } = event
        else {
            continue;
        };
        if !std::mem::replace(&mut seen[*button as usize], true) && !pressed {
            end = Some((i + 1, *pos));
        }
    }
    end
}

fn pointer_button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// 누른 자리. 다른 버튼을 떼면 egui는 `held`가 눌려 있어도 이 값을 비우고, 누른 자리가 없으면 거리를 재지 못해 다음
/// 뗌을 클릭으로 센다. 그때는 `pos`에서 다시 누른 상태로 되돌린다. 패스 밖이라 위젯은 이 누름을 보지 않는다.
fn press_origin(ctx: &egui::Context, held: egui::PointerButton, pos: egui::Pos2) -> egui::Pos2 {
    if let Some(origin) = ctx.input(|i| i.pointer.press_origin()) {
        return origin;
    }
    let (input, options) = (ctx.input(Clone::clone), ctx.options(Clone::clone));
    let raw = egui::RawInput {
        time: Some(input.time),
        events: vec![egui::Event::PointerButton {
            pos,
            button: held,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let scale = input.pixels_per_point;
    let pressed = input
        .begin_pass(raw, false, scale, options.input_options)
        .pointer;
    ctx.input_mut(|i| i.pointer = pressed);
    pos
}

#[cfg(test)]
#[path = "tests/pointer_end_tests.rs"]
mod tests;
