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

/// 위젯 목록에 더하는 입력: 위젯마다의 길이와 도구 모음 항목. 본체는 [`StackInput::DEFAULT`]를 쓴다.
pub(super) struct StackInput<'s> {
    /// 위젯 목록과 같은 순서의 길이(세로 논리 px). `None`이면 위젯이 제 길이를 쓴다.
    pub(super) lengths: &'s [Option<f32>],
    /// 도구 모음 위젯의 항목. `None`이면 기본 세 항목이다.
    pub(super) toolbar: Option<&'s [crate::ToolbarItemSpec<'s>]>,
}

impl StackInput<'_> {
    pub(super) const DEFAULT: StackInput<'static> = StackInput {
        lengths: &[],
        toolbar: None,
    };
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

    /// 위젯이 축 방향으로 차지하는 길이. 고정 길이는 Theme 토큰과 `ui`의 간격·글꼴에서 계산한다.
    pub(super) fn length(
        self,
        ui: &egui::Ui,
        props: &SidebarFullProps<'_>,
        input: &StackInput<'_>,
    ) -> StackLength {
        match self {
            Self::Header => StackLength::Fixed(header::length(ui, props.theme)),
            Self::Workspaces => StackLength::Fill(1.0),
            Self::Notifications => StackLength::Fixed(notifications::length(props.theme)),
            Self::Toolbar => StackLength::Fixed(match input.toolbar {
                Some(items) => toolbar::spec_length(props.theme, items),
                None => toolbar::length(props.theme, &toolbar::DEFAULT_ITEMS),
            }),
        }
    }

    /// 받은 자리 밖으로 그리지 않게 자를지. 워크스페이스 목록은 안쪽 스크롤 영역이 자른다.
    const fn clips_to_slot(self) -> bool {
        !matches!(self, Self::Workspaces)
    }

    fn draw(
        self,
        ui: &mut egui::Ui,
        props: &SidebarFullProps<'_>,
        input: &StackInput<'_>,
        sink: &mut DrawSink,
    ) {
        match self {
            Self::Header => header::draw(ui, props, sink),
            Self::Workspaces => workspaces::draw(
                ui,
                props,
                &mut sink.actions,
                &mut sink.resize_priority_hovered,
                &mut sink.tooltips,
            ),
            Self::Notifications => notifications::draw(ui, props, sink),
            Self::Toolbar => match input.toolbar {
                Some(items) => toolbar::draw_specs(ui, props, items, sink),
                None => toolbar::draw(
                    ui,
                    props,
                    &toolbar::DEFAULT_ITEMS,
                    &mut sink.actions,
                    &mut sink.resize_priority_hovered,
                ),
            },
        }
    }
}

/// `side` 변의 Bay에 위젯 목록을 세로로 그린다. `ui`의 남은 영역이 Bay다.
///
/// 고정 길이의 합이 Bay보다 길면 Bay 전체를 스크롤한다. 넘치지 않으면 스크롤 영역을 만들지 않는다. 스크롤 영역을
/// 만들었는지 돌려준다.
/// `input.lengths`가 길이를 준 위젯은 그 길이를 고정으로 차지한다(워크스페이스 목록도 채우기 대신 그 길이).
pub(super) fn draw_stack(
    ui: &mut egui::Ui,
    side: BaySide,
    props: &SidebarFullProps<'_>,
    input: &StackInput<'_>,
    sink: &mut DrawSink,
) -> bool {
    let (stack, lengths): (Vec<BayWidget>, Vec<StackLength>) = props
        .widgets
        .iter()
        .enumerate()
        .filter(|(_, kind)| kind.allows(side))
        .map(|(i, kind)| {
            let length = match input.lengths.get(i).copied().flatten() {
                Some(length) => StackLength::Fixed(LogicalPx(length)),
                None => kind.length(ui, props, input),
            };
            (*kind, length)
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
        let slots = stack.iter().zip(&solved.spans);
        let fixed_first = slots
            .clone()
            .filter(|(kind, _)| kind.clips_to_slot())
            .chain(slots.filter(|(kind, _)| !kind.clips_to_slot()));
        for (kind, span) in fixed_first {
            let slot = egui::Rect::from_min_size(
                egui::pos2(origin.x, origin.y + span.offset.value()),
                egui::vec2(bay.width(), span.length.value()),
            );
            let slot = egui::emath::GuiRounding::round_ui(slot);
            if *kind == BayWidget::Workspaces {
                crate::SidebarAnchor::Workspaces.record(ui, props.scope, slot);
            }
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(kind.id())
                    .max_rect(slot)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            if kind.clips_to_slot() {
                child.set_clip_rect(slot.intersect(ui.clip_rect()));
            }
            kind.draw(&mut child, props, input, sink);
        }
    };

    if solved.overflows {
        egui::ScrollArea::vertical()
            .id_salt("sidebar_bay_scroll")
            .auto_shrink([false, false])
            // egui 기본값은 Bay가 낮아도 뷰포트를 64pt로 잡는다. Bay의 실제 높이를 쓴다.
            .min_scrolled_height(0.0)
            // 카드 드래그와 다투지 않게 끌어서 스크롤은 끈다.
            .drag_to_scroll(false)
            .show(ui, |ui| {
                let origin = ui.max_rect().min;
                draw_at(ui, origin);
            });
    } else {
        draw_at(ui, bay.min);
    }
    solved.overflows
}
