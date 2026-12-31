//! workflow 헤더·실행 상태·빈 상태 안내. 캔버스 위 버튼·미니맵은 공통 그래프 뷰가 그린다.
//! 폭이 좁으면 헤더를 두 줄로 나누고 러너 상태는 남긴다.

use tasty_model::WorkflowDirection;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    ControlSize, GRAPH_NARROW_HEADER as NARROW_DETAIL_SHEET, GraphChromeAction, GraphChromeLabels,
    GraphView, IconButton, IconButtonVariant, draw_zoom_cluster, graph_zoom_cluster_size, hspace,
    margin_sym,
};

use super::model::{RunnerBadgeData, WorkflowData, WorkflowGraphData};
use crate::adapters::ui::chrome::icons;
use crate::i18n::{t, t_count, t_fmt, t_fmt2};

/// 헤더·크롬에서 나온 조작.
pub enum ChromeAction {
    SelectWorkflow(String),
    ToggleDirection,
    Fit,
    /// 줌 단계 변경. 앵커는 **캔버스 중심**이어야 하므로 여기서 적용하지 않고
    /// 캔버스 크기를 아는 호출자에게 넘긴다.
    Zoom(f32),
    /// 폴링 주기를 기다리지 않고 지금 다시 읽는다.
    Refresh,
}

impl From<GraphChromeAction> for ChromeAction {
    fn from(action: GraphChromeAction) -> Self {
        match action {
            GraphChromeAction::ToggleDirection => ChromeAction::ToggleDirection,
            GraphChromeAction::Fit => ChromeAction::Fit,
            GraphChromeAction::Zoom(steps) => ChromeAction::Zoom(steps),
        }
    }
}

/// 캔버스 버튼 툴팁과 LOD 칩 문구.
pub fn graph_chrome_labels() -> GraphChromeLabels<'static> {
    GraphChromeLabels {
        zoom_in: t("workflow.zoom.in"),
        zoom_out: t("workflow.zoom.out"),
        fit: t("workflow.zoom.fit"),
        direction: t("workflow.zoom.direction"),
        direction_fixed: false,
        lod_compact: t("workflow.lod.compact"),
        lod_block: t("workflow.lod.block"),
    }
}

/// workflow 방향을 공통 그래프 뷰의 방향으로.
pub fn orientation_of(direction: WorkflowDirection) -> tasty_dag_layout::Orientation {
    match direction {
        WorkflowDirection::LeftRight => tasty_dag_layout::Orientation::LeftRight,
        WorkflowDirection::TopDown => tasty_dag_layout::Orientation::TopDown,
    }
}

/// 좁으면 workflow 이름·진행률과 러너 상태·새로고침을 두 줄로 나눈다.
pub fn draw_header(
    ui: &mut egui::Ui,
    theme: &Theme,
    data: &WorkflowData,
    surface_width: f32,
) -> Option<ChromeAction> {
    let mut action = None;
    let stacked = surface_width < NARROW_DETAIL_SHEET.value();
    let row_h = theme.workflow_chrome_height().value();

    // 헤더는 사이드바 계열 토큰을 사용한다. 줌 버튼 토큰과 현재 값이 같아도 역할은 다르다.
    egui::Frame::NONE
        .fill(theme.bg_sidebar().to_egui())
        .inner_margin(margin_sym(theme.spacing_sm, theme.spacing_xs))
        .show(ui, |ui| {
            ui.set_height(if stacked { row_h * 2.0 } else { row_h });
            if stacked {
                ui.vertical(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| identity_group(ui, theme, data, &mut action),
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), row_h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            // 좁은 헤더에서는 잘린 명령이 보이지 않도록 재개 안내를 숨긴다.
                            runner_badge(ui, theme, &data.runner);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if refresh_button(ui, theme) {
                                        action = Some(ChromeAction::Refresh);
                                    }
                                },
                            );
                        },
                    );
                });
            } else {
                // 오른쪽 묶음을 먼저 놓고 이름은 남은 폭에 넣는다. 긴 이름이 러너 상태를 덮지 않는다.
                let row = ui.available_rect_before_wrap();
                let mut right = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(row)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                // 오른쪽부터 배치하므로 읽는 순서의 역순으로 넣는다.
                for item in header_right_paint_order() {
                    match item {
                        HeaderRightItem::Refresh => {
                            if refresh_button(&mut right, theme) {
                                action = Some(ChromeAction::Refresh);
                            }
                        }
                        HeaderRightItem::ResumeHint => resume_hint(&mut right, theme, &data.runner),
                        HeaderRightItem::Pill => runner_badge(&mut right, theme, &data.runner),
                    }
                }
                let name_right =
                    (right.min_rect().left() - theme.spacing_sm.value()).max(row.left());
                let mut left = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(row.with_max_x(name_right))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                identity_group(&mut left, theme, data, &mut action);
                // 러너 상태가 줄보다 높으면 헤더도 그만큼 높다.
                ui.advance_cursor_after_rect(row.union(right.min_rect()).union(left.min_rect()));
            }
        });

    // separator는 이미 알파가 곱해진 색이므로 premultiplied로 읽는다.
    let (sep, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), theme.border_width.value()),
        egui::Sense::hover(),
    );
    ui.painter().hline(
        sep.x_range(),
        sep.center().y,
        egui::Stroke::new(
            theme.border_width.value(),
            theme.separator.to_egui_premultiplied(),
        ),
    );
    action
}

