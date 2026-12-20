//! 포인터 버튼을 누르고 있는지의 판정. egui 는 `Event::PointerButton` 으로만 눌림을 지우므로 뗌을 받지 못한 버튼은
//! 눌린 채로 남는다. 그런 묵은 눌림은 누르고 있는 것으로 보지 않는다.

/// 지금 눌림이 뗌을 받지 못한 것인지 정한다. `lost` 는 뗌이 오지 않을 수 있는 상태다. 그 상태가 끝나도 새로 누르거나
/// 떼기 전까지 묵은 눌림으로 남는다.
fn press_is_stale(was_stale: bool, lost: bool, down: bool, pressed: bool) -> bool {
    down && (lost || (was_stale && !pressed))
}

/// 어느 버튼이든 누른 프레임부터 떼기 전 프레임까지 참이다. 창이 포커스를 잃으면 거짓이고, 돌아와도 새로 누르기 전까지
/// 거짓이다. 호출부가 아는 뗌이 오지 않을 상태는 `lost` 로 넘기며 포커스를 잃은 것과 똑같이 본다. 지난 프레임의 판정은
/// `key` 로 기억한다. `lost` 의 조건이 다르면 `key` 도 달라야 한다.
pub fn press_is_held(ctx: &egui::Context, key: egui::Id, lost: bool) -> bool {
    let was_stale = ctx.data(|d| d.get_temp(key)).unwrap_or(false);
    let (focused, down, pressed) =
        ctx.input(|i| (i.focused, i.pointer.any_down(), i.pointer.any_pressed()));
    let stale = press_is_stale(was_stale, lost || !focused, down, pressed);
    ctx.data_mut(|d| d.insert_temp(key, stale));
    down && !stale
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(was_stale, lost, down, pressed)` → 묵은 눌림인지.
    #[test]
    fn a_press_whose_release_is_lost_goes_stale_until_the_next_real_press() {
        for (was, lost, down, pressed, stale) in [
            (false, false, true, true, false),
            (false, false, true, false, false),
            (false, true, true, false, true),
            (false, true, true, true, true),
            (true, false, true, false, true),
            (true, false, true, true, false),
            (true, false, false, false, false),
            (true, true, false, false, false),
        ] {
            assert_eq!(
                press_is_stale(was, lost, down, pressed),
                stale,
                "was={was} lost={lost} down={down} pressed={pressed}"
            );
        }
    }
}
