//! 비밀을 두는 곳과 그 안에 쓰는 바이트.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};
use tasty_account_envelope::{DATA_KEY_LEN, DataKey};
use tasty_account_hub::{HubUrl, RefreshToken, Uuid};
use zeroize::Zeroizing;

use crate::local::{KeyStateHash, LoginMark};

/// 키 저장소에서 항목을 묶는 이름.
const SERVICE: &str = "tasty-hub";

/// 항목 내용의 첫 바이트.
const FORMAT: u8 = 1;

/// 키 저장소의 항목. Tasty 홈과 Hub마다 하나씩이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    /// 로그인 표식, 계정, refresh token.
    Login,
    /// 계정, 키 상태의 해시, 데이터 키.
    DataKey,
}

/// 키 저장소의 실패. 문구에 비밀은 들어가지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("the key store has no such item")]
    Missing,
    /// 저장소가 잠겨 있거나 접근을 거부했다.
    #[error("{0}")]
    Denied(String),
    /// 저장소가 없거나, 거부인지 구별할 수 없는 실패다.
    #[error("{0}")]
    Unavailable(String),
    /// 항목이 있지만 읽을 수 없는 내용이다.
    #[error("the item in the key store is damaged")]
    Damaged,
}

impl KeyError {
    /// 로그에 남기는 이름.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Denied(_) => "denied",
            Self::Unavailable(_) => "unavailable",
            Self::Damaged => "damaged",
        }
    }
}

impl From<Error> for KeyError {
    fn from(error: Error) -> Self {
        let status = os_status(&error);
        if let Some(sorted) = status.and_then(|code| sort_os_status(code, &error)) {
            return sorted;
        }
        match error {
            Error::NoEntry => Self::Missing,
            Error::NoStorageAccess(_) => Self::Denied(error.to_string()),
            // 두 오류는 읽은 바이트를 들고 있으므로 원문을 쓰지 않는다.
            Error::BadEncoding(_) | Error::BadDataFormat(..) => Self::Damaged,
            Error::Ambiguous(_) => {
                Self::Unavailable("the key store has several items of the same name".to_owned())
            }
            other => Self::Unavailable(other.to_string()),
        }
    }
}

