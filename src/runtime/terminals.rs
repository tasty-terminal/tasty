//! 터미널·PTY 원본과 자식 터미널, 출력 관찰.

pub(crate) mod child_graph;
pub(super) mod child_observation;
pub(crate) mod child_terminal;
pub(crate) mod output_observer;
pub(crate) mod pending_submit;
pub(super) mod pty;
pub(super) mod terminal_access;
pub(super) mod terminal_activity;
pub(crate) mod terminal_input_access;
pub(super) mod terminal_output;
pub(crate) mod terminal_spawn;
pub(crate) mod terminal_store;
