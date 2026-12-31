//! workflow 실행(run)의 job 층 예제. job 은 task 그래프 하나이고 캔버스가 job 마다 틀을 두른다.
//! 틀과 job 선은 본체와 같은 공통 그래프 뷰(`tasty_ui_widgets::paint_job_frame`, 틀 레이아웃)가 그리고,
//! 여기에는 표본 실행과 job 상세 본문이 있다. job 은 자기 색 없이 task 상태 하나의 모양을 빌린다.

use tasty_dag_layout::{Orientation, RunJob, RunShape};
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{GraphFrameVisual, JobFrameView, TagVariant, paint_job_frame, tag};

use super::detail::{block_label, body_text, caption, draw_docked, jump_row};
use super::node::{NodeVis, paint_card};
use super::{Graph, Node, Rel, Skip, Status};
use crate::catalog::spec::{self, StageVariant, TokenChip};

/// 표본 액자의 치수. 이 구획의 전시 크기다.
const RUN_STAGE_TD: LogicalPx = LogicalPx(600.0);
const RUN_STAGE_LR: LogicalPx = LogicalPx(480.0);
const JOB_DRAWER_HEIGHT: LogicalPx = LogicalPx(420.0);
const TASK_DRAWER_HEIGHT: LogicalPx = LogicalPx(460.0);
const FROM_JOB_DRAWER_HEIGHT: LogicalPx = LogicalPx(360.0);
const HEADER_WIDE: LogicalPx = LogicalPx(760.0);
const HEADER_NARROW: LogicalPx = LogicalPx(420.0);
const HEADER_STAGE_HEIGHT: LogicalPx = LogicalPx(160.0);
const NARROW_INPUT_WIDTH: LogicalPx = LogicalPx(420.0);
const NARROW_INPUT_HEIGHT: LogicalPx = LogicalPx(620.0);
const NARROW_JOB_WIDTH: LogicalPx = LogicalPx(600.0);
const NARROW_JOB_HEIGHT: LogicalPx = LogicalPx(520.0);

/// job 상태 여섯(`WORKFLOW_JOB_STATUS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Pending,
    Active,
    Succeeded,
    Failed,
    Cancelled,
    NotStarted,
}

impl JobState {
    /// 빌리는 task 상태 모양: 대기는 waiting, 활성은 running, 미시작은 skipped.
    pub fn tone(self) -> Status {
        match self {
            JobState::Pending => Status::Waiting,
            JobState::Active => Status::Running,
            JobState::Succeeded => Status::Succeeded,
            JobState::Failed => Status::Failed,
            JobState::Cancelled => Status::Cancelled,
            JobState::NotStarted => Status::Skipped,
        }
    }

    pub fn glyph(self) -> &'static str {
        self.tone().glyph()
    }

    pub fn label(self) -> &'static str {
        match self {
            JobState::Pending => "Pending",
            JobState::Active => "Active",
            JobState::Succeeded => "Succeeded",
            JobState::Failed => "Failed",
            JobState::Cancelled => "Cancelled",
            JobState::NotStarted => "Not started",
        }
    }

    /// 종결 상태. 실행 집계의 완료 수가 이것을 센다.
    pub fn is_final(self) -> bool {
        !matches!(self, JobState::Pending | JobState::Active)
    }

    fn is_dead(self) -> bool {
        matches!(
            self,
            JobState::Failed | JobState::Cancelled | JobState::NotStarted
        )
    }
}

/// job 하나.
#[derive(Debug, Clone)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub state: JobState,
    /// 시작 조건이 "모두 종결"인가. 아니면 "모두 성공"이다.
    pub all_finished: bool,
    pub needs: Vec<String>,
    /// 시작하지 않은 job 을 막은 선행 job 과 그 상태.
    pub blocking: Vec<(String, JobState)>,
    /// 열린 job 이 기다리는 task id.
    pub waiting_on: Vec<String>,
    /// task 는 모두 종결했지만 runner 가 멈춰 결과가 아직 확정되지 않았다.
    pub judgment_pending: bool,
}