/// 헤더 좌측 그룹 — 어떤 workflow 를, 얼마나.
fn identity_group(
    ui: &mut egui::Ui,
    theme: &Theme,
    data: &WorkflowData,
    action: &mut Option<ChromeAction>,
) {
    ui.add(icons::GIT_TREE.image(
        theme.icon_glyph_size_sm.value(),
        theme.workflow_chrome_fg().to_egui(),
    ));
    hspace(ui, theme.spacing_xs);
    let count = data.current.as_ref().map(|graph| {
        ui.painter().layout_no_wrap(
            graph.run.header_count(),
            tasty_ui_widgets::label_font(theme.font_size_caption.value()),
            theme.workflow_header_count_fg().to_egui(),
        )
    });
    // 이름은 진행률이 쓸 폭을 남기고 줄인다. 전체 이름은 펼친 목록에 있다.
    let reserved = count.as_ref().map_or(0.0, |galley| {
        galley.size().x + theme.spacing_sm.value() + ui.spacing().item_spacing.x * 2.0
    });
    let name_width = (ui.available_width() - reserved).max(0.0);
    let picked = ui
        .scope(|ui| {
            ui.set_max_width(name_width);
            workflow_picker(ui, theme, data)
        })
        .inner;
    if let Some(picked) = picked {
        *action = Some(ChromeAction::SelectWorkflow(picked));
    }
    if let Some(count) = count {
        hspace(ui, theme.spacing_sm);
        ui.label(count);
    }
}

/// 폴링을 기다리지 않고 지금 다시 읽는다. 눌렸으면 `true`.
fn refresh_button(ui: &mut egui::Ui, theme: &Theme) -> bool {
    IconButton::new()
        .variant(IconButtonVariant::Ghost)
        .size(ControlSize::Sm)
        .show(ui, theme, &|ui, rect, c| {
            icons::REFRESH.image(rect.height(), c).paint_at(ui, rect)
        })
        .on_hover_text(t("workflow.header.refresh"))
        .clicked()
}

