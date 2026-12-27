//! 저장한 workflow 정의. 데이터 홈의 `workflows/<이름>/<버전>.json` 에 파일로 둔다.
//!
//! 저장된 정의는 job 의 자리마다 task id 를 적어 task 정의(`tasks/<task id>/<판 id>.json`,
//! [`tasty_agent::task_def`])를 가리키거나 다른 정의를 부른다. 저장할 때 정의 안에 직접 적힌 task 를 꺼내
//! 따로 저장하고 자리를 참조로 바꾼다([`tasty_workflow::extract`]). 사람이 열어 고치거나 다른 곳에서 받은
//! 파일을 같은 자리에 두면 그대로 목록에 나오고 실행할 수 있다. 자리가 task id 도 호출도 아닌 파일은 틀린
//! 정의라 읽을 때 거절한다([`load`]). 읽기는 파일을 쓰지 않는다.
//!
//! 저장·목록·삭제는 정의 폴더만 다루고 호스트와 통신하지 않는다. 실행은 읽은 정의를
//! `agent.workflow_submit` 으로 보낸다.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tasty_utils::local_path::LocalPathExt as _;

use anyhow::{Result, bail};
use serde_json::{Value, json};
use tasty_agent::task_def::{self, TaskDefError, files};
use tasty_workflow::{
    BundleRequest, Error, PinnedTask, Place, Refused, RunRequest, SaveError, TaskContract,
    TaskRunReport, TaskRuns, Unavailable,
};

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

/// task 정의 폴더.
pub fn task_library() -> Result<PathBuf> {
    match files::tasks_dir() {
        Some(dir) => Ok(dir),
        None => bail!("{}", tasty_i18n::t("cli.agent.workflow_def_no_home")),
    }
}

/// 정의에서 꺼낸 task 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Extracted {
    pub id: String,
    pub content: Value,
}

/// 꺼낸 task 를 파일에 쓰지 않고 모은다. 정의의 어느 자리든 틀리면 아무것도 저장하지 않기 위해서다.
#[derive(Default)]
struct Collected(RefCell<Vec<Extracted>>);

/// 정의를 저장할 때는 task 실행을 묻지 않는다.
fn no_runs<T>() -> Result<T, Unavailable> {
    Err(Unavailable("task runs are not read here".into()))
}

impl TaskRuns for Collected {
    fn save(&self, content: &Value) -> Result<String, SaveError> {
        task_def::check(content).map_err(|error| match error {
            TaskDefError::Invalid { reason, location } => SaveError::Invalid {
                message: super::task_defs::refusal(&reason),
                location,
            },
            other => SaveError::Unavailable(Unavailable(super::task_defs::task_error(&other))),
        })?;
        let id = task_def::content_id(content);
        let mut tasks = self.0.borrow_mut();
        if !tasks.iter().any(|task| task.id == id) {
            tasks.push(Extracted {
                id: id.clone(),
                content: content.clone(),
            });
        }
        Ok(id)
    }

    fn pin(&self, _: &str) -> Result<Option<PinnedTask>, Unavailable> {
        no_runs()
    }
    fn contract(&self, _: &PinnedTask) -> Result<TaskContract, Unavailable> {
        no_runs()
    }
    fn placeable(&self, _: &PinnedTask) -> Result<Result<Place, Refused>, Unavailable> {
        no_runs()
    }
    fn request(&self, _: &RunRequest) -> Result<String, Unavailable> {
        no_runs()
    }
    fn entrust(&self, _: &BundleRequest) -> Result<String, Unavailable> {
        no_runs()
    }
    fn find(&self, _: &str) -> Result<Option<String>, Unavailable> {
        no_runs()
    }
    fn status(&self, _: &str) -> Result<TaskRunReport, Unavailable> {
        no_runs()
    }
    fn exists(&self, _: &str) -> Result<bool, Unavailable> {
        no_runs()
    }
    fn processes_ended(&self, _: &str) -> Result<bool, Unavailable> {
        no_runs()
    }
    fn cancel(&self, _: &str) -> Result<(), Unavailable> {
        no_runs()
    }
    fn fill(&self, _: &str, _: &Value) -> Result<(), Unavailable> {
        no_runs()
    }
    fn withdraw(&self, _: &str) -> Result<bool, Unavailable> {
        no_runs()
    }
    fn cancel_slot(&self, _: &str, _: &str) -> Result<(), Unavailable> {
        no_runs()
    }
    fn retry(&self, _: &str) -> Result<(), Unavailable> {
        no_runs()
    }
    fn release(&self, _: &str, _: &str) -> Result<(), Unavailable> {
        no_runs()
    }
}

