//! 가짜 Hub가 가진 저장 칸. 암호의 규칙은 `tasty-hub-account`가 시험한다.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tasty_account_envelope::{
    AccountId, AccountSnapshot, DataKey, Generation, KeyEpoch, KeyState, OsRandom, Password,
    SlotContext, SlotKey, SlotNumber, SlotSnapshot, change_password, disable_password,
    enable_password, seal_slot,
};
use tasty_account_hub::Uuid;

use super::fake::ACCOUNT;

/// 계정의 눈에 띄는 표시 이름.
pub(crate) const NAME: &str = "NAME-MINA-77";
pub(crate) const SAVED_AT: &str = "2026-12-24T01:02:03Z";

/// 이름이 `name`인 설정 문서. 섹션은 `sections`의 TOML이다.
pub(crate) fn document(name: &str, sections: &str) -> Vec<u8> {
    format!(
        "[tasty_export]\nformat = \"tasty-settings\"\nversion = 1\n\
         created_at = \"2026-12-24T00:00:00Z\"\ndevice_name = \"desk\"\nslot_name = \"{name}\"\n\n{sections}"
    )
    .into_bytes()
}

/// `platform`에서 저장한 섹션 하나. `body`는 그 섹션의 TOML이다.
pub(crate) fn section(name: &str, platform: &str, body: &str) -> String {
    format!(
        "[tasty_export.sections.{name}]\nplatform = \"{platform}\"\napp_version = \"0.1.0\"\n\
         saved_at = \"2026-12-24T00:00:00Z\"\nschema = 1\n\n{body}\n"
    )
}

fn payload(value: &Value) -> Option<Vec<u8>> {
    let text = value.as_str()?;
    Some(STANDARD.decode(text).expect("base64"))
}

#[derive(Clone, Default)]
pub(crate) struct StoredSlot {
    pub(crate) generation: u64,
    pub(crate) payload: Option<Vec<u8>>,
}

#[derive(Default)]
pub(crate) struct Stored {
    pub(crate) revision: u64,
    pub(crate) key_state: Option<Value>,
    pub(crate) slots: [StoredSlot; 3],
    /// 다른 기기가 아는 데이터 키. 진짜 Hub는 모른다.
    data_key: Option<DataKey>,
    /// 다른 기기가 바꾼 표시 이름. 없으면 [`NAME`]이다.
    pub(crate) name: Option<&'static str>,
    /// 다른 기기에서 마지막으로 로그인한 서비스. 없으면 GitHub다.
    pub(crate) provider: Option<&'static str>,
    /// 다음에 로그인하는 계정. 없으면 [`ACCOUNT`]다.
    pub(crate) account: Option<&'static str>,
    /// 처리한 저장의 `request_id`와 답. 답을 잃은 요청은 같은 id로 다시 온다.
    done: Vec<(String, String)>,
}

