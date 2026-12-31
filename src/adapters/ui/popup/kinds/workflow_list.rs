//! workflow 목록과 선택한 그래프를 같은 팝업에서 보여 준다.
//! 팝업은 열 당시 워크스페이스에 속해 전환 시 숨고, 돌아오면 보던 상태로 표시된다.
//! 목록은 이 호스트의 실행과, 이 창의 mirror 워크스페이스가 보여 주는 원격 호스트의 실행을 모두 담는다.
//! release IPC로 팝업을 강제로 열지는 않는다. 에이전트는 agent.workflow_list/get으로 데이터를 읽는다.

mod questions;
use crate::runtime::engine::engine_read::EngineRead;
use std::time::Instant;

use tasty_agent::task::timing::Timing;
use tasty_icons as icons;
use tasty_model::WorkflowDirection;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    Button, ButtonVariant, ControlSize, DrillDown, DrillDownView, Input, ListCtrl, ListCtrlItem,
    MultiSelectLabels, WorkflowRowNeeds, WorkflowRowSummaryView, checkbox,
    draw_workflow_row_summary, hspace, margin_sym, multi_select, multi_select_popup_id,
};

use super::super::PopupAction;
use crate::adapters::ui::surface::graph_source::GraphSource as _;
use crate::adapters::ui::surface::workflow_graph::{
    WorkflowAction, WorkflowChrome, WorkflowTarget,
    chrome::{ChromeAction, draw_detail_backbar_actions, wrap_backbar},
    draw_workflow_graph,
    model::{
        WorkflowStatus, WorkflowStatusText as _, format_clock_dated, format_duration_ms,
        run_count_suffix,
    },
    node::status_colors,
    view::{POLL_INTERVAL, WorkflowGraphView, WorkflowSourceTarget, read_error_text},
};
use crate::i18n::{t, t_count, t_count_template, t_fmt, t_fmt2};
use crate::remote::graph_hop::host_workflows::now_ms;
use crate::runtime::workflow_query::summary::RunRow;
use crate::runtime::workflow_query::{HostRef, ReadError, Snapshot, WorkflowScope, is_transient};
use crate::state::MainViewState;

pub const WORKFLOW_LIST_POPUP_ID: &str = "workflow_list";

/// 상태 필터 드롭다운의 위젯 id salt + 자식 오버레이 레지스트리 키. egui popup id 는
/// 규약을 복제하지 않고 `multi_select_popup_id(ui, salt)` 로 위젯에게 물어본다.
const STATUS_SELECT_SALT: &str = "workflow_list_status";
const STATUS_SELECT_OVERLAY_KEY: &str = "workflow_list_status";

/// 배율이 적용된 Theme 토큰으로 팝업 크기를 계산한다.
pub fn workflow_list_sizer(
    _state: &MainViewState,
    _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    _payload: &crate::adapters::ui::popup::PopupPayload,
) -> egui::Vec2 {
    let th = crate::theme::theme();
    egui::vec2(
        th.workflow_popup_width().value(),
        th.workflow_popup_height().value(),
    )
}

/// 조회한 실행과 그것이 도는 곳의 이름을 함께 보관한 화면용 행.
pub struct WorkflowRow {
    host: HostRef,
    workspace_name: String,
    /// 실행 id 는 머신이 달라도 겹치지 않는다.
    run: RunRow,
}

/// updated_at 내림차순으로 표시해 최근 생성·진행한 workflow를 위에 둔다.
/// 동률은 ID 내림차순으로 정한다. IPC 응답 순서는 바꾸지 않는다.
fn sort_recent_first(rows: &mut [WorkflowRow]) {
    rows.sort_by(|a, b| {
        b.run
            .updated_at
            .cmp(&a.run.updated_at)
            .then_with(|| b.run.run_id.cmp(&a.run.run_id))
    });
}

/// popup 의 전 상태. 인스턴스 데이터라 닫으면 함께 사라지고 다음 open 은 목록 뷰에서 시작한다.
#[derive(Default)]
pub struct WorkflowListState {
    view: DrillDownView,
    /// 선택한 workflow가 있는 호스트. 그래프 선택기는 같은 호스트 안에서만 바꾼다.
    open_host: Option<HostRef>,
    open_workflow: Option<String>,
    query: String,
    attention_only: bool,
    /// 상태 필터 — `WorkflowStatus::ROLLUP_ALL` 과 같은 길이·순서의 on/off 배열.
    /// 기본값(전부 off)은 "모든 상태" 와 같은 의미로, 필터가 아무것도 거르지 않는다.
    status_filter: [bool; WorkflowStatus::ROLLUP_ALL.len()],
    direction: WorkflowDirection,
    graph: WorkflowGraphView,
    rows: Vec<WorkflowRow>,
    questions: Vec<questions::QuestionRow>,
    questions_collapsed: bool,
    last_list_poll: Option<Instant>,
    list_query: Option<crate::runtime::workflow_query::WorkflowQuery>,
    list_mirrors: Vec<u32>,
    list_error: Option<String>,
    /// 목록이 다 보이지 않는 까닭: 읽지 못한 원격 호스트와, 오래된 실행을 빼고 보낸 호스트.
    notices: Vec<String>,
}

