//! 펼친 사이드바를 이루는 위젯과 그 등록부.
//!
//! 사이드바는 위젯의 세로 목록이다. 위젯마다 길이가 주어지고(`BayWidget::length`), 목록 계산
//! (`tasty_bay_layout::solve_stack`)이 낸 자리에 위젯이 그린다. 위젯은 받은 `Ui` 안에만 그리고
//! 사용자 동작을 돌려준다.

pub(super) mod header;
pub(super) mod notifications;
pub(super) mod toolbar;
pub(super) mod workspaces;

#[cfg(test)]
mod tests;

use super::view::{DrawSink, SidebarFullProps};
use tasty_bay_layout::{BaySide, StackLength, solve_stack};
use tasty_type_geometry::length::LogicalPx;

const ALL_SIDES: &[BaySide] = &[BaySide::Left, BaySide::Right, BaySide::Top, BaySide::Bottom];
const LEFT_AND_RIGHT: &[BaySide] = &[BaySide::Left, BaySide::Right];

/// 사이드바에 놓는 내장 위젯의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BayWidget {
    /// 워드마크와 접기 버튼 한 줄. 지금 화면이 둘을 같은 줄에 두어 한 위젯으로 묶었다.
    Header,
    Workspaces,
    Notifications,
    Toolbar,
}

/// 사이드바 위젯 한 건의 입력(정본 키트 `Widget`): 종류, 길이, 도구 모음이면 그 항목·번호·열린 Tools. 그리기·동작·
/// 앵커가 같은 인스턴스를 가리키도록 위젯마다 묶어 넘긴다.
#[derive(Clone, Copy)]
pub struct SidebarWidgetSpec<'a> {
    pub kind: BayWidget,
    /// 세로 길이(논리 px, UI 배율을 곱한 값) 또는 채우기. `None`이면 위젯이 제 내용 길이를 쓴다. 길이를 받은 위젯은
    /// 그 길이를 차지하고 내용이 더 길면 위젯 끝에서 잘린다.
    pub length: Option<StackLength>,
    /// 도구 모음 위젯의 항목(위에서부터). `None`이면 기본 세 항목이다. 빈 목록은 빈 위젯이다.
    pub items: Option<&'a [crate::ToolbarItemSpec<'a>]>,
    /// 도구 모음 번호. 같은 사이드바의 도구 모음 둘을 위젯 정체(자식 id)로 가른다.
    pub n: Option<i32>,
    /// 이 위젯의 Tools 항목이 연 메뉴가 열려 있는지. 열린 동안 그 항목을 누름 바탕으로 그린다.
    pub tools_open: bool,
}

impl SidebarWidgetSpec<'_> {
    /// 길이·항목 없이 종류만 준 위젯(제 내용 길이, 기본 항목).
    pub const fn of(kind: BayWidget) -> Self {
        Self {
            kind,
            length: None,
            items: None,
            n: None,
            tools_open: false,
        }
    }

    /// 위젯 정체를 salt로 넣은 자식 UI 설정. 한 번만 놓는 위젯은 종류 id 그대로(지금 id 값 유지), 번호가 있는 도구
    /// 모음은 번호를 더한다.
    fn child_builder(&self) -> egui::UiBuilder {
        match self.n {
            Some(n) if self.kind == BayWidget::Toolbar => {
                egui::UiBuilder::new().id_salt((self.kind.id(), n))
            }
            _ => egui::UiBuilder::new().id_salt(self.kind.id()),
        }
    }
}

/// 위젯이 목록에서 선 자리: 목록 위치, 바 이름(앵커 키), 머리 행 접기 버튼을 그릴지.
#[derive(Clone, Copy)]
pub(super) struct WidgetPlace {
    pub(super) index: usize,
    pub(super) bar: &'static str,
    pub(super) header_collapse: bool,
}

impl WidgetPlace {
    /// 시험용: 왼쪽 사이드바 첫 자리, 머리 행 접기 버튼 있음.
    #[cfg(test)]
    pub(super) const LONE: Self = Self {
        index: 0,
        bar: "left",
        header_collapse: true,
    };
}

/// 사이드바 변의 바 이름. 위젯 앵커 키에 쓴다(본체 상·하 바 이름과 같은 꼴).
pub fn sidebar_bar_name(side: BaySide) -> &'static str {
    match side {
        BaySide::Left => "left",
        BaySide::Right => "right",
        BaySide::Top => "top",
        BaySide::Bottom => "bottom",
    }
}

