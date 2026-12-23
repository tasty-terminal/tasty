//! 네트워크 없이 제출을 가르는 자리. 넘긴 제출을 들고 있는다.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use tasty_network_nodes::handed::LocalRun;
use tasty_network_nodes::intake::{Accepting, Intake};
use tasty_network_nodes::submit::{HandError, Handed, Stand, Submission, Submissions};

pub struct FakeSubmissions {
    stand: Mutex<Result<Stand, String>>,
    entrusted: Mutex<BTreeSet<String>>,
    items: Mutex<Vec<Submission>>,
    refusal: Mutex<Option<HandError>>,
    pub intake: Arc<Intake>,
}

impl Default for FakeSubmissions {
    /// 네트워크 밖의 머신이다. `local` 이 아닌 제출은 넘긴다.
    fn default() -> Self {
        Self {
            stand: Mutex::new(Ok(Stand::Alone)),
            entrusted: Mutex::default(),
            items: Mutex::default(),
            refusal: Mutex::default(),
            intake: Arc::default(),
        }
    }
}

impl FakeSubmissions {
    pub fn stands(&self, stand: Result<Stand, String>) {
        *self.stand.lock().unwrap() = stand;
    }

    /// 네트워크가 그 키의 제출을 이 머신에 맡겼다.
    pub fn entrust(&self, key: &str) {
        self.entrusted.lock().unwrap().insert(key.to_string());
    }

    /// 앞으로 넘기는 제출을 담지 못한다.
    pub fn refuse(&self, why: HandError) {
        *self.refusal.lock().unwrap() = Some(why);
    }

    pub fn items(&self) -> Vec<Submission> {
        self.items.lock().unwrap().clone()
    }
}

impl Submissions for FakeSubmissions {
    fn stand(&self) -> Result<Stand, String> {
        self.stand.lock().unwrap().clone()
    }

    fn entrusted(&self, key: &str) -> Result<bool, String> {
        Ok(self.entrusted.lock().unwrap().contains(key))
    }

    fn accept(&self) -> Option<Accepting> {
        self.intake.accept()
    }

    fn local_run(&self, _: &str) -> Result<Option<LocalRun>, String> {
        Ok(None)
    }

    fn hand_over(&self, one: Submission) -> Result<Handed, HandError> {
        if let Some(why) = self.refusal.lock().unwrap().clone() {
            return Err(why);
        }
        let mut items = self.items.lock().unwrap();
        let at = items.iter().position(|item| item.key == one.key);
        if at.is_some_and(|at| items[at] != one) {
            return Err(HandError::KeyTaken);
        }
        let at = at.unwrap_or_else(|| {
            items.push(one);
            items.len() - 1
        });
        Ok(Handed {
            origin: "this-machine".into(),
            seq: at as u64 + 1,
        })
    }
}
