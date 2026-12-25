//! native webview가 전달한 키·포커스를 처리한다. winit 키 처리 전체를 재현하지는 않는다.
//! 입력 당시 고른 후보를 수신 페이지에서 engine 방향으로 시도하고 첫 처리에서 멈춘다.

use crate::app::App;
use crate::app::window_access::engines_mut;
use crate::view::ui::View;

use crate::adapters::ui::input::key_level::KeyLevel;
use crate::host_api::webview::keys::ReceivedBinding;
use crate::state::focusing::command_target::CommandTarget;

impl App {
    /// 보이는 페이지나 수신 중인 native 작업이 활성·비최소화 창에 있으면 Linux 폴링을 예약한다.
    /// macOS·Windows는 편집 판정을 기다리는 동안만 폴링한다.
    pub(crate) fn pump_webview_key_events(&mut self) -> bool {
        let mut any_webview = false;
        let mut needs_poll = false;
        for w in self.view.views.values_mut() {
            let Some(main) = w.as_main_mut() else {
                continue;
            };
            if main.webviews.is_empty() {
                // 키 상태를 물을 WebView 도 폴링도 없어 열린 누름이 끝나지 않는다.
                #[cfg(target_os = "linux")]
                main.webview_key_bridge.webviews_gone();
                continue;
            }
            any_webview = true;
            let poll = webview_poll_needed(
                main.webview_any_visible || main.webviews.values().any(received_work_pending),
                main.base.winit.is_minimized() == Some(true),
                main.base.state.focused,
                || main.webviews.values().any(|wv| wv.holds_keyboard_focus()),
            );
            #[cfg(target_os = "linux")]
            let poll = {
                let pass =
                    stray_poll_pass(&mut main.webview_polling, poll, &main.webview_key_bridge);
                if pass.redraw {
                    main.base.mark_dirty();
                }
                pass.timer
            };
            needs_poll |= cfg!(target_os = "linux") && poll;
        }
        #[cfg(target_os = "linux")]
        let any_webview = any_webview || crate::webview::entry_response::callbacks_pending();
        if !any_webview {
            return false;
        }

        #[cfg(target_os = "linux")]
        self.pump_gtk_events();

        // 누름 알림·전달 키를 창마다 도착 순서대로 소비한다. 단축키는 그 앞 누름이 옮긴 포커스로 판정된다.
        self.consume_webview_focus_requests();
        #[cfg(target_os = "linux")]
        self.settle_held_webview_gives();
        #[cfg(any(windows, target_os = "macos"))]
        {
            needs_poll |= self
                .view
                .views
                .values()
                .filter_map(|view| view.as_main())
                .any(|main| main.webview_key_bridge.front_edit().is_some());
        }
        needs_poll
    }

    /// Linux: 창마다 미룬 OS 키 포커스 주기의 미룸이 끝났는지 보고(`key_give::held_give_settled`), 끝났으면 그 창을
    /// 다시 그려 다음 동기화가 판정하게 한다. GTK 사건 처리 뒤라 페이지 창이 받은 뗌도 반영돼 있다.
    #[cfg(target_os = "linux")]
    fn settle_held_webview_gives(&mut self) {
        for w in self.view.views.values_mut() {
            // WebView 가 없는 창은 키 상태를 물을 곳이 없다. 새 WebView 의 동기화가 판정 때 확인한다.
            let Some(main) = w.as_main_mut().filter(|main| !main.webviews.is_empty()) else {
                continue;
            };
            let webviews = &main.webviews;
            if crate::app::webview::webview_sync::key_give::held_give_settled(
                &main.webview_key_bridge,
                || webviews.values().next().and_then(|wv| wv.key_map()),
            ) {
                main.base.mark_dirty();
            }
        }
    }

    /// GTK 대기 이벤트를 하나씩 처리하고, 이벤트마다 native 포커스 알림을 소비한다(`consume_webview_focus_requests`).
    /// 한 번의 처리에 [WebView B 누름, B 편집 키]가 함께 들어도 누름 알림이 키 쥘 곳을 게시한 뒤 키 신호가 판정한다.
    /// 키·포커스를 전달하는 호스트 루프 두 자리(`pump_webview_key_events`, `poll_tray_menu_events`)가 이 함수를
    /// 부른다. halt 펌프(`halted_webview_paint_deadline`)는 입력을 전달하지 않으므로 소비하지 않는 펌프를 쓴다.
    ///
    /// 펌프 앞에서 창마다 표본을 기다리는 엇나간 키 누름에 X 서버의 키 상태를 표시하고
    /// ([`begin_gtk_pump_with_samples`]), 펌프 한 번의 시작과 끝을 창마다 누름 장부에 알린다
    /// (`WebViewKeyBridge::begin_gtk_pump`). 서버 키 상태가 뗀 것으로 본 누름은 그 뒤 시작한 펌프가 끝날 때까지 열린
    /// 것으로 센다(창 누름은 OS 키 포커스 주기를 미룬다). 그 누름이 있으면 펌프 앞에서 GDK 연결을 서버와 맞춰
    /// (`sync_gdk_with_server`) 서버가 이미 처리한 그 키의 뗌을 이 펌프가 받게 한다.
    #[cfg(target_os = "linux")]
    pub(crate) fn pump_gtk_events(&mut self) {
        let mains = self.view.views.values().filter_map(|w| w.as_main());
        begin_gtk_pump_with_samples(
            mains.map(|main| {
                let webviews = &main.webviews;
                let key_map = move || webviews.values().next().and_then(|wv| wv.key_map());
                (&*main.webview_key_bridge, key_map)
            }),
            crate::webview::sync_gdk_with_server,
        );
        crate::system_tray::pump_gtk_events_each(|| self.consume_webview_focus_requests());
        for main in self.view.views.values().filter_map(|w| w.as_main()) {
            main.webview_key_bridge.end_gtk_pump();
        }
    }

