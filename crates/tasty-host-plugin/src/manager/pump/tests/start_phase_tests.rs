//! 호출에 실리는 초기화 단계 — 같은 채널에서 받은 hello·끝 이벤트·호출의 순서로 정한다.

use std::sync::Arc;

use tasty_plugin_protocol::{CAPABILITY_START_FINISHED, PluginEvent};

use super::CollectedPluginEvents;
use crate::manager::PluginManager;
use crate::process::PluginProcess;
use crate::start_phase::PluginStartPhase;

const PLUGIN: &str = "com.example.phase";

fn manager_with_process() -> PluginManager {
    let mut mgr = PluginManager::new(Arc::new(tasty_terminal::waker_factory::NoopWakerFactory));
    let (process, _tap) = PluginProcess::stub_with_request_rx(PLUGIN);
    mgr.processes.insert(PLUGIN.into(), process);
    mgr
}

fn hello(announces_start_finished: bool) -> PluginEvent {
    PluginEvent::Hello {
        plugin_id: PLUGIN.into(),
        version: "1.0.0".into(),
        capabilities: if announces_start_finished {
            vec![CAPABILITY_START_FINISHED.into()]
        } else {
            Vec::new()
        },
    }
}

fn call(call_id: u64) -> PluginEvent {
    PluginEvent::IpcCall {
        call_id,
        method: "settings.initialize_input_rule".into(),
        params: serde_json::json!({}),
    }
}

/// 한 묶음에 받은 이벤트를 차례로 분류하고, 실린 (call id, 단계) 를 돌려준다.
fn classify(mgr: &PluginManager, events: Vec<PluginEvent>) -> Vec<(u64, PluginStartPhase)> {
    let mut out = CollectedPluginEvents::default();
    for ev in events {
        mgr.classify_event(PLUGIN, ev, &mut out);
    }
    out.new_calls
        .iter()
        .map(|c| (c.call_id, c.start_phase))
        .collect()
}

/// 한 묶음 안에서도 끝 이벤트 앞의 호출만 초기화 중이다.
#[test]
fn only_calls_received_before_the_start_finished_event_are_starting() {
    let mgr = manager_with_process();
    let got = classify(
        &mgr,
        vec![hello(true), call(1), PluginEvent::StartFinished, call(2)],
    );
    assert_eq!(
        got,
        vec![
            (1, PluginStartPhase::Starting),
            (2, PluginStartPhase::Finished)
        ]
    );
}

/// 끝 이벤트로 닫힌 단계는 같은 프로세스의 hello 가 다시 와도 열리지 않는다.
#[test]
fn a_repeated_hello_does_not_reopen_a_finished_start_phase() {
    let mgr = manager_with_process();
    let got = classify(
        &mgr,
        vec![
            hello(true),
            PluginEvent::StartFinished,
            hello(true),
            call(3),
        ],
    );
    assert_eq!(got, vec![(3, PluginStartPhase::Finished)]);
    // 다음 묶음에서도 그대로다.
    assert_eq!(
        classify(&mgr, vec![hello(true), call(4)]),
        vec![(4, PluginStartPhase::Finished)]
    );
}

/// 끝 이벤트를 알리지 않은 hello 뒤 호출과 hello 전 호출은 모름이다. 끝 이벤트가 와도 열리지 않는다.
#[test]
fn calls_without_an_announced_start_finished_event_are_unknown() {
    let mgr = manager_with_process();
    let got = classify(
        &mgr,
        vec![
            call(1),
            hello(false),
            call(2),
            hello(true),
            PluginEvent::StartFinished,
            call(3),
        ],
    );
    assert_eq!(
        got,
        vec![
            (1, PluginStartPhase::Unknown),
            (2, PluginStartPhase::Unknown),
            (3, PluginStartPhase::Unknown)
        ]
    );
}

/// 같은 plugin id 로 새 프로세스를 띄우면 단계를 처음부터 다시 잡고, 옛 프로세스의 호출은 버려진다.
#[test]
fn a_new_process_starts_its_own_phase_and_old_calls_are_dropped() {
    let mut mgr = manager_with_process();
    let mut old = CollectedPluginEvents::default();
    for ev in [hello(true), PluginEvent::StartFinished, call(1)] {
        mgr.classify_event(PLUGIN, ev, &mut old);
    }
    let (fresh, _tap) = PluginProcess::stub_with_request_rx(PLUGIN);
    mgr.processes.insert(PLUGIN.into(), fresh);
    assert_eq!(
        classify(&mgr, vec![hello(true), call(2)]),
        vec![(2, PluginStartPhase::Starting)]
    );
    let stale = &old.new_calls[0];
    assert_eq!(stale.start_phase, PluginStartPhase::Finished);
    assert!(
        !mgr.plugin_call_is_current(stale),
        "a call from the replaced process must be dropped"
    );
}
