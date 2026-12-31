//! 네트워크 노드 시험을 한 바이너리로 묶는다. 파일 하나가 모듈 하나다.
//! 시험마다 마스터와 그 아래 호스트를 따로 띄우고 공유 인스턴스는 쓰지 않는다. 데몬은 시험과 같은 빌드 조합이다
//! (`DaemonKind::SameCombo`, docs/dev-guide/e2e-tests.md).
#![cfg(unix)]

#[path = "../attach_common/mod.rs"]
mod attach_common;
#[path = "../common/mod.rs"]
mod common;
#[path = "../network_nodes_common/mod.rs"]
mod network_nodes_common;

mod network_nodes_changes;
mod network_nodes_decline;
mod network_nodes_leave;
mod network_nodes_loopback;
mod network_nodes_membership;
mod network_nodes_placement;
mod network_nodes_poll;
mod network_nodes_questions;
mod network_nodes_recovery;
mod network_nodes_restart;
mod network_nodes_submit;
mod network_nodes_together;
