use crate::ipc_source::{intercepted, protocol_consts};

#[test]
fn the_constant_resolution_is_alive() {
    let consts = protocol_consts();
    assert!(
        consts.iter().any(|(_, v)| v == "host.shared_buffer.create")
            && consts.iter().any(|(_, v)| v == "popup.show"),
        "프로토콜 상수에서 `host.shared_buffer.create` 나 `popup.show` 를 못 찾았다 — 상수 정의 자리가 \
         옮겨졌으면 `PROTOCOL_CONSTS` 를 고쳐라"
    );
    let src = "if call.method == tasty_plugin_protocol::METHOD_HOST_SHARED_BUFFER_CREATE {";
    let got = intercepted(src, &consts);
    assert!(
        got.contains("host.shared_buffer.create"),
        "상수 경로를 값으로 못 풀었다: {got:?}"
    );
}

#[test]
fn the_extractor_reads_literals_and_skips_comments() {
    let src = "\
// if call.method == \"ns.commented\" { }
if call.method == \"ns.real\" {
";
    let got = intercepted(src, &[]);
    assert!(got.contains("ns.real"), "리터럴 비교를 놓쳤다: {got:?}");
    assert!(
        !got.contains("ns.commented"),
        "주석 안의 비교를 집었다 — 마스킹이 안 걸렸다: {got:?}"
    );
}
