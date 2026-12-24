//! 맡긴 workflow의 상태와 결과가 주기 통신으로 올라오는 자리.
//!
//! 맡은 노드는 네트워크로 받은 제출의 요청 키를 "위로 올릴 목록"과 같은 파일에 적어 두고, 그 workflow의
//! 상태가 바뀌거나 끝나면 [`Report`]를 항목으로 담는다. 마스터는 기다리는 키와 맡은 기기 ID를 받은 항목
//! 목록과 같은 파일에 적어 두고, 올라온 항목을 거기에 반영한다. workflow는 요청 키로만 가리킨다.
//!
//! # 맡은 노드에서 부르는 순서([`WorkflowReports`])
//!
//! 1. 네트워크로 온 제출의 키는 이 프로그램에 넘어오기 전에 저절로 적힌다. 부를 것이 없다.
//! 2. workflow의 상태가 바뀔 때마다 [`WorkflowReports::report`]를 바뀐 순서대로 부른다. 네트워크로 맡은
//!    것이 아니면 거짓이 돌아오고 담기는 것이 없으므로 가려서 부르지 않아도 된다.
//! 3. 끝났을 때는 결과까지 넣어 `ended`를 참으로 부른다. 그 뒤로 이 노드의 실행 기록이 지워져도 결과는
//!    전해진다.
//! 4. 프로그램을 시작한 뒤 한 번 [`WorkflowReports::entrusted`]의 키마다 실행 기록을 본다. 끝났는데 알리기
//!    전에 꺼졌을 수 있다. 끝났으면 3을 하고, 실행이 없다고 확인됐으면 [`WorkflowReports::forget`]을 부른다.
//!    실행 기록을 읽지 못했으면 그대로 두고 나중에 다시 본다. 모든 키를 처리했으면
//!    [`WorkflowReports::checked`]를 부른다. 그 전에는 끝난 실행의 기록을 지우지 않는다. 실행 기록이 다시
//!    시작한 뒤에 남지 않는 프로그램은 없다고 확인할 수 없으므로 `forget`을 부르지 않는다.
//! 5. 그 뒤로도 주기마다 `entrusted`의 키를 보고, 끝났는데 알리지 못한 것이 있으면 3을 한다. `entrusted`에 있는
//!    키의 실행 기록은 지우지 않는다.
//! 6. 실행을 만든 뒤에 접수하지 않기로 했으면 3 대신 [`WorkflowReports::not_taken`]을 부른다.
//!
//! # 맡긴 마스터에서 부르는 순서([`WorkflowResults`])
//!
//! 1. 맡길 머신과 키를 자기 기록에 적는다.
//! 2. [`WorkflowResults::expect`], 그다음 제출([`crate::WorkflowNodes::submit`])을 부른다. 받지 않아 같은 키로
//!    다음 머신에 맡길 때도 그 머신으로 다시 `expect`를 부른다.
//! 3. [`WorkflowResults::wait`]를 되풀이해 부른다. 시한마다 돌아오므로 그 사이에 취소를 볼 수 있다.
//! 4. 결과를 자기 기록에 적은 뒤 [`WorkflowResults::done`]을 부른다. [`Report::too_large`]가 있으면 끝났지만
//!    결과가 너무 커서 `jobs`가 비어 온 것이다. 새 키로 새로 맡길 때도 앞 키에 부른다.
//!    그 뒤에 온 그 키의 항목은 버려진다.
//! 5. 다시 시작했으면 자기 기록에 있는 머신과 키로 `expect`부터 다시 부른다. 이미 온 것은 남아 있다.
//! 6. 맡은 노드가 그 키의 실행이 없다고 답하면 [`WorkflowResults::on_the_way`]를 부르고, 거짓이면 그 뒤에
//!    [`WorkflowResults::progress`]를 본다. 끝난 실행의 기록이 지워진 뒤 결과가 아직 올라오는 중일 수 있다. 올라오는
//!    것도 온 것도 없을 때만 실행을 잃은 것이다.
//! 7. [`Progress::Stopping`]이면 그 실행을 멈춰야 한다. [`WorkflowResults::is_leaving`]이 거짓일 때 맡은 머신에
//!    취소를 보내고, 프로세스와 쥔 자원의 정리까지 확인하면 [`WorkflowResults::confirm_stop`]을 부른 뒤 새 키로
//!    맡긴다. `give_up`이 참이면 확인 없이 새 키로 맡겨도 된다. 그렇게 `done`을 부른 키는
//!    [`WorkflowResults::stops_left`]에 남으므로, 거기 남은 것마다 되풀이해 멈추라고 알리고 멈춘 것을 확인하면
//!    `confirm_stop`을 부른다.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::placement::Failure;
use crate::stops::StopCause;

