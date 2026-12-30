//! 지금 단계가 판정에 쓰는 네트워크 상태를 읽어 튜토리얼에 넣는다. 상태를 읽는 단계가 아니면 아무것도 읽지 않는다.
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;
use tasty_machines::{Machines, RegistryError};
use tasty_network_nodes::{Node, NodeState};
use tasty_network_runtime::Refusal;
use tasty_remote_profiles::RemoteProfiles;
use tasty_tutorial::{
    AttachProfile, NetworkObservation, NetworkRole, Reading, Requirement, RunObservation, RunState,
    RunnerObservation, TutorialRuntime,
};
use tasty_ui_widgets::WorkflowStatus;

use crate::adapters::ui::file_view::FileView;
use crate::adapters::ui::popup::kinds::remote_attach::tutorial_profiles;
use crate::adapters::ui::surface::workflow_graph::view::{POLL_INTERVAL, read_error_text};
use crate::runtime::engine::engine_read::EngineRead;
use crate::runtime::workflow_query::summary::SlotCounts;
use crate::runtime::workflow_query::{
    HostRef, HostWorkflows, ReadResult, WorkflowQuery, WorkflowScope,
};

/// 같은 단계에 머무는 동안 다시 읽는 간격.
const REREAD: Duration = Duration::from_secs(1);

/// `network.show`의 그래프에서 읽은 것.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ShownGraph {
    /// 마스터 자신의 기기 ID.
    pub(crate) master: Option<String>,
    /// 마스터 자신을 뺀, 연결된 노드의 이름.
    pub(crate) connected: Vec<String>,
}

/// 파일 하나에서 읽은 목록.
#[derive(Clone, PartialEq)]
enum Listed {
    Profiles(Vec<AttachProfile>),
    Machines(Vec<String>),
}

/// 단계가 역할 말고 더 읽을 것.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    RoleOnly,
    Graph,
    Profiles,
    Machines,
    /// 연습 공간이 있는 호스트의 러너와 실행.
    Workflows(HostRef),
}

/// 지금 단계가 읽을 것. 상태를 읽지 않는 단계와 열려 있지 않은 튜토리얼은 `None`이다.
fn step_of(tutorial: &TutorialRuntime) -> Option<(Requirement, Source)> {
    let requirement = tutorial.requirement()?;
    let source = match requirement {
        Requirement::FindMaster | Requirement::ConfiguredNetwork => Source::Graph,
        Requirement::ConfirmMaster | Requirement::AttachProfile => Source::Profiles,
        Requirement::RegisteredMachine => Source::Machines,
        Requirement::MasterRole => Source::RoleOnly,
        Requirement::RunnerOn | Requirement::NewRun | Requirement::RunSucceeded => {
            Source::Workflows(match (tutorial.remote_master(), tutorial.practice) {
                (Some(_), Some(practice)) => HostRef::Mirror(practice.workspace),
                _ => HostRef::Local,
            })
        }
        Requirement::Read
        | Requirement::Prepare
        | Requirement::SplitSurface
        | Requirement::NewTab
        | Requirement::SwitchTab
        | Requirement::SplitPane
        | Requirement::OpenPalette
        | Requirement::ChooseBranch => return None,
    };
    Some((requirement, source))
}

pub(crate) struct NetworkReader {
    step: Option<(Requirement, Source)>,
    /// 이 단계에서 마지막으로 읽기 시작한 때. 파일은 `listed`가 따로 센다.
    read_at: Option<Instant>,
    listed: FileView<Result<Listed, String>>,
    query: Option<WorkflowQuery>,
}

impl Default for NetworkReader {
    fn default() -> Self {
        Self {
            step: None,
            read_at: None,
            listed: FileView::every(REREAD),
            query: None,
        }
    }
}

