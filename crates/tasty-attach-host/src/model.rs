//! Common attach model boundary. Persistence and operation execution stay on the platform.
use crate::attach::OccupancyRegistry;
use crate::router::Target;
use crate::stream::{
    AttachedWorkspaceDescriptor, ForwardOrigin, StreamControl, StreamFrame, StreamTag, StructuralOp,
};
use crate::stream_hub::{PushResult, StreamHub};
use std::sync::Weak;

pub trait HostModel {
    type Classification;
    fn owns(&self, target: Target) -> bool;
    fn workspace_descriptor(
        &self,
        index: usize,
        workspace: u32,
        class: &Self::Classification,
    ) -> AttachedWorkspaceDescriptor;
}

pub struct Admission {
    pub workspace: u32,
    pub registration: u128,
    pub binding: Weak<()>,
}

/// 원격 홀더가 보낸 구조 변경 요청 하나. `PumpOutcome::structural_ops` 의 항목이
/// 그대로 이 네 값이다.
pub struct InboundOp {
    pub client: u32,
    pub op_id: u64,
    pub op: StructuralOp,
    pub origin: ForwardOrigin,
}

impl InboundOp {
    pub fn authorize(&self, hub: &StreamHub, grants: &OccupancyRegistry) -> Option<Admission> {
        let (registration, binding) = hub.client_identity(self.client)?;
        let Some(workspace) = grants.workspace_held_by(self.client) else {
            refuse(hub, self.client, self.op_id, "not workspace holder".into());
            return None;
        };
        if !grants.workspace_attachment_ready(workspace) {
            refuse(
                hub,
                self.client,
                self.op_id,
                "workspace attachment is still initializing".into(),
            );
            return None;
        }
        Some(Admission {
            workspace,
            registration,
            binding,
        })
    }
}

/// 실패를 알린다. 알리지 못하면 연결을 해제한다. 요청한 쪽의 대기에는 기한이 없고 연결이 끝나야 풀린다.
pub fn refuse(hub: &StreamHub, client: u32, op_id: u64, reason: String) {
    let reason = Some(reason);
    if !reply_with_created(
        hub, client, op_id, false, reason, None, None, None, None, None,
    ) {
        hub.unregister(client);
    }
}

#[allow(clippy::too_many_arguments)] // reason: 프레임의 선택 필드를 그대로 받는다
pub fn reply_with_created(
    hub: &StreamHub,
    client: u32,
    op_id: u64,
    ok: bool,
    reason: Option<String>,
    created_surface_id: Option<u32>,
    created_workspace_id: Option<u32>,
    history_omitted: Option<u32>,
    undo_save_failed: Option<bool>,
    workspace_closed: Option<bool>,
) -> bool {
    let result = StreamControl::StructuralResult {
        op_id,
        ok,
        reason,
        created_surface_id,
        created_workspace_id,
        history_omitted,
        undo_save_failed,
        workspace_closed,
    };
    match serde_json::to_vec(&result) {
        Ok(payload) => {
            hub.push(client, StreamFrame::new(StreamTag::Control, payload)) == PushResult::Sent
        }
        Err(error) => {
            tracing::error!("remote result encoding failed: {error}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_structural_request_needs_a_live_registration_and_ready_workspace() {
        let mut grants = OccupancyRegistry::default();
        let hub = StreamHub::new();
        let client = hub.alloc_id();
        let request = InboundOp {
            client,
            op_id: 19,
            op: StructuralOp::CloseWorkspace {
                anchor_surface_id: 42,
            },
            origin: ForwardOrigin::User,
        };
        assert!(request.authorize(&hub, &grants).is_none());
        let receiver = hub.register(client);
        let expect_refusal = |reason: &str| {
            let frame = receiver.try_recv().unwrap();
            let result: StreamControl = serde_json::from_slice(&frame.payload).unwrap();
            assert!(
                matches!(result, StreamControl::StructuralResult {op_id:19, ok:false, reason:Some(text), ..} if text==reason)
            );
        };
        assert!(request.authorize(&hub, &grants).is_none());
        expect_refusal("not workspace holder");
        let seq = grants
            .acquire_workspace(12, &[42], &[42], client)
            .unwrap()
            .granted_seq;
        grants.set_attachment_ready(client, seq, false);
        assert!(request.authorize(&hub, &grants).is_none());
        expect_refusal("workspace attachment is still initializing");
        grants.set_attachment_ready(client, seq, true);
        let admitted = request.authorize(&hub, &grants).unwrap();
        assert_eq!(admitted.workspace, 12);
        assert!(hub.matches_client_binding(client, &admitted.binding));
        hub.unregister(client);
        let _next = hub.register(client);
        assert!(!hub.matches_client_binding(client, &admitted.binding));
    }

    /// 거절을 넣을 자리가 없으면 연결을 해제한다. 요청한 쪽의 대기에는 기한이 없다.
    #[test]
    fn a_refusal_that_cannot_be_queued_ends_the_connection() {
        let grants = OccupancyRegistry::default();
        let hub = StreamHub::new();
        let client = hub.alloc_id();
        let _receiver = hub.register(client);
        while hub.push(client, StreamFrame::new(StreamTag::Data, vec![0])) == PushResult::Sent {}
        assert!(hub.client_binding(client).is_some());
        let request = InboundOp {
            client,
            op_id: 19,
            op: StructuralOp::CloseWorkspace {
                anchor_surface_id: 42,
            },
            origin: ForwardOrigin::User,
        };
        assert!(request.authorize(&hub, &grants).is_none());
        assert!(hub.client_binding(client).is_none());
    }
}
