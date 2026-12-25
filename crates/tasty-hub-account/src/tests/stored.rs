//! 가짜 Hub가 가진 계정의 저장 칸. 명세의 규칙으로 요청을 받고, 시험이 "다른 기기"로서 직접 바꿀 수 있다.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tasty_account_envelope::{
    AccountId, AccountSnapshot, DataKey, Error, Generation, KeyChange, KeyEpoch, KeyState, Mode,
    OsRandom, Password, RecoveryKey, SlotContext, SlotKey, SlotNumber, SlotSnapshot,
    change_password, disable_password, enable_password, seal_slot,
};
use tasty_account_hub::Uuid;

use crate::tests::hub::Request;

pub const READ: [&str; 3] = [
    "GET /api/v1/me/settings/slots/1",
    "GET /api/v1/me/settings/slots/2",
    "GET /api/v1/me/settings/slots/3",
];
pub const SAVE: [&str; 3] = [
    "PUT /api/v1/me/settings/slots/1",
    "PUT /api/v1/me/settings/slots/2",
    "PUT /api/v1/me/settings/slots/3",
];
pub const CLEAR: [&str; 3] = [
    "DELETE /api/v1/me/settings/slots/1",
    "DELETE /api/v1/me/settings/slots/2",
    "DELETE /api/v1/me/settings/slots/3",
];
pub const KEYS: &str = "PUT /api/v1/me/settings/key-state";

pub const PASSWORD: &str = "a shared passphrase";
pub const SAVED_AT: &str = "2026-12-24T01:02:03Z";

/// 이름이 `name`인 설정 문서.
pub fn document(name: &str) -> Vec<u8> {
    format!(
        "[tasty_export]\nformat = \"tasty-settings\"\nversion = 1\n\
         created_at = \"2026-12-24T00:00:00Z\"\nslot_name = \"{name}\"\n"
    )
    .into_bytes()
}

#[derive(Clone, Default)]
pub struct StoredSlot {
    pub generation: u64,
    pub payload: Option<Vec<u8>>,
}

#[derive(Clone)]
pub struct Stored {
    pub id: Uuid,
    pub name: Value,
    pub provider: String,
    pub revision: u64,
    pub key_state: Option<Value>,
    pub slots: [StoredSlot; 3],
    /// 지금 데이터 키. 진짜 Hub는 모른다. 다른 기기가 저장할 때 쓴다.
    pub data_key: Option<DataKey>,
    pub recovery_key: Option<RecoveryKey>,
    /// 성공한 요청과 그 답.
    done: Vec<(String, Request, String)>,
}

fn refused(status: u16, code: &str) -> (u16, String) {
    (
        status,
        json!({ "status": status, "code": code }).to_string(),
    )
}

impl Stored {
    pub fn new(id: Uuid) -> Self {
        Self {
            id,
            name: json!("mina"),
            provider: "github".to_owned(),
            revision: 0,
            key_state: None,
            slots: Default::default(),
            data_key: None,
            recovery_key: None,
            done: Vec::new(),
        }
    }

    pub fn epoch(&self) -> u64 {
        let epoch = self.key_state.as_ref().map(|state| &state["key_epoch"]);
        epoch.and_then(Value::as_u64).unwrap_or(0)
    }

    pub fn is_encrypted(&self) -> bool {
        self.key_state
            .as_ref()
            .is_some_and(|s| s["mode"] == "encrypted")
    }

    pub fn answer(&mut self, request: &Request) -> (u16, String) {
        let path = request.line.split_once("/me/settings").expect("a path").1;
        let method = request.line.split(' ').next().expect("a method");
        if path.is_empty() {
            return (200, self.overview().to_string());
        }
        if path == "/key-state" {
            return self.replace(request);
        }
        let number = path.strip_prefix("/slots/").expect("a slot");
        let at = number.parse::<usize>().expect("a number") - 1;
        match method {
            "GET" => (200, self.slot(at).to_string()),
            "PUT" => self.save(request, at),
            _ => self.clear(request, at),
        }
    }

    pub fn overview(&self) -> Value {
        let slots = self.slots.iter().enumerate().map(|(at, slot)| {
            let empty = slot.payload.is_none();
            json!({
                "slot": at + 1,
                "generation": slot.generation,
                "empty": empty,
                "saved_at": (!empty).then_some(SAVED_AT),
                "size": slot.payload.as_ref().map_or(0, Vec::len),
            })
        });
        json!({
            "account_id": self.id.to_string(),
            "account": { "display_name": self.name, "login_provider": self.provider },
            "account_revision": self.revision,
            "key_state": self.key_state,
            "slots": slots.collect::<Vec<_>>(),
        })
    }