impl NetworkReader {
    /// 매 프레임 부른다. `show`는 이 컴퓨터의 저장된 그래프를 메모리에서 읽는다. 서비스가 아직 없으면 `None`이다.
    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        tutorial: &mut TutorialRuntime,
        engine: &EngineRead<'_>,
        show: impl FnOnce() -> Option<Result<Value, Refusal>>,
    ) {
        self.poll_at(Instant::now(), ctx, tutorial, engine, show);
    }

    /// `now`는 다시 읽을 간격을 재는 지금이다.
    fn poll_at(
        &mut self,
        now: Instant,
        ctx: &egui::Context,
        tutorial: &mut TutorialRuntime,
        engine: &EngineRead<'_>,
        show: impl FnOnce() -> Option<Result<Value, Refusal>>,
    ) {
        let Some(step) = step_of(tutorial) else {
            if self.step.is_some() {
                *self = Self::default();
            }
            return;
        };
        if self.step != Some(step) {
            self.enter(tutorial, step);
        }
        let role = role(engine.settings.network.role);
        let due = self
            .read_at
            .is_none_or(|at| now.saturating_duration_since(at) >= REREAD);
        let (requirement, source) = step;
        match source {
            Source::RoleOnly | Source::Graph => {
                if due {
                    self.read_at = Some(now);
                    update(tutorial, |seen| {
                        seen.role = role;
                        if source == Source::Graph {
                            seen.connected = if role == NetworkRole::Master {
                                match shown_graph(show()) {
                                    Reading::Ready(shown) => Reading::Ready(shown.connected),
                                    Reading::Loading => Reading::Loading,
                                    Reading::Unavailable(reason) => Reading::Unavailable(reason),
                                }
                            } else {
                                Reading::Loading
                            };
                        }
                    });
                }
            }
            Source::Profiles | Source::Machines => {
                let read = if source == Source::Profiles {
                    read_profiles
                } else {
                    read_machines
                };
                let listed = self.listed.latest(ctx, move |home, _| read(home));
                update(tutorial, |seen| {
                    seen.role = role;
                    match listed.as_deref() {
                        None => {}
                        Some(Ok(Listed::Profiles(profiles))) => {
                            seen.profiles = Reading::Ready(profiles.clone());
                        }
                        Some(Ok(Listed::Machines(names))) => {
                            seen.machines = Reading::Ready(names.clone());
                        }
                        Some(Err(reason)) if source == Source::Profiles => {
                            seen.profiles = Reading::Unavailable(reason.clone());
                        }
                        Some(Err(reason)) => seen.machines = Reading::Unavailable(reason.clone()),
                    }
                });
                // 바뀐 값은 읽은 스레드가 그리게 한다. 이 예약은 다음 읽기를 시작하게 한다.
                ctx.request_repaint_after(REREAD);
                return;
            }
            Source::Workflows(host) => {
                if due && self.query.is_none() {
                    self.read_at = Some(now);
                    let (local, mirrors) = match host {
                        HostRef::Local => (true, Vec::new()),
                        HostRef::Mirror(workspace) => (false, vec![workspace]),
                    };
                    let source = engine.workflow_source();
                    self.query = Some(source.request(local, mirrors, WorkflowScope::Rows));
                }
                if let Some(answer) = self.poll_query(engine) {
                    let master = match host {
                        // 러너를 켜는 단계는 실행의 목록만 쓰고 맡은 머신은 보지 않는다.
                        _ if requirement == Requirement::RunnerOn => Reading::Loading,
                        HostRef::Mirror(_) => known_master(tutorial.remote_master_device()),
                        HostRef::Local => match shown_graph(show()) {
                            Reading::Ready(shown) => known_master(shown.master.as_deref()),
                            Reading::Loading => Reading::Loading,
                            Reading::Unavailable(reason) => {
                                tracing::warn!(
                                    "tutorial could not read the master's own ID: {reason}"
                                );
                                Reading::Unavailable(reason)
                            }
                        },
                    };
                    update(tutorial, |seen| {
                        seen.role = role;
                        receive(seen, requirement, host, answer, &master);
                    });
                }
            }
        }
        let wait = if self.query.is_some() {
            POLL_INTERVAL
        } else {
            self.read_at.map_or(REREAD, |at| {
                REREAD.saturating_sub(now.saturating_duration_since(at))
            })
        };
        ctx.request_repaint_after(wait);
    }

    /// 새 단계는 곧바로 읽는다. 읽는 곳이 달라졌으면 전에 읽은 값을 새 단계의 답으로 쓰지 않는다. 러너와 실행은 호스트의
    /// 값이라 늘 함께 지운다.
    fn enter(&mut self, tutorial: &mut TutorialRuntime, step: (Requirement, Source)) {
        let before = self.step.replace(step);
        self.read_at = None;
        self.query = None;
        if before.is_some_and(|(_, source)| source == step.1) {
            return;
        }
        self.listed = FileView::every(REREAD);
        update(tutorial, |seen| {
            seen.runner = Reading::Loading;
            seen.runs = Reading::Loading;
            match step.1 {
                Source::Profiles => seen.profiles = Reading::Loading,
                Source::Machines => seen.machines = Reading::Loading,
                Source::RoleOnly | Source::Graph | Source::Workflows(_) => {}
            }
        });
    }

    /// 끝난 조회의 답. 조회를 시작한 engine이 바뀌었으면 답을 버리고 곧 다시 읽는다.
    fn poll_query(&mut self, engine: &EngineRead<'_>) -> Option<ReadResult> {
        let source = engine.workflow_source();
        let query = self.query.as_mut()?;
        if !source.matches(query) {
            self.query = None;
            self.read_at = None;
            return None;
        }
        let answer = query.poll(source)?;
        self.query = None;
        Some(answer)
    }
}

