//! 갑자기 꺼진 호스트가 같은 홈으로 다시 시작했을 때를 실제 프로세스로 확인한다: 저장된 구성을 복원하는지
//! (`restart_restore`), workflow 가 이어지는지(`workflow_crash`).
//! 시험마다 호스트를 여러 번 띄운다. 응답 상한이 있는 다른 시험과 함께 돌면 그 시험이 늦어지므로 별도
//! 바이너리로 둔다(cargo 는 시험 바이너리를 하나씩 차례로 돌린다).
#![cfg(unix)]

mod common;
#[path = "attach_common/restart_restore.rs"]
mod restart_restore;
#[path = "attach_common/restartable_host.rs"]
mod restartable_host;
#[path = "attach_common/workflow_crash.rs"]
mod workflow_crash;

use std::time::Duration;

use serde_json::{Value, json};
