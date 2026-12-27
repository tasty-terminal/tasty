//! Engine resource lifetimes and the committed journal execution boundary.
//! The storage worker owns canonical journal models; App publishes committed descriptor projections.
mod attach_policy;
pub(crate) mod engine;
pub(crate) mod journaling;
pub(crate) mod surfaces;
pub(crate) mod terminals;

#[cfg(test)]
mod tests;

pub(crate) mod agent;

pub(crate) mod preset_plan;

pub(crate) mod file_catalog;

pub(crate) mod task_questions;

#[cfg(feature = "gui")]
pub(crate) mod workflow_query;