/// workflow 선택 드롭다운. 목록이 하나뿐이면 그냥 이름만 보인다.
fn workflow_picker(ui: &mut egui::Ui, theme: &Theme, data: &WorkflowData) -> Option<String> {
    let current_name = data
        .current
        .as_ref()
        .map(|g| g.name.clone())
        .unwrap_or_else(|| t("workflow.header.no_workflow").to_string());

    if data.workflows.len() <= 1 {
        ui.add(
            egui::Label::new(
                egui::RichText::new(current_name)
                    .size(theme.font_size_body.value())
                    .color(theme.workflow_chrome_fg().to_egui()),
            )
            .truncate(),
        );
        return None;
    }

    let mut picked = None;
    tasty_egui_theme::with_popover_frame(ui, theme, |ui| {
        egui::ComboBox::from_id_salt("workflow_picker")
            .selected_text(current_name)
            .truncate()
            .show_ui(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for entry in &data.workflows {
                    let selected = data.current.as_ref().is_some_and(|g| g.id == entry.id);
                    let label = t_count(
                        "workflow.header.entry",
                        entry.task_count as u64,
                        &[&entry.name, &entry.task_count.to_string()],
                    );
                    let text = format!("{} {}", entry.rollup.glyph(), label);
                    if tasty_ui_widgets::menu_option(ui, theme, &text, selected).clicked() {
                        picked = Some(entry.id.clone());
                    }
                }
            })
    });
    picked
}

fn runner_text(runner: &RunnerBadgeData) -> String {
    if runner.crashed {
        t_fmt("workflow.runner.crashed", &runner.ready.to_string())
    } else if runner.is_stalled() {
        t_fmt("workflow.runner.stalled", &runner.ready.to_string())
    } else if !runner.running {
        t("workflow.runner.idle").to_string()
    } else if runner.waiting_count == 0 {
        t_fmt2(
            "workflow.runner.running",
            &runner.running_count.to_string(),
            &runner.ready.to_string(),
        )
    } else {
        crate::i18n::t_args(
            "workflow.runner.split",
            &[
                &runner.running_count.to_string(),
                &runner.waiting_count.to_string(),
                &runner.ready.to_string(),
            ],
        )
    }
}

fn runner_width(ui: &egui::Ui, theme: &Theme, runner: &RunnerBadgeData) -> f32 {
    let text = ui.painter().layout_no_wrap(
        runner_text(runner),
        tasty_ui_widgets::label_font(theme.font_size_caption.value()),
        egui::Color32::PLACEHOLDER,
    );
    text.size().x
        + theme.status_dot_size().value()
        + theme.workflow_runner_gap().value()
        + 2. * (theme.workflow_runner_padding_x().value() + theme.border_width.value())
}

pub fn wrap_backbar(ui: &egui::Ui, theme: &Theme, runner: &RunnerBadgeData) -> bool {
    runner_width(ui, theme, runner)
        + theme.spacing_sm.value()
        + graph_zoom_cluster_size(theme, true).x
        > ui.available_width() - theme.workflow_row_name_min_width().value()
}

/// 점과 문구로 러너 상태를 함께 표시한다. 재개 안내는 별도로 그린다.
fn runner_badge(ui: &mut egui::Ui, theme: &Theme, runner: &RunnerBadgeData) {
    draw_badge(ui, theme, runner, false);
}

fn draw_badge(ui: &mut egui::Ui, theme: &Theme, runner: &RunnerBadgeData, compact: bool) {
    let stalled = runner.is_stalled();
    let text = runner_text(runner);
    let (bg, border, fg, dot) = if runner.crashed {
        (
            theme.workflow_runner_crashed_bg(),
            theme.workflow_runner_crashed_border(),
            theme.workflow_runner_crashed_fg(),
            theme.status_dot_danger(),
        )
    } else if stalled {
        (
            theme.workflow_runner_stalled_bg(),
            theme.workflow_runner_stalled_border(),
            theme.workflow_runner_stalled_fg(),
            theme.status_dot_warning(),
        )
    } else if runner.running {
        (
            theme.workflow_runner_bg(),
            theme.workflow_runner_border(),
            theme.workflow_runner_fg(),
            theme.status_dot_success(),
        )
    } else {
        (
            theme.workflow_runner_bg(),
            theme.workflow_runner_border(),
            theme.workflow_runner_idle_fg(),
            theme.status_dot_idle(),
        )
    };

    let resp = egui::Frame::NONE
        .fill(bg.to_egui())
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            border.to_egui(),
        ))
        .corner_radius(theme.workflow_runner_radius().value())
        .inner_margin(margin_sym(
            theme.workflow_runner_padding_x(),
            if compact {
                tasty_type_geometry::length::LogicalPx(0.)
            } else {
                theme.spacing_xs
            },
        ))
        .show(ui, |ui| {
            // 필요한 폭만 확보해 헤더를 밀지 않는다.
            let font = tasty_ui_widgets::label_font(theme.font_size_caption.value());
            let d = theme.status_dot_size().value();
            let gap = theme.workflow_runner_gap().value();
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, fg.to_egui());
            if compact {
                job.wrap = egui::text::TextWrapping::truncate_at_width(
                    (ui.available_width() - d - gap).max(0.),
                );
            }
            let galley = ui.painter().layout_job(job);
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(
                    d + gap + galley.size().x,
                    theme.workflow_runner_height().value().max(galley.size().y),
                ),
                egui::Sense::hover(),
            );
            ui.painter().circle_filled(
                egui::pos2(rect.min.x + d / 2.0, rect.center().y),
                d / 2.0,
                dot.to_egui(),
            );
            ui.painter().galley(
                egui::pos2(
                    rect.min.x + d + gap,
                    rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                fg.to_egui(),
            );
        })
        .response;

    if runner.crashed || stalled {
        resp.on_hover_text(resume_hint_text());
    }
}

