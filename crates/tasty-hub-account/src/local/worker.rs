//! worker 스레드 안의 상태와 일.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tasty_account_envelope::{DataKey, Generation, KeyEpoch, Mode};
use tasty_account_hub::{HubUrl, RefreshToken, StoreError, Uuid};

use super::{
    Accepted, Attempt, DataKeyRead, ForgetRecords, KeyStateHash, KeyWork, LateKey, LeftItems,
    LoginMark, NotSignedIn, Opened, RecordWrite, SignOut, SignedIn, Storage, lock,
};
use crate::noted::{Fate, KeyNote, KeysNow};
use crate::records::{self, HubRecord, Records, RecordsProblem};
use crate::standing::{self, Seen, SeenKeys, judge};
use crate::vault::{Item, KeyError, KeySecret, KeyStore, LoginSecret};

pub(super) struct Worker {
    store: Box<dyn KeyStore>,
    path: PathBuf,
    hub: String,
    /// 읽기 전이거나 읽지 못했으면 `None`이다. 그동안은 파일에 쓰지 않는다.
    records: Option<Records>,
    /// 파일에 있는 기록. `records`와 다르면 아직 쓰지 못한 것이 있다.
    saved: Records,
    /// 마지막 쓰기가 실패했으면 시스템의 문구.
    write_error: Option<String>,
    shared: Shared,
    /// 성립한 로그인. 키 저장소 항목의 주인이다.
    owner: Option<Owner>,
    /// 만료돼 지운 로그인. 그 로그인의 로그아웃이 늦게 왔을 때 데이터 키를 지우는 데 쓴다.
    expired: Option<LoginMark>,
    /// 읽었거나 받은 데이터 키.
    key: Option<HeldKey>,
}

/// 메인 루프와 요청 worker가 기다리지 않고 보는 값.
pub(super) struct Shared {
    pub(super) attempt: Arc<Attempt>,
    /// 마지막으로 성립한 로그인.
    pub(super) established: Arc<Mutex<Option<LoginMark>>>,
    /// 데이터 키를 지운 로그아웃이 올리는 수. 그 앞에 시작한 일의 키를 거른다.
    pub(super) sign_outs: Arc<AtomicU64>,
}

struct HeldKey {
    secret: KeySecret,
    storage: Storage,
}

struct Owner {
    login: LoginSecret,
    storage: Storage,
}

impl Worker {
    pub(super) fn new(home: &Path, hub: &HubUrl, store: Box<dyn KeyStore>, shared: Shared) -> Self {
        Self {
            store,
            path: records::path_in(home),
            hub: hub.as_str().to_owned(),
            records: None,
            saved: Records::default(),
            write_error: None,
            shared,
            owner: None,
            expired: None,
            key: None,
        }
    }

    /// 기록을 읽는다. 이미 읽었으면 메모리의 것이다.
    pub(super) fn records(&mut self) -> Result<&mut Records, RecordsProblem> {
        let records = match self.records.take() {
            Some(records) => records,
            None => {
                let records = records::read(&self.path)?;
                self.saved = records.clone();
                records
            }
        };
        Ok(self.records.insert(records))
    }

    /// 이 Hub의 기록. [`records`](Self::records)가 성공한 뒤에 부른다.
    pub(super) fn hub(&mut self) -> &mut HubRecord {
        // 빈 기록으로 대신하면 읽지 못한 파일을 덮어쓰게 된다.
        let records = self.records.as_mut().expect("the records are read first");
        records.hubs.entry(self.hub.clone()).or_default()
    }

    /// 파일과 다를 때만 쓴다.
    fn save_records(&mut self) -> std::io::Result<()> {
        let Some(records) = &self.records else {
            return Ok(());
        };
        if *records == self.saved {
            self.write_error = None;
            return Ok(());
        }
        records::write(&self.path, records).inspect_err(|error| {
            tracing::warn!("could not write the Tasty Hub record: {}", error.kind());
            self.write_error = Some(error.to_string());
        })?;
        self.write_error = None;
        self.saved = records.clone();
        Ok(())
    }