impl WorkflowListState {
    /// Tick::WorkflowListPopup의 다음 조회 시각. 상세 화면이 닫혀 있으면 그래프 시각은 제외한다.
    /// 조회하지 않는 그래프의 None을 포함하면 매 프레임 즉시 조회를 예약하게 된다.
    pub(crate) fn next_poll_at(&self, now: Instant) -> Instant {
        let list = if self
            .list_query
            .as_ref()
            .is_some_and(|query| query.is_pending())
        {
            now + POLL_INTERVAL
        } else {
            self.last_list_poll.map_or(now, |t| t + POLL_INTERVAL)
        };
        if self.open_host.is_some() && self.open_workflow.is_some() {
            list.min(self.graph.source.next_poll_at().unwrap_or(now))
        } else {
            list
        }
    }

    /// 그리지 않는 동안 조회하지 않는다. 진행 중인 수신 핸들을 버려 다시 보일 때 곧바로 새로 읽는다.
    fn hide(&mut self) {
        self.list_query = None;
        self.last_list_poll = None;
        self.graph.source.invalidate_poll();
    }

    /// 목록도 그래프와 같은 주기로만 다시 읽는다.
    fn list_is_stale(&self, now: Instant) -> bool {
        self.last_list_poll
            .is_none_or(|t| now.duration_since(t) >= POLL_INTERVAL)
    }

    fn poll_list(&mut self, engine: &EngineRead<'_>) {
        let now = Instant::now();
        let source = engine.workflow_source();
        let mirrors = engine.mirror_workspaces();
        if self.list_mirrors != mirrors
            || self
                .list_query
                .as_ref()
                .is_some_and(|query| !source.matches(query))
        {
            self.list_query = None;
            self.last_list_poll = None;
            self.rows.clear();
            self.questions.clear();
            self.list_mirrors = mirrors;
            self.list_error = None;
            self.notices.clear();
        }
        let result = self
            .list_query
            .as_mut()
            .and_then(|query| query.poll(source));
        if let Some(result) = result {
            self.last_list_poll = Some(now);
            let unread = self
                .list_query
                .as_ref()
                .map_or(&[][..], |query| query.remote_failures());
            let keeps = |host: HostRef| {
                unread
                    .iter()
                    .any(|(id, reason)| host == HostRef::Mirror(*id) && is_transient(*reason))
            };
            match result {
                Ok(hosts) => {
                    self.list_error = None;
                    self.notices = notices(engine, unread, &hosts);
                    self.questions = hosts
                        .iter()
                        .find(|(id, _)| *id == HostRef::Local)
                        .map(|(_, host)| {
                            questions::rows(host, &host_name(engine, HostRef::Local), now_ms())
                        })
                        .unwrap_or_default();
                    let fresh: Vec<WorkflowRow> = hosts
                        .into_iter()
                        .flat_map(|(host, workflows)| {
                            let workspace_name = host_name(engine, host);
                            workflows.rows.into_iter().map(move |run| WorkflowRow {
                                host,
                                workspace_name: workspace_name.clone(),
                                run,
                            })
                        })
                        .collect();
                    // 일시적으로 읽지 못한 mirror 의 행은 남기고 나머지를 새로 읽은 행으로 바꾼다. 같은 호스트를
                    // 다른 mirror 로 읽었으면 새 행만 남긴다.
                    self.rows.retain(|row| {
                        keeps(row.host) && !fresh.iter().any(|new| new.run.run_id == row.run.run_id)
                    });
                    self.rows.extend(fresh);
                    sort_recent_first(&mut self.rows);
                }
                Err(e) => {
                    if matches!(e, ReadError::Retired | ReadError::Remote(_)) {
                        self.notices = notices(engine, unread, &Vec::new());
                        self.rows.retain(|row| keeps(row.host));
                        self.questions.clear();
                        self.list_error = self.rows.is_empty().then(|| read_error_text(&e));
                    }
                    // 일시적인 실패에는 마지막으로 읽은 목록을 유지한다.
                    tracing::warn!(target: "tasty::workflow", "workflow list poll failed: {e}");
                }
            }
        }
        if self
            .list_query
            .as_ref()
            .is_none_or(|query| !query.is_pending())
            && self.list_is_stale(now)
        {
            self.list_query =
                Some(source.request(true, self.list_mirrors.clone(), WorkflowScope::Rows));
            self.last_list_poll = Some(now);
        }
    }

