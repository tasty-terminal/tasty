//! OS 제목 줄에 닫기 버튼이 있는지 판정한다. 앱이 자기 닫기 버튼을 보일지 정하는 데 쓴다.
//!
//! `Window::is_decorated` 로는 알 수 없다. winit 은 X11 에서 요청한 값을 그대로 돌려주고, Wayland 에서는
//! 컴포지터가 장식을 맡았을 때와 프레임 생성에 실패했을 때도 참을 돌려준다. 그래서 창을 잰 값과 창 관리자·
//! 컴포지터의 이름으로 판정한다. 판정([`judge`])은 창 없이 시험하는 순수 함수이고, 재는 일은 [`OsCloseProbe`] 가 한다.

use winit::window::Window;

/// 제목 줄로 볼 가장 낮은 높이(물리 px). 테두리만 그리는 창 관리자를 제목 줄과 가른다. X11 창 관리자의 제목 줄은
/// 배율을 따르지 않는 것이 많아 배율을 곱하지 않는다.
const MIN_TITLE_BAR: i32 = 10;

/// OS 제목 줄의 닫기 버튼.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsCloseButton {
    Present,
    /// 없거나, 있는지 확인되지 않는다.
    Absent,
    /// X11 창이 아직 화면에 없어 창 관리자가 제목 줄을 붙이기 전이다. 창이 나타나면 정해진다.
    Pending,
}

/// 창에서 잰 장식.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// OS 가 제목 줄과 버튼을 늘 그린다(macOS · Windows).
    Native,
    /// winit 은 제목 줄을 직접 그릴 때만 `outer_size` 를 `inner_size` 보다 크게 돌려준다.
    Wayland {
        outer_height: u32,
        inner_height: u32,
        fullscreen: bool,
    },
    /// `top` · `left` 는 창 관리자 틀에서 앱 내용까지의 거리(물리 px).
    X11 { mapped: bool, top: i32, left: i32 },
    /// 잴 수 없다.
    Unknown,
}

/// `wm_name` 은 X11 창 관리자 이름(`_NET_WM_NAME`), `kwin` 은 Wayland 컴포지터가 KWin 인지다.
/// 닫기 버튼이 있다고 확인되지 않으면 [`OsCloseButton::Absent`] 다. 닫을 버튼이 없는 창이 버튼이 겹치는 창보다
/// 나쁘다.
pub fn judge(frame: Frame, wm_name: Option<&str>, kwin: bool) -> OsCloseButton {
    let present = match frame {
        Frame::Native => true,
        Frame::Wayland {
            outer_height,
            inner_height,
            fullscreen,
        } => {
            // 같으면 컴포지터가 장식을 맡았거나 장식이 없다. 컴포지터가 그리는 제목 줄에 버튼이 있다고 알려진 것은
            // KDE 뿐이고, 전체화면에서는 그 제목 줄도 없다.
            outer_height > inner_height || (!fullscreen && kwin)
        }
        Frame::X11 { mapped, top, left } => {
            // 이름을 알리지 않는 창 관리자(dwm · xmonad · twm)나 창 관리자가 없는 화면, 버튼 없이 제목만 그리는
            // i3 는 무엇을 재도 닫기 버튼이 없거나 확인되지 않는다. 창이 나타나기 전에도 정해진다.
            if wm_name.is_none_or(|name| name.eq_ignore_ascii_case("i3")) {
                false
            } else if mapped {
                // 테두리는 사방이 같고 제목 줄은 위에만 더해진다.
                top - left >= MIN_TITLE_BAR
            } else {
                return OsCloseButton::Pending;
            }
        }
        Frame::Unknown => false,
    };
    if present {
        OsCloseButton::Present
    } else {
        OsCloseButton::Absent
    }
}

