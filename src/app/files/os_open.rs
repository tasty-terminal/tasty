//! 링크와 파일을 OS 기본 프로그램으로 여는 요청을 메인 루프 밖에서 실행한다.
//! Linux의 열기는 `xdg-settings`를 기다리고, 텍스트 브라우저면 그 브라우저가 끝날 때까지 기다린다.
//! 요청마다 스레드를 하나 띄워 오래 도는 브라우저가 다른 열기를 막지 않게 한다. 결과가 오면 요청한 창의
//! 실패 안내, 실행 기록, 플러그인 답을 메인 루프에서 처리한다.
//! 지정한 프로그램으로 여는 요청(`OpenTarget::Program`)도 같은 worker가 실행한다.

mod launch;

use std::fmt;
use std::sync::{Arc, mpsc};

use tasty_host_plugin::manager::PendingPluginCall;
use winit::window::WindowId;

use crate::adapters::ui::{ToastKind, ToastScope};
use crate::app::App;
use crate::file::handler::HandlerId;

pub(crate) use launch::launch;

/// 끝나지 않은 열기의 상한. 넘은 요청은 열지 못한 것으로 답한다.
const MAX_RUNNING: usize = 16;

/// 로그에 남기지 않을 주소. `Debug`가 내용을 가리고 `Display`는 없다.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PrivateUri(Arc<str>);

impl PrivateUri {
    pub(crate) fn new(uri: &str) -> Self {
        Self(uri.into())
    }

    /// 주소. 브라우저에 넘기거나 사용자가 복사할 때만 쓴다.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PrivateUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PrivateUri([redacted])")
    }
}

/// 열 대상. 로그에는 `Display`로만 적는다.
#[derive(Debug)]
pub(crate) enum OpenTarget {
    Uri(String),
    Program {
        path: String,
        uri: String,
    },
    /// Tasty Hub 로그인 주소. 로그인 한 번의 `state`가 들어 있어 로그와 debug 기록에 남기지 않는다.
    HubSignIn(PrivateUri),
}

impl fmt::Display for OpenTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Uri(uri) => uri,
            Self::Program { path, .. } => path,
            Self::HubSignIn(_) => "the Tasty Hub sign-in address",
        })
    }
}

/// 작업 공간 창이 낸 열기 요청. App이 매 회차 거둔다.
#[derive(Debug)]
pub(crate) struct WindowOpen {
    pub(crate) uri: String,
    pub(crate) program: Option<String>,
    /// 열지 못했을 때 이 창에 띄울 문구. 알리지 않을 요청이면 None이다.
    pub(crate) failure: Option<(String, ToastScope)>,
    /// 결과를 기록할 실행.
    pub(crate) run: Option<u64>,
    /// 사용자가 고른 핸들러. 열었을 때만 최근 선택으로 남긴다.
    pub(crate) picked: Option<HandlerId>,
}

/// 열기가 끝나면 결과를 받을 곳.
enum Origin {
    Window {
        /// 창 없이 보관된 세션이 낸 요청이면 None이다. 그때는 실행 기록만 끝낸다.
        window: Option<WindowId>,
        failure: Option<(String, ToastScope)>,
        run: Option<u64>,
        picked: Option<HandlerId>,
    },
    PluginsWindow {
        window: WindowId,
        failure: String,
    },
    Plugin(PendingPluginCall),
    /// 이 번호의 Tasty Hub 로그인 시도.
    HubSignIn(u64),
}

struct Finished {
    origin: Origin,
    opened: bool,
}

type Opener = Arc<dyn Fn(&OpenTarget) -> bool + Send + Sync>;

pub(crate) struct OsOpens {
    opener: Opener,
    wake: Arc<dyn Fn() + Send + Sync>,
    results_tx: mpsc::Sender<Finished>,
    results_rx: mpsc::Receiver<Finished>,
    /// 끝났지만 아직 처리하지 않은 열기. 상한에 세지 않는다.
    finished: Vec<Finished>,
    running: usize,
    stopping: bool,
}

