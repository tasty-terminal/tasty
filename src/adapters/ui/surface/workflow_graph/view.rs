//! surface별 workflow 조회 상태와 공통 그래프 뷰 상태.
//! 보이는 surface만 다음 조회 시각을 내보내고 호스트가 나머지 타이머를 취소한다.
//! 이동·배율·선택·레이아웃 캐시는 공통 [`GraphView`]가 가진다.

use crate::remote::graph_hop::run_rows::pick_target;
use crate::runtime::engine::engine_read::EngineRead;
use crate::runtime::workflow_query::{HostRef, HostWorkflows, WorkflowScope};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use tasty_dag_layout::{LayoutConfig, Orientation};
use tasty_model::{SurfaceId, WorkflowDirection, WorkflowGraphSurface};
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::GraphView;

use tasty_workflow_runtime::view::WorkflowRun;

use super::super::graph_source::GraphSource;
use super::model::{RunnerBadgeData, WorkflowData, WorkflowListEntry, WorkflowStatus, build_graph};

/// workflow 데이터 조회 주기.
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// surface와 팝업이 공유하는 관찰 대상. 읽을 호스트는 데이터 조회 시 별도로 받는다.
pub struct WorkflowTarget<'a> {
    /// 보고 있는 workflow. 헤더 드롭다운 선택이 여기 반영된다.
    pub workflow_id: &'a mut Option<String>,
    /// 레이어 진행 방향. 방향 토글이 여기 반영된다.
    pub direction: &'a mut WorkflowDirection,
}

/// 이번 프레임에 어떤 workflow surface 가 무엇을 보고 있는지 — 렌더 루프 진입 **전에**
/// 수집해 폴링에 넘긴다(루프 안에서는 `engine` 을 재차입할 수 없다).
#[derive(Debug, Clone)]
pub struct WorkflowPollRequest {
    pub surface_id: SurfaceId,
    pub workflow_id: Option<String>,
}

impl WorkflowPollRequest {
    pub fn from_surface(panel: &WorkflowGraphSurface) -> Self {
        Self {
            surface_id: panel.id,
            workflow_id: panel.workflow_id.clone(),
        }
    }
}

/// workflow 데이터 소스 — 조회 주기·취소·마지막 결과. 화면 상태는 모른다.
#[derive(Default)]
pub struct WorkflowGraphSource {
    /// 마지막 폴링 결과. `None` 이면 아직 한 번도 읽지 않았다.
    pub data: Option<WorkflowData>,
    /// 마지막 폴링 시각 — [`POLL_INTERVAL`] 게이트.
    last_poll: Option<Instant>,
    query: Option<crate::runtime::workflow_query::WorkflowQuery>,
    target: Option<(HostRef, Option<String>)>,
    surface_activation: Option<u64>,
    /// 폴링이 실패했을 때의 사유(스토어 에러). 화면 하단에 조용히 표시한다.
    pub error: Option<String>,
}

/// workflow 조회 대상. 호스트와 (지정했다면) 실행 id.
#[derive(Clone, Copy)]
pub(crate) struct WorkflowSourceTarget<'a> {
    pub host: HostRef,
    pub workflow_id: Option<&'a str>,
}

impl WorkflowGraphSource {
    pub(super) fn remote(&self) -> bool {
        matches!(self.target, Some((HostRef::Mirror(_), _)))
    }

    /// 이 프레임에 새로 읽어야 하는지.
    fn is_stale(&self, now: Instant) -> bool {
        self.last_poll
            .is_none_or(|t| now.duration_since(t) >= POLL_INTERVAL)
    }
}

impl GraphSource for WorkflowGraphSource {
    type Target<'a> = WorkflowSourceTarget<'a>;

    /// 다음 폴링 시각. 아직 한 번도 안 읽었으면 `None`(= 즉시 읽어야 함).
    /// 호스트가 이 값을 `Tick::WorkflowGraph` 데드라인으로 쓴다.
    fn next_poll_at(&self) -> Option<Instant> {
        if self.query.as_ref().is_some_and(|query| query.is_pending()) {
            Some(Instant::now() + POLL_INTERVAL)
        } else {
            self.last_poll.map(|t| t + POLL_INTERVAL)
        }
    }

