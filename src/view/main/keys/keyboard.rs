use crate::runtime::engine::engine_read::EngineRead;
use crate::state::focusing::input_destination::InputDestination;
use winit::event::ElementState;
#[cfg(test)]
use winit::keyboard::NamedKey;
use winit::keyboard::{Key, ModifiersState};

use super::super::MainView;
use crate::app::command::{DomainIntent, SendPayload};
use crate::app::plugins::plugin_glue::shortcut::WindowPluginBindings;
use crate::view::key_event::key_ends_at_latch;
use crate::view::ui::View;

use tasty_view::terminal_key::{
    KeyPayload, KeyboardReadState, KeyboardScrollAction, decide_key_to_terminal,
    should_forward_text,
};

/// 단축키를 처리한 뒤 조합 문자를 버릴지(참) PTY 로 확정 전송할지(거짓). 팝업을 여는 단축키는 조합 문자를 버리고, 그
/// 외에는 PTY로 확정 전송한다. plugin 팝업은 아직 캐시에 없을 수 있으므로 열기 요청 큐도 확인한다
/// (`MainView::after_shortcut_consumed`).
pub(crate) fn shortcut_drops_preedit(state: &crate::state::MainViewState) -> bool {
    state.popups.has_focused()
        || state.plugin_popup_owns_keys()
        || !state.pending_popup_opens.is_empty()
}

impl MainView {
    pub(in super::super) fn handle_keyboard_input(
        &mut self,
        engine: &EngineRead<'_>,
        event: &winit::event::KeyEvent,
        edit_judged: Option<crate::adapters::ui::input::edit_key::EditKey>,
    ) {
        // 더블탭 검출기 공급(사건 도착 시각)과 설정 열기 요청 래치 끝. 래치 노드가 받은 누름은 여기서 끝난다(bare Esc 는
        // 래치 취소).
        let arrived = self.base.gpu.event_arrival();
        let pressed = event.state == ElementState::Pressed;
        let value = self.key_value(event);
        let escape_held = self.base.gpu.egui_escape_held();
        let mut latched = false;
        let ends = key_ends_at_latch(
            &mut self.presentation.double_tap,
            &event.logical_key,
            pressed,
            arrived,
            || {
                latched = self.state.end_key_at_settings_latch(
                    &value,
                    self.key_decision,
                    self.escape_fed,
                    self.base.gpu.egui_input_events_mut(),
                    escape_held,
                );
                latched
            },
        );
        if latched {
            self.mark_dirty();
        }
        if ends {
            return;
        }

        tracing::trace!(target: "tasty::explorer::perf", "key_received");
        // 전체화면 무대가 열려 있으면 배경으로 키를 보내지 않는다.
        if self.try_consume_fullscreen_stage_key(engine, event) {
            return;
        }

        if self.try_consume_double_tap_key(engine) {
            return;
        }

        if self.apply_escape_key_event(event) {
            return;
        }

        // 경로 키는 단계 4 수신자가 egui 수신자면 egui 에 실은 것으로 끝나고, 아니면 단축키·끝 목적지로 간다.
        // 지금 경로로 남는 사건은 egui feed 게이트(`MainViewState::window_feeds_egui`)와 같은
        // `MainViewState::keyboard_overlay_open` 으로 정한다.
        let receiver = self.path_receiver();
        let overlay_open = self.state.window_key_holds_terminal(self.key_decision);

        // 누름 노드로 보낸 반복은 단축키를 다시 고르지 않고 그 노드로 간다(`state::held_keys`).
        let owned = self.held_route == crate::state::focusing::held_keys::HeldRoute::Owned;
        // 편집 판정을 마친 키(넘긴 키)는 뒤 단계가 편집 바인딩으로 다시 고르지 않는다.
        if overlay_open
            && !owned
            && self.try_consume_address_refresh_key(engine, event, edit_judged.is_some())
        {
            return;
        }

        // vi-style 키보드 복사 모드는 그 터미널 노드의 내용이다. 키가 그 터미널에서 끝나면 가로채 PTY 로 보내지 않는다.
        if self.presentation.selection.vi.is_some()
            && self.try_consume_vi_key(engine, event, receiver, overlay_open)
        {
            return;
        }

        // A declined binding has already restored this press's original receiver.
        use crate::adapters::ui::input::key_route::KeyReceiver;
        use tasty_view::surface_key::KeyTarget;
        let target = match receiver {
            Some(KeyReceiver::Surface(id)) => KeyTarget::Surface(id),
            Some(_) => KeyTarget::Other,
            None => KeyTarget::Focused,
        };
        tasty_view::main_view::MainView::deliver_key(
            &mut SurfaceKeyHost { view: self, engine },
            target,
            overlay_open,
            event,
        );
    }