/// 헤더 오른쪽 묶음의 조각들.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HeaderRightItem {
    /// 러너 알약.
    Pill,
    /// 재개 힌트 캡션.
    ResumeHint,
    /// 새로고침 버튼.
    Refresh,
}

/// 헤더 오른쪽 묶음을 **화면에서 읽히는 순서**(왼→오른)로. 오른쪽부터 채우는 줄에
/// 넣을 때는 [`header_right_paint_order`] 가 이것을 뒤집는다.
const HEADER_RIGHT_READING_ORDER: [HeaderRightItem; 3] = [
    HeaderRightItem::Pill,
    HeaderRightItem::ResumeHint,
    HeaderRightItem::Refresh,
];

/// 툴팁과 화면이 공유하는 재개 안내 순서와 고정폭 글꼴 여부.
const RESUME_HINT_PARTS: [(&str, bool); 2] = [
    ("workflow.runner.resume_hint_lead", false),
    ("workflow.runner.resume_hint_command", true),
];

/// 오른쪽부터 배치할 때 쓰는 역순.
fn header_right_paint_order() -> impl Iterator<Item = HeaderRightItem> {
    HEADER_RIGHT_READING_ORDER.into_iter().rev()
}

/// 같은 뒤집기의 재개 힌트 판.
fn resume_hint_paint_order() -> impl Iterator<Item = &'static (&'static str, bool)> {
    RESUME_HINT_PARTS.iter().rev()
}

/// 호버 툴팁에 싣는 재개 힌트 한 줄 — **읽는 순서 그대로** 이어 붙인다.
fn resume_hint_text() -> String {
    RESUME_HINT_PARTS
        .iter()
        .map(|(key, _)| t(key).to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// 좁은 헤더가 아니면 배지 옆에 재개 명령을 표시한다.
fn resume_hint(ui: &mut egui::Ui, theme: &Theme, runner: &RunnerBadgeData) {
    if !runner.crashed && !runner.is_stalled() {
        return;
    }
    let caption = |ui: &mut egui::Ui, text: String, mono: bool| {
        let mut rich = egui::RichText::new(text)
            .size(theme.font_size_caption.value())
            .color(theme.text_muted().to_egui());
        if mono {
            rich = rich.monospace();
        }
        ui.label(rich);
    };
    for (key, mono) in resume_hint_paint_order() {
        caption(ui, t(key).to_string(), *mono);
    }
    hspace(ui, theme.spacing_sm);
}

/// 팝업 back bar의 줌·러너 표시. 제목이 대상을 나타내고 주기적으로 조회하므로
/// workflow 선택기·새로고침 버튼은 중복으로 두지 않는다.
pub fn draw_detail_backbar_actions(
    ui: &mut egui::Ui,
    theme: &Theme,
    data: &WorkflowData,
    view: &GraphView,
    direction: WorkflowDirection,
    wrap: bool,
) -> Option<ChromeAction> {
    let cluster = graph_zoom_cluster_size(theme, true);
    let zoom = |ui: &mut egui::Ui| {
        let (rect, _) = ui.allocate_exact_size(cluster, egui::Sense::hover());
        draw_zoom_cluster(
            ui,
            theme,
            rect,
            view,
            orientation_of(direction),
            &graph_chrome_labels(),
        )
        .map(ChromeAction::from)
    };
    if !wrap {
        draw_badge(ui, theme, &data.runner, true);
        return zoom(ui);
    }
    let max_width = ui.available_width() - theme.workflow_row_name_min_width().value();
    let width = runner_width(ui, theme, &data.runner)
        .min(max_width)
        .max(cluster.x);
    let height = cluster.y
        + theme.spacing_xs.value()
        + theme.workflow_runner_height().value()
        + 2. * theme.border_width.value();
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::top_down(egui::Align::Max),
        |ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            let action = zoom(ui);
            draw_badge(ui, theme, &data.runner, true);
            action
        },
    )
    .inner
}

