//! 네트워크 노드 설정(`[network]`). 이 머신의 역할과 라벨, 마스터가 구성할 때 쓰는 값이다.
//! 뜻은 docs/features/network-nodes/index.md "역할"에 있다.

use serde::{Deserialize, Serialize};

/// `max_depth`의 기본값. 마스터에서 가장 먼 노드까지의 칸 수다.
pub const DEFAULT_NETWORK_MAX_DEPTH: u32 = 5;
/// `max_depth`로 받는 범위.
pub const NETWORK_MAX_DEPTH_RANGE: (u32, u32) = (1, 64);
/// `poll_interval_ms`의 기본값. 마스터와 허브가 흐름상 하위를 당기는 간격(밀리초)이다.
pub const DEFAULT_NETWORK_POLL_INTERVAL_MS: u64 = 1000;
/// `poll_interval_ms`로 받는 범위.
pub const NETWORK_POLL_INTERVAL_MS_RANGE: (u64, u64) = (100, 600_000);
/// `leave_notice_secs`의 기본값. 소속을 벗은 노드가 주기 통신에 그 까닭을 답하는 기간(초)이다.
pub const DEFAULT_NETWORK_LEAVE_NOTICE_SECS: u64 = 60;
/// `leave_notice_secs`로 받는 범위.
pub const NETWORK_LEAVE_NOTICE_SECS_RANGE: (u64, u64) = (1, 86_400);
/// 라벨 전체를 JSON 배열로 직렬화한 크기의 상한(바이트). 구성 응답에서 빠질 수 없는 부분이
/// 응답 크기 제한의 최솟값 안에 들게 한다.
pub const NETWORK_LABELS_MAX_BYTES: usize = 32 * 1024;
/// 기기 ID 한 개의 길이 상한(바이트). 제외 목록과 거부 목록의 항목을 거르는 데 쓴다.
pub const NETWORK_DEVICE_ID_MAX_LEN: usize = 128;

/// 이 머신이 네트워크에서 맡는 역할.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkRole {
    /// 구성의 시작점이다.
    Master,
    /// 자기 아래에 머신이 더 있다.
    Hub,
    /// 받은 요청에 답할 뿐 다른 머신에 먼저 연결하지 않는다.
    #[default]
    Leaf,
}

impl NetworkRole {
    /// 설정 파일과 IPC에서 쓰는 이름.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Master => "master",
            Self::Hub => "hub",
            Self::Leaf => "leaf",
        }
    }

    /// 이름을 읽는다. 모르는 이름은 `None`이다.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "master" => Some(Self::Master),
            "hub" => Some(Self::Hub),
            "leaf" => Some(Self::Leaf),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    pub role: NetworkRole,
    /// 마스터만 읽는다.
    pub max_depth: u32,
    /// 마스터만 읽는다. 구성에서 뺄 기기 ID 목록이다.
    pub exclude: Vec<String>,
    /// 이 머신의 라벨. 상위가 구성 요청으로 읽어 간다.
    pub labels: Vec<String>,
    /// 마스터와 허브가 읽는다. 흐름상 하위를 당기는 간격(밀리초)이다.
    pub poll_interval_ms: u64,
    /// 이 머신이 거부하는 마스터의 기기 ID 목록이다.
    pub reject_masters: Vec<String>,
    /// 소속을 벗은 뒤 주기 통신에 그 까닭을 답하는 기간(초)이다.
    pub leave_notice_secs: u64,
    /// 마스터만 읽는다. 머신 고르기의 가중치 식이다. 없으면 받을 수 있는 머신 가운데 추첨한다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement_weight: Option<String>,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            role: NetworkRole::default(),
            max_depth: DEFAULT_NETWORK_MAX_DEPTH,
            exclude: Vec::new(),
            labels: Vec::new(),
            poll_interval_ms: DEFAULT_NETWORK_POLL_INTERVAL_MS,
            reject_masters: Vec::new(),
            leave_notice_secs: DEFAULT_NETWORK_LEAVE_NOTICE_SECS,
            placement_weight: None,
        }
    }
}

/// 라벨로 쓸 수 있는 문자열인가. `[a-z0-9_.-]` 1~64자다.
pub fn network_label_ok(label: &str) -> bool {
    (1..=64).contains(&label.len())
        && label.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
}

/// 라벨 목록을 JSON 배열로 직렬화한 크기. 라벨 문자는 이스케이프가 없는 ASCII뿐이다.
pub fn network_labels_bytes(labels: &[String]) -> usize {
    2 + labels.iter().map(|label| label.len() + 2).sum::<usize>() + labels.len().saturating_sub(1)
}

