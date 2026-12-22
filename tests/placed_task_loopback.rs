//! 다른 머신에 맡긴 task 의 이어받기·중복 방지·취소를 실제 호스트 사이에서 확인한다.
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

use std::time::Duration;

use serde_json::{Value, json};
