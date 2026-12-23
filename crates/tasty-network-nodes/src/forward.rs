//! 허브가 받은 구성 요청을 하위에 넘길 때의 규칙.

use crate::wire::ConfigureRequest;

/// 허브가 자기 몫으로 남기는 시간의 최솟값(밀리초).
const MIN_MARGIN_MS: u64 = 500;

/// 허브가 받은 `remaining_ms`에서 자기 몫으로 떼는 시간. 하위의 응답이 돌아오고 허브가 그것을 묶어
/// 올리는 데 쓴다. 받은 시간의 5분의 1이고 0.5초보다 작지 않다.
pub fn margin_ms(remaining_ms: u64) -> u64 {
    (remaining_ms / 5).max(MIN_MARGIN_MS).min(remaining_ms)
}

/// 기기 ID가 `me`인 허브가 받은 요청을 하위에 넘길 때의 요청. 받은 `depth`가 0이거나 `remaining_ms`가
/// 0이면 넘기지 않는다. 남은 시간이 없는 요청은 아래에서 답이 돌아올 수 없다.
/// `path`에 자기를 더하고, `depth`를 하나 줄이고, `remaining_ms`에서 자기 몫을 뺀다. 제외 목록과 크기
/// 제한값은 그대로 넘긴다.
pub fn below(request: &ConfigureRequest, me: &str) -> Option<ConfigureRequest> {
    let depth = request.depth.checked_sub(1)?;
    if request.remaining_ms == 0 {
        return None;
    }
    let mut path = request.path.clone();
    path.push(me.to_string());
    Some(ConfigureRequest {
        config_id: request.config_id.clone(),
        master: request.master.clone(),
        path,
        depth,
        exclude: request.exclude.clone(),
        remaining_ms: request.remaining_ms - margin_ms(request.remaining_ms),
        max_response_bytes: request.max_response_bytes,
        only: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(depth: u32, remaining_ms: u64) -> ConfigureRequest {
        ConfigureRequest {
            config_id: "c1".into(),
            master: "m".into(),
            path: vec!["m".into()],
            depth,
            exclude: vec!["x".into()],
            remaining_ms,
            max_response_bytes: 70_000,
            only: Some("one".into()),
        }
    }

    #[test]
    fn a_hub_adds_itself_to_the_path_and_takes_one_from_the_depth() {
        let next = below(&request(4, 10_000), "h").expect("below");
        assert_eq!(next.path, ["m", "h"]);
        assert_eq!(next.depth, 3);
        assert_eq!(next.remaining_ms, 8_000);
        assert_eq!(next.exclude, ["x"]);
        assert_eq!(next.max_response_bytes, 70_000);
        // 한 머신에만 보내라는 표시는 받은 허브까지만 간다.
        assert_eq!(next.only, None);
        assert_eq!((next.config_id.as_str(), next.master.as_str()), ("c1", "m"));
    }

    #[test]
    fn a_hub_that_got_depth_zero_sends_nothing_on() {
        assert_eq!(below(&request(0, 10_000), "h"), None);
    }

    #[test]
    fn a_hub_that_got_no_time_left_sends_nothing_on() {
        assert_eq!(below(&request(4, 0), "h"), None);
        assert!(below(&request(4, 1), "h").is_some());
    }

    #[test]
    fn the_margin_is_a_fifth_and_never_under_half_a_second() {
        assert_eq!(margin_ms(10_000), 2_000);
        assert_eq!(margin_ms(1_000), 500);
        assert_eq!(margin_ms(300), 300);
        assert_eq!(below(&request(1, 300), "h").expect("below").remaining_ms, 0);
    }
}
