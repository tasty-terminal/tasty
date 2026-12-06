//! Native window operations shared by the interactive Windows tests.
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, SetCursorPos,
    SetForegroundWindow, WindowFromPoint,
};

pub(super) fn foreground() -> HWND {
    // SAFETY: Windows returns the foreground HWND by value.
    unsafe { GetForegroundWindow() }
}

pub(super) fn activate(window: HWND, expected_pid: u32) -> u32 {
    let mut pid = 0;
    // SAFETY: window comes from the isolated app and pid is writable for this call.
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    assert_eq!(pid, expected_pid);
    // SAFETY: the PID check identifies the isolated test window.
    let _activated = unsafe { SetForegroundWindow(window) };
    thread
}

pub(super) fn aim_at(window: HWND, point: POINT) {
    // SAFETY: the screen coordinates are passed by value.
    let hit = unsafe { WindowFromPoint(point) };
    // SAFETY: hit is the HWND just returned by Windows.
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    assert_eq!(root, window);
    // SAFETY: the coordinates hit the expected window on this desktop.
    unsafe { SetCursorPos(point.x, point.y) }.unwrap();
}
