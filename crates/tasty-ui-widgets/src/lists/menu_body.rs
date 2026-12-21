//! Tasty가 직접 그리는 메뉴의 본문. 도구 메뉴와 우클릭 메뉴가 크기 계산, 행, 스크롤, 활성 행, 포인터를 여기서
//! 함께 쓴다. 메뉴마다 다른 것은 폭 한계와 긴 라벨을 다루는 방식뿐이다([`MenuBody::tools`],
//! [`MenuBody::context`]). 어디에 열지와 고른 뒤의 처리는 메뉴를 연 쪽이 정한다.
//!
//! 행은 하위 메뉴를 가질 수 있다. 하위 상자의 자리·그리기·포인터와 키도 여기서 처리하고, 깊이 제한은 없다.
//!
//! 키는 읽지 않는다. 팝업의 키를 가진 호스트가 판정한 누름([`MenuPress`])만 받는다.

mod mark;
mod submenu;

pub use mark::MenuMark;
pub use submenu::{MenuRoom, paint_menu_box};

use mark::DrawnBox;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::lists::menu_item::{MenuRow, menu_separator};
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
    /// 하위 메뉴의 항목. 있으면 이 행은 하위 메뉴를 열기만 하고 선택되지 않는다. 비어 있으면 비활성으로 그린다.
    pub submenu: Option<Vec<MenuBodyItem<'a>>>,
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
            submenu: None,
        })
    }

    /// `items`를 하위 메뉴로 여는 행.
    pub fn parent(label: &'a str, items: Vec<Self>) -> Self {
        match Self::row(label, true) {
            Self::Row(row) => Self::Row(MenuBodyRow {
                submenu: Some(items),
                ..row
            }),
            Self::Separator => Self::Separator,
        }
    }

    /// 활성으로 만들 수 있는지. 하위 항목이 없는 부모는 그럴 수 없다.
    fn enabled(&self) -> bool {
        matches!(self, Self::Row(row)
            if row.enabled && row.submenu.as_ref().is_none_or(|items| !items.is_empty()))
    }

    /// 이 행이 여는 하위 메뉴의 항목. 열 수 없으면 `None`이다.
    fn opens(&self) -> Option<&[Self]> {
        match self {
            Self::Row(row) if self.enabled() => row.submenu.as_deref(),
            _ => None,
        }
    }
}

/// 호스트가 판정한 조작.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuStep {
    Next,
    Previous,
    /// 활성 행을 실행한다. 부모면 하위 메뉴를 열고 들어간다.
    Run,
    /// 활성 행이 부모면 하위 메뉴를 열고 들어간다.
    Into,
    /// 부모로 돌아가며 하위 메뉴를 접는다.
    Back,
    /// 가장 안쪽 하위 메뉴 하나를 접고 그 부모를 활성으로 둔다.
    Fold,
}

/// 누름 하나. `repeat`는 키를 누르고 있어 되풀이된 누름이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuPress {
    pub step: MenuStep,
    pub repeat: bool,
}

/// 식별자가 없는 행의 식별자. 목록에서의 자리다.
fn place_id(row: usize) -> egui::Id {
    egui::Id::unique(row)
}