    /// 이 키 사건이 경로 키면 단계 4 수신자.
    fn path_receiver(&self) -> Option<crate::adapters::ui::input::key_route::KeyReceiver> {
        crate::adapters::ui::input::key_nodes::path_receiver(self.key_decision)
    }

    /// 단축키를 찾을 키. 규칙은 [`crate::shortcuts::shortcut_lookup_key`] 가 정한다.
    fn shortcut_lookup_key(&self, event: &winit::event::KeyEvent) -> Key {
        crate::shortcuts::shortcut_lookup_key(
            &event.logical_key,
            &event.physical_key,
            self.base.state.modifiers,
        )
    }

    /// 전체화면 무대가 열려 있으면 배경 단축키와 Escape 처리를 막는다.
    /// 무대 콘텐츠로의 키·IME 전달은 handle_event의 egui 입력 경로에서 처리한다.
    fn try_consume_fullscreen_stage_key(
        &mut self,
        engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        event: &winit::event::KeyEvent,
    ) -> bool {
        // 사용자 지정 종료 키도 일반 단축키와 같은 규칙으로 찾는다.
        let key = self.shortcut_lookup_key(event);
        let decision = stage_key_decision(
            self.state.fullscreen_stage_active(),
            &engine.settings.keybindings.fullscreen_stage_exit,
            &key,
            self.base.state.modifiers,
        );
        match decision {
            StageKeyDecision::PassThrough => false,
            StageKeyDecision::ExitStage => {
                self.discard_pending_double_tap();
                self.state.close_fullscreen_stage();
                self.mark_dirty();
                true
            }
            StageKeyDecision::ConsumeForStage => {
                self.discard_pending_double_tap();
                true
            }
        }
    }

    /// 무대 중에는 double-tap 결과만 버린다.
    /// 검출기에는 press/release를 계속 전달해 실제 키 상태를 유지한다.
    fn discard_pending_double_tap(&mut self) {
        let _discarded = self.presentation.double_tap.take();
    }

    /// double-tap 수식키 단축키를 처리했으면 true를 반환한다.
    fn try_consume_double_tap_key(&mut self, engine: &EngineRead<'_>) -> bool {
        if let Some(dt) = self.presentation.double_tap.take()
            && self.handle_double_tap_shortcut(engine, dt)
        {
            self.reset_modifier_hint_reveal_timer();
            self.mark_dirty();
            return true;
        }
        false
    }

    /// 키보드 단축키를 사용하면 수식키 도움말의 표시 지연을 다시 시작한다.
    /// 팔레트 실행에는 적용하지 않으며 수식키를 누르고 있지 않으면 아무것도 하지 않는다.
    /// 단축키를 실행한 사건이 도착한 시각으로 힌트 대기 시간을 다시 잰다.
    fn reset_modifier_hint_reveal_timer(&mut self) {
        let theme = crate::theme::theme();
        let arrived = self.base.gpu.event_arrival();
        self.state
            .modifier_hint
            .reset_reveal_timer_if_not_shown(&theme, arrived);
    }