    /// 필터를 통과한 행의 인덱스.
    fn visible(&self) -> Vec<usize> {
        let needle = self.query.trim().to_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                if self.attention_only && r.run.attention == 0 {
                    return false;
                }
                if !status_matches(&self.status_filter, r.run.slots.rollup()) {
                    return false;
                }
                needle.is_empty()
                    || r.run.name().to_lowercase().contains(&needle)
                    || r.workspace_name.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect()
    }
}

/// 호스트의 실행이 도는 곳의 이름. mirror 워크스페이스가 조회 중 사라졌으면 이름 대신 ID 를 표시한다.
fn host_name(engine: &EngineRead<'_>, host: HostRef) -> String {
    match host {
        HostRef::Local => crate::app::display::guards::WORKFLOW_WORKSPACE_NAME.into(),
        HostRef::Mirror(id) => engine
            .workspaces()
            .into_iter()
            .find(|w| w.id == id)
            .map_or_else(|| id.to_string(), |w| w.name.clone()),
    }
}

/// 목록 위에 보일 안내. 남은 행이 있어도 보인다.
fn notices(
    engine: &EngineRead<'_>,
    unread: &[(u32, tasty_ipc::graph_hop::Gap)],
    hosts: &Snapshot,
) -> Vec<String> {
    let unread = unread.iter().map(|(id, reason)| {
        t_fmt2(
            "workflow_list.unread_host",
            &host_name(engine, HostRef::Mirror(*id)),
            &read_error_text(&ReadError::Remote(*reason)),
        )
    });
    let cut = hosts.iter().filter(|(_, read)| read.rows_dropped > 0);
    let cut = cut.map(|(host, read)| {
        t_count(
            "workflow_list.rows_dropped",
            read.rows_dropped as u64,
            &[&host_name(engine, *host), &read.rows_dropped.to_string()],
        )
    });
    unread.chain(cut).collect()
}

/// 본문을 그리는 팝업의 다음 조회 시각. 다른 워크스페이스로 가려졌거나 접힌 팝업은 예약하지 않고 진행 중인
/// 조회를 버린다.
pub(crate) fn next_popup_poll(
    popups: &mut super::super::PopupManager,
    now: Instant,
) -> Option<Instant> {
    let mut next: Option<Instant> = None;
    for popup in popups.entries_of_mut(WORKFLOW_LIST_POPUP_ID) {
        let showing = popup.is_showing_body();
        let workflow = match &mut popup.payload {
            super::super::PopupPayload::WorkflowList(workflow) => Some(workflow),
            _ => None,
        };
        if showing {
            let at = workflow.map_or(now, |workflow| workflow.next_poll_at(now));
            next = Some(next.map_or(at, |other| other.min(at)));
        } else if let Some(workflow) = workflow {
            workflow.hide();
        }
    }
    next
}

/// ROLLUP_ALL 순서의 선택 배열. 모두 꺼져 있으면 전체, 하나라도 켜져 있으면 선택한 상태 중 하나와 일치해야 한다.
fn status_matches(selected: &[bool], rollup: WorkflowStatus) -> bool {
    if !selected.iter().any(|on| *on) {
        return true;
    }
    WorkflowStatus::ROLLUP_ALL
        .iter()
        .zip(selected)
        .any(|(s, on)| *on && *s == rollup)
}

