//! 저장한 task 정의를 다루는 명령. 데이터 홈의 `tasks/<task id>/<판 id>.json` 을 다룬다. 삭제만 켜져 있는
//! 호스트에 그 task 를 쓰는 실행이 있는지 묻는다. 형식과 저장 규칙은 [`tasty_agent::task_def`] 에 있다.

use std::net::TcpStream;
use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};
use tasty_agent::task_def::Refusal;
use tasty_agent::task_def::files::{self, Stored};
use tasty_ipc::client::IpcConnection;

use crate::dispatch::{ClientCommand, ClientCtx};
use crate::local::workflow_defs;

/// 저장된 workflow 정의 가운데 이 task 를 가리키는 것(`이름@버전`). 읽지 못한 폴더나 정의가 있으면
/// 가리키는지 알 수 없으므로 그 위치를 담은 오류다.
pub fn used_by(workflows: &Path, id: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for stored in workflow_defs::list(workflows)? {
        if workflow_defs::names_task(&workflow_defs::load(&stored)?, id) {
            out.push(format!("{}@{}", stored.name, stored.version));
        }
    }
    Ok(out)
}

/// task 를 모든 판과 함께 지운다. 저장된 workflow 정의나 호스트의 실행이 쓰면 지우지 않고 쓰는 쪽을 알린다.
/// `runs` 는 그 task 를 쓰는 실행의 id 를 준다.
pub fn delete(
    tasks: &Path,
    workflows: &Path,
    id: &str,
    runs: impl FnOnce(&str) -> Result<Vec<String>>,
) -> Result<Vec<Stored>> {
    // 없는 task 는 쓰는 곳을 찾기 전에 알린다.
    files::find(tasks, id, None).map_err(|e| anyhow::anyhow!(task_error(&e)))?;
    let users = used_by(workflows, id).map_err(|e| {
        anyhow::anyhow!(tasty_i18n::t_fmt2(
            "cli.agent.task_def_use_unknown",
            id,
            &e.to_string()
        ))
    })?;
    if !users.is_empty() {
        bail!(
            "{}",
            tasty_i18n::t_fmt2("cli.agent.task_def_in_use", id, &users.join(", "))
        );
    }
    let runs = runs(id)?;
    if !runs.is_empty() {
        bail!(
            "{}",
            tasty_i18n::t_fmt2("cli.agent.task_def_in_run", id, &runs.join(", "))
        );
    }
    files::delete(tasks, id).map_err(|e| anyhow::anyhow!(task_error(&e)))
}

/// 켜져 있는 호스트에서 이 task 를 쓰는 실행. 호스트가 꺼져 있으면 비어 있다.
fn runs_using(port_file: Option<&str>, id: &str) -> Result<Vec<String>> {
    use tasty_ipc::port_file::PortFileError;
    let port = match crate::port_file::read_port_diagnosed(port_file) {
        Ok(port) => port,
        Err(PortFileError::NotFound { .. }) => return Ok(Vec::new()),
        Err(e) => bail!("{}", crate::port_file::localize(&e)),
    };
    let stream = match TcpStream::connect(("127.0.0.1", port)) {
        Ok(stream) => stream,
        // 포트 파일이 남아 있어도 연결이 거절되면 그 포트에 호스트가 없다.
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Ok(Vec::new()),
        Err(e) => bail!(
            "{}",
            tasty_i18n::t_fmt2(
                "cli.request.connect_failed",
                &port.to_string(),
                &e.to_string()
            )
        ),
    };
    let record = crate::port_file::read_matching_record(port_file)?;
    let answer = IpcConnection::local(stream, record)?.send(&crate::request::rpc_request(
        "agent.task_references",
        json!({ "task_id": id }),
    ))?;
    let runs = answer.get("runs").and_then(Value::as_array);
    let runs = runs.ok_or_else(|| anyhow::anyhow!("agent.task_references: no `runs`"))?;
    Ok(runs
        .iter()
        .filter_map(|run| run.as_str().map(String::from))
        .collect())
}

/// `task id[@판 id]` 를 나눈다.
fn split_reference(reference: &str) -> (&str, Option<&str>) {
    match reference.split_once('@') {
        Some((id, version)) => (id, Some(version)),
        None => (reference, None),
    }
}

/// 내용이 task 정의가 아닌 까닭의 문구. [`Refusal::Detail`] 은 형식을 읽는 쪽이 낸 상세라 그대로 둔다.
pub fn refusal(reason: &Refusal) -> String {
    use tasty_i18n::{t, t_fmt};
    match reason {
        Refusal::NotObject => t("cli.agent.task_def_not_object").into(),
        Refusal::ReduceInputType => t("cli.agent.task_def_reduce_input").into(),
        Refusal::UnknownKey(key) => t_fmt("cli.agent.task_def_unknown_key", key),
        Refusal::MetadataNotObject => t("cli.agent.task_def_metadata_not_object").into(),
        Refusal::TypeNameOnly(name) => t_fmt("cli.agent.task_def_type_name_only", name),
        Refusal::Detail(detail) => detail.clone(),
    }
}

