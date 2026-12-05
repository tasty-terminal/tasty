use crate::runtime::engine_read::EngineRead;
use crate::state::input_destination::InputDestination;
use winit::event::ElementState;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::MainView;
use crate::app::command::{DomainIntent, SendPayload};
use crate::app::plugin_glue::shortcut::WindowPluginBindings;
use crate::view::key_event::key_ends_at_latch;
use crate::view::ui::View;

/// `decide_key_to_terminal` 의 입력 — 현재 focused terminal 의 read-only 상태.
/// UI 가 sequence 결정에 필요한 정보만 추출. terminal mut borrow 불필요.
struct KeyboardReadState {
    shift_enter_newline: bool,
    app_cursor: bool,
    is_alt_screen: bool,
    scroll_offset: usize,
    rows: usize,
    /// macOS "Option as Meta" 설정 값. 호출부가 cfg 분기로 채운다(비-macOS=false).
    /// 켜져 있으면 Option(Alt)+문자가 `ESC` + base 문자 Meta 시퀀스로 인코딩된다.
    option_as_meta: bool,
    /// 입력을 읽는 PTY가 Windows 콘솔(ConPTY)이다. mirror는 클라이언트가 아니라 서버 OS를 따른다.
    win32_console: bool,
}

/// 키 처리 뒤 호출자가 적용할 터미널 스크롤 동작. PTY 전송과 별도로 처리한다.
enum KeyboardScrollAction {
    None,
    ScrollUp(usize),
    ScrollDown(usize),
    ScrollToBottom,
}

/// `decide_key_to_terminal` 의 반환. PTY input 은 `payloads` 로 Intent 큐잉,
/// 터미널 자체 mutate 는 `scroll_action` 으로 호출자가 처리.
struct KeyboardSendOutcome {
    payloads: Vec<SendPayload>,
    scroll_action: KeyboardScrollAction,
    dirty: bool,
    sent: bool,
}

/// 단축키를 처리한 뒤 조합 문자를 버릴지(참) PTY 로 확정 전송할지(거짓). 팝업을 여는 단축키는 조합 문자를 버리고, 그
/// 외에는 PTY로 확정 전송한다. plugin 팝업은 아직 캐시에 없을 수 있으므로 열기 요청 큐도 확인한다
/// (`MainView::after_shortcut_consumed`).
pub(crate) fn shortcut_drops_preedit(state: &crate::state::MainViewState) -> bool {
    state.popups.has_focused()
        || state.plugin_popup_owns_keys()
        || !state.pending_popup_opens.is_empty()
}

impl MainView {
    pub(super) fn handle_keyboard_input(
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
            &mut self.double_tap,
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
        let owned = self.held_route == crate::state::held_keys::HeldRoute::Owned;
        // 편집 판정을 마친 키(넘긴 키)는 뒤 단계가 편집 바인딩으로 다시 고르지 않는다.
        if overlay_open
            && !owned
            && self.try_consume_address_refresh_key(engine, event, edit_judged.is_some())
        {
            return;
        }

        // vi-style 키보드 복사 모드는 그 터미널 노드의 내용이다. 키가 그 터미널에서 끝나면 가로채 PTY 로 보내지 않는다.
        if self.vi_copy.is_some() && self.try_consume_vi_key(engine, event, receiver, overlay_open)
        {
            return;
        }

        // A declined binding has already restored this press's original receiver.
        use crate::adapters::ui::input::key_route::KeyReceiver;
        let (destination, typing_surface_id) = match receiver {
            Some(KeyReceiver::Surface(sid)) => {
                (self.state.surface_input_destination(engine, sid), Some(sid))
            }
            Some(_) => return,
            None => (
                self.state.input_destination(engine, overlay_open),
                self.state.focused_surface_id(engine),
            ),
        };

        // markdown/image 등 egui-mesh surface 면 plugin 으로, attach mesh mirror 면 원격 plugin 으로 Key/Text 를
        // 보낸다. html/empty/None 등 입력을 받지 않는 surface 는 no-op 이다.
        // 끝 목적지 surface 가 받은 누름은 그 surface 가 누름 노드다(`state::held_keys`).
        if let InputDestination::Terminal(sid)
        | InputDestination::EguiMesh(sid)
        | InputDestination::AttachMesh(sid) = destination
        {
            let held = egui_key_phase(event);
            self.state.note_press_node(
                engine,
                held,
                crate::adapters::ui::input::key_route::KeyReceiver::Surface(sid),
            );
        }
        match destination {
            InputDestination::Overlay => return,
            InputDestination::Terminal(sid) => self.forward_key_to_terminal(engine, sid, event),
            InputDestination::EguiMesh(sid) => self.forward_key_to_egui_mesh(sid, event),
            InputDestination::AttachMesh(sid) => self.forward_key_to_attach_mesh(sid, event),
            InputDestination::Other(_) => {}
        }

        if let Some(sid) = typing_surface_id {
            self.record_typing_intent(engine, sid);
        }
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
        engine: &crate::runtime::engine_read::EngineRead<'_>,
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
        let _discarded = self.double_tap.take();
    }

