//! workflow 엔진 — 정의를 읽고 검증하고, 자리를 언제 열지 판정하고, task 실행을 한 번만 요청한다.
//!
//! workflow 는 자리(slot)를 이은 것이다. 자리는 task 하나를 id 로 가리키거나 다른 workflow 를 부른다.
//! task 의 내용과 실행 기록은 이 crate 밖에 있고 [`TaskRuns`] 로만 만난다. 실행 기록은 [`RunStore`] 에
//! 쓴다. 저장소·시계·난수·프로세스를 직접 다루지 않는다.
//!
//! - [`extract`]: 정의에 직접 적은 task 를 저장하고 id 참조로 바꾼다.
//! - [`plan`]: 참조만 남은 정의를 task 의 지금 판으로 고정하고 검증한다.
//! - [`Engine`]: 제출, 종결 알림, 다시 맞춰 보기, 취소, 재시도, 삭제.
//!
//! - [`keep_finished`]: 다른 머신에서 끝난 실행의 기록을 실행 없이 옮겨 온다.
//!
//! 두 저장소를 한 묶음으로 쓴다고 전제하지 않는다. 요청 키를 먼저 저장하고 그 키로 요청하므로, 중간에
//! 꺼져도 같은 키로 다시 물어 실행 하나를 찾는다.

mod binding;
mod bundle;
mod call;
mod check;
mod classify;
mod condition;
mod definition;
mod element;
mod engine;
mod entrust;
mod error;
mod extract;
mod finished;
mod given;
mod graph;
mod key_index;
mod network;
mod plan;
mod ports;
mod prepare;
mod read;
mod record;
mod resolve;
mod result;
mod runners;
mod slot_types;
mod transition;

pub use binding::{BindingSource, InputBinding, InputSource, JobSource, SourceRead};
pub use bundle::{Bundle, bundles};
pub use call::{CallDef, Collect, Each, Repeat};
pub use condition::{CompareOp, Comparison, Condition, Membership};
pub use definition::{Definition, JobDef, OnFailure, ResultSource, SlotDef, StartWhen, WorkDef};
pub use engine::{Cancel, Engine, Report, SlotError, StartOptions, Submitted};
pub use entrust::{BundlePlan, Planned};
pub use error::{DefinitionError, Error, Failure, Refusal, Result};
pub use extract::{extract, single, standalone};
pub use finished::{FinishedRun, KeepOptions, RanOn, keep_finished, received_since};
pub use given::{Given, Outcome};
pub use key_index::index_request_keys;
pub use network::Shared;
pub use plan::{Call, Job, Plan, Slot, Template, Work, check_answerer, plan};
pub use ports::{
    BundleRequest, BundleTask, ElementFrom, Host, PinnedTask, Place, Refused, RunRequest, RunStore,
    SaveError, TaskContract, TaskRunReport, TaskRunState, TaskRuns, Unavailable, Write,
};
pub use prepare::Prepared;
pub use read::{
    KeyMatches, OpenRuns, Records, find_by_request_key, load_all, open_runs, runs_using_task,
    slot_of,
};
pub use record::{
    AnswerSession, Answering, Blocking, BundleRecord, BundleState, CancelCause, Child, HeldBy,
    JobRecord, JobState, NotStarted, Parent, Produced, RunRecord, RunState, RunView, SkipReason,
    SlotRecord, SlotReport, SlotState,
};
pub use resolve::SlotInput;
pub use runners::Runners;
pub use transition::{NoMatch, RouteDecision, TransitionCase, TransitionMode, Transitions};

#[cfg(test)]
mod tests;
