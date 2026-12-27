use super::*;

fn id() -> RunId {
    RunId::parse("0123456789abcdef0123456789abcdef").expect("nonce")
}

#[test]
fn a_result_is_retried_three_times_and_then_given_up() {
    for (failures, published) in [(2, true), (usize::MAX, false)] {
        let mut calls = 0;
        let result = publish_with(b"same", |bytes| {
            assert_eq!(bytes, b"same");
            calls += 1;
            if calls <= failures {
                return Err(io::Error::from(io::ErrorKind::StorageFull));
            }
            Ok(())
        });
        assert_eq!(result.is_ok(), published);
        assert_eq!(calls, if published { 3 } else { 4 });
    }
}

#[test]
fn only_a_published_result_within_the_limit_is_read() {
    let root = tempfile::tempdir().expect("root");
    let dir = RunDir::create(root.path(), &id()).expect("create");
    fs::write(dir.path().join_local(".status.json.1.0.tmp"), b"{").expect("temporary file");
    assert_eq!(dir.read_status().expect("no result yet"), None);
    let over = vec![b' '; STATUS_READ_CAP as usize + 1];
    fs::write(dir.path().join_local(STATUS), over).expect("oversized file");
    let refused = dir.read_status().expect_err("over the limit");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn a_run_folder_is_made_once() {
    let root = tempfile::tempdir().expect("root");
    let dir = RunDir::create(root.path(), &id()).expect("create");
    let again = RunDir::create(root.path(), &id()).expect_err("the nonce is taken");
    assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
    RunDir::open(dir.path(), &id()).expect("open");
}

#[cfg(unix)]
#[test]
fn a_linked_run_folder_is_refused() {
    let root = tempfile::tempdir().expect("root");
    let target = root.path().join_local("elsewhere");
    fs::create_dir(&target).expect("target");
    let link = root.path().join_local(id().as_str());
    std::os::unix::fs::symlink(&target, &link).expect("link");
    assert!(RunDir::open(&link, &id()).is_err());
}
