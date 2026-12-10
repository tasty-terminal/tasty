//! 상단바·하단바(`[bars.top]`·`[bars.bottom]`)와 모서리(`[bars.corners]`) 설정.

use serde::{Deserialize, Serialize};

use super::BarWidgetSettings;

/// 상단바 또는 하단바 하나.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BandSettings {
    /// 바를 켠다. 꺼진 바는 배치에 없다.
    pub on: bool,
    /// 왼쪽부터 놓는 위젯.
    pub widgets: Vec<BarWidgetSettings>,
}

/// 네 모서리를 가진 변. 값은 그 모서리에서 만나는 두 변 이름 중 하나다. 기본은 좌·우 변(사이드바)이다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CornerSettings {
    pub top_left: String,
    pub top_right: String,
    pub bottom_left: String,
    pub bottom_right: String,
}

impl Default for CornerSettings {
    fn default() -> Self {
        Self {
            top_left: "left".to_string(),
            top_right: "right".to_string(),
            bottom_left: "left".to_string(),
            bottom_right: "right".to_string(),
        }
    }
}

impl CornerSettings {
    /// 모서리마다 상·하 바가 가지는지(왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래). 모르는 값은 기본(좌·우 변)으로 읽는다.
    pub fn held_by_bands(&self) -> [bool; 4] {
        [
            self.top_left == "top",
            self.top_right == "top",
            self.bottom_left == "bottom",
            self.bottom_right == "bottom",
        ]
    }

    /// 모르는 모서리 값을 기본 변으로 고친다.
    pub(crate) fn normalize(&mut self, changed: &mut bool) {
        for (label, value, allowed, fallback) in [
            (
                "bars.corners.top_left",
                &mut self.top_left,
                ["top", "left"],
                "left",
            ),
            (
                "bars.corners.top_right",
                &mut self.top_right,
                ["top", "right"],
                "right",
            ),
            (
                "bars.corners.bottom_left",
                &mut self.bottom_left,
                ["bottom", "left"],
                "left",
            ),
            (
                "bars.corners.bottom_right",
                &mut self.bottom_right,
                ["bottom", "right"],
                "right",
            ),
        ] {
            crate::normalize_choice(value, &allowed, fallback, label, changed);
        }
    }
}
