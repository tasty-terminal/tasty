//! Real files and locks exercise the production transaction.
use super::*;
use std::{sync::mpsc, time::Duration};
use tasty_utils::local_path::LocalPathExt as _;
fn entry(id: u32, index: u32) -> super::super::ChildEntry {
    super::super::ChildEntry {
        child_surface_id: id,
        index,
        cwd: None,
        role: None,
        nickname: None,
    }
}
fn registry(path: &Path) -> RegistryData {
    let mut value = super::super::read_file(path);
    value.path = Some(path.to_owned());
    value
}
fn merged(path: &Path, id: u32) -> Command {
    let mut value = registry(path);
    value.register_child(ParentKey::External("codex:shared".into()), entry(id, id));
    Command::new(path.to_owned(), value, Operation::Merge)
}
#[test]
fn delayed_participant_preserves_two_engines_and_latest_external_edit() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let first = merged(&path, 101);
    let second = merged(&path, 202);
    let lock = file_replace::lock(&path).unwrap();
    let (send, receive) = mpsc::channel();
    let worker = std::thread::spawn(move || send.send(first.execute()).unwrap());
    assert!(receive.recv_timeout(Duration::from_millis(40)).is_err());
    let mut cache = registry(&path);
    cache.register_child(88, entry(89, 0));
    let mut external = RegistryData::default();
    external.register_child(9, entry(10, 0));
    file_replace::replace(&path, &serde_json::to_vec(&external).unwrap()).unwrap();
    drop(lock);
    receive
        .recv_timeout(Duration::from_secs(3))
        .unwrap()
        .unwrap();
    worker.join().unwrap();
    second.execute().unwrap();
    let disk = read(&path).unwrap();
    assert_eq!(disk.parent_of_child(10), Some(ParentKey::Surface(9)));
    assert_eq!(
        disk.list_children(&ParentKey::External("codex:shared".into()))
            .len(),
        2
    );
    assert_eq!(cache.list_children(&ParentKey::Surface(88)).len(), 1);
}
#[test]
fn corrupt_and_unreadable_initial_loads_protect_original_even_after_repair() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    std::fs::write(&path, b"broken secret body").unwrap();
    let protected = merged(&path, 101);
    let error = protected.execute().err().unwrap();
    assert!(!error.contains("secret body"));
    assert_eq!(std::fs::read(&path).unwrap(), b"broken secret body");
    let protected = merged(&path, 101);
    let repaired = serde_json::to_vec(&RegistryData::default()).unwrap();
    std::fs::write(&path, &repaired).unwrap();
    assert!(
        read(&path).is_ok(),
        "the external repair must be a valid registry"
    );
    let error = protected.execute().err().unwrap();
    assert!(error.contains("original load failed"));
    assert_eq!(std::fs::read(&path).unwrap(), repaired);
    let reloaded = merged(&path, 303).execute().unwrap();
    assert!(reloaded.registry.parent_of_child(303).is_some());
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(merged(&path, 101).execute().is_err());
    assert!(path.is_dir());
}
#[test]
fn failed_reservation_returns_no_index_and_does_not_advance_cache() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut cache = registry(&path);
    std::fs::write(&path, b"bad json").unwrap();
    assert!(
        cache
            .reserve_index(&ParentKey::External("codex:shared".into()))
            .is_err()
    );
    assert!(cache.external_next_index.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), b"bad json");
}
#[test]
fn two_processes_reserve_unique_indices_and_keep_both_records() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut children = Vec::new();
    for id in [101, 202] {
        children.push(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    &format!(
                        "{}::registry_subprocess",
                        module_path!().split_once("::").unwrap().1
                    ),
                    "--nocapture",
                ])
                .env("TASTY_CHILD_REGISTRY_TEST_PATH", &path)
                .env("TASTY_CHILD_REGISTRY_TEST_ID", id.to_string())
                // 자식도 시험 하네스라 결과 줄을 찍는다. 물려주면 부모 로그의 결과 줄 수가 늘어난다.
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    // 두 자식을 먼저 모두 띄운 뒤 기다려 동시 실행을 유지한다.
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}\n{}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let disk = read(&path).unwrap();
    let mut indices: Vec<_> = disk
        .list_children(&ParentKey::External("codex:shared".into()))
        .iter()
        .map(|entry| entry.index)
        .collect();
    indices.sort();
    assert_eq!(indices, [0, 1]);
    assert_eq!(disk.external_next_index.get("codex:shared"), Some(&2));
}
#[test]
fn registry_subprocess() {
    let Some(path) = std::env::var_os("TASTY_CHILD_REGISTRY_TEST_PATH") else {
        return;
    };
    let path = PathBuf::from(path);
    let id = std::env::var("TASTY_CHILD_REGISTRY_TEST_ID")
        .unwrap()
        .parse()
        .unwrap();
    let mut cache = registry(&path);
    let parent = ParentKey::External("codex:shared".into());
    let index = cache.reserve_index(&parent).unwrap();
    cache.register_child(parent, entry(id, index));
    cache.persist(Operation::Merge).unwrap();
    assert!(read(&path).unwrap().parent_of_child(id).is_some());
}
#[cfg(unix)]
#[test]
fn atomic_replace_preserves_private_mode_and_symlink() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join_local("actual.json");
    let path = root.path().join_local("children.json");
    std::fs::write(
        &target,
        serde_json::to_vec(&RegistryData::default()).unwrap(),
    )
    .unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    symlink(&target, &path).unwrap();
    merged(&path, 101).execute().unwrap();
    assert!(std::fs::symlink_metadata(&path).unwrap().is_symlink());
    assert_eq!(
        std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(read(&target).unwrap().parent_of_child(101).is_some());
}