    pub fn slot(&self, at: usize) -> Value {
        let slot = &self.slots[at];
        json!({
            "slot": at + 1,
            "generation": slot.generation,
            "key_epoch": self.epoch(),
            "saved_at": slot.payload.as_ref().map(|_| SAVED_AT),
            "payload": slot.payload.as_ref().map(|bytes| STANDARD.encode(bytes)),
        })
    }

    /// 같은 `request_id`면 앞선 답을 준다. 하나라도 다르면 거절한다.
    fn repeated(&self, id: &str, request: &Request) -> Option<(u16, String)> {
        let (_, known, answer) = self.done.iter().find(|(known, _, _)| known == id)?;
        let same = (&known.line, &known.if_match, &known.body)
            == (&request.line, &request.if_match, &request.body);
        Some(if same {
            (200, answer.clone())
        } else {
            refused(409, "request_id_reused")
        })
    }

    fn finish(&mut self, id: &str, request: &Request, answer: &Value) -> (u16, String) {
        let answer = answer.to_string();
        self.done
            .push((id.to_owned(), request.clone(), answer.clone()));
        (200, answer)
    }

    fn save(&mut self, request: &Request, at: usize) -> (u16, String) {
        let body: Value = serde_json::from_str(&request.body).expect("json");
        let id = body["request_id"].as_str().expect("an id");
        if let Some(answer) = self.repeated(id, request) {
            return answer;
        }
        if self.key_state.is_none() || body["key_epoch"] != self.epoch() {
            return refused(409, "key_epoch_mismatch");
        }
        if request.generation() != self.slots[at].generation {
            return refused(412, "slot_generation_mismatch");
        }
        self.set(at, Some(payload(&body["payload"]).expect("a payload")));
        let generation = self.slots[at].generation;
        self.finish(id, request, &json!({ "generation": generation }))
    }

    fn clear(&mut self, request: &Request, at: usize) -> (u16, String) {
        if self.key_state.is_none() {
            return refused(409, "key_epoch_mismatch");
        }
        if request.generation() != self.slots[at].generation {
            return refused(412, "slot_generation_mismatch");
        }
        self.set(at, None);
        let generation = self.slots[at].generation;
        (200, json!({ "generation": generation }).to_string())
    }

    fn replace(&mut self, request: &Request) -> (u16, String) {
        let body: Value = serde_json::from_str(&request.body).expect("json");
        let id = body["request_id"].as_str().expect("an id");
        if let Some(answer) = self.repeated(id, request) {
            return answer;
        }
        if body["expected_account_revision"] != self.revision {
            return refused(409, "account_revision_mismatch");
        }
        if body["key_state"]["key_epoch"] != self.epoch() + 1 {
            return refused(409, "key_epoch_mismatch");
        }
        let slots = body["slots"].as_array().expect("slots");
        let fits =
            |(new, slot): (&Value, &StoredSlot)| new["expected_generation"] == slot.generation;
        if !slots.iter().zip(&self.slots).all(fits) {
            return refused(409, "slot_generation_mismatch");
        }
        for (new, slot) in slots.iter().zip(&mut self.slots) {
            slot.generation += 1;
            slot.payload = payload(&new["payload"]);
        }
        self.key_state = Some(body["key_state"].clone());
        self.revision += 1;
        self.data_key = None;
        let generations = self.slots.iter().enumerate();
        let answer = json!({
            "account_revision": self.revision,
            "key_epoch": self.epoch(),
            "slots": generations
                .map(|(at, slot)| json!({ "slot": at + 1, "generation": slot.generation }))
                .collect::<Vec<_>>(),
        });
        self.finish(id, request, &answer)
    }

    /// 칸의 바이트를 그대로 바꾼다. 세대와 리비전이 오른다.
    pub fn set(&mut self, at: usize, payload: Option<Vec<u8>>) {
        self.slots[at].generation += 1;
        self.slots[at].payload = payload;
        self.revision += 1;
    }

