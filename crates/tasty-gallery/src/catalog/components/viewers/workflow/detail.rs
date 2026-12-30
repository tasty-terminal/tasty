//! 넓은 화면은 오른쪽 패널, 좁은 화면은 하단 영역에 노드 상세를 표시한다.
//! 긴 오류·출력 로그는 높이를 제한한 영역 안에서 스크롤한다.

use tasty_design_tokens::generated::semantic::CONTROL_HEIGHT_TREE;
use tasty_icons as icons;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{Button, ButtonVariant, ControlSize, IconButton, TagVariant, tag};

use super::{Graph, Rel, Status};
use crate::catalog::spec::{self, StageVariant, TokenChip};
use crate::i18n::{current_language, t, t_lang_fill};

pub(super) fn caption(theme: &Theme) -> f32 {
    theme.font_size_caption.value()
}

/// 상세 캡션은 번역 문구의 대소문자를 그대로 쓰고 caption 크기로 그린다.
pub(super) fn block_label(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(caption(theme))
            .color(theme.text_muted().to_egui()),
    );
}

pub(super) fn code_block(
    ui: &mut egui::Ui,
    theme: &Theme,
    id: (&str, &str),
    text: &str,
    max_h: Option<f32>,
) {
    egui::Frame::new()
        .fill(theme.workflow_detail_log_bg().to_egui())
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            theme.border_default().to_egui(),
        ))
        .corner_radius(theme.corner_radius_sm.value())
        .inner_margin(egui::Margin::same(theme.spacing_sm.value() as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let body = |ui: &mut egui::Ui| {
                ui.label(
                    egui::RichText::new(text)
                        .size(caption(theme))
                        .monospace()
                        .color(theme.text_secondary().to_egui()),
                );
            };
            match max_h {
                Some(h) => {
                    egui::ScrollArea::vertical()
                        .id_salt(id)
                        .max_height(h)
                        // 줄바꿈 줄의 낮은 칸에 놓여도 넘치는 글은 상한 높이까지 보인다.
                        .min_scrolled_height(h)
                        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
                        .show(ui, body);
                }
                None => body(ui),
            }
        });
}

/// 라벨 + 복사 버튼 + 스크롤 블록 (`LogBlock`). `cut` 은 라벨과 로그 사이의 버린 출력 한 줄이고,
/// `text` 가 없으면 복사 버튼과 로그를 그리지 않는다.
fn log_block(
    ui: &mut egui::Ui,
    theme: &Theme,
    id: (&str, &str),
    label: &str,
    text: Option<&str>,
    cut: Option<&str>,
    max_h: f32,
) {
    ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
        block_label(ui, theme, label);
        if text.is_none() {
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            IconButton::new()
                .size(ControlSize::Sm)
                .show(ui, theme, &|ui, rect, c| {
                    icons::COPY.image(rect.height(), c).paint_at(ui, rect);
                });
        });
    });
    if let Some(cut) = cut {
        tasty_ui_widgets::drawer_output_cut(ui, theme, cut);
    }
    if let Some(text) = text {
        code_block(ui, theme, id, text, Some(max_h));
    }
}

/// 버린 출력 한 줄의 문구. `lang` 은 문구의 언어다.
pub(super) fn output_cut_text(lang: &str, dropped: u64, emptied: bool) -> String {
    let key = if emptied {
        "workflow.detail.output_emptied"
    } else {
        "workflow.detail.output_truncated"
    };
    t_lang_fill(lang, key, None, &[&tasty_ui_widgets::drop_size(dropped)])
}

/// 시안 `OutputBlock` — 출력의 끝부분과, 버린 것이 있으면 그 한 줄.
pub(super) fn output_block(ui: &mut egui::Ui, theme: &Theme, node: &super::Node, lang: &str) {
    let text = (!node.out_emptied).then(|| {
        node.out.clone().unwrap_or_else(|| {
            let state = if node.status == Status::Running {
                "streaming"
            } else {
                "last 200 lines retained"
            };
            format!("$ {}\n… {state}", node.cmd)
        })
    });
    let cut =
        (node.out_dropped > 0).then(|| output_cut_text(lang, node.out_dropped, node.out_emptied));
    ui.vertical(|ui| {
        log_block(
            ui,
            theme,
            ("workflow_detail_out", node.id.as_str()),
            "Output tail",
            text.as_deref(),
            cut.as_deref(),
            theme.workflow_detail_out_max_height().value(),
        );
    });
}

