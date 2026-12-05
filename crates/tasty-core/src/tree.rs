//! 화면 트리의 주인 CoreState, 그 트리의 노드 id·부모 색인, 색인 위의 찾기와 합성 읽기.

pub(crate) mod address;
#[cfg(test)]
mod address_tests;
pub(crate) mod finders;
pub(crate) mod index;
#[cfg(test)]
mod index_tests;
#[cfg(test)]
mod node_key_tests;
pub(crate) mod objects;
#[cfg(test)]
mod objects_tests;
pub mod selection;
pub(crate) mod state;
pub mod workspaces;
