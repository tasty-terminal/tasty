//! 플러그인 popup·banner의 닫기 요청과 포커스 변경을 전달한다.

use crate::app::App;
use crate::state::MainViewState;
use crate::view::ui::View;

/// 부모 popup이 닫히면 자식 피커를 취소한다. 데이터를 지우지 않고 결과를 채워
/// 기존 결과 처리 경로가 요청한 플러그인에 취소를 알릴 수 있게 한다.
pub(crate) fn cancel_child_file_picker(
    state: &mut MainViewState,
    closed: &[(u64, tasty_plugin_protocol::PopupCloseReason)],
) {
    cancel_pickers(state, closed, false);
}

fn cancel_pickers(
    state: &mut MainViewState,
    closed: &[(u64, tasty_plugin_protocol::PopupCloseReason)],
    keep_scope_orphans: bool,
) {
    use crate::adapters::ui::popup::kinds::file_picker::{FILE_PICKER_POPUP_ID, instances};
    let mut children = Vec::new();
    for entry in state.popups.entries_of_mut(FILE_PICKER_POPUP_ID) {
        if keep_scope_orphans && entry.layout_key().is_none() {
            continue;
        }
        let (open, iid) = (entry.open, entry.instance);
        let Some(data) = instances::picker_of_mut(&mut entry.payload) else {
            continue;
        };
        let Some(owner) = data.requester.as_ref().and_then(|r| r.owner_popup_instance) else {
            continue;
        };
        if !open || !closed.iter().any(|(closed, _)| *closed == owner) {
            continue;
        }
        instances::cancel_with_parent(data);
        children.push(iid);
    }
    if !children.is_empty() {
        state.popups.mark_stale_frame();
    }
    // A hidden child never runs its draw callback. Close the shell here; the close
    // hook hands its settled result to the existing exactly-once drain.
    for iid in children {
        // intent-exempt: parent-close lifecycle.
        state.popups.close_instance(
            iid,
            crate::adapters::ui::popup::PopupCloseReason::ParentClosed,
        );
    }
}

/// 닫기 요청을 모든 상태의 닫기 큐에 넣는다. 어느 창이 자식 피커를 갖는지 몰라 모든 상태에 넣고
/// 비울 때 instance_id로 중복을 제거한다. 상태가 하나도 없으면 비울 곳이 없어 매니저를 직접 닫는다.
pub(crate) fn enqueue_popup_closes<'a>(
    sessions: impl Iterator<Item = &'a mut MainViewState>,
    mgr: Option<&mut crate::plugin::PluginManager>,
    closes: &[(u64, tasty_plugin_protocol::PopupCloseReason)],
) {
    let mut queued = false;
    for s in sessions {
        s.plugin_popup_closes.extend_from_slice(closes);
        queued = true;
    }
    if !queued && let Some(mgr) = mgr {
        for (instance_id, reason) in closes {
            mgr.close_popup_instance(*instance_id, *reason);
        }
    }
}

