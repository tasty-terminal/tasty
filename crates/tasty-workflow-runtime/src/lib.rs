//! workflow 엔진을 돌리는 쪽 — 엔진 스레드 하나, memory 저장소에 쓰는 실행 기록, 다른 쪽이 읽는 보기.
//!
//! 엔진은 잠금이 없고 한 번에 하나만 불러야 하므로 [`WorkflowService`] 의 스레드에서만 돈다. 부르는 쪽은
//! 명령을 넣고 바로 돌아가며, 답은 넘긴 함수로 받는다. 읽기는 엔진을 기다리지 않는다. [`read`] 의 함수를
//! memory 요청 안에서 부르면 한 시점의 기록을 본다.
//!
//! task 쪽 crate 를 모른다. task 는 [`tasty_workflow::TaskRuns`] 로만 만나고, 화면에 보일 task 실행의
//! 정보는 task 실행 id 로 따로 읽어 부르는 쪽이 합친다.

pub mod read;
mod service;
mod store;
#[cfg(test)]
mod tests;
pub mod view;
mod view_of;

pub use service::{
    Arrived, Done, KeptKeys, RunChange, RunObserver, SharedTaskRuns, Submission, WorkflowService,
};