/// 메인 창 사이드바(사이드바가 선 좌·우 변의 Bay)의 기본 위젯 목록. 위에서 아래 순서다. 본체는 상·하 바에 놓인
/// 한 번만 놓는 위젯을 이 목록에서 뺀 목록을 넘긴다.
pub const DEFAULT_STACK: [BayWidget; 4] = [
    BayWidget::Header,
    BayWidget::Workspaces,
    BayWidget::Notifications,
    BayWidget::Toolbar,
];

impl BayWidget {
    /// 등록부의 id. 내장 위젯은 `tasty.` 이름공간을 쓴다.
    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Header => "tasty.header",
            Self::Workspaces => "tasty.workspaces",
            Self::Notifications => "tasty.notifications",
            Self::Toolbar => "tasty.toolbar",
        }
    }

    /// 이 위젯을 놓을 수 있는 변. 워크스페이스 목록은 세로로만 그린다.
    pub(super) const fn allowed_sides(self) -> &'static [BaySide] {
        match self {
            Self::Workspaces => LEFT_AND_RIGHT,
            Self::Header | Self::Notifications | Self::Toolbar => ALL_SIDES,
        }
    }

    pub(super) fn allows(self, side: BaySide) -> bool {
        self.allowed_sides().contains(&side)
    }

    /// 위젯이 축 방향으로 차지하는 제 내용 길이. 고정 길이는 Theme 토큰과 `ui`의 간격·글꼴에서 계산한다.
    pub(super) fn length(
        self,
        ui: &egui::Ui,
        props: &SidebarFullProps<'_>,
        spec: &SidebarWidgetSpec<'_>,
    ) -> StackLength {
        match self {
            Self::Header => StackLength::Fixed(header::length(ui, props.theme)),
            Self::Workspaces => StackLength::Fill(1.0),
            Self::Notifications => StackLength::Fixed(notifications::length(props.theme)),
            Self::Toolbar => StackLength::Fixed(match spec.items {
                Some(items) => toolbar::spec_length(props.theme, items),
                None => toolbar::length(props.theme, &toolbar::DEFAULT_ITEMS),
            }),
        }
    }

    /// 사이드바 목록의 `position`번째(0부터)에 선 이 위젯 위 끝에 위젯 사이 선을 그을지. 첫 위젯 앞에는 긋지 않고,
    /// 워크스페이스 목록은 제 머리(heading과 그 아래 선, 또는 첫 카테고리 머리의 위 테두리)로 시작하므로 긋지 않는다.
    /// 마지막 위젯 뒤에도 긋지 않는다(정본 `bay.jsx` 위젯 사이 선 규칙, tasty-page 6a46b01ddd).
    pub(super) const fn split_above(self, position: usize) -> bool {
        position > 0 && !matches!(self, Self::Workspaces)
    }

    /// 받은 자리 밖으로 그리지 않게 자를지. 워크스페이스 목록은 안쪽 스크롤 영역이 자른다.
    const fn clips_to_slot(self) -> bool {
        !matches!(self, Self::Workspaces)
    }

    pub(super) fn draw(
        self,
        ui: &mut egui::Ui,
        props: &SidebarFullProps<'_>,
        spec: &SidebarWidgetSpec<'_>,
        place: WidgetPlace,
        sink: &mut DrawSink,
    ) {
        match self {
            Self::Header => header::draw(ui, props, place.header_collapse, sink),
            Self::Workspaces => workspaces::draw(
                ui,
                props,
                &mut sink.actions,
                &mut sink.resize_priority_hovered,
                &mut sink.tooltips,
            ),
            Self::Notifications => notifications::draw(ui, props, sink),
            Self::Toolbar => match spec.items {
                Some(items) => toolbar::draw_specs(ui, props, items, spec.tools_open, place, sink),
                None => toolbar::draw(
                    ui,
                    props,
                    &toolbar::DEFAULT_ITEMS,
                    spec.tools_open,
                    place,
                    &mut sink.actions,
                    &mut sink.resize_priority_hovered,
                ),
            },
        }
    }
}

/// 사이드바 위젯 사이 선: 위젯 자리 위 끝의 1px(`border-width`, `separator`, 바 전폭, 들임 없음). 선은 그리기만
/// 하고 포인터를 받지 않는다.
pub fn paint_split(ui: &egui::Ui, th: &tasty_type_appearance::theme::Theme, slot: egui::Rect) {
    ui.painter().hline(
        slot.x_range(),
        slot.top(),
        egui::Stroke::new(
            th.border_width.value(),
            th.separator.to_egui_premultiplied(),
        ),
    );
}

