//! Tasty가 직접 그리는 메뉴의 본문. 도구 메뉴와 우클릭 메뉴가 크기 계산, 행, 스크롤, 활성 행, 포인터를 여기서
//! 함께 쓴다. 메뉴마다 다른 것은 폭 한계와 긴 라벨을 다루는 방식뿐이다([`MenuBody::tools`],
//! [`MenuBody::context`]). 어디에 열지와 고른 뒤의 처리는 메뉴를 연 쪽이 정한다.
//!
//! 키는 읽지 않는다. 팝업의 키를 가진 호스트가 판정한 누름([`MenuPress`])만 받는다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::menu_item::{MenuRow, menu_separator};
use crate::{TooltipPlacement, hover_tooltip_toward};

/// 행 아이콘을 그리는 함수. 위젯이 정한 자리와 색을 받는다.
pub type MenuIconPainter<'a> = Box<dyn Fn(&mut egui::Ui, egui::Rect, egui::Color32) + 'a>;

/// 메뉴의 한 줄.
pub enum MenuBodyItem<'a> {
    Row(MenuBodyRow<'a>),
    Separator,
}

/// 고를 수 있거나 비활성인 행.
pub struct MenuBodyRow<'a> {
    /// 목록이 바뀌어도 이 행을 다시 찾는 식별자. 없으면 목록에서의 자리가 식별자다.
    pub id: Option<egui::Id>,
    pub label: &'a str,
    /// 오른쪽 끝에 키캡으로 그릴 단축키. 비어 있으면 그리지 않는다.
    pub keys: Vec<&'a str>,
    pub icon: Option<MenuIconPainter<'a>>,
    pub enabled: bool,
    /// 행에 포인터를 올리면 보이는 설명. 비활성인 이유를 알린다.
    pub tooltip: Option<&'a str>,
}

impl<'a> MenuBodyItem<'a> {
    /// 아이콘·단축키·설명이 없는 행.
    pub fn row(label: &'a str, enabled: bool) -> Self {
        Self::Row(MenuBodyRow {
            id: None,
            label,
            keys: Vec::new(),
            icon: None,
            enabled,
            tooltip: None,
        })
    }

    fn enabled(&self) -> bool {
        matches!(self, Self::Row(row) if row.enabled)
    }
}

/// 호스트가 판정한 조작.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuStep {
    Next,
    Previous,
    Run,
}

/// 누름 하나. `repeat`는 키를 누르고 있어 되풀이된 누름이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuPress {
    pub step: MenuStep,
    pub repeat: bool,
}

/// 메뉴의 활성 행. 키와 포인터가 함께 옮기며 한 번에 한 행이다.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuMark {
    /// 활성 행의 식별자([`MenuBodyRow::id`]).
    row: Option<egui::Id>,
    /// 마지막으로 본 포인터 자리. 여기서 움직여야 행을 활성으로 만든다.
    pointer: Option<egui::Pos2>,
    /// 마지막으로 그린 본문 높이.
    height: Option<f32>,
}

impl MenuMark {
    /// 활성 행이 없는 새 메뉴. 지금 포인터 아래에서 열려도 포인터가 움직이기 전에는 행을 활성으로 만들지 않는다.
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            pointer: ctx.input(|i| i.pointer.latest_pos()),
            ..Self::default()
        }
    }

    /// 목록의 `row`번째 행이 활성인 상태로 시작한다. 식별자가 없는 행에만 쓴다.
    pub fn at(ctx: &egui::Context, row: usize) -> Self {
        Self {
            row: Some(place_id(row)),
            ..Self::new(ctx)
        }
    }
}

/// 식별자가 없는 행의 식별자. 목록에서의 자리다.
fn place_id(row: usize) -> egui::Id {
    egui::Id::new(row)
}

/// 항목 목록과 그 메뉴의 폭 한계·라벨 규칙.
pub struct MenuBody<'a> {
    items: &'a [MenuBodyItem<'a>],
    min_width: LogicalPx,
    max_width: LogicalPx,
    /// 폭을 넘는 라벨을 다음 줄로 넘긴다. 거짓이면 끝을 말줄임표로 줄인다.
    wrap: bool,
    /// 한 행이라도 아이콘이 있으면 모든 행에 아이콘 자리를 둬 라벨의 왼쪽 끝을 맞춘다.
    icon_slot: bool,
}