impl Job {
    fn new(id: &str, state: JobState, needs: &[&str]) -> Self {
        Self {
            id: id.into(),
            name: id.into(),
            state,
            all_finished: false,
            needs: needs.iter().map(|s| (*s).to_owned()).collect(),
            blocking: Vec::new(),
            waiting_on: Vec::new(),
            judgment_pending: false,
        }
    }

    /// 시안 `jobLook` 의 라벨. 결과 확정 대기는 색을 바꾸지 않고 라벨 뒤에 붙는다.
    pub fn label(&self) -> String {
        if self.judgment_pending {
            format!("{} \u{b7} Result pending", self.state.label())
        } else {
            self.state.label().to_owned()
        }
    }
}

/// 한 실행의 job 층.
#[derive(Debug, Clone, Default)]
pub struct Run {
    pub jobs: Vec<Job>,
    /// 실행의 상태 값이 `open` 인가. job 수에서 계산하지 않는다.
    pub open: bool,
}

/// 틀의 선택 식별자.
pub fn job_key(id: &str) -> String {
    format!("job:{id}")
}

/// 선택 식별자가 가리키는 job.
pub fn job_of_key<'a>(graph: &'a Graph, key: &str) -> Option<&'a Job> {
    let id = key.strip_prefix("job:")?;
    graph.run.job(id)
}

impl Run {
    pub fn job(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn keys(&self) -> Vec<String> {
        self.jobs.iter().map(|j| job_key(&j.id)).collect()
    }

    /// 공통 그래프 뷰에 넘기는 틀 모양.
    pub fn shape(&self, graph: &Graph) -> RunShape {
        let index = |id: &str| self.jobs.iter().position(|j| j.id == id);
        let jobs = self
            .jobs
            .iter()
            .map(|job| RunJob {
                needs: job.needs.iter().filter_map(|n| index(n)).collect(),
                nodes: graph
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.job.as_deref() == Some(job.id.as_str()))
                    .map(|(i, _)| i)
                    .collect(),
            })
            .collect();
        let mut from_job = Vec::new();
        for (node, n) in graph.nodes.iter().enumerate() {
            for source in &n.from_jobs {
                if let Some(job) = index(source) {
                    from_job.push((job, node));
                }
            }
        }
        RunShape { jobs, from_job }
    }

    /// needs 선이 흐려지는가: 이 선으로는 뒤 job 이 열릴 수 없을 때만이다.
    pub fn needs_blocked(&self, from: usize, to: usize) -> bool {
        let (Some(a), Some(b)) = (self.jobs.get(from), self.jobs.get(to)) else {
            return false;
        };
        b.blocking.iter().any(|(id, _)| *id == a.id) || (!b.all_finished && a.state.is_dead())
    }

    /// 시안 `jobTitle` — `이름 — 라벨` 다음에 이유 줄.
    pub fn hover_text(&self, job: usize) -> String {
        let Some(j) = self.jobs.get(job) else {
            return String::new();
        };
        let mut lines = vec![format!("{} \u{2014} {}", j.name, j.label())];
        if j.state == JobState::Pending && !j.needs.is_empty() {
            lines.push(format!("Why: Waiting for {}", j.needs.join(", ")));
        }
        if j.state == JobState::NotStarted {
            lines.push(
                "Why: A prerequisite job finished without meeting the start condition".into(),
            );
        }
        if j.state == JobState::Active && !j.waiting_on.is_empty() {
            lines.push(format!(
                "Why: Unfinished tasks \u{b7} {}",
                j.waiting_on.len()
            ));
        }
        if j.judgment_pending {
            lines.push("Why: The runner stopped before determining the result".into());
        }
        lines.join("\n")
    }

