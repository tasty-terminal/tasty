//! Inputs for one restored terminal enter it in the order they arrived. The first input starts the
//! shell and waits for its committed activation; the shell is registered before that wait ends.
//!
//! The tests hold the wait open by not running the completion step, so no timing is involved. The
//! terminal's input goes to a channel instead of the shell.
use super::*;
use crate::ipc::handler::{Handled, check_request, handle_checked_request};
use crate::runtime::engine::engine_session::EngineId;
use std::sync::mpsc::Receiver;

struct Rig {
    journal: JournalApplication,
    services: crate::app::services::AppServices,
    state: crate::state::RequestContext,
    id: EngineId,
    #[cfg(feature = "gui")]
    registry: crate::app::engine_registry::EngineRegistry,
    #[cfg(not(feature = "gui"))]
    session: EngineSession,
}

impl Rig {
    /// One engine whose selected tab is live. The other terminal tabs are placeholders.
    fn new() -> (Self, u32) {
        let (rig, lazy) = Self::with_placeholders(1);
        (rig, lazy[0])
    }

    fn with_placeholders(count: usize) -> (Self, Vec<u32>) {
        let tabs: Vec<_> = (0..=count)
            .map(|index| {
                serde_json::json!({"name":format!("terminal-{index}"),"explicit_name":null,"surface":{"Leaf":{"Terminal":{"cwd":null,"restore_command":null,"scrollback_ref":null}}}})
            })
            .collect();
        let (session, journal) = boot_with_layout(Some(
            serde_json::json!({"version":2,"active_workspace":0,"workspaces":[{"name":"restore","subtitle":"","description":"","category":0,"focused_pane_index":0,"pane_layout":{"Leaf":{"tabs":tabs,"active_tab":0}}}]}),
        ));
        let id = session.id;
        let lazy: Vec<_> = session.core_state.local_workspaces()[0]
            .all_surface_ids()
            .into_iter()
            .filter(|surface| !session.runtime.terminals.contains(*surface))
            .collect();
        assert_eq!(lazy.len(), count, "tabs that were not restored yet");
        #[cfg(feature = "gui")]
        let registry = {
            let mut registry = crate::app::engine_registry::EngineRegistry::default();
            assert_eq!(
                registry.park_for_test(crate::state::tests::test_state().0, session),
                id
            );
            registry
        };
        let rig = Self {
            journal,
            services: crate::ipc::handler::cli_entry_tests::test_core(),
            state: crate::state::tests::test_state().0,
            id,
            #[cfg(feature = "gui")]
            registry,
            #[cfg(not(feature = "gui"))]
            session,
        };
        (rig, lazy)
    }

    /// Makes the placeholders children of the selected tab, in this order, and returns that tab.
    fn adopt(&mut self, children: &[u32]) -> u32 {
        use crate::runtime::terminals::child_terminal::{ChildEntry, ParentKey};
        let session = self.session();
        let parent = session.core_state.local_workspaces()[0]
            .all_surface_ids()
            .into_iter()
            .find(|surface| session.runtime.terminals.contains(*surface))
            .expect("the selected tab");
        for surface in children {
            let registry = &mut session.runtime.child_terminals;
            let index = registry
                .reserve_index(&ParentKey::Surface(parent))
                .expect("index");
            registry.register_child(
                parent,
                ChildEntry {
                    child_surface_id: *surface,
                    index,
                    cwd: None,
                    role: None,
                    nickname: None,
                },
            );
        }
        parent
    }

    #[cfg(feature = "gui")]
    fn session(&mut self) -> &mut EngineSession {
        self.registry.session_mut(self.id).expect("session")
    }

    #[cfg(not(feature = "gui"))]
    fn session(&mut self) -> &mut EngineSession {
        &mut self.session
    }

    /// Hands an input over as the request loops do: hold it, or run it at once.
    fn send(&mut self, surface: u32, text: &str) -> Receiver<JsonRpcResponse> {
        self.call(
            "surface.send",
            serde_json::json!({"surface_id":surface,"text":text}),
        )
    }

