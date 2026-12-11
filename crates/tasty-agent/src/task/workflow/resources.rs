//! job 이 이름을 붙여 돌려주는 리소스. 지금 대상은 agent task 가 연 세션(surface) 하나다.
//!
//! 선언은 `resources: {이름: {opened_by, closed_by}}` 다. 제출 때 정상 종료 경로(전이 분기의 조합)를
//! 엔진의 readiness 규칙 그대로 따라가 이름별 예상(`always`·`on_paths`·`none`)을 정하고, job 이
//! 종결될 때 실제로 남은 세션을 결과 문서 `resources` 에 싣는다. 예상과 실제가 다르면 그 항목에
//! `info` 를 붙인다. `info` 는 job 의 성공·실패를 바꾸지 않는다.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::run::check_result_name;
use crate::task::agent::{self, AgentSession};
use crate::task::graph::{Readiness, TaskGraph};
use crate::task::route::{NoMatch, RouteDecision, SkipReason, TransitionMode, Transitions};
use crate::task::{Task, TaskCommand, TaskId, TaskState};

/// job 하나가 선언할 수 있는 리소스 이름 수.
pub const MAX_RESOURCES: usize = 16;
/// 예상을 계산할 때 따라가는 정상 종료 경로 수의 상한. 넘으면 제출을 거절한다.
pub const MAX_PATHS: usize = 1024;
/// `on_paths` 예상에 싣는 경로 수.
pub const MAX_LISTED_PATHS: usize = 8;

/// 리소스 선언 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceSpec {
    /// 세션을 여는 agent task(`session.kind = new`).
    pub opened_by: TaskId,
    /// 실행되면 그 세션을 닫는 task. 없으면 세션은 늘 호출자에게 남는다.
    #[serde(default)]
    pub closed_by: Vec<TaskId>,
}

/// 정상 종료 경로에서 리소스가 남는지에 대한 예상.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expected {
    /// 모든 경로에서 남는다.
    Always,
    /// 일부 경로에서만 남는다.
    OnPaths,
    /// 어느 경로에서도 남지 않는다.
    None,
}

/// 전이 task 하나가 고른 대상.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathStep {
    pub task: TaskId,
    pub to: Vec<TaskId>,
}

/// 머리 레코드에 싣는 리소스 선언과 제출 때 계산한 예상.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourcePlan {
    pub opened_by: TaskId,
    pub closed_by: Vec<TaskId>,
    pub expected: Expected,
    /// `on_paths` 일 때 리소스가 남는 경로. 많아야 [`MAX_LISTED_PATHS`] 개이고 전체 수는 `path_count` 다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<Vec<PathStep>>,
    /// 리소스가 남는 경로 수.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_count: Option<usize>,
}

/// 선언을 검사한다. 오류는 `(문구, 선언 안의 위치)` 다.
pub fn check(
    tasks: &[Task],
    specs: &BTreeMap<String, ResourceSpec>,
) -> Result<(), (String, String)> {
    if specs.len() > MAX_RESOURCES {
        return Err((
            format!(
                "resources declares {} names; at most {MAX_RESOURCES}",
                specs.len()
            ),
            String::new(),
        ));
    }
    let find = |id: &TaskId| tasks.iter().find(|t| &t.id == id);
    for (name, spec) in specs {
        check_result_name(name).map_err(|m| (m, format!("/{name}")))?;
        let opener = find(&spec.opened_by).ok_or_else(|| {
            (
                format!(
                    "resource {name}: task {} is not in this job",
                    spec.opened_by
                ),
                format!("/{name}/opened_by"),
            )
        })?;
        let opens = matches!(
            &opener.command,
            TaskCommand::Agent {
                session: AgentSession::New { .. },
                ..
            }
        );
        if !opens {
            return Err((
                format!(
                    "resource {name}: opened_by {} must be an agent task that opens a new session",
                    spec.opened_by
                ),
                format!("/{name}/opened_by"),
            ));
        }
        for (i, closer) in spec.closed_by.iter().enumerate() {
            let at = format!("/{name}/closed_by/{i}");
            if find(closer).is_none() {
                return Err((
                    format!("resource {name}: task {closer} is not in this job"),
                    at,
                ));
            }
            if closer == &spec.opened_by || spec.closed_by[..i].contains(closer) {
                return Err((
                    format!(
                        "resource {name}: closed_by lists {closer} twice or names the opening task"
                    ),
                    at,
                ));
            }
        }
    }
    Ok(())
}

/// 정상 종료 경로 하나: 전이 task 들이 고른 대상과 그 경로에서 실행된 task.
struct Path {
    steps: Vec<PathStep>,
    ran: HashSet<TaskId>,
}

