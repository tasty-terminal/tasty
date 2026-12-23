//! 다른 머신에 맡긴 task 의 이어받기·중복 방지·취소를 실제 호스트 사이에서 확인한다.
//! 같은 홈으로 다시 시작한 호스트가 저장된 구성을 복원하는지(`restart_restore`), 갑자기 꺼진 호스트의
//! workflow 가 이어지는지(`workflow_crash`)도 여기서 본다.
//! 시험마다 호스트를 둘 이상 띄운다. 응답 상한이 있는 다른 시험과 함께 돌면 그 시험이 늦어지므로 별도
//! 바이너리로 둔다(cargo 는 시험 바이너리를 하나씩 차례로 돌린다).
#![cfg(unix)]

mod common;
#[path = "attach_common/machines_pools.rs"]
mod machines_pools;
#[path = "attach_common/machines_recovery.rs"]
mod machines_recovery;
#[path = "attach_common/machines_withdraw.rs"]
mod machines_withdraw;
#[path = "attach_common/restart_restore.rs"]
mod restart_restore;
#[path = "attach_common/workflow_crash.rs"]
mod workflow_crash;

use std::time::Duration;

use serde_json::{Value, json};