fn update(tutorial: &mut TutorialRuntime, change: impl FnOnce(&mut NetworkObservation)) {
    let mut seen = tutorial.network().clone();
    change(&mut seen);
    tutorial.observe_network(seen);
}

pub(crate) fn role(role: tasty_settings::NetworkRole) -> NetworkRole {
    match role {
        tasty_settings::NetworkRole::Master => NetworkRole::Master,
        tasty_settings::NetworkRole::Hub => NetworkRole::Hub,
        tasty_settings::NetworkRole::Leaf => NetworkRole::Leaf,
    }
}

/// 이 컴퓨터가 마스터일 때의 저장된 그래프. 켠 직후와, 바꾼 역할이 서비스에 아직 닿지 않은 동안은 읽는 중이다.
fn shown_graph(shown: Option<Result<Value, Refusal>>) -> Reading<ShownGraph> {
    match shown {
        None => Reading::Loading,
        Some(Err(refusal)) if matches!(refusal.reason, "state_loading" | "not_master") => {
            Reading::Loading
        }
        Some(Err(refusal)) => Reading::Unavailable(refusal.message),
        Some(Ok(graph)) => match read_graph(graph) {
            Ok(shown) => Reading::Ready(shown),
            Err(reason) => Reading::Unavailable(reason),
        },
    }
}

/// 그래프에 마스터의 ID가 없으면 맡은 컴퓨터를 가릴 수 없으므로 아직 모르는 것으로 둔다.
fn known_master(device: Option<&str>) -> Reading<String> {
    match device {
        Some(device) => Reading::Ready(device.to_owned()),
        None => {
            tracing::warn!("the network graph of the tutorial's master does not name the master");
            Reading::Loading
        }
    }
}

/// 노드의 이름은 마스터의 머신 목록에 있는 것이 먼저이고, 없으면 그 노드를 지정한 허브의 것이다.
pub(crate) fn read_graph(mut graph: Value) -> Result<ShownGraph, String> {
    let nodes: Vec<Node> = graph
        .get_mut("nodes")
        .map(Value::take)
        .ok_or_else(|| "the network graph has no nodes".to_owned())
        .and_then(|nodes| serde_json::from_value(nodes).map_err(|error| error.to_string()))?;
    let is_master = |node: &&Node| node.depth == Some(0);
    let master = nodes
        .iter()
        .find(is_master)
        .and_then(|node| node.device_id.as_deref());
    let connected = nodes
        .iter()
        .filter(|node| node.state == NodeState::Connected && !is_master(node))
        .filter_map(|node| {
            node.names
                .iter()
                .find(|name| Some(name.hub.as_str()) == master)
                .or(node.names.first())
                .map(|name| name.machine.clone())
                .or_else(|| node.device_id.clone())
        })
        .collect();
    Ok(ShownGraph {
        master: master.map(str::to_owned),
        connected,
    })
}

fn read_profiles(home: Option<&Path>) -> Result<Listed, String> {
    let profiles = RemoteProfiles::try_load_in(home).map_err(|error| error.to_string())?;
    Ok(Listed::Profiles(tutorial_profiles(&profiles)))
}