fn any_icon(items: &[MenuBodyItem<'_>]) -> bool {
    items
        .iter()
        .any(|item| matches!(item, MenuBodyItem::Row(row) if row.icon.is_some()))
}

impl<'a> MenuBody<'a> {
    /// 도구 메뉴. 긴 라벨은 끝을 줄인다.
    pub fn tools(th: &Theme, items: &'a [MenuBodyItem<'a>]) -> Self {
        Self {
            items,
            min_width: th.tools_menu_min_width(),
            max_width: th.tools_menu_max_width(),
            wrap: false,
            icon_slot: any_icon(items),
        }
    }

    /// 우클릭 메뉴. 긴 라벨은 줄을 바꾼다.
    pub fn context(th: &Theme, items: &'a [MenuBodyItem<'a>]) -> Self {
        Self {
            items,
            min_width: th.fallback_menu_min_width(),
            max_width: th.fallback_menu_max_width(),
            wrap: true,
            icon_slot: any_icon(items),
        }
    }

    /// `i`번째 줄의 식별자. 구분선이나 없는 줄이면 `None`이다.
    fn row_id(&self, i: usize) -> Option<egui::Id> {
        match self.items.get(i)? {
            MenuBodyItem::Row(row) => Some(row.id.unwrap_or_else(|| place_id(i))),
            MenuBodyItem::Separator => None,
        }
    }

    /// 활성 행의 번호. 그 식별자의 행이 이 목록에 없거나 고를 수 없으면 `None`이다.
    pub fn marked(&self, mark: &MenuMark) -> Option<usize> {
        let id = mark.row?;
        (0..self.items.len()).find(|&i| self.items[i].enabled() && self.row_id(i) == Some(id))
    }

    fn row<'r>(&self, row: &'r MenuBodyRow<'_>) -> MenuRow<'r> {
        MenuRow {
            id: None,
            label: row.label,
            keys: &row.keys,
            icon_slot: self.icon_slot,
            wrap: self.wrap,
        }
    }

    /// 폭 `width`에 쌓은 행과 구분선의 높이. 빈 목록은 한 행 높이다.
    fn rows_height(&self, ctx: &egui::Context, th: &Theme, width: f32) -> f32 {
        if self.items.is_empty() {
            return th.menu_item_height().value();
        }
        self.items
            .iter()
            .map(|item| match item {
                MenuBodyItem::Separator => 2.0 * th.spacing_xs.value(),
                MenuBodyItem::Row(row) => self.row(row).height(ctx, th, width),
            })
            .sum()
    }

    /// 테두리를 뺀 메뉴 크기. `room`은 테두리까지 포함한 메뉴가 쓸 수 있는 크기다. 폭은 가장 넓은 행에 맞추고 메뉴의
    /// 하한·상한과 `room`으로 제한한다. 높이가 `room`을 넘으면 거기서 자르고 스크롤바가 차지하는 폭을 더한다.
    pub fn size(&self, ctx: &egui::Context, th: &Theme, room: egui::Vec2) -> egui::Vec2 {
        let border = th.border_width.value() * 2.0;
        let ring = th.popup_content_margin().value() * 2.0;
        let widest = self
            .items
            .iter()
            .filter_map(|item| match item {
                MenuBodyItem::Row(row) => Some(self.row(row).natural_width(ctx, th)),
                MenuBodyItem::Separator => None,
            })
            .fold(0.0, f32::max);
        let outer = |extra: f32| {
            (widest + ring + border + extra)
                .clamp(self.min_width.value(), self.max_width.value())
                .min(room.x)
        };
        let natural = outer(0.0);
        let height = self.rows_height(ctx, th, natural - ring - border) + ring;
        let max_height = room.y - border;
        if height <= max_height {
            return egui::vec2((natural - border).max(1.0), height.max(1.0));
        }
        let bar = ctx.style().spacing.scroll.allocated_width();
        egui::vec2((outer(bar) - border).max(1.0), max_height.max(1.0))
    }

    /// 본문을 그리고 이번에 고른 행을 돌려준다. `ui`는 안쪽 여백을 뺀 본문 자리다. 행이 다 들어가지 않으면
    /// 세로로 스크롤한다.
    ///
    /// 활성 행이 하나도 보이지 않을 때 실행 누름은 그 행을 보여 주기만 한다. 되풀이된 실행 누름은 아무 일도 하지 않는다.
    pub fn show(
        &self,
        ui: &mut egui::Ui,
        th: &Theme,
        mark: &mut MenuMark,
        presses: &[MenuPress],
    ) -> Option<usize> {
        let input = self.apply(ui, mark, presses);
        // 스크롤이 생기거나 없어지는 패스에도 행의 위젯 id가 같도록 바깥 `ui`에서 정한다.
        let body = ui.id();
        // 디자인처럼 행 사이 간격 없이 쌓는다.
        ui.spacing_mut().item_spacing.y = 0.0;
        let fits = self.rows_height(ui.ctx(), th, ui.available_width())
            <= ui.available_height() + ROUNDING.value();
        if fits {
            return self.draw_rows(ui, th, body, mark, input);
        }
        egui::ScrollArea::vertical()
            .id_salt("menu_body_rows")
            .auto_shrink([false, false])
            .max_height(ui.available_height())
            // 행 누름과 다투지 않게 끌어서 스크롤은 끈다.
            .drag_to_scroll(false)
            .show(ui, |ui| self.draw_rows(ui, th, body, mark, input))
            .inner
    }

    /// 누름과 포인터를 활성 행에 반영한다.
    fn apply(&self, ui: &egui::Ui, mark: &mut MenuMark, presses: &[MenuPress]) -> Input {
        let before = self.marked(mark);
        let mut row = before;
        let mut stepped = false;
        let mut run = false;
        for press in presses {
            match press.step {
                MenuStep::Run if press.repeat || row.is_none() => {}
                MenuStep::Run => {
                    run = true;
                    break;
                }
                step => {
                    row = self.step(row, step == MenuStep::Next);
                    stepped = true;
                }
            }
        }
        mark.row = row.and_then(|i| self.row_id(i));
        // 키를 누른 패스의 포인터 자리는 다음 이동의 기준일 뿐이다. 스크롤로 행이 포인터 아래에 와도 활성이 되지 않는다.
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let moved = !stepped && !run && pointer.is_some() && pointer != mark.pointer;
        mark.pointer = pointer;
        let height = ui.available_height();
        let resized = mark.height.is_some_and(|before| before != height);
        mark.height = Some(height);
        Input {
            active: row,
            run,
            moved,
            reveal: row != before || resized,
        }
    }

    /// 다음이나 앞의 고를 수 있는 행. 끝에서 반대쪽 끝으로 돈다. 활성 행이 없으면 첫 행이나 끝 행이다.
    fn step(&self, from: Option<usize>, down: bool) -> Option<usize> {
        let n = self.items.len();
        let start = from.unwrap_or(if down { n.saturating_sub(1) } else { 0 });
        (1..=n)
            .map(|d| {
                if down {
                    (start + d) % n
                } else {
                    (start + n - d) % n
                }
            })
            .find(|&i| self.items[i].enabled())
    }

    fn draw_rows(
        &self,
        ui: &mut egui::Ui,
        th: &Theme,
        body: egui::Id,
        mark: &mut MenuMark,
        input: Input,
    ) -> Option<usize> {
        let mut chosen = None;
        let mut under_pointer = None;
        for (i, item) in self.items.iter().enumerate() {
            let MenuBodyItem::Row(row) = item else {
                menu_separator(ui, th);
                continue;
            };
            let active = input.active == Some(i);
            // 위젯도 식별자로 이어 간다. 누름과 뗌 사이에 행이 밀려도 누른 행만 클릭된다.
            let id = self.row_id(i).map(|id| body.with(id));
            let response = MenuRow {
                id,
                ..self.row(row)
            }
            .show(ui, th, row.icon.as_deref(), active, row.enabled);
            let visible = response.rect.intersect(ui.clip_rect()).is_positive();
            if active && input.run && visible {
                chosen = Some(i);
            } else if active && (input.reveal || input.run) {
                response.scroll_to_me(None);
            }
            if input.moved && row.enabled && visible && response.hovered() && !active {
                under_pointer = Some(i);
                response.scroll_to_me(None);
            }
            if let Some(text) = row.tooltip {
                hover_tooltip_toward(ui, th, &response, text, TooltipPlacement::Right);
            }
            if row.enabled && response.clicked_by(egui::PointerButton::Primary) {
                chosen = Some(i);
            }
        }
        if let Some(row) = under_pointer {
            mark.row = self.row_id(row);
            ui.ctx().request_repaint();
        }
        chosen
    }
}

/// 크기를 잰 값과 그릴 자리의 반올림 차이. 이만큼은 넘친 것으로 보지 않는다.
const ROUNDING: LogicalPx = LogicalPx(0.5);

/// 한 패스의 입력을 활성 행에 반영한 결과.
#[derive(Clone, Copy)]
struct Input {
    /// 활성 행의 번호.
    active: Option<usize>,
    run: bool,
    moved: bool,
    /// 활성 행 전체가 보이게 스크롤한다. 키가 활성 행을 옮겼거나 본문 높이가 바뀐 패스다.
    reveal: bool,
}

#[cfg(test)]
#[path = "menu_body_tests.rs"]
mod tests;