/// workflow의 상태와 결과를 싣는 항목의 종류.
pub const WORKFLOW_KIND: &str = "workflow";

/// 그 노드의 "위로 올릴 목록"에 요청 키 `key`의 항목이 남아 있는지 묻는 메서드. 답은 `{held}`다.
pub const HOLDS_METHOD: &str = "network.holds";

/// 자리의 상태에서, 실패한 명령이 남긴 표준 출력과 표준 오류의 끝부분을 싣는 칸. 값은 `{stdout?, stderr?}`이고 각각
/// `{text, truncated, dropped_bytes}`다.
pub const STREAMS: &str = "streams";

/// 맡은 workflow 하나의 상태.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// 제출의 요청 키.
    pub key: String,
    /// 맡은 머신이 부르는 상태 이름. 이 crate는 해석하지 않는다.
    pub state: String,
    /// 끝났는가. 참이면 이 키의 마지막 항목이다.
    #[serde(default)]
    pub ended: bool,
    /// 제출한 정의의 job 이름마다의 결과 문서 `{state, outputs, output_missing}`. 끝나지 않았으면 비어 있다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub jobs: BTreeMap<String, Value>,
    /// 출력을 다 비워도 한 번에 보낼 수 없어 `jobs`를 통째로 비웠으면 원래의 직렬화한 크기(바이트).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub too_large: Option<u64>,
    /// 자리 id마다의 지금 상태 `{state, attempt_id?, exit_code?, output?, session?, route?, skip?, error?, streams?}`.
    /// 자리가 하나뿐인 workflow는 끝났을 때만 `output` 없이 싣는다. 이 crate는 크기를 줄일 때 [`STREAMS`]와 `output`을
    /// 뺄 뿐 해석하지 않는다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<String, Value>,
}

fn bytes_of(value: &impl Serialize) -> u64 {
    serde_json::to_vec(value).map_or(u64::MAX, |bytes| bytes.len() as u64)
}