    /// WebView 가 있는 창마다 키 쥘 곳을 다리에 게시한다(`key_release::publish_key_holder`). 창 이벤트(winit 키·누름)
    /// 처리와 루프 끝의 intent·생명주기 적용이 팝업 열기·탭 전환·선택 이동으로 키 쥘 곳을 바꾼 뒤, native 콜백이 다음
    /// 편집 키를 판정하기 전에 부른다. `only` 가 있으면 그 창만 게시한다.
    pub(crate) fn publish_webview_key_holders(&mut self, only: Option<winit::window::WindowId>) {
        let ids: Vec<winit::window::WindowId> = (self.view.views.iter())
            .filter(|(id, w)| {
                only.is_none_or(|o| o == **id)
                    && w.as_main().is_some_and(|main| !main.webviews.is_empty())
            })
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            NativeInputConsumer::publish_key_holder(self, id);
        }
    }

    /// Linux X11: 창 키 경로에 처음 도착한 키 사건을 그 창의 WebView 누름 장부에 귀속한다([`window_key_arrival`]).
    /// 버린 누름의 사건이면 참이고 호출자가 그 사건을 소비한다. 그 사건으로 미룬 OS 키 포커스 주기를 판정할 수 있게
    /// 되면 그 창을 다시 그린다. 보류했다가 다시 부르는 사건(재생)은 처음 도착 때 귀속했으므로 다시 귀속하지 않는다.
    #[cfg(target_os = "linux")]
    pub(crate) fn window_key_arrived(
        &mut self,
        id: winit::window::WindowId,
        event: &winit::event::WindowEvent,
    ) -> bool {
        let winit::event::WindowEvent::KeyboardInput {
            event,
            is_synthetic,
            ..
        } = event
        else {
            return false;
        };
        use winit::platform::x11::KeyEventExtX11;
        let replaying = self.publication_inputs.replaying;
        let Some(main) = self.view.views.get_mut(&id).and_then(|w| w.as_main_mut()) else {
            return false;
        };
        let Some(arrival) = window_key_arrival(
            &main.webview_key_bridge,
            replaying,
            *is_synthetic,
            event.state == winit::event::ElementState::Pressed,
            event.x11_origin(),
        ) else {
            return false;
        };
        if arrival.hold_ended {
            main.base.mark_dirty();
        }
        arrival.swallowed
    }

    /// 창마다 native 입력(누름 알림·전달 키)을 도착 순서대로 소비한다(`consume_native_inputs`). 누름으로 포커스가
    /// 바뀐 창은 다시 그린다.
    pub(crate) fn consume_webview_focus_requests(&mut self) {
        let ids: Vec<winit::window::WindowId> = self
            .view
            .views
            .iter()
            .filter(|(_, w)| w.as_main().is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            let Some(main) = self.view.views.get(&id).and_then(|w| w.as_main()) else {
                continue;
            };
            if main.webview_key_bridge.has_focus_requests() {
                consume_native_inputs(self, id);
            }
            // 남은 누름 때문에 미룬 W2 회수는 대기열이 비면 다음 동기화로 다시 판정한다. 소비가 없었어도 본다: 그 view 를
            // 지운 retire 나 동기화의 선두 알림 소비가 대기열을 비웠을 수 있다.
            if let Some(main) = self.view.views.get_mut(&id).and_then(|w| w.as_main_mut())
                && crate::app::webview::webview_sync::key_release::key_focus_retry_due(
                    &mut main.state,
                    &main.webview_key_bridge,
                )
            {
                main.mark_dirty();
            }
        }
    }

    /// 처리 결과를 창의 누름 장부(`WebViewKeyBridge::forward_settled`, WebView 가 이미 사라졌어도)와 키를 가져간
    /// WebView에 알린다. Tasty가 처리하지 못한 키는 그 WebView에 다시 넣어 엔진·페이지로 보낸다. 입력 게이트로 막은
    /// 키는 다시 넣지 않는다.
    fn finish_forwarded_webview_key(
        &mut self,
        id: winit::window::WindowId,
        surface_id: u32,
        key_id: u64,
        outcome: ForwardedKeyOutcome,
    ) {
        let Some(main) = self.view.views.get(&id).and_then(|w| w.as_main()) else {
            return;
        };
        main.webview_key_bridge
            .forward_settled(key_id, outcome.resends_to_page());
        if let Some(webview) = main.webviews.get(&surface_id) {
            webview.finish_forwarded_key(key_id, outcome.resends_to_page());
            #[cfg(target_os = "macos")]
            if matches!(outcome, ForwardedKeyOutcome::Gated) {
                main.webview_key_bridge.input_order.discard(key_id);
            } else if main.webview_key_bridge.input_order.settled(key_id) {
                main.base.winit.request_redraw();
            }
        }
    }

    /// 사본 상한으로 버린 키를 처리 없이 끝낸다. 창의 누름 장부(`WebViewKeyBridge::forward_discarded`)와 키를 가져간
    /// WebView 의 사본을 지운다. 다시 넣지도, 붙잡은 key-up 을 넘기지도 않는다.
    fn discard_forwarded_webview_key(
        &mut self,
        id: winit::window::WindowId,
        surface_id: u32,
        key_id: u64,
    ) {
        let Some(main) = self.view.views.get(&id).and_then(|w| w.as_main()) else {
            return;
        };
        main.webview_key_bridge.forward_discarded(key_id);
        if let Some(webview) = main.webviews.get(&surface_id) {
            webview.discard_forwarded_key(key_id);
        }
    }

    /// 키 도착만으로 모델 포커스를 옮기지 않는다. X11의 자식 창 입력이
    /// 호스트에 없는 focus-follows-mouse 동작을 만들지 않도록 클릭 요청과 구분한다.
    fn dispatch_forwarded_webview_key(
        &mut self,
        id: winit::window::WindowId,
        ev: crate::webview::WebViewKeyEvent,
    ) -> ForwardedKeyOutcome {
        // winit 경로의 modal_blocks_input·입력 게이트와 같이, modal 창이나 overlay·전체화면 무대가
        // 열린 동안에는 plugin·새로고침·host 단축키 어느 것도 처리하지 않는다.
        let modal_active = self.view.is_modal_active();
        let Some((main, engine)) = engines_mut!(self).window_pair(id) else {
            return ForwardedKeyOutcome::Gated;
        };
        if main.state.loading_surface(engine.core, ev.surface_id) {
            return ForwardedKeyOutcome::Gated;
        }
        if !crate::app::webview::webview_sync::webview_binding_current(
            &main.webviews,
            &main.webview_runtime,
            &engine.as_ref(),
            ev.surface_id,
        ) {
            return ForwardedKeyOutcome::Gated;
        }
        let Some(target) =
            forwarded_key_target(&mut main.state, &engine, modal_active, ev.surface_id)
        else {
            return ForwardedKeyOutcome::Gated;
        };
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(probe) = &ev.commands.edit {
            use crate::webview::edit_probe::Decision;
            let Some(view) = main
                .webviews
                .get(&ev.surface_id)
                .filter(|view| view.holds_keyboard_focus())
            else {
                return ForwardedKeyOutcome::Gated;
            };
            return match probe.decision() {
                Some(Decision::Pass) => ForwardedKeyOutcome::NotHandled,
                Some(Decision::Run) => {
                    ForwardedKeyOutcome::from_handled(view.execute_edit(probe.action))
                }
                _ => ForwardedKeyOutcome::Gated,
            };
        }
        main.sync_window_drawn();
        let mut handled = false;
        for candidate in ev.commands.ordered() {
            match candidate {
                ReceivedBinding::Plugin(scope, command) => {
                    if crate::app::plugins::plugin_glue::shortcut::run_forwarded_plugin_binding(
                        &mut main.state,
                        &engine,
                        self.plugin_manager.as_mut(),
                        scope,
                        command,
                        target,
                    ) {
                        return ForwardedKeyOutcome::Handled;
                    }
                }
                ReceivedBinding::Host(level) => {
                    if level == KeyLevel::Surface {
                        if let Some(outcome) =
                            native_refresh_outcome(&mut main.state, &engine.read(), &ev)
                        {
                            if outcome == ForwardedKeyOutcome::Handled {
                                handled = true;
                                break;
                            }
                            continue;
                        } else if let Some(ran) = main.run_received_surface_key(&engine.read(), &ev)
                        {
                            if ran {
                                handled = true;
                                break;
                            }
                            continue;
                        }
                    }
                    if main.handle_received_shortcut(&engine.read(), &ev, &target, level) {
                        handled = true;
                        break;
                    }
                }
            }
        }
        if handled {
            main.after_shortcut_consumed(&engine.read());
        }
        // 호스트 단축키가 마지막 workspace를 닫았을 수 있어 다음 redraw 전에 닫기 요청을 처리한다.
        self.close_self_requesting_windows();
        ForwardedKeyOutcome::from_handled(handled)
    }
}

/// native WebView 가 넘긴 키 묶음을 키 하나씩 처리하는 쪽. 제품은 `App` 이고, 소비 순서 시험은 대역을 쓴다.
pub(crate) trait ForwardedKeyConsumer {
    /// 키 하나를 plugin·새로고침·host 단축키로 처리한다.
    fn dispatch(
        &mut self,
        id: winit::window::WindowId,
        ev: crate::webview::WebViewKeyEvent,
    ) -> ForwardedKeyOutcome;
    /// 키 하나를 처리한 직후, 그 창 대기열에 포커스를 주는 팝업 열기가 있으면 다음 키 판정 전에 적용한다.
    fn apply_focus_opens(&mut self, id: winit::window::WindowId);
    /// 처리 결과를 키를 가져간 WebView 에 알린다.
    fn finish(
        &mut self,
        id: winit::window::WindowId,
        surface_id: u32,
        key_id: u64,
        outcome: ForwardedKeyOutcome,
    );
    /// 그 키를 처리하지 않고 끝낼지(창의 누름 장부, `WebViewKeyBridge::forward_blocked`). 대역은 막지 않는다.
    fn forward_blocked(&mut self, _id: winit::window::WindowId, _key_id: u64) -> bool {
        false
    }
    /// 막힌 키를 처리 없이 끝낸다: 장부의 참조와 키를 가져간 WebView 의 사본을 지우고 아무것도 내지 않는다.
    fn discard(&mut self, _id: winit::window::WindowId, _surface_id: u32, _key_id: u64) {}
}

impl ForwardedKeyConsumer for App {
    fn dispatch(
        &mut self,
        id: winit::window::WindowId,
        ev: crate::webview::WebViewKeyEvent,
    ) -> ForwardedKeyOutcome {
        self.dispatch_forwarded_webview_key(id, ev)
    }

    fn apply_focus_opens(&mut self, id: winit::window::WindowId) {
        self.apply_user_focus_opens(id);
    }

    fn finish(
        &mut self,
        id: winit::window::WindowId,
        surface_id: u32,
        key_id: u64,
        outcome: ForwardedKeyOutcome,
    ) {
        self.finish_forwarded_webview_key(id, surface_id, key_id, outcome);
    }

