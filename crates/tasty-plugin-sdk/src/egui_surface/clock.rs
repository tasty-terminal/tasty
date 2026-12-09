//! egui에 넘길 프레임 시각을 정한다.
//!
//! 호스트가 `RawInputWire::time`을 보내지 않으면(`None`) 프로토콜 계약대로 플러그인 자체
//! 단조 시계로 채운다. egui는 `None`을 받으면 패스마다 `predicted_dt`만 흐른 것으로 보므로,
//! 채우지 않으면 툴팁 지연·애니메이션이 실제 시간이 아니라 그린 프레임 수를 따른다.
//!
//! 호스트 시각과 플러그인 시계는 원점이 다르다. 같은 코어가 둘을 섞어 받아도(로컬 pane의
//! `Some`과 `repaint_last`의 채운 값) 출력이 줄지 않게 한다. 호스트 값이 직전 출력보다
//! 작으면 그 차만큼 호스트 값 보정량을 늘리고, 그 뒤 호스트 값 간격은 그대로 둔다.

use std::time::Instant;

/// 코어 하나의 프레임 시계. surface·popup·banner 코어가 하나씩 가진다.
pub(super) struct FrameClock {
    source: Source,
    /// 직전 출력 시각과 그때의 플러그인 시계 값.
    last: Option<(f64, f64)>,
    /// 호스트 값에 더하는 보정량. 출력이 줄지 않게 늘기만 한다.
    host_shift: f64,
}

enum Source {
    /// 코어를 만든 때를 원점으로 한 플러그인 단조 시계.
    Monotonic(Instant),
    /// 시험이 정하는 시계 값(초).
    #[cfg(test)]
    Manual(f64),
}

impl FrameClock {
    pub(super) fn new() -> Self {
        Self {
            source: Source::Monotonic(Instant::now()),
            last: None,
            host_shift: 0.0,
        }
    }

    /// 시험용: 플러그인 시계를 `now`초로 둔다. 처음 부르면 수동 시계로 바뀐다.
    #[cfg(test)]
    pub(super) fn set_plugin_now(&mut self, now: f64) {
        self.source = Source::Manual(now);
    }

    fn plugin_now(&self) -> f64 {
        match &self.source {
            Source::Monotonic(origin) => origin.elapsed().as_secs_f64(),
            #[cfg(test)]
            Source::Manual(now) => *now,
        }
    }

    /// 이번 프레임의 egui 시각. 프레임마다 한 번 부른다. `host`는 호스트가 보낸 값이다.
    pub(super) fn frame_time(&mut self, host: Option<f64>) -> f64 {
        let now = self.plugin_now();
        let out = match (host, self.last) {
            (Some(h), last) => {
                let shifted = h + self.host_shift;
                match last {
                    Some((last_out, _)) if shifted < last_out => {
                        self.host_shift += last_out - shifted;
                        last_out
                    }
                    _ => shifted,
                }
            }
            // 플러그인 시계가 뒤로 가지 않으므로 경과는 0 이상이다.
            (None, Some((last_out, last_now))) => last_out + (now - last_now).max(0.0),
            (None, None) => now,
        };
        self.last = Some((out, now));
        out
    }
}
