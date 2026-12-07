//! Native window presentation. Terminal sessions and the GPU backend are owned by the host.
mod frame;
pub mod repaint;
pub mod selection;
pub mod state;
mod sync_hold;
pub mod vi_copy;