/// 출력의 끝부분([`STREAMS`])을 큰 것부터 `over`바이트 넘게 줄 때까지 비운다. 비운 것은 `truncated`와
/// `dropped_bytes`로 알 수 있다. 모두 비워도 모자라면 칸째 뺀다.
fn drop_streams(slots: &mut BTreeMap<String, Value>, over: u64) {
    let mut found: Vec<(u64, String, &str)> = Vec::new();
    for (id, slot) in slots.iter() {
        for name in ["stdout", "stderr"] {
            let text = &slot[STREAMS][name]["text"];
            if text.as_str().is_some_and(|text| !text.is_empty()) {
                found.push((bytes_of(text), id.clone(), name));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| (&a.1, a.2).cmp(&(&b.1, b.2))));
    let mut dropped = 0;
    for (_, id, name) in found {
        if dropped >= over {
            return;
        }
        let Some(slot) = slots.get_mut(&id) else {
            continue;
        };
        let stream = &mut slot[STREAMS][name];
        let lost = stream["text"].as_str().map_or(0, str::len) as u64;
        let lost = lost + stream["dropped_bytes"].as_u64().unwrap_or(0);
        let whole = bytes_of(stream);
        *stream = json!({"text": "", "truncated": true, "dropped_bytes": lost});
        dropped += whole.saturating_sub(bytes_of(stream));
    }
    if dropped < over {
        for slot in slots.values_mut().filter_map(Value::as_object_mut) {
            slot.remove(STREAMS);
        }
    }
}

/// 자리의 상태(`slots`)에서 `needed`에 든 자리의 것이거나(`read`) 아닌 출력을, 큰 것부터 `over`바이트를 넘게 비울
/// 때까지 뺀다. 상태와 오류와 회차는 그대로 둔다. 뺀 크기를 돌려준다.
fn drop_outputs(
    slots: &mut BTreeMap<String, Value>,
    needed: &BTreeSet<String>,
    read: bool,
    over: u64,
) -> u64 {
    let sized = slots.iter().filter(|(id, _)| needed.contains(*id) == read);
    let sized = sized.filter_map(|(id, slot)| Some((bytes_of(slot.get("output")?), id.clone())));
    let mut outputs: Vec<(u64, String)> = sized.collect();
    outputs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut dropped = 0;
    for (bytes, id) in outputs {
        if dropped >= over {
            break;
        }
        if let Some(slot) = slots.get_mut(&id).and_then(Value::as_object_mut) {
            slot.remove("output");
            dropped += bytes;
        }
    }
    dropped
}

/// 자리 id마다의 상태를 직렬화한 크기가 `limit` 안에 들도록 줄인다. [`STREAMS`]를 먼저 비우고 출력을 뺀다. `needed`에 없는 자리의 큰 것부터, 그다음
/// `needed`에 든 자리의 큰 것부터다. 다 빼도 넘으면 거짓이다.
pub fn shrink_slots(
    slots: &mut BTreeMap<String, Value>,
    needed: &BTreeSet<String>,
    limit: u64,
) -> bool {
    let over = bytes_of(slots).saturating_sub(limit);
    if over > 0 {
        drop_streams(slots, over);
    }
    for read in [false, true] {
        let over = bytes_of(slots).saturating_sub(limit);
        drop_outputs(slots, needed, read, over);
    }
    bytes_of(slots) <= limit
}

/// 자리 id마다의 값을, 직렬화한 크기가 `limit` 안에 드는 부분들로 이름 순서대로 나눈다. 출력은 빼지 않는다. 값
/// 하나만으로 `limit`를 넘으면 보낼 방법이 없으므로 그 값의 출력만 뺀다([`shrink_slots`]).
pub fn split_slots(slots: BTreeMap<String, Value>, limit: u64) -> Vec<BTreeMap<String, Value>> {
    let mut parts: Vec<BTreeMap<String, Value>> = Vec::new();
    let mut size = 0;
    for (id, slot) in slots {
        let mut one = BTreeMap::from([(id, slot)]);
        shrink_slots(&mut one, &BTreeSet::new(), limit);
        let bytes = bytes_of(&one);
        match parts.last_mut() {
            // 합치면 중괄호 한 쌍이 쉼표 하나로 바뀐다.
            Some(part) if size + bytes - 1 <= limit => {
                part.extend(one);
                size += bytes - 1;
            }
            _ => {
                parts.push(one);
                size = bytes;
            }
        }
    }
    parts
}

impl Report {
    /// 취소로 끝났는가. 자리의 상태가 실려 있으면 취소된 자리가 있는지로 안다. job은 실패한 자리가 함께 있으면
    /// `failed`이고, 밖의 실패로 건너뛴 자리만 있어도 `cancelled`라 그것으로는 알 수 없다. 자리 하나만 따로
    /// 취소하고 나머지가 스스로 끝난 것도 참이다. 멈춘 것과 여기서 구별되지 않는다.
    pub fn was_cancelled(&self) -> bool {
        let seen = if self.slots.is_empty() {
            &self.jobs
        } else {
            &self.slots
        };
        self.ended && seen.values().any(|one| one["state"] == "cancelled")
    }

    /// 직렬화한 크기가 `limit` 안에 들도록 줄인다. [`STREAMS`]를 가장 먼저 비우고, 그래도 넘으면 큰 출력부터 `null`로 비우고, 그 job의 `output_missing`에
    /// `{name, reason: "too_large", bytes}`를 남긴다. 크기가 같으면 job과 출력의 이름 순서다. 출력을 다
    /// 비워도 넘으면 `jobs`와 `slots`를 통째로 비우고 원래 크기를 [`Report::too_large`]에 적는다.
    ///
    /// `needed`는 맡긴 쪽이 출력을 읽는 자리다. [`Report::slots`]의 출력은 여기에 없는 자리의 것을 job의 출력보다
    /// 먼저, 여기에 든 자리의 것을 맨 나중에 뺀다. 뺀 출력은 성공한 자리에 `output`이 없는 것으로 안다.
    pub fn shrink(&mut self, limit: u64, needed: &BTreeSet<String>) {
        let whole = bytes_of(self);
        if whole <= limit {
            return;
        }
        drop_streams(&mut self.slots, whole - limit);
        let over = bytes_of(self).saturating_sub(limit);
        drop_outputs(&mut self.slots, needed, false, over);
        let mut size = bytes_of(self);
        let mut outputs: Vec<(u64, String, String)> = Vec::new();
        for (job, doc) in &self.jobs {
            for (name, value) in doc["outputs"].as_object().into_iter().flatten() {
                if !value.is_null() {
                    outputs.push((bytes_of(value), job.clone(), name.clone()));
                }
            }
        }
        outputs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| (&a.1, &a.2).cmp(&(&b.1, &b.2))));
        for (bytes, job, name) in outputs {
            if size <= limit {
                break;
            }
            let Some(doc) = self.jobs.get_mut(&job) else {
                continue;
            };
            doc["outputs"][&name] = Value::Null;
            let missing = json!({ "name": name, "reason": "too_large", "bytes": bytes });
            // 출력이 아주 많을 수 있어 문서 전체를 다시 재지 않고 바뀐 만큼만 셈한다.
            let mut added = bytes_of(&Value::Null) + bytes_of(&missing);
            if let Some(list) = doc.get_mut("output_missing").and_then(Value::as_array_mut) {
                added += u64::from(!list.is_empty());
                list.push(missing);
            } else {
                let before = bytes_of(doc);
                doc["output_missing"] = json!([]);
                added += bytes_of(doc).saturating_sub(before);
                doc["output_missing"] = json!([missing]);
            }
            size = size.saturating_sub(bytes).saturating_add(added);
        }
        drop_outputs(&mut self.slots, needed, true, size.saturating_sub(limit));
        if bytes_of(self) > limit {
            self.jobs.clear();
            self.slots.clear();
            self.too_large = Some(whole);
        }
    }
}

