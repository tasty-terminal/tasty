//! Popup 인스턴스 생명주기: open/event/close, host 발급 instance_id 관리.
//! `send_surface_request` 헬퍼와 `send_command_invoke` 단축키 dispatch 도 포함.

use std::sync::atomic::Ordering;

use serde_json::json;

use crate::protocol::{self, PluginRequest};

use super::{PendingRequest, PendingRequestKind, PluginManager, PopupInstance};

impl PluginManager {
    /// Resolve the issuing surface before a focus change can retarget the command.
    pub fn active_command_surface(&self, plugin: &str, request: Option<u64>) -> Option<u32> {
        let pending = self.pending_requests.get(&request?)?;
        if pending.to != plugin || !self.has_banner_input(plugin, request) {
            return None;
        }
        match &pending.kind {
            PendingRequestKind::CommandInvoke { surface_id, .. } => Some(*surface_id),
            _ => None,
        }
    }

    pub(super) fn send_surface_request(
        &mut self,
        plugin_id: &str,
        method: &str,
        params: serde_json::Value,
        kind: PendingRequestKind,
    ) {
        self.send_owned_surface_request(plugin_id, method, params, kind);
    }

    /// The returned identity exists only after this process accepted the original request.
    pub(super) fn send_owned_surface_request(
        &mut self,
        plugin_id: &str,
        method: &str,
        params: serde_json::Value,
        kind: PendingRequestKind,
    ) -> super::RemotePublication {
        let Some(proc) = self.processes.get(plugin_id) else {
            return super::RemotePublication::NeverSent;
        };
        let id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        let req = PluginRequest::new(method, params, id);
        // 큐 포화와 연결 종료를 구분할 수 있도록 RequestSendError도 기록한다.
        match proc.try_send_request(req) {
            Ok(()) => {
                if method == protocol::METHOD_COMMAND_INVOKE {
                    self.note_banner_input(plugin_id, id);
                }
                self.pending_requests
                    .insert(id, PendingRequest::now(plugin_id, kind));
                super::RemotePublication::Sent(proc.reply_binding())
            }
            Err(e) => {
                tracing::warn!("plugin '{plugin_id}' {method} send failed: {e}");
                super::RemotePublication::NeverSent
            }
        }
    }

    /// Plugin이 contribute한 popup의 새 인스턴스를 연다. plugin process에
    /// `popup.open` IPC를 보낸다.
    ///
    /// 반환값은 호스트가 발급한 instance_id. 추후 `close_popup_instance`에
    /// 같은 id를 넘겨야 한다.
    ///
    /// plugin이 실행 중이 아니거나 popup contribute가 없거나 `popup.open` 을 보내지 못했으면(송신 큐 포화·연결
    /// 종료) `None`. 보내지 못한 인스턴스는 남기지 않는다.
    pub fn open_popup_instance(
        &mut self,
        plugin_id: &str,
        popup_id: &str,
        context: serde_json::Value,
    ) -> Option<u64> {
        if self.find_open_popup_instance(plugin_id, popup_id).is_none()
            && self.popup_decl(plugin_id, popup_id).is_some_and(|decl| {
                matches!(
                    decl.scope_kind,
                    tasty_plugin_protocol::popup_decl::PopupScopeKind::Workspace
                        | tasty_plugin_protocol::popup_decl::PopupScopeKind::Pane
                        | tasty_plugin_protocol::popup_decl::PopupScopeKind::Tab
                )
            })
        {
            return None;
        }
        self.open_targeted_popup_instance(plugin_id, popup_id, context)
    }