    fn call(&mut self, method: &str, params: serde_json::Value) -> Receiver<JsonRpcResponse> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let request = request(method, params, None, 1);
        let command = crate::ipc::server::IpcCommand::new(request.clone(), tx.clone());
        let caller = crate::ipc::caller::CallerContext::local();
        let Self {
            journal,
            services,
            state,
            id,
            ..
        } = self;
        #[cfg(feature = "gui")]
        let session = self.registry.session_mut(*id).expect("session");
        #[cfg(not(feature = "gui"))]
        let session = &mut self.session;
        let mut engine = session.borrow_mut();
        let checked = check_request(services, state, &mut engine, &request, &caller)
            .unwrap_or_else(|_| panic!("the request passes the entry check"));
        if !journal.defer_live_ipc(&command, &checked, *id, &engine.as_ref()) {
            let Handled::Now(response) =
                handle_checked_request(services, state, &mut engine, &checked)
            else {
                panic!("an input answers at once");
            };
            tx.send(response).expect("the caller waits");
        }
        rx
    }

    /// Starts the shell of a placeholder without an input, as selecting its tab does.
    fn wake(&mut self, surface: u32) -> Receiver<JsonRpcResponse> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let request = request(
            "surface.wake",
            serde_json::json!({"surface_id":surface}),
            None,
            1,
        );
        assert!(self.journal.admit_ipc(
            &crate::ipc::server::IpcCommand::new(request, tx),
            &crate::ipc::caller::CallerContext::local()
        ));
        rx
    }

    /// One journal round without the step that runs completed inputs.
    fn turn(&mut self) {
        let journal = &mut self.journal;
        #[cfg(feature = "gui")]
        let session = {
            journal
                .poll_sessions(&mut self.registry.sessions, &[], None)
                .unwrap();
            self.registry.session_mut(self.id).expect("session")
        };
        #[cfg(not(feature = "gui"))]
        let session = {
            journal
                .poll_bootstrap(&mut [&mut self.session], None)
                .unwrap();
            &mut self.session
        };
        for (ticket, _) in journal.requests_needing_resolution() {
            journal.resolve_ipc_for_engine(ticket, session);
        }
    }

    /// The step that runs completed inputs.
    fn finish(&mut self) {
        #[cfg(feature = "gui")]
        {
            let input = crate::ipc::request_scope::RequestPresentation::initial(
                &self.session().core_state,
                None,
            );
            self.journal.finish_session_inputs(
                &mut self.registry.sessions,
                &mut self.services,
                None,
                |_| Some(input.clone()),
                &mut Vec::new(),
            );
        }
        #[cfg(not(feature = "gui"))]
        self.journal.finish_headless_live_inputs(
            self.id,
            &mut self.services,
            &mut self.state,
            &mut self.session.borrow_mut(),
            None,
        );
    }

    fn turn_until(&mut self, step: &str, done: impl Fn(&mut Self) -> bool) {
        let mut stall = StallBudget::new(&self.journal);
        while !done(self) {
            self.turn();
            stall.nap(step);
        }
    }

    /// Runs rounds until the shell is registered, then observes what enters the terminal.
    fn observe(&mut self, surface: u32) -> Receiver<Vec<u8>> {
        self.turn_until("shell registration", |rig| {
            rig.session().runtime.terminals.contains(surface)
        });
        let (tx, rx) = std::sync::mpsc::channel();
        self.session()
            .runtime
            .terminals
            .get_mut(surface)
            .expect("terminal")
            .set_input_sink(tx);
        rx
    }

    /// Every held request has finished waiting for its activation.
    fn activated(&mut self) {
        self.turn_until("activation replies", |rig| {
            !rig.journal
                .commands
                .pending
                .values()
                .any(|pending| matches!(pending.reply, Reply::Resume(_)))
        });
    }

    fn answered(&mut self, reply: &Receiver<JsonRpcResponse>) -> JsonRpcResponse {
        let mut stall = StallBudget::new(&self.journal);
        loop {
            if let Ok(response) = reply.try_recv() {
                return response;
            }
            self.turn();
            self.finish();
            stall.nap("input reply");
        }
    }
}

