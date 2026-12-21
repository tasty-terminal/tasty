//! 설정 창 Bars 섹션의 조작(정본 `settings_bars.jsx` `BarsPane`). 조작마다 지금 값을 [`BarsSettings::resolve`]로
//! 읽고, 해석 결과에 조작 하나를 적용해 네 변의 목록·도구 모음 항목·다음 번호를 디스크 꼴로 다시 쓴다. 조작하지
//! 않은 표는 손대지 않는다.
//!
//! 가로 바(상·하)의 시작 길이는 표 길이와 내용 길이 중 큰 값이다. 내용 길이는 글꼴이 있는 쪽(설정 창)이
//! 재서 넘긴다([`ContentLength`]).

use super::{
    BarEdge, BarWidget, BarsSettings, ResolvedBars, WIDGET_LENGTH_MAX, WidgetKind, WidgetLength,
};

/// 고정 길이 입력의 범위(UI 배율 1의 px, 정본 `LengthInput`).
pub const WIDGET_LENGTH_MIN: i64 = 1;

/// 위젯 하나의 가로 내용 길이(UI 배율 1의 논리 px)를 재는 함수. 종류와 도구 모음이면 그 항목 id를 받는다.
pub type ContentLength<'a> = &'a dyn Fn(WidgetKind, &[String]) -> f32;

/// 재지 않는 쪽(시험, 글꼴 없는 호출부)의 내용 길이: 언제나 0이라 표 길이가 시작 길이다.
pub fn no_content(_: WidgetKind, _: &[String]) -> f32 {
    0.0
}

/// 두 바가 만나는 모서리(정본 `CORNERS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl BarCorner {
    /// 그리는 순서(정본 `Object.keys(CORNERS)`): 왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래.
    pub const ORDER: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    /// 이 모서리에서 만나는 (상·하 바, 사이드바).
    pub fn edges(self) -> (BarEdge, BarEdge) {
        match self {
            Self::TopLeft => (BarEdge::Top, BarEdge::Left),
            Self::TopRight => (BarEdge::Top, BarEdge::Right),
            Self::BottomLeft => (BarEdge::Bottom, BarEdge::Left),
            Self::BottomRight => (BarEdge::Bottom, BarEdge::Right),
        }
    }
}

/// 위젯을 어느 바에 놓을 수 없는 이유(정본 `reasonFor`·Add widget의 이유).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceRefusal {
    /// 대상 바가 꺼졌다(`reason_bar_off`).
    BarOff,
    /// 워크스페이스는 사이드바에만 선다(`reason_sidebars_only`).
    SidebarsOnly,
    /// 한 번만 놓는 위젯이 이미 어느 바에 있다(`reason_placed`).
    Placed,
}

/// 길이 고르기(정본 Length Select).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthChoice {
    /// 남은 길이를 채운다. 사이드바의 워크스페이스만 고를 수 있다.
    Fill,
    /// 고정 길이. 고르면 그 축의 고정 시작 길이에서 시작한다.
    Fixed,
}

/// 값을 고정 길이 범위(1 ~ [`WIDGET_LENGTH_MAX`])에 넣는다. 9000은 8192, 0은 1이다(정본 `clampLength`).
pub fn clamp_length(px: i64) -> i64 {
    px.clamp(WIDGET_LENGTH_MIN, WIDGET_LENGTH_MAX)
}

/// 고정 길이로 고를 때의 시작 px. 워크스페이스는 사이드바에서 240이다(정본 `START_LENGTH.workspaces.down`). 다른
/// 종류는 [`start_length`]와 같다.
pub fn fixed_start(
    kind: WidgetKind,
    edge: BarEdge,
    content: ContentLength<'_>,
    items: &[String],
) -> i64 {
    match start_length(kind, edge, content, items) {
        WidgetLength::Px(px) => px,
        WidgetLength::Fill => 240,
    }
}

/// 새로 놓거나 상·하 바로 옮기거나 상·하 바에서 사이드바로 옮긴 위젯의 시작 길이. 세로는 표 길이다. 가로의
/// 로고·알림·도구 모음은 표 길이와 내용 길이(4px로 올림) 중 큰 값이다. 워크스페이스는 채우기다.
pub fn start_length(
    kind: WidgetKind,
    edge: BarEdge,
    content: ContentLength<'_>,
    items: &[String],
) -> WidgetLength {
    let table = kind.start_length(edge.down());
    match table {
        WidgetLength::Px(px) if !edge.down() => {
            let measured = content(kind, items).max(0.0);
            let rounded = ((measured / 4.0).ceil() as i64).saturating_mul(4);
            WidgetLength::Px(clamp_length(px.max(rounded)))
        }
        other => other,
    }
}

