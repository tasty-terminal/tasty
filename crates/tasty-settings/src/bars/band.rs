//! 상단바·하단바(`[bars.top]`·`[bars.bottom]`)와 모서리(`[bars.corners]`) 설정.
//!
//! 위젯 종류와 모서리 값은 문자열, 길이는 생략 가능한 부호 있는 정수로 받는다. 그래서 모르는 종류, 누락·0·음수
//! 길이는 파일 읽기를 지나고, 타입 자체가 틀린 값만 파싱 오류가 된다. 디스크 정규화([`BarsSettings::normalize_bands`])와
//! 읽는 쪽(배치·그리기·사이드바 목록 거르기)은 같은 해석 함수([`BarsSettings::band_widgets`])를 쓴다.

use serde::{Deserialize, Serialize};
use tasty_type_geometry::length::LogicalPx;

use super::BarsSettings;

/// 상·하 바에 놓을 수 있는 위젯 종류 이름. 워크스페이스는 사이드바에만 선다(정본 "Sidebars only").
pub const BAND_WIDGET_KIND_CHOICES: &[&str] = &["logo", "notifications", "toolbar"];

/// 상·하 바 위젯 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BandWidgetKind {
    Logo,
    Notifications,
    Toolbar,
}

impl BandWidgetKind {
    /// 설정 파일의 종류 이름. 모르는 이름(워크스페이스 포함)은 `None`이다.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "logo" => Some(Self::Logo),
            "notifications" => Some(Self::Notifications),
            "toolbar" => Some(Self::Toolbar),
            _ => None,
        }
    }

    /// 설정 파일에 쓰는 종류 이름.
    pub fn name(self) -> &'static str {
        match self {
            Self::Logo => "logo",
            Self::Notifications => "notifications",
            Self::Toolbar => "toolbar",
        }
    }

    /// 한 창에 한 번만 놓는 종류(로고·알림).
    pub fn placed_once(self) -> bool {
        matches!(self, Self::Logo | Self::Notifications)
    }

    /// 가로 바에서 길이가 없거나 1 미만일 때의 시작 길이(UI 배율 1). 정본 `settings_bars.jsx`
    /// `START_LENGTH`의 across 값이다.
    pub fn start_length(self) -> LogicalPx {
        match self {
            Self::Logo => LogicalPx(100.0),
            Self::Notifications => LogicalPx(232.0),
            Self::Toolbar => LogicalPx(272.0),
        }
    }
}

/// 파일의 위젯 항목 하나.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BandWidgetSettings {
    /// 종류 이름(`logo`·`notifications`·`toolbar`).
    pub kind: String,
    /// 바를 따라 잰 길이(px, UI 배율 1). 없거나 1 미만이면 종류의 시작 길이다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<i64>,
}

/// 상단바 또는 하단바 하나.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BandSettings {
    /// 바를 켠다. 꺼진 바는 배치에 없다.
    pub on: bool,
    /// 왼쪽부터 놓는 위젯.
    pub widgets: Vec<BandWidgetSettings>,
}

/// 해석을 거친 위젯 하나.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandWidget {
    pub kind: BandWidgetKind,
    /// UI 배율 1의 길이. 그리는 쪽이 배율을 곱한다.
    pub length: LogicalPx,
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
}

/// 항목 하나를 해석한다. 모르는 종류는 `None`, 길이가 없거나 1 미만이면 시작 길이다. 길이는 정수 그대로 둔다
/// (디스크 정규화가 유효한 값을 바꾸지 않게, 좌표 변환은 [`BandWidget`]을 만들 때 한다).
fn resolve_one(item: &BandWidgetSettings) -> Option<(BandWidgetKind, i64)> {
    let kind = BandWidgetKind::from_name(&item.kind)?;
    let length = match item.length {
        Some(px) if px >= 1 => px,
        _ => kind.start_length().value() as i64,
    };
    Some((kind, length))
}

/// 한 바의 해석된 위젯: 종류와 정수 길이.
pub type BandList = Vec<(BandWidgetKind, i64)>;

