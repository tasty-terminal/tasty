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
        WorkAreaSide::Above => {
            let y = rect.top() + half;
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)]
        }
        WorkAreaSide::Below => {
            let y = rect.bottom() - half;
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)]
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

/// 바가 연 팝업을 room 안에 둔다(정본 키트 `keepInRoom`). 축마다 따로, 팝업 크기를 지킨 채 room 안으로 민다.
/// room보다 큰 팝업만 그 축에서 room 크기로 줄인다. `at`은 원하는 왼쪽 위, `size`는 화면에 그려지는 팝업 크기다.
pub fn keep_in_room(at: egui::Pos2, size: egui::Vec2, room: egui::Rect) -> egui::Rect {
    let size = size.min(room.size());
    let top = at.y.min(room.bottom() - size.y).max(room.top());
    let left = at.x.min(room.right() - size.x).max(room.left());
    egui::Rect::from_min_size(egui::pos2(left, top), size)
}

/// 드롭다운 항목 `anchor`가 여는 메뉴의 자리(정본 키트 `placeDropdown`). `side`는 그 항목이 놓인 바의 변이다.
///
/// 상단바는 항목 아래, 나머지 바(사이드바·하단바)는 항목 위에 연다. 오른쪽 사이드바만 항목 오른쪽 끝에, 나머지는
/// 항목 왼쪽 끝에 맞춘다. 상단바가 아닌 바에서 위로 열 자리가 room 위 끝을 넘으면 항목 아래로 연다. 그다음
/// [`keep_in_room`]으로 room 안에 둔다. `size`는 테두리를 포함한 메뉴 바깥 크기다.
pub fn place_dropdown(
    side: tasty_bay_layout::BaySide,
    anchor: egui::Rect,
    size: egui::Vec2,
    room: egui::Rect,
) -> egui::Rect {
    use tasty_bay_layout::BaySide;
    let height = size.y.min(room.height());
    let width = size.x.min(room.width());
    let want = if side == BaySide::Top {
        anchor.bottom()
    } else {
        anchor.top() - height
    };
    let top = if side != BaySide::Top && want < room.top() {
        anchor.bottom()
    } else {
        want
    };
    let left = if side == BaySide::Right {
        anchor.right() - width
    } else {
        anchor.left()
    };
    keep_in_room(egui::pos2(left, top), size, room)
}

/// 알림 요약 `anchor`가 여는 알림 팝업의 왼쪽 위(정본 키트 `placeNotifications`, room에 두기 전). `side`는 요약이
/// 놓인 바의 변, `size`는 팝업 크기, `gap`은 UI 배율을 곱한 `space-xs`다.
///
/// 팝업은 메뉴가 아니라 대화 상자라 요약에서 작업 영역 쪽으로 `gap`을 띄운다. 왼쪽 사이드바는 요약 오른쪽, 오른쪽
/// 사이드바는 요약 왼쪽이며 둘 다 아래 변을 요약 아래 변에 맞춘다. 상단바는 요약 아래, 하단바는 요약 위이며 둘 다
/// 왼쪽을 요약 왼쪽에 맞춘다(드롭다운과 같은 방향). 그다음 [`keep_in_room`]으로 room 안에 둔다.
pub fn place_notifications(
    side: tasty_bay_layout::BaySide,
    anchor: egui::Rect,
    size: egui::Vec2,
    gap: f32,
) -> egui::Pos2 {
    use tasty_bay_layout::BaySide;
    match side {
        BaySide::Left => egui::pos2(anchor.right() + gap, anchor.bottom() - size.y),
        BaySide::Right => egui::pos2(anchor.left() - gap - size.x, anchor.bottom() - size.y),
        BaySide::Top => egui::pos2(anchor.left(), anchor.bottom() + gap),
        BaySide::Bottom => egui::pos2(anchor.left(), anchor.top() - gap - size.y),
    }
}

/// 요약이 어느 바에도 보이지 않을 때 키·명령으로 연 알림 팝업의 왼쪽 위(room에 두기 전). 작업 영역 왼쪽 끝
/// `work_left`에서 `gap`, 아래 변이 상태바 위 끝 `status_top`에서 `gap` 위다. 그다음 [`keep_in_room`]으로 room 안에
/// 둔다.
pub fn place_notifications_from_keys(
    work_left: f32,
    status_top: f32,
    size: egui::Vec2,
    gap: f32,
) -> egui::Pos2 {
    egui::pos2(work_left + gap, status_top - gap - size.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_bay_layout::BaySide;

    fn room() -> egui::Rect {
        egui::Rect::from_min_max(egui::pos2(0.0, 36.0), egui::pos2(1280.0, 800.0))
    }

    fn item(x: f32, y: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(80.0, 28.0))
    }

    const MENU: egui::Vec2 = egui::vec2(240.0, 180.0);

    /// 정본 `dropdown-directions`의 네 프레임: 메뉴와 항목의 가장자리 차이가 0이다.
    #[test]
    fn a_dropdown_opens_toward_the_work_area_and_lines_up_with_its_item() {
        let low = item(400.0, 600.0);
        let left = place_dropdown(BaySide::Left, low, MENU, room());
        assert_eq!((left.left(), left.bottom()), (low.left(), low.top()));
        let right = place_dropdown(BaySide::Right, low, MENU, room());
        assert_eq!((right.right(), right.bottom()), (low.right(), low.top()));
        let bottom = place_dropdown(BaySide::Bottom, low, MENU, room());
        assert_eq!((bottom.left(), bottom.bottom()), (low.left(), low.top()));
        let high = item(400.0, 40.0);
        let top = place_dropdown(BaySide::Top, high, MENU, room());
        assert_eq!((top.left(), top.top()), (high.left(), high.bottom()));
        for rect in [left, right, bottom, top] {
            assert_eq!(rect.size(), MENU);
        }
    }

    /// 상단바가 아닌 바의 위쪽 가까운 항목은 아래로 연다. 상단바는 위쪽 공간과 무관하게 아래다.
    #[test]
    fn an_item_near_the_top_opens_its_menu_below() {
        let near = item(400.0, 60.0);
        for side in [BaySide::Left, BaySide::Right, BaySide::Bottom] {
            let rect = place_dropdown(side, near, MENU, room());
            assert_eq!(rect.top(), near.bottom(), "{side:?}");
        }
    }

    /// 창 오른쪽 끝의 상단바 항목은 메뉴가 들어갈 때까지 왼쪽으로 밀린다. room보다 큰 메뉴는 room 크기로 줄고 room
    /// 밖으로 나가지 않는다.
    #[test]
    fn the_menu_stays_inside_the_room_and_shrinks_only_past_it() {
        let end = item(1240.0, 40.0);
        let rect = place_dropdown(BaySide::Top, end, MENU, room());
        assert_eq!(rect.right(), room().right());
        assert_eq!(rect.size(), MENU);
        let tall = egui::vec2(240.0, 2000.0);
        let rect = place_dropdown(BaySide::Left, item(0.0, 600.0), tall, room());
        assert_eq!(rect.height(), room().height());
        assert!(room().contains_rect(rect), "{rect:?}");
    }
}
