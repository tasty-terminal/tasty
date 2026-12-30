//! GPU 장치를 준비하지 못했거나 쓰던 장치가 오류를 보고했을 때, 호스트를 끝내지 않고 창을 모두 닫았다가
//! 새 장치로 다시 연다. engine은 parked로 남아 터미널·IPC·workflow가 계속 돈다.
//! 규칙은 docs/dev-guide/gpu-rendering.md "GPU 오류와 창 다시 열기".

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;

use crate::app::App;
use crate::app::startup::boot_machine::BOOT_FRAME_INTERVAL;
use crate::runtime::engine::engine_session::EngineId;

/// 창을 닫은 뒤 이어지는 빠른 시도 앞의 대기.
const RETRY_DELAYS: [Duration; 5] = [
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
/// 빠른 시도가 모두 실패한 뒤 창 없이 남아 다시 시도하는 간격.
const HEADLESS_INTERVAL: Duration = Duration::from_secs(30);
/// 다시 연 뒤 이 시간 안에 난 오류는 되풀이로 센다.
const REPEAT_WINDOW: Duration = Duration::from_secs(30);
/// 되풀이가 이만큼 이어지면 빠른 시도를 건너뛴다.
const REPEAT_LIMIT: u32 = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    /// `attempt`번 실패했다.
    Retrying { attempt: usize, next_at: Instant },
    /// 빠른 시도를 마쳤거나 건너뛰었다.
    Headless { next_at: Instant },
}

/// 언제 창을 다시 열어 볼지. 시각은 호출자가 넘긴다.
#[derive(Debug, Default)]
struct OutagePlan {
    phase: Phase,
    reopened_at: Option<Instant>,
    repeats: u32,
}

impl OutagePlan {
    fn active(&self) -> bool {
        self.phase != Phase::Idle
    }

    fn next_at(&self) -> Option<Instant> {
        match self.phase {
            Phase::Idle => None,
            Phase::Retrying { next_at, .. } | Phase::Headless { next_at } => Some(next_at),
        }
    }

    fn due(&self, now: Instant) -> bool {
        self.next_at().is_some_and(|at| at <= now)
    }

    /// 장치를 못 쓰게 됐다. 이미 시도하는 중이면 그 시도의 실패로 센다. 창 없이 남게 된 것을 알려야
    /// 하면 참이다.
    fn begin(&mut self, now: Instant) -> bool {
        if self.active() {
            return self.failed(now);
        }
        let repeated = self
            .reopened_at
            .is_some_and(|at| now.saturating_duration_since(at) < REPEAT_WINDOW);
        self.repeats = if repeated { self.repeats + 1 } else { 0 };
        if self.repeats >= REPEAT_LIMIT {
            self.phase = Phase::Headless {
                next_at: now + HEADLESS_INTERVAL,
            };
            return self.repeats == REPEAT_LIMIT;
        }
        self.phase = Phase::Retrying {
            attempt: 0,
            next_at: now + RETRY_DELAYS[0],
        };
        false
    }

    /// 시도 하나가 실패했다. 이번에 창 없이 남게 됐으면 참이다.
    fn failed(&mut self, now: Instant) -> bool {
        let attempt = match self.phase {
            Phase::Retrying { attempt, .. } => attempt + 1,
            Phase::Idle | Phase::Headless { .. } => RETRY_DELAYS.len(),
        };
        let entered = matches!(self.phase, Phase::Retrying { .. });
        if let Some(delay) = RETRY_DELAYS.get(attempt) {
            self.phase = Phase::Retrying {
                attempt,
                next_at: now + *delay,
            };
            return false;
        }
        self.phase = Phase::Headless {
            next_at: now + HEADLESS_INTERVAL,
        };
        entered
    }

    fn finished(&mut self, now: Instant) {
        self.phase = Phase::Idle;
        self.reopened_at = Some(now);
    }

    /// 다음 시도 시각만 옮긴다. 실패로 세지 않는다.
    fn move_next(&mut self, at: Instant) {
        if let Phase::Retrying { next_at, .. } | Phase::Headless { next_at } = &mut self.phase {
            *next_at = at;
        }
    }
}