fn read_machines(home: Option<&Path>) -> Result<Listed, String> {
    let machines = home
        .ok_or(RegistryError::NoHome)
        .and_then(|home| Machines::load_from(&Machines::path_in(home)))
        .map_err(|error| error.to_string())?;
    Ok(Listed::Machines(
        machines
            .iter()
            .filter(|(_, machine)| !machine.this_machine)
            .map(|(name, _)| name.to_owned())
            .collect(),
    ))
}

/// 조회의 답에서 이 단계가 쓰는 값만 넣는다. 일시적인 실패에는 마지막으로 읽은 값을 남긴다.
fn receive(
    seen: &mut NetworkObservation,
    requirement: Requirement,
    host: HostRef,
    answer: ReadResult,
    master: &Reading<String>,
) {
    let read = answer.and_then(|hosts| {
        hosts
            .into_iter()
            .find_map(|(read, workflows)| (read == host).then_some(workflows))
            .ok_or_else(|| "Workflow host missing from result".into())
    });
    let (read, keeps_last) = match read {
        Ok(workflows) => (Ok(workflows), false),
        Err(error) => {
            tracing::warn!(target: "tasty::workflow", "tutorial workflow read failed: {error}");
            (Err(read_error_text(&error)), !error.clears_last_result())
        }
    };
    if requirement == Requirement::RunnerOn {
        store(&mut seen.runner, read.as_ref().map(runner), keeps_last);
    }
    // 러너 단계에서도 실행을 읽어 두어, 다음 단계가 전부터 있던 실행을 처음부터 안다.
    store(
        &mut seen.runs,
        read.as_ref().map(|host| runs(host, master)),
        keeps_last,
    );
}

fn store<T>(slot: &mut Reading<T>, read: Result<T, &String>, keeps_last: bool) {
    match read {
        Ok(value) => *slot = Reading::Ready(value),
        Err(_) if keeps_last && matches!(slot, Reading::Ready(_)) => {}
        Err(reason) => *slot = Reading::Unavailable(reason.clone()),
    }
}

fn runner(host: &HostWorkflows) -> RunnerObservation {
    RunnerObservation {
        on: host.runner.0,
        waiting: host
            .rows
            .iter()
            .filter(|row| row.jobs.open)
            .map(|row| row.slots.ready + row.slots.waiting.saturating_sub(row.slots.blocked))
            .sum(),
    }
}

/// 조회가 만든 시각의 순서로 준다. `master`는 마스터의 기기 ID이고, 그 기기가 맡은 실행에는 머신 이름을 넣지 않는다.
/// 머신에 배치된 실행인데 그 ID를 모르면 맡은 곳도 모르는 것으로 둔다.
fn runs(host: &HostWorkflows, master: &Reading<String>) -> Vec<RunObservation> {
    host.rows
        .iter()
        .map(|row| RunObservation {
            id: row.run_id.clone(),
            name: row.name().to_owned(),
            state: run_state(&row.slots),
            placed_on: row
                .placed_on
                .as_ref()
                .map_or(Reading::Ready(None), |placed| match master {
                    Reading::Ready(master) => Reading::Ready(
                        (placed.device_id != *master).then(|| placed.machine.clone()),
                    ),
                    Reading::Loading => Reading::Loading,
                    Reading::Unavailable(reason) => Reading::Unavailable(reason.clone()),
                }),
        })
        .collect()
}

fn run_state(slots: &SlotCounts) -> RunState {
    match slots.rollup() {
        WorkflowStatus::Waiting if slots.unknown > 0 => RunState::Unknown,
        WorkflowStatus::Waiting | WorkflowStatus::Ready => RunState::Waiting,
        WorkflowStatus::Running => RunState::Running,
        WorkflowStatus::Succeeded => RunState::Succeeded,
        WorkflowStatus::Failed | WorkflowStatus::PartiallyFailed => RunState::Failed,
        // 앞 자리 때문에 돌지 않은 실행도 취소로 보인다.
        WorkflowStatus::Cancelled | WorkflowStatus::Skipped => RunState::Cancelled,
        WorkflowStatus::Unknown => RunState::Unknown,
    }
}

#[cfg(test)]
#[path = "tests/network_tests.rs"]
mod tests;
