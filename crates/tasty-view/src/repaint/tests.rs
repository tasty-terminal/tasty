use super::*;

/// 상한값은 모니터 주사율을 따라간다 — 50Hz(xrdp 가상 디스플레이)든 144Hz 든.
#[test]
fn min_interval_tracks_reported_refresh_rate() {
    assert_eq!(
        min_interval_from_millihertz(Some(50_000)),
        Duration::from_millis(20)
    );
    assert_eq!(
        min_interval_from_millihertz(Some(144_000)),
        Duration::from_nanos(6_944_444)
    );
}

/// 주사율을 알 수 없으면 60Hz를 쓴다.
#[test]
fn min_interval_falls_back_to_60hz() {
    assert_eq!(
        min_interval_from_millihertz(None),
        min_interval_from_millihertz(Some(FALLBACK_REFRESH_HZ * 1000))
    );
    assert_eq!(
        min_interval_from_millihertz(None),
        Duration::from_nanos(16_666_666)
    );
}

/// 비정상 보고값은 clamp 한다 — 0 은 폴백으로, 극단값은 범위 안으로.
#[test]
fn min_interval_clamps_absurd_rates() {
    assert_eq!(
        min_interval_from_millihertz(Some(0)),
        min_interval_from_millihertz(None)
    );
    assert_eq!(
        min_interval_from_millihertz(Some(1)),
        min_interval_from_millihertz(Some(MIN_REFRESH_HZ * 1000))
    );
    assert_eq!(
        min_interval_from_millihertz(Some(10_000_000)),
        min_interval_from_millihertz(Some(MAX_REFRESH_HZ * 1000))
    );
}

/// 무제한 입력도 모니터 간격 안의 요청은 묶고, 간격이 지나면 바로 통과한다.
#[test]
fn unlimited_input_requests_coalesce_to_the_monitor_interval() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    let t0 = Instant::now();
    gate.note_present(t0);
    for i in 1..10 {
        assert!(!gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(i)));
    }
    assert_eq!(
        gate.deferred_deadline(),
        Some(t0 + Duration::from_millis(20))
    );
    assert!(gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(20)));
    assert_eq!(gate.deferred_deadline(), None);
}

/// 출력발 요청은 상한 창 안에서 묶이고, 만기 시각이 예약된다.
#[test]
fn output_requests_coalesce_within_the_window() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    let t0 = Instant::now();
    gate.note_present(t0);

    // 최소 간격이 지나기 전 요청은 하나의 예정 시각으로 합친다.
    for i in 1..=5 {
        assert!(!gate.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(i)));
    }
    assert_eq!(
        gate.deferred_deadline(),
        Some(t0 + Duration::from_millis(20))
    );

    // 예정 시각 전에는 처리하지 않는다.
    assert!(!gate.take_due(t0 + Duration::from_millis(19)));
    // 예정 시각 뒤 한 번 처리하고 비운다.
    assert!(gate.take_due(t0 + Duration::from_millis(20)));
    assert!(!gate.take_due(t0 + Duration::from_millis(21)));
    assert_eq!(gate.deferred_deadline(), None);
}

/// 창이 이미 열려 있으면 출력발 요청도 즉시 통과한다(상시 20ms 지연이 아니다).
#[test]
fn output_request_passes_once_the_window_reopens() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(gate.admit_at(
        RepaintSource::TerminalOutput,
        t0 + Duration::from_millis(20)
    ));
}

/// 즉시 통과한 요청은 미뤄뒀던 요청까지 덮는다 — 같은 프레임이 둘 다 반영한다.
#[test]
fn immediate_pass_absorbs_a_pending_deferral() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(!gate.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(1)));
    assert!(gate.deferred_deadline().is_some());
    assert!(gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(20)));
    assert_eq!(gate.deferred_deadline(), None);
}

/// present 는 미뤄둔 요청을 소진한다 — 이미 그린 화면을 위해 한 프레임 더 깨우지 않는다.
#[test]
fn present_consumes_the_deferral() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(!gate.admit_at(RepaintSource::EguiAnimation, t0 + Duration::from_millis(1)));
    gate.note_present(t0 + Duration::from_millis(2));
    assert_eq!(gate.deferred_deadline(), None);
}