    /// surface와 팝업이 공유하는 주기별 데이터 조회.
    fn poll_if_stale(&mut self, engine: &EngineRead<'_>, target: WorkflowSourceTarget<'_>) {
        let WorkflowSourceTarget { host, workflow_id } = target;
        let now = Instant::now();
        let source = engine.workflow_source();
        let target = (host, workflow_id.map(str::to_owned));
        if self.target.as_ref() != Some(&target)
            || self
                .query
                .as_ref()
                .is_some_and(|query| !source.matches(query))
        {
            self.invalidate_poll();
            self.data = None;
            self.error = None;
            self.target = Some(target);
        }
        if let Some(result) = self.query.as_mut().and_then(|query| query.poll(source)) {
            self.last_poll = Some(now);
            match result.and_then(|snapshots| {
                snapshots
                    .into_iter()
                    .find_map(|(read, workflows)| (read == host).then_some(workflows))
                    .ok_or_else(|| "Workflow host missing from result".into())
            }) {
                Ok(workflows) => {
                    self.error = None;
                    self.data = Some(present(&workflows, workflow_id));
                }
                Err(error) => {
                    tracing::warn!(target: "tasty::workflow", "workflow poll failed: {error}");
                    if error.clears_last_result() {
                        self.data = None;
                    }
                    self.error = Some(read_error_text(&error));
                }
            }
        }
        if self.query.as_ref().is_none_or(|query| !query.is_pending()) && self.is_stale(now) {
            let mirrors = match host {
                HostRef::Local => Vec::new(),
                HostRef::Mirror(workspace) => vec![workspace],
            };
            self.query = Some(source.request(
                host == HostRef::Local,
                mirrors,
                WorkflowScope::Run {
                    run_id: workflow_id.map(str::to_owned),
                },
            ));
            self.last_poll = Some(now);
        }
    }

    /// 보고 있던 workflow 가 바뀌었으니 다음 프레임에 곧바로 다시 읽는다.
    /// (popup 의 목록→디테일 진입처럼 500ms 를 기다릴 이유가 없는 전환용.)
    fn invalidate_poll(&mut self) {
        self.query = None;
        self.last_poll = None;
    }
}

pub(crate) fn read_error_text(error: &crate::runtime::workflow_query::ReadError) -> String {
    use crate::runtime::workflow_query::ReadError;
    use tasty_ipc::graph_hop::Gap;
    let ReadError::Remote(reason) = error else {
        return error.to_string();
    };
    let key = match reason {
        Gap::Unsupported => "graph.remote_unsupported_hint_no_host",
        Gap::Disconnected => "child_graph.gap.disconnected_note",
        Gap::Timeout => "child_graph.gap.timeout_note",
        Gap::Limit => "workflow_list.read_limit",
        Gap::Pending => "child_graph.gap.pending_note",
        Gap::Gone => "child_graph.gap.gone_note",
        Gap::Refused => "child_graph.gap.refused_note",
        Gap::Stale | Gap::Malformed => "child_graph.gap.unverified_note",
    };
    crate::i18n::t(key).to_owned()
}

/// workflow 그래프 하나 — 데이터 소스와 공통 그래프 뷰 상태의 쌍. surface와 팝업이 같이 쓴다.
#[derive(Default)]
pub struct WorkflowGraphView {
    pub source: WorkflowGraphSource,
    pub canvas: GraphView,
    pub(super) answers: super::answer::Answers,
    pub(super) answer_focused: bool,
}

impl WorkflowGraphView {
    pub(crate) fn text_input_active(&self) -> bool {
        self.answer_focused
    }

    pub(crate) fn clear_input_focus(&mut self) {
        self.answer_focused = false;
    }

    /// surface 세대가 바뀌면(닫혔다 다시 열림·교체) 소스와 화면 상태를 함께 버린다.
    fn bind_surface_activation(&mut self, activation: Option<u64>) {
        if self.source.surface_activation != activation {
            *self = Self::default();
            self.source.surface_activation = activation;
        }
    }
}

