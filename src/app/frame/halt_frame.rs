//! 실행 중 journal이 halt된 뒤의 최소 프레임. halt 중에는 일반 프레임과 입력을 처리하지 않으므로,
//! 오른쪽 위 비포커스 안내만 그리고 닫을 수 있게 둔다.
//!
//! 그리는 프레임은 엔진을 읽기만 한다. 이 프레임이 만든 요청은 적용하지 않고 버린다. 포인터는
//! 안내 상자와 타이틀바 닫기 버튼 위에 있을 때만 egui에 넘기므로 다른 UI는 클릭을 받지 않는다.
//! 키 입력은 넘기지 않아 포커스는 halt 전 위치에 그대로 남는다.
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::App;
use crate::app::event::AppEvent;

impl App {
    /// halt 중 창 루프의 한 회차. halt를 발견한 회차에도 부른다. 이미 접수한 저장·조회의 결과를 거둬 답하고
    /// 기다리던 요청과 새 요청을 거절한다. 일반 회차의 실행 단계와 타이머는 돌지 않는다.
    pub(crate) fn run_halted_round(&mut self, event_loop: &ActiveEventLoop) {
        self.surface_halt_notice();
        self.answer_halted_journal_waiters();
        // 만들던 창과 보류한 창 생성 요청은 더 진행되지 않는다.
        self.poll_pending_window();
        self.refuse_held_publication_events(event_loop);
        // writer 완료 알림을 확인해야 다음 완료가 다시 깨운다.
        self.services.poll_memory_writer();
        // 원격의 답을 기다리던 응답은 바로 아래에서 거둔다.
        self.end_remote_waits_while_halted();
        // Dropping completed pastes removes files that can no longer be delivered.
        drop(self.image_jobs.take_results());
        self.serve_halted_stream();
        self.collect_plugin_file_shutdown();
        self.finish_preset_captures();
        self.ipc_pacer.loop_reached_about_to_wait();
        self.process_ipc();
        self.collect_halted_plugin_calls();
        self.clear_stopped_owners_while_halted();
        self.process_plugin_ipc_calls();
        // 전달한 호출의 답은 위에서 확정된다.
        self.finish_handler_ipc_while_halted();
        self.finish_os_opens_while_halted();
        let deadline = self.halted_wake_deadline();
        // 기한을 구하면서 GTK를 처리하므로 그때 들어온 메뉴 이벤트까지 본다.
        self.poll_halted_tray_menu();
        event_loop.set_control_flow(deadline.map_or(
            winit::event_loop::ControlFlow::Wait,
            winit::event_loop::ControlFlow::WaitUntil,
        ));
    }

    /// halt 중 앱 이벤트. 창 닫기와 안내의 다시 그리기만 처리하고, 나머지는 실행하지 않는다. 답이나 run을
    /// 기다리는 쪽이 있는 이벤트는 halt 사유로 끝낸다. 스트림 메시지와 원격 연결의 결과는 회차가 맡는다.
    pub(crate) fn handle_halted_app_event(
        &mut self,
        event: AppEvent,
        event_loop: &ActiveEventLoop,
    ) {
        let refusal = || self.journal.halted_refusal().unwrap_or_default();
        match event {
            AppEvent::EguiRepaint { window_id } => self.request_halted_repaint(window_id),
            // 타이틀바 닫기 버튼은 OS 닫기와 같은 경로로 창을 닫는다.
            AppEvent::CloseWindow(id) => self.request_halted_close(id, event_loop),
            AppEvent::CreateWindow(_, Some(completion))
            | AppEvent::Display(_, Some(completion)) => completion.reply_err(-32000, refusal()),
            AppEvent::IdentifyDone { run, .. } => crate::file::dispatch::fail_run(run, refusal()),
            AppEvent::PluginWindow(id) => self.refuse_queued_plugin_window(id, -32000, refusal()),
            _ => {}
        }
    }

    /// halt 중 트레이 메뉴. 종료만 처리하고 다른 항목은 버린다.
    fn poll_halted_tray_menu(&self) {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        if let Some(ids) = &self.tray_menu_ids {
            while let Some(item) = crate::system_tray::poll_menu_event() {
                if item == ids.quit {
                    crate::shortcuts::send_app_event(&self.view.proxy, AppEvent::Shutdown);
                }
            }
        }
    }

    /// 저널이 접수했거나 저널을 기다리던 플러그인·원격 client에게 실패를 알린다. 세션 스레드가 halt를 먼저
    /// 발견하거나 관측이 보류된 동안 halt되면 일반 회차의 전달 단계가 다시 돌지 않는다.
    pub(crate) fn answer_halted_journal_waiters(&mut self) {
        for session in self.engines.all_sessions_mut() {
            crate::app::attach::attach_activation::cancel_engine(
                &mut self.pending_server_attaches,
                session.id,
                &mut session.borrow_mut(),
                &self.stream_hub,
            );
        }
        self.journal
            .deliver_plugin_replies(self.plugin_manager.as_mut());
        self.deliver_remote_journal_results();
    }

