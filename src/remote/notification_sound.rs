//! 새 알림의 소리를 서버와 attach client 중 어디서 낼지 정한다.

use crate::runtime::engine::engine_access::EngineMut;
use tasty_ipc::stream::{StreamControl, StreamFrame, StreamTag};
use tasty_ipc::stream_hub::PushResult;

impl EngineMut<'_> {
    /// 새 알림 한 건의 소리를 attach client가 맡으면 true다. 이때 서버는 소리를 내지 않는다.
    /// 기준은 이 서버의 새 알림 id다. 놓인 workspace에 속하지 않는 알림(`Placed`: 대상 없는 시스템
    /// 사건·이상 탐지·cap 등)은 점유 여부와 관계없이 넘기지 않는다. 속한 알림은 대상 surface(그
    /// workspace 안에 있을 때만, 아니면 workspace)를 준비된 점유로 가진 holder가
    /// `ClientTerminalEffects`를 선언했으면 `NotificationSound`를 한 번 보낸다. 선언하지 않은
    /// client(CLI attach, 구 client)나 선언 처리 전이면 서버가 지금처럼 낸다. 큐가 가득 차 버려져도
    /// 화면 재동기화를 만들지 않고, 서버가 대신 재생하지도 않는다.
    pub(crate) fn hand_notification_sound_to_attach_client(
        &mut self,
        ws_id: u32,
        surface_id: u32,
        belonging: crate::app::command::NotificationBelonging,
    ) -> bool {
        if belonging == crate::app::command::NotificationBelonging::Placed {
            return false;
        }
        // 다른 workspace의 surface(또는 이미 없는 surface)는 소리 수신자를 고르는 데 쓰지 않고,
        // 프레임에도 workspace 수준(0)으로 싣는다. 저장·attention의 ID는 호출자가 그대로 쓴다.
        let surface_id = if surface_id != 0 && self.surface_in_workspace(ws_id, surface_id) {
            surface_id
        } else {
            0
        };
        let Some(holder) = self.notification_sound_holder(ws_id, surface_id) else {
            return false;
        };
        let Some(hub) = self.remote.notifier() else {
            return false;
        };
        if !hub.accepts_terminal_effects(holder) {
            return false;
        }
        let frame = StreamFrame::new(
            StreamTag::Control,
            serde_json::to_vec(&StreamControl::NotificationSound { surface_id })
                .unwrap_or_default(),
        );
        let result = hub.push_droppable(holder, frame);
        if result != PushResult::Sent {
            tracing::warn!(
                surface_id,
                holder,
                ?result,
                "notification sound could not reach the attach client"
            );
        }
        true
    }

    fn surface_in_workspace(&self, ws_id: u32, surface_id: u32) -> bool {
        self.find_workspace_index_for_surface(surface_id)
            .is_some_and(|(idx, _)| self.workspace_at(idx).is_some_and(|ws| ws.id == ws_id))
    }

    /// surface의 준비된 hard lock holder, 없으면 workspace의 준비된 점유 holder.
    fn notification_sound_holder(
        &self,
        ws_id: u32,
        surface_id: u32,
    ) -> Option<crate::core::attach::AttachClientId> {
        let occupancy = &self.live.occupancy;
        if surface_id != 0
            && let Some(lock) = occupancy.surface_lock(surface_id)
        {
            return lock.ready.then_some(lock.holder);
        }
        occupancy
            .workspace_holder(ws_id)
            .filter(|_| occupancy.workspace_attachment_ready(ws_id))
    }
}

#[cfg(test)]
mod tests {
    use crate::app::command::NotificationBelonging::{Placed, Workspace};
    use tasty_ipc::stream::StreamTag;

