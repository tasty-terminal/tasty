//! 자원 풀 정의 — 사용자가 한 자원에 대해 등록한 생성·읽기·갱신·삭제 스크립트.
//!
//! 풀은 이름 하나와 요소 목록을 가진다. 요소는 값이 있는 자원 하나다(예: 작업 폴더의 경로). Tasty 는
//! 자원이 무엇인지 모른다. 빈 요소를 고르고, 요소가 누구에게 이어져 있는지 기억하고, 반납을 받을 뿐이다.
//! 요소를 만들고·고치고·치우는 일은 등록한 스크립트가 한다. 등록하지 않은 동작은 그 풀에 없다. 개수
//! 제한도 스크립트가 정한다(읽기만 등록하면 읽기가 내놓는 요소 안에서만 배정한다).
//!
//! 정의는 머신 단위로 데이터 홈의 `pools/<이름>.json` 파일 하나다. 이 모듈은 정의의 형식·검증·파일
//! 읽기와 스크립트 입출력 문서, 그리고 task 가 요소를 받는 요청의 형식을 다룬다. 스크립트 실행과 배정
//! 표는 호스트 쪽 관리자가 맡는다.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tasty_utils::local_path::LocalPathExt as _;

/// 풀 이름의 길이 상한. 이름은 파일 이름이 된다.
pub const MAX_POOL_NAME_LEN: usize = 64;
/// 스크립트 `timeout_ms` 상한(24시간). 유한한 제한만 받는다.
pub const MAX_POOL_SCRIPT_TIMEOUT_MS: u64 = 86_400_000;
/// 데이터 홈 아래 정의 폴더 이름.
pub const POOLS_DIR: &str = "pools";

/// 스크립트 하나. 셸을 거치지 않고 직접 실행한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolScript {
    /// 실행 파일과 인자.
    pub command: Vec<String>,
    /// 작업 디렉터리. 생략하면 호스트 프로세스의 디렉터리다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// 실행 제한. 기본값이 없다. 넘기면 프로세스 묶음을 끝내고 실패로 본다.
    pub timeout_ms: u64,
}

/// 요소 하나. `value` 는 요소를 받은 쪽에 넘기는 값(예: 경로)이다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolElement {
    pub id: String,
    #[serde(default)]
    pub value: Value,
    /// 이 요소는 풀이 있는 머신에서만 쓸 수 있다(그 머신의 경로 등). 이 요소를 받은 task 는 다른 머신에
    /// 맡기지 않는다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_machine: bool,
}

/// 풀 정의.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolDef {
    pub name: String,
    /// 읽기 스크립트가 없을 때의 고정 요소 목록.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elements: Option<Vec<PoolElement>>,
    /// 삭제 스크립트가 요소를 줄이는 기준 개수. 이보다 많을 때만 반납된 요소를 나중에 만든 것부터 지운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<u32>,
    /// 빈 요소가 없을 때 하나를 만든다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create: Option<PoolScript>,
    /// 지금 있는 요소 목록을 내놓는다. 등록하면 이 출력이 요소 목록의 정본이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<PoolScript>,
    /// 배정할 요소를 요청에 맞게 준비한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<PoolScript>,
    /// 기준 개수를 넘는 반납된 요소를 지운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete: Option<PoolScript>,
}

/// 정의를 읽거나 검사하다 난 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PoolDefError {
    /// 데이터 홈을 정할 수 없다.
    NoHome,
    /// 이름이 `[a-z0-9_-]` 1~64자가 아니다.
    BadName(String),
    /// 그 이름의 정의 파일이 없다.
    NotFound(String),
    /// 파일을 읽지 못했다.
    Io(String),
    /// 형식이나 내용이 맞지 않는다.
    Invalid(String),
}

impl std::fmt::Display for PoolDefError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PoolDefError::NoHome => f.write_str("the data home could not be determined"),
            PoolDefError::BadName(name) => write!(
                f,
                "invalid pool name '{name}' (expected 1..={MAX_POOL_NAME_LEN} of [a-z0-9_-])"
            ),
            PoolDefError::NotFound(name) => {
                write!(f, "pool '{name}' is not defined on this machine")
            }
            PoolDefError::Io(e) => write!(f, "pool definition could not be read: {e}"),
            PoolDefError::Invalid(e) => write!(f, "invalid pool definition: {e}"),
        }
    }
}

