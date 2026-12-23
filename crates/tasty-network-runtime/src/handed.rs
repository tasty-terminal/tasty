//! 마스터에 넘긴 제출의 뒷일: 상태와 결과를 묻기, 로컬 실행으로 바꾸기, 끝난 로컬 실행의 기록 넣기. 규칙은
//! `tasty_network_nodes::handed`에 있고 여기서는 파일과 스레드를 다룬다.
//!
//! 질의의 답은 1 MiB에 가까울 수 있어 항목마다 `answers/<순번>.json`에 따로 둔다. 목록 파일에는 요약만 남는다.
//! 마스터 쪽의 처리([`NetworkNodes::take_query`], [`NetworkNodes::take_local_record`])는 넘어온 제출과 같은
//! 스레드가 받은 순서대로 한다. 그래서 제출 뒤에 온 질의는 그 제출을 처리해 본 다음에 답한다.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tasty_network_nodes::handed::{
    Answer, HandedItem, Heard, LocalRunRecord, NotLocal, NotRecorded, Query, RunRecords,
};
use tasty_network_nodes::submit::Verdict;
use tasty_network_nodes::upward::{Carried, Item, Outbox};
use tasty_network_nodes::{Membership, Report};
use tasty_settings::NetworkRole;
use tasty_utils::local_path::LocalPathExt as _;

use crate::poll::PULL_TIMEOUT;
use crate::results::text;
use crate::service::lock;
use crate::stops::SILENT_AFTER;
use crate::store::{ANSWERS_DIR, now_ms, read_json, remove_json, save_kept};
use crate::view::lock_io;
use crate::{NetworkNodes, Refusal};

/// 실행을 만들지 못한 로컬 실행을 다시 해 보는 간격.
const START_AGAIN: Duration = Duration::from_secs(1);
/// 끝난 것을 안 제출을 남겨 두는 시간. 끝난 실행의 기록을 남기는 기간과 같다.
const KEEP_CLOSED_MS: u64 = 7 * 24 * 60 * 60 * 1000;

fn no_such_item() -> Refusal {
    Refusal::new(
        "no_such_item",
        "this Tasty handed over no submission with that number; see `tasty tool network handed-over`",
    )
}

impl NetworkNodes {
    /// 이 프로그램의 실행 기록에 닿는 자리. 프로그램이 시작할 때 한 번 준다.
    pub fn set_run_records(&self, records: Arc<dyn RunRecords>) {
        self.inner.records.get_or_init(|| records);
    }

    fn records(&self) -> Result<&dyn RunRecords, String> {
        let records = self.inner.records.get().map(AsRef::as_ref);
        records.ok_or_else(|| "this Tasty is still starting".to_string())
    }

    fn answer_file(&self, seq: u64) -> Result<std::path::PathBuf, Refusal> {
        let dir = self.dir()?.join_local(ANSWERS_DIR);
        Ok(dir.join_local(format!("{seq}.json")))
    }

    /// 제출 항목 `seq`를 이 머신의 로컬 실행으로 바꾸고 실행을 만든다. `origin`은 항목을 만든 노드이고 없으면 이
    /// 노드다. 지금 만들 수 없으면 뒤에서 다시 하고 `run_id` 없이 답한다. 이미 바꾼 것이면 지금 모습을 답한다. 실행을
    /// 만드는 답을 기다리므로 주 스레드에서 부르지 않는다.
    pub fn run_here(&self, origin: Option<&str>, seq: u64) -> Result<Value, Refusal> {
        self.takes_work()?;
        let me = self.device_id()?;
        let now = now_ms();
        let taken = self.with_outbox(|outbox| {
            let taken = outbox.take_local(&me, origin.unwrap_or(&me), seq, now);
            let changed = taken.is_ok();
            (taken, changed)
        })?;
        let key = taken.map_err(|why| match why {
            NotLocal::NoSuchItem => no_such_item(),
            NotLocal::FromBelow => Refusal::new(
                "not_from_here",
                "another node submitted that item; only the machine it was submitted on can run it by hand",
            ),
            NotLocal::AlreadySent => Refusal::new(
                "already_sent",
                "that submission, or an earlier one with the same request key, was already sent to the node above, so it can only run on the network",
            ),
        })?;
        if self.start_here(&key).is_err() {
            self.start_local_runs_later();
        }
        let outbox = self.with_outbox(|outbox| (outbox.clone(), false))?;
        if let Some(why) = outbox.local_run(&key).and_then(|run| run.refused.as_ref()) {
            return Err(Refusal::new(
                "local_run_refused",
                format!(
                    "this machine does not run the workflow: {why}. It no longer goes to a network; run the same command again to retry"
                ),
            ));
        }
        self.handed_view(&outbox, seq, None)
    }

