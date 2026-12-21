//! X11 XIM can commit a composition and replay its ending physical key afterward.
//! Remember ownership at the raw press, before XFilterEvent clears the preedit.
//! A window key event pairs with the last raw press of its physical key observed before it
//! arrived, so presses held behind earlier input and replayed later keep their own pairs. Only the
//! observations a window event can still pair with are kept: with no input waiting in the
//! window's lines, the last one per key; otherwise also the last one observed by the earliest
//! waiting event's arrival and the ones after it.

use std::collections::HashMap;
use std::time::Instant;
use winit::event::{ElementState, Ime, RawKeyEvent, WindowEvent};
use winit::keyboard::{Key, NamedKey, PhysicalKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputOwner {
    List(u32),
    Find(u32),
    Rename { surface: u32, popup: u64 },
}

impl InputOwner {
    fn surface(self) -> u32 {
        match self {
            Self::List(surface) | Self::Find(surface) => surface,
            Self::Rename { surface, .. } => surface,
        }
    }

    fn consumes(
        self,
        bindings: &crate::settings::KeybindingSettings,
        key: &Key,
        modifiers: winit::keyboard::ModifiersState,
    ) -> bool {
        match self {
            Self::Find(_) => *key == Key::Named(NamedKey::Escape),
            Self::Rename { .. } => *key == Key::Named(NamedKey::Enter),
            Self::List(_) => {
                crate::shortcuts::explorer_composition_list_key(bindings, key, modifiers)
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct ExplorerImeKeys {
    composing: Option<u32>,
    rename_composing: Option<InputOwner>,
    /// Raw presses per physical key, oldest first: when each was observed and the owner it had
    /// (`None` when no explorer input owned it).
    presses: HashMap<PhysicalKey, Vec<(Instant, Option<InputOwner>)>>,
}

impl ExplorerImeKeys {
    fn ime(&mut self, event: &Ime, surface: Option<u32>) {
        match event {
            Ime::Preedit(text, _) => self.composing = surface.filter(|_| !text.is_empty()),
            Ime::Commit(_) | Ime::Disabled => self.composing = None,
            Ime::Enabled => {}
        }
    }

    /// A raw press observed at `at`. Every new physical press stands for itself, even if XIM never
    /// forwarded the prior one: a later genuine key pairs with its own observation, not an older one.
    /// `waiting` is the earliest arrival among the window events still waiting in the window's lines
    /// (the minimum of the times they keep, `EditKeyState::oldest_waiting`). An event yet to come
    /// pairs with a press observed from now on or the last one before it, and a waiting event with
    /// the last press observed by its arrival, so every key drops the observations before the one
    /// the earliest waiting event pairs with; with nothing waiting, each key keeps only its last one.
    fn press(
        &mut self,
        key: PhysicalKey,
        input: Option<InputOwner>,
        at: Instant,
        waiting: Option<Instant>,
    ) {
        let owner = input.filter(|owner| match owner {
            InputOwner::Rename { .. } => self.rename_composing == Some(*owner),
            _ => self.composing == Some(owner.surface()),
        });
        for observed in self.presses.values_mut() {
            let kept = match waiting {
                Some(oldest) => observed.iter().rposition(|(seen, _)| *seen <= oldest),
                None => observed.len().checked_sub(1),
            };
            if let Some(first) = kept {
                drop(observed.drain(..first));
            }
        }
        let observed = self.presses.entry(key).or_default();
        if waiting.is_none() {
            observed.clear();
        }
        observed.push((at, owner));
    }

    fn rename_ime(&mut self, event: &Ime, owner: Option<InputOwner>) {
        match event {
            Ime::Preedit(text, _) => {
                self.rename_composing = owner.filter(|_| !text.is_empty());
            }
            Ime::Commit(_) => self.rename_composing = None,
            Ime::Disabled => self.reset_rename(),
            Ime::Enabled => {}
        }
    }

    fn reset_rename(&mut self) {
        self.rename_composing = None;
        for (_, owner) in self.presses.values_mut().flatten() {
            if matches!(owner, Some(InputOwner::Rename { .. })) {
                *owner = None;
            }
        }
    }

    /// The owner of the window press of `key` that arrived at `arrived`: the last raw press of that
    /// key observed by then. That observation and the older ones are used up.
    fn take(
        &mut self,
        key: PhysicalKey,
        arrived: Instant,
        surface: Option<u32>,
    ) -> Option<InputOwner> {
        let observed = self.presses.get_mut(&key)?;
        let paired = observed.iter().rposition(|(at, _)| *at <= arrived)?;
        let (_, owner) = observed.drain(..=paired).next_back()?;
        if observed.is_empty() {
            self.presses.remove(&key);
        }
        owner.filter(|owner| Some(owner.surface()) == surface)
    }
}

fn rename_input_owner(
    state: &crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> Option<InputOwner> {
    if state.fullscreen_stage_active()
        || state.has_settings_open_request()
        || state.plugin_popup_owns_keys()
    {
        return None;
    }
    // 포커스 노드인 rename host 인스턴스 하나에서 소유 여부와 payload 를 함께 읽는다.
    let crate::state::focusing::focus_node::FocusNode::Popup(
        crate::adapters::ui::popup::key_input::focus::PopupNode::Host(iid),
    ) = state.focus_node(engine)
    else {
        return None;
    };
    let popup = state
        .popups
        .instance(iid)
        .filter(|p| p.id == crate::adapters::ui::menus::rename_popup::RENAME_POPUP_ID)?;
    let rename = crate::adapters::ui::menus::rename_popup::payload_of(&popup.payload)?;
    if rename.waiting.is_some() {
        return None;
    }
    let crate::state::RenameTarget::ExplorerEntry {
        surface_id,
        binding,
        ..
    } = &rename.target
    else {
        return None;
    };
    if !binding.current_in(engine) {
        return None;
    }
    // Reopening or raising the popup changes its sequence; old input cannot own a new dialog.
    Some(InputOwner::Rename {
        surface: *surface_id,
        popup: popup.z_seq,
    })
}

impl crate::App {
    pub(crate) fn observe_explorer_device_key(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        event: winit::event::DeviceEvent,
    ) {
        use winit::platform::x11::ActiveEventLoopExtX11;
        if !event_loop.is_x11() || self.state.shutdown.is_some() {
            return;
        }
        if let winit::event::DeviceEvent::Key(key) = event
            && let Some(id) = self.view.focused_view_id
            && let Some(main) = self
                .view
                .views
                .get_mut(&id)
                .and_then(|view| view.as_main_mut())
            && let Some(engine) = self.engines.window_read(id)
        {
            let waiting = [
                main.base.gpu.oldest_waiting_input(),
                self.plugin_edit_holds.oldest_waiting(id),
                main.oldest_terminal_paste_input(),
            ]
            .into_iter()
            .flatten()
            .min();
            main.observe_explorer_raw_key(&engine, &key, waiting);
        }
    }
}

/// IME 를 받을 explorer surface: 포커스 노드가 그 explorer surface 이고, 포커스 노드에 없는 키 게이트 항(몫 결속
/// `bound_input_key_owner`, 복원 안내 키 포커스, 입력 대화상자, plugin 키 주인)이 모두 거짓일 때.
fn ime_explorer_surface(
    state: &crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> Option<u32> {
    let crate::state::focusing::focus_node::FocusNode::Surface(Some(sid)) =
        state.focus_node(engine)
    else {
        return None;
    };
    if state.popups.bound_input_key_owner().is_some()
        || crate::adapters::ui::notices::restore_notice::has_keyboard_focus(&state.popups)
        || state.input_dialog_owns_keys()
        || state.plugin_popup_owns_keys()
    {
        return None;
    }
    crate::adapters::ui::input::shortcuts::focused_explorer_surface_id(state, engine)
        .filter(|explorer| *explorer == sid)
}

/// X11 raw 키 누름의 입력 소유자: 이름 바꾸기 팝업, 아니면 IME 를 받을 explorer 의 목록·찾기 입력칸. raw 키는 창의 키
/// 사건 경로(`MainView::settle_key_event`)를 거치지 않으므로 판정 전에 그 경로와 같이 포커스를 정규화한다.
fn raw_key_owner(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> Option<InputOwner> {
    state.normalize_focus(engine);
    let state = &*state;
    rename_input_owner(state, engine).or_else(|| {
        ime_explorer_surface(state, engine).and_then(|sid| {
            let view = state.explorer_views.get(sid)?;
            if !view.text_input_active() {
                Some(InputOwner::List(sid))
            } else if !view.addr_editing
                && view.create.is_none()
                && view.find.as_ref().is_some_and(|find| find.field_focused)
            {
                Some(InputOwner::Find(sid))
            } else {
                None
            }
        })
    })
}

impl crate::view::main::MainView {
    /// `waiting` 은 그 창 보류 줄(창의 편집·정착 줄, App 플러그인 편집 보류 줄)에 선 가장 이른 사건의 도착 시각이다.
    pub(crate) fn observe_explorer_raw_key(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        event: &RawKeyEvent,
        waiting: Option<Instant>,
    ) {
        if event.state == ElementState::Pressed {
            let input = raw_key_owner(&mut self.state, engine);
            self.explorer_ime_keys
                .press(event.physical_key, input, Instant::now(), waiting);
        }
    }

    pub(crate) fn consume_explorer_ime_key(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        event: &WindowEvent,
    ) -> bool {
        match event {
            WindowEvent::Ime(ime) => {
                let surface = crate::adapters::ui::input::shortcuts::focused_explorer_surface_id(
                    &self.state,
                    engine,
                );
                self.explorer_ime_keys.ime(ime, surface);
                let rename = rename_input_owner(&self.state, engine);
                self.explorer_ime_keys.rename_ime(ime, rename);
            }
            WindowEvent::Focused(_) => self.explorer_ime_keys = ExplorerImeKeys::default(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let rename = rename_input_owner(&self.state, engine);
                let surface = rename
                    .map(InputOwner::surface)
                    .or_else(|| ime_explorer_surface(&self.state, engine));
                let arrived = self.base.gpu.event_arrival();
                if let Some(owner) =
                    self.explorer_ime_keys
                        .take(event.physical_key, arrived, surface)
                    && match owner {
                        InputOwner::Rename { .. } => Some(owner) == rename,
                        _ => true,
                    }
                    && let Some(view) = self.state.explorer_views.get(owner.surface())
                    && match owner {
                        InputOwner::Rename { .. } => true,
                        InputOwner::List(_) => !view.text_input_active(),
                        InputOwner::Find(_) => {
                            !view.addr_editing && view.create.is_none() && view.find.is_some()
                        }
                    }
                {
                    let key = crate::shortcuts::shortcut_lookup_key(
                        &event.logical_key,
                        &event.physical_key,
                        self.base.state.modifiers,
                    );
                    return owner.consumes(
                        &engine.settings.keybindings,
                        &key,
                        self.base.state.modifiers,
                    );
                }
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
#[path = "tests/explorer_ime_rename_tests.rs"]
mod rename_tests;

#[cfg(test)]
#[path = "tests/explorer_ime_owner_tests.rs"]
mod owner_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    #[test]
    fn same_press_remains_owned_across_preedit_end_and_commit() {
        for code in [
            KeyCode::ArrowDown,
            KeyCode::Delete,
            KeyCode::Enter,
            KeyCode::Escape,
        ] {
            let mut keys = ExplorerImeKeys::default();
            let key = PhysicalKey::Code(code);
            keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
            keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
            keys.ime(&Ime::Preedit(String::new(), None), Some(7));
            keys.ime(&Ime::Commit("간".into()), Some(7));
            assert_eq!(
                keys.take(key, Instant::now(), Some(7)),
                Some(InputOwner::List(7))
            );
            keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
            assert!(
                keys.take(key, Instant::now(), Some(7)).is_none(),
                "next genuine key must work"
            );
        }
    }

    #[test]
    fn unforwarded_press_does_not_swallow_a_later_press() {
        let mut keys = ExplorerImeKeys::default();
        let key = PhysicalKey::Code(KeyCode::ArrowDown);
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
        keys.ime(&Ime::Commit("간".into()), Some(7));
        keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
        assert!(keys.take(key, Instant::now(), Some(7)).is_none());
    }

    /// Given 조합 중 explorer 가 같은 물리 키의 누름 둘을 받았고 두 창 사건이 앞 입력 뒤에 줄을 섰다(첫 사건 도착 뒤 둘째
    /// raw 관찰), When 두 사건을 도착 시각으로 차례로 재생하면, Then 각 사건이 자기 관찰과 짝을 지어 둘 다 그 explorer 가
    /// 가진다.
    #[test]
    fn two_held_presses_of_one_key_each_keep_their_observation() {
        let ms = std::time::Duration::from_millis;
        let mut keys = ExplorerImeKeys::default();
        let key = PhysicalKey::Code(KeyCode::ArrowDown);
        let t0 = Instant::now();
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        keys.press(key, Some(InputOwner::List(7)), t0, None);
        let first = t0 + ms(1);
        keys.press(key, Some(InputOwner::List(7)), t0 + ms(2), Some(first));
        let second = t0 + ms(3);
        assert_eq!(keys.take(key, first, Some(7)), Some(InputOwner::List(7)));
        assert_eq!(keys.take(key, second, Some(7)), Some(InputOwner::List(7)));
    }

    /// Given 조합 중 explorer 가 같은 물리 키의 원시 누름을 거듭 관찰했고 창 보류 줄에 선 사건이 없다(App plugin 단축키나
    /// XIM 이 창 사건을 보내지 않아 짝 짓기가 불리지 않았다), When 누름을 더 관찰하면, Then 그 키의 관찰은 뒤에 올 창 사건이
    /// 짝 지을 마지막 하나만 남는다.
    #[test]
    fn observations_with_no_input_waiting_keep_only_the_last_per_key() {
        let mut keys = ExplorerImeKeys::default();
        let key = PhysicalKey::Code(KeyCode::ArrowDown);
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        for _ in 0..50 {
            keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
        }
        assert_eq!(keys.presses[&key].len(), 1);
    }

    /// Given 창 보류 줄에 `first` 에 도착한 사건이 서 있다, When 그 뒤 같은 키 누름을 거듭 관찰하면, Then `first` 까지의
    /// 마지막 관찰과 그 뒤 관찰만 남고 줄 선 사건은 자기 관찰과 짝을 짓는다.
    #[test]
    fn observations_before_the_earliest_waiting_event_are_dropped() {
        let ms = std::time::Duration::from_millis;
        let mut keys = ExplorerImeKeys::default();
        let key = PhysicalKey::Code(KeyCode::ArrowDown);
        let t0 = Instant::now();
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        let first = t0 + ms(2);
        keys.press(key, None, t0, Some(first));
        keys.press(key, Some(InputOwner::List(7)), t0 + ms(1), Some(first));
        keys.press(key, None, t0 + ms(3), Some(first));
        keys.press(key, None, t0 + ms(4), Some(first));
        let seen: Vec<Instant> = keys.presses[&key].iter().map(|(at, _)| *at).collect();
        assert_eq!(seen, [t0 + ms(1), t0 + ms(3), t0 + ms(4)]);
        assert_eq!(keys.take(key, first, Some(7)), Some(InputOwner::List(7)));
    }

    /// Given 보류 중에 A 키 관찰이 쌓였고(줄의 가장 이른 사건보다 뒤), When 보류가 풀린 뒤 다른 키 B 를 누르면, Then A 도
    /// 마지막 관찰 하나만 남는다(경계가 진행하면 모든 키를 정리한다).
    #[test]
    fn a_boundary_advance_trims_the_observations_of_every_key() {
        let ms = std::time::Duration::from_millis;
        let mut keys = ExplorerImeKeys::default();
        let a = PhysicalKey::Code(KeyCode::ArrowDown);
        let b = PhysicalKey::Code(KeyCode::ArrowUp);
        let t0 = Instant::now();
        for n in 1..=3 {
            keys.press(a, None, t0 + ms(n), Some(t0));
        }
        assert_eq!(
            keys.presses[&a].len(),
            3,
            "보류 중에는 줄 선 사건 뒤 관찰을 남긴다"
        );
        keys.press(b, None, t0 + ms(4), None);
        let seen: Vec<Instant> = keys.presses[&a].iter().map(|(at, _)| *at).collect();
        assert_eq!(seen, [t0 + ms(3)]);
    }

    /// Given 같은 보류 중 관찰, When 보류 중에 B 를 누르면, Then A 의 관찰은 줄 선 사건이 짝 지을 수 있어 남는다.
    #[test]
    fn observations_a_waiting_event_can_pair_with_stay_while_another_key_is_pressed() {
        let ms = std::time::Duration::from_millis;
        let mut keys = ExplorerImeKeys::default();
        let a = PhysicalKey::Code(KeyCode::ArrowDown);
        let b = PhysicalKey::Code(KeyCode::ArrowUp);
        let t0 = Instant::now();
        for n in 1..=3 {
            keys.press(a, None, t0 + ms(n), Some(t0));
        }
        keys.press(b, None, t0 + ms(4), Some(t0));
        assert_eq!(keys.presses[&a].len(), 3);
    }

    /// Given 줄에서 앞에 선 사건이 t4 에, 그 뒤에 선 사건이 더 이른 t2 에 도착했다(경계는 가장 이른 t2), When 그 뒤 관찰이
    /// 더 오면, Then t2 사건은 자기 관찰(t1)과 짝을 짓는다.
    #[test]
    fn a_later_queued_event_that_arrived_earlier_keeps_its_own_observation() {
        let ms = std::time::Duration::from_millis;
        let mut keys = ExplorerImeKeys::default();
        let key = PhysicalKey::Code(KeyCode::ArrowDown);
        let t0 = Instant::now();
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        let earliest = t0 + ms(2);
        keys.press(key, Some(InputOwner::List(7)), t0 + ms(1), Some(earliest));
        keys.press(key, None, t0 + ms(3), Some(earliest));
        keys.press(key, None, t0 + ms(5), Some(earliest));
        assert_eq!(keys.take(key, earliest, Some(7)), Some(InputOwner::List(7)));
    }

    #[test]
    fn popup_typing_other_surfaces_and_enabled_mode_do_not_claim_list_keys() {
        let key = PhysicalKey::Code(KeyCode::Delete);
        let mut keys = ExplorerImeKeys::default();
        keys.ime(&Ime::Enabled, Some(7));
        keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
        assert!(keys.take(key, Instant::now(), Some(7)).is_none());
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        keys.press(key, None, Instant::now(), None);
        assert!(keys.take(key, Instant::now(), Some(7)).is_none());
        keys.press(key, Some(InputOwner::List(8)), Instant::now(), None);
        assert!(keys.take(key, Instant::now(), Some(8)).is_none());
        keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
        assert!(keys.take(key, Instant::now(), Some(8)).is_none());
    }

    #[test]
    fn composition_guard_matches_custom_list_bindings_and_leaves_find_and_select_all() {
        use winit::keyboard::{Key, ModifiersState, NamedKey};
        let bindings = crate::settings::KeybindingSettings {
            explorer_cursor_down: vec!["ctrl+j".into()],
            explorer_trash: vec!["ctrl+d".into()],
            ..Default::default()
        };
        let matches =
            |key, mods| crate::shortcuts::explorer_composition_list_key(&bindings, &key, mods);
        assert!(matches(Key::Character("j".into()), ModifiersState::CONTROL));
        assert!(matches(Key::Character("d".into()), ModifiersState::CONTROL));
        assert!(!matches(
            Key::Named(NamedKey::ArrowDown),
            ModifiersState::empty()
        ));
        assert!(!matches(
            Key::Character("f".into()),
            ModifiersState::CONTROL
        ));
        assert!(!matches(
            Key::Character("a".into()),
            ModifiersState::CONTROL
        ));
    }

    #[test]
    fn find_escape_keeps_its_owner_through_commit_but_not_a_new_press() {
        let mut keys = ExplorerImeKeys::default();
        let escape = PhysicalKey::Code(KeyCode::Escape);
        let find = InputOwner::Find(7);
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        keys.press(escape, Some(find), Instant::now(), None);
        keys.ime(&Ime::Preedit(String::new(), None), Some(7));
        keys.ime(&Ime::Commit("간".into()), Some(7));
        assert_eq!(keys.take(escape, Instant::now(), Some(7)), Some(find));
        keys.press(escape, Some(find), Instant::now(), None);
        assert!(keys.take(escape, Instant::now(), Some(7)).is_none());
    }

    #[test]
    fn find_escape_does_not_apply_list_bindings_to_editor_keys() {
        use winit::keyboard::ModifiersState;
        let bindings = crate::settings::KeybindingSettings {
            explorer_cursor_down: vec!["j".into()],
            explorer_clear_selection: vec!["ctrl+g".into()],
            ..Default::default()
        };
        let find = InputOwner::Find(7);
        let modifiers = ModifiersState::empty();
        assert!(find.consumes(&bindings, &Key::Named(NamedKey::Escape), modifiers));
        assert!(!find.consumes(&bindings, &Key::Character("j".into()), modifiers));
        assert!(!find.consumes(&bindings, &Key::Named(NamedKey::ArrowDown), modifiers));
        assert!(InputOwner::List(7).consumes(&bindings, &Key::Character("j".into()), modifiers));
    }

    /// X11 관찰은 줄에 서지 않고 누름이 도착한 때 그 explorer 를 기록한다. 그 키가 정착되지 않은 앞 입력 뒤에 섰다가
    /// 재생될 때 그 사이 포커스가 그 explorer 를 떠났으면(앞 패스가 팝업을 열었다) 재생 시점 주인(`surface`)으로
    /// 거르므로 기록이 그 키를 가져가지 않는다.
    #[test]
    fn an_x11_observed_key_held_behind_input_uses_its_replay_owner() {
        let key = PhysicalKey::Code(KeyCode::ArrowDown);
        let mut keys = ExplorerImeKeys::default();
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
        assert!(keys.take(key, Instant::now(), None).is_none());
    }

    /// 보류 없이 처리한 같은 키는 도착 때 주인이 재생 시점 주인이라 그 explorer 가 가져간다.
    #[test]
    fn an_x11_observed_key_without_a_hold_uses_its_owner() {
        let key = PhysicalKey::Code(KeyCode::ArrowDown);
        let mut keys = ExplorerImeKeys::default();
        keys.ime(&Ime::Preedit("간".into(), Some((3, 3))), Some(7));
        keys.press(key, Some(InputOwner::List(7)), Instant::now(), None);
        assert_eq!(
            keys.take(key, Instant::now(), Some(7)),
            Some(InputOwner::List(7))
        );
    }
}