/// 보조 창처럼 그리기 시작과 present를 나눠 부르면 present하지 못한 시도는 누계에 들어가지 않고
/// 대기 중인 유발원은 다음 present에 귀속된다.
#[test]
fn frame_start_without_present_keeps_totals_and_pending_sources() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    let t0 = Instant::now();
    assert!(gate.admit_at(RepaintSource::Interactive, t0));
    gate.note_frame_start(t0);
    let failed = gate.totals();
    assert_eq!(failed.presents, 0);
    assert_eq!(failed.unattributed, 0);
    assert_eq!(failed.frames, [0; SOURCES]);
    assert_eq!(failed.requests[0], 1);

    gate.note_frame_start(t0 + Duration::from_millis(30));
    gate.note_presented(t0 + Duration::from_millis(31));
    let presented = gate.totals();
    assert_eq!(presented.presents, 1);
    assert_eq!(presented.unattributed, 0);
    assert_eq!(presented.frames, [1, 0, 0, 0, 0]);
}

/// 상한으로 미룬 요청과 동기화 보류로 멈춘 출력은 그 뒤 실제 present에 귀속된다.
#[test]
fn deferred_and_held_requests_are_attributed_at_present() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(!gate.admit_at(RepaintSource::EguiAnimation, t0 + Duration::from_millis(1)));
    gate.note_held(RepaintSource::InputEcho);
    assert_eq!(gate.totals().frames, [0; SOURCES]);
    gate.note_present(t0 + Duration::from_millis(25));
    let t = gate.totals();
    assert_eq!(t.presents, 2);
    assert_eq!(t.unattributed, 1);
    assert_eq!(t.frames, [0, 0, 1, 1, 0]);
}

/// 아직 한 번도 그리지 않은 창은 첫 프레임을 막지 않는다.
#[test]
fn first_frame_is_never_deferred() {
    let mut gate = RepaintGate::with_min_interval(Duration::from_millis(20));
    assert!(gate.admit_at(RepaintSource::TerminalOutput, Instant::now()));
}

const MONITOR_60: Duration = Duration::from_nanos(16_666_666);
const OUT_30: Duration = Duration::from_nanos(33_333_333);

/// 기본값(출력 30fps·입력 60fps)으로 60Hz 모니터에 있는 창.
fn default_caps_gate() -> RepaintGate {
    RepaintGate::with_caps(
        MONITOR_60,
        RedrawCaps {
            output: Some(30),
            input: Some(60),
        },
    )
}

/// 출력 기인 프레임 사이는 출력 상한 간격 이상이다.
#[test]
fn output_frames_are_spaced_by_the_output_cap() {
    let mut gate = default_caps_gate();
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(!gate.admit_at(
        RepaintSource::TerminalOutput,
        t0 + Duration::from_millis(17)
    ));
    assert_eq!(gate.deferred_deadline(), Some(t0 + OUT_30));
    assert!(gate.admit_at(RepaintSource::TerminalOutput, t0 + OUT_30));
}

/// 쉬던 창의 첫 입력은 기다리지 않는다. 직전 프레임에 가까운 입력만 입력 상한으로 미룬다.
#[test]
fn first_input_after_idle_draws_at_once_and_close_input_waits_for_the_input_cap() {
    let mut fresh = default_caps_gate();
    assert!(fresh.admit_at(RepaintSource::Interactive, Instant::now()));

    let mut gate = default_caps_gate();
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(200)));
    gate.note_present(t0 + Duration::from_millis(200));
    let t1 = t0 + Duration::from_millis(205);
    assert!(!gate.admit_at(RepaintSource::Interactive, t1));
    assert_eq!(
        gate.deferred_deadline(),
        Some(t0 + Duration::from_millis(200) + MONITOR_60)
    );
}

/// 출력과 입력이 함께 기다리는 프레임은 입력 상한 시각에 그린다.
#[test]
fn a_frame_with_input_and_output_follows_the_input_cap() {
    let mut gate = default_caps_gate();
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(!gate.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(1)));
    assert_eq!(gate.deferred_deadline(), Some(t0 + OUT_30));
    assert!(!gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(2)));
    assert_eq!(gate.deferred_deadline(), Some(t0 + MONITOR_60));
    // 입력이 기다리는 동안 들어온 출력도 그 프레임에 실린다.
    assert!(!gate.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(3)));
    assert_eq!(gate.deferred_deadline(), Some(t0 + MONITOR_60));

    // 입력 상한이 출력 상한보다 느려도 섞인 프레임은 입력 상한을 따른다.
    let mut slow_input = RepaintGate::with_caps(
        MONITOR_60,
        RedrawCaps {
            output: Some(60),
            input: Some(15),
        },
    );
    slow_input.note_present(t0);
    assert!(!slow_input.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(1)));
    assert_eq!(slow_input.deferred_deadline(), Some(t0 + MONITOR_60));
    assert!(!slow_input.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(2)));
    assert_eq!(
        slow_input.deferred_deadline(),
        Some(t0 + Duration::from_nanos(66_666_666))
    );
}