    /// 종결한 job 수와 그중 시작하지 않은 수.
    pub fn counts(&self) -> (usize, usize) {
        let done = self.jobs.iter().filter(|j| j.state.is_final()).count();
        let not_started = self
            .jobs
            .iter()
            .filter(|j| j.state == JobState::NotStarted)
            .count();
        (done, not_started)
    }

    /// 집계 뒤 꼬리: 시작하지 않은 job 이 있을 때만 그 수, 그리고 실행의 상태 값.
    pub fn count_suffix(&self) -> String {
        let (_, not_started) = self.counts();
        let state = if self.open { "open" } else { "closed" };
        if not_started > 0 {
            format!(" \u{b7} {not_started} not started \u{b7} {state}")
        } else {
            format!(" \u{b7} {state}")
        }
    }

    /// 그래프 헤더의 집계(`workflowHeaderCount`).
    pub fn header_count(&self) -> String {
        format!(
            "{} / {} jobs done{}",
            self.counts().0,
            self.jobs.len(),
            self.count_suffix()
        )
    }

    /// 목록 행의 집계. 꼬리([`Self::count_suffix`])는 좁은 행에서 먼저 빠지므로 따로 둔다.
    pub fn row_count(&self) -> String {
        crate::i18n::t_fmt2(
            "workflow_list.job_count",
            &self.counts().0.to_string(),
            &self.jobs.len().to_string(),
        )
    }
}

/// 틀 하나를 공통 위젯으로 그린다.
pub fn paint_frame(
    painter: &egui::Painter,
    theme: &Theme,
    rect: egui::Rect,
    job: &Job,
    vis: &GraphFrameVisual,
) {
    let label = job.label();
    let view = JobFrameView {
        name: &job.name,
        tone: job.state.tone().card(),
        glyph: job.state.glyph(),
        label: &label,
    };
    paint_job_frame(painter, theme, rect, &view, vis);
}

