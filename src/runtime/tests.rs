//! 구조 저널 runtime 시험. 모든 시험은 임시 디렉터리의 실제 journal을 쓴다.

mod common;

mod executor;
mod partial_load;
#[cfg(feature = "gui")]
mod presentation_bytes;
mod replay;
mod shadow_digest;
