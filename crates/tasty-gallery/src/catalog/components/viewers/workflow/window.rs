//! workflow 목록과 상세를 번갈아 보여주는 팝업 예제.
//! 그래프 단계는 탭과 같은 상세 패널을 사용한다.

use tasty_dag_layout::Orientation;
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{
    Button, ButtonVariant, IconButton, Input, MultiSelectLabels, checkbox, hspace, margin_sym,
    multi_select,
};

use super::rows::Entry;
use super::{canvas, rows, runner};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 시안 확정 크기 — `--tasty-workflow-popup-width` / `-height`.
fn popup_size(theme: &Theme) -> egui::Vec2 {
    egui::vec2(
        theme.workflow_popup_width().value(),
        theme.workflow_popup_height().value(),
    )
}

/// 창 껍데기 — 보더 + 타이틀바. 내용 rect 를 돌려준다.
fn chrome(ui: &mut egui::Ui, theme: &Theme, rect: egui::Rect, title: &str) -> egui::Rect {
    let radius = theme.corner_radius.value();
    // 본체와 같은 중앙 팝업이므로 modal 그림자를 배경보다 먼저 그린다.
    ui.painter()
        .add(theme.shadow_modal().to_egui().as_shape(rect, radius));
    ui.painter()
        .rect_filled(rect, radius, theme.bg_panel().to_egui());
    ui.painter().rect_stroke(
        rect,
        radius,
        egui::Stroke::new(theme.border_width.value(), theme.border_strong().to_egui()),
        egui::StrokeKind::Inside,
    );

    let bar_h = theme.item_height_interactive.value();
    let bar = egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), bar_h));
    ui.painter()
        .rect_filled(bar, 0.0, theme.bg_sidebar().to_egui());
    ui.painter().hline(
        bar.x_range(),
        bar.max.y,
        egui::Stroke::new(
            theme.border_width.value(),
            theme.separator.to_egui_premultiplied(),
        ),
    );

    let pad = theme.spacing_md.value();
    let gap = theme.spacing_sm.value();
    let icon = theme.icon_glyph_size_sm.value();
    icons::GIT_TREE
        .image(icon, theme.text_muted().to_egui())
        .paint_at(
            ui,
            egui::Rect::from_center_size(
                egui::pos2(bar.min.x + pad + icon / 2.0, bar.center().y),
                egui::vec2(icon, icon),
            ),
        );
    ui.painter().text(
        egui::pos2(bar.min.x + pad + icon + gap, bar.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(theme.font_size_body.value()),
        theme.text_primary().to_egui(),
    );
    let close_w = theme.item_height_tab.value();
    let mut close = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_size(
                egui::pos2(bar.max.x - theme.spacing_sm.value() - close_w, bar.min.y),
                egui::vec2(close_w, bar_h),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    IconButton::new().show(&mut close, theme, &|ui, rect, c| {
        icons::CLOSE.image(rect.height(), c).paint_at(ui, rect);
    });

    egui::Rect::from_min_max(egui::pos2(rect.min.x, bar.max.y), rect.max)
}

/// 목록 뷰 — 검색+상태 · 토글 · 안내(있을 때) · 목록 · 푸터.
fn list_view(
    ui: &mut egui::Ui,
    theme: &Theme,
    body: egui::Rect,
    entries: &[Entry],
    notices: &[String],
    salt: &str,
) {
    // 이미 premultiply된 구분선 색에 알파를 다시 곱하지 않는다.
    let sep = egui::Stroke::new(
        theme.border_width.value(),
        theme.separator.to_egui_premultiplied(),
    );
    let row_h = theme.item_height_interactive.value();
    let filter_h = row_h + theme.spacing_sm.value() * 2.0;
    let toggle_h = theme.checkbox_size().value() + theme.spacing_xs.value() * 2.0;
    let footer_h = theme.item_height_interactive.value() + theme.spacing_sm.value() * 2.0;

    let mut query = ui
        .data(|d| d.get_temp::<String>(ui.make_persistent_id((salt, "query"))))
        .unwrap_or_default();
    let filter = egui::Rect::from_min_size(body.min, egui::vec2(body.width(), filter_h));
    let mut fu = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(filter)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    egui::Frame::NONE
        .inner_margin(margin_sym(theme.spacing_md, theme.spacing_sm))
        .show(&mut fu, |ui| {
            // 본체 workflow_list처럼 띠 안의 간격은 hspace로만 둔다. 물려받은 item_spacing이 더해지면
            // 선택 상자가 오른쪽 여백 밖으로 밀린다.
            ui.spacing_mut().item_spacing.x = 0.0;
            let filter_w = theme.field_width_md.value();
            let search_w = (filter.width()
                - theme.spacing_md.value() * 2.0
                - filter_w
                - theme.spacing_sm.value())
            .max(0.0);

            Input::new()
                .icon(&|ui, rect, color| {
                    icons::SEARCH.image(rect.height(), color).paint_at(ui, rect);
                })
                .placeholder("Filter workflows…")
                .width(search_w)
                .show(ui, theme, &mut query);
            hspace(ui, theme.spacing_sm);
            // 본체 popup 과 같은 위젯·같은 어휘 — rollup 8 종(알 수 없음 없음).
            let mut picked = [false; super::ROLLUP_ORDER.len()];
            let labels: Vec<&str> = super::ROLLUP_ORDER.iter().map(|s| s.label()).collect();
            let summary = MultiSelectLabels {
                none: "Any status",
                some: crate::i18n::t("workflow_list.status_some"),
                some_one: crate::i18n::t_count_template("workflow_list.status_some", 1),
                all: "All statuses",
            };
            multi_select(
                ui,
                theme,
                salt,
                &mut picked,
                &labels,
                None,
                &summary,
                // 본체 workflow 목록과 같이 일괄 토글 없음.
                None,
                filter_w,
                true,
            );
        });
    ui.painter().hline(body.x_range(), filter.max.y, sep);

    let toggle = egui::Rect::from_min_size(
        egui::pos2(body.min.x, filter.max.y),
        egui::vec2(body.width(), toggle_h),
    );
    let mut tu = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(toggle)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    egui::Frame::NONE
        .inner_margin(margin_sym(theme.spacing_md, theme.spacing_xs))
        .show(&mut tu, |ui| {
            let mut on = false;
            checkbox(
                ui,
                theme,
                &mut on,
                crate::i18n::t("workflow_list.attention"),
                true,
                tasty_ui_widgets::Ground::Panel,
            );
        });
    ui.painter().hline(body.x_range(), toggle.max.y, sep);

    let mut nu = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(toggle.left_bottom(), body.max))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let list_top = match tasty_ui_widgets::workflow_notices(&mut nu, theme, notices) {
        Some(bottom) => {
            ui.painter().hline(body.x_range(), bottom, sep);
            bottom
        }
        None => toggle.max.y,
    };

    let list = egui::Rect::from_min_max(
        egui::pos2(body.min.x, list_top),
        egui::pos2(body.max.x, body.max.y - footer_h),
    );
    let mut lu = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    lu.set_clip_rect(list);
    let id = ui.make_persistent_id((salt, "query"));
    ui.data_mut(|d| d.insert_temp(id, query.clone()));
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .max_height(list.height())
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .show(&mut lu, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            questions(ui, theme, entries, &query, salt);
            rows::list(ui, theme, entries, list.width(), salt);
        });

    ui.painter().hline(body.x_range(), list.max.y, sep);
    let footer = egui::Rect::from_min_max(egui::pos2(body.min.x, list.max.y), body.max);
    let pad = theme.spacing_md.value();
    ui.painter().text(
        egui::pos2(footer.min.x + pad, footer.center().y),
        egui::Align2::LEFT_CENTER,
        format!("{} of {} workflows", entries.len(), entries.len()),
        tasty_ui_widgets::label_font(theme.font_size_caption.value()),
        theme.text_muted().to_egui(),
    );
    let btn_w = theme.field_width_md.value() / 2.0;
    let mut bu = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_max(
                egui::pos2(footer.max.x - pad - btn_w, footer.min.y),
                egui::pos2(footer.max.x - pad, footer.max.y),
            ))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    Button::new("Close")
        .variant(ButtonVariant::Secondary)
        .show(&mut bu, theme);
}