/// 정의에 직접 적힌 task 를 꺼내고 자리를 참조로 바꾼다. 아무것도 쓰지 않는다. 오류에는 정의 안의 위치를
/// 붙인다.
fn extracted(definition: &Value) -> Result<(Value, Vec<Extracted>)> {
    let tasks = Collected::default();
    let stored = tasty_workflow::extract(definition, &tasks).map_err(|error| match error {
        Error::Definition(e) => anyhow::anyhow!(invalid_at(&e.message, &e.location)),
        other => anyhow::anyhow!(other.to_string()),
    })?;
    Ok((stored, tasks.0.into_inner()))
}

/// 정의 안의 위치를 붙인 오류 문구.
fn invalid_at(message: &str, location: &str) -> String {
    tasty_i18n::t_fmt2("cli.agent.workflow_def_invalid_at", location, message)
}

/// 정의의 자리와 그 위치(JSON Pointer). 호출이 품은 정의의 자리도 든다.
fn slots<'d>(definition: &'d Value, at: &str, out: &mut Vec<(&'d Value, String)>) {
    let jobs = definition.get("jobs").and_then(Value::as_array);
    for (i, job) in jobs.into_iter().flatten().enumerate() {
        let tasks = job.pointer("/graph/tasks").and_then(Value::as_array);
        for (j, slot) in tasks.into_iter().flatten().enumerate() {
            let here = format!("{at}/jobs/{i}/graph/tasks/{j}");
            if let Some(called) = slot.pointer("/call/definition") {
                slots(called, &format!("{here}/call/definition"), out);
            }
            out.push((slot, here));
        }
    }
}

/// 저장된 정의인지 본다. 자리는 모두 task id 를 가리키거나 다른 정의를 부른다.
fn check_stored(definition: &Value) -> Result<(), String> {
    let mut found = Vec::new();
    slots(definition, "", &mut found);
    let wrong = found.into_iter().find(|(slot, _)| match slot.get("task") {
        Some(task) => !task.as_str().is_some_and(task_def::valid_task_id),
        None => slot.get("call").is_none(),
    });
    match wrong {
        None => Ok(()),
        Some((_, at)) => Err(invalid_at(
            tasty_i18n::t("cli.agent.workflow_def_needs_task_id"),
            &at,
        )),
    }
}

