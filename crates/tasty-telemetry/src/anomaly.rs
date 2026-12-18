//! 호출 빈도·반복과 RSS 증가를 보고 조사할 만한 신호를 찾는다.
//! 실제 정체·성능 저하·메모리 누수를 확정하지 않으며 오탐과 누락이 있을 수 있다.

use crate::AnomalyThresholds;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

pub const ANOMALY_KEY_PREFIX: &str = "tasty.telemetry.anomaly.";

/// `tasty.telemetry.anomaly.{ts:013}.{id}` — 시간 정렬 prefix scan 가능.
pub fn anomaly_key(ts: u64, id: &str) -> String {
    format!("{ANOMALY_KEY_PREFIX}{ts:013}.{id}")
}

/// 검출된 이상 신호의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyKind {
    /// 짧은 시간 안에 동일 IPC 메서드가 비정상적으로 많이 호출됨.
    CallBurst,
    /// 같은 method와 params가 반복된다. 정상 폴링도 포함되므로 진행 정체를 뜻하지는 않는다.
    SlowLoop,
    /// 최근 RSS 샘플이 계속 증가한다. 정상 캐시 증가와 누수를 구별하지는 못한다.
    RssSurge,
}

impl AnomalyKind {
    pub fn as_token(&self) -> &'static str {
        match self {
            AnomalyKind::CallBurst => "call_burst",
            AnomalyKind::SlowLoop => "slow_loop",
            AnomalyKind::RssSurge => "rss_surge",
        }
    }
}

/// 영속 anomaly 레코드. 검출 시점에 host 가 memory + notification 으로 내보낸다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Anomaly {
    pub id: String,
    pub kind: AnomalyKind,
    pub agent: String,
    /// 관련 메서드/메트릭 식별자 — `CallBurst`/`SlowLoop` 는 method 이름,
    /// `RssSurge` 는 [`RSS_METRIC_NAME`].
    pub subject: String,
    /// unix ms.
    pub detected_at: u64,
    /// 휴리스틱별 보조 정보 (count, window_ms, threshold 등).
    pub detail: serde_json::Value,
}

/// CallBurst 휴리스틱: (agent, method) 단위로 호출 시각의 sliding window 를
/// 유지하고, 윈도우 안의 카운트가 임계 이상이면 anomaly 를 발화한다.
pub const CALL_BURST_WINDOW_MS: u64 = 60_000;
pub const CALL_BURST_THRESHOLD: usize = 1000;
/// 같은 (agent, kind, subject) 의 anomaly 가 연속 emit 되지 않도록 막는 쿨다운.
/// 세 검출기 모두 공유.
pub const ANOMALY_DEDUP_COOLDOWN_MS: u64 = 60_000;

/// SlowLoop 휴리스틱: (agent, method, params-hash) 단위로 호출 시각의
/// sliding window 를 유지하고, 5분 안에 동일 파라미터 조합이 20회 이상
/// 반복되면 anomaly 를 발화한다. 한 루프는 창이 임계 아래로 내려갈 때까지 한 번만 알린다.
pub const SLOW_LOOP_WINDOW_MS: u64 = 300_000;
pub const SLOW_LOOP_THRESHOLD: usize = 20;

/// 최근 N개 RSS 샘플이 각각 직전보다 커야 한다. 증가 뒤 평탄해지는 패턴은 제외한다.
pub const RSS_SURGE_MIN_SAMPLES: usize = 5;
/// `telemetry.record`/host sampling 이 RSS 를 보고할 때 쓰는 고정 메트릭 이름.
/// `sysinfo::Process::memory()`(0.35, 단위: bytes) 또는 agent 자가보고 값을
/// 그대로 담는다 — 단위 변환은 하지 않는다.
pub const RSS_METRIC_NAME: &str = "rss_bytes";