impl BarsSettings {
    /// 상단바·하단바의 유효 위젯 목록(상단, 하단). 켜짐과 무관하게 상단 목록 → 하단 목록, 목록 안에서는 앞에서부터
    /// 보고, 한 번만 놓는 종류(로고·알림)가 두 번째로 나오면 버린다. 모르는 종류는 버리고, 길이가 없거나 1 미만이면
    /// 종류의 시작 길이다. 디스크 정규화와 라이브 값 해석이 이 함수 하나를 쓴다.
    pub fn band_widgets(&self) -> (Vec<BandWidget>, Vec<BandWidget>) {
        let to_widgets = |list: Vec<(BandWidgetKind, i64)>| -> Vec<BandWidget> {
            list.into_iter()
                .map(|(kind, px)| BandWidget {
                    kind,
                    length: LogicalPx(px as f32),
                })
                .collect()
        };
        let (top, bottom) = self.band_lists();
        (to_widgets(top), to_widgets(bottom))
    }

    /// [`Self::band_widgets`]의 정수 꼴(상단, 하단): 종류와 디스크에 적힌(또는 채운) 정수 길이. 위젯 인스턴스를
    /// 비교할 때는 좌표로 바꾼 길이가 아니라 이 정수를 쓴다(`f32`는 2^24 위의 정수를 구분하지 못한다).
    pub fn band_lists(&self) -> (BandList, BandList) {
        let mut seen: Vec<BandWidgetKind> = Vec::new();
        let mut keep = |list: &[BandWidgetSettings]| -> Vec<(BandWidgetKind, i64)> {
            list.iter()
                .filter_map(resolve_one)
                .filter(|(kind, _)| {
                    if !kind.placed_once() {
                        return true;
                    }
                    if seen.contains(kind) {
                        return false;
                    }
                    seen.push(*kind);
                    true
                })
                .collect()
        };
        let top = keep(&self.top.widgets);
        let bottom = keep(&self.bottom.widgets);
        (top, bottom)
    }

    /// `kind`가 상·하 어느 바의 유효 목록에든 있는지. 꺼진 바에 놓인 것도 놓인 것으로 친다(정본 "꺼진 바도
    /// 위젯을 지킨다"). 사이드바 목록은 이렇게 놓인 로고·알림을 뺀다.
    pub fn placed_on_a_band(&self, kind: BandWidgetKind) -> bool {
        let (top, bottom) = self.band_widgets();
        top.iter().chain(bottom.iter()).any(|w| w.kind == kind)
    }

    /// 상·하 위젯 목록과 모서리 값을 디스크에 쓸 꼴로 고친다. 목록은 [`Self::band_widgets`]의 결과(길이를 채운 꼴)로
    /// 바꾸고, 모르는 모서리 값은 기본 변으로 고친다.
    pub(crate) fn normalize_bands(&mut self, changed: &mut bool) {
        let (top, bottom) = self.band_lists();
        for (label, band, resolved) in [
            ("bars.top.widgets", &mut self.top, top),
            ("bars.bottom.widgets", &mut self.bottom, bottom),
        ] {
            let fixed: Vec<BandWidgetSettings> = resolved
                .iter()
                .map(|(kind, px)| BandWidgetSettings {
                    kind: kind.name().to_string(),
                    length: Some(*px),
                })
                .collect();
            if fixed != band.widgets {
                tracing::warn!("invalid {label} {:?} → {:?}", band.widgets, fixed);
                band.widgets = fixed;
                *changed = true;
            }
        }
        for (label, value, allowed, fallback) in [
            (
                "bars.corners.top_left",
                &mut self.corners.top_left,
                ["top", "left"],
                "left",
            ),
            (
                "bars.corners.top_right",
                &mut self.corners.top_right,
                ["top", "right"],
                "right",
            ),
            (
                "bars.corners.bottom_left",
                &mut self.corners.bottom_left,
                ["bottom", "left"],
                "left",
            ),
            (
                "bars.corners.bottom_right",
                &mut self.corners.bottom_right,
                ["bottom", "right"],
                "right",
            ),
        ] {
            crate::normalize_choice(value, &allowed, fallback, label, changed);
        }
    }
}

#[cfg(test)]
#[path = "band_tests.rs"]
mod tests;
