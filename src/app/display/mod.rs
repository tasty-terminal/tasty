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
