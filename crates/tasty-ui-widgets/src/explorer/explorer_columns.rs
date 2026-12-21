//! Explorer 상세 보기의 열 정의. 본체와 갤러리가 같은 열 폭을 쓴다.
//! 하위 폴더 검색 결과에서는 Type 대신 시작 폴더 기준 상대 경로를 보이는 Folder 열을 Name 뒤에 둔다.

use tasty_type_appearance::theme::Theme;
use tasty_type_geometry::length::LogicalPx;

use crate::lists::table::{TableAlign, TableColumn, TableColumnWidth};

// 열의 최소 폭은 좁은 창에서 내용을 알아볼 수 있도록 유지한다.
const SIZE_MIN: LogicalPx = LogicalPx(64.0);
const DATE_MIN: LogicalPx = LogicalPx(108.0);
const TYPE_MIN: LogicalPx = LogicalPx(72.0);

/// 상세 보기 열 제목과 정렬 키.
pub struct ExplorerDetailHeads<'a, K> {
    pub name: (&'a str, K),
    pub size: (&'a str, K),
    pub modified: (&'a str, K),
    pub kind: (&'a str, K),
    /// `Some` 이면 검색 결과 열 구성이다. Type 을 빼고 이 제목의 Folder 열을 Name 뒤에 둔다.
    pub folder: Option<&'a str>,
}

/// 상세 보기 열. 기본은 Name · Size · Date modified · Type, 검색 결과는 Name · Folder · Size · Date modified.
pub fn explorer_detail_columns<'a, K>(
    theme: &Theme,
    heads: ExplorerDetailHeads<'a, K>,
) -> Vec<TableColumn<'a, K>> {
    let mut columns = vec![TableColumn {
        title: heads.name.0,
        width: TableColumnWidth::Remainder {
            at_least: theme.explorer_detail_name_col_min_width(),
            clip: true,
        },
        align: TableAlign::Left,
        sort_id: Some(heads.name.1),
    }];
    if let Some(folder) = heads.folder {
        columns.push(TableColumn {
            title: folder,
            width: TableColumnWidth::Exact(theme.explorer_search_folder_col_width()),
            align: TableAlign::Left,
            sort_id: None,
        });
    }
    columns.push(TableColumn {
        title: heads.size.0,
        width: TableColumnWidth::Initial {
            initial: theme.explorer_detail_size_col_width(),
            at_least: SIZE_MIN,
        },
        align: TableAlign::Right,
        sort_id: Some(heads.size.1),
    });
    columns.push(TableColumn {
        title: heads.modified.0,
        width: TableColumnWidth::Initial {
            initial: theme.explorer_detail_date_col_width(),
            at_least: DATE_MIN,
        },
        align: TableAlign::Left,
        sort_id: Some(heads.modified.1),
    });
    if heads.folder.is_none() {
        columns.push(TableColumn {
            title: heads.kind.0,
            width: TableColumnWidth::Initial {
                initial: theme.explorer_detail_type_col_width(),
                at_least: TYPE_MIN,
            },
            align: TableAlign::Left,
            sort_id: Some(heads.kind.1),
        });
    }
    columns
}

/// 이름 열을 뺀 상세 열 폭의 합. 이름 열 끝을 알아야 하는 편집 줄이 쓴다.
pub fn explorer_detail_tail_width(search: bool, theme: &Theme) -> f32 {
    let tail = theme.explorer_detail_size_col_width().value()
        + theme.explorer_detail_date_col_width().value();
    if search {
        tail + theme.explorer_search_folder_col_width().value()
    } else {
        tail + theme.explorer_detail_type_col_width().value()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_and_header_use_the_same_zoomed_tail() {
        for zoom in [1.0, 1.5, 2.0] {
            let theme =
                Theme::with_colors_and_zoom(tasty_themes::mocha_fallback_colors(), false, zoom);
            for folder in [None, Some("folder")] {
                let columns = explorer_detail_columns(
                    &theme,
                    ExplorerDetailHeads {
                        name: ("name", ()),
                        size: ("size", ()),
                        modified: ("date", ()),
                        kind: ("type", ()),
                        folder,
                    },
                );
                assert!(
                    matches!(columns[0].width, TableColumnWidth::Remainder { at_least, .. } if at_least.value() == 140.0 * zoom)
                );
                let tail: f32 = columns
                    .iter()
                    .skip(1)
                    .map(|column| match column.width {
                        TableColumnWidth::Initial { initial, .. } => initial.value(),
                        TableColumnWidth::Exact(width) => width.value(),
                        _ => panic!("unexpected flexible tail"),
                    })
                    .sum();
                assert_eq!(tail, explorer_detail_tail_width(folder.is_some(), &theme));
                if folder.is_none() {
                    assert_eq!(tail, 304.0 * zoom);
                }
            }
        }
    }
}
