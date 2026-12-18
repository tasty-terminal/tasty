//! Host-side attach state. Desktop engine and socket lifecycle stay with the application.
pub mod agent_child;
pub mod attach;
pub mod explorer_op;
pub mod file_download;
pub mod graph_hop;
pub mod html_http;
pub mod html_transfer;
pub mod model;
pub mod router;
pub mod stream;
pub mod stream_hub;
pub mod terminal;
pub mod terminal_read;
pub type IpcWaker = std::sync::Arc<dyn Fn() + Send + Sync>;
