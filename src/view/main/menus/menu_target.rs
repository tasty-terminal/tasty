//! 우클릭 메뉴 대상. 메뉴 결과는 메뉴를 연 뒤에 도착하므로 그 사이 바뀐 순서를 반영해 다시 찾는다.

use crate::core::CoreState;

/// 탭의 현재 (pane_id, 탭 인덱스). 탭이 사라졌으면 None이다.
pub(in super::super) fn tab_position(engine: &CoreState, tab_id: u32) -> Option<(u32, usize)> {
    let pane_id = engine.find_pane_for_tab(tab_id)?;
    let index = engine
        .find_pane_by_id(pane_id)?
        .tabs
        .iter()
        .position(|t| t.id == tab_id)?;
    Some((pane_id, index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty_core::{DomainEvent as E, SurfaceSpec};

    fn fixture(extra: Vec<E>) -> crate::runtime::engine::engine_session::EngineSession {
        let mut events = vec![E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        }];
        for id in 1..=3 {
            events.push(E::WorkspaceCreated {
                id,
                name: format!("workspace {id}"),
                category: 0,
                index: (id - 1) as usize,
                pane: id,
            });
            events.push(E::TabCreated {
                id,
                pane: id,
                index: 0,
                name: "first".into(),
                surface: SurfaceSpec {
                    id,
                    kind: "terminal".into(),
                    data: None,
                },
            });
        }
        for id in 4..=5 {
            events.push(E::TabCreated {
                id,
                pane: 1,
                index: (id - 3) as usize,
                name: "extra".into(),
                surface: SurfaceSpec {
                    id,
                    kind: "terminal".into(),
                    data: None,
                },
            });
        }
        events.extend(extra);
        crate::state::tests::test_state_from_model(crate::state::tests::test_model(events)).1
    }

    #[test]
    fn a_tab_keeps_its_id_and_takes_its_new_position_after_a_reorder() {
        let before = fixture(vec![]);
        assert_eq!(tab_position(&before.core_state, 4), Some((1, 1)));
        let after = fixture(vec![E::TabMoved {
            id: 1,
            pane: 1,
            index: 2,
        }]);
        assert_eq!(tab_position(&after.core_state, 4), Some((1, 0)));
    }

    #[test]
    fn a_closed_tab_has_no_position() {
        let after = fixture(vec![E::TabClosed { id: 1 }]);
        assert_eq!(tab_position(&after.core_state, 1), None);
    }
}