    fn forward_blocked(&mut self, id: winit::window::WindowId, key_id: u64) -> bool {
        self.view
            .views
            .get(&id)
            .and_then(|w| w.as_main())
            .is_some_and(|main| main.webview_key_bridge.forward_blocked(key_id))
    }

    fn discard(&mut self, id: winit::window::WindowId, surface_id: u32, key_id: u64) {
        self.discard_forwarded_webview_key(id, surface_id, key_id);
    }
}

/// 한 창 대기열 앞의 native 누름 알림을 도착 순서대로 소비한다(`WebViewKeyBridge::take_leading_presses`). 첫 전달 키
/// 뒤의 입력은 host 단축키 처리가 있는 소비(`consume_native_inputs`)에 남긴다. 알림마다 누름 전이와 게시
/// (`press_and_publish`)를 적용한다. WebView binding 이 지금 surface 와 맞지 않는 알림(`bound` 가 거짓,
/// `webview_sync::webview_binding_current`)은 건너뛴다. 포커스가 바뀌었으면 참이다.
pub(crate) fn consume_native_focus_requests(
    state: &mut crate::state::MainViewState,
    core: &crate::core::CoreState,
    bridge: &crate::webview::WebViewKeyBridge,
    bound: &dyn Fn(u32) -> bool,
) -> bool {
    let mut changed = false;
    for (surface_id, kind) in bridge.take_leading_presses() {
        if bound(surface_id) {
            changed |= press_and_publish(state, core, bridge, surface_id, kind, bound);
        }
    }
    changed
}

/// 누름 알림 한 건의 전이(`apply_native_press`)를 적용하고 그 전이 뒤의 키 쥘 곳(`key_release::webview_key_holder`)을
/// 다리에 게시한다. 그래서 누른 직후의 편집 키는 다음 프레임 게시를 기다리지 않고 누른 페이지에서 처리되고, 연속
/// 알림도 알림마다 같은 전이를 받는다. `bound` 는 게시하는 결과표가 따를 binding 판정이다. 선택이 바뀌었으면 참이다.
pub(crate) fn press_and_publish(
    state: &mut crate::state::MainViewState,
    core: &crate::core::CoreState,
    bridge: &crate::webview::WebViewKeyBridge,
    surface_id: u32,
    kind: crate::webview::PressKind,
    bound: &dyn Fn(u32) -> bool,
) -> bool {
    let changed = apply_native_press(state, core, surface_id, kind);
    crate::app::webview::webview_sync::key_release::publish_key_holder(state, core, bridge, bound);
    changed
}

/// 창 입구 키 사건 한 건을 누름 장부에 귀속한 결과.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowKeyArrival {
    /// 버린 누름의 사건이라 창 키 경로에 보내지 않는다.
    pub swallowed: bool,
    /// 미룬 OS 키 포커스 주기를 이제 판정할 수 있다(`WebViewKeyBridge::hold_ended`).
    pub hold_ended: bool,
}

/// Linux X11: 창 입구에 처음 도착한 키 사건(누름이면 `pressed`, X 출처 `origin`)을 그 창의 누름 장부에 귀속한다
/// (`WebViewKeyBridge::window_key`, 출처 해석은 [`window_key_origin`]). 보류했다가 다시 부르는 사건(`replaying`)은
/// 처음 도착 때 귀속했으므로, 포커스 합성과 X 출처 없는 사건은 장부 밖이라 None 이다. keycode 는 포크가 알린 X
/// keycode 라 winit 물리 키로 되돌리지 못하는 키도 귀속한다.
#[cfg(target_os = "linux")]
pub(crate) fn window_key_arrival(
    bridge: &crate::webview::WebViewKeyBridge,
    replaying: bool,
    is_synthetic: bool,
    pressed: bool,
    origin: Option<winit::platform::x11::X11KeyOrigin>,
) -> Option<WindowKeyArrival> {
    if replaying {
        return None;
    }
    let (keycode, origin) = window_key_origin(is_synthetic, origin)?;
    let (effect, hold_ended) = bridge.window_key(keycode, pressed, origin);
    Some(WindowKeyArrival {
        swallowed: effect == crate::webview::press_book::WindowKey::Swallow,
        hold_ended,
    })
}

/// Linux X11 창 입구(winit 창) 키 사건의 X keycode 와 출처. 포크가 알린 X 사건 출처(`X11KeyOrigin`)를 위에서부터
/// 처음 맞는 것으로 해석한다.
///
/// 1. winit 이 포커스 변화로 합성한 사건(`is_synthetic`)과 X 출처가 없는 사건(X11 밖)은 장부 밖이다(None).
/// 2. 원격 XIM 서버가 돌려준 사건(`im_returned`)은 `send_event` 가 지워진다. `subwindow` 에 운반 표지(최상위 비트)가
///    있으면 그 번호의 운반이고(서버가 왕복에서 `subwindow` 를 그대로 돌려준다), 없으면 출처를 모른다.
/// 3. X 서버가 보낸 사건(`send_event` 거짓)은 실제 사건이다.
/// 4. 다른 클라이언트가 보낸 사건은 운반 표지가 있으면 그 번호의 운반, 없으면 외부 합성이다.
///
/// 표지는 출처 인증이 아니다. 위조 표지는 운반 표에 없는 번호로 끝나거나 그 번호의 운반 하나를 소비할 뿐이다.
#[cfg(target_os = "linux")]
pub(crate) fn window_key_origin(
    is_synthetic: bool,
    origin: Option<winit::platform::x11::X11KeyOrigin>,
) -> Option<(u16, crate::webview::press_book::WindowOrigin)> {
    use crate::webview::press_book::{WindowOrigin, carry_of_tag};
    let origin = origin.filter(|_| !is_synthetic)?;
    let keycode = u16::try_from(origin.keycode).ok()?;
    let carry = carry_of_tag(origin.subwindow);
    let resolved = if origin.im_returned {
        carry.map_or(WindowOrigin::Unknown, WindowOrigin::Carry)
    } else if !origin.send_event {
        WindowOrigin::Real
    } else {
        carry.map_or(WindowOrigin::Foreign, WindowOrigin::Carry)
    };
    Some((keycode, resolved))
}

/// 회차 끝 소비의 누름 한 건(`App::native_press`): 전이와 게시(`press_and_publish`)를 적용하고 그 창을 다시 그릴지
/// 돌려준다. 선택이 바뀌었으면 참이다. 선택을 바꾸지 않은 포커스 획득이라도 그 surface 가 게시 키 쥘 곳이 아니면서
/// OS 키 포커스를 쥐었으면(`holds`) 다음 동기화의 회수가 달라지므로 참이다(`key_give::late_focus_needs_sync`). 동기화의
/// 선두 소비는 같은 동기화가 이어서 회수하므로 이 판정이 필요 없다.
pub(crate) fn press_needs_sync(
    state: &mut crate::state::MainViewState,
    core: &crate::core::CoreState,
    bridge: &crate::webview::WebViewKeyBridge,
    surface_id: u32,
    kind: crate::webview::PressKind,
    bound: &dyn Fn(u32) -> bool,
    holds: impl FnOnce() -> bool,
) -> bool {
    if press_and_publish(state, core, bridge, surface_id, kind, bound) {
        return true;
    }
    #[cfg(any(windows, target_os = "macos", test))]
    if kind == crate::webview::PressKind::Focus {
        return crate::app::webview::webview_sync::key_give::late_focus_needs_sync(
            bridge.key_holder(),
            surface_id,
            holds,
        );
    }
    // Linux 에는 포커스 획득 알림이 없다.
    #[cfg(not(any(windows, target_os = "macos", test)))]
    let _ = holds;
    false
}

/// 한 창의 native 입력을 도착 순서대로 소비하는 쪽. 제품은 `App` 이고, 순서 시험은 대역을 쓴다.
pub(crate) trait NativeInputConsumer: ForwardedKeyConsumer {
    /// 그 창 대기열 소비를 시작한다(`WebViewKeyBridge::begin_consuming`). 이미 소비 중이면 false 다.
    fn begin_native_inputs(&mut self, id: winit::window::WindowId) -> bool;
    /// 그 창 대기열의 다음 입력을 꺼낸다. 남은 항목은 다리에 보이므로 처리하는 동안 들어온 입력은 그 뒤에 쌓인다.
    fn next_native_input(
        &mut self,
        id: winit::window::WindowId,
    ) -> Option<crate::webview::NativeInput>;
    /// 그 창 대기열 소비를 마친다.
    fn end_native_inputs(&mut self, id: winit::window::WindowId);
    /// host 가 처리한 키의 전이 뒤 키 쥘 곳을 다리에 게시한다(`key_release::publish_key_holder`).
    fn publish_key_holder(&mut self, id: winit::window::WindowId);
    /// 누름 알림 한 건의 전이와 게시(`press_and_publish`).
    fn native_press(
        &mut self,
        id: winit::window::WindowId,
        surface_id: u32,
        kind: crate::webview::PressKind,
    );
}

