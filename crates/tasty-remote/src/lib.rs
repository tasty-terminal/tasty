#![forbid(unsafe_code)]

//! CLI·GUI·로컬 IPC가 공유하는 원격 workspace 조회와 생성.
//! 인증된 요청 채널을 사용하며 로컬 화면 상태는 변경하지 않는다.

//! # 공개 계약
//!
//! 아래 항목은 호스트·CLI가 공유한다. doc(hidden) 항목은 CLI 구현 내부용이다.
//!
//! | 항목 | 소비자 |
//! |------|--------|
//! | [`browse::RemoteWorkspace`] · [`browse::browse`] · [`browse::list_on`] | 본체 · CLI |
//! | [`browse::resolve_connection_spec`] · [`browse::resolve_endpoint`] | 본체 · CLI |
//! | [`browse::parse_loopback_port`] | 직접 포트와 SSH 경로를 구분하는 연결 처리기 |
//! | [`create::create_on`] ([`create::CreatedRemoteWorkspace`] 는 그 반환형) | 본체 · CLI |
//! | [`create::send_create`] | 이 크레이트의 `browser`. 이미 연 채널로 만들고 원본 응답을 쓴다 |
//! | [`create::CREATE_LINK_TIMEOUT`] · [`create::CREATE_REASK_TIMEOUT`] | 본체(만들기용 채널을 여는 곳) · 본체의 시험 |
//! | [`browse::probe_method`] | 상황별 오류 안내를 만드는 호스트 호출자 |
//! | [`browse::PROBE_TIMEOUT`] | 소비자가 진행 표시·문구를 같은 값에 맞추도록 노출(`docs/dev-guide/attach-behavior.md#ssh-터널-원격-client-공통`) |

pub mod browse;
pub mod create;
pub mod ssh;

#[cfg(test)]
#[path = "tests/attempt_retired_tests.rs"]
mod attempt_retired_tests;
/// 시험 전용: 연결 단계 사이에 시험이 끼어드는 자리. App 의 bulk 연결 시험도 쓴다.
#[cfg(any(test, feature = "test-support"))]
pub mod attempt_seam;
pub mod browser;
pub mod client_session;
/// Persistent connection/session ownership shared by host adapters without App/View dependencies.
pub mod connection;
#[cfg(test)]
#[path = "tests/descriptor_resize_tests.rs"]
mod descriptor_resize_tests;
pub mod html_body;
pub mod html_document;
pub mod html_http_body;
pub mod html_http_bridge;
pub mod html_http_client;
pub mod html_http_native;
pub mod html_http_session;
pub mod html_mirror;
pub mod html_source;
pub mod outbound;
mod paste_receipt;
pub mod pending_connection;
pub mod profile_detection;
/// 연결한 원격 Tasty의 경로 문법 판정.
pub mod remote_path_syntax;
pub mod transport;

use tasty_attach_client::input_receipts;
pub use tasty_attach_client::{
    agent_child, control, driver, file_download, markdown_requests, mirror, pending_request,
    reconnect, refusal, resize_sync, terminal_read, transport_end,
};
