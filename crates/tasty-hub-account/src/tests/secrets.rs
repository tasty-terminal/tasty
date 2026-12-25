//! 비밀이 로그, 오류 문구, `Debug`, 기록 파일에 나오지 않는다.

use std::io::Write;
use std::sync::{Arc, Mutex, mpsc};

use crate::tests::api::{
    ChangeEnd, FetchEnd, Item, KeyError, KeyStateHash, LeftItems, Login, NewPassword, Opened,
    Password, RecordWrite, SignOut, Storage,
};
use crate::tests::hub::{FakeHub, Next, OVERVIEW, REVOKE, TOKEN as TOKEN_REQUEST};
use crate::tests::rig::{answer, wait};
use crate::tests::sign_in::{self, WAIT};
use crate::tests::stored::{KEYS, SAVED_AT, document};
use crate::tests::support::*;
use tasty_account_envelope::{DataKey, KeyEpoch, KeyState};
use tracing_subscriber::fmt::MakeWriter;

const TOKEN: &str = "refresh/SECRET+token=93";
const KEY: [u8; 32] = *b"data-key-SECRET-0123456789abcdef";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the log").extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// 비밀이 찍힐 수 있는 모양: 원문, 바이트 배열, 16진수, Base64, 퍼센트 인코딩.
fn shapes(secret: &[u8]) -> Vec<String> {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let base64 = secret.chunks_exact(3).flat_map(|chunk| {
        let bits = chunk
            .iter()
            .fold(0, |bits, byte| bits << 8 | usize::from(*byte));
        [18, 12, 6, 0].map(|shift| char::from(DIGITS[bits >> shift & 63]))
    });
    let base64 = base64.collect::<String>();
    let list = format!("{secret:?}");
    let percent = secret.iter().map(|byte| match byte {
        b if b.is_ascii_alphanumeric() || b"-_.~".contains(b) => char::from(*b).to_string(),
        b => format!("%{b:02X}"),
    });
    let hex = secret
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    vec![
        String::from_utf8_lossy(secret).into_owned(),
        list.trim_matches(['[', ']']).to_owned(),
        hex.to_uppercase(),
        hex,
        base64.replace('+', "-").replace('/', "_"),
        base64,
        percent.collect(),
    ]
}

fn found(text: &str) -> Vec<String> {
    let shapes = [TOKEN.as_bytes(), &KEY].map(shapes).concat();
    shapes
        .into_iter()
        .filter(|shape| text.contains(shape))
        .collect()
}