/// What was sent to the terminal. The Windows console host asks for the cursor position when it starts,
/// and the terminal's answer goes through the same channel at any point, so it is left out.
fn text(input: &Receiver<Vec<u8>>) -> String {
    String::from_utf8(input.try_iter().flatten().collect::<Vec<u8>>())
        .expect("text input")
        .replace("\u{1b}[1;1R", "")
}

/// The second input arrives after the shell is registered and before the first one is written.
#[test]
fn an_input_sent_once_the_shell_is_registered_stays_behind_the_held_one() {
    let (mut rig, surface) = Rig::new();
    let first = rig.send(surface, "FIRST ");
    assert!(first.try_recv().is_err(), "the first input is held");
    let input = rig.observe(surface);
    let second = rig.send(surface, "SECOND ");
    let third = rig.call(
        "terminal.tell",
        serde_json::json!({"surface":surface,"text":"THIRD "}),
    );
    for reply in [&first, &second, &third] {
        let response = rig.answered(reply);
        assert!(response.error.is_none(), "{response:?}");
    }
    assert_eq!(text(&input), "FIRST SECOND THIRD ");

    let direct = rig.send(surface, "DIRECT");
    assert!(direct.try_recv().is_ok(), "nothing is held any more");
    assert_eq!(text(&input), "DIRECT");
}

/// Two inputs that both began waiting before the shell started are written, in order even if their
/// waits end reversed. The first one starts the shell, which must not refuse the second.
#[test]
fn held_inputs_run_in_arrival_order_when_their_waits_end_reversed() {
    let (mut rig, surface) = Rig::new();
    let first = rig.send(surface, "FIRST ");
    let second = rig.send(surface, "SECOND ");
    let input = rig.observe(surface);
    rig.activated();
    assert_eq!(rig.journal.commands.completed_live.len(), 2);
    rig.journal.commands.completed_live.reverse();
    rig.finish();
    for reply in [&first, &second] {
        assert!(reply.try_recv().expect("answered").error.is_none());
    }
    assert_eq!(text(&input), "FIRST SECOND ");
}

/// An earlier input whose shell could not be used is refused and does not keep the later one.
#[test]
fn a_refused_input_releases_the_one_behind_it() {
    let (mut rig, surface) = Rig::new();
    let first = rig.send(surface, "FIRST ");
    let input = rig.observe(surface);
    let second = rig.send(surface, "SECOND ");
    rig.finish();
    assert_eq!(text(&input), "", "the second input is held");
    // The journal answers the first request with a failure instead of its activation.
    let ticket = *rig
        .journal
        .commands
        .pending
        .iter()
        .find(|(_, pending)| matches!(pending.reply, Reply::Resume(_)))
        .expect("the first request still waits")
        .0;
    let pending = rig.journal.commands.pending.remove(&ticket).unwrap();
    rig.journal.commands.deliver(
        pending.reply,
        JsonRpcResponse::internal_error(serde_json::Value::Null, "activation failed"),
    );
    rig.finish();
    assert_eq!(
        first.try_recv().expect("answered").error.unwrap().message,
        "activation failed"
    );
    assert!(second.try_recv().expect("answered").error.is_none());
    assert_eq!(text(&input), "SECOND ");
}

