//! 직접 그리는 메뉴의 하위 메뉴 예제(시안 menu-body.jsx). 워크스페이스 행 메뉴의 일부를 본체와 같은 공용 본문으로 그린다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{MenuBody, MenuBodyItem};

use crate::catalog::spec::wrap_item;
use crate::catalog::widgets::dialog::{MenuCorner, MenuStart, MenuWindow};
use crate::i18n::t;

/// "카테고리로 이동" 행의 번호.
const MOVE: usize = 4;
const CATEGORIES: [&str; 3] = ["Workspaces", "Services", "Servers"];
const MANY: [&str; 14] = [
    "Project A",
    "Project B",
    "Project C",
    "Project D",
    "Project E",
    "Project F",
    "Project G",
    "Project H",
    "Project I",
    "Project J",
    "Project K",
    "Project L",
    "Project M",
    "Project N",
];
const LONG: [&str; 3] = [
    "Workspaces",
    "Customer deployments and the staging servers that mirror them",
    "Servers",
];

/// 카테고리 `targets`로 옮길 수 있는 워크스페이스 행의 메뉴.
fn workspace_menu(targets: &[&'static str]) -> Vec<MenuBodyItem<'static>> {
    let row = |key| MenuBodyItem::row(t(key), true);
    vec![
        row("context_menu.rename_title"),
        row("context_menu.move_up"),
        row("context_menu.move_down"),
        MenuBodyItem::Separator,
        MenuBodyItem::parent(
            t("workspace_category.move_to_category"),
            targets
                .iter()
                .map(|name| MenuBodyItem::row(name, true))
                .collect(),
        ),
        MenuBodyItem::Separator,
        row("workspace_category.new_category"),
        MenuBodyItem::Separator,
        row("context_menu.close_workspace"),
    ]
}

struct Sample {
    caption: &'static str,
    targets: &'static [&'static str],
    /// 창의 폭.
    width: f32,
    corner: MenuCorner,
    path: &'static [usize],
    open: usize,
}

const BASE: Sample = Sample {
    caption: "",
    targets: &CATEGORIES,
    width: 420.0,
    corner: MenuCorner::TopLeft,
    path: &[],
    open: 0,
};
/// 예제 창의 높이.
const HEIGHT: LogicalPx = LogicalPx(250.0);

const SAMPLES: [Sample; 9] = [
    Sample {
        caption: "opened by the pointer · the parent is the marked row",
        path: &[MOVE],
        open: 1,
        ..BASE
    },
    Sample {
        caption: "a row in the submenu is marked · the parent keeps the hover tint",
        path: &[MOVE, 1],
        open: 1,
        ..BASE
    },
    Sample {
        caption: "parent at rest · chevron at the right end",
        ..BASE
    },
    Sample {
        caption: "no other category · the parent is disabled and does not open",
        targets: &[],
        ..BASE
    },
    Sample {
        caption: "right edge · opens on the left",
        corner: MenuCorner::TopRight,
        path: &[MOVE, 0],
        open: 1,
        ..BASE
    },
    Sample {
        caption: "bottom edge · moves up to end inside the margin",
        corner: MenuCorner::BottomLeft,
        path: &[MOVE, 0],
        open: 1,
        ..BASE
    },
    Sample {
        caption: "14 categories · cut to the window, the rows scroll to the marked one",
        targets: &MANY,
        path: &[MOVE, 11],
        open: 1,
        ..BASE
    },
    Sample {
        caption: "window 240 wide · room on neither side, over the menu",
        width: 240.0,
        path: &[MOVE, 1],
        open: 1,
        ..BASE
    },
    Sample {
        caption: "a long name wraps at 320",
        targets: &LONG,
        width: 540.0,
        path: &[MOVE, 1],
        open: 1,
        ..BASE
    },
];

pub(super) fn draw(ui: &mut egui::Ui, theme: &Theme) {
    for sample in &SAMPLES {
        wrap_item(ui, |ui| sample.show(ui, theme));
    }
}

impl Sample {
    fn show(&self, ui: &mut egui::Ui, theme: &Theme) {
        let items = workspace_menu(self.targets);
        MenuWindow {
            caption: self.caption,
            size: egui::vec2(self.width, HEIGHT.value()),
            margin: theme.fallback_menu_edge_margin(),
            corner: self.corner,
            start: MenuStart {
                path: self.path,
                open: self.open,
            },
        }
        .show(ui, theme, &MenuBody::context(theme, &items));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 예제가 활성으로 두는 줄은 대상 카테고리를 하위 메뉴로 가진 부모다.
    #[test]
    fn the_marked_row_of_the_samples_opens_the_categories() {
        let menu = workspace_menu(&CATEGORIES);
        let MenuBodyItem::Row(parent) = &menu[MOVE] else {
            panic!("a row");
        };
        let labels: Vec<_> = parent
            .submenu
            .iter()
            .flatten()
            .map(|item| match item {
                MenuBodyItem::Row(row) => row.label,
                MenuBodyItem::Separator => "---",
            })
            .collect();
        assert_eq!(labels, CATEGORIES);
    }

    fn stage(ui: &mut egui::Ui, theme: &Theme) {
        use crate::catalog::spec::{StageVariant, stage};
        stage(ui, theme, StageVariant::Wrap, |ui| draw(ui, theme));
    }

    /// 예제마다 자기 하위 상자를 펼치고 예제끼리 위젯 ID가 겹치지 않는다.
    #[test]
    fn every_open_sample_draws_its_own_submenu() {
        for (name, theme) in crate::catalog::components::primitives::painted::mocha_latte() {
            let painted = crate::catalog::components::primitives::painted::paint(|ui| {
                stage(ui, &theme);
            });
            assert!(
                painted.id_clashes().is_empty(),
                "{name}: {:?}",
                painted.id_clashes()
            );
            for targets in [&CATEGORIES[..], &LONG] {
                let open = SAMPLES
                    .iter()
                    .filter(|s| s.open > 0 && s.targets.first() == targets.first())
                    .count();
                assert!(open > 0);
                assert_eq!(painted.count(targets[0]), open, "{name} {targets:?}");
            }
        }
    }

    /// 보이지 않는 자리에서 처음 그려졌어도, 스크롤해 다 보이면 긴 하위 메뉴가 활성 행을 보인다.
    #[test]
    fn a_sample_scrolled_into_view_shows_its_marked_row() {
        const ABOVE: LogicalPx = LogicalPx(5000.0);
        const BELOW: LogicalPx = LogicalPx(50000.0);
        let theme = tasty_themes::mocha_fallback();
        let sample = SAMPLES
            .iter()
            .find(|s| s.targets == MANY)
            .expect("a long list");
        let mut pass = 0;
        let painted = crate::catalog::components::primitives::painted::paint_passes(6, |ui| {
            // 앱의 테마처럼 스크롤이 바로 끝난다.
            ui.ctx()
                .global_style_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
            let offset = if pass < 2 { 4.0 } else { 1.0 } * ABOVE.value();
            pass += 1;
            egui::ScrollArea::vertical()
                .vertical_scroll_offset(offset)
                .show(ui, |ui| {
                    ui.add_space(ABOVE.value());
                    sample.show(ui, &theme);
                    ui.add_space(BELOW.value());
                });
        });
        let row = painted.texts.iter().find(|t| t.text == MANY[11]);
        let row = row.expect("the marked row").rect;
        let fill = theme.menu_bg().to_egui();
        let shown = painted.shapes.iter().any(|shape| {
            matches!(shape, egui::Shape::Rect(r) if r.fill == fill && r.rect.contains_rect(row))
        });
        assert!(shown, "{row:?} is outside every menu box");
    }
}