/// worker 스레드의 로그까지 모으려면 전역 구독자가 필요하다. 함께 도는 다른 시험의 로그가 섞여도 여기의 비밀은 없다.
#[test]
fn secrets_stay_out_of_logs_errors_debug_and_the_record() {
    let log = Log::default();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(log.clone())
        .init();
    for secret in [TOKEN.as_bytes(), &KEY] {
        for shape in shapes(secret) {
            assert!(!found(&format!("x{shape}x")).is_empty(), "{shape}");
        }
    }

    let mut device = Device::new();
    let mut shown = String::new();
    let state = KeyStateHash::of(&KeyState::Plain {
        key_epoch: KeyEpoch::FIRST,
    });
    let mark = device.sign_in(account(1), TOKEN);
    let key = || DataKey::from_bytes(&KEY);
    shown += &format!(
        "{:?}",
        device
            .local
            .store_data_key(device.local.key_work(mark), state, key())
            .wait()
    );
    shown += &format!("{:?}", device.local.data_key(mark, state).wait());
    shown += &format!("{:?}", device.open());
    device.restart();
    shown += &format!("{:?}", device.open());
    // 지금 저장소에는 두 비밀이 모두 있다.
    let items = device.store.state().items.clone();
    assert!(items[&Item::Login].ends_with(TOKEN.as_bytes()));
    assert!(items[&Item::DataKey].ends_with(&KEY));
    let mut records = std::fs::read_to_string(device.record()).expect("the record");

    // 모든 실패 길을 지난다. 깨진 항목에는 비밀이 들어 있다.
    for (item, bytes) in &items {
        let broken = [&[9], bytes.as_slice()].concat();
        let mut device = Device::from_disk(&Disk {
            items: [(name(*item), broken)].into(),
            record: Some(records.clone().into_bytes()),
        });
        shown += &format!("{:?}", device.open());
        device.restart();
        shown += &format!("{:?}", device.open());
    }
    let first = mark;
    let mut errors = String::new();
    let fail_all = |device: &Device, ops: &[Op], error: &KeyError| {
        for op in ops {
            device.fail(*op, Item::Login, error.clone());
            device.fail(*op, Item::DataKey, error.clone());
        }
    };
    for error in [denied(), unavailable(), KeyError::Damaged] {
        errors += &error.to_string();
        // 저장된 로그인을 읽지 못한다.
        let mark = device.sign_in(account(1), TOKEN);
        device.restart();
        fail_all(&device, &[Op::Get], &error);
        shown += &format!("{:?}", device.open());
        device.heal();

        // 로그인한 채로 쓰기와 지우기가 실패한다.
        let mark = match device.open() {
            Opened::SignedIn(login, _) => {
                assert_eq!(login.mark, mark);
                mark
            }
            _ => device.sign_in(account(1), TOKEN),
        };
        let stored = device
            .local
            .store_data_key(device.local.key_work(mark), state, key())
            .wait();
        assert_eq!(stored, Ok(Ok(Storage::System)));
        fail_all(&device, &[Op::Set, Op::Delete], &error);
        let out = device.local.sign_out(mark).wait();
        assert_eq!(out, Ok(Ok(SignOut::KeyKept(error.clone()))));
        shown += &format!("{out:?}");
        let stored = device
            .local
            .store_data_key(device.local.key_work(mark), state, key())
            .wait();
        assert_eq!(stored, Ok(Ok(Storage::MemoryNoKeyStore(error.clone()))));
        shown += &format!("{stored:?}");
        device
            .save(mark, account(1), TOKEN)
            .expect("kept in memory");
        let login = device.signed_in();
        assert_eq!(login.storage, Storage::MemoryNoKeyStore(error.clone()));
        shown += &format!("{login:?}");
        device.heal();
        device.fail(Op::Delete, Item::Login, error.clone());
        let out = device.local.sign_out(mark).wait();
        let kept = match &error {
            KeyError::Unavailable(_) => {
                let left = LeftItems {
                    login: true,
                    key: false,
                    key_unmarked: false,
                };
                SignOut::ItemsLeft(left, error, RecordWrite::Written)
            }
            _ => SignOut::LoginKept(error, RecordWrite::Written),
        };
        assert_eq!(out, Ok(Ok(kept)));
        shown += &format!("{out:?}");
        device.heal();
    }
    let stale = device
        .save(first, account(1), TOKEN)
        .expect_err("an old login");
    errors += &stale.to_string();
    shown += &format!("{stale:?}");
    records += &std::fs::read_to_string(device.record()).expect("the record");
    device.restart();
    let (account_shown, hidden) = use_an_account();
    shown += &account_shown;

    let log = String::from_utf8(log.0.lock().expect("the log").clone()).expect("text");
    assert_clean(&log, &shown, &errors, &records, &hidden);
}

/// 모은 자리마다 무해한 값은 있고 비밀은 없다.
fn assert_clean(log: &str, shown: &str, errors: &str, records: &str, hidden: &[String]) {
    for (place, text, harmless) in [
        ("log", log, "denied"),
        ("log", log, "with an unknown code"),
        ("log", log, "HTTP 403, unknown code"),
        ("debug", shown, "RefreshToken([redacted])"),
        ("debug", shown, "AuthorizeUrl([redacted])"),
        ("debug", shown, "login_provider: Github"),
        ("debug", shown, "Refused { status: 403, code: None }"),
        ("debug", shown, "KeyOperation { task: Change"),
        ("debug", shown, "DamagedSlots(Cleanup { task: Change"),
        ("debug", shown, "Unconfirmed(PendingChange { account: "),
        ("debug", shown, "Committed { new_key: Some(NewKey { task: "),
        ("debug", shown, "Snapshot { account: "),
        ("debug", shown, "Slot { id: "),
        ("debug", shown, "Fetched(..)"),
        ("debug", shown, "Moved(Snapshot { "),
        ("debug", shown, "SaveTarget { snapshot: "),
        ("errors", errors, "the login has ended"),
        ("record", records, "login_item"),
    ] {
        assert!(text.contains(harmless), "{place} was not collected");
        assert_eq!(found(text), [""; 0], "{place}");
        // 로그인 주소의 무작위 값, 공유 암호, 복구 키, 새 데이터 키, 저장 칸의 문서와 저장한 때, 계정의
        // 표시 이름.
        for part in hidden.iter().map(String::as_str).chain(["mina"]) {
            assert!(!text.contains(part), "{place}: {part}");
        }
    }
}