    /// 아직 파일에 쓰지 못한 기록이 있는지. 쓰지 않고 본다.
    pub(super) fn record_state(&self) -> RecordWrite {
        match &self.write_error {
            Some(reason) if self.records.as_ref().is_some_and(|r| *r != self.saved) => {
                RecordWrite::InMemory(reason.clone())
            }
            _ => RecordWrite::Written,
        }
    }

    pub(super) fn write_records(&mut self) -> RecordWrite {
        match self.save_records() {
            Ok(()) => RecordWrite::Written,
            Err(error) => RecordWrite::InMemory(error.to_string()),
        }
    }

    pub(super) fn flush(&mut self) {
        // 실패는 save_records가 로그에 남긴다. 다시 할 기회는 다음 쓰기다.
        self.write_records();
    }

    fn item_flag(&mut self, item: Item) -> &mut bool {
        let hub = self.hub();
        match item {
            Item::Login => &mut hub.login_item,
            Item::DataKey => &mut hub.key_item,
        }
    }

    /// 항목을 OS에서 지운다. 지웠거나, 없다고 확인했거나, 처음부터 있을 수 없었을 때만 성공이다.
    ///
    /// 파일은 쓰지 않는다. 부른 쪽이 다른 변경과 함께 쓴다.
    fn delete_item(&mut self, item: Item) -> Result<(), KeyError> {
        if !*self.item_flag(item) {
            return Ok(());
        }
        match self.store.open().and_then(|()| self.store.delete(item)) {
            Ok(()) | Err(KeyError::Missing) => {
                *self.item_flag(item) = false;
                if item == Item::DataKey {
                    self.hub().key_discard = false;
                }
                Ok(())
            }
            Err(error) => {
                log("delete", item, &error);
                Err(error)
            }
        }
    }

    /// 항목을 쓴다. OS에 있을 수 있다는 기록을 파일에 먼저 남긴다. 실패하면 비밀을 둔 곳은 메모리뿐이다.
    fn put_item(&mut self, item: Item, secret: &[u8]) -> Result<(), Storage> {
        self.store.open().map_err(|error| {
            log("open", item, &error);
            Storage::MemoryNoKeyStore(error)
        })?;
        let before = std::mem::replace(self.item_flag(item), true);
        if !before && let Err(error) = self.save_records() {
            // 항목을 만들지 않았으므로 앞의 값이 맞다.
            *self.item_flag(item) = before;
            return Err(Storage::MemoryNoRecord(error.to_string()));
        }
        self.store.set(item, secret).map_err(|error| {
            log("write", item, &error);
            Storage::MemoryNoKeyStore(error)
        })
    }

    /// OS에 남은 로그인을 다음 실행이 쓰지 않게 한다. 지우지 못한 항목은 기록에 남아 나중에 다시 지운다.
    ///
    /// 지우기는 사용자의 허용을 기다릴 수 있다. 그사이 꺼져도 남은 항목이 쓰이지 않게 파일의 표식을 먼저 비운다.
    /// 파일을 쓰지 못해도 지우기는 한다. 둘 다 되지 않은 채 꺼지면 다음 실행이 그 항목으로 로그인한다.
    fn drop_stored_login(&mut self) {
        self.hub().login = None;
        self.write_records();
        if self.delete_item(Item::Login).is_err() {
            tracing::warn!("an old login stays in the key store and will not be used");
        }
        self.write_records();
    }

    /// OS에 남은 데이터 키를 지워 본다. 지우지 못한 항목은 기록에 남아 나중에 다시 지운다.
    fn drop_stored_key(&mut self) {
        if self.delete_item(Item::DataKey).is_err() {
            tracing::warn!("an old data key stays in the key store and will not be used");
        }
        self.write_records();
    }