/// A terminal that closes with inputs held answers each of them and leaves nothing behind.
#[test]
fn a_closed_terminal_answers_every_held_input() {
    let (mut rig, surface) = Rig::new();
    let first = rig.send(surface, "FIRST ");
    let input = rig.observe(surface);
    let second = rig.send(surface, "SECOND ");
    rig.activated();
    drop(rig.session().runtime.terminals.remove(surface));
    rig.finish();
    for reply in [&first, &second] {
        assert!(reply.try_recv().expect("answered").error.is_some());
    }
    assert_eq!(text(&input), "");
    assert!(!rig.journal.holds_input(rig.id, surface));
    let late = rig.send(surface, "LATE");
    assert!(
        late.try_recv().expect("answered at once").error.is_some(),
        "nothing waits for a terminal that is gone"
    );
}

/// An input for another terminal does not wait.
#[test]
fn an_input_for_another_terminal_is_not_held() {
    let (mut rig, surface) = Rig::new();
    let live = rig.session().core_state.local_workspaces()[0]
        .all_surface_ids()
        .into_iter()
        .find(|id| *id != surface)
        .expect("the selected tab");
    let first = rig.send(surface, "FIRST ");
    let other = rig.send(live, "OTHER");
    assert!(other.try_recv().expect("answered at once").error.is_none());
    assert!(first.try_recv().is_err());
    assert!(rig.answered(&first).error.is_none());
}

/// A request to several terminals reaches the one whose shell an earlier input started.
#[test]
fn a_broadcast_reaches_a_child_that_an_earlier_input_started() {
    let (mut rig, children) = Rig::with_placeholders(2);
    let parent = rig.adopt(&children);
    let single = rig.send(children[1], "ONE ");
    let all = rig.call(
        "terminal.broadcast",
        serde_json::json!({"surface":parent,"text":"ALL "}),
    );
    let inputs: Vec<_> = children.iter().map(|child| rig.observe(*child)).collect();
    rig.activated();
    rig.finish();
    for reply in [&single, &all] {
        assert!(reply.try_recv().expect("answered").error.is_none());
    }
    let written: Vec<_> = inputs.iter().map(text).collect();
    assert_eq!(written, ["ALL ", "ONE ALL "]);
}

/// The same when a later input starts the shell of a terminal the request has not come to yet.
#[test]
fn a_broadcast_reaches_a_child_that_a_later_input_started() {
    let (mut rig, children) = Rig::with_placeholders(3);
    let parent = rig.adopt(&children);
    let all = rig.call(
        "terminal.broadcast",
        serde_json::json!({"surface":parent,"text":"ALL "}),
    );
    let single = rig.send(children[2], "ONE ");
    let last = rig.observe(children[2]);
    assert!(
        !rig.session().runtime.terminals.contains(children[1]),
        "the later input started its shell first"
    );
    let mut inputs: Vec<_> = children[..2]
        .iter()
        .map(|child| rig.observe(*child))
        .collect();
    inputs.push(last);
    rig.activated();
    rig.finish();
    for reply in [&all, &single] {
        assert!(reply.try_recv().expect("answered").error.is_none());
    }
    let written: Vec<_> = inputs.iter().map(text).collect();
    assert_eq!(written, ["ALL ", "ALL ", "ALL ONE "]);
}

/// The same when something other than an input starts that shell.
#[test]
fn a_broadcast_reaches_a_child_that_a_wake_started() {
    let (mut rig, children) = Rig::with_placeholders(3);
    let parent = rig.adopt(&children);
    let all = rig.call(
        "terminal.broadcast",
        serde_json::json!({"surface":parent,"text":"ALL "}),
    );
    let wake = rig.wake(children[2]);
    let last = rig.observe(children[2]);
    assert!(
        !rig.session().runtime.terminals.contains(children[1]),
        "the wake started its shell first"
    );
    let mut inputs: Vec<_> = children[..2]
        .iter()
        .map(|child| rig.observe(*child))
        .collect();
    inputs.push(last);
    rig.activated();
    rig.finish();
    for reply in [&all, &wake] {
        let response = rig.answered(reply);
        assert!(response.error.is_none(), "{response:?}");
    }
    let written: Vec<_> = inputs.iter().map(text).collect();
    assert_eq!(written, ["ALL ", "ALL ", "ALL "]);
}