/// 시안 `JobDetailBody`. 반환값은 행을 눌러 고른 선택 식별자다.
pub fn draw_job_body(ui: &mut egui::Ui, theme: &Theme, graph: &Graph, job: &Job) -> Option<String> {
    let run = &graph.run;
    let mut jump = None;
    ui.spacing_mut().item_spacing = egui::vec2(theme.spacing_sm.value(), theme.spacing_md.value());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        ui.label(
            egui::RichText::new(format!("{} {}", job.state.glyph(), job.label()))
                .size(caption(theme))
                .family(tasty_ui_widgets::label_font_family())
                .color(job.state.tone().label_fg(theme).to_egui()),
        );
        tag(ui, theme, "Job", TagVariant::Default, false);
    });
    if job.judgment_pending {
        body_text(
            ui,
            theme,
            "All tasks have reached a final state. The runner stopped before determining this \
             job's result. The result will be determined the next time the runner or Tasty starts.",
        );
    }
    let tasks: Vec<&Node> = graph
        .nodes
        .iter()
        .filter(|n| n.job.as_deref() == Some(job.id.as_str()))
        .collect();
    let finished = tasks.iter().filter(|n| n.status.is_final()).count();
    egui::Grid::new(("workflow_job_dl", job.id.as_str()))
        .num_columns(2)
        .spacing(egui::vec2(
            theme.spacing_md.value(),
            theme.spacing_xs.value(),
        ))
        .show(ui, |ui| {
            let when = if job.all_finished {
                "When all prerequisite jobs finish"
            } else {
                "When all prerequisite jobs succeed"
            };
            let rows = [
                ("Start condition", when.to_owned(), false),
                (
                    "Tasks",
                    format!("{finished} / {} finished", tasks.len()),
                    true,
                ),
                ("Job id", job.id.clone(), true),
            ];
            for (k, v, mono) in rows {
                ui.label(
                    egui::RichText::new(k)
                        .size(caption(theme))
                        .color(theme.text_muted().to_egui()),
                );
                let mut text = egui::RichText::new(v)
                    .size(caption(theme))
                    .color(theme.text_secondary().to_egui());
                if mono {
                    text = text.monospace();
                }
                ui.add(egui::Label::new(text).wrap());
                ui.end_row();
            }
        });
    let mut job_row = |ui: &mut egui::Ui, id: &str, state: JobState| {
        let name = run.job(id).map_or(id, |j| j.name.as_str());
        let glyph = (state.glyph(), state.tone().label_fg(theme).to_egui());
        if jump_row(ui, theme, glyph, name, state.label()).clicked() {
            jump = Some(job_key(id));
        }
    };
    if job.state == JobState::NotStarted && !job.blocking.is_empty() {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            block_label(ui, theme, "Why not started");
            body_text(
                ui,
                theme,
                "These prerequisite jobs finished without meeting the start condition, so this \
                 job and its tasks never started.",
            );
            for (id, state) in &job.blocking {
                job_row(ui, id, *state);
            }
        });
    }
    let mut task_jump = None;
    if job.state == JobState::Active && !job.waiting_on.is_empty() {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
            block_label(ui, theme, "Why still active");
            body_text(
                ui,
                theme,
                "This job stays active until all its tasks reach a final state, including those below.",
            );
            for node in job.waiting_on.iter().filter_map(|id| graph.node(id)) {
                let glyph = (node.status.glyph(), node.status.label_fg(theme).to_egui());
                if jump_row(ui, theme, glyph, &node.name, node.status.label()).clicked() {
                    task_jump = Some(node.id.clone());
                }
            }
        });
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_xs.value();
        if job.needs.is_empty() {
            block_label(ui, theme, "Depends on");
            ui.label(
                egui::RichText::new("No dependencies \u{b7} starts with the run")
                    .size(caption(theme))
                    .color(theme.text_placeholder().to_egui()),
            );
        } else {
            block_label(ui, theme, &format!("Depends on \u{b7} {}", job.needs.len()));
            for id in &job.needs {
                let state = run.job(id).map_or(JobState::Pending, |j| j.state);
                job_row(ui, id, state);
            }
        }
    });
    task_jump.or(jump)
}

mod samples;
pub use samples::{closed_run_workflow, deferred_run_workflow, run_workflow};

/// `jobs` 섹션 Spec 1 — 실행 하나: job 마다 틀, 틀 사이 needs 선.
pub fn draw_run(ui: &mut egui::Ui, theme: &Theme) {
    let graph = run_workflow();
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), RUN_STAGE_TD.value()),
            egui::Sense::hover(),
        );
        super::surface::paint(
            ui,
            theme,
            rect,
            std::slice::from_ref(&graph),
            "run-td",
            None,
            None,
        );
    });
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), RUN_STAGE_LR.value()),
            egui::Sense::hover(),
        );
        let mut selected = None;
        super::canvas::paint(
            ui,
            theme,
            rect,
            &graph,
            Orientation::LeftRight,
            &mut selected,
            true,
            None,
        );
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "frame",
                "1px · job state colour (neutral for pending, cancelled, not started) · radius 4 · clear body",
            ),
            (
                "header band",
                "job-head-height 24 · the job state's card wash · name 13 text-on-active · glyph + label 10",
            ),
            (
                "padding",
                "job-padding 12 between the frame edge and the task graph",
            ),
            (
                "layers",
                "by needs, longest path · layer-gap 32 along · sibling-gap 24 across",
            ),
            (
                "needs edge",
                "frame → frame, centre to centre · turns at the layer's far edge + 12 · depends_on colour, solid",
            ),
            ("order", "edges, then frames, then cards"),
            (
                "select",
                "header click → the job drawer · 2px selection ring on the frame",
            ),
            ("single job", "a run with one job draws its frame too"),
        ],
        &[
            TokenChip::without_color("workflow-job-head-height", "24 header band"),
            TokenChip::without_color("workflow-job-padding", "12 inside the frame"),
            TokenChip::new(
                "workflow-node-border",
                "plain frame edge",
                theme.workflow_node_border().to_egui(),
            ),
            TokenChip::new(
                "workflow-status-running-bg",
                "active header wash",
                theme.workflow_status_running_bg().to_egui(),
            ),
            TokenChip::new(
                "workflow-edge-depends",
                "needs edge",
                theme.workflow_edge_depends().to_egui(),
            ),
        ],
    );
    spec::note(
        ui,
        theme,
        "A job gets no colour of its own: each state borrows a task state's look (pending = \
         waiting, active = running, not started = skipped). The minimap keeps drawing task cards only.",
    );
}