/// macOS 키체인이 준 코드를 나눈다. 저장소 크레이트의 갈래로는 사용자의 거부와 키체인이 없는 것을 구별할 수 없다.
/// 여기에 없는 코드는 `None`이고 그 갈래를 따른다.
fn sort_os_status(code: i32, error: &Error) -> Option<KeyError> {
    match code {
        // 사용자가 거부했다. 창을 띄울 수 없는 세션이다. 거부한 뒤 새로 추가하려다 이미 있다는 답을 받았다. 암호가 틀렸다.
        -128 | -25308 | -25299 | -25293 => Some(KeyError::Denied(error.to_string())),
        // 기본 키체인이 없다. 저장하려는 키체인이 없거나 깨져 뜬 창을 닫았다. 쓸 수 없다, 없다, 깨졌다.
        -25307 | -60006 | -25291 | -25294 | -25295 => {
            Some(KeyError::Unavailable(error.to_string()))
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn os_status(error: &Error) -> Option<i32> {
    let (Error::NoStorageAccess(cause) | Error::PlatformFailure(cause)) = error else {
        return None;
    };
    let cause = cause.downcast_ref::<security_framework::base::Error>()?;
    Some(cause.code())
}

#[cfg(not(target_os = "macos"))]
fn os_status(_: &Error) -> Option<i32> {
    None
}

/// 비밀을 두는 곳. 한 스레드가 한 번에 하나씩 부른다. 잠금 해제 창을 기다리는 동안 막을 수 있다.
pub trait KeyStore: Send {
    /// 저장소를 쓸 수 있는지 본다. 이미 열려 있으면 아무것도 하지 않는다.
    fn open(&mut self) -> Result<(), KeyError>;
    fn get(&mut self, item: Item) -> Result<Zeroizing<Vec<u8>>, KeyError>;
    fn set(&mut self, item: Item, secret: &[u8]) -> Result<(), KeyError>;
    /// 항목이 없으면 [`KeyError::Missing`]이다.
    fn delete(&mut self, item: Item) -> Result<(), KeyError>;
}

type SystemStore = Arc<dyn CredentialStoreApi + Send + Sync>;

/// 저장소와의 연결이 끊겼으면 다시 연다. Linux에서는 키 저장소가 따로 도는 서비스라 다시 뜰 수 있다. macOS와 Windows에는
/// 다시 이을 연결이 없다.
const RECONNECTS: bool = cfg!(target_os = "linux");

/// OS의 키 저장소. Linux는 Secret Service, macOS는 로그인 키체인, Windows는 자격 증명 관리자다.
pub struct OsKeyStore {
    store: Option<SystemStore>,
    /// 지금 열린 `store`가 한 번이라도 답했다. 그 뒤의 실패만 연결이 끊긴 것으로 본다.
    answered: bool,
    reconnects: bool,
    open_system: Box<dyn FnMut() -> Result<SystemStore, KeyError> + Send>,
    /// 항목 이름의 뒷부분. 키 저장소는 OS 사용자마다 하나인데 Tasty 홈은 여럿일 수 있다. 두 홈이 refresh token 하나를
    /// 함께 쓰면 한쪽이 바꾼 뒤 다른 쪽이 옛 토큰을 보내 로그인이 폐기되므로 홈을 이름에 넣는다.
    place: String,
}

impl OsKeyStore {
    /// `home`은 Tasty 홈의 절대 경로다. 저장소는 처음 쓸 때 연다.
    pub fn new(home: &Path, hub: &HubUrl) -> Self {
        Self {
            store: None,
            answered: false,
            reconnects: RECONNECTS,
            open_system: Box::new(open_system_store),
            place: format!("{hub} {}", home.display()),
        }
    }

    /// 일을 한 번 한다. 답하던 저장소의 연결이 끊겼으면 새로 열어 한 번 더 한다.
    fn with_entry<T>(
        &mut self,
        item: Item,
        run: impl Fn(&Entry) -> keyring_core::Result<T>,
    ) -> Result<T, KeyError> {
        let may_reconnect = self.reconnects && self.answered;
        match self.call(item, &run) {
            Err(Failure { lost: true, .. }) if may_reconnect => {
                tracing::debug!("the key store stopped answering and is opened again");
                self.call(item, &run)
            }
            result => result,
        }
        .map_err(|failure| failure.error)
    }

    fn call<T>(
        &mut self,
        item: Item,
        run: impl Fn(&Entry) -> keyring_core::Result<T>,
    ) -> Result<T, Failure> {
        let closed = |error| Failure { error, lost: false };
        self.open().map_err(closed)?;
        let store = self.store.as_ref().ok_or_else(|| {
            closed(KeyError::Unavailable(
                "the key store of the system is not open".to_owned(),
            ))
        })?;
        let result = store
            .build(SERVICE, &user_name(item, &self.place), Some(&modifiers()))
            .and_then(|entry| run(&entry));
        self.answered = true;
        result.map_err(|error| {
            let several = matches!(error, Error::Ambiguous(_));
            let error = KeyError::from(error);
            let unavailable = matches!(error, KeyError::Unavailable(_));
            if unavailable {
                // 다음에는 새로 연다.
                self.store = None;
                self.answered = false;
            }
            Failure {
                error,
                lost: unavailable && !several,
            }
        })
    }
}

/// 일 한 번의 실패.
struct Failure {
    error: KeyError,
    /// 저장소가 이 일을 판단하지 못했다. 연결이 끊긴 것일 수 있다.
    lost: bool,
}

impl KeyStore for OsKeyStore {
    fn open(&mut self) -> Result<(), KeyError> {
        if self.store.is_none() {
            self.store = Some((self.open_system)()?);
            self.answered = false;
        }
        Ok(())
    }

    fn get(&mut self, item: Item) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        self.with_entry(item, |entry| entry.get_secret().map(Zeroizing::new))
    }

    fn set(&mut self, item: Item, secret: &[u8]) -> Result<(), KeyError> {
        self.with_entry(item, |entry| entry.set_secret(secret))
    }

    fn delete(&mut self, item: Item) -> Result<(), KeyError> {
        self.with_entry(item, Entry::delete_credential)
    }
}

fn user_name(item: Item, place: &str) -> String {
    let name = match item {
        Item::Login => "login",
        Item::DataKey => "slot-key",
    };
    format!("{name} {place}")
}

/// Windows의 기본값은 도메인 프로필을 따라 다른 컴퓨터로 옮겨질 수 있다.
fn modifiers() -> HashMap<&'static str, &'static str> {
    if cfg!(windows) {
        HashMap::from([("persistence", "Local")])
    } else {
        HashMap::new()
    }
}

#[cfg(target_os = "linux")]
fn open_system_store() -> Result<SystemStore, KeyError> {
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}

#[cfg(target_os = "macos")]
fn open_system_store() -> Result<SystemStore, KeyError> {
    use apple_native_keyring_store::keychain::{Store, decode_error};
    use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};

    // 저장소 크레이트는 키체인이 없어도 열린다. 기본 키체인이 있는지 먼저 물어 다른 OS처럼 여기서 실패하게 한다. 저장소
    // 크레이트가 항목을 다룰 때마다 처음에 하는 것과 같은 호출이라, 여기서 실패하는 것은 그 일들도 실패할 때다. 키체인이
    // 잠겨 있어도 창을 띄우지 않는다.
    SecKeychain::default_for_domain(SecPreferencesDomain::User).map_err(decode_error)?;
    Ok(Store::new()?)
}

#[cfg(windows)]
fn open_system_store() -> Result<SystemStore, KeyError> {
    Ok(windows_native_keyring_store::Store::new()?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn open_system_store() -> Result<SystemStore, KeyError> {
    Err(KeyError::Unavailable(
        "this system has no supported key store".to_owned(),
    ))
}

/// 로그인 항목의 내용.
#[derive(Debug, Clone)]
pub(crate) struct LoginSecret {
    pub(crate) mark: LoginMark,
    pub(crate) account: Uuid,
    pub(crate) refresh_token: RefreshToken,
}

impl LoginSecret {
    pub(crate) fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let token = self.refresh_token.expose().as_bytes();
        join(&[&[FORMAT], &self.mark.0, self.account.as_bytes(), token])
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, KeyError> {
        let (mark, rest) = body(bytes)?.split_first_chunk().ok_or(KeyError::Damaged)?;
        let (account, token) = rest.split_first_chunk().ok_or(KeyError::Damaged)?;
        let token = std::str::from_utf8(token).map_err(|_| KeyError::Damaged)?;
        if token.is_empty() {
            return Err(KeyError::Damaged);
        }
        Ok(Self {
            mark: LoginMark(*mark),
            account: Uuid::from_bytes(*account),
            refresh_token: RefreshToken::new(token.to_owned()),
        })
    }
}

/// 데이터 키 항목의 내용.
#[derive(Debug, Clone)]
pub(crate) struct KeySecret {
    pub(crate) account: Uuid,
    pub(crate) state: KeyStateHash,
    pub(crate) key: DataKey,
}

impl KeySecret {
    pub(crate) fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let account = self.account.as_bytes();
        join(&[&[FORMAT], account, &self.state.0, self.key.as_bytes()])
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, KeyError> {
        let (account, rest) = body(bytes)?.split_first_chunk().ok_or(KeyError::Damaged)?;
        let (state, key) = rest.split_first_chunk().ok_or(KeyError::Damaged)?;
        let key: &[u8; DATA_KEY_LEN] = key.try_into().map_err(|_| KeyError::Damaged)?;
        Ok(Self {
            account: Uuid::from_bytes(*account),
            state: KeyStateHash(*state),
            key: DataKey::from_bytes(key),
        })
    }
}

/// 늘어나며 옮겨지면 지워지지 않는 사본이 남으므로 크기를 먼저 잡는다.
fn join(parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
    let len = parts.iter().map(|part| part.len()).sum();
    let mut out = Zeroizing::new(Vec::with_capacity(len));
    for part in parts {
        out.extend_from_slice(part);
    }
    out
}

fn body(bytes: &[u8]) -> Result<&[u8], KeyError> {
    match bytes.split_first() {
        Some((&FORMAT, rest)) => Ok(rest),
        _ => Err(KeyError::Damaged),
    }
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use keyring_core::api::{Credential, CredentialApi};
    use tasty_account_hub::{AccessToken, TokenSet, TokenStore as _};

    use super::*;
    use crate::local::{Local, RecordWrite, SignOut, Storage};

    #[test]
    fn errors_of_the_system_store_are_sorted() {
        let cause =
            || Box::new(std::io::Error::other("cause")) as keyring_core::error::PlatformError;
        let secret = || b"refresh-in-an-error".to_vec();
        let denied = KeyError::from(Error::NoStorageAccess(cause()));
        assert!(matches!(&denied, KeyError::Denied(text) if text.contains("cause")));
        assert_eq!(KeyError::from(Error::NoEntry), KeyError::Missing);
        for error in [
            Error::BadEncoding(secret()),
            Error::BadDataFormat(secret(), cause()),
        ] {
            assert_eq!(KeyError::from(error), KeyError::Damaged);
        }
        for error in [
            Error::PlatformFailure(cause()),
            Error::Ambiguous(Vec::new()),
            Error::NoDefaultStore,
        ] {
            assert!(matches!(KeyError::from(error), KeyError::Unavailable(_)));
        }
    }

    /// 저장소 크레이트가 어느 갈래로 주었든 코드로 나눈다.
    #[test]
    fn a_refused_keychain_is_not_a_missing_one() {
        type Branch = fn(keyring_core::error::PlatformError) -> Error;
        for branch in [Error::NoStorageAccess as Branch, Error::PlatformFailure] {
            let sorted =
                |code| sort_os_status(code, &branch(Box::new(std::io::Error::other("cause"))));
            for code in [-128, -25308, -25299, -25293] {
                assert!(
                    matches!(sorted(code), Some(KeyError::Denied(text)) if text.contains("cause"))
                );
            }
            for code in [-25307, -60006, -25291, -25294, -25295] {
                assert!(
                    matches!(sorted(code), Some(KeyError::Unavailable(text)) if text.contains("cause"))
                );
            }
            for code in [0, -61, -25244, -25292, -25300] {
                assert_eq!(sorted(code), None, "{code}");
            }
        }
    }

    /// 저장소 크레이트가 오류에 담은 코드를 꺼낸다.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_code_of_a_keychain_error_is_found() {
        let error = |code| apple_native_keyring_store::keychain::decode_error(code);
        let sorted = |code: i32| KeyError::from(error(code.into()));
        for code in [-128, -25308, -25299, -25293] {
            assert!(matches!(sorted(code), KeyError::Denied(_)), "{code}");
        }
        for code in [-25307, -60006, -25291, -25294, -25295] {
            assert!(matches!(sorted(code), KeyError::Unavailable(_)), "{code}");
        }
        assert_eq!(sorted(-25300), KeyError::Missing);
    }

    /// 실패를 순서대로 돌려주는 저장소. 실패가 떨어지면 항목 하나에 쓰고 읽는다.
    #[derive(Debug, Default)]
    struct Scripted {
        errors: Mutex<VecDeque<Error>>,
        secret: Mutex<Option<Vec<u8>>>,
        calls: AtomicUsize,
        opens: AtomicUsize,
    }

    impl Scripted {
        fn next(&self) -> keyring_core::Result<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let error = self.errors.lock().expect("the errors").pop_front();
            error.map_or(Ok(()), Err)
        }
    }

    #[derive(Debug, Clone)]
    struct Shared(Arc<Scripted>);

    impl CredentialStoreApi for Shared {
        fn vendor(&self) -> String {
            "test".to_owned()
        }
        fn id(&self) -> String {
            "test".to_owned()
        }
        fn build(
            &self,
            _: &str,
            _: &str,
            _: Option<&HashMap<&str, &str>>,
        ) -> keyring_core::Result<Entry> {
            Ok(Entry::new_with_credential(Arc::new(self.clone())))
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    impl CredentialApi for Shared {
        fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
            self.0.next()?;
            *self.0.secret.lock().expect("the secret") = Some(secret.to_vec());
            Ok(())
        }
        fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
            self.0.next()?;
            let secret = self.0.secret.lock().expect("the secret");
            secret.clone().ok_or(Error::NoEntry)
        }
        fn delete_credential(&self) -> keyring_core::Result<()> {
            self.0.next()?;
            let secret = self.0.secret.lock().expect("the secret").take();
            secret.map(drop).ok_or(Error::NoEntry)
        }
        fn get_credential(&self) -> keyring_core::Result<Option<Arc<Credential>>> {
            Ok(None)
        }
        fn get_specifiers(&self) -> Option<(String, String)> {
            None
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn scripted(reconnects: bool) -> (OsKeyStore, Arc<Scripted>) {
        let system = Arc::new(Scripted::default());
        let shared = Shared(system.clone());
        let hub = HubUrl::parse("https://hub.example.test").expect("a hub address");
        let store = OsKeyStore {
            reconnects,
            open_system: Box::new(move || {
                shared.0.opens.fetch_add(1, Ordering::SeqCst);
                Ok(Arc::new(shared.clone()))
            }),
            ..OsKeyStore::new(Path::new("/home/a/.tasty"), &hub)
        };
        (store, system)
    }

    fn lost() -> Error {
        Error::PlatformFailure(Box::new(std::io::Error::other("gone")))
    }

    /// 답하던 저장소의 연결이 끊겼을 때만 새로 열어 한 번 더 한다. 두 수는 부른 횟수와 연 횟수다.
    #[test]
    fn a_lost_connection_is_opened_again_once() {
        let denied = || Error::NoStorageAccess(Box::new(std::io::Error::other("no")));
        let several = || Error::Ambiguous(Vec::new());
        type Case = (bool, bool, Vec<Error>, bool, (usize, usize));
        let cases: [Case; 6] = [
            (true, true, vec![lost()], true, (2, 1)),
            (true, true, vec![lost(), lost(), lost()], false, (2, 1)),
            (true, false, vec![lost()], false, (1, 1)),
            (true, true, vec![denied()], false, (1, 0)),
            (true, true, vec![several()], false, (1, 0)),
            (false, true, vec![lost()], false, (1, 0)),
        ];
        for (reconnects, answered, errors, works, counts) in cases {
            let what = format!("{reconnects} {answered} {errors:?}");
            let (mut store, system) = scripted(reconnects);
            if answered {
                assert_eq!(store.get(Item::Login), Err(KeyError::Missing));
            } else {
                store.open().expect("open");
            }
            let opened = usize::from(answered);
            system.calls.store(0, Ordering::SeqCst);
            *system.errors.lock().expect("the errors") = errors.into();
            assert_eq!(store.set(Item::Login, b"x").is_ok(), works, "{what}");
            let calls = system.calls.load(Ordering::SeqCst);
            let opens = system.opens.load(Ordering::SeqCst) - opened;
            assert_eq!((calls, opens), counts, "{what}");
        }
    }

    /// 연결이 한 번 끊겨도 로그인이 메모리로 옮겨지지 않는다.
    #[test]
    fn a_login_stays_in_the_key_store_when_the_connection_was_lost() {
        let home = tempfile::tempdir().expect("a home");
        let (store, system) = scripted(true);
        let hub = HubUrl::parse("https://hub.example.test").expect("a hub address");
        let local = Local::start(home.path(), &hub, Box::new(store)).expect("the worker");
        let mark = local.begin_attempt().expect("a mark");
        let save = |token: &str| {
            local.login_store(mark).save(&TokenSet {
                access_token: AccessToken::new("access".to_owned()),
                refresh_token: RefreshToken::new(token.to_owned()),
                expires_in: Duration::from_secs(3600),
                scope: "settings-slots".to_owned(),
                account_id: Uuid::from_bytes([1; 16]),
            })
        };
        save("old").expect("sign in");
        system.errors.lock().expect("the errors").push_back(lost());
        save("new").expect("rotate");
        assert_eq!(local.storage(mark).wait(), Ok(Ok(Storage::System)));
        let secret = system.secret.lock().expect("the secret").clone();
        assert!(secret.expect("an item").ends_with(b"new"));
        // 다시 한 삭제가 "없음"이면 지운 것이다.
        system.errors.lock().expect("the errors").push_back(lost());
        *system.secret.lock().expect("the secret") = None;
        assert_eq!(
            local.sign_out(mark).wait(),
            Ok(Ok(SignOut::Done(RecordWrite::Written)))
        );
    }

    #[test]
    fn the_names_keep_homes_and_hubs_apart() {
        let name = |item, home: &str, hub: &str| {
            let hub = HubUrl::parse(hub).expect("a hub address");
            user_name(item, &OsKeyStore::new(Path::new(home), &hub).place)
        };
        let hub = "https://hub.example.test";
        assert_eq!(
            name(Item::Login, "/home/a/.tasty", hub),
            "login https://hub.example.test /home/a/.tasty"
        );
        let names = std::collections::BTreeSet::from([
            name(Item::Login, "/home/a/.tasty", hub),
            name(Item::DataKey, "/home/a/.tasty", hub),
            name(Item::Login, "/home/a/.tasty-debug", hub),
            name(Item::Login, "/home/a/.tasty", "http://localhost:4321"),
        ]);
        assert_eq!(names.len(), 4);
    }

    #[test]
    fn only_whole_items_are_read() {
        let login = LoginSecret {
            mark: LoginMark([1; 16]),
            account: Uuid::from_bytes([2; 16]),
            refresh_token: RefreshToken::new("token".to_owned()),
        };
        let bytes = login.to_bytes();
        let read = LoginSecret::from_bytes(&bytes).expect("a login");
        assert_eq!((read.mark, read.account), (login.mark, login.account));
        assert_eq!(read.refresh_token.expose(), "token");
        for len in 0..=33 {
            assert!(LoginSecret::from_bytes(&bytes[..len]).is_err(), "{len}");
        }

        let key = KeySecret {
            account: login.account,
            state: KeyStateHash([3; 32]),
            key: DataKey::from_bytes(&[4; 32]),
        };
        let mut bytes = key.to_bytes();
        let read = KeySecret::from_bytes(&bytes).expect("a key");
        assert_eq!((read.account, read.state), (key.account, key.state));
        assert_eq!(read.key.as_bytes(), &[4; 32]);
        for len in 0..bytes.len() {
            assert!(KeySecret::from_bytes(&bytes[..len]).is_err(), "{len}");
        }
        bytes.push(0);
        assert!(KeySecret::from_bytes(&bytes).is_err());
        bytes.pop();
        bytes[0] = FORMAT + 1;
        assert!(KeySecret::from_bytes(&bytes).is_err());
    }
}