/// 한 창의 native 입력을 도착 순서대로 소비한다. 누름은 전이와 게시를, 전달 키는 그 자리에서 키마다 처리 → 포커스
/// 열기 적용(winit 키와 같은 조기 적용, 그 키가 포커스를 주는 팝업을 열었으면 다음 키는 그 팝업의 게이트로 판정한다)
/// → 결과 알림을 받는다. 사본 상한에 밀려 막힌 키는 처리하지 않고 버리고, 처리하는 동안 막힌 키는 결과 대신 버린다.
pub(crate) fn consume_native_inputs(
    consumer: &mut impl NativeInputConsumer,
    id: winit::window::WindowId,
) {
    use crate::webview::NativeInput;
    // 소비 안에서 돈 native 콜백이 다시 부른 소비는 아무것도 꺼내지 않는다. 그 사이 온 입력은 대기열 끝에 쌓이고 이
    // 루프가 도착 순서대로 이어서 처리한다.
    if !consumer.begin_native_inputs(id) {
        return;
    }
    while let Some(input) = consumer.next_native_input(id) {
        match input {
            NativeInput::Press { surface_id, kind } => consumer.native_press(id, surface_id, kind),
            NativeInput::Forwarded(ev) => {
                let (key_id, surface_id) = (ev.id, ev.surface_id);
                // 사본 상한으로 버린 키는 처리하지 않고 사본만 지운다(결과를 알리면 붙잡은 key-up 이 나간다).
                if consumer.forward_blocked(id, key_id) {
                    consumer.discard(id, surface_id, key_id);
                    continue;
                }
                let outcome = dispatch_and_apply(consumer, id, *ev);
                // 처리하는 동안 그 키의 사본이 밀려났으면 이미 실행한 효과는 두고 결과 대신 버림으로 끝낸다.
                if consumer.forward_blocked(id, key_id) {
                    consumer.discard(id, surface_id, key_id);
                } else {
                    consumer.finish(id, surface_id, key_id, outcome);
                }
            }
        }
    }
    consumer.end_native_inputs(id);
}

/// 키 하나를 처리하고, 그 키가 포커스를 주는 팝업을 열었으면 다음 입력 판정 전에 적용한다(winit 키와 같은 조기
/// 적용). 결과와 관계없이 적용을 부른다. 대기열에 그런 요청이 없으면 적용은 아무것도 하지 않는다.
fn dispatch_and_apply(
    consumer: &mut impl NativeInputConsumer,
    id: winit::window::WindowId,
    ev: crate::webview::WebViewKeyEvent,
) -> ForwardedKeyOutcome {
    let outcome = consumer.dispatch(id, ev);
    consumer.apply_focus_opens(id);
    consumer.publish_key_holder(id);
    outcome
}

impl NativeInputConsumer for App {
    fn begin_native_inputs(&mut self, id: winit::window::WindowId) -> bool {
        self.view
            .views
            .get(&id)
            .and_then(|w| w.as_main())
            .is_some_and(|main| main.webview_key_bridge.begin_consuming())
    }

    fn next_native_input(
        &mut self,
        id: winit::window::WindowId,
    ) -> Option<crate::webview::NativeInput> {
        self.view
            .views
            .get(&id)
            .and_then(|w| w.as_main())
            .and_then(|main| {
                #[cfg(any(windows, target_os = "macos"))]
                if let Some((sid, probe)) = main.webview_key_bridge.front_edit()
                    && let Some(view) = main.webviews.get(&sid)
                    && view.holds_keyboard_focus()
                    && probe.waiting(|request| view.probe_edit(request))
                {
                    return None;
                }
                main.webview_key_bridge.pop_input()
            })
    }

    fn end_native_inputs(&mut self, id: winit::window::WindowId) {
        if let Some(main) = self.view.views.get(&id).and_then(|w| w.as_main()) {
            main.webview_key_bridge.end_consuming();
        }
    }

    fn publish_key_holder(&mut self, id: winit::window::WindowId) {
        let Some((main, engine)) = engines_mut!(self).window_pair(id) else {
            return;
        };
        let (webviews, runtime) = (&main.webviews, &main.webview_runtime);
        let bound = |sid| {
            crate::app::webview::webview_sync::webview_binding_current(
                webviews,
                runtime,
                &engine.as_ref(),
                sid,
            )
        };
        crate::app::webview::webview_sync::key_release::publish_key_holder(
            &mut main.state,
            engine.core,
            &main.webview_key_bridge,
            &bound,
        );
    }

    fn native_press(
        &mut self,
        id: winit::window::WindowId,
        surface_id: u32,
        kind: crate::webview::PressKind,
    ) {
        let Some((main, engine)) = engines_mut!(self).window_pair(id) else {
            return;
        };
        // 앞 입력이 그 surface 의 WebView 를 교체했거나 지웠으면 그 누름은 옛 페이지의 것이다.
        if main.state.loading_surface(engine.core, surface_id) {
            return;
        }
        if !crate::app::webview::webview_sync::webview_binding_current(
            &main.webviews,
            &main.webview_runtime,
            &engine.as_ref(),
            surface_id,
        ) {
            return;
        }
        let (webviews, runtime) = (&main.webviews, &main.webview_runtime);
        let bound = |sid| {
            crate::app::webview::webview_sync::webview_binding_current(
                webviews,
                runtime,
                &engine.as_ref(),
                sid,
            )
        };
        let holds = || {
            webviews
                .get(&surface_id)
                .is_some_and(|wv| wv.holds_keyboard_focus())
        };
        let needs_sync = press_needs_sync(
            &mut main.state,
            engine.core,
            &main.webview_key_bridge,
            surface_id,
            kind,
            &bound,
            holds,
        );
        // 페이지가 이미 포커스를 가졌으면 누름만으로는 다시 그리지 않는다. 메뉴 요청은 그릴 때 꺼내므로 따로 그린다.
        if needs_sync || main.webview_key_bridge.has_menu() {
            main.mark_dirty();
        }
    }
}

/// native 누름 알림 한 건의 전이. 표시되지 않은 탭의 surface 면 아무것도 하지 않는다(`MainViewState::surface_displayed`).
/// 그 surface 의 회수 기록을 지운다(`note_native_webview_focus`). 실제 버튼 누름이면
/// 창 누름과 같은 본문 누름 전이(`MainViewState::press_surface_body`: 덮개가 있으면 덮개가 누름을 가지고, 없으면 팝업
/// 포커스와 주소 띠를 놓고 선택을 옮긴다)를 적용한다. 누름 없는 포커스 획득은 덮인 surface 면 아무것도 하지 않고(회수
/// 기록도 그대로다), 아니면 선택만 옮긴다(주소 띠·팝업 포커스를 놓지 않는다). 경로 밖 팝업은 뒤따르는 게시의
/// 정규화(`webview_key_holder`)가 정한다. 바뀌었으면 참이다.
fn apply_native_press(
    state: &mut crate::state::MainViewState,
    core: &crate::core::CoreState,
    surface_id: u32,
    kind: crate::webview::PressKind,
) -> bool {
    // 앞 입력이 탭·workspace 를 바꿔 그 surface 가 표시되지 않으면 그 알림은 어떤 전이도 하지 않는다(팝업 포커스·주소
    // 띠·회수 기록 그대로).
    if !state.surface_displayed(core, surface_id) {
        return false;
    }
    // 창을 덮은 노드 밑에서는 창 범위의 어느 것도 바뀌지 않는다(선택·draft·주소 띠·팝업 포커스·회수 기록).
    if state.window_blocks_pages() {
        return false;
    }
    // 덮인 surface 의 포커스 획득은 덮개를 넘지 않는다: 선택·회수 기록 어느 것도 바꾸기 전에 거른다. 누름은 덮개가
    // 가진다(`press_surface_body`).
    #[cfg(any(windows, target_os = "macos", test))]
    if kind == crate::webview::PressKind::Focus && state.surface_covered(core, surface_id) {
        return false;
    }
    crate::app::webview::webview_sync::key_release::note_native_webview_focus(state, surface_id);
    match kind {
        crate::webview::PressKind::Click => state.press_surface_body(core, surface_id),
        #[cfg(any(windows, target_os = "macos", test))]
        crate::webview::PressKind::Focus => state.focus_surface_by_id(core, surface_id),
    }
}

