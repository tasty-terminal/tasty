//! Inputs that do not come through a request also wait behind the held ones: keys and pastes, a
//! saved clipboard image, and the input of a remote client. `App` needs an X11 display, and winit
//! allows one `EventLoop` for each process, so every test runs alone.
use super::*;
use crate::app::App;
use crate::app::attach::attach_activation;
use crate::app::command::{DomainIntent, SendPayload};
use crate::app::dispatch_domain::DispatchSource;
use crate::app::files::image_jobs::paste;
use crate::runtime::engine::engine_session::EngineId;
use crate::runtime::surfaces::surface_binding::SurfaceBinding;
use crate::runtime::surfaces::surface_restorer::JournalPlaceholder;
use std::sync::mpsc::Receiver;

macro_rules! alone {
    ($name:literal) => {
        if crate::test_support::rerun_alone(module_path!(), $name) {
            return;
        }
        let _home = crate::test_support::IsolatedHome::new();
    };
}

struct Held {
    app: App,
    engine: EngineId,
    surface: u32,
    input: Receiver<Vec<u8>>,
    reply: Receiver<JsonRpcResponse>,
}

/// Sends an input request that must be held.
fn hold_request(
    app: &mut App,
    engine: EngineId,
    surface: u32,
    text: &str,
) -> Receiver<JsonRpcResponse> {
    let request = request(
        "surface.send",
        serde_json::json!({"surface_id":surface,"text":text}),
        None,
        1,
    );
    let caller = crate::ipc::caller::CallerContext::local();
    let mut state = crate::state::tests::test_state().0;
    let session = app.engines.session_mut(engine).expect("session");
    let checked = crate::ipc::handler::check_request(
        &mut app.services,
        &mut state,
        &mut session.borrow_mut(),
        &request,
        &caller,
    )
    .unwrap_or_else(|_| panic!("the request passes the entry check"));
    let (tx, reply) = std::sync::mpsc::sync_channel(1);
    assert!(app.journal.defer_live_ipc(
        &crate::ipc::server::IpcCommand::new(request.clone(), tx),
        &checked,
        engine,
        &session.as_ref(),
    ));
    reply
}

impl Held {
    /// A request sent "AGENT " to a restored terminal. The shell is registered and the request
    /// still waits for its activation reply.
    fn new(events: &winit::event_loop::EventLoop<crate::AppEvent>) -> Self {
        let mut app = crate::app::preset_shutdown_tests::make_gui(events.create_proxy());
        let (state, session) = crate::state::tests::two_pane_fixture();
        let engine = app.engines.park_for_test(state, session);
        let session = app.engines.session_mut(engine).expect("session");
        let surface = session.core_state.local_workspaces()[0].all_surface_ids()[0];
        drop(session.runtime.terminals.remove(surface));
        assert!(
            session
                .put_surface_object(
                    surface,
                    Box::new(JournalPlaceholder {
                        id: surface,
                        kind: "terminal".into(),
                        data: None,
                        creation_seed: None,
                        activation: None,
                        attempts: 0,
                        failure: None,
                        recovery_blocked: false,
                    }),
                )
                .is_ok()
        );
        let reply = hold_request(&mut app, engine, surface, "AGENT ");
        let session = app.engines.session_mut(engine).expect("session");
        let (tx, input) = std::sync::mpsc::channel();
        let mut terminal = tasty_terminal::Terminal::new_detached(80, 24);
        terminal.set_input_sink(tx);
        session.runtime.terminals.insert(surface, terminal, None);
        Self {
            app,
            engine,
            surface,
            input,
            reply,
        }
    }

    fn user(&mut self, payload: SendPayload) {
        self.app
            .dispatch_domain_intent(
                DispatchSource::Engine(self.engine),
                DomainIntent::SendToSurface {
                    surface_id: self.surface,
                    payload,
                }
                .from_user_shortcut("keyboard_input"),
            )
            .expect("dispatched");
    }

