//! 메인 창 바(Bay) 설정. 네 변의 바(켬·위젯 목록, 사이드바는 폭 단계), 도구 모음마다의 항목, 다음 도구 모음 번호,
//! 모서리를 가진 변을 저장한다.
//!
//! 값은 문자열·정수·불로 받는다. 모르는 값 하나가 파일 전체 읽기를 실패시키지 않게 하려는 것이다. 파일을 읽은 뒤
//! [`crate::Settings::normalize`]가 모르는 값을 고치고, 읽는 쪽도 같은 해석 함수([`BarsSettings::resolve`])로 읽는다.

mod band;
mod edit;
mod resolve;
mod widget;

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use tasty_type_appearance::theme::SIZING;
use tasty_type_geometry::length::LogicalPx;

pub use band::{BandSettings, CornerSettings};
pub use edit::{
    BarCorner, ContentLength, LengthChoice, PlaceRefusal, WIDGET_LENGTH_MIN, add_refusal,
    clamp_length, fixed_start, move_refusal, no_content, start_length,
};
pub use resolve::{BarEdge, ResolvedBars};
pub use widget::{
    BarWidget, BarWidgetSettings, LengthSetting, TOOLBAR_NUMBER_MAX, WIDGET_KIND_CHOICES,
    WIDGET_LENGTH_MAX, WidgetKind, WidgetLength,
};

/// 사이드바 폭 단계 이름. 정규화는 나머지를 medium으로 바꾼다.
pub const SIDEBAR_WIDTH_CHOICES: &[&str] = &["narrow", "medium", "wide"];

/// 앱이 아는 도구 모음 항목 id(정본 `APP_ITEMS`). 이 밖의 id는 저장 목록에 그대로 남는다.
pub const APP_TOOLBAR_ITEMS: &[&str] = &["tools", "plugins", "accounts", "settings", "collapse"];

/// 사이드바(`[bars.left]`·`[bars.right]`) 하나.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BarSettings {
    /// 바를 켠다. 꺼진 바는 배치에 없고 위젯은 그대로 남는다.
    pub on: bool,
    /// 사이드바의 폭 단계(`narrow`·`medium`·`wide`).
    pub width: String,
    /// 위에서부터 놓는 위젯.
    pub widgets: Vec<BarWidgetSettings>,
}

impl BarSettings {
    /// 왼쪽 사이드바의 기본값: 켜짐, 로고·워크스페이스(채우기)·알림·도구 모음 1(정본 `DEFAULT_BARS`).
    pub fn left_default() -> Self {
        Self {
            on: true,
            width: "medium".to_string(),
            widgets: vec![
                BarWidgetSettings::new(WidgetKind::Logo, WidgetLength::Px(40)),
                BarWidgetSettings::new(WidgetKind::Workspaces, WidgetLength::Fill),
                BarWidgetSettings::new(WidgetKind::Notifications, WidgetLength::Px(60)),
                BarWidgetSettings::toolbar(1, WidgetLength::Px(120)),
            ],
        }
    }

    /// 오른쪽 사이드바의 기본값: 꺼짐, 빈 목록.
    pub fn right_default() -> Self {
        Self {
            on: false,
            width: "medium".to_string(),
            widgets: Vec::new(),
        }
    }

    /// 이 변의 사이드바 폭. 단계 px이며 UI 배율과 관계없다.
    pub fn width_px(&self) -> LogicalPx {
        sidebar_width_for(&self.width)
    }
}

/// 사이드바 표의 파일 꼴. 빠진 키는 그 변의 기본값으로 채운다(좌·우 기본값이 다르다).
#[derive(Deserialize, Default)]
#[serde(default)]
struct PartialBar {
    on: Option<bool>,
    width: Option<String>,
    widgets: Option<Vec<BarWidgetSettings>>,
}

impl PartialBar {
    fn fill(self, default: BarSettings) -> BarSettings {
        BarSettings {
            on: self.on.unwrap_or(default.on),
            width: self.width.unwrap_or(default.width),
            widgets: self.widgets.unwrap_or(default.widgets),
        }
    }
}

fn left_bar<'de, D: Deserializer<'de>>(d: D) -> Result<BarSettings, D::Error> {
    PartialBar::deserialize(d).map(|bar| bar.fill(BarSettings::left_default()))
}

fn right_bar<'de, D: Deserializer<'de>>(d: D) -> Result<BarSettings, D::Error> {
    PartialBar::deserialize(d).map(|bar| bar.fill(BarSettings::right_default()))
}

/// 최상위 `[bars]` 표. 네 변의 하위 표, 도구 모음 항목, 다음 번호, 모서리를 둔다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarsSettings {
    /// 새 도구 모음에 줄 번호. 지운 번호는 다시 쓰지 않는다.
    pub next_toolbar: i64,
    /// 왼쪽 사이드바(`[bars.left]`).
    #[serde(deserialize_with = "left_bar")]
    pub left: BarSettings,
    /// 오른쪽 사이드바(`[bars.right]`).
    #[serde(deserialize_with = "right_bar")]
    pub right: BarSettings,
    /// 상단바(`[bars.top]`).
    pub top: BandSettings,
    /// 하단바(`[bars.bottom]`).
    pub bottom: BandSettings,
    /// 네 모서리를 가진 변(`[bars.corners]`).
    pub corners: CornerSettings,
    /// 도구 모음 번호(`"1"`)마다의 항목 id 목록(`[bars.toolbars]`).
    pub toolbars: BTreeMap<String, Vec<String>>,
}

impl Default for BarsSettings {
    fn default() -> Self {
        Self {
            next_toolbar: 2,
            left: BarSettings::left_default(),
            right: BarSettings::right_default(),
            top: BandSettings::default(),
            bottom: BandSettings::default(),
            corners: CornerSettings::default(),
            toolbars: BTreeMap::from([(
                "1".to_string(),
                ["tools", "plugins", "accounts", "settings"]
                    .map(str::to_string)
                    .to_vec(),
            )]),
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
