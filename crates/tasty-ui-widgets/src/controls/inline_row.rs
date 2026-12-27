//! 높이를 아는 컨트롤을 가로로 묶는 자리.

use tasty_type_geometry::length::LogicalPx;

/// 높이가 `height`인 가운데 정렬 가로 묶음. 다른 컨트롤과 한 줄에 놓이는 위젯이 안쪽 부품을 묶을 때 쓴다.
///
/// `ui.horizontal`은 내용 높이를 모르므로 `interact_size.y`(18)로 자리를 먼저 잡는다. 가운데 정렬 행은 그 18을
/// 가운데에 놓고, 더 높은 내용은 (높이 - 18) / 2 만큼 아래로 넘친다. 여기서는 처음부터 `height`로 잡는다.
///
/// `width`는 자리를 잡을 폭이고, `None`이면 남은 폭 전체다. 줄을 바꾸는 부모(`horizontal_wrapped`)는 요청한 폭이
/// 남은 폭보다 넓을 때만 다음 줄로 보낸다. 그런 부모에 놓이는 위젯은 내용의 폭을 넘긴다. `None`이면 줄이 바뀌지
/// 않고 내용이 오른쪽으로 넘친다.
///
/// 회귀 시험: `crates/tasty-ui-widgets/tests/it/inline_row_alignment.rs`(높이),
/// `crates/tasty-ui-widgets/tests/it/key_recorder_wrap.rs`(폭).
pub(crate) fn inline_row<R>(
    ui: &mut egui::Ui,
    width: Option<LogicalPx>,
    height: LogicalPx,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let width = width.unwrap_or_else(|| LogicalPx(ui.available_size_before_wrap().x));
    let size = egui::vec2(width.value(), height.value());
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), add)
}
