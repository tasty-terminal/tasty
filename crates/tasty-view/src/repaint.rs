//! 프레임 사이 최소 간격을 유발원별로 둔다. 입력은 입력 상한, 터미널 출력은 출력 상한
//! (`performance.input_redraw_fps`·`output_redraw_fps`), 그 밖의 요청은 모니터 주사율까지다.
//! 어느 상한도 창이 있는 모니터의 주사율보다 빠르게 그리지 않는다.
//! dirty는 유지하며 미룬 요청은 deferred_deadline을 통해 about_to_wait에서 예약한다.
//! attach mesh 중계도 dirty 프레임에 의존하므로 요청 자체를 버리지는 않는다.
//!
//! 요청의 통과·지연과 실제 present 횟수를 1초 단위로 기록한다.
//! 로그: TASTY_LOG=tasty::view::repaint=info.

mod attribution;
mod caps;
mod surface_retry;

pub use attribution::RepaintTotals;
use attribution::SOURCES;
use caps::RedrawCaps;
pub use caps::install as install_redraw_caps;

use std::time::{Duration, Instant};

/// 리페인트 요청의 유발원. 상한 적용 여부와 계측 분류를 함께 결정한다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RepaintSource {
    /// 키·마우스·IME·리사이즈·포커스 등 사용자 조작과 구조 변경. 입력 상한 대상.
    Interactive,
    /// PTY 출력 반영. 출력 상한 대상.
    TerminalOutput,
    /// 입력 직후 같은 surface에서 온 PTY 출력(입력 에코). 입력 상한 대상.
    /// 구간은 busy 판정의 에코 규칙과 같다(`Terminal::last_output_is_input_echo`).
    InputEcho,
    /// egui 내부의 delay 0 즉시 repaint(진행 중 애니메이션 등). 상한 대상.
    EguiAnimation,
    /// attach mirror(원격 화면 중계) 갱신. 상한 대상.
    AttachMirror,
}

impl RepaintSource {
    /// 보이는 surface들의 PTY 출력이 일으킨 요청의 유발원. 하나라도 입력 에코면 입력 에코다.
    /// 인자는 출력이 생긴 보이는 surface마다 `Terminal::last_output_is_input_echo` 결과다.
    pub fn for_output(echoes: impl IntoIterator<Item = bool>) -> Self {
        if echoes.into_iter().any(|echo| echo) {
            Self::InputEcho
        } else {
            Self::TerminalOutput
        }
    }
}

/// 한 요청이 따르는 최소 간격의 종류.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Governor {
    Input,
    Output,
    Monitor,
}

/// 모니터 주사율을 얻지 못했을 때 사용할 기본 상한.
const FALLBACK_REFRESH_HZ: u32 = 60;
/// 주사율 재조회 주기. 창을 다른 모니터로 옮기거나 모드가 바뀌는 것을 따라가되,
/// `current_monitor()` 조회(X11 은 서버 왕복이 있을 수 있다)를 프레임마다 하지는 않는다.
const REFRESH_RATE_TTL: Duration = Duration::from_secs(5);
/// 주사율 clamp 하한 — 비정상적으로 낮은 보고값이 화면을 얼리지 못하게 한다.
const MIN_REFRESH_HZ: u32 = 24;
/// 주사율 clamp 상한 — 비정상적으로 높은 보고값이 상한을 사실상 무력화하지 못하게 한다.
const MAX_REFRESH_HZ: u32 = 480;
/// 계측 집계 창.
const STATS_WINDOW: Duration = Duration::from_secs(1);

/// 모니터가 보고한 millihertz에서 최소 프레임 간격을 구한다.
/// 값이 없거나 0이면 기본값을 쓰고, 그 외에는 허용 범위로 제한한다.
fn min_interval_from_millihertz(millihertz: Option<u32>) -> Duration {
    let mhz = millihertz
        .filter(|m| *m > 0)
        .unwrap_or(FALLBACK_REFRESH_HZ * 1000)
        .clamp(MIN_REFRESH_HZ * 1000, MAX_REFRESH_HZ * 1000);
    // ns/frame = 1e12 / mHz — Hz 로 내림하지 않아 59.94Hz 같은 값도 그대로 반영된다.
    Duration::from_nanos(1_000_000_000_000u64 / u64::from(mhz))
}