/// native WebView가 넘긴 키의 처리 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForwardedKeyOutcome {
    /// Tasty 단축키가 동작했다. 키를 넘기지 않는다.
    Handled,
    /// 단축키가 동작하지 않았다. 키를 엔진·페이지로 넘긴다.
    NotHandled,
    /// 입력 게이트가 막았거나 키를 받은 WebView·창이 없다. 넘기지 않는다.
    Gated,
}

impl ForwardedKeyOutcome {
    fn from_handled(handled: bool) -> Self {
        if handled {
            Self::Handled
        } else {
            Self::NotHandled
        }
    }

    /// 키를 가져간 WebView 에 다시 넣어 엔진·페이지로 보낼지. 처리하지 못한 키만 보낸다. 입력 게이트가 막은 키는
    /// 보내지 않는다.
    fn resends_to_page(self) -> bool {
        self == Self::NotHandled
    }
}

// A receiving page may be hidden by its host state while WebKit still owes native completions.
// Cached-only stores must not keep a hidden view polling.
fn received_work_pending(webview: &crate::webview::PlatformWebView) -> bool {
    webview.entry_response_source().is_some_and(|source| {
        source.is_current()
            && (webview.nav_state() == crate::webview::NavState::Loading
                || source.pending_resources())
    })
}

/// Linux GDK는 별도 X 연결로 이벤트를 받아 winit을 깨우지 못한다. 보이는 페이지 또는
/// native 완료 대기가 있고 창이 활성·비최소화일 때 폴링한다. native 자식이 포커스를
/// 가진 경우도 활성으로 본다. OS 포커스 조회는 앞 조건과 winit 값으로 결정한다.
fn webview_poll_needed(
    any_visible: bool,
    minimized: bool,
    winit_focused: bool,
    webview_holds: impl FnOnce() -> bool,
) -> bool {
    any_visible
        && !minimized
        && crate::view::main::redraw::host_window_has_os_focus(winit_focused, webview_holds)
}

/// 앞 패스에 폴링했는데 이번 패스에 폴링하지 않는지(일반 폴링 조건 `webview_poll_needed` 가 내려감: 창의 OS 활성이
/// 끝남, 최소화, 보이는 webview·native 작업이 없어짐).
#[cfg(target_os = "linux")]
fn webview_poll_ended(was_polling: bool, polls: bool) -> bool {
    was_polling && !polls
}

/// Linux 에서 한 창의 폴링 패스가 할 일.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
struct WebViewPollPass {
    /// 창을 다시 그린다.
    redraw: bool,
    /// 폴링 타이머를 이어 간다.
    timer: bool,
}

/// Linux 에서 한 창의 폴링 패스를 정한다. `polls` 는 이번 패스의 폴링 조건(`webview_poll_needed`), `wake` 는 OS 키
/// 포커스 주기를 미루는지(`WebViewKeyBridge::give_is_held`) 또는 엇나간 키 장부가 표본·펌프를 기다리는지
/// (`WebViewKeyBridge::stray_wakes`)다. X11 에서 자식 WebView 가 X focus 를 쥔 동안 부모
/// 창은 이미 focus 밖이라, 다른 앱으로 가도 winit 사건이 없다. 그래서 일반 폴링 조건이 내려가는 패스에서 창을 다시
/// 그린다. 이 다시 그리기는 다음 동기화가 창 소유 표본을 다시 관측하게 할 뿐이다: 그때 X focus 가 다른 창이면
/// `NotOwned`, 창이 여전히 OS 포커스를 쥐었으면 `Owned`, None·PointerRoot 면 `Unknown` 일 수 있다. 다른 OS 는 창 포커스
/// 사건이 온다. 미루거나 장부가 기다리는 동안은 펌프마다 미룸이 끝났는지(`held_give_settled`), 열린 누름이 표본으로
/// 끝났는지 보도록 타이머만 이어 가고, 폴링 조건의 끝은 그와 상관없이 본다. `was_polling` 에는 이번 폴링 조건을 남긴다.
#[cfg(target_os = "linux")]
fn webview_poll_pass(was_polling: &mut bool, polls: bool, wake: bool) -> WebViewPollPass {
    let redraw = webview_poll_ended(*was_polling, polls);
    *was_polling = polls;
    WebViewPollPass {
        redraw,
        timer: polls || wake,
    }
}

/// Linux 에서 한 창의 폴링 패스([`webview_poll_pass`])에 그 창 다리의 깨우기를 넣는다: OS 키 포커스 주기를
/// 미뤘거나(`WebViewKeyBridge::give_is_held`) 엇나간 키 장부가 표본·펌프를 기다린다(`WebViewKeyBridge::stray_wakes`).
#[cfg(target_os = "linux")]
fn stray_poll_pass(
    was_polling: &mut bool,
    polls: bool,
    bridge: &crate::webview::WebViewKeyBridge,
) -> WebViewPollPass {
    webview_poll_pass(
        was_polling,
        polls,
        bridge.give_is_held() || bridge.stray_wakes(),
    )
}

/// Linux GTK 펌프 앞: 창마다 표본을 기다리는 엇나간 키 누름에 X 서버의 키 상태(`key_map`, 그 창 WebView 의 조회)를
/// 한 번 표시하고(`WebViewKeyBridge::sample_before_pump`), 표시 뒤 펌프를 기다리는 누름이 있는 창이 하나라도 있으면
/// GDK 연결을 서버와 맞춘 뒤(`sync_gdk`) 펌프 시작을 창마다 알린다(`WebViewKeyBridge::begin_gtk_pump`). 창 누름이 없고
/// 버린 누름만 있는 창도 여기서 표본된다.
#[cfg(target_os = "linux")]
fn begin_gtk_pump_with_samples<'a, M>(
    windows: impl IntoIterator<Item = (&'a crate::webview::WebViewKeyBridge, M)>,
    sync_gdk: impl FnOnce(),
) where
    M: FnOnce() -> Option<crate::webview::KeyMap>,
{
    let mut bridges = Vec::new();
    for (bridge, key_map) in windows {
        bridge.sample_before_pump(key_map);
        bridges.push(bridge);
    }
    if bridges.iter().any(|bridge| bridge.awaits_gtk_pump()) {
        sync_gdk();
    }
    for bridge in bridges {
        bridge.begin_gtk_pump();
    }
}

/// 한 창에서 native WebView 가 넘긴 키를 처리해도 되는지. 포커스 노드를 정규화한 뒤 창 전체 차단(`modal_active`(modal
/// 창), 전체화면 무대, 설정 열기 요청)과 받은 surface(`key_nodes::received_key_blocked`)를 본다.
pub(in super::super) fn forwarded_key_target(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_access::EngineMut<'_>,
    modal_active: bool,
    received: u32,
) -> Option<CommandTarget> {
    state.normalize_focus(engine);
    // 창 전체 차단(modal·전체화면 무대·설정 열기 요청)을 먼저 보고, 그 뒤 받은 surface 를 본다.
    let blocked = state.has_settings_open_request()
        || crate::adapters::ui::input::key_nodes::received_key_blocked(
            state,
            &engine.read(),
            received,
        );
    if !forwarded_key_may_dispatch(modal_active, blocked, state.fullscreen_stage_active()) {
        return None;
    }
    state.command_target_for_surface(&engine.read(), received)
}

/// native WebView 가 넘긴 키를 plugin·새로고침·host 단축키로 처리해도 되는지. winit 경로가 막는
/// 상태(modal 창, keyboard overlay, 전체화면 무대)에서는 모두 처리하지 않는다.
fn forwarded_key_may_dispatch(modal_active: bool, overlay_open: bool, fullscreen: bool) -> bool {
    !modal_active && !overlay_open && !fullscreen
}

/// 새로고침 키를 키를 받은 페이지에 요청한다. 그 페이지를 대상으로 잡지 못하면 다른 surface로 보내지 않고
/// 처리하지 못한 키로 넘긴다.
fn native_refresh_outcome(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    ev: &crate::webview::WebViewKeyEvent,
) -> Option<ForwardedKeyOutcome> {
    if !ev.commands.actions.has("refresh") {
        return None;
    }
    let requested = crate::adapters::ui::input::shortcuts::request_surface_refresh(
        state,
        engine,
        ev.surface_id,
        crate::intent::RefreshTrigger::Shortcut,
    );
    tracing::debug!(
        target: "tasty::refresh",
        "native webview refresh key for surface {}: {}",
        ev.surface_id,
        if requested { "requested" } else { "not handled: the page cannot be targeted" }
    );
    Some(ForwardedKeyOutcome::from_handled(requested))
}