/// 뒤로 가기 바에 줌 도구와 러너 배지를 두고 그 아래에 캔버스·상세를 그린다.
/// 목록에서 이미 workflow를 선택했으므로 별도 workflow 선택기는 두지 않는다.
fn detail_view(ui: &mut egui::Ui, theme: &Theme, body: egui::Rect, entry: &Entry, salt: &str) {
    let cluster = tasty_ui_widgets::graph_zoom_cluster_size(theme, true);
    let badge_w = runner::badge_width(ui, theme, &entry.graph.runner);
    let badge_h = theme.workflow_runner_height().value();
    let gap = theme.spacing_sm.value();
    let wrap =
        cluster.x + gap + badge_w > body.width() - theme.workflow_row_name_min_width().value();
    let key = ui.scope_id().with(("popup_view", salt, &entry.graph.id));
    let (mut view, mut dir) = ui.data(|d| d.get_temp(key)).unwrap_or_else(|| {
        let mut view = tasty_ui_widgets::GraphView::default();
        view.selected = Some(
            if salt == "input-wait-popup-narrow" {
                "r_check"
            } else {
                "unit"
            }
            .to_owned(),
        );
        (view, Orientation::TopDown)
    });
    let action = std::cell::Cell::new(None);
    let initial = view.clone();
    let actions = |ui: &mut egui::Ui, theme: &Theme| {
        let size = if wrap {
            egui::vec2(
                cluster.x.max(badge_w),
                cluster.y + theme.spacing_xs.value() + badge_h,
            )
        } else {
            egui::vec2(cluster.x + gap + badge_w, cluster.y.max(badge_h))
        };
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let cluster_rect = egui::Rect::from_min_size(
            if wrap {
                egui::pos2(rect.right() - cluster.x, rect.top())
            } else {
                rect.min
            },
            cluster,
        );
        let badge_rect = egui::Rect::from_min_size(
            egui::pos2(
                rect.right() - badge_w,
                if wrap {
                    rect.bottom() - badge_h
                } else {
                    rect.center().y - badge_h / 2.
                },
            ),
            egui::vec2(badge_w, badge_h),
        );
        action.set(tasty_ui_widgets::draw_zoom_cluster(
            ui,
            theme,
            cluster_rect,
            &initial,
            dir,
            &canvas::chrome_labels(),
        ));
        runner::paint_badge(ui, theme, badge_rect, &entry.graph.runner);
    };
    tasty_ui_widgets::DrillDown::new(salt)
        .view(tasty_ui_widgets::DrillDownView::Detail)
        .action_rows(if wrap { 2 } else { 1 })
        .title(&entry.graph.name)
        .show(
            ui,
            theme,
            |_, _| {},
            |ui, theme| {
                canvas::draw_with_details(ui, theme, &entry.graph, &mut view, false, None, dir);
            },
            Some(&actions),
        );
    if let Some(action) = action.take() {
        let layout = super::layout(&entry.graph, theme, dir);
        canvas::apply_action(&mut view, &mut dir, action, &layout, body.size(), theme);
    }
    ui.data_mut(|data| data.insert_temp(key, (view, dir)));
}

