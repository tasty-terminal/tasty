//! 네 변의 위젯 목록과 도구 모음 항목의 해석. 디스크 정규화([`BarsSettings::normalize_bars`])와 읽는 쪽(배치·그리기·
//! 메뉴 추적·설정 창)이 같은 함수([`BarsSettings::resolve`])를 쓴다.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    BarWidget, BarWidgetSettings, BarsSettings, LengthSetting, TOOLBAR_NUMBER_MAX,
    WIDGET_LENGTH_MAX, WidgetKind, WidgetLength,
};

/// 바가 서는 변. [`BarEdge::ORDER`]가 한 번만 놓는 위젯과 도구 모음 번호의 중복을 정리하는 순서다(정본
/// `EDGES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarEdge {
    Left,
    Top,
    Right,
    Bottom,
}

impl BarEdge {
    /// 중복 정리 순서: 왼쪽 → 위 → 오른쪽 → 아래.
    pub const ORDER: [Self; 4] = [Self::Left, Self::Top, Self::Right, Self::Bottom];

    /// 사이드바(세로 바)인지.
    pub fn down(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// 설정 파일의 변 이름.
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }
}

/// 해석된 네 변과 도구 모음.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedBars {
    pub left: Vec<BarWidget>,
    pub top: Vec<BarWidget>,
    pub right: Vec<BarWidget>,
    pub bottom: Vec<BarWidget>,
    /// 놓인 도구 모음 번호 중 파일에 목록이 있는 것의 항목 id(중복 없이, 모르는 id 포함). 목록이 없는 번호는 빈
    /// 목록으로 읽는다([`Self::items`]).
    pub toolbars: BTreeMap<i32, Vec<String>>,
    /// 다음에 줄 도구 모음 번호. `i32::MAX + 1`이면 소진이다.
    pub next_toolbar: i64,
}

impl ResolvedBars {
    /// 변 하나의 위젯 목록.
    pub fn edge(&self, edge: BarEdge) -> &[BarWidget] {
        match edge {
            BarEdge::Left => &self.left,
            BarEdge::Top => &self.top,
            BarEdge::Right => &self.right,
            BarEdge::Bottom => &self.bottom,
        }
    }

    /// 도구 모음 `n`의 항목 id. 목록이 없으면 빈 목록이다.
    pub fn items(&self, n: i32) -> &[String] {
        self.toolbars.get(&n).map_or(&[], Vec::as_slice)
    }

    /// `kind`가 어느 변에든 놓였는지. 꺼진 바에 놓인 것도 놓인 것이다(정본 `placedAnywhere`).
    pub fn placed(&self, kind: WidgetKind) -> bool {
        BarEdge::ORDER
            .iter()
            .any(|edge| self.edge(*edge).iter().any(|w| w.kind == kind))
    }
}

/// 항목 하나의 길이. `"fill"`은 사이드바의 워크스페이스만 유효하고, 정수는 1 이상이며 상한 위는 상한이다. 그 밖은
/// 그 축의 시작 길이다.
fn resolve_length(kind: WidgetKind, down: bool, setting: Option<&LengthSetting>) -> WidgetLength {
    match setting {
        Some(LengthSetting::Px(px)) if *px >= 1 => WidgetLength::Px((*px).min(WIDGET_LENGTH_MAX)),
        Some(LengthSetting::Word(word))
            if word == "fill" && kind == WidgetKind::Workspaces && down =>
        {
            WidgetLength::Fill
        }
        _ => kind.start_length(down),
    }
}

/// `[bars.toolbars]`의 키를 번호로 읽는다. 앞자리 0·부호·공백이 없는 10진 표기의 1 ~ `i32::MAX`만 번호다.
fn toolbar_key(key: &str) -> Option<i32> {
    let canonical =
        !key.is_empty() && !key.starts_with('0') && key.bytes().all(|b| b.is_ascii_digit());
    if !canonical {
        return None;
    }
    key.parse::<i64>()
        .ok()
        .filter(|n| (1..=TOOLBAR_NUMBER_MAX).contains(n))
        .and_then(|n| i32::try_from(n).ok())
}

impl BarsSettings {
    fn edge_settings(&self, edge: BarEdge) -> &[BarWidgetSettings] {
        match edge {
            BarEdge::Left => &self.left.widgets,
            BarEdge::Top => &self.top.widgets,
            BarEdge::Right => &self.right.widgets,
            BarEdge::Bottom => &self.bottom.widgets,
        }
    }

