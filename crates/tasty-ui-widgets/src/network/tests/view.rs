use super::*;
use egui::{Event, Modifiers, PointerButton, Pos2};
struct Window {
    ctx: egui::Context,
    t: Theme,
    s: NetworkWindowState,
    graph: NetworkGraph,
    reach: Option<ReachMap>,
    attempt: Option<FailedAttempt>,
    run: bool,
    role: NetworkRole,
    size: egui::Vec2,
    text: Vec<String>,
}
impl Window {
    fn new() -> Self {
        let mut t = tasty_themes::mocha_fallback();
        t.reduced_motion = true;
        let mut w = Self {
            ctx: tasty_egui_theme::new_context(),
            t,
            s: Default::default(),
            graph: NetworkGraph {
                config_id: Some("cfg".into()),
                at: Some("09:40".into()),
                nodes: vec![node("root", 0), node("hub", 1)],
                links: vec![],
            },
            reach: None,
            attempt: None,
            run: false,
            role: NetworkRole::Master,
            size: vec2(880., 560.),
            text: vec![],
        };
        w.frame(vec![]);
        w
    }
    fn frame(&mut self, events: Vec<Event>) -> NetworkWindowOutput {
        let rect = Rect::from_min_size(Pos2::ZERO, self.size);
        let mut out = NetworkWindowOutput::default();
        let copy = NetworkWindowCopy {
            title: "Network",
            tab_configure: "Configure",
            tab_nodes: "Nodes",
            tab_network: "Network",
            configure_button: "Configure network",
            reach_unknown: "Unknown",
            reach_none: "No verdict",
            reach_ok: "Responding",
            reach_self: "Local",
            reach_blocked: "Blocked",
            reach_silent: "Silent",
            view_in_nodes: "Show in Nodes",
            view_in_graph: "Show in graph",
            attempt_failed: "Failed {}",
            view_attempt: "View failed",
            back_to_current: "Back",
            retry: "Retry",
            close: "Close",
            this_computer: "Here",
            role_leaf: "Leaf",
            field_path: "Path",
            field_reach: "Status",
            state_connected: "Connected",
            timeout_label: "Timeout",
            limit_label: "Limit",
            timeout_range: "1–600",
            limit_range: "64–1024",
            ..Default::default()
        };
        let input = egui::RawInput {
            screen_rect: Some(rect),
            events,
            ..Default::default()
        };
        let mut result = self.ctx.run_pass(input, |ctx| {
            ctx.root_ui(|ui| {
                out = network_window(
                    ui,
                    &self.t,
                    rect,
                    NetworkWindow {
                        copy,
                        graph: &self.graph,
                        reach: self.reach.as_ref(),
                        budgets: &BudgetMap::new(),
                        role: self.role,
                        read: &NetworkRead::Ready,
                        running: self.run.then_some("running"),
                        attempt: self.attempt.as_ref(),
                        os_close: false,
                        preview: Default::default(),
                    },
                    &mut self.s,
                );
            })
        });
        result.textures_delta.clear();
        self.text = result
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().into()),
                _ => None,
            })
            .collect();
        out
    }
    fn click(&mut self, p: Pos2) -> NetworkWindowOutput {
        let event = |pressed| Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![event(true)]);
        self.frame(vec![event(false)])
    }
    fn key(&mut self, key: Key) -> NetworkWindowOutput {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let out = self.frame(vec![event(true)]);
        self.frame(vec![event(false)]);
        out
    }
    fn tab(&mut self) {
        self.key(Key::Tab);
        self.frame(vec![]);
    }
    fn fail(&mut self) {
        self.attempt = Some(FailedAttempt {
            id: "attempt".into(),
            at: "09:41".into(),
            reason: "test".into(),
            graph: Some(self.graph.clone()),
        });
    }
}
#[test]
fn current_missing_reach_is_unknown_on_card_drawer_and_list() {
    let mut w = Window::new();
    w.s.selected = Some("hub".into());
    for reach in [
        None,
        Some(ReachMap::new()),
        Some(ReachMap::from([("root".into(), None)])),
    ] {
        w.reach = reach;
        for tab in [NetworkTab::Configure, NetworkTab::Nodes] {
            w.s.tab = tab;
            w.frame(vec![]);
            w.frame(vec![]);
            assert!(
                w.text.iter().filter(|s| s.contains("Unknown")).count() >= 2,
                "{tab:?} {:?}",
                w.text
            );
            assert!(!w.text.iter().any(|s| s.contains("No verdict")));
            if tab == NetworkTab::Configure {
                assert!(w.text.iter().any(|s| s == "Unknown 1"))
            }
        }
    }
}
#[test]
fn only_attempt_drawer_has_no_verdict_and_switching_back_restores_current() {
    let mut w = Window::new();
    w.fail();
    w.s.selected = Some("hub".into());
    for reach in [
        None,
        Some(ReachMap::from([("hub".into(), Some(Reach::default()))])),
    ] {
        w.reach = reach;
        let turn = w.frame(vec![]).turn_rect.unwrap();
        w.click(turn.center());
        let out = w.frame(vec![]);
        assert_eq!(w.s.view, MapView::Attempt);
        assert!(out.jump_rect.is_none());
        assert!(w.text.iter().any(|s| s == "No verdict"), "{:?}", w.text);
        assert!(!w.text.iter().any(|s| s.contains("Unknown")));
        w.click(out.turn_rect.unwrap().center());
        w.frame(vec![]);
        assert_eq!(w.s.view, MapView::Current);
        assert!(!w.text.iter().any(|s| s == "No verdict"));
    }
}
#[test]
fn a_refusal_without_an_id_or_time_still_has_a_reason_and_retry() {
    let mut w = Window::new();
    w.attempt = Some(FailedAttempt {
        id: String::new(),
        at: String::new(),
        reason: "Cannot start".into(),
        graph: None,
    });
    let out = w.frame(vec![]);
    assert!(out.turn_rect.is_none());
    assert!(out.retry_rect.is_some());
    assert_eq!(w.text.iter().filter(|s| *s == "Cannot start").count(), 1);
    assert!(!w.text.iter().any(|s| s.starts_with("Failed ")));
}

