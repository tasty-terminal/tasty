//! Tasty가 직접 그리는 우클릭 메뉴의 예제(시안 fallback-menu.jsx의 FILE_MENU와 MORE_MENU). 본체와 같은 공용 본문으로
//! 그린다. OS 메뉴를 열 수 없는 곳과, 모든 OS의 WebView·플러그인 surface에서 이 메뉴가 열린다.

use tasty_egui_theme::overlay_edge::BoxEdge;
use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;
use tasty_ui_widgets::{MenuBody, MenuBodyItem, MenuBodyRow};

use super::shortcut_parts;
use crate::catalog::icons::{EXTERNAL, FOLDER_OPEN, MockGlyph};
use crate::catalog::widgets::dialog as kit;
use crate::i18n::t;

/// 메뉴 한 줄.
enum Line {
    /// 라벨과 단축키 설정 키.
    Keyed(&'static str, &'static str),
    /// 아이콘과 라벨.
    Icon(MockGlyph, &'static str),
    Plain(&'static str),
    /// 꺼진 행의 라벨, 단축키 설정 키, 이유.
    Off(&'static str, &'static str, &'static str),
    Sep,
}

/// 탐색기의 로컬 파일 하나.
fn file_menu() -> Vec<Line> {
    vec![
        Line::Keyed(t("explorer.context_menu.copy_path"), "copy_path"),
        Line::Keyed(t("explorer.context_menu.copy_files"), "copy"),
        Line::Keyed(t("explorer.context_menu.cut"), "cut"),
        Line::Keyed(t("explorer.context_menu.rename"), "explorer_rename"),
        Line::Sep,
        Line::Keyed(t("explorer.context_menu.delete"), "explorer_trash"),
        Line::Sep,
        Line::Icon(EXTERNAL, t("explorer.context_menu.open_in_system")),
        Line::Icon(FOLDER_OPEN, t("explorer.context_menu.reveal_files")),
        Line::Sep,
        Line::Plain(t("explorer.context_menu.properties")),
    ]
}

/// 탐색기의 더 보기 메뉴. 파일 작업이 진행 중이라 실행 취소와 다시 실행이 꺼져 있다.
fn more_menu() -> Vec<Line> {
    let busy = t("explorer.menu.history_busy");
    vec![
        Line::Off(t("explorer.menu.undo_none"), "explorer_undo", busy),
        Line::Off(t("explorer.menu.redo_none"), "explorer_redo", busy),
        Line::Sep,
        Line::Plain(t("explorer.menu.show_in_folder")),
    ]
}

/// 설명, 항목, 처음 활성인 행.
type Sample = (&'static str, fn() -> Vec<Line>, &'static [usize]);

const SAMPLES: [Sample; 2] = [
    (
        "Explorer file menu · active: Show in File Manager",
        file_menu,
        &[8],
    ),
    (
        "Explorer more menu · disabled rows · reason on hover",
        more_menu,
        &[],
    ),
];

pub(super) fn draw(ui: &mut egui::Ui, theme: &Theme) {
    for (caption, build, active) in SAMPLES {
        ui.push_id(caption, |ui| {
            ui.vertical(|ui| {
                ui.label(caption);
                let lines: Vec<_> = build().into_iter().map(Drawn::new).collect();
                let items: Vec<_> = lines.iter().map(Drawn::item).collect();
                let body = MenuBody::context(theme, &items);
                let size = body.size(ui.ctx(), theme, egui::Vec2::INFINITY);
                kit::frame_card_menu_edge(ui, theme, LogicalPx(size.x), BoxEdge::NORMAL, |ui| {
                    let start = kit::MenuStart {
                        path: active,
                        open: 0,
                    };
                    kit::menu_body(ui, theme, &body, size, start);
                });
            });
        });
    }
}

/// 단축키 문구를 푼 줄.
struct Drawn {
    line: Line,
    keys: Vec<String>,
}

impl Drawn {
    fn new(line: Line) -> Self {
        let keys = match &line {
            Line::Keyed(_, field) | Line::Off(_, field, _) => shortcut_parts(field),
            _ => None,
        };
        Self {
            line,
            keys: keys.unwrap_or_default(),
        }
    }

    fn item(&self) -> MenuBodyItem<'_> {
        let (label, icon, tooltip) = match &self.line {
            Line::Keyed(label, _) | Line::Plain(label) => (*label, None, None),
            Line::Icon(glyph, label) => (*label, Some(*glyph), None),
            Line::Off(label, _, reason) => (*label, None, Some(*reason)),
            Line::Sep => return MenuBodyItem::Separator,
        };
        MenuBodyItem::Row(MenuBodyRow {
            id: None,
            label,
            keys: self.keys.iter().map(String::as_str).collect(),
            icon: icon.map(|glyph| -> tasty_ui_widgets::MenuIconPainter<'_> {
                Box::new(move |ui, rect, color| {
                    glyph.image(rect.height(), color).paint_at(ui, rect);
                })
            }),
            enabled: tooltip.is_none(),
            tooltip,
            submenu: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시안의 두 메뉴와 같은 행을 같은 순서로 보인다.
    #[test]
    fn the_samples_list_the_rows_of_the_design() {
        let rows = |lines: Vec<Line>| {
            lines
                .into_iter()
                .map(|line| {
                    let drawn = Drawn::new(line);
                    match drawn.item() {
                        MenuBodyItem::Separator => "---".to_owned(),
                        MenuBodyItem::Row(row) => {
                            let off = row.tooltip.map(|reason| format!(" ({reason})"));
                            format!(
                                "{}|{}{}",
                                row.label,
                                row.keys.join("+"),
                                off.unwrap_or_default()
                            )
                        }
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(file_menu()),
            [
                "Copy Path|Alt+Shift+C",
                "Copy|Ctrl+C",
                "Cut|Ctrl+X",
                "Rename|F2",
                "---",
                "Move to Trash|Del",
                "---",
                "Open in system|",
                "Show in File Manager|",
                "---",
                "Properties|",
            ]
        );
        let busy = "(Wait until the file operation in progress finishes)";
        assert_eq!(
            rows(more_menu()),
            [
                format!("Undo|Ctrl+Z {busy}"),
                format!("Redo|Ctrl+Shift+Z {busy}"),
                "---".into(),
                "Show in enclosing folder|".into(),
            ]
        );
        let active = SAMPLES[0].2[0];
        assert!(matches!(
            file_menu()[active],
            Line::Icon(_, label) if label == t("explorer.context_menu.reveal_files")
        ));
    }
}