/// 버리는 창의 plugin 팝업을 그 자리에서 닫는다. 팝업은 범위 노드인 창의 자식이라 창과 함께 닫힌다.
/// 결속한 창 범위 plugin 팝업의 닫기를 버리는 state와 남은 state(`others`, parked 포함) 모두의 큐에 넣고
/// 같은 drain을 바로 적용한다. 자식 피커는 부모와 다른 창에 열릴 수 있어 모든 state에서 취소하고,
/// 매니저는 instance_id 중복 제거로 한 번만 닫는다. 남은 창의 다음 drain으로 미루면 같은 회차의 다시 열기가
/// 곧 닫힐 인스턴스를 받는다. 남은 state의 피커 결과는 평소 경로(닫기 훅 → 결과 배달)로 간다. 버리는 state는
/// 다시 그려지지 않으므로 닫힌 피커의 결과를 닫기 훅 대신 여기서 꺼내 요청한 plugin에 보낸다.
/// 본체 호출자의 결과는 이 state와 함께 버려지므로 보내지 않는다.
pub(crate) fn close_retired_window<'a>(
    retired: &mut MainViewState,
    others: impl Iterator<Item = &'a mut MainViewState>,
    mut mgr: Option<&mut crate::plugin::PluginManager>,
) {
    retired.banners.retain_instances(|_| false);
    let mut remaining: Vec<&mut MainViewState> = others.collect();
    let mut reasons = std::collections::HashMap::new();
    for state in std::iter::once(&*retired).chain(remaining.iter().map(|s| &**s)) {
        for &(id, reason) in &state.plugin_popup_closes {
            reasons.entry(id).or_insert(reason);
        }
    }
    let closes: Vec<_> = retired
        .popups
        .plugin_popup_ids()
        .map(|id| {
            (
                id,
                reasons
                    .get(&id)
                    .copied()
                    .unwrap_or(tasty_plugin_protocol::PopupCloseReason::HostShutdown),
            )
        })
        .collect();
    enqueue_popup_closes(
        std::iter::once(&mut *retired).chain(remaining.iter_mut().map(|s| &mut **s)),
        mgr.as_deref_mut(),
        &closes,
    );
    drain_plugin_popup_events(
        std::iter::once(&mut *retired).chain(remaining.iter_mut().map(|s| &mut **s)),
        mgr.as_deref_mut(),
    );
    for closed in retired.popups.take_closed_queue() {
        crate::adapters::ui::popup::kinds::file_picker::instances::finish(retired, &closed);
    }
    for (outcome, requester) in crate::app::dispatch::file_picker::take_outcomes(retired) {
        if let Some(req) = requester {
            crate::adapters::ipc::handler::extensions::file_picker::deliver_result(
                mgr.as_deref_mut(),
                &req,
                &outcome,
            );
        }
    }
}

/// 열기 요청이 실패해 매니저가 지운 plugin popup 인스턴스를 이 창의 결속·창 범위 목록에서 지운다. 포커스 노드였으면
/// 그 노드는 살아 있지 않게 되어(`MainViewState::popup_focus`) 다음 사건부터 포커스가 아래 노드로 돌아간다.
pub(crate) fn forget_failed_popup_opens(
    state: &mut MainViewState,
    failed: &[tasty_host_plugin::FailedPopupOpen],
) {
    for failure in failed {
        let id = failure.instance_id;
        if state.popups.plugin_node_key(id) == failure.key
            || state.popups.plugin_scope(id).is_none()
        {
            state.plugin_popup_bound_scopes.remove(&id);
            // The failed open was never acknowledged. Keep its children in their original layout.
            state.popups.detach_plugin(id);
        }
    }
}

/// 상태마다 쌓인 popup·banner 닫기와 포커스 변경을 매니저에 전달한다. 그 전에 매니저가 열기 실패로 지운 popup
/// 인스턴스를 각 창의 결속에서 지워, 그 인스턴스가 포커스 노드였으면 바로 풀리게 한다(`plugin_node_alive`).
pub(crate) fn drain_plugin_popup_events<'a>(
    sessions: impl Iterator<Item = &'a mut MainViewState>,
    mut mgr: Option<&mut crate::plugin::PluginManager>,
) {
    let failed = mgr
        .as_deref_mut()
        .map(|m| m.take_failed_popup_open_records())
        .unwrap_or_default();
    let mut drained_closes: Vec<(u64, tasty_plugin_protocol::PopupCloseReason)> = Vec::new();
    let mut drained_focus_bumps: Vec<u64> = Vec::new();
    let mut states: Vec<_> = sessions.collect();
    for s in &mut states {
        forget_failed_popup_opens(s, &failed);
        drained_closes.append(&mut s.plugin_popup_closes);
        super::plugin_banner::flush_banner_closes(s, mgr.as_deref_mut());
        for id in std::mem::take(&mut s.plugin_popup_focus_bumps) {
            if s.popups.raise_plugin(id) {
                drained_focus_bumps.push(id);
            }
        }
    }
    // Collect the explicit reasons from all roots before appending forced descendant closes.
    // Closing the host parent may already have removed the plugin node from its owner list.
    let mut descendants = Vec::new();
    for state in &mut states {
        for &(id, _) in &drained_closes {
            state.popups.close_plugin_branch(id);
        }
        descendants.extend(state.popups.take_parent_closed_plugins());
    }
    drained_closes.extend(
        descendants
            .into_iter()
            .map(|id| (id, tasty_plugin_protocol::PopupCloseReason::HostShutdown)),
    );
    if drained_closes.is_empty() && drained_focus_bumps.is_empty() {
        return;
    }
    for state in states {
        cancel_child_file_picker(state, &drained_closes);
        for &(id, _) in &drained_closes {
            state.plugin_popup_bound_scopes.remove(&id);
        }
    }
    let Some(mgr) = mgr else {
        return;
    };
    // 같은 인스턴스는 첫 닫기 사유만 처리한다.
    let mut seen = std::collections::HashSet::new();
    for (instance_id, reason) in drained_closes {
        if seen.insert(instance_id) {
            mgr.close_popup_instance(instance_id, reason);
        }
    }
    for instance_id in drained_focus_bumps {
        mgr.touch_popup_instance_z(instance_id);
    }
}

