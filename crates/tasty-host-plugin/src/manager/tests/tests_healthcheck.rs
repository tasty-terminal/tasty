//! 메인 루프가 멈춰 ping을 보내지 못한 시간을 무응답으로 세지 않는지 확인한다.
//! 정지는 pump에 넘기는 now를 건너뛰어 만들고, 수신 시각도 같은 기준 시각에서 계산한다.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tasty_terminal::waker_factory::NoopWakerFactory;
use tasty_timer::Precision;

use super::{PING_INTERVAL, PluginManager, PluginTick};
use crate::process::PluginProcess;

const ID: &str = "com.example.healthy";
const S: fn(u64) -> Duration = Duration::from_secs;

/// Ping 격자를 `base`에 맞춘 매니저와 프로세스 하나.
fn mgr_at(base: Instant) -> PluginManager {
    let mut m = PluginManager::new(Arc::new(NoopWakerFactory));
    m.timers
        .every(PluginTick::Ping, PING_INTERVAL, Precision::Strict, base);
    m.processes
        .insert(ID.into(), PluginProcess::stub_for_test(ID));
    m
}

/// 플러그인이 `at`에 응답한 것처럼 마지막 수신 시각을 둔다.
fn answered_at(m: &PluginManager, at: Instant) {
    m.processes[ID].set_pong_for_test(at);
}

fn alive(m: &PluginManager) -> bool {
    m.processes.contains_key(ID)
}

#[test]
fn the_first_ping_tick_after_a_stall_does_not_restart() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.pump(base + S(15));
    answered_at(&m, base + S(16));

    // 210초 동안 pump를 부르지 않았다.
    m.pump(base + S(15 + 210));
    assert!(
        alive(&m),
        "정지 뒤 첫 Ping tick에서 정상 플러그인을 재시작했다"
    );
    assert_eq!(m.retiring_count(), 0);

    // 복구 뒤 응답하면 이후 tick에서도 재시작하지 않는다.
    answered_at(&m, base + S(226));
    for t in [240, 255, 270, 285, 300] {
        m.pump(base + S(t));
        answered_at(&m, base + S(t + 1));
        assert!(alive(&m), "복구 뒤 응답하는 플러그인을 {t}초에 재시작했다");
    }
}

#[test]
fn a_real_hang_after_a_stall_restarts_sixty_seconds_after_the_resume_ping() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.pump(base + S(15));
    answered_at(&m, base + S(16));

    m.pump(base + S(225)); // 복구 ping. 답하지 않는다.
    for t in [240, 255, 270] {
        m.pump(base + S(t));
        assert!(alive(&m), "복구 ping 뒤 {}초에 재시작했다", t - 225);
    }
    m.pump(base + S(285));
    assert!(!alive(&m), "복구 ping 뒤 60초가 지났는데 재시작하지 않았다");
}

#[test]
fn a_hang_without_a_stall_is_caught_within_seventy_five_seconds() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.pump(base + S(15));
    answered_at(&m, base + S(16)); // 이 뒤로 응답이 멈춘다.

    for t in [30, 45, 60, 75] {
        m.pump(base + S(t));
        assert!(
            alive(&m),
            "첫 미응답 ping(30초) 뒤 {}초에 재시작했다",
            t - 30
        );
    }
    m.pump(base + S(90));
    assert!(
        !alive(&m),
        "응답이 멈춘 뒤 74초가 지났는데 재시작하지 않았다(상한 75초)"
    );
}

#[test]
fn a_new_process_is_not_judged_before_its_first_ping() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    answered_at(&m, base - S(100));
    m.restart_unresponsive_plugins(base + S(14));
    assert!(alive(&m), "첫 ping 전의 프로세스를 무응답으로 판정했다");
}

/// 루프가 격자보다 늦게 깨어나고 그 흔들림이 tick마다 달라도 검출이 한 tick 밀리지 않는다.
#[test]
fn wake_jitter_does_not_push_the_restart_a_tick_later() {
    let base = Instant::now();
    let ms = Duration::from_millis;
    let mut m = mgr_at(base);
    m.pump(base + S(15) + ms(40));
    answered_at(&m, base + S(16));

    // 첫 미응답 ping은 늦게, 판정 tick은 덜 늦게 깨어난다.
    for (t, j) in [(30, 50), (45, 5), (60, 30), (75, 1)] {
        m.pump(base + S(t) + ms(j));
        assert!(
            alive(&m),
            "첫 미응답 ping(30초) 뒤 {}초에 재시작했다",
            t - 30
        );
    }
    m.pump(base + S(90) + ms(10));
    assert!(
        !alive(&m),
        "깨어난 시각의 흔들림 때문에 60초 판정이 한 tick 밀렸다"
    );
}

