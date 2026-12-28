//! workspace attach의 `ext` JSON에 대상과 함께 싣는 선택 항목. 대상 키는 tasty-ipc의 `AttachTarget`이 맡는다.
//! 받는 쪽은 모르는 키를 무시하므로 이전 서버는 이 항목 없이 온 요청처럼 다룬다. 반대로 키가 없거나 형식이
//! 다르면 여기서 기본값으로 읽는다. 양보를 밝히지 않은 이전 client는 양보하지 않는 점유자다.

use serde_json::{Map, Value, json};

/// 점유자가 다른 client의 유효한 attach 요청에 자리를 내준다고 밝히는 키.
const YIELD_KEY: &str = "yield";
/// 직전 연결을 잇는 재연결이라고 밝히는 키.
const RESUME_KEY: &str = "resume";
/// 대상을 고른 서버의 인스턴스를 밝히는 키.
const EXPECT_INSTANCE_KEY: &str = "expect_instance";

/// workspace attach 요청의 선택 항목.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachOptions {
    /// 이 연결이 점유한 동안 다른 client가 attach하면 점유를 넘긴다. 연결할 때의 값이 그 연결에 고정된다.
    pub yields: bool,
    /// 이 요청이 잇는 직전 연결. 처음 붙는 요청은 None이다.
    pub resume: Option<ResumeClaim>,
    /// 대상을 고를 때 본 서버의 인스턴스 ID([`parse_instance_id`]). 받은 서버가 다른 인스턴스면 점유를 바꾸기
    /// 전에 거절한다. 대조할 값이 없는 요청은 None이다.
    pub expect_instance: Option<u128>,
}

/// 재연결이 밝히는 직전 연결. 연결 번호는 서버 프로세스마다 1부터 다시 세므로 서버 인스턴스와 함께만 뜻이 있다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResumeClaim {
    /// 직전 연결의 번호.
    pub client: u32,
    /// 그 번호를 발급한 서버의 인스턴스 ID([`parse_instance_id`]).
    pub instance: u128,
    /// 사용자가 직접 요청한 연결이거나 그 연결의 뒤를 잇는 재시도다. 앞서 양보로 끊긴 뒤에도 받아들인다.
    pub explicit: bool,
}

/// 인스턴스 ID(16진수 32자리)를 비교할 값으로 읽는다. 다른 형식이면 None이다.
pub fn parse_instance_id(id: &str) -> Option<u128> {
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u128::from_str_radix(id, 16).ok())
        .flatten()
}

impl AttachOptions {
    /// `ext` 객체에 기본값이 아닌 항목만 더한다.
    pub fn write_into(&self, ext: &mut Map<String, Value>) {
        if self.yields {
            ext.insert(YIELD_KEY.into(), true.into());
        }
        if let Some(resume) = self.resume {
            let mut claim = json!({
                "client": resume.client,
                "instance": format!("{:032x}", resume.instance),
            });
            if resume.explicit {
                claim["explicit"] = true.into();
            }
            ext.insert(RESUME_KEY.into(), claim);
        }
        if let Some(instance) = self.expect_instance {
            ext.insert(
                EXPECT_INSTANCE_KEY.into(),
                format!("{instance:032x}").into(),
            );
        }
    }

    /// 받은 `ext`에서 읽는다. 읽히지 않는 항목은 없는 것으로 친다. 대상이 유효한지는 여기서 보지 않는다.
    pub fn read(ext: Option<&str>) -> Self {
        let Some(value) = ext.and_then(|ext| serde_json::from_str::<Value>(ext).ok()) else {
            return Self::default();
        };
        let flag = |value: &Value| value.as_bool().unwrap_or(false);
        let resume = value.get(RESUME_KEY).and_then(|claim| {
            Some(ResumeClaim {
                client: u32::try_from(claim.get("client")?.as_u64()?).ok()?,
                instance: parse_instance_id(claim.get("instance")?.as_str()?)?,
                explicit: claim.get("explicit").is_some_and(flag),
            })
        });
        Self {
            yields: value.get(YIELD_KEY).is_some_and(flag),
            resume,
            expect_instance: value
                .get(EXPECT_INSTANCE_KEY)
                .and_then(Value::as_str)
                .and_then(parse_instance_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(options: &AttachOptions) -> AttachOptions {
        let mut ext = Map::new();
        ext.insert("target_workspace".into(), 7.into());
        options.write_into(&mut ext);
        AttachOptions::read(Some(&Value::Object(ext).to_string()))
    }

    #[test]
    fn options_survive_a_roundtrip_and_defaults_add_no_key() {
        for explicit in [false, true] {
            for yields in [false, true] {
                for expect_instance in [None, Some(0x0b)] {
                    let options = AttachOptions {
                        yields,
                        resume: Some(ResumeClaim {
                            client: 41,
                            instance: 0x0a,
                            explicit,
                        }),
                        expect_instance,
                    };
                    assert_eq!(roundtrip(&options), options);
                }
            }
        }
        let mut ext = Map::new();
        AttachOptions::default().write_into(&mut ext);
        assert!(ext.is_empty());
    }

    #[test]
    fn missing_or_malformed_options_read_as_a_client_that_does_not_yield() {
        for ext in [
            None,
            Some(r#"{"target_workspace":7}"#),
            Some(r#"{"target_workspace":7,"yield":"true","resume":3}"#),
            Some(r#"{"yield":1,"resume":{"client":-1,"instance":"00"}}"#),
            Some(r#"{"resume":{"client":1,"instance":"+0000000000000000000000000000001"}}"#),
            Some(r#"{"expect_instance":11}"#),
            Some(r#"{"expect_instance":"0b"}"#),
            Some("not json"),
        ] {
            assert_eq!(
                AttachOptions::read(ext),
                AttachOptions::default(),
                "{ext:?}"
            );
        }
    }
}
