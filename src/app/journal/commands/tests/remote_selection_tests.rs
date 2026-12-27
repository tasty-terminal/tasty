//! A remote client's new tab or pane split leaves the server's own View selection where it was.
//! The client chose its source in its own View; the server View is a separate selection.
use super::close_history_tests::{boot, workspace_with_terminals};
use super::inbound::InboundOp;
use super::*;
use crate::app::journal::stall_budget::StallBudget;
use crate::state::navigation::NavigationState;
use tasty_ipc::stream::{ForwardOrigin, SplitAxis, StructuralOp};

/// Runs every pending request through the same resolution the GUI uses until none is left.
fn complete(journal: &mut JournalApplication, session: &mut EngineSession) {
    let mut stall = StallBudget::new(journal);
    while !journal.commands.pending.is_empty() {
        journal.poll_bootstrap(&mut [&mut *session], None).unwrap();
        for (ticket, request) in journal.requests_needing_resolution() {
            if request.method == "remote.structural" {
                let missing = journal.unresolved_remote_anchor(ticket, [session.as_ref()]);
                journal.resolve_remote_request(ticket, session, missing);
            } else {
                journal.resolve_ipc_for_engine(ticket, session);
            }
        }
        stall.nap("remote creation");
    }
}

/// Applies a completion to the server View the way the GUI does: an intent's activation selects its
/// surface, replacements remap, and a changed engine reconciles the selection with the new structure.
fn apply_to_view(
    journal: &mut JournalApplication,
    session: &EngineSession,
    navigation: &mut NavigationState,
) {
    let workspaces = session.core_state.workspaces();
    for result in std::mem::take(&mut journal.commands.completed_intents) {
        let Some(surface) = result.view.and_then(|view| view.activate_surface) else {
            continue;
        };
        let (index, pane) = session
            .core_state
            .find_workspace_index_for_surface(surface)
            .unwrap();
        let workspace = workspaces.iter().nth(index).unwrap();
        let pane = workspace.pane_layout().find_pane(pane).unwrap();
        let tab = pane
            .tabs
            .iter()
            .find(|tab| tab.contains_surface(surface))
            .unwrap();
        navigation.select_workspace(&workspaces, workspace.id);
        navigation.select_pane(&workspaces, workspace, pane.id);
        navigation.select_tab(&workspaces, pane, tab.id);
        navigation.select_surface(&workspaces, tab, surface);
    }
    for (_, replacement) in std::mem::take(&mut journal.replacements) {
        navigation.apply_replacement(&session.core_state.workspaces(), replacement);
    }
    if !journal.take_changed_engines().is_empty() {
        navigation.reconcile(&workspaces);
    }
}

/// (workspace, focused pane, selected tab of that pane, selected surface of that tab)
fn selection(session: &EngineSession, navigation: &NavigationState) -> (u32, u32, u32, u32) {
    let workspaces = session.core_state.workspaces();
    let workspace = navigation.workspace_id(&workspaces).unwrap();
    let workspace = workspaces.iter().find(|ws| ws.id == workspace).unwrap();
    let pane = navigation.pane_id(workspace).unwrap();
    let pane = workspace.pane_layout().find_pane(pane).unwrap();
    let tab = navigation.tab_id(pane).unwrap();
    let tab = pane
        .tabs
        .iter()
        .find(|candidate| candidate.id == tab)
        .unwrap();
    (
        workspace.id,
        pane.id,
        tab.id,
        navigation.surface_id(tab).unwrap(),
    )
}

