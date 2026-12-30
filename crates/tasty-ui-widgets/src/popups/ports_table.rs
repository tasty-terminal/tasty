//! 포트 스캐너 표의 열 정의와 표 꾸밈. 본체 popup 과 갤러리 예제가 같은 정의로 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::controls::chip::TagVariant;
use crate::lists::table::{Table, TableAlign, TableColumn, TableColumnWidth};

/// 포트 표의 일곱 열. 별 열은 항상 맨 앞에 있으며 이 목록에 넣지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortsColumn {
    Port,
    Proto,
    Address,
    Process,
    Workspace,
    Tab,
    State,
}

impl PortsColumn {
    /// 왼쪽에서 오른쪽 순서.
    pub const ALL: [PortsColumn; 7] = [
        PortsColumn::Port,
        PortsColumn::Proto,
        PortsColumn::Address,
        PortsColumn::Process,
        PortsColumn::Workspace,
        PortsColumn::Tab,
        PortsColumn::State,
    ];

    /// 열이 줄어들 수 있는 하한. 고정 열은 이 폭을 그대로 쓴다. 열마다 이 표 전용 토큰이 있다.
    pub fn floor(self, theme: &Theme) -> LogicalPx {
        match self {
            PortsColumn::Port => theme.port_port_col_width(),
            PortsColumn::Proto => theme.port_proto_col_width(),
            PortsColumn::Address => theme.port_addr_col_min_width(),
            PortsColumn::Process => theme.port_process_col_min_width(),
            PortsColumn::Workspace => theme.port_workspace_col_width(),
            PortsColumn::Tab => theme.port_tab_col_width(),
            PortsColumn::State => theme.port_state_col_width(),
        }
    }

    /// 남는 폭을 받는 열인지. Process만 하한에서 늘어나며 남는 폭을 모두 받는다. Address는
    /// 하한에 고정된다.
    pub fn flex(self) -> bool {
        matches!(self, PortsColumn::Process)
    }

    /// 공용 Table 열 폭. 가변 열은 하한을 `Flex` 최소 폭으로, 고정 열은 하한을 `Exact` 폭으로 둔다.
    pub fn width(self, theme: &Theme) -> TableColumnWidth {
        if self.flex() {
            TableColumnWidth::Flex {
                min_width: self.floor(theme),
            }
        } else {
            TableColumnWidth::Exact(self.floor(theme))
        }
    }

    /// 셀 가로 정렬. Port만 오른쪽 정렬이다.
    pub fn align(self) -> TableAlign {
        match self {
            PortsColumn::Port => TableAlign::Right,
            _ => TableAlign::Left,
        }
    }
}

/// 말줄임 Label 의 응답. 잘렸을 때 egui 가 스스로 붙이는 전체 글자 tooltip 은 붙이지 않았다. 그 tooltip 을 같은
/// 레이어 팝업이 열린 동안 숨길지는 호출부가 정하므로, 호출부가 [`ElidedLabel::on_elided`] 로 붙인다.
pub struct ElidedLabel {
    pub response: egui::Response,
    /// 잘렸으면 전체 글자.
    pub full: Option<String>,
}

impl ElidedLabel {
    /// 잘렸을 때만 `attach(응답, 전체 글자)` 를 부른다. 판정이 필요 없으면 `egui::Response::on_hover_text` 를 넘긴다.
    pub fn on_elided<R>(self, attach: impl FnOnce(egui::Response, String) -> R) -> Option<R> {
        self.full.map(|full| attach(self.response, full))
    }
}

/// `egui::Label::new(text).truncate()` 와 같게 놓고 그리되, 잘렸을 때 egui 가 붙이는 전체 글자 tooltip 은 붙이지
/// 않는다(egui 0.31 Label 에는 이 tooltip 을 끄는 설정이 없다). 그리기는 egui `Label::ui` 의 비대화형 경로와 같다.
fn truncated_label(ui: &mut egui::Ui, text: egui::RichText) -> ElidedLabel {
    // egui 0.31 `Label::ui` 가 초점·강조 때 긋는 밑줄 굵기 그대로다. 새로 정한 값이 아니다.
    const EGUI_LABEL_UNDERLINE: f32 = 1.0;
    let (pos, galley, response) = egui::Label::new(text).truncate().layout_in_ui(ui);
    let info = || egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text());
    response.widget_info(info);
    let full = galley.elided.then(|| galley.text().to_owned());
    if ui.is_rect_visible(response.rect) {
        let color = ui.style().visuals.text_color();
        let underline = if response.has_focus() || response.highlighted() {
            egui::Stroke::new(EGUI_LABEL_UNDERLINE, color)
        } else {
            egui::Stroke::NONE
        };
        if ui.style().interaction.selectable_labels {
            egui::text_selection::LabelSelectionState::label_text_selection(
                ui, &response, pos, galley, color, underline,
            );
        } else {
            let shape = egui::epaint::TextShape::new(pos, galley, color).with_underline(underline);
            ui.painter().add(shape);
        }
    }
    ElidedLabel { response, full }
}

/// 맨 앞 별 열의 폭.
pub fn ports_star_column_width(theme: &Theme) -> TableColumnWidth {
    TableColumnWidth::Exact(theme.port_star_col_width())
}

