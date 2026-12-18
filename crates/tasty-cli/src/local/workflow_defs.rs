//! 저장한 workflow 정의. 데이터 홈의 `workflows/<이름>/<버전>.json` 에 파일로 둔다.
//!
//! 정의는 그 자체로 무엇을 실행할지 완결되므로 파일 하나가 공유 단위다. 사람이 열어 고치거나 다른
//! 곳에서 받은 파일을 같은 자리에 두면 그대로 목록에 나오고 실행할 수 있다. 저장·목록·삭제는 이
//! 폴더만 다루고 호스트와 통신하지 않는다. 실행은 파일을 읽어 `agent.workflow_submit` 으로 보낸다.

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tasty_utils::local_path::LocalPathExt as _;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::dispatch::{ClientCommand, ClientCtx};

/// 이름과 버전의 길이 상한.
const MAX_PART_LEN: usize = 64;
/// 정의에 버전이 없을 때 쓰는 버전.
const DEFAULT_VERSION: &str = "1";

/// 정의 저장 폴더. 데이터 홈을 정할 수 없으면 없다.
pub fn library_dir() -> Option<PathBuf> {
    tasty_utils::path::tasty_home().map(|home| home.join_local("workflows"))
}

fn library() -> Result<PathBuf> {
    match library_dir() {
        Some(dir) => Ok(dir),
        None => bail!("{}", tasty_i18n::t("cli.agent.workflow_def_no_home")),
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PART_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// 버전은 파일 이름이 된다. 경로 구분자와 `..` 를 만들 수 없는 문자만 받는다.
fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= MAX_PART_LEN
        && !version.starts_with('.')
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

fn check(name: &str, version: Option<&str>) -> Result<()> {
    if !valid_name(name) {
        bail!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.workflow_def_bad_name", name)
        );
    }
    if let Some(version) = version
        && !valid_version(version)
    {
        bail!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.workflow_def_bad_version", version)
        );
    }
    Ok(())
}

/// `이름[@버전]` 을 나눈다.
pub fn split_reference(reference: &str) -> (&str, Option<&str>) {
    match reference.split_once('@') {
        Some((name, version)) => (name, Some(version)),
        None => (reference, None),
    }
}

/// 저장된 버전 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    pub name: String,
    pub version: String,
    pub path: PathBuf,
    saved: SystemTime,
}

/// 정의를 저장한다. 이름과 버전은 인자가 먼저이고 없으면 정의의 `name`·`version` 이다. 저장한
/// 파일에는 그 이름과 버전을 적는다. 같은 버전이 있으면 덮어쓴다.
pub fn save(
    root: &Path,
    definition: &Value,
    name: Option<&str>,
    version: Option<&str>,
) -> Result<Stored> {
    let Some(fields) = definition.as_object() else {
        bail!("{}", tasty_i18n::t("cli.agent.workflow_def_not_object"));
    };
    let from = |key: &str| fields.get(key).and_then(Value::as_str);
    let Some(name) = name.or_else(|| from("name")) else {
        bail!("{}", tasty_i18n::t("cli.agent.workflow_def_no_name"));
    };
    let version = version
        .or_else(|| from("version"))
        .unwrap_or(DEFAULT_VERSION);
    check(name, Some(version))?;
    let mut stored = fields.clone();
    stored.insert("name".into(), json!(name));
    stored.insert("version".into(), json!(version));
    let dir = root.join_local(name);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join_local(format!("{version}.json"));
    let text = serde_json::to_string_pretty(&Value::Object(stored))?;
    // 옆에 쓰고 바꿔 넣어, 쓰다 끊겨도 읽는 쪽이 반쪽 파일을 보지 않는다.
    let partial = dir.join_local(format!(".{version}.json.partial"));
    std::fs::write(&partial, text + "\n")?;
    std::fs::rename(&partial, &path)?;
    Ok(Stored {
        name: name.to_string(),
        version: version.to_string(),
        saved: tasty_utils::time::now_system(),
        path,
    })
}

/// 이름 하나의 저장된 버전. 오래 저장한 것부터다(마지막이 가장 최근).
fn versions(root: &Path, name: &str) -> Vec<Stored> {
    let mut out: Vec<Stored> = std::fs::read_dir(root.join_local(name))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let version = path
                .file_name()?
                .to_str()?
                .strip_suffix(".json")?
                .to_string();
            let saved = entry.metadata().ok()?.modified().ok()?;
            valid_version(&version).then(|| Stored {
                name: name.to_string(),
                version,
                path,
                saved,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.saved
            .cmp(&b.saved)
            .then_with(|| a.version.cmp(&b.version))
    });
    out
}

/// 저장된 정의 전체. 이름 순이고 이름 안에서는 오래 저장한 것부터다.
pub fn list(root: &Path) -> Vec<Stored> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| valid_name(name))
        .collect();
    names.sort();
    names.iter().flat_map(|name| versions(root, name)).collect()
}

/// `이름[@버전]` 이 가리키는 저장본. 버전을 생략하면 가장 최근에 저장한 것이다.
pub fn resolve(root: &Path, reference: &str) -> Result<Stored> {
    let (name, version) = split_reference(reference);
    check(name, version)?;
    let all = versions(root, name);
    let found = match version {
        Some(version) => all.into_iter().find(|s| s.version == version),
        None => all.into_iter().next_back(),
    };
    match found {
        Some(stored) => Ok(stored),
        None => bail!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.workflow_def_not_found", reference)
        ),
    }
}

