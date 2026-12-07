//! 터미널 셀의 공용 색 계산과 선택 기능 `gpu`의 인스턴스 렌더링.

mod cell_palette;
#[cfg(feature = "gpu")]
mod frame;
#[cfg(feature = "gpu")]
mod renderer;

pub use cell_palette::compute_cell_colors;
#[cfg(feature = "gpu")]
pub use frame::TerminalFrame;
#[cfg(feature = "gpu")]
pub use renderer::{
    AtlasStats, CellRenderer, FrameChanges, RenderPreedit, SearchHighlights, ViewportSize,
};