/// 입력 에코로 분류된 출력은 입력 상한, 에코 구간 밖 출력은 출력 상한을 따른다.
#[test]
fn input_echo_follows_the_input_cap_and_other_output_the_output_cap() {
    let t0 = Instant::now();
    let mut echo = default_caps_gate();
    echo.note_present(t0);
    assert!(!echo.admit_at(RepaintSource::InputEcho, t0 + Duration::from_millis(3)));
    assert_eq!(echo.deferred_deadline(), Some(t0 + MONITOR_60));

    let mut output = default_caps_gate();
    output.note_present(t0);
    assert!(!output.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(3)));
    assert_eq!(output.deferred_deadline(), Some(t0 + OUT_30));
}

/// 무제한: 입력과 출력 모두 모니터 간격까지다. 쉬던 창의 첫 요청은 바로 그린다.
#[test]
fn unlimited_caps_keep_the_monitor_rate_for_input_and_output() {
    let mut gate = RepaintGate::with_caps(MONITOR_60, RedrawCaps::UNLIMITED);
    let t0 = Instant::now();
    assert!(gate.admit_at(RepaintSource::Interactive, t0));
    gate.note_present(t0);
    assert!(!gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(1)));
    assert_eq!(gate.deferred_deadline(), Some(t0 + MONITOR_60));
    assert!(!gate.admit_at(RepaintSource::InputEcho, t0 + Duration::from_millis(2)));
    assert_eq!(gate.deferred_deadline(), Some(t0 + MONITOR_60));
    gate.note_present(t0 + MONITOR_60);
    let t1 = t0 + MONITOR_60;
    assert!(!gate.admit_at(RepaintSource::TerminalOutput, t1 + Duration::from_millis(2)));
    assert_eq!(gate.deferred_deadline(), Some(t1 + MONITOR_60));
}

/// 출력 요청이 승인돼 redraw가 이미 발행된 뒤 입력이 와서 입력 상한 시각으로 미뤄지면,
/// 그 redraw를 처리할 때 그리지 않고 미룬 시각을 기다린다(섞인 프레임은 입력 상한).
#[test]
fn an_issued_redraw_waits_when_input_joins_before_it_is_drawn() {
    let mut gate = RepaintGate::with_caps(
        MONITOR_60,
        RedrawCaps {
            output: Some(60),
            input: Some(15),
        },
    );
    let t0 = Instant::now();
    gate.note_present(t0);
    let input_at = t0 + Duration::from_nanos(66_666_666);
    assert!(gate.admit_at(
        RepaintSource::TerminalOutput,
        t0 + Duration::from_millis(20)
    ));
    assert!(!gate.holds_mixed_frame(t0 + Duration::from_millis(20)));
    assert!(!gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(21)));
    assert_eq!(gate.deferred_deadline(), Some(input_at));
    // 발행된 redraw가 t=22ms에 처리돼도 그리지 않는다.
    assert!(gate.holds_mixed_frame(t0 + Duration::from_millis(22)));
    // 미룬 시각에 깨워 그린다.
    assert!(!gate.holds_mixed_frame(input_at));
    assert!(gate.take_due(input_at));
    assert!(!gate.holds_mixed_frame(input_at));
    gate.note_present(input_at);
    assert!(!gate.holds_mixed_frame(input_at));
}

/// 입력이 섞이지 않은 미룬 요청은 이미 발행된 redraw를 막지 않는다.
#[test]
fn an_output_only_deferral_does_not_hold_an_issued_redraw() {
    let mut gate = default_caps_gate();
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(gate.admit_at(RepaintSource::EguiAnimation, t0 + Duration::from_millis(20)));
    assert!(!gate.admit_at(
        RepaintSource::TerminalOutput,
        t0 + Duration::from_millis(21)
    ));
    assert_eq!(gate.deferred_deadline(), Some(t0 + OUT_30));
    assert!(!gate.holds_mixed_frame(t0 + Duration::from_millis(22)));
}

