//! Engine delivery queues. View selection only produces values; it owns no lifecycle executor.
use crate::core::host_event::PendingHostEvent;
use crate::runtime::engine::engine_access::EngineMut;
impl EngineMut<'_> {
    pub fn enqueue_host_event(&mut self, event: PendingHostEvent) {
        self.runtime.pending_host_events.push(event);
    }

    pub fn take_pending_host_events(&mut self) -> Vec<PendingHostEvent> {
        std::mem::take(&mut self.runtime.pending_host_events)
    }

    /// 간격이 지난 마지막 surface 크기를 쌓는다. 그리기가 멈춰도 메인 루프가 회차마다 부른다.
    #[cfg(feature = "gui")]
    pub(crate) fn enqueue_due_surface_sizes(&mut self, now: std::time::Instant) {
        let core = &*self.core;
        let due = self
            .runtime
            .surface_sizes
            .take_due(now, |id| core.has_surface(id));
        self.runtime.pending_host_events.extend(due);
    }

    /// 미룬 surface 크기를 간격을 기다리지 않고 모두 쌓는다.
    #[cfg(feature = "gui")]
    pub(crate) fn enqueue_waiting_surface_sizes(&mut self, now: std::time::Instant) {
        let core = &*self.core;
        let waiting = self
            .runtime
            .surface_sizes
            .settle(now, |id| core.has_surface(id));
        self.runtime.pending_host_events.extend(waiting);
    }

    /// 호스트 알림은 창에서 작업 공간을 모두 닫아도 저장한다.
    pub(crate) fn push_host_notification(
        &mut self,
        level: crate::notification::NotificationLevel,
        title: String,
        body: String,
    ) -> bool {
        // 서로 다른 사건이 같은 부팅 회차에 이어 나와도 한 항목으로 합쳐 제목을 잃지 않게 한다.
        let id = self.live.notifications.add_separate_with_ipc_body(
            crate::notification::NotificationSource::Host,
            title.clone(),
            body.clone(),
            None,
            level,
        );
        self.enqueue_host_event(PendingHostEvent::NotificationCreated {
            id,
            level,
            title,
            body,
            source: "host".to_string(),
        });
        true
    }
}

#[test]
fn a_host_notice_survives_without_any_workspace() {
    let mut session = crate::state::tests::test_state_from_model(Default::default()).1;
    let mut engine = session.borrow_mut();
    assert!(engine.workspace_at(0).is_none());
    assert!(engine.push_host_notification(
        crate::notification::NotificationLevel::Warning,
        "Startup".into(),
        "warning".into()
    ));
    let notices = &engine.live.notifications;
    assert_eq!(notices.unread_count(), 1);
    assert_eq!(
        notices.all().next().unwrap().source,
        crate::notification::NotificationSource::Host
    );
    assert_eq!(notices.unread_counts(Some(1)).total(), 0);
}