/// 의존 한 줄 — 글리프 + 이름 + 관계 라벨. 클릭하면 그 task 로 선택이 옮겨간다.
fn dependency_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    status: Status,
    name: &str,
    rel: Rel,
) -> egui::Response {
    jump_row(
        ui,
        theme,
        (status.glyph(), status.label_fg(theme).to_egui()),
        name,
        rel.label(),
    )
}

/// 선택을 옮기는 한 줄(`JumpRow`) — 글리프 + 이름 + 오른쪽 꼬리말. task 와 job 이 같이 쓴다.
pub(super) fn jump_row(
    ui: &mut egui::Ui,
    theme: &Theme,
    glyph: (&str, egui::Color32),
    name: &str,
    tail: &str,
) -> egui::Response {
    let h = CONTROL_HEIGHT_TREE.value();
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            rect,
            theme.corner_radius_sm.value(),
            theme.listctrl_row_bg_hover().to_egui_premultiplied(),
        );
    }
    let pad = theme.spacing_xs.value();
    let gap = theme.spacing_sm.value();
    let mono = egui::FontId::monospace(caption(theme));
    let glyph_w = theme.spacing_md.value();
    ui.painter().text(
        egui::pos2(rect.min.x + pad, rect.center().y),
        egui::Align2::LEFT_CENTER,
        glyph.0,
        mono.clone(),
        glyph.1,
    );
    let rel_font = tasty_ui_widgets::label_font(theme.font_size_micro.value());
    let rel_w = super::node::text_width(ui, tail, &rel_font);
    ui.painter().text(
        egui::pos2(rect.max.x - pad, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        tail,
        rel_font,
        theme.text_muted().to_egui(),
    );
    let name_font = egui::FontId::proportional(caption(theme));
    let name_x = rect.min.x + pad + glyph_w + gap;
    let avail = rect.max.x - pad - rel_w - gap - name_x;
    ui.painter().text(
        egui::pos2(name_x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        super::node::ellipsize(ui, name, &name_font, avail),
        name_font,
        theme.text_secondary().to_egui(),
    );
    resp
}

/// task 나 job 의 상세 본문. 선택 식별자가 job 틀의 것이면 job 본문을 그린다.
pub fn draw_any_body(ui: &mut egui::Ui, theme: &Theme, graph: &Graph, id: &str) -> Option<String> {
    match super::run::job_of_key(graph, id) {
        Some(job) if graph.node(id).is_none() => super::run::draw_job_body(ui, theme, graph, job),
        _ => draw_body(ui, theme, graph, id),
    }
}

/// 상세 패널 본문. 반환값은 "여기로 점프" 로 고른 task id.
pub fn draw_body(ui: &mut egui::Ui, theme: &Theme, graph: &Graph, id: &str) -> Option<String> {
    let node = graph.node(id)?;
    let mut jump = None;
    // 상위 예제의 0 간격을 그대로 쓰면 라벨이 붙으므로 본문 간격을 다시 지정한다.
    ui.spacing_mut().item_spacing = egui::vec2(theme.spacing_sm.value(), theme.spacing_md.value());

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        ui.label(
            egui::RichText::new(format!("{} {}", node.glyph(), node.status_label()))
                .size(caption(theme))
                .family(tasty_ui_widgets::label_font_family())
                .color(node.label_fg(theme).to_egui()),
        );
        tag(ui, theme, node.kind.label(), TagVariant::Default, false);
    });

    // 아직 열리지 않은 job 의 task, job 이 시작하지 않아 건너뛴 task 의 한 줄 안내.
    if let Some(job) = &node.job {
        let text = if node.job_pending && node.status == Status::Waiting {
            Some(format!(
                "This task is saved and becomes available when job {job} starts. A task that \
                 belongs to a run can be referenced only by tasks in the same run."
            ))
        } else if node.skip == Some(super::Skip::JobNotStarted) {
            Some(format!("Skipped because job {job} did not start."))
        } else {
            None
        };
        if let Some(text) = text {
            body_text(ui, theme, &text);
        }
    }

    // 입력 대기 — 누가 무엇을 기다리는지와 그 세션을 여는 버튼. 사용자 조작 전용이다.
    // 답 명령이 있는 대기(node·declared)는 아래 입력 대기 블록이 그린다.
    if let Some(notice) = node.awaiting_notice().filter(|_| node.wait.is_none()) {
        egui::Frame::NONE
            .fill(theme.workflow_phase_awaiting_bg().to_egui())
            .stroke(egui::Stroke::new(
                theme.border_width.value(),
                theme.workflow_phase_awaiting().to_egui(),
            ))
            .corner_radius(theme.corner_radius_sm.value())
            .inner_margin(theme.spacing_sm.value())
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(notice)
                            .size(caption(theme))
                            .color(theme.text_primary().to_egui()),
                    )
                    .wrap(),
                );
                Button::new("Open session")
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .show(ui, theme);
            });
    }

    if let Some(id) = super::budget::why_block(ui, theme, graph, node) {
        jump = Some(id);
    }
    super::input::wait_block(ui, theme, node);
    if let Some(closed) = node.wait_closed {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            block_label(ui, theme, "Why the wait closed");
            body_text(ui, theme, closed.text());
        });
    }

    if let Some((reason, retry)) = super::phase::unknown_lines(node) {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            block_label(ui, theme, "Why unknown");
            ui.add(
                egui::Label::new(
                    egui::RichText::new(reason)
                        .size(caption(theme))
                        .color(theme.text_secondary().to_egui()),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(retry)
                        .size(caption(theme))
                        .color(theme.text_muted().to_egui()),
                )
                .wrap(),
            );
        });
    }

    egui::Grid::new(("workflow_detail_dl", id))
        .num_columns(2)
        .spacing(egui::vec2(
            theme.spacing_md.value(),
            theme.spacing_xs.value(),
        ))
        .show(ui, |ui| {
            let job_row = node.job.clone().map(|job| ("Job", job));
            let rows = [
                (
                    "Started",
                    node.started.clone().unwrap_or_else(|| "—".into()),
                ),
                ("Duration", node.dur.clone().unwrap_or_else(|| "—".into())),
                (
                    "Exit code",
                    node.exit
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "—".into()),
                ),
                ("Task id", node.id.clone()),
            ];
            for (k, v) in job_row.into_iter().chain(rows) {
                ui.label(
                    egui::RichText::new(k)
                        .size(caption(theme))
                        .color(theme.text_muted().to_egui()),
                );
                ui.label(
                    egui::RichText::new(v)
                        .size(caption(theme))
                        .monospace()
                        .color(theme.text_secondary().to_egui()),
                );
                ui.end_row();
            }
        });

    // human_input task 는 프로세스도 세션도 없어 명령과 출력 블록이 없다.
    let has_process = node.kind != super::Kind::HumanInput;
    if has_process {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            block_label(ui, theme, "Command");
            code_block(
                ui,
                theme,
                ("workflow_detail_cmd", node.id.as_str()),
                &node.cmd,
                None,
            );
        });
    }

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        let count = node.deps.len() + node.from_jobs.len();
        if count == 0 {
            block_label(ui, theme, t("workflow.detail.dependencies"));
            ui.label(
                egui::RichText::new("root task — no dependencies")
                    .size(caption(theme))
                    .color(theme.text_placeholder().to_egui()),
            );
        } else {
            block_label(
                ui,
                theme,
                &format!(
                    "{label} \u{b7} {count}",
                    label = t("workflow.detail.dependencies"),
                    count = count
                ),
            );
            for job in node.from_jobs.iter().filter_map(|id| graph.run.job(id)) {
                let glyph = (
                    job.state.glyph(),
                    job.state.tone().label_fg(theme).to_egui(),
                );
                if jump_row(ui, theme, glyph, &job.name, "job result").clicked() {
                    jump = Some(super::run::job_key(&job.id));
                }
            }
            for (from, rel) in &node.deps {
                if let Some(up) = graph.node(from)
                    && dependency_row(ui, theme, up.status, &up.name, *rel).clicked()
                {
                    jump = Some(up.id.clone());
                }
            }
        }
    });

    if let Some(err) = &node.err {
        ui.vertical(|ui| {
            log_block(
                ui,
                theme,
                ("workflow_detail_err", node.id.as_str()),
                "Error",
                Some(err),
                None,
                theme.workflow_detail_log_max_height().value(),
            );
        });
    }
    if has_process && !matches!(node.status, Status::Waiting | Status::Ready) {
        output_block(ui, theme, node, current_language());
    }
    jump
}