/// 위젯을 `to`로 옮길 수 없는 이유. 대상 바가 꺼졌는지를 먼저 본다(정본 `reasonFor`). `kind`가 `None`이면 앱이
/// 모르는 위젯(갤러리의 플러그인 표본)이라 바 켜짐만 본다.
pub fn move_refusal(kind: Option<WidgetKind>, to_on: bool, to: BarEdge) -> Option<PlaceRefusal> {
    if !to_on {
        return Some(PlaceRefusal::BarOff);
    }
    (kind == Some(WidgetKind::Workspaces) && !to.down()).then_some(PlaceRefusal::SidebarsOnly)
}

/// 위젯을 `edge`에 새로 놓을 수 없는 이유(정본 Add widget). 워크스페이스는 상·하 바에 막히고, 한 번만 놓는 종류는
/// 어디든 놓였으면(`placed`) 막힌다. 도구 모음은 언제나 놓을 수 있다. 바가 꺼진 경우는 버튼 자체가 비활성이라 여기서
/// 보지 않는다.
pub fn add_refusal(kind: Option<WidgetKind>, edge: BarEdge, placed: bool) -> Option<PlaceRefusal> {
    if kind == Some(WidgetKind::Workspaces) && !edge.down() {
        return Some(PlaceRefusal::SidebarsOnly);
    }
    let once = kind.is_none_or(WidgetKind::placed_once);
    (once && placed).then_some(PlaceRefusal::Placed)
}

impl BarsSettings {
    /// 변 하나의 바가 켜졌는지.
    pub fn bar_on(&self, edge: BarEdge) -> bool {
        match edge {
            BarEdge::Left => self.left.on,
            BarEdge::Right => self.right.on,
            BarEdge::Top => self.top.on,
            BarEdge::Bottom => self.bottom.on,
        }
    }

    /// 바를 켜거나 끈다. 위젯은 그대로 남는다. 다른 편집처럼 해석한 목록을 디스크 꼴로 함께 쓴다.
    pub fn set_bar_on(&mut self, edge: BarEdge, on: bool) {
        self.write_resolved(&self.resolve());
        match edge {
            BarEdge::Left => self.left.on = on,
            BarEdge::Right => self.right.on = on,
            BarEdge::Top => self.top.on = on,
            BarEdge::Bottom => self.bottom.on = on,
        }
    }

    /// 사이드바의 폭 단계를 바꾼다. 상·하 바에는 폭이 없어 무시한다. 바꾸면 해석한 목록을 디스크 꼴로 함께 쓴다.
    pub fn set_sidebar_width(&mut self, edge: BarEdge, step: &str) {
        if !edge.down() {
            return;
        }
        self.write_resolved(&self.resolve());
        if edge == BarEdge::Left {
            self.left.width = step.to_string();
        } else {
            self.right.width = step.to_string();
        }
    }

    /// 모서리를 가진 변. 모르는 값은 기본(사이드바)으로 읽는다.
    pub fn corner_owner(&self, corner: BarCorner) -> BarEdge {
        let held = self.corners.held_by_bands();
        let (band, side) = corner.edges();
        let index = BarCorner::ORDER
            .iter()
            .position(|c| *c == corner)
            .unwrap_or(0);
        if held[index] { band } else { side }
    }

    /// 모서리를 `owner`에게 준다. 그 모서리에서 만나지 않는 변이면 무시한다. 주면 해석한 목록을 디스크 꼴로 함께 쓴다.
    pub fn set_corner(&mut self, corner: BarCorner, owner: BarEdge) {
        let (band, side) = corner.edges();
        if owner != band && owner != side {
            return;
        }
        self.write_resolved(&self.resolve());
        let slot = match corner {
            BarCorner::TopLeft => &mut self.corners.top_left,
            BarCorner::TopRight => &mut self.corners.top_right,
            BarCorner::BottomLeft => &mut self.corners.bottom_left,
            BarCorner::BottomRight => &mut self.corners.bottom_right,
        };
        *slot = owner.name().to_string();
    }

    /// `kind`를 `to`로 옮길 수 없는 이유([`move_refusal`]).
    pub fn move_refusal(&self, kind: WidgetKind, to: BarEdge) -> Option<PlaceRefusal> {
        move_refusal(Some(kind), self.bar_on(to), to)
    }

    /// `kind`를 `edge`에 새로 놓을 수 없는 이유([`add_refusal`]).
    pub fn add_refusal(&self, edge: BarEdge, kind: WidgetKind) -> Option<PlaceRefusal> {
        add_refusal(Some(kind), edge, self.resolve().placed(kind))
    }

    /// 변 하나의 `i`번째와 `j`번째 위젯을 맞바꾼다.
    pub fn swap_widgets(&mut self, edge: BarEdge, i: usize, j: usize) {
        let mut resolved = self.resolve();
        let list = edge_mut(&mut resolved, edge);
        if i < list.len() && j < list.len() && i != j {
            list.swap(i, j);
            self.write_resolved(&resolved);
        }
    }

