//! Display window policies shared by structural command and mirror admission.
pub(crate) mod guards;

#[cfg(feature = "gui")]
mod lifecycle;
#[cfg(feature = "gui")]
pub(crate) mod relay;
#[cfg(feature = "gui")]
mod sub_events;

#[cfg(feature = "gui")]
#[derive(Clone, Copy, Debug)]
pub(crate) enum Request {
    New,
    PopOut(tasty_core::EntityId),
    Open(crate::runtime::journaling::layout_stream::DisplayId),
    /// 메인 윈도우를 다시 열 때 함께 연다. 사용자가 포커스를 요청한 창과 구분한다.
    Restore(crate::runtime::journaling::layout_stream::DisplayId),
    Delete(crate::runtime::journaling::layout_stream::DisplayId),
}

#[cfg(feature = "gui")]
pub(crate) mod relations;

#[cfg(feature = "gui")]
mod pins;

#[cfg(feature = "gui")]
mod menu;

#[cfg(feature = "gui")]
pub(crate) mod workflow_engine;