impl OsOpens {
    pub(crate) fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (results_tx, results_rx) = mpsc::channel();
        Self {
            opener: Arc::new(crate::terminal_link::open_uri),
            wake,
            results_tx,
            results_rx,
            finished: Vec::new(),
            running: 0,
            stopping: false,
        }
    }

    /// 시험에서 OS 열기를 대신할 함수를 넣는다.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn set_opener(&mut self, opener: impl Fn(&str) -> bool + Send + Sync + 'static) {
        self.opener = Arc::new(move |target| match target {
            OpenTarget::Uri(uri) | OpenTarget::Program { uri, .. } => opener(uri),
            OpenTarget::HubSignIn(uri) => opener(uri.expose()),
        });
    }

    /// 열기를 시작하고 바로 돌아온다. 시작하지 못하면 열지 못한 결과로 돌려준다.
    fn start(&mut self, target: OpenTarget, origin: Origin) -> Result<(), Finished> {
        self.collect();
        if self.stopping || self.running >= MAX_RUNNING {
            tracing::warn!(running = self.running, "OS open not accepted: {target}");
            return Err(Finished {
                origin,
                opened: false,
            });
        }
        // 스레드를 만들지 못해도 origin을 돌려받도록 시작한 뒤에 넘긴다.
        let (hand_over, taken) = mpsc::sync_channel::<Origin>(1);
        let (opener, wake, results) = (
            self.opener.clone(),
            self.wake.clone(),
            self.results_tx.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("os-open".into())
            .spawn(move || {
                let Ok(origin) = taken.recv() else {
                    return;
                };
                // 열기가 panic해도 결과를 보내야 기다리는 플러그인과 실행 기록이 끝난다.
                let opened =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| opener(&target)))
                        .unwrap_or_else(|_| {
                            tracing::error!("OS open panicked: {target}");
                            false
                        });
                if results.send(Finished { origin, opened }).is_err() {
                    tracing::debug!("OS open finished after shutdown");
                }
                wake();
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "OS open worker did not start");
            return Err(Finished {
                origin,
                opened: false,
            });
        }
        match hand_over.send(origin) {
            Ok(()) => {
                self.running += 1;
                Ok(())
            }
            Err(mpsc::SendError(origin)) => Err(Finished {
                origin,
                opened: false,
            }),
        }
    }

    /// 끝난 열기를 거둬 그 자리를 돌려준다.
    fn collect(&mut self) {
        let before = self.finished.len();
        self.finished.extend(self.results_rx.try_iter());
        self.running -= self.finished.len() - before;
    }

    fn take_results(&mut self) -> Vec<Finished> {
        self.collect();
        std::mem::take(&mut self.finished)
    }

    /// 새 열기를 받지 않고 끝나지 않은 수를 돌려준다. 종료 중의 결과는 알릴 창이 없어 버린다.
    pub(crate) fn poll_shutdown(&mut self) -> usize {
        self.stopping = true;
        drop(self.take_results());
        self.running
    }
}

impl App {
    /// 창과 창 없이 보관된 세션이 낸 요청을 시작하고 끝난 열기의 결과를 처리한다.
    pub(crate) fn poll_os_opens(&mut self) {
        for (window, open) in self.take_os_open_requests() {
            let WindowOpen {
                program,
                uri,
                failure,
                run,
                picked,
            } = open;
            self.start_os_open(
                match program {
                    Some(path) => OpenTarget::Program { path, uri },
                    None => OpenTarget::Uri(uri),
                },
                Origin::Window {
                    window,
                    failure,
                    run,
                    picked,
                },
            );
        }
        self.finish_ended_os_opens();
    }

    /// 저널이 중단된 뒤에는 새 열기를 시작하지 않고 그 run을 중단 사유로 끝낸다. 이미 시작한 열기는 끝나면
    /// 그 결과로 답한다.
    pub(crate) fn finish_os_opens_while_halted(&mut self) {
        let refusal = self.journal.halted_refusal().unwrap_or_default();
        for (_, open) in self.take_os_open_requests() {
            crate::file::dispatch::fail_run(open.run, refusal.clone());
        }
        self.finish_ended_os_opens();
    }