impl std::error::Error for PoolDefError {}

/// 풀 이름으로 쓸 수 있는가.
pub fn valid_pool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_POOL_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// 정의 폴더. 데이터 홈을 정할 수 없으면 없다.
pub fn pools_dir() -> Option<PathBuf> {
    tasty_utils::path::tasty_home().map(|home| home.join_local(POOLS_DIR))
}

/// `dir` 안에서 그 이름의 정의 파일 경로.
pub fn def_path(dir: &Path, name: &str) -> PathBuf {
    dir.join_local(format!("{name}.json"))
}

impl PoolDef {
    /// JSON 값을 정의로 읽고 검사한다.
    pub fn from_value(value: Value) -> Result<Self, PoolDefError> {
        let def: PoolDef =
            serde_json::from_value(value).map_err(|e| PoolDefError::Invalid(e.to_string()))?;
        def.check()?;
        Ok(def)
    }

    /// `dir` 에서 그 이름의 정의를 읽는다. 파일 안의 이름은 파일 이름과 같아야 한다.
    pub fn load(dir: &Path, name: &str) -> Result<Self, PoolDefError> {
        if !valid_pool_name(name) {
            return Err(PoolDefError::BadName(name.to_string()));
        }
        let path = def_path(dir, name);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(PoolDefError::NotFound(name.to_string()));
            }
            Err(e) => return Err(PoolDefError::Io(format!("{}: {e}", path.display()))),
        };
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| PoolDefError::Invalid(format!("{}: {e}", path.display())))?;
        let def = Self::from_value(value)?;
        if def.name != name {
            return Err(PoolDefError::Invalid(format!(
                "{} declares the name '{}'",
                path.display(),
                def.name
            )));
        }
        Ok(def)
    }

    /// `dir` 에 정의 파일이 있는 풀 이름. 폴더가 없으면 비어 있다.
    pub fn names_in(dir: &Path) -> Result<Vec<String>, PoolDefError> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(PoolDefError::Io(format!("{}: {e}", dir.display()))),
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                let stem = name.strip_suffix(".json")?;
                valid_pool_name(stem).then(|| stem.to_string())
            })
            .collect();
        names.sort();
        Ok(names)
    }

    /// 형식 검사. 요소의 출처는 읽기 스크립트와 고정 목록 가운데 정확히 하나다. 만들고 지우는 스크립트는
    /// 목록의 정본인 읽기 스크립트가 있어야 뜻이 있다.
    pub fn check(&self) -> Result<(), PoolDefError> {
        let invalid = |message: String| Err(PoolDefError::Invalid(message));
        if !valid_pool_name(&self.name) {
            return Err(PoolDefError::BadName(self.name.clone()));
        }
        for (key, script) in self.scripts() {
            if script.command.first().is_none_or(String::is_empty) {
                return invalid(format!("'{key}' command needs an executable"));
            }
            if script.timeout_ms == 0 || script.timeout_ms > MAX_POOL_SCRIPT_TIMEOUT_MS {
                return invalid(format!(
                    "'{key}' timeout_ms must be 1..={MAX_POOL_SCRIPT_TIMEOUT_MS}"
                ));
            }
        }
        match (self.read.is_some(), self.elements.is_some()) {
            (true, false) | (false, true) => {}
            (false, false) => return invalid("needs one of 'read' or 'elements'".into()),
            (true, true) => return invalid("'read' and 'elements' exclude each other".into()),
        }
        if self.read.is_none() {
            if self.create.is_some() {
                return invalid("'create' needs 'read' to list what it made".into());
            }
            if self.delete.is_some() {
                return invalid("'delete' needs 'read' to list what is left".into());
            }
        }
        match (&self.delete, self.baseline) {
            (Some(_), None) => return invalid("'delete' needs 'baseline'".into()),
            (None, Some(_)) => return invalid("'baseline' needs 'delete'".into()),
            _ => {}
        }
        if let Some(elements) = &self.elements {
            check_elements(elements).map_err(PoolDefError::Invalid)?;
        }
        Ok(())
    }

    /// 등록한 스크립트와 그 키.
    pub fn scripts(&self) -> impl Iterator<Item = (&'static str, &PoolScript)> {
        [
            ("create", &self.create),
            ("read", &self.read),
            ("update", &self.update),
            ("delete", &self.delete),
        ]
        .into_iter()
        .filter_map(|(key, script)| script.as_ref().map(|s| (key, s)))
    }

    /// 배정하는 동안 스크립트를 실행하는가.
    pub fn runs_scripts(&self) -> bool {
        self.scripts().next().is_some()
    }
}