/// 상세 안의 설명 한 문단. 폭에 맞춰 줄을 바꾼다.
pub(super) fn body_text(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .size(caption(theme))
                .color(theme.text_secondary().to_egui()),
        )
        .wrap(),
    );
}

/// 상세를 도킹 프레임에 넣어 그린다. 구분선은 도킹 변에만 붙는다.
pub fn draw_docked(
    ui: &mut egui::Ui,
    theme: &Theme,
    graph: &Graph,
    id: &str,
    size: egui::Vec2,
) -> Option<String> {
    // 바탕·여백·스크롤 틀과 경계선은 본체 상세와 같은 공통 Drawer 틀이다. 내용만 표본이 채운다.
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("workflow_detail_scroll", id))
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.shrink_clip_rect(rect);
    let title = graph
        .node(id)
        .map(|n| n.name.as_str())
        .or_else(|| super::run::job_of_key(graph, id).map(|j| j.name.as_str()));
    if let Some(title) = title {
        tasty_ui_widgets::drawer_heading(
            &mut child,
            theme,
            title,
            tasty_i18n::t("workflow.detail.close"),
        );
    }
    let jump =
        tasty_ui_widgets::drawer_body(&mut child, theme, |ui| draw_any_body(ui, theme, graph, id))
            .flatten();
    tasty_ui_widgets::paint_drawer_divider(ui.painter(), theme, rect);
    jump
}

