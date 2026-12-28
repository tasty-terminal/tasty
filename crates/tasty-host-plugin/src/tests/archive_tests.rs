//! 시험 안에서 만든 아카이브로 풀기와 거절을 확인한다.

use super::*;
use crate::package_files::PackageFiles;
use flate2::{Compression, write::GzEncoder};
use tar::{EntryType, Header};

const ID: &str = "com.example.x";
const TOML: &str = "manifest_version = 1\nid = \"com.example.x\"\nname = \"X\"\nversion = \"1.2.3\"\napi_version = \"1\"\n[entry]\ntype = \"process\"\ncommand = \"run\"\n";

struct Item<'a> {
    name: &'a str,
    kind: EntryType,
    mode: u32,
    body: &'a [u8],
}

fn file<'a>(name: &'a str, body: &'a [u8]) -> Item<'a> {
    Item {
        name,
        kind: EntryType::Regular,
        mode: 0o644,
        body,
    }
}

fn manifest() -> Item<'static> {
    file("com.example.x/tasty-plugin.toml", TOML.as_bytes())
}

/// 이름을 헤더에 그대로 적는다. `tar::Builder`의 경로 함수는 위험한 이름을 만들어 주지 않는다.
fn header(item: &Item<'_>) -> Header {
    let mut header = if item.kind == EntryType::GNUSparse {
        // 다른 헤더의 sparse는 `tar`가 먼저 읽기 오류로 끝내 여기서 볼 거절에 닿지 않는다.
        let mut header = Header::new_gnu();
        header.as_gnu_mut().expect("gnu header").realsize = *b"00000000000\0";
        header
    } else {
        Header::new_ustar()
    };
    header.as_old_mut().name[..item.name.len()].copy_from_slice(item.name.as_bytes());
    header.set_entry_type(item.kind);
    header.set_mode(item.mode);
    header.set_size(item.body.len() as u64);
    if matches!(item.kind, EntryType::Symlink | EntryType::Link) {
        header.set_link_name("tasty-plugin.toml").expect("link");
    }
    header.set_cksum();
    header
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes).expect("compress");
    encoder.finish().expect("finish")
}

fn tar_of(items: &[Item<'_>]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for item in items {
        builder.append(&header(item), item.body).expect("append");
    }
    builder.into_inner().expect("tar")
}

/// 풀기 결과를 돌려준다. 실패했으면 임시 폴더가 남지 않았는지도 본다.
fn unpack_in(home: &Path, bytes: &[u8], limits: &Limits) -> Result<UnpackedPlugin, UnpackError> {
    let result = unpack(bytes, home, ID, limits);
    if result.is_err() {
        assert_eq!(fs::read_dir(home).expect("home").count(), 0, "left over");
    }
    result
}