/// 틀 하나와 그 안의 task 한 장을 캔버스 밖에 그린다. 시안의 `JobBox`.
fn job_box(ui: &mut egui::Ui, theme: &Theme, job: &Job, node: &Node, caption_text: &str) {
    let pad = theme.workflow_job_padding().value();
    let head = theme.workflow_job_head_height().value();
    let (nw, nh) = (
        theme.workflow_node_width().value(),
        theme.workflow_node_height().value(),
    );
    let size = egui::vec2(nw + 2.0 * pad, head + nh + 2.0 * pad);
    ui.allocate_ui_with_layout(
        egui::vec2(theme.workflow_detail_width().value(), ui.available_height()),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let vis = GraphFrameVisual {
                zoom: 1.0,
                selected: false,
                hovered: false,
            };
            paint_frame(ui.painter(), theme, rect, job, &vis);
            let card = egui::Rect::from_min_size(
                rect.min + egui::vec2(pad, head + pad),
                egui::vec2(nw, nh),
            );
            let node_vis = NodeVis {
                dimmed: node.status.is_dim(),
                ..NodeVis::default()
            };
            paint_card(ui, theme, card, node, node_vis);
            ui.label(
                egui::RichText::new(caption_text)
                    .size(theme.font_size_micro.value())
                    .family(tasty_ui_widgets::label_font_family())
                    .color(theme.text_muted().to_egui()),
            );
            let run = Run {
                jobs: vec![job.clone()],
                open: true,
            };
            tip(ui, theme, &run.hover_text(0));
        },
    );
}

/// 펼쳐 보인 툴팁 문구.
fn tip(ui: &mut egui::Ui, theme: &Theme, text: &str) {
    egui::Frame::NONE
        .fill(theme.surface_raised().to_egui())
        .stroke(egui::Stroke::new(
            theme.border_width.value(),
            theme.border_strong().to_egui(),
        ))
        .corner_radius(theme.corner_radius_sm.value())
        .inner_margin(theme.spacing_sm.value())
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .size(caption(theme))
                        .color(theme.text_primary().to_egui()),
                )
                .wrap(),
            );
        });
}

