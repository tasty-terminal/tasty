//! 휴지통 호출의 결과가 보고로 이어지는 계약. 대역으로 재는 시험은 모든 OS 에서 돌고, 실제 구현으로 재는
//! 시험은 Linux 의 격리한 자식 프로세스에서만 돈다.

use super::*;

fn a_file(root: &Path, name: &str) -> PathBuf {
    let path = root.join_local(name);
    std::fs::write(&path, name).expect("write");
    path
}

fn copy_of(path: &Path) -> UndoStep {
    UndoStep::Created(path.to_path_buf(), modified_at(path))
}

/// 휴지통이 거절한 되돌리기는 성공으로 세지 않고 이유를 남기며, 파일을 그대로 둔다.
#[test]
fn an_undo_the_trash_refuses_keeps_the_copy_and_says_why() {
    let root = tempfile::tempdir().expect("tempdir");
    let copy = a_file(root.path(), "b.txt");
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.refuse_trash("no trash here");
    let undone = run_undo(&shared, &[copy_of(&copy)]);
    assert_eq!(undone.done, 0);
    assert_eq!(undone.failed.len(), 1);
    assert!(
        matches!(&undone.failed[0].reason, Reason::Os(why) if why.contains("no trash here")),
        "{:?}",
        undone.failed
    );
    assert!(copy.exists());
}

/// 휴지통이 받지 않은 항목은 영구 삭제로 대신하지 않고, 결과 카드가 알릴 수 있게 표시한다.
#[test]
fn a_refused_trash_deletes_nothing_and_is_marked_unavailable() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = a_file(root.path(), "a.txt");
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.refuse_trash("no trash here");
    let report = run_trash(&shared, std::slice::from_ref(&path));
    assert_eq!((report.done, report.failed.len()), (0, 1));
    assert!(report.trash_unavailable);
    assert!(path.exists());
}

/// 휴지통이 성공을 돌려줬는데 남은 항목은 휴지통으로 보낸 것으로 세지 않고 다시 보낼 항목에 넣는다. 휴지통이
/// 없다는 카드로는 보지 않는다. 남지 않은 항목은 그대로 끝난 것으로 센다. 링크는 링크 자신을 본다.
#[test]
fn a_trash_success_that_leaves_the_item_is_a_failure() {
    let root = tempfile::tempdir().expect("tempdir");
    let (kept, gone) = (a_file(root.path(), "a.txt"), a_file(root.path(), "b.txt"));
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.keep_on_trash(&kept);
    let report = run_trash(&shared, &[kept.clone(), gone.clone()]);
    assert_eq!((report.done, report.failed.len()), (1, 1), "{report:?}");
    assert_eq!(report.failed[0].reason, Reason::StillThere);
    assert_eq!(report.failed[0].path, kept);
    assert_eq!(report.retryable(), std::slice::from_ref(&kept));
    assert!(!report.trash_unavailable);
    assert!(kept.exists() && !gone.exists());

    let only = a_file(root.path(), "c.txt");
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.keep_on_trash(&only);
    let report = run_trash(&shared, std::slice::from_ref(&only));
    assert_eq!((report.done, report.failed.len()), (0, 1), "{report:?}");
    assert!(!report.trash_unavailable);

    // 보낸 항목은 갔고 같은 자리에 다른 항목이 새로 생겼으면 휴지통의 성공을 믿는다.
    let refilled = a_file(root.path(), "d.txt");
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.refill_on_trash(&refilled);
    let report = run_trash(&shared, std::slice::from_ref(&refilled));
    assert_eq!((report.done, report.failed.len()), (1, 0), "{report:?}");
    assert_eq!(std::fs::read(&refilled).expect("the new file"), b"new");

    #[cfg(unix)]
    {
        let link = root.path().join_local("dangling");
        std::os::unix::fs::symlink(root.path().join_local("nowhere"), &link).expect("symlink");
        let shared = Shared::fixed(Choice::KeepBoth);
        shared.keep_on_trash(&link);
        let report = run_trash(&shared, std::slice::from_ref(&link));
        assert_eq!((report.done, report.failed.len()), (0, 1), "{report:?}");
        assert_eq!(report.failed[0].reason, Reason::StillThere);

        // 끝에 `/` 가 붙어도 휴지통 크레이트처럼 링크 자신을 본다. 링크가 가리키는 곳은 보지 않는다.
        let folder = root.path().join_local("folder");
        std::fs::create_dir(&folder).expect("mkdir");
        let to_folder = root.path().join_local("to folder");
        std::os::unix::fs::symlink(&folder, &to_folder).expect("symlink");
        for link in [&link, &to_folder] {
            let mut slashed = link.clone().into_os_string();
            slashed.push("/");
            let slashed = PathBuf::from(slashed);
            let shared = Shared::fixed(Choice::KeepBoth);
            shared.keep_on_trash(&slashed);
            let report = run_trash(&shared, std::slice::from_ref(&slashed));
            assert_eq!((report.done, report.failed.len()), (0, 1), "{report:?}");
            assert_eq!(report.failed[0].reason, Reason::StillThere);
        }
    }
}