/// 비밀이 든 토큰, 코드, 서버의 글로 로그인부터 로그아웃까지 지난다. 돌려주는 것은 `Debug`로 찍은 것과, 나오면
/// 안 되는 값이다.
fn use_an_account() -> (String, Vec<String>) {
    let hub = FakeHub::start();
    hub.state().prefix = TOKEN.to_owned();
    let mut device = Device::at(&hub.url);
    let mut shown = String::new();
    let refuse = |status, field: &str| {
        let body = serde_json::json!({
            field: TOKEN, "error_description": TOKEN, "title": TOKEN, "detail": TOKEN
        });
        Next::Refuse(status, None, body.to_string())
    };

    // 거절과 실패. 서버의 글에 비밀이 들어 있다.
    let (sign_in, ended) = sign_in::start(&device, sign_in::options());
    hub.refuse(sign_in.url().expose(), TOKEN);
    shown += &format!("{:?}", ended.recv_timeout(WAIT));
    for next in [refuse(400, "error"), refuse(500, "error"), Next::LoseAnswer] {
        hub.next(TOKEN_REQUEST, next);
        let (sign_in, ended) = sign_in::start(&device, sign_in::options());
        hub.approve(sign_in.url().expose(), account(1));
        shown += &format!("{sign_in:?} {:?}", ended.recv_timeout(WAIT));
    }

    let (sign_in, ended) = sign_in::start(&device, sign_in::options());
    let address = url::Url::parse(sign_in.url().expose()).expect("an address");
    let mut hidden = address
        .query_pairs()
        .filter(|(name, _)| name == "state" || name == "code_challenge")
        .map(|(_, value)| value.into_owned())
        .collect::<Vec<_>>();
    assert_eq!(hidden.len(), 2);
    hub.approve(sign_in.url().expose(), account(1));
    let login = ended.recv_timeout(WAIT).expect("an end");
    shown += &format!("{sign_in:?} {login:?} {:?}", device.account);
    let bytes = device.store.state().items[&Item::Login].clone();
    assert!(!found(&String::from_utf8_lossy(&bytes)).is_empty());

    device.restart();
    let login = sign_in::opened_login(&device);
    let ask = || {
        let (sender, answer) = mpsc::channel();
        login.read(Vec::new(), move |result| {
            sender.send(result).expect("the test waits")
        });
        answer.recv_timeout(WAIT).expect("an answer")
    };
    shown += &format!("{:?}", ask().expect("an overview"));
    let profile = login.profile().expect("a profile");
    assert_eq!(profile.display_name.as_deref(), Some("mina"));
    shown += &format!("{profile:?}");
    shown += &change_passwords(&hub, &device, &login, &mut hidden);
    hub.next(OVERVIEW, refuse(403, "code"));
    let error = ask().expect_err("refused");
    shown += &format!("{error:?}");
    hub.expire_access();
    hub.next(TOKEN_REQUEST, refuse(400, "error"));
    let error = ask().expect_err("refused");
    shown += &format!("{error:?}");

    // 새 데이터 키가 키 저장소에만 있다.
    shown += &std::fs::read_to_string(device.record()).expect("the record");
    hub.next(REVOKE, refuse(400, "error"));
    let (sender, ended) = mpsc::channel();
    let done = move |end| sender.send(end).expect("the test waits");
    device.account.sign_out(&login, done).expect("a thread");
    shown += &format!("{:?}", ended.recv_timeout(WAIT));
    (shown, hidden)
}