/// surface id 로 keying 하는 뷰 스토어. `MainViewState` 가 보유한다.
#[derive(Default)]
pub struct WorkflowGraphViewStore {
    views: HashMap<SurfaceId, WorkflowGraphView>,
    /// 직전 [`Self::poll`] 이 받은 = **이번 프레임에 실제로 보인** surface 들.
    /// 폴링 타이머는 이 집합에만 걸린다(보이지 않으면 예약 없음).
    visible: Vec<SurfaceId>,
}

impl WorkflowGraphViewStore {
    pub(crate) fn cached_surfaces(&self) -> impl Iterator<Item = SurfaceId> + '_ {
        self.views.keys().copied()
    }

    pub(crate) fn text_input_active(&self, sid: SurfaceId) -> bool {
        self.views
            .get(&sid)
            .is_some_and(WorkflowGraphView::text_input_active)
    }

    pub(crate) fn drawer_open(&self, sid: SurfaceId) -> bool {
        self.views
            .get(&sid)
            .is_some_and(|v| v.canvas.selected.is_some())
    }

    pub fn get_or_init(&mut self, surface_id: SurfaceId) -> &mut WorkflowGraphView {
        self.views.entry(surface_id).or_default()
    }

    /// 닫힌 surface의 상태와 조회 예약 대상을 함께 지운다.
    pub fn drop_view(&mut self, surface_id: SurfaceId) {
        self.views.remove(&surface_id);
        self.visible.retain(|s| *s != surface_id);
    }

    /// 보이는 뷰의 다음 조회 시각. 호스트는 여기에 없는 타이머를 취소한다.
    pub fn pending_poll_deadlines(&self, now: Instant) -> Vec<(SurfaceId, Instant)> {
        self.visible
            .iter()
            .filter_map(|sid| {
                let v = self.views.get(sid)?;
                Some((*sid, v.source.next_poll_at().unwrap_or(now)))
            })
            .collect()
    }

    /// 렌더링의 engine 대여가 시작되기 전에 보이는 workflow 데이터를 읽는다.
    pub fn poll(&mut self, engine: &EngineRead<'_>, requests: &[WorkflowPollRequest]) {
        self.note_visible(requests);
        for req in requests {
            let view = self.views.entry(req.surface_id).or_default();
            view.bind_surface_activation(
                engine
                    .core
                    .find_surface_by_id(req.surface_id)
                    .and_then(|surface| surface.activation_generation),
            );
            // mirror 안의 surface 는 그 mirror 가 보여 주는 호스트를 본다.
            let host = engine
                .mirror_workspace_of(req.surface_id)
                .map_or(HostRef::Local, HostRef::Mirror);
            view.source.poll_if_stale(
                engine,
                WorkflowSourceTarget {
                    host,
                    workflow_id: req.workflow_id.as_deref(),
                },
            );
        }
    }

    /// 보이는 대상 목록을 교체한다. 모두 숨겨진 프레임도 빈 requests로 호출해야
    /// 이전 대상의 타이머가 다시 등록되지 않는다.
    fn note_visible(&mut self, requests: &[WorkflowPollRequest]) {
        for (id, view) in &mut self.views {
            view.clear_input_focus();
            if !requests.iter().any(|request| request.surface_id == *id) {
                view.source.query = None;
            }
        }
        self.visible.clear();
        self.visible.extend(requests.iter().map(|r| r.surface_id));
    }
}