/// 재시도 대기 중에는 섞인 프레임 판정을 하지 않는다(재시도 시각 계약이 먼저다).
#[test]
fn a_retry_wait_is_not_judged_as_a_mixed_frame() {
    let mut gate = default_caps_gate();
    let t0 = Instant::now();
    gate.note_present(t0);
    gate.surface_failed(t0 + Duration::from_millis(1));
    let due = gate.deferred_deadline().unwrap();
    assert!(!gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(2)));
    // 만기 전 입력은 예약된 재시도 시각을 바꾸지 않는다.
    assert_eq!(gate.deferred_deadline(), Some(due));
    assert!(!gate.holds_mixed_frame(t0 + Duration::from_millis(2)));
}

/// 만기된 재시도도 성공 전까지는 재시도 상태다. 입력이 합류해도 정상 상한과
/// 섞인 프레임 보류를 받지 않고 바로 그린다(60Hz, 출력 60·입력 15).
#[test]
fn an_expired_retry_draws_at_once_when_input_joins_before_it() {
    let mut gate = RepaintGate::with_caps(
        MONITOR_60,
        RedrawCaps {
            output: Some(60),
            input: Some(15),
        },
    );
    let t0 = Instant::now();
    gate.note_present(t0);
    let failed_at = t0 + Duration::from_millis(20);
    gate.surface_failed(failed_at);
    let due = gate.deferred_deadline().unwrap();
    assert_eq!(due, failed_at + Duration::from_millis(16));
    // 만기에 깨워 redraw를 발행한다.
    assert!(gate.take_due(due));
    // 처리 전에 입력이 온다: 재시도 상태라 바로 승인하고 입력 상한 예약을 만들지 않는다.
    let input_at = due + Duration::from_millis(1);
    assert!(gate.admit_at(RepaintSource::Interactive, input_at));
    assert_eq!(gate.deferred_deadline(), None);
    // 발행된 재시도 redraw는 보류되지 않는다.
    let redraw_at = due + Duration::from_millis(2);
    assert!(gate.surface_ready(redraw_at));
    assert!(!gate.holds_mixed_frame(redraw_at));
    // 성공하면 정상 상한이 다시 적용된다.
    gate.note_present(redraw_at);
    assert!(!gate.admit_at(
        RepaintSource::Interactive,
        redraw_at + Duration::from_millis(1)
    ));
    assert_eq!(
        gate.deferred_deadline(),
        Some(redraw_at + Duration::from_nanos(66_666_666))
    );
}

/// DEC 2026 블록 안의 입력 에코 출력은 유발원과 관계없이 보류되고, 블록이 끝난 출력은
/// 입력 에코로서 입력 상한을 따른다(`ViewBase::mark_surface_output`과 같은 순서).
#[test]
fn input_echo_inside_a_sync_block_is_held_then_follows_the_input_cap() {
    use crate::sync_hold::SyncHold;
    let mut gate = RepaintGate::with_caps(
        MONITOR_60,
        RedrawCaps {
            output: Some(60),
            input: Some(15),
        },
    );
    let mut hold = SyncHold::default();
    let t0 = Instant::now();
    gate.note_present(t0);
    // 블록 안의 에코: 보류되어 게이트에 요청하지 않는다.
    assert!(hold.hold_output(7, true, t0 + Duration::from_millis(5)));
    assert_eq!(gate.deferred_deadline(), None);
    // 블록을 끝낸 에코 출력: 보류가 풀리고 입력 상한으로 미뤄진다.
    let end = t0 + Duration::from_millis(20);
    assert!(!hold.hold_output(7, false, end));
    assert!(!gate.admit_at(RepaintSource::InputEcho, end));
    hold.note_deferred(Some(7));
    let input_at = t0 + Duration::from_nanos(66_666_666);
    assert_eq!(gate.deferred_deadline(), Some(input_at));
    assert!(gate.holds_mixed_frame(end + Duration::from_millis(1)));
    // 입력 상한 시각에 깨우면 보류 중인 surface가 없으므로 그린다.
    assert!(gate.take_due(input_at));
    assert!(hold.admit_due());
}

/// 취소하면 재시도 상태가 끝나고 정상 상한으로 돌아간다.
#[test]
fn a_cancelled_retry_returns_to_the_normal_caps() {
    let mut gate = default_caps_gate();
    let t0 = Instant::now();
    gate.note_present(t0);
    gate.surface_failed(t0 + Duration::from_millis(1));
    gate.cancel_surface_retry();
    assert!(!gate.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(2)));
    assert_eq!(gate.deferred_deadline(), Some(t0 + OUT_30));
}