    /// 수식키 없는 Escape 누름은 단계 11 적용(`MainViewState::apply_escape_key`)이 사건 시점 수신자(`self.key_decision`)로
    /// 처리한다. 대상인지는 단계 4 와 같은 판정(`key_class::is_bare_escape_press`, 논리 키가 없으면 물리 키)이다.
    /// 처리한 Esc 는 egui 입력에서 빼고, 키 주인이 읽을 몫은 그 원래 사건을 OS 의 반복 값과 함께 넘겨 둔다.
    fn apply_escape_key_event(&mut self, event: &winit::event::KeyEvent) -> bool {
        let value = self.key_value(event);
        let escape_held = self.base.gpu.egui_escape_held();
        if self.escape_fed {
            crate::adapters::ui::popup::key_input::body_keys::note_os_repeat(
                self.base.gpu.egui_input_events_mut(),
                event.repeat,
            );
        }
        let consumed = self.state.apply_escape_key(
            &value,
            self.key_decision,
            self.escape_fed,
            self.base.gpu.egui_input_events_mut(),
            escape_held,
        );
        if consumed {
            self.mark_dirty();
        }
        consumed
    }

    /// Execute the sites reached by this press before egui receives the fallback.
    pub(in super::super) fn dispatch_settled_bindings(
        &mut self,
        engine: &EngineRead<'_>,
        event: &winit::event::KeyEvent,
        edit_judged: bool,
        bindings: &mut WindowPluginBindings,
    ) -> bool {
        self.dispatch_key_commands(engine, &event.logical_key, edit_judged, bindings)
    }

    pub(in super::super) fn dispatch_key_commands(
        &mut self,
        engine: &EngineRead<'_>,
        logical: &Key,
        edit_judged: bool,
        bindings: &mut WindowPluginBindings,
    ) -> bool {
        use crate::adapters::ui::input::key_level::BindingSite;
        use crate::adapters::ui::input::key_nodes::KeyDecision;
        use crate::adapters::ui::input::key_route::KeyReceiver;
        let KeyDecision::Path(mut route) = self.key_decision else {
            return false;
        };
        if !matches!(route.receiver, KeyReceiver::Shortcut { .. }) {
            let Some(edit) = self
                .key_bindings
                .after_popup_edit
                .take()
                .filter(|_| edit_judged)
            else {
                return false;
            };
            self.key_bindings.sites = edit.sites;
        }
        let plan = std::mem::take(&mut self.key_bindings);
        for site in plan.sites {
            if bindings.run_site(site, &mut self.state, engine) {
                return true;
            }
            if let BindingSite::Level(level) = site
                && plan.host.levels.contains(level)
                && self.run_node_host_binding(
                    engine,
                    plan.host.at(level),
                    edit_judged,
                    &plan.target,
                )
            {
                self.presentation.double_tap.on_key_event(
                    logical,
                    true,
                    self.base.gpu.event_arrival(),
                );
                self.after_shortcut_consumed(engine);
                return true;
            }
        }
        route = plan
            .fallback
            .unwrap_or(crate::adapters::ui::input::key_route::Routed {
                receiver: KeyReceiver::Drop,
                port: crate::input::tree::InputPort::None,
                ..route
            });
        self.key_decision = KeyDecision::Path(route);
        false
    }

    /// html 주소 띠만 키보드 포커스를 가졌으면 공통 새로고침 키를 그 띠의 surface 로 보낸다.
    /// 다른 입력 게이트가 열렸으면 처리하지 않는다. 띠의 입력 문자·커서·IME 는 egui 가 그대로 받는다.
    fn try_consume_address_refresh_key(
        &mut self,
        engine: &EngineRead<'_>,
        event: &winit::event::KeyEvent,
        clipboard_judged: bool,
    ) -> bool {
        let Some(sid) = self.state.html_address.focused_surface() else {
            return false;
        };
        if self.state.keyboard_overlay_open_besides_html_address()
            || self.state.fullscreen_stage_active()
        {
            return false;
        }
        // 같은 키가 편집이나 주소창 포커스에도 묶였으면 그쪽이 이기고 새로고침하지 않는다. 공통 판정이
        // 넘긴 클립보드 편집 키는 그 밖의 바인딩으로 판정한다.
        let key = self.shortcut_lookup_key(event);
        if super::super::keys::html_address_keys::address_key_action(
            &engine.settings.keybindings,
            &key,
            self.base.state.modifiers,
            clipboard_judged,
        ) != Some(super::super::keys::html_address_keys::AddressKeyAction::Refresh)
        {
            return false;
        }
        if !crate::adapters::ui::input::shortcuts::request_surface_refresh(
            &mut self.state,
            engine,
            sid,
            crate::intent::RefreshTrigger::Shortcut,
        ) {
            return false;
        }
        tracing::debug!(
            target: "tasty::refresh",
            "html address band key requested a refresh of surface {sid}"
        );
        self.mark_dirty();
        true
    }

