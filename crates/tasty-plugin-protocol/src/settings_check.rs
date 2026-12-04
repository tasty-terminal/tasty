//! 저장 전 설정 검사(`<namespace>.settings_check`)의 요청·응답 형식.
//!
//! 매니페스트 `[contributes.settings_check]`로 검사를 선언한 플러그인은 host 가 `ipc.invoke`로
//! 보내는 이 메서드에 답한다. host 는 응답의 `ok` 하나로 통과·거절을 가르고, 형식이 맞지 않는
//! 응답은 통과로 보지 않는다. 계약 설명은 docs/dev-guide/plugin-development.md 의 설정 검사 절에 있다.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 검사 메서드 이름의 끝 부분. 메서드 이름은 `<namespace>.settings_check`다.
pub const SETTINGS_CHECK_METHOD_SUFFIX: &str = "settings_check";

/// 선언한 namespace 로 검사 메서드 이름을 만든다.
pub fn settings_check_method(namespace: &str) -> String {
    format!("{namespace}.{SETTINGS_CHECK_METHOD_SUFFIX}")
}

/// 검사하는 값의 성격. 응답 `ok`의 뜻을 가른다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsCheckSource {
    /// 아직 저장하지 않은 후보 값. `ok`는 "이 값을 저장해도 된다"이다.
    Candidate,
    /// 이미 저장된 값. `ok`는 "이 저장값에 사용자에게 알릴 문제가 없다"이다.
    Stored,
}

/// host → plugin 요청 params. 값은 `plugin_settings.<plugin_id>`의 키→값 맵이다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsCheckParams {
    /// 검사할 그 플러그인의 설정 전체.
    pub values: BTreeMap<String, serde_json::Value>,
    /// 검사를 시작할 때 host 가 적용 중이던 그 플러그인의 설정 전체. 이전 값과 비교하는 판정의 기준이다.
    pub current: BTreeMap<String, serde_json::Value>,
    /// `current`와 값이 다른 키(삭제 포함). 저장값 검사는 비어 있다.
    pub changed: Vec<String>,
    pub source: SettingsCheckSource,
    /// 응답의 `reason`·`detail`을 쓸 언어 코드. host 화면이 지금 쓰는 언어다.
    pub locale: String,
}

/// 응답의 키별 표시 항목. `key`는 매니페스트 설정 항목의 `storage_key`다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsCheckItem {
    pub key: String,
    /// 플러그인이 정하는 표시용 상태. 판정에 쓰지 않는다.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// plugin → host 응답 result. 모르는 필드는 읽지 않고 허용한다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsCheckResponse {
    pub ok: bool,
    /// `ok=false`면 비어 있지 않아야 한다. 요청 `locale`의 언어로 쓴 평문이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<SettingsCheckItem>,
}

/// 응답을 해석한 판정. 두 `source`가 같은 해석을 쓴다.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsCheckVerdict {
    Passed {
        items: Vec<SettingsCheckItem>,
    },
    Rejected {
        reason: String,
        items: Vec<SettingsCheckItem>,
    },
}

impl SettingsCheckVerdict {
    /// 응답 result 를 판정으로 읽는다. 형식이 맞지 않으면 그 이유를 돌려준다(통과가 아니다).
    pub fn from_result(result: &serde_json::Value) -> Result<Self, String> {
        let response = SettingsCheckResponse::deserialize(result)
            .map_err(|e| format!("malformed settings check response: {e}"))?;
        if response.ok {
            return Ok(Self::Passed {
                items: response.items,
            });
        }
        match response.reason {
            Some(reason) if !reason.trim().is_empty() => Ok(Self::Rejected {
                reason,
                items: response.items,
            }),
            _ => Err("settings check rejected the values without a reason".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn params_serialize_every_field_by_its_wire_name() {
        let params = SettingsCheckParams {
            values: BTreeMap::from([("mode".to_string(), json!("fast"))]),
            current: BTreeMap::from([("mode".to_string(), json!("slow"))]),
            changed: vec!["mode".to_string()],
            source: SettingsCheckSource::Candidate,
            locale: "ko".to_string(),
        };
        assert_eq!(
            serde_json::to_value(&params).unwrap(),
            json!({
                "values": {"mode": "fast"},
                "current": {"mode": "slow"},
                "changed": ["mode"],
                "source": "candidate",
                "locale": "ko",
            })
        );
        assert_eq!(
            serde_json::to_value(SettingsCheckSource::Stored).unwrap(),
            json!("stored")
        );
    }

    #[test]
    fn method_name_joins_the_namespace_and_the_fixed_suffix() {
        assert_eq!(settings_check_method("codex"), "codex.settings_check");
    }

    #[test]
    fn ok_true_passes_and_keeps_items_and_unknown_fields_are_ignored() {
        let verdict = SettingsCheckVerdict::from_result(&json!({
            "ok": true,
            "items": [{"key": "mode", "status": "ok"}],
            "save_allowed": true,
        }))
        .unwrap();
        assert_eq!(
            verdict,
            SettingsCheckVerdict::Passed {
                items: vec![SettingsCheckItem {
                    key: "mode".into(),
                    status: "ok".into(),
                    detail: None,
                }],
            }
        );
    }

    #[test]
    fn ok_false_with_a_reason_is_a_rejection_with_that_reason() {
        let verdict = SettingsCheckVerdict::from_result(&json!({
            "ok": false,
            "reason": "the binary was not found",
            "items": [{"key": "path", "status": "error", "detail": "missing"}],
        }))
        .unwrap();
        assert_eq!(
            verdict,
            SettingsCheckVerdict::Rejected {
                reason: "the binary was not found".into(),
                items: vec![SettingsCheckItem {
                    key: "path".into(),
                    status: "error".into(),
                    detail: Some("missing".into()),
                }],
            }
        );
    }

    #[test]
    fn malformed_answers_are_not_a_verdict() {
        for result in [
            json!({}),
            json!({"ok": "true"}),
            json!({"ok": false}),
            json!({"ok": false, "reason": "  "}),
            json!({"ok": true, "items": [{"key": "mode"}]}),
            json!(null),
        ] {
            assert!(
                SettingsCheckVerdict::from_result(&result).is_err(),
                "{result} must not be read as a verdict"
            );
        }
    }
}
