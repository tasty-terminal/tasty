//! 높이를 아는 컨트롤을 가로로 묶는 자리.

use tasty_type_geometry::length::LogicalPx;

/// 높이가 `height`인 가운데 정렬 가로 묶음. 다른 컨트롤과 한 줄에 놓이는 위젯이 안쪽 부품을 묶을 때 쓴다.
///
/// `ui.horizontal`은 내용 높이를 모르므로 `interact_size.y`(18)로 자리를 먼저 잡는다. 가운데 정렬 행은 그 18을
/// 가운데에 놓고, 더 높은 내용은 (높이 - 18) / 2 만큼 아래로 넘친다. 여기서는 처음부터 `height`로 잡는다.
/// 회귀 시험: `crates/tasty-ui-widgets/tests/it/inline_row_alignment.rs`.
pub(crate) fn inline_row<R>(
    ui: &mut egui::Ui,
    height: LogicalPx,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let size = egui::vec2(ui.available_size_before_wrap().x, height.value());
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), add)
}