/// 항목 목록과 그 메뉴의 폭 한계·라벨 규칙. 하위 메뉴도 같은 한계와 규칙을 쓴다.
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

    /// 활성 행까지 단계마다의 줄 번호. 활성 행이 없으면 비어 있다.
    pub fn marked(&self, mark: &MenuMark) -> Vec<usize> {
        self.settle(&mut mark.clone())
    }

    /// 식별자가 `id`인 고를 수 있는 행의 번호.
    fn find(&self, id: egui::Id) -> Option<usize> {
        (0..self.items.len()).find(|&i| self.items[i].enabled() && self.row_id(i) == Some(id))
    }

    /// 부모 행 `at`이 여는 목록. `at`이 비어 있으면 이 목록이다. 열 수 없는 행이 끼면 `None`이다.
    fn list(&self, at: &[usize]) -> Option<Self> {
        let mut items = self.items;
        for &row in at {
            items = items.get(row)?.opens()?;
        }
        Some(Self {
            items,
            icon_slot: any_icon(items),
            ..*self
        })
    }

    fn row<'r>(&self, row: &'r MenuBodyRow<'_>) -> MenuRow<'r> {
        MenuRow {
            id: None,
            label: row.label,
            keys: &row.keys,
            icon_slot: self.icon_slot,
            wrap: self.wrap,
            submenu: row.submenu.is_some(),
            open: false,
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
        let bar = ctx.global_style().spacing.scroll.allocated_width();
        egui::vec2((outer(bar) - border).max(1.0), max_height.max(1.0))
    }

    /// 본문과 열린 하위 메뉴를 그리고 이번에 고른 행을 단계마다의 줄 번호로 돌려준다. `ui`는 안쪽 여백을 뺀 본문 자리다.
    /// 행이 다 들어가지 않으면 상자마다 세로로 스크롤한다. 하위 상자는 자기 레이어에 그리고 `room` 안에 놓는다.
    ///
    /// 활성 행이 하나도 보이지 않을 때 실행 누름은 그 행을 보여 주기만 한다. 되풀이된 실행 누름은 아무 일도 하지 않는다.
    pub fn show(
        &self,
        ui: &mut egui::Ui,
        th: &Theme,
        room: MenuRoom,
        mark: &mut MenuMark,
        presses: &[MenuPress],
    ) -> Option<Vec<usize>> {
        let ctx = ui.ctx().clone();
        self.settle(mark);
        let was = mark.path.clone();
        let keyed = self.press(mark, presses);
        let before = std::mem::take(&mut mark.drawn);
        let at = self.settle(mark);

        let (ring, border) = (th.popup_content_margin().value(), th.border_width.value());
        let root = ui.scope_id();
        let mut outer = ui.max_rect().expand(ring + border);
        let mut row_top = outer.top();
        let mut layer = ui.layer_id();
        let mut chosen = None;
        let mut drawn = Vec::with_capacity(mark.open + 1);
        for level in 0..=mark.open {
            let Some(list) = self.list(&at[..level]) else {
                break;
            };
            let parent = mark.path[..level].to_vec();
            let kept = mark.path.get(level).copied();
            let last = before.get(level).filter(|last| last.parent == parent);
            let marked = level + 1 == at.len();
            let look = Look {
                kept: at.get(level).copied(),
                marked,
                run: marked && keyed.run,
                // 키가 옮겼거나, 지난번에 그린 뒤 활성 행이나 본문 높이가 바뀌었다.
                reveal: keyed.reveal && marked
                    || was.get(level) != mark.path.get(level)
                    || last.map_or(level > 0, |last| last.kept != kept || last.marked != marked),
                moved: last
                    .is_some_and(|last| last.kept == kept && last.row != at.get(level).copied()),
                offset: last.map_or(0.0, |last| last.offset),
                height: last.map(|last| last.height),
                // 다시 연 하위 상자는 맨 위부터 보인다.
                from_top: level > 0 && last.is_none(),
            };
            let body = parent.iter().fold(root, |id, row| id.with(row));
            let out = if level == 0 {
                list.draw_box(ui, th, body, look)
            } else {
                let size = list.size(&ctx, th, room.rect.size()) + egui::Vec2::splat(border * 2.0);
                let pos = submenu::place(outer, row_top, size, room.rect, ring, border);
                outer = egui::Rect::from_min_size(pos, size);
                let (own, out) = submenu::show(
                    &ctx,
                    th,
                    body.with("submenu"),
                    layer,
                    outer,
                    room.clip,
                    |ui| list.draw_box(ui, th, body, look),
                );
                layer = own;
                out
            };
            if out.ran {
                chosen = Some(at.clone());
            }
            row_top = out.kept_top.unwrap_or(outer.top());
            drawn.push(DrawnBox {
                parent,
                layer,
                rect: outer,
                height: out.height,
                kept,
                row: look.kept,
                marked,
                offset: out.offset,
                scrolled: out.scrolled,
                hidden: out.hidden,
                hovered: out.hovered,
                under: out.under,
                clicked: out.clicked,
            });
        }
        // 누른 상자의 레이어를 egui가 맨 위로 올린다. 하위 상자가 부모 위에 남게 다시 쌓는다.
        if ctx.input(|i| i.pointer.any_pressed()) {
            for drawn in &drawn[1..] {
                ctx.move_to_top(drawn.layer);
            }
        }
        mark.drawn = drawn;
        let (path, open) = (mark.path.clone(), mark.open);
        let clicked = self.point(&ctx, mark, keyed.used);
        if (&mark.path, mark.open) != (&path, open) {
            ctx.request_repaint();
        }
        clicked.or(chosen)
    }

    /// 상자 하나의 행을 그린다. 행이 다 들어가지 않으면 스크롤한다.
    fn draw_box(&self, ui: &mut egui::Ui, th: &Theme, body: egui::Id, look: Look) -> DrawnRows {
        // 디자인처럼 행 사이 간격 없이 쌓는다.
        ui.spacing_mut().item_spacing.y = 0.0;
        let height = ui.available_height();
        let look = Look {
            reveal: look.reveal || look.height.is_some_and(|before| before != height),
            ..look
        };
        let fits =
            self.rows_height(ui.ctx(), th, ui.available_width()) <= height + ROUNDING.value();
        let rows = if fits {
            self.draw_rows(ui, th, body, look)
        } else {
            let mut area = egui::ScrollArea::vertical()
                .id_salt("menu_body_rows")
                .auto_shrink([false, false])
                .max_height(height)
                // 행 누름과 다투지 않게 끌어서 스크롤은 끈다.
                .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL);
            let mut start = look.offset;
            if look.from_top {
                start = 0.0;
                area = area.vertical_scroll_offset(start);
            } else if let Some(row) = look.kept.filter(|_| look.moved) {
                let bar = ui.spacing().scroll.allocated_width();
                let width = ui.available_width() - bar;
                let span = self.row_span(ui.ctx(), th, width, row);
                start = scroll_to(span, start, height);
                area = area.vertical_scroll_offset(start);
            }
            // 스크롤 자리는 자기 위의 휠만 쓰고, 쓴 휠을 입력에서 지운다.
            let wheel = |ui: &egui::Ui| ui.input(|i| i.smooth_scroll_delta);
            let before = wheel(ui);
            let out = area.show(ui, |ui| self.draw_rows(ui, th, body, look));
            let offset = out.state.unclamped_offset().y;
            // egui는 포인터가 스크롤바를 누르고 있거나 뗀 패스에 자리를 다시 정한다. 끌기가 되기 전에도 그렇다.
            let bar = ui.ctx().read_response(out.id.with(VERTICAL));
            let on_bar = bar.is_some_and(|bar| bar.interact_pointer_pos().is_some());
            DrawnRows {
                offset,
                scrolled: wheel(ui) != before || on_bar && (offset - start).abs() > RECOMPUTED,
                ..out.inner
            }
        };
        DrawnRows { height, ..rows }
    }

    /// 폭 `width`에 쌓은 행 가운데 `row`번째 줄의 위와 아래.
    fn row_span(&self, ctx: &egui::Context, th: &Theme, width: f32, row: usize) -> egui::Rangef {
        let height = |count: usize| {
            let items = &self.items[..count];
            if items.is_empty() {
                return 0.0;
            }
            Self { items, ..*self }.rows_height(ctx, th, width)
        };
        egui::Rangef::new(height(row), height(row + 1))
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

    fn draw_rows(&self, ui: &mut egui::Ui, th: &Theme, body: egui::Id, look: Look) -> DrawnRows {
        let mut out = DrawnRows::default();
        let pointer = ui.input(|i| i.pointer.latest_pos());
        for (i, item) in self.items.iter().enumerate() {
            let MenuBodyItem::Row(row) = item else {
                menu_separator(ui, th);
                continue;
            };
            let kept = look.kept == Some(i);
            let active = kept && look.marked;
            let enabled = item.enabled();
            let row_id = self.row_id(i);
            let response = MenuRow {
                // 위젯도 식별자로 이어 간다. 누름과 뗌 사이에 행이 밀려도 누른 행만 클릭된다.
                id: row_id.map(|id| body.with(id)),
                open: kept && !look.marked,
                ..self.row(row)
            }
            .show(ui, th, row.icon.as_deref(), active, enabled);
            let seen = response.rect.intersect(ui.clip_rect());
            let visible = seen.is_positive();
            if !visible {
                out.hidden.extend(row_id);
            }
            if kept {
                out.kept_top = Some(response.rect.top());
            }
            if active && look.run && visible {
                out.ran = true;
            } else if kept && (look.reveal || look.run) {
                response.scroll_to_me(None);
            }
            if visible && pointer.is_some_and(|p| seen.contains(p)) {
                out.under = Some(i);
            }
            if visible && response.hovered() {
                out.hovered = Some(i);
            }
            if let Some(text) = row.tooltip {
                hover_tooltip_toward(ui, th, &response, text, TooltipPlacement::Right);
            }
            if enabled && response.clicked_by(egui::PointerButton::Primary) {
                out.clicked = Some(i);
            }
        }
        out
    }
}

