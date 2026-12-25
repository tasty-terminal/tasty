//! 가짜 Hub가 가진 저장 칸. 암호가 꺼진 계정만 다룬다. 암호의 규칙은 `tasty-hub-account`가 시험한다.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tasty_account_envelope::{
    AccountId, Generation, KeyEpoch, OsRandom, SlotContext, SlotKey, SlotNumber, seal_slot,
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

#[derive(Clone, Default)]
pub(crate) struct StoredSlot {
    pub(crate) generation: u64,
    pub(crate) payload: Option<Vec<u8>>,
}

#[derive(Default)]
pub(crate) struct Stored {
    revision: u64,
    pub(crate) key_state: Option<Value>,
    pub(crate) slots: [StoredSlot; 3],
    /// 다른 기기가 바꾼 표시 이름. 없으면 [`NAME`]이다.
    pub(crate) name: Option<&'static str>,
    /// 다른 기기에서 마지막으로 로그인한 서비스. 없으면 GitHub다.
    pub(crate) provider: Option<&'static str>,
    /// 다음에 로그인하는 계정. 없으면 [`ACCOUNT`]다.
    pub(crate) account: Option<&'static str>,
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
    ) -> (u16, String) {
        if path.is_empty() {
            return (200, self.overview().to_string());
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
        let sealed = seal_slot(SlotKey::Plain, &context, document, &mut OsRandom).expect("seal");
        self.set(at, Some(sealed));
    }
}