/// `jobs` 섹션 Spec 2 — job 상태 여섯과 미뤄진 결과.
pub fn draw_job_states(ui: &mut egui::Ui, theme: &Theme) {
    let step = |status: Status| {
        let mut n = super::node::sample(status, "task:step", Some("12s"));
        n.job = Some("test".into());
        n
    };
    let mut pending = Job::new("publish", JobState::Pending, &["build"]);
    pending.name = "publish".into();
    let mut pending_task = step(Status::Waiting);
    pending_task.job = Some("publish".into());
    pending_task.job_pending = true;
    pending_task.dur = None;
    let mut not_started = Job::new("site", JobState::NotStarted, &["docs"]);
    not_started.blocking = vec![("docs".into(), JobState::Failed)];
    let mut skipped = step(Status::Skipped);
    skipped.job = Some("site".into());
    skipped.skip = Some(Skip::JobNotStarted);
    skipped.dur = None;
    let mut deferred = Job::new("test", JobState::Active, &[]);
    deferred.judgment_pending = true;
    let cases = [
        ("pending", pending, pending_task),
        (
            "active",
            Job::new("test", JobState::Active, &[]),
            step(Status::Running),
        ),
        (
            "succeeded",
            Job::new("test", JobState::Succeeded, &[]),
            step(Status::Succeeded),
        ),
        (
            "failed",
            Job::new("test", JobState::Failed, &[]),
            step(Status::Failed),
        ),
        (
            "cancelled",
            Job::new("test", JobState::Cancelled, &[]),
            step(Status::Cancelled),
        ),
        ("not_started", not_started, skipped),
        ("active · result pending", deferred, step(Status::Succeeded)),
    ];
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (caption_text, job, node) in &cases {
            job_box(ui, theme, job, node, caption_text);
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "pending",
                "waiting look · ◦ · PENDING · why: Waiting for {jobs}",
            ),
            ("active", "running look · ◑ · ACTIVE"),
            ("succeeded · failed · cancelled", "the task's look"),
            (
                "not started",
                "skipped look · ⊘ · NOT STARTED · its tasks are skipped (job_not_started)",
            ),
            (
                "deferred result",
                "label + “ · RESULT PENDING” · why: the runner stopped before deciding · drawer notice",
            ),
            ("edge", "neutral for pending, cancelled, not started"),
        ],
        &[],
    );
}

/// job 상세 여럿을 나란히.
fn panels(ui: &mut egui::Ui, theme: &Theme, items: &[(&Graph, &str)], height: f32, salt: &str) {
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        egui::ScrollArea::horizontal()
            .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
            .id_salt(("workflow_job_panels", salt))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (graph, id) in items {
                        ui.push_id((salt, *id, graph.runner.running), |ui| {
                            draw_docked(
                                ui,
                                theme,
                                graph,
                                id,
                                egui::vec2(theme.workflow_detail_width().value(), height),
                            );
                        });
                    }
                });
            });
    });
}

/// `jobs` 섹션 Spec 3 — 선택한 job: 시작 조건, 시작하지 않은 이유, 아직 활성인 이유.
pub fn draw_job_drawer(ui: &mut egui::Ui, theme: &Theme) {
    let run = run_workflow();
    let deferred = deferred_run_workflow();
    panels(
        ui,
        theme,
        &[
            (&run, "job:publish"),
            (&run, "job:site"),
            (&run, "job:notify"),
            (&run, "job:test"),
            (&deferred, "job:test"),
        ],
        JOB_DRAWER_HEIGHT.value(),
        "drawer",
    );
    spec::meta(
        ui,
        theme,
        &[
            ("head", "job name · close"),
            (
                "state line",
                "glyph + label in the job's label ink · Tag Job",
            ),
            ("deferred result", "secondary caption, above the rows"),
            (
                "rows",
                "Start condition · Tasks {final} / {total} finished · Job id (mono)",
            ),
            (
                "why not started",
                "caption · one sentence · the blocking jobs (glyph, name, state), rows jump to the job",
            ),
            (
                "why still active",
                "caption · one sentence · the tasks not final (glyph, name, state), rows jump to the task",
            ),
            (
                "depends on",
                "the needed jobs, count after the caption · none: a placeholder line",
            ),
        ],
        &[TokenChip::new(
            "workflow-detail-bg",
            "drawer",
            theme.workflow_detail_bg().to_egui(),
        )],
    );
}

/// `jobs` 섹션 Spec 4 — 아직 열리지 않은 job 의 task, 시작하지 않은 job 의 task.
pub fn draw_job_tasks(ui: &mut egui::Ui, theme: &Theme) {
    let run = run_workflow();
    let pick = |id: &str| run.node(id).cloned().expect("sample task");
    super::input::tip_cases(
        ui,
        theme,
        &[
            (pick("p_upload"), "task of a pending job"),
            (pick("s_deploy"), "skipped · job_not_started"),
        ],
    );
    panels(
        ui,
        theme,
        &[(&run, "p_upload"), (&run, "s_deploy")],
        TASK_DRAWER_HEIGHT.value(),
        "tasks",
    );
    spec::meta(
        ui,
        theme,
        &[
            (
                "pending job's task",
                "waiting card, unchanged · why: Waiting for job {} to start · drawer note",
            ),
            (
                "job_not_started",
                "skipped card, dimmed · label JOB NOT STARTED · why: Job {} did not start · drawer note",
            ),
            (
                "skip labels",
                "NOT SELECTED · SKIPPED · JOB NOT STARTED: one card, three labels",
            ),
        ],
        &[],
    );
}