#[test]
fn tabs_keep_selection_and_never_submit() {
    let mut w = Window::new();
    w.s.selected = Some("hub".into());
    let out = w.frame(vec![]);
    assert!(out.tabs.windows(2).all(|r| r[0].right() < r[1].left()));
    for i in [1, 2, 0] {
        let clicked = w.click(out.tabs[i].center());
        assert!(clicked.configure.is_none());
        assert_eq!(w.s.tab, TABS[i]);
        assert_eq!(w.s.selected.as_deref(), Some("hub"));
    }
}
#[test]
fn tab_order_ends_with_close() {
    let mut w = Window::new();
    w.role = NetworkRole::Hub;
    for tab in TABS {
        w.tab();
        assert!(!w.key(Key::Enter).close);
        assert_eq!(w.s.tab, tab);
    }
    w.tab();
    assert!(w.key(Key::Enter).close);
}
#[test]
fn invalid_running_or_non_master_cannot_submit() {
    let mut w = Window::new();
    let p = w.frame(vec![]).configure_rect.unwrap().center();
    for (a, b) in [
        (0, 64),
        (601, 64),
        (10, 63),
        (10, 1025),
        (1, 64),
        (600, 1024),
    ] {
        w.s.fields = [a.to_string(), b.to_string()];
        let out = w.click(p);
        assert_eq!(out.configure, ConfigureRequest::from_fields(&w.s.fields));
    }
    w.run = true;
    assert!(w.click(p).configure.is_none());
    w.run = false;
    w.role = NetworkRole::Leaf;
    assert!(w.click(p).configure_rect.is_none());
}
#[test]
fn enter_in_a_field_submits_exact_values() {
    let mut w = Window::new();
    w.s.fields = ["12".into(), "512".into()];
    let p = w.frame(vec![]).fields[0].center();
    w.click(p);
    assert_eq!(
        w.key(Key::Enter).configure,
        Some(ConfigureRequest {
            timeout: 12,
            size: 512
        })
    );
    w.s.fields[0] = "0".into();
    w.click(p);
    assert_eq!(w.key(Key::Enter).configure, None);
}
#[test]
fn escape_outside_graph_keeps_selection_and_focus_even_with_pointer_over_canvas() {
    let mut w = Window::new();
    w.s.selected = Some("hub".into());
    let out = w.frame(vec![]);
    for r in [out.fields[0], out.fields[1], out.tabs[0]] {
        w.click(r.center());
        w.frame(vec![Event::PointerMoved(out.canvas.unwrap().center())]);
        let focused = w.ctx.memory(|m| m.focused()).unwrap();
        assert!(r.contains(w.ctx.read_response(focused).unwrap().rect.center()));
        w.key(Key::Escape);
        assert_eq!(w.s.selected.as_deref(), Some("hub"));
        assert_eq!(w.ctx.memory(|m| m.focused()), Some(focused));
    }
}

