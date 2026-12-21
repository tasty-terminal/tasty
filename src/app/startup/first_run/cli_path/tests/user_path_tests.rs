use super::*;

/// 레지스트리 대역. 쓰기 횟수를 센다.
#[derive(Default)]
struct FakeStore {
    value: Option<UserPathValue>,
    writes: usize,
}

impl UserPathStore for FakeStore {
    fn read(&self) -> Result<Option<UserPathValue>, String> {
        Ok(self.value.clone())
    }

    fn write(&mut self, value: &UserPathValue) -> Result<(), String> {
        self.value = Some(value.clone());
        self.writes += 1;
        Ok(())
    }
}

const DIR: &str = r"C:\Users\u\Tasty";

fn store(text: &str, expandable: bool) -> FakeStore {
    FakeStore {
        value: Some(UserPathValue {
            text: text.to_owned(),
            expandable,
        }),
        writes: 0,
    }
}

fn zip_register(store: &mut FakeStore, consent: PathConsent) -> Option<ExternalEffect> {
    register(InstallSource::Zip, consent, store, DIR).unwrap()
}

#[test]
fn a_missing_value_is_created() {
    let mut s = FakeStore::default();
    assert_eq!(
        zip_register(&mut s, PathConsent::Granted),
        Some(ExternalEffect::UserPathAppended)
    );
    assert_eq!(
        s.value,
        Some(UserPathValue {
            text: DIR.to_owned(),
            expandable: true
        })
    );
}

/// V-f7: 기존 문자열을 덮지 않고 끝에 한 번만 덧붙이며 값 종류를 그대로 둔다.
#[test]
fn the_folder_is_appended_once_keeping_text_and_kind() {
    for expandable in [false, true] {
        let mut s = store(r"%USERPROFILE%\bin;C:\tools", expandable);
        zip_register(&mut s, PathConsent::Granted);
        zip_register(&mut s, PathConsent::Granted);
        assert_eq!(s.writes, 1);
        assert_eq!(
            s.value,
            Some(UserPathValue {
                text: format!(r"%USERPROFILE%\bin;C:\tools;{DIR}"),
                expandable
            })
        );
    }
}

#[test]
fn a_trailing_separator_is_not_doubled() {
    let mut s = store(r"C:\tools;", true);
    zip_register(&mut s, PathConsent::Granted);
    assert_eq!(s.value.unwrap().text, format!(r"C:\tools;{DIR}"));
}

#[test]
fn no_consent_writes_nothing() {
    let mut s = store(r"C:\tools", true);
    assert_eq!(zip_register(&mut s, PathConsent::NotGranted), None);
    assert_eq!(s.writes, 0);
}

/// 대소문자·끝 구분자만 다른 같은 폴더는 이미 있는 것이다.
#[test]
fn the_same_folder_spelled_differently_writes_nothing() {
    for existing in [
        r"c:\users\U\tasty\",
        r"C:\Users\u\Tasty/",
        r" C:\USERS\U\TASTY ",
    ] {
        let mut s = store(&format!(r"C:\tools;{existing}"), true);
        assert_eq!(
            zip_register(&mut s, PathConsent::Granted),
            None,
            "{existing}"
        );
        assert_eq!(s.writes, 0);
    }
}

/// V-f7: MSI와 출처 불명은 어떤 상태에서도 쓰지 않는다.
#[test]
fn msi_and_unknown_sources_never_write() {
    for source in [InstallSource::Msi, InstallSource::Unknown] {
        for mut s in [FakeStore::default(), store(r"C:\tools", true)] {
            assert_eq!(
                register(source, PathConsent::Granted, &mut s, DIR),
                Ok(None)
            );
            assert_eq!(s.writes, 0, "{source:?}");
        }
    }
}

#[test]
fn the_source_is_unknown_until_it_can_be_identified() {
    assert_eq!(
        InstallSource::detect(Path::new(r"C:\Program Files\tasty\bin\tasty.exe")),
        InstallSource::Unknown
    );
}

/// V-f7: 현 프로세스 PATH에는 없지만 저장된 사용자 Path에 이미 있으면 쓰지 않고 관측 못 함으로 둔다.
#[test]
fn a_stored_folder_missing_from_the_process_path_is_not_written_again() {
    let mut s = store(&format!(r"C:\tools;{DIR}"), true);
    let entry = Path::new(r"C:\Users\u\Tasty\tasty.exe");
    assert_eq!(
        detect(None, entry, &s, DIR),
        CliPathStatus::UserPathUnobserved
    );
    assert_eq!(zip_register(&mut s, PathConsent::Granted), None);
    assert_eq!(s.writes, 0);
}

#[test]
fn detection_reports_registration_and_other_first() {
    let dir = tempfile::tempdir().unwrap();
    let entry = dir.path().join_local("tasty.exe");
    let other = dir.path().join_local("other.exe");
    std::fs::write(&entry, "").unwrap();
    std::fs::write(&other, "").unwrap();
    let s = store(r"C:\tools", true);
    assert_eq!(detect(None, &entry, &s, DIR), CliPathStatus::Unregistered);
    assert_eq!(
        detect(Some(&entry), &entry, &s, DIR),
        CliPathStatus::AlreadyOnPath
    );
    assert_eq!(
        detect(Some(&other), &entry, &s, DIR),
        CliPathStatus::OtherFirst(other.clone())
    );
}

#[test]
fn the_msi_layout_takes_priority_over_a_portable_copy() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join_local("tasty.exe");
    std::fs::write(&exe, b"fixture").unwrap();
    let zip = dir.path().join_local("tasty-zip.layout");
    let msi = dir.path().join_local("tasty-msi.layout");
    assert_eq!(InstallSource::detect(&exe), InstallSource::Unknown);
    std::fs::write(&zip, b"wrong").unwrap();
    assert_eq!(InstallSource::detect(&exe), InstallSource::Unknown);
    std::fs::write(&zip, b"Tasty GUI ZIP 1").unwrap();
    assert_eq!(InstallSource::detect(&exe), InstallSource::Zip);
    std::fs::write(&msi, b"partial").unwrap();
    assert_eq!(InstallSource::detect(&exe), InstallSource::Unknown);
    std::fs::write(&msi, b"Tasty GUI MSI 1").unwrap();
    assert_eq!(InstallSource::detect(&exe), InstallSource::Msi);
    std::fs::remove_file(zip).unwrap();
    assert_eq!(InstallSource::detect(&exe), InstallSource::Msi);
}

#[test]
fn registry_text_round_trips_without_expanding_or_replacing_bytes() {
    for expandable in [true, false] {
        let text = "%USERPROFILE%\\도구;C:\\app \u{20000}";
        let bytes = encode_path(text);
        let value = decode_path(&bytes, expandable).unwrap();
        assert_eq!(value.text, text);
        assert_eq!(value.expandable, expandable);
        assert_eq!(encode_path(&value.text), bytes);
    }
    for invalid in [&[0u8][..], &[0, 216], &[0, 0, 65, 0]] {
        assert!(decode_path(invalid, false).is_err());
    }
}

#[test]
fn registration_never_splits_a_folder_or_changes_existing_spelling() {
    let mut s = store(r#""C:/Users/u/Tasty/";C:\existing"#, true);
    assert_eq!(zip_register(&mut s, PathConsent::Granted), None);
    for path in ["", r"C:\one;D:\two", r"C:\%name%\tools"] {
        assert!(register(InstallSource::Zip, PathConsent::Granted, &mut s, path).is_err());
    }
    assert_eq!(s.writes, 0);
}
