//! client 쪽 원격 자식 상태. plugin host 호출(IPC 처리기)과 attach 세션 pump 가 함께 쓴다.
//!
//! 처리기는 세션에 직접 닿지 않으므로 보낼 요청을 여기에 쌓고, pump 가 세션의 ID 매핑으로 바꿔 보낸다.
//! 원격 자식 기록(L↔R)은 mirror surface 가 사라져도 종료 통지를 받을 때까지 남긴다(tombstone).

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use tasty_attach_protocol::agent_child::{AckOutcome, CallOutcome};

/// plugin 에 응답하기까지 기다리는 상한. plugin SDK 호출 상한(전용 핸들 40초)보다 먼저 답한다.
pub const CALL_REPLY_LIMIT: Duration = Duration::from_secs(35);
/// 응답 뒤에도 결과를 기다려 늦게 생긴 자식을 재결합하는 기간.
pub const LATE_LIMIT: Duration = Duration::from_secs(10 * 60);
/// mirror surface 가 사라진 뒤 그 자식의 늦은 통지를 받아 주는 기간.
pub const TOMBSTONE_TTL: Duration = Duration::from_secs(10 * 60);
/// 중복 확인용으로 기억하는 통지 key 수(세션마다).
const SEEN_CAP: usize = 4096;

/// 원격 자식을 결과불명으로 끝낸 call 의 오류 코드.
pub const ERR_OUTCOME_UNKNOWN: i32 = -32010;