#[cfg(unix)]
#[test]
fn readonly_original_is_not_replaced_and_failed_output_is_not_published() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let original = serde_json::to_vec(&RegistryData::default()).unwrap();
    std::fs::write(&path, &original).unwrap();
    let command = merged(&path, 101);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert!(command.execute().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[cfg(feature = "gui")]
#[test]
fn lifecycle_clear_protects_corrupt_file_and_release_survives_reopen() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut first = registry(&path);
    first.bind_slot(Some(1));
    first.register_child(9, entry(10, 0));
    first.persist(Operation::Merge).unwrap();
    let mut second = registry(&path);
    second.bind_slot(Some(2));
    second.register_child(19, entry(20, 0));
    second.persist(Operation::Merge).unwrap();
    first.release_owned();
    let reopened = read(&path).unwrap();
    assert!(reopened.parent_of_child(10).is_none());
    assert_eq!(reopened.parent_of_child(20), Some(ParentKey::Surface(19)));
    std::fs::write(&path, b"corrupt").unwrap();
    let value = registry(&path);
    assert!(
        Command::new(path.clone(), value, Operation::Clear)
            .execute()
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"corrupt");
}

#[test]
fn asynchronous_stale_snapshot_must_not_rewind_a_committed_reservation() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut live = registry(&path);
    let parent = ParentKey::Surface(10);
    let first = live.reserve_index(&parent).unwrap();
    live.register_child(parent.clone(), entry(100, first));
    live.persist(Operation::Merge).unwrap();
    let reserve = Command::new(path.clone(), live.clone(), Operation::Reserve(parent));
    live.set_idle(100, true);
    let queued_save = Command::new(path.clone(), live, Operation::Merge);
    assert_eq!(reserve.execute().unwrap().index, Some(1));
    assert_eq!(read(&path).unwrap().next_index.get(&10), Some(&2));
    queued_save.execute().unwrap();
    assert_eq!(
        read(&path).unwrap().next_index.get(&10),
        Some(&2),
        "a queued stale owned snapshot must not rewind the committed next index"
    );
}