fn hash_params(params: &serde_json::Value) -> u64 {
    use std::hash::{Hash, Hasher};
    // serde_json 은 워크스페이스 전체에서 `preserve_order` feature 를 켜지
    // 않으므로 `Map` 이 `BTreeMap` 기반 — 키 순서가 항상 정렬되어 결정적
    // 문자열화가 가능하다 (동일 논리 파라미터가 항상 동일 해시).
    let s = serde_json::to_string(params).unwrap_or_default();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut hasher);
    hasher.finish()
}

/// In-memory 이상 탐지기. 호스트 singleton 으로 공유 (`Arc<AnomalyDetector>`).
///
/// 모든 상태가 in-memory — 호스트 재시작 시 윈도우가 비워진다 (의도). 검출된
/// anomaly **레코드** 는 호스트가 memory store 에 영속.
#[derive(Debug, Default)]
pub struct AnomalyDetector {
    thresholds: std::sync::Mutex<AnomalyThresholds>,
    /// (agent, method) → 1분 윈도우의 호출 시각 (ms). CallBurst 용.
    call_windows: std::sync::Mutex<std::collections::HashMap<(String, String), LoopWindow>>,
    /// (agent, method, params_hash) → 5분 윈도우의 호출 시각과 보고 여부. SlowLoop 용.
    loop_windows: std::sync::Mutex<std::collections::HashMap<(String, String, u64), LoopWindow>>,
    /// agent → 최근 RSS 샘플과 이 증가 추세의 보고 여부.
    rss_samples: std::sync::Mutex<std::collections::HashMap<String, RssWindow>>,
    /// 마지막 emit 시각 — 같은 (agent, kind, subject) 의 연속 emit 방지.
    last_emitted: std::sync::Mutex<std::collections::HashMap<(String, AnomalyKind, String), u64>>,
    /// 마지막으로 만료 항목을 정리한 호출 시각(ms). [`SLOW_LOOP_WINDOW_MS`] 마다 한 번 정리한다.
    last_sweep_ms: std::sync::atomic::AtomicU64,
}

/// CallBurst와 SlowLoop에서 각각 추적하는 한 조합의 창. 감시 폴링처럼 끝나지 않는 루프가 쿨다운마다 다시 알리지 않도록
/// 창이 임계 이상인 동안 보고했는지를 함께 둔다.
#[derive(Debug, Default)]
struct LoopWindow {
    calls: std::collections::VecDeque<u64>,
    /// 이 루프를 이미 알렸는지. 창이 임계 아래로 내려가면(루프가 멈추면) 풀린다.
    reported: bool,
}

impl LoopWindow {
    /// Count after insertion. A poll replacing one expired call keeps the episode alive.
    fn observe(
        &mut self,
        now: u64,
        span: u64,
        threshold: usize,
        emit: impl FnOnce() -> bool,
    ) -> Option<usize> {
        let cutoff = now.saturating_sub(span);
        while self.calls.front().is_some_and(|&t| t < cutoff) {
            self.calls.pop_front();
        }
        self.calls.push_back(now);
        if self.calls.len() < threshold {
            self.reported = false;
            return None;
        }
        if self.reported || !emit() {
            return None;
        }
        self.reported = true;
        Some(self.calls.len())
    }
}

/// RSS 추세는 시간 만료가 없다. 평탄·감소 샘플을 볼 때만 새 추세를 허용한다.
/// 호출 창 정리에서도 이 상태를 유지해야 긴 증가 추세를 다시 보고하지 않는다.
#[derive(Debug, Default)]
struct RssWindow {
    samples: std::collections::VecDeque<u64>,
    reported: bool,
}

/// 탐지용 자료구조 락은 poison을 복구해 관측을 계속하고, 각각 처음 한 번 보고한다.
static THRESHOLDS_POISONED: AtomicBool = AtomicBool::new(false);
static CALL_WINDOWS_POISONED: AtomicBool = AtomicBool::new(false);
static LOOP_WINDOWS_POISONED: AtomicBool = AtomicBool::new(false);
static RSS_SAMPLES_POISONED: AtomicBool = AtomicBool::new(false);
static LAST_EMITTED_POISONED: AtomicBool = AtomicBool::new(false);