/// 마스터가 기다리는 workflow 하나.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    /// 맡은 기기 ID. 이 기기가 만든 항목만 듣는다.
    pub device_id: String,
    /// 마지막으로 반영한 항목의 순번. 길이 바뀌어 앞의 항목이 늦게 오면 듣지 않는다.
    #[serde(default)]
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Report>,
    /// 맡은 노드가 이 workflow를 멈췄다고 알렸다. 결과는 오지 않으며 새로 맡긴다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// 이 회차를 멈추고 새로 맡긴다. 멈췄다는 확인을 기다린다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopCause>,
}

impl Expected {
    pub fn of(device_id: &str) -> Self {
        Self {
            device_id: device_id.to_string(),
            seq: 0,
            last: None,
            stopped: false,
            stop: None,
        }
    }

    /// 끝났다는 것을 들었는가.
    pub fn ended(&self) -> bool {
        self.last.as_ref().is_some_and(|last| last.ended)
    }

    /// `origin`이 만든 순번 `seq`의 항목을 반영한다. 반영했으면 참이다. 끝난 뒤에는 바뀌지 않는다. 멈춰야 하는
    /// 회차가 취소로 끝난 것은 결과가 아니다. 프로세스까지 정리됐는지는 기다리는 쪽이 따로 확인한다.
    pub fn hear(&mut self, origin: &str, seq: u64, report: Report) -> bool {
        if origin != self.device_id || seq <= self.seq || self.ended() {
            return false;
        }
        self.seq = seq;
        if self.stop.is_some() && report.was_cancelled() {
            return true;
        }
        self.last = Some(report);
        true
    }