    /// winit과 native webview가 단축키 처리 뒤 함께 사용하는 후처리.
    pub(crate) fn after_shortcut_consumed(&mut self, engine: &EngineRead<'_>) {
        self.reset_modifier_hint_reveal_timer();
        if self.presentation.ime_preedit.is_some() {
            if shortcut_drops_preedit(&self.state) {
                self.clear_ime_preedit(engine);
            } else {
                self.flush_ime_preedit(engine);
            }
        }
        self.try_enter_vi_copy_mode(engine);
        self.mark_dirty();
    }

    /// vi 복사 모드의 키를 처리한다. physical key 대체는 Ctrl만 누른 경우에 적용한다.
    fn try_consume_vi_key(
        &mut self,
        engine: &EngineRead<'_>,
        event: &winit::event::KeyEvent,
        receiver: Option<crate::adapters::ui::input::key_route::KeyReceiver>,
        overlay_open: bool,
    ) -> bool {
        use super::super::keys::vi_key_node::{ViKeyStep, vi_key_step};
        let Some(vi_sid) = self
            .presentation
            .selection
            .vi
            .as_ref()
            .map(|vi| vi.surface_id)
        else {
            return false;
        };
        let visible = engine.as_ref().visible_terminal(vi_sid).is_some();
        let minimized = engine.live.suppresses_body_input(vi_sid);
        let focused = self.state.focused_surface_id(engine);
        match vi_key_step(vi_sid, visible, minimized, receiver, overlay_open, focused) {
            ViKeyStep::End => {
                self.presentation.selection.vi = None;
                self.mark_dirty();
                return true;
            }
            ViKeyStep::Pass => return false,
            ViKeyStep::Handle => {}
        }
        let vi_key = if self.base.state.modifiers.control_key() {
            crate::shortcuts::physical_key_to_logical(&event.physical_key)
                .unwrap_or_else(|| event.logical_key.clone())
        } else {
            event.logical_key.clone()
        };
        if self.try_handle_vi_key(engine, &vi_key, self.base.state.modifiers) {
            self.mark_dirty();
            return true;
        }
        false
    }

    /// 받은 터미널 `sid`로 키를 보낸다. 줄바꿈 설정·터미널 상태·전송 대상·스크롤이 모두 그 surface 다. IME 조합 문자는
    /// Commit에서 보낸다.
    fn forward_key_to_terminal(
        &mut self,
        engine: &EngineRead<'_>,
        sid: u32,
        event: &winit::event::KeyEvent,
    ) {
        // Commit이 따로 오지 않는 ASCII 문자와 구두점은 여기서 전달한다.
        let text_for_terminal = if self.presentation.ime_active {
            match &event.text {
                Some(t) if t.as_str().is_ascii() => &event.text,
                _ => &None,
            }
        } else {
            &event.text
        };
        // IME 조합 중에도 Ctrl+문자 입력을 위해 물리 키를 사용한다.
        let terminal_key = self.shortcut_lookup_key(event);

        self.send_terminal_key(
            engine,
            sid,
            &terminal_key,
            text_for_terminal,
            self.base.state.modifiers,
        );
    }

