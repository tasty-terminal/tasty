//! Native window presentation. Terminal sessions and the GPU backend are owned by the host.
pub mod double_tap;
pub mod edit_key;
mod frame;
pub mod key_event;
pub mod repaint;
pub mod selection;
pub mod state;
mod sync_hold;
pub mod vi_copy;

#[cfg(feature = "gpu")]
pub mod composition;
pub mod key_input;
pub mod main_input;
pub mod main_view;
pub mod search;
pub mod surface_key;
pub mod terminal_key;
#[cfg(feature = "gpu")]
pub mod terminal_pass;
pub mod window;
#[cfg(feature = "gpu")]
pub mod window_pass;