fn finish_layout_change<'a>(
    states: impl Iterator<Item = &'a mut MainViewState>,
    mgr: Option<&mut crate::plugin::PluginManager>,
    ids: &[u64],
    notify: bool,
    acknowledged: bool,
) {
    let mut states: Vec<_> = states.collect();
    let targets: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    let mut reasons = std::collections::HashMap::new();
    for state in &mut states {
        state.plugin_popup_closes.retain(|&(id, reason)| {
            if targets.contains(&id) {
                reasons.entry(id).or_insert(reason);
                return false;
            }
            true
        });
    }
    let closes: Vec<_> = targets
        .into_iter()
        .map(|id| {
            (
                id,
                reasons
                    .remove(&id)
                    .unwrap_or(tasty_plugin_protocol::PopupCloseReason::HostShutdown),
            )
        })
        .collect();
    for state in states {
        if notify {
            cancel_pickers(state, &closes, true);
        }
        for &(id, _) in &closes {
            state.popups.detach_plugin(id);
            state.plugin_popup_bound_scopes.remove(&id);
        }
    }
    if let Some(mgr) = mgr {
        for (id, reason) in closes {
            if notify {
                mgr.close_popup_instance(id, reason);
            } else if !acknowledged {
                mgr.forget_popup_instance(id);
            }
        }
    }
}

impl App {
    /// Consume only deleted plugin nodes at the publication or mirror boundary.
    pub(crate) fn finish_plugin_popup_layout_change(&mut self, ids: &[u64], acknowledged: bool) {
        if ids.is_empty() {
            return;
        }
        let notify = acknowledged && self.state.shutdown.is_none();
        let states = self
            .view
            .views
            .values_mut()
            .filter_map(|view| view.as_main_mut().map(|main| &mut main.state))
            .chain(self.engines.parked_popup_views_mut());
        finish_layout_change(
            states,
            self.plugin_manager.as_mut(),
            ids,
            notify,
            acknowledged,
        );
    }

    /// 렌더·IPC·debug 닫기를 같은 큐로 보내 자식 피커도 정리한다.
    pub(crate) fn enqueue_plugin_popup_close(
        &mut self,
        instance_id: u64,
        reason: tasty_plugin_protocol::PopupCloseReason,
    ) {
        enqueue_popup_closes(
            crate::app::window_access::engines_mut!(self)
                .sessions()
                .map(|(s, _)| s),
            self.plugin_manager.as_mut(),
            &[(instance_id, reason)],
        );
    }

    /// 버리는 창의 plugin 팝업과 자식 피커를 그 자리에서 닫는다. 창은 이미 창 목록에서 빠져 있다.
    pub(crate) fn close_retired_window_popups(&mut self, retired: &mut MainViewState) {
        close_retired_window(
            retired,
            crate::app::window_access::engines_mut!(self)
                .sessions()
                .map(|(s, _)| s),
            self.plugin_manager.as_mut(),
        );
    }

    pub(crate) fn dispatch_plugin_popup_events(&mut self) {
        self.close_gone_plugin_banners();
        drain_plugin_popup_events(
            crate::app::window_access::engines_mut!(self)
                .sessions()
                .map(|(s, _)| s),
            self.plugin_manager.as_mut(),
        );
        // 닫기는 큐에 들어간 뒤 여기서 적용된다. 그 사이에 그린 프레임에는 팝업과 WebView 구멍이 남아 있고 뒤이어
        // 그릴 계기가 없을 수 있다.
        for main in self.main_windows_iter_mut() {
            if main.state.popups.take_stale_frame() {
                main.mark_dirty();
            }
        }
    }
}
