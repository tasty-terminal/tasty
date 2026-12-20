//! 페이지가 받은 수식키를 부모 창에 다시 보낸 뒤, X 서버의 지금 수식키 상태를 같은 창에 알린다.
//!
//! X 키 사건의 state 는 그 키가 바뀌기 전 상태다. 서버는 수식키 사건 다음에 `XkbStateNotify` 로 바뀐 상태를 알리고,
//! winit 은 두 사건을 차례로 읽어 상태를 맞춘다. 다시 보낸 키는 서버의 `XkbStateNotify` 보다 늦게 도착하므로 winit 이
//! 바뀌기 전 상태로 되돌아간다. 누르면 수식키가 없는 것으로, 떼면 아직 눌린 것으로 본다. 그래서 키를 다시 보낸 뒤
//! 서버의 지금 상태를 읽어 한 번 더 알린다. 키 사건의 state 는 입력기도 읽으므로 고치지 않는다.

use std::os::raw::c_ulong;

use x11_dl::{xlib, xlib_xcb};
use x11rb::connection::RequestConnection as _;
use x11rb::protocol::xkb::{
    self, ConnectionExt as _, GetStateReply, STATE_NOTIFY_EVENT, StateNotifyEvent, StatePart,
};
use x11rb::protocol::xproto::{ConnectionExt as _, EventMask};
use x11rb::xcb_ffi::XCBConnection;

/// XKB 장치 지정의 특수값 `UseCoreKbd`.
const USE_CORE_KBD: u16 = 0x100;

/// 수식키의 keysym 인지. 범위는 Xlib 의 `IsModifierKey` 와 같다. gdk 바인딩의
/// `is_modifier()` 는 C 구조체의 비트필드와 다른 자리를 읽어 실제 수식키에도 거짓이므로 쓸 수 없다.
pub(super) fn is_modifier_keysym(keysym: u32) -> bool {
    // Shift_L..Hyper_R, ISO_Lock..ISO_Level5_Lock, Mode_switch 와 Num_Lock.
    matches!(keysym, 0xffe1..=0xffee | 0xfe01..=0xfe13 | 0xff7e | 0xff7f)
}

/// 서버가 알린 상태를 그대로 담은 `XkbStateNotify`. 키가 일으킨 변화가 아니므로 keycode 는 0 이다.
fn state_notify(first_event: u8, time: u32, state: &GetStateReply) -> StateNotifyEvent {
    StateNotifyEvent {
        response_type: first_event,
        xkb_type: STATE_NOTIFY_EVENT,
        sequence: 0,
        time,
        device_id: state.device_id,
        mods: state.mods,
        base_mods: state.base_mods,
        latched_mods: state.latched_mods,
        locked_mods: state.locked_mods,
        group: state.group,
        base_group: state.base_group,
        latched_group: state.latched_group,
        locked_group: state.locked_group,
        compat_state: state.compat_state,
        grab_mods: state.grab_mods,
        compat_grab_mods: state.compat_grab_mods,
        lookup_mods: state.lookup_mods,
        compat_loockup_mods: state.compat_lookup_mods,
        ptr_btn_state: state.ptr_btn_state,
        changed: StatePart::MODIFIER_STATE,
        keycode: 0,
        event_type: 0,
        request_major: 0,
        request_minor: 0,
    }
}

/// `window` 를 만든 클라이언트(winit)에 지금 상태를 알린다. `display` 는 그 창을 만든 연결이고, 다시 보낸 키와 같은
/// 연결이라 키 뒤에 도착한다.
pub(super) fn send(
    display: *mut xlib::Display,
    window: c_ulong,
    time: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let bridge = xlib_xcb::Xlib_xcb::open()?;
    // SAFETY: display 는 호출자가 가진 살아 있는 연결이고 그 연결을 만든 스레드에서 부른다.
    let raw = unsafe { (bridge.XGetXCBConnection)(display) };
    // SAFETY: XCB 연결은 Xlib 이 소유하며 이 함수보다 오래 산다. should_drop 이 거짓이라 끊지 않는다.
    let conn = unsafe { XCBConnection::from_raw_xcb_connection(raw.cast(), false) }?;
    let first_event = conn
        .extension_information(xkb::X11_EXTENSION_NAME)?
        .ok_or("the X server has no XKEYBOARD extension")?
        .first_event;
    let state = conn.xkb_get_state(USE_CORE_KBD)?.reply()?;
    // 사건 마스크가 비면 서버는 그 창을 만든 클라이언트에만 보낸다.
    conn.send_event(
        false,
        u32::try_from(window)?,
        EventMask::NO_EVENT,
        state_notify(first_event, time, &state),
    )?
    .check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_keys_are_told_by_their_keysym() {
        // Shift_L, Control_L, Caps_Lock, Alt_L, Super_L, ISO_Level3_Shift, Mode_switch, Num_Lock
        for keysym in [
            0xffe1, 0xffe3, 0xffe5, 0xffe9, 0xffeb, 0xfe03, 0xff7e, 0xff7f,
        ] {
            assert!(is_modifier_keysym(keysym), "{keysym:#x}");
        }
        // a, Return, Escape, F1, Delete, ISO_Left_Tab, Hangul
        for keysym in [0x61, 0xff0d, 0xff1b, 0xffbe, 0xffff, 0xfe20, 0xff31] {
            assert!(!is_modifier_keysym(keysym), "{keysym:#x}");
        }
    }

    /// winit 이 읽는 값(종류, 시각, 수식키 셋, group 셋)이 서버의 답 그대로 사건의 바이트 자리에 들어간다.
    #[test]
    fn the_notice_carries_the_state_the_server_reported() {
        let state = GetStateReply {
            mods: 0b1101_u16.into(),
            base_mods: 0b0100_u16.into(),
            latched_mods: 0b0001_u16.into(),
            locked_mods: 0b1000_u16.into(),
            group: 1_u8.into(),
            base_group: -1,
            latched_group: 2,
            locked_group: 3_u8.into(),
            device_id: 7,
            ..GetStateReply::default()
        };
        let bytes = <[u8; 32]>::from(state_notify(85, 0x0102_0304, &state));
        assert_eq!(bytes[..2], [85, STATE_NOTIFY_EVENT]);
        assert_eq!(bytes[4..8], 0x0102_0304_u32.to_ne_bytes());
        assert_eq!(bytes[8..14], [7, 0b1101, 0b0100, 0b0001, 0b1000, 1]);
        assert_eq!(bytes[14..16], (-1_i16).to_ne_bytes());
        assert_eq!(bytes[16..18], 2_i16.to_ne_bytes());
        assert_eq!(bytes[18], 3);
    }
}
