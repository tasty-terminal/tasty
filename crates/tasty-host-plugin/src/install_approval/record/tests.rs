use super::*;
use crate::install_approval::AuthResult;

fn stage(home: &Path, id: &str) -> PathBuf {
    let dir = home.join_local("staging").join_local(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join_local("tasty-plugin.toml"),
        format!(
            r#"manifest_version = 1
id = "{id}"
version = "1.0.0"
name = "Test"
api_version = "{}"
[entry]
type = "process"
command = "viewer"
"#,
            tasty_plugin_manifest::HOST_API_VERSION
        ),
    )
    .unwrap();
    fs::write(dir.join_local("viewer"), "original").unwrap();
    dir
}

fn review(dir: &Path) -> Review {
    Review::prepare(Operation::Install, Origin::Host, [dir.to_owned()])
        .unwrap()
        .0
        .unwrap()
}

fn accept(item: Review) -> Vec<Approved> {
    let reply = item.request().clone().finish(AuthResult::Approved);
    item.complete(reply).unwrap()
}

#[test]
fn only_valid_items_reach_the_prompt_and_empty_batches_do_not_prompt() {
    let home = tempfile::tempdir().unwrap();
    let good = stage(home.path(), "org.example.good");
    let bad = stage(home.path(), "org.example.bad");
    let reserved = stage(home.path(), "com.tasty.unknown");
    fs::write(bad.join_local("tasty-plugin.toml.sig"), "{}").unwrap();
    let (item, refused) = Review::prepare(
        Operation::Update,
        Origin::CliTerminal,
        [good, bad.clone(), reserved.clone()],
    )
    .unwrap();
    let item = item.unwrap();
    assert_eq!(refused.len(), 2);
    assert_eq!(item.request().summary(200), "org.example.good 1.0.0");

    assert!(
        Review::prepare(Operation::Install, Origin::Host, [bad, reserved])
            .unwrap()
            .0
            .is_none()
    );
}

#[test]
fn old_replies_cancellation_and_both_kinds_of_file_changes_leave_no_record() {
    let home = tempfile::tempdir().unwrap();
    let id = "org.example.reader";
    let dir = stage(home.path(), id);
    let old = review(&dir).request().clone().finish(AuthResult::Approved);
    assert!(review(&dir).complete(old).is_err());
    for result in [
        AuthResult::Cancelled,
        AuthResult::Failed("OS".into()),
        AuthResult::Unavailable("OS".into()),
    ] {
        let item = review(&dir);
        let reply = item.request().clone().finish(result);
        assert!(item.complete(reply).is_err());
    }
    let item = review(&dir);
    let reply = item.request().clone().finish(AuthResult::Approved);
    fs::write(dir.join_local("viewer"), "replaced").unwrap();
    assert!(item.complete(reply).is_err());
    let item = accept(review(&dir)).pop().unwrap();
    fs::write(dir.join_local("extra"), "not reviewed").unwrap();
    assert!(item.persist(home.path(), &dir).is_err());
    assert_eq!(check(home.path(), &dir, id), Status::Missing);
}

#[test]
fn corruption_is_isolated_and_a_mismatch_never_rewrites_history() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let id = "org.example.alpha";
    let second = "org.example.beta";
    let a = stage(home, id);
    let b = stage(home, second);
    let batch = Review::prepare(Operation::Install, Origin::Host, [a.clone(), b.clone()])
        .unwrap()
        .0
        .unwrap();
    for item in accept(batch) {
        let dest = home.join_local("plugins").join_local(item.id());
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::rename(item.staged(), &dest).unwrap();
        item.persist(home, &dest).unwrap();
    }
    let dir = home.join_local("plugins").join_local(id);
    let record = location(home, id);
    let original = fs::read(&record).unwrap();
    assert_eq!(check(home, &dir, id), Status::Approved);
    fs::write(dir.join_local("viewer"), "replaced").unwrap();
    assert_eq!(check(home, &dir, id), Status::Changed);
    assert_eq!(fs::read(&record).unwrap(), original);
    fs::write(dir.join_local("viewer"), "original").unwrap();
    assert_eq!(check(home, &dir, id), Status::Approved);
    fs::write(dir.join_local("added"), "extra").unwrap();
    assert_eq!(check(home, &dir, id), Status::Changed);
    fs::remove_file(dir.join_local("added")).unwrap();
    fs::remove_file(dir.join_local("viewer")).unwrap();
    assert_eq!(check(home, &dir, id), Status::Changed);
    assert_eq!(fs::read(&record).unwrap(), original);
    fs::write(dir.join_local("viewer"), "original").unwrap();
    for data in [b"{}".to_vec(), fs::read(location(home, second)).unwrap()] {
        fs::write(&record, &data).unwrap();
        assert_eq!(check(home, &dir, id), Status::Damaged);
        assert_eq!(fs::read(&record).unwrap(), data);
        assert_eq!(
            check(home, &home.join_local("plugins").join_local(second), second),
            Status::Approved
        );
    }
}

#[test]
fn a_later_bundle_failure_restores_old_records_and_removes_only_new_ones() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let mut batch = Vec::new();
    for id in ["org.example.a", "org.example.b", "org.example.c"] {
        let source = stage(home, id);
        batch.extend(accept(review(&source)));
        let dest = home.join_local("plugins").join_local(id);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::rename(source, dest).unwrap();
    }
    let old = location(home, "org.example.a");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, b"unreadable old record").unwrap();
    let blocked = location(home, "org.example.c");
    fs::create_dir(&blocked).unwrap();
    assert!(persist_bundle(home, batch).is_err());
    assert_eq!(fs::read(old).unwrap(), b"unreadable old record");
    assert!(!location(home, "org.example.b").exists());
    assert!(blocked.is_dir());
}