const CALL_WINDOWS_WHAT: &str = "telemetry call-burst window";
const LOOP_WINDOWS_WHAT: &str = "telemetry slow-loop window";
const RSS_SAMPLES_WHAT: &str = "telemetry rss sample window";
const LAST_EMITTED_WHAT: &str = "telemetry anomaly dedup map";

impl AnomalyDetector {
    /// 새 기준은 다음 판정부터 쓰며 관측 창과 이미 보고한 episode는 버리지 않는다.
    pub fn set_thresholds(&self, thresholds: AnomalyThresholds) -> Result<(), String> {
        thresholds.validate()?;
        *tasty_utils::poison::recover_mutex(
            self.thresholds.lock(),
            "telemetry thresholds",
            &THRESHOLDS_POISONED,
        ) = thresholds;
        Ok(())
    }
    fn thresholds(&self) -> AnomalyThresholds {
        *tasty_utils::poison::recover_mutex(
            self.thresholds.lock(),
            "telemetry thresholds",
            &THRESHOLDS_POISONED,
        )
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// IPC 호출 1회 기록 + CallBurst/SlowLoop 검출. 한 호출에서 두 종류가
    /// 동시에 발화할 수 있으므로 `Vec` 을 반환한다 (보통은 비어있음).
    ///
    /// 호스트 요청 게이트가 ipc_calls 기록을 확정한 직후에 호출되도록 설계.
    /// `agent` 가 `_host` 이거나 method 가 `telemetry.` 로 시작하면 호출하지 않는다
    /// (호스트 측이 책임). `id_seq` 는 anomaly id 의 단조 증가 컴포넌트 — 두
    /// anomaly 가 같은 tick 에서 함께 발화해도 id 가 겹치지 않도록 SlowLoop 쪽은
    /// `id_seq` 를 1 증가시켜 사용한다.
    pub fn record_call(
        &self,
        agent: &str,
        method: &str,
        params: &serde_json::Value,
        ts_ms: u64,
        id_seq: u64,
    ) -> Vec<Anomaly> {
        let thresholds = self.thresholds();
        self.sweep_expired(ts_ms, &thresholds);
        let mut out = Vec::new();
        if let Some(a) = self.check_call_burst(agent, method, ts_ms, id_seq, &thresholds) {
            out.push(a);
        }
        let params_hash = hash_params(params);
        if let Some(a) = self.check_slow_loop(
            agent,
            method,
            params_hash,
            ts_ms,
            id_seq.wrapping_add(1),
            &thresholds,
        ) {
            out.push(a);
        }
        out
    }

    fn check_call_burst(
        &self,
        agent: &str,
        method: &str,
        ts_ms: u64,
        id_seq: u64,
        thresholds: &AnomalyThresholds,
    ) -> Option<Anomaly> {
        let key = (agent.to_string(), method.to_string());
        let count = {
            let mut windows = tasty_utils::poison::recover_mutex(
                self.call_windows.lock(),
                CALL_WINDOWS_WHAT,
                &CALL_WINDOWS_POISONED,
            );
            windows.entry(key).or_default().observe(
                ts_ms,
                thresholds.call_burst_window_ms,
                thresholds.call_burst_threshold,
                || {
                    self.try_mark_emitted(
                        (agent.to_owned(), AnomalyKind::CallBurst, method.to_owned()),
                        ts_ms,
                    )
                },
            )?
        };

        Some(Anomaly {
            id: anomaly_id(ts_ms, id_seq),
            kind: AnomalyKind::CallBurst,
            agent: agent.to_string(),
            subject: method.to_string(),
            detected_at: ts_ms,
            detail: serde_json::json!({
                "window_ms": thresholds.call_burst_window_ms,
                "threshold": thresholds.call_burst_threshold,
                "count": count,
            }),
        })
    }

    fn check_slow_loop(
        &self,
        agent: &str,
        method: &str,
        params_hash: u64,
        ts_ms: u64,
        id_seq: u64,
        thresholds: &AnomalyThresholds,
    ) -> Option<Anomaly> {
        let key = (agent.to_string(), method.to_string(), params_hash);
        let count = {
            let mut windows = self.lock_loop_windows();
            windows.entry(key).or_default().observe(
                ts_ms,
                thresholds.slow_loop_window_ms,
                thresholds.slow_loop_threshold,
                || {
                    self.try_mark_emitted(
                        (
                            agent.to_owned(),
                            AnomalyKind::SlowLoop,
                            format!("{method}#{params_hash:016x}"),
                        ),
                        ts_ms,
                    )
                },
            )?
        };

        Some(Anomaly {
            id: anomaly_id(ts_ms, id_seq),
            kind: AnomalyKind::SlowLoop,
            agent: agent.to_string(),
            subject: method.to_string(),
            detected_at: ts_ms,
            detail: serde_json::json!({
                "window_ms": thresholds.slow_loop_window_ms,
                "threshold": thresholds.slow_loop_threshold,
                "count": count,
                "params_hash": format!("{params_hash:016x}"),
            }),
        })
    }

    /// RSS 샘플을 기록하고 증가 신호를 찾는다. 같은 agent 문자열은 같은 기록을 공유한다.
    /// 호출자가 Plugin 샘플과 Agent 자체 보고의 식별자를 구분해야 한다.
    pub fn record_rss_sample(
        &self,
        agent: &str,
        rss_bytes: u64,
        ts_ms: u64,
        id_seq: u64,
    ) -> Option<Anomaly> {
        let thresholds = self.thresholds();
        let mut windows = tasty_utils::poison::recover_mutex(
            self.rss_samples.lock(),
            RSS_SAMPLES_WHAT,
            &RSS_SAMPLES_POISONED,
        );
        let window = windows.entry(agent.to_string()).or_default();
        if window
            .samples
            .back()
            .is_some_and(|previous| rss_bytes <= *previous)
        {
            window.reported = false;
        }
        window.samples.push_back(rss_bytes);
        while window.samples.len() > thresholds.rss_surge_samples {
            window.samples.pop_front();
        }
        let monotonic = window.samples.len() == thresholds.rss_surge_samples
            && window
                .samples
                .iter()
                .zip(window.samples.iter().skip(1))
                .all(|(a, b)| a < b);
        if !monotonic || window.reported || rss_bytes < thresholds.rss_surge_min_bytes {
            return None;
        }
        let dedup_key = (
            agent.to_string(),
            AnomalyKind::RssSurge,
            RSS_METRIC_NAME.to_string(),
        );
        if !self.try_mark_emitted(dedup_key, ts_ms) {
            return None;
        }
        window.reported = true;
        let snapshot: Vec<_> = window.samples.iter().copied().collect();

        Some(Anomaly {
            id: anomaly_id(ts_ms, id_seq),
            kind: AnomalyKind::RssSurge,
            agent: agent.to_string(),
            subject: RSS_METRIC_NAME.to_string(),
            detected_at: ts_ms,
            detail: serde_json::json!({
                "samples": snapshot,
                "min_samples": thresholds.rss_surge_samples,
                "latest_rss_bytes": rss_bytes,
            }),
        })
    }

    /// 창 안에 호출이 하나도 남지 않은 조합과 쿨다운이 지난 emit 기록을 지운다. 닫힌 surface 처럼
    /// 다시 오지 않는 params 조합이 프로세스 수명 동안 쌓이지 않게 한다. 지운 항목은 빈 창·기록 없음과
    /// 판정이 같으므로 검출 결과는 바뀌지 않는다.
    fn sweep_expired(&self, ts_ms: u64, thresholds: &AnomalyThresholds) {
        use std::sync::atomic::Ordering;
        let last = self.last_sweep_ms.load(Ordering::Relaxed);
        if ts_ms.saturating_sub(last) < thresholds.slow_loop_window_ms {
            return;
        }
        self.last_sweep_ms.store(ts_ms, Ordering::Relaxed);
        let burst_cutoff = ts_ms.saturating_sub(thresholds.call_burst_window_ms);
        tasty_utils::poison::recover_mutex(
            self.call_windows.lock(),
            CALL_WINDOWS_WHAT,
            &CALL_WINDOWS_POISONED,
        )
        .retain(|_, w| w.calls.back().is_some_and(|&t| t >= burst_cutoff));
        let loop_cutoff = ts_ms.saturating_sub(thresholds.slow_loop_window_ms);
        self.lock_loop_windows()
            .retain(|_, w| w.calls.back().is_some_and(|&t| t >= loop_cutoff));
        let emit_cutoff = ts_ms.saturating_sub(ANOMALY_DEDUP_COOLDOWN_MS);
        tasty_utils::poison::recover_mutex(
            self.last_emitted.lock(),
            LAST_EMITTED_WHAT,
            &LAST_EMITTED_POISONED,
        )
        .retain(|_, &mut t| t >= emit_cutoff);
    }

    /// 시험 전용 — (호출 빈도 창, 반복 창, emit 기록) 항목 수.
    #[cfg(test)]
    pub(crate) fn tracked_counts(&self) -> (usize, usize, usize) {
        (
            self.call_windows.lock().map(|m| m.len()).unwrap_or(0),
            self.lock_loop_windows().len(),
            self.last_emitted.lock().map(|m| m.len()).unwrap_or(0),
        )
    }

    fn lock_loop_windows(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::HashMap<(String, String, u64), LoopWindow>>
    {
        tasty_utils::poison::recover_mutex(
            self.loop_windows.lock(),
            LOOP_WINDOWS_WHAT,
            &LOOP_WINDOWS_POISONED,
        )
    }

    /// dedup 체크 + emit 마킹을 한 번에. 쿨다운 내면 `false`(발화 취소).
    fn try_mark_emitted(&self, dedup_key: (String, AnomalyKind, String), ts_ms: u64) -> bool {
        let mut last = tasty_utils::poison::recover_mutex(
            self.last_emitted.lock(),
            LAST_EMITTED_WHAT,
            &LAST_EMITTED_POISONED,
        );
        if let Some(&prev) = last.get(&dedup_key)
            && ts_ms.saturating_sub(prev) < ANOMALY_DEDUP_COOLDOWN_MS
        {
            return false;
        }
        last.insert(dedup_key, ts_ms);
        true
    }
}

fn anomaly_id(ts_ms: u64, id_seq: u64) -> String {
    format!("anom_{ts_ms:013}{seq:04}", seq = id_seq % 10_000)
}

#[cfg(test)]
mod poison_tests {
    use super::*;

    /// 락 poison을 복구한 뒤에도 RSS 증가를 검출하는지 확인한다.
    #[test]
    fn a_poisoned_sample_window_still_fires() {
        let d = AnomalyDetector::new();
        d.set_thresholds(AnomalyThresholds {
            rss_surge_min_bytes: 0,
            ..Default::default()
        })
        .unwrap();
        let held = std::sync::Arc::new(d);
        let poisoner = std::sync::Arc::clone(&held);
        // poison이 실제로 발생했는지 확인한 뒤 복구 경로를 검사한다.
        std::thread::spawn(move || {
            let _guard = poisoner.rss_samples.lock().expect("fresh lock");
            panic!("poison the rss sample window on purpose");
        })
        .join()
        .expect_err("패닉한 스레드는 Err 로 join 된다");
        assert!(held.rss_samples.is_poisoned(), "전제: 락이 poison 이다");

        let mut fired = None;
        for i in 0..RSS_SURGE_MIN_SAMPLES {
            let rss = 100_000_000 + (i as u64) * 10_000_000;
            fired = held.record_rss_sample("plugin_a", rss, 1_000 + i as u64, i as u64);
        }
        let a = fired.expect("poison 이후에도 RssSurge 가 발화해야 한다");
        assert_eq!(a.kind, AnomalyKind::RssSurge);
    }
}
