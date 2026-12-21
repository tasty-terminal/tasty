//! tasty-terminal의 통합 테스트를 한 바이너리로 묶는다. 파일 하나가 모듈 하나다.

mod erase_boundaries;
mod erase_pen;
mod erase_scrollback;
mod golden_grid;
mod irm_insert_mode;
mod region_autowrap;
mod scrollback_bulk_capture;
mod scrollback_capture;
mod sgr_cell_edit;
mod sgr_preservation;
mod vte_tests;
