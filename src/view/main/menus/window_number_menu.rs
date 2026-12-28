//! 탭 우클릭 메뉴의 윈도우 번호 하위 메뉴. 번호는 창마다 사용자가 직접 정하고 App이 중복을 막는다.

use crate::i18n::{t, t_fmt};
use crate::platform::native_menu::MenuItem;
use crate::state::main_window_switch::{WindowNumber, WindowSwitch};

/// 번호 n의 항목 id는 `UNASSIGN + n`이다. 탭 메뉴의 다른 항목(1~15)과 겹치지 않는다.
const UNASSIGN: u32 = 40;

fn item_id(number: Option<WindowNumber>) -> u32 {
    UNASSIGN + number.map_or(0, |number| u32::from(number.get()))
}

/// 전환에 참가하는 창이면 하위 메뉴를 붙인다. 부모 행이 현재 번호를 보인다. 다른 창이 쓰는 번호는 끄고 이유를
/// 라벨에 쓴다(Windows 메뉴는 툴팁을 보이지 않는다).
pub(in super::super) fn append(switch: &WindowSwitch, items: &mut Vec<MenuItem>) {
    let Some(roster) = &switch.roster else {
        return;
    };
    let none = t("window_number.unassigned");
    let mut rows = vec![MenuItem::new(item_id(None), none)];
    rows.extend(WindowNumber::all().map(|number| {
        let id = item_id(Some(number));
        let label = number.get().to_string();
        if roster.taken_by_other(number) {
            MenuItem::disabled(id, t_fmt("window_number.in_use", &label))
        } else {
            MenuItem::new(id, label)
        }
    }));
    let current = switch.number.map(|number| number.get().to_string());
    let label = t_fmt("window_number.menu", current.as_deref().unwrap_or(none));
    items.push(MenuItem::separator());
    items.push(MenuItem::submenu(label, rows));
}

/// 고른 항목의 번호. 바깥 `None`은 이 하위 메뉴의 항목이 아니라는 뜻이다.
pub(in super::super) fn choice(item: u32) -> Option<Option<WindowNumber>> {
    std::iter::once(None)
        .chain(WindowNumber::all().map(Some))
        .find(|number| item_id(*number) == item)
}

#[cfg(test)]
mod main_window_switch_tests {
    use super::*;
    use crate::state::main_window_switch::Roster;

    #[test]
    fn a_window_that_does_not_take_part_has_no_number_menu() {
        let mut items = Vec::new();
        append(&WindowSwitch::default(), &mut items);
        assert!(items.is_empty());
    }

    #[test]
    fn numbers_other_windows_use_are_disabled_and_the_parent_shows_the_own_number() {
        let own = crate::app::engine_registry::test_attachments(3);
        let number = |n| WindowNumber::new(n);
        let mut switch = WindowSwitch {
            number: number(7),
            roster: Roster::new(
                vec![(own[0], number(7)), (own[1], None), (own[2], number(2))],
                own[0],
                vec![number(4).unwrap()],
            ),
        };
        let mut items = Vec::new();
        append(&switch, &mut items);
        assert_eq!(items.len(), 2);
        assert!(items[1].label.contains('7'), "{}", items[1].label);
        let rows = items[1].submenu.as_ref().expect("a submenu");
        assert_eq!(rows.len(), 10);
        let off: Vec<_> = rows.iter().filter(|r| !r.enabled).map(|r| r.id).collect();
        assert_eq!(off, [UNASSIGN + 2, UNASSIGN + 4]);
        assert_eq!(choice(rows[0].id), Some(None));
        assert_eq!(choice(rows[9].id), Some(number(9)));
        assert_eq!(choice(UNASSIGN + 10), None);
        assert_eq!(choice(15), None);

        switch.number = None;
        let mut items = Vec::new();
        append(&switch, &mut items);
        assert!(items[1].label.contains(t("window_number.unassigned")));
    }
}
