//! 설정 창 Appearance › Bars·Toolbars의 공용 그리기(정본 `settings_bars.jsx` `BarsPane`·`BarsPicture`·`WidgetRow`·
//! `LengthInput`·`MenuPanel`·`ToolbarsPane`·`ToolbarPreview`). 본체 설정 창과 갤러리가 같은 함수를 부른다.
//!
//! 그리기는 설정 파일 꼴이 아니라 [`BarsView`]를 받는다. 갤러리 표본은 앱에 없는 플러그인 위젯을 [`RowWidget::Plugin`]
//! 으로 넣는다. 사용자 조작은 [`BarsAction`]으로 돌려주고 초안에 쓰는 일은 호출부가 한다. 고른 변, 열린 메뉴, 편집
//! 중 길이 글자는 창 상태([`BarsPaneState`])다.

mod menu;
mod pane;
mod picture;
mod row;
mod toolbars;

use tasty_settings::{BarCorner, BarEdge, BarsSettings, WidgetKind, WidgetLength};

pub use menu::{MenuEntry, MenuOutcome, MenuPanelProps, draw_menu_panel, first_enabled, menu_keys};
pub use pane::{BarsFrame, BarsPaneProps, FrameFocus, draw_bars_pane};
pub use picture::{PictureLayout, picture_layout};
pub use row::parse_length;
pub use toolbars::{
    ToolbarsAction, ToolbarsFrame, ToolbarsPaneProps, ToolbarsPaneState, ToolbarsView,
    draw_toolbars_pane, toolbar_options,
};

/// 문구 키를 지금 언어의 값으로 읽는다. 본체는 `tasty_i18n::t`, 갤러리는 언어를 고른 표를 준다.
pub type BarsCopy<'a> = &'a dyn Fn(&str) -> String;

/// 행 하나의 위젯.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowWidget {
    /// 앱 위젯. 도구 모음이면 번호가 있다.
    App { kind: WidgetKind, n: Option<i32> },
    /// 플러그인 위젯(갤러리 표본만). 이름은 id이고 앞에 accent-agent 점을 그린다.
    Plugin { id: String },
}

impl RowWidget {
    /// 행과 그 컨트롤(길이 입력, Length Select 팝업, Move to 메뉴)의 식별자. 행 위치가 아니라 위젯 정체다.
    pub fn identity(&self) -> String {
        match self {
            Self::App {
                kind: WidgetKind::Toolbar,
                n,
            } => format!("toolbar:{}", n.unwrap_or(0)),
            Self::App { kind, .. } => kind.name().to_string(),
            Self::Plugin { id } => format!("plugin:{id}"),
        }
    }

    /// 앱 위젯의 종류. 플러그인 표본은 `None`이다.
    pub fn kind(&self) -> Option<WidgetKind> {
        match self {
            Self::App { kind, .. } => Some(*kind),
            Self::Plugin { .. } => None,
        }
    }

    /// 행과 칩의 이름.
    pub fn name(&self, copy: BarsCopy<'_>) -> String {
        match self {
            Self::App {
                kind: WidgetKind::Toolbar,
                n,
            } => toolbar_name(copy, n.unwrap_or(0)),
            Self::App { kind, .. } => copy(&format!("settings.bars.widget_{}", kind.name())),
            Self::Plugin { id } => id.clone(),
        }
    }
}

/// "Toolbar N".
pub fn toolbar_name(copy: BarsCopy<'_>, n: impl std::fmt::Display) -> String {
    tasty_i18n::fill_args(&copy("settings.bars.widget_toolbar"), &[&n.to_string()])
}

/// 변 이름("Left sidebar").
pub fn edge_name(copy: BarsCopy<'_>, edge: BarEdge) -> String {
    // 키를 글자 그대로 적어 i18n 사용처 검사가 읽게 한다.
    copy(match edge {
        BarEdge::Left => "settings.bars.edge_left",
        BarEdge::Right => "settings.bars.edge_right",
        BarEdge::Top => "settings.bars.edge_top",
        BarEdge::Bottom => "settings.bars.edge_bottom",
    })
}

/// 위젯 행 하나의 값.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetView {
    pub widget: RowWidget,
    pub length: WidgetLength,
}

/// 변 하나의 바.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeView {
    pub on: bool,
    /// 사이드바의 폭 단계 이름(`narrow`·`medium`·`wide`). 상·하 바는 쓰지 않는다.
    pub width: String,
    pub widgets: Vec<WidgetView>,
}

/// 섹션이 그리는 네 변과 모서리.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarsView {
    /// [`BarEdge::ORDER`] 순서(왼쪽, 위, 오른쪽, 아래).
    pub edges: [EdgeView; 4],
    /// 모서리마다 가진 변([`BarCorner::ORDER`] 순서).
    pub corners: [BarEdge; 4],
    /// 다음 도구 모음 번호(Add widget의 "Toolbar N").
    pub next_toolbar: i64,
}