#[derive(Debug, Clone)]
pub enum Outgoing {
    Call {
        call_id: u64,
        namespace: String,
        method: String,
        anchor: u32,
        target: Option<u32>,
        params: serde_json::Value,
        /// call 접수 때 client의 `general.inherit_cwd`. 꺼져 있으면 "상속 안 함"을 보낸다.
        inherit: bool,
        /// 새 자식의 cwd 상속 원본(로컬 mirror surface). 보내기 직전 client View가 anchor의 pane에서 고른
        /// 탭의 선택 surface로 정한다. 고르지 못하면 싣지 않는다(서버 fallback).
        source: Option<u32>,
    },
    Commit {
        call_id: u64,
        remote: Vec<u32>,
    },
    Ack {
        key: String,
        outcome: AckOutcome,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum CallState {
    /// 아직 서버에 보내지 않았거나 결과를 기다린다.
    Waiting,
    /// 서버 결과를 받았고 새 자식을 이 client 에 등록하는 중이다.
    Adopting,
    /// plugin 에 돌려줄 결과가 준비됐다.
    Done,
    /// 결과를 알 수 없다(상한·서버 재시작).
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adopted {
    pub local: u32,
    pub remote: u32,
    pub index: u32,
}

#[derive(Debug)]
pub struct Call<P> {
    pub workspace: u32,
    pub plugin: String,
    pub namespace: String,
    pub parent: Option<P>,
    pub role: Option<String>,
    pub nickname: Option<String>,
    pub started: Instant,
    pub sent: bool,
    pub state: CallState,
    pub outcome: Option<CallOutcome>,
    pub spawned: Vec<u32>,
    pub adopted: Vec<Adopted>,
    /// mirror 에 나타났지만 부모 아래 등록하지 못한 자식(로컬, 원격). plugin 이 late_spawn 으로 받아 닫는다.
    pub unregistered: Vec<(u32, u32)>,
    /// plugin 에 이미 응답했다. 그 뒤에 온 결과는 늦은 생성으로 처리한다.
    pub replied: bool,
    pub committed: bool,
    /// plugin 에 실패·결과불명으로 답했다. 그 뒤 생긴 자식은 수신 메서드로 재결합한다.
    pub late: bool,
    /// 재결합 요청을 plugin 에 넣었다. 일시 실패면 이 시각 뒤에 다시 넣는다.
    pub late_sent: bool,
    pub late_retry_at: Option<Instant>,
    /// 서버에 보낸 요청 본문. 재연결 뒤 같은 call_id 로 다시 묻는 데 쓴다.
    pub wire: Option<serde_json::Value>,
}

#[derive(Clone)]
pub struct Child<H> {
    pub workspace: u32,
    pub remote: u32,
    pub plugin: String,
    pub namespace: String,
    /// mirror surface 가 사라진 시각. 그 뒤 [`TOMBSTONE_TTL`] 동안만 남긴다.
    pub gone_at: Option<Instant>,
    /// 사라질 때 옮겨 둔 그 surface 의 훅. 늦은 이벤트를 이 훅으로 실행한다.
    pub hooks: Option<H>,
}

#[derive(Debug, Default)]
pub struct Session {
    pub capable: bool,
    pub connected: bool,
    pub token: Option<String>,
    pub origin: Option<u64>,
    seen: VecDeque<String>,
    seen_set: HashSet<String>,
    /// 원격 surface 별 마지막으로 적용한 State 통지 순번.
    pub state_seq: HashMap<u32, u64>,
}

impl Session {
    pub fn has_seen(&self, key: &str) -> bool {
        self.seen_set.contains(key)
    }

    /// 처음 본 key 면 기록하고 true.
    pub fn first_seen(&mut self, key: &str) -> bool {
        if self.seen_set.contains(key) {
            return false;
        }
        if self.seen.len() >= SEEN_CAP
            && let Some(old) = self.seen.pop_front()
        {
            self.seen_set.remove(&old);
        }
        self.seen.push_back(key.to_owned());
        self.seen_set.insert(key.to_owned());
        true
    }
}

pub struct Client<P, H> {
    next_call: u64,
    pub sessions: HashMap<u32, Session>,
    pub outgoing: Vec<(u32, Outgoing)>,
    pub calls: HashMap<u64, Call<P>>,
    /// 로컬 mirror surface → 원격 자식.
    pub children: HashMap<u32, Child<H>>,
    /// plugin 수신 메서드가 처리 중인 통지 key. 재전송을 plugin 에 다시 넣지 않는다.
    pub receiving: HashSet<String>,
    /// holder 연결에서 받은 메시지. 세션 pump 가 처리한다.
    pub inbox: Vec<(u32, tasty_attach_protocol::agent_child::AgentServerMsg)>,
}

impl<P, H> Default for Client<P, H> {
    fn default() -> Self {
        Self {
            next_call: 0,
            sessions: HashMap::new(),
            outgoing: Vec::new(),
            calls: HashMap::new(),
            children: HashMap::new(),
            receiving: HashSet::new(),
            inbox: Vec::new(),
        }
    }
}
impl<P, H> Client<P, H> {
    pub fn next_call_id(&mut self) -> u64 {
        self.next_call += 1;
        self.next_call
    }

    pub fn local_of(&self, workspace: u32, remote: u32) -> Option<u32> {
        self.children
            .iter()
            .find(|(_, c)| c.workspace == workspace && c.remote == remote)
            .map(|(l, _)| *l)
    }

    /// 서버가 출처를 다시 알려 줬다. 모르는 토큰이었다면(서버 재시작) 진행 중 call 을 결과불명으로 끝낸다.
    pub fn hello_ack(&mut self, workspace: u32, token: String, origin: u64, resumed: bool) {
        let session = self.sessions.entry(workspace).or_default();
        let had = session.token.is_some();
        session.token = Some(token);
        session.origin = Some(origin);
        if had && !resumed {
            for call in self.calls.values_mut().filter(|c| c.workspace == workspace) {
                if matches!(call.state, CallState::Waiting) {
                    call.state = CallState::Unknown("the remote instance restarted".into());
                }
            }
        } else {
            // 재연결이면 결과를 받지 못한 call 을 같은 id 로 다시 묻는다.
            for call in self.calls.values_mut().filter(|c| c.workspace == workspace) {
                if matches!(call.state, CallState::Waiting) {
                    call.sent = false;
                }
            }
        }
    }

    /// 서버에 보내기 전에 거절한 call 을 실패로 끝낸다. 서버는 아무것도 만들지 않았다.
    pub fn refuse_call(&mut self, call_id: u64, reason: String) {
        tracing::warn!("attach agent call {call_id} was not sent: {reason}");
        self.call_result(
            call_id,
            CallOutcome::Error(tasty_attach_protocol::agent_child::CallError {
                code: -32602,
                message: reason,
            }),
            Vec::new(),
        );
    }

    /// 결과를 기록한다. 자식이 없거나 등록할 부모가 없으면 바로 끝난다.
    pub fn call_result(&mut self, call_id: u64, outcome: CallOutcome, spawned: Vec<u32>) {
        let Some(call) = self.calls.get_mut(&call_id) else {
            tracing::warn!("attach agent result for unknown call {call_id}");
            return;
        };
        if !matches!(call.state, CallState::Waiting | CallState::Unknown(_)) {
            return;
        }
        call.outcome = Some(outcome);
        call.spawned = spawned;
        call.state = if call.spawned.is_empty() || call.parent.is_none() {
            CallState::Done
        } else {
            CallState::Adopting
        };
    }

    /// 새 자식 등록이 끝났다.
    /// `unregistered` 는 등록에 실패한 자식이다. 원격 자식으로는 기록해 plugin 이 원격 kill 로 닫을 수 있게 한다.
    pub fn adopted(&mut self, call_id: u64, adopted: Vec<Adopted>, unregistered: Vec<(u32, u32)>) {
        let Some(call) = self.calls.get_mut(&call_id) else {
            return;
        };
        let surfaces = adopted
            .iter()
            .map(|a| (a.local, a.remote))
            .chain(unregistered.iter().copied());
        for (local, remote) in surfaces {
            self.children.insert(
                local,
                Child {
                    workspace: call.workspace,
                    remote,
                    plugin: call.plugin.clone(),
                    namespace: call.namespace.clone(),
                    gone_at: None,
                    hooks: None,
                },
            );
        }
        call.adopted = adopted;
        call.unregistered = unregistered;
        call.state = CallState::Done;
    }

    /// commit 할 원격 surface. plugin 소유 call 이고 끝났을 때만.
    pub fn commit(&mut self, call_id: u64, plugin: &str) -> Result<Vec<u32>, String> {
        let call = self
            .calls
            .get_mut(&call_id)
            .filter(|c| c.plugin == plugin)
            .ok_or_else(|| format!("call {call_id} is not this plugin's"))?;
        if call.state != CallState::Done {
            return Err(format!("call {call_id} has no result yet"));
        }
        call.committed = true;
        let remote: Vec<u32> = call.adopted.iter().map(|a| a.remote).collect();
        self.outgoing.push((
            call.workspace,
            Outgoing::Commit {
                call_id,
                remote: remote.clone(),
            },
        ));
        Ok(remote)
    }

    /// 끝났거나 오래된 call·tombstone 을 정리한다.
    /// mirror workspace 의 attach 세션이 없어졌다. 결과를 받지 못한 call 은 결과불명이 되고, 그 workspace 의
    /// 자식 기록은 닫힌 것으로 둔다. 새 attach 는 새 출처라 이전 자식의 통지를 받지 않는다.
    pub fn forget_session(&mut self, workspace: u32, now: Instant) {
        self.sessions.remove(&workspace);
        for call in self.calls.values_mut().filter(|c| c.workspace == workspace) {
            if matches!(call.state, CallState::Waiting | CallState::Adopting) {
                call.state = CallState::Unknown("the attach connection closed".into());
            }
        }
        for child in self
            .children
            .values_mut()
            .filter(|c| c.workspace == workspace)
        {
            child.gone_at.get_or_insert(now);
        }
    }

    /// 앞으로 결과를 받지 않을 때, 끝나지 않은 call을 모두 끝낸다. 한 번도 보내지 않은 call은 실패이고, 보낸
    /// call은 서버가 자식을 만들었을 수 있어 결과불명이다.
    pub fn end_waiting(&mut self, reason: &str) {
        for call in self.calls.values_mut() {
            if !matches!(call.state, CallState::Waiting | CallState::Adopting) {
                continue;
            }
            call.state = if call.sent || call.wire.is_some() {
                CallState::Unknown(reason.to_owned())
            } else {
                call.outcome = Some(CallOutcome::Error(
                    tasty_attach_protocol::agent_child::CallError {
                        code: -32000,
                        message: reason.to_owned(),
                    },
                ));
                CallState::Done
            };
        }
    }

    pub fn expire(&mut self, now: Instant) {
        self.calls.retain(|_, c| {
            let age = now.duration_since(c.started);
            match c.state {
                CallState::Done => !(c.replied && (c.committed || age > LATE_LIMIT)),
                _ => age <= LATE_LIMIT,
            }
        });
        self.children.retain(|_, c| {
            c.gone_at
                .is_none_or(|at| now.duration_since(at) < TOMBSTONE_TTL)
        });
    }
}