/// Build presentation from a completed App read; no storage access occurs here.
fn present(host: &HostWorkflows, workflow_id: Option<&str>) -> WorkflowData {
    let (running, crashed) = host.runner;
    let workflows: Vec<WorkflowListEntry> = host
        .rows
        .iter()
        .map(|row| WorkflowListEntry {
            id: row.run_id.clone(),
            name: row.name().to_string(),
            rollup: row.slots.rollup(),
            task_count: row.slots.total(),
        })
        .collect();

    let chosen = shown_run(host, workflow_id);
    let target_missing = workflow_id.is_some() && chosen.is_none();
    let current = chosen.map(|run| build_graph(run, &host.task_runs, &host.task_defs));

    let runner = current
        .as_ref()
        .map(|g| RunnerBadgeData {
            running,
            crashed,
            ready: g
                .nodes
                .iter()
                .filter(|n| n.status == WorkflowStatus::Ready)
                .count(),
            running_count: g
                .nodes
                .iter()
                .filter(|n| n.status == WorkflowStatus::Running && !n.is_held())
                .count(),
            waiting_count: g
                .nodes
                .iter()
                .filter(|n| n.status == WorkflowStatus::Waiting || n.is_held())
                .count(),
        })
        .unwrap_or(RunnerBadgeData {
            running,
            crashed,
            ..RunnerBadgeData::default()
        });

    WorkflowData {
        workflows,
        current,
        runner,
        target_missing,
    }
}

/// 지정한 workflow가 없으면 대체하지 않는다. 미지정이면 실행 중인 것, 그다음 최근 갱신한 것을 고른다. 원격 호스트는
/// 스스로 고른 실행 하나만 보내므로, 고른 행의 실행이 없으면 받은 것을 쓴다.
fn shown_run<'a>(host: &'a HostWorkflows, workflow_id: Option<&str>) -> Option<&'a WorkflowRun> {
    let run_of = |id: &str| host.runs.iter().find(|run| run.run_id == id);
    match workflow_id {
        Some(id) => run_of(id),
        None => pick_target(&host.rows)
            .and_then(|row| run_of(&row.run_id))
            .or(host.runs.first()),
    }
}