/// The server View selects the first tab; the client works in the second. A remote new tab and a remote
/// pane split complete through the journal and reach the server View, which still selects the first tab.
#[test]
fn a_remote_creation_leaves_the_server_selection_where_it_was() {
    let (mut session, mut journal) = boot();
    let (workspace, terminals) = workspace_with_terminals(&mut journal, &mut session, 1);
    let (server_choice, client_choice) = (terminals[0], terminals[1]);
    let mut navigation = NavigationState::default();
    {
        let workspaces = session.core_state.workspaces();
        navigation.reconcile(&workspaces);
        let ws = workspaces.iter().find(|ws| ws.id == workspace).unwrap();
        let (_, pane) = session
            .core_state
            .find_workspace_index_for_surface(server_choice)
            .unwrap();
        let pane = ws.pane_layout().find_pane(pane).unwrap();
        let tab = session
            .core_state
            .find_tab_for_surface(server_choice)
            .unwrap();
        let tab_ref = pane
            .tabs
            .iter()
            .find(|candidate| candidate.id == tab)
            .unwrap();
        navigation.select_workspace(&workspaces, workspace);
        navigation.select_pane(&workspaces, ws, pane.id);
        navigation.select_tab(&workspaces, pane, tab);
        navigation.select_surface(&workspaces, tab_ref, server_choice);
    }
    let before = selection(&session, &navigation);
    assert_eq!(before.3, server_choice);
    journal.update_completion_view(
        session.id,
        crate::runtime::journaling::journal_product::CompletionView::capture(
            &session.core_state,
            &navigation,
        ),
    );

    let hub = tasty_ipc::stream_hub::StreamHub::new();
    let client = hub.alloc_id();
    let _sink = hub.register(client);
    let members = session
        .core_state
        .local_workspaces()
        .iter()
        .find(|ws| ws.id == workspace)
        .unwrap()
        .all_surface_ids();
    let lock = session
        .live
        .occupancy
        .acquire_workspace(workspace, &terminals, &members, client)
        .unwrap();
    session
        .live
        .occupancy
        .set_attachment_ready(client, lock.granted_seq, true);
    let epoch = journal.runtime_epoch.unwrap();
    let pane_count = |session: &EngineSession| {
        session.core_state.local_workspaces()[0]
            .pane_layout()
            .all_pane_ids()
            .len()
    };
    let panes_before = pane_count(&session);
    let tabs_before = session.core_state.local_workspaces()[0]
        .all_surface_ids()
        .len();

    let ops = [
        StructuralOp::NewTab {
            anchor_surface_id: client_choice,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            inherit_cwd: None,
        },
        StructuralOp::SplitPane {
            placement: tasty_ipc::stream::SplitPlacement::Before,
            anchor_surface_id: client_choice,
            direction: SplitAxis::Vertical,
            surface_kind: "terminal".into(),
            params: serde_json::json!({}),
            inherit_cwd: None,
        },
    ];
    for (op_id, op) in (1..).zip(ops) {
        let admitted = journal.admit_remote(
            session.id,
            &session.live,
            epoch,
            &hub,
            InboundOp {
                client,
                op_id,
                op,
                origin: ForwardOrigin::User,
            },
        );
        assert!(admitted.is_some(), "op {op_id} was not admitted");
        complete(&mut journal, &mut session);
        let results = journal.take_remote_results();
        assert_eq!(results.len(), 1);
        let (_, response) = &results[0];
        assert!(response.error.is_none(), "{response:?}");
        apply_to_view(&mut journal, &session, &mut navigation);
        assert_eq!(
            selection(&session, &navigation),
            before,
            "op {op_id} moved the server View selection"
        );
    }
    let ids = session.core_state.local_workspaces()[0]
        .pane_layout()
        .all_pane_ids();
    assert_eq!(ids.len(), 2);
    assert_eq!(
        ids[1], before.1,
        "the original pane follows the inserted pane"
    );
    assert_eq!(pane_count(&session), panes_before + 1, "the split ran");
    assert_eq!(
        session.core_state.local_workspaces()[0]
            .all_surface_ids()
            .len(),
        tabs_before + 2,
        "both creations ran"
    );
}

/// A client that holds the first workspace of a booted server, with one terminal per tab.
struct Holder {
    session: EngineSession,
    journal: JournalApplication,
    hub: tasty_ipc::stream_hub::StreamHub,
    client: u32,
    /// The connection counts as gone once its sink is dropped.
    _sink: tasty_ipc::stream_hub::SinkReceiver,
    pane: u32,
    terminals: Vec<u32>,
    next_op: u64,
}