fn check_elements(elements: &[PoolElement]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for element in elements {
        if element.id.is_empty() {
            return Err("an element needs a non-empty id".into());
        }
        if !seen.insert(element.id.as_str()) {
            return Err(format!(
                "element id '{}' appears more than once",
                element.id
            ));
        }
    }
    Ok(())
}

/// 스크립트의 stdin 문서. `action` 은 `create`·`read`·`update`·`delete` 다.
pub fn script_input(
    pool: &str,
    action: &str,
    element: Option<&PoolElement>,
    input: Option<&Value>,
) -> Value {
    let mut doc = json!({"pool": pool, "action": action});
    if let Some(element) = element {
        doc["element"] = json!(element);
    }
    if let Some(input) = input {
        doc["input"] = input.clone();
    }
    doc
}

/// 읽기 스크립트의 stdout 을 요소 목록으로 읽는다. `[{id, value}]` 이어야 한다.
pub fn parse_read_output(stdout: &str) -> Result<Vec<PoolElement>, String> {
    let elements: Vec<PoolElement> = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("'read' must print a JSON array of {{id, value}}: {e}"))?;
    check_elements(&elements)?;
    Ok(elements)
}

/// 생성 스크립트의 stdout 을 읽는다. 만든 요소 하나이거나, 더 만들 수 없다는 뜻의 `null` 이다.
pub fn parse_create_output(stdout: &str) -> Result<Option<PoolElement>, String> {
    let made: Option<PoolElement> = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("'create' must print one JSON {{id, value}} or null: {e}"))?;
    if made.as_ref().is_some_and(|element| element.id.is_empty()) {
        return Err("'create' printed an element with an empty id".into());
    }
    Ok(made)
}

/// 풀에서 요소 하나를 받으라는 요청. 입력 binding 의 `take` 와 요소 타입 workflow 입력의 값이 이 모양이다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TakeRequest {
    /// 요소를 받을 풀.
    pub take: String,
    /// 갱신·생성 스크립트에 넘길 요청 입력.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
}

/// 터미널이 이미 받아 둔 요소.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldRef {
    pub pool: String,
    pub id: String,
}

/// 요소 타입 workflow 입력에 주는 값. 풀에서 새로 받으라는 요청이거나, 터미널이 받아 둔 요소다.
#[derive(Debug, Clone, PartialEq)]
pub enum ElementSource {
    Take(TakeRequest),
    Held(HeldRef),
}

impl ElementSource {
    /// workflow 입력 값을 읽는다. `{"take": "<풀>", "input"?: …}` 이거나 `{"held": {"pool", "id"}}` 다.
    pub fn from_value(value: &Value) -> Result<Self, String> {
        let shape = || {
            "a pool element input takes {\"take\": \"<pool>\", \"input\"?: ...} or \
             {\"held\": {\"pool\": \"<pool>\", \"id\": \"<element id>\"}}"
                .to_string()
        };
        let fields = value.as_object().ok_or_else(shape)?;
        let source = match fields.get("held") {
            Some(held) if fields.len() == 1 => {
                ElementSource::Held(serde_json::from_value(held.clone()).map_err(|_| shape())?)
            }
            Some(_) => return Err(shape()),
            None => {
                ElementSource::Take(serde_json::from_value(value.clone()).map_err(|_| shape())?)
            }
        };
        if !valid_pool_name(source.pool()) {
            return Err(PoolDefError::BadName(source.pool().to_string()).to_string());
        }
        Ok(source)
    }

