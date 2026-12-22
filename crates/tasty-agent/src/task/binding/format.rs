//! [`InputBinding`] 의 JSON 형식 — `literal`, `from_task`, `from_job`, `from_input`, `take`,
//! `one_of` 중 하나와 그에 딸린 필드.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use super::*;

impl Serialize for InputBinding {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = Map::new();
        match self {
            InputBinding::Literal(v) => {
                m.insert("literal".into(), v.clone());
            }
            InputBinding::FromTask { source, convert } => {
                m.insert("from_task".into(), Value::String(source.from_task.clone()));
                if !source.read.is_output() {
                    m.insert(
                        "read".into(),
                        serde_json::to_value(source.read).map_err(serde::ser::Error::custom)?,
                    );
                }
                m.insert("pointer".into(), Value::String(source.pointer.clone()));
                if let Some(c) = convert {
                    m.insert(
                        "convert".into(),
                        serde_json::to_value(c).map_err(serde::ser::Error::custom)?,
                    );
                }
            }
            InputBinding::OneOf { sources, convert } => {
                m.insert(
                    "one_of".into(),
                    serde_json::to_value(sources).map_err(serde::ser::Error::custom)?,
                );
                if let Some(c) = convert {
                    m.insert(
                        "convert".into(),
                        serde_json::to_value(c).map_err(serde::ser::Error::custom)?,
                    );
                }
            }
            InputBinding::FromJob { source, convert } => {
                m.insert("from_job".into(), Value::String(source.from_job.clone()));
                m.insert("pointer".into(), Value::String(source.pointer.clone()));
                if let Some(c) = convert {
                    m.insert(
                        "convert".into(),
                        serde_json::to_value(c).map_err(serde::ser::Error::custom)?,
                    );
                }
            }
            InputBinding::FromInput { source, convert } => {
                m.insert(
                    "from_input".into(),
                    Value::String(source.from_input.clone()),
                );
                if !source.pointer.is_empty() {
                    m.insert("pointer".into(), Value::String(source.pointer.clone()));
                }
                if let Some(c) = convert {
                    m.insert(
                        "convert".into(),
                        serde_json::to_value(c).map_err(serde::ser::Error::custom)?,
                    );
                }
            }
            InputBinding::Take { request } => {
                m.insert("take".into(), Value::String(request.take.clone()));
                if let Some(input) = &request.input {
                    m.insert("input".into(), input.clone());
                }
            }
        }
        Value::Object(m).serialize(s)
    }
}

impl<'de> Deserialize<'de> for InputBinding {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut m = Map::<String, Value>::deserialize(d)?;
        let convert = match m.remove("convert") {
            None => None,
            Some(v) => Some(serde_json::from_value::<Conversion>(v).map_err(D::Error::custom)?),
        };
        let binding = if let Some(v) = m.remove("literal") {
            if convert.is_some() {
                return Err(D::Error::custom("a literal binding takes no 'convert'"));
            }
            InputBinding::Literal(v)
        } else if let Some(v) = m.remove("one_of") {
            let sources: Vec<BindingSource> =
                serde_json::from_value(v).map_err(D::Error::custom)?;
            InputBinding::OneOf { sources, convert }
        } else if let Some(v) = m.remove("from_task") {
            let Value::String(from_task) = v else {
                return Err(D::Error::custom("'from_task' must be a task id string"));
            };
            let pointer = take_pointer::<D>(&mut m)?;
            let read = match m.remove("read") {
                None => SourceRead::Output,
                Some(v) => serde_json::from_value(v).map_err(D::Error::custom)?,
            };
            InputBinding::FromTask {
                source: BindingSource {
                    from_task,
                    read,
                    pointer,
                },
                convert,
            }
        } else if let Some(v) = m.remove("from_job") {
            let Value::String(from_job) = v else {
                return Err(D::Error::custom("'from_job' must be a job id string"));
            };
            let pointer = take_pointer::<D>(&mut m)?;
            InputBinding::FromJob {
                source: JobSource { from_job, pointer },
                convert,
            }
        } else if let Some(v) = m.remove("from_input") {
            let Value::String(from_input) = v else {
                return Err(D::Error::custom(
                    "'from_input' must be a workflow input name",
                ));
            };
            let pointer = take_pointer::<D>(&mut m)?;
            InputBinding::FromInput {
                source: InputSource {
                    from_input,
                    pointer,
                },
                convert,
            }
        } else if let Some(v) = m.remove("take") {
            let Value::String(take) = v else {
                return Err(D::Error::custom("'take' must be a pool name"));
            };
            if convert.is_some() {
                return Err(D::Error::custom("a take binding takes no 'convert'"));
            }
            InputBinding::Take {
                request: crate::pool::TakeRequest {
                    take,
                    input: m.remove("input"),
                },
            }
        } else {
            return Err(D::Error::custom(
                "binding needs one of 'literal', 'from_task', 'from_job', 'from_input', \
                 'take' or 'one_of'",
            ));
        };
        if let Some(k) = m.keys().next() {
            return Err(D::Error::custom(format!("unknown binding field '{k}'")));
        }
        Ok(binding)
    }
}

fn take_pointer<'de, D: Deserializer<'de>>(m: &mut Map<String, Value>) -> Result<String, D::Error> {
    match m.remove("pointer") {
        None => Ok(String::new()),
        Some(Value::String(p)) => Ok(p),
        Some(_) => Err(D::Error::custom("'pointer' must be a string")),
    }
}