    /// 등록한 로컬 실행의 실행을 만든다. 오류면 지금은 만들지 못했으니 다시 부른다.
    fn start_here(&self, key: &str) -> Result<(), String> {
        let _one = lock_io(&self.inner.local_starts);
        let submission = self
            .with_outbox(|outbox| {
                let found = outbox.to_start_here().find(|one| one.key == key).cloned();
                (found, false)
            })
            .map_err(text)?;
        let Some(submission) = submission else {
            return Ok(());
        };
        // 재시작 뒤에 남지 않는 저장소로 떴으면 실행을 잃는다.
        self.takes_work().map_err(text)?;
        let verdict = self.records()?.start(&submission)?;
        self.with_outbox(|outbox| {
            let Some(run) = outbox.local_run_mut(key) else {
                return ((), false);
            };
            match verdict {
                Verdict::RunId(run_id) => run.run_id = Some(run_id),
                Verdict::Refused(why) => run.refused = Some(why),
            }
            ((), true)
        })
        .map_err(text)
    }

    /// 실행을 아직 만들지 못한 로컬 실행이 있으면 만들어질 때까지 되풀이하는 스레드를 띄운다. 기다리지 않는다.
    pub(crate) fn start_local_runs_later(&self) {
        let mut running = lock(&self.inner.local_starter);
        if *running || self.local_runs_to_start().is_empty() {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("network-local-runs".into())
            .spawn(move || {
                let mut told = None;
                while let Some(service) = crate::poll::alive(&inner) {
                    for key in service.local_runs_to_start() {
                        if let Err(why) = service.start_here(&key)
                            && told.as_ref() != Some(&why)
                        {
                            tracing::warn!(%key, %why, "a local run is not started yet; it is tried again");
                            told = Some(why);
                        }
                    }
                    {
                        // 끝내기로 정하는 것과 새 등록이 엇갈리지 않게 잠금 안에서 한 번 더 본다.
                        let mut running = lock(&service.inner.local_starter);
                        if service.local_runs_to_start().is_empty() {
                            *running = false;
                            return;
                        }
                    }
                    drop(service);
                    tasty_utils::time::sleep(START_AGAIN);
                }
            });
        match spawned {
            Ok(_) => *running = true,
            Err(error) => {
                tracing::warn!(%error, "the thread that starts the local runs did not start")
            }
        }
    }

    fn local_runs_to_start(&self) -> Vec<String> {
        let outbox = self.seen(|view| view.outbox.clone()).unwrap_or_default();
        outbox.to_start_here().map(|one| one.key.clone()).collect()
    }

    /// 이 노드가 넘긴 제출 전부. 메모리의 사본에서 답하고 아무것도 묻지 않는다.
    pub fn handed_over(&self) -> Result<Value, Refusal> {
        let outbox = self.seen(|view| view.outbox.clone())?;
        let items = outbox.handed.keys();
        let items: Result<Vec<Value>, Refusal> = items
            .map(|seq| self.handed_view(&outbox, *seq, None))
            .collect();
        Ok(json!({ "items": items? }))
    }

    /// 넘긴 제출 하나와 마지막으로 받은 답 전체. 마스터가 아직 끝났다고 하지 않았으면 질의를 목록에 담는다. 파일을 읽고
    /// 쓰므로 주 스레드에서 부르지 않는다.
    pub fn ask_handed_over(&self, seq: u64) -> Result<Value, Refusal> {
        let me = self.device_id()?;
        let own = self.read_membership()?;
        let now = now_ms();
        let outbox = self.with_outbox(|outbox| {
            let open = outbox.handed.get(&seq).is_some_and(|one| {
                one.local.is_none()
                    && !one.heard.as_ref().is_some_and(|heard| heard.ended)
                    // 질의는 그 제출을 가져간 마스터에게만 간다.
                    && own.as_ref().is_some_and(|own| one.master.as_ref() == Some(&own.master))
            });
            let late = own.as_ref().map_or(0, |own| self.late_ms(own));
            let asked = open && outbox.ask(&me, seq, now, late);
            (outbox.clone(), asked)
        })?;
        let path = self.answer_file(seq)?;
        let answer: Option<Value> = match outbox.handed.get(&seq) {
            Some(one) if one.heard.is_some() => read_json(&path).map_err(|error| {
                Refusal::new("answer_unreadable", format!("{}: {error}", path.display()))
            })?,
            _ => None,
        };
        self.handed_view(&outbox, seq, answer)
    }

    /// 질의가 마스터까지 올라가고 답이 내려오는 데 대략 걸리는 시간.
    fn round_trip_ms(&self, own: &Membership) -> u64 {
        let hops = u64::from(own.depth).saturating_mul(2);
        hops.saturating_mul(self.settings().poll_interval_ms)
    }

    /// 물은 지 이만큼 지나도 답이 없으면 답이 오던 길이 끊겼다고 보고 새로 묻는다. 주기 통신 한 번은 간격에 요청의
    /// 제한 시간을 더한 만큼까지 걸릴 수 있고, 다른 노드의 간격은 이 노드보다 길 수 있어 칸마다 세 번을 센다.
    fn late_ms(&self, own: &Membership) -> u64 {
        let timeout = u64::try_from(PULL_TIMEOUT.as_millis()).unwrap_or(u64::MAX);
        let turn = self.settings().poll_interval_ms.saturating_add(timeout);
        u64::from(own.depth)
            .saturating_mul(2 * u64::from(SILENT_AFTER))
            .saturating_mul(turn)
    }

    /// 조회에 보이는 모양. `answer`가 없으면 답의 요약만 보인다.
    fn handed_view(
        &self,
        outbox: &Outbox,
        seq: u64,
        answer: Option<Value>,
    ) -> Result<Value, Refusal> {
        let me = self.seen_device_id()?;
        let one: &HandedItem = outbox.handed.get(&seq).ok_or_else(no_such_item)?;
        let listed = |item: &&Item| item.carried.origin == me && item.carried.seq == seq;
        let state = match outbox.items.iter().find(listed) {
            _ if one.local.is_some() => "local",
            Some(item) if item.sent.is_none() => "not_asked",
            Some(_) => "not_taken",
            None => "taken",
        };
        let own = self.seen(|view| view.membership.clone())?;
        let question = one.asked.last().map(|asked| {
            // 그 마스터의 네트워크에 있지 않으면 답이 올 때를 알 수 없다.
            let there = own.filter(|own| one.master.as_ref() == Some(&own.master));
            json!({
                "asked_at_ms": asked.at_ms,
                "expected_at_ms": there.map(|own| asked.at_ms + self.round_trip_ms(&own)),
            })
        });
        let answer = one.heard.as_ref().map(|heard| {
            let mut shown = answer.unwrap_or_else(|| json!({ "state": heard.state }));
            shown["received_at_ms"] = json!(heard.at_ms);
            shown
        });
        let local = one.local.as_ref().map(|run| {
            json!({
                "taken_at_ms": run.at_ms,
                "run_id": run.run_id,
                "refused": run.refused,
                "ended_at_ms": run.ended_at_ms,
                "recorded_at_ms": run.recorded_at_ms,
            })
        });
        Ok(json!({
            "origin": me,
            "seq": seq,
            "request_key": one.key,
            "name": one.name,
            "handed_over_at_ms": one.at_ms,
            "state": state,
            "master": one.master,
            "question": question,
            "answer": answer,
            "local": local,
        }))
    }

    /// 받아 둔 답을 답 파일로 옮긴다. 옮기다 꺼지면 다시 켜져 같은 답을 다시 옮긴다.
    pub(crate) fn keep_answers(&self) {
        let kept = self
            .with_outbox(|outbox| (outbox.answers_to_keep(), false))
            .and_then(|arrived| {
                for (seq, reply) in arrived {
                    let now = now_ms();
                    let answer: Option<Answer> = serde_json::from_value(reply.body.clone()).ok();
                    let heard = answer.map(|answer| Heard {
                        at_ms: now,
                        ended: answer.report.ended || answer.refused.is_some(),
                        state: answer.report.state,
                    });
                    if heard.is_some() {
                        let path = self.answer_file(seq)?;
                        save_kept(&path, &reply.body).map_err(|error| {
                            Refusal::new("answer_unsaved", format!("{}: {error}", path.display()))
                        })?;
                    }
                    self.with_outbox(|outbox| {
                        outbox.answer_kept(seq, &reply, heard);
                        ((), true)
                    })?;
                }
                Ok(())
            });
        if let Err(refusal) = kept {
            tracing::warn!(
                reason = refusal.reason,
                "{}; the answer is stored again on the next pull that carries one",
                refusal.message
            );
        }
    }

    /// 끝난 것을 안 지 오래된 제출과 그 답을 지운다.
    pub(crate) fn forget_closed(&self) {
        let forgotten = self.with_outbox(|outbox| {
            let gone = outbox.forget_closed(now_ms(), KEEP_CLOSED_MS);
            let changed = !gone.is_empty();
            (gone, changed)
        });
        for seq in forgotten.unwrap_or_default() {
            let removed = self
                .answer_file(seq)
                .map(|path| remove_json(&path).map_err(|error| error.to_string()));
            if let Ok(Err(why)) = removed {
                tracing::warn!(seq, %why, "an old answer was not removed");
            }
        }
    }

    /// 끝난 로컬 실행의 기록을 "위로 올릴 목록"에 담는다. `run`은 끝난 실행의 job 결과와 task 출력이다. 손으로 로컬
    /// 실행으로 바꾼 제출의 실행만 받는다. 이미 담은 것이면 다시 담지 않는다.
    pub fn record_local_run(&self, run_id: &str, run: Value) -> Result<Value, Refusal> {
        if self.settings().role == NetworkRole::Master {
            return Err(Refusal::new(
                "is_master",
                "this Tasty is the network master, so the run is already among its runs",
            ));
        }
        let me = self.device_id()?;
        let recorded = self.with_outbox(|outbox| {
            let recorded = outbox.record_local(&me, run_id, run, now_ms());
            let changed = recorded.is_ok();
            (recorded, changed)
        })?;
        match recorded {
            Ok(at) => Ok(json!({ "run_id": run_id, "recorded_at_ms": at })),
            Err(NotRecorded::NotALocalRun) => Err(Refusal::new(
                "not_a_local_run",
                format!(
                    "workflow run {run_id} was not started with `tool network pending run-local`; a workflow with \"local\": true stays on this machine"
                ),
            )),
            Err(NotRecorded::TooLarge { bytes }) => Err(crate::outbox::too_large(bytes)),
        }
    }

    /// 마스터가 질의에 답한다. 실행을 읽지 못했으면 그대로 두고 다음 주기에 다시 한다.
    pub(crate) fn take_query(&self, item: &Carried) {
        let answer = match serde_json::from_value::<Query>(item.body.clone()) {
            Ok(query) => match self.state_of(&query.key) {
                Ok(answer) => Some(answer),
                Err(why) => {
                    tracing::debug!(origin = %item.origin, seq = item.seq, %why, "a question from below is not answered yet");
                    return;
                }
            },
            Err(_) => None,
        };
        let kept =
            self.with_inbox(|inbox| ((), inbox.answer_query(&item.origin, item.seq, answer)));
        if let Err(refusal) = kept {
            tracing::warn!(
                reason = refusal.reason,
                "{}; the question is answered again",
                refusal.message
            );
        }
    }

    fn state_of(&self, key: &str) -> Result<Answer, String> {
        let me = self.device_id().map_err(text)?;
        let failed = |failure: tasty_network_nodes::placement::Failure| failure.to_string();
        let Some(run_id) = self.known(&me, key).map_err(failed)? else {
            return self
                .with_inbox(|inbox| (inbox.answer_without_a_run(key), false))
                .map_err(text);
        };
        let shown = self.view(&me, &run_id).map_err(failed)?;
        let run = &shown["workflow"];
        let state = run["state"].as_str().unwrap_or_default().to_string();
        let jobs = run["jobs"].as_array().into_iter().flatten();
        let jobs = jobs.filter_map(|job| {
            // 끝나지 않은 job은 결과 문서가 없으므로 상태만 싣는다.
            let doc = match &job["result"] {
                Value::Null => json!({ "state": job["state"] }),
                doc => doc.clone(),
            };
            Some((job["id"].as_str()?.to_string(), doc))
        });
        Ok(Answer {
            report: Report {
                key: key.to_string(),
                ended: state == "finished",
                state,
                jobs: jobs.collect(),
                ..Report::default()
            },
            run_id: Some(run_id),
            refused: None,
        })
    }

    /// 마스터가 올라온 로컬 실행 기록을 끝난 실행으로 저장한다.
    pub(crate) fn take_local_record(&self, item: &Carried) {
        let (origin, seq) = (item.origin.as_str(), item.seq);
        let record: LocalRunRecord = match serde_json::from_value(item.body.clone()) {
            Ok(record) => record,
            Err(error) => {
                tracing::warn!(%origin, seq, %error, "an item is not the record of a local run; it is dropped");
                let why = format!("not the record of a local run: {error}");
                self.finish_submission(item, json!({ "refused": why }));
                return;
            }
        };
        let kept = self
            .takes_work()
            .map_err(text)
            .and_then(|()| self.records()?.keep(origin, &record));
        let verdict = match kept {
            Ok(verdict) => verdict,
            Err(why) => {
                tracing::debug!(%origin, seq, %why, "the record of a local run is not stored yet; it waits");
                return;
            }
        };
        if let Verdict::Refused(why) = &verdict {
            tracing::warn!(%origin, seq, %why, "the record of a local run was refused");
        }
        #[cfg(test)]
        crate::seam::reach(self, "a record became a run");
        self.finish_submission(item, json!(record.submission.taken(verdict)));
    }
}
