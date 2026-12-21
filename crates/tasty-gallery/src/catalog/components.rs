//! 팝업·사이드바·탭바 화면 예제.
//! 본체 바이너리에 의존할 수 없어 일부 뷰의 props와 레이아웃을 복제한다.
//! 이 경우 본체 변경 후 시각적 일치를 직접 확인해야 한다.
//! 공용 크레이트에 있는 뷰는 같은 함수를 호출하고 예제 데이터만 전달한다.
//! 새 화면도 공용 뷰를 우선한다: docs/dev-guide/gallery-first.md.

pub mod chrome;
pub mod explorer;
pub mod popups;
pub mod primitives;
pub mod remote_views;
pub mod settings_pages;
pub mod viewers;

#[cfg(test)]
#[path = "components/tests/empty_star_tests.rs"]
mod empty_star_tests;
#[cfg(test)]
#[path = "components/tests/remote_connect_toast_tests.rs"]
mod remote_connect_toast_tests;
#[cfg(test)]
#[path = "components/tests/sample_inset_tests.rs"]
mod sample_inset_tests;
#[cfg(test)]
#[path = "components/tests/selected_row_ink_tests.rs"]
mod selected_row_ink_tests;
#[cfg(test)]
#[path = "components/tests/window_frame_tests.rs"]
mod window_frame_tests;