/// Wayland 컴포지터가 KWin 인지. `server` 는 소켓 상대 프로세스 이름, `current_desktop` 은 `XDG_CURRENT_DESKTOP` 이다.
/// 환경 변수는 다른 세션에서 물려받았을 수 있으므로 컴포지터 프로세스를 모를 때만 본다. 소켓 상대가 다른 컴포지터로
/// 중계하는 waypipe 이면 모르는 것이다.
fn is_kwin(server: Option<&str>, current_desktop: Option<&str>) -> bool {
    match server {
        // 소켓을 여는 프로세스는 배포본에 따라 `kwin_wayland` 나 `kwin_wayland_wrapper` 이고, 이름은 15바이트에서 잘린다.
        Some(name) if !name.contains("waypipe") => name.contains("kwin_wayland"),
        _ => is_kde(current_desktop),
    }
}

/// `XDG_CURRENT_DESKTOP` 은 콜론으로 나눈 이름 목록이다.
fn is_kde(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|names| {
        names
            .split(':')
            .any(|name| name.eq_ignore_ascii_case("KDE"))
    })
}

/// 창 하나의 장식을 잰다. 제목 줄은 창이 나타난 뒤 붙고 열린 동안에도 바뀌므로 다시 그릴 때마다 부른다.
#[derive(Debug, Default)]
pub struct OsCloseProbe {
    /// 직전에 잰 장식. 이 값이 바뀔 때만 X11 창 관리자 이름을 다시 읽는다.
    frame: Option<Frame>,
    wm_name: Option<String>,
    /// Wayland 컴포지터가 KWin 인지. 연결이 끝날 때까지 바뀌지 않아 한 번만 잰다.
    kwin: Option<bool>,
}

impl OsCloseProbe {
    pub fn read(&mut self, window: &Window) -> OsCloseButton {
        let frame = imp::frame(window);
        if self.frame != Some(frame) {
            self.frame = Some(frame);
            self.wm_name = match frame {
                Frame::X11 { .. } => imp::wm_name(window),
                _ => None,
            };
        }
        let kwin = matches!(frame, Frame::Wayland { .. })
            && *self.kwin.get_or_insert_with(|| {
                let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
                is_kwin(imp::wayland_server(window).as_deref(), desktop.as_deref())
            });
        judge(frame, self.wm_name.as_deref(), kwin)
    }
}

#[cfg(any(target_os = "macos", windows))]
mod imp {
    use super::{Frame, Window};

    /// 전체화면 macOS 창의 제목 줄은 포인터를 화면 위로 올리면 닫기 버튼과 함께 내려온다.
    pub(super) fn frame(_window: &Window) -> Frame {
        Frame::Native
    }

    pub(super) fn wm_name(_window: &Window) -> Option<String> {
        None
    }

