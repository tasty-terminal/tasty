//! 네트워크 노드의 "위로 올릴 목록"에 시험 항목을 넣는다. 제출과 결과 항목이 생기기 전에 주기 통신으로
//! 항목이 한 칸씩 올라가는 것을 보는 용도다.

#![cfg(debug_assertions)]

use tasty_ipc::protocol::JsonRpcResponse;

use crate::app::services::AppServices;

/// `network.debug_outbox_push` — `{ body? }`. 종류가 `debug`인 항목 하나를 담게 하고
/// `{origin, queued}`를 답한다. 목록에 담아 저장하는 일은 주 스레드가 하지 않으므로 순번은
/// `network.pending`으로 읽는다. 한 프레임에 들지 않는 항목은 `item_too_large`로 거절한다.
pub(in super::super) fn handle_outbox_push(
    core: &AppServices,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let body = params.get("body").cloned().unwrap_or_default();
    super::super::network::answer(id, core.network.push_item_later("debug", body))
}
