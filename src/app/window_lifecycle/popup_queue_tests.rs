//! A structural close runs before this round's popup opens and ordinary close drain.
use super::*;
use crate::state::PendingPopupOpen;
use tasty_plugin_protocol::{
    BannerCloseReason, EventScope, METHOD_POPUP_CLOSED, METHOD_POPUP_OPEN, PopupCloseReason,
};

fn queued(name: &str, surface: u32) -> PendingPopupOpen {
    PendingPopupOpen {
        plugin_id: PLUGIN.into(),
        popup_id: name.into(),
        context: serde_json::Value::Null,
        target_surface: Some(surface),
    }
}

struct QueueCase {
    app: App,
    engine: EngineId,
    stub: CallerStub,
    surface: u32,
    row: u64,
    first: u64,
    second: u64,
}

impl QueueCase {
    fn new(events: &EventLoop<crate::AppEvent>) -> Self {
        let (mut app, engine, _initial_stub) = parked_app(events);
        let surface = app.engines.read(engine).unwrap().local_workspaces()[0].all_surface_ids()[0];
        let stub = app
            .plugin_manager
            .as_mut()
            .unwrap()
            .attach_surface_owner_stub_for_test(PLUGIN, surface, 3);
        let row = open_surface(&mut app, engine, "row", 9_003);
        let first = open_surface(&mut app, engine, "first", surface);
        let second = open_surface(&mut app, engine, "second", surface);
        assert_eq!(stub.drain_requests().len(), 3);
        Self {
            app,
            engine,
            stub,
            surface,
            row,
            first,
            second,
        }
    }

    fn send_marker(&mut self) {
        let result = self
            .app
            .plugin_manager
            .as_mut()
            .unwrap()
            .try_emit_host_event_to_plugin(
                PLUGIN,
                "test.marker",
                &serde_json::Value::Null,
                EventScope::System,
            );
        assert_eq!(
            result,
            tasty_host_plugin::manager::HostEventDelivery::Queued
        );
    }

    fn close_row(&mut self) {
        let state = self.app.engines.parked_view_mut(self.engine).unwrap();
        let unrelated = [
            (self.first, PopupCloseReason::PluginRequest),
            (self.second, PopupCloseReason::OutsideClick),
        ];
        let banner = (19, BannerCloseReason::UserClose);
        state.plugin_popup_closes.extend([
            unrelated[0],
            (self.row, PopupCloseReason::Escape),
            unrelated[1],
        ]);
        state.plugin_banner_closes.push(banner);
        state
            .plugin_popup_focus_bumps
            .extend([self.second, self.first]);
        state
            .pending_popup_opens
            .extend([queued("first", self.surface), queued("row", self.surface)]);
        self.app
            .apply_saved_row_action(ROW, crate::intent::SavedRowAction::CloseLocally);

        let state = self.app.engines.parked_view_mut(self.engine).unwrap();
        assert_eq!(state.plugin_popup_closes.as_slice(), unrelated);
        assert_eq!(state.plugin_banner_closes.as_slice(), [banner]);
        assert_eq!(
            state.plugin_popup_focus_bumps.as_slice(),
            [self.second, self.first]
        );
        assert_eq!(
            state
                .pending_popup_opens
                .iter()
                .map(|item| item.popup_id.as_str())
                .collect::<Vec<_>>(),
            ["first", "row"]
        );
        assert!(state.popups.plugin_scope(self.row).is_none());
        let mgr = self.app.plugin_manager.as_ref().unwrap();
        assert!(mgr.popup_instance(self.row).is_none());
        assert!(mgr.popup_decl_node_key(PLUGIN, "row").is_none());
    }