impl NetworkSettings {
    /// 적용과 파일 읽기가 같이 쓰는 검사.
    pub fn validate(&self) -> Result<(), String> {
        let (lo, hi) = NETWORK_MAX_DEPTH_RANGE;
        if !(lo..=hi).contains(&self.max_depth) {
            return Err(format!(
                "network.max_depth {} is outside {lo}..={hi}",
                self.max_depth
            ));
        }
        let (lo, hi) = NETWORK_POLL_INTERVAL_MS_RANGE;
        if !(lo..=hi).contains(&self.poll_interval_ms) {
            return Err(format!(
                "network.poll_interval_ms {} is outside {lo}..={hi}",
                self.poll_interval_ms
            ));
        }
        if let Some(bad) = self.labels.iter().find(|label| !network_label_ok(label)) {
            return Err(format!(
                "network.labels: {bad:?} is not [a-z0-9_.-]{{1,64}}"
            ));
        }
        let bytes = network_labels_bytes(&self.labels);
        if bytes > NETWORK_LABELS_MAX_BYTES {
            return Err(format!(
                "network.labels take {bytes} bytes, above the limit of {NETWORK_LABELS_MAX_BYTES}"
            ));
        }
        let (lo, hi) = NETWORK_LEAVE_NOTICE_SECS_RANGE;
        if !(lo..=hi).contains(&self.leave_notice_secs) {
            return Err(format!(
                "network.leave_notice_secs {} is outside {lo}..={hi}",
                self.leave_notice_secs
            ));
        }
        self.check_weight()?;
        let not_an_id = |id: &&String| {
            id.is_empty()
                || id.len() > NETWORK_DEVICE_ID_MAX_LEN
                || !id.bytes().all(|b| b.is_ascii_graphic())
        };
        if let Some(bad) = self.exclude.iter().find(not_an_id) {
            return Err(format!("network.exclude: {bad:?} is not a device ID"));
        }
        if let Some(bad) = self.reject_masters.iter().find(not_an_id) {
            return Err(format!(
                "network.reject_masters: {bad:?} is not a device ID"
            ));
        }
        Ok(())
    }

    fn check_weight(&self) -> Result<(), String> {
        match &self.placement_weight {
            Some(weight) => tasty_network_nodes::Weight::parse(weight)
                .map(drop)
                .map_err(|why| format!("network.placement_weight: {why}")),
            None => Ok(()),
        }
    }

