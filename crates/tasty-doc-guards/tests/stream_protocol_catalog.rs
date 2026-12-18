//! 한 줄에 선언하는 capability와 snake_case event의 문서 누락을 찾는다.
//! 필드 호환성이나 송신 순서는 별도의 직렬화·loopback 시험에서 확인한다.
use std::collections::BTreeSet;
use std::fs;
use tasty_doc_guards::local_path::LocalPathExt as _;

#[test]
fn stream_catalog_lists_control_events_and_capabilities() {
    let root = tasty_doc_guards::repo_root();
    let doc = fs::read_to_string(root.join_local("docs/dev-guide/stream-protocol.md")).unwrap();
    let listed: BTreeSet<_> = doc
        .lines()
        .filter_map(|l| l.strip_prefix("- `")?.strip_suffix('`'))
        .collect();
    let mut expected = BTreeSet::new();
    for (file, name) in [
        ("lib.rs", "StreamControl"),
        ("request.rs", "AttachRequest"),
        ("reply.rs", "AttachReply"),
    ] {
        let source = fs::read_to_string(
            root.join_local("crates/tasty-attach-protocol/src")
                .join_local(file),
        )
        .unwrap();
        let body = source
            .split_once(&format!("pub enum {name} {{"))
            .unwrap()
            .1
            .split_once("\n}")
            .unwrap()
            .0;
        for line in body.lines().filter_map(|l| l.strip_prefix("    ")) {
            if !line.starts_with(char::is_uppercase) {
                continue;
            }
            let variant = line.split([' ', '{', ',', '(']).next().unwrap();
            let mut event = String::new();
            for c in variant.chars() {
                if c.is_uppercase() && !event.is_empty() {
                    event.push('_');
                }
                event.push(c.to_ascii_lowercase());
            }
            expected.insert(event);
        }
        for line in source
            .lines()
            .filter(|l| l.starts_with("pub const ") && l.contains("_CAPABILITY:"))
        {
            expected.insert(line.split('"').nth(1).unwrap().to_string());
        }
    }
    assert!(expected.len() >= 56);
    assert_eq!(listed, expected.iter().map(String::as_str).collect());
}

#[test]
fn endpoints_use_the_shared_stream_control_decoder() {
    let root = tasty_doc_guards::repo_root();
    for (path, call) in [
        (
            "src/app/attach_client/wire.rs",
            "stream::decode_control(payload)",
        ),
        (
            "crates/tasty-attach-host/src/stream_hub.rs",
            "stream::decode_control(&frame.payload)",
        ),
        (
            "crates/tasty-cli/src/local/attach.rs",
            "classify(payload, |_| false)",
        ),
        (
            "crates/tasty-attach-client/src/control.rs",
            "tasty_attach_protocol::decode_control(payload)",
        ),
    ] {
        let raw = fs::read_to_string(root.join_local(path)).unwrap();
        assert!(
            tasty_doc_guards::source_text::mask_non_code(&raw).contains(call),
            "{path} must use {call}"
        );
    }
}