#[test]
fn queued_create_then_delete_retains_the_submitted_delete_intent() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut live = registry(&path);
    live.register_child(10, entry(100, 0));
    let create = Command::new(path.clone(), live.clone(), Operation::Merge);
    // Admission advances the submitted baseline, not the durable-success observation.
    live.checkpoint();
    assert!(live.unregister_child_by_surface(100));
    let delete = Command::new(path.clone(), live, Operation::Merge);
    create.execute().unwrap();
    assert!(read(&path).unwrap().parent_of_child(100).is_some());
    delete.execute().unwrap();
    assert!(read(&path).unwrap().parent_of_child(100).is_none());
}

#[test]
fn queued_toggle_back_is_applied_after_the_first_change() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut live = registry(&path);
    live.register_child(10, entry(100, 0));
    live.set_idle(100, false);
    live.persist(Operation::Merge).unwrap();
    live.set_idle(100, true);
    let first = Command::new(path.clone(), live.clone(), Operation::Merge);
    live.checkpoint();
    live.set_idle(100, false);
    let second = Command::new(path.clone(), live, Operation::Merge);
    first.execute().unwrap();
    assert_eq!(read(&path).unwrap().state_of(100), "idle");
    second.execute().unwrap();
    assert_eq!(read(&path).unwrap().state_of(100), "active");
}

#[test]
fn unrelated_owned_fields_preserve_a_latest_external_edit() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut live = registry(&path);
    live.register_child(10, entry(100, 0));
    live.persist(Operation::Merge).unwrap();
    live.update_child(&10.into(), 0, |c| c.cwd = Some("new cwd".into()));
    let command = Command::new(path.clone(), live, Operation::Merge);
    let mut external = registry(&path);
    external.update_child(&10.into(), 0, |c| {
        c.nickname = Some("external nickname".into())
    });
    external.persist(Operation::Merge).unwrap();
    command.execute().unwrap();
    let latest = read(&path).unwrap();
    let child = latest.find_child(&10.into(), 0).unwrap();
    assert_eq!(child.cwd.as_deref(), Some("new cwd"));
    assert_eq!(child.nickname.as_deref(), Some("external nickname"));
}

#[test]
fn deletion_does_not_erase_a_pending_external_reservation_already_in_the_cache() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let parent = ParentKey::External("codex:shared".into());
    let mut live = registry(&path);
    let index = live.reserve_index(&parent).unwrap();
    live.register_child(parent.clone(), entry(100, index));
    live.persist(Operation::Merge).unwrap();
    let mut other = registry(&path);
    assert_eq!(other.reserve_index(&parent), Ok(1));
    // Refresh includes the other engine's next counter before removing the last child.
    live.set_idle(100, true);
    live.persist(Operation::Merge).unwrap();
    assert_eq!(live.external_next_index.get("codex:shared"), Some(&2));
    live.unregister_child_by_surface(100);
    live.persist(Operation::Merge).unwrap();
    assert_eq!(
        read(&path).unwrap().external_next_index.get("codex:shared"),
        Some(&2)
    );
    assert_eq!(live.reserve_index(&parent), Ok(2));
}

/// 시작 읽기는 이전 프로세스의 원격 출처 부모(`attach:`)와 그 자식 관계·상태를 파일에서도 지운다. 다른
/// External 부모와 surface 부모는 남고, 지울 것이 없으면 파일을 다시 쓰지 않는다.
#[test]
fn the_initial_read_forgets_remote_origin_children_of_the_previous_process() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut saved = RegistryData::default();
    saved.register_child(1, entry(2, 0));
    saved.register_child(ParentKey::External("attach:o3".into()), entry(70, 0));
    saved.register_child(ParentKey::External("codex:t".into()), entry(80, 0));
    saved.set_idle(70, true);
    saved.external_next_index.insert("attach:o3".into(), 1);
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();

    let loaded = registry(&path);
    let stale = ParentKey::External("attach:o3".into());
    for value in [loaded, read(&path).unwrap()] {
        assert!(value.parent_of_child(70).is_none());
        assert!(value.list_children(&stale).is_empty());
        assert!(!value.external_next_index.contains_key("attach:o3"));
        assert!(!value.idle.contains_key(&70));
        assert_eq!(value.parent_of_child(2), Some(ParentKey::Surface(1)));
        assert_eq!(
            value.parent_of_child(80),
            Some(ParentKey::External("codex:t".into()))
        );
    }

    // 압축 형식으로 다시 써 두면 다시 쓰기(보기 좋은 형식)가 바이트로 드러난다.
    let clean = serde_json::to_vec(&read(&path).unwrap()).unwrap();
    std::fs::write(&path, &clean).unwrap();
    registry(&path);
    assert_eq!(std::fs::read(&path).unwrap(), clean);
}