/// popup 본문.
pub fn draw_workflow_list_popup(
    ui: &mut egui::Ui,
    reveal_surface: impl FnOnce(u32) -> bool,
    submit: impl FnOnce(crate::intent::Intent),
    engine: &EngineRead<'_>,
    cx: &mut crate::adapters::ui::popup::PopupCx<'_>,
) -> PopupAction {
    use crate::adapters::ui::popup::PopupPayload;
    if !matches!(cx.payload, PopupPayload::WorkflowList(_)) {
        *cx.payload = PopupPayload::WorkflowList(Box::default());
    }
    let PopupPayload::WorkflowList(workflow) = cx.payload else {
        return PopupAction::Close;
    };
    let workflow: &mut WorkflowListState = workflow;
    let instance = cx.instance;

    // 상세 화면의 Esc 는 목록으로 돌아간다. 상태 필터가 열려 있으면 읽지 않는다(그 Esc 는 필터가 닫는다). 목록의
    // Esc 는 읽지 않는다. 중앙 단계가 선언대로 닫는다.
    if workflow.view.is_detail()
        && !super::super::child_popup_open(ui.ctx(), instance)
        && cx
            .keys
            .consume(super::super::key_input::keys::BasicKey::Escape)
    {
        if workflow.graph.canvas.selected.take().is_none() {
            back_to_list(workflow);
        }
        return PopupAction::None;
    }

    workflow.poll_list(&engine.as_ref());
    if let (Some(host), Some(id)) = (workflow.open_host, workflow.open_workflow.clone()) {
        workflow.graph.source.poll_if_stale(
            &engine.as_ref(),
            WorkflowSourceTarget {
                host,
                workflow_id: Some(id.as_str()),
            },
        );
    }

    // 주기 조회는 egui 지연 repaint 가 아니라 타이머 허브로 다음 조회를 예약한다. 지연 repaint 는 그려질 때만 갱신된다.

    let th = crate::theme::theme();
    let theme = &th;
    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

    let visible = workflow.visible();
    let total = workflow.rows.len();
    let title = workflow
        .open_workflow
        .as_ref()
        .and_then(|id| workflow.rows.iter().find(|r| &r.run.run_id == id))
        .map(|r| r.run.name().to_owned())
        .unwrap_or_default();

    let mut close = false;
    let view = workflow.view;
    // back bar에서 받은 동작을 본문에 전달한다.
    let backbar_action: std::cell::RefCell<Option<ChromeAction>> = std::cell::RefCell::new(None);
    // DrillDown은 두 Fn 클로저 중 하나만 실행하므로 공유 상태를 RefCell로 빌린다.
    let wrap = workflow
        .graph
        .source
        .data
        .as_ref()
        .is_some_and(|d| wrap_backbar(ui, theme, &d.runner));
    let cell = std::cell::RefCell::new(workflow);
    let graph_action = std::cell::Cell::new(None);
    let actions = |ui: &mut egui::Ui, theme: &Theme| {
        let workflow = cell.borrow();
        let Some(data) = workflow.graph.source.data.clone() else {
            return;
        };
        let direction = workflow.direction;
        if let Some(action) =
            draw_detail_backbar_actions(ui, theme, &data, &workflow.graph.canvas, direction, wrap)
        {
            *backbar_action.borrow_mut() = Some(action);
        }
    };
    let out = DrillDown::new(WORKFLOW_LIST_POPUP_ID)
        .view(view)
        .action_rows(if wrap { 2 } else { 1 })
        .title(&title)
        .back_label(t("workflow_list.back"))
        .show(
            ui,
            theme,
            |ui, theme| {
                close |= draw_list(ui, theme, instance, &mut cell.borrow_mut(), &visible, total)
            },
            |ui, theme| {
                let pending = backbar_action.borrow_mut().take();
                graph_action.set(draw_detail_graph(
                    ui,
                    theme,
                    &mut cell.borrow_mut(),
                    pending,
                ));
            },
            Some(&actions),
        );

    if out.back_clicked {
        back_to_list(cell.into_inner());
    }

    // 세션을 열 때만 팝업을 닫는다. 답변 결과는 이 상세에서 보여 준다.
    match graph_action.take() {
        Some(WorkflowAction::Answer(intent)) => submit(*intent),
        None => {}
        Some(WorkflowAction::OpenSession(session)) => {
            if reveal_surface(session) {
                return PopupAction::Close;
            }
            tracing::warn!(session, "Workflow open session: surface not found");
        }
    }

    if close {
        PopupAction::Close
    } else {
        PopupAction::None
    }
}

/// 디테일 → 목록. 그래프 쪽 상태도 함께 놓아준다.
fn back_to_list(workflow: &mut WorkflowListState) {
    workflow.view = DrillDownView::List;
    workflow.open_host = None;
    workflow.open_workflow = None;
    workflow.graph = WorkflowGraphView::default();
}

