//! 원격 워크스페이스 목록의 방향키 이동과 Enter 확정.

use tasty_remote::browse::RemoteWorkspace;

use super::{Conn, NewWsPhase, UiState, WsSel};

/// 목록이 있을 때 방향키로 행을 옮기고 Enter 를 footer 확정으로 넘긴다. 생성 중에는 목록이 멈춘다.
/// 반환값은 (옮긴 행으로 스크롤할지, Enter 로 확정할지)다.
pub(super) fn handle_keys(
    keys: &mut crate::adapters::ui::popup::key_input::keys::PopupKeys,
    st: &mut UiState,
) -> (bool, bool) {
    use crate::adapters::ui::popup::key_input::keys::BasicKey;
    let Conn::Loaded(ws) = &st.conn else {
        return (false, false);
    };
    if st.creating() {
        return (false, false);
    }
    let (up, down, enter) = (
        keys.consume(BasicKey::Up),
        keys.consume(BasicKey::Down),
        keys.consume(BasicKey::Confirm),
    );
    let mut moved = false;
    if up != down {
        let next = step_sel(&nav_order(ws), st.ws_sel, down);
        if next == Some(WsSel::New) && matches!(st.phase, NewWsPhase::Failed(_)) {
            st.phase = NewWsPhase::Rest;
        }
        st.ws_sel = next;
        moved = true;
    }
    (moved, enter)
}

/// 방향키로 옮긴 행이 보이도록, 방금 그린 행(`top` 부터 커서까지)으로 스크롤한다.
pub(super) fn scroll_to_row(ui: &mut egui::Ui, top: f32, scroll: bool) {
    if scroll {
        let r = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
        ui.scroll_to_rect(r, None);
    }
}

/// 방향키 이동 순서 — 새 행이 1번이고, 고를 수 없는 행(양보하지 않는 점유, 원격에서도
/// mirror인 workspace)은 건너뛴다.
fn nav_order(ws: &[RemoteWorkspace]) -> Vec<WsSel> {
    std::iter::once(WsSel::New)
        .chain(
            ws.iter()
                .filter(|w| w.is_selectable())
                .map(|w| WsSel::Existing(w.id)),
        )
        .collect()
}

/// 한 칸 이동한 선택. 다른 목록 popup(convert·preset_apply)처럼 양 끝에서 반대쪽으로 돈다.
/// 선택이 없으면 아래는 첫 행, 위는 마지막 행이다.
fn step_sel(order: &[WsSel], cur: Option<WsSel>, down: bool) -> Option<WsSel> {
    let n = order.len();
    if n == 0 {
        return cur;
    }
    let i = match cur.and_then(|c| order.iter().position(|o| *o == c)) {
        Some(i) if down => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if down => 0,
        None => n - 1,
    };
    Some(order[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: u32, attached: bool) -> RemoteWorkspace {
        RemoteWorkspace {
            id,
            name: format!("ws{id}"),
            subtitle: None,
            description: None,
            pane_count: 1,
            busy_count: 0,
            attached,
            yields: false,
            holder: None,
            mirror: false,
        }
    }

    #[test]
    fn the_new_row_is_first_and_attached_rows_are_skipped() {
        let order = nav_order(&[ws(1, false), ws(2, true), ws(3, false)]);
        assert_eq!(
            order,
            vec![WsSel::New, WsSel::Existing(1), WsSel::Existing(3)]
        );
        assert_eq!(nav_order(&[]), vec![WsSel::New]);
        let mut chain = ws(4, false);
        chain.mirror = true;
        assert_eq!(
            nav_order(&[chain, ws(5, false)]),
            vec![WsSel::New, WsSel::Existing(5)],
            "a remote mirror cannot be mirrored again"
        );
        let mut yielding = ws(6, true);
        yielding.yields = true;
        let mut yielding_mirror = yielding.clone();
        yielding_mirror.id = 7;
        yielding_mirror.mirror = true;
        assert_eq!(
            nav_order(&[yielding, yielding_mirror]),
            vec![WsSel::New, WsSel::Existing(6)],
            "a yielding holder's row can be chosen, a mirror still cannot"
        );
    }

    #[test]
    fn arrows_start_at_the_ends_and_wrap() {
        let order = nav_order(&[ws(1, false), ws(3, false)]);
        assert_eq!(step_sel(&order, None, true), Some(WsSel::New));
        assert_eq!(step_sel(&order, None, false), Some(WsSel::Existing(3)));
        assert_eq!(
            step_sel(&order, Some(WsSel::New), true),
            Some(WsSel::Existing(1))
        );
        assert_eq!(
            step_sel(&order, Some(WsSel::Existing(3)), true),
            Some(WsSel::New)
        );
        assert_eq!(
            step_sel(&order, Some(WsSel::New), false),
            Some(WsSel::Existing(3))
        );
    }

    /// 목록 셋(새 행·ws1·ws2)에 새 행을 고른 상태로 `held` 를 붙인 `key` 를 키 주인 통로로 넣는다.
    fn nav_key(
        key: egui::Key,
        held: Option<crate::adapters::ui::popup::key_input::window_input_test_support::Held>,
    ) -> (bool, bool, Option<WsSel>) {
        let ctx = tasty_egui_theme::new_context();
        let press = crate::adapters::ui::popup::key_input::window_input_test_support::held_press(
            &ctx, key, held,
        );
        let mut st = UiState {
            conn: Conn::Loaded(vec![ws(1, false), ws(2, false)]),
            ws_sel: Some(WsSel::New),
            ..Default::default()
        };
        let mut out = (false, false);
        ctx.run_pass(
            egui::RawInput {
                events: vec![press],
                ..Default::default()
            },
            |ctx| {
                let mut keys = crate::adapters::ui::popup::key_input::keys::PopupKeys::new(
                    ctx,
                    true,
                    crate::adapters::ui::popup::PopupKeyboard::Keys,
                    &crate::adapters::ui::input::edit_key::EditBindings::default(),
                );
                out = handle_keys(&mut keys, &mut st);
            },
        )
        .textures_delta
        .clear();
        (out.0, out.1, st.ws_sel)
    }

    /// T-9a: Given 새 행을 고른 원격 목록, When 수식키 없는 ↓·Enter 를 누르면, Then 다음 행으로 옮기고 확정한다.
    #[test]
    fn bare_down_and_enter_act_on_the_remote_list() {
        assert_eq!(
            nav_key(egui::Key::ArrowDown, None),
            (true, false, Some(WsSel::Existing(1)))
        );
        assert_eq!(
            nav_key(egui::Key::Enter, None),
            (false, true, Some(WsSel::New))
        );
    }

    /// T-9a: Given 새 행을 고른 원격 목록, When Shift·Ctrl·Alt·Cmd(비-macOS Super)+↑·↓·Enter 를 누르면, Then 아무
    /// 동작도 없다.
    #[test]
    fn modified_arrows_and_enter_are_ignored_by_the_remote_list() {
        for held in crate::adapters::ui::popup::key_input::window_input_test_support::Held::ALL {
            for key in [egui::Key::ArrowUp, egui::Key::ArrowDown, egui::Key::Enter] {
                assert_eq!(
                    nav_key(key, Some(held)),
                    (false, false, Some(WsSel::New)),
                    "{held:?} {key:?}"
                );
            }
        }
    }
}