#[derive(Clone, Default)]
struct LogBuffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 이 스레드에서 `f` 가 남긴 로그.
fn logged(f: impl FnOnce()) -> String {
    let buffer = LogBuffer::default();
    let output = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_writer(move || output.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap()
}

/// 이전 버전이 저장한 surface 부모 순환은 시작 읽기가 끊지 않고 경고만 남긴다.
#[test]
fn the_initial_read_keeps_a_saved_parent_cycle_and_warns() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut saved = RegistryData::default();
    saved.register_child(1, entry(2, 0));
    saved.register_child(2, entry(1, 0));
    saved.register_child(1, entry(3, 1));
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();

    let mut loaded = None;
    let log = logged(|| loaded = Some(registry(&path)));
    let loaded = loaded.unwrap();
    assert!(log.contains("saved parent cycle"), "{log}");
    assert!(log.contains("[1, 2]"), "{log}");
    assert_eq!(loaded.parent_of_child(1), Some(ParentKey::Surface(2)));
    assert_eq!(loaded.parent_of_child(2), Some(ParentKey::Surface(1)));
}

/// 원격 출처 정리를 파일에 쓰지 못해도 이 프로세스의 값에서는 지운다. 그때 파일은 그대로이고, 나중에 쓰기가
/// 되살아나 관계와 무관한 저장이 성공하면 그 저장이 정리를 이어받아 파일과 저장 뒤 값에서 옛 관계가 돌아오지
/// 않는다. 이어받은 뒤 새로 등록한 원격 출처 자식은 다음 저장이 지우지 않는다.
#[cfg(unix)]
#[test]
fn remote_origin_children_are_forgotten_in_memory_when_the_file_cannot_be_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join_local("children.json");
    let mut saved = RegistryData::default();
    saved.register_child(ParentKey::External("attach:o1".into()), entry(70, 0));
    saved.register_child(1, entry(2, 0));
    saved.set_idle(70, true);
    let original = serde_json::to_vec(&saved).unwrap();
    std::fs::write(&path, &original).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();

    let mut loaded = None;
    let log = logged(|| loaded = Some(registry(&path)));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let loaded = loaded.unwrap();
    assert!(log.contains("not forgotten on disk"), "{log}");
    assert!(loaded.parent_of_child(70).is_none());
    assert!(
        loaded
            .list_children(&ParentKey::External("attach:o1".into()))
            .is_empty()
    );
    assert!(!loaded.idle.contains_key(&70));
    assert_eq!(loaded.parent_of_child(2), Some(ParentKey::Surface(1)));
    assert_eq!(std::fs::read(&path).unwrap(), original);

    let stale = ParentKey::External("attach:o1".into());
    // 다른 engine 의 사본처럼 같은 표시를 나눠 갖는다.
    let mut other = loaded.clone();
    let mut live = loaded;
    live.set_idle(2, true);
    live.persist(Operation::Merge).unwrap();
    for value in [&live, &read(&path).unwrap()] {
        assert!(value.parent_of_child(70).is_none());
        assert!(value.list_children(&stale).is_empty());
        assert!(!value.idle.contains_key(&70));
        assert_eq!(value.state_of(2), "idle");
    }

    live.register_child(stale.clone(), entry(71, 0));
    live.persist(Operation::Merge).unwrap();
    other.set_needs_input(2, true);
    other.persist(Operation::Merge).unwrap();
    assert_eq!(read(&path).unwrap().parent_of_child(71), Some(stale));
}