fn refused(items: &[Item<'_>]) -> UnpackError {
    let home = tempfile::tempdir().expect("tempdir");
    unpack_in(home.path(), &gzip(&tar_of(items)), &Limits::default()).expect_err("refused")
}

#[test]
fn an_archive_becomes_a_folder_the_folder_install_accepts() {
    let home = tempfile::tempdir().expect("tempdir");
    let folder = Item {
        name: "com.example.x/",
        kind: EntryType::Directory,
        mode: 0o755,
        body: b"",
    };
    let run = Item {
        mode: 0o4755,
        ..file("com.example.x/run", b"binary")
    };
    let items = [
        folder,
        run,
        manifest(),
        file("com.example.x/lang/en.toml", b"a = 1"),
    ];
    let unpacked =
        unpack_in(home.path(), &gzip(&tar_of(&items)), &Limits::default()).expect("unpack");
    let dir = unpacked.dir();
    assert!(dir.starts_with(home.path()));
    PackageFiles::capture(&dir).expect("ordinary files only");
    let loaded = tasty_plugin_manifest::Manifest::load(&dir).expect("manifest");
    assert_eq!(loaded.id, ID);
    assert_eq!(
        fs::read(dir.join_local("lang/en.toml")).expect("read"),
        b"a = 1"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |name: &str| {
            fs::metadata(dir.join_local(name))
                .expect("metadata")
                .permissions()
                .mode()
                & 0o7777
        };
        assert_eq!(mode("run"), 0o755);
        assert_eq!(mode("tasty-plugin.toml"), 0o644);
    }
    drop(unpacked);
    assert_eq!(fs::read_dir(home.path()).expect("home").count(), 0);
}

#[test]
fn paths_that_could_leave_the_folder_are_refused() {
    for name in [
        "../x",
        "/abs",
        "com.example.x/../../x",
        "com.example.x/./x",
        "com.example.x//x",
        "com.example.x/a\\b",
        "com.example.x/c:x",
        "com.example.x/.. /x",
        "com.example.x/x/",
        "com.example.x/1/2/3/4/5/6/7/8/9/10/11/12/13/14/15/16",
    ] {
        let error = refused(&[manifest(), file(name, b"x")]);
        assert!(
            matches!(error, UnpackError::UnsafePath(_)),
            "{name}: {error}"
        );
    }
}

/// 항목이 없는 아카이브로 이미 있던 폴더를 이번에 푼 것처럼 돌려받을 수 없어야 한다.
#[test]
fn an_expected_id_that_is_not_one_plain_name_is_refused() {
    let home = tempfile::tempdir().expect("tempdir");
    let existing = home.path().join_local("existing");
    fs::create_dir(&existing).expect("folder");
    fs::write(existing.join_local(MANIFEST), TOML).expect("manifest");
    let absolute = existing.to_str().expect("utf-8 path");
    let empty = gzip(&tar_of(&[]));
    for id in [
        "../existing",
        "..",
        ".",
        "a/b",
        "a/",
        absolute,
        "",
        "a.",
        "a ",
        "a\\b",
        "c:",
        "a\n",
        "com.example.\u{e9}",
    ] {
        let error =
            unpack(empty.as_slice(), home.path(), id, &Limits::default()).expect_err("refused");
        assert!(matches!(error, UnpackError::UnsafePath(_)), "{id}: {error}");
    }
    assert_eq!(fs::read_dir(home.path()).expect("home").count(), 1);
}

#[test]
fn paths_that_differ_only_in_case_are_refused() {
    for (first, second) in [
        ("com.example.x/Lang/a", "com.example.x/lang/b"),
        ("com.example.x/A", "com.example.x/a"),
    ] {
        let error = refused(&[manifest(), file(first, b"1"), file(second, b"2")]);
        assert!(
            matches!(error, UnpackError::Layout(_)),
            "{first} {second}: {error}"
        );
    }
}

/// 파일 시스템마다 같은 이름으로 볼지가 갈리는 글자는 겹치는 짝이 없어도 받지 않는다.
#[test]
fn names_outside_ascii_are_refused() {
    for names in [
        vec!["com.example.x/σ/a", "com.example.x/ς/b"],
        vec!["com.example.x/\u{e9}/a", "com.example.x/e\u{301}/b"],
        vec!["com.example.x/lang/한글.toml"],
    ] {
        let mut items = vec![manifest()];
        items.extend(names.iter().map(|name| file(name, b"x")));
        let error = refused(&items);
        assert!(
            matches!(error, UnpackError::UnsafePath(_)),
            "{names:?}: {error}"
        );
    }
}

#[test]
fn a_folder_may_be_listed_again_with_the_same_spelling() {
    let home = tempfile::tempdir().expect("tempdir");
    let folder = || Item {
        kind: EntryType::Directory,
        mode: 0o755,
        ..file("com.example.x/Lang/", b"")
    };
    let items = [
        manifest(),
        folder(),
        file("com.example.x/Lang/a", b"a"),
        folder(),
        file("com.example.x/Lang/b", b"b"),
    ];
    let unpacked =
        unpack_in(home.path(), &gzip(&tar_of(&items)), &Limits::default()).expect("unpack");
    let lang = unpacked.dir().join_local("Lang");
    assert_eq!(fs::read_dir(lang).expect("folder").count(), 2);
}

#[test]
fn links_and_devices_are_refused() {
    for kind in [
        EntryType::Symlink,
        EntryType::Link,
        EntryType::Fifo,
        EntryType::Char,
        EntryType::Block,
        EntryType::GNUSparse,
    ] {
        let item = Item {
            kind,
            ..file("com.example.x/other", b"")
        };
        let error = refused(&[manifest(), item]);
        assert!(
            matches!(error, UnpackError::UnsupportedEntry(_)),
            "{kind:?}: {error}"
        );
    }
}

#[test]
fn the_layout_must_be_one_folder_named_after_the_plugin() {
    for items in [
        vec![manifest(), file("com.example.other/x", b"x")],
        vec![file("com.example.other/tasty-plugin.toml", TOML.as_bytes())],
        vec![file("com.example.x/run", b"x")],
        vec![file("com.example.x", b"x")],
        vec![manifest(), manifest()],
        vec![],
    ] {
        let error = refused(&items);
        assert!(matches!(error, UnpackError::Layout(_)), "{error}");
    }
}

#[test]
fn entry_and_size_limits_stop_the_unpacking() {
    let home = tempfile::tempdir().expect("tempdir");
    let limits = Limits {
        max_entries: 2,
        max_unpacked_bytes: 1000,
    };
    let unpack = |items: &[Item<'_>]| unpack_in(home.path(), &gzip(&tar_of(items)), &limits);
    assert!(unpack(&[manifest(), file("com.example.x/a", b"a")]).is_ok());
    assert!(matches!(
        unpack(&[
            manifest(),
            file("com.example.x/a", b"a"),
            file("com.example.x/b", b"b")
        ]),
        Err(UnpackError::TooManyEntries(2))
    ));
    assert!(matches!(
        unpack(&[manifest(), file("com.example.x/a", &[0; 1000])]),
        Err(UnpackError::TooLarge(1000))
    ));
}

/// 끝 표시 뒤에 이어지는 데이터도 푼 양에 든다.
#[test]
fn data_after_the_end_of_the_archive_counts_towards_the_limit() {
    let home = tempfile::tempdir().expect("tempdir");
    let limits = Limits {
        max_entries: 2,
        max_unpacked_bytes: 1000,
    };
    let mut bytes = tar_of(&[manifest()]);
    bytes.resize(bytes.len() + 1024 * 1024, 0);
    assert!(matches!(
        unpack_in(home.path(), &gzip(&bytes), &limits),
        Err(UnpackError::TooLarge(1000))
    ));
}

#[test]
fn a_header_that_lies_about_the_size_is_refused() {
    let home = tempfile::tempdir().expect("tempdir");
    let body = [7u8; 2048];
    for claimed in [1, 1 << 30] {
        let mut lying = header(&file("com.example.x/a", &body));
        lying.set_size(claimed);
        lying.set_cksum();
        let mut bytes = lying.as_bytes().to_vec();
        bytes.extend_from_slice(&body);
        let mut archive = bytes;
        archive.extend_from_slice(&tar_of(&[manifest()]));
        assert!(
            unpack_in(home.path(), &gzip(&archive), &Limits::default()).is_err(),
            "{claimed}"
        );
    }
}

#[test]
fn a_damaged_or_cut_off_file_is_refused() {
    let home = tempfile::tempdir().expect("tempdir");
    let whole = gzip(&tar_of(&[manifest()]));
    let mut checksum = whole.clone();
    let at = checksum.len() - 8;
    checksum[at] ^= 1;
    for bytes in [&whole[..whole.len() - 4], &checksum, b"not gzip"] {
        assert!(matches!(
            unpack_in(home.path(), bytes, &Limits::default()),
            Err(UnpackError::Io(_))
        ));
    }
}