    /// Open after the host has validated the explicit popup.show target and its owning window.
    pub fn open_targeted_popup_instance(
        &mut self,
        plugin_id: &str,
        popup_id: &str,
        context: serde_json::Value,
    ) -> Option<u64> {
        if !self.processes.contains_key(plugin_id) {
            tracing::warn!(
                "popup.open: plugin '{plugin_id}' is not running, dropping popup '{popup_id}'"
            );
            return None;
        }
        if let Some(existing) = self.find_open_popup_instance(plugin_id, popup_id) {
            return Some(existing);
        }
        let contribute = self.resolve_open_popup_contribute(plugin_id, popup_id)?;
        let instance_id = self.next_popup_instance_id;
        self.next_popup_instance_id = self.next_popup_instance_id.wrapping_add(1);
        self.popup_instances.insert(
            instance_id,
            PopupInstance {
                plugin_id: plugin_id.to_string(),
                popup_id: popup_id.to_string(),
                contribute,
                z_seq: super::next_popup_z_seq(),
            },
        );
        let sent = self.send_owned_surface_request(
            plugin_id,
            protocol::METHOD_POPUP_OPEN,
            json!({
                "popup_id": popup_id,
                "instance_id": instance_id,
                "context": context,
            }),
            PendingRequestKind::PopupOpen { instance_id },
        );
        if matches!(sent, super::RemotePublication::NeverSent) {
            self.popup_instances.remove(&instance_id);
            return None;
        }
        // 송신이 받아들여진 직후에 키를 붙이고 선언 색인에 올린다. 성공 응답 전에도 같은 선언
        // 재요청은 이 id 를 돌려받는다.
        self.popup_keys.assign(instance_id, plugin_id, popup_id);
        Some(instance_id)
    }

    /// 계정 창이 보일 페이지 인스턴스를 연다. 이 인스턴스는 계정 창이 그리므로 메인 창에 장착하지 않는다
    /// ([`Self::is_account_page`]). 선언의 범위는 보지 않는다. 같은 선언이 이미 팝업으로 열려 있으면 `None` 이다.
    /// 먼저 닫아야 한다.
    pub fn open_account_page(&mut self, plugin_id: &str, popup_id: &str) -> Option<u64> {
        if self.find_open_popup_instance(plugin_id, popup_id).is_some() {
            return None;
        }
        let id = self.open_targeted_popup_instance(plugin_id, popup_id, serde_json::Value::Null)?;
        self.account_page = Some(id);
        Some(id)
    }

    /// 계정 창이 그리는 인스턴스인지. 플러그인이 같은 팝업을 `popup.show`로 요청해도 창에 장착하지 않게 한다.
    pub fn is_account_page(&self, instance_id: u64) -> bool {
        self.account_page == Some(instance_id)
    }

    /// 계정 페이지 `instance_id` 의 Tab 이 끝을 지난 방향을 한 번 꺼낸다.
    pub fn take_account_page_exit(
        &mut self,
        instance_id: u64,
    ) -> Option<tasty_plugin_protocol::FocusExitWire> {
        self.is_account_page(instance_id)
            .then(|| self.account_page_exit.take())
            .flatten()
    }

    /// plugin 이 `popup.open` 에 오류로 답했다. 그 인스턴스는 열리지 않았으므로 호스트 쪽 인스턴스를 지우고
    /// (plugin 에 `popup.closed` 는 보내지 않는다) 호스트가 포커스·결속을 풀 수 있게 기록한다.
    ///
    /// 인스턴스 id 는 다시 쓰지 않으므로, 닫힌 뒤 같은 선언을 새로 연 경우의 옛 응답은 지금 인스턴스와
    /// 맞지 않아 아무것도 지우지 않는다. 선언 색인은 이 자리에서 빠지므로 같은 루프의 재요청은 새
    /// 인스턴스를 받는다.
    pub(super) fn fail_popup_open(&mut self, plugin_id: &str, instance_id: u64, error: &str) {
        tracing::warn!("plugin '{plugin_id}' popup.open failed (instance {instance_id}): {error}");
        let Some(inst) = self.popup_instances.get(&instance_id) else {
            return;
        };
        if inst.plugin_id != plugin_id {
            return;
        }
        let Some((_, key)) = self.drop_popup_instance(instance_id) else {
            return;
        };
        self.failed_popup_opens
            .push(super::FailedPopupOpen { instance_id, key });
    }