/// 저장본을 지운다. `이름@버전` 은 그 버전만, `all` 이면 그 이름의 모든 버전을 지운다. 버전 없이
/// `all` 도 아니면 지우지 않는다.
pub fn delete(root: &Path, reference: &str, all: bool) -> Result<Vec<Stored>> {
    let (name, version) = split_reference(reference);
    check(name, version)?;
    let targets = match (version, all) {
        (Some(_), _) => vec![resolve(root, reference)?],
        (None, true) => versions(root, name),
        (None, false) => bail!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.workflow_def_delete_needs_version", name)
        ),
    };
    if targets.is_empty() {
        bail!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.workflow_def_not_found", reference)
        );
    }
    for stored in &targets {
        std::fs::remove_file(&stored.path)?;
    }
    // 버전이 하나도 남지 않은 이름 폴더는 지운다. 다른 파일이 남아 있으면 그대로 둔다.
    if std::fs::remove_dir(root.join_local(name)).is_err() {
        tracing::debug!(name, "workflow definition folder kept");
    }
    Ok(targets)
}

fn row(stored: &Stored) -> Value {
    json!({"name": stored.name, "version": stored.version, "path": stored.path})
}

fn print(value: &Value) -> Result<()> {
    crate::out::outln!("{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

/// `tasty agent workflow-def-save` — 정의 파일을 저장 폴더에 넣는다(통신 없음).
pub struct Save<'a> {
    pub file: &'a str,
    pub name: Option<&'a str>,
    pub version: Option<&'a str>,
}
impl ClientCommand for Save<'_> {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let definition = crate::request::read_json_file(self.file);
        let stored = save(&library()?, &definition, self.name, self.version)?;
        print(&row(&stored))
    }
}

/// `tasty agent workflow-def-list` — 저장된 정의를 낸다(통신 없음).
pub struct List;
impl ClientCommand for List {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let rows: Vec<Value> = list(&library()?).iter().map(row).collect();
        print(&json!({ "definitions": rows }))
    }
}

/// `tasty agent workflow-def-delete` — 저장된 정의를 지운다(통신 없음).
pub struct Delete<'a> {
    pub definition: &'a str,
    pub all: bool,
}
impl ClientCommand for Delete<'_> {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let deleted: Vec<Value> = delete(&library()?, self.definition, self.all)?
            .iter()
            .map(row)
            .collect();
        print(&json!({ "deleted": deleted }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(version: &str) -> Value {
        json!({"contract_version": 2, "name": "build-check", "version": version, "jobs": []})
    }

    /// 저장한 정의가 목록에 나오고, 버전을 생략하면 가장 최근에 저장한 것이 잡힌다. 같은 버전을
    /// 다시 저장하면 덮어쓴다.
    #[test]
    fn a_saved_definition_is_listed_and_the_latest_save_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let first = save(root, &definition("1"), None, None).unwrap();
        assert_eq!(
            first.path,
            root.join_local("build-check").join_local("1.json")
        );
        tasty_utils::time::sleep(std::time::Duration::from_millis(20));
        save(root, &definition("2"), None, None).unwrap();
        let listed: Vec<(String, String)> = list(root)
            .into_iter()
            .map(|s| (s.name, s.version))
            .collect();
        assert_eq!(
            listed,
            [
                ("build-check".to_string(), "1".to_string()),
                ("build-check".to_string(), "2".to_string())
            ]
        );
        assert_eq!(resolve(root, "build-check").unwrap().version, "2");
        assert_eq!(resolve(root, "build-check@1").unwrap().version, "1");
        assert!(resolve(root, "build-check@9").is_err());
        assert!(resolve(root, "other").is_err());
        // 이름과 버전은 인자가 정의보다 먼저다. 저장한 파일에 그 값이 적힌다.
        let renamed = save(root, &definition("1"), Some("nightly"), Some("2026.12")).unwrap();
        let text = std::fs::read_to_string(&renamed.path).unwrap();
        let stored: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(stored["name"], "nightly");
        assert_eq!(stored["version"], "2026.12");
        assert_eq!(list(root).len(), 3);
    }

    /// 이름과 버전으로 저장 폴더 밖을 가리킬 수 없다.
    #[test]
    fn a_name_or_version_cannot_leave_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (name, version) in [
            ("../x", "1"),
            ("a/b", "1"),
            ("ok", "../1"),
            ("ok", ".hidden"),
            ("", "1"),
        ] {
            assert!(
                save(root, &definition("1"), Some(name), Some(version)).is_err(),
                "{name}@{version}"
            );
        }
        assert!(resolve(root, "../x").is_err());
        assert!(delete(root, "ok@../1", false).is_err());
        assert!(list(root).is_empty());
    }

    /// 버전을 적지 않은 삭제는 `all` 이 있어야 한다. 마지막 버전을 지우면 이름도 목록에서 빠진다.
    #[test]
    fn deleting_needs_a_version_or_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        save(root, &definition("1"), None, None).unwrap();
        save(root, &definition("2"), None, None).unwrap();
        assert!(delete(root, "build-check", false).is_err());
        assert_eq!(list(root).len(), 2, "거절한 삭제는 아무것도 지우지 않는다");
        assert_eq!(delete(root, "build-check@1", false).unwrap().len(), 1);
        assert_eq!(delete(root, "build-check", true).unwrap().len(), 1);
        assert!(list(root).is_empty());
        assert!(!root.join_local("build-check").exists());
    }
}