impl Stored {
    pub(crate) fn account(&self) -> &'static str {
        self.account.unwrap_or(ACCOUNT)
    }

    fn epoch(&self) -> u64 {
        let state = self.key_state.as_ref();
        state
            .and_then(|state| state["key_epoch"].as_u64())
            .unwrap_or(0)
    }

    /// `path`는 `/me/settings` 뒤의 부분이다.
    pub(crate) fn answer(
        &mut self,
        method: &str,
        path: &str,
        if_match: Option<u64>,
        body: &str,
    ) -> (u16, String) {
        if path.is_empty() {
            return (200, self.overview().to_string());
        }
        if method == "PUT" {
            let body: Value = serde_json::from_str(body).expect("json");
            let id = body["request_id"].as_str().expect("an id").to_owned();
            if let Some((_, answer)) = self.done.iter().find(|(done, _)| *done == id) {
                return (200, answer.clone());
            }
            let saved = match path {
                "/key-state" => self.replace(&body),
                _ => self.save(path, if_match, &body),
            };
            return match saved {
                Ok(answer) => {
                    self.done.push((id, answer.to_string()));
                    (200, answer.to_string())
                }
                Err((status, code)) => {
                    let refused = json!({ "status": status, "code": code });
                    (status, refused.to_string())
                }
            };
        }
        let number = path.strip_prefix("/slots/").expect("a slot");
        let at = number.parse::<usize>().expect("a number") - 1;
        match method {
            "GET" => (200, self.slot(at).to_string()),
            "DELETE" if if_match == Some(self.slots[at].generation) => {
                self.set(at, None);
                let generation = self.slots[at].generation;
                (200, json!({ "generation": generation }).to_string())
            }
            "DELETE" => {
                let refused = json!({ "status": 412, "code": "slot_generation_mismatch" });
                (412, refused.to_string())
            }
            _ => panic!("{method} {path} was not expected"),
        }
    }

    fn save(
        &mut self,
        path: &str,
        if_match: Option<u64>,
        body: &Value,
    ) -> Result<Value, (u16, &'static str)> {
        let number = path.strip_prefix("/slots/").expect("a slot");
        let at = number.parse::<usize>().expect("a number") - 1;
        if self.key_state.is_none() || body["key_epoch"] != self.epoch() {
            return Err((409, "key_epoch_mismatch"));
        }
        if if_match != Some(self.slots[at].generation) {
            return Err((412, "slot_generation_mismatch"));
        }
        self.set(at, payload(&body["payload"]));
        Ok(json!({ "generation": self.slots[at].generation }))
    }

    fn replace(&mut self, body: &Value) -> Result<Value, (u16, &'static str)> {
        if body["expected_account_revision"] != self.revision {
            return Err((409, "account_revision_mismatch"));
        }
        if body["key_state"]["key_epoch"] != self.epoch() + 1 {
            return Err((409, "key_epoch_mismatch"));
        }
        let slots = body["slots"].as_array().expect("slots");
        for (new, slot) in slots.iter().zip(&mut self.slots) {
            slot.generation += 1;
            slot.payload = payload(&new["payload"]);
        }
        self.key_state = Some(body["key_state"].clone());
        self.data_key = None;
        self.revision += 1;
        let slots = self.slots.iter().zip(1..);
        let slots = slots.map(|(slot, n)| json!({ "slot": n, "generation": slot.generation }));
        Ok(json!({
            "account_revision": self.revision,
            "key_epoch": self.epoch(),
            "slots": slots.collect::<Vec<_>>(),
        }))
    }

    fn overview(&self) -> Value {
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
            "account_id": self.account(),
            "account": {
                "display_name": self.name.unwrap_or(NAME),
                "login_provider": self.provider.unwrap_or("github"),
            },
            "account_revision": self.revision,
            "key_state": self.key_state,
            "slots": slots.collect::<Vec<_>>(),
        })
    }

    fn slot(&self, at: usize) -> Value {
        let slot = &self.slots[at];
        json!({
            "slot": at + 1,
            "generation": slot.generation,
            "key_epoch": self.epoch(),
            "saved_at": slot.payload.as_ref().map(|_| SAVED_AT),
            "payload": slot.payload.as_ref().map(|bytes| STANDARD.encode(bytes)),
        })
    }

    pub(crate) fn set(&mut self, at: usize, payload: Option<Vec<u8>>) {
        self.slots[at].generation += 1;
        self.slots[at].payload = payload;
        self.revision += 1;
    }

    /// 다른 기기가 `document`를 저장한다. 첫 저장도 한다.
    pub(crate) fn other_saves(&mut self, at: usize, document: &[u8]) {
        if self.key_state.is_none() {
            self.key_state = Some(json!({ "v": 1, "mode": "plain", "key_epoch": 1 }));
            for slot in &mut self.slots {
                slot.generation = 1;
            }
            self.slots[at].generation = 0;
        }
        let account = Uuid::parse_str(self.account()).expect("an account");
        let context = SlotContext {
            account_id: AccountId::from_bytes(account.into_bytes()),
            slot: SlotNumber::ALL[at],
            key_epoch: KeyEpoch::new(self.epoch()).expect("an epoch"),
            generation: Generation::new(self.slots[at].generation + 1).expect("a generation"),
        };
        let key = self
            .data_key
            .as_ref()
            .map_or(SlotKey::Plain, SlotKey::Encrypted);
        let sealed = seal_slot(key, &context, document, &mut OsRandom).expect("seal");
        self.set(at, Some(sealed));
    }

    /// 다른 기기가 공유 암호를 켠다. 이미 켰으면 바꾼다.
    pub(crate) fn other_sets_password(&mut self, password: &str) {
        self.other_changes_keys(Some(password));
    }

    /// 다른 기기가 공유 암호를 끈다.
    pub(crate) fn other_turns_off(&mut self) {
        self.other_changes_keys(None);
    }

    fn other_changes_keys(&mut self, password: Option<&str>) {
        let account = Uuid::parse_str(self.account()).expect("an account");
        let state = self.key_state.as_ref().expect("a key state").to_string();
        let state = KeyState::from_json(&state).expect("a key state");
        let now = AccountSnapshot {
            account_id: AccountId::from_bytes(account.into_bytes()),
            key_state: Some(&state),
            slots: self.slots.each_ref().map(|slot| SlotSnapshot {
                generation: Generation::new(slot.generation).expect("a generation"),
                payload: slot.payload.as_deref(),
            }),
        };
        let change = match (&self.data_key, password.map(Password::new)) {
            (Some(key), Some(new)) => change_password(&now, key, &new, &mut OsRandom),
            (None, Some(new)) => enable_password(&now, &new, &mut OsRandom),
            (Some(key), None) => disable_password(&now, key),
            (None, None) => panic!("it is already off"),
        }
        .expect("a change");
        self.key_state = serde_json::from_str(&change.key_state.to_json()).expect("json");
        for (slot, new) in self.slots.iter_mut().zip(change.slots) {
            slot.generation += 1;
            slot.payload = new.payload;
        }
        self.revision += 1;
        self.data_key = change.keys.map(|keys| keys.data_key);
    }

    /// 앱이 만든 키 상태를 암호로 연다. 그 뒤에는 다른 기기로서 저장할 수 있다.
    pub(crate) fn unlock(&mut self, password: &str) {
        let account = Uuid::parse_str(self.account()).expect("an account");
        let state = self.key_state.as_ref().expect("a key state").to_string();
        let state = KeyState::from_json(&state).expect("a key state");
        let account = AccountId::from_bytes(account.into_bytes());
        let key = state.unlock_with_password(&account, &Password::new(password));
        self.data_key = Some(key.expect("the password opens it"));
    }
}
