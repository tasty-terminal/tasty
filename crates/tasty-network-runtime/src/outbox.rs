//! 이 노드의 "위로 올릴 목록". 항목을 데이터 폴더에 저장해 두고, 소속 정보의 상위가 당길 때
//! (`network.pull`) 응답에 싣는다. 번호와 `ack`의 규칙은 `tasty_network_nodes::upward`에 있고 여기서는
//! 파일과 조회를 다룬다. 허브가 하위에서 받은 항목도 이 목록에 들어온다(`poll`).

use serde_json::{Value, json};
use tasty_network_nodes::upward::{self, Outbox, PullRequest, PushError};
use tasty_utils::local_path::LocalPathExt as _;

use std::sync::Arc;

use crate::service::lock;
use crate::store::{OUTBOX_FILE, load_kept, now_ms, save_kept};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

impl NetworkNodes {
    /// 목록을 읽어 고친다. `change`의 둘째 값이 `true`일 때만 저장하고, 저장하지 못하면 고친 것을
    /// 버린다. 파일은 처음 쓸 때 한 번 읽고 그 뒤로는 메모리의 값을 쓴다.
    pub(crate) fn with_outbox<R>(
        &self,
        change: impl FnOnce(&mut Outbox) -> (R, bool),
    ) -> Result<R, Refusal> {
        let path = self.dir()?.join_local(OUTBOX_FILE);
        let unusable = |error: std::io::Error| {
            Refusal::new("outbox_unusable", format!("{}: {error}", path.display()))
        };
        let mut held = lock_io(&self.inner.upward.outbox);
        let loaded = held.is_some();
        let mut outbox = match held.as_ref() {
            Some(outbox) => Outbox::clone(outbox),
            None => match load_kept(&path) {
                Ok(outbox) => outbox,
                Err(error) => {
                    let refusal = unusable(error);
                    self.publish(|view| view.outbox = Err(refusal.clone()));
                    return Err(refusal);
                }
            },
        };
        let (result, changed) = change(&mut outbox);
        if changed {
            save_kept(&path, &outbox).map_err(unusable)?;
        }
        // 파일을 처음 읽었거나 저장한 값을 메모리에 두고, 주 스레드가 읽는 사본으로 내보낸다.
        if changed || !loaded {
            let kept = Arc::new(outbox);
            *held = Some(Arc::clone(&kept));
            self.publish(|view| view.outbox = Ok(kept));
        }
        Ok(result)
    }

    /// 이 노드가 만든 항목을 목록에 담는다. 응답 한 프레임에 들지 않는 항목은 받지 않는다.
    pub fn push_item(&self, kind: &str, body: Value) -> Result<Value, Refusal> {
        let me = self.device_id()?;
        let pushed = self.with_outbox(|outbox| {
            let pushed = outbox.push(&me, kind, body);
            let changed = pushed.is_ok();
            (pushed, changed)
        })?;
        match pushed {
            Ok(item) => Ok(json!({ "origin": item.origin, "seq": item.seq, "slot": item.slot })),
            Err(PushError::TooLarge { bytes }) => Err(too_large(bytes)),
        }
    }

    /// 주 스레드에서 부르는 항목 넣기. 크기만 그 자리에서 보고, 목록에 담아 저장하는 일은 따로 띄운
    /// 스레드가 한다. 답은 `{origin, queued}`이고 순번은 담긴 뒤에 `pending`으로 읽는다.
    pub fn push_item_later(&self, kind: &str, body: Value) -> Result<Value, Refusal> {
        let me = self.seen_device_id()?;
        if let Err(PushError::TooLarge { bytes }) = Outbox::default().push(&me, kind, body.clone())
        {
            return Err(too_large(bytes));
        }
        let (service, kind) = (self.clone(), kind.to_string());
        std::thread::Builder::new()
            .name("network-push".into())
            .spawn(move || {
                if let Err(refusal) = service.push_item(&kind, body) {
                    tracing::warn!(
                        reason = refusal.reason,
                        "{}; the item was not kept",
                        refusal.message
                    );
                }
            })
            .map_err(|error| {
                Refusal::new(
                    "push_not_started",
                    format!("the push thread could not start: {error}"),
                )
            })?;
        Ok(json!({ "origin": me, "queued": true }))
    }

    /// 주기 통신 하나의 답. `sender`는 handshake가 확인한 보낸 쪽의 기기 ID다. 소속 정보의 상위가
    /// 당길 때만 `ack`를 듣고 항목을 싣는다. 벗은 노드는 벗을 때의 상위에 끝난 결과만 싣는다.
    pub fn answer_pull(&self, sender: &str, params: Value) -> Result<Value, Value> {
        let request: PullRequest = serde_json::from_value(params).map_err(
            |error| json!({ "code": -32602, "message": format!("Invalid pull request: {error}") }),
        )?;
        let membership = self.read_membership().map_err(|refusal| refusal.error())?;
        let role = self.settings().role.as_str();
        let now = now_ms();
        // 당긴 쪽의 네트워크에서 소속을 벗었으면 그 까닭을 답한다.
        let notice = self
            .notice_for(&request.master, membership.as_ref())
            .map_err(|refusal| refusal.error())?;
        let response = self
            .with_outbox(|outbox| {
                upward::answer(
                    outbox,
                    membership.as_ref(),
                    role,
                    notice,
                    sender,
                    &request,
                    now,
                )
            })
            .map_err(|refusal| refusal.error())?;
        if membership.is_some_and(|own| own.from_parent(&request.master, sender)) {
            *lock(&self.inner.upward.pulled_at) = Some(now);
        }
        if response.took_replies {
            self.keep_answers();
        }
        Ok(json!(response))
    }

    /// 이 노드의 "위로 올릴 목록"과 항목마다의 실어 보낸 기록, 상위가 마지막으로 당겨 간 시각. 실어
    /// 보낸 적이 있는데 남아 있는 항목은 `not_taken`, 실은 적이 없는 항목은 `not_asked`다. 이 노드가
    /// 당기는 하위마다의 주기 통신 상태(`pulling`)와, 마스터에서는 받은 항목 목록(`received`)도 싣는다.
    /// 메모리의 사본에서 답한다.
    pub fn pending(&self) -> Result<Value, Refusal> {
        let (outbox, inbox) = self.seen(|view| Ok((view.outbox.clone()?, view.inbox.clone()?)))?;
        let items = {
            let items: Vec<Value> = outbox
                .items
                .iter()
                .map(|item| {
                    json!({
                        "origin": item.carried.origin,
                        "seq": item.carried.seq,
                        "slot": item.carried.slot,
                        "kind": item.carried.kind,
                        "master": item.carried.master,
                        "body": item.carried.body,
                        "state": if item.sent.is_some() { "not_taken" } else { "not_asked" },
                        "sent": item.sent,
                    })
                })
                .collect();
            items
        };
        Ok(json!({
            "items": items,
            "last_pulled_at_ms": *lock(&self.inner.upward.pulled_at),
            "pulling": self.poll_view(),
            "received": self.received(&inbox),
        }))
    }
}

pub(crate) fn too_large(bytes: u64) -> Refusal {
    Refusal::new(
        "item_too_large",
        format!(
            "the item takes {bytes} bytes, above the limit of {}",
            upward::ITEM_BYTES
        ),
    )
}