    pub(super) fn open(&mut self) -> Opened {
        if let Err(problem) = self.records() {
            return Opened::Unusable(problem);
        }
        if let Some(owner) = &self.owner {
            return Opened::SignedIn(owner.signed_in(), self.record_state());
        }
        let Some(mark) = self.hub().login else {
            if self.hub().login_item {
                self.drop_stored_login();
            }
            if self.hub().key_discard {
                self.drop_stored_key();
            }
            return self.signed_out(None);
        };
        let read = self.read_item(Item::Login);
        let login = match read.and_then(|bytes| LoginSecret::from_bytes(&bytes)) {
            Ok(login) if login.mark == mark => login,
            Err(error @ KeyError::Denied(_)) => return Opened::Locked(error),
            Err(error @ KeyError::Unavailable(_)) => {
                return self.signed_out(Some(error));
            }
            // 항목이 없거나, 깨졌거나, 다른 로그인의 것이다. 없을 때는 지우기가 그것을 확인한다.
            Ok(_) | Err(KeyError::Missing | KeyError::Damaged) => {
                self.drop_stored_login();
                return self.signed_out(None);
            }
        };
        if let Err(error @ KeyError::Denied(_)) = self.load_key(login.account) {
            return Opened::Locked(error);
        }
        let owner = self.owner.insert(Owner {
            login,
            storage: Storage::System,
        });
        let signed_in = owner.signed_in();
        *lock(&self.shared.established) = Some(mark);
        Opened::SignedIn(signed_in, self.record_state())
    }

    fn signed_out(&mut self, key_store: Option<KeyError>) -> Opened {
        Opened::SignedOut {
            key_store,
            left: self.left_items(),
            record: self.record_state(),
        }
    }

    /// 로그아웃한 뒤 남았을 수 있는 항목. 로그인한 기록이 있으면 그 항목은 남은 것이 아니다.
    pub(super) fn left_items(&mut self) -> LeftItems {
        if self.records.is_none() {
            return LeftItems::default();
        }
        let in_file = self.saved.hubs.get(&self.hub);
        let discard_in_file = in_file.is_some_and(|hub| hub.key_discard);
        let hub = self.hub();
        LeftItems {
            login: hub.login.is_none() && hub.login_item,
            key: hub.key_discard,
            key_unmarked: hub.key_discard && !discard_in_file,
        }
    }

    fn read_item(&mut self, item: Item) -> Result<zeroize::Zeroizing<Vec<u8>>, KeyError> {
        self.store
            .open()
            .and_then(|()| self.store.get(item))
            .inspect_err(|error| log("read", item, error))
    }