/// 전이 선언이 정상적으로 고를 수 있는 대상 조합. `exclusive` 는 case 하나씩, `all_matches` 는
/// case 의 비지 않은 부분집합 전부이고, 맞는 case 가 없을 때의 처리가 있으면 그것도 하나다.
fn choices(t: &Transitions) -> Vec<Vec<TaskId>> {
    let union = |picked: &[usize]| {
        let mut out: Vec<TaskId> = Vec::new();
        for i in picked {
            for target in &t.cases[*i].to {
                if !out.contains(target) {
                    out.push(target.clone());
                }
            }
        }
        out
    };
    let mut out: Vec<Vec<TaskId>> = match t.mode {
        TransitionMode::Exclusive => (0..t.cases.len()).map(|i| union(&[i])).collect(),
        TransitionMode::AllMatches => {
            // 부분집합 수는 경로 상한으로 막는다. case 가 많으면 상한을 넘는 만큼만 만든다.
            let n = t.cases.len().min(usize::BITS as usize - 1);
            let total = (1usize << n).saturating_sub(1).min(MAX_PATHS + 1);
            (1..=total)
                .map(|mask| union(&(0..n).filter(|i| mask >> i & 1 == 1).collect::<Vec<_>>()))
                .collect()
        }
    };
    if let Some(targets) = &t.otherwise {
        out.push(targets.clone());
    } else if t.no_match == Some(NoMatch::Finish) {
        out.push(Vec::new());
    }
    out.dedup();
    out
}

/// 전이가 없는 task 를 더 바뀌지 않을 때까지 진행시키고, 실행할 차례가 된 전이 task 하나를 돌려준다.
fn advance(tasks: &mut [Task]) -> Option<usize> {
    loop {
        let verdicts: Vec<(usize, Readiness)> = {
            let graph = TaskGraph::build(tasks);
            tasks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.state == TaskState::Waiting)
                .filter_map(|(i, t)| graph.readiness(&t.id).map(|r| (i, r)))
                .collect()
        };
        let mut changed = false;
        let mut router = None;
        for (i, verdict) in verdicts {
            let t = &mut tasks[i];
            match verdict {
                Readiness::Ready
                    if t.contract.as_ref().is_some_and(|c| c.transitions.is_some()) =>
                {
                    router.get_or_insert(i);
                }
                Readiness::Ready => {
                    t.state = TaskState::Succeeded;
                    changed = true;
                }
                Readiness::NotSelected => {
                    t.state = TaskState::Skipped;
                    t.skip = Some(SkipReason::BranchNotSelected);
                    changed = true;
                }
                Readiness::Unavailable(reason) => {
                    t.state = TaskState::Skipped;
                    t.skip = reason;
                    changed = true;
                }
            }
        }
        if !changed {
            return router;
        }
    }
}

fn walk(mut tasks: Vec<Task>, steps: Vec<PathStep>, paths: &mut Vec<Path>) -> Result<(), String> {
    let Some(i) = advance(&mut tasks) else {
        if paths.len() >= MAX_PATHS {
            return Err(format!(
                "the job has more than {MAX_PATHS} transition paths; resources cannot be predicted"
            ));
        }
        let ran = tasks
            .iter()
            .filter(|t| t.state == TaskState::Succeeded)
            .map(|t| t.id.clone())
            .collect();
        paths.push(Path { steps, ran });
        return Ok(());
    };
    let options = tasks[i]
        .contract
        .as_ref()
        .and_then(|c| c.transitions.as_ref())
        .map(choices)
        .unwrap_or_default();
    for selected in options {
        let mut next = tasks.clone();
        next[i].state = TaskState::Succeeded;
        next[i].route = Some(RouteDecision {
            attempt_id: None,
            matched: Vec::new(),
            otherwise: false,
            selected: selected.clone(),
        });
        let mut taken = steps.clone();
        taken.push(PathStep {
            task: next[i].id.clone(),
            to: selected,
        });
        walk(next, taken, paths)?;
    }
    Ok(())
}

