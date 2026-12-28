//! 바 위젯 항목(`widgets = [{ kind, length, n }]`)의 파일 꼴과 해석된 꼴.
//!
//! 종류는 문자열, 길이는 정수 또는 문자열, 도구 모음 번호는 정수로 받는다. 그래서 모르는 종류, 엉뚱한 길이 문자열,
//! 범위 밖 정수는 파일 읽기를 지나고 해석([`crate::BarsSettings::resolve`])이 고친다. 타입 자체가 틀린 값
//! (`length = true`, `n = "1"`)만 파싱 오류다.

use serde::{Deserialize, Serialize};

/// 바에 놓을 수 있는 위젯 종류 이름. 워크스페이스는 사이드바(좌·우)에만 선다(정본 "Sidebars only").
pub const WIDGET_KIND_CHOICES: &[&str] = &["logo", "workspaces", "notifications", "toolbar"];

/// 위젯 길이의 상한(UI 배율 1의 px). 1 미만은 시작 길이로, 상한 위는 상한으로 고친다.
pub const WIDGET_LENGTH_MAX: i64 = 8192;

/// 도구 모음 번호의 마지막 유효 값. `next_toolbar`가 이 값 + 1이면 새 번호가 소진된 것이다.
pub const TOOLBAR_NUMBER_MAX: i64 = i32::MAX as i64;

/// 바 위젯 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetKind {
    Logo,
    Workspaces,
    Notifications,
    Toolbar,
}

impl WidgetKind {
    /// 설정 파일의 종류 이름. 모르는 이름은 `None`이다.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "logo" => Some(Self::Logo),
            "workspaces" => Some(Self::Workspaces),
            "notifications" => Some(Self::Notifications),
            "toolbar" => Some(Self::Toolbar),
            _ => None,
        }
    }

    /// 설정 파일에 쓰는 종류 이름.
    pub fn name(self) -> &'static str {
        match self {
            Self::Logo => "logo",
            Self::Workspaces => "workspaces",
            Self::Notifications => "notifications",
            Self::Toolbar => "toolbar",
        }
    }

    /// 한 창에 한 번만 놓는 종류(로고·워크스페이스·알림). 도구 모음은 번호마다 한 번이다.
    pub fn placed_once(self) -> bool {
        !matches!(self, Self::Toolbar)
    }

    /// 길이가 없거나 유효하지 않을 때의 시작 길이(UI 배율 1). `down`이면 사이드바(세로), 아니면 상·하 바(가로)다.
    /// 정본 `settings_bars.jsx` `START_LENGTH`다. 워크스페이스는 사이드바에서 채우기로 시작하고 가로에는 서지 않는다.
    pub fn start_length(self, down: bool) -> WidgetLength {
        let px = match (self, down) {
            (Self::Workspaces, _) => return WidgetLength::Fill,
            (Self::Logo, true) => 40,
            (Self::Notifications, true) => 60,
            (Self::Toolbar, true) => 120,
            (Self::Logo, false) => 100,
            (Self::Notifications, false) => 232,
            (Self::Toolbar, false) => 376,
        };
        WidgetLength::Px(px)
    }
}

/// 파일의 길이 값: 정수 px 또는 문자열. 유효한 문자열은 `"fill"`뿐이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LengthSetting {
    Px(i64),
    Word(String),
}

/// 파일의 위젯 항목 하나.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BarWidgetSettings {
    /// 종류 이름(`logo`·`workspaces`·`notifications`·`toolbar`).
    pub kind: String,
    /// 바를 따라 잰 길이(px, UI 배율 1) 또는 `"fill"`(사이드바의 워크스페이스만).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<LengthSetting>,
    /// 도구 모음의 번호. `[bars.toolbars]`의 그 번호 목록을 그린다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<i64>,
}

impl BarWidgetSettings {
    /// 종류와 정수 길이로 만든 항목.
    pub fn new(kind: WidgetKind, length: WidgetLength) -> Self {
        Self {
            kind: kind.name().to_string(),
            length: Some(length.setting()),
            n: None,
        }
    }

    /// 번호를 붙인 도구 모음 항목.
    pub fn toolbar(n: i32, length: WidgetLength) -> Self {
        Self {
            n: Some(i64::from(n)),
            ..Self::new(WidgetKind::Toolbar, length)
        }
    }
}

/// 해석된 길이.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetLength {
    /// UI 배율 1의 px(1 ~ [`WIDGET_LENGTH_MAX`]).
    Px(i64),
    /// 남은 길이를 채운다(사이드바의 워크스페이스만).
    Fill,
}

impl WidgetLength {
    /// 파일에 쓰는 꼴.
    pub fn setting(self) -> LengthSetting {
        match self {
            Self::Px(px) => LengthSetting::Px(px),
            Self::Fill => LengthSetting::Word("fill".to_string()),
        }
    }
}

/// 해석을 거친 위젯 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BarWidget {
    pub kind: WidgetKind,
    pub length: WidgetLength,
    /// 도구 모음의 번호(1 ~ `i32::MAX`). 다른 종류는 `None`이다.
    pub n: Option<i32>,
}

impl BarWidget {
    /// 파일에 쓰는 꼴.
    pub fn setting(&self) -> BarWidgetSettings {
        BarWidgetSettings {
            kind: self.kind.name().to_string(),
            length: Some(self.length.setting()),
            n: self.n.map(i64::from),
        }
    }
}
