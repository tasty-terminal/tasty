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

/// `stage` puts every package two levels below its data folder.
fn home_of(dir: &Path) -> &Path {
    dir.parent().unwrap().parent().unwrap()
}

fn review(dir: &Path) -> Review {
    Review::prepare(
        Operation::Install,
        Origin::Host,
        home_of(dir),
        [dir.to_owned()],
    )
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
        home.path(),
        [good, bad.clone(), reserved.clone()],
    )
    .unwrap();
    let item = item.unwrap();
    assert_eq!(refused.len(), 2);
    assert_eq!(item.request().summary(200), "org.example.good 1.0.0");

    assert!(
        Review::prepare(
            Operation::Install,
            Origin::Host,
            home.path(),
            [bad, reserved]
        )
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
    let batch = Review::prepare(
        Operation::Install,
        Origin::Host,
        home,
        [a.clone(), b.clone()],
    )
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

/// Installs one package the way a caller does and returns its folder.
fn installed(home: &Path, id: &str) -> (PathBuf, Request) {
    let item = review(&stage(home, id));
    let request = item.request().clone();
    let approved = accept(item).pop().unwrap();
    let dest = home.join_local("plugins").join_local(id);
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::rename(approved.staged(), &dest).unwrap();
    approved.persist(home, &dest).unwrap();
    (dest, request)
}

#[test]
fn a_record_counts_only_with_the_anchor_its_own_prompt_wrote() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let id = "org.example.anchored";
    let (dir, request) = installed(home, id);
    let written = request.anchors().unwrap();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].scope(), anchor::scope(home, id).unwrap());
    let seal = written[0].value().to_owned();
    assert!(anchor::is_hex(&seal));

    let with = |found: anchor::Lookup| {
        let scope = written[0].scope().to_owned();
        check_against(
            home,
            &dir,
            id,
            Some(&move |asked: &str| {
                assert_eq!(asked, scope);
                found.clone()
            }),
        )
    };
    assert_eq!(
        with(anchor::Lookup::Present(seal.clone())),
        Status::Approved
    );
    // A record that nobody approved: written beside the files with the user's own rights.
    assert_eq!(with(anchor::Lookup::Absent), Status::Missing);
    assert_eq!(with(anchor::Lookup::Untrusted), Status::Damaged);
    assert_eq!(
        with(anchor::Lookup::Present(hex::encode([7u8; 32]))),
        Status::Changed
    );

    // Files and record replaced together agree with each other, but not with the anchor.
    fs::write(dir.join_local("viewer"), "replaced").unwrap();
    let mut forged: Record =
        serde_json::from_slice(&fs::read(location(home, id)).unwrap()).unwrap();
    forged.files = PackageFiles::capture(&dir).unwrap();
    fs::write(location(home, id), serde_json::to_vec(&forged).unwrap()).unwrap();
    assert_eq!(check_against(home, &dir, id, None), Status::Approved);
    assert_eq!(with(anchor::Lookup::Present(seal)), Status::Changed);
}

#[test]
fn a_selection_and_a_removal_name_exactly_their_own_anchors() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (a, b) = ("org.example.a", "org.example.b");
    let batch = Review::prepare(
        Operation::Install,
        Origin::Host,
        home,
        [stage(home, a), stage(home, b)],
    )
    .unwrap()
    .0
    .unwrap();
    let all = batch.request().anchors().unwrap().to_vec();
    assert_eq!(all.len(), 2);

    let chosen = Request::new(
        Operation::Install,
        Origin::Host,
        [(b.to_owned(), "1.0.0".to_owned())].into(),
    );
    assert!(chosen.anchors().is_none());
    let selected = batch.select(chosen.clone()).unwrap();
    assert_eq!(selected.request().anchors().unwrap(), &all[1..]);
    assert_eq!(chosen.anchors().unwrap(), &all[1..]);
    // The anchors of a request cannot be swapped after it was bound.
    assert!(batch.select(chosen).is_err());

    let removal = Request::removal(
        Origin::Host,
        home,
        [(a.to_owned(), "1.0.0".to_owned())].into(),
    )
    .unwrap();
    let cleared = removal.anchors().unwrap();
    assert_eq!(cleared.len(), 1);
    assert_eq!(cleared[0].scope(), all[0].scope());
    assert_eq!(cleared[0].value(), anchor::CLEARED);
}