/// `jobs` 섹션 Spec 5 — job 결과를 읽는 선(`from_job`)과 상세의 의존 행.
pub fn draw_from_job(ui: &mut egui::Ui, theme: &Theme) {
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        let cases = [
            (
                "binding",
                "binds input",
                theme.workflow_edge_binding(),
                Rel::Binding.dash(),
            ),
            (
                "from_job",
                "job result",
                theme.workflow_edge_from_job(),
                Some(FROM_JOB_DASH),
            ),
        ];
        for (key, label, color, dash) in cases {
            let look = super::edges::EdgeLook {
                color: color.to_egui(),
                ink: color.to_egui(),
                dash,
                width: theme.workflow_edge_width(),
            };
            super::edges::specimen(ui, theme, look, key, Some(label));
        }
    });
    let run = run_workflow();
    panels(
        ui,
        theme,
        &[(&run, "p_upload")],
        FROM_JOB_DRAWER_HEIGHT.value(),
        "from_job",
    );
    spec::meta(
        ui,
        theme,
        &[
            ("relation", "from_job · job → task"),
            ("dash", "8 2 2 2 2 2 · workflow-edge-dash-from-job"),
            ("colour", "workflow-edge-from-job → workflow-edge-binding"),
            (
                "route",
                "turns in the gaps between layers, on its own lane (+20, then +8 each) · keeps 8 from every stretch beside it and from every frame it passes · enters the task straight, under the target header",
            ),
            (
                "dead path",
                "only into a task that will not run (skipped, cancelled) · a failed job's result is still read",
            ),
            (
                "drawer row",
                "the job's glyph and name · relation “job result” · jumps to the job",
            ),
        ],
        &[
            TokenChip::new(
                "workflow-edge-from-job",
                "→ workflow-edge-binding",
                theme.workflow_edge_from_job().to_egui(),
            ),
            TokenChip::without_color("workflow-edge-dash-from-job", "8 2 2 2 2 2"),
            TokenChip::without_color("workflow-edge-lane-needs", "12"),
            TokenChip::without_color("workflow-edge-lane-from-job", "20"),
            TokenChip::without_color("workflow-edge-port-gap", "8"),
            TokenChip::without_color("workflow-edge-frame-gap", "8"),
            TokenChip::without_color("workflow-edge-lane-step", "8"),
        ],
    );
}

/// job 결과를 읽는 선의 파선. 토큰 `workflow-edge-dash-from-job` 와 같아야 하며 `dash_tokens` 시험이 대조한다.
pub const FROM_JOB_DASH: &[f32] = &[8.0, 2.0, 2.0, 2.0, 2.0, 2.0];

/// `jobs` 섹션 Spec 6 — 목록 행과 헤더: 실행의 job 수.
pub fn draw_rows_and_header(ui: &mut egui::Ui, theme: &Theme) {
    let entries = super::rows::entries();
    spec::stage(ui, theme, StageVariant::Tight, |ui| {
        let width = ui.available_width();
        super::rows::list(ui, theme, &entries, width, "run-rows");
    });
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (graph, w, salt) in [
            (run_workflow(), HEADER_WIDE.value(), "header-wide"),
            (run_workflow(), HEADER_NARROW.value(), "header-narrow"),
            (closed_run_workflow(), HEADER_WIDE.value(), "header-closed"),
        ] {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(w, HEADER_STAGE_HEIGHT.value()),
                egui::Sense::hover(),
            );
            super::surface::paint(
                ui,
                theme,
                rect,
                std::slice::from_ref(&graph),
                salt,
                None,
                None,
            );
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "run counter",
                "row: {done}/{total} jobs · header: {done} / {total} jobs done · + “ · {n} not started” when n > 0",
            ),
            (
                "done",
                "final jobs: succeeded · failed · cancelled · not started",
            ),
            (
                "run state",
                "after the counter · “ · open” or “ · closed” · the run's own value, separate from the job counts",
            ),
            ("needs input", "counts node, declared and provider waits"),
        ],
        &[],
    );
}