/// 테마 토큰 → 레이아웃 설정. 이 crate 는 `Theme` 를 모르므로 여기서 주입한다.
pub fn layout_config(theme: &Theme, direction: WorkflowDirection) -> LayoutConfig {
    LayoutConfig {
        orientation: match direction {
            WorkflowDirection::LeftRight => Orientation::LeftRight,
            WorkflowDirection::TopDown => Orientation::TopDown,
        },
        node_size: (theme.workflow_node_width(), theme.workflow_node_height()),
        layer_gap: theme.workflow_layer_gap(),
        sibling_gap: theme.workflow_sibling_gap(),
        run: tasty_ui_widgets::run_layout_config(theme),
        ..LayoutConfig::default()
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::fixtures::chain;
    use super::*;
    use crate::runtime::workflow_query::fixtures::{card, host, run, slot};
    use tasty_agent::TaskState;

    fn target(workflow_id: Option<&str>) -> WorkflowSourceTarget<'_> {
        WorkflowSourceTarget {
            host: HostRef::Local,
            workflow_id,
        }
    }

    fn req(surface_id: SurfaceId) -> WorkflowPollRequest {
        WorkflowPollRequest {
            surface_id,
            workflow_id: None,
        }
    }

    #[test]
    fn changing_workflow_target_discards_the_old_read_and_same_target_failure_keeps_its_snapshot() {
        let (_, engine) = crate::state::tests::test_state();
        let mut view = WorkflowGraphSource::default();
        view.poll_if_stale(&engine.read(), target(Some("first")));
        let old = engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap();
        view.poll_if_stale(&engine.read(), target(Some("second")));
        assert!(!old.is_live());
        old.complete(Err("stale first result".into()));
        let current = engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap();
        current.complete(Ok(HostWorkflows::default()));
        view.poll_if_stale(&engine.read(), target(Some("second")));
        assert!(view.error.is_none());
        assert!(view.data.is_some());
        view.invalidate_poll();
        view.poll_if_stale(&engine.read(), target(Some("second")));
        engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap()
            .complete(Err("current store error".into()));
        view.poll_if_stale(&engine.read(), target(Some("second")));
        assert_eq!(view.error.as_deref(), Some("current store error"));
        assert!(view.data.is_some());
    }

    /// 시간을 넘긴 원격 조회는 마지막 그래프를 남기고, 끊김·거절처럼 대상을 읽을 수 없는 실패는 지운다.
    #[test]
    fn a_timed_out_remote_read_keeps_the_graph_and_other_remote_failures_clear_it() {
        use crate::runtime::workflow_query::{LocalResult, ReadError};
        use tasty_ipc::graph_hop::Gap;
        let (_, engine) = crate::state::tests::test_state();
        let read = |view: &mut WorkflowGraphSource, result: LocalResult| {
            view.invalidate_poll();
            view.poll_if_stale(&engine.read(), target(None));
            engine
                .runtime
                .workflow_reads
                .take(engine.journal_binding.as_ref())
                .unwrap()
                .complete(result);
            view.poll_if_stale(&engine.read(), target(None));
        };
        for (reason, kept) in [
            (Gap::Timeout, true),
            (Gap::Disconnected, false),
            (Gap::Unsupported, false),
            (Gap::Refused, false),
            (Gap::Gone, false),
            (Gap::Stale, false),
            (Gap::Malformed, false),
            (Gap::Limit, false),
        ] {
            let mut view = WorkflowGraphSource::default();
            read(&mut view, Ok(HostWorkflows::default()));
            assert!(view.data.is_some());
            read(&mut view, Err(ReadError::Remote(reason)));
            assert_eq!(view.data.is_some(), kept, "{reason:?}");
            assert!(view.error.is_some(), "{reason:?}");
        }
    }

    #[test]
    fn retired_host_and_replaced_activation_clear_display_and_cancel_pending_reads() {
        let (_, engine) = crate::state::tests::test_state();
        let mut view = WorkflowGraphView::default();
        view.bind_surface_activation(Some(1));
        view.source.poll_if_stale(&engine.read(), target(None));
        engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap()
            .complete(Ok(HostWorkflows::default()));
        view.source.poll_if_stale(&engine.read(), target(None));
        assert!(view.source.data.is_some());
        view.source.invalidate_poll();
        view.source.poll_if_stale(&engine.read(), target(None));
        engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap()
            .complete(Err(crate::runtime::workflow_query::ReadError::Retired));
        view.source.poll_if_stale(&engine.read(), target(None));
        assert!(view.source.data.is_none());
        view.source.invalidate_poll();
        view.source.poll_if_stale(&engine.read(), target(None));
        let old = engine
            .runtime
            .workflow_reads
            .take(engine.journal_binding.as_ref())
            .unwrap();
        view.canvas.selected = Some("old-task".into());
        view.bind_surface_activation(Some(2));
        assert!(!old.is_live());
        assert!(view.canvas.selected.is_none());
        assert!(view.source.query.is_none());
    }

    #[test]
    fn dropping_a_view_removes_it_from_the_poll_deadlines() {
        let now = Instant::now();
        let mut store = WorkflowGraphViewStore::default();
        store.get_or_init(7);
        store.note_visible(&[req(7)]);
        assert_eq!(store.pending_poll_deadlines(now).len(), 1);

        store.drop_view(7);
        assert!(
            store.pending_poll_deadlines(now).is_empty(),
            "닫힌 뷰가 폴링 예약을 남기면 누수가 된다"
        );
    }

    /// 닫히지 않고 배경으로 간 뷰는 상태를 남기되 조회 예약에서는 제외한다.
    #[test]
    fn a_frame_with_no_visible_workflow_view_clears_the_poll_deadlines() {
        let now = Instant::now();
        let mut store = WorkflowGraphViewStore::default();
        store.get_or_init(7);
        store.note_visible(&[req(7)]);
        assert_eq!(store.pending_poll_deadlines(now).len(), 1);

        store.note_visible(&[]);
        assert!(store.pending_poll_deadlines(now).is_empty());
        assert!(
            store.views.contains_key(&7),
            "배경으로 밀렸을 뿐 닫힌 게 아니다 — 뷰 상태는 보존한다"
        );
    }

    #[test]
    fn only_the_views_visible_this_frame_keep_their_deadlines() {
        let now = Instant::now();
        let mut store = WorkflowGraphViewStore::default();
        store.get_or_init(7);
        store.get_or_init(9);
        store.note_visible(&[req(7), req(9)]);
        assert_eq!(store.pending_poll_deadlines(now).len(), 2);

        store.note_visible(&[req(9)]);
        let due = store.pending_poll_deadlines(now);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, 9);
    }

    #[test]
    fn poll_deadline_advances_after_a_read() {
        let now = Instant::now();
        let mut view = WorkflowGraphSource::default();
        assert_eq!(view.next_poll_at(), None, "미폴링 = 즉시");
        view.last_poll = Some(now);
        assert_eq!(view.next_poll_at(), Some(now + POLL_INTERVAL));
    }

    #[test]
    fn explicit_target_is_never_silently_substituted() {
        let mut busy = run("one", vec![("job", vec![slot("a", Some("tr-1"))])]);
        busy.created_at = 10;
        let mut idle = run("two", vec![("job", vec![slot("a", None)])]);
        idle.created_at = 20;
        let running = || vec![card("tr-1", TaskState::Running)];
        let id = |host: &HostWorkflows, target| shown_run(host, target).map(|r| r.run_id.clone());
        let both = host(vec![busy, idle.clone()], running());
        assert_eq!(id(&both, Some("two")).as_deref(), Some("two"));
        assert_eq!(id(&both, Some("gone")), None);
        assert_eq!(id(&both, None).as_deref(), Some("one"));
        let mut older = idle.clone();
        older.run_id = "older".into();
        older.created_at = 5;
        let waiting = host(vec![older, idle], Vec::new());
        assert_eq!(id(&waiting, None).as_deref(), Some("two"));
        assert_eq!(id(&HostWorkflows::default(), None), None);
        // 원격 호스트가 고른 실행의 행이 목록에 없어도 받은 실행을 보인다.
        let sent = HostWorkflows {
            rows: Vec::new(),
            ..waiting
        };
        assert_eq!(id(&sent, None).as_deref(), Some("older"));
    }

    /// 상태만 바뀌면 레이아웃 캐시 키는 유지한다.
    #[test]
    fn shape_key_ignores_task_state() {
        let lr = LayoutConfig::default();
        let key = |data: &WorkflowData, cfg: &LayoutConfig| {
            tasty_ui_widgets::graph_shape_key(data.current.as_ref(), cfg)
        };
        let waiting = key(
            &chain(
                "test",
                &[
                    ("a", WorkflowStatus::Waiting),
                    ("b", WorkflowStatus::Waiting),
                ],
            ),
            &lr,
        );

        for state in [
            WorkflowStatus::Ready,
            WorkflowStatus::Running,
            WorkflowStatus::Succeeded,
            WorkflowStatus::Failed,
            WorkflowStatus::Cancelled,
            WorkflowStatus::Skipped,
            WorkflowStatus::Unknown,
        ] {
            assert_eq!(
                key(
                    &chain("test", &[("a", state), ("b", WorkflowStatus::Running)]),
                    &lr
                ),
                waiting,
                "state {state:?} 가 레이아웃 캐시를 무효화했다"
            );
        }

        let three = chain(
            "test",
            &[
                ("a", WorkflowStatus::Waiting),
                ("b", WorkflowStatus::Waiting),
                ("c", WorkflowStatus::Waiting),
            ],
        );
        assert_ne!(key(&three, &lr), waiting);

        let two = chain(
            "test",
            &[
                ("a", WorkflowStatus::Waiting),
                ("b", WorkflowStatus::Waiting),
            ],
        );
        assert_eq!(key(&two, &lr), waiting);
        let td = LayoutConfig {
            orientation: Orientation::TopDown,
            ..LayoutConfig::default()
        };
        assert_ne!(key(&two, &td), waiting);
        let wider = LayoutConfig {
            layer_gap: lr.layer_gap + tasty_type_geometry::length::LogicalPx(8.0),
            ..LayoutConfig::default()
        };
        assert_ne!(key(&two, &wider), waiting);
    }
}