/// 목록 뷰 — 검색·필터 줄 · 토글 줄 · 행 목록 · 푸터. 반환값은 "닫기" 눌림.
fn draw_list(
    ui: &mut egui::Ui,
    theme: &Theme,
    instance: super::super::PopupInstanceId,
    workflow: &mut WorkflowListState,
    visible: &[usize],
    total: usize,
) -> bool {
    // `separator` 는 **미리 곱해진**(premultiplied) 반투명 색이다 — `to_egui()` 로
    // 읽으면 알파가 한 번 더 곱해져 배경보다 어두운, 사실상 보이지 않는 선이 된다.
    let sep = egui::Stroke::new(
        theme.border_width.value(),
        theme.separator.to_egui_premultiplied(),
    );
    let full = ui.available_rect_before_wrap();
    let x_range = full.x_range();

    let search_ir = egui::Frame::NONE
        .inner_margin(margin_sym(theme.spacing_md, theme.spacing_sm))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let filter_w = theme.field_width_md.value();
                let search_w =
                    (ui.available_width() - filter_w - theme.spacing_sm.value()).max(0.0);
                Input::new()
                    .icon(&|ui, rect, color| {
                        icons::SEARCH.image(rect.height(), color).paint_at(ui, rect);
                    })
                    .placeholder(t("workflow_list.search_placeholder"))
                    .width(search_w)
                    .show(ui, theme, &mut workflow.query);
                hspace(ui, theme.spacing_sm);
                // workflow 집계 상태만 표시한다. 개별 task 전용 unknown은 제외한다.
                let labels: Vec<&str> = WorkflowStatus::ROLLUP_ALL
                    .iter()
                    .map(|s| s.label())
                    .collect();
                let summary = MultiSelectLabels {
                    none: t("workflow_list.status_any"),
                    some: t("workflow_list.status_some"),
                    some_one: t_count_template("workflow_list.status_some", 1),
                    all: t("workflow_list.status_all"),
                };
                multi_select(
                    ui,
                    theme,
                    STATUS_SELECT_SALT,
                    &mut workflow.status_filter,
                    &labels,
                    None,
                    &summary,
                    None,
                    filter_w,
                    true,
                );
                // 팝업 밖으로 나온 드롭다운도 안쪽 클릭으로 인식하도록 영역을 보고한다.
                let overlay_id = multi_select_popup_id(ui, STATUS_SELECT_SALT);
                super::super::report_dropdown_overlay(
                    ui,
                    instance,
                    STATUS_SELECT_OVERLAY_KEY,
                    overlay_id,
                );
            });
        });
    ui.painter()
        .hline(x_range, search_ir.response.rect.bottom(), sep);

    let toggle_ir = egui::Frame::NONE
        .inner_margin(margin_sym(theme.spacing_md, theme.spacing_xs))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                checkbox(
                    ui,
                    theme,
                    &mut workflow.attention_only,
                    t("workflow_list.attention"),
                    true,
                    tasty_ui_widgets::Ground::Panel,
                );
            });
        });
    ui.painter()
        .hline(x_range, toggle_ir.response.rect.bottom(), sep);

    if let Some(bottom) = tasty_ui_widgets::workflow_notices(ui, theme, &workflow.notices) {
        ui.painter().hline(x_range, bottom, sep);
    }

    let footer_h = ControlSize::Md.height(theme) + theme.spacing_sm.value() * 2.0;
    let list_h = (full.bottom() - ui.cursor().top() - footer_h).max(0.0);

    let mut picked = None;
    let questions = workflow.visible_questions();
    ui.allocate_ui(egui::vec2(full.width(), list_h), |ui| {
        if visible.is_empty() && questions.is_empty() {
            if let Some(error) = &workflow.list_error {
                ui.label(error);
                return;
            }
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(full.width(), list_h), egui::Sense::hover());
            draw_empty(ui, theme, rect, total, &workflow.query);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("workflow_list_rows")
            .auto_shrink([false, false])
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .show(ui, |ui| {
                workflow.draw_questions(ui, theme, &questions);
                // ListCtrlItem이 빌리는 문자열·클로저를 항목보다 먼저 만든다.
                let now_ms = now_ms();
                let prepared: Vec<(String, &WorkflowRow)> = visible
                    .iter()
                    .map(|&i| {
                        let r = &workflow.rows[i];
                        let meta = t_fmt2(
                            "workflow_list.row_meta",
                            &r.workspace_name,
                            &format_clock_dated(r.run.updated_at, now_ms),
                        );
                        (format!("{} · {meta}", times_text(&r.run.timing)), r)
                    })
                    .collect();
                let icon = |ui: &mut egui::Ui, rect: egui::Rect, color: egui::Color32| {
                    icons::GIT_TREE
                        .image(rect.height(), color)
                        .paint_at(ui, rect);
                };
                type Trailing<'a> = Box<dyn Fn(&mut egui::Ui, &Theme) + 'a>;
                let trailings: Vec<Trailing<'_>> = prepared
                    .iter()
                    .map(|(_, r)| -> Trailing<'_> {
                        Box::new(move |ui, theme| draw_row_trailing(ui, theme, r))
                    })
                    .collect();
                let items: Vec<ListCtrlItem<'_>> = prepared
                    .iter()
                    .zip(&trailings)
                    .map(|((meta, r), trailing)| {
                        ListCtrlItem::new(r.run.name())
                            .description(meta)
                            .icon(&icon)
                            .trailing(&**trailing)
                    })
                    .collect();
                let list = ListCtrl::new().text_min_width(theme.workflow_row_name_min_width());
                if let Some(hit) = list.show(ui, theme, &items, None).clicked {
                    picked = visible.get(hit).copied();
                }
            });
    });

    if let Some(i) = picked {
        let r = &workflow.rows[i];
        workflow.open_host = Some(r.host);
        workflow.open_workflow = Some(r.run.run_id.clone());
        // 이전 workflow의 선택·배율·레이아웃·조회 시각을 새 그래프에 넘기지 않는다.
        workflow.graph = WorkflowGraphView::default();
        workflow.view = DrillDownView::Detail;
    }

    let mut close = false;
    ui.painter().hline(x_range, ui.cursor().top(), sep);
    ui.allocate_ui(egui::vec2(full.width(), footer_h), |ui| {
        egui::Frame::NONE
            .inner_margin(margin_sym(theme.spacing_md, theme.spacing_sm))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(t_count(
                            "workflow_list.count",
                            total as u64,
                            &[&visible.len().to_string(), &total.to_string()],
                        ))
                        .family(tasty_ui_widgets::label_font_family())
                        .size(theme.font_size_caption.value())
                        .color(theme.text_muted().to_egui()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = Button::new(t("workflow_list.close"))
                            .variant(ButtonVariant::Secondary)
                            .show(ui, theme)
                            .clicked();
                    });
                });
            });
    });
    close
}