/// workflow가 없거나 지정한 workflow가 사라진 경우를 구분해 가운데 안내한다.
pub fn draw_empty(
    ui: &mut egui::Ui,
    theme: &Theme,
    canvas_bg: egui::Color32,
    data: &WorkflowData,
    workflow_id: Option<&str>,
) {
    let (icon, title, hint) = if data.target_missing {
        (
            icons::SEARCH,
            t_fmt("workflow.empty.missing", workflow_id.unwrap_or("")),
            t("workflow.empty.missing_hint").to_string(),
        )
    } else {
        (
            icons::GIT_TREE,
            t("workflow.empty.none").to_string(),
            t("workflow.empty.none_hint").to_string(),
        )
    };
    egui::Frame::NONE.fill(canvas_bg).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        let view = tasty_ui_widgets::WorkflowEmptyView {
            icon,
            title: &title,
            hint: &hint,
        };
        tasty_ui_widgets::paint_workflow_empty(ui, theme, ui.max_rect(), &view);
    });
}

/// 그래프 데이터가 비어 있는지(노드 0 개).
pub fn is_empty(graph: Option<&WorkflowGraphData>) -> bool {
    graph.is_none_or(|g| g.nodes.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::model::{WorkflowListEntry, WorkflowStatus, fixtures};
    use super::*;

    #[test]
    fn the_header_right_group_is_painted_in_reverse_reading_order() {
        let painted: Vec<HeaderRightItem> = header_right_paint_order().collect();
        assert_eq!(
            painted,
            [
                HeaderRightItem::Refresh,
                HeaderRightItem::ResumeHint,
                HeaderRightItem::Pill,
            ],
            "오른쪽부터 배치하므로 새로고침을 먼저 추가해야 상태 표시 오른쪽에 놓인다"
        );
    }

    /// 긴 이름은 줄이고, 이름·진행률·러너 상태가 이 순서로 겹치지 않는다. 짧은 이름은 줄이지 않는다.
    #[test]
    fn a_long_name_leaves_room_for_the_count_and_the_runner() {
        crate::i18n::init("en");
        let theme = tasty_themes::mocha_fallback();
        let long = "a-very-long-workflow-name-".repeat(8);
        for (name, entries, elided) in [
            (long.as_str(), 1, true),
            (long.as_str(), 2, true),
            ("short", 1, false),
            ("short", 2, false),
        ] {
            let mut data = fixtures::chain("wf", &[("a", WorkflowStatus::Succeeded)]);
            data.current.as_mut().expect("graph").name = name.to_owned();
            let entry = WorkflowListEntry {
                id: "wf".to_owned(),
                name: name.to_owned(),
                rollup: WorkflowStatus::Succeeded,
                task_count: 1,
            };
            data.workflows = vec![entry; entries];
            data.runner.running = true;
            let count = data.current.as_ref().expect("graph").run.header_count();

            let ctx = tasty_egui_theme::new_context();
            let size = egui::vec2(1068.0, 200.0);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut output = ctx.run_pass(raw, |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root_ui, |ui| {
                            draw_header(ui, &theme, &data, size.x);
                        });
                });
            });
            output.textures_delta.clear();
            let text = |wanted: &dyn Fn(&str) -> bool| {
                output
                    .shapes
                    .iter()
                    .find_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(t) if wanted(t.galley.text()) => {
                            Some((t.visual_bounding_rect(), t.galley.elided))
                        }
                        _ => None,
                    })
                    .expect("header text")
            };
            let (name_rect, name_elided) = text(&|s| s == name);
            let (count_rect, _) = text(&|s| s == count);
            let (runner_rect, _) = text(&|s| s.starts_with("Runner"));
            assert_eq!(name_elided, elided, "{name} with {entries} entries");
            assert!(
                name_rect.right() < count_rect.left(),
                "{name_rect} {count_rect}"
            );
            assert!(
                count_rect.right() < runner_rect.left(),
                "{count_rect} {runner_rect}"
            );
            assert!(runner_rect.right() < size.x);
        }
    }

    /// 재개 힌트 캡션도 같은 줄에 놓이므로 같은 뒤집기를 받는다.
    #[test]
    fn the_resume_hint_captions_are_painted_in_reverse_reading_order() {
        let painted: Vec<&str> = resume_hint_paint_order().map(|(key, _)| *key).collect();
        assert_eq!(
            painted,
            [
                "workflow.runner.resume_hint_command",
                "workflow.runner.resume_hint_lead",
            ],
            "명령을 먼저 추가해야 오른쪽부터 그린 결과가 안내문·명령 순서가 된다"
        );
    }

    /// 실제 그리기 순서가 읽는 순서의 역순인지 확인한다.
    #[test]
    fn both_paint_orders_are_exact_reverses_of_their_rosters() {
        let mut painted: Vec<HeaderRightItem> = header_right_paint_order().collect();
        painted.reverse();
        assert_eq!(painted, HEADER_RIGHT_READING_ORDER.to_vec());

        let mut hint: Vec<&str> = resume_hint_paint_order().map(|(key, _)| *key).collect();
        hint.reverse();
        let reading: Vec<&str> = RESUME_HINT_PARTS.iter().map(|(key, _)| *key).collect();
        assert_eq!(hint, reading);
    }

    /// 툴팁은 화면 배치와 달리 읽는 순서대로 이어 붙인다.
    #[test]
    fn the_tooltip_reads_forwards_while_the_line_paints_backwards() {
        // 다른 시험의 전역 번역 초기화와 경쟁하지 않도록 툴팁 문구를 만들기 전에 초기화한다.
        crate::i18n::init("en");
        let reading: Vec<&str> = RESUME_HINT_PARTS.iter().map(|(key, _)| *key).collect();
        let painted: Vec<&str> = resume_hint_paint_order().map(|(key, _)| *key).collect();
        assert_ne!(
            reading, painted,
            "화면 배치 순서는 툴팁 읽기 순서와 반대여야 한다"
        );

        let text = resume_hint_text();
        let lead = t(RESUME_HINT_PARTS[0].0).to_string();
        let command = t(RESUME_HINT_PARTS[1].0).to_string();
        let at_lead = text.find(&lead).expect("툴팁에 안내문이 없다");
        let at_command = text.find(&command).expect("툴팁에 명령이 없다");
        assert!(
            at_lead < at_command,
            "툴팁이 화면과 다른 순서로 읽힌다: {text}"
        );
    }

    /// 명령만 등폭이다 — 셸에 그대로 붙여 넣는 문자열이라 인자 경계가 눈에 잡혀야 한다.
    #[test]
    fn only_the_command_part_is_monospaced() {
        let mono: Vec<&str> = RESUME_HINT_PARTS
            .iter()
            .filter(|(_, mono)| *mono)
            .map(|(key, _)| *key)
            .collect();
        assert_eq!(mono, ["workflow.runner.resume_hint_command"]);
    }
}
