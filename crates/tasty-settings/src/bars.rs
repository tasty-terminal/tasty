//! 메인 창 바(Bay) 설정. 변마다 사이드바 폭 단계를 저장한다.
//!
//! 값은 문자열로 받는다. 모르는 값 하나가 파일 전체 읽기를 실패시키지 않게 하려는 것이다. 파일을 읽은 뒤
//! [`crate::Settings::normalize`]가 모르는 값을 기본값으로 고치고, 읽는 쪽도 모르는 값을 기본값으로 읽는다.

use serde::{Deserialize, Serialize};
use tasty_type_appearance::theme::SIZING;
use tasty_type_geometry::length::LogicalPx;

/// 사이드바 폭 단계 이름. 정규화는 나머지를 medium으로 바꾼다.
pub const SIDEBAR_WIDTH_CHOICES: &[&str] = &["narrow", "medium", "wide"];

/// 변 하나의 바 설정.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarSettings {
    /// 이 변에 선 사이드바의 폭 단계(`narrow`·`medium`·`wide`).
    pub width: String,
}

impl Default for BarSettings {
    fn default() -> Self {
        Self {
            width: "medium".to_string(),
        }
    }
}

impl BarSettings {
    /// 이 변의 사이드바 폭. 단계 px이며 UI 배율과 관계없다.
    pub fn width_px(&self) -> LogicalPx {
        sidebar_width_for(&self.width)
    }
}

/// 최상위 `[bars]` 표. 변마다 하위 표를 둔다.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarsSettings {
    pub left: BarSettings,
    pub right: BarSettings,
}

/// 폭 단계 이름의 px. 모르는 이름은 기본 단계(medium)로 읽는다. 값은 디자인 토큰 `sidebar-width-*`이다.
pub fn sidebar_width_for(step: &str) -> LogicalPx {
    match step {
        "narrow" => SIZING.sidebar_width_narrow,
        "wide" => SIZING.sidebar_width_wide,
        _ => SIZING.sidebar_width_medium,
    }
}