    /// 데이터 키를 메모리로 읽는다. `account`의 것이 아니거나 깨진 항목은 지운다. 키가 없는 것은 실패가 아니다.
    fn load_key(&mut self, account: Uuid) -> Result<(), KeyError> {
        self.key.take_if(|key| key.secret.account != account);
        if self.key.is_some() || !self.hub().key_item {
            return Ok(());
        }
        if self.hub().key_discard {
            // 로그아웃할 때 지우지 못한 키다. 같은 계정으로 다시 로그인했어도 쓰지 않는다.
            self.drop_stored_key();
            return Ok(());
        }
        let read = self.read_item(Item::DataKey);
        match read.and_then(|bytes| KeySecret::from_bytes(&bytes)) {
            Ok(key) if key.account == account => {
                self.key = Some(HeldKey {
                    secret: key,
                    storage: Storage::System,
                });
                Ok(())
            }
            Ok(_) | Err(KeyError::Damaged | KeyError::Missing) => {
                let deleted = self.delete_item(Item::DataKey);
                self.write_records();
                // 지우지 못한 것은 기록에 남고, 계정이 다르므로 쓰이지 않는다.
                deleted.or(Ok(()))
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn save(
        &mut self,
        mark: LoginMark,
        account: Uuid,
        refresh_token: RefreshToken,
    ) -> Result<(), StoreError> {
        let login = LoginSecret {
            mark,
            account,
            refresh_token,
        };
        if self.owner_of(mark).is_ok() {
            self.replace_login(login);
            Ok(())
        } else if self.shared.attempt.is(mark) {
            self.establish(login)
        } else {
            Err(StoreError("the login has ended".to_owned()))
        }
    }

    /// 로그인을 성립시킨다. 한 작업이라 다른 시도나 로그아웃이 사이에 끼지 못한다.
    ///
    /// 앞 표식은 처음에 비우고 새 표식은 끝에서만 파일에 적는다. 그 사이 어디서 꺼져도 다음 실행은 로그아웃 상태이고
    /// 남은 항목을 지운다. 처음의 파일 쓰기가 실패했을 때만 다르다. 그때는 앞 항목을 지우기 전에 꺼지거나 지우지도
    /// 못하면 다음 실행이 앞 로그인으로 시작한다.
    fn establish(&mut self, login: LoginSecret) -> Result<(), StoreError> {
        if let Err(problem) = self.records() {
            return Err(StoreError(problem.to_string()));
        }
        let mark = login.mark;
        // 여기부터 앞 로그인은 쓰이지 않는다.
        self.owner = None;
        self.hub().login = None;
        // 키 저장소는 사용자의 허용을 기다릴 수 있다. 그사이 꺼져도 앞 로그인이 되살아나지 않게 파일을 먼저 쓴다.
        let cleared = self.save_records();
        let mut storage = match &cleared {
            Ok(()) => self.store_new_login(&login),
            Err(error) => Storage::MemoryNoRecord(error.to_string()),
        };
        if !self.shared.attempt.finish(mark) {
            self.drop_stored_login();
            return Err(StoreError("the login was canceled".to_owned()));
        }
        if storage == Storage::System {
            storage = self.write_mark(mark);
        }
        if storage != Storage::System {
            self.drop_stored_login();
        }
        if cleared.is_err() {
            self.drop_key_of_another(login.account);
        }
        self.owner = Some(Owner { login, storage });
        *lock(&self.shared.established) = Some(mark);
        // 앞의 쓰기만 실패하고 뒤의 쓰기는 됐을 수 있다.
        self.settle();
        Ok(())
    }

    /// 항목을 쓴 뒤 로그인을 성립시키는 마지막 단계.
    fn write_mark(&mut self, mark: LoginMark) -> Storage {
        self.hub().login = Some(mark);
        match self.save_records() {
            Ok(()) => Storage::System,
            Err(error) => Storage::MemoryNoRecord(error.to_string()),
        }
    }

    /// 기록 파일 때문에 메모리에만 둔 로그인과 데이터 키를 키 저장소로 옮긴다. 기록을 쓰는 일의 끝에서 부른다.
    ///
    /// 파일이 메모리의 기록과 같으면 쓸 수 있게 된 것으로 본다. 방금 실제로 썼는지는 보지 않는다. 내용이 같으면 쓰지
    /// 않고도 성공하므로, 실제 쓰기만 기다리면 다음에 기록이 바뀔 때까지 옮기지 못한다. 아직 쓸 수 없으면 옮기기의 첫
    /// 단계인 기록 쓰기가 실패하고 메모리에 남는다.
    ///
    /// 끝날 때의 쓰기와 로그아웃에서는 부르지 않는다. 키 저장소가 허용을 기다리면 끝내기가 막힌다.
    pub(super) fn settle(&mut self) {
        if self.owner.is_none() || self.records.as_ref() != Some(&self.saved) {
            return;
        }
        let waits = |storage: &Storage| matches!(storage, Storage::MemoryNoRecord(_));
        if let Some(mut owner) = self.owner.take_if(|owner| waits(&owner.storage)) {
            owner.storage = match self.store_new_login(&owner.login) {
                Storage::System => self.write_mark(owner.login.mark),
                storage => storage,
            };
            if owner.storage != Storage::System {
                self.drop_stored_login();
            }
            self.owner = Some(owner);
        }
        if let Some(mut key) = self.key.take_if(|key| waits(&key.storage)) {
            key.storage = self.put_key(&key.secret);
            self.key = Some(key);
        }
    }

    /// 데이터 키가 `account`의 것이 아니면 지운다.
    fn drop_key_of_another(&mut self, account: Uuid) {
        if self.store.open().is_ok()
            && let Err(error) = self.load_key(account)
        {
            // 앞 계정의 키가 남아도 계정이 달라 쓰이지 않으므로 로그인을 막지 않는다.
            log("check", Item::DataKey, &error);
        }
    }

    /// 다른 계정의 데이터 키를 지우고 로그인 항목을 쓴다.
    fn store_new_login(&mut self, login: &LoginSecret) -> Storage {
        self.drop_key_of_another(login.account);
        match self.put_item(Item::Login, &login.to_bytes()) {
            Ok(()) => Storage::System,
            Err(storage) => storage,
        }
    }

    /// 성립한 로그인의 토큰을 바꾼다. 메모리에만 둔 로그인은 메모리의 것만 바꾼다.
    fn replace_login(&mut self, login: LoginSecret) {
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        if owner.storage == Storage::System
            && let Err(storage) = self.put_item(Item::Login, &login.to_bytes())
        {
            // 남은 항목은 바뀌기 전의 토큰이다. 다음 실행이 그것을 보내면 Hub가 로그인을 폐기한다.
            self.drop_stored_login();
            owner.storage = storage;
        }
        owner.login = login;
        self.owner = Some(owner);
    }

    /// 만료된 로그인을 지운다. 데이터 키는 같은 계정으로 다시 로그인하면 쓰므로 남긴다.
    pub(super) fn clear(&mut self, mark: LoginMark) {
        if self.owner_of(mark).is_ok() {
            self.owner = None;
            self.expired = Some(mark);
            self.drop_stored_login();
        }
    }

    pub(super) fn sign_out(&mut self, mark: LoginMark) -> Result<SignOut, NotSignedIn> {
        if self.owner.is_none() && self.expired.take_if(|expired| *expired == mark).is_some() {
            return Ok(self.sign_out_expired());
        }
        // 메모리에만 있는 로그인은 키 저장소가 없어졌어도 로그아웃한다. 저장소에 남은 것은 표식이 없어 쓰이지 않는 앞
        // 로그인과, 쓰지 않는다고 적는 데이터 키다. 막으면 앱을 끌 때까지 로그아웃할 수 없다. 적지도 못했으면 결과로 알린다.
        let in_memory = self.owner_of(mark)?.storage != Storage::System;
        let may_stay = |error: &KeyError| in_memory && matches!(error, KeyError::Unavailable(_));
        let mut left = None;
        match self.delete_item(Item::DataKey) {
            Ok(()) => {}
            Err(error) if may_stay(&error) => {
                self.hub().key_discard = true;
                left = Some(error);
            }
            Err(error) => return Ok(SignOut::KeyKept(error)),
        }
        self.key = None;
        self.shared.sign_outs.fetch_add(1, Ordering::SeqCst);
        match self.delete_item(Item::Login) {
            Ok(()) => {}
            Err(error) if may_stay(&error) => left = Some(error),
            Err(error) => {
                return Ok(SignOut::LoginKept(error, self.write_records()));
            }
        }
        self.owner = None;
        self.hub().login = None;
        let record = self.write_records();
        Ok(match left {
            Some(error) => SignOut::ItemsLeft(self.left_items(), error, record),
            None => SignOut::Done(record),
        })
    }

    /// 로그아웃을 맡긴 뒤 그 로그인이 만료됐다. 만료는 데이터 키를 남기지만 사용자는 로그아웃하려 했으므로 지운다.
    fn sign_out_expired(&mut self) -> SignOut {
        let deleted = self.delete_item(Item::DataKey);
        if deleted.is_err() {
            self.hub().key_discard = true;
        }
        self.key = None;
        self.shared.sign_outs.fetch_add(1, Ordering::SeqCst);
        let record = self.write_records();
        SignOut::Expired(
            deleted.err().map(|error| (self.left_items(), error)),
            record,
        )
    }

    /// 손상된 기록을 지운다. 키 저장소를 먼저 비우고 파일을 나중에 옮긴다. 파일을 먼저 옮기면 남은 항목을 다시 찾을 수
    /// 없다.
    pub(super) fn forget_records(&mut self) -> ForgetRecords {
        let damaged = matches!(records::read(&self.path), Err(RecordsProblem::Damaged));
        if self.records.is_some() || !damaged {
            return ForgetRecords::NotDamaged(self.open());
        }
        let login = match self.store.open() {
            Ok(()) => match self.empty_store() {
                Ok(login) => login,
                Err(error) => return ForgetRecords::ItemsKept(error),
            },
            // 저장소가 없으면 지울 항목도 없다. 연 뒤의 같은 오류는 잠깐 끊긴 것일 수 있어 다르게 다룬다.
            Err(KeyError::Unavailable(_)) => None,
            Err(error) => return ForgetRecords::ItemsKept(error),
        };
        self.key = None;
        self.shared.sign_outs.fetch_add(1, Ordering::SeqCst);
        let moved = tasty_utils::path::preserve_corrupt_file(&self.path);
        let file_kept = moved.err().map(|error| {
            tracing::warn!(
                "could not move the damaged Tasty Hub record: {}",
                error.kind()
            );
            error.to_string()
        });
        ForgetRecords::Forgotten { login, file_kept }
    }

    /// 두 항목을 모두 지우고, 읽히는 로그인이 있었으면 그 토큰을 준다. 어느 항목이 있는지 기록이 말해 주지 못할 때
    /// 쓰므로 [`delete_item`](Self::delete_item)과 달리 기록을 보지 않는다.
    fn empty_store(&mut self) -> Result<Option<RefreshToken>, KeyError> {
        let read = self.read_item(Item::Login);
        let login = match read.and_then(|bytes| LoginSecret::from_bytes(&bytes)) {
            Ok(login) => Some(login.refresh_token),
            Err(KeyError::Missing | KeyError::Damaged) => None,
            Err(error) => return Err(error),
        };
        for item in [Item::DataKey, Item::Login] {
            match self.store.delete(item) {
                Ok(()) | Err(KeyError::Missing) => {}
                Err(error) => {
                    log("delete", item, &error);
                    return Err(error);
                }
            }
        }
        Ok(login)
    }

    fn owner_of(&self, mark: LoginMark) -> Result<&Owner, NotSignedIn> {
        self.owner
            .as_ref()
            .filter(|owner| owner.login.mark == mark)
            .ok_or(NotSignedIn)
    }

    pub(super) fn storage(&self, mark: LoginMark) -> Result<Storage, NotSignedIn> {
        Ok(self.owner_of(mark)?.storage.clone())
    }

    pub(super) fn key_storage(&self, mark: LoginMark) -> Result<Option<Storage>, NotSignedIn> {
        let account = self.owner_of(mark)?.login.account;
        let key = self.key.as_ref();
        let own = key.filter(|key| key.secret.account == account);
        Ok(own.map(|key| key.storage.clone()))
    }

    pub(super) fn data_key(
        &mut self,
        mark: LoginMark,
        state: KeyStateHash,
    ) -> Result<DataKeyRead, NotSignedIn> {
        let account = self.owner_of(mark)?.login.account;
        if let Err(error @ KeyError::Denied(_)) = self.load_key(account) {
            return Ok(DataKeyRead::Locked(error));
        }
        let key = self.key.as_ref().map(|key| &key.secret);
        let read = match key {
            Some(key) if key.state == state => DataKeyRead::Key(key.key.clone()),
            Some(_) => DataKeyRead::Other,
            None => DataKeyRead::None,
        };
        self.settle();
        Ok(read)
    }

    pub(super) fn store_data_key(
        &mut self,
        work: KeyWork,
        state: KeyStateHash,
        key: DataKey,
    ) -> Result<Storage, LateKey> {
        let secret = KeySecret {
            account: self.account_of(work)?,
            state,
            key,
        };
        let storage = self.put_key(&secret);
        self.key = Some(HeldKey { secret, storage });
        self.settle();
        let key = self.key.as_ref();
        Ok(key.map_or(Storage::System, |key| key.storage.clone()))
    }

    fn put_key(&mut self, secret: &KeySecret) -> Storage {
        let stored = self.put_item(Item::DataKey, &secret.to_bytes());
        match stored.and_then(|()| self.use_stored_key()) {
            Ok(()) => Storage::System,
            Err(storage) => {
                self.drop_stored_key();
                storage
            }
        }
    }

    /// 방금 쓴 데이터 키를 다음 실행도 쓰게 한다.
    fn use_stored_key(&mut self) -> Result<(), Storage> {
        if !std::mem::take(&mut self.hub().key_discard) {
            return Ok(());
        }
        self.save_records().map_err(|error| {
            self.hub().key_discard = true;
            Storage::MemoryNoRecord(error.to_string())
        })
    }

    /// `work`가 아직 지금 로그인의 일이면 그 계정.
    fn account_of(&self, work: KeyWork) -> Result<Uuid, LateKey> {
        let owner = self.owner_of(work.mark).map_err(|_| LateKey)?;
        if work.sign_outs != self.shared.sign_outs.load(Ordering::SeqCst) {
            return Err(LateKey);
        }
        Ok(owner.login.account)
    }

    pub(super) fn accept(
        &mut self,
        work: KeyWork,
        account: Uuid,
        seen: &Seen,
        now: &KeysNow,
    ) -> Result<Accepted, LateKey> {
        self.account_of(work)?;
        let standing = judge(self.hub().accounts.get(&account), seen);
        let mut noted = false;
        if standing.block.is_none() {
            self.hub().retain_key_notes(account, |note| {
                let fate = note.fate(now);
                noted |= fate == Fate::Made;
                matches!(fate, Fate::Made | Fate::Open)
            });
        }
        if let (None, SeenKeys::Known(mode, epoch)) = (standing.block, seen.keys) {
            let keys = Some((mode, epoch));
            self.raise(work, account, keys, seen.generations.map(Some))?;
        }
        Ok(Accepted { standing, noted })
    }

    pub(super) fn note_key(
        &mut self,
        work: KeyWork,
        account: Uuid,
        note: KeyNote,
    ) -> Result<RecordWrite, LateKey> {
        self.account_of(work)?;
        let notes = self.hub().key_notes.entry(account).or_default();
        notes.push(note);
        Ok(self.write_records())
    }

    pub(super) fn drop_note(&mut self, account: Uuid, state: KeyStateHash) -> RecordWrite {
        if self.records.is_some() {
            self.hub()
                .retain_key_notes(account, |note| note.state != state);
        }
        self.write_records()
    }

    pub(super) fn raise(
        &mut self,
        work: KeyWork,
        account: Uuid,
        keys: Option<(Mode, KeyEpoch)>,
        generations: [Option<Generation>; 3],
    ) -> Result<RecordWrite, LateKey> {
        self.account_of(work)?;
        if matches!(keys, Some((Mode::Plain, _))) {
            self.key = None;
            if self.delete_item(Item::DataKey).is_err() {
                tracing::warn!("a data key without use stays in the key store");
            }
        }
        let known = self.hub().accounts.get(&account);
        if let Some(raised) = standing::raise(known, keys, generations) {
            self.hub().accounts.insert(account, raised);
        }
        let written = self.write_records();
        self.settle();
        Ok(written)
    }

    pub(super) fn forget_account(
        &mut self,
        work: KeyWork,
        account: Uuid,
        now: Option<KeyStateHash>,
    ) -> Result<Result<RecordWrite, KeyError>, LateKey> {
        self.account_of(work)?;
        if let Err(error) = self.delete_item(Item::DataKey) {
            return Ok(Err(error));
        }
        self.key = None;
        self.hub().accounts.remove(&account);
        self.hub()
            .retain_key_notes(account, |note| Some(note.state) == now);
        let written = self.write_records();
        self.settle();
        Ok(Ok(written))
    }
}

impl Owner {
    fn signed_in(&self) -> SignedIn {
        SignedIn {
            mark: self.login.mark,
            account: self.login.account,
            refresh_token: self.login.refresh_token.clone(),
        }
    }
}

/// 오류의 종류만 남긴다.
fn log(what: &str, item: Item, error: &KeyError) {
    if *error != KeyError::Missing {
        tracing::warn!(?item, "could not {what} a key store item: {}", error.kind());
    }
}
