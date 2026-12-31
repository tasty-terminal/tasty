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

#[cfg(target_os = "linux")]
#[test]
fn a_case_collision_marks_files_changed_and_preserves_the_record() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let id = "org.example.viewer";
    let (dir, _) = installed(home, id);
    let record = location(home, id);
    let original = fs::read(&record).unwrap();
    assert_eq!(check(home, &dir, id), Status::Approved);

    fs::write(dir.join_local("VIEWER"), "extra").unwrap();
    assert_eq!(check(home, &dir, id), Status::Changed);
    assert_eq!(fs::read(record).unwrap(), original);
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

/// Rewrites the manifest of a staged package so that it asks for a Tasty newer than any.
fn ask_for_newer_tasty(dir: &Path) {
    let path = dir.join_local("tasty-plugin.toml");
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replace("[entry]", "min_tasty_version = \"99.0.0\"\n[entry]");
    fs::write(path, text).unwrap();
}

fn review_any(dir: &Path, any_tasty: bool) -> Option<Review> {
    let package = Package {
        dir: dir.to_owned(),
        any_tasty,
        expected: None,
    };
    Review::prepare(Operation::Install, Origin::Host, home_of(dir), [package])
        .unwrap()
        .0
}

#[test]
fn a_package_that_differs_from_its_expected_files_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let same = stage(home.path(), "org.example.same");
    let changed = stage(home.path(), "org.example.changed");
    let packages = [&same, &changed].map(|dir| Package {
        dir: dir.clone(),
        any_tasty: false,
        expected: Some(PackageFiles::capture(dir).unwrap()),
    });
    fs::write(changed.join_local("viewer"), "replaced").unwrap();
    let (item, refused) =
        Review::prepare(Operation::Install, Origin::Host, home.path(), packages).unwrap();
    let item = item.unwrap();
    assert_eq!(
        item.request().packages().keys().collect::<Vec<_>>(),
        ["org.example.same"]
    );
    let [refusal] = &refused[..] else {
        panic!("{refused:?}");
    };
    assert_eq!(refusal.dir, changed);
    assert!(
        refusal.reason.contains("changed after download"),
        "{}",
        refusal.reason
    );
}

#[test]
fn joined_reviews_ask_once_and_approve_the_packages_of_both() {
    let home = tempfile::tempdir().unwrap();
    let one = stage(home.path(), "org.example.one");
    let two = stage(home.path(), "org.example.two");
    let joined = review(&one).join(review(&two)).unwrap();
    assert_eq!(
        joined.request().packages().keys().collect::<Vec<_>>(),
        ["org.example.one", "org.example.two"]
    );
    let dirs: Vec<_> = accept(joined)
        .iter()
        .map(|item| item.staged().to_owned())
        .collect();
    assert_eq!(dirs, [one.clone(), two]);
    // A reply to either part does not approve the whole.
    let part = review(&one);
    let reply = part.request().clone().finish(AuthResult::Approved);
    let two = stage(home.path(), "org.example.two");
    assert!(part.join(review(&two)).unwrap().complete(reply).is_err());
}

#[test]
fn reviews_of_the_same_plugin_or_of_different_requests_do_not_join() {
    let home = tempfile::tempdir().unwrap();
    let one = stage(home.path(), "org.example.one");
    assert!(review(&one).join(review(&one)).is_err());
    let two = stage(home.path(), "org.example.two");
    let update = Review::prepare(Operation::Update, Origin::Host, home.path(), [two])
        .unwrap()
        .0
        .unwrap();
    assert!(review(&one).join(update).is_err());
    let elsewhere = tempfile::tempdir().unwrap();
    let other = stage(elsewhere.path(), "org.example.two");
    assert!(review(&one).join(review(&other)).is_err());
}

/// The choice to go on with a plugin for a newer Tasty lasts for the version it was made for.
#[test]
fn a_plugin_for_a_newer_tasty_loads_only_if_the_user_went_on_with_that_version() {
    if tasty_test_support::rerun_alone(
        module_path!(),
        "a_plugin_for_a_newer_tasty_loads_only_if_the_user_went_on_with_that_version",
    ) {
        return;
    }
    // The host version is set once per process.
    let refuse = tasty_plugin_manifest::VersionShortfall::Refuse;
    tasty_plugin_manifest::set_host_tasty_version("1.0.0", refuse).unwrap();
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let id = "org.example.newer";
    let dir = stage(home, id);
    ask_for_newer_tasty(&dir);
    assert!(review_any(&dir, false).is_none());

    let installed = home.join_local("plugins").join_local(id);
    fs::create_dir_all(&installed).unwrap();
    for name in ["tasty-plugin.toml", "viewer"] {
        fs::copy(dir.join_local(name), installed.join_local(name)).unwrap();
    }
    assert!(load_installed(&installed).is_err());
    let approved = accept(review_any(&dir, true).unwrap()).pop().unwrap();
    approved.persist(home, &installed).unwrap();
    assert_eq!(load_installed(&installed).unwrap().id, id);

    let path = installed.join_local("tasty-plugin.toml");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("1.0.0", "2.0.0")).unwrap();
    assert!(load_installed(&installed).is_err());
}