/// 대기·실행 시간. 측정하지 못한 구간이 있으면 그 시간도 붙인다.
fn times_text(time: &Timing) -> String {
    let mut text = t_fmt2(
        "workflow_list.times",
        &format_duration_ms(time.waiting_ms),
        &format_duration_ms(time.executing_ms),
    );
    if time.unmeasured_ms > 0 {
        text.push_str(&format!(
            " · {} {}",
            t("workflow.detail.unmeasured"),
            format_duration_ms(time.unmeasured_ms)
        ));
    }
    text
}

/// 조치 필요 수·대표 상태·완료/전체 job 수와 실행의 상태 값을 표시한다. 좁은 행에서 무엇을 뺄지는 공용 위젯이
/// 정한다.
fn draw_row_trailing(ui: &mut egui::Ui, theme: &Theme, row: &WorkflowRow) {
    let RunRow {
        slots,
        jobs,
        attention,
        awaiting,
        ..
    } = &row.run;
    let rollup = slots.rollup();
    let needs_text = if attention != awaiting {
        format!("{} {}", t("workflow_list.attention"), attention)
    } else {
        t_count(
            "workflow_list.awaiting",
            *awaiting as u64,
            &[&awaiting.to_string()],
        )
    };
    // 작은 글자의 대비를 확보하는 상태별 label 색을 사용한다.
    let (_, _, label_fg) = status_colors(theme, rollup);
    draw_workflow_row_summary(
        ui,
        theme,
        &WorkflowRowSummaryView {
            needs: (*attention > 0).then_some(WorkflowRowNeeds {
                count: *attention,
                text: &needs_text,
            }),
            rollup_glyph: rollup.glyph(),
            rollup_word: rollup.label(),
            rollup_fg: label_fg,
            count: &t_fmt2(
                "workflow_list.job_count",
                &jobs.done.to_string(),
                &jobs.total.to_string(),
            ),
            tail: &run_count_suffix(jobs.not_started, jobs.open),
        },
    );
}

/// workflow가 없는 경우와 필터 결과가 없는 경우를 구분해 목록 영역 가운데에 안내한다.
/// 검색어가 있으면 그 검색어를 되비추고, 검색어 없이 상태·범위 필터만 걸렀으면 필터 무매치 문구를 쓴다.
fn draw_empty(ui: &egui::Ui, theme: &Theme, rect: egui::Rect, total: usize, query: &str) {
    let (icon, title, hint) = empty_copy(total, query);
    let view = tasty_ui_widgets::WorkflowEmptyView {
        icon,
        title: &title,
        hint: &hint,
    };
    tasty_ui_widgets::paint_workflow_empty(ui, theme, rect, &view);
}

/// 빈 목록의 글리프와 문구. `total`은 필터 전 workflow 수다.
fn empty_copy(total: usize, query: &str) -> (icons::Icon, String, String) {
    let needle = query.trim();
    if total == 0 {
        (
            icons::GIT_TREE,
            t("workflow_list.empty_none").to_owned(),
            t("workflow_list.empty_none_hint").to_owned(),
        )
    } else if needle.is_empty() {
        // 검색어가 없으니 원인은 상태 필터나 범위다. 글리프도 검색이 아니라 필터다.
        (
            icons::FUNNEL,
            t("workflow.popup.no_match_filtered").to_owned(),
            t("workflow.popup.no_match_hint").to_owned(),
        )
    } else {
        (
            icons::SEARCH,
            t_fmt("workflow.popup.no_match", needle),
            t("workflow.popup.no_match_hint").to_owned(),
        )
    }
}