/// `input` 섹션 Spec 4 — 좁은 화면: 상세가 캔버스를 덮고 헤더가 두 줄이 된다.
pub fn draw_narrow(ui: &mut egui::Ui, theme: &Theme) {
    let graph = run_workflow();
    super::window::narrow_input(ui, theme);
    super::input::languages(ui, theme);
    spec::stage(ui, theme, StageVariant::Wrap, |ui| {
        for (w, h, salt, selected) in [
            (
                NARROW_INPUT_WIDTH.value(),
                NARROW_INPUT_HEIGHT.value(),
                "narrow-input",
                "r_check",
            ),
            (
                NARROW_JOB_WIDTH.value(),
                NARROW_JOB_HEIGHT.value(),
                "narrow-job",
                "job:site",
            ),
        ] {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
            super::surface::paint(
                ui,
                theme,
                rect,
                std::slice::from_ref(&graph),
                salt,
                Some(selected),
                None,
            );
        }
    });
    spec::meta(
        ui,
        theme,
        &[
            (
                "320px popup",
                "The runner badge wraps below the zoom controls.",
            ),
            ("drawer", "covers the canvas below 480 · beside it from 480"),
            (
                "header",
                "two rows below 640 · the job count stays in the identity row",
            ),
            (
                "question · command",
                "wrap inside the drawer width, never cut",
            ),
        ],
        &[],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시안 `jobTitle`·`workflowHeaderCount` 와 같은 문구.
    #[test]
    fn job_hover_and_counts_match_the_design() {
        let g = run_workflow();
        let run = &g.run;
        let at = |id: &str| run.jobs.iter().position(|j| j.id == id).unwrap();
        assert_eq!(
            run.hover_text(at("publish")),
            "publish \u{2014} Pending\nWhy: Waiting for test, review"
        );
        assert_eq!(
            run.hover_text(at("test")),
            "test \u{2014} Active\nWhy: Unfinished tasks \u{b7} 1"
        );
        assert_eq!(
            run.header_count(),
            "3 / 7 jobs done \u{b7} 1 not started \u{b7} open"
        );
        assert_eq!(run.row_count(), "3/7 jobs");
        assert_eq!(run.count_suffix(), " \u{b7} 1 not started \u{b7} open");
        let closed = closed_run_workflow();
        assert_eq!(
            closed.run.header_count(),
            "7 / 7 jobs done \u{b7} 1 not started \u{b7} closed"
        );
        assert!(closed.nodes.iter().all(|n| n.status.is_final()));
    }

    /// needs 선은 뒤 job 이 그 선으로 열릴 수 없을 때만 흐리다.
    #[test]
    fn only_a_blocking_needs_edge_recedes() {
        let g = run_workflow();
        let run = &g.run;
        let at = |id: &str| run.jobs.iter().position(|j| j.id == id).unwrap();
        assert!(run.needs_blocked(at("docs"), at("site")));
        assert!(!run.needs_blocked(at("docs"), at("notify")));
        assert!(!run.needs_blocked(at("build"), at("test")));
        let shape = run.shape(&g);
        assert_eq!(shape.from_job.len(), 3);
        assert_eq!(
            shape.jobs[at("publish")].needs,
            vec![at("test"), at("review")]
        );
    }
}
