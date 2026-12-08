//! Bay 안에 위젯을 한 줄로 늘어놓는 계산. 한 축의 길이만 다루고 축의 방향은 호출자가 정한다.

use tasty_type_geometry::length::LogicalPx;

/// 위젯 하나가 축 방향으로 차지하는 길이.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StackLength {
    /// 정해진 길이.
    Fixed(LogicalPx),
    /// 고정 길이를 빼고 남은 길이를 가중치대로 나눠 갖는다. 0 이하이거나 유한하지 않은 가중치는 0으로 본다.
    Fill(f32),
}

/// 위젯 하나의 자리. `offset`은 Bay의 시작에서 잰 거리다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackSpan {
    pub offset: LogicalPx,
    pub length: LogicalPx,
}

/// [`solve_stack`]의 결과.
#[derive(Debug, Clone, PartialEq)]
pub struct SolvedStack {
    /// 입력과 같은 순서의 자리.
    pub spans: Vec<StackSpan>,
    /// 스크롤할 내용의 길이. 자리의 시작과 길이는 f64로 계산해 f32로 내리므로 마지막 자리의 끝은
    /// 이 값과 f32 오차 안에서 같다.
    ///
    /// 넘치면 고정 길이의 합이고, 넘치지 않으면 남은 길이를 받는 채움
    /// 위젯이 있을 때 주어진 길이, 없을 때 고정 길이의 합이다.
    pub content: LogicalPx,
    /// 고정 길이의 합이 주어진 길이보다 큰지. 참이면 호출자가 스크롤한다.
    ///
    /// 채움을 나누기 전의 합으로 판정한다. 나눈 뒤의 길이를 더한 값은 부동소수 오차로 주어진
    /// 길이를 미세하게 넘을 수 있다.
    pub overflows: bool,
}