/// surface와 같은 그래프를 그린다. 노드 상세의 배치는 가용 폭에 따라 정해진다.
fn draw_detail_graph(
    ui: &mut egui::Ui,
    theme: &Theme,
    workflow: &mut WorkflowListState,
    pending: Option<ChromeAction>,
) -> Option<WorkflowAction> {
    if workflow.open_workflow.is_none() {
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, theme.workflow_canvas_bg().to_egui());
        return None;
    }
    let target = WorkflowTarget {
        workflow_id: &mut workflow.open_workflow,
        direction: &mut workflow.direction,
    };
    // 크롬은 back bar 가 든다 — 헤더도 캔버스 줌 클러스터도 여기서는 안 그린다.
    draw_workflow_graph(
        ui,
        target,
        &mut workflow.graph,
        WorkflowChrome::Popup(pending),
    )
}

#[cfg(test)]
#[path = "tests/workflow_list_escape_tests.rs"]
mod escape_tests;

#[cfg(test)]
#[path = "tests/workflow_list_resize_tests.rs"]
mod resize_tests;

#[cfg(test)]
#[path = "tests/workflow_list_poll_tests.rs"]
mod poll_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_copy_picks_none_then_filter_then_query_echo() {
        let (_, title, hint) = empty_copy(0, "deploy");
        assert_eq!(title, t("workflow_list.empty_none"));
        assert_eq!(hint, t("workflow_list.empty_none_hint"));

        let (icon, title, hint) = empty_copy(3, "   ");
        assert_eq!(icon.svg, icons::FUNNEL.svg);
        assert_eq!(title, t("workflow.popup.no_match_filtered"));
        assert_eq!(hint, t("workflow.popup.no_match_hint"));