    /// `edge`의 `i`번째 위젯을 `to`의 끝으로 옮긴다. 상·하 바로 가면 어느 바에서 왔든 가로 시작 길이(표 길이와 잰
    /// 내용 길이 중 큰 값)에서 다시 시작한다. 사이드바로 가면 채우기는 채우기로 남고, 사이드바에서 온 고정 길이는
    /// 지키며, 상·하 바에서 왔으면 세로 시작 길이다(정본 `moveTo`). 놓을 수 없으면 아무것도 하지 않는다.
    pub fn move_widget_to(
        &mut self,
        edge: BarEdge,
        i: usize,
        to: BarEdge,
        content: ContentLength<'_>,
    ) -> bool {
        let mut resolved = self.resolve();
        let Some(widget) = resolved.edge(edge).get(i).copied() else {
            return false;
        };
        if to == edge || self.move_refusal(widget.kind, to).is_some() {
            return false;
        }
        let items = widget
            .n
            .map(|n| resolved.items(n).to_vec())
            .unwrap_or_default();
        let length = match widget.length {
            WidgetLength::Fill if to.down() => WidgetLength::Fill,
            px @ WidgetLength::Px(_) if to.down() && edge.down() => px,
            _ => start_length(widget.kind, to, content, &items),
        };
        edge_mut(&mut resolved, edge).remove(i);
        edge_mut(&mut resolved, to).push(BarWidget { length, ..widget });
        self.write_resolved(&resolved);
        true
    }

    /// `edge`의 끝에 `kind`를 놓는다. 도구 모음은 다음 번호를 받고 빈 항목 목록으로 시작한다. 바가 꺼졌거나 놓을 수
    /// 없거나 번호가 소진됐으면 아무것도 하지 않는다. 놓았으면 그 위젯을 돌려준다.
    pub fn add_widget(
        &mut self,
        edge: BarEdge,
        kind: WidgetKind,
        content: ContentLength<'_>,
    ) -> Option<BarWidget> {
        if !self.bar_on(edge) || self.add_refusal(edge, kind).is_some() {
            return None;
        }
        let mut resolved = self.resolve();
        let n = if kind == WidgetKind::Toolbar {
            let n = i32::try_from(resolved.next_toolbar).ok()?;
            resolved.next_toolbar += 1;
            resolved.toolbars.insert(n, Vec::new());
            Some(n)
        } else {
            None
        };
        let widget = BarWidget {
            kind,
            length: start_length(kind, edge, content, &[]),
            n,
        };
        edge_mut(&mut resolved, edge).push(widget);
        self.write_resolved(&resolved);
        Some(widget)
    }

    /// `edge`의 `i`번째 위젯을 지운다. 도구 모음이면 그 번호의 항목도 지운다(다시 놓으면 새 번호, 빈 목록).
    pub fn remove_widget(&mut self, edge: BarEdge, i: usize) {
        let mut resolved = self.resolve();
        let list = edge_mut(&mut resolved, edge);
        if i >= list.len() {
            return;
        }
        let widget = list.remove(i);
        if let Some(n) = widget.n {
            resolved.toolbars.remove(&n);
        }
        self.write_resolved(&resolved);
    }

    /// `edge`의 `i`번째 위젯 길이를 바꾼다. 정수는 범위에 넣고, 채우기는 사이드바의 워크스페이스에만 쓴다.
    pub fn set_widget_length(&mut self, edge: BarEdge, i: usize, length: WidgetLength) {
        let mut resolved = self.resolve();
        let Some(widget) = edge_mut(&mut resolved, edge).get_mut(i) else {
            return;
        };
        let length = match length {
            WidgetLength::Px(px) => WidgetLength::Px(clamp_length(px)),
            WidgetLength::Fill if widget.kind == WidgetKind::Workspaces && edge.down() => {
                WidgetLength::Fill
            }
            WidgetLength::Fill => return,
        };
        if widget.length != length {
            widget.length = length;
            self.write_resolved(&resolved);
        }
    }

    /// 길이 고르기. 고정을 고르면 그 축의 고정 시작 길이다(정본 Length Select `onChange`). 이미 그 꼴이면 그대로다.
    pub fn choose_widget_length(
        &mut self,
        edge: BarEdge,
        i: usize,
        choice: LengthChoice,
        content: ContentLength<'_>,
    ) {
        let resolved = self.resolve();
        let Some(widget) = resolved.edge(edge).get(i).copied() else {
            return;
        };
        let length = match (choice, widget.length) {
            (LengthChoice::Fill, WidgetLength::Fill)
            | (LengthChoice::Fixed, WidgetLength::Px(_)) => {
                return;
            }
            (LengthChoice::Fill, _) => WidgetLength::Fill,
            (LengthChoice::Fixed, _) => {
                let items = widget
                    .n
                    .map(|n| resolved.items(n).to_vec())
                    .unwrap_or_default();
                WidgetLength::Px(fixed_start(widget.kind, edge, content, &items))
            }
        };
        self.set_widget_length(edge, i, length);
    }