impl Holder {
    /// Three tabs A, B and C in one pane.
    fn with_three_tabs() -> Self {
        let (mut session, mut journal) = boot();
        let (workspace, terminals) = workspace_with_terminals(&mut journal, &mut session, 2);
        let pane = session
            .core_state
            .find_pane_for_surface(terminals[0])
            .unwrap();
        let hub = tasty_ipc::stream_hub::StreamHub::new();
        let client = hub.alloc_id();
        let sink = hub.register(client);
        let lock = session
            .live
            .occupancy
            .acquire_workspace(workspace, &terminals, &terminals, client)
            .unwrap();
        session
            .live
            .occupancy
            .set_attachment_ready(client, lock.granted_seq, true);
        Self {
            session,
            journal,
            hub,
            client,
            _sink: sink,
            pane,
            terminals,
            next_op: 1,
        }
    }

    fn send(&mut self, op: StructuralOp) -> JsonRpcResponse {
        let op_id = self.next_op;
        self.next_op += 1;
        let epoch = self.journal.runtime_epoch.unwrap();
        self.journal
            .admit_remote(
                self.session.id,
                &self.session.live,
                epoch,
                &self.hub,
                InboundOp {
                    client: self.client,
                    op_id,
                    op,
                    origin: ForwardOrigin::User,
                },
            )
            .expect("the holder's op is admitted");
        complete(&mut self.journal, &mut self.session);
        let mut results = self.journal.take_remote_results();
        assert_eq!(results.len(), 1);
        results.pop().unwrap().1
    }

    fn close_tab(&mut self, surface: u32) {
        let response = self.send(StructuralOp::CloseTab {
            anchor_surface_id: surface,
        });
        assert!(response.error.is_none(), "{response:?}");
    }

    /// The first surface of each tab, in tab order.
    fn order(&self) -> Vec<u32> {
        self.session
            .core_state
            .find_pane_by_id(self.pane)
            .unwrap()
            .tabs
            .iter()
            .map(|tab| tab.first_surface_id().unwrap())
            .collect()
    }
}

/// The client still shows A, B, C after the server closed A. Its "move B left" names B at index 1,
/// where the server now has C. B is already first, so nothing moves; the same request to the last
/// place moves B.
#[test]
fn a_remote_tab_move_follows_the_named_tab_after_an_earlier_tab_closed() {
    let mut holder = Holder::with_three_tabs();
    let [a, b, c] = holder.terminals[..] else {
        panic!("three terminals")
    };
    assert_eq!(holder.order(), [a, b, c]);
    holder.close_tab(a);
    assert_eq!(holder.order(), [b, c]);
    let move_b = |to_index| StructuralOp::MoveTab {
        anchor_surface_id: b,
        tab_surface_id: Some(b),
        from_index: 1,
        to_index,
    };
    let response = holder.send(move_b(0));
    assert!(response.error.is_none(), "{response:?}");
    assert_eq!(holder.order(), [b, c], "C must not move in place of B");
    let response = holder.send(move_b(1));
    assert!(response.error.is_none(), "{response:?}");
    assert_eq!(holder.order(), [c, b]);
}

/// A closed tab is refused whether or not the anchor is still alive, and no other tab moves.
#[test]
fn a_remote_move_of_a_closed_tab_is_refused() {
    let mut holder = Holder::with_three_tabs();
    let [a, b, c] = holder.terminals[..] else {
        panic!("three terminals")
    };
    holder.close_tab(b);
    for anchor in [b, a] {
        let response = holder.send(StructuralOp::MoveTab {
            anchor_surface_id: anchor,
            tab_surface_id: Some(b),
            from_index: 1,
            to_index: 0,
        });
        let error = response.error.expect("the closed tab is refused");
        assert!(
            error.message.contains(&format!("surface {b} "))
                && error.message.contains("structural_op.move_tab"),
            "{}",
            error.message
        );
        assert_eq!(holder.order(), [a, c]);
    }
}

/// A client that does not know the tab surface field still moves by index.
#[test]
fn a_remote_tab_move_without_a_tab_surface_uses_the_index() {
    let mut holder = Holder::with_three_tabs();
    let [a, b, c] = holder.terminals[..] else {
        panic!("three terminals")
    };
    let response = holder.send(StructuralOp::MoveTab {
        anchor_surface_id: a,
        tab_surface_id: None,
        from_index: 2,
        to_index: 0,
    });
    assert!(response.error.is_none(), "{response:?}");
    assert_eq!(holder.order(), [c, a, b]);
}