    /// 네 변의 유효 위젯 목록과 도구 모음 항목. 켜짐과 무관하게 변 순서([`BarEdge::ORDER`])와 목록 순서로 본다.
    ///
    /// - 모르는 종류는 버리고, 워크스페이스는 사이드바에만 남긴다.
    /// - 한 번만 놓는 종류(로고·워크스페이스·알림)와 같은 번호의 도구 모음은 첫 것만 남긴다.
    /// - 도구 모음 번호는 두 차례로 정한다. 먼저 유효한 번호를 가진 도구 모음이 번호를 확정하고, `next_toolbar`를
    ///   1 이상·놓인 번호의 최댓값 + 1 이상으로 올린 뒤 번호가 없거나 범위 밖인 도구 모음에 차례로 새 번호(빈 목록)를
    ///   준다. 번호가 소진되면 그 도구 모음은 버린다.
    /// - `[bars.toolbars]`는 정규 표기 키 중 놓인 번호(첫 차례)만 남기고 목록 안 중복 id는 첫 것만 둔다. 모르는
    ///   id는 그대로 둔다.
    pub fn resolve(&self) -> ResolvedBars {
        let mut seen_once: Vec<WidgetKind> = Vec::new();
        let mut numbered: BTreeSet<i32> = BTreeSet::new();
        // 변마다 (위젯, 번호를 새로 받을 도구 모음인지).
        let mut lists: [Vec<(BarWidget, bool)>; 4] = Default::default();
        for (slot, edge) in BarEdge::ORDER.into_iter().enumerate() {
            let down = edge.down();
            for item in self.edge_settings(edge) {
                let Some(kind) = WidgetKind::from_name(&item.kind) else {
                    continue;
                };
                if kind == WidgetKind::Workspaces && !down {
                    continue;
                }
                if kind.placed_once() {
                    if seen_once.contains(&kind) {
                        continue;
                    }
                    seen_once.push(kind);
                }
                let length = resolve_length(kind, down, item.length.as_ref());
                let mut n = None;
                let mut pending = false;
                if kind == WidgetKind::Toolbar {
                    match item
                        .n
                        .filter(|n| (1..=TOOLBAR_NUMBER_MAX).contains(n))
                        .and_then(|n| i32::try_from(n).ok())
                    {
                        Some(valid) => {
                            if !numbered.insert(valid) {
                                continue;
                            }
                            n = Some(valid);
                        }
                        None => pending = true,
                    }
                }
                lists[slot].push((BarWidget { kind, length, n }, pending));
            }
        }

        let exhausted = TOOLBAR_NUMBER_MAX + 1;
        let highest = numbered.last().map_or(0, |n| i64::from(*n));
        let mut next_toolbar = self.next_toolbar.max(1).max(highest + 1).min(exhausted);
        let mut resolved: [Vec<BarWidget>; 4] = Default::default();
        for (slot, list) in lists.into_iter().enumerate() {
            for (mut widget, pending) in list {
                if pending {
                    if next_toolbar >= exhausted {
                        continue;
                    }
                    widget.n = i32::try_from(next_toolbar).ok();
                    next_toolbar += 1;
                }
                resolved[slot].push(widget);
            }
        }

        let toolbars = self
            .toolbars
            .iter()
            .filter_map(|(key, items)| {
                let n = toolbar_key(key).filter(|n| numbered.contains(n))?;
                let mut kept: Vec<String> = Vec::with_capacity(items.len());
                for id in items {
                    if !kept.contains(id) {
                        kept.push(id.clone());
                    }
                }
                Some((n, kept))
            })
            .collect();

        let [left, top, right, bottom] = resolved;
        ResolvedBars {
            left,
            top,
            right,
            bottom,
            toolbars,
            next_toolbar,
        }
    }

    /// 네 변의 위젯 목록, 도구 모음 항목, 다음 번호, 모서리를 디스크에 쓸 꼴로 고친다. 목록은 [`Self::resolve`]의
    /// 결과(길이와 번호를 채운 꼴)다.
    pub(crate) fn normalize_bars(&mut self, changed: &mut bool) {
        let resolved = self.resolve();
        for edge in BarEdge::ORDER {
            let fixed: Vec<BarWidgetSettings> =
                resolved.edge(edge).iter().map(BarWidget::setting).collect();
            let current = match edge {
                BarEdge::Left => &mut self.left.widgets,
                BarEdge::Top => &mut self.top.widgets,
                BarEdge::Right => &mut self.right.widgets,
                BarEdge::Bottom => &mut self.bottom.widgets,
            };
            if fixed != *current {
                tracing::warn!(
                    "invalid bars.{}.widgets {:?} → {:?}",
                    edge.name(),
                    current,
                    fixed
                );
                *current = fixed;
                *changed = true;
            }
        }
        let toolbars: BTreeMap<String, Vec<String>> = resolved
            .toolbars
            .iter()
            .map(|(n, items)| (n.to_string(), items.clone()))
            .collect();
        if toolbars != self.toolbars {
            tracing::warn!("invalid bars.toolbars {:?} → {:?}", self.toolbars, toolbars);
            self.toolbars = toolbars;
            *changed = true;
        }
        if resolved.next_toolbar != self.next_toolbar {
            tracing::warn!(
                "invalid bars.next_toolbar {} → {}",
                self.next_toolbar,
                resolved.next_toolbar
            );
            self.next_toolbar = resolved.next_toolbar;
            *changed = true;
        }
        self.corners.normalize(changed);
    }
}

#[cfg(test)]
#[path = "tests/resolve_tests.rs"]
mod tests;
