//! 메인 창 바(Bay) 설정. 사이드바가 선 변과 변마다의 사이드바 폭 단계, 상단바·하단바(켬과 위젯 목록), 모서리를
//! 가진 변을 저장한다.
//!
//! 값은 문자열로 받는다. 모르는 값 하나가 파일 전체 읽기를 실패시키지 않게 하려는 것이다. 파일을 읽은 뒤
//! [`crate::Settings::normalize`]가 모르는 값을 기본값으로 고치고, 읽는 쪽도 모르는 값을 기본값으로 읽는다.

mod band;

use serde::{Deserialize, Serialize};
use tasty_type_appearance::theme::SIZING;
use tasty_type_geometry::length::LogicalPx;

pub use band::{
    BAND_WIDGET_KIND_CHOICES, BandSettings, BandWidget, BandWidgetKind, BandWidgetSettings,
    CornerSettings,
};

/// 사이드바가 설 수 있는 변 이름. 정규화는 나머지를 left로 바꾼다.
pub const SIDEBAR_SIDE_CHOICES: &[&str] = &["left", "right"];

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

/// 사이드바가 선 변.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarSide {
    Left,
    Right,
}

/// 최상위 `[bars]` 표. 사이드바가 선 변과 변마다의 하위 표를 둔다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarsSettings {
    /// 사이드바가 선 변(`left`·`right`).
    pub sidebar: String,
    pub left: BarSettings,
    pub right: BarSettings,
    /// 상단바(`[bars.top]`).
    pub top: BandSettings,
    /// 하단바(`[bars.bottom]`).
    pub bottom: BandSettings,
    /// 네 모서리를 가진 변(`[bars.corners]`).
    pub corners: CornerSettings,
}

impl Default for BarsSettings {
    fn default() -> Self {
        Self {
            sidebar: "left".to_string(),
            left: BarSettings::default(),
            right: BarSettings::default(),
            top: BandSettings::default(),
            bottom: BandSettings::default(),
            corners: CornerSettings::default(),
        }
    }
}

impl BarsSettings {
    /// 사이드바가 선 변. 모르는 이름은 기본 변(left)으로 읽는다.
    pub fn sidebar_side(&self) -> SidebarSide {
        match self.sidebar.as_str() {
            "right" => SidebarSide::Right,
            _ => SidebarSide::Left,
        }
    }

    /// 사이드바가 선 변의 폭. 변을 바꾸면 그 변에 저장한 단계가 적용된다.
    pub fn sidebar_width(&self) -> LogicalPx {
        match self.sidebar_side() {
            SidebarSide::Left => self.left.width_px(),
            SidebarSide::Right => self.right.width_px(),
        }
    }
}

/// 폭 단계 이름의 px. 모르는 이름은 기본 단계(medium)로 읽는다. 값은 디자인 토큰 `sidebar-width-*`이다.
pub fn sidebar_width_for(step: &str) -> LogicalPx {
    match step {
        "narrow" => SIZING.sidebar_width_narrow,
        "wide" => SIZING.sidebar_width_wide,
        _ => SIZING.sidebar_width_medium,
    }
}
