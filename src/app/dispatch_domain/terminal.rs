//! 터미널 사건을 알림·셸 상태·호스트 효과로 전달한다.

use super::*;

impl App {
    pub(super) fn cascade_terminal_notification(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
        title: String,
        body: String,
    ) {
        let Some(DispatchCtx {
            state,
            mut engine,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        if engine.runtime.settings.notification.enabled {
            let Some((workspace_index, _)) = engine.find_workspace_index_for_surface(surface_id)
            else {
                return;
            };
            let ws_id = engine
                .workspace_at(workspace_index)
                .expect("source workspace exists")
                .id;
            state.dispatch_intent(
                crate::app::command::DomainIntent::PushNotification {
                    level: crate::notification::NotificationLevel::Info,
                    ws_id,
                    surface_id,
                    title,
                    body,
                    source: "host".to_string(),
                    merge: crate::app::command::NotificationMerge::Coalesce,
                    terminal_event: true,
                    belonging: crate::app::command::NotificationBelonging::Workspace,
                    sound: true,
                }
                .from_system(),
            );
        }
        let exec = self.services.hook_executor();
        for fired in engine.hooks.fire(
            &exec,
            surface_id,
            crate::surface_hooks::HookEvent::Notification,
        ) {
            engine.enqueue_host_event(fired);
        }
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }

    pub(super) fn cascade_terminal_bell_ring(&mut self, source: DispatchSource, surface_id: u32) {
        let Some(DispatchCtx {
            state,
            mut engine,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        // 터미널 벨 소리는 알림과 별개다. 이 BEL을 받은 창이 OS 포커스를 가졌고 그 창에서 키 입력을 받는 터미널이
        // 이 surface일 때만 낸다(키를 가진 팝업 뒤의 선택 터미널은 아니다). 첫 포커스 사건 전의 창 상태 값 대신 창에 직접 묻는다.
        let window_focused = dirty_main
            .as_ref()
            .is_some_and(|base| base.winit.has_focus());
        // 설정 창 열기 요청이 걸려 있으면 키는 그 요청에서 끝나므로 키를 받는 터미널이 없다.
        let key_terminal = {
            let core = engine.read();
            match state.focus_node(&core) {
                crate::state::focusing::focus_node::FocusNode::SettingsRequest => None,
                _ => state.key_focus_surface(&core),
            }
        };
        if bell_sound_due(
            engine.runtime.settings.general.bell_sound,
            window_focused,
            key_terminal,
            surface_id,
        ) {
            self.services.sound_player().play();
        }
        // 사용자가 등록한 Bell 훅은 알림·벨 표시 설정을 꺼도 실행한다.
        if engine.runtime.settings.notification.enabled
            && engine.runtime.settings.general.bell_notification
        {
            let Some((workspace_index, _)) = engine.find_workspace_index_for_surface(surface_id)
            else {
                return;
            };
            let ws_id = engine
                .workspace_at(workspace_index)
                .expect("source workspace exists")
                .id;
            state.dispatch_intent(
                crate::app::command::DomainIntent::PushNotification {
                    level: crate::notification::NotificationLevel::Info,
                    ws_id,
                    surface_id,
                    title: crate::i18n::t("notification.bell_title").to_string(),
                    body: String::new(),
                    source: "host".to_string(),
                    merge: crate::app::command::NotificationMerge::Coalesce,
                    terminal_event: true,
                    belonging: crate::app::command::NotificationBelonging::Workspace,
                    sound: false,
                }
                .from_system(),
            );
        }
        let exec = self.services.hook_executor();
        for fired in engine
            .hooks
            .fire(&exec, surface_id, crate::surface_hooks::HookEvent::Bell)
        {
            engine.enqueue_host_event(fired);
        }
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }

    /// 등록된 OutputMatch 훅은 알림 설정과 무관하게 확인한다.
    pub(super) fn cascade_terminal_output_match(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
        text: String,
    ) {
        let Some(DispatchCtx {
            mut engine,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        let exec = self.services.hook_executor();
        for fired in engine.hooks.fire(
            &exec,
            surface_id,
            crate::surface_hooks::HookEvent::OutputMatch(text),
        ) {
            engine.enqueue_host_event(fired);
        }
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }

    pub(super) fn cascade_terminal_title_changed(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
        title: String,
        generation: tasty_terminal::ResourceGeneration,
    ) {
        let Some(DispatchCtx {
            state,
            mut engine,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        engine.enqueue_host_event(crate::state::PendingHostEvent::SurfaceTitleChanged {
            surface_id,
            generation,
            title: title.clone(),
        });
        state.dispatch_intent(
            crate::app::command::DomainIntent::UpdateTabName {
                surface_id,
                generation,
                name: title,
            }
            .from_system(),
        );
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }

    pub(super) fn cascade_terminal_pty_cwd_changed(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
        generation: tasty_terminal::ResourceGeneration,
    ) {
        let Some(DispatchCtx {
            state,
            engine: _,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        state.dispatch_intent(
            crate::app::command::DomainIntent::SurfaceCwdChanged {
                surface_id,
                generation,
            }
            .from_system(),
        );
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }

    /// OSC 133 완료는 attention과 등록된 완료 훅에 모두 전달한다.
    /// 별도 알림 패널 항목은 만들지 않으며 훅에는 실제 exit_code를 넘긴다.
    pub(super) fn cascade_terminal_command_completed(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
        exit_code: Option<i32>,
    ) {
        let Some(DispatchCtx {
            mut engine,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        tracing::debug!(
            surface_id,
            exit_code = ?exit_code,
            "command completed — raising surface attention"
        );
        engine.raise_attention(surface_id, AttentionKind::Completion);
        engine.mark_layout_dirty();
        let exec = self.services.hook_executor();
        for fired in engine.hooks.fire(
            &exec,
            surface_id,
            crate::surface_hooks::HookEvent::CommandCompleted(exit_code),
        ) {
            engine.enqueue_host_event(fired);
        }
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }

    /// 셸 통합 미설치 추정을 surface마다 한 번 배너로 알릴 뿐 자동 설정이나 attention 변경은 하지 않는다.
    pub(super) fn cascade_terminal_shell_integration_hint(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
    ) {
        let Some(DispatchCtx {
            state,
            engine,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        if !state.take_first_shell_integration_hint(surface_id) {
            return;
        }
        state.banners.push_from(
            engine
                .live
                .shell_origins
                .get(&surface_id)
                .copied()
                .unwrap_or_default(),
            shell_integration_hint_banner(surface_id),
        );
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }

    /// OSC 52 복사 안내만 표시한다. 클립보드 쓰기는 Core가 이미 처리했다.
    pub(super) fn cascade_terminal_clipboard_set(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
        result: Result<(), crate::clipboard::error::ClipboardError>,
    ) {
        // attach mirror가 진행 표시하던 원격 복사라면 가장 오래된 건이 이 결과로 끝난다.
        let attach = self.attach_copies.settle_write(surface_id);
        let Some(DispatchCtx {
            state,
            engine,
            view: _,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        let scope = Self::copy_result_scope(attach, state, engine.core, surface_id);
        state.clipboard_copy_feedback(
            result,
            crate::clipboard::copy::CopyToast::CopiedOsc52,
            Vec::new(),
            scope,
        );
    }

    /// 종료 후 자원 정리·훅·알림은 공용 process_exit 처리로 전달한다.
    pub(super) fn cascade_terminal_process_exited(
        &mut self,
        source: DispatchSource,
        surface_id: u32,
        generation: tasty_terminal::ResourceGeneration,
    ) {
        let Some(DispatchCtx {
            state,
            mut engine,
            view: dirty_main,
            ..
        }) = engines_mut!(self).resolve(source.engine())
        else {
            return;
        };
        super::super::shutdown::process_exit::handle(
            &mut self.services,
            state,
            &mut engine,
            surface_id,
            generation,
        );
        if let Some(base) = dirty_main {
            base.state.dirty = true;
        }
    }
}

/// 셸 통합 안내 배너. 정의의 TTL을 그대로 따르므로 동작이 없는 이 배너는 스스로 닫힌다.
fn shell_integration_hint_banner(surface_id: u32) -> crate::adapters::ui::BannerState {
    crate::adapters::ui::BannerState::from_def(
        &crate::adapters::ui::notices::banner::defs::SHELL_INTEGRATION_MISSING,
        crate::adapters::ui::BannerScope::Surface(surface_id),
    )
}

/// 터미널 벨 소리를 낼지. 설정이 켜져 있고, BEL을 받은 창이 OS 포커스를 가졌고, 그 창에서 키 입력을
/// 받는 터미널이 BEL을 낸 surface일 때만이다. 알림 설정과 무관하다.
fn bell_sound_due(
    enabled: bool,
    window_focused: bool,
    focused_surface: Option<u32>,
    surface_id: u32,
) -> bool {
    enabled && window_focused && focused_surface == Some(surface_id)
}

#[cfg(test)]
mod tests {
    use crate::adapters::ui::BannerScope;
    use crate::adapters::ui::notices::banner::defs;

    #[test]
    fn shell_integration_hint_opens_a_ten_second_ttl_banner() {
        let banner = super::shell_integration_hint_banner(7);
        assert_eq!(banner.id, defs::BANNER_SHELL_INTEGRATION_MISSING);
        assert_eq!(banner.scope, BannerScope::Surface(7));
        assert_eq!(banner.ttl_ms, Some(10_000.0));
        assert_eq!(banner.remaining_ms, 10_000.0);
    }

    #[test]
    fn only_the_focused_terminal_of_a_focused_window_rings() {
        assert!(super::bell_sound_due(true, true, Some(7), 7));
        assert!(
            !super::bell_sound_due(true, true, Some(3), 7),
            "다른 터미널이 포커스"
        );
        assert!(
            !super::bell_sound_due(true, true, None, 7),
            "포커스 터미널 없음"
        );
        assert!(
            !super::bell_sound_due(true, false, Some(7), 7),
            "창이 비활성"
        );
        assert!(!super::bell_sound_due(false, true, Some(7), 7), "설정 끔");
    }
}