    /// 도구 모음 `n`의 `i`번째와 `j`번째 항목을 맞바꾼다(설정 창 Toolbars). 모르는 id도 저장 목록 자리로 다룬다.
    pub fn swap_toolbar_items(&mut self, n: i32, i: usize, j: usize) {
        let mut resolved = self.resolve();
        let Some(items) = placed_items_mut(&mut resolved, n) else {
            return;
        };
        if i < items.len() && j < items.len() && i != j {
            items.swap(i, j);
            self.write_resolved(&resolved);
        }
    }

    /// 도구 모음 `n`의 `i`번째 항목을 지운다.
    pub fn remove_toolbar_item(&mut self, n: i32, i: usize) {
        let mut resolved = self.resolve();
        let Some(items) = placed_items_mut(&mut resolved, n) else {
            return;
        };
        if i < items.len() {
            items.remove(i);
            self.write_resolved(&resolved);
        }
    }

    /// 도구 모음 `n`의 끝에 항목 `id`를 더한다. 놓이지 않은 번호이거나 그 도구 모음에 이미 있으면 아무것도 하지
    /// 않고 거짓이다(정본 `reason_in_toolbar`, 같은 항목은 한 도구 모음 안에서만 막는다).
    pub fn add_toolbar_item(&mut self, n: i32, id: &str) -> bool {
        let mut resolved = self.resolve();
        let Some(items) = placed_items_mut(&mut resolved, n) else {
            return false;
        };
        if items.iter().any(|x| x == id) {
            return false;
        }
        items.push(id.to_string());
        self.write_resolved(&resolved);
        true
    }

    /// 해석 결과의 네 변 목록·도구 모음 항목·다음 번호를 디스크 꼴로 쓰고, 모르는 폭 단계·모서리 값을 기본으로
    /// 고친다(설정 정규화와 같은 규칙). 켬은 그대로다.
    fn write_resolved(&mut self, resolved: &ResolvedBars) {
        // 고쳤는지는 편집이 묻지 않는다. 초안은 편집이 성공한 뒤 그대로 쓰인다.
        let mut fixed = false;
        for (label, width) in [
            ("bars.left.width", &mut self.left.width),
            ("bars.right.width", &mut self.right.width),
        ] {
            crate::normalize_choice(
                width,
                crate::bars::SIDEBAR_WIDTH_CHOICES,
                "medium",
                label,
                &mut fixed,
            );
        }
        self.corners.normalize(&mut fixed);
        for edge in BarEdge::ORDER {
            let list = resolved.edge(edge).iter().map(BarWidget::setting).collect();
            match edge {
                BarEdge::Left => self.left.widgets = list,
                BarEdge::Top => self.top.widgets = list,
                BarEdge::Right => self.right.widgets = list,
                BarEdge::Bottom => self.bottom.widgets = list,
            }
        }
        self.toolbars = resolved
            .toolbars
            .iter()
            .map(|(n, items)| (n.to_string(), items.clone()))
            .collect();
        self.next_toolbar = resolved.next_toolbar;
    }
}

impl ResolvedBars {
    /// 놓인 도구 모음과 그 변, 번호 순서(정본 `toolbarPlaces`). 꺼진 바에 놓인 것도 든다.
    pub fn placed_toolbars(&self) -> Vec<(i32, BarEdge)> {
        let mut out: Vec<(i32, BarEdge)> = BarEdge::ORDER
            .iter()
            .flat_map(|edge| {
                self.edge(*edge)
                    .iter()
                    .filter_map(move |w| w.n.map(|n| (n, *edge)))
            })
            .collect();
        out.sort_by_key(|(n, _)| *n);
        out
    }
}

/// 놓인 도구 모음 `n`의 항목 목록. 목록 키가 없던 번호는 빈 목록을 만든다. 놓이지 않은 번호는 `None`이다.
fn placed_items_mut(resolved: &mut ResolvedBars, n: i32) -> Option<&mut Vec<String>> {
    if !resolved.placed_toolbars().iter().any(|(k, _)| *k == n) {
        return None;
    }
    Some(resolved.toolbars.entry(n).or_default())
}

fn edge_mut(resolved: &mut ResolvedBars, edge: BarEdge) -> &mut Vec<BarWidget> {
    match edge {
        BarEdge::Left => &mut resolved.left,
        BarEdge::Top => &mut resolved.top,
        BarEdge::Right => &mut resolved.right,
        BarEdge::Bottom => &mut resolved.bottom,
    }
}

#[cfg(test)]
#[path = "tests/edit_tests.rs"]
mod tests;
