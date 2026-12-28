//! 원격 attach 연결 설정. 무응답 끊김 시간, 저장된 원격 행의 재연결 시간, 점유 양보와 점유 중 원본 쪽
//! 레이아웃 조작 허용이다. 뒤의 둘은 서로 독립이고 이 기기에만 적용한다(설정 공유에 싣지 않는다).
//!
//! 기본값은 `tasty_ipc::stream::DEFAULT_LINK_READ_TIMEOUT` 과 같아야 하고 하한에서도 링크의 Ping이 읽기
//! 제한 안에 여러 번 가야 한다. 이 크레이트는 IPC 크레이트에 의존하지 않으므로 값을 따로 두고, 루트 패키지의 시험이 두 쪽을 대조한다.

use serde::{Deserialize, Serialize};

/// 무응답 끊김 시간의 기본값(초).
pub const DEFAULT_HEARTBEAT_TIMEOUT_SECS: u64 = 30;
/// 무응답 끊김 시간으로 받는 범위(초).
pub const HEARTBEAT_TIMEOUT_SECS_RANGE: (u64, u64) = (10, 600);
/// 재연결 시간의 기본값(초).
pub const DEFAULT_RECONNECT_TIMEOUT_SECS: u64 = 300;
/// 재연결 시간으로 받는 범위(초). 0이면 재연결하지 않는다.
pub const RECONNECT_TIMEOUT_SECS_RANGE: (u64, u64) = (0, 3600);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteAttachSettings {
    /// 이 프로세스가 상대의 프레임을 이 시간 동안 받지 못하면 연결을 끊는다. 상대와 협상하지 않으며
    /// 새 연결부터 적용한다.
    pub heartbeat_timeout_secs: u64,
    /// 저장된 원격 행의 연결이 끊긴 뒤 자동 재연결을 시도하는 시간. 끊김을 판정한 때부터 세며,
    /// 지나면 형상을 남긴 끊긴 행이 된다. 0이면 바로 끊긴 행이 된다.
    pub reconnect_timeout_secs: u64,
    /// 이 기기가 원격 workspace에 붙어 있을 때 다른 기기가 붙으면 자리를 내준다. 다음 연결부터 적용한다.
    pub yield_first: bool,
    /// 이 기기의 workspace에 원격 기기가 붙어 있어도 이 기기에서 레이아웃을 바꿀 수 있다. 다음 점유부터
    /// 적용하고, 이미 있는 점유의 공유 상태는 바꾸지 않는다.
    pub allow_local_layout: bool,
}

impl Default for RemoteAttachSettings {
    fn default() -> Self {
        Self {
            heartbeat_timeout_secs: DEFAULT_HEARTBEAT_TIMEOUT_SECS,
            reconnect_timeout_secs: DEFAULT_RECONNECT_TIMEOUT_SECS,
            yield_first: false,
            allow_local_layout: false,
        }
    }
}

impl RemoteAttachSettings {
    /// 범위를 확인한다. 적용과 파일 읽기가 같은 검사를 쓴다.
    pub fn validate(&self) -> Result<(), String> {
        for (key, value, (lo, hi)) in [
            (
                "heartbeat_timeout_secs",
                self.heartbeat_timeout_secs,
                HEARTBEAT_TIMEOUT_SECS_RANGE,
            ),
            (
                "reconnect_timeout_secs",
                self.reconnect_timeout_secs,
                RECONNECT_TIMEOUT_SECS_RANGE,
            ),
        ] {
            if !(lo..=hi).contains(&value) {
                return Err(format!(
                    "remote_attach.{key} {value} is outside {lo}..={hi}"
                ));
            }
        }
        Ok(())
    }