/// 스크롤바를 누르고만 있어도 egui가 포인터 자리에서 스크롤을 다시 계산하며 생기는 실수 오차. 이만큼은 옮긴 것으로 보지
/// 않는다. 화면의 한 픽셀보다 훨씬 작다.
const RECOMPUTED: f32 = 0.01;

/// egui가 세로 스크롤바의 위젯 식별자에 쓰는 축 번호.
const VERTICAL: usize = 1;

/// 높이 `view`인 자리가 `offset`만큼 스크롤돼 있을 때 `span`이 온전히 보이는 가장 가까운 스크롤.
fn scroll_to(span: egui::Rangef, offset: f32, view: f32) -> f32 {
    offset.max(span.max - view).min(span.min)
}

/// 크기를 잰 값과 그릴 자리의 반올림 차이. 이만큼은 넘친 것으로 보지 않는다.
const ROUNDING: LogicalPx = LogicalPx(0.5);

/// 상자 하나를 그릴 모습.
#[derive(Clone, Copy)]
struct Look {
    /// 이 상자의 활성 행이나 열린 부모의 번호.
    kept: Option<usize>,
    /// `kept`가 활성 행이다. 거짓이면 열린 부모다.
    marked: bool,
    /// 활성 행을 실행한다. 보이지 않으면 보여 주기만 한다.
    run: bool,
    /// `kept` 전체가 보이게 스크롤한다.
    reveal: bool,
    /// 목록이 바뀌어 `kept`의 번호가 달라졌다. 하위 상자가 부모 행에 붙도록 이 패스부터 보인다.
    moved: bool,
    /// 마지막으로 그린 스크롤.
    offset: f32,
    /// 마지막으로 그린 높이.
    height: Option<f32>,
    from_top: bool,
}

/// 상자 하나를 그린 결과.
#[derive(Default)]
struct DrawnRows {
    height: f32,
    offset: f32,
    /// 사용자가 휠이나 스크롤바로 이 목록을 스크롤했다. 목록이 바뀌어 자동으로 옮긴 것은 세지 않는다.
    scrolled: bool,
    /// `kept` 행의 위쪽.
    kept_top: Option<f32>,
    /// 활성 행을 실행했다.
    ran: bool,
    hidden: Vec<egui::Id>,
    hovered: Option<usize>,
    under: Option<usize>,
    clicked: Option<usize>,
}

#[cfg(test)]
#[path = "tests/menu_body_submenu_tests.rs"]
mod submenu_tests;
#[cfg(test)]
#[path = "tests/menu_body_tests.rs"]
mod tests;
