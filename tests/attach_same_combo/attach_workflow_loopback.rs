//! 실행한 서버에 loopback attach를 연결해 workflow 조회의 답이 다른 프레임 없이도 오는지 확인한다.
//! 클라이언트 GUI의 workflow 화면은 검사하지 않는다(docs/dev-guide/attach-behavior.md).

// 이유: 시험의 정리용 결과 무시는 제품 코드의 오류 처리 목록과 구분한다.
#![allow(clippy::let_underscore_must_use)]

use crate::{attach_common, common};

use attach_common::{
    AttachStream, open_workspace_attach, wait_for_control_event, write_control_frame,
};
use serde_json::json;

const CLIENT_INSTANCE: &str = "0123456789abcdef0123456789abcdef";

/// graph-hop hello를 주고받고 서버의 인스턴스 ID를 돌려준다.
fn exchange_hello(stream: &mut AttachStream) -> String {
    write_control_frame(
        stream,
        &json!({
            "event": "graph_hop_hello",
            "instance": CLIENT_INSTANCE,
            "version": tasty_ipc::graph_hop::VERSION,
        }),
    );
    let hello = wait_for_control_event(stream, "graph_hop_hello");
    hello["instance"]
        .as_str()
        .expect("server instance")
        .to_owned()
}

/// 서버는 기록과 task 정의 파일을 메인 루프 밖에서 읽는다. 다 읽으면 스스로 답해야 하며, client가 보낼
/// 다음 프레임을 기다리면 안 된다. 요청마다 답을 받은 뒤에만 다음 요청을 보낸다.
#[test]
fn a_workflow_read_is_answered_without_another_frame_from_the_client() {
    let server = common::shared();
    let ws = server.create_workspace("workflow-read");
    let mut stream = open_workspace_attach(server.port(), ws.id);
    let instance = exchange_hello(&mut stream);
    for request_id in 1..=5 {
        write_control_frame(
            &mut stream,
            &json!({
                "event": "graph_workflow_request",
                "request_id": request_id,
                "instance": instance,
                "workspace": ws.id,
            }),
        );
        let answer = wait_for_control_event(&mut stream, "graph_workflow_result");
        assert_eq!(answer["request_id"], request_id);
        assert_eq!(
            answer["result"]["Ok"]["workspace"], ws.id,
            "the host was not read: {answer}"
        );
    }
}
