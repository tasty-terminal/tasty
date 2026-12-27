//! 실행한 서버에 loopback으로 attach해 확인하는 시험을 한 바이너리로 묶는다. 파일 하나가 모듈 하나다.
//! 데몬이 헤드리스여도 되고(`DaemonKind::HeadlessOk`) 번들 플러그인이 실린 공유 인스턴스를 함께 쓰는 시험만 둔다.
//! 시험과 같은 빌드 조합의 데몬이 필요한 시험은 `attach_same_combo` 묶음에 둔다(docs/dev-guide/e2e-tests.md).

#[path = "../attach_common/mod.rs"]
mod attach_common;
#[path = "../common/mod.rs"]
mod common;

mod attach_attention_loopback;
mod attach_convert_cwd_loopback;
mod attach_git_query_loopback;
mod attach_html_transfer_loopback;
mod attach_list_dir_loopback;
mod attach_local_creation_tap;
mod attach_markdown_content_loopback;
mod attach_peer_reconnect;
mod attach_silent_disconnect;
mod remote_path_peer;