/// 정지 전에 보낸 ping에 답하지 않은 채 정지해도(호스트 응답을 기다리던 plugin) 복구 첫 판정에서
/// 재시작하지 않고, 기한을 복구 시각부터 다시 센다. 그 뒤에도 답하지 않으면 60초 뒤 재시작한다.
#[test]
fn an_unanswered_ping_before_a_stall_restarts_its_deadline_at_the_resume() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.pump(base + S(15));
    answered_at(&m, base + S(16));
    m.pump(base + S(30)); // 답하지 않은 채 정지한다.
    assert!(alive(&m));

    m.pump(base + S(225));
    assert!(
        alive(&m),
        "정지 전 미응답 ping을 정지 시간까지 세어 복구 첫 판정에서 재시작했다"
    );
    for t in [240, 255, 270] {
        m.pump(base + S(t));
        assert!(alive(&m), "복구 뒤 {}초에 재시작했다", t - 225);
    }
    m.pump(base + S(285));
    assert!(
        !alive(&m),
        "복구 뒤에도 60초 동안 답하지 않았는데 재시작하지 않았다"
    );
}

/// 정지가 풀린 pump에서는 어떤 plugin도 재시작하지 않는다. 모두가 정지 전 ping에 답하지 못했어도 같다.
#[test]
fn a_stall_restarts_no_plugin_at_the_resume() {
    const OTHER: &str = "com.example.other";
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.processes
        .insert(OTHER.into(), PluginProcess::stub_for_test(OTHER));
    m.pump(base + S(15));
    for id in [ID, OTHER] {
        m.processes[id].set_pong_for_test(base + S(16));
    }
    m.pump(base + S(30)); // 둘 다 답하지 않은 채 73초 정지한다.
    m.pump(base + S(30 + 73));
    assert!(
        m.processes.contains_key(ID) && m.processes.contains_key(OTHER),
        "정지 때문에 plugin을 재시작했다"
    );
    assert_eq!(m.retiring_count(), 0);
}

/// 정지가 풀린 판정은 namespace 연속 만료로도 재시작하지 않는다. 만료 기록은 남아 다음 판정에서 센다.
#[test]
fn the_resume_judgment_defers_a_namespace_expiry_restart() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.pump(base + S(15));
    answered_at(&m, base + S(16));
    m.namespace_expiries
        .insert(ID.into(), super::NAMESPACE_EXPIRY_RESTART_LIMIT);

    m.pump(base + S(15 + 73));
    answered_at(&m, base + S(89));
    assert!(
        alive(&m),
        "정지가 풀린 판정에서 namespace 만료로 재시작했다"
    );

    m.pump(base + S(105));
    assert!(
        !alive(&m),
        "다음 정상 판정에서 namespace 연속 만료를 세지 않았다"
    );
}

/// 정상 간격으로 pump가 돌면 정지로 보지 않는다. 15초 간격 판정이 기한을 미루지 않는다.
#[test]
fn a_normal_pump_gap_is_not_a_stall() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    assert!(!m.reanchor_after_main_loop_stall(base));
    for t in [15, 30, 45] {
        assert!(
            !m.reanchor_after_main_loop_stall(base + S(t)),
            "{t}초의 정상 pump를 정지로 보았다"
        );
    }
    assert!(m.reanchor_after_main_loop_stall(base + S(45 + 30)));
}

/// 정지 직전 ping의 응답을 수신 스레드가 정지 중에 기록했으면 복구 때 재시작하지 않는다.
#[test]
fn an_answer_recorded_during_the_stall_counts_as_answered() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.pump(base + S(15));
    answered_at(&m, base + S(16));
    m.pump(base + S(30));
    answered_at(&m, base + S(100)); // 메인은 멈춰 있지만 수신 스레드가 응답을 기록했다.

    m.pump(base + S(225));
    assert!(alive(&m), "정지 중에 답한 플러그인을 복구 때 재시작했다");
}

/// 격자 사이에 복구하면 복구 ping은 직전 격자 시각으로 기록되고, 재시작은 그 격자 시각부터
/// 60초 뒤다(실제 송신 뒤로는 45.1초). docs/dev-guide/timer-hub.md의 서술을 고정한다.
#[test]
fn a_recovery_between_grid_points_restarts_sixty_seconds_after_the_grid_time() {
    let base = Instant::now();
    let mut m = mgr_at(base);
    m.pump(base + S(15));
    answered_at(&m, base + S(16));

    // +224.9초에 복구한다. 다음 예정 시각은 +225초, 이번 발화의 격자 시각은 +210초다.
    m.pump(base + S(224) + Duration::from_millis(900));
    for t in [225, 240, 255] {
        m.pump(base + S(t));
        assert!(
            alive(&m),
            "복구 격자 시각(+210초) 뒤 {}초에 재시작했다",
            t - 210
        );
    }
    m.pump(base + S(270));
    assert!(
        !alive(&m),
        "복구 격자 시각(+210초) 뒤 60초가 지났는데 재시작하지 않았다"
    );
}
