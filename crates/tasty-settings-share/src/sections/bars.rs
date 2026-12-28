//! 바 배치. 저장값이 아니라 앱이 실제로 배치하는 결과([`BarsSettings::resolve`])를 옮긴다.

use std::collections::BTreeMap;

use tasty_account_doc::sections::{
    BarWidget as DocWidget, BarWidth, Bars, CornerOwner, Corners, SideBar, StripBar,
    WidgetLength as DocLength,
};
use tasty_settings::{
    BandSettings, BarEdge, BarSettings, BarWidget, BarWidgetSettings, BarsSettings, CornerSettings,
    ResolvedBars, WidgetKind, WidgetLength,
};

use super::{to_i64, to_u32};

pub(crate) fn to_doc(settings: &BarsSettings, repaired: &mut Vec<String>) -> Bars {
    let resolved = settings.resolve();
    let side = |bar: &BarSettings, edge| SideBar {
        on: bar.on,
        width: BarWidth::from_name(&bar.width).unwrap_or(BarWidth::Medium),
        widgets: widgets(&resolved, edge),
    };
    let strip = |bar: &BandSettings, edge| StripBar {
        on: bar.on,
        widgets: widgets(&resolved, edge),
    };
    let owner = |band| {
        if band {
            CornerOwner::Strip
        } else {
            CornerOwner::Side
        }
    };
    let [top_left, top_right, bottom_left, bottom_right] =
        settings.corners.held_by_bands().map(owner);
    let bars = Bars {
        next_toolbar: resolved.next_toolbar,
        left: side(&settings.left, BarEdge::Left),
        right: side(&settings.right, BarEdge::Right),
        top: strip(&settings.top, BarEdge::Top),
        bottom: strip(&settings.bottom, BarEdge::Bottom),
        corners: Corners {
            top_left,
            top_right,
            bottom_left,
            bottom_right,
        },
        toolbars: resolved
            .toolbars
            .iter()
            .map(|(n, items)| (to_u32(*n), items.clone()))
            .collect(),
    };
    if from_doc(&bars) != *settings {
        repaired.push("bars".to_owned());
    }
    bars
}

fn widgets(resolved: &ResolvedBars, edge: BarEdge) -> Vec<DocWidget> {
    resolved.edge(edge).iter().filter_map(widget).collect()
}

/// 해석을 거친 위젯은 모두 문서의 위젯 하나가 된다. 채우기는 워크스페이스에만 남고 도구 모음에는 번호가 있다.
fn widget(widget: &BarWidget) -> Option<DocWidget> {
    let px = match widget.length {
        WidgetLength::Px(px) => Some(to_u32(px)),
        WidgetLength::Fill => None,
    };
    Some(match widget.kind {
        WidgetKind::Workspaces => DocWidget::Workspaces {
            length: px.map_or(DocLength::Fill, DocLength::Px),
        },
        WidgetKind::Logo => DocWidget::Logo { length: px? },
        WidgetKind::Notifications => DocWidget::Notifications { length: px? },
        WidgetKind::Toolbar => DocWidget::Toolbar {
            n: to_u32(widget.n?),
            length: px?,
        },
    })
}

/// 문서의 배치를 저장하는 꼴로 바꾸고, 놓이지 않아 앱이 버리는 도구 모음의 경로를 `dropped`에 적는다. `defaulted`는
/// 문서에 없던 자리다.
pub(crate) fn apply(
    section: &Bars,
    settings: &mut BarsSettings,
    defaulted: &[String],
    dropped: &mut Vec<String>,
) {
    let mut bars = from_doc(section);
    take_app_defaults(&mut bars, defaulted);
    let kept: BTreeMap<String, Vec<String>> = bars
        .resolve()
        .toolbars
        .into_iter()
        .map(|(n, items)| (n.to_string(), items))
        .collect();
    dropped.extend(
        bars.toolbars
            .keys()
            .filter(|n| !kept.contains_key(*n))
            .map(|n| format!("bars.toolbars.{n}")),
    );
    bars.toolbars = kept;
    *settings = bars;
}

/// 문서 읽기가 채우는 기본 배치에는 계정 항목이 없어 앱의 기본값과 다르다. 문서에 없던 자리는 앱의 기본값으로 채운다.
fn take_app_defaults(bars: &mut BarsSettings, defaulted: &[String]) {
    let lacks = |path: &str| defaulted.iter().any(|found| found == path);
    let default = BarsSettings::default();
    if lacks("bars.left") || lacks("bars.left.widgets") {
        bars.left.widgets = default.left.widgets;
    }
    if lacks("bars.toolbars") {
        bars.toolbars = default.toolbars;
    }
}

fn from_doc(section: &Bars) -> BarsSettings {
    let side = |bar: &SideBar| BarSettings {
        on: bar.on,
        width: bar.width.as_str().to_owned(),
        widgets: bar.widgets.iter().map(setting).collect(),
    };
    let strip = |bar: &StripBar| BandSettings {
        on: bar.on,
        widgets: bar.widgets.iter().map(setting).collect(),
    };
    let corner = |owner, strip: &str, side: &str| match owner {
        CornerOwner::Strip => strip.to_owned(),
        CornerOwner::Side => side.to_owned(),
    };
    BarsSettings {
        next_toolbar: section.next_toolbar,
        left: side(&section.left),
        right: side(&section.right),
        top: strip(&section.top),
        bottom: strip(&section.bottom),
        corners: CornerSettings {
            top_left: corner(section.corners.top_left, "top", "left"),
            top_right: corner(section.corners.top_right, "top", "right"),
            bottom_left: corner(section.corners.bottom_left, "bottom", "left"),
            bottom_right: corner(section.corners.bottom_right, "bottom", "right"),
        },
        toolbars: section
            .toolbars
            .iter()
            .map(|(n, items)| (n.to_string(), items.clone()))
            .collect(),
    }
}

fn setting(widget: &DocWidget) -> BarWidgetSettings {
    let px = |length: u32| WidgetLength::Px(length.into());
    match *widget {
        DocWidget::Logo { length } => BarWidgetSettings::new(WidgetKind::Logo, px(length)),
        DocWidget::Workspaces { length } => BarWidgetSettings::new(
            WidgetKind::Workspaces,
            match length {
                DocLength::Px(length) => px(length),
                DocLength::Fill => WidgetLength::Fill,
            },
        ),
        DocWidget::Notifications { length } => {
            BarWidgetSettings::new(WidgetKind::Notifications, px(length))
        }
        DocWidget::Toolbar { n, length } => BarWidgetSettings {
            n: Some(to_i64(n)),
            ..BarWidgetSettings::new(WidgetKind::Toolbar, px(length))
        },
    }
}
