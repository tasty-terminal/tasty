//! 창 표면 하나의 복구 상태. 표면이 쓸 수 있는가(정상, 다시 구성할 것, 새로 만들 것)와
//! 다음 시도까지의 대기(실패 대기, 가림 대기)를 한 값에 두고, 창마다 다른 그리기 코드가 같은
//! 전이를 쓰게 한다. 창도 GPU도 모르는 순수 상태이고 시각은 호출자가 넘긴다.
//!
//! 창은 세 가지만 한다. 그리기 전에 [`SurfaceRecovery::step`]에 묻고, 그 답대로 표면을 만들거나
//! 구성한 뒤 획득한다. 획득 결과를 알린다. [`SurfaceRecovery::next_wake`]의 시각에 깨운다.

use std::time::{Duration, Instant};

/// `n`번째 연속 시도 뒤의 대기 시간. 16ms에서 두 배씩 늘어 1초에서 멈춘다.
pub fn delay_after(n: u32) -> Duration {
    Duration::from_millis((16u64 << n.saturating_sub(1).min(6)).min(1000))
}

/// 시간 초과 뒤 창 스레드의 획득으로 돌아가기까지 이어져야 하는 present 수. 다시 구성한 swapchain은
/// 새 이미지 몇 장을 바로 내주고 다시 막힐 수 있으므로 swapchain의 이미지 수보다 크게 둔다.
pub const SETTLED_PRESENTS: u8 = 8;

/// 표면 텍스처를 얻지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Timeout,
    /// 창이 가려져 있다. 실패로 세지 않는다.
    Occluded,
    /// 표면이 창과 어긋났다. 다시 구성한다.
    Outdated,
    /// 표면을 잃었다. 새로 만든 뒤 구성한다.
    Lost,
    Other,
}

/// 그리기 전에 이 표면에 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// 아직 시도하지 않는다. 표면에도 이 상태에도 아무것도 하지 않는다.
    Wait,
    /// 표면을 새로 만들고 구성한 뒤 획득한다.
    Recreate,
    /// 표면을 다시 구성한 뒤 획득한다.
    Reconfigure,
    /// 그대로 획득한다.
    Acquire,
}

