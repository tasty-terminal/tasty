//! 기록 파일의 네 읽기 결과와 쓰기 실패.

use crate::tests::api::{Opened, RecordWrite, RecordsProblem};
use crate::tests::support::*;
use tasty_account_envelope::{DeviceRecord, Generation, KeyEpoch, Mode};
use tasty_account_hub::DeviceName;

fn record(epoch: u64, first: u64) -> DeviceRecord {
    DeviceRecord {
        mode: Mode::Encrypted,
        key_epoch: KeyEpoch::new(epoch).expect("an epoch"),
        generations: [
            Some(Generation::new(first).expect("a generation")),
            None,
            None,
        ],
    }
}

fn read(device: &Device) -> Option<DeviceRecord> {
    let read = device.local.device_record(account(1)).wait();
    read.expect("worker").expect("records")
}

fn write(device: &Device, value: DeviceRecord) -> RecordWrite {
    let written = device.local.set_device_record(account(1), value).wait();
    written.expect("worker").expect("records")
}

#[test]
fn records_outlive_the_login_and_the_app() {
    let mut device = Device::new();
    assert_eq!(read(&device), None);
    let mark = device.sign_in(account(1), "token");
    assert_eq!(write(&device, record(3, 5)), RecordWrite::Written);
    let name = DeviceName::new("책상").expect("a name");
    let written = device.local.set_device_name(Some(name)).wait();
    assert_eq!(written, Ok(Ok(RecordWrite::Written)));
    device
        .local
        .sign_out(mark)
        .wait()
        .expect("worker")
        .expect("signed in");
    device.restart();
    assert_eq!(read(&device), Some(record(3, 5)));
    let name = device.local.device_name().wait();
    assert_eq!(name, Ok(Ok(Some("책상".to_owned()))));
}

/// 읽지 못한 파일은 한 바이트도 바뀌지 않고, 그동안 로그인과 기록을 받지 않는다.
#[test]
fn a_file_that_cannot_be_used_is_left_alone() {
    let hub = |fields: &str| format!(r#"{{"version":1,"hubs":{{"{HUB}":{{{fields}}}}}}}"#);
    let flags = r#""login_item":false,"key_item":false,"key_discard":false"#;
    let seen = |seen: &str| {
        let id = account(1);
        hub(&format!(r#"{flags},"accounts":{{"{id}":{seen}}}"#))
    };
    let damaged = [
        String::new(),
        "{".to_owned(),
        r#"{"hubs":{}}"#.to_owned(),
        r#"{"version":0,"hubs":{}}"#.to_owned(),
        hub(""),
        hub(r#""login_item":false,"key_item":false"#),
        hub(&format!(r#""login":"zz",{flags}"#)),
        seen(r#"{"mode":"other","key_epoch":1,"generations":[null,null,null]}"#),
        seen(r#"{"mode":"plain","key_epoch":0,"generations":[null,null,null]}"#),
        seen(r#"{"mode":"plain","key_epoch":1,"generations":[9007199254740992,null,null]}"#),
        seen(r#"{"mode":"plain","key_epoch":1,"generations":[null,null]}"#),
    ];
    let newer = r#"{"version":2,"hubs":[]}"#.to_owned();
    let cases = damaged.map(|text| (text, RecordsProblem::Damaged));
    for (text, problem) in cases.into_iter().chain([(newer, RecordsProblem::Newer)]) {
        let mut device = Device::new();
        std::fs::write(device.record(), &text).expect("write");
        let opened = device.open();
        assert!(
            matches!(&opened, Opened::Unusable(p) if *p == problem),
            "{text}: {opened:?}"
        );
        let mark = device.local.begin_attempt().expect("a mark");
        assert!(device.save(mark, account(1), "token").is_err(), "{text}");
        let refused = device
            .local
            .set_device_record(account(1), record(1, 1))
            .wait();
        assert_eq!(refused, Ok(Err(problem.clone())), "{text}");
        assert_eq!(device.local.device_name().wait(), Ok(Err(problem)));
        device.restart();
        assert_eq!(
            std::fs::read(device.record()).expect("read"),
            text.as_bytes()
        );
        assert_eq!(device.store.state().opens, 0);
    }
    // 대조: 같은 꼴의 맞는 파일은 읽는다.
    let device = Device::new();
    let good = seen(r#"{"mode":"plain","key_epoch":1,"generations":[0,null,9007199254740991]}"#);
    std::fs::write(device.record(), good).expect("write");
    assert_eq!(read(&device).expect("a record").mode, Mode::Plain);
}

#[test]
fn an_unreadable_file_is_read_again_later() {
    let mut device = Device::new();
    write(&device, record(3, 5));
    device.restart();
    let unblock = device.block_record();
    let opened = device.open();
    assert!(
        matches!(opened, Opened::Unusable(RecordsProblem::Unreadable(_))),
        "{opened:?}"
    );
    let mark = device.local.begin_attempt().expect("a mark");
    assert!(device.save(mark, account(1), "token").is_err());
    unblock();
    device.assert_signed_out();
    assert_eq!(read(&device), Some(record(3, 5)));
}

/// 끊긴 링크를 처음 쓰는 기기로 보지 않는다.
#[cfg(unix)]
#[test]
fn a_dangling_link_is_not_a_missing_file() {
    let device = Device::new();
    std::os::unix::fs::symlink("gone", device.record()).expect("a link");
    let opened = device.open();
    assert!(
        matches!(opened, Opened::Unusable(RecordsProblem::Unreadable(_))),
        "{opened:?}"
    );
}

/// 쓰지 못한 기록은 메모리의 것을 계속 쓰고, 다음 쓰기와 끝날 때 다시 쓴다.
#[test]
fn a_record_that_could_not_be_written_is_written_later() {
    for by_next_write in [true, false] {
        let mut device = Device::new();
        write(&device, record(3, 5));
        let unblock = device.block_record();
        let written = write(&device, record(4, 6));
        assert!(matches!(written, RecordWrite::InMemory(_)), "{written:?}");
        assert_eq!(read(&device), Some(record(4, 6)));
        unblock();
        if by_next_write {
            let written = device.local.set_device_name(None).wait();
            assert_eq!(written, Ok(Ok(RecordWrite::Written)));
            let json = device.record_json();
            assert_eq!(
                json["hubs"][HUB]["accounts"][account(1).to_string()]["key_epoch"],
                4
            );
        }
        device.restart();
        assert_eq!(read(&device), Some(record(4, 6)));
    }
}

/// 바뀐 것이 없으면 파일을 쓰지 않는다.
#[test]
fn a_record_that_did_not_change_is_not_written_again() {
    let device = Device::new();
    assert_eq!(write(&device, record(3, 5)), RecordWrite::Written);
    let unblock = device.block_record();
    assert_eq!(write(&device, record(3, 5)), RecordWrite::Written);
    assert!(matches!(
        write(&device, record(3, 6)),
        RecordWrite::InMemory(_)
    ));
    unblock();

    let mut device = Device::new();
    device.assert_signed_out();
    device.restart();
    assert!(!device.record().exists());
}

/// 기기 이름은 로그에 남길 수 있는 글에 나오지 않는다.
#[test]
fn the_device_name_stays_out_of_debug() {
    let records = crate::records::Records {
        device_name: Some("NAME-RECORD-37".to_owned()),
        hubs: [(HUB.to_owned(), Default::default())].into(),
    };
    let text = format!("{records:?}");
    assert!(
        text.contains(HUB) && !text.contains("NAME-RECORD-37"),
        "{text}"
    );
}