/// 보이는 surface 중 하나라도 입력 에코면 그 창의 출력 요청은 입력 에코다.
#[test]
fn output_source_is_input_echo_when_any_visible_output_is_echo() {
    assert_eq!(
        RepaintSource::for_output([false, true]),
        RepaintSource::InputEcho
    );
    assert_eq!(
        RepaintSource::for_output([false, false]),
        RepaintSource::TerminalOutput
    );
    assert_eq!(
        RepaintSource::for_output(std::iter::empty()),
        RepaintSource::TerminalOutput
    );
}

/// 적용값은 min(설정값, 창이 있는 모니터 주사율)이다.
#[test]
fn caps_faster_than_the_monitor_are_clamped_to_it() {
    let monitor_30 = min_interval_from_millihertz(Some(30_000));
    let mut gate = RepaintGate::with_caps(
        monitor_30,
        RedrawCaps {
            output: Some(240),
            input: Some(120),
        },
    );
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(!gate.admit_at(RepaintSource::Interactive, t0 + Duration::from_millis(10)));
    assert_eq!(gate.deferred_deadline(), Some(t0 + monitor_30));
    gate.note_present(t0 + monitor_30);
    let t1 = t0 + monitor_30;
    assert!(!gate.admit_at(
        RepaintSource::TerminalOutput,
        t1 + Duration::from_millis(10)
    ));
    assert_eq!(gate.deferred_deadline(), Some(t1 + monitor_30));
}

/// 출력이 멈춰도 미룬 출력은 출력 상한 간격 안에 만기돼 다시 그려진다.
#[test]
fn a_deferred_output_frame_comes_due_without_further_events() {
    let mut gate = default_caps_gate();
    let t0 = Instant::now();
    gate.note_present(t0);
    assert!(!gate.admit_at(RepaintSource::TerminalOutput, t0 + Duration::from_millis(1)));
    assert!(!gate.take_due(t0 + Duration::from_millis(30)));
    assert!(gate.take_due(t0 + OUT_30));
    assert_eq!(gate.deferred_deadline(), None);

    // 입력이 섞여 미룬 프레임도 같다.
    gate.note_present(t0 + OUT_30);
    let t1 = t0 + OUT_30;
    assert!(!gate.admit_at(RepaintSource::Interactive, t1 + Duration::from_millis(1)));
    assert!(gate.take_due(t1 + MONITOR_60));
    gate.note_present(t1 + MONITOR_60);
    assert!(!gate.input_pending);
}

/// 재시도 계약만 보는 시험의 창. 상한은 무제한(모니터 간격)으로 둔다.
fn retry_gate() -> RepaintGate {
    RepaintGate::with_caps(min_interval_from_millihertz(None), RedrawCaps::UNLIMITED)
}

#[test]
fn surface_timeout_reserves_wakeup_and_blocks_input_and_stale_redraw() {
    let now = Instant::now();
    let mut gate = retry_gate();
    assert!(gate.surface_failed(now));
    let due = gate.deferred_deadline().unwrap();
    assert!(due > now);
    assert!(!gate.surface_ready(now));
    for source in [
        RepaintSource::Interactive,
        RepaintSource::TerminalOutput,
        RepaintSource::EguiAnimation,
        RepaintSource::AttachMirror,
    ] {
        assert!(!gate.admit_at(source, now));
        assert_eq!(gate.deferred_deadline(), Some(due));
    }
    assert!(!gate.take_due(now));
    assert!(gate.take_due(due));
    assert!(gate.surface_ready(due));
    assert!(!gate.take_due(due));
    gate.note_present(due);
    assert_eq!(gate.deferred_deadline(), None);
    assert!(gate.admit_at(
        RepaintSource::Interactive,
        due + min_interval_from_millihertz(None)
    ));
}

#[test]
fn repeated_surface_errors_back_off_until_actual_present() {
    let now = Instant::now();
    let mut gate = retry_gate();
    gate.surface_failed(now);
    let due = gate.deferred_deadline().unwrap();
    assert!(gate.take_due(due));
    gate.surface_failed(due);
    let next = gate.deferred_deadline().unwrap();
    assert_eq!(next - due, Duration::from_millis(32));
    gate.note_present(next);
    gate.surface_failed(next);
    assert_eq!(
        gate.deferred_deadline().unwrap() - next,
        Duration::from_millis(16)
    );
}

#[test]
fn fatal_error_cancels_retry_without_recording_a_present() {
    let now = Instant::now();
    let mut gate = retry_gate();
    gate.surface_failed(now);
    gate.cancel_surface_retry();
    assert_eq!(gate.deferred_deadline(), None);
    assert_eq!(gate.last_present, None);
    assert_eq!(gate.stats.presents, 0);
    assert!(!gate.take_due(now + Duration::from_secs(2)));
}