/// 이름별 예상을 계산한다. `tasks` 는 job 의 task 전체다.
pub fn predict(
    tasks: &[Task],
    specs: &BTreeMap<String, ResourceSpec>,
) -> Result<BTreeMap<String, ResourcePlan>, String> {
    if specs.is_empty() {
        return Ok(BTreeMap::new());
    }
    let start: Vec<Task> = tasks
        .iter()
        .cloned()
        .map(|mut t| {
            t.state = TaskState::Waiting;
            t.route = None;
            t.skip = None;
            t
        })
        .collect();
    let mut paths = Vec::new();
    walk(start, Vec::new(), &mut paths)?;
    let mut out = BTreeMap::new();
    for (name, spec) in specs {
        let left: Vec<&Path> = paths
            .iter()
            .filter(|p| {
                p.ran.contains(&spec.opened_by) && !spec.closed_by.iter().any(|c| p.ran.contains(c))
            })
            .collect();
        let expected = match left.len() {
            0 => Expected::None,
            n if n == paths.len() => Expected::Always,
            _ => Expected::OnPaths,
        };
        let on_paths = expected == Expected::OnPaths;
        out.insert(
            name.clone(),
            ResourcePlan {
                opened_by: spec.opened_by.clone(),
                closed_by: spec.closed_by.clone(),
                expected,
                paths: if on_paths {
                    left.iter()
                        .take(MAX_LISTED_PATHS)
                        .map(|p| p.steps.clone())
                        .collect()
                } else {
                    Vec::new()
                },
                path_count: on_paths.then_some(left.len()),
            },
        );
    }
    Ok(out)
}

/// 세션의 실제 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Open,
    Closed,
    /// 물었지만 알 수 없었다(provider 가 답하지 않음).
    Unknown,
}

/// 세션이 지금 열려 있는지 알려 주는 쪽. 판정은 저장소 쓰기 안에서 돌아 세션에 직접 묻지 못하므로
/// 호출자가 미리 잰 값을 준다.
pub trait SessionProbe {
    /// `since_ms` 이후에 잰 상태. 그 뒤에 잰 값이 없으면 `None` 이고 판정은 job 종결을 미룬다.
    fn state(&self, surface: u32, since_ms: u64) -> Option<SessionState>;
}

/// 잰 값이 없는 호출자. 세션을 연 리소스가 있는 job 의 종결은 잰 값을 가진 다음 판정이 한다.
pub struct NoProbe;

impl SessionProbe for NoProbe {
    fn state(&self, _surface: u32, _since_ms: u64) -> Option<SessionState> {
        None
    }
}

/// 리소스를 연 task 의 세션. 판정 전에 재야 할 세션을 고르는 데도 쓴다.
pub fn session_of_opener(opener: &Task) -> Option<(String, u32)> {
    let TaskCommand::Agent { provider, .. } = &opener.command else {
        return None;
    };
    agent::session_of(opener).map(|s| (provider.clone(), s))
}

/// 실행 경로에 있었던 task 인가. 선택되지 않았거나 선행 때문에 건너뛴 task 는 아니다.
fn on_path(task: &Task) -> bool {
    task.state.is_terminal() && task.state != TaskState::Skipped
}

/// 종결하는 job 의 결과 문서 `resources`. 잰 값이 모자라면 `None` 이다.
pub fn settle(
    resources: &BTreeMap<String, ResourcePlan>,
    lookup: &dyn Fn(&TaskId) -> Option<Task>,
    probe: &dyn SessionProbe,
    since_ms: u64,
) -> Option<Value> {
    let mut out = Map::new();
    for (name, plan) in resources {
        let Some(opener) = lookup(&plan.opened_by) else {
            continue;
        };
        let closing = plan
            .closed_by
            .iter()
            .filter_map(lookup)
            .any(|t| on_path(&t));
        let expected = on_path(&opener) && !closing;
        let entry = match session_of_opener(&opener) {
            None if expected => {
                let message = match &opener.state {
                    TaskState::Failed { error } => error.clone(),
                    _ => format!("task {} did not open a session", opener.id),
                };
                Some(json!({
                    "kind": "session", "expected": true,
                    "error": {"message": message},
                    "info": "the session was expected but was not created; an error is returned in its place",
                }))
            }
            None => None,
            Some((provider, surface)) => match probe.state(surface, since_ms)? {
                SessionState::Open if expected => Some(json!({
                    "kind": "session", "provider": provider, "surface_id": surface,
                    "expected": true,
                })),
                SessionState::Open => Some(json!({
                    "kind": "session", "provider": provider, "surface_id": surface,
                    "expected": false,
                    "info": "the session was not expected to be returned on this path but is still open",
                })),
                SessionState::Closed if expected => Some(json!({
                    "kind": "session", "expected": true,
                    "error": {"message": format!("surface {surface} is closed"), "surface_id": surface},
                    "info": "the session was expected but is closed; an error is returned in its place",
                })),
                SessionState::Closed => None,
                SessionState::Unknown => Some(json!({
                    "kind": "session", "provider": provider, "surface_id": surface,
                    "expected": expected, "state": "unknown",
                    "info": "the provider did not report whether the session is still open",
                })),
            },
        };
        if let Some(entry) = entry {
            out.insert(name.clone(), entry);
        }
    }
    Some(Value::Object(out))
}
