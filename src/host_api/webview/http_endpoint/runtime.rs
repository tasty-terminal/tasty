//! Construct and destroy native HTTP runtimes on bounded workers; native owners only poll memory.
mod retirement;
use super::{io::Current, listener::EndpointBudget};
#[cfg(target_os = "linux")]
use crate::host_api::webview::http_context::preparation::ProfileWork;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};
use tasty_remote::html_http_client::VerifyJob;
use tokio::{runtime::Handle, sync::Semaphore};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RuntimeError {
    Capacity,
    Retired,
    /// The I/O cause when a thread or runtime could not be created; a lost setup channel or a
    /// poisoned retirement has none.
    Worker(Option<IoCause>),
    /// Building the Tokio runtime panicked and the panic unwound. The setup warning names the
    /// panic message; the process panic hook still runs before the unwind is caught.
    SetupPanicked,
}
/// What an I/O failure was, kept in `Debug` output so a refused setup names its cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IoCause {
    kind: std::io::ErrorKind,
    os: Option<i32>,
}
impl RuntimeError {
    fn io(error: &std::io::Error) -> Self {
        Self::Worker(Some(IoCause {
            kind: error.kind(),
            os: error.raw_os_error(),
        }))
    }
}
struct State {
    live: AtomicBool,
    current: Current,
}
impl State {
    fn current(&self) -> bool {
        self.live.load(Ordering::Acquire) && (self.current)()
    }
}
struct Parts {
    handle: Handle,
    jobs: Arc<Semaphore>,
    endpoints: EndpointBudget,
}
struct Owner {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    state: Arc<State>,
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.state.live.store(false, Ordering::Release);
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            retirement::retain(thread);
        }
    }
}
pub(crate) struct Setup {
    result: mpsc::Receiver<Result<Parts, RuntimeError>>,
    owner: Option<Owner>,
}
pub(crate) struct NativeRuntime {
    parts: Parts,
    _owner: Owner,
}
impl Setup {
    pub(crate) fn start(
        current: Current,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, RuntimeError> {
        // Taken first, so an early return leaves nothing for this thread's next setup.
        #[cfg(test)]
        let (spawn_fault, build_fault) = tests::fault::take();
        if !current() {
            return Err(RuntimeError::Retired);
        }
        let permit = retirement::reserve()?;
        let state = Arc::new(State {
            live: AtomicBool::new(true),
            current,
        });
        let worker = state.clone();
        let (tx, result) = mpsc::sync_channel(1);
        let (stop, shutdown) = mpsc::channel();
        let body = move || {
            let _permit = permit;
            // Tokio panics instead of returning an error when it cannot spawn a runtime thread, so
            // only this one call is guarded. A panic that never finishes unwinding, such as one
            // whose blocking pool Drop waits for an already started worker, is not caught here.
            let built = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // An injected fault stands in for build() itself, so it takes the same branches.
                #[cfg(test)]
                if let Some(fault) = build_fault {
                    return fault.build();
                }
                build_runtime()
            })) {
                Ok(built) => built.map_err(SetupFailure::Io),
                Err(payload) => Err(SetupFailure::Panicked(payload)),
            };
            setup_worker(built, worker, tx, shutdown, wake);
        };
        #[cfg(test)]
        let spawned = match spawn_fault {
            // Dropping the body returns its owner permit, as a real spawn failure does.
            Some(error) => Err(error),
            None => spawn_setup(body),
        };
        #[cfg(not(test))]
        let spawned = spawn_setup(body);
        let thread = spawned.map_err(|error| RuntimeError::io(&error))?;
        Ok(Self {
            result,
            owner: Some(Owner {
                stop: Some(stop),
                thread: Some(thread),
                state,
            }),
        })
    }
    pub(crate) fn poll(&mut self) -> Option<Result<NativeRuntime, RuntimeError>> {
        let result = match self.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(RuntimeError::Worker(None)),
        };
        let owner = self.owner.take()?;
        Some(match result {
            Ok(parts) if owner.state.current() => Ok(NativeRuntime {
                parts,
                _owner: owner,
            }),
            Ok(_) => Err(RuntimeError::Retired),
            Err(error) => Err(error),
        })
    }
}
fn spawn_setup(body: impl FnOnce() + Send + 'static) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("html-native-setup".into())
        .spawn(body)
}
/// Why the setup worker has no runtime.
enum SetupFailure {
    Io(std::io::Error),
    /// The caught payload, kept until the failure is delivered: its destructor may panic too.
    Panicked(Box<dyn std::any::Any + Send>),
}
fn panic_message(payload: &(dyn std::any::Any + Send)) -> Option<String> {
    payload
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
}
fn build_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .enable_all()
        .build()
}
fn setup_worker(
    built: Result<tokio::runtime::Runtime, SetupFailure>,
    worker: Arc<State>,
    tx: mpsc::SyncSender<Result<Parts, RuntimeError>>,
    shutdown: mpsc::Receiver<()>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let runtime = match built {
        Ok(runtime) => runtime,
        Err(error) => {
            setup_failed(error, tx, &wake);
            return;
        }
    };
    let parts = if worker.current() {
        Ok(Parts {
            handle: runtime.handle().clone(),
            jobs: Arc::new(Semaphore::new(8)),
            endpoints: EndpointBudget::new(),
        })
    } else {
        Err(RuntimeError::Retired)
    };
    let success = parts.is_ok();
    let delivered = tx.send(parts).is_ok();
    wake();
    wait_for_shutdown(success, delivered, shutdown);
    worker.live.store(false, Ordering::Release);
    // Runtime Drop may await actual blocking profile/verification work. This owned
    // setup worker is the only place that waits; permits survive until termination.
    drop(runtime);
}
fn setup_failed(
    failure: SetupFailure,
    tx: mpsc::SyncSender<Result<Parts, RuntimeError>>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) {
    let (error, payload) = match failure {
        SetupFailure::Io(error) => {
            tracing::warn!(%error, "native HTTP runtime setup failed");
            (RuntimeError::io(&error), None)
        }
        SetupFailure::Panicked(payload) => {
            let message = panic_message(&*payload);
            tracing::warn!(panic = ?message, "native HTTP runtime setup panicked");
            (RuntimeError::SetupPanicked, Some(payload))
        }
    };
    if tx.send(Err(error)).is_err() {
        tracing::debug!("native runtime setup receiver retired");
    }
    wake();
    // Dropped only after delivery, so a payload destructor that panics cannot cut it off.
    if let Some(payload) = payload {
        retire_panic_payload(payload);
    }
}
fn retire_panic_payload(payload: Box<dyn std::any::Any + Send>) {
    if let Err(again) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(payload))) {
        // The second payload's destructor could panic as well, so it is leaked once.
        std::mem::forget(again);
        tracing::warn!("native HTTP runtime setup panic payload panicked on drop");
    }
}
fn wait_for_shutdown(success: bool, delivered: bool, shutdown: mpsc::Receiver<()>) {
    if success && delivered && shutdown.recv().is_ok() {
        tracing::debug!("native runtime explicitly stopped");
    }
}
impl NativeRuntime {
    pub(crate) fn handle(&self) -> Handle {
        self.parts.handle.clone()
    }
    pub(crate) fn endpoint_budget(&self) -> EndpointBudget {
        self.parts.endpoints.clone()
    }
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        expect(
            dead_code,
            reason = "only the WebKitGTK adapter retains HTTP reloads and probes native trust"
        )
    )]
    pub(crate) fn current(&self) -> Current {
        let state = self._owner.state.clone();
        Arc::new(move || state.current())
    }
    fn submit<T: Send + 'static>(&self, work: T, execute: fn(T)) -> Result<(), T> {
        if !self._owner.state.current() {
            return Err(work);
        }
        let Ok(permit) = self.parts.jobs.clone().try_acquire_owned() else {
            return Err(work);
        };
        let state = self._owner.state.clone();
        // The finite job owns its permit until actual completion, even after native retirement.
        drop(self.parts.handle.spawn_blocking(move || {
            let _permit = permit;
            if state.current() {
                execute(work);
            }
        }));
        Ok(())
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn spawn_profile(&self, work: ProfileWork) -> Result<(), ProfileWork> {
        self.submit(work, ProfileWork::run)
    }
    pub(crate) fn spawn_verify(&self, work: VerifyJob) -> Result<(), VerifyJob> {
        self.submit(work, VerifyJob::run)
    }
}
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
#[path = "runtime/tests/tests_verify.rs"]
mod tests_verify;
