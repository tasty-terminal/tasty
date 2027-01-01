#![forbid(unsafe_code)]

//! 네트워크 노드(마스터 · 허브 · leaf)의 호스트와 무관한 부분.
//!
//! 구성 요청과 응답의 모양([`wire`]), 허브가 요청을 하위에 넘기는 규칙([`forward`]), 응답의 크기 제한([`size`]), 마스터가 응답을 합쳐 만드는 그래프([`graph`])와 그것을 새 응답으로 고치는 규칙([`update`]), 소속과 구성 적용 · 해제의 판정([`membership`]), 내려보낼 해제와 적용의 대상과 순서([`plan`]), 전하지 못한 해제의 기록([`release`]), 주기 통신과 위로 올릴 목록([`upward`]), 올린 항목에 대한 마스터의 답([`replies`]), 프로필마다 마지막으로
//! 확인한 기기 ID의 기록([`peers`]), workflow를 받을 수 있는지의 판정([`offer`]), 가중치 식과 맡겨 볼 순서([`weight`]),
//! workflow를 맡기는 자리([`placement`])와 그 상태와 결과가 올라오는 자리([`results`]), 제출을 마스터에 넘기는 자리([`submit`])와 새 작업을 접수하는 문([`intake`]), 넘긴 뒤의 질의와 로컬 실행([`handed`]), 소속을 벗은 노드가 내린 판정([`verdicts`]), 멈춰야 하는 회차와 그 확인([`stops`])을 둔다. 값의 계산과 직렬화 형식만 있고, 접속 · 스레드 · 파일은 이 crate를
//! 쓰는 쪽이 맡는다. 뜻은
//! docs/features/network-nodes/index.md에 있다.

#[cfg(test)]
mod fixtures;
pub mod forward;
pub mod graph;
pub mod handed;
pub mod intake;
pub mod membership;
pub mod offer;
pub mod peers;
pub mod placement;
pub mod plan;
pub mod release;
pub mod replies;
pub mod results;
pub mod size;
pub mod stops;
pub mod submit;
pub mod update;
pub mod upward;
pub mod verdicts;
pub mod weight;
pub mod wire;

pub use graph::{
    Applying, ConfigRecord, Edge, Gone, Graph, Node, NodeName, NodeState, Outcome, merge,
};
pub use membership::{ApplyRequest, Membership, RelayRequest, ReleaseRequest};
pub use offer::{Needs, OFFER_METHOD, Offer, TaskNeeds};
pub use peers::Peers;
pub use placement::WorkflowNodes;
pub use plan::Rejoin;
pub use release::{Undelivered, UndeliveredList};
pub use replies::{Replies, Reply};
pub use results::{HOLDS_METHOD, Progress, Report, WorkflowReports, WorkflowResults};
pub use stops::{StopCause, StoppedRun};
pub use upward::{BelowSeen, Inbox, Outbox, PULL_METHOD, PullRequest, PullResponse};
pub use weight::Weight;
pub use wire::{
    APPLY_METHOD, CONFIGURE_METHOD, ConfigureRequest, ConfigureResponse,
    DEFAULT_MAX_RESPONSE_BYTES, DEFAULT_TIMEOUT_MS, LinkReport, LinkResult, MAX_MAX_RESPONSE_BYTES,
    MIN_MAX_RESPONSE_BYTES, NodeInfo, RELAY_METHOD, RELEASE_METHOD, ROLE_HUB, ROLE_LEAF,
    ROLE_MASTER, Stop,
};