/// 끝에 `/` 가 붙은 폴더 링크를 휴지통이 가져가고 같은 자리에 같은 폴더를 가리키는 새 링크가 생겼으면
/// 성공이다. 링크를 따라가 폴더를 읽으면 같은 폴더가 그대로 남은 것으로 보인다.
#[cfg(unix)]
#[test]
fn a_folder_link_replaced_by_a_new_link_to_the_same_folder_is_trashed() {
    let root = tempfile::tempdir().expect("tempdir");
    let folder = root.path().join_local("folder");
    std::fs::create_dir(&folder).expect("mkdir");
    let link = root.path().join_local("to folder");
    std::os::unix::fs::symlink(&folder, &link).expect("symlink");
    let mut slashed = link.clone().into_os_string();
    slashed.push("/");
    let slashed = PathBuf::from(slashed);
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.refill_on_trash(&slashed);
    let report = run_trash(&shared, std::slice::from_ref(&slashed));
    assert_eq!((report.done, report.failed.len()), (1, 0), "{report:?}");
    assert_eq!(std::fs::read_link(&link).expect("the new link"), folder);
}

/// 시험이 링크 폴더를 거친 경로로 남기라고 표시해도, 작업이 정규화한 경로로 같은 항목을 보내면 대역은 그
/// 항목을 남긴다. macOS 의 임시 폴더(`/var` → `/private/var`)와 정규화한 복사 목적지가 이 꼴이다.
#[cfg(unix)]
#[test]
fn a_mark_through_a_linked_folder_holds_for_the_canonical_path() {
    let root = tempfile::tempdir().expect("tempdir");
    let real = root.path().join_local("real");
    std::fs::create_dir(&real).expect("mkdir");
    let alias = root.path().join_local("alias");
    std::os::unix::fs::symlink(&real, &alias).expect("symlink");
    let (trashed, copy) = (a_file(&real, "a.txt"), a_file(&real, "b.txt"));
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.keep_on_trash(&alias.join_local("a.txt"));
    shared.keep_on_trash(&alias.join_local("b.txt"));
    let report = run_trash(&shared, std::slice::from_ref(&trashed));
    assert_eq!((report.done, report.failed.len()), (0, 1), "{report:?}");
    assert_eq!(report.failed[0].reason, Reason::StillThere);
    let undone = run_undo(&shared, &[copy_of(&copy)]);
    assert_eq!((undone.done, undone.failed.len()), (0, 1), "{undone:?}");
    assert_eq!(undone.failed[0].reason, Reason::StillThere);
    assert!(trashed.exists() && copy.exists());
}

