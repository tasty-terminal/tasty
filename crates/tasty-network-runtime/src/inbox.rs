//! 마스터의 받은 항목 목록. 하위에서 당겨 온 항목을 데이터 폴더에 저장한 뒤 하나씩 꺼내 처리한다.
//! 처리한 항목의 번호를 함께 남겨, 같은 항목이 다시 오거나 처리하다 꺼졌다 켜져도 한 번만 처리한다.
//! 하위가 소속을 벗었거나 하위 연결에 다른 기기가 나타났다는 항목은 그래프에 적고(`changes`), 넘어온 제출과
//! 넘긴 workflow의 질의, 로컬 실행의 기록은 한 스레드가 처리하고(`submit`, `handed`), 그 밖의 항목(시험 항목)은 처리한 목록에 적기만 한다. 맡긴 workflow의 상태는 저장할 때 바로 반영되어 이 차례를
//! 기다리지 않는다.

use serde_json::{Value, json};
use tasty_network_nodes::upward::Inbox;
use tasty_settings::NetworkRole;
use tasty_utils::local_path::LocalPathExt as _;

use std::sync::Arc;

use crate::service::lock;
use crate::store::{INBOX_FILE, load_kept, save_kept};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

impl NetworkNodes {
    /// 받은 항목 목록을 읽어 고친다. [`NetworkNodes::with_outbox`]와 같은 규칙이다.
    pub(crate) fn with_inbox<R>(
        &self,
        change: impl FnOnce(&mut Inbox) -> (R, bool),
    ) -> Result<R, Refusal> {
        let path = self.dir()?.join_local(INBOX_FILE);
        let unusable = |error: std::io::Error| {
            Refusal::new("inbox_unusable", format!("{}: {error}", path.display()))
        };
        let mut held = lock_io(&self.inner.upward.inbox);
        let loaded = held.is_some();
        let mut inbox = match held.as_ref() {
            Some(inbox) => Inbox::clone(inbox),
            None => match load_kept(&path) {
                Ok(inbox) => inbox,
                Err(error) => {
                    let refusal = unusable(error);
                    self.publish(|view| view.inbox = Err(refusal.clone()));
                    return Err(refusal);
                }
            },
        };
        let (result, changed) = change(&mut inbox);
        if changed {
            save_kept(&path, &inbox).map_err(unusable)?;
        }
        if changed || !loaded {
            let kept = Arc::new(inbox);
            *held = Some(Arc::clone(&kept));
            self.publish(|view| view.inbox = Ok(kept));
            // 기다리는 스레드가 사본을 보고 잠들기 전이면 그 잠금이 풀릴 때까지 기다렸다가 깨운다.
            let (arrived, changed) = &self.inner.upward.arrived;
            drop(lock(arrived));
            changed.notify_all();
        }
        Ok(result)
    }

    /// 마스터의 받은 항목 목록. 마스터가 아니면 `null`이다.
    pub(crate) fn received(&self, inbox: &Inbox) -> Value {
        if self.settings().role != NetworkRole::Master {
            return Value::Null;
        }
        json!({ "waiting": inbox.waiting, "handled": inbox.handled })
    }
}