    pub(super) fn wayland_server(_window: &Window) -> Option<String> {
        None
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{CStr, c_ulong};
    use std::os::fd::{AsRawFd as _, BorrowedFd};

    use wayland_backend::client::Backend;
    use winit::raw_window_handle::{
        HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
    };
    use x11_dl::xlib;

    use super::{Frame, Window};
    use crate::x11_errors::ErrorTrap;

    /// X 프로토콜의 GetProperty 요청 번호.
    const X_GET_PROPERTY: u8 = 20;

    pub(super) fn frame(window: &Window) -> Frame {
        match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Wayland(_)) => Frame::Wayland {
                outer_height: window.outer_size().height,
                inner_height: window.inner_size().height,
                fullscreen: window.fullscreen().is_some(),
            },
            Ok(RawWindowHandle::Xlib(_)) => x11_frame(window),
            _ => Frame::Unknown,
        }
    }

    fn x11_frame(window: &Window) -> Frame {
        // winit 은 창이 화면에 나타났다는 통지를 받은 뒤에만 참을 돌려준다. 그 전에는 틀이 없다.
        if window.is_visible() != Some(true) {
            return Frame::X11 {
                mapped: false,
                top: 0,
                left: 0,
            };
        }
        let (Ok(inner), Ok(outer)) = (window.inner_position(), window.outer_position()) else {
            return Frame::Unknown;
        };
        Frame::X11 {
            mapped: true,
            top: inner.y - outer.y,
            left: inner.x - outer.x,
        }
    }

    /// Wayland 연결 상대(컴포지터) 프로세스의 이름. 다른 PID 이름공간에 있거나 끝난 프로세스면 `None` 이다.
    pub(super) fn wayland_server(window: &Window) -> Option<String> {
        let RawDisplayHandle::Wayland(handle) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: winit 이 열어 두고 있는 연결이고 이 값은 함수 안에서만 쓴다. 남의 연결로 만든 값은 버려도 연결을
        // 닫지 않는다.
        let backend = unsafe { Backend::from_foreign_display(handle.display.as_ptr().cast()) };
        peer_name(backend.poll_fd())
    }

    /// Unix 소켓 상대 프로세스의 이름(`/proc/<pid>/comm`).
    pub(super) fn peer_name(socket: BorrowedFd<'_>) -> Option<String> {
        let mut peer = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = libc::socklen_t::try_from(size_of::<libc::ucred>()).ok()?;
        // SAFETY: 열린 소켓이고 out 인자는 크기가 맞는 지역 변수다.
        let status = unsafe {
            libc::getsockopt(
                socket.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut peer).cast(),
                &mut len,
            )
        };
        if status != 0 || peer.pid <= 0 {
            return None;
        }
        let name = std::fs::read_to_string(format!("/proc/{}/comm", peer.pid)).ok()?;
        Some(name.trim_end().to_owned())
    }

    /// EWMH 창 관리자 이름.
    pub(super) fn wm_name(window: &Window) -> Option<String> {
        let RawDisplayHandle::Xlib(handle) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        let dpy = handle.display?.as_ptr().cast::<xlib::Display>();
        let x = xlib::Xlib::open()
            .inspect_err(|e| tracing::warn!("window manager name: Xlib::open: {e}"))
            .ok()?;
        // SAFETY: dpy 는 winit 이 열어 두고 있는 Xlib 연결이다.
        let root = unsafe { (x.XDefaultRootWindow)(dpy) };
        wm_name_on(&x, dpy, root)
    }

    /// `root` 의 `_NET_SUPPORTING_WM_CHECK` 가 가리키는 창이 같은 값으로 자기를 가리킬 때만 그 창의 이름을 믿는다.
    /// 강제로 끝난 창 관리자는 루트에 이 값을 남긴다. 그때 없는 창을 읽어 나는 BadWindow 는 여기서 버린다. winit 의
    /// 오류 처리기까지 가면 winit 이 보관했다가 다음 창 요청의 실패로 보고 패닉한다.
    pub(super) fn wm_name_on(
        x: &xlib::Xlib,
        dpy: *mut xlib::Display,
        root: c_ulong,
    ) -> Option<String> {
        let errors = ErrorTrap::open_for(x, dpy, X_GET_PROPERTY);
        let name = checked_wm_name(x, dpy, root);
        // 프로퍼티 읽기는 응답을 기다리므로 그 오류는 이미 왔다. 읽지 못한 값은 `None` 이라 오류는 버린다.
        errors.end_replied();
        name
    }

    fn checked_wm_name(x: &xlib::Xlib, dpy: *mut xlib::Display, root: c_ulong) -> Option<String> {
        let check = check_window(x, dpy, root)?;
        if check_window(x, dpy, check)? != check {
            return None;
        }
        let name = property(x, dpy, check, c"_NET_WM_NAME", |data, len| {
            // SAFETY: format 8 프로퍼티라 data 는 len 바이트를 가리킨다(`property`).
            let bytes = unsafe { std::slice::from_raw_parts(data, len) };
            String::from_utf8_lossy(bytes)
                .trim_end_matches('\0')
                .to_owned()
        })?;
        (!name.is_empty()).then_some(name)
    }

    fn check_window(x: &xlib::Xlib, dpy: *mut xlib::Display, win: c_ulong) -> Option<c_ulong> {
        property(
            x,
            dpy,
            win,
            c"_NET_SUPPORTING_WM_CHECK",
            // SAFETY: format 32 프로퍼티는 c_ulong 배열이고 원소가 하나 이상이다(`property`).
            |data, _| unsafe { data.cast::<c_ulong>().read_unaligned() },
        )
    }

    /// `win` 의 프로퍼티를 읽어 `read(data, 원소 수)` 에 넘긴다. 없거나 비었거나 이름에 맞는 형식이 아니면 None 이다.
    fn property<T>(
        x: &xlib::Xlib,
        dpy: *mut xlib::Display,
        win: c_ulong,
        name: &CStr,
        read: impl FnOnce(*const u8, usize) -> T,
    ) -> Option<T> {
        // SAFETY: dpy 는 winit 이 열어 두고 있는 연결이고 name 은 NUL 종단 문자열이다.
        let atom = unsafe { (x.XInternAtom)(dpy, name.as_ptr(), xlib::False) };
        let want_format = if name == c"_NET_WM_NAME" { 8 } else { 32 };
        let (mut kind, mut format, mut len, mut rest) = (0, 0, 0, 0);
        let mut data = std::ptr::null_mut();
        // SAFETY: 결과 포인터는 모두 이 함수의 지역 변수다. 창이 이미 없으면 호출은 실패 값을 돌려주고 data 는 null 로
        // 남는다. 그 BadWindow 는 `wm_name_on` 이 연 `ErrorTrap` 이 받는다.
        let status = unsafe {
            (x.XGetWindowProperty)(
                dpy,
                win,
                atom,
                0,
                256,
                xlib::False,
                xlib::AnyPropertyType as c_ulong,
                &mut kind,
                &mut format,
                &mut len,
                &mut rest,
                &mut data,
            )
        };
        if data.is_null() {
            return None;
        }
        let value = (status == i32::from(xlib::Success) && format == want_format && len > 0)
            .then(|| read(data, len as usize));
        // SAFETY: data 는 XGetWindowProperty 가 할당했고 위에서 값을 모두 복사했다.
        unsafe { (x.XFree)(data.cast()) };
        value
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod imp {
    use super::{Frame, Window};

    pub(super) fn frame(_window: &Window) -> Frame {
        Frame::Unknown
    }

    pub(super) fn wm_name(_window: &Window) -> Option<String> {
        None
    }

    pub(super) fn wayland_server(_window: &Window) -> Option<String> {
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "os_close/tests/wm_name_tests.rs"]
mod wm_name_tests;

#[cfg(test)]
mod tests {
    use super::OsCloseButton::{Absent, Pending, Present};
    use super::*;

    fn wayland(outer_height: u32, fullscreen: bool) -> Frame {
        Frame::Wayland {
            outer_height,
            inner_height: 560,
            fullscreen,
        }
    }

    fn x11(top: i32, left: i32) -> Frame {
        Frame::X11 {
            mapped: true,
            top,
            left,
        }
    }

    #[test]
    fn macos_and_windows_always_have_one() {
        assert_eq!(judge(Frame::Native, None, false), Present);
    }

    /// winit 이 제목 줄을 그리면 컴포지터와 관계없이 닫기 버튼이 있다.
    #[test]
    fn a_title_bar_drawn_by_winit_has_one() {
        for kwin in [false, true] {
            assert_eq!(judge(wayland(595, false), None, kwin), Present, "{kwin}");
        }
    }

    /// 컴포지터가 장식을 맡았거나 프레임을 만들지 못하면 둘을 가를 수 없다. 버튼을 그린다고 알려진 KWin 만 있다고 본다.
    #[test]
    fn a_compositor_side_frame_counts_only_on_kwin() {
        assert_eq!(judge(wayland(560, false), None, true), Present);
        assert_eq!(judge(wayland(560, false), None, false), Absent);
    }

    /// 컴포지터 프로세스를 알면 환경 변수가 다른 세션의 값이어도 따르지 않는다.
    #[test]
    fn the_running_compositor_beats_an_inherited_desktop_name() {
        for server in ["sway", "Hyprland", "niri", "gnome-shell", ""] {
            assert!(!is_kwin(Some(server), Some("KDE")), "{server}");
        }
        for server in ["kwin_wayland", "kwin_wayland_wr", ".kwin_wayland-w"] {
            for desktop in [None, Some("GNOME"), Some("KDE")] {
                assert!(is_kwin(Some(server), desktop), "{server} {desktop:?}");
            }
        }
    }

    /// 컴포지터 프로세스를 모르면 데스크톱 이름을 본다.
    #[test]
    fn an_unknown_compositor_falls_back_to_the_desktop_name() {
        for desktop in ["KDE", "kde", "plasma:KDE"] {
            assert!(is_kwin(None, Some(desktop)), "{desktop}");
        }
        for desktop in [
            None,
            Some(""),
            Some("Hyprland"),
            Some("sway"),
            Some("GNOME"),
            Some("NotKDE"),
            Some("some-new-compositor"),
        ] {
            assert!(!is_kwin(None, desktop), "{desktop:?}");
        }
    }

    /// 소켓 상대가 중계 프로세스면 화면을 그리는 컴포지터를 모르므로 데스크톱 이름을 본다.
    #[test]
    fn a_relay_falls_back_to_the_desktop_name() {
        for relay in ["waypipe", ".waypipe-wrappe"] {
            assert!(is_kwin(Some(relay), Some("KDE")), "{relay}");
            for desktop in [None, Some("sway"), Some("GNOME")] {
                assert!(!is_kwin(Some(relay), desktop), "{relay} {desktop:?}");
            }
        }
    }

    /// 소켓 상대의 이름은 환경이 아니라 커널이 적은 프로세스에서 온다.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_peer_of_a_socket_is_named_by_its_process() {
        use std::os::fd::AsFd as _;
        let (ours, _theirs) = std::os::unix::net::UnixStream::pair().expect("socket pair");
        let comm = std::fs::read_to_string(format!("/proc/{}/comm", std::process::id()));
        let comm = comm.expect("this process has a name");
        assert_eq!(
            imp::peer_name(ours.as_fd()).as_deref(),
            Some(comm.trim_end())
        );
    }

    /// 전체화면에서는 제목 줄이 없다.
    #[test]
    fn fullscreen_has_none() {
        assert_eq!(judge(wayland(560, true), None, true), Absent);
        assert_eq!(judge(x11(0, 0), Some("KWin"), false), Absent);
    }

    #[test]
    fn an_x11_title_bar_has_one() {
        for (name, top, left) in [
            ("GNOME Shell", 37, 0),
            ("Mutter", 37, 0),
            ("KWin", 30, 1),
            ("Xfwm4", 29, 5),
            ("Openbox", 22, 1),
        ] {
            assert_eq!(judge(x11(top, left), Some(name), false), Present, "{name}");
        }
    }

    /// 테두리만 있으면 두꺼워도 제목 줄이 아니다.
    #[test]
    fn an_x11_border_is_not_a_title_bar() {
        for border in [0, 1, 4, 24] {
            assert_eq!(
                judge(x11(border, border), Some("bspwm"), false),
                Absent,
                "{border}"
            );
        }
    }

    /// 창 관리자가 없거나 이름을 알리지 않으면 확인되지 않는다. 창이 나타나기 전에도 정해진다.
    #[test]
    fn an_unnamed_x11_window_manager_is_not_trusted() {
        for frame in [
            x11(0, 0),
            x11(2, 2),
            x11(22, 1),
            Frame::X11 {
                mapped: false,
                top: 0,
                left: 0,
            },
        ] {
            assert_eq!(judge(frame, None, false), Absent, "{frame:?}");
        }
    }

    /// i3 의 제목 줄에는 버튼이 없다.
    #[test]
    fn i3_draws_a_title_without_a_button() {
        for top in [0, 22] {
            assert_eq!(judge(x11(top, 2), Some("i3"), false), Absent);
        }
    }

    /// 제목 줄을 붙일 수 있는 창 관리자에서 창이 나타나기 전에는 정하지 않는다.
    #[test]
    fn a_named_window_manager_decides_after_the_window_appears() {
        let unmapped = Frame::X11 {
            mapped: false,
            top: 0,
            left: 0,
        };
        assert_eq!(judge(unmapped, Some("Openbox"), false), Pending);
    }

    #[test]
    fn an_unmeasured_window_has_none() {
        assert_eq!(judge(Frame::Unknown, Some("KWin"), true), Absent);
    }
}