    /// 요소가 속한 풀.
    pub fn pool(&self) -> &str {
        match self {
            ElementSource::Take(request) => &request.take,
            ElementSource::Held(held) => &held.pool,
        }
    }
}

/// task 에 이어진 요소의 문서. 입력 값으로 들어가는 모양이다.
pub fn element_document(pool: &str, element: &PoolElement) -> Value {
    let mut doc = json!({"pool": pool, "id": element.id, "value": element.value});
    if element.same_machine {
        doc["same_machine"] = json!(true);
    }
    doc
}

/// 없어진 표기를 쓴 metadata 를 거절하는 이유. 쓰지 않았으면 없다.
pub fn removed_gate_reason(metadata: &Value) -> Option<String> {
    ["lease", "semaphore", "holder"]
        .into_iter()
        .find(|key| metadata.get(key).is_some())
        .map(|key| {
            format!(
                "metadata.{key} is no longer supported: take a resource pool element through an \
                 input of type pool_element, and count concurrent runs with \
                 metadata.resources.limits"
            )
        })
}

/// 자원을 바로 받지 못할 때 task 가 고른 정책(`metadata.on_unavailable`). 풀 요소와 예산·이름 붙인
/// 한도에 같이 쓴다. 정의가 잘못된 요청은 정책과 상관없이 바로 실패한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnavailablePolicy {
    /// 받을 때까지 기다린다.
    #[default]
    Wait,
    /// 기다리기 시작한 뒤 이 시간이 지나면 실패한다.
    WaitFor(u64),
    /// 바로 실패한다.
    Fail,
}

/// 정책을 적는 metadata 키.
pub const ON_UNAVAILABLE_KEY: &str = "on_unavailable";

impl UnavailablePolicy {
    /// task metadata 에서 읽는다. 적지 않았으면 기다린다.
    pub fn from_metadata(metadata: &Value) -> Result<Self, String> {
        let bad = || {
            format!(
                "metadata.{ON_UNAVAILABLE_KEY} must be \"wait\", \"fail\" or \
                 {{\"wait_ms\": <milliseconds>}}"
            )
        };
        match metadata.get(ON_UNAVAILABLE_KEY) {
            None | Some(Value::Null) => Ok(Self::Wait),
            Some(Value::String(s)) if s == "wait" => Ok(Self::Wait),
            Some(Value::String(s)) if s == "fail" => Ok(Self::Fail),
            Some(Value::Object(m)) if m.len() == 1 => m
                .get("wait_ms")
                .and_then(Value::as_u64)
                .map(Self::WaitFor)
                .ok_or_else(bad),
            Some(_) => Err(bad()),
        }
    }