/// 포트 표의 공용 Table. 행 선택, 가로 스크롤, 헤더 배경과 헤더 왼쪽 여백을 정해 둔다.
/// 열의 하한 합이 표 폭보다 크면 열을 줄이거나 숨기지 않고 본문을 가로로 스크롤한다.
pub fn ports_table<'a, K>(columns: Vec<TableColumn<'a, K>>, theme: &Theme) -> Table<'a, K> {
    Table::new(columns)
        .selectable(true)
        .horizontal_scroll(true)
        .header_fill(theme.bg_sidebar().to_egui())
        .header_pad_x(theme.table_cell_padding_x())
}

/// Process 셀: 프로세스 이름과 PID Tag. 이름과 Tag 사이는 `spacing_sm` 이다. 셀이 좁으면 이름만
/// 말줄임하고 Tag 는 그대로 보인다. 이름 라벨([`ElidedLabel`])과, PID 가 있으면 Tag 의 응답을 돌려준다.
pub fn ports_process_cell(
    ui: &mut egui::Ui,
    theme: &Theme,
    name: &str,
    pid: Option<&str>,
) -> (ElidedLabel, Option<egui::Response>) {
    ui.horizontal(|ui| {
        let gap = theme.spacing_sm.value();
        ui.spacing_mut().item_spacing.x = gap;
        let tag_reserve = pid.map_or(0.0, |p| crate::tag_mono_width(ui, theme, p) + gap);
        let name_max = (ui.available_width() - tag_reserve).max(0.0);
        let name_fg = crate::table_cell_ink(ui, theme, theme.text_primary());
        let name = egui::RichText::new(name)
            .color(name_fg)
            .size(theme.font_size_body.value());
        let name = ui
            .scope(|ui| {
                ui.set_max_width(name_max);
                truncated_label(ui, name)
            })
            .inner;
        let tag = pid.map(|p| crate::tag_mono(ui, theme, p, TagVariant::Default, false));
        (name, tag)
    })
    .inner
}

#[cfg(test)]
mod elided_label_tests {
    use super::*;

    const LONG: &str = "a process name long enough to be cut in a narrow cell";

    /// 폭 `width` 칸에 프로세스 이름 칸을 그리고, 이름 칸 위에 포인터를 둔 뒤 전체 글자 tooltip 이 그려지는지
    /// 본다. `attach` 면 잘린 이름에 호출부가 `on_hover_text` 를 붙인다(갤러리 꼴). 돌려주는 값은
    /// (잘렸을 때의 전체 글자, tooltip 이 그려졌는가).
    fn hover_cell(name: &str, width: f32, attach: bool) -> (Option<String>, bool) {
        let theme = Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, 1.0);
        let ctx = tasty_egui_theme::new_context();
        let mut time = 0.0;
        // 한 프레임을 그리고 (이름 글자 도형 수, 이름 칸 영역, 잘렸을 때의 전체 글자)를 돌려준다.
        let mut frame = |events: Vec<egui::Event>| {
            time += 0.02;
            let input = egui::RawInput {
                events,
                time: Some(time),
                ..Default::default()
            };
            let mut cell = (egui::Rect::NOTHING, None);
            let mut out = ctx.run_pass(input, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        ui.allocate_ui(egui::vec2(width, 40.0), |ui| {
                            let (label, _) = ports_process_cell(ui, &theme, name, Some("42"));
                            cell = (label.response.rect, label.full.clone());
                            if attach {
                                label.on_elided(egui::Response::on_hover_text);
                            }
                        });
                    })
                });
            });
            out.textures_delta.clear();
            let texts = out
                .shapes
                .iter()
                .filter(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == name))
                .count();
            (texts, cell.0, cell.1)
        };
        frame(Vec::new());
        let (before, rect, full) = frame(Vec::new());
        // egui 는 짧은 간격의 위치 기록으로 포인터 이동 시각을 정하므로 두 걸음으로 옮긴다.
        frame(vec![egui::Event::PointerMoved(
            rect.center() + egui::vec2(3.0, 0.0),
        )]);
        frame(vec![egui::Event::PointerMoved(rect.center())]);
        let shown = (0..75).any(|_| frame(Vec::new()).0 > before);
        (full, shown)
    }

    #[test]
    fn a_cut_name_reports_its_full_text_and_draws_no_tooltip_of_its_own() {
        let (full, shown) = hover_cell(LONG, 120.0, false);
        assert_eq!(
            full.as_deref(),
            Some(LONG),
            "좁은 칸에서 이름이 잘렸다고 알리지 않는다"
        );
        assert!(
            !shown,
            "위젯이 잘린 이름에 egui 의 전체 글자 tooltip 을 스스로 그렸다"
        );
    }

    #[test]
    fn the_caller_attaching_the_full_text_shows_it_on_hover() {
        assert_eq!(
            hover_cell(LONG, 120.0, true),
            (Some(LONG.to_owned()), true),
            "호출부가 붙인 전체 글자 tooltip 이 hover 에 보이지 않는다"
        );
        // 대조: 잘리지 않은 이름은 전체 글자가 없고 tooltip 도 없다.
        assert_eq!(hover_cell("node", 480.0, true), (None, false));
    }
}