    /// 설정 파일의 값이 검사를 통과하지 못하면 기본값으로 되돌린다.
    pub(crate) fn normalize(&mut self, changed: &mut bool) {
        if let Err(e) = self.validate() {
            tracing::warn!("{e} → remote_attach timeouts reset to defaults");
            // 범위 검사는 시간에만 있다. 켜 둔 양보·허용을 함께 끄지 않는다.
            *self = Self {
                yield_first: self.yield_first,
                allow_local_layout: self.allow_local_layout,
                ..Self::default()
            };
            *changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Settings;

    use super::*;

    #[test]
    fn a_missing_key_or_empty_section_uses_the_default() {
        for text in ["", "[remote_attach]"] {
            let parsed: Settings = toml::from_str(text).unwrap();
            assert_eq!(parsed.remote_attach.heartbeat_timeout_secs, 30, "{text:?}");
        }
    }

    #[test]
    fn the_value_survives_a_roundtrip() {
        let mut settings = Settings::default();
        settings.remote_attach.heartbeat_timeout_secs = 42;
        let text = toml::to_string_pretty(&settings).unwrap();
        let parsed: Settings = toml::from_str(&text).unwrap();
        assert_eq!(parsed.remote_attach.heartbeat_timeout_secs, 42);
    }

    #[test]
    fn the_range_bounds_are_inclusive() {
        for (secs, ok) in [
            (9, false),
            (10, true),
            (600, true),
            (601, false),
            (0, false),
        ] {
            let settings = RemoteAttachSettings {
                heartbeat_timeout_secs: secs,
                ..Default::default()
            };
            assert_eq!(settings.validate().is_ok(), ok, "{secs}");
        }
    }

    #[test]
    fn normalize_reports_and_restores_an_out_of_range_value() {
        for secs in [9, 601] {
            let mut settings: Settings = toml::from_str(&format!(
                "[remote_attach]\nheartbeat_timeout_secs = {secs}\n"
            ))
            .unwrap();
            assert!(settings.validate_runtime().is_err());
            assert!(settings.normalize().changed, "{secs}");
            assert_eq!(settings.remote_attach.heartbeat_timeout_secs, 30);
        }
    }

    #[test]
    fn the_occupancy_choices_are_off_by_default_and_independent() {
        let parsed: Settings = toml::from_str("[remote_attach]").unwrap();
        assert!(!parsed.remote_attach.yield_first);
        assert!(!parsed.remote_attach.allow_local_layout);
        for (yield_first, allow_local_layout) in [(true, false), (false, true), (true, true)] {
            let mut settings = Settings::default();
            settings.remote_attach.yield_first = yield_first;
            settings.remote_attach.allow_local_layout = allow_local_layout;
            // 시간 값이 범위를 벗어나 되돌려도 이 선택은 남는다.
            settings.remote_attach.heartbeat_timeout_secs = 1;
            let text = toml::to_string_pretty(&settings).unwrap();
            let mut parsed: Settings = toml::from_str(&text).unwrap();
            assert!(parsed.normalize().changed);
            assert_eq!(parsed.remote_attach.heartbeat_timeout_secs, 30);
            assert_eq!(parsed.remote_attach.yield_first, yield_first);
            assert_eq!(parsed.remote_attach.allow_local_layout, allow_local_layout);
        }
    }

    #[test]
    fn normalize_keeps_a_value_in_range() {
        let mut settings = Settings::default();
        settings.remote_attach.heartbeat_timeout_secs = 12;
        assert!(!settings.normalize().changed);
        assert_eq!(settings.remote_attach.heartbeat_timeout_secs, 12);
    }

    #[test]
    fn the_reconnect_window_defaults_to_five_minutes_and_accepts_zero_to_an_hour() {
        let parsed: Settings = toml::from_str("[remote_attach]").unwrap();
        assert_eq!(parsed.remote_attach.reconnect_timeout_secs, 300);
        for (secs, ok) in [(0, true), (3600, true), (3601, false)] {
            let settings = RemoteAttachSettings {
                reconnect_timeout_secs: secs,
                ..Default::default()
            };
            assert_eq!(settings.validate().is_ok(), ok, "{secs}");
        }
        let mut settings: Settings =
            toml::from_str("[remote_attach]\nreconnect_timeout_secs = 4000\n").unwrap();
        assert!(settings.normalize().changed);
        assert_eq!(settings.remote_attach.reconnect_timeout_secs, 300);
    }
}