    /// halt 알림을 알림 저장소와 안내 열로 옮기고, 새 안내가 생긴 창을 다시 그리게 한다.
    pub(crate) fn surface_halt_notice(&mut self) {
        self.deliver_recovery_notices();
        self.collect_restore_notice_acknowledgements();
        for view in self.view.views.values_mut() {
            if let Some(main) = view.as_main_mut()
                && crate::adapters::ui::notices::restore_notice::has_undrawn(&main.state)
            {
                crate::view::ui::View::mark_dirty(main);
                main.base.winit.request_redraw();
            }
        }
    }

    /// halt 중 egui의 즉시 repaint 요청. 안내 Area는 첫 프레임에 크기만 재고 다음 프레임에 보이므로
    /// 이 요청을 버리면 안내가 그려지지 않는다. 타이머가 돌지 않으므로 지연 요청은 받지 않는다.
    pub(crate) fn request_halted_repaint(&mut self, id: WindowId) {
        if let Some(main) = self
            .view
            .views
            .get_mut(&id)
            .and_then(|view| view.as_main_mut())
        {
            main.base.winit.request_redraw();
        }
    }

    /// halt 중 이벤트 루프를 깨울 가장 이른 시각. engine 해제·runner 정지 확인, native 페이지 그림 반영, 다른
    /// 플러그인에 전달한 호출의 응답 기한을 합친다.
    pub(crate) fn halted_wake_deadline(&mut self) -> Option<std::time::Instant> {
        use crate::app::ticks::timers::min_deadline;
        let paint = min_deadline(
            self.halted_webview_paint_deadline(),
            self.plugin_file_poll_deadline(),
        );
        let paint = min_deadline(paint, self.gpu_outage.deadline());
        min_deadline(
            min_deadline(
                self.engine_release_poll_deadline(),
                self.runner_stop_poll_deadline(),
            ),
            min_deadline(
                min_deadline(paint, self.quit_deadline()),
                self.plugin_manager
                    .as_ref()
                    .and_then(|manager| manager.halted_answer_deadline()),
            ),
        )
    }

    /// halt 중에도 보이는 native 페이지의 그림이 반영되도록 일반 webview 폴링과 같은 간격으로 GTK
    /// 대기열만 비운다. 먼저 모든 페이지의 입력을 막으므로 키·포인터는 페이지와 host 어느 쪽에도
    /// 전달되지 않는다. 키·포커스 전달, 탐색 결정 반영, 설정 적용은 하지 않는다. 그래서 native 입력 대기열
    /// (누름 알림·전달 키)을 소비하지 않는 펌프를 쓴다. halt 는 되돌리지 않으므로(`hold_input_for_halt`) 쌓인 입력은
    /// 소비되지 않고 남는다. 다음 마감을 돌려준다.
    ///
    /// 마지막 페이지를 숨긴 회차는 한 번 비워 숨김을 반영하고 폴링을 멈춘다. 트레이가 있으면 메뉴 이벤트를 받으려고
    /// 일반 회차의 주기 확인과 같은 간격으로 계속 비운다.
    pub(crate) fn halted_webview_paint_deadline(&mut self) -> Option<std::time::Instant> {
        // 다른 OS는 메뉴와 페이지의 이벤트가 창 루프를 직접 깨운다.
        #[cfg(not(target_os = "linux"))]
        return None;
        #[cfg(target_os = "linux")]
        {
            use crate::app::ticks::timers::{BUSY_TICK_INTERVAL, WEBVIEW_KEY_POLL_INTERVAL};
            let mut was_visible = false;
            let mut visible = false;
            for view in self.view.views.values_mut() {
                let Some(main) = view.as_main_mut() else {
                    continue;
                };
                for wv in main.webviews.values() {
                    wv.hold_input_for_halt();
                }
                was_visible |= main.webview_any_visible;
                // halt 중에는 페이지를 새로 드러내지 않는다. 보이던 페이지가 남았는지만 다시 센다.
                main.webview_any_visible &= main.webviews.values().any(|page| page.is_visible());
                visible |= main.webview_any_visible;
            }
            let tray = self.tray_menu_ids.is_some();
            if was_visible || tray {
                crate::system_tray::pump_gtk_events();
            }
            let interval = if visible {
                WEBVIEW_KEY_POLL_INTERVAL
            } else if tray {
                BUSY_TICK_INTERVAL
            } else {
                return None;
            };
            Some(std::time::Instant::now() + interval)
        }
    }

    /// halt 중 창 닫기. 종료 확인 창은 halt 중 입력을 받지 못하므로 마지막 창이면 확인 없이 종료한다.
    /// 창이 여럿이면 그 창만 닫는다. 이미 닫힌 창의 요청은 셈을 하기 전에 버린다.
    pub(crate) fn request_halted_close(&mut self, id: WindowId, event_loop: &ActiveEventLoop) {
        if !self.close_request_targets_an_open_window(id) {
            return;
        }
        if self.state.network_view_id == Some(id)
            || self.state.preset_view_id == Some(id)
            || self.close_keeps_a_workspace_window(id)
        {
            self.request_close_window(id, event_loop);
        } else {
            tracing::info!(
                "window closed while the journal is halted; quitting without confirmation"
            );
            self.begin_shutdown(event_loop);
        }
    }

