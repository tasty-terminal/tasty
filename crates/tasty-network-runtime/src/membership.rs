//! 이 머신의 소속. 위에서 온 구성 적용(`network.apply`)과 해제(`network.release`)를 받아 소속 정보를
//! 저장하고 지운다. 판정은 `tasty_network_nodes::membership`에 있고 여기서는 파일과 하위 채널을 다룬다.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_network_nodes::membership::{self, Applied, Released};
use tasty_network_nodes::upward::Departure;
use tasty_network_nodes::{ApplyRequest, Membership, ReleaseRequest};
use tasty_utils::local_path::LocalPathExt as _;

use crate::channels::{CallError, NO_PROFILE};
use crate::release::Passed;
use crate::store::{MEMBERSHIP_FILE, load_membership, save_membership};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

/// 허브가 하위 하나에 해제를 전파하고 답을 기다리는 시간.
const PROPAGATE_TIMEOUT: Duration = Duration::from_secs(10);

/// JSON-RPC 2.0 "Invalid params".
const INVALID_PARAMS: i32 = -32602;

fn invalid(what: &str, message: &str) -> Value {
    json!({ "code": INVALID_PARAMS, "message": format!("Invalid {what} request: {message}") })
}

impl NetworkNodes {
    pub(crate) fn membership_path(&self) -> Result<PathBuf, Refusal> {
        Ok(self.dir()?.join_local(MEMBERSHIP_FILE))
    }

    /// 저장된 소속. 없으면 `None`이다. 파일을 읽으므로 네트워크 스레드만 부른다.
    pub(crate) fn read_membership(&self) -> Result<Option<Membership>, Refusal> {
        let path = self.membership_path()?;
        let _held = lock_io(&self.inner.membership_file);
        load_membership(&path).map_err(|error| {
            Refusal::new(
                "membership_unreadable",
                format!("{}: {error}", path.display()),
            )
        })
    }

    /// 이 머신의 소속 정보. 속해 있지 않으면 `membership`이 `null`이다. 메모리의 사본에서 답한다.
    pub fn membership(&self) -> Result<Value, Refusal> {
        Ok(json!({ "membership": self.seen(|view| view.membership.clone())? }))
    }

    /// 구성 적용 하나의 답. `sender`는 handshake가 확인한 보낸 쪽의 기기 ID다. 요청에 적힌 상위가 보낸
    /// 것만 받고, 거부하는 마스터의 것과 이미 다른 마스터의 네트워크에 속해 있을 때는 거절한다. 받으면
    /// 소속을 저장하고 흐름상 하위의 채널을 연다.
    pub fn answer_apply(&self, sender: &str, params: Value) -> Result<Value, Value> {
        let request: ApplyRequest =
            serde_json::from_value(params).map_err(|error| invalid("apply", &error.to_string()))?;
        if self.rejects(&request.master) {
            return Err(Refusal::new("rejected", "this Tasty rejects that master").error());
        }
        #[cfg(test)]
        crate::seam::reach(self, "apply_checked");
        let path = self.membership_path().map_err(|r| r.error())?;
        let (stored, moved) = {
            let _held = lock_io(&self.inner.membership_file);
            let current = load_membership(&path).map_err(|error| unreadable(&path, &error))?;
            match membership::apply(current.as_ref(), &request, sender) {
                Applied::NotFromParent => {
                    return Err(invalid("apply", "'parent' must be the sender"));
                }
                Applied::OtherNetwork => {
                    return Err(Refusal::new(
                        "other_network",
                        "this Tasty already belongs to another master's network",
                    )
                    .error());
                }
                Applied::Store(stored) => {
                    // 거부 목록은 저장하기 직전에 잠금 안에서 다시 본다.
                    if self.rejects(&request.master) {
                        return Err(
                            Refusal::new("rejected", "this Tasty rejects that master").error()
                        );
                    }
                    save_membership(&path, &stored).map_err(|error| {
                        Refusal::new("membership_unsaved", format!("{}: {error}", path.display()))
                            .error()
                    })?;
                    self.publish(|view| view.membership = Ok(Some(stored.clone())));
                    // 앞 소속을 벗은 기억은 새 소속을 저장한 잠금 안에서 지운다.
                    self.forget_departure(&stored.master);
                    let moved = current.is_none_or(|own| own.parent != stored.parent);
                    (stored, moved)
                }
            }
        };
        // 저장하는 사이에 그 마스터가 거부 목록에 들었으면, 설정을 적용한 쪽은 사본에서 이 소속을 보지
        // 못했을 수 있다. 여기서 벗는다.
        if self.rejects(&request.master) {
            self.leave_rejected_master();
            return Err(Refusal::new("rejected", "this Tasty rejects that master").error());
        }
        if moved {
            self.carry_verdicts_again();
        }
        let below: Vec<String> = stored
            .below
            .iter()
            .map(|child| child.device_id.clone())
            .collect();
        self.hold(&below);
        self.refresh_polling();
        Ok(json!({ "applied": true, "config_id": stored.config_id }))
    }

