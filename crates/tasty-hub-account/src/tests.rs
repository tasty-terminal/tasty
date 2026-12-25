//! 가짜 키 저장소와 가짜 Hub로 재는 시험. 공개하지 않은 worker의 함수를 부르므로 크레이트 안에 둔다.

mod data_key;
mod forget;
mod hub;
mod login;
mod records;
mod secrets;
mod session;
mod settle;
mod sign_in;
mod sign_out;
mod support;

/// 시험이 쓰는 형.
mod api {
    pub(super) use crate::local::{ForgetRecords, Opened, SignOut};
    pub(super) use crate::*;
}