/// 사용자에게 보일 오류 문구.
pub fn task_error(error: &tasty_agent::task_def::TaskDefError) -> String {
    use tasty_agent::task_def::TaskDefError as E;
    match error {
        E::Invalid { reason, location } if location.is_empty() => {
            tasty_i18n::t_fmt("cli.agent.task_def_invalid", &refusal(reason))
        }
        E::Invalid { reason, location } => {
            tasty_i18n::t_fmt2("cli.agent.task_def_invalid_at", location, &refusal(reason))
        }
        E::BadId(id) => tasty_i18n::t_fmt("cli.agent.task_def_bad_id", id),
        E::IdNotOfContent { given, expected } => {
            tasty_i18n::t_fmt2("cli.agent.task_def_id_not_of_content", given, expected)
        }
        E::NotFound(reference) => tasty_i18n::t_fmt("cli.agent.task_def_not_found", reference),
        E::Altered(path) => tasty_i18n::t_fmt("cli.agent.task_def_altered", path),
        E::Io(message) => message.clone(),
    }
}

fn row(stored: &Stored) -> Value {
    json!({"id": stored.id, "version": stored.version, "path": stored.path})
}

fn print(value: &Value) -> Result<()> {
    crate::out::outln!("{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

/// `tasty agent task-def-save` — task 정의 파일을 저장한다.
pub struct Save<'a> {
    pub file: &'a str,
    pub id: Option<&'a str>,
}
impl ClientCommand for Save<'_> {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let content = crate::request::read_json_file(self.file);
        let tasks = workflow_defs::task_library()?;
        let stored =
            files::save(&tasks, self.id, &content).map_err(|e| anyhow::anyhow!(task_error(&e)))?;
        print(&row(&stored))
    }
}

/// `tasty agent task-def-list` — 저장된 task 와 그 판을 낸다. 판은 오래 저장한 것부터고 마지막이 지금
/// 판이다.
pub struct List;
impl ClientCommand for List {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let root = workflow_defs::task_library()?;
        let mut rows: Vec<Value> = Vec::new();
        for stored in files::list(&root) {
            let name = files::read(&stored)
                .ok()
                .and_then(|content| content.get("name").cloned());
            let same_task = rows.last_mut().filter(|row| row["id"] == json!(stored.id));
            let row = match same_task {
                Some(row) => row,
                None => {
                    rows.push(json!({"id": stored.id, "versions": []}));
                    let Some(row) = rows.last_mut() else { continue };
                    row
                }
            };
            // 이름과 지금 판은 마지막 판의 것이 남는다.
            match name {
                Some(name) => row["name"] = name,
                None => {
                    if let Some(fields) = row.as_object_mut() {
                        fields.remove("name");
                    }
                }
            }
            row["current"] = json!(stored.version);
            row["path"] = json!(stored.path);
            if let Some(versions) = row["versions"].as_array_mut() {
                versions.push(json!(stored.version));
            }
        }
        print(&json!({ "tasks": rows }))
    }
}

/// `tasty agent task-def-get` — task 의 내용을 낸다. 판을 적지 않으면 지금 판이다.
pub struct Get<'a> {
    pub task: &'a str,
}
impl ClientCommand for Get<'_> {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let (id, version) = split_reference(self.task);
        let root = workflow_defs::task_library()?;
        let stored =
            files::find(&root, id, version).map_err(|e| anyhow::anyhow!(task_error(&e)))?;
        let content = files::read(&stored).map_err(|e| anyhow::anyhow!(task_error(&e)))?;
        let mut out = row(&stored);
        out["task"] = content;
        print(&out)
    }
}

/// `tasty agent task-def-delete` — task 를 모든 판과 함께 지운다.
pub struct Delete<'a> {
    pub task: &'a str,
}
impl ClientCommand for Delete<'_> {
    fn run(self: Box<Self>, ctx: &ClientCtx<'_>) -> Result<()> {
        let Some(workflows) = workflow_defs::library_dir() else {
            bail!("{}", tasty_i18n::t("cli.agent.workflow_def_no_home"));
        };
        let deleted = delete(
            &workflow_defs::task_library()?,
            &workflows,
            self.task,
            |id| runs_using(ctx.port_file, id),
        )?;
        let deleted: Vec<Value> = deleted.iter().map(row).collect();
        print(&json!({ "deleted": deleted }))
    }
}

#[cfg(test)]
#[path = "tests/task_defs_tests.rs"]
mod tests;