/// 닫힌 창의 engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClosedWindow {
    engine: EngineId,
    /// 떠 있던 창이다. 다시 열면 사용자에게 알린다.
    was_open: bool,
}

#[derive(Default)]
pub(crate) struct GpuOutage {
    plan: OutagePlan,
    /// 아직 다시 열지 않은 창. 메인 창이 디스플레이 창보다 앞선다.
    closed: Vec<ClosedWindow>,
}

impl GpuOutage {
    /// 창을 모두 닫고 다시 열기를 기다린다.
    pub(crate) fn active(&self) -> bool {
        self.plan.active()
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.plan.next_at()
    }
}

impl App {
    /// 떠 있는 창을 모두 닫고 장치를 버린 뒤 다시 열기를 예약한다.
    pub(crate) fn begin_gpu_outage(&mut self, reason: &str) {
        tracing::warn!("closing every window to open it again on a new GPU device: {reason}");
        if let Some(pending) = self.pending_window.as_mut() {
            pending.lose_gpu(reason);
        }
        self.close_active_modal();
        let open: Vec<_> = self
            .view
            .views
            .keys()
            .filter_map(|window| self.engines.of_window(*window))
            .collect();
        self.park_all_windows();
        // 플러그인 창은 보관되지 않고 닫혔다.
        self.gpu_outage.closed.retain(|c| !open.contains(&c.engine));
        for engine in open {
            if self.is_parked(engine) {
                self.gpu_outage.closed.push(ClosedWindow {
                    engine,
                    was_open: true,
                });
            }
        }
        // 창 맵에는 순서가 없다. 만든 순서대로 연다.
        let engines = &self.engines;
        self.gpu_outage.closed.sort_by_key(|closed| {
            let display = engines
                .get(closed.engine)
                .is_some_and(|engine| engine.persistence.display.is_some());
            (display, closed.engine)
        });
        self.drop_preboot_gpus();
        self.shared_gpu.reset();
        self.note_gpu_unavailable(reason);
    }

    /// View 밖 화면(부팅, 첫 실행 마법사, 셸 설정, 부팅 오류)의 장치를 버리고 창을 숨긴다. 창은 다시 시도할 때 쓴다.
    fn drop_preboot_gpus(&mut self) {
        let boot = self
            .boot
            .as_mut()
            .and_then(|boot| boot.gpu.take().map(|_| &boot.window));
        let wizard = self
            .setup_window
            .as_mut()
            .and_then(|setup| setup.gpu.take().map(|_| &setup.window));
        let shell = self
            .shell_setup_gpu
            .take()
            .and(self.shell_setup_window.as_ref());
        let error = self
            .boot_error_gpu
            .take()
            .and(self.boot_error_window.as_ref());
        for window in [boot, wizard, shell, error].into_iter().flatten() {
            window.set_visible(false);
        }
    }

    /// 장치를 준비하지 못한 것을 시도 일정에 알린다.
    pub(crate) fn note_gpu_unavailable(&mut self, reason: &str) {
        if self.gpu_outage.plan.begin(Instant::now()) {
            report_windowless(reason);
        }
    }

    /// 장치 없이 부팅을 마친 engine의 창을 다시 열 목록에 넣는다.
    pub(crate) fn open_window_when_gpu_returns(&mut self, engine: EngineId) {
        self.gpu_outage.closed.push(ClosedWindow {
            engine,
            was_open: false,
        });
        if !self.gpu_outage.active() {
            self.gpu_outage.plan.begin(Instant::now());
        }
    }