    fn reopen(&mut self) -> Option<u64> {
        self.app.dispatch_pending_popup_opens();
        let mgr = self.app.plugin_manager.as_ref().unwrap();
        assert_eq!(
            mgr.find_open_popup_instance(PLUGIN, "first"),
            Some(self.first)
        );
        assert!(
            self.app
                .engines
                .parked_view_mut(self.engine)
                .unwrap()
                .pending_popup_opens
                .is_empty()
        );
        mgr.find_open_popup_instance(PLUGIN, "row")
    }

    fn check_full_queue(&mut self, fresh: Option<u64>) {
        assert!(fresh.is_none());
        let mgr = self.app.plugin_manager.as_ref().unwrap();
        assert!(mgr.popup_decl_node_key(PLUGIN, "row").is_none());
        assert_eq!(mgr.popup_instances().count(), 2);
        let state = self.app.engines.parked_view_mut(self.engine).unwrap();
        assert_eq!(state.popups.plugin_popup_ids().count(), 2);
        let fill = self.stub.drain_requests();
        assert_eq!(fill.len(), 3);
        assert!(
            fill.iter()
                .all(|(_, params)| params["envelope"]["key"] == "test.marker")
        );
        self.send_marker();
        assert_eq!(
            self.stub.next_request().unwrap().dropped_requests,
            2,
            "one forced close and one new open were refused"
        );
        assert!(self.stub.next_request().is_none());
    }

    fn check_available_queue(&mut self, fresh: Option<u64>) {
        let new = fresh.expect("reopen on the retained surface");
        assert_ne!(self.row, new);
        let state = self.app.engines.parked_view_mut(self.engine).unwrap();
        assert_eq!(
            state.popups.plugin_scope(new),
            Some(&crate::adapters::ui::popup::PopupScope::Surface(
                self.surface
            ))
        );
        let accepted = self.stub.drain_requests();
        assert_eq!(accepted.len(), 2);
        assert_eq!(
            accepted[0],
            (
                METHOD_POPUP_CLOSED.into(),
                serde_json::json!({"instance_id":self.row,"reason":"escape"})
            )
        );
        assert_eq!(accepted[1].0, METHOD_POPUP_OPEN);
        assert_eq!(accepted[1].1["instance_id"], new);
    }

    fn drain_and_reopen_first(&mut self) {
        self.app.dispatch_plugin_popup_events();
        let sent = self.stub.drain_requests();
        assert_eq!(
            sent,
            [
                (
                    METHOD_POPUP_CLOSED.into(),
                    serde_json::json!({"instance_id":self.first,"reason":"plugin_request"})
                ),
                (
                    METHOD_POPUP_CLOSED.into(),
                    serde_json::json!({"instance_id":self.second,"reason":"outside_click"})
                )
            ]
        );
        self.app
            .engines
            .parked_view_mut(self.engine)
            .unwrap()
            .pending_popup_opens
            .push(queued("first", self.surface));
        self.app.dispatch_pending_popup_opens();
        let again = self
            .app
            .plugin_manager
            .as_ref()
            .unwrap()
            .find_open_popup_instance(PLUGIN, "first")
            .unwrap();
        assert_ne!(self.first, again);
        let sent = self.stub.drain_requests();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, METHOD_POPUP_OPEN);
        assert_eq!(sent[0].1["instance_id"], again);
    }
}

#[test]
fn a_row_close_only_consumes_its_target_before_reopen_and_normal_drain_even_when_the_wire_is_full()
{
    if crate::test_support::rerun_alone(
        module_path!(),
        "a_row_close_only_consumes_its_target_before_reopen_and_normal_drain_even_when_the_wire_is_full",
    ) {
        return;
    }
    let events = event_loop();
    for full in [false, true] {
        let _home = crate::test_support::IsolatedHome::new();
        let mut case = QueueCase::new(&events);
        if full {
            for _ in 0..3 {
                case.send_marker();
            }
        }
        case.close_row();
        let fresh = case.reopen();
        if full {
            case.check_full_queue(fresh);
        } else {
            case.check_available_queue(fresh);
        }
        case.drain_and_reopen_first();
    }
}