#[cfg(all(test, target_os = "linux"))]
#[path = "tests/webview_keys_state_tests.rs"]
mod state_tests;

#[cfg(test)]
mod tests {
    use super::webview_poll_needed;

    #[cfg(target_os = "linux")]
    const B: u32 = 1;
    #[cfg(target_os = "linux")]
    const L: u32 = 2;
    #[cfg(target_os = "linux")]
    const X: u16 = 53;

    /// 포크가 알린 X 사건 출처.
    #[cfg(target_os = "linux")]
    fn x11(
        keycode: u16,
        send_event: bool,
        subwindow: u32,
        im_returned: bool,
    ) -> winit::platform::x11::X11KeyOrigin {
        winit::platform::x11::X11KeyOrigin {
            keycode: u32::from(keycode),
            send_event,
            subwindow,
            im_returned,
        }
    }

    /// X 서버가 보낸 실제 사건.
    #[cfg(target_os = "linux")]
    fn real(keycode: u16) -> winit::platform::x11::X11KeyOrigin {
        x11(keycode, false, 0, false)
    }

    /// 창 입구에 처음 도착한 사건의 귀속에서 삼켰는지.
    #[cfg(target_os = "linux")]
    fn swallowed(
        bridge: &crate::webview::WebViewKeyBridge,
        pressed: bool,
        origin: winit::platform::x11::X11KeyOrigin,
    ) -> bool {
        super::window_key_arrival(bridge, false, false, pressed, Some(origin))
            .expect("장부 안 사건")
            .swallowed
    }

    /// 그 누름의 운반 하나를 보냈다고 적고 번호를 돌려준다.
    #[cfg(target_os = "linux")]
    fn carried(
        bridge: &crate::webview::WebViewKeyBridge,
        press: Option<crate::webview::press_book::PressId>,
    ) -> u32 {
        use crate::host_api::webview::keys::WebViewKeySink;
        let n = bridge.reserve_carry(press).expect("운반 번호");
        bridge.carry_sent(n, press, true);
        n
    }

