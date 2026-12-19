//! 창 역할의 고르기·세기 규칙(`role.rs`). 창 ID 대신 정수를 쓴다.

use super::*;

const MAIN: Option<WindowRole> = Some(WindowRole::Main);
const DISPLAY: Option<WindowRole> = Some(WindowRole::Display);
/// 모달·preset처럼 작업 공간이 없는 창.
const OTHER: Option<WindowRole> = None;

#[test]
fn scopes_admit_their_roles_and_never_other_windows() {
    assert!(RoleScope::MainOnly.admits(MAIN));
    assert!(!RoleScope::MainOnly.admits(DISPLAY));
    assert!(!RoleScope::MainOnly.admits(OTHER));
    assert!(RoleScope::Workspace.admits(MAIN));
    assert!(RoleScope::Workspace.admits(DISPLAY));
    assert!(!RoleScope::Workspace.admits(OTHER));
}

#[test]
fn counts_split_main_windows_from_workspace_windows() {
    let roles = [MAIN, DISPLAY, OTHER, DISPLAY, MAIN];
    assert_eq!(count_in(RoleScope::MainOnly, roles), 2);
    assert_eq!(count_in(RoleScope::Workspace, roles), 4);
}

#[test]
fn tray_show_targets_focused_or_first_main() {
    let windows = [(1, DISPLAY), (2, OTHER), (3, MAIN), (4, MAIN)];
    // 포커스가 작업 공간 창이면 역할과 관계없이 그 창이다.
    assert_eq!(focused_or_first_main(Some(4), &windows), Some(4));
    assert_eq!(focused_or_first_main(Some(1), &windows), Some(1));
    // 포커스가 없거나 작업 공간 창이 아니거나 이미 닫혔으면 첫 메인 창이다. 디스플레이 윈도우는 대신 고르지 않는다.
    assert_eq!(focused_or_first_main(None, &windows), Some(3));
    assert_eq!(focused_or_first_main(Some(2), &windows), Some(3));
    assert_eq!(focused_or_first_main(Some(9), &windows), Some(3));
    // 메인 창이 없으면 대상이 없다(트레이 Show는 새 창을 연다).
    assert_eq!(
        focused_or_first_main(None, &[(1, DISPLAY), (2, OTHER)]),
        None
    );
}

#[test]
fn notice_goes_to_focused_display() {
    let windows = [(1, MAIN), (2, DISPLAY)];
    assert_eq!(focused_or_first_main(Some(2), &windows), Some(2));
}

#[test]
fn focus_after_close_prefers_main() {
    assert_eq!(
        focus_after_close(&[(1, DISPLAY), (2, OTHER), (3, MAIN)]),
        Some(3)
    );
    // 메인 창이 없으면 남은 디스플레이 윈도우로 간다. 작업 공간이 없는 창으로는 가지 않는다.
    assert_eq!(focus_after_close(&[(2, OTHER), (1, DISPLAY)]), Some(1));
    assert_eq!(focus_after_close::<u32>(&[(2, OTHER)]), None);
}

#[test]
fn cascade_close_of_display_never_parks() {
    assert!(!parks_on_self_close(DISPLAY, 0));
    assert!(!parks_on_self_close(DISPLAY, 1));
    assert!(!parks_on_self_close(OTHER, 0));
}

#[test]
fn last_main_cascade_still_parks_with_display_open() {
    // 남은 창이 디스플레이 윈도우뿐이면 남은 메인 창 수는 0이다.
    assert!(parks_on_self_close(MAIN, 0));
    assert!(!parks_on_self_close(MAIN, 1));
}

#[test]
fn remaining_after_close_drops_only_closing_workspace_windows() {
    let windows = [(1, MAIN), (2, DISPLAY), (4, OTHER)];
    assert_eq!(remaining_after_close(&[1], &windows), 1);
    assert_eq!(remaining_after_close(&[2], &windows), 1);
    // 작업 공간 창이 아닌 대상은 빼지 않는다.
    assert_eq!(remaining_after_close(&[4], &windows), 2);
    assert_eq!(remaining_after_close(&[2], &[(2, DISPLAY), (4, OTHER)]), 0);
    assert_eq!(remaining_after_close(&[1, 2], &windows), 0);
}