/// `side` 변의 Bay에 위젯 목록(`specs`)을 세로로 그린다. `ui`의 남은 영역이 Bay다.
///
/// 고정 길이의 합이 Bay보다 길면 Bay 전체를 스크롤한다. 넘치지 않으면 스크롤 영역을 만들지 않는다. 스크롤 영역을
/// 만들었는지 돌려준다. 길이를 준 위젯은 그 길이를 차지한다(워크스페이스 목록도 채우기 대신 그 길이).
/// `header_collapse`가 거짓이면 머리 행은 접기 버튼 없이 로고만 그린다.
pub(super) fn draw_stack(
    ui: &mut egui::Ui,
    side: BaySide,
    props: &SidebarFullProps<'_>,
    specs: &[SidebarWidgetSpec<'_>],
    header_collapse: bool,
    sink: &mut DrawSink,
) -> bool {
    let bar = sidebar_bar_name(side);
    let (stack, lengths): (Vec<(usize, &SidebarWidgetSpec<'_>)>, Vec<StackLength>) = specs
        .iter()
        .enumerate()
        .filter(|(_, spec)| spec.kind.allows(side))
        .map(|(i, spec)| {
            let length = spec
                .length
                .unwrap_or_else(|| spec.kind.length(ui, props, spec));
            ((i, spec), length)
        })
        .unzip();
    let bay = ui.available_rect_before_wrap();
    let solved = solve_stack(LogicalPx(bay.height()), &lengths);

    let mut draw_at = |ui: &mut egui::Ui, origin: egui::Pos2| {
        let content =
            egui::Rect::from_min_size(origin, egui::vec2(bay.width(), solved.content.value()));
        ui.advance_cursor_after_rect(content);
        // 자리는 목록 순서로 정하고, 그리기는 고정 위젯 다음에 워크스페이스 목록 순서다. 목록의
        // 스크롤 영역은 클립을 위아래로 조금 넓히므로 경계에서 겹칠 때의 우선순위를 그대로 둔다.
        let slots = stack.iter().enumerate().zip(&solved.spans);
        let fixed_first = slots
            .clone()
            .filter(|((_, (_, spec)), _)| spec.kind.clips_to_slot())
            .chain(slots.filter(|((_, (_, spec)), _)| !spec.kind.clips_to_slot()));
        for ((position, (index, spec)), span) in fixed_first {
            let kind = spec.kind;
            let slot = egui::Rect::from_min_size(
                egui::pos2(origin.x, origin.y + span.offset.value()),
                egui::vec2(bay.width(), span.length.value()),
            );
            let slot = egui::emath::GuiRounding::round_ui(slot);
            if kind == BayWidget::Workspaces {
                crate::SidebarAnchor::Workspaces.record(ui, props.scope, slot);
                sink.workspaces = Some(slot);
            }
            let mut child = ui.new_child(
                spec.child_builder()
                    .max_rect(slot)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            if kind.clips_to_slot() {
                child.set_clip_rect(slot.intersect(ui.clip_rect()));
            }
            let place = WidgetPlace {
                index: *index,
                bar,
                header_collapse,
            };
            kind.draw(&mut child, props, spec, place, sink);
            if kind.split_above(position) {
                paint_split(ui, props.theme, slot);
            }
        }
    };

    if solved.overflows {
        let output = egui::ScrollArea::vertical()
            .id_salt("sidebar_bay_scroll")
            .auto_shrink([false, false])
            // egui 기본값은 Bay가 낮아도 뷰포트를 64pt로 잡는다. Bay의 실제 높이를 쓴다.
            .min_scrolled_height(0.0)
            // 카드 드래그와 다투지 않게 끌어서 스크롤은 끈다.
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .show(ui, |ui| {
                let origin = ui.max_rect().min;
                draw_at(ui, origin);
            });
        // 스크롤 트랙(egui 세로 스크롤바, 상호작용 id는 스크롤 영역 id의 축 1)은 창 가장자리에 붙을 수 있다. 가로 바의
        // 트랙처럼 hover·끌기를 위젯 우선권으로 남겨 창이 리사이즈 누름을 양보한다.
        let track = ui.ctx().read_response(output.id.with(1_usize));
        sink.resize_priority_hovered |= track.is_some_and(|r| r.hovered() || r.dragged());
    } else {
        draw_at(ui, bay.min);
    }
    solved.overflows
}