    /// 보관한 engine의 창이 열렸다. 시도 중이었으면 남은 창도 바로 이어서 열게 한다.
    pub(crate) fn note_window_reopened(&mut self, engine: EngineId) {
        let Some(at) = self
            .gpu_outage
            .closed
            .iter()
            .position(|closed| closed.engine == engine)
        else {
            return;
        };
        let closed = self.gpu_outage.closed.remove(at);
        self.gpu_outage.plan.move_next(Instant::now());
        if closed.was_open
            && let Some(window) = self.engines.window_of(engine)
            && let Some(main) = self
                .view
                .views
                .get_mut(&window)
                .and_then(|view| view.as_main_mut())
        {
            main.state.toasts.push(
                crate::i18n::t("toast.gpu_reopened"),
                crate::adapters::ui::ToastKind::Warning,
                crate::adapters::ui::ToastScope::Window,
            );
        }
    }

    /// 사용자나 에이전트가 창을 요청하면 옛 어댑터를 쓰지 않고 새로 고르게 한다.
    pub(crate) fn prepare_gpu_for_requested_window(&mut self) {
        if self.gpu_outage.active() && self.view.views.is_empty() {
            self.shared_gpu.reset();
        }
    }

    /// 보고된 오류를 처리하고, 시각이 됐으면 창을 다시 열어 본다. 매 회차 부른다.
    pub(crate) fn drive_gpu_outage(&mut self, event_loop: &ActiveEventLoop) {
        // 종료 중의 창은 오류가 나면 더 그리지 않을 뿐이다. 저널이 게시하는 동안에는 창 관계를 바꾸지 않는다.
        if self.state.shutdown.is_some()
            || (self.boot.is_none()
                && self.journal.pauses_observation()
                && !self.journal.is_halted())
        {
            return;
        }
        if let Some(fault) = self.shared_gpu.device.fault() {
            self.begin_gpu_outage(&fault.to_string());
        }
        let now = Instant::now();
        if !self.gpu_outage.plan.due(now) {
            return;
        }
        let preboot = self.boot.is_some() || self.shows_preboot_screen();
        if !preboot
            && (self.pending_window.is_some()
                || self.workflow_engine.is_opening()
                || self.engines.pending_id().is_some())
        {
            // 임시 engine 자리는 하나다. 여는 중인 engine이 그 자리를 비운 뒤에 연다.
            self.gpu_outage.plan.move_next(now + BOOT_FRAME_INTERVAL);
            return;
        }
        if self.view.views.is_empty() {
            self.shared_gpu.reset();
        }
        let opened = if preboot {
            self.reopen_preboot_screen()
        } else {
            self.reopen_closed_windows(event_loop)
        };
        match opened {
            Ok(()) => {
                self.gpu_outage.plan.finished(Instant::now());
                tracing::warn!("windows are open again on a new GPU device");
            }
            Err(error) => self.reopening_failed(&error, event_loop),
        }
    }

    fn reopening_failed(&mut self, error: &str, event_loop: &ActiveEventLoop) {
        if matches!(self.gpu_outage.plan.phase, Phase::Headless { .. }) {
            tracing::debug!("windows still cannot be opened: {error}");
        } else {
            tracing::warn!("could not open the windows again: {error}");
        }
        if self.shared_gpu.device.fault().is_some() {
            // 먼저 연 창도 같은 장치를 쓴다. 닫으면서 이 시도의 실패로 센다.
            self.begin_gpu_outage(error);
        } else {
            self.note_gpu_unavailable(error);
        }
        if matches!(self.gpu_outage.plan.phase, Phase::Headless { .. }) {
            self.give_up_preboot_screen(error, event_loop);
        }
    }

    fn reopen_closed_windows(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        for ClosedWindow { engine, .. } in self.gpu_outage.closed.clone() {
            if !self.is_parked(engine) {
                self.gpu_outage.closed.retain(|c| c.engine != engine);
                continue;
            }
            let display = self
                .engines
                .get(engine)
                .and_then(|engine| engine.persistence.display);
            // 메인 창에 연결된 디스플레이 창은 그 메인 창을 열 때 따라 열린다.
            if display.is_some() && self.display_relations.parent(engine).is_some() {
                continue;
            }
            self.open_parked_window(event_loop, engine, display)?;
        }
        Ok(())
    }

