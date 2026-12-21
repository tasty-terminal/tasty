//! 탭 줄 예제가 세로로 차지하는 높이를 잰다. 오른쪽 두 칸을 비우려고 + 의 클립을 좁혀도 예제는 탭 줄 높이만 차지한다.

use tasty_type_geometry::length::LogicalPx;

use crate::catalog::components::primitives::painted::{mocha_latte, paint};

/// Given 세로 배치, When 탭 줄 예제를 그리면, Then 그 배치가 차지한 높이는 탭 줄 높이 그대로다.
#[test]
fn the_strip_takes_only_the_tab_bar_height() {
    for (name, theme) in mocha_latte() {
        let mut taken = None;
        paint(|ui| {
            ui.vertical(|ui| {
                super::strip(ui, &theme);
                taken = Some(LogicalPx(ui.min_rect().height()));
            });
        });
        assert_eq!(
            taken,
            Some(theme.tab_bar_height),
            "{name}: 탭 줄 예제가 차지한 높이"
        );
    }
}
