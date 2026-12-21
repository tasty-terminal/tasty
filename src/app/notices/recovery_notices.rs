//! JournalApplication이 모은 복원·저장 사실을 알림 항목으로 옮긴다.
use crate::app::App;
use crate::app::journal::notices::{self, RecoveryNotice};
use crate::notification::NotificationLevel;

/// 알림 항목의 출처 표시. 사용자가 보는 출처 이름이 아니라 구분용 값이다.
const SOURCE: &str = "tasty.recovery";

impl App {
    /// 창이나 parked 상태가 준비되면 해당 엔진에 알림을 남긴다.
    pub(crate) fn deliver_recovery_notices(&mut self) {
        let mut pending = std::mem::take(&mut self.pending_recovery_notices);
        pending.extend(self.journal.take_notices());
        if pending.is_empty() {
            return;
        }
        let fallback = self
            .view
            .views
            .keys()
            .find_map(|window| self.engines.of_window(*window));
        for notice in notices::merge_same_level(pending) {
            let Some(destination) = notice.engine.or(fallback).filter(|id| {
                crate::app::window_access::engines_mut!(self)
                    .resolve(*id)
                    .is_some()
            }) else {
                self.pending_recovery_notices.push(notice);
                continue;
            };
            log(&notice);
            if let Some(popup) = &notice.popup {
                self.show_restore_notice(destination, popup);
            }
            self.cascade_notification_pushed(
                destination,
                crate::app::command::NotificationPush {
                    ws_id: 0,
                    surface_id: 0,
                    title: notice.title,
                    body: notice.body,
                    source: SOURCE.into(),
                    level: notice.level,
                    merge: crate::app::command::NotificationMerge::Separate,
                    terminal_event: false,
                    // 호스트 사건과 이미 닫힌 터미널의 경고다.
                    belonging: crate::app::command::NotificationBelonging::Placed,
                    sound: true,
                },
            );
        }
    }

    /// 해당 엔진 창의 오른쪽 위 안내 열에 비포커스 안내를 띄운다. parked 엔진이면 그 엔진이
    /// 창에 붙을 때까지 띄우지 않는다. 오류 알림 항목은 따로 남으므로 안내를 잃지 않는다.
    fn show_restore_notice(
        &mut self,
        destination: crate::runtime::engine::engine_session::EngineId,
        popup: &notices::NoticePopup,
    ) {
        self.next_restore_notice_id = self.next_restore_notice_id.wrapping_add(1);
        let entry = crate::adapters::ui::notices::restore_notice::RestoreNoticeEntry {
            id: self.next_restore_notice_id,
            title: popup.title().to_owned(),
            cause: popup.cause.text().to_owned(),
            label: popup.label().to_owned(),
            path: popup.path.clone(),
            body: self.notice_body(popup),
        };
        if let Some(ctx) = crate::app::window_access::engines_mut!(self).resolve(destination) {
            crate::adapters::ui::notices::restore_notice::push(ctx.state, entry);
        }
    }

    /// 안내 본문. halt 중에는 알림 영역을 열 수 없으므로 halt 사유를 안내에 함께 보인다.
    fn notice_body(&self, popup: &notices::NoticePopup) -> String {
        match (popup.variant, self.journal.halt_reason()) {
            (notices::NoticeVariant::Halt, Some(reason)) => format!(
                "{}

{reason}",
                popup.body()
            ),
            _ => popup.body().to_owned(),
        }
    }

    /// 사용자가 닫은 안내를 거둔다. 안내를 닫아도 원본·저장 상태는 바뀌지 않는다.
    pub(crate) fn collect_restore_notice_acknowledgements(&mut self) {
        for (state, _) in crate::app::window_access::engines_mut!(self).sessions() {
            for id in state.restore_notices.take_acknowledged() {
                tracing::info!(id, "restore notice dismissed");
            }
        }
    }
}

fn log(notice: &RecoveryNotice) {
    match notice.level {
        NotificationLevel::Error => tracing::error!("{}: {}", notice.title, notice.body),
        _ => tracing::warn!("{}: {}", notice.title, notice.body),
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn recovery_targets_the_empty_engine_even_with_another_workspace() {
    if crate::test_support::rerun_alone(
        module_path!(),
        "recovery_targets_the_empty_engine_even_with_another_workspace",
    ) {
        return;
    }
    use winit::window::WindowId;
    let _home = crate::test_support::IsolatedHome::new();
    let event_loop = crate::app::attach::auto_attach::test_rig::event_loop();
    let mut app = crate::app::preset_shutdown_tests::make_gui(event_loop.create_proxy());
    if let Some(pending) = app.engines.pending_id() {
        app.engines.attach_window(
            WindowId::from(u64::MAX - 1),
            pending,
            crate::state::focusing::focus_node::WindowFocus::new(),
        );
    }
    let (state, session) = crate::state::tests::test_state_from_model(Default::default());
    let target = app
        .engines
        .insert_pending(session)
        .unwrap_or_else(|_| panic!("unexpected pending engine"));
    let wid = WindowId::from(u64::MAX - 2);
    app.engines.attach_window(
        wid,
        target,
        crate::state::focusing::focus_node::WindowFocus::new(),
    );
    assert_eq!(app.engines.park(wid, state), Some(target));
    app.pending_recovery_notices.push(RecoveryNotice::warning(
        Some(target),
        "restore".into(),
        "empty engine".into(),
    ));
    app.deliver_recovery_notices();
    let engine = app.engines.get(target).unwrap();
    assert!(engine.core.workspaces().is_empty());
    let rows = crate::ipc::handler::observe::notification::handle_notification_list(
        &engine,
        serde_json::json!(1),
    )
    .result
    .unwrap();
    assert_eq!(rows[0]["body"], "empty engine");
    assert_eq!(rows[0]["source_kind"], "host");
    assert!(rows[0]["workspace_id"].is_null());
    assert!(app.pending_recovery_notices.is_empty());
}