/// popup 한 장.
fn paint(
    ui: &mut egui::Ui,
    theme: &Theme,
    rect: egui::Rect,
    entries: &[Entry],
    open: Option<&Entry>,
    notices: &[String],
    salt: &str,
) {
    let body = chrome(ui, theme, rect, "Workflows");
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(body);
    child.push_id(salt, |ui| match open {
        Some(entry) => detail_view(ui, theme, body, entry, salt),
        None => list_view(ui, theme, body, entries, notices, salt),
    });
}

/// 본체가 못 읽은 원격 호스트와 오래된 실행을 뺀 호스트에 붙이는 안내.
fn notices() -> Vec<String> {
    use crate::i18n::{t, t_count, t_fmt2};
    vec![
        t_fmt2(
            "workflow_list.unread_host",
            "build-box",
            t("child_graph.gap.timeout_note"),
        ),
        t_count("workflow_list.rows_dropped", 42, &["master", "42"]),
    ]
}

/// 시안 "Workspace popup — list ⇄ single workflow" — 목록 뷰 popup. 시안에 없는 안내 줄이 있는 모습도 함께 보인다.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let entries = rows::entries();
    let size = popup_size(theme);
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing =
                egui::vec2(theme.spacing_lg.value(), theme.spacing_lg.value());
            for (label, salt, notices) in [
                ("every host read in full", "list", Vec::new()),
                (
                    "a host that was not read, and one that left out old runs",
                    "list-notices",
                    notices(),
                ),
            ] {
                spec::cluster(ui, theme, label, |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    paint(ui, theme, rect, &entries, None, &notices, salt);
                });
            }
        });
    });
    spec::meta(
        ui,
        theme,
        &[
            ("frame", "560 × 460 · resizable"),
            ("titlebar", "28px drag strip"),
            ("list rows", "36px · ~8 visible"),
            ("swap", "DrillDown, 0ms"),
            ("dismiss", "outside click · Esc · ×"),
        ],
        &[
            TokenChip::without_color("workflow-popup-width", "560 frame"),
            TokenChip::without_color("workflow-popup-height", "460 frame"),
            TokenChip::without_color("drilldown-backbar-height", "36 back bar"),
            TokenChip::without_color("shadow-modal", "lift"),
        ],
    );
    spec::note(
        ui,
        theme,
        "The popup is workspace-scoped: it hides when another workspace becomes active and comes \
         back — with its selection intact — on return. The list itself is not scoped, though; it \
         spans every workspace and labels each row, because \"which workspace did I leave that in\" \
         is the question people actually arrive with.",
    );
    spec::note(
        ui,
        theme,
        "Detail replaces the whole area rather than opening beside it. At 560px there is no room \
         for a side-by-side split that keeps both readable, and the back bar makes the swap \
         cheap to undo.",
    );
}

