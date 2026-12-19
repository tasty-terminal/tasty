//! 호스트와 plugin이 공유하는 대상 부재 프로토콜 문구.
//! 소비자가 문자열을 판별하므로 번역하지 않는다. 생성과 판별을 함께 유지한다.

/// 요청의 명시적 대상을 가진 engine이 없을 때 반환한다. 포커스된 다른 대상으로 대체하지 않는다.
/// kind는 리소스 표시 이름, method는 대상을 지정한 원래 요청 메서드다.
pub fn unowned_target_message(kind: &str, id: u64, method: &str) -> String {
    format!(
        "{}{method}'); \
         list the resource to get a live id — a named target is never resolved by focus",
        refusal_head(kind, id)
    )
}

/// 대상 부재 문구가 포함됐는지 검사한다. method는 비교하지 않는다.
/// 생성 함수가 id 뒤에 붙이는 구분자까지 찾으므로 더 긴 id의 문구는 걸리지 않는다. 앞에 붙은 문구는 상관없다.
pub fn says_no_live_target(message: &str, kind: &str, id: u64) -> bool {
    message.contains(&refusal_head(kind, id))
}

/// 같은 문구가 id 와 관계없이 이 종류의 대상이 없다고 말하는지 검사한다.
pub fn says_no_live(message: &str, kind: &str) -> bool {
    let head = format!("no live {kind} ");
    message.match_indices(&head).any(|(at, _)| {
        let rest = &message[at + head.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        rest[..digits]
            .parse()
            .is_ok_and(|id| says_no_live_target(message, kind, id))
    })
}

/// 생성과 판별이 함께 쓰는 머리 문구. id 뒤 구분자까지 담는다.
fn refusal_head(kind: &str, id: u64) -> String {
    format!("no live {kind} {id} (named by '")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_the_kind_the_id_and_the_method() {
        assert_eq!(
            unowned_target_message("surface", 424242, "agent_stream.turn_start"),
            "no live surface 424242 (named by 'agent_stream.turn_start'); list the resource \
             to get a live id — a named target is never resolved by focus"
        );
    }

    #[test]
    fn an_absence_is_recognised_for_any_id_of_its_kind_only() {
        let msg = unowned_target_message("workspace", 4, "agent.workflow_get");
        assert!(says_no_live(&msg, "workspace"));
        assert!(!says_no_live(&msg, "surface"));
        assert!(!says_no_live("no live workspace is selected", "workspace"));
    }

    /// 만드는 쪽과 알아보는 쪽이 붙어 있다 — 문구를 바꾸면 이 왕복이 먼저 깨진다.
    #[test]
    fn what_this_module_writes_this_module_can_read_back() {
        let msg = unowned_target_message("surface", 424_242, "agent_stream.unwatch");
        assert!(says_no_live_target(&msg, "surface", 424_242));
        // 양방향 — 다른 id·다른 종류는 안 걸린다.
        assert!(!says_no_live_target(&msg, "surface", 424_243));
        assert!(!says_no_live_target(&msg, "pane", 424_242));
        assert!(!says_no_live_target(
            "host call timed out",
            "surface",
            424_242
        ));
    }

    /// 판별은 id 뒤 생성기 구분자까지 본다. 더 긴 id의 거절이나 구분자 없는 문자열은 짧은 id로 읽지 않는다.
    #[test]
    fn a_longer_id_is_not_read_as_its_prefix() {
        let seventy = unowned_target_message("surface", 70, "surface.meta.get");
        assert!(!says_no_live_target(&seventy, "surface", 7));
        assert!(says_no_live_target(&seventy, "surface", 70));

        let seven = unowned_target_message("surface", 7, "surface.meta.get");
        let prefixed = format!("host call 'surface.meta.get' failed: {seven}");
        assert!(says_no_live_target(&prefixed, "surface", 7));

        assert!(!says_no_live_target(
            "no live surface 7x (named by 'x')",
            "surface",
            7
        ));

        let both = format!("{seventy}; {seven}");
        assert!(says_no_live_target(&both, "surface", 7));
    }

    /// 여러 낱말 종류도 그대로 실린다(`Kind::label` 이 그런 값을 낸다).
    #[test]
    fn a_multi_word_kind_is_not_mangled() {
        assert!(
            unowned_target_message("workspace category", 3, "workspace_category.rename")
                .starts_with("no live workspace category 3 (named by 'workspace_category.rename')")
        );
    }
}
