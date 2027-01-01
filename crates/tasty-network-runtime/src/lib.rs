//! 네트워크 노드(마스터 · 허브 · leaf)의 실행. 이 머신의 역할과 라벨을 들고, 다른 머신이 보낸 구성
//! 요청에 답하고, 마스터일 때 구성을 실행해 그래프를 저장하고 노드들에 소속을 내려보낸다. 위에서 온 구성
//! 적용과 해제로 자기 소속을 저장하고, 허브일 때 자기 네트워크의 요청을 한 칸 아래로 넘긴다.
//!
//! 요청과 응답의 모양, 그래프 취합 같은 규칙은 `tasty-network-nodes`에 있고, 이 crate는 그 규칙을
//! 접속 · 스레드 · 파일 위에서 돌린다. 이 crate를 쓰는 프로그램은 [`Host`]로 기기 ID, 데이터 폴더,
//! 버전을, [`Below`]로 머신 목록과 그 머신으로 가는 요청 채널을 주고 [`NetworkNodes::apply`]로 설정을
//! 넘긴다. 이 crate는 머신 목록 파일과 접속 방법을 모른다.
//!
//! 프로그램의 주 스레드는 네트워크 상태 파일을 읽거나 쓰지 않고, 파일이나 다른 머신을 기다리는 동안 쥐는
//! 잠금을 기다리지 않는다. 주 스레드가 부르는 조회와 시작 요청은 메모리의 사본(`view`)에서 답하고 바로
//! 돌아온다.
//!
//! 구성 요청은 다른 머신에 접속해 기다리므로 부르는 쪽의 주 스레드에서 돌지 않는다. 받는 쪽
//! ([`NetworkNodes::answer_configure`])은 부른 스레드에서 바로 답하고, 마스터의 구성
//! ([`NetworkNodes::start_configure`])은 따로 띄운 스레드에서 돈다.
//! 뜻은 docs/features/network-nodes/index.md에 있다.
//!
//! - `host`: 이 crate를 쓰는 프로그램이 주는 것.
//! - `refusal`: 요청을 받지 않은 까닭.
//! - `service`: 역할과 라벨, 구성의 진행 상태를 든 서비스.
//! - `answer`: 받은 구성 요청에 답하기.
//! - `master`: 마스터의 구성 실행.
//! - `hub`: 허브의 전달.
//! - `fanout`: 구성 요청을 머신 목록 전부에 보내고 답을 모으기. 마스터와 허브가 함께 쓴다.
//! - `below`: 머신 목록과 그 머신으로 가는 요청 채널.
//! - `link`: 머신 하나로 가는 접속과 구성 요청.
//! - `store`: 그래프와 기기 ID 기록, 소속의 저장 위치, 저장된 그래프 보이기.
//! - `channels`: 흐름상 하위로 열어 두는 요청 채널.
//! - `membership`: 이 머신의 소속. 위에서 온 구성 적용과 해제 받기.
//! - `relay`: 요청 채널로 온 요청 가르기와 한 칸 넘기기.
//! - `down`: 마스터가 흐름을 따라 아래로 보내는 요청.
//! - `establish`: 구성이 수립된 뒤 마스터가 내려보내는 해제와 구성 적용.
//! - `labels`: 마스터의 라벨 재조회.
//! - `outbox`: 이 노드의 "위로 올릴 목록"과 `network.pull`에 답하기.
//! - `inbox`: 마스터의 받은 항목 목록과 한 번만 처리하기.
//! - `poll`: 흐름상 하위를 주기마다 당기는 스레드.
//! - `rejoin`: 주기 통신에 다시 답한 노드에 닿지 않은 구성 적용 보내기.
//! - `reach`: 소속이 있는 노드가 지금 닿는지와 그 변화 알리기.
//! - `leave`: 스스로 소속 벗기와 거부한 마스터의 소속 벗기, 이탈 통지 기간의 기억.
//! - `release`: 전하지 못한 해제의 기록과 다시 알리기.
//! - `placement`: 마스터가 네트워크의 머신에 workflow를 맡기기와 가능 여부에 답하기.
//! - `results`: 맡은 workflow의 상태와 결과를 위로 올리기와, 마스터가 그것을 기다리기.
//! - `stops`: 멈춰야 하는 회차를 멈추게 하고 멈춤 확인을 모으기.
//! - `submit`: 이 머신에서 돌리지 않는 제출을 넘기기와, 마스터가 넘어온 제출을 실행으로 만들기.
//! - `handed`: 넘긴 제출의 질의, 손으로 하는 로컬 실행과 그 기록.
//! - `verdicts`: 네트워크에서 벗은 뒤 맡았던 workflow를 멈춘 것을 알리기와, 다시 켜진 뒤 마저 하기.
//! - `changes`: 구성 명령 없이 알게 된 변화를 마스터의 그래프에 적기.
//! - `view`: 주 스레드가 읽는 네트워크 상태의 사본과, 주 스레드가 파일과 느린 잠금에 닿지 않게 하는 표시.

mod answer;
mod below;
mod budgets;
mod changes;
mod channels;
mod down;
mod establish;
mod fanout;
mod handed;
mod host;
mod hub;
mod inbox;
mod labels;
mod leave;
mod link;
mod master;
mod membership;
mod outbox;
mod placement;
mod poll;
mod reach;
mod refusal;
mod rejoin;
mod relay;
mod release;
mod results;
#[cfg(test)]
mod seam;
mod service;
#[cfg(test)]
mod sim_tests;
mod stops;
mod store;
mod submit;
#[cfg(test)]
mod tests;
mod verdicts;
mod view;

pub use below::{Below, Channel, Target};
pub use budgets::{BudgetReading, BudgetSeen, BudgetStatus};
pub use host::{Host, HostError};
pub use master::{MAX_RESPONSE_BYTES_RANGE, TIMEOUT_MS_RANGE};
pub use reach::ReachChange;
pub use refusal::{ERR_NETWORK_REFUSED, Refusal};
pub use relay::{HOST_METHODS, HostCall};
pub use service::NetworkNodes;
pub use view::mark_main_thread;
