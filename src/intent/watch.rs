//! GUI debug 빌드의 Intent 처리 로그.
//! TASTY_LOG=tasty::intent::watch=debug로 켠다. RUST_LOG는 읽지 않는다.
//! 설정: docs/dev-guide/crash-diagnostics.md.

use super::DispatchedIntent;

pub fn observe(intent: &DispatchedIntent) {
    tracing::debug!(
        target: "tasty::intent::watch",
        body = ?intent.body,
        origin = ?intent.origin,
        trace_id = ?intent.trace_id,
        "dispatching intent",
    );
}

#[cfg(test)]
mod tests {
    use crate::app::command::{DomainIntent, SendPayload};
    use crate::app::settings::settings_change::test_support::capture_logs;

    /// 터미널에 친 문자는 비밀번호일 수 있다. 로그에는 종류와 대상과 길이만 남는다.
    #[test]
    fn typed_input_is_logged_by_kind_target_and_length_only() {
        let typed = "hunter2-비밀";
        let bytes = format!("{:?}", typed.as_bytes());
        let payloads = [
            ("Text", SendPayload::Text(typed.into())),
            ("Bytes", SendPayload::Bytes(typed.as_bytes().to_vec())),
            (
                "Bound",
                SendPayload::Bound {
                    generation: tasty_terminal::Terminal::new_detached(80, 24)
                        .resource_generation(),
                    bytes: typed.as_bytes().to_vec(),
                },
            ),
        ];
        for (kind, payload) in payloads {
            let intent = DomainIntent::SendToSurface {
                surface_id: 4217,
                payload,
            }
            .from_system();
            let log = capture_logs(|| super::observe(&intent));
            assert!(log.contains("dispatching intent"), "{kind}: {log}");
            assert!(
                !log.contains("hunter2") && !log.contains(bytes.trim_matches(['[', ']'])),
                "{kind}: the typed input is in the log: {log}"
            );
            for kept in ["SendToSurface", "4217", kind, &typed.len().to_string()] {
                assert!(log.contains(kept), "{kind}: {kept} is missing: {log}");
            }
        }
    }
}