/// 저장된 정의가 이 task 를 가리키는가.
pub fn names_task(definition: &Value, id: &str) -> bool {
    let mut found = Vec::new();
    slots(definition, "", &mut found);
    found
        .iter()
        .any(|(slot, _)| slot.get("task").and_then(Value::as_str) == Some(id))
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
///
/// 정의 안에 직접 적힌 task 는 먼저 `tasks` 폴더에 저장하고, 정의에는 그 task id 를 적는다. 돌려주는
/// 두 번째 값이 꺼낸 task 다.
pub fn save(
    root: &Path,
    tasks: &Path,
    definition: &Value,
    name: Option<&str>,
    version: Option<&str>,
) -> Result<(Stored, Vec<Extracted>)> {
    if !definition.is_object() {
        bail!("{}", tasty_i18n::t("cli.agent.workflow_def_not_object"));
    }
    let (written, taken) = extracted(definition)?;
    let Some(fields) = written.as_object() else {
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
    // task 를 먼저 둔다. 정의가 가리키는 task 가 없는 순간이 생기지 않는다.
    for task in &taken {
        files::save(tasks, Some(&task.id), &task.content)
            .map_err(|e| anyhow::anyhow!(super::task_defs::task_error(&e)))?;
    }
    let path = root.join_local(name).join_local(format!("{version}.json"));
    let text = serde_json::to_string_pretty(&Value::Object(stored))? + "\n";
    files::write_beside(&path, text.as_bytes())?;
    Ok((
        Stored {
            name: name.to_string(),
            version: version.to_string(),
            saved: tasty_utils::time::now_system(),
            path,
        },
        taken,
    ))
}

/// 저장본을 읽는다. 자리가 task id 도 호출도 아니면 틀린 정의로 거절한다. 오류에는 파일 위치를
/// 붙인다.
pub fn load(stored: &Stored) -> Result<Value> {
    let at = |e: &dyn std::fmt::Display| anyhow::anyhow!("{}: {e}", stored.path.display());
    let bytes = std::fs::read(&stored.path).map_err(|e| at(&e))?;
    let definition: Value = serde_json::from_slice(&bytes).map_err(|e| at(&e))?;
    check_stored(&definition).map_err(|error| at(&error))?;
    Ok(definition)
}

/// 폴더의 항목. 폴더가 없으면 비어 있고, 읽지 못하면 그 위치를 알린다.
fn entries(dir: &Path) -> Result<Vec<(PathBuf, std::fs::Metadata)>> {
    let missing = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let at = |path: &Path, e: std::io::Error| anyhow::anyhow!("{}: {e}", path.display());
    let listing = match std::fs::read_dir(dir) {
        Ok(listing) => listing,
        Err(e) if missing(&e) => return Ok(Vec::new()),
        Err(e) => return Err(at(dir, e)),
    };
    let mut out = Vec::new();
    for entry in listing {
        let path = entry.map_err(|e| at(dir, e))?.path();
        match std::fs::metadata(&path) {
            Ok(metadata) => out.push((path, metadata)),
            // 훑는 사이에 지워진 항목이다. 대상이 없는 링크는 항목이 남아 있으므로 오류다.
            Err(e) if missing(&e) && std::fs::symlink_metadata(&path).is_err() => {}
            Err(e) => return Err(at(&path, e)),
        }
    }
    Ok(out)
}

/// 이름 하나의 저장된 버전. 오래 저장한 것부터다(마지막이 가장 최근).
fn versions(root: &Path, name: &str) -> Result<Vec<Stored>> {
    let mut out = Vec::new();
    for (path, metadata) in entries(&root.join_local(name))? {
        let Some(version) = path
            .file_name()
            .and_then(|file| file.to_str()?.strip_suffix(".json"))
            .filter(|version| valid_version(version))
            .map(String::from)
        else {
            continue;
        };
        out.push(Stored {
            name: name.to_string(),
            version,
            saved: metadata.modified()?,
            path,
        });
    }
    out.sort_by(|a, b| {
        a.saved
            .cmp(&b.saved)
            .then_with(|| a.version.cmp(&b.version))
    });
    Ok(out)
}

/// 저장된 정의 전체. 이름 순이고 이름 안에서는 오래 저장한 것부터다.
pub fn list(root: &Path) -> Result<Vec<Stored>> {
    let mut names: Vec<String> = entries(root)?
        .into_iter()
        .filter(|(_, metadata)| metadata.is_dir())
        .filter_map(|(path, _)| Some(path.file_name()?.to_str()?.to_string()))
        .filter(|name| valid_name(name))
        .collect();
    names.sort();
    let mut out = Vec::new();
    for name in &names {
        out.extend(versions(root, name)?);
    }
    Ok(out)
}

/// `이름[@버전]` 이 가리키는 저장본. 버전을 생략하면 가장 최근에 저장한 것이다.
pub fn resolve(root: &Path, reference: &str) -> Result<Stored> {
    let (name, version) = split_reference(reference);
    check(name, version)?;
    let all = versions(root, name)?;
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
        (None, true) => versions(root, name)?,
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

fn task_row(task: &Extracted) -> Value {
    let mut row = json!({"id": task.id});
    if let Some(name) = task.content.get("name") {
        row["name"] = name.clone();
    }
    row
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
        let (stored, tasks) = save(
            &library()?,
            &task_library()?,
            &definition,
            self.name,
            self.version,
        )?;
        let mut row = row(&stored);
        row["tasks"] = tasks.iter().map(task_row).collect();
        print(&row)
    }
}

/// `tasty agent workflow-def-list` — 저장된 정의를 낸다(통신 없음).
pub struct List;
impl ClientCommand for List {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let rows: Vec<Value> = list(&library()?)?.iter().map(row).collect();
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
#[path = "tests/workflow_defs_tests.rs"]
mod tests;