/// 요청이 따를 간격의 종류.
fn governor(source: RepaintSource) -> Governor {
    match source {
        RepaintSource::Interactive | RepaintSource::InputEcho => Governor::Input,
        RepaintSource::TerminalOutput => Governor::Output,
        RepaintSource::EguiAnimation | RepaintSource::AttachMirror => Governor::Monitor,
    }
}

/// 창 하나의 리페인트 요청 상한 상태.
pub struct RepaintGate {
    /// 창이 있는 모니터의 주사율에서 구한 최소 프레임 간격.
    min_interval: Duration,
    /// 설정의 유발원별 상한. [`Self::admit`]이 요청마다 공유값에서 갱신한다.
    caps: RedrawCaps,
    /// 미룬 요청 중에 입력 기인 요청이 있다. 그 프레임 전체가 입력 상한을 따른다.
    input_pending: bool,
    /// `min_interval` 을 마지막으로 모니터에서 다시 구한 시각.
    interval_checked_at: Option<Instant>,
    /// 마지막으로 실제 프레임을 그린 시각. 상한 창의 기준점.
    last_present: Option<Instant>,
    /// 미룬 요청을 다시 처리할 예정 시각.
    deferred_until: Option<Instant>,
    stats: RepaintStats,
    attribution: attribution::FrameAttribution,
    retry: surface_retry::SurfaceRetry,
}

impl RepaintGate {
    pub fn new() -> Self {
        Self::with_caps(min_interval_from_millihertz(None), RedrawCaps::current())
    }

    #[cfg(test)]
    fn with_min_interval(min_interval: Duration) -> Self {
        Self::with_caps(min_interval, RedrawCaps::UNLIMITED)
    }

    fn with_caps(min_interval: Duration, caps: RedrawCaps) -> Self {
        Self {
            min_interval,
            caps,
            input_pending: false,
            interval_checked_at: None,
            last_present: None,
            deferred_until: None,
            stats: RepaintStats::default(),
            attribution: Default::default(),
            retry: Default::default(),
        }
    }

    /// 지금 redraw를 요청할지 반환한다. false면 deferred_deadline까지 미루며
    /// 호출자가 그 시각을 예약해야 한다.
    pub fn admit(
        &mut self,
        source: RepaintSource,
        now: Instant,
        window: &winit::window::Window,
    ) -> bool {
        self.refresh_min_interval(now, window);
        self.caps = RedrawCaps::current();
        self.admit_at(source, now)
    }

    /// [`Self::admit`] 에서 모니터 조회만 뺀 판정 본체 — 시각을 주입할 수 있어
    /// 헤드리스 테스트가 가능하다.
    fn admit_at(&mut self, source: RepaintSource, now: Instant) -> bool {
        if self.retry.active() {
            return self.admit_retry(source, now);
        }
        let governor = governor(source);
        if governor == Governor::Input {
            self.input_pending = true;
        }
        let interval = if self.input_pending {
            self.caps.input_interval(self.min_interval)
        } else {
            self.interval_for(governor)
        };
        let admitted = self.window_open(now, interval);
        if admitted {
            // 지금 그리는 프레임이 미뤄뒀던 요청까지 덮는다.
            self.deferred_until = None;
            self.input_pending = false;
        } else {
            let at = self.next_allowed(now, interval);
            // 입력이 섞인 프레임은 입력 상한이 정한 시각에 그린다.
            self.deferred_until = Some(match self.deferred_until {
                Some(cur) if !self.input_pending => cur.min(at),
                _ => at,
            });
        }
        self.attribution.note_request(source);
        self.stats
            .note_request(source, admitted, now, self.caps, self.min_interval);
        admitted
    }

    /// 재시도 상태(실패 뒤 성공·취소 전)의 판정. 정상 상한과 섞인 프레임 계산을 하지 않는다.
    /// 만기 전에는 예약된 재시도 시각을 지키고, 만기 뒤에는 바로 그린다.
    fn admit_retry(&mut self, source: RepaintSource, now: Instant) -> bool {
        let admitted = self.retry.ready(now);
        if admitted {
            self.deferred_until = None;
        } else {
            assert!(
                self.deferred_until.is_some(),
                "a failed frame reserves its retry"
            );
        }
        self.attribution.note_request(source);
        self.stats
            .note_request(source, admitted, now, self.caps, self.min_interval);
        admitted
    }

