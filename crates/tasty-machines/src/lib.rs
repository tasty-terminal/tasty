#![forbid(unsafe_code)]

//! 이 Tasty 가 요청을 보낼 수 있는 다른 머신의 목록과, 그 머신의 Tasty 로 가는 통로.
//!
//! 머신 하나는 이름, 접속에 쓰는 `tasty-attach` 프로필, 라벨로 이뤄진다. 목록은 데이터 홈의
//! `machines.json` 에 둔다. 접속과 인증은 프로필이 정하는 것(SSH 터널 또는 loopback 포트)을 그대로
//! 쓰고, 통로로 보낸 요청은 그 머신의 Tasty 가 로컬 JSON-RPC 와 같은 권한으로 처리한다.
//!
//! 이 크레이트는 머신에서 무엇을 실행하는지 모른다. 목록을 읽고 쓰는 것, 통로를 여는 것, 그 머신이
//! 지금 얼마나 쓰이고 있는지 묻는 것만 한다.

mod link;
mod registry;

pub use link::{CallError, Capacity, Limit, Link, Usage};
pub use registry::{Machine, Machines, RegistryError, valid_name};