    /// 설정 파일의 값이 검사를 통과하지 못하면 이 절을 기본값으로 되돌린다. 가중치 식만은 틀려도 식이
    /// 없는 것으로 두고 나머지 값을 지킨다.
    pub(crate) fn normalize(&mut self, changed: &mut bool) {
        if let Err(e) = self.check_weight() {
            tracing::warn!("{e} → ignored, machines are drawn at random");
            self.placement_weight = None;
            *changed = true;
        }
        if let Err(e) = self.validate() {
            tracing::warn!("{e} → network reset to defaults");
            *self = Self::default();
            *changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Settings;

    use super::*;

    #[test]
    fn a_missing_section_is_a_leaf_with_no_labels() {
        for text in ["", "[network]"] {
            let parsed: Settings = toml::from_str(text).unwrap();
            assert_eq!(parsed.network, NetworkSettings::default(), "{text:?}");
            assert_eq!(parsed.network.role, NetworkRole::Leaf);
            assert_eq!(parsed.network.max_depth, 5);
        }
    }

    #[test]
    fn the_section_survives_a_roundtrip() {
        let mut settings = Settings::default();
        settings.network.role = NetworkRole::Hub;
        settings.network.labels = vec!["os.linux".into(), "gpu".into()];
        settings.network.exclude = vec!["abc".into()];
        let text = toml::to_string_pretty(&settings).unwrap();
        assert!(text.contains("role = \"hub\""), "{text}");
        let parsed: Settings = toml::from_str(&text).unwrap();
        assert_eq!(parsed.network, settings.network);
    }

    #[test]
    fn the_poll_interval_defaults_to_a_second_and_stays_in_range() {
        assert_eq!(NetworkSettings::default().poll_interval_ms, 1000);
        let with = |poll_interval_ms| NetworkSettings {
            poll_interval_ms,
            ..Default::default()
        };
        let (lo, hi) = NETWORK_POLL_INTERVAL_MS_RANGE;
        assert!(with(lo).validate().is_ok() && with(hi).validate().is_ok());
        assert!(with(lo - 1).validate().is_err() && with(hi + 1).validate().is_err());
        let parsed: Settings = toml::from_str("[network]\npoll_interval_ms = 250\n").unwrap();
        assert_eq!(parsed.network.poll_interval_ms, 250);
    }

    #[test]
    fn the_reject_list_and_the_leave_notice_are_read_and_checked() {
        let defaults = NetworkSettings::default();
        assert!(defaults.reject_masters.is_empty());
        assert_eq!(defaults.leave_notice_secs, 60);
        let parsed: Settings =
            toml::from_str("[network]\nreject_masters = [\"abc\"]\nleave_notice_secs = 5\n")
                .unwrap();
        assert_eq!(parsed.network.reject_masters, ["abc"]);
        assert_eq!(parsed.network.leave_notice_secs, 5);
        assert!(parsed.network.validate().is_ok());
        let (lo, hi) = NETWORK_LEAVE_NOTICE_SECS_RANGE;
        for (leave_notice_secs, ok) in [(lo, true), (hi, true), (lo - 1, false), (hi + 1, false)] {
            let settings = NetworkSettings {
                leave_notice_secs,
                ..Default::default()
            };
            assert_eq!(settings.validate().is_ok(), ok, "{leave_notice_secs}");
        }
        let bad = NetworkSettings {
            reject_masters: vec![String::new()],
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn a_placement_weight_is_kept_only_when_it_can_be_read() {
        assert_eq!(NetworkSettings::default().placement_weight, None);
        let text = "[network]\nplacement_weight = \"1 - {cpu.value} / {cpu.limit}\"\n";
        let parsed: Settings = toml::from_str(text).unwrap();
        assert!(parsed.network.validate().is_ok());
        let written = toml::to_string_pretty(&parsed).unwrap();
        let again: Settings = toml::from_str(&written).unwrap();
        assert_eq!(again.network, parsed.network);
        let bad = NetworkSettings {
            placement_weight: Some("1 - cpu".into()),
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn a_weight_that_cannot_be_read_is_dropped_and_the_rest_of_the_section_stays() {
        let text = |weight: &str| {
            format!(
                "[network]\nrole = \"master\"\nmax_depth = 3\nexclude = [\"x\"]\nlabels = [\"gpu\"]\n\
                 poll_interval_ms = 250\nreject_masters = [\"abc\"]\nleave_notice_secs = 5\n{weight}"
            )
        };
        let mut settings: Settings =
            toml::from_str(&text("placement_weight = \"1 - cpu\"\n")).unwrap();
        // 적용할 때는 거절한다.
        assert!(settings.validate_runtime().is_err());
        assert!(settings.normalize().changed);
        let without: Settings = toml::from_str(&text("")).unwrap();
        assert_eq!(settings.network, without.network);
        assert_eq!(settings.network.role, NetworkRole::Master);
        assert_eq!(settings.network.reject_masters, ["abc"]);
        assert!(settings.validate_runtime().is_ok());
    }

    #[test]
    fn an_unknown_role_is_refused() {
        assert!(toml::from_str::<Settings>("[network]\nrole = \"root\"\n").is_err());
        assert_eq!(NetworkRole::parse("root"), None);
        for role in [NetworkRole::Master, NetworkRole::Hub, NetworkRole::Leaf] {
            assert_eq!(NetworkRole::parse(role.as_str()), Some(role));
        }
    }

    #[test]
    fn labels_above_the_size_limit_are_refused() {
        // 64자 라벨 하나는 JSON으로 67바이트(따옴표 둘과 쉼표)를 쓴다.
        let label = |i: usize| format!("{i:0>64}");
        let fits = (NETWORK_LABELS_MAX_BYTES - 1) / 67;
        let mut settings = NetworkSettings {
            labels: (0..fits).map(label).collect(),
            ..Default::default()
        };
        assert!(network_labels_bytes(&settings.labels) <= NETWORK_LABELS_MAX_BYTES);
        assert!(settings.validate().is_ok());
        settings.labels.push(label(fits));
        assert!(network_labels_bytes(&settings.labels) > NETWORK_LABELS_MAX_BYTES);
        assert!(settings.validate().is_err());
    }

    #[test]
    fn the_size_matches_the_json_encoding() {
        for labels in [
            vec![],
            vec!["a".to_string()],
            vec!["a".into(), "b.c".into()],
        ] {
            let json = format!(
                "[{}]",
                labels
                    .iter()
                    .map(|label| format!("\"{label}\""))
                    .collect::<Vec<_>>()
                    .join(",")
            );
            assert_eq!(network_labels_bytes(&labels), json.len(), "{json}");
        }
    }

    #[test]
    fn a_bad_label_or_depth_is_refused_and_normalize_restores_the_default() {
        for text in [
            "[network]\nlabels = [\"Upper\"]\n",
            "[network]\nlabels = [\"\"]\n",
            "[network]\nmax_depth = 0\n",
            "[network]\nexclude = [\"\"]\n",
        ] {
            let mut settings: Settings = toml::from_str(text).unwrap();
            assert!(settings.validate_runtime().is_err(), "{text}");
            assert!(settings.normalize().changed, "{text}");
            assert_eq!(settings.network, NetworkSettings::default());
        }
    }
}