    pub(in super::super) fn send_terminal_key(
        &mut self,
        engine: &EngineRead<'_>,
        sid: u32,
        terminal_key: &Key,
        text_for_terminal: &Option<winit::keyboard::SmolStr>,
        modifiers: ModifiersState,
    ) {
        // Option as Meta 설정은 macOS에만 있으므로 다른 플랫폼은 false를 쓴다.
        #[cfg(target_os = "macos")]
        let option_as_meta = engine.settings.general.option_as_meta;
        #[cfg(not(target_os = "macos"))]
        let option_as_meta = false;

        let shift_enter_newline = shift_enter_newline_for(engine, Some(sid));

        let read_state = engine.as_ref().visible_terminal(sid).map(|t| {
            let win32_console = t.win32_console_input();
            t.with_view(&self.state.terminal_views.get(engine, sid), |view| {
                KeyboardReadState {
                    shift_enter_newline,
                    app_cursor: view.application_cursor_keys(),
                    is_alt_screen: view.is_alternate_screen(),
                    scroll_offset: view.scroll_offset(),
                    rows: view.rows(),
                    option_as_meta,
                    win32_console,
                }
            })
        });

        if let Some(rs) = read_state {
            let outcome = decide_key_to_terminal(rs, terminal_key, text_for_terminal, modifiers);

            for payload in outcome.payloads {
                let payload = match payload {
                    KeyPayload::Bytes(bytes) => SendPayload::Bytes(bytes),
                    KeyPayload::Text(text) => SendPayload::Text(text),
                };
                self.state.dispatch_intent(
                    DomainIntent::SendToSurface {
                        surface_id: sid,
                        payload,
                    }
                    .from_user_shortcut("keyboard_input"),
                );
            }

            self.apply_keyboard_scroll_action(engine, sid, outcome.scroll_action);

            if outcome.dirty {
                self.base.state.dirty = true;
            }

            if outcome.sent {
                self.presentation.ime_cursor_advance = 0;
                if self.presentation.selection.mouse.is_some() {
                    self.presentation.selection.mouse = None;
                    self.base.state.dirty = true;
                }
            }
        }
    }

    /// 포커스된 egui-mesh surface로 Key와 허용된 Text 이벤트를 보낸다.
    /// should_forward_text가 수식키·제어문자·IME 조합 문자를 걸러낸다.
    fn forward_key_to_egui_mesh(&mut self, surface_id: u32, event: &winit::event::KeyEvent) {
        self.egui_mesh_push_key(surface_id, event);

        if let Some(text) = &event.text {
            let is_cmd =
                self.base.state.modifiers.control_key() || self.base.state.modifiers.super_key();
            if should_forward_text(text.as_str(), is_cmd, self.presentation.ime_active) {
                self.egui_mesh_push_text(surface_id, text.as_str());
            }
        }
        self.mark_dirty();
    }

    /// [`Self::forward_key_to_egui_mesh`]의 attach mesh mirror 대응 — 목적지가
    /// 원격 plugin 이라는 점만 다르다.
    fn forward_key_to_attach_mesh(&mut self, surface_id: u32, event: &winit::event::KeyEvent) {
        self.attach_mesh_push_key(surface_id, event);

        if let Some(text) = &event.text {
            let is_cmd =
                self.base.state.modifiers.control_key() || self.base.state.modifiers.super_key();
            if should_forward_text(text.as_str(), is_cmd, self.presentation.ime_active) {
                self.attach_mesh_push_text(surface_id, text.as_str());
            }
        }
        self.mark_dirty();
    }

    /// 터미널 `sid`의 읽기 차용이 끝난 뒤 그 스크롤 상태를 변경한다.
    fn apply_keyboard_scroll_action(
        &mut self,
        engine: &EngineRead<'_>,
        sid: u32,
        action: KeyboardScrollAction,
    ) {
        self.state
            .terminal_views
            .update(&engine.as_ref(), sid, |viewport, cut| match action {
                KeyboardScrollAction::None => {}
                KeyboardScrollAction::ScrollUp(n) => viewport.scroll_up(cut, n),
                KeyboardScrollAction::ScrollDown(n) => viewport.scroll_down(cut, n),
                KeyboardScrollAction::ScrollToBottom => viewport.scroll_to_bottom(),
            });
    }