    /// 모든 세션의 요청을 꺼낸다. 창 없이 보관된 세션의 요청에는 창 ID가 없다.
    fn take_os_open_requests(&mut self) -> Vec<(Option<WindowId>, WindowOpen)> {
        let mut requests = Vec::new();
        for (id, view) in &mut self.view.views {
            if let Some(main) = view.main_in_mut(crate::view::main::role::RoleScope::Workspace) {
                let pending = main.state.pending_os_opens.drain(..);
                requests.extend(pending.map(|open| (Some(*id), open)));
            }
        }
        for (state, _engine) in self.engines_mut().parked_sessions() {
            requests.extend(state.pending_os_opens.drain(..).map(|open| (None, open)));
        }
        requests
    }

    fn finish_ended_os_opens(&mut self) {
        for done in self.os_opens.take_results() {
            self.finish_os_open(done);
        }
    }

    /// 플러그인 창에서 누른 열기. 실패하면 그 창이 아직 있을 때만 `failure`를 띄운다.
    pub(crate) fn open_from_plugins_window(
        &mut self,
        window: WindowId,
        uri: String,
        failure: String,
    ) {
        self.start_os_open(
            OpenTarget::Uri(uri),
            Origin::PluginsWindow { window, failure },
        );
    }

    /// 플러그인의 `webview.open_external`. 답은 열기가 끝난 뒤에 보낸다.
    pub(crate) fn open_for_plugin(&mut self, uri: String, call: PendingPluginCall) {
        self.start_os_open(OpenTarget::Uri(uri), Origin::Plugin(call));
    }

    /// `attempt`번 로그인의 주소를 브라우저에서 연다.
    pub(crate) fn open_hub_sign_in(&mut self, attempt: u64, uri: PrivateUri) {
        self.start_os_open(OpenTarget::HubSignIn(uri), Origin::HubSignIn(attempt));
    }

    fn start_os_open(&mut self, target: OpenTarget, origin: Origin) {
        if let Err(refused) = self.os_opens.start(target, origin) {
            self.finish_os_open(refused);
        }
    }

    fn finish_os_open(&mut self, done: Finished) {
        use crate::view::ui::View as _;
        let Finished { origin, opened } = done;
        match origin {
            Origin::Window {
                window,
                failure,
                run,
                picked,
            } => {
                crate::file::dispatch::finish_system_open(run, opened);
                let queue = self.services.file_command_queue();
                let Some(main) = window
                    .and_then(|window| self.view.views.get_mut(&window))
                    .and_then(|view| {
                        view.main_in_mut(crate::view::main::role::RoleScope::Workspace)
                    })
                else {
                    return;
                };
                if let Some(handler) = picked.filter(|_| opened) {
                    main.state
                        .record_file_handler_pick(queue.as_ref(), &handler);
                }
                if let Some((message, scope)) = failure.filter(|_| !opened) {
                    main.state.toasts.push(message, ToastKind::Error, scope);
                    main.mark_dirty();
                }
            }
            Origin::PluginsWindow { window, failure } => {
                if !opened
                    && let Some(view) = self.view.views.get_mut(&window)
                    && let Some(plugins) =
                        view.as_any_mut().downcast_mut::<crate::view::PluginsView>()
                {
                    plugins.push_toast(failure, ToastKind::Error);
                }
            }
            Origin::Plugin(call) => {
                if let Some(manager) = self.plugin_manager.as_mut() {
                    let result = serde_json::json!({ "opened": opened });
                    manager.send_plugin_call_result(&call, Some(result), None, None);
                }
            }
            Origin::HubSignIn(attempt) => {
                self.state.hub_account.browser_answered(attempt, opened);
                self.show_hub_account();
            }
        }
    }
}

// X11 EventLoop 도우미로 App 을 세우는 시험이라 Linux 에서만 컴파일한다.
#[cfg(all(test, target_os = "linux"))]
#[path = "os_open/tests.rs"]
mod tests;