    /// `waited_ms` 동안 기다린 요청이 더 기다리는가.
    pub fn keeps_waiting(self, waited_ms: u64) -> bool {
        match self {
            Self::Wait => true,
            Self::WaitFor(limit) => waited_ms < limit,
            Self::Fail => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script() -> Value {
        json!({"command": ["sh", "-c", "true"], "timeout_ms": 1000})
    }

    fn invalid(value: Value) -> String {
        match PoolDef::from_value(value) {
            Err(e) => e.to_string(),
            Ok(def) => panic!("expected a rejection, got {def:?}"),
        }
    }

    #[test]
    fn the_unavailable_policy_is_wait_fail_or_a_time_limit() {
        let read = |v: Value| UnavailablePolicy::from_metadata(&v);
        assert_eq!(read(json!({})), Ok(UnavailablePolicy::Wait));
        assert_eq!(
            read(json!({"on_unavailable": "wait"})),
            Ok(UnavailablePolicy::Wait)
        );
        assert_eq!(
            read(json!({"on_unavailable": "fail"})),
            Ok(UnavailablePolicy::Fail)
        );
        assert_eq!(
            read(json!({"on_unavailable": {"wait_ms": 500}})),
            Ok(UnavailablePolicy::WaitFor(500))
        );
        for bad in [
            json!("later"),
            json!({"wait_ms": "1"}),
            json!({"wait_ms": 1, "x": 1}),
            json!(3),
        ] {
            assert!(read(json!({"on_unavailable": bad})).is_err());
        }
        assert!(UnavailablePolicy::Wait.keeps_waiting(u64::MAX));
        assert!(!UnavailablePolicy::Fail.keeps_waiting(0));
        assert!(UnavailablePolicy::WaitFor(10).keeps_waiting(9));
        assert!(!UnavailablePolicy::WaitFor(10).keeps_waiting(10));
    }

    #[test]
    fn a_read_only_pool_and_a_fixed_list_are_accepted() {
        let read = PoolDef::from_value(json!({"name": "wt", "read": script()})).unwrap();
        assert!(read.runs_scripts());
        assert_eq!(read.elements, None);

        let fixed = PoolDef::from_value(json!({
            "name": "one",
            "elements": [{"id": "db", "value": "/srv/db", "same_machine": true}, {"id": "b"}]
        }))
        .unwrap();
        assert!(!fixed.runs_scripts());
        let elements = fixed.elements.unwrap();
        assert_eq!(elements[0].value, json!("/srv/db"));
        assert!(elements[0].same_machine);
        assert!(!elements[1].same_machine);
    }

    #[test]
    fn the_element_source_must_be_exactly_one() {
        assert!(invalid(json!({"name": "p"})).contains("needs one of"));
        assert!(
            invalid(json!({"name": "p", "elements": [], "read": script()})).contains("exclude")
        );
        // 값이 없는 자리 수는 풀이 아니라 이름 붙인 한도로 센다.
        assert!(invalid(json!({"name": "p", "count": 2})).contains("unknown field"));
    }

    #[test]
    fn create_and_delete_need_read_and_delete_needs_a_baseline() {
        assert!(
            invalid(json!({"name": "p", "elements": [], "create": script()}))
                .contains("'create' needs")
        );
        assert!(
            invalid(json!({"name": "p", "elements": [], "delete": script(), "baseline": 1}))
                .contains("'delete' needs 'read'")
        );
        assert!(
            invalid(json!({"name": "p", "read": script(), "delete": script()}))
                .contains("'delete' needs 'baseline'")
        );
        assert!(
            invalid(json!({"name": "p", "read": script(), "baseline": 2}))
                .contains("'baseline' needs 'delete'")
        );
        PoolDef::from_value(json!({
            "name": "p", "read": script(), "create": script(), "update": script(),
            "delete": script(), "baseline": 2
        }))
        .unwrap();
    }

    #[test]
    fn a_script_needs_an_executable_and_a_finite_timeout() {
        assert!(
            invalid(json!({"name": "p", "read": {"command": [], "timeout_ms": 5}}))
                .contains("executable")
        );
        assert!(
            invalid(json!({"name": "p", "read": {"command": ["x"], "timeout_ms": 0}}))
                .contains("timeout_ms")
        );
        // 시한에는 기본값이 없다.
        assert!(invalid(json!({"name": "p", "read": {"command": ["x"]}})).contains("timeout_ms"));
        assert!(
            invalid(
                json!({"name": "p", "read": {"command": ["x"], "timeout_ms": 5, "shell": true}})
            )
            .contains("unknown field")
        );
    }

    #[test]
    fn names_and_element_ids_are_checked() {
        assert!(matches!(
            PoolDef::from_value(json!({"name": "Bad Name", "elements": []})),
            Err(PoolDefError::BadName(_))
        ));
        assert!(
            invalid(json!({"name": "p", "elements": [{"id": "a"}, {"id": "a"}]}))
                .contains("more than once")
        );
        assert!(invalid(json!({"name": "p", "elements": [{"id": ""}]})).contains("non-empty"));
    }

    #[test]
    fn a_definition_is_loaded_by_its_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let fixed = json!({"name": "slots", "elements": [{"id": "a"}, {"id": "b"}]}).to_string();
        std::fs::write(def_path(dir.path(), "slots"), &fixed).unwrap();
        std::fs::write(def_path(dir.path(), "other"), &fixed).unwrap();
        std::fs::write(dir.path().join_local("notes.txt"), "x").unwrap();
        std::fs::write(dir.path().join_local(".assignments.json"), "{}").unwrap();
        let loaded = PoolDef::load(dir.path(), "slots").unwrap();
        assert_eq!(loaded.elements.map(|e| e.len()), Some(2));
        assert!(matches!(
            PoolDef::load(dir.path(), "other"),
            Err(PoolDefError::Invalid(_))
        ));
        assert_eq!(
            PoolDef::load(dir.path(), "missing"),
            Err(PoolDefError::NotFound("missing".into()))
        );
        assert!(matches!(
            PoolDef::load(dir.path(), "../x"),
            Err(PoolDefError::BadName(_))
        ));
        assert_eq!(PoolDef::names_in(dir.path()).unwrap(), ["other", "slots"]);
        assert!(
            PoolDef::names_in(&dir.path().join_local("absent"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn script_outputs_are_parsed() {
        let elements =
            parse_read_output(" [{\"id\":\"a\",\"value\":\"/a\"},{\"id\":\"b\"}]\n").unwrap();
        assert_eq!(elements[0].value, json!("/a"));
        assert_eq!(elements[1].value, Value::Null);
        assert!(parse_read_output("[{\"id\":\"a\"},{\"id\":\"a\"}]").is_err());
        assert!(parse_read_output("not json").is_err());
        assert_eq!(parse_create_output("null").unwrap(), None);
        assert_eq!(
            parse_create_output("{\"id\":\"n\",\"value\":1}")
                .unwrap()
                .unwrap()
                .id,
            "n"
        );
        assert!(parse_create_output("").is_err());
        assert!(parse_create_output("{\"id\":\"\"}").is_err());
    }

    #[test]
    fn the_script_input_names_the_action_element_and_request_input() {
        let element = PoolElement {
            id: "a".into(),
            value: json!("/a"),
            same_machine: false,
        };
        assert_eq!(
            script_input("wt", "read", None, None),
            json!({"pool": "wt", "action": "read"})
        );
        assert_eq!(
            script_input(
                "wt",
                "update",
                Some(&element),
                Some(&json!({"branch": "x"}))
            ),
            json!({
                "pool": "wt", "action": "update",
                "element": {"id": "a", "value": "/a"}, "input": {"branch": "x"}
            })
        );
    }

    #[test]
    fn an_element_input_value_is_a_take_request_or_a_held_element() {
        assert_eq!(
            ElementSource::from_value(&json!({"take": "wt", "input": {"branch": "x"}})),
            Ok(ElementSource::Take(TakeRequest {
                take: "wt".into(),
                input: Some(json!({"branch": "x"})),
            }))
        );
        assert_eq!(
            ElementSource::from_value(&json!({"held": {"pool": "wt", "id": "wt-1"}})),
            Ok(ElementSource::Held(HeldRef {
                pool: "wt".into(),
                id: "wt-1".into(),
            }))
        );
        for bad in [
            json!("wt"),
            json!({"take": "wt", "holder": "x"}),
            json!({"held": {"pool": "wt"}}),
            json!({"held": {"pool": "wt", "id": "a"}, "take": "wt"}),
            json!({"take": "Bad Name"}),
        ] {
            assert!(ElementSource::from_value(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_element_document_carries_the_pool_and_the_machine_mark() {
        let mut element = PoolElement {
            id: "wt-1".into(),
            value: json!("/src/wt-1"),
            same_machine: false,
        };
        assert_eq!(
            element_document("wt", &element),
            json!({"pool": "wt", "id": "wt-1", "value": "/src/wt-1"})
        );
        element.same_machine = true;
        assert_eq!(
            element_document("wt", &element)["same_machine"],
            json!(true)
        );
    }

    #[test]
    fn removed_gates_are_named_in_the_reason() {
        for key in ["lease", "semaphore", "holder"] {
            let reason = removed_gate_reason(&json!({key: {"name": "x"}})).unwrap();
            assert!(reason.contains("no longer supported"), "{reason}");
            assert!(reason.contains(key), "{reason}");
        }
        assert_eq!(
            removed_gate_reason(&json!({"resources": {"cpu": "1"}})),
            None
        );
    }
}