/// 다시 볼 항목은 그 항목을 읽은 경로(부모를 정규화하고 이름을 붙인 경로)로 휴지통에 보낸다. 휴지통이 받은
/// 경로와 성공 뒤 다시 읽는 경로가 같다. 되돌리기도 같다.
#[test]
fn the_trash_gets_the_path_the_check_reads() {
    let root = tempfile::tempdir().expect("tempdir");
    let canonical =
        tasty_utils::path_resolve::canonical_native(root.path()).expect("canonical root");
    std::fs::create_dir(root.path().join_local("sub")).expect("mkdir");
    a_file(root.path(), "a.txt");
    let roundabout = root
        .path()
        .join_local("sub")
        .join_local("..")
        .join_local("a.txt");
    let copy = a_file(root.path(), "b.txt");
    // 링크는 Unix 에서만 만든다.
    #[cfg(unix)]
    let links = {
        let link = root.path().join_local("dangling");
        std::os::unix::fs::symlink(root.path().join_local("nowhere"), &link).expect("symlink");
        let mut slashed = link.into_os_string();
        slashed.push("/");
        vec![PathBuf::from(slashed)]
    };
    #[cfg(not(unix))]
    let links: Vec<PathBuf> = Vec::new();
    let asked = [vec![roundabout], links].concat();
    let shared = Shared::fixed(Choice::KeepBoth);
    let report = run_trash(&shared, &asked);
    assert_eq!(
        (report.done, report.failed.len()),
        (asked.len(), 0),
        "{report:?}"
    );
    // `PathBuf` 끼리는 끝 `/` 를 무시하고 같다고 보므로 표기 그대로 견준다.
    let spelled = |paths: Vec<PathBuf>| -> Vec<std::ffi::OsString> {
        paths.into_iter().map(PathBuf::into_os_string).collect()
    };
    let expected: Vec<_> = asked
        .iter()
        .map(|p| canonical.join_local(p.file_name().expect("a name")))
        .collect();
    assert_eq!(spelled(shared.sent_to_trash()), spelled(expected));

    let shared = Shared::fixed(Choice::KeepBoth);
    let mut roundabout = root
        .path()
        .join_local("sub")
        .join_local("..")
        .into_os_string();
    roundabout.push("/b.txt");
    let undone = run_undo(&shared, &[copy_of(Path::new(&roundabout))]);
    assert_eq!((undone.done, undone.failed.len()), (1, 0), "{undone:?}");
    assert_eq!(
        spelled(shared.sent_to_trash()),
        spelled(vec![canonical.join_local("b.txt")])
    );
    assert!(!copy.exists());
}

/// 대역은 크레이트가 OS 에 넘길 경로를 만들지 못하면 크레이트와 같은 오류를 돌려준다. 받은 경로로 대신
/// 지우거나 한계 검사로 시험을 멈추지 않는다.
#[test]
fn the_stand_in_fails_like_the_crate_on_a_path_it_cannot_build() {
    let root = tempfile::tempdir().expect("tempdir");
    let no_parent = root.path().join_local("nowhere");
    let asked = [
        PathBuf::from("/"),
        PathBuf::new(),
        no_parent.join_local("a.txt"),
    ];
    let report = run_trash(&Shared::fixed(Choice::KeepBoth), &asked);
    let reasons: Vec<_> = report.failed.iter().map(|f| f.reason.clone()).collect();
    let os = |e: trash::Error| Reason::Os(e.to_string());
    assert_eq!(
        reasons,
        [
            os(trash::Error::TargetedRoot),
            os(trash::Error::CanonicalizePath {
                original: PathBuf::new()
            }),
            os(trash::Error::CanonicalizePath {
                original: no_parent
            }),
        ],
        "{report:?}"
    );
    assert_eq!(report.done, 0);
}