    /// 입력이 섞인 미룬 프레임의 시각이 아직 오지 않았다. 그 전에 이미 발행된 redraw가
    /// 처리되더라도 그리지 않고(dirty와 미룬 예약은 그대로) WaitUntil 깨움에 맡긴다.
    /// 재시도 상태(만기 전후 모두)에는 재시도 계약이 먼저라 여기서 판정하지 않는다.
    pub fn holds_mixed_frame(&self, now: Instant) -> bool {
        self.input_pending && !self.retry.active() && self.deferred_until.is_some_and(|at| now < at)
    }

    /// 입력이 섞이지 않은 요청의 최소 간격.
    fn interval_for(&self, governor: Governor) -> Duration {
        match governor {
            Governor::Output => self.caps.output_interval(self.min_interval),
            Governor::Input | Governor::Monitor => self.min_interval,
        }
    }

    /// 미뤄둔 요청이 만기됐으면 슬롯을 비우고 `true` — 호출자가 `request_redraw()` 한다.
    pub fn take_due(&mut self, now: Instant) -> bool {
        match self.deferred_until {
            Some(at) if at <= now => {
                self.deferred_until = None;
                true
            }
            _ => false,
        }
    }

    /// 미룬 요청의 예정 시각. about_to_wait에서 WaitUntil로 예약한다.
    pub fn deferred_deadline(&self) -> Option<Instant> {
        self.deferred_until
    }

    /// 실제로 프레임을 그리기로 확정한 지점. 다음 상한 창의 기준점을 갱신한다.
    pub fn note_present(&mut self, now: Instant) {
        self.note_frame_start(now);
        self.note_presented(now);
    }

    /// 프레임을 그리기 시작할 때의 다시 그리기 시간 기준 갱신. 집계는 바꾸지 않는다.
    /// 보조 창은 그리기 전에 이것을, present에 성공한 뒤 [`Self::note_presented`]를 부른다.
    pub fn note_frame_start(&mut self, now: Instant) {
        self.retry.recovered();
        self.last_present = Some(now);
        // 이 프레임이 미뤄뒀던 요청을 소진한다.
        self.deferred_until = None;
        self.input_pending = false;
    }

    /// present에 성공한 프레임을 유발원에 귀속하고 누계에 더한다.
    /// present하지 못한 시도는 부르지 않으므로 대기 중인 유발원이 다음 present로 넘어간다.
    pub fn note_presented(&mut self, now: Instant) {
        let opened = self.attribution.note_present();
        self.stats
            .note_present(now, self.caps, self.min_interval, opened);
    }

    /// DEC 2026 동기화 보류로 상한 판정 없이 멈춘 출력 요청. 다음 present에 귀속한다.
    pub fn note_held(&mut self, source: RepaintSource) {
        self.attribution.note_request(source);
    }

    /// 창이 생긴 뒤의 유발원별 요청·프레임 누계. `system.gpu_stats`가 읽는다.
    pub fn totals(&self) -> RepaintTotals {
        self.attribution.totals()
    }

    /// Preserve dirty after a returned surface error and reserve a delayed wakeup.
    pub fn surface_failed(&mut self, now: Instant) -> bool {
        let (at, report) = self.retry.failed(now);
        self.deferred_until = Some(at);
        report
    }

    /// 방금 기록한 연속 실패에서 surface를 다시 구성해야 하는가.
    pub fn surface_rebuild_due(&self) -> bool {
        self.retry.rebuild_due()
    }

    pub fn cancel_surface_retry(&mut self) {
        self.retry.recovered();
        self.deferred_until = None;
        self.input_pending = false;
    }

    pub fn surface_ready(&self, now: Instant) -> bool {
        self.retry.ready(now)
    }

    /// 지금 즉시 그려도 `interval` 상한을 넘지 않는가. 쉬던 창의 첫 요청은 늘 열려 있다.
    fn window_open(&self, now: Instant, interval: Duration) -> bool {
        self.last_present
            .is_none_or(|t| now.duration_since(t) >= interval)
    }