    fn sounds(rx: &tasty_ipc::stream_hub::SinkReceiver) -> usize {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|frame| {
                frame.tag == StreamTag::Control
                    && String::from_utf8_lossy(&frame.payload).contains("notification_sound")
            })
            .count()
    }

    /// Given surface를 점유한 attach client, When 그 surface에 새 알림이 생긴다, Then 터미널 효과를
    /// 넘겨받겠다고 선언한 holder에게 알림음을 한 번 보내고 서버는 비킨다. 선언 전이거나 점유가 없으면
    /// 서버가 낸다.
    #[test]
    fn a_new_notification_sound_goes_to_the_attach_client_that_holds_its_surface() {
        let (_state, mut session) = crate::state::tests::test_state();
        let mut engine = session.borrow_mut();
        let ws = engine.workspace_at(0).expect("workspace").id;
        let sid = engine.read().workspace_at(0).unwrap().all_surface_ids()[0];
        let hub = tasty_ipc::stream_hub::StreamHub::new();
        let client = hub.alloc_id();
        let rx = hub.register(client);
        engine.remote.set_notifier(hub.clone());

        assert!(!engine.hand_notification_sound_to_attach_client(ws, sid, Workspace));
        engine.attach_surface_for_stream(sid, client, &hub);
        sounds(&rx); // 연결 안내와 snapshot 프레임을 비운다.
        assert!(
            !engine.hand_notification_sound_to_attach_client(ws, sid, Workspace),
            "선언하지 않은 client"
        );
        assert_eq!(sounds(&rx), 0);
        hub.enable_terminal_effects(client);
        assert!(engine.hand_notification_sound_to_attach_client(ws, sid, Workspace));
        assert_eq!(sounds(&rx), 1);
        // surface만 점유했으면 workspace 알림은 서버 몫이다.
        assert!(!engine.hand_notification_sound_to_attach_client(ws, 0, Workspace));
        assert_eq!(sounds(&rx), 0);
    }

    /// 받은 알림음 프레임의 surface ID 목록.
    fn sound_surfaces(rx: &tasty_ipc::stream_hub::SinkReceiver) -> Vec<u32> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|frame| frame.tag == StreamTag::Control)
            .filter_map(|frame| {
                match serde_json::from_slice::<tasty_ipc::stream::StreamControl>(&frame.payload) {
                    Ok(tasty_ipc::stream::StreamControl::NotificationSound { surface_id }) => {
                        Some(surface_id)
                    }
                    _ => None,
                }
            })
            .collect()
    }

    /// workspace 둘(각 surface 하나)인 엔진.
    fn two_workspaces() -> (
        crate::state::RequestContext,
        crate::runtime::engine::engine_session::EngineSession,
    ) {
        use tasty_core::{DomainEvent as E, SurfaceSpec};
        let mut events = vec![E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        }];
        for id in 1..=2 {
            events.push(E::WorkspaceCreated {
                id,
                name: format!("workspace {id}"),
                category: 0,
                index: (id - 1) as usize,
                pane: id,
            });
            events.push(E::TabCreated {
                id,
                pane: id,
                index: 0,
                name: "terminal".into(),
                surface: SurfaceSpec {
                    id,
                    kind: "terminal".into(),
                    data: None,
                },
            });
        }
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events))
    }

    /// Given workspace W를 통째로 점유하고 효과를 선언한 client, When W에 새 알림이 생긴다, Then
    /// W에 속한 알림(surface 0 또는 W 안 surface)만 소리를 넘기고 W에 놓였을 뿐인 알림은 넘기지 않는다.
    #[test]
    fn only_notifications_that_belong_to_the_workspace_hand_their_sound_to_its_holder() {
        let (_state, mut session) = two_workspaces();
        let mut engine = session.borrow_mut();
        let ws = engine.workspace_at(0).expect("workspace").id;
        let sid = engine.workspace_at(0).expect("workspace").all_surface_ids()[0];
        let hub = tasty_ipc::stream_hub::StreamHub::new();
        let client = hub.alloc_id();
        let rx = hub.register(client);
        engine.remote.set_notifier(hub.clone());
        engine
            .live
            .occupancy
            .acquire_workspace(ws, &[sid], &[sid], client)
            .expect("workspace lock");
        hub.enable_terminal_effects(client);

        assert!(!engine.hand_notification_sound_to_attach_client(ws, 0, Placed));
        assert!(!engine.hand_notification_sound_to_attach_client(ws, sid, Placed));
        assert_eq!(sound_surfaces(&rx), Vec::<u32>::new(), "놓였을 뿐인 알림");
        assert!(engine.hand_notification_sound_to_attach_client(ws, 0, Workspace));
        assert_eq!(sound_surfaces(&rx), vec![0]);
        assert!(engine.hand_notification_sound_to_attach_client(ws, sid, Workspace));
        assert_eq!(sound_surfaces(&rx), vec![sid]);
    }

    /// Given A의 surface S를 X가 lock하고 B를 Y가 점유, When `(ws B, surface S)` 알림이 생긴다,
    /// Then 소리는 B 점유자 Y에게 workspace 수준(surface 0)으로 가고 X에게는 가지 않는다. 엔진에
    /// 없는 surface도 같다.
    #[test]
    fn a_surface_from_another_workspace_does_not_pick_the_sound_holder() {
        let (_state, mut session) = two_workspaces();
        let mut engine = session.borrow_mut();
        let a_surface = engine.workspace_at(0).expect("workspace").all_surface_ids()[0];
        let b = engine.workspace_at(1).expect("workspace").id;
        let hub = tasty_ipc::stream_hub::StreamHub::new();
        let (x, y) = (hub.alloc_id(), hub.alloc_id());
        let (x_rx, y_rx) = (hub.register(x), hub.register(y));
        engine.remote.set_notifier(hub.clone());
        engine
            .live
            .occupancy
            .acquire(a_surface, x)
            .expect("surface lock");
        engine
            .live
            .occupancy
            .acquire_workspace(b, &[], &[], y)
            .expect("workspace lock");
        hub.enable_terminal_effects(x);
        hub.enable_terminal_effects(y);

        assert!(engine.hand_notification_sound_to_attach_client(b, a_surface, Workspace));
        assert_eq!(sound_surfaces(&x_rx), Vec::<u32>::new());
        assert_eq!(sound_surfaces(&y_rx), vec![0]);
        assert!(engine.hand_notification_sound_to_attach_client(b, u32::MAX, Workspace));
        assert_eq!(sound_surfaces(&y_rx), vec![0], "엔진에 없는 surface");
    }
}