    /// halt 중 창 이벤트. `CloseRequested`는 호출자가 일반 경로로 보낸다.
    pub(crate) fn handle_halted_window_event(&mut self, id: WindowId, event: WindowEvent) {
        // Linux 설정창은 OS 닫기 버튼 대신 앱 제목 줄의 닫기를 쓴다. halt 중에도 그 버튼의 클릭만 받아 OS 닫기와 같이 닫는다.
        #[cfg(target_os = "linux")]
        if let Some(settings) = self.view.views.get_mut(&id).and_then(|view| {
            view.as_any_mut()
                .downcast_mut::<crate::view::SettingsView>()
        }) {
            if settings.halted_close_click(&event) {
                self.close_active_modal();
            }
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(wizard) = self.view.views.get_mut(&id).and_then(|view| {
            view.as_any_mut()
                .downcast_mut::<crate::view::SetupWizardView>()
        }) {
            if wizard.halted_close_click(&event) {
                self.close_active_modal();
            }
            return;
        }
        if let Some(network) = self.view.views.get_mut(&id).and_then(|v| {
            v.as_any_mut()
                .downcast_mut::<crate::view::network::NetworkView>()
        }) {
            if network.halted_close_click(&event) {
                self.on_network_window_closed(id);
            }
            return;
        }
        // 계정 창도 OS 닫기 버튼이 없으면 머리의 닫기를 쓴다.
        if let Some(accounts) = self.view.views.get_mut(&id).and_then(|view| {
            view.as_any_mut()
                .downcast_mut::<crate::view::accounts::AccountsView>()
        }) {
            if accounts.halted_close_click(&event) {
                self.close_active_modal();
            }
            return;
        }
        let Some(main) = self
            .view
            .views
            .get_mut(&id)
            .and_then(|view| view.as_main_mut())
        else {
            return;
        };
        let repaint = match &event {
            WindowEvent::RedrawRequested => {
                let Some(engine) = self.engines.window_read(id) else {
                    return;
                };
                let shown = crate::adapters::ui::notices::restore_notice::count(&main.state);
                main.base.state.dirty = true;
                // halt 화면은 `prepare_redraw`를 거치지 않는다. PTY 격자와 기본 격자는 그대로 두고 배치만 정한다.
                main.state.settle_bay_layout(engine.settings);
                let surface = main.ready_for_surface().then(|| main.begin_native_frame());
                if let Some(frame) = main.prepare_surface_frame(surface, &engine, None) {
                    let shown = main.submit_gpu_frame(frame);
                    main.finish_surface_frame(&engine, shown);
                }
                // 이번 프레임의 안내 카드에 맞춰 native 페이지의 그림·입력 구멍만 다시 맞춘다.
                if let Some(engine) = self.engines.window_engine(id) {
                    crate::app::webview::webview_sync::sync_halted_clipping(main, &engine);
                }
                let dropped = main.state.take_pending_intents();
                if !dropped.is_empty() {
                    tracing::debug!(
                        count = dropped.len(),
                        "halted frame: dropped requests from the frame"
                    );
                }
                // 이번 프레임에서 닫힌 안내는 다음 프레임에서 지워진다.
                crate::adapters::ui::notices::restore_notice::count(&main.state) != shown
            }
            WindowEvent::CursorMoved { position, .. } => {
                let ppp = main.base.gpu.egui_pixels_per_point();
                let pos = egui::pos2(
                    tasty_model::PhysicalPx(position.x as f32)
                        .to_logical(ppp)
                        .value(),
                    tasty_model::PhysicalPx(position.y as f32)
                        .to_logical(ppp)
                        .value(),
                );
                let was = main.state.halt_pointer_inside;
                let inside = main.state.popups.quiet_popup_covers(pos)
                    || main
                        .state
                        .titlebar_close_rect
                        .is_some_and(|rect| rect.contains(pos));
                main.state.halt_pointer_inside = inside;
                match (was, inside) {
                    (_, true) => main.base.gpu.handle_egui_event(&main.base.winit, &event).1,
                    // 영역을 벗어나면 hover가 남지 않도록 포인터가 사라졌다고 알린다.
                    (true, false) => {
                        main.base.gpu.push_egui_pointer_gone();
                        true
                    }
                    (false, false) => false,
                }
            }
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. }
                if main.state.halt_pointer_inside =>
            {
                main.base.gpu.handle_egui_event(&main.base.winit, &event).1
            }
            WindowEvent::CursorLeft { .. } => {
                main.base.gpu.handle_egui_event(&main.base.winit, &event).1
            }
            _ => false,
        };
        if repaint {
            main.base.winit.request_redraw();
        }
    }
}
