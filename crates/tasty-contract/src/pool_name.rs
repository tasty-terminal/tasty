//! 자원 풀 이름의 규칙. 요소 타입(`pool_element`)이 풀 이름을 적으므로 타입 선언과 풀 정의가 함께 쓴다.

/// 풀 이름의 길이 상한. 이름은 파일 이름이 된다.
pub const MAX_POOL_NAME_LEN: usize = 64;

/// 풀 이름으로 쓸 수 있는가.
pub fn valid_pool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_POOL_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}