    /// `origin`이 순번 `seq`의 항목으로 이 workflow를 멈췄다고 알렸다. 듣는 조건은 [`Self::hear`]와 같다.
    pub fn stopped(&mut self, origin: &str, seq: u64) -> bool {
        if origin != self.device_id || seq <= self.seq || self.ended() {
            return false;
        }
        self.seq = seq;
        self.stopped = true;
        true
    }
}

/// 기다리는 workflow의 지금 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// 끝나지 않았다. 마지막으로 올라온 상태가 있으면 함께 준다.
    Open(Option<Report>),
    /// 끝났다. [`WorkflowResults::done`]을 부를 때까지 남는다.
    Ended(Report),
    /// 맡은 노드가 멈췄고 그 프로세스와 쥔 자원의 정리까지 확인했다. 결과는 오지 않는다. 새 키로 새로 맡긴다.
    /// [`WorkflowResults::done`]을 부를 때까지 남는다.
    Stopped,
    /// 이 회차는 멈추고 새로 맡긴다. 멈췄다는 확인을 기다린다. 맡은 노드에 닿으면 멈추라고 알리고, 정리까지 끝난
    /// 것을 확인했으면 [`WorkflowResults::confirm_stop`]을 부른다. `give_up`이면 닿을 길이 없어 확인을 더
    /// 기다리지 않는다. 확인 없이 새 키로 맡기고 [`WorkflowResults::done`]을 부른다.
    Stopping { give_up: bool },
    /// 기다리는 키가 아니다. `expect`를 부르지 않았거나 `done`을 불렀다.
    NotExpected,
}

/// 맡은 노드가 workflow의 상태를 위로 올리는 자리. 부르는 순서는 이 모듈의 설명에 있다.
///
/// `report`와 `forget`은 디스크에 쓴다. 화면을 그리거나 명령을 처리하는 스레드에서 부르지 않는다.
pub trait WorkflowReports: Send + Sync {
    /// 네트워크로 맡았고 아직 끝났다고 알리지 않은 workflow와, 손으로 로컬 실행으로 바꿔 끝나지 않은 workflow의 키. 제출이 아직 처리되는 중인 것은 뺀다.
    /// 기다리지 않는다.
    fn entrusted(&self) -> Result<Vec<String>, String>;

    /// 상태 하나를 올린다. 디스크에 저장한 뒤에 참으로 돌아온다. 로컬 실행으로 바꾼 것이면 끝난 것만 적고 올리지 않는다. 네트워크로 맡은 키가 아니거나 이미 끝났다고
    /// 알린 키면 거짓이고 아무것도 담지 않는다. 한 번에 보낼 수 없는 크기면 큰 출력부터 비우고, 그래도 넘으면
    /// `jobs` 없이 상태와 원래 크기([`Report::too_large`])만 올린다. 오류면 담기지 않았으니 다시 부른다.
    ///
    /// `needed`는 맡긴 쪽이 출력을 읽는 자리다([`Report::shrink`]).
    fn report(&self, report: Report, needed: &BTreeSet<String>) -> Result<bool, String>;

    /// 시작한 뒤의 확인에서 실행이 없다고 읽은 키를 잊는다. 마스터에 알리지 않는다. 이 프로그램이 시작한 뒤
    /// 같은 키의 제출을 받았으면 읽은 뒤에 실행이 생겼을 수 있으므로 잊지 않고 거짓이다.
    fn forget(&self, key: &str) -> Result<bool, String>;

    /// 접수하지 않은 제출의 키를 지운다. 마스터에 알리지 않는다. 그 키의 명령이 실행된 적이 없고 앞으로도 실행되지
    /// 않을 때만 부른다. 제출한 쪽이 답을 기다리지 않고 떠났거나, 접수를 정하는 중에 꺼진 경우다. 언제든 부를 수
    /// 있다. `run_id`는 접수되지 않은 실행이다. 로컬 실행으로 바꾼 제출이면 등록은 남기고 그 실행만 없던 것으로 한다.
    fn not_taken(&self, key: &str, run_id: &str) -> Result<(), String>;

    /// 시작한 뒤의 확인을 마쳤다. 이 뒤로 [`Self::forget`]은 아무것도 잊지 않는다. 기다리지 않는다.
    fn checked(&self);
}