#[test]
fn escape_on_card_or_covering_drawer_returns_to_selected_card() {
    for width in [880., 400.] {
        let mut w = Window::new();
        w.size.x = width;
        w.s.current.focus_node("hub");
        w.frame(vec![]);
        w.key(Key::Enter);
        w.frame(vec![]);
        assert_eq!(w.s.selected.as_deref(), Some("hub"));
        assert_eq!(w.s.covered, width == 400.);
        w.key(Key::Escape);
        assert_eq!(w.s.selected, None);
        w.frame(vec![]);
        w.key(Key::Space);
        assert_eq!(w.s.selected.as_deref(), Some("hub"));
    }
}

#[test]
fn count_escape_closes_only_detail() {
    let mut w = Window::new();
    let r = w.frame(vec![]).counts[0].1;
    w.click(r.center());
    w.frame(vec![]);
    assert_eq!(w.s.selected.as_deref(), Some("hub"));
    w.key(Key::Escape);
    assert_eq!(w.s.selected, None);
    w.key(Key::Enter);
    assert_eq!(w.s.selected.as_deref(), Some("hub"));
}
#[test]
fn graph_keys_move_then_select_and_drill_returns_to_row() {
    let mut w = Window::new();
    w.s.current.focus_node("root");
    w.frame(vec![]);
    w.frame(vec![]);
    w.key(Key::ArrowDown);
    assert!(w.s.selected.is_none());
    w.key(Key::Enter);
    assert_eq!(w.s.selected.as_deref(), Some("hub"));
    w.s.tab = NetworkTab::Nodes;
    w.size.x = 400.;
    w.s.jump = true;
    w.frame(vec![]);
    w.key(Key::Enter);
    assert!(w.s.drilled);
    w.frame(vec![]);
    w.key(Key::Escape);
    assert!(!w.s.drilled);
    w.frame(vec![]);
    w.key(Key::Home);
    assert_eq!(w.s.selected.as_deref(), Some("root"));
}

#[test]
fn a_narrow_count_moves_focus_to_close_and_returns_to_that_card() {
    let mut w = Window::new();
    w.size.x = 400.;
    let r = w.frame(vec![]).counts[0].1;
    w.click(r.center());
    w.frame(vec![]);
    assert!(w.s.covered);
    assert_eq!(w.s.selected.as_deref(), Some("hub"));
    w.key(Key::Enter);
    assert_eq!(w.s.selected, None);
    w.frame(vec![]);
    w.frame(vec![]);
    w.key(Key::Space);
    assert_eq!(w.s.selected.as_deref(), Some("hub"));
}

#[test]
fn retry_uses_current_fields_and_waits_for_a_running_configuration() {
    let mut w = Window::new();
    w.fail();
    w.s.fields = ["1".into(), "64".into()];
    let retry = w.frame(vec![]).retry_rect.unwrap().center();
    assert_eq!(
        w.click(retry).configure,
        Some(ConfigureRequest {
            timeout: 1,
            size: 64
        })
    );
    w.run = true;
    assert!(w.click(retry).configure.is_none());
    w.run = false;
    w.s.fields[0].clear();
    assert!(w.click(retry).configure.is_none());
    w.s.view = MapView::Attempt;
    w.attempt = None;
    w.frame(vec![]);
    assert_eq!(w.s.view, MapView::Current);
}