/// `detail` 섹션 Spec — 실패 노드와 실행 중 노드를 나란히.
pub fn draw(ui: &mut egui::Ui, theme: &Theme) {
    let graph = super::build_workflow();
    let h = theme.workflow_popup_height().value();
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for id in ["build_linux", "unit"] {
                draw_docked(
                    ui,
                    theme,
                    &graph,
                    id,
                    egui::vec2(theme.workflow_detail_width().value(), h),
                );
            }
        });
    });
    spec::meta(
        ui,
        theme,
        &[
            ("panel", "288 wide · 12 padding"),
            ("narrow", "full canvas width below 480"),
            ("error tail", "max 160, scrolls, copy button"),
            (
                "output tail",
                "max 112, scrolls · dropped output is one line above it",
            ),
            ("deps", "22px rows, click to jump"),
        ],
        &[
            TokenChip::new(
                "workflow-detail-bg",
                "panel fill",
                theme.workflow_detail_bg().to_egui(),
            ),
            TokenChip::new(
                "workflow-detail-log-bg",
                "log bed",
                theme.workflow_detail_log_bg().to_egui(),
            ),
            TokenChip::without_color("workflow-detail-log-max-height", "160 error tail"),
            TokenChip::new(
                "workflow-detail-border",
                "dock hairline",
                theme.workflow_detail_border().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "Dependency rows are the graph's keyboard-free navigation: each row shows the upstream \
         task's glyph + relation and jumps the selection there, so a failure can be walked back \
         to its cause without hunting on the canvas.",
    );
}
