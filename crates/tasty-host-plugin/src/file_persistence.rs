//! Participating read/merge/replace operations. Execute these owned updates on the file worker.
mod config;
mod document;
mod formatted;
mod intent;
#[cfg(test)]
mod tests;

pub use config::ConfigUpdate;
pub(crate) use config::save as save_config;
pub(crate) use document::Origin;
pub(crate) use document::{decode, encode, read};
