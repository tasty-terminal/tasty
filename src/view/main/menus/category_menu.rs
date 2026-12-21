//! 워크스페이스 우클릭 메뉴의 카테고리 묶음. 대상 카테고리는 "카테고리로 이동"의 하위 메뉴에만 둔다.

use crate::model::WorkspaceCategoryId;
use crate::platform::native_menu::MenuItem;
use crate::runtime::engine::engine_read::EngineRead;

/// 대상 i의 메뉴 항목 id는 `FIRST_TARGET + i`다. 받는 쪽은 `redraw::move_workspace_to_category`다.
const FIRST_TARGET: u32 = 200;

/// 카테고리 묶음의 항목과, 하위 메뉴 순서대로 놓인 대상 카테고리. 카테고리를 껐으면 둘 다 비어 있다.
/// 옮길 다른 카테고리가 없으면 하위 메뉴가 비므로 부모 행은 제자리에 비활성으로 남는다.
pub(in super::super) fn items(
    engine: &EngineRead<'_>,
    ws_idx: usize,
) -> (Vec<MenuItem>, Vec<WorkspaceCategoryId>) {
    let Some(ws) = engine
        .workspace_at(ws_idx)
        .filter(|_| engine.settings.general.workspace_categories_enabled)
    else {
        return Default::default();
    };
    let (rows, targets) = engine
        .categories()
        .iter()
        .filter(|cat| cat.id != ws.category)
        .zip(FIRST_TARGET..)
        .map(|(cat, id)| {
            let label = if cat.is_normal() {
                crate::i18n::t("sidebar.workspaces_heading").to_string()
            } else {
                cat.name.clone()
            };
            (MenuItem::new(id, label), cat.id)
        })
        .unzip();
    let items = vec![
        MenuItem::separator(),
        MenuItem::submenu(crate::i18n::t("workspace_category.move_to_category"), rows),
        MenuItem::separator(),
        MenuItem::new(100, crate::i18n::t("workspace_category.new_category")),
    ];
    (items, targets)
}

#[cfg(test)]
mod tests {
    use crate::model::{NORMAL_CATEGORY_ID, RemoteBinding, Workspace, WorkspaceCategoryId};
    use crate::platform::native_menu::MenuItem;
    use crate::runtime::engine::engine_session::EngineSession;
    use crate::view::main::MainView;
    use tasty_core::{DomainEvent as E, SurfaceSpec};

    const LOCAL: u32 = 1;
    const SAVED: u32 = 900_001;
    const AGENT: u32 = 900_002;