    pub(in super::super) fn handle_ime(
        &mut self,
        engine: &EngineRead<'_>,
        ime_event: winit::event::Ime,
        egui_consumed: bool,
    ) {
        super::super::keys::ime::handle_event(self, engine, ime_event, egui_consumed);
    }
}

/// 앱별 Shift+Enter 규칙. 이름은 로컬 폴링 값이고 mirror면 서버가 보낸 원격 전경 이름이다.
/// 규칙은 인코딩하는 이 클라이언트의 설정으로 판단한다.
fn shift_enter_newline_for(
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    surface_id: Option<u32>,
) -> bool {
    engine
        .settings
        .terminal_input
        .shift_enter_newline(surface_id.and_then(|sid| engine.foreground_name(sid)))
}

/// egui-mesh surface 로 `Text` wire 이벤트를 forward 할지 판정(egui-winit 미러 +
// 키 처리 결과는 GPU 없이 확인한다. 실제 이벤트 전달은 별도 검증 대상이다.
#[derive(Debug, PartialEq, Eq)]
enum StageKeyDecision {
    /// 무대 없음 — 기존 파이프라인(1단계~)으로 그대로 흘린다.
    PassThrough,
    /// 무대 있음 + 종료 키 — 무대를 닫고 소비. 뒤로 전파하지 않는다.
    ExitStage,
    /// 무대 있음 + 그 외 키 — 무대 콘텐츠(egui)가 이미 받았다. 뒤로 전파하지 않는다.
    ConsumeForStage,
}

fn stage_key_decision(
    stage_active: bool,
    exit_bindings: &[String],
    key: &Key,
    mods: ModifiersState,
) -> StageKeyDecision {
    if !stage_active {
        return StageKeyDecision::PassThrough;
    }
    if stage_exit_key_matches(exit_bindings, key, mods) {
        StageKeyDecision::ExitStage
    } else {
        StageKeyDecision::ConsumeForStage
    }
}

// 무대가 없으면 무대 종료 키를 소비하지 않는다. 종료 키가 비어 있으면 버튼으로 닫는다.
fn stage_exit_key_matches(exit_bindings: &[String], key: &Key, mods: ModifiersState) -> bool {
    crate::shortcuts::matches_any_binding(exit_bindings, key, mods)
}

#[cfg(test)]
mod shift_enter_rule_tests {
    use super::shift_enter_newline_for;