    /// The activation reply of the held request arrives.
    fn activate(&mut self) {
        let generation = self
            .app
            .engines
            .get(self.engine)
            .expect("engine")
            .runtime
            .terminals
            .generation(self.surface);
        let commands = &mut self.app.journal.commands;
        let ticket = *commands.pending.keys().next().expect("held request");
        let mut pending = commands.pending.remove(&ticket).unwrap();
        let Reply::Resume(resume) = &mut pending.reply else {
            panic!("the held request is an input");
        };
        resume.generation = generation;
        commands.deliver(
            pending.reply,
            JsonRpcResponse::success(serde_json::Value::Null, serde_json::json!({})),
        );
    }

    /// Pastes an image and lets the App take the saved file.
    fn saved_image(&mut self) -> std::path::PathBuf {
        let engine = self.engine;
        let target = SurfaceBinding::capture(
            &self.app.engines.get(engine).expect("engine").read(),
            self.surface,
        )
        .expect("binding");
        let saved = paste::save("held.png", b"png").expect("saved");
        let path = saved.path().to_path_buf();
        self.app
            .image_jobs
            .submit(0, move || paste::SavedPaste {
                engine,
                request: paste::PasteRequest {
                    target,
                    origin_view: std::sync::Weak::new(),
                    bracketed: false,
                    queue_ticket: None,
                },
                file: Ok(saved),
            })
            .expect("accepted");
        assert!(
            tasty_utils::test_wait::holds_by_every(
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(1),
                |_| {
                    self.app.poll_image_jobs();
                    !self.app.image_jobs.has_pending()
                }
            ),
            "the image job never finished"
        );
        path
    }

    /// The step that runs completed inputs while the window is stalled.
    fn finish_on_sessions(&mut self) {
        let session = self.app.engines.session_mut(self.engine).expect("session");
        let input =
            crate::ipc::request_scope::RequestPresentation::initial(&session.core_state, None);
        self.app.journal.finish_session_inputs(
            &mut self.app.engines.sessions,
            &mut self.app.services,
            None,
            |_| Some(input.clone()),
            &mut Vec::new(),
        );
    }

    fn written(&self) -> String {
        String::from_utf8(self.input.try_iter().flatten().collect()).expect("text input")
    }
}

/// The product leaves a delivered file for the shell to read.
fn remove_delivered(path: &std::path::Path) {
    std::fs::remove_dir_all(path.parent().expect("own folder")).expect("delivered file");
}

#[test]
fn keys_and_pastes_wait_behind_a_held_request() {
    alone!("keys_and_pastes_wait_behind_a_held_request");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut held = Held::new(&events);
    held.user(SendPayload::Text("key ".into()));
    held.user(SendPayload::Bytes(b"paste ".to_vec()));
    held.app.finish_live_inputs();
    assert_eq!(held.written(), "", "the keys are held");

    held.activate();
    held.app.finish_live_inputs();
    assert_eq!(held.written(), "AGENT key paste ");
    assert!(held.reply.try_recv().expect("answered").error.is_none());
    held.user(SendPayload::Text("direct".into()));
    assert_eq!(held.written(), "direct", "nothing is held any more");
}

/// Held keys belong to the terminal they were typed into.
#[test]
fn held_keys_do_not_reach_a_replaced_terminal() {
    alone!("held_keys_do_not_reach_a_replaced_terminal");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut held = Held::new(&events);
    held.user(SendPayload::Text("key".into()));
    held.activate();
    let (tx, input) = std::sync::mpsc::channel();
    let mut terminal = tasty_terminal::Terminal::new_detached(80, 24);
    terminal.set_input_sink(tx);
    let session = held.app.engines.session_mut(held.engine).unwrap();
    session
        .runtime
        .terminals
        .insert(held.surface, terminal, None);
    held.input = input;
    held.app.finish_live_inputs();
    assert_eq!(held.written(), "");
    assert!(held.reply.try_recv().expect("answered").error.is_some());
    held.user(SendPayload::Text("direct".into()));
    assert_eq!(held.written(), "direct", "later keys are not blocked");
}

