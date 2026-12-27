//! 자리의 입력 연결 — 입력 필드 하나를 어디서 채우는지의 선언과 JSON 형식.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use tasty_contract::convert::Conversion;

/// 입력 필드 하나를 채우는 방법.
#[derive(Debug, Clone, PartialEq)]
pub enum InputBinding {
    /// 상수.
    Literal(Value),
    /// 같은 job 의 다른 자리에서 읽은 값. 그 자리 자신이 성공해야 값이 있다.
    FromTask {
        source: BindingSource,
        convert: Option<Conversion>,
    },
    /// 여러 자리 가운데 실제로 성공한 정확히 하나의 값. 모두 끝난 뒤에 고른다.
    OneOf {
        sources: Vec<BindingSource>,
        convert: Option<Conversion>,
    },
    /// 같은 job 의 자리들이 어떻게 끝났는지의 목록. 적은 순서대로 자리마다 레코드 하나다. 실패한
    /// 자리도 담으므로 끝나기만 기다린다.
    RecordsOf { slots: Vec<String> },
    /// `needs` 에 있는 job 의 결과 문서에서 읽은 값. job 이 실패해도 문서는 있다.
    FromJob {
        source: JobSource,
        convert: Option<Conversion>,
    },
    /// 실행 입력에서 읽은 값.
    FromInput {
        source: InputSource,
        convert: Option<Conversion>,
    },
    /// 자원 풀에서 요소 하나를 새로 받는다. 요소 타입 필드만 채운다.
    Take { pool: String, input: Option<Value> },
}

/// 자리에서 읽는 값의 위치. `pointer` 가 비면 값 전체다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingSource {
    /// 자리 id.
    pub from_task: String,
    #[serde(default, skip_serializing_if = "SourceRead::is_output")]
    pub read: SourceRead,
    #[serde(default)]
    pub pointer: String,
}

/// 자리에서 읽는 값의 종류.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRead {
    #[default]
    Output,
    /// 실행이 쓴 agent 세션.
    Session,
    /// 성공한 실행이 쥐고 있던 풀 요소. 받는 자리의 실행이 새 주인이 된다.
    Element,
}

impl SourceRead {
    pub fn is_output(&self) -> bool {
        matches!(self, SourceRead::Output)
    }
}

/// job 결과 문서 안의 위치.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobSource {
    pub from_job: String,
    #[serde(default)]
    pub pointer: String,
}

/// 실행 입력 하나와 그 값 안의 위치.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSource {
    pub from_input: String,
    #[serde(default)]
    pub pointer: String,
}

impl InputSource {
    /// 실행 입력 전체(object) 안에서의 위치.
    pub(crate) fn pointer_in_inputs(&self) -> String {
        format!("/{}{}", escape(&self.from_input), self.pointer)
    }
}

