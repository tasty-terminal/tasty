//! 자원 풀 정의. 데이터 홈의 `pools/<이름>.json` 에 파일로 둔다.
//!
//! 정의는 이 머신의 것이다. 저장·목록·삭제는 이 폴더만 다루고 호스트와 통신하지 않는다. 호스트는
//! 풀을 쓸 때마다 파일을 읽으므로 사람이 파일을 직접 고치거나 넣어도 같다.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde_json::{Value, json};
use tasty_agent::pool::{PoolDef, def_path, valid_pool_name};
use tasty_utils::local_path::LocalPathExt as _;

use crate::dispatch::{ClientCommand, ClientCtx};

fn library() -> Result<PathBuf> {
    match tasty_agent::pool::pools_dir() {
        Some(dir) => Ok(dir),
        None => bail!("{}", tasty_i18n::t("cli.agent.workflow_def_no_home")),
    }
}

fn check_name(name: &str) -> Result<()> {
    if !valid_pool_name(name) {
        bail!("{}", tasty_i18n::t_fmt("cli.agent.pool_def_bad_name", name));
    }
    Ok(())
}

/// 정의를 저장한다. 이름은 인자가 먼저이고 없으면 정의의 `name` 이다. 저장한 파일에는 그 이름을
/// 적는다. 같은 이름이 있으면 덮어쓴다.
pub fn save(root: &Path, definition: &Value, name: Option<&str>) -> Result<PathBuf> {
    let Some(fields) = definition.as_object() else {
        bail!("{}", tasty_i18n::t("cli.agent.pool_def_not_object"));
    };
    let Some(name) = name.or_else(|| fields.get("name").and_then(Value::as_str)) else {
        bail!("{}", tasty_i18n::t("cli.agent.pool_def_no_name"));
    };
    check_name(name)?;
    let mut stored = fields.clone();
    stored.insert("name".into(), json!(name));
    let stored = Value::Object(stored);
    if let Err(e) = PoolDef::from_value(stored.clone()) {
        bail!(
            "{}",
            tasty_i18n::t_fmt("cli.agent.pool_def_invalid", &e.to_string())
        );
    }
    std::fs::create_dir_all(root)?;
    let path = def_path(root, name);
    let text = serde_json::to_string_pretty(&stored)?;
    // 옆에 쓰고 바꿔 넣어, 쓰다 끊겨도 호스트가 반쪽 파일을 읽지 않는다. 옆 파일의 이름은 저장마다 달라
    // 같은 이름을 동시에 저장해도 서로의 파일을 덮지 않는다.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let partial = root.join_local(format!(
        ".{name}.json.{}.{}.partial",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let written =
        std::fs::write(&partial, text + "\n").and_then(|()| std::fs::rename(&partial, &path));
    if let Err(e) = written {
        // 남은 옆 파일은 정의로 읽히지 않는다. 지우지 못해도 저장 실패만 알린다.
        if let Err(left) = std::fs::remove_file(&partial)
            && left.kind() != std::io::ErrorKind::NotFound
        {
            tracing::debug!("{} not removed: {left}", partial.display());
        }
        return Err(e.into());
    }
    Ok(path)
}

/// 저장된 정의의 이름과 경로. 이름 순이다.
pub fn list(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    let names = PoolDef::names_in(root).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(names
        .into_iter()
        .map(|name| {
            let path = def_path(root, &name);
            (name, path)
        })
        .collect())
}

/// 저장된 정의를 지운다.
pub fn delete(root: &Path, name: &str) -> Result<PathBuf> {
    check_name(name)?;
    let path = def_path(root, name);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!(
                "{}",
                tasty_i18n::t_fmt("cli.agent.pool_def_not_found", name)
            )
        }
        Err(e) => Err(e.into()),
    }
}

fn row(name: &str, path: &Path) -> Value {
    json!({"name": name, "path": path})
}

fn print(value: &Value) -> Result<()> {
    crate::out::outln!("{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

/// `tasty agent pool-def-save` — 정의 파일을 풀 폴더에 넣는다(통신 없음).
pub struct Save<'a> {
    pub file: &'a str,
    pub name: Option<&'a str>,
}
impl ClientCommand for Save<'_> {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let definition = crate::request::read_json_file(self.file);
        let path = save(&library()?, &definition, self.name)?;
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        print(&row(name, &path))
    }
}

/// `tasty agent pool-def-list` — 저장된 정의를 낸다(통신 없음).
pub struct List;
impl ClientCommand for List {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let rows: Vec<Value> = list(&library()?)?
            .iter()
            .map(|(name, path)| row(name, path))
            .collect();
        print(&json!({ "definitions": rows }))
    }
}