/// A halt runs no held input, and the terminal keeps taking keys.
#[test]
fn a_halt_drops_held_keys_and_blocks_no_later_ones() {
    alone!("a_halt_drops_held_keys_and_blocks_no_later_ones");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut held = Held::new(&events);
    held.user(SendPayload::Text("key".into()));
    held.app.journal.fail_pending_commands("injected halt");
    held.app.finish_live_inputs();
    assert_eq!(held.written(), "");
    held.user(SendPayload::Text("direct".into()));
    assert_eq!(held.written(), "direct");
}

#[test]
fn a_saved_image_path_waits_behind_a_held_request() {
    alone!("a_saved_image_path_waits_behind_a_held_request");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut held = Held::new(&events);
    let path = held.saved_image();
    assert_eq!(held.written(), "", "the path is held");

    held.activate();
    held.app.finish_live_inputs();
    let written = held.written();
    remove_delivered(&path);
    assert_eq!(written, format!("AGENT {}", path.display()));
}

/// A key and a request that arrive after the image was saved stay behind its path.
#[test]
fn later_inputs_stay_behind_a_held_image_path() {
    alone!("later_inputs_stay_behind_a_held_image_path");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut held = Held::new(&events);
    let path = held.saved_image();
    held.user(SendPayload::Text(" key ".into()));
    let later = hold_request(&mut held.app, held.engine, held.surface, "LATER");

    held.activate();
    held.app.finish_live_inputs();
    let written = held.written();
    remove_delivered(&path);
    assert_eq!(written, format!("AGENT {} key LATER", path.display()));
    assert!(later.try_recv().expect("answered").error.is_none());
}

/// While the window is stalled another thread writes the held inputs. The order is the same.
#[test]
fn a_stalled_window_keeps_the_order_of_a_held_image_path() {
    alone!("a_stalled_window_keeps_the_order_of_a_held_image_path");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut held = Held::new(&events);
    let path = held.saved_image();
    held.user(SendPayload::Text(" key ".into()));
    let later = hold_request(&mut held.app, held.engine, held.surface, "LATER");

    held.activate();
    held.finish_on_sessions();
    let written = held.written();
    held.app.finish_live_inputs();
    let rest = held.written();
    remove_delivered(&path);
    assert_eq!(written, format!("AGENT {} key LATER", path.display()));
    assert_eq!(rest, "", "nothing is written twice");
    assert!(later.try_recv().expect("answered").error.is_none());
}

/// A remote client can write once its attach is ready, so readiness waits for the held input.
#[test]
fn an_attach_is_not_ready_before_the_held_request_ends() {
    alone!("an_attach_is_not_ready_before_the_held_request_ends");
    let events = crate::x11_test_loop::x11_event_loop();
    let mut held = Held::new(&events);
    let image = held.saved_image();
    let hub = held.app.stream_hub.clone();
    let client = hub.alloc_id();
    let _frames = hub.register(client);
    let mut waiting = Vec::new();
    let app = &mut held.app;
    attach_activation::begin(
        &mut waiting,
        &app.journal,
        held.engine,
        &mut app.engines.session_mut(held.engine).unwrap().borrow_mut(),
        attach_activation::Target::Surface(held.surface),
        crate::app::attach::attach_activation::Requester {
            client,
            options: Default::default(),
        },
        &hub,
    );
    let (engine, surface) = (held.engine, held.surface);
    let poll = |app: &mut App, waiting: &mut Vec<_>| {
        attach_activation::poll(
            waiting,
            &mut app.journal,
            &mut [app.engines.session_mut(engine).unwrap()],
            &hub,
        );
        app.engines
            .get(engine)
            .unwrap()
            .live
            .occupancy
            .surface_lock(surface)
            .expect("occupied")
            .ready
    };
    assert!(!poll(&mut held.app, &mut waiting));
    assert_eq!(waiting.len(), 1);

    held.activate();
    held.finish_on_sessions();
    assert!(
        held.reply.try_recv().expect("answered").error.is_some(),
        "an occupied terminal refuses the held request"
    );
    assert!(
        !image.exists(),
        "the held image path was refused before the client may write"
    );
    assert!(poll(&mut held.app, &mut waiting));
    assert!(waiting.is_empty());
    assert_eq!(held.written(), "");
}