    /// `interval` 상한에서 다음으로 그려도 되는 가장 이른 시각.
    fn next_allowed(&self, now: Instant, interval: Duration) -> Instant {
        self.last_present.map_or(now, |t| (t + interval).max(now))
    }

    /// TTL 이 지났으면 현재 모니터의 주사율에서 상한을 다시 구한다.
    fn refresh_min_interval(&mut self, now: Instant, window: &winit::window::Window) {
        if self
            .interval_checked_at
            .is_some_and(|t| now.duration_since(t) < REFRESH_RATE_TTL)
        {
            return;
        }
        self.interval_checked_at = Some(now);
        let millihertz = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz());
        self.min_interval = min_interval_from_millihertz(millihertz);
    }
}

impl Default for RepaintGate {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default, Clone, Copy)]
struct SourceCount {
    admitted: u32,
    deferred: u32,
}

/// 1 초 창 집계. 요청 수와 **실제 present 수**를 따로 세야 "요청이 많아도 실제
/// 렌더는 합쳐졌다" 를 구분할 수 있다.
#[derive(Default)]
struct RepaintStats {
    interactive: SourceCount,
    terminal_output: SourceCount,
    input_echo: SourceCount,
    egui: SourceCount,
    attach_mirror: SourceCount,
    presents: u32,
    /// 이 창에서 그린 프레임을 연 유발원별 수와 요청 없이 그린 프레임 수.
    drawn: [u32; SOURCES],
    unattributed: u32,
    window_start: Option<Instant>,
}

impl RepaintStats {
    fn note_request(
        &mut self,
        source: RepaintSource,
        admitted: bool,
        now: Instant,
        caps: RedrawCaps,
        min_interval: Duration,
    ) {
        let slot = match source {
            RepaintSource::Interactive => &mut self.interactive,
            RepaintSource::TerminalOutput => &mut self.terminal_output,
            RepaintSource::InputEcho => &mut self.input_echo,
            RepaintSource::EguiAnimation => &mut self.egui,
            RepaintSource::AttachMirror => &mut self.attach_mirror,
        };
        if admitted {
            slot.admitted += 1;
        } else {
            slot.deferred += 1;
        }
        self.maybe_dump(now, caps, min_interval);
    }

    fn note_present(
        &mut self,
        now: Instant,
        caps: RedrawCaps,
        min_interval: Duration,
        opened: [bool; SOURCES],
    ) {
        self.presents += 1;
        if opened.iter().any(|o| *o) {
            for (count, o) in self.drawn.iter_mut().zip(opened) {
                *count += u32::from(o);
            }
        } else {
            self.unattributed += 1;
        }
        self.maybe_dump(now, caps, min_interval);
    }

    fn maybe_dump(&mut self, now: Instant, caps: RedrawCaps, min_interval: Duration) {
        let start = *self.window_start.get_or_insert(now);
        let elapsed = now.duration_since(start);
        if elapsed < STATS_WINDOW {
            return;
        }
        tracing::info!(
            target: "tasty::view::repaint",
            "repaint {:.1}s cap={:.1}fps out_cap={:.1}fps in_cap={:.1}fps present={} \
             interactive={}+{}d output={}+{}d echo={}+{}d egui={}+{}d mirror={}+{}d \
             drawn interactive={} output={} echo={} egui={} mirror={} none={}",
            elapsed.as_secs_f64(),
            1.0 / min_interval.as_secs_f64(),
            1.0 / caps.output_interval(min_interval).as_secs_f64(),
            1.0 / caps.input_interval(min_interval).as_secs_f64(),
            self.presents,
            self.interactive.admitted,
            self.interactive.deferred,
            self.terminal_output.admitted,
            self.terminal_output.deferred,
            self.input_echo.admitted,
            self.input_echo.deferred,
            self.egui.admitted,
            self.egui.deferred,
            self.attach_mirror.admitted,
            self.attach_mirror.deferred,
            self.drawn[0],
            self.drawn[1],
            self.drawn[2],
            self.drawn[3],
            self.drawn[4],
            self.unattributed,
        );
        *self = Self {
            window_start: Some(now),
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests;