    fn is_parked(&self, id: EngineId) -> bool {
        self.engines
            .parked_engines()
            .any(|(engine, _)| engine == id)
    }

    fn reopen_preboot_screen(&mut self) -> Result<(), String> {
        if self.state.boot_error_mode {
            if let Some(window) = self.boot_error_window.clone()
                && self.boot_error_gpu.is_none()
            {
                let settings = match self.services.latest_settings() {
                    Some(settings) => settings.clone(),
                    None => Self::boot_load_normalized_settings(),
                };
                let gpu = self.init_boot_gpu(&window, &settings.appearance, None)?;
                self.show_boot_error_screen(&window, gpu);
            }
            return Ok(());
        }
        if let Some(setup) = &self.setup_window {
            if setup.gpu.is_none() {
                let window = setup.window.clone();
                let settings = Self::boot_load_normalized_settings();
                let gpu = self.init_boot_gpu(&window, &settings.appearance, None)?;
                self.show_setup_window(gpu, &settings);
            }
            return Ok(());
        }
        if self.state.shell_setup_mode {
            if let Some(window) = self.shell_setup_window.clone()
                && self.shell_setup_gpu.is_none()
            {
                let settings = Self::boot_load_normalized_settings();
                let gpu = self.init_boot_gpu(&window, &settings.appearance, None)?;
                self.show_shell_setup_screen(&window, gpu, &settings);
            }
            return Ok(());
        }
        self.reopen_boot_window()
    }

    /// 화면 없이는 진행할 수 없는 부팅 전 화면을 끝낸다. 첫 실행 마법사는 셸이 쓸 만하면 건너뛰고 부팅한다.
    fn give_up_preboot_screen(&mut self, error: &str, event_loop: &ActiveEventLoop) {
        if !self.shows_preboot_screen() || event_loop.exiting() {
            return;
        }
        if self.setup_window.is_some() || self.state.shell_setup_mode {
            let settings = Self::boot_load_normalized_settings();
            if crate::app::event_handler::boot_shell_usable(&settings) {
                // 설정을 저장하거나 플러그인을 설치하는 중이면 그 결과를 기다린다.
                if self.setup_window.as_ref().is_some_and(|s| s.screen.busy()) {
                    return;
                }
                if self.setup_window.is_some() {
                    self.boot_after_setup_window(event_loop, settings, false);
                } else if let Some(window) = self.shell_setup_window.take() {
                    self.state.shell_setup_mode = false;
                    self.begin_boot(window, None, settings, Instant::now(), true, false);
                }
                return;
            }
        }
        exit_without_gpu(error);
    }
}

/// 남길 engine이 없고 화면 없이는 진행할 수 없을 때 진단을 남기고 실패 코드로 끝낸다.
pub(crate) fn exit_without_gpu(error: &str) -> ! {
    tracing::error!(
        "Tasty cannot go on without a GPU: {error}\n{}\n{}\n{}",
        crate::i18n::t("boot.gpu_error.title"),
        crate::i18n::t_fmt("boot.gpu_error.body", error),
        crate::i18n::t("boot.gpu_error.hint"),
    );
    crate::app::shutdown::preboot_quit::exit_from_boot_error()
}

/// 창 없이 남게 된 것을 로그와 알림에 한 번 남긴다. 알림은 창이 돌아오면 보인다.
fn report_windowless(error: &str) {
    let title = crate::i18n::t("gpu_outage.windowless.title").to_string();
    let body = crate::i18n::t_fmt("gpu_outage.windowless.body", error);
    tracing::error!("no window can be opened: {error}\n{title}\n{body}");
    crate::system_notice::post(crate::system_notice::SystemNotice::warning(
        "gpu", title, body,
    ));
}

#[cfg(test)]
#[path = "tests/gpu_outage_plan_tests.rs"]
mod plan_tests;
// 실제 창과 GPU를 쓰는 시험이라 X11 이벤트 루프가 필요하다.
#[cfg(all(test, debug_assertions, target_os = "linux"))]
#[path = "tests/gpu_outage_tests.rs"]
mod tests;