/// 마스터가 맡긴 workflow의 결과를 받는 자리. 부르는 순서는 이 모듈의 설명에 있다.
///
/// `expect`와 `done`은 디스크에 쓰고 `wait`는 기다린다. 화면을 그리거나 명령을 처리하는 스레드에서 부르지
/// 않는다. 맡은 노드가 꺼졌거나 실행을 잃었는지는 여기서 알 수 없다. 그것은
/// [`crate::WorkflowNodes::find`]와 [`crate::WorkflowNodes::read`]로 본다.
pub trait WorkflowResults: Send + Sync {
    /// `node`가 돌리는 `key`의 항목을 기다린다. 제출하기 전에 부른다. 같은 머신으로 다시 부르면 이미 온 것을
    /// 그대로 두고, 다른 머신으로 부르면 앞 머신의 것을 버리고 새로 기다린다.
    fn expect(&self, node: &str, key: &str) -> Result<(), String>;

    /// 지금까지 온 것. 기다리지 않는다.
    fn progress(&self, key: &str) -> Result<Progress, String>;

    /// 끝나거나 멈춘 것을 확인할 때까지, 길어도 `timeout`까지 기다린다. 시한이 지나면 그때까지 온 것이다. 기다리는 키가 아니면 바로
    /// 돌아온다.
    fn wait(&self, key: &str, timeout: Duration) -> Result<Progress, String>;

    /// `node`가 `key`로 만든 항목이 이 마스터까지 올라오는 길의 어느 노드에 남아 있는가. `node`부터 위로 한
    /// 칸씩 묻고 마지막에 이 노드가 받은 것을 본다. 끝난 결과를 이미 받았어도 참이다. 항목은 위에서 저장한 뒤에야 아래에서 지워지므로 이
    /// 순서로 물으면 옮겨 가는 항목을 놓치지 않는다. 한 노드라도 답하지 않으면 오류이고, 그때는 없다고 보지
    /// 않는다. 요청을 보내고 답을 기다린다.
    fn on_the_way(&self, node: &str, key: &str) -> Result<bool, Failure>;

    /// 결과를 다 썼거나 더 기다리지 않는다. 그 키를 지우고, 뒤에 온 그 키의 항목은 버린다. 멈춤 확인을 기다리던
    /// 것이면 [`Self::stops_left`]에 남는다.
    fn done(&self, key: &str) -> Result<(), String>;

    /// `node`에서 `key`의 workflow가 멈췄고 정리까지 끝난 것을 확인했다. 그 노드에 실행이 없어 더 알릴 것이 없을
    /// 때도 부른다. 디스크에 쓴다.
    fn confirm_stop(&self, node: &str, key: &str) -> Result<(), String>;

    /// 기다리는 `key`의 회차를 멈추고 새로 시작해야 한다. 끝났거나 이미 멈추는 중이면 그대로 둔다. 디스크에 쓴다.
    fn must_stop(&self, key: &str, cause: StopCause) -> Result<(), String>;

    /// 이 마스터가 `node`를 해제하려 하고 아직 해제를 보내 보지 않았는가. 참인 동안에는 취소를 보내지 않는다. 해제를 받은 노드가 맡은 것을
    /// 스스로 멈추고 멈춤 확인을 보낸다. 취소가 먼저 닿아 끝난 실행의 멈춤 확인은 오지 않는다. 기다리지 않는다.
    fn is_leaving(&self, node: &str) -> bool;

    /// 기다리는 `key`의 회차를 멈추는 까닭. 멈춘 뒤에도 [`Self::done`]을 부를 때까지 남는다. 기다리지 않는다.
    fn stop_cause(&self, key: &str) -> Result<Option<StopCause>, String>;

    /// 멈춤 확인을 받지 못한 채 새 회차를 연 workflow의 맡은 기기 ID와 키. 확인할 때까지 멈추라고 되풀이해
    /// 알린다. 기다리지 않는다.
    fn stops_left(&self) -> Result<Vec<(String, String)>, String>;
}

#[cfg(test)]
#[path = "results_tests.rs"]
mod tests;
