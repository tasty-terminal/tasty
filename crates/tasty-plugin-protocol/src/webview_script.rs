//! 소유 플러그인의 HTML에서 재사용하는 스크립트. 지원 여부는 호출 결과로 판별한다.
use serde::{Deserialize, Serialize};

pub const METHOD_WEBVIEW_SET_SCRIPT: &str = "webview.set_script";
pub const MAX_WEBVIEW_SCRIPT_NAME: usize = 64;
pub const MAX_WEBVIEW_SCRIPT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_WEBVIEW_SCRIPTS: usize = 4;
pub const MAX_WEBVIEW_SCRIPT_TOTAL_BYTES: usize = 16 * 1024 * 1024;

pub fn valid_script_name(name: &str) -> bool {
    name.len() <= MAX_WEBVIEW_SCRIPT_NAME
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebviewSetScriptParams {
    pub surface_id: u32,
    pub name: String,
    /// null은 해제다. 필드를 빠뜨린 요청이 등록을 지우지 않게 한다.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub source: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebviewScriptRegistered {
    pub url: String,
    /// UTF-8 바이트 수.
    pub bytes: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn set_script_requires_explicit_null_to_remove() {
        for source in [Some("문서".to_owned()), None] {
            let params = WebviewSetScriptParams {
                surface_id: 5,
                name: "a.js".into(),
                source,
            };
            let value = to_value(&params).unwrap();
            assert_eq!(
                value,
                json!({"surface_id":5,"name":"a.js","source":params.source})
            );
            assert_eq!(from_value::<WebviewSetScriptParams>(value).unwrap(), params);
        }
        for bad in [
            json!({"surface_id":5,"name":"a.js"}),
            json!({"surface_id":5,"name":"a.js","source":false}),
        ] {
            assert!(from_value::<WebviewSetScriptParams>(bad).is_err());
        }
        let registered = WebviewScriptRegistered {
            url: "opaque".into(),
            bytes: 6,
        };
        assert_eq!(
            from_value::<WebviewScriptRegistered>(to_value(&registered).unwrap()).unwrap(),
            registered
        );
    }
}
