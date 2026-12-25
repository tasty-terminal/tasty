//! 실패를 시킬 수 있는 키 저장소와 그것을 쓰는 시험용 기기. 실제 키 저장소는 부르지 않는다.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::tests::api::{
    Account, Item, KeyError, KeyStore, LeftItems, Local, LoginMark, Opened, RecordWrite, SignOut,
    Storage,
};
use tasty_account_hub::{
    AccessToken, HubUrl, RefreshToken, StoreError, TokenSet, TokenStore, Uuid,
};
use tasty_utils::local_path::LocalPathExt as _;
use zeroize::Zeroizing;

pub const HUB: &str = "https://hub.example.test";
pub const RECORD: &str = "hub-account.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    Get,
    Set,
    Delete,
}

type Hook = Box<dyn FnOnce() + Send>;

/// 어느 순간 이 기기에 남아 있던 것. 그때 앱이 꺼졌다면 다음 실행이 보는 것이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub items: BTreeMap<&'static str, Vec<u8>>,
    pub record: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct State {
    pub items: HashMap<Item, Vec<u8>>,
    /// 여는 것을 뺀 호출. 쓰기는 항목의 바이트도 남긴다.
    pub calls: Vec<(Op, Item, Option<Vec<u8>>)>,
    pub opens: usize,
    pub open_error: Option<KeyError>,
    pub errors: HashMap<(Op, Item), KeyError>,
    /// 다음에 그 호출을 받았을 때, 일을 하기 전에 한 번 부른다.
    pub before: HashMap<(Op, Item), Hook>,
    /// 여는 순간, 그리고 호출마다 하기 전과 한 뒤의 상태. 앞과 같은 것은 넣지 않는다.
    pub disks: Vec<Disk>,
}

#[derive(Clone)]
pub struct FakeStore {
    state: Arc<Mutex<State>>,
    record: PathBuf,
}

impl FakeStore {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("the fake store")
    }

    fn snapshot(&self) {
        let disk = disk(self, &self.record);
        let mut state = self.state();
        if state.disks.last() != Some(&disk) {
            state.disks.push(disk);
        }
    }

    fn call<T>(
        &self,
        op: Op,
        item: Item,
        bytes: Option<&[u8]>,
        run: impl FnOnce(&mut State) -> Result<T, KeyError>,
    ) -> Result<T, KeyError> {
        self.snapshot();
        let hook = self.state().before.remove(&(op, item));
        if let Some(hook) = hook {
            hook();
        }
        let mut state = self.state();
        state.calls.push((op, item, bytes.map(<[u8]>::to_vec)));
        let result = match state.errors.get(&(op, item)) {
            Some(error) => Err(error.clone()),
            None => run(&mut state),
        };
        drop(state);
        self.snapshot();
        result
    }
}

/// 지금 저장소와 파일에 있는 것.
pub fn disk(store: &FakeStore, record: &Path) -> Disk {
    let record = std::fs::read(record).ok();
    let state = store.state();
    let items = state.items.iter();
    Disk {
        items: items
            .map(|(item, bytes)| (name(*item), bytes.clone()))
            .collect(),
        record,
    }
}

pub fn name(item: Item) -> &'static str {
    match item {
        Item::Login => "login",
        Item::DataKey => "key",
    }
}

impl KeyStore for FakeStore {
    fn open(&mut self) -> Result<(), KeyError> {
        self.snapshot();
        let mut state = self.state();
        state.opens += 1;
        state.open_error.clone().map_or(Ok(()), Err)
    }

    fn get(&mut self, item: Item) -> Result<Zeroizing<Vec<u8>>, KeyError> {
        self.call(Op::Get, item, None, |state| {
            let bytes = state.items.get(&item).ok_or(KeyError::Missing)?;
            Ok(Zeroizing::new(bytes.clone()))
        })
    }

    fn set(&mut self, item: Item, secret: &[u8]) -> Result<(), KeyError> {
        self.call(Op::Set, item, Some(secret), |state| {
            state.items.insert(item, secret.to_vec());
            Ok(())
        })
    }

    fn delete(&mut self, item: Item) -> Result<(), KeyError> {
        self.call(Op::Delete, item, None, |state| {
            state.items.remove(&item).map(drop).ok_or(KeyError::Missing)
        })
    }
}

/// 성립해 있는 로그인과 그것을 둔 곳.
#[derive(Debug)]
pub struct Held {
    pub mark: LoginMark,
    pub account: Uuid,
    pub refresh_token: RefreshToken,
    pub storage: Storage,
}

/// 한 기기: Tasty 홈과 키 저장소와 지금 실행 중인 worker.
pub struct Device {
    pub home: tempfile::TempDir,
    pub store: FakeStore,
    pub hub: String,
    pub account: Account,
    pub local: Local,
}

impl Device {
    pub fn new() -> Self {
        Self::at(HUB)
    }

    pub fn at(hub: &str) -> Self {
        let home = tempfile::tempdir().expect("a home");
        let store = FakeStore {
            state: Arc::default(),
            record: home.path().join_local(RECORD),
        };
        let account = start(&home, hub, &store);
        Self {
            home,
            store,
            hub: hub.to_owned(),
            local: account.local().clone(),
            account,
        }
    }

    /// `disk`에서 켠 새 기기.
    pub fn from_disk(disk: &Disk) -> Self {
        Self::at_from_disk(HUB, disk)
    }

