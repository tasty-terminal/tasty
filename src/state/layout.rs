//! 화면 상태 중 레이아웃 트리(workspace·pane·tab, 사각형, 탐색, 분할 미리보기)를 다루는 파일 묶음.

pub(super) mod accessors;
#[cfg(feature = "gui")]
pub(crate) mod layout_preview;
pub(crate) mod navigation;
pub(crate) mod pane;
#[cfg(any(feature = "gui", test))]
pub(super) mod rects;
pub(super) mod tab;
pub(super) mod workspace;