    /// normal 다음에 `names`를 1번부터 차례로 둔다. 세 종류의 행은 모두 `category`에 속한다.
    fn fixture(names: &[&str], category: WorkspaceCategoryId, on: bool) -> EngineSession {
        let mut events = vec![E::CategoryCreated {
            id: NORMAL_CATEGORY_ID,
            name: "normal".into(),
            index: 0,
        }];
        for (i, name) in names.iter().enumerate() {
            events.push(E::CategoryCreated {
                id: i as u32 + 1,
                name: (*name).into(),
                index: i + 1,
            });
        }
        events.push(E::WorkspaceCreated {
            id: LOCAL,
            name: "local".into(),
            category,
            index: 0,
            pane: LOCAL,
        });
        events.push(E::TabCreated {
            id: LOCAL,
            pane: LOCAL,
            index: 0,
            name: "first".into(),
            surface: SurfaceSpec {
                id: LOCAL,
                kind: "terminal".into(),
                data: None,
            },
        });
        let mut session =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(events)).1;
        for (id, saved) in [(SAVED, true), (AGENT, false)] {
            let mut row = Workspace::new_with_terminal_marker(id, "mirror".into(), id, id, id);
            row.mirror = true;
            row.category = category;
            row.remote_row = saved.then(|| RemoteBinding {
                profile: "host".into(),
                remote_workspace: 7,
            });
            session.core_state.push_mirror_workspace(row);
        }
        session
            .runtime
            .settings
            .general
            .workspace_categories_enabled = on;
        session
    }

    fn menu(session: &EngineSession, workspace: u32) -> (Vec<MenuItem>, Vec<WorkspaceCategoryId>) {
        let engine = session.read();
        let index = engine
            .find_workspace_index_for_id(workspace)
            .expect("the fixture has this row");
        MainView::build_workspace_context_menu_items(None, &engine, index)
    }

    /// 최상위 행. 구분선은 None, 하위 메뉴의 부모는 id 자리에 "parent"를 쓴다.
    fn top(items: &[MenuItem]) -> Vec<Option<String>> {
        items
            .iter()
            .map(|item| {
                (!item.is_separator()).then(|| match item.submenu {
                    Some(_) => "parent".to_string(),
                    None => item.id.to_string(),
                })
            })
            .collect()
    }

    fn parent(items: &[MenuItem]) -> &MenuItem {
        let mut parents = items.iter().filter(|item| item.submenu.is_some());
        let parent = parents.next().expect("a parent row");
        assert!(parents.next().is_none(), "only one row opens a submenu");
        parent
    }

    fn children(parent: &MenuItem) -> Vec<(u32, &str, bool)> {
        parent
            .submenu
            .iter()
            .flatten()
            .map(|item| (item.id, item.label.as_str(), item.enabled))
            .collect()
    }

    /// 행 종류마다 카테고리 묶음 앞과 뒤의 최상위 행. 뒤쪽은 "새 카테고리" 다음부터다.
    const KINDS: [(u32, &[&str], &[&str]); 3] = [
        (
            LOCAL,
            &["1", "2", "", "3", "4", "", "5", "", "12", "13", "14"],
            &["", "7", "", "6"],
        ),
        (
            SAVED,
            &["1", "2", "", "3", "4", "", "5", "14"],
            &["", "9", "8", "", "10", "11"],
        ),
        (AGENT, &["1", "2", "", "3", "4", "", "5"], &["", "8", "6"]),
    ];

    fn rows(parts: &[&[&str]]) -> Vec<Option<String>> {
        parts
            .iter()
            .flat_map(|part| part.iter())
            .map(|id| (!id.is_empty()).then(|| (*id).to_string()))
            .collect()
    }

    #[test]
    fn the_targets_are_only_in_the_submenu() {
        let session = fixture(&["Services", "Project A", "Servers"], 2, true);
        for (workspace, before, after) in KINDS {
            let (items, targets) = menu(&session, workspace);
            assert_eq!(
                top(&items),
                rows(&[before, &["", "parent", "", "100"], after]),
                "row {workspace}"
            );
            let parent = parent(&items);
            assert_eq!(
                parent.label,
                crate::i18n::t("workspace_category.move_to_category")
            );
            assert!(parent.is_active());
            assert_eq!(
                children(parent),
                [
                    (200, crate::i18n::t("sidebar.workspaces_heading"), true),
                    (201, "Services", true),
                    (202, "Servers", true),
                ],
                "category order, without the row's own category"
            );
            assert_eq!(targets, [NORMAL_CATEGORY_ID, 1, 3]);
        }
    }

    #[test]
    fn without_another_category_the_parent_stays_and_is_off() {
        let session = fixture(&[], NORMAL_CATEGORY_ID, true);
        for (workspace, before, after) in KINDS {
            let (items, targets) = menu(&session, workspace);
            assert_eq!(
                top(&items),
                rows(&[before, &["", "parent", "", "100"], after]),
                "row {workspace}"
            );
            let parent = parent(&items);
            assert!(!parent.is_active());
            assert!(children(parent).is_empty(), "the submenu has no rows");
            assert!(targets.is_empty());
        }
    }

    #[test]
    fn with_categories_off_the_group_is_left_out() {
        let session = fixture(&["Services"], NORMAL_CATEGORY_ID, false);
        for (workspace, before, after) in KINDS {
            let (items, targets) = menu(&session, workspace);
            assert_eq!(top(&items), rows(&[before, after]), "row {workspace}");
            assert!(targets.is_empty());
        }
    }
}
