use crate::i18n::t;
use crate::platform::native_menu::MenuItem;
use crate::state::display::{DisplayMenu, DisplayMenuAction, pins::Stage};

pub(in super::super) fn append(
    menu: &DisplayMenu,
    items: &mut Vec<MenuItem>,
    tab: u32,
) -> Vec<(u32, DisplayMenuAction)> {
    let mut choices = Vec::new();
    items.push(MenuItem::separator());
    if menu.attached {
        items.push(MenuItem::new(20, t("display_window.detach")));
        choices.push((20, DisplayMenuAction::Link(None)));
        items.push(MenuItem::separator());
        for (id, stage, label) in [
            (21, Stage::Workspace, "display_window.pin_workspace"),
            (22, Stage::Pane, "display_window.pin_pane"),
            (23, Stage::Tab, "display_window.pin_tab"),
            (24, Stage::Surface, "display_window.pin_surface"),
        ] {
            items.push(MenuItem::new(id, t(label)));
            choices.push((id, DisplayMenuAction::Pin(tab, Some(stage))));
        }
        let mut unpin = MenuItem::new(25, t("display_window.unpin"));
        unpin.enabled = menu.pinned.contains(&tab);
        if !unpin.enabled {
            unpin.tooltip = Some(t("display_window.unpin_disabled").to_string());
        } else {
            choices.push((25, DisplayMenuAction::Pin(tab, None)));
        }
        items.push(unpin);
    } else {
        if menu.candidates.is_empty() {
            let mut none = MenuItem::new(20, t("display_window.attach_to_main"));
            none.enabled = false;
            none.tooltip = Some(t("display_window.attach_no_main").to_string());
            items.push(none);
        } else if menu.candidates.len() > 1 {
            items.push(MenuItem {
                enabled: false,
                ..MenuItem::new(20, t("display_window.attach_to"))
            });
        }
        for (index, (target, label)) in menu.candidates.iter().enumerate() {
            let id = 30 + index as u32;
            items.push(MenuItem::new(
                id,
                if menu.candidates.len() == 1 {
                    t("display_window.attach_to_main")
                } else {
                    label.as_str()
                },
            ));
            choices.push((id, DisplayMenuAction::Link(Some(*target))));
        }
    }
    choices
}

use super::super::MainView;
use crate::runtime::engine::engine_read::EngineRead;
impl MainView {
    pub(in super::super) fn handle_tab_native_menu(
        &mut self,
        engine: &EngineRead<'_>,
        pane_id: u32,
        tab_index: usize,
        x: f32,
        y: f32,
    ) {
        // 메뉴가 열린 동안 탭 순서가 바뀌어도 같은 탭을 가리키도록 ID로 고정한다.
        let target =
            super::super::menus::menu_target::TabMenuTarget::capture(engine, pane_id, tab_index);
        let tab_id = target.tab_id();
        let mut items = self.build_tab_context_menu_items(engine, pane_id, tab_index, tab_id);
        let choices = if self.state.display_window
            && let Some(tab) = tab_id
        {
            append(&self.state.dialogs.displays.menu, &mut items, tab)
        } else {
            Vec::new()
        };
        self.open_native_menu(engine, x, y, &items, move |this, engine, result| {
            if let Some((_, choice)) = choices.iter().find(|(id, _)| Some(*id) == result) {
                this.state.dialogs.displays.menu.action = Some(*choice);
                return;
            }
            if let (Some(tab_id), Some(item)) = (tab_id, result)
                && this.apply_tab_move_selection(engine, tab_id, item)
            {
                return;
            }
            // continuation 은 메뉴가 닫힌 뒤(플랫폼에 따라 여러 프레임 뒤)
            // 실행된다 — 그 사이 탭이 닫혔거나 옮겨졌을 수 있으므로 현재 위치를 다시 찾는다.
            let Some((pane_id, tab_index)) = target.resolve(engine) else {
                return;
            };
            this.apply_tab_menu_selection(engine, pane_id, tab_index, result);
        });
    }
}
