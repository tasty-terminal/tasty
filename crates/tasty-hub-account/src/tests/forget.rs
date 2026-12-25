//! 손상된 기록 지우기.

use crate::tests::api::{ForgetRecords, Item, KeyError, Opened, RecordsProblem};
use crate::tests::data_key::device_with_key;
use crate::tests::support::*;

const BROKEN: &[u8] = b"{ broken";

/// 로그인과 데이터 키가 저장돼 있는데 기록 파일이 손상된 기기.
pub fn damaged_device() -> Device {
    let (device, _) = device_with_key();
    std::fs::write(device.record(), BROKEN).expect("write");
    let opened = device.open();
    assert!(
        matches!(opened, Opened::Unusable(RecordsProblem::Damaged)),
        "{opened:?}"
    );
    device.store.state().calls.clear();
    device.store.state().disks.clear();
    device
}

fn forget(device: &Device) -> ForgetRecords {
    device.local.forget_records().wait().expect("the worker")
}

/// 지운 로그인의 토큰과 옮기지 못한 까닭.
fn forgotten(device: &Device) -> (Option<String>, Option<String>) {
    match forget(device) {
        ForgetRecords::Forgotten { login, file_kept } => {
            (login.map(|token| token.expose().to_owned()), file_kept)
        }
        other => panic!("not forgotten: {other:?}"),
    }
}

fn backup(device: &Device) -> std::path::PathBuf {
    device.record().with_file_name("hub-account.json.bak")
}

const ALL: [(Op, Item); 3] = [
    (Op::Get, Item::Login),
    (Op::Delete, Item::DataKey),
    (Op::Delete, Item::Login),
];

#[test]
fn forgetting_empties_the_key_store_before_it_moves_the_file() {
    let device = damaged_device();
    assert_eq!(forgotten(&device), (Some("token".to_owned()), None));
    assert_eq!(device.calls(), ALL);
    // 키 저장소를 부르는 동안에는 파일이 그대로다.
    let disks = device.store.state().disks.clone();
    assert!(!disks.is_empty());
    for disk in disks {
        assert_eq!(disk.record.as_deref(), Some(BROKEN));
    }
    assert!(!device.has(Item::Login) && !device.has(Item::DataKey));
    assert!(!device.record().exists());
    assert_eq!(std::fs::read(backup(&device)).expect("the backup"), BROKEN);
    // 처음 쓰는 기기가 된다.
    device.assert_signed_out();
    device.sign_in(account(2), "next");
    assert_eq!(device.signed_in().account, account(2));
}

#[test]
fn forgetting_stops_when_an_item_cannot_be_read_or_deleted() {
    for (step, call) in ALL.into_iter().enumerate() {
        for error in [denied(), unavailable()] {
            let device = damaged_device();
            device.fail(call.0, call.1, error.clone());
            let kept = forget(&device);
            assert!(
                matches!(&kept, ForgetRecords::ItemsKept(e) if *e == error),
                "{kept:?}"
            );
            assert_eq!(device.calls(), ALL[..=step]);
            assert_eq!(std::fs::read(device.record()).expect("the file"), BROKEN);
            assert!(!backup(&device).exists());
            // 다시 하면 된다.
            device.heal();
            forgotten(&device);
            assert!(!device.has(Item::Login) && !device.has(Item::DataKey));
        }
    }
    // 저장소를 여는 것이 거부됐다.
    let device = damaged_device();
    device.store.state().open_error = Some(denied());
    assert!(matches!(forget(&device), ForgetRecords::ItemsKept(_)));
    assert!(device.record().exists());
}

#[test]
fn forgetting_works_without_items_or_a_key_store() {
    // 저장소를 열 수 없으면 지울 항목이 없다.
    let device = damaged_device();
    device.store.state().open_error = Some(unavailable());
    assert_eq!(forgotten(&device), (None, None));
    assert_eq!(device.calls(), []);
    assert!(!device.record().exists());

    // 항목이 없거나 로그인 항목이 깨졌으면 끊을 로그인이 없다.
    for bytes in [None, Some(b"broken".to_vec())] {
        let device = damaged_device();
        device.store.state().items.clear();
        if let Some(bytes) = bytes {
            device.store.state().items.insert(Item::Login, bytes);
        }
        assert_eq!(forgotten(&device), (None, None));
        assert!(!device.has(Item::Login));
        assert!(!device.record().exists());
    }
    let device = damaged_device();
    device.fail(Op::Get, Item::Login, KeyError::Damaged);
    assert_eq!(forgotten(&device), (None, None));
    assert!(!device.has(Item::Login));
}

/// 파일만 옮기지 못했다. 로그인은 지웠으므로 끊을 토큰을 준다. 다시 부르면 파일만 옮긴다.
#[test]
fn a_file_that_cannot_be_moved_stays() {
    let device = damaged_device();
    fill_backups(&device);
    let (login, file_kept) = forgotten(&device);
    assert_eq!(login.as_deref(), Some("token"));
    assert!(file_kept.is_some());
    assert_eq!(std::fs::read(device.record()).expect("the file"), BROKEN);
    assert!(!device.has(Item::Login) && !device.has(Item::DataKey));
    assert!(matches!(device.open(), Opened::Unusable(_)));

    std::fs::remove_file(backup(&device)).expect("remove");
    assert_eq!(forgotten(&device), (None, None));
    assert!(!device.record().exists());
}

/// 백업 이름을 모두 써서 옮기기를 실패시킨다.
pub fn fill_backups(device: &Device) {
    std::fs::write(backup(device), "taken").expect("write");
    for n in 2..=9 {
        let name = format!("hub-account.json.bak.{n}");
        std::fs::write(device.record().with_file_name(name), "taken").expect("write");
    }
}

/// 확인하는 동안 파일이 바뀌었으면 아무것도 지우지 않고 다시 읽은 결과를 준다.
#[test]
fn only_a_damaged_record_is_forgotten() {
    let (good, mark) = device_with_key();
    let good = std::fs::read(good.record()).expect("the record");
    let newer = br#"{"version":2}"#.to_vec();
    for bytes in [good, newer] {
        let device = damaged_device();
        std::fs::write(device.record(), &bytes).expect("write");
        let result = forget(&device);
        assert!(
            matches!(
                result,
                ForgetRecords::NotDamaged(
                    // 다른 기기의 표식이라 로그인은 되살리지 않는다.
                    Opened::SignedOut { .. } | Opened::Unusable(RecordsProblem::Newer)
                )
            ),
            "{result:?} {mark:?}"
        );
        assert!(device.has(Item::DataKey));
        assert!(!backup(&device).exists());
    }
    let device = damaged_device();
    std::fs::remove_file(device.record()).expect("remove");
    let unblock = device.block_record();
    let result = forget(&device);
    let unreadable = matches!(
        result,
        ForgetRecords::NotDamaged(Opened::Unusable(RecordsProblem::Unreadable(_)))
    );
    assert!(unreadable, "{result:?}");
    assert_eq!(device.calls(), []);
    unblock();

    // 기록을 이미 읽어 쓰고 있으면 파일이 밖에서 깨졌어도 로그인을 지우지 않는다.
    let (device, mark) = device_with_key();
    device.signed_in();
    std::fs::write(device.record(), BROKEN).expect("write");
    let result = forget(&device);
    assert!(
        matches!(&result, ForgetRecords::NotDamaged(Opened::SignedIn(login, _)) if login.mark == mark),
        "{result:?}"
    );
}