/// 크기 변경 같은 구성 요청에서 할 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Configure {
    /// 구성해도 된다.
    Allowed,
    /// 표면을 새로 만든 뒤 구성한다.
    Recreate,
    /// 구성하지 않는다. 새로 만들 표면의 간격이 아직 지나지 않았다.
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Surface {
    Valid,
    Reconfigure,
    /// `failures`: 연속으로 만들지 못한 횟수. `not_before`: 그 다음 시도 시각.
    Recreate {
        failures: u32,
        not_before: Option<Instant>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    None,
    /// 획득이 실패했다. 이 시각까지 다시 시도하지 않는다.
    Failure(Instant),
    /// 창이 가려졌다. 시각이 없으면 창이 보인다는 사건만 기다린다.
    Occlusion(Option<Instant>),
    /// 창의 한 축이 0이라 표면을 구성하지 못했다. 크기가 0이 아니게 되는 사건만 기다린다.
    Size,
    /// 다른 스레드가 표면을 획득하고 있다. 끝날 때까지 획득도 구성도 하지 않는다.
    Acquiring,
}

/// 창 표면 하나의 복구 상태.
#[derive(Debug, Clone)]
pub struct SurfaceRecovery {
    surface: Surface,
    wait: Wait,
    /// 마지막 present 뒤로 이어진 획득 실패. 간격, 보고 차례, 재구성 차례를 정한다.
    failures: u32,
    /// 이어서 가려져 건너뛴 시도. 시각으로 다시 시도하는 가림 대기의 간격에만 쓴다.
    occlusions: u32,
    /// 이미 깨운 시각. 같은 시각으로 두 번 깨우지 않는다.
    woken: Option<Instant>,
    /// 이 창은 가림 해제 사건을 받는다. 가림 대기에 시각을 두지 않는다.
    hold_occlusion: bool,
    /// 시간 초과 뒤 아직 채우지 못한 present 수. 0이 아니면 획득이 막힐 수 있는 표면이다.
    unsettled: u8,
}

impl SurfaceRecovery {
    /// `hold_occlusion`: 이 창에는 가림 해제 사건이 온다. 그러면 가려진 동안 시각으로 깨우지 않는다.
    pub fn new(hold_occlusion: bool) -> Self {
        Self {
            surface: Surface::Valid,
            wait: Wait::None,
            failures: 0,
            occlusions: 0,
            woken: None,
            hold_occlusion,
            unsettled: 0,
        }
    }

    /// 다음 획득이 상한까지 막힐 수 있는가. 시간 초과가 나면 참이고, 그 뒤 present가
    /// [`SETTLED_PRESENTS`]번 이어져야 거짓이 된다. 참이면 호출자는 창 스레드 밖에서 획득한다.
    pub fn may_block(&self) -> bool {
        self.unsettled > 0
    }

    /// 마지막 present 뒤로 이어진 획득 실패 수. 가려져 건너뛴 시도는 세지 않는다.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// 다른 스레드가 획득을 시작했다. [`Self::acquire_finished`]까지 [`Step::Wait`]이고 구성도 미룬다.
    pub fn acquire_started(&mut self) {
        self.woken = None;
        self.wait = Wait::Acquiring;
    }

    /// 다른 스레드의 획득이 끝났다. 결과가 실패면 호출자가 이어서 [`Self::failed`]로 알린다.
    /// `stale`은 획득하는 동안 구성 요청을 미뤘다는 뜻이다. 다음 시도 전에 다시 구성한다.
    pub fn acquire_finished(&mut self, stale: bool) {
        if self.wait == Wait::Acquiring {
            self.wait = Wait::None;
        }
        if stale && self.surface == Surface::Valid {
            self.surface = Surface::Reconfigure;
        }
    }

    /// 그리기 전에 이 표면에 할 일. 대기 시각이 오지 않았거나 새로 만들 간격이 남았으면
    /// [`Step::Wait`]다. 그때 온 다시 그리기 요청은 시도로 세지 않는다. 새로 만들 표면은 만들기
    /// 전까지 획득하지 않는다.
    pub fn step(&self, now: Instant) -> Step {
        let waiting = match self.wait {
            Wait::None => false,
            Wait::Failure(at) | Wait::Occlusion(Some(at)) => now < at,
            Wait::Occlusion(None) | Wait::Size | Wait::Acquiring => true,
        };
        if waiting {
            return Step::Wait;
        }
        match self.surface {
            Surface::Valid => Step::Acquire,
            Surface::Reconfigure => Step::Reconfigure,
            Surface::Recreate { not_before, .. } if not_before.is_none_or(|at| now >= at) => {
                Step::Recreate
            }
            Surface::Recreate { .. } => Step::Wait,
        }
    }

    /// 지금 그리기를 시도해도 되는가.
    pub fn ready(&self, now: Instant) -> bool {
        self.step(now) != Step::Wait
    }

    /// 구성 요청(크기 변경 등)에서 할 일. 대기와 관계없이 구성하지만, 새로 만들 표면은 간격이
    /// 지나야 만들고 그 전에는 옛 표면을 구성하지 않는다. 다른 스레드가 획득하는 동안에도 구성하지 않는다.
    pub fn configure_step(&self, now: Instant) -> Configure {
        if self.wait == Wait::Acquiring {
            return Configure::Hold;
        }
        match self.surface {
            Surface::Recreate { not_before, .. } if not_before.is_none_or(|at| now >= at) => {
                Configure::Recreate
            }
            Surface::Recreate { .. } => Configure::Hold,
            Surface::Valid | Surface::Reconfigure => Configure::Allowed,
        }
    }

    /// 표면이 지금 구성으로 맞지 않는다(다시 구성하거나 새로 만들어야 한다). 같은 크기의
    /// 구성 요청도 구성한다.
    pub fn needs_configure(&self) -> bool {
        self.surface != Surface::Valid
    }

    /// 표면을 새로 만들었다. 구성해야 쓸 수 있다.
    pub fn created(&mut self) {
        self.surface = Surface::Reconfigure;
    }

    /// 표면을 새로 만들지 못했다. 무효 상태를 두고 간격표만큼 다음 시도를 늦춘다. 연속 실패 1, 2, 4,
    /// 8, …번째에 `true`를 돌려준다.
    pub fn create_failed(&mut self, now: Instant) -> bool {
        let failures = match self.surface {
            Surface::Recreate { failures, .. } => failures.saturating_add(1),
            _ => 1,
        };
        self.surface = Surface::Recreate {
            failures,
            not_before: Some(now + delay_after(failures)),
        };
        failures.is_power_of_two()
    }

    /// GPU device를 잃어 표면과 device를 함께 새로 만들고 구성했다. 바로 획득할 수 있다. 실패 횟수는
    /// present가 지울 때까지 두어, 새 device도 곧 잃는 상태에서 시도 간격이 계속 늘게 한다.
    pub fn device_replaced(&mut self) {
        self.surface = Surface::Valid;
        self.wait = Wait::None;
        self.woken = None;
    }

    /// 표면을 구성했다. 새로 만들 표면은 만든 뒤에만 구성하므로 그대로 둔다.
    pub fn configured(&mut self) {
        if self.surface == Surface::Reconfigure {
            self.surface = Surface::Valid;
        }
    }

    /// 획득이 실패했다. 실패 대기를 두거나(가림은 가림 대기), 표면을 다시 구성·새로 만들 것으로
    /// 표시한다. 연속 실패 1, 2, 4, 8, …번째에 `true`를 돌려준다. 호출자는 그때만 기록한다.
    pub fn failed(&mut self, failure: Failure, now: Instant) -> bool {
        self.woken = None;
        if failure == Failure::Occluded {
            self.occlusions = self.occlusions.saturating_add(1);
            let at = (!self.hold_occlusion).then(|| now + delay_after(self.occlusions));
            self.wait = Wait::Occlusion(at);
            return false;
        }
        self.failures = self.failures.saturating_add(1);
        self.wait = Wait::Failure(now + delay_after(self.failures));
        if failure == Failure::Timeout {
            self.unsettled = SETTLED_PRESENTS;
        }
        match failure {
            Failure::Lost if !matches!(self.surface, Surface::Recreate { .. }) => {
                self.surface = Surface::Recreate {
                    failures: 0,
                    not_before: None,
                };
            }
            Failure::Outdated if self.surface == Surface::Valid => {
                self.surface = Surface::Reconfigure;
            }
            // 이미지를 돌려주지 않는 swapchain은 같은 것으로 다시 획득해도 회복하지 않는다.
            // 4번째에 처음 다시 구성하고, 그 뒤에는 16의 배수 번째마다 다시 구성한다.
            Failure::Timeout | Failure::Other
                if self.surface == Surface::Valid
                    && (self.failures == 4 || self.failures.is_multiple_of(16)) =>
            {
                self.surface = Surface::Reconfigure;
            }
            _ => {}
        }
        self.failures.is_power_of_two()
    }

    /// present에 성공했다. 실패 횟수와 모든 대기를 지운다.
    pub fn presented(&mut self) {
        let unsettled = self.unsettled.saturating_sub(1);
        *self = Self::new(self.hold_occlusion);
        self.unsettled = unsettled;
    }

    /// 창이 보인다는 사건(가림 해제, 포커스, 크기 변경, 사용자 입력)이 왔다. 지금의 대기가 가림
    /// 대기면 열고 `true`를 돌려준다. 실패 대기는 그 시각을 지킨다.
    pub fn visible(&mut self) -> bool {
        if !matches!(self.wait, Wait::Occlusion(_)) {
            return false;
        }
        self.wait = Wait::None;
        self.occlusions = 0;
        true
    }

    /// 창의 한 축이 0이라 다시 구성할 표면을 구성하지 못했다. 크기가 돌아올 때까지 시도하지
    /// 않고 시각으로 깨우지도 않는다. [`Self::sized`]가 연다.
    pub fn zero_sized(&mut self) {
        self.wait = Wait::Size;
    }

    /// 창 크기가 바뀌었다. 두 축이 모두 0이 아니고 지금의 대기가 크기 0 대기면 열고 `true`를
    /// 돌려준다.
    pub fn sized(&mut self, width: u32, height: u32) -> bool {
        if self.wait != Wait::Size || width == 0 || height == 0 {
            return false;
        }
        self.wait = Wait::None;
        true
    }

    /// 다음에 깨울 시각. 대기와 새로 만들 간격이 모두 지나는 시각이고, 이미 깨운 시각은 다시
    /// 돌려주지 않는다. 사건만 기다리는 대기(가림, 크기 0)와 기다릴 것이 없는 상태는 `None`이다.
    pub fn next_wake(&self) -> Option<Instant> {
        let wait = match self.wait {
            Wait::None => None,
            Wait::Failure(at) | Wait::Occlusion(Some(at)) => Some(at),
            Wait::Occlusion(None) | Wait::Size | Wait::Acquiring => return None,
        };
        let create = match self.surface {
            Surface::Recreate { not_before, .. } => not_before,
            _ => None,
        };
        let at = match (wait, create) {
            (Some(a), Some(b)) => a.max(b),
            (a, b) => a.or(b)?,
        };
        (self.woken != Some(at)).then_some(at)
    }

    /// 깨울 시각이 왔으면 한 번만 `true`다. 호출자는 그때 다시 그리기를 요청한다.
    pub fn take_wake(&mut self, now: Instant) -> bool {
        match self.next_wake() {
            Some(at) if at <= now => {
                self.woken = Some(at);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS16: Duration = Duration::from_millis(16);

    #[test]
    fn a_new_surface_is_acquired_at_once_and_needs_no_wake() {
        let now = Instant::now();
        let recovery = SurfaceRecovery::new(false);
        assert_eq!(recovery.step(now), Step::Acquire);
        assert_eq!(recovery.configure_step(now), Configure::Allowed);
        assert!(!recovery.needs_configure());
        assert_eq!(recovery.next_wake(), None);
    }

    /// 시간 초과가 난 표면은 present가 충분히 이어져야 창 스레드의 획득으로 돌아간다. 다시 막히면
    /// 처음부터 다시 센다.
    #[test]
    fn a_timed_out_surface_stays_off_the_window_thread_until_presents_settle() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        for other in [Failure::Outdated, Failure::Lost, Failure::Occluded] {
            recovery.failed(other, now);
            assert!(!recovery.may_block());
        }
        recovery.presented();
        recovery.failed(Failure::Timeout, now);
        for _ in 1..SETTLED_PRESENTS {
            recovery.presented();
            assert!(recovery.may_block());
        }
        recovery.failed(Failure::Timeout, now);
        for _ in 1..SETTLED_PRESENTS {
            recovery.presented();
            assert!(recovery.may_block());
        }
        recovery.presented();
        assert!(!recovery.may_block());
    }

    /// 다른 스레드가 획득하는 동안에는 획득도 구성도 하지 않고 시각으로 깨우지도 않는다. 창이
    /// 보인다는 사건이나 크기 변경도 이 대기를 열지 않는다.
    #[test]
    fn a_running_acquire_holds_everything_until_it_finishes() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        recovery.failed(Failure::Timeout, now);
        let at = recovery.next_wake().unwrap();
        assert!(recovery.take_wake(at));
        recovery.acquire_started();
        let later = at + Duration::from_secs(60);
        assert_eq!(recovery.step(later), Step::Wait);
        assert_eq!(recovery.configure_step(later), Configure::Hold);
        assert_eq!(recovery.next_wake(), None);
        assert!(!recovery.visible());
        assert!(!recovery.sized(10, 10));
        assert_eq!(recovery.step(later), Step::Wait);

        recovery.acquire_finished(false);
        assert_eq!(recovery.step(later), Step::Acquire);
        assert!(!recovery.needs_configure());

        // 실패한 결과는 이어지는 실패로 세고 다음 간격을 기다린다.
        recovery.acquire_started();
        recovery.acquire_finished(false);
        assert!(recovery.failed(Failure::Timeout, later));
        assert_eq!(recovery.next_wake(), Some(later + MS16 * 2));

        // 그동안 미룬 구성은 다음 시도 전에 한다.
        recovery.acquire_started();
        recovery.acquire_finished(true);
        assert_eq!(recovery.step(later), Step::Reconfigure);
    }

    #[test]
    fn a_failure_waits_a_growing_interval_and_reports_at_powers_of_two() {
        let mut now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        let mut reports = 0;
        for n in 1..=10000 {
            reports += u32::from(recovery.failed(Failure::Timeout, now));
            let at = recovery.next_wake().unwrap();
            assert!(at - now >= MS16 && at - now <= Duration::from_secs(1));
            if n == 2 {
                assert_eq!(at - now, MS16 * 2);
            }
            assert_eq!(recovery.step(at - Duration::from_nanos(1)), Step::Wait);
            assert_ne!(recovery.step(at), Step::Wait);
            now = at;
        }
        assert_eq!(reports, 14);
    }

    /// 대기 중에 온 다시 그리기 요청은 묻기만 하고 아무것도 바꾸지 않는다.
    #[test]
    fn an_early_request_neither_counts_nor_moves_the_deadline() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        recovery.failed(Failure::Timeout, now);
        let at = recovery.next_wake().unwrap();
        for early in [
            now,
            now + Duration::from_millis(5),
            at - Duration::from_nanos(1),
        ] {
            assert_eq!(recovery.step(early), Step::Wait);
            assert!(!recovery.ready(early));
            assert!(!recovery.take_wake(early));
        }
        assert_eq!(recovery.next_wake(), Some(at));
        // 다음 실패는 두 번째 실패다. 이른 요청은 세지 않았다.
        assert!(recovery.failed(Failure::Timeout, at));
        assert_eq!(recovery.next_wake(), Some(at + MS16 * 2));
    }

    /// 새 device로 옮긴 표면은 바로 획득한다. present 전에 또 잃으면 간격이 이어서 늘고, present가
    /// 지운다.
    #[test]
    fn a_replaced_device_is_acquired_at_once_and_keeps_the_growing_interval() {
        let mut now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        for n in 1..=3 {
            recovery.failed(Failure::Lost, now);
            let at = recovery.next_wake().unwrap();
            assert_eq!(at - now, delay_after(n));
            assert!(recovery.create_failed(at));
            assert_eq!(recovery.step(at), Step::Wait);
            recovery.device_replaced();
            assert_eq!(recovery.step(at), Step::Acquire);
            assert!(!recovery.needs_configure());
            assert_eq!(recovery.next_wake(), None);
            now = at;
        }
        recovery.presented();
        recovery.failed(Failure::Lost, now);
        assert_eq!(recovery.next_wake(), Some(now + MS16));
    }

    /// 깨울 시각은 그 시각에 한 번 깨운다. 그 뒤로 시도 결과가 없으면 다시 깨우지 않고, 새 대기는
    /// 새 시각으로 깨운다.
    #[test]
    fn a_reserved_wake_fires_once_at_its_time() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        recovery.failed(Failure::Other, now);
        let at = recovery.next_wake().unwrap();
        assert!(!recovery.take_wake(at - Duration::from_nanos(1)));
        assert!(recovery.take_wake(at));
        assert_eq!(recovery.next_wake(), None);
        assert!(!recovery.take_wake(at + Duration::from_secs(5)));
        assert_eq!(recovery.step(at), Step::Acquire);
        recovery.failed(Failure::Other, at);
        assert_eq!(recovery.next_wake(), Some(at + MS16 * 2));
    }

    /// 잃은 표면은 새로 만들기 전에는 획득하지 않는다. 만든 뒤 구성해야 획득한다.
    #[test]
    fn a_lost_surface_is_recreated_before_any_acquire() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        recovery.failed(Failure::Lost, now);
        assert!(recovery.needs_configure());
        assert_eq!(recovery.step(now), Step::Wait);
        let at = now + MS16;
        assert_eq!(recovery.step(at), Step::Recreate);
        assert_eq!(recovery.configure_step(now), Configure::Recreate);
        recovery.created();
        assert_eq!(recovery.step(at), Step::Reconfigure);
        recovery.configured();
        assert_eq!(recovery.step(at), Step::Acquire);
        assert!(!recovery.needs_configure());
    }

    /// 새로 만들지 못하면 무효 상태를 두고 간격 뒤에 다시 만든다. 그 전의 구성 요청과 획득은
    /// 옛 표면을 건드리지 않고, 깨울 시각은 그 간격의 끝이다.
    #[test]
    fn a_failed_recreation_keeps_the_surface_invalid_until_its_next_try() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        recovery.failed(Failure::Lost, now);
        let due = now + MS16;
        assert!(recovery.take_wake(due));
        recovery.create_failed(due);
        assert!(recovery.needs_configure());
        assert_eq!(recovery.step(due), Step::Wait);
        assert_eq!(recovery.configure_step(due), Configure::Hold);
        assert_eq!(recovery.next_wake(), Some(due + MS16));
        assert_eq!(recovery.step(due + MS16), Step::Recreate);
        assert_eq!(recovery.configure_step(due + MS16), Configure::Recreate);
        recovery.create_failed(due + MS16);
        assert_eq!(recovery.next_wake(), Some(due + MS16 * 3));
        // 다음 획득 실패의 대기가 더 길면 깨울 시각은 그 끝이다.
        recovery.failed(Failure::Lost, due + MS16 * 2);
        assert_eq!(recovery.next_wake(), Some(due + MS16 * 4));
        recovery.created();
        recovery.configured();
        assert_eq!(recovery.configure_step(due), Configure::Allowed);
    }

    #[test]
    fn an_outdated_surface_is_reconfigured_once() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        recovery.failed(Failure::Outdated, now);
        assert_eq!(recovery.configure_step(now), Configure::Allowed);
        assert!(recovery.needs_configure());
        assert_eq!(recovery.step(now + MS16), Step::Reconfigure);
        recovery.configured();
        assert_eq!(recovery.step(now + MS16), Step::Acquire);
        // 새로 만들 표면은 Outdated로 다시 구성할 표면이 되지 않는다.
        recovery.failed(Failure::Lost, now);
        recovery.failed(Failure::Outdated, now);
        assert_eq!(recovery.step(now + Duration::from_secs(1)), Step::Recreate);
    }

    #[test]
    fn repeated_timeouts_reconfigure_at_the_fourth_and_every_sixteenth() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        let later = now + Duration::from_secs(2);
        let mut rebuilt = Vec::new();
        for n in 1..=50 {
            recovery.failed(Failure::Timeout, now);
            if recovery.step(later) == Step::Reconfigure {
                rebuilt.push(n);
                recovery.configured();
            }
        }
        assert_eq!(rebuilt, [4, 16, 32, 48]);
    }

    /// 가림 해제 사건을 받는 창은 가려진 동안 시각으로 깨우지 않는다. 보인다는 사건이 연다.
    #[test]
    fn a_held_occlusion_waits_for_an_event_alone() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(true);
        assert!(!recovery.failed(Failure::Occluded, now));
        assert_eq!(recovery.next_wake(), None);
        assert_eq!(recovery.step(now + Duration::from_secs(3600)), Step::Wait);
        assert!(recovery.visible());
        assert_eq!(recovery.step(now), Step::Acquire);
        assert!(!recovery.visible());
    }

    /// 가림 해제 사건이 오지 않는 창은 실패와 같은 간격표로 깨우되 실패로 세지 않는다.
    #[test]
    fn a_timed_occlusion_wakes_without_counting_a_failure() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(false);
        let mut waits = Vec::new();
        for _ in 0..8 {
            recovery.failed(Failure::Occluded, now);
            waits.push(recovery.next_wake().unwrap() - now);
        }
        assert_eq!(waits[0], MS16);
        assert_eq!(waits[7], Duration::from_secs(1));
        assert_eq!(recovery.step(now + Duration::from_secs(10)), Step::Acquire);
        // 가린 뒤의 첫 실패도 첫 번째 실패로 보고된다.
        assert!(recovery.failed(Failure::Timeout, now));
        assert_eq!(recovery.next_wake(), Some(now + MS16));
    }

    /// 보인다는 사건은 가림 대기만 연다. 실패 대기는 그 시각을 지킨다.
    #[test]
    fn becoming_visible_opens_only_an_occlusion_wait() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(true);
        recovery.failed(Failure::Timeout, now);
        assert!(!recovery.visible());
        assert_eq!(recovery.step(now), Step::Wait);
        assert_eq!(recovery.next_wake(), Some(now + MS16));
        // 실패 뒤 재시도가 가려지면 그 뒤의 대기는 가림 대기다.
        recovery.failed(Failure::Occluded, now + MS16);
        assert!(recovery.visible());
        assert_eq!(recovery.step(now + MS16), Step::Acquire);
    }

    /// present 성공은 앞선 실패 횟수와 모든 대기를 지운다. 실패 → 가림 → 보임 → 성공 뒤의 실패는
    /// 첫 번째 실패다.
    #[test]
    fn a_present_clears_failures_and_every_wait() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(true);
        recovery.failed(Failure::Timeout, now);
        recovery.failed(Failure::Occluded, now + MS16);
        recovery.visible();
        recovery.presented();
        assert_eq!(recovery.next_wake(), None);
        assert!(recovery.failed(Failure::Timeout, now + MS16));
        assert_eq!(recovery.next_wake(), Some(now + MS16 * 2));
        // 새로 만들 표면과 그 실패 간격도 지운다.
        recovery.failed(Failure::Lost, now);
        recovery.create_failed(now);
        recovery.presented();
        assert_eq!(recovery.step(now), Step::Acquire);
        // 가림 해제 사건을 받는 창이라는 성질은 남는다.
        recovery.failed(Failure::Occluded, now);
        assert_eq!(recovery.next_wake(), None);
    }

    /// 크기가 0인 창의 표면은 복구 시각이 지나도 시도하지 않고 깨우지도 않는다. 보인다는 사건과
    /// 크기 0 통지는 열지 않고, 0이 아닌 크기만 연다.
    #[test]
    fn a_zero_sized_window_waits_for_a_size_alone() {
        let now = Instant::now();
        let mut recovery = SurfaceRecovery::new(true);
        recovery.failed(Failure::Lost, now);
        let due = recovery.next_wake().unwrap();
        assert!(recovery.take_wake(due));
        assert_eq!(recovery.step(due), Step::Recreate);
        recovery.created();
        // 구성하려던 창의 한 축이 0이다.
        recovery.zero_sized();
        let later = due + Duration::from_secs(10);
        assert_eq!(recovery.step(later), Step::Wait);
        assert_eq!(recovery.next_wake(), None);
        assert!(!recovery.take_wake(later));
        assert!(!recovery.visible());
        assert!(!recovery.sized(0, 600));
        assert!(!recovery.sized(800, 0));
        assert_eq!(recovery.step(later), Step::Wait);
        assert!(recovery.sized(800, 600));
        assert_eq!(recovery.step(later), Step::Reconfigure);
        // 대기가 없으면 크기 통지는 아무것도 열지 않는다.
        assert!(!recovery.sized(800, 600));
    }
}
