//! task 계약이 쓰는 값의 어휘 — 타입 스키마와 타입을 아는 값, JSON Pointer, 명시 변환.
//!
//! 저장소·실행·task 레코드를 모르는 순수 타입만 둔다. task 를 돌리는 쪽과 task 를 잇는 쪽이 함께 쓰는
//! 어휘이므로 다른 workspace crate 에 의존하지 않는다.

pub mod convert;
pub mod pointer;
pub mod pool_name;
pub mod types;