    /// 다른 기기가 `document`를 저장한다. 첫 저장도 한다.
    pub fn other_saves(&mut self, at: usize, document: &[u8]) {
        if self.key_state.is_none() {
            self.key_state = Some(json!({ "v": 1, "mode": "plain", "key_epoch": 1 }));
            for slot in &mut self.slots {
                slot.generation = 1;
            }
            self.slots[at].generation = 0;
        }
        let context = SlotContext {
            account_id: AccountId::from_bytes(self.id.into_bytes()),
            slot: SlotNumber::ALL[at],
            key_epoch: KeyEpoch::new(self.epoch()).expect("an epoch"),
            generation: Generation::new(self.slots[at].generation + 1).expect("a generation"),
        };
        let key = match &self.data_key {
            Some(key) if self.is_encrypted() => SlotKey::Encrypted(key),
            _ => SlotKey::Plain,
        };
        let sealed = seal_slot(key, &context, document, &mut OsRandom).expect("seal");
        self.set(at, Some(sealed));
    }

    fn change(&mut self, make: impl FnOnce(&AccountSnapshot<'_>) -> Result<KeyChange, Error>) {
        let state = self
            .key_state
            .as_ref()
            .map(|state| KeyState::from_json(&state.to_string()).expect("a key state"));
        let change = make(&AccountSnapshot {
            account_id: AccountId::from_bytes(self.id.into_bytes()),
            key_state: state.as_ref(),
            slots: self.slots.each_ref().map(|slot| SlotSnapshot {
                generation: Generation::new(slot.generation).expect("a generation"),
                payload: slot.payload.as_deref(),
            }),
        })
        .expect("a change");
        self.key_state = serde_json::from_str(&change.key_state.to_json()).expect("json");
        for (slot, new) in self.slots.iter_mut().zip(change.slots) {
            slot.generation += 1;
            slot.payload = new.payload;
        }
        self.revision += 1;
        let keys = change.keys;
        self.recovery_key = keys.as_ref().map(|keys| keys.recovery_key.clone());
        self.data_key = keys.map(|keys| keys.data_key);
    }

    /// 다른 기기가 공유 암호를 켜거나, 이미 켜져 있으면 바꾼다.
    pub fn other_sets_password(&mut self, password: &str) {
        let password = Password::new(password);
        let key = self.data_key.clone().filter(|_| self.is_encrypted());
        self.change(|state| match &key {
            Some(key) => change_password(state, key, &password, &mut OsRandom),
            None => enable_password(state, &password, &mut OsRandom),
        });
    }

    /// 다른 기기가 공유 암호를 끈다.
    pub fn other_turns_password_off(&mut self) {
        let key = self.data_key.clone().expect("encrypted");
        self.change(|state| disable_password(state, &key));
    }

    /// 서버에 있는 칸을 연다. 앱이 새로 만든 키면 `key`로 준다.
    pub fn open(&self, at: usize, key: Option<&DataKey>) -> Option<Vec<u8>> {
        let context = SlotContext {
            account_id: AccountId::from_bytes(self.id.into_bytes()),
            slot: SlotNumber::ALL[at],
            key_epoch: KeyEpoch::new(self.epoch()).expect("an epoch"),
            generation: Generation::new(self.slots[at].generation).expect("a generation"),
        };
        let key = match (self.mode(), key.or(self.data_key.as_ref())) {
            (Mode::Encrypted, Some(key)) => SlotKey::Encrypted(key),
            _ => SlotKey::Plain,
        };
        let bytes = self.slots[at].payload.as_deref()?;
        Some(tasty_account_envelope::open_slot(key, &context, bytes).expect("it opens"))
    }

    /// 앱이 만든 키 상태를 암호로 연다. 그 뒤에는 다른 기기로서 저장하고 열 수 있다.
    pub fn unlock(&mut self, password: &str) {
        let account = AccountId::from_bytes(self.id.into_bytes());
        let state = self.key_state.as_ref().expect("a key state").to_string();
        let state = KeyState::from_json(&state).expect("a key state");
        let key = state.unlock_with_password(&account, &Password::new(password));
        self.data_key = Some(key.expect("the password opens it"));
    }

    fn mode(&self) -> Mode {
        if self.is_encrypted() {
            Mode::Encrypted
        } else {
            Mode::Plain
        }
    }
}

fn payload(value: &Value) -> Option<Vec<u8>> {
    let text = value.as_str()?;
    Some(STANDARD.decode(text).expect("base64"))
}