    /// double-tap 수식키 단축키를 처리했으면 true를 반환한다.
    fn try_consume_double_tap_key(&mut self, engine: &EngineRead<'_>) -> bool {
        if let Some(dt) = self.double_tap.take()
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
    /// 처리한 Esc 는 egui 입력에서 빼고, 키 주인이 읽을 몫은 그 원래 사건을 넘겨 둔다.
    fn apply_escape_key_event(&mut self, event: &winit::event::KeyEvent) -> bool {
        let value = self.key_value(event);
        let escape_held = self.base.gpu.egui_escape_held();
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
    pub(super) fn dispatch_settled_bindings(
        &mut self,
        engine: &EngineRead<'_>,
        event: &winit::event::KeyEvent,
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
        let key = self.shortcut_lookup_key(event);
        let plan = std::mem::take(&mut self.key_bindings);
        for site in plan.sites {
            if bindings.run_site(site, &mut self.state, engine) {
                return true;
            }
            if let BindingSite::Level(level) = site
                && plan.host.contains(level)
                && self.run_node_host_binding(
                    engine,
                    &key,
                    self.base.state.modifiers,
                    edit_judged,
                    &plan.target,
                    level,
                )
            {
                self.double_tap.on_key_event(
                    &event.logical_key,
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
        if super::html_address_keys::address_key_action(
            &engine.settings.keybindings,
            &key,
            self.base.state.modifiers,
            clipboard_judged,
        ) != Some(super::html_address_keys::AddressKeyAction::Refresh)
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
        if self.ime_preedit.is_some() {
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
        use super::vi_key_node::{ViKeyStep, vi_key_step};
        let Some(vi_sid) = self.vi_copy.as_ref().map(|vi| vi.surface_id) else {
            return false;
        };
        let visible = engine.as_ref().visible_terminal(vi_sid).is_some();
        let focused = self.state.focused_surface_id(engine);
        match vi_key_step(vi_sid, visible, receiver, overlay_open, focused) {
            ViKeyStep::End => {
                self.vi_copy = None;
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
        let text_for_terminal = if self.ime_active {
            match &event.text {
                Some(t) if t.as_str().is_ascii() => &event.text,
                _ => &None,
            }
        } else {
            &event.text
        };
        // IME 조합 중에도 Ctrl+문자 입력을 위해 물리 키를 사용한다.
        let terminal_key = self.shortcut_lookup_key(event);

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
            let outcome = Self::decide_key_to_terminal(
                rs,
                &terminal_key,
                text_for_terminal,
                self.base.state.modifiers,
            );

            for payload in outcome.payloads {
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
                self.ime_cursor_advance = 0;
                if self.text_selection.is_some() {
                    self.text_selection = None;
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
            if should_forward_text(text.as_str(), is_cmd, self.ime_active) {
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
            if should_forward_text(text.as_str(), is_cmd, self.ime_active) {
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

    /// 키를 PTY 전송 데이터와 스크롤 동작으로 변환한다. 실제 반영은 호출자가 한다.
    fn decide_key_to_terminal(
        state: KeyboardReadState,
        key: &Key,
        text: &Option<winit::keyboard::SmolStr>,
        modifiers: ModifiersState,
    ) -> KeyboardSendOutcome {
        let mut payloads: Vec<SendPayload> = Vec::new();
        let mut scroll_action = KeyboardScrollAction::None;
        let mut dirty = false;
        let mut sent = false;

        let is_scrollback_key = !state.is_alt_screen
            && matches!(
                key.as_ref(),
                Key::Named(NamedKey::PageUp) | Key::Named(NamedKey::PageDown)
            );

        let push_bytes = |payloads: &mut Vec<SendPayload>, bytes: &[u8]| {
            payloads.push(SendPayload::Bytes(bytes.to_vec()));
        };

        match key.as_ref() {
            Key::Named(NamedKey::Enter) => {
                if modifiers == ModifiersState::SHIFT && state.shift_enter_newline {
                    push_bytes(&mut payloads, b"\n");
                } else if modifiers.shift_key() {
                    if state.win32_console {
                        push_bytes(&mut payloads, &win32_key_press(13, 13, modifiers));
                    } else {
                        // Unix PTYs pass CSI-u through to the application.
                        // Kitty keyboard protocol: CSI 13 ; 2 u (Shift+Enter)
                        push_bytes(&mut payloads, b"\x1b[13;2u");
                    }
                } else {
                    push_bytes(&mut payloads, b"\r");
                }
                sent = true;
            }
            Key::Named(NamedKey::Backspace) => {
                push_bytes(&mut payloads, b"\x7f");
                sent = true;
            }
            Key::Named(NamedKey::Tab) => {
                if modifiers.shift_key() {
                    push_bytes(&mut payloads, b"\x1b[Z");
                } else {
                    push_bytes(&mut payloads, b"\t");
                }
                sent = true;
            }
            Key::Named(NamedKey::Escape) => {
                push_bytes(&mut payloads, b"\x1b");
                sent = true;
            }
            Key::Named(
                arrow @ (NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::ArrowRight
                | NamedKey::ArrowLeft),
            ) => {
                let suffix = match arrow {
                    NamedKey::ArrowUp => 'A',
                    NamedKey::ArrowDown => 'B',
                    NamedKey::ArrowRight => 'C',
                    NamedKey::ArrowLeft => 'D',
                    _ => unreachable!(),
                };
                // xterm cursor modifiers: 1 + Shift + 2*Alt + 4*Control.
                // Use physical Alt (Option on macOS), not the host binding's
                // `alt` token (Command on macOS). Super keeps its old behavior.
                // Option-as-Meta only affects characters, not cursor keys.
                let parameter = 1
                    + u8::from(modifiers.shift_key())
                    + 2 * u8::from(modifiers.alt_key())
                    + 4 * u8::from(modifiers.control_key());
                let sequence = if parameter == 1 {
                    let prefix = if state.app_cursor { 'O' } else { '[' };
                    format!("\x1b{prefix}{suffix}")
                } else {
                    // Modified arrows use CSI even in application cursor mode.
                    format!("\x1b[1;{parameter}{suffix}")
                };
                push_bytes(&mut payloads, sequence.as_bytes());
                sent = true;
            }
            Key::Named(NamedKey::Home) => {
                push_bytes(&mut payloads, b"\x1b[H");
                sent = true;
            }
            Key::Named(NamedKey::End) => {
                push_bytes(&mut payloads, b"\x1b[F");
                sent = true;
            }
            Key::Named(NamedKey::PageUp) => {
                if state.is_alt_screen {
                    push_bytes(&mut payloads, b"\x1b[5~");
                    sent = true;
                } else {
                    scroll_action = KeyboardScrollAction::ScrollUp(state.rows);
                    dirty = true;
                }
            }
            Key::Named(NamedKey::PageDown) => {
                if state.is_alt_screen {
                    push_bytes(&mut payloads, b"\x1b[6~");
                    sent = true;
                } else {
                    scroll_action = KeyboardScrollAction::ScrollDown(state.rows);
                    dirty = true;
                }
            }
            Key::Named(NamedKey::Insert) => {
                push_bytes(&mut payloads, b"\x1b[2~");
                sent = true;
            }
            Key::Named(NamedKey::Delete) => {
                push_bytes(&mut payloads, b"\x1b[3~");
                sent = true;
            }
            Key::Named(NamedKey::F1) => {
                push_bytes(&mut payloads, b"\x1bOP");
                sent = true;
            }
            Key::Named(NamedKey::F2) => {
                push_bytes(&mut payloads, b"\x1bOQ");
                sent = true;
            }
            Key::Named(NamedKey::F3) => {
                push_bytes(&mut payloads, b"\x1bOR");
                sent = true;
            }
            Key::Named(NamedKey::F4) => {
                push_bytes(&mut payloads, b"\x1bOS");
                sent = true;
            }
            Key::Named(NamedKey::F5) => {
                push_bytes(&mut payloads, b"\x1b[15~");
                sent = true;
            }
            Key::Named(NamedKey::F6) => {
                push_bytes(&mut payloads, b"\x1b[17~");
                sent = true;
            }
            Key::Named(NamedKey::F7) => {
                push_bytes(&mut payloads, b"\x1b[18~");
                sent = true;
            }
            Key::Named(NamedKey::F8) => {
                push_bytes(&mut payloads, b"\x1b[19~");
                sent = true;
            }
            Key::Named(NamedKey::F9) => {
                push_bytes(&mut payloads, b"\x1b[20~");
                sent = true;
            }
            Key::Named(NamedKey::F10) => {
                push_bytes(&mut payloads, b"\x1b[21~");
                sent = true;
            }
            Key::Named(NamedKey::F11) => {
                push_bytes(&mut payloads, b"\x1b[23~");
                sent = true;
            }
            Key::Named(NamedKey::F12) => {
                push_bytes(&mut payloads, b"\x1b[24~");
                sent = true;
            }
            _ => {
                // Ctrl+letter → send control character (0x01-0x1A)
                if modifiers.control_key()
                    && !modifiers.alt_key()
                    && let Key::Character(c) = key
                    && let Some(ch) = c.chars().next()
                    && ch.is_ascii_alphabetic()
                {
                    let ctrl_char = (ch.to_ascii_lowercase() as u8) - b'a' + 1;
                    if state.win32_console && ctrl_char == b'\n' {
                        // ConPTY decodes bare LF as Ctrl+Enter (VK_RETURN), not
                        // Ctrl+J. Native console readers need the original VK_J.
                        push_bytes(&mut payloads, &win32_key_press(b'J', ctrl_char, modifiers));
                    } else {
                        push_bytes(&mut payloads, &[ctrl_char]);
                    }
                    sent = true;
                    return KeyboardSendOutcome {
                        payloads,
                        scroll_action,
                        dirty,
                        sent,
                    };
                }
                // Option as Meta는 조합된 문자 대신 물리 키의 US 문자를 사용한다.
                if state.option_as_meta
                    && modifiers.alt_key()
                    && !modifiers.control_key()
                    && !modifiers.super_key()
                    && let Key::Character(c) = key
                    && let Some(ch) = c.chars().next()
                {
                    let mut buf = vec![0x1b_u8];
                    let mut utf8 = [0u8; 4];
                    buf.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
                    push_bytes(&mut payloads, &buf);
                    sent = true;
                    // text 분기로 내려가 특수문자가 중복 전송되지 않도록 early return.
                    return KeyboardSendOutcome {
                        payloads,
                        scroll_action,
                        dirty,
                        sent,
                    };
                }
                if let Some(text) = text {
                    let s = text.as_str();
                    if !s.is_empty() {
                        payloads.push(SendPayload::Text(s.to_string()));
                        sent = true;
                    }
                }
            }
        }
        // Scroll to bottom only when actual content was sent to the terminal,
        // not on modifier-only keypresses (Ctrl, Cmd, Shift, Alt).
        // PageUp/PageDown (scrollback) 의 scroll_action 을 덮어쓰지 않도록 None 일 때만.
        if sent
            && !is_scrollback_key
            && state.scroll_offset > 0
            && matches!(scroll_action, KeyboardScrollAction::None)
        {
            scroll_action = KeyboardScrollAction::ScrollToBottom;
            dirty = true;
        }

        KeyboardSendOutcome {
            payloads,
            scroll_action,
            dirty,
            sent,
        }
    }

    pub(super) fn handle_ime(
        &mut self,
        engine: &EngineRead<'_>,
        ime_event: winit::event::Ime,
        egui_consumed: bool,
    ) {
        super::ime::handle_event(self, engine, ime_event, egui_consumed);
    }
}

/// 앱별 Shift+Enter 규칙. 이름은 로컬 폴링 값이고 mirror면 서버가 보낸 원격 전경 이름이다.
/// 규칙은 인코딩하는 이 클라이언트의 설정으로 판단한다.
fn shift_enter_newline_for(
    engine: &crate::runtime::engine_read::EngineRead<'_>,
    surface_id: Option<u32>,
) -> bool {
    engine
        .settings
        .terminal_input
        .shift_enter_newline(surface_id.and_then(|sid| engine.foreground_name(sid)))
}

/// egui-mesh surface 로 `Text` wire 이벤트를 forward 할지 판정(egui-winit 미러 +
/// IME 억제). 억제 조건: 빈 문자열 / 제어·사설영역 문자(Delete 의 `\u{f728}` 등) /
/// command modifier 동반(Ctrl+key 는 문자 삽입 아님) / IME 조합 중 non-ASCII(조합 결과는
/// IME `Commit` 으로 도착하므로 중복 방지 — ASCII 숫자·기호는 조합을 안 거쳐 통과).
fn should_forward_text(text: &str, is_cmd: bool, ime_active: bool) -> bool {
    if text.is_empty() || is_cmd {
        return false;
    }
    // IME 조합 중 non-ASCII 는 Commit 으로 도착하므로 여기선 억제.
    if ime_active && !text.is_ascii() {
        return false;
    }
    text.chars().all(is_printable_char)
}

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

/// egui-winit `is_printable_char` 미러 — ASCII 제어문자와 유니코드 사설 사용 영역
/// (일부 플랫폼이 Delete/기능키를 이 영역 문자로 보냄)을 비인쇄로 걸러낸다.
fn is_printable_char(chr: char) -> bool {
    let is_in_private_use_area = ('\u{e000}'..='\u{f8ff}').contains(&chr)
        || ('\u{f0000}'..='\u{ffffd}').contains(&chr)
        || ('\u{100000}'..='\u{10fffd}').contains(&chr);
    !is_in_private_use_area && !chr.is_ascii_control()
}

/// ConPTY's win32-input sequence: VK;scan;Unicode;down;control-state;repeat.
/// CSI-u is swallowed by ConPTY, whereas this encoding preserves modified
/// Enter and Ctrl+J for native ReadConsoleInput consumers. Emit a balanced pair
/// because the terminal forwarding path only receives pressed winit events.
/// The target PTY decides this, not the build OS: a mirror forwards to its server.
fn win32_key_press(virtual_key: u8, character: u8, modifiers: ModifiersState) -> Vec<u8> {
    // Win32 KEY_EVENT_RECORD flags: LEFT_ALT_PRESSED, LEFT_CTRL_PRESSED,
    // SHIFT_PRESSED. Winit's aggregate modifiers do not retain left/right.
    let control_state = (u8::from(modifiers.alt_key()) * 2)
        | (u8::from(modifiers.control_key()) * 8)
        | (u8::from(modifiers.shift_key()) * 16);
    format!(
        "\x1b[{virtual_key};0;{character};1;{control_state};1_\x1b[{virtual_key};0;{character};0;{control_state};1_"
    )
    .into_bytes()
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

    // 배경 단축키 차단 순서는 fullscreen_stage_input_gate 검사도 확인한다.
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

    fn read_state(option_as_meta: bool) -> KeyboardReadState {
        KeyboardReadState {
            shift_enter_newline: false,
            app_cursor: false,
            is_alt_screen: false,
            scroll_offset: 0,
            rows: 24,
            option_as_meta,
            win32_console: false,
        }
    }

    /// payload 들을 평탄화해 바이트 열로 모은다(Bytes/Text 모두 UTF-8 바이트로).
    fn collect_bytes(payloads: &[SendPayload]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in payloads {
            match p {
                SendPayload::Bytes(b) | SendPayload::Bound { bytes: b, .. } => {
                    out.extend_from_slice(b)
                }
                SendPayload::Text(s) => out.extend_from_slice(s.as_bytes()),
            }
        }
        out
    }

    #[test]
    fn newline_rule_only_changes_unmodified_shift_enter() {
        for (key, modifiers, expected) in [
            (Key::Named(NamedKey::Enter), ModifiersState::SHIFT, b'\n'),
            (Key::Named(NamedKey::Enter), ModifiersState::empty(), b'\r'),
            (Key::Character("c".into()), ModifiersState::CONTROL, 3),
        ] {
            let mut state = read_state(false);
            state.shift_enter_newline = true;
            let out = MainView::decide_key_to_terminal(state, &key, &None, modifiers);
            assert_eq!(collect_bytes(&out.payloads), [expected]);
        }
        let mut state = read_state(false);
        state.shift_enter_newline = true;
        let modifiers = ModifiersState::SHIFT | ModifiersState::CONTROL;
        let out =
            MainView::decide_key_to_terminal(state, &Key::Named(NamedKey::Enter), &None, modifiers);
        assert_ne!(collect_bytes(&out.payloads), b"\n");
    }

    #[test]
    fn newline_keys_preserve_enter_and_other_control_characters() {
        let cases = [
            (Key::Named(NamedKey::Enter), ModifiersState::empty(), b'\r'),
            (Key::Character("m".into()), ModifiersState::CONTROL, b'\r'),
            (Key::Character("i".into()), ModifiersState::CONTROL, b'\t'),
            (Key::Character("c".into()), ModifiersState::CONTROL, 3),
        ];
        for (key, modifiers, expected) in cases {
            let out = MainView::decide_key_to_terminal(read_state(false), &key, &None, modifiers);
            assert_eq!(collect_bytes(&out.payloads), [expected]);
            assert!(out.sent);
        }
    }

    #[test]
    fn newline_keys_follow_the_target_console_encoding() {
        // The target PTY decides, not the build OS: a Windows client attached to a
        // Linux server must send VT bytes, and the reverse must send win32-input.
        let cases = [
            (Key::Named(NamedKey::Enter), ModifiersState::SHIFT),
            (Key::Character("j".into()), ModifiersState::CONTROL),
        ];
        let win32: [&[u8]; 2] = [
            b"\x1b[13;0;13;1;16;1_\x1b[13;0;13;0;16;1_",
            b"\x1b[74;0;10;1;8;1_\x1b[74;0;10;0;8;1_",
        ];
        let vt: [&[u8]; 2] = [b"\x1b[13;2u", b"\n"];
        for (win32_console, expected) in [(true, win32), (false, vt)] {
            for ((key, modifiers), expected) in cases.clone().into_iter().zip(expected) {
                let mut state = read_state(false);
                state.scroll_offset = 12;
                state.win32_console = win32_console;
                let out = MainView::decide_key_to_terminal(
                    state,
                    &key,
                    &Some("ignored".into()),
                    modifiers,
                );
                assert_eq!(
                    collect_bytes(&out.payloads),
                    expected,
                    "win32={win32_console}"
                );
                assert_eq!(out.payloads.len(), 1);
                assert!(out.sent);
            }
        }
    }

    #[test]
    fn newline_rule_wins_over_the_console_encoding() {
        let mut state = read_state(false);
        state.win32_console = true;
        state.shift_enter_newline = true;
        let out = MainView::decide_key_to_terminal(
            state,
            &Key::Named(NamedKey::Enter),
            &None,
            ModifiersState::SHIFT,
        );
        assert_eq!(collect_bytes(&out.payloads), b"\n");
    }

    // Independent xterm PC-style cursor-key table: modifier parameter 2..8.
    // https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h2-PC-Style-Function-Keys
    #[test]
    fn arrow_modifiers_follow_xterm_in_both_cursor_modes() {
        let cases = [
            (ModifiersState::SHIFT, "2"),
            (ModifiersState::ALT, "3"),
            (ModifiersState::SHIFT | ModifiersState::ALT, "4"),
            (ModifiersState::CONTROL, "5"),
            (ModifiersState::SHIFT | ModifiersState::CONTROL, "6"),
            (ModifiersState::ALT | ModifiersState::CONTROL, "7"),
            (
                ModifiersState::SHIFT | ModifiersState::ALT | ModifiersState::CONTROL,
                "8",
            ),
        ];
        for (key, suffix) in [
            (NamedKey::ArrowUp, "A"),
            (NamedKey::ArrowDown, "B"),
            (NamedKey::ArrowRight, "C"),
            (NamedKey::ArrowLeft, "D"),
        ] {
            for app_cursor in [false, true] {
                for option_as_meta in [false, true] {
                    for is_alt_screen in [false, true] {
                        for (mods, parameter) in cases {
                            let mut state = read_state(option_as_meta);
                            state.app_cursor = app_cursor;
                            state.is_alt_screen = is_alt_screen;
                            let out = MainView::decide_key_to_terminal(
                                state,
                                &Key::Named(key),
                                &None,
                                mods,
                            );
                            assert_eq!(
                                collect_bytes(&out.payloads),
                                format!("\x1b[1;{parameter}{suffix}").as_bytes()
                            );
                            assert_eq!(out.payloads.len(), 1);
                            assert!(out.sent);
                            assert!(!out.dirty);
                            assert!(matches!(out.scroll_action, KeyboardScrollAction::None));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn arrows_without_terminal_modifiers_preserve_decckm() {
        for (key, normal, application) in [
            (NamedKey::ArrowUp, b"\x1b[A", b"\x1bOA"),
            (NamedKey::ArrowDown, b"\x1b[B", b"\x1bOB"),
            (NamedKey::ArrowRight, b"\x1b[C", b"\x1bOC"),
            (NamedKey::ArrowLeft, b"\x1b[D", b"\x1bOD"),
        ] {
            for app_cursor in [false, true] {
                for option_as_meta in [false, true] {
                    // Super (macOS Command) is not physical Option/Alt. Preserve its
                    // previous terminal behavior when no host shortcut consumes it.
                    for mods in [ModifiersState::empty(), ModifiersState::SUPER] {
                        let mut state = read_state(option_as_meta);
                        state.app_cursor = app_cursor;
                        let out =
                            MainView::decide_key_to_terminal(state, &Key::Named(key), &None, mods);
                        assert_eq!(
                            collect_bytes(&out.payloads),
                            if app_cursor { application } else { normal }
                        );
                        assert!(out.sent);
                    }
                }
            }
        }
    }

    #[test]
    fn modified_arrow_sends_once_and_returns_scrollback_to_bottom() {
        let mut state = read_state(false);
        state.scroll_offset = 12;
        let out = MainView::decide_key_to_terminal(
            state,
            &Key::Named(NamedKey::ArrowUp),
            &Some("ignored".into()),
            ModifiersState::ALT,
        );
        assert_eq!(collect_bytes(&out.payloads), b"\x1b[1;3A");
        assert_eq!(out.payloads.len(), 1);
        assert!(out.sent && out.dirty);
        assert!(matches!(
            out.scroll_action,
            KeyboardScrollAction::ScrollToBottom
        ));
    }

    // option_as_meta = true, Option(Alt)+'a' → ESC + base 'a' (합성문자 'å' 아님).
    #[test]
    fn option_as_meta_prefixes_esc() {
        let key = Key::Character("a".into());
        let text: Option<winit::keyboard::SmolStr> = Some("å".into());
        let out =
            MainView::decide_key_to_terminal(read_state(true), &key, &text, ModifiersState::ALT);
        assert_eq!(collect_bytes(&out.payloads), vec![0x1b, b'a']);
        assert!(out.sent);
    }

    // option_as_meta = false 이면 기존 동작(합성문자 'å' text 전송) 유지.
    #[test]
    fn option_as_meta_off_keeps_compose() {
        let key = Key::Character("a".into());
        let text: Option<winit::keyboard::SmolStr> = Some("å".into());
        let out =
            MainView::decide_key_to_terminal(read_state(false), &key, &text, ModifiersState::ALT);
        assert_eq!(collect_bytes(&out.payloads), "å".as_bytes());
        assert!(out.sent);
    }

    // option_as_meta = true 라도 Ctrl 이 함께 눌리면 Meta 분기로 빠지지 않는다
    // (Ctrl+letter control char 우선).
    #[test]
    fn option_as_meta_with_ctrl_is_control_char() {
        let key = Key::Character("a".into());
        let text: Option<winit::keyboard::SmolStr> = None;
        let out = MainView::decide_key_to_terminal(
            read_state(true),
            &key,
            &text,
            ModifiersState::ALT | ModifiersState::CONTROL,
        );
        // Ctrl 분기는 alt 가 눌리면 배제(`control_key() && !alt_key()`)되고, Meta
        // 분기는 control 이 눌리면 배제(`!control_key()`)되므로 둘 다 안 타고,
        // text 가 None 이라 아무것도 전송되지 않는다.
        assert!(out.payloads.is_empty());
        assert!(!out.sent);
    }

    // egui-mesh Text forward 게이트 — 일반 문자는 통과.
    #[test]
    fn forward_text_passes_plain_char() {
        assert!(should_forward_text("a", false, false));
        assert!(should_forward_text("가", false, false));
    }

    // command modifier(Ctrl/Cmd) 동반 문자는 억제(단축키·제어 삽입 방지).
    #[test]
    fn forward_text_suppresses_command_modifier() {
        assert!(!should_forward_text("a", true, false));
    }

    // 제어문자·사설영역 문자(예: macOS Delete `\u{f728}`)는 억제.
    #[test]
    fn forward_text_suppresses_control_and_private_use() {
        assert!(!should_forward_text("\u{7f}", false, false)); // DEL
        assert!(!should_forward_text("\u{f728}", false, false)); // macOS delete glyph
        assert!(!should_forward_text("", false, false)); // 빈 문자열
    }

    // IME 조합 중: non-ASCII 는 억제(조합 결과는 Commit 으로 도착), ASCII 는 통과.
    #[test]
    fn forward_text_ime_suppresses_non_ascii_only() {
        assert!(!should_forward_text("한", false, true));
        assert!(should_forward_text("1", false, true));
        assert!(should_forward_text(",", false, true));
        // IME 비활성이면 non-ASCII 도 통과(합성 문자 직접 입력).
        assert!(should_forward_text("한", false, false));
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
fn egui_key_phase(
    event: &winit::event::KeyEvent,
) -> Option<(egui::Key, crate::state::held_keys::KeyPhase)> {
    crate::adapters::ui::input::key_class::egui_key(&event.logical_key, event.physical_key).map(
        |k| {
            (
                k,
                crate::state::held_keys::KeyPhase::of(
                    event.state == ElementState::Pressed,
                    event.repeat,
                ),
            )
        },
    )
}