/// 암호를 켜고, 손상된 칸을 비우며 바꾸다가 결과를 모르게 되고, 나중에 확정한다.
fn change_passwords(
    hub: &FakeHub,
    device: &Device,
    login: &Login,
    hidden: &mut Vec<String>,
) -> String {
    const PASSWORDS: [&str; 2] = ["pass/SECRET+one=17", "pass/SECRET+two=28"];
    const DOCUMENTS: [&str; 2] = ["doc/SECRET+one=36", "doc/SECRET+two=47"];
    let mut shown = String::new();
    let snapshot = || wait(&answer(|done| login.read(Vec::new(), done))).expect("a snapshot");
    let new = |text: &str| NewPassword::check(text, text).expect("a good password");
    let hide = |secret: &[u8], hidden: &mut Vec<String>| hidden.extend(shapes(secret));
    let mut keep = |end: ChangeEnd, shown: &mut String| {
        *shown += &format!("{end:?}");
        let ChangeEnd::Committed { new_key, kept, .. } = end else {
            panic!("not committed: {end:?}");
        };
        *shown += &format!("{:?}", kept.wait());
        let key = new_key.expect("a new key");
        let key = key.recovery_key().expect("a recovery key");
        hide(key.as_bytes(), hidden);
        hide(key.to_text().as_bytes(), hidden);
        let item = device.store.state().items[&Item::DataKey].clone();
        hide(&item[item.len() - 32..], hidden);
    };

    let save = |name: &str| hub.stored(account(1), |stored| stored.other_saves(0, &document(name)));
    save(DOCUMENTS[0]);
    let read = snapshot();
    let slot = &read.slots().expect("open")[0];
    assert_eq!(slot.saved_at.as_deref(), Some(SAVED_AT));
    shown += &format!(
        "{slot:?} {:?} {:?}",
        read.to_save(slot.id),
        read.to_clear(slot.id)
    );
    for _ in 0..2 {
        let target = read.to_fetch(slot.id).expect("it can be read");
        shown += &format!("{target:?}");
        let end = wait(&answer(|done| login.fetch(target, done)));
        shown += &format!("{end:?}");
        if let FetchEnd::Fetched(document) = end {
            assert_eq!(document.header().slot_name.as_deref(), Some(DOCUMENTS[0]));
        }
        // 두 번째는 바뀐 칸이다.
        save(DOCUMENTS[1]);
    }

    let operation = snapshot().to_enable(new(PASSWORDS[0])).expect("plain");
    let end = wait(&answer(|done| login.run(operation, done))).end;
    keep(end, &mut shown);

    hub.stored(account(1), |stored| {
        stored.set(1, Some(b"XXXX\x01".to_vec()))
    });
    let current = Password::new(PASSWORDS[0]);
    shown += &format!("{current:?} {:?}", new(PASSWORDS[1]));
    let operation = snapshot().to_change(current, new(PASSWORDS[1]));
    shown += &format!("{:?} {operation:?}", snapshot());
    let operation = operation.expect("encrypted");
    let end = wait(&answer(|done| login.run(operation, done))).end;
    shown += &format!("{end:?}");
    let ChangeEnd::DamagedSlots(cleanup) = end else {
        panic!("nothing to clear: {end:?}");
    };
    hub.next(KEYS, Next::LoseAnswer);
    hub.next(KEYS, Next::LoseAnswer);
    // 비운 뒤의 읽기는 되고 확인은 실패한다.
    hub.next(OVERVIEW, Next::Before(Box::new(|_| {})));
    hub.next(OVERVIEW, Next::Refuse(503, None, TOKEN.to_owned()));
    let end = wait(&answer(|done| login.clean(cleanup, done)))
        .finished
        .end;
    shown += &format!("{end:?}");
    let ChangeEnd::Unconfirmed(pending) = end else {
        panic!("known: {end:?}");
    };
    let end = wait(&answer(|done| login.confirm(&pending, done))).end;
    keep(end, &mut shown);
    for text in PASSWORDS.into_iter().chain(DOCUMENTS) {
        hide(text.as_bytes(), hidden);
    }
    hidden.push(SAVED_AT.to_owned());
    shown
}