    /// mirror는 서버가 보낸 원격 이름으로 규칙을 적용하고, 이름이 사라지면 기본 인코딩으로 돌아간다.
    #[test]
    fn a_mirror_follows_the_rule_of_the_pushed_remote_name() {
        let (_, mut session) = crate::state::tests::test_mirror_state();
        let mut e = session.borrow_mut();
        let sid = e
            .workspace_at(0)
            .expect("workspace index is valid")
            .all_surface_ids()[0];
        e.runtime.settings.terminal_input.rules =
            vec![tasty_settings::terminal_input::TerminalInputRule {
                app: "claude".into(),
                shift_enter_newline: true,
            }];
        assert!(!shift_enter_newline_for(&e.read(), Some(sid)), "첫 값 전");
        e.set_mirror_surface_foreground(sid, Some("claude.exe".into()));
        assert!(shift_enter_newline_for(&e.read(), Some(sid)));
        e.set_mirror_surface_foreground(sid, Some("bash".into()));
        assert!(!shift_enter_newline_for(&e.read(), Some(sid)));
        e.set_mirror_surface_foreground(sid, None);
        assert!(!shift_enter_newline_for(&e.read(), Some(sid)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn esc() -> Key {
        Key::Named(NamedKey::Escape)
    }

    fn no_mods() -> ModifiersState {
        ModifiersState::empty()
    }

    // macOS의 Command와 다른 플랫폼의 Alt를 구분한다.
    #[cfg(target_os = "macos")]
    const BINDING_ALT: ModifiersState = ModifiersState::SUPER;
    #[cfg(not(target_os = "macos"))]
    const BINDING_ALT: ModifiersState = ModifiersState::ALT;

    // 기본 설정의 실제 종료 키와 처리 결과를 대조한다.
    fn default_exit_bindings() -> Vec<String> {
        crate::settings::KeybindingSettings::default().fullscreen_stage_exit
    }

    #[test]
    fn stage_gate_blocks_escape_from_reaching_popup_close() {
        assert_eq!(
            stage_key_decision(true, &default_exit_bindings(), &esc(), no_mods()),
            StageKeyDecision::ExitStage
        );
    }

    /// 무대가 없으면 0단계는 no-op — ESC 가 기존 4단계 경로로 그대로 내려간다.
    #[test]
    fn stage_gate_is_noop_when_no_stage() {
        assert_eq!(
            stage_key_decision(false, &default_exit_bindings(), &esc(), no_mods()),
            StageKeyDecision::PassThrough
        );
        assert_eq!(
            stage_key_decision(
                false,
                &default_exit_bindings(),
                &Key::Character("a".into()),
                no_mods()
            ),
            StageKeyDecision::PassThrough
        );
    }

    /// 종료 키가 아닌 키는 무대가 소비한다 — 단축키(6단계)·vi(7단계)·터미널
    /// forward(9단계) 어디로도 내려가지 않는다.
    #[test]
    fn stage_swallows_every_other_key() {
        for key in [
            Key::Character("a".into()),
            Key::Named(NamedKey::Enter),
            Key::Named(NamedKey::Tab),
            Key::Named(NamedKey::ArrowDown),
        ] {
            assert_eq!(
                stage_key_decision(true, &default_exit_bindings(), &key, no_mods()),
                StageKeyDecision::ConsumeForStage,
                "무대가 열려 있는데 배경으로 {key:?} 입력이 전달됐다"
            );
        }
    }

    /// 종료 키 판정은 한 곳(`stage_exit_key_matches`)에만 있고, 값은
    /// `KeybindingSettings` 에서 온다 — 기본 프리셋이 ESC 다.
    #[test]
    fn stage_exit_key_is_escape_by_default() {
        let kb = default_exit_bindings();
        assert!(stage_exit_key_matches(&kb, &esc(), no_mods()));
        assert!(!stage_exit_key_matches(
            &kb,
            &Key::Named(NamedKey::Enter),
            no_mods()
        ));
    }

    // 설정에서 읽은 종료 키를 사용한다.
    #[test]
    fn stage_exit_follows_the_configured_binding() {
        let rebound = vec!["ctrl+alt+q".to_string()];
        let ctrl_alt = ModifiersState::CONTROL | BINDING_ALT;
        assert_eq!(
            stage_key_decision(true, &rebound, &Key::Character("q".into()), ctrl_alt),
            StageKeyDecision::ExitStage
        );
        assert_eq!(
            stage_key_decision(true, &rebound, &esc(), no_mods()),
            StageKeyDecision::ConsumeForStage,
            "재바인딩 후에도 ESC 가 무대를 닫았다 — 하드코딩이 남아 있다"
        );
    }

    /// 바인딩이 비면 키보드 종료 수단만 사라진다 — 다른 키가 뒤로 새지 않는 성질은
    /// 그대로다. 탈출은 무대 셸이 항상 그리는 종료 버튼이 담당한다.
    #[test]
    fn empty_binding_leaves_the_stage_up_without_leaking_keys() {
        assert_eq!(
            stage_key_decision(true, &[], &esc(), no_mods()),
            StageKeyDecision::ConsumeForStage
        );
        assert_eq!(
            stage_key_decision(true, &[], &Key::Named(NamedKey::Enter), no_mods()),
            StageKeyDecision::ConsumeForStage
        );
    }

    /// 단계 11 맨 앞에 키 사건 하나를 넣는다. `latched` 면 래치 노드가 그 누름을 받는다. 끝났으면 참이다.
    fn latch_step(
        d: &mut crate::double_tap::DoubleTapDetector,
        key: &Key,
        pressed: bool,
        latched: bool,
    ) -> bool {
        crate::view::key_event::key_ends_at_latch(
            d,
            key,
            pressed,
            std::time::Instant::now(),
            || latched,
        )
    }

    /// Given 설정 열기 요청 래치 중, When Ctrl 을 두 번 탭하고(래치 노드가 누름을 받는다) 래치가 풀린 뒤 다른 키를
    /// 누르면, Then 래치 안의 탭은 더블탭이 되지 않아 그 키에서 꺼낼 더블탭이 없다.
    #[test]
    fn modifier_taps_under_the_settings_latch_make_no_double_tap() {
        let mut d = crate::double_tap::DoubleTapDetector::new();
        let ctrl = Key::Named(NamedKey::Control);
        assert!(latch_step(&mut d, &ctrl, true, true));
        assert!(latch_step(&mut d, &ctrl, false, false));
        assert!(latch_step(&mut d, &ctrl, true, true));
        assert!(latch_step(&mut d, &ctrl, false, false));
        assert!(!latch_step(
            &mut d,
            &Key::Character("a".into()),
            true,
            false
        ));
        assert_eq!(d.take(), None);
    }

    /// Given 래치가 없다, When Ctrl 을 두 번 탭하면, Then 둘째 누름에서 더블탭을 꺼낸다.
    #[test]
    fn modifier_taps_without_the_latch_make_a_double_tap() {
        let mut d = crate::double_tap::DoubleTapDetector::new();
        let ctrl = Key::Named(NamedKey::Control);
        assert!(!latch_step(&mut d, &ctrl, true, false));
        assert!(latch_step(&mut d, &ctrl, false, false));
        assert!(!latch_step(&mut d, &ctrl, true, false));
        assert_eq!(d.take(), Some(crate::double_tap::DoubleTapKey::Ctrl));
    }
}

/// 키 사건의 egui 키와 누름 단계(`MainView::held_key` 와 같은 판정).
struct SurfaceKeyHost<'a, 'e> {
    view: &'a mut MainView,
    engine: &'a EngineRead<'e>,
}
impl tasty_view::surface_key::SurfaceKeyPort for SurfaceKeyHost<'_, '_> {
    fn surface_destination(&self, id: u32) -> InputDestination {
        self.view.state.surface_input_destination(self.engine, id)
    }
    fn focused_destination(&self, overlay: bool) -> (InputDestination, Option<u32>) {
        (
            self.view.state.input_destination(self.engine, overlay),
            self.view.state.focused_surface_id(self.engine),
        )
    }
    fn note_press(&mut self, id: u32, event: &winit::event::KeyEvent) {
        self.view.state.note_press_node(
            self.engine,
            egui_key_phase(event),
            crate::adapters::ui::input::key_route::KeyReceiver::Surface(id),
        );
    }
    fn terminal(&mut self, id: u32, event: &winit::event::KeyEvent) {
        self.view.forward_key_to_terminal(self.engine, id, event);
    }
    fn local_mesh(&mut self, id: u32, event: &winit::event::KeyEvent) {
        self.view.forward_key_to_egui_mesh(id, event);
    }
    fn remote_mesh(&mut self, id: u32, event: &winit::event::KeyEvent) {
        self.view.forward_key_to_attach_mesh(id, event);
    }
    fn record_typing(&mut self, id: u32) {
        self.view.record_typing_intent(self.engine, id);
    }
    fn body_input_closed(&self, id: u32) -> bool {
        self.engine.live.suppresses_body_input(id)
    }
}

fn egui_key_phase(
    event: &winit::event::KeyEvent,
) -> Option<(egui::Key, crate::state::focusing::held_keys::KeyPhase)> {
    crate::adapters::ui::input::key_class::egui_key(&event.logical_key, event.physical_key).map(
        |k| {
            (
                k,
                crate::state::focusing::held_keys::KeyPhase::of(
                    event.state == ElementState::Pressed,
                    event.repeat,
                ),
            )
        },
    )
}