    pub fn at_from_disk(hub: &str, disk: &Disk) -> Self {
        let device = Self::at(hub);
        if let Some(record) = &disk.record {
            std::fs::write(device.record(), record).expect("the record");
        }
        for item in [Item::Login, Item::DataKey] {
            if let Some(bytes) = disk.items.get(name(item)) {
                device.store.state().items.insert(item, bytes.clone());
            }
        }
        device
    }

    /// 앱을 껐다 켠다. 메모리의 것은 사라진다.
    pub fn restart(&mut self) {
        self.local.flush().wait().expect("flush");
        self.account = start(&self.home, &self.hub, &self.store);
        self.local = self.account.local().clone();
    }

    pub fn record(&self) -> PathBuf {
        self.home.path().join_local(RECORD)
    }

    pub fn disk(&self) -> Disk {
        disk(&self.store, &self.record())
    }

    pub fn record_json(&self) -> serde_json::Value {
        let bytes = std::fs::read(self.record()).expect("the record");
        serde_json::from_slice(&bytes).expect("json")
    }

    /// 이 Hub의 기록에서 `login`, `login_item`, `key_item`. 적을 것이 없던 기기에는 파일이 없다.
    pub fn flags(&self) -> (bool, bool, bool) {
        if !self.record().exists() {
            return (false, false, false);
        }
        let hub = &self.record_json()["hubs"][&self.hub];
        let flag = |name: &str| hub[name].as_bool().expect("a flag");
        (
            hub["login"].is_string(),
            flag("login_item"),
            flag("key_item"),
        )
    }

    /// 파일이 데이터 키를 쓰지 않는다고 적었는지.
    pub fn discards_key(&self) -> bool {
        let discard = &self.record_json()["hubs"][&self.hub]["key_discard"];
        discard.as_bool().expect("a flag")
    }

    /// 기록 파일을 쓸 수 없게 만든다. 돌려준 함수가 되돌린다.
    pub fn block_record(&self) -> impl FnOnce() + Send + use<> {
        block(self.record())
    }

    pub fn open(&self) -> Opened {
        self.local.open().wait().expect("the worker")
    }

    pub fn signed_in(&self) -> Held {
        let login = match self.open() {
            Opened::SignedIn(login, _) => login,
            other => panic!("not signed in: {other:?}"),
        };
        let storage = self.local.storage(login.mark).wait();
        Held {
            mark: login.mark,
            account: login.account,
            refresh_token: login.refresh_token,
            storage: storage.expect("the worker").expect("signed in"),
        }
    }

    pub fn assert_signed_out(&self) {
        let opened = self.open();
        assert!(
            matches!(
                opened,
                Opened::SignedOut {
                    key_store: None,
                    ..
                }
            ),
            "{opened:?}"
        );
    }

    /// 열면 로그아웃 상태이고, 지워 본 뒤에 남은 항목.
    pub fn left_when_opened(&self) -> LeftItems {
        match self.open() {
            Opened::SignedOut { left, .. } => left,
            other => panic!("not signed out: {other:?}"),
        }
    }

    pub fn save(&self, mark: LoginMark, account: Uuid, token: &str) -> Result<(), StoreError> {
        self.local.login_store(mark).save(&tokens(account, token))
    }

    pub fn sign_in(&self, account: Uuid, token: &str) -> LoginMark {
        let mark = self.local.begin_attempt().expect("a mark");
        self.save(mark, account, token).expect("sign in");
        mark
    }

    pub fn fail(&self, op: Op, item: Item, error: KeyError) {
        self.store.state().errors.insert((op, item), error);
    }

    pub fn heal(&self) {
        let mut state = self.store.state();
        state.errors.clear();
        state.open_error = None;
    }

    pub fn before(&self, op: Op, item: Item, hook: impl FnOnce() + Send + 'static) {
        self.store.state().before.insert((op, item), Box::new(hook));
    }

    pub fn has(&self, item: Item) -> bool {
        self.store.state().items.contains_key(&item)
    }

    pub fn calls(&self) -> Vec<(Op, Item)> {
        let state = self.store.state();
        state
            .calls
            .iter()
            .map(|(op, item, _)| (*op, *item))
            .collect()
    }
}

fn start(home: &tempfile::TempDir, hub: &str, store: &FakeStore) -> Account {
    let hub = HubUrl::parse(hub).expect("a hub address");
    Account::start(home.path(), &hub, Box::new(store.clone())).expect("the worker")
}

/// 파일 자리에 폴더를 두어 어느 OS에서나 쓰기를 실패시킨다.
pub fn block(path: PathBuf) -> impl FnOnce() + Send + use<> {
    let kept = std::fs::read(&path).ok();
    if kept.is_some() {
        std::fs::remove_file(&path).expect("remove");
    }
    std::fs::create_dir(&path).expect("a folder in its place");
    move || {
        std::fs::remove_dir(&path).expect("remove the folder");
        if let Some(bytes) = kept {
            std::fs::write(&path, bytes).expect("put the record back");
        }
    }
}

/// 기록까지 쓴 로그아웃.
pub const DONE: SignOut = SignOut::Done(RecordWrite::Written);

pub fn account(n: u8) -> Uuid {
    Uuid::from_bytes([n; 16])
}

pub fn tokens(account_id: Uuid, refresh: &str) -> TokenSet {
    TokenSet {
        access_token: AccessToken::new(format!("access-of-{refresh}")),
        refresh_token: RefreshToken::new(refresh.to_owned()),
        expires_in: Duration::from_secs(3600),
        scope: "settings-slots".to_owned(),
        account_id,
    }
}

pub fn denied() -> KeyError {
    KeyError::Denied("locked".to_owned())
}

pub fn unavailable() -> KeyError {
    KeyError::Unavailable("no key store".to_owned())
}
