//! 구성 요청을 이 머신의 머신 목록 전부에 동시에 보내고 답을 모은다. 마스터의 구성과 허브의 전달이 함께
//! 쓴다. 꺼진 머신 하나의 접속 시한이 다른 머신의 응답을 늦추지 않게 머신마다 스레드 하나를 쓴다.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Instant;

use tasty_network_nodes::{ConfigureRequest, LinkReport, LinkResult, Peers};
use tasty_utils::local_path::LocalPathExt as _;

use crate::below::Target;
use crate::link::{Told, dial, failed, tell};
use crate::store::{PEERS_FILE, load_peers, save_peers};
use crate::{NetworkNodes, Refusal};

/// 보내고 모으는 두 시각.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadlines {
    /// 머신들이 답을 내보내야 하는 때. 요청의 `remaining_ms`는 보내는 때에 여기까지 남은 시간이다.
    pub(crate) answer: Instant,
    /// 모으기를 끝내는 때. 그때까지 답하지 않은 머신은 "응답 없음"이다.
    pub(crate) collect: Instant,
}

impl NetworkNodes {
    /// `request`를 머신 목록의 머신 전부에 보내고, 모두 답하거나 `deadlines.collect`가 되면 그때까지의
    /// 결과를 머신 이름 순서로 돌려준다. 확인한 기기 ID는 `dir`의 기록에 적는다. `only`를 주면 목록에서
    /// 그 이름의 머신에만 보낸다.
    pub(crate) fn send_to_all(
        &self,
        dir: &Path,
        request: &ConfigureRequest,
        deadlines: Deadlines,
        only: Option<&str>,
    ) -> Result<Vec<LinkReport>, Refusal> {
        let mut targets = self.targets()?;
        targets.retain(|target| only.is_none_or(|only| target.machine == only));
        let peers = self.read_peers(dir);
        let (tx, rx) = mpsc::channel();
        let profiles: BTreeMap<String, String> = targets
            .iter()
            .map(|target| (target.machine.clone(), target.profile.clone()))
            .collect();
        let recorded = |machine: &str| peers.get(&profiles[machine]).map(str::to_string);
        let mut waiting: BTreeSet<String> = profiles.keys().cloned().collect();
        for target in targets {
            self.start_link(target, &peers, request, deadlines.answer, &tx);
        }
        drop(tx);

        let mut reports = Vec::new();
        let mut identified: BTreeMap<String, String> = BTreeMap::new();
        while !waiting.is_empty() {
            let left = deadlines.collect.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(Told::Identified { machine, device_id }) => {
                    identified.insert(machine, device_id);
                }
                Ok(Told::Done { machine, report }) => {
                    if waiting.remove(&machine) {
                        reports.push(report);
                    }
                }
                Err(_) => break,
            }
        }
        // 시한까지 끝나지 않은 머신. 접속 스레드는 제 시한에 스스로 끝난다. 연결이 맺어져 기기 ID를
        // 확인한 머신은 답을 기다리던 것이므로 "응답 없음"이고, 연결이 맺어지지 않은 머신은 "연결 불가"다
        // (기기 ID는 기록된 값을 적는다).
        for machine in &waiting {
            let report = match identified.get(machine) {
                Some(device_id) => failed(
                    machine,
                    Some(device_id),
                    LinkResult::NoResponse,
                    "no answer within the configure timeout".into(),
                ),
                None => failed(
                    machine,
                    recorded(machine).as_deref(),
                    LinkResult::Unreachable,
                    "no connection within the configure timeout".into(),
                ),
            };
            reports.push(report);
        }
        let seen: Vec<(String, String)> = identified
            .into_iter()
            .map(|(machine, device_id)| (profiles[&machine].clone(), device_id))
            .collect();
        self.record_peers(dir, &seen);
        reports.sort_by(|a, b| a.machine.cmp(&b.machine));
        Ok(reports)
    }

    /// 이 머신의 머신 목록. 프로그램이 파일에서 읽으므로 주 스레드는 부르지 않는다.
    pub(crate) fn targets(&self) -> Result<Vec<Target>, Refusal> {
        crate::view::off_main("a read of the machine list");
        self.inner
            .below
            .targets()
            .map_err(|error| Refusal::new("machines_unreadable", error))
    }

    fn start_link(
        &self,
        target: Target,
        peers: &Peers,
        request: &ConfigureRequest,
        deadline: Instant,
        tx: &mpsc::Sender<Told>,
    ) {
        let recorded = peers.get(&target.profile).map(str::to_string);
        let (link_tx, request) = (tx.clone(), request.clone());
        let (name, kept) = (target.machine.clone(), recorded.clone());
        let below = Arc::clone(&self.inner.below);
        let spawned = std::thread::Builder::new()
            .name("network-configure-link".into())
            .spawn(move || {
                dial(
                    below.as_ref(),
                    &target,
                    recorded,
                    request,
                    deadline,
                    &link_tx,
                )
            });
        if let Err(error) = spawned {
            let report = failed(
                &name,
                kept.as_deref(),
                LinkResult::Unreachable,
                format!("the connection thread could not start: {error}"),
            );
            tell(
                tx,
                Told::Done {
                    machine: name,
                    report,
                },
            );
        }
    }

    pub(crate) fn read_peers(&self, dir: &Path) -> Peers {
        let path = dir.join_local(PEERS_FILE);
        let _held = crate::view::lock_io(&self.inner.peers_file);
        load_peers(&path).unwrap_or_else(|error| {
            tracing::warn!(path = %path.display(), %error, "the device ID record is unreadable; starting an empty one");
            Peers::default()
        })
    }

    /// 기기 ID 기록. 읽지 못하면 그 까닭이다.
    pub(crate) fn load_peers(&self, dir: &Path) -> Result<Peers, String> {
        let path = dir.join_local(PEERS_FILE);
        let _held = crate::view::lock_io(&self.inner.peers_file);
        load_peers(&path).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// 프로필 하나로 채널을 열어 기기 ID(`seen`)를 확인했다. 기록이 없던 프로필이면 적는다. 기록이 다른
    /// 기기였으면 하위 연결에 다른 기기가 나타난 것이다. 그것을 알릴 곳에 저장한 뒤에 기록을 바꾼다.
    /// 저장하지 못했으면 기록을 두어, 다음에 열 때 같은 차이를 다시 본다. 기록이 바뀌는 때에만 알리므로
    /// 채널 여럿이 같은 기기를 함께 보아도 한 번만 알린다.
    pub(crate) fn saw_device(&self, dir: &Path, profile: &str, seen: &str) {
        let path = dir.join_local(PEERS_FILE);
        let _held = crate::view::lock_io(&self.inner.peers_file);
        let mut peers = match load_peers(&path) {
            Ok(peers) => peers,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "the device ID record is unreadable; it stays as it is");
                return;
            }
        };
        let recorded = peers.get(profile).map(str::to_string);
        if recorded.as_deref() == Some(seen) {
            return;
        }
        if recorded.is_some() && !self.new_device_below(profile, seen) {
            return;
        }
        peers.record(profile, seen);
        if let Err(error) = save_peers(&path, &peers) {
            tracing::warn!(path = %path.display(), %error, "the device ID record was not saved");
        }
    }

    /// 구성 요청을 보내며 확인한 기기 ID를 적는다. 기록과 달라도 거절하지 않고 새 값으로 바꾼다.
    /// 구성 요청 여럿이 한꺼번에 지나갈 수 있어 읽고 고쳐 쓰는 동안 잠근다.
    pub(crate) fn record_peers(&self, dir: &Path, seen: &[(String, String)]) {
        if seen.is_empty() {
            return;
        }
        let path = dir.join_local(PEERS_FILE);
        let _held = crate::view::lock_io(&self.inner.peers_file);
        let mut peers = load_peers(&path).unwrap_or_default();
        let mut changed = false;
        for (profile, device_id) in seen {
            changed |= peers.record(profile, device_id);
        }
        if changed && let Err(error) = save_peers(&path, &peers) {
            tracing::warn!(path = %path.display(), %error, "the device ID record was not saved");
        }
    }
}