/// 시안 "Detail view — the header keeps the runner badge only" — 목록 뷰와 디테일 뷰를 나란히.
pub fn draw_detail(ui: &mut egui::Ui, theme: &Theme) {
    let entries = rows::entries();
    let size = popup_size(theme);
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        // 두 팝업이 칸에 함께 들어가지 않으면 시안처럼 위아래로 쌓는다.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing =
                egui::vec2(theme.spacing_lg.value(), theme.spacing_lg.value());
            for (label, salt, open) in [
                ("list — full header", "list", None),
                (
                    "detail — open a row above: the back bar carries zoom + runner badge",
                    "detail",
                    Some(&entries[0]),
                ),
            ] {
                spec::cluster(ui, theme, label, |ui| {
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    paint(ui, theme, rect, &entries, open, &[], salt);
                });
            }
        });
    });
    spec::meta(
        ui,
        theme,
        &[
            ("frame", "560×460 — unchanged"),
            ("detail header", "none — the back bar is the chrome"),
            ("back bar actions", "compact zoom cluster + runner badge"),
            ("Workflow selector", "hidden in detail"),
            ("back bar", "36 — drilldown-backbar-height"),
            ("back", "restores the list, keeps the selection"),
            ("close / reset", "unchanged host contract"),
        ],
        &[
            TokenChip::without_color("drilldown-backbar-height", "back bar"),
            TokenChip::without_color("workflow-popup-width", "560 frame"),
            TokenChip::without_color("workflow-popup-height", "460 frame"),
        ],
    );
    spec::note(
        ui,
        theme,
        "The actions slot was empty in the current build; this fills it rather than inventing a \
         second bar. If a future detail view needs no zoom, the slot simply goes back to empty.",
    );
}

/// 무대 높이 참고값 — popup 한 장 그대로.
pub const STAGE_HEIGHT: LogicalPx = LogicalPx(460.0);

fn question_rows(entries: &[Entry], query: &str) -> Vec<tasty_ui_widgets::WorkflowQuestion> {
    use crate::i18n::{t, t_args, t_fmt};
    ["hotfix", "canary", "schema", "r_check", "review"]
        .into_iter()
        .filter_map(|id| {
            let (g, n) = entries
                .iter()
                .filter(|e| e.awaiting > 0)
                .find_map(|e| e.graph.node(id).map(|n| (&e.graph, n)))?;
            let mut row = tasty_ui_widgets::WorkflowQuestion::default();
            let (prompt, since) = if let Some(w) = n.open_wait() {
                row.label = w.prompt.lines().next()?.to_string();
                row.role = w.role().map(|r| t_fmt("workflow_list.question_role", r));
                row.passed = w.deadline_passed;
                row.deadline = w.deadline.map(|(_, left)| {
                    if row.passed {
                        t("workflow.phase.deadline_passed").to_uppercase()
                    } else {
                        t_fmt("workflow.input.time_left", left)
                    }
                });
                (w.prompt, w.since)
            } else {
                row.label = n.awaiting_notice()?;
                row.session = Some(t("workflow.input.answer_in_session").into());
                ("", n.awaiting()?.1)
            };
            row.meta = t_args("workflow_list.question_meta", &[&n.name, &g.name, since]);
            row.matches(query, prompt, &n.name, &g.name, &g.workspace)
                .then_some(row)
        })
        .collect()
}

