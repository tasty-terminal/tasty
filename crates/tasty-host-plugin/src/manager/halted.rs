//! 저널이 중단되기 전에 다른 플러그인으로 전달한 호출을 끝낸다. 대상이나 hook을 새로 부르지 않는다.

use std::time::Instant;

use super::{PendingRequest, PendingRequestKind, PluginManager};

/// 중단 뒤 부르지 않는 대상의 회신 코드. 중단 뒤 새로 온 요청의 거절과 같다.
const REFUSED: i32 = -32000;

impl PluginManager {
    /// 대상이 이미 받은 호출은 대상의 응답·끊김·기한으로 끝내고, 대상을 부르기 전 hook을 기다리던 호출은
    /// `refusal`로 거절한다.
    pub(super) fn settle_forwarded_calls_while_halted(&mut self, refusal: &str, now: Instant) {
        self.drop_hooks_not_started(refusal);
        for (plugin_id, response) in self.take_responses_while_halted() {
            let relays = self
                .pending_requests
                .get(&response.id)
                .is_some_and(|pending| ends_without_new_work(&pending.kind));
            if relays {
                self.handle_plugin_response(&plugin_id, response);
            }
        }
        // 응답 채널은 끊긴 뒤에도 남은 응답을 돌려주므로, 위에서 모두 전달한 다음 남은 호출만 끝낸다.
        let ended: Vec<String> = self
            .processes
            .iter()
            .filter(|(_, process)| {
                process
                    .disconnect_reported
                    .load(std::sync::atomic::Ordering::Relaxed)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for plugin_id in ended {
            self.cancel_pending_namespace_calls(&plugin_id, "the plugin disconnected");
        }
        let expired = self
            .pending_requests
            .iter()
            .filter(|(_, pending)| pending.kind.deadline().is_some_and(|at| now >= at))
            .map(|(id, _)| *id)
            .collect();
        self.expire_requests(expired, now);
    }

    /// 전달한 호출의 가장 이른 응답 기한. 중단된 루프는 `pump`의 타이머를 돌지 않으므로 이 시각에 깨어나야 한다.
    /// 중단 뒤에는 연결 완료를 기록하지 않으므로 연결 대기 시간만큼 미루지 않는다.
    pub fn halted_answer_deadline(&self) -> Option<Instant> {
        self.pending_requests
            .values()
            .filter_map(|pending| pending.kind.deadline())
            .min()
    }

    /// 아직 시작하지 않은 대상 호출과 이벤트 전달을 지우고, 대상의 응답 뒤에 부를 hook을 뗀다.
    fn drop_hooks_not_started(&mut self, refusal: &str) {
        let chained: Vec<u64> = self
            .pending_requests
            .iter()
            .filter(|(_, pending)| {
                matches!(
                    pending.kind,
                    PendingRequestKind::ExtensionPreIpcHook { .. }
                        | PendingRequestKind::ExtensionPreEventHook { .. }
                        | PendingRequestKind::NamespaceInvokeWithPostHook { .. }
                )
            })
            .map(|(id, _)| *id)
            .collect();
        for id in chained {
            let Some(pending) = self.pending_requests.remove(&id) else {
                continue;
            };
            match pending.kind {
                PendingRequestKind::NamespaceInvokeWithPostHook {
                    target_plugin_id,
                    final_caller,
                    deadline,
                    ..
                } => {
                    let kind = final_caller.waiting_for(target_plugin_id, deadline);
                    self.pending_requests
                        .insert(id, PendingRequest { kind, ..pending });
                }
                PendingRequestKind::ExtensionPreIpcHook { .. } => {
                    self.record_origin_hop(
                        id,
                        &pending,
                        pending.sent_at.elapsed(),
                        tasty_telemetry::slow_requests::HopOutcome::Cancelled,
                        true,
                    );
                    if let PendingRequestKind::ExtensionPreIpcHook { final_caller, .. } =
                        pending.kind
                    {
                        self.send_final_error(final_caller, REFUSED, refusal.to_owned());
                    }
                }
                _ => {}
            }
        }
    }

    fn take_responses_while_halted(&mut self) -> Vec<(String, crate::protocol::PluginResponse)> {
        let mut responses = self.take_held_responses();
        for (id, process) in &self.processes {
            while let Ok(response) = process.resp_rx.try_recv() {
                responses.push((id.clone(), response));
            }
        }
        responses
    }
}

/// 응답을 처리해도 플러그인을 새로 부르지 않고 기다리던 쪽만 끝나는 요청.
fn ends_without_new_work(kind: &PendingRequestKind) -> bool {
    match kind {
        PendingRequestKind::NamespaceInvoke { .. }
        | PendingRequestKind::PluginToPluginNamespace { .. }
        | PendingRequestKind::ExtensionPostIpcHook { .. }
        | PendingRequestKind::SurfaceRetire { .. } => true,
        #[cfg(debug_assertions)]
        PendingRequestKind::DebugExtensionInvokeHook { .. } => true,
        _ => false,
    }
}
