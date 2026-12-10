//! 작업 공간을 가진 창(`MainView`)의 역할과, 창을 고르거나 셀 때의 범위 규칙.
//!
//! 창을 고르거나 세는 자리는 "메인 창만"(`RoleScope::MainOnly`)과 "작업 공간 창 전부"(`RoleScope::Workspace`) 중
//! 하나를 고른다. 모달·preset 같은 다른 창은 역할이 없어(`None`) 어느 범위에도 들지 않는다. MainView를 빌려 그
//! 창 자신에게 일을 하는 자리(그리기·입력·그 창의 토스트)는 역할과 관계없이 같다. docs/architecture/multi-window.md
//! "창 역할".

/// 작업 공간을 가진 창의 역할. 디스플레이 윈도우는 MainView를 그대로 쓰고 역할만 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowRole {
    Main,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "no window opens as a display window yet; tests build the role directly"
        )
    )]
    Display,
}

impl WindowRole {
    /// debug 창 목록·토스트 응답의 창 종류 이름.
    #[cfg(debug_assertions)]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Display => "display",
        }
    }
}

/// 창을 고르거나 셀 때의 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoleScope {
    /// 역할이 Main인 창만.
    MainOnly,
    /// 작업 공간을 가진 창 전부(Main·Display).
    Workspace,
}

impl RoleScope {
    pub(crate) fn admits(self, role: Option<WindowRole>) -> bool {
        match self {
            Self::MainOnly => role == Some(WindowRole::Main),
            Self::Workspace => role.is_some(),
        }
    }
}

/// `scope`에 드는 창 수.
pub(crate) fn count_in(
    scope: RoleScope,
    roles: impl IntoIterator<Item = Option<WindowRole>>,
) -> usize {
    roles.into_iter().filter(|role| scope.admits(*role)).count()
}

/// `scope`에 드는 첫 창. 순서는 호출자가 넘긴 순서다.
pub(crate) fn first_in<W: Copy>(
    scope: RoleScope,
    windows: impl IntoIterator<Item = (W, Option<WindowRole>)>,
) -> Option<W> {
    windows
        .into_iter()
        .find(|(_, role)| scope.admits(*role))
        .map(|(id, _)| id)
}

/// 안내·트레이 Show의 대상: `focused`가 작업 공간 창이면 그 창, 아니면 첫 메인 창.
pub(crate) fn focused_or_first_main<W: Copy + PartialEq>(
    focused: Option<W>,
    windows: &[(W, Option<WindowRole>)],
) -> Option<W> {
    focused
        .filter(|f| {
            windows
                .iter()
                .any(|(id, role)| id == f && RoleScope::Workspace.admits(*role))
        })
        .or_else(|| first_in(RoleScope::MainOnly, windows.iter().copied()))
}

/// 포커스 창이 닫힌 뒤 포커스를 넘길 창: 메인 창 먼저, 없으면 다른 작업 공간 창.
pub(crate) fn focus_after_close<W: Copy>(windows: &[(W, Option<WindowRole>)]) -> Option<W> {
    first_in(RoleScope::MainOnly, windows.iter().copied())
        .or_else(|| first_in(RoleScope::Workspace, windows.iter().copied()))
}

/// `target`을 닫은 뒤 남는 작업 공간 창 수. `target`이 작업 공간 창이 아니면 작업 공간 창 수 그대로다.
pub(crate) fn remaining_after_close<W: PartialEq>(
    target: W,
    windows: &[(W, Option<WindowRole>)],
) -> usize {
    windows
        .iter()
        .filter(|(id, role)| *id != target && RoleScope::Workspace.admits(*role))
        .count()
}

/// 스스로 닫히는 창(`close_requested`)을 park할지: 닫힌 창이 메인 창이고 남은 메인 창이 없을 때만이다.
/// 디스플레이 윈도우는 park 갈래에 들지 않는다.
pub(crate) fn parks_on_self_close(closed: Option<WindowRole>, remaining_main: usize) -> bool {
    closed == Some(WindowRole::Main) && remaining_main == 0
}

#[cfg(test)]
#[path = "role_tests.rs"]
mod tests;