fn questions(ui: &mut egui::Ui, theme: &Theme, entries: &[Entry], query: &str, salt: &str) {
    let rows = question_rows(entries, query);
    let id = ui.make_persistent_id(("questions", salt));
    let mut collapsed = ui
        .data(|d| d.get_temp(id))
        .unwrap_or(salt == "questions-collapsed");
    let heading = crate::i18n::t_fmt("workflow_list.questions_count", &rows.len().to_string());
    tasty_ui_widgets::workflow_questions(
        ui,
        theme,
        &heading,
        &mut collapsed,
        &rows.iter().collect::<Vec<_>>(),
    );
    ui.data_mut(|d| d.insert_temp(id, collapsed));
}

pub fn draw_questions(ui: &mut egui::Ui, theme: &Theme) {
    for salt in [
        "questions-expanded",
        "questions-collapsed",
        "questions-empty",
        "questions-narrow",
        "questions-popup",
    ] {
        let mut entries = rows::entries();
        if salt == "questions-empty" {
            entries.retain(|e| e.awaiting == 0);
        }
        spec::stage(ui, theme, StageVariant::Tight, |ui| {
            let mut size = popup_size(theme);
            if salt == "questions-narrow" {
                size.x = LogicalPx(320.).value();
            }
            if salt == "questions-expanded" {
                ui.vertical(|ui| {
                    ui.set_width(size.x);
                    ui.spacing_mut().item_spacing.y = 0.;
                    entries.retain(|e| e.awaiting > 0);
                    questions(ui, theme, &entries, "", salt);
                    rows::list(ui, theme, &entries, size.x, salt);
                });
            } else {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                paint(ui, theme, rect, &entries, None, &[], salt);
            }
        });
    }
    spec::meta(
        ui,
        theme,
        &[
            (
                "Scope",
                "Open questions with a workflow, in the order returned by the app. Hide the section when empty.",
            ),
            (
                crate::i18n::t("remote_tool.filter"),
                "Text matches questions and workflows. Status and Needs attention apply only to workflows.",
            ),
            (
                "Row",
                "First line of the question above task, workflow and time waiting. A provider supplies a session notice in place of the prompt.",
            ),
            (
                crate::i18n::t("explorer.props.perm.owner"),
                "Show a role tag for an assigned agent or Answer in the session for a provider. User and handoff rows have no tag.",
            ),
            (
                crate::i18n::t("workflow.input.deadline"),
                "Time left in muted ink. Deadline passed uses the needs-input label color.",
            ),
        ],
        &[],
    );
}

pub(super) fn narrow_input(ui: &mut egui::Ui, theme: &Theme) {
    let entries = rows::entries();
    let run = entries.iter().find(|e| e.graph.id == "release-run");
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(LogicalPx(320.).value(), STAGE_HEIGHT.value()),
            egui::Sense::hover(),
        );
        paint(
            ui,
            theme,
            rect,
            &entries,
            run,
            &[],
            "input-wait-popup-narrow",
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn questions_keep_the_design_order_and_search_the_entire_prompt() {
        let e = rows::entries();
        let rows = question_rows(&e, "");
        assert_eq!(rows.len(), 5);
        for (row, name) in rows.iter().zip([
            "approve:hotfix",
            "deploy:canary",
            "check:schema",
            "approve:release",
            "agent:review",
        ]) {
            assert!(row.meta.contains(name), "missing task {name}");
        }
        assert_eq!(question_rows(&e, "CHANGELOG").len(), 1);
        assert_eq!(question_rows(&e, "role review").len(), 1);
        assert_eq!(
            question_rows(&e, crate::i18n::t("workflow.input.answer_in_session")).len(),
            1
        );
    }
}