    /// 해제 하나의 답. 소속 정보에 적힌 상위가 보낸 것만 받고, 끝내려는 소속의 `config_id`가 지금 소속의
    /// 것과 같을 때만 지운다. 허브는 하위마다 보낼 해제를 적어 둔 뒤에 소속을 지우고(`drop_membership`),
    /// 그 뒤에 흐름상 하위마다 해제를 전파한다. 하위에 접속하고 답을 기다리는 동안에는 소속 파일의 잠금을 쥐지 않는다.
    ///
    /// 남은 길(`route`)이 있는 해제는 이 노드의 것이 아니다. 길의 첫 노드에 넘기고, 닿지 못하면 적어
    /// 둔다(`release`).
    pub fn answer_release(&self, sender: &str, params: Value) -> Result<Value, Value> {
        let request: ReleaseRequest = serde_json::from_value(params)
            .map_err(|error| invalid("release", &error.to_string()))?;
        if !request.route.is_empty() {
            return self.pass_on_release(&request);
        }
        let path = self.membership_path().map_err(|r| r.error())?;
        let left = {
            let _held = lock_io(&self.inner.membership_file);
            let current = load_membership(&path).map_err(|error| unreadable(&path, &error))?;
            match membership::release(current.as_ref(), &request, sender) {
                Released::NoMembership => {
                    return Ok(json!({ "released": false, "reason": "no_membership" }));
                }
                Released::OtherConfig => {
                    return Ok(json!({ "released": false, "reason": "other_config" }));
                }
                Released::NotFromParent => {
                    return Err(Refusal::new(
                        "not_parent",
                        "a release is taken only from the node above this one",
                    )
                    .error());
                }
                Released::Release => {}
            }
            if let Some(current) = &current {
                self.drop_membership(&path, current, Departure::Released)
                    .map_err(|refusal| refusal.error())?;
            }
            current
        };
        // 하위 채널은 전파가 끝날 때까지 쥐고 있다가 닫는다.
        let below = left.map_or_else(Vec::new, |left| self.departed(&left));
        Ok(json!({ "released": true, "below": below }))
    }

    /// 흐름상 하위마다 해제를 보낸다. 하위마다 따로 보내, 닿지 않는 하위 하나가 다른 하위를 늦추지 않게
    /// 한다. 하위마다의 해제는 소속을 지우기 전에 적어 둔 것이다. 하위가 답하면 그 기록을 지우고, 닿지 않은
    /// 하위의 것은 남겨 다시 보낸다(`kept`). 답은 하위마다의 결과다.
    pub(crate) fn propagate(&self, leaving: &Membership) -> Vec<Value> {
        std::thread::scope(|scope| {
            let sent: Vec<_> = leaving
                .below
                .iter()
                .map(|child| {
                    scope.spawn(move || {
                        let Some(config_id) = &child.config_id else {
                            return json!({
                                "device_id": child.device_id,
                                "delivered": false,
                                "detail": "no apply went to that node through this one",
                            });
                        };
                        let passed = self.pass_release(
                            &leaving.master,
                            config_id,
                            std::slice::from_ref(&child.device_id),
                            PROPAGATE_TIMEOUT,
                        );
                        match passed {
                            Passed::Answered(answer) => json!({
                                "device_id": child.device_id,
                                "delivered": true,
                                "answer": answer,
                            }),
                            Passed::Kept(why) => json!({
                                "device_id": child.device_id,
                                "delivered": false,
                                "kept": true,
                                "detail": why,
                            }),
                            Passed::Lost(why) | Passed::NoRoute(why) => json!({
                                "device_id": child.device_id,
                                "delivered": false,
                                "detail": why,
                            }),
                        }
                    })
                })
                .collect();
            sent.into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect()
        })
    }

    /// 이 노드를 거쳐 하위에 적용된 `config_id`를 소속 정보에 적는다. 해제를 전파할 때 이 값을 싣는다.
    pub(crate) fn note_applied_below(&self, device_id: &str, config_id: &str) {
        let Ok(path) = self.membership_path() else {
            return;
        };
        let _held = lock_io(&self.inner.membership_file);
        let Ok(Some(mut current)) = load_membership(&path) else {
            return;
        };
        if !current.note_below(device_id, config_id) {
            return;
        }
        match save_membership(&path, &current) {
            Ok(()) => self.publish(|view| view.membership = Ok(Some(current))),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "the membership was not saved");
            }
        }
    }
}

fn unreadable(path: &std::path::Path, error: &std::io::Error) -> Value {
    Refusal::new(
        "membership_unreadable",
        format!("{}: {error}", path.display()),
    )
    .error()
}

pub(crate) fn describe(error: &CallError) -> String {
    match error {
        CallError::NoProfile => NO_PROFILE.to_string(),
        CallError::NotSent(why) => format!("not sent: {why}"),
        CallError::NoAnswer(why) => format!("no answer: {why}"),
        CallError::Remote(error) => format!("refused: {error}"),
        CallError::TooLarge => "the answer did not fit in one frame".to_string(),
    }
}