    /// 열기 요청이 오류로 끝나 지운 popup 인스턴스를 꺼낸다. 호스트는 각 창의 결속에서 지워 포커스 노드를 푼다.
    pub fn take_failed_popup_opens(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.failed_popup_opens)
            .into_iter()
            .map(|f| f.instance_id)
            .collect()
    }

    /// popup 인스턴스를 닫는다. plugin에 `popup.closed` fire-and-forget IPC를 보내고
    /// 호스트 측 인스턴스도 제거. 닫는 이유는 [`PopupCloseReason`] 그대로 전달.
    pub fn close_popup_instance(
        &mut self,
        instance_id: u64,
        reason: tasty_plugin_protocol::PopupCloseReason,
    ) {
        // 키·선언 색인·마지막 프레임과 호스트의 버퍼 매핑도 함께 해제한다.
        let Some((inst, _)) = self.drop_popup_instance(instance_id) else {
            return;
        };
        // plugin process가 살아있을 때만 알린다. 종료 중이면 다음 spawn에서 새 인스턴스 id로 시작.
        if self.processes.contains_key(&inst.plugin_id) {
            self.send_surface_request(
                &inst.plugin_id,
                protocol::METHOD_POPUP_CLOSED,
                json!({
                    "instance_id": instance_id,
                    "reason": reason,
                }),
                PendingRequestKind::Other,
            );
        }
    }

    /// 프로세스 없이 팝업 렌더·입력 전달을 시험하기 위한 인스턴스를 만든다. 실제 열기처럼 노드 키를
    /// 할당하고 선언 색인에 올린다. 같은 id 가 있으면 그 인스턴스를 먼저 무통지로 지운다.
    /// test-support 기능을 켰을 때만 제공한다.
    #[cfg(any(test, feature = "test-support"))]
    pub fn insert_popup_instance_for_test(&mut self, instance_id: u64, instance: PopupInstance) {
        // 같은 id 로 다시 주입하는 시험은 옛 인스턴스를 알리지 않고 버린다.
        let _ = self.drop_popup_instance(instance_id);
        self.popup_keys
            .assign(instance_id, &instance.plugin_id, &instance.popup_id);
        self.popup_instances.insert(instance_id, instance);
    }

    /// 프로세스 없이 팝업 렌더를 시험하기 위해 그 인스턴스가 받은 최근 프레임을 둔다.
    /// test-support 기능을 켰을 때만 제공한다.
    #[cfg(feature = "test-support")]
    pub fn insert_popup_mesh_frame_for_test(
        &mut self,
        instance_id: u64,
        frame: super::EguiMeshFrame,
    ) {
        self.popup_mesh_frames.insert(instance_id, frame);
    }

    /// id 로 열린 popup 인스턴스 하나를 찾는다. 화면 트리에서 얻은 id 의 메타 조회에 쓴다.
    pub fn popup_instance(&self, instance_id: u64) -> Option<&PopupInstance> {
        self.popup_instances.get(&instance_id)
    }

    /// 현재 활성 popup 인스턴스 목록. PopupManager 렌더 / debug IPC가 사용.
    pub fn popup_instances(&self) -> impl Iterator<Item = (u64, &PopupInstance)> {
        self.popup_instances.iter().map(|(k, v)| (*k, v))
    }

    /// 창이 플러그인 팝업을 앞으로 올린 뒤 조회용 전역 순번을 갱신한다.
    pub fn touch_popup_instance_z(&mut self, instance_id: u64) {
        if let Some(inst) = self.popup_instances.get_mut(&instance_id) {
            inst.z_seq = super::next_popup_z_seq();
        }
    }

    /// 단축키에 연결된 플러그인 명령을 실행하고 SurfaceResult 응답으로 화면을 갱신한다.
    pub fn send_command_invoke(&mut self, plugin_id: &str, surface_id: u32, command_id: &str) {
        if !self.processes.contains_key(plugin_id) {
            tracing::warn!(
                "command.invoke: plugin '{}' is not running, dropping command '{}'",
                plugin_id,
                command_id
            );
            return;
        }
        self.send_surface_request(
            plugin_id,
            protocol::METHOD_COMMAND_INVOKE,
            json!({
                "surface_id": surface_id,
                "command_id": command_id,
            }),
            PendingRequestKind::CommandInvoke {
                surface_id,
                binding: self
                    .surfaces
                    .get(&surface_id)
                    .map(|entry| entry.handles.binding()),
            },
        );
    }
}