impl BarsView {
    /// 설정 값을 해석 함수([`BarsSettings::resolve`])로 읽은 그림 값.
    pub fn from_settings(bars: &BarsSettings) -> Self {
        let resolved = bars.resolve();
        let edge = |edge: BarEdge| EdgeView {
            on: bars.bar_on(edge),
            width: match edge {
                BarEdge::Left => bars.left.width.clone(),
                BarEdge::Right => bars.right.width.clone(),
                BarEdge::Top | BarEdge::Bottom => String::new(),
            },
            widgets: resolved
                .edge(edge)
                .iter()
                .map(|w| WidgetView {
                    widget: RowWidget::App {
                        kind: w.kind,
                        n: w.n,
                    },
                    length: w.length,
                })
                .collect(),
        };
        Self {
            edges: BarEdge::ORDER.map(edge),
            corners: BarCorner::ORDER.map(|c| bars.corner_owner(c)),
            next_toolbar: resolved.next_toolbar,
        }
    }

    /// 변 하나.
    pub fn edge(&self, edge: BarEdge) -> &EdgeView {
        &self.edges[edge_index(edge)]
    }

    /// 모서리를 가진 변.
    pub fn corner_owner(&self, corner: BarCorner) -> BarEdge {
        self.corners[corner_index(corner)]
    }

    /// `widget`이 어느 변에든 놓였는지(꺼진 바 포함, 정본 `placedAnywhere`).
    pub fn placed(&self, widget: &RowWidget) -> bool {
        self.edges
            .iter()
            .any(|e| e.widgets.iter().any(|w| &w.widget == widget))
    }
}

/// [`BarEdge::ORDER`]에서의 위치.
pub fn edge_index(edge: BarEdge) -> usize {
    match edge {
        BarEdge::Left => 0,
        BarEdge::Top => 1,
        BarEdge::Right => 2,
        BarEdge::Bottom => 3,
    }
}

/// [`BarCorner::ORDER`]에서의 위치.
pub fn corner_index(corner: BarCorner) -> usize {
    match corner {
        BarCorner::TopLeft => 0,
        BarCorner::TopRight => 1,
        BarCorner::BottomLeft => 2,
        BarCorner::BottomRight => 3,
    }
}

/// 열린 메뉴.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenMenu {
    AddWidget,
    /// 그 위젯 행의 Move to(위젯 정체).
    MoveTo(String),
}

/// 다음 패스에 키보드 포커스를 줄 컨트롤.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    /// 그 위치 행의 Move to 버튼.
    MoveTo(usize),
    AddWidget,
}

/// Bars 섹션의 창 상태. 초안이 아니다: Cancel·창 닫기·섹션 전환이 버린다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarsPaneState {
    /// 고른 변. 처음은 왼쪽(정본 `firstEdge`).
    pub edge: Option<BarEdge>,
    /// 열린 메뉴와 그 안의 활성 항목 위치.
    pub menu: Option<(OpenMenu, Option<usize>)>,
    /// 포커스를 가진 길이 입력의 글자. 키는 위젯 정체다.
    pub typed: Option<(String, String)>,
    /// 다음 패스에 포커스를 줄 컨트롤.
    pub focus: Option<FocusTarget>,
}

impl BarsPaneState {
    /// 고른 변.
    pub fn chosen(&self) -> BarEdge {
        self.edge.unwrap_or(BarEdge::Left)
    }

    /// 편집 중 글자, 열린 메뉴, 줄 포커스를 버린다. 고른 변은 남긴다.
    pub fn drop_editing(&mut self) {
        self.menu = None;
        self.typed = None;
        self.focus = None;
    }
}

/// 섹션이 돌려주는 조작. 변을 받지 않는 조작은 고른 변([`BarsPaneState::chosen`])에 적용한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarsAction {
    /// 모서리를 다른 변에게 준다.
    GiveCorner(BarCorner, BarEdge),
    SetOn(bool),
    SetWidth(&'static str),
    ChooseLength {
        row: usize,
        fill: bool,
    },
    /// 범위에 넣은 고정 길이.
    SetLength {
        row: usize,
        px: i64,
    },
    Swap {
        row: usize,
        with: usize,
    },
    MoveTo {
        row: usize,
        to: BarEdge,
    },
    Remove {
        row: usize,
    },
    /// 위젯을 끝에 놓는다. `None`은 플러그인 표본이라 아무것도 하지 않는다.
    Add(Option<WidgetKind>),
}

#[cfg(test)]
#[path = "bars_editor/tests.rs"]
mod tests;