/// JSON Pointer 의 토큰 하나로 쓸 수 있게 바꾼다.
pub(crate) fn escape(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

impl InputBinding {
    /// 값을 읽는 자리. 자리마다의 값이 아니라 끝난 모습을 읽는 `records_of` 는 세지 않는다.
    pub fn sources(&self) -> &[BindingSource] {
        match self {
            InputBinding::FromTask { source, .. } => std::slice::from_ref(source),
            InputBinding::OneOf { sources, .. } => sources,
            _ => &[],
        }
    }

    /// `slot_id` 의 출력을 값으로 읽는가.
    pub(crate) fn reads_output_of(&self, slot_id: &str) -> bool {
        let mut sources = self.sources().iter();
        sources.any(|s| s.read.is_output() && s.from_task == slot_id)
    }

    /// 이 연결 때문에 먼저 끝나야 하는 자리.
    pub fn slots(&self) -> Vec<&str> {
        match self {
            InputBinding::RecordsOf { slots } => slots.iter().map(String::as_str).collect(),
            _ => self
                .sources()
                .iter()
                .map(|s| s.from_task.as_str())
                .collect(),
        }
    }

    pub(crate) fn convert(&self) -> Option<Conversion> {
        match self {
            InputBinding::Literal(_)
            | InputBinding::RecordsOf { .. }
            | InputBinding::Take { .. } => None,
            InputBinding::FromTask { convert, .. }
            | InputBinding::OneOf { convert, .. }
            | InputBinding::FromJob { convert, .. }
            | InputBinding::FromInput { convert, .. } => *convert,
        }
    }

    fn fields(&self) -> Result<Map<String, Value>, serde_json::Error> {
        let mut m = Map::new();
        match self {
            InputBinding::Literal(v) => {
                m.insert("literal".into(), v.clone());
            }
            InputBinding::FromTask { source, .. } => {
                m = object(serde_json::to_value(source)?);
            }
            InputBinding::OneOf { sources, .. } => {
                m.insert("one_of".into(), serde_json::to_value(sources)?);
            }
            InputBinding::RecordsOf { slots } => {
                m.insert("records_of".into(), serde_json::to_value(slots)?);
            }
            InputBinding::FromJob { source, .. } => {
                m = object(serde_json::to_value(source)?);
            }
            InputBinding::FromInput { source, .. } => {
                m = object(serde_json::to_value(source)?);
            }
            InputBinding::Take { pool, input } => {
                m.insert("take".into(), Value::String(pool.clone()));
                if let Some(input) = input {
                    m.insert("input".into(), input.clone());
                }
            }
        }
        if let Some(c) = self.convert() {
            m.insert("convert".into(), serde_json::to_value(c)?);
        }
        Ok(m)
    }

    fn from_fields(mut m: Map<String, Value>) -> Result<Self, String> {
        let convert = match m.remove("convert") {
            None => None,
            Some(v) => Some(read::<Conversion>(v)?),
        };
        let no_convert = |what: &str| match convert {
            Some(_) => Err(format!("a {what} binding takes no 'convert'")),
            None => Ok(()),
        };
        let kinds = [
            "literal",
            "one_of",
            "records_of",
            "from_task",
            "from_job",
            "from_input",
            "take",
        ];
        let Some(kind) = kinds.into_iter().find(|k| m.contains_key(*k)) else {
            return Err(format!("binding needs one of {}", kinds.join(", ")));
        };
        let binding = match kind {
            "from_task" => {
                return Ok(InputBinding::FromTask {
                    source: read(Value::Object(m))?,
                    convert,
                });
            }
            "from_job" => {
                return Ok(InputBinding::FromJob {
                    source: read(Value::Object(m))?,
                    convert,
                });
            }
            "from_input" => {
                return Ok(InputBinding::FromInput {
                    source: read(Value::Object(m))?,
                    convert,
                });
            }
            "one_of" => InputBinding::OneOf {
                sources: read(m.remove(kind).unwrap_or_default())?,
                convert,
            },
            "records_of" => {
                no_convert(kind)?;
                InputBinding::RecordsOf {
                    slots: read(m.remove(kind).unwrap_or_default())?,
                }
            }
            "take" => {
                no_convert(kind)?;
                InputBinding::Take {
                    pool: read(m.remove(kind).unwrap_or_default())?,
                    input: m.remove("input"),
                }
            }
            _ => {
                no_convert(kind)?;
                InputBinding::Literal(m.remove(kind).unwrap_or_default())
            }
        };
        match m.keys().next() {
            Some(k) => Err(format!("unknown binding field '{k}'")),
            None => Ok(binding),
        }
    }
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn read<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

impl Serialize for InputBinding {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let fields = self.fields().map_err(serde::ser::Error::custom)?;
        Value::Object(fields).serialize(s)
    }
}

impl<'de> Deserialize<'de> for InputBinding {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::from_fields(Map::deserialize(d)?).map_err(D::Error::custom)
    }
}
