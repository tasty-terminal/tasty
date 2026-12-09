//! Bay 하나를 배치가 준 사각형에 그리는 틀: 사각형 맞춤, 자르기, 바탕, 작업 영역 쪽 구분선.
//!
//! 본체와 갤러리가 같은 함수를 쓴다. 본체는 창 배치(`tasty_bay_layout::solve`)가 낸 사각형을, 갤러리는 표본 창 안의
//! 사각형을 넘긴다. 어느 창의 어느 변인지는 모르고, 받은 사각형과 작업 영역 쪽 방향만 쓴다.

use super::view::WorkAreaSide;

/// `parent` 아래에 `rect`를 차지하는 Bay UI를 만들고 `add_contents`로 안쪽을 그린다.
///
/// egui `SidePanel`이 패널 UI를 만드는 방식과 같다: 사각형을 `round_ui`로 맞추고, `salt`로 자식 UI를 만든 뒤
/// 그 사각형으로 자르고, 바탕을 칠하는 `Frame` 안쪽 UI를 넘긴다. 그래서 `salt`와 부모가 같으면 안쪽 UI의 id가
/// `SidePanel`로 그릴 때와 같다(안쪽 스크롤 상태와 위젯 id가 이어진다). 감지는 더하지 않는다.
pub fn show_bay<R>(
    parent: &mut egui::Ui,
    salt: egui::Id,
    kind: Option<egui::UiKind>,
    rect: egui::Rect,
    fill: egui::Color32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let rect = egui::emath::GuiRounding::round_ui(rect);
    let mut builder = egui::UiBuilder::new()
        .id_salt(salt)
        .max_rect(rect)
        .layout(egui::Layout::top_down(egui::Align::Min));
    if let Some(kind) = kind {
        builder = builder.ui_stack_info(egui::UiStackInfo::new(kind));
    }
    let mut bay_ui = parent.new_child(builder);
    bay_ui.expand_to_include_rect(rect);
    bay_ui.set_clip_rect(rect.intersect(parent.clip_rect()));
    egui::Frame::new()
        .fill(fill)
        .show(&mut bay_ui, |ui| {
            // 바탕이 사각형 전체를 채우게 한다.
            ui.set_min_height(ui.max_rect().height());
            ui.set_min_width(ui.max_rect().width());
            add_contents(ui)
        })
        .inner
}

/// Bay 사각형 `rect`에서 작업 영역 쪽 변에 긋는 구분선의 중심선 양 끝. 선이 Bay 안쪽에 서도록 변에서 선 굵기
/// `width`의 절반만큼 Bay 쪽으로 들인다. 선은 그 변의 전체 길이다.
pub fn separator_line(rect: egui::Rect, toward: WorkAreaSide, width: f32) -> [egui::Pos2; 2] {
    let half = width / 2.0;
    match toward {
        WorkAreaSide::Left => {
            let x = rect.left() + half;
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())]
        }
        WorkAreaSide::Right => {
            let x = rect.right() - half;
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())]
        }
    }
}

/// [`separator_line`]의 선을 `painter`에 긋는다.
pub fn paint_bay_separator(
    painter: &egui::Painter,
    rect: egui::Rect,
    toward: WorkAreaSide,
    stroke: egui::Stroke,
) {
    painter.line_segment(separator_line(rect, toward, stroke.width), stroke);
}
