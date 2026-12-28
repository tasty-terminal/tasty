//! 자식 출력 한 줄기의 마지막 부분과 잘린 양을 남기는 캡처.

/// 출력 뒤쪽의 실패 요약을 보존한다. 앞부분의 오류는 빠질 수 있으며 ANSI escape는 유지한다.
/// 두 tail의 JSON 이스케이프를 고려해 기본 저장소 항목 상한보다 작게 잡았다. 더 낮은 설정에서는 저장이 실패할 수 있다.
pub const CAPTURE_TAIL_CAP: usize = 64 * 1024;

/// 스트림 뒤쪽의 제한된 바이트와 잘린 양. 읽기 오류도 종료로 처리해 출력이 불완전할 수 있다.
#[derive(Debug, Default)]
pub struct DrainedStream {
    pub data: Vec<u8>,
    pub truncated: bool,
    pub dropped_bytes: u64,
}

impl DrainedStream {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.data).into_owned()
    }
}

/// EOF나 읽기 오류까지 읽고 마지막 CAPTURE_TAIL_CAP 바이트만 남긴다.
/// 파이프가 찬 자식의 종료를 기다리는 교착을 피하려고 child.wait와 별도 스레드에서 실행한다.
pub fn drain_capped<R: std::io::Read>(reader: R) -> DrainedStream {
    drain_capped_observed(reader, |_| {})
}

/// [`drain_capped`] 와 같되 읽은 바이트를 잘라내기 전에 `observe` 에 보인다.
pub fn drain_capped_observed<R: std::io::Read>(
    mut reader: R,
    mut observe: impl FnMut(&[u8]),
) -> DrainedStream {
    let mut data = Vec::with_capacity(CAPTURE_TAIL_CAP);
    let mut dropped_bytes: u64 = 0;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                observe(&chunk[..n]);
                data.extend_from_slice(&chunk[..n]);
                if data.len() > CAPTURE_TAIL_CAP {
                    let excess = data.len() - CAPTURE_TAIL_CAP;
                    data.drain(0..excess);
                    dropped_bytes += excess as u64;
                }
            }
            Err(_) => break,
        }
    }
    if dropped_bytes > 0 {
        // 글자 중간에서 잘렸으면 그 글자의 남은 바이트도 버린다.
        let rest = data.iter().take(3).take_while(|b| **b & 0xC0 == 0x80);
        let rest = rest.count();
        data.drain(..rest);
        dropped_bytes += rest as u64;
    }
    DrainedStream {
        truncated: dropped_bytes > 0,
        dropped_bytes,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_stream_does_not_keep_a_part_of_a_character() {
        let whole = "가".repeat(CAPTURE_TAIL_CAP / 3 + 10);
        let kept = drain_capped(whole.as_bytes());
        assert!(kept.truncated);
        assert!(kept.data.len() <= CAPTURE_TAIL_CAP);
        assert_eq!(
            kept.data.len() as u64 + kept.dropped_bytes,
            whole.len() as u64
        );
        assert!(kept.text().chars().all(|c| c == '가'));
    }

    #[test]
    fn a_long_stream_keeps_its_tail_and_counts_what_was_dropped() {
        let mut input = vec![b'a'; CAPTURE_TAIL_CAP];
        // 끝부분에 다른 바이트를 넣어 앞부분이 아닌 tail이 남았는지 확인한다.
        input.extend([b'b'; 100]);
        let kept = drain_capped(input.as_slice());
        assert_eq!(kept.data.len(), CAPTURE_TAIL_CAP);
        assert!(kept.truncated);
        assert_eq!(kept.dropped_bytes, 100);
        assert!(kept.data.ends_with(&[b'b'; 100]));
    }
}