    /// [부모 X focus, B 의 x 누름을 창으로 다시 보냄, x 를 누른 채 같은 창의 L 에 포커스, L 에 온 x 반복·뗌]: 부모가
    /// 포커스를 잃을 때 winit 이 낸 합성 뗌은 장부 밖이라 누름을 닫지 않아 L 에 온 반복·뗌은 창으로 간다. 대조: 실제
    /// 뗌이었으면 누름을 닫아 L 의 같은 키 누름은 L 페이지다.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_synthetic_window_release_keeps_the_stray_key_route() {
        use crate::host_api::webview::keys::WebViewKeySink;
        use crate::webview::{StrayRoute, WebViewKeyBridge};
        for synthetic in [true, false] {
            let bridge = WebViewKeyBridge::new();
            assert_eq!(bridge.stray_route(B, X, true), StrayRoute::Window);
            // L 에 포커스가 가 L 이 키 쥘 곳이 되고 부모는 X focus 를 잃는다(같은 창 안이라 창 소유는 그대로다).
            bridge.set_key_holder(Some(L));
            let arrival =
                super::window_key_arrival(&bridge, false, synthetic, false, Some(real(X)));
            assert_eq!(arrival.is_none(), synthetic, "합성 뗌은 장부 밖");
            let next = if synthetic {
                StrayRoute::Window
            } else {
                StrayRoute::Page
            };
            assert_eq!(
                bridge.stray_route(L, X, true),
                next,
                "synthetic={synthetic}"
            );
            assert_eq!(
                bridge.stray_route(L, X, false),
                next,
                "synthetic={synthetic}"
            );
        }
    }

    /// D-4: 보내지 못해 버린 누름의 부모 반복(실제 사건, 그 누름의 운반, IM 반환으로 온 그 누름의 운반)은 창 키 경로에
    /// 보내지 않는다. 실제 뗌도 삼키고 누름을 닫는다. 표지 없는 IM 반환(출처 불명)은 장부를 읽지 않아 창 경로로 가고
    /// 누름을 닫지 않는다. 닫힌 뒤의 다음 실제 누름은 창 경로다.
    #[cfg(target_os = "linux")]
    #[test]
    fn parent_repeat_of_a_dropped_press_is_swallowed() {
        use crate::host_api::webview::keys::WebViewKeySink;
        use crate::webview::{StrayRoute, WebViewKeyBridge};
        let bridge = WebViewKeyBridge::new();
        let press = bridge.stray_decision(B, X, true).press;
        let tagged = carried(&bridge, press);
        let returned = carried(&bridge, press);
        bridge.note_stray_dropped(press.unwrap());
        assert!(swallowed(&bridge, true, real(X)), "실제 반복");
        assert!(
            swallowed(&bridge, true, x11(X, true, 0x8000_0000 | tagged, false)),
            "운반"
        );
        assert!(
            swallowed(&bridge, true, x11(X, false, 0x8000_0000 | returned, true)),
            "IM 반환 운반"
        );
        assert!(
            !swallowed(&bridge, true, x11(X, false, 0, true)),
            "출처 불명"
        );
        assert_eq!(
            bridge.stray_route(B, X, true),
            StrayRoute::Drop,
            "열려 있다"
        );
        assert!(swallowed(&bridge, false, real(X)), "실제 뗌");
        assert!(!swallowed(&bridge, true, real(X)), "닫힌 뒤");
    }

    /// 원격 XIM(IME 허용 창): 앞 누름 q₁ 의 운반 뗌이 IM 반환으로 늦게 와도 표지로 q₁ 에 귀속해, 그 사이 연 같은 키의
    /// 버린 누름 q₂ 를 닫지도 소비하지도 않는다. q₁ 의 기록은 그 운반이 도착하면 지운다. 대조: 같은 뗌이 실제
    /// 사건이면 q₂ 의 뗌으로 보고 삼키며 q₂ 를 닫는다.
    #[cfg(target_os = "linux")]
    #[test]
    fn parent_carry_tag_never_touches_another_press() {
        use crate::host_api::webview::keys::WebViewKeySink;
        use crate::webview::{StrayRoute, WebViewKeyBridge};
        for via_xim in [true, false] {
            let bridge = WebViewKeyBridge::new();
            let q1 = bridge.stray_decision(B, X, true).press;
            carried(&bridge, q1);
            let up = bridge.stray_decision(B, X, false);
            assert_eq!((up.route, up.press), (StrayRoute::Window, q1));
            let n = carried(&bridge, up.press);
            let q2 = bridge.stray_decision(B, X, true).press;
            assert_ne!(q2, q1);
            bridge.note_stray_dropped(q2.unwrap());
            let origin = if via_xim {
                x11(X, false, 0x8000_0000 | n, true)
            } else {
                real(X)
            };
            assert_eq!(
                swallowed(&bridge, false, origin),
                !via_xim,
                "via_xim={via_xim}"
            );
            let q2_repeat = if via_xim {
                StrayRoute::Drop
            } else {
                StrayRoute::Window
            };
            assert_eq!(
                bridge.stray_route(B, X, true),
                q2_repeat,
                "via_xim={via_xim}"
            );
        }
    }

    /// 다른 클라이언트가 보낸 합성 뗌(표지 없음)은 실제 누름을 닫지 않는다. 대조: 실제 뗌은 닫는다.
    #[cfg(target_os = "linux")]
    #[test]
    fn parent_foreign_synthetic_release_keeps_the_real_press() {
        use crate::host_api::webview::keys::WebViewKeySink;
        use crate::webview::{StrayRoute, WebViewKeyBridge};
        for foreign in [true, false] {
            let bridge = WebViewKeyBridge::new();
            bridge.stray_decision(B, X, true);
            bridge.set_key_holder(Some(L));
            let origin = if foreign {
                x11(X, true, 0, false)
            } else {
                real(X)
            };
            assert!(!swallowed(&bridge, false, origin));
            assert_eq!(bridge.window_key_held(), foreign, "foreign={foreign}");
            let next = if foreign {
                StrayRoute::Window
            } else {
                StrayRoute::Page
            };
            assert_eq!(bridge.stray_route(L, X, true), next, "foreign={foreign}");
        }
    }

    /// D-18: 처음 도착 때 귀속한 창 뗌을 보류했다가 다시 부르면(재생) 다시 귀속하지 않는다. 그 사이 연 같은 키의
    /// 다음 누름을 닫지 않는다.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_replayed_window_release_does_not_close_a_later_press() {
        use crate::host_api::webview::keys::WebViewKeySink;
        use crate::webview::WebViewKeyBridge;
        let bridge = WebViewKeyBridge::new();
        bridge.stray_decision(B, X, true);
        assert!(!swallowed(&bridge, false, real(X)), "처음 도착");
        assert!(!bridge.window_key_held());
        bridge.stray_decision(B, X, true);
        assert!(bridge.window_key_held(), "다음 누름");
        assert_eq!(
            super::window_key_arrival(&bridge, true, false, false, Some(real(X))),
            None,
            "재생"
        );
        assert!(bridge.window_key_held(), "다음 누름은 열려 있다");
    }

    /// U-4: winit 물리 키로 되돌리지 못하는 키(코드 없는 키)도 포크가 알린 X keycode 로 귀속한다.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_key_without_a_winit_code_resolves_by_its_x_keycode() {
        use crate::host_api::webview::keys::WebViewKeySink;
        use crate::webview::WebViewKeyBridge;
        const UNKNOWN: u16 = 250;
        let bridge = WebViewKeyBridge::new();
        bridge.stray_decision(B, UNKNOWN, true);
        assert!(bridge.window_key_held());
        assert!(!swallowed(&bridge, false, real(UNKNOWN)));
        assert!(!bridge.window_key_held());
    }

    /// 창 입구 키 사건의 출처 해석: 합성·X 출처 없음은 장부 밖, IM 반환은 표지가 있으면 운반이고 없으면 출처 불명,
    /// 서버 사건은 실제, 다른 클라이언트 사건은 표지가 있으면 운반이고 없으면 외부 합성이다.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_window_key_origin_resolves_in_order() {
        use crate::webview::press_book::WindowOrigin;
        use winit::platform::x11::X11KeyOrigin;
        let origin = |send_event, subwindow, im_returned| X11KeyOrigin {
            keycode: 38,
            send_event,
            subwindow,
            im_returned,
        };
        let cases = [
            (origin(false, 0, false), WindowOrigin::Real),
            (origin(false, 0x0040_0002, false), WindowOrigin::Real),
            (origin(true, 0x8000_0007, false), WindowOrigin::Carry(7)),
            (origin(true, 0, false), WindowOrigin::Foreign),
            (origin(true, 0x0040_0002, false), WindowOrigin::Foreign),
            (origin(false, 0x8000_0009, true), WindowOrigin::Carry(9)),
            (origin(false, 0, true), WindowOrigin::Unknown),
            (origin(false, 0x0040_0002, true), WindowOrigin::Unknown),
        ];
        for (o, expected) in cases {
            assert_eq!(
                super::window_key_origin(false, Some(o)),
                Some((38, expected)),
                "{o:?}"
            );
            assert_eq!(super::window_key_origin(true, Some(o)), None, "합성 {o:?}");
        }
        assert_eq!(super::window_key_origin(false, None), None, "X11 밖");
        let wide = X11KeyOrigin {
            keycode: 70_000,
            ..origin(false, 0, false)
        };
        assert_eq!(
            super::window_key_origin(false, Some(wide)),
            None,
            "keycode 범위 밖"
        );
    }

    /// 소비 순서 시험의 대역. 첫 키(명령 팔레트 토글)는 포커스를 주는 팝업 열기를 대기열에 넣고, 대기열 적용이 그
    /// 팝업을 연다. 팝업이 열려 있으면 다음 키는 입력 게이트에 막힌다(`Gated`). 열기가 포커스를 주지 않으면
    /// (`focusing` 거짓, 알림 목록 토글) 게이트를 닫지 않는다.
    struct Consumer {
        focusing: bool,
        queued: bool,
        overlay_open: bool,
        sidebar_toggled: bool,
        log: Vec<String>,
        finished: Vec<(u64, bool)>,
        pending: std::collections::VecDeque<crate::webview::NativeInput>,
    }

    impl Consumer {
        fn new(focusing: bool) -> Self {
            Self {
                focusing,
                queued: false,
                overlay_open: false,
                sidebar_toggled: false,
                log: Vec::new(),
                finished: Vec::new(),
                pending: Default::default(),
            }
        }
    }

    impl super::ForwardedKeyConsumer for Consumer {
        fn dispatch(
            &mut self,
            _id: winit::window::WindowId,
            ev: crate::webview::WebViewKeyEvent,
        ) -> super::ForwardedKeyOutcome {
            self.log.push(format!("dispatch {}", ev.id));
            if self.overlay_open {
                return super::ForwardedKeyOutcome::Gated;
            }
            if ev.id == 1 {
                self.queued = true;
            } else {
                self.sidebar_toggled = true;
            }
            super::ForwardedKeyOutcome::Handled
        }

        fn apply_focus_opens(&mut self, _id: winit::window::WindowId) {
            self.log.push("apply".into());
            if self.queued && self.focusing {
                self.overlay_open = true;
            }
            self.queued = false;
        }

        fn finish(
            &mut self,
            _id: winit::window::WindowId,
            _surface_id: u32,
            key_id: u64,
            outcome: super::ForwardedKeyOutcome,
        ) {
            self.log.push(format!("finish {key_id}"));
            self.finished
                .push((key_id, outcome == super::ForwardedKeyOutcome::NotHandled));
        }
    }

    /// 대기열 대역: 전달 키 두 개만 든 한 창의 대기열을 내준다.
    impl super::NativeInputConsumer for Consumer {
        fn begin_native_inputs(&mut self, _id: winit::window::WindowId) -> bool {
            use winit::keyboard::{Key, ModifiersState};
            let key = |id, ch: &str| {
                crate::webview::NativeInput::from(crate::webview::WebViewKeyEvent {
                    id,
                    commands: Default::default(),
                    surface_id: 7,
                    key: Key::Character(ch.into()),
                    mods: ModifiersState::CONTROL,
                })
            };
            self.pending = vec![key(1, "P"), key(2, "b")].into();
            true
        }

        fn next_native_input(
            &mut self,
            _id: winit::window::WindowId,
        ) -> Option<crate::webview::NativeInput> {
            self.pending.pop_front()
        }

        fn end_native_inputs(&mut self, _id: winit::window::WindowId) {}

        fn publish_key_holder(&mut self, _id: winit::window::WindowId) {}

        fn native_press(
            &mut self,
            _id: winit::window::WindowId,
            _surface_id: u32,
            _kind: crate::webview::PressKind,
        ) {
            unreachable!("대기열에 누름이 없다");
        }
    }

    /// Given 한 창 대기열에 [명령 팔레트를 여는 키, sidebar 접기 키]가 들었을 때, When 소비하면, Then 키마다 처리 →
    /// 포커스 열기 적용 → 결과 알림 순서로 돌아, 둘째 키는 열린 팔레트의 게이트에 막히고(`Gated`) sidebar 가 바뀌지
    /// 않으며 페이지로 다시 넘기지 않는다.
    #[test]
    fn a_focused_popup_opened_by_a_forwarded_key_gates_the_next_key_of_the_batch() {
        let mut consumer = Consumer::new(true);
        super::consume_native_inputs(&mut consumer, winit::window::WindowId::from(1));
        assert_eq!(
            consumer.log,
            [
                "dispatch 1",
                "apply",
                "finish 1",
                "dispatch 2",
                "apply",
                "finish 2"
            ]
        );
        assert!(!consumer.sidebar_toggled, "둘째 키가 sidebar 를 바꿨다");
        assert_eq!(consumer.finished, [(1, false), (2, false)]);
    }

    /// 대조: 첫 키의 열기가 포커스를 주지 않으면(알림 목록 토글) 둘째 키는 그대로 처리된다.
    #[test]
    fn a_passive_open_by_a_forwarded_key_leaves_the_next_key_alone() {
        let mut consumer = Consumer::new(false);
        super::consume_native_inputs(&mut consumer, winit::window::WindowId::from(1));
        assert!(consumer.sidebar_toggled);
        assert_eq!(consumer.finished, [(1, false), (2, false)]);
    }

    /// 키 쥘 곳이 아닌 B 의 x 누름을 창으로 보내지 못해 버린 다리. 창 누름은 없다.
    #[cfg(target_os = "linux")]
    fn dropped_press() -> crate::webview::WebViewKeyBridge {
        use crate::host_api::webview::keys::WebViewKeySink;
        let bridge = crate::webview::WebViewKeyBridge::new();
        let first = bridge.stray_decision(B, X, true);
        assert_eq!(first.route, crate::webview::StrayRoute::Window);
        bridge.note_stray_dropped(first.press.expect("새 누름"));
        assert!(!bridge.window_key_held(), "창 누름이 없다");
        bridge
    }

    /// App GTK 펌프 앞(`begin_gtk_pump_with_samples`): 창 누름 없이 버린 누름만 있는 창도 펌프 한 번에 키 상태를 한 번
    /// 묻고, 뗀 것으로 보이면 GDK 를 서버와 맞춘 뒤 펌프한다. 그 펌프가 끝나면 부모의 x 반복은 터미널로, B 의 x 누름은
    /// 새 누름이다. 대조: 키가 아직 눌려 있으면 맞추지 않고 버린 누름이 남는다. 누름이 없는 창은 키 상태를 묻지 않는다.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_app_pump_samples_a_window_holding_only_a_dropped_press() {
        use crate::host_api::webview::keys::WebViewKeySink;
        use crate::webview::KeyMap;
        use std::cell::Cell;
        for (map, ended) in [(KeyMap::default(), true), (KeyMap::pressed(&[X]), false)] {
            let bridge = dropped_press();
            let idle = crate::webview::WebViewKeyBridge::new();
            let asked = Cell::new(0);
            let synced = Cell::new(0);
            let ask = |map: KeyMap| {
                let asked = &asked;
                move || {
                    asked.set(asked.get() + 1);
                    Some(map)
                }
            };
            super::begin_gtk_pump_with_samples(
                [(&bridge, ask(map)), (&idle, ask(KeyMap::default()))],
                || synced.set(synced.get() + 1),
            );
            bridge.end_gtk_pump();
            assert_eq!(asked.get(), 1, "펌프 한 번에 버린 누름의 창만 묻는다");
            assert_eq!(synced.get(), usize::from(ended), "GDK 동기화");
            let parent = swallowed(&bridge, true, real(X));
            assert_eq!(parent, !ended, "부모의 x 반복");
            let next = bridge.stray_decision(B, X, true);
            assert_eq!(next.follows, !ended, "B 의 다음 x 누름");
        }
    }

    /// App 폴링 패스(`stray_poll_pass`): 버린 누름이 표본을 기다리거나 표본 뒤 펌프를 기다리는 동안은 폴링 조건이
    /// 내려가도 타이머를 이어 가고, 그 펌프가 끝나면 놓는다. 대조: 열린 누름이 없으면 바로 놓는다.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_app_poll_keeps_the_timer_until_a_dropped_press_is_sampled() {
        let timer = |bridge: &crate::webview::WebViewKeyBridge| {
            super::stray_poll_pass(&mut false, false, bridge).timer
        };
        assert!(
            !timer(&crate::webview::WebViewKeyBridge::new()),
            "열린 누름 없음"
        );
        let bridge = dropped_press();
        assert!(timer(&bridge), "표본 전");
        bridge.sample_before_pump(|| Some(crate::webview::KeyMap::default()));
        assert!(timer(&bridge), "표본 뒤 펌프 전");
        bridge.begin_gtk_pump();
        bridge.end_gtk_pump();
        assert!(!timer(&bridge), "펌프 뒤");
    }

    /// 자식 WebView가 포커스를 쥐어 winit이 창을 비활성으로 알려도 폴링한다.
    #[test]
    fn a_webview_holding_the_focus_keeps_the_poll_running() {
        assert!(webview_poll_needed(true, false, false, || true));
        assert!(webview_poll_needed(true, false, true, || false));
        assert!(!webview_poll_needed(true, false, false, || false));
    }

    /// 폴링이 끝나는 패스(창의 OS 활성이 끝남)만 창을 다시 그린다. 이어지는 폴링·이어지는 쉼·새로 시작은 아니다.
    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_pass_that_ends_the_poll_redraws_the_window() {
        assert!(super::webview_poll_ended(true, false));
        assert!(!super::webview_poll_ended(true, true));
        assert!(!super::webview_poll_ended(false, false));
        assert!(!super::webview_poll_ended(false, true));
    }

    /// 미루는 동안 폴링 조건이 끝나면 그 패스에서 한 번 다시 그린다. 미루는 동안 타이머는 이어 가고, 미룸이 끝나면
    /// 멈춘다.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_end_of_the_poll_redraws_while_the_give_is_held() {
        use super::{WebViewPollPass, webview_poll_pass};
        let pass = |redraw, timer| WebViewPollPass { redraw, timer };
        let mut polling = false;
        assert_eq!(
            webview_poll_pass(&mut polling, true, true),
            pass(false, true)
        );
        assert_eq!(
            webview_poll_pass(&mut polling, false, true),
            pass(true, true),
            "폴링 조건이 끝난 패스"
        );
        assert_eq!(
            webview_poll_pass(&mut polling, false, true),
            pass(false, true)
        );
        assert_eq!(
            webview_poll_pass(&mut polling, false, false),
            pass(false, false),
            "미룸이 끝남"
        );
    }

    /// 보이는 WebView가 없거나 최소화됐으면 OS에 포커스를 묻지 않고 폴링하지 않는다.
    #[test]
    fn hidden_or_minimized_windows_do_not_poll_or_ask_the_os() {
        let asked = std::cell::Cell::new(false);
        let ask = || {
            asked.set(true);
            true
        };
        assert!(!webview_poll_needed(false, false, false, ask));
        assert!(!webview_poll_needed(true, true, false, ask));
        assert!(!asked.get());
    }

    /// modal 창·overlay·전체화면 무대 가운데 하나라도 열려 있으면 넘어온 키를 처리하지 않는다.
    #[test]
    fn forwarded_keys_wait_for_every_gate() {
        assert!(super::forwarded_key_may_dispatch(false, false, false));
        assert!(!super::forwarded_key_may_dispatch(true, false, false));
        assert!(!super::forwarded_key_may_dispatch(false, true, false));
        assert!(!super::forwarded_key_may_dispatch(false, false, true));
    }

    /// 단축키가 동작했으면 넘기지 않고, 동작하지 않았으면 엔진·페이지로 넘긴다.
    #[test]
    fn the_handler_result_decides_whether_the_key_is_passed_on() {
        use super::ForwardedKeyOutcome as O;
        assert_eq!(O::from_handled(true), O::Handled);
        assert_eq!(O::from_handled(false), O::NotHandled);
    }

    /// 키를 받은 페이지를 새로고침 대상으로 잡으면 처리한 키, 잡지 못하면 처리하지 못한 키다.
    /// 새로고침 바인딩이 아닌 키는 이 경로가 판정하지 않는다.
    #[test]
    fn a_refresh_key_for_a_page_that_cannot_be_targeted_is_not_handled() {
        use super::ForwardedKeyOutcome as O;
        use tasty_core::{DomainEvent as E, SurfaceSpec};
        use winit::keyboard::{Key, ModifiersState};
        let events = vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "w".into(),
                category: 0,
                index: 0,
                pane: 1,
            },
            E::TabCreated {
                id: 11,
                pane: 1,
                index: 0,
                name: "markdown".into(),
                surface: SurfaceSpec {
                    id: 11,
                    kind: "markdown".into(),
                    data: None,
                },
            },
        ];
        let (mut state, mut session) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
        let engine = session.borrow_mut();

        let key = |surface_id, name: &str| {
            let key = Key::Named(if name == "F5" {
                winit::keyboard::NamedKey::F5
            } else {
                winit::keyboard::NamedKey::F6
            });
            let mods = ModifiersState::empty();
            let mut event = crate::webview::WebViewKeyEvent {
                id: 0,
                surface_id,
                commands: Default::default(),
                key,
                mods,
            };
            event.commands.actions = crate::shortcuts::captured::HostCommands::capture(
                &engine.read().settings.keybindings,
                Default::default(),
                false,
                &event.key,
                mods,
            );
            event
        };
        let outcome = |state: &mut _, ev| super::native_refresh_outcome(state, &engine.read(), &ev);
        assert_eq!(outcome(&mut state, key(11, "F5")), Some(O::Handled));
        assert_eq!(outcome(&mut state, key(99, "F5")), Some(O::NotHandled));
        assert_eq!(outcome(&mut state, key(11, "F6")), None);
    }
}