/// 정규화하면 루트가 되는 `/..` 는 정규화한 루트로 보내져 휴지통이 `TargetedRoot` 로 받지 않는다.
/// 아무것도 지우지 않는다.
#[test]
fn a_path_that_resolves_to_the_root_is_not_trashed() {
    let shared = Shared::fixed(Choice::KeepBoth);
    let report = run_trash(&shared, &[PathBuf::from("/..")]);
    assert_eq!((report.done, report.failed.len()), (0, 1), "{report:?}");
    assert_eq!(
        report.failed[0].reason,
        Reason::Os(trash::Error::TargetedRoot.to_string())
    );
    let sent = shared.sent_to_trash();
    assert!(
        sent.len() == 1 && sent[0].parent().is_none(),
        "the root goes to the trash call: {sent:?}"
    );
}

/// 휴지통이 성공을 돌려줬는데 사본이나 새 항목이 남은 되돌리기는 되돌린 것으로 세지 않고 그 사유를 남긴다.
#[test]
fn an_undo_whose_copy_the_trash_left_behind_is_a_failure() {
    let root = tempfile::tempdir().expect("tempdir");
    let copy = a_file(root.path(), "b.txt");
    let made = root.path().join_local("new folder");
    std::fs::create_dir(&made).expect("mkdir");
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.keep_on_trash(&copy);
    shared.keep_on_trash(&made);
    let steps = [
        copy_of(&copy),
        UndoStep::Made(made.clone(), modified_at(&made)),
    ];
    let undone = run_undo(&shared, &steps);
    assert_eq!((undone.done, undone.failed.len()), (0, 2), "{undone:?}");
    assert!(
        undone.failed.iter().all(|f| f.reason == Reason::StillThere),
        "{undone:?}"
    );
    assert!(copy.exists() && made.exists());
}

/// 취소는 항목 사이에서 듣는다. 처리한 항목은 끝난 것으로 세고, 남은 항목에는 휴지통을 부르지 않는다.
#[test]
fn a_cancel_between_items_leaves_the_rest_alone() {
    let root = tempfile::tempdir().expect("tempdir");
    let (a, b) = (a_file(root.path(), "a.txt"), a_file(root.path(), "b.txt"));
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.cancel_after_trash.store(true, Ordering::Release);
    let report = run_trash(&shared, &[a.clone(), b.clone()]);
    assert!(report.cancelled);
    assert_eq!(report.done, 1);
    assert_eq!(report.unprocessed, std::slice::from_ref(&b));
    assert!(!a.exists() && b.exists());

    let (c, d) = (a_file(root.path(), "c.txt"), a_file(root.path(), "d.txt"));
    let shared = Shared::fixed(Choice::KeepBoth);
    shared.cancel_after_trash.store(true, Ordering::Release);
    // 되돌리기는 뒤에서부터 간다.
    let undone = run_undo(&shared, &[copy_of(&c), copy_of(&d)]);
    assert!(undone.cancelled);
    assert_eq!(undone.done, 1);
    assert!(c.exists() && !d.exists());
}

/// 시험 빌드의 대역은 한계 폴더 밖 항목을 지우지 않는다. 시험 바이너리의 위치와 무관하게 재도록
/// 임시 폴더 둘로 한계 안팎을 만든다.
#[test]
#[should_panic(expected = "to the trash from outside")]
fn the_stand_in_refuses_a_path_outside_its_limit() {
    let limit = tempfile::tempdir().expect("tempdir");
    let elsewhere = tempfile::tempdir().expect("tempdir");
    let outside = a_file(elsewhere.path(), "a.txt");
    let limit = tasty_utils::path_resolve::canonical_native(limit.path()).expect("canonical");
    drop(os_trash::remove_within(&limit, &outside));
}

/// 대역의 한계는 시험의 임시 항목이 놓이는 자리 그대로다. 넓어지면 사용자 파일을 되살릴 수 없게 지울 수 있다.
#[test]
fn the_stand_in_limit_is_where_temp_items_go() {
    let item = tempfile::tempdir().expect("tempdir");
    let parent = item.path().parent().expect("its parent");
    assert_eq!(
        os_trash::temp_limit(),
        tasty_utils::path_resolve::canonical_native(parent).expect("canonical")
    );
}