/// 위젯 길이 목록을 `available` 안에 차례로 놓는다.
///
/// 고정 길이의 합이 `available`보다 작으면 남은 길이를 채움 위젯이 가중치대로 나눈다. 양의 유한한
/// 가중치를 가진 채움 위젯이 없으면 남은 길이는 빈 자리다. 고정 길이의 합이 `available`을 넘으면 채움 위젯은 0을 받는다.
pub fn solve_stack(available: LogicalPx, lengths: &[StackLength]) -> SolvedStack {
    // 길이는 f64로 더한다. 가중치 비율을 먼저 구해 큰 가중치가 중간 계산에서 넘치지 않게 한다.
    let weight = |length: &StackLength| match *length {
        StackLength::Fill(weight) if weight.is_finite() && weight > 0.0 => f64::from(weight),
        _ => 0.0,
    };
    let fixed_of = |length: &StackLength| match *length {
        StackLength::Fixed(px) => f64::from(px.value().max(0.0)),
        StackLength::Fill(_) => 0.0,
    };
    let available = f64::from(available.value());
    let fixed: f64 = lengths.iter().map(fixed_of).sum();
    let total_weight: f64 = lengths.iter().map(weight).sum();
    let overflows = fixed > available;
    let spare = (available - fixed).max(0.0);
    let last_fill = lengths.iter().rposition(|length| weight(length) > 0.0);

    let mut offset = 0.0_f64;
    let mut shared = 0.0_f64;
    let spans = lengths
        .iter()
        .enumerate()
        .map(|(index, length)| {
            let own = if weight(length) > 0.0 {
                // 마지막 채움 위젯이 나눗셈의 나머지를 받아 채움의 합이 남은 길이와 같아진다.
                let own = if Some(index) == last_fill {
                    (spare - shared).max(0.0)
                } else {
                    spare * (weight(length) / total_weight)
                };
                shared += own;
                own
            } else {
                fixed_of(length)
            };
            let span = StackSpan {
                offset: LogicalPx(offset as f32),
                length: LogicalPx(own as f32),
            };
            offset += own;
            span
        })
        .collect();

    let fills = last_fill.is_some() && !overflows;
    SolvedStack {
        spans,
        content: LogicalPx(if fills { available } else { fixed } as f32),
        overflows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(px: f32) -> StackLength {
        StackLength::Fixed(LogicalPx(px))
    }

    fn spans(out: &SolvedStack) -> Vec<(f32, f32)> {
        out.spans
            .iter()
            .map(|span| (span.offset.value(), span.length.value()))
            .collect()
    }

    #[test]
    fn an_empty_list_has_no_spans_and_no_content() {
        let out = solve_stack(LogicalPx(600.0), &[]);

        assert!(out.spans.is_empty());
        assert_eq!(out.content, LogicalPx(0.0));
        assert!(!out.overflows);
    }

    #[test]
    fn a_fill_widget_takes_what_the_fixed_widgets_leave() {
        // 사이드바의 기본 목록 꼴: 머리, 목록(채움), 알림, 도구 모음.
        let lengths = [
            fixed(40.0),
            StackLength::Fill(1.0),
            fixed(48.0),
            fixed(112.0),
        ];
        let out = solve_stack(LogicalPx(600.0), &lengths);

        assert_eq!(
            spans(&out),
            [(0.0, 40.0), (40.0, 400.0), (440.0, 48.0), (488.0, 112.0)]
        );
        assert_eq!(out.content, LogicalPx(600.0));
        assert!(!out.overflows);
    }

    #[test]
    fn fill_widgets_share_the_spare_length_by_weight() {
        let lengths = [StackLength::Fill(1.0), fixed(100.0), StackLength::Fill(3.0)];
        let out = solve_stack(LogicalPx(500.0), &lengths);

        assert_eq!(spans(&out), [(0.0, 100.0), (100.0, 100.0), (200.0, 300.0)]);
    }

    #[test]
    fn spare_length_stays_empty_without_a_fill_widget() {
        let out = solve_stack(LogicalPx(500.0), &[fixed(100.0), fixed(50.0)]);

        assert_eq!(spans(&out), [(0.0, 100.0), (100.0, 50.0)]);
        assert_eq!(out.content, LogicalPx(150.0));
        assert!(!out.overflows);
    }

    #[test]
    fn fixed_widgets_keep_their_length_when_they_do_not_fit() {
        let lengths = [
            fixed(40.0),
            StackLength::Fill(1.0),
            fixed(48.0),
            fixed(112.0),
        ];
        let out = solve_stack(LogicalPx(150.0), &lengths);

        // 채움 위젯은 0을 받고 고정 위젯은 줄지 않는다. 넘친 만큼은 호출자가 스크롤한다.
        assert_eq!(
            spans(&out),
            [(0.0, 40.0), (40.0, 0.0), (40.0, 48.0), (88.0, 112.0)]
        );
        assert_eq!(out.content, LogicalPx(200.0));
        assert!(out.overflows);
    }

    #[test]
    fn content_that_exactly_fits_does_not_overflow() {
        let out = solve_stack(LogicalPx(200.0), &[fixed(88.0), fixed(112.0)]);

        assert!(!out.overflows);
    }

    #[test]
    fn many_equal_fill_widgets_do_not_overflow_by_rounding() {
        // 100을 11로 나눈 f32 길이를 더하면 100을 미세하게 넘는다. 넘침은 고정 길이로만 판정한다.
        let lengths = [StackLength::Fill(1.0); 11];
        let out = solve_stack(LogicalPx(100.0), &lengths);

        assert!(!out.overflows);
        assert_eq!(out.content, LogicalPx(100.0));
        for weights in 1..40 {
            let lengths = vec![StackLength::Fill(1.0); weights];
            let out = solve_stack(LogicalPx(100.0), &lengths);
            assert!(!out.overflows, "{weights} fill widgets");
            assert_eq!(out.content, LogicalPx(100.0), "{weights} fill widgets");
        }
    }

    #[test]
    fn the_last_span_ends_at_the_available_length_when_a_fill_widget_exists() {
        let end = |out: &SolvedStack| {
            let last = out.spans.last().expect("at least one span");
            last.offset.value() + last.length.value()
        };
        for count in 1..40 {
            let out = solve_stack(LogicalPx(100.0), &vec![StackLength::Fill(1.0); count]);
            assert_eq!(end(&out), 100.0, "{count} fill widgets");
        }
        // 채움 뒤에 고정 위젯이 와도 고정 길이는 그대로이고 끝이 맞는다.
        let lengths = [
            StackLength::Fill(1.0),
            StackLength::Fill(1.0),
            StackLength::Fill(1.0),
            fixed(33.3),
        ];
        let out = solve_stack(LogicalPx(100.0), &lengths);
        assert_eq!(out.spans[3].length, LogicalPx(33.3));
        assert!((end(&out) - 100.0).abs() < 1e-4);
    }

    #[test]
    fn a_huge_finite_weight_still_gets_a_finite_length() {
        let out = solve_stack(LogicalPx(100.0), &[StackLength::Fill(1e38)]);
        assert_eq!(spans(&out), [(0.0, 100.0)]);

        let lengths = [StackLength::Fill(1e38), StackLength::Fill(1e38)];
        let out = solve_stack(LogicalPx(100.0), &lengths);
        assert_eq!(spans(&out), [(0.0, 50.0), (50.0, 50.0)]);
    }

    #[test]
    fn unusable_weights_and_negative_lengths_count_as_zero() {
        let lengths = [
            StackLength::Fill(0.0),
            StackLength::Fill(-2.0),
            StackLength::Fill(f32::NAN),
            StackLength::Fill(f32::INFINITY),
            fixed(-30.0),
            StackLength::Fill(1.0),
        ];
        let out = solve_stack(LogicalPx(300.0), &lengths);

        assert_eq!(
            spans(&out),
            [
                (0.0, 0.0),
                (0.0, 0.0),
                (0.0, 0.0),
                (0.0, 0.0),
                (0.0, 0.0),
                (0.0, 300.0)
            ]
        );
    }

    #[test]
    fn only_unusable_weights_leave_the_spare_length_empty() {
        let out = solve_stack(LogicalPx(300.0), &[fixed(100.0), StackLength::Fill(0.0)]);

        assert_eq!(spans(&out), [(0.0, 100.0), (100.0, 0.0)]);
        assert_eq!(out.content, LogicalPx(100.0));
    }
}