        let (_, title, hint) = empty_copy(3, " deploy ");
        assert_eq!(title, t_fmt("workflow.popup.no_match", "deploy"));
        assert_eq!(hint, t("workflow.popup.no_match_hint"));
    }

    fn row(id: &str, updated_at: u64) -> WorkflowRow {
        use crate::runtime::workflow_query::fixtures::{host, run, slot};
        let run = run(id, vec![("job", vec![slot("a", None)])]);
        let row = host(vec![run], Vec::new()).rows.remove(0);
        WorkflowRow {
            host: HostRef::Local,
            workspace_name: String::new(),
            run: RunRow { updated_at, ..row },
        }
    }

    #[test]
    fn the_attention_filter_keeps_rows_of_every_host() {
        let mut input = row("input", 1);
        input.run.attention = 1;
        let mut other = row("failed", 1);
        other.run.attention = 1;
        other.host = HostRef::Mirror(2);
        let mut state = WorkflowListState {
            rows: vec![input, row("queued", 1), other],
            attention_only: true,
            ..Default::default()
        };
        assert_eq!(state.visible(), vec![0, 2]);
        state.attention_only = false;
        assert_eq!(state.visible(), vec![0, 1, 2]);
    }

    fn ids(rows: &[WorkflowRow]) -> Vec<&str> {
        rows.iter().map(|r| r.run.run_id.as_str()).collect()
    }

    #[test]
    fn closing_and_reopening_the_popup_retires_its_old_list_receipt() {
        let (_, engine) = crate::state::tests::test_state();
        let mut popup = WorkflowListState::default();
        popup.poll_list(&engine.read());
        let old = engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap();
        popup = WorkflowListState::default();
        assert!(!old.is_live());
        popup.poll_list(&engine.read());
        old.complete(Err("closed popup result".into()));
        engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap()
            .complete(Ok(Default::default()));
        popup.poll_list(&engine.read());
        assert!(!popup.list_query.as_ref().unwrap().is_pending());
        assert!(popup.rows.is_empty());
    }

    #[test]
    fn 최근_갱신이_맨_위로_오고_동률은_id_내림차순이다() {
        let mut rows = vec![row("a", 100), row("b", 300), row("c", 200), row("d", 300)];
        rows[1].host = HostRef::Mirror(7);
        sort_recent_first(&mut rows);
        assert_eq!(ids(&rows), ["d", "b", "c", "a"]);
    }

    /// `ROLLUP_ALL` 순서에 맞춘 on/off 배열을 만든다.
    fn filter(on: &[WorkflowStatus]) -> [bool; WorkflowStatus::ROLLUP_ALL.len()] {
        let mut f = [false; WorkflowStatus::ROLLUP_ALL.len()];
        for (i, s) in WorkflowStatus::ROLLUP_ALL.iter().enumerate() {
            f[i] = on.contains(s);
        }
        f
    }

    #[test]
    fn 아무것도_안_켜면_전체_통과() {
        let none = filter(&[]);
        for s in WorkflowStatus::ROLLUP_ALL {
            assert!(status_matches(&none, s), "{s:?} 가 걸러졌다");
        }
    }

    #[test]
    fn 하나만_켜면_그것만_통과() {
        let only_running = filter(&[WorkflowStatus::Running]);
        assert!(status_matches(&only_running, WorkflowStatus::Running));
        for s in WorkflowStatus::ROLLUP_ALL {
            if s != WorkflowStatus::Running {
                assert!(!status_matches(&only_running, s), "{s:?} 가 통과했다");
            }
        }
    }

    #[test]
    fn 여러_개를_켜면_or_로_통과() {
        let unfinished = filter(&[
            WorkflowStatus::Waiting,
            WorkflowStatus::Ready,
            WorkflowStatus::Running,
        ]);
        for s in [
            WorkflowStatus::Waiting,
            WorkflowStatus::Ready,
            WorkflowStatus::Running,
        ] {
            assert!(status_matches(&unfinished, s), "{s:?} 가 걸러졌다");
        }
        for s in [
            WorkflowStatus::Succeeded,
            WorkflowStatus::Failed,
            WorkflowStatus::Cancelled,
            WorkflowStatus::Skipped,
        ] {
            assert!(!status_matches(&unfinished, s), "{s:?} 가 통과했다");
        }
    }

    /// `rollup()` 은 카운터를 `> 0` / `== 0` 와 skipped·not_selected, failed·recovered,
    /// waiting·blocked 의 대소로만 보므로, 8 개 카운터와 not_selected(skipped 의 부분)·
    /// recovered(failed 의 부분)·blocked(waiting 의 부분)·succeeded_ends·cancelled_jobs 를 각각 0/1 로 둔
    /// 8192 조합이 도달 가능한 분기를 **전부** 훑는다.
    fn all_rollup_outputs() -> Vec<WorkflowStatus> {
        let mut out = Vec::new();
        for bits in 0u32..8192 {
            let c = crate::runtime::workflow_query::summary::SlotCounts {
                waiting: usize::from(bits & 1 != 0) + usize::from(bits & 1024 != 0),
                ready: usize::from(bits & 2 != 0),
                running: usize::from(bits & 4 != 0),
                succeeded: usize::from(bits & 8 != 0),
                failed: usize::from(bits & 16 != 0) + usize::from(bits & 512 != 0),
                cancelled: usize::from(bits & 32 != 0),
                skipped: usize::from(bits & 64 != 0) + usize::from(bits & 256 != 0),
                unknown: usize::from(bits & 128 != 0),
                not_selected: usize::from(bits & 256 != 0),
                recovered: usize::from(bits & 512 != 0),
                blocked: usize::from(bits & 1024 != 0),
                succeeded_ends: usize::from(bits & 2048 != 0),
                cancelled_jobs: usize::from(bits & 4096 != 0),
            };
            if !out.contains(&c.rollup()) {
                out.push(c.rollup());
            }
        }
        out
    }

    /// 부분 실패는 요약 전용 상태다. task 상태로 읽히지 않고 자기 글리프·라벨을 가진다.
    #[test]
    fn partially_failed_has_its_own_display_and_is_not_a_task_state() {
        let s = WorkflowStatus::PartiallyFailed;
        assert!(all_rollup_outputs().contains(&s));
        assert!(!WorkflowStatus::ALL.contains(&s));
        assert_eq!(s.glyph(), "\u{25D2}");
        assert_ne!(s.label(), WorkflowStatus::Unknown.label());
    }

    /// rollup이 반환하는 상태는 모두 필터에 있어야 한다.
    #[test]
    fn rollup_이_내는_값은_전부_필터_목록에_있다() {
        for s in all_rollup_outputs() {
            assert!(
                WorkflowStatus::ROLLUP_ALL.contains(&s),
                "rollup 이 내는 {s:?} 이 ROLLUP_ALL 에 없다"
            );
        }
    }

    /// 필터의 모든 상태는 실제 rollup 결과로 나올 수 있어야 한다.
    #[test]
    fn 필터_목록의_각_항목은_rollup_이_실제로_낸다() {
        let produced: Vec<WorkflowStatus> = all_rollup_outputs();
        for s in WorkflowStatus::ROLLUP_ALL {
            assert!(
                produced.contains(&s),
                "{s:?} 는 rollup 이 내지 않는 죽은 선택지다"
            );
        }
    }
}