/// 휴지통 호출 경로의 대역도 그 한계를 쓴다. 없는 경로로 재므로 한계가 넓어져도 지워지는 것이 없다.
#[test]
#[should_panic(expected = "to the trash from outside")]
fn a_trash_call_outside_the_temp_folder_stops_the_test() {
    let limit = os_trash::temp_limit();
    let root = limit.ancestors().last().expect("the root");
    let missing = root.join_local("tasty-os-trash-test-no-such-entry");
    run_trash(&Shared::fixed(Choice::KeepBoth), &[missing]);
}

/// 없는 항목은 지운 것으로 세지 않는다.
#[test]
fn the_stand_in_reports_a_missing_path_like_the_trash() {
    let root = tempfile::tempdir().expect("tempdir");
    let limit = tasty_utils::path_resolve::canonical_native(root.path()).expect("canonical");
    let missing = root.path().join_local("missing");
    assert!(matches!(
        os_trash::remove_within(&limit, &missing),
        Err(trash::Error::CouldNotAccess { .. })
    ));
}

#[cfg(target_os = "linux")]
fn probe(name: &str) {
    tests::run_with_isolated_trash(&tests::probe_path(module_path!(), name));
}

/// 실제 구현: 되돌린 사본은 내용 그대로 휴지통으로 가고, 원래 자리에서 없어진다.
#[cfg(target_os = "linux")]
#[test]
fn a_real_trash_takes_an_undone_copy() {
    probe("a_real_trash_takes_an_undone_copy_probe");
}

#[cfg(target_os = "linux")]
#[test]
fn a_real_trash_takes_an_undone_copy_probe() {
    tests::in_isolated_trash(|trash| {
        let root = tempfile::tempdir().expect("tempdir");
        let copy = a_file(root.path(), "b.txt");
        let undone = run_undo(&Shared::fixed(Choice::KeepBoth), &[copy_of(&copy)]);
        assert_eq!((undone.done, undone.failed.len()), (1, 0), "{undone:?}");
        assert!(!copy.exists());
        assert_eq!(
            std::fs::read_to_string(trash.join_local("b.txt")).expect("the trashed copy"),
            "b.txt"
        );
    });
}

/// 실제 구현: 휴지통 폴더를 만들 수 없으면 두 작업 모두 실패를 보고하고 파일을 그대로 둔다.
#[cfg(target_os = "linux")]
#[test]
fn a_real_trash_failure_reaches_the_report() {
    probe("a_real_trash_failure_reaches_the_report_probe");
}

#[cfg(target_os = "linux")]
#[test]
fn a_real_trash_failure_reaches_the_report_probe() {
    tests::in_isolated_trash(|trash| {
        let data = trash
            .parent()
            .and_then(Path::parent)
            .expect("the data folder");
        std::fs::create_dir_all(data.parent().expect("its parent")).expect("mkdir");
        std::fs::write(data, "a file where the data folder goes").expect("write");
        let root = tempfile::tempdir().expect("tempdir");
        let copy = a_file(root.path(), "b.txt");

        let undone = run_undo(&Shared::fixed(Choice::KeepBoth), &[copy_of(&copy)]);
        assert_eq!((undone.done, undone.failed.len()), (0, 1), "{undone:?}");
        assert!(matches!(undone.failed[0].reason, Reason::Os(_)));
        assert!(copy.exists());

        let report = run_trash(
            &Shared::fixed(Choice::KeepBoth),
            std::slice::from_ref(&copy),
        );
        assert_eq!((report.done, report.failed.len()), (0, 1), "{report:?}");
        assert!(report.trash_unavailable);
        assert!(copy.exists());
    });
}