/// `tasty agent pool-def-delete` — 저장된 정의를 지운다(통신 없음).
pub struct Delete<'a> {
    pub pool: &'a str,
}
impl ClientCommand for Delete<'_> {
    fn run(self: Box<Self>, _ctx: &ClientCtx<'_>) -> Result<()> {
        let path = delete(&library()?, self.pool)?;
        print(&json!({ "deleted": row(self.pool, &path) }))
    }
}

/// 요소를 받지 못했다는 `pool-acquire` 의 응답인가. 응답은 그대로 출력하고 종료 코드만 0 이 아니게 해,
/// 셸 스크립트가 받았는지를 종료 코드로 가를 수 있게 한다.
pub(crate) fn not_acquired(method: &str, value: &Value) -> bool {
    method == "agent.pool_acquire" && value.get("acquired") == Some(&Value::Bool(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 저장한 정의가 목록에 나오고 호스트가 읽는 형식 그대로 파일에 남는다. 같은 이름은 덮어쓴다.
    #[test]
    fn a_saved_definition_is_listed_and_loads_as_the_host_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join_local("pools");
        let slots = |ids: &[&str]| {
            let elements: Vec<Value> = ids.iter().map(|id| json!({ "id": id })).collect();
            json!({"name": "slots", "elements": elements})
        };
        let count = |root: &Path| {
            PoolDef::load(root, "slots")
                .unwrap()
                .elements
                .unwrap()
                .len()
        };
        let path = save(&root, &slots(&["a", "b"]), None).unwrap();
        assert_eq!(path, root.join_local("slots.json"));
        assert_eq!(count(&root), 2);
        save(&root, &slots(&["a", "b", "c"]), None).unwrap();
        assert_eq!(count(&root), 3);
        // 이름은 인자가 정의보다 먼저다. 저장한 파일에 그 이름이 적힌다.
        save(&root, &slots(&["a"]), Some("ports")).unwrap();
        // 저장이 끝나면 옆에 쓴 파일이 남지 않는다.
        let left: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| name.ends_with(".partial"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(PoolDef::load(&root, "ports").unwrap().name, "ports");
        let names: Vec<String> = list(&root).unwrap().into_iter().map(|row| row.0).collect();
        assert_eq!(names, ["ports", "slots"]);
    }

    /// 받지 못한 `pool-acquire` 응답만 실패로 본다. 받은 응답과 다른 명령의 응답은 아니다.
    #[test]
    fn only_a_pool_acquire_answer_without_an_element_counts_as_not_acquired() {
        let refused = json!({"acquired": false, "pool": "wt", "reason": "unavailable"});
        let timed_out = json!({"acquired": false, "pool": "wt", "reason": "timed_out"});
        let taken = json!({"acquired": true, "pool": "wt", "element": {"id": "a"}});
        assert!(not_acquired("agent.pool_acquire", &refused));
        assert!(not_acquired("agent.pool_acquire", &timed_out));
        assert!(!not_acquired("agent.pool_acquire", &taken));
        assert!(!not_acquired("agent.pool_release", &refused));
        assert!(!not_acquired("agent.pool_acquire", &json!({})));
    }

    /// 호스트가 받지 않을 정의는 저장하지 않는다. 이름으로 폴더 밖을 가리킬 수 없다.
    #[test]
    fn a_definition_the_host_would_refuse_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (definition, name) in [
            (json!([1, 2]), None),
            (json!({"elements": [{"id": "a"}]}), None),
            (json!({"name": "slots"}), None),
            (json!({"name": "slots", "count": 1}), None),
            (
                json!({"name": "slots", "elements": [{"id": "a"}], "extra": true}),
                None,
            ),
            (
                json!({"name": "slots", "elements": [{"id": "a"}]}),
                Some("../x"),
            ),
            (json!({"name": "a/b", "elements": [{"id": "a"}]}), None),
        ] {
            assert!(
                save(root, &definition, name).is_err(),
                "{definition} as {name:?}"
            );
        }
        assert!(list(root).unwrap().is_empty());
        assert!(delete(root, "../x").is_err());
    }

    /// 지운 정의는 목록에서 빠지고, 없는 정의를 지우면 실패한다.
    #[test]
    fn a_deleted_definition_leaves_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        save(
            root,
            &json!({"name": "slots", "elements": [{"id": "a"}]}),
            None,
        )
        .unwrap();
        delete(root, "slots").unwrap();
        assert!(list(root).unwrap().is_empty());
        assert!(delete(root, "slots").is_err());
        // 없는 폴더의 목록은 비어 있다.
        assert!(list(&root.join_local("absent")).unwrap().is_empty());
    }
}
