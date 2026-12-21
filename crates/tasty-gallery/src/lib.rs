#![forbid(unsafe_code)]

//! Tasty UI 컴포넌트와 레이아웃을 단독으로 확인하는 갤러리.
//! 공용 위젯을 직접 호출하는 예제와 Theme 값으로 별도 재현한 예제를 함께 제공한다.
//! 작업 순서는 docs/dev-guide/gallery-first.md를 따른다.

pub mod catalog;
pub mod egui_feed;
pub mod fonts;
pub mod host_shell;
pub mod i18n;
