use crate::adapters::ui::input::edit_key::EditBindings;
use crate::adapters::ui::popup::{PopupCloseHook, PopupCloseReason, PopupInstanceId};
use crate::state::MainViewState;

/// 훅이 서로 팝업을 계속 닫는 경우를 막기 위한 반복 상한.
const ON_CLOSE_DRAIN_MAX_ROUNDS: u32 = 8;

/// 닫힌 팝업의 on_close 훅을 실행한다. 훅이 다른 팝업을 닫으면 이어 처리하되 상한을 둔다.
fn drain_on_close_hooks(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    drain_on_close_hooks_with_lookup(ctx, state, engine, |id| {
        crate::adapters::ui::popup::defs::find(id).and_then(|def| def.on_close)
    });
}

/// 여닫기 술어. 팝업을 열 범위와 덮음 값을 돌려주고, 없으면 닫는다.
type OpenWhen = fn(
    &MainViewState,
    &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> Option<crate::adapters::ui::popup::open_when::DrivenOpen>;

/// 술어로 열 때의 인스턴스 데이터.
type OpenWhenPayload = fn(
    &crate::adapters::ui::popup::open_when::DrivenOpen,
) -> crate::adapters::ui::popup::PopupPayload;

/// 사용자 요청이 아니라 상태 술어가 여닫기를 정하는 팝업. 술어 값이 바뀔 때만 포커스 없이 열고 닫는다.
const OPEN_WHEN: [(
    crate::adapters::ui::popup::PopupId,
    OpenWhen,
    OpenWhenPayload,
); 1] = [(
    crate::adapters::ui::popup::kinds::remote_row::REMOTE_ROW_POPUP_ID,
    crate::adapters::ui::popup::kinds::remote_row::open_when,
    crate::adapters::ui::popup::kinds::remote_row::payload_for,
)];

/// 상태 술어가 여닫는 팝업을 같은 프레임에 맞춘다.
pub(crate) fn sync_open_when(
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    for (id, open_when, payload) in OPEN_WHEN {
        let want = open_when(state, engine);
        // intent-exempt: Intent 큐는 한 프레임 늦어 연결된 행에 팝업이 남는다. 포커스를 받지 않는다.
        state.popups.follow_open_when(id, want, payload);
    }
}

/// 대상 생존 판정. 범위가 살아 있으면 참일 때만 팝업을 남긴다.
type TargetAlive = fn(&MainViewState, &crate::runtime::engine::engine_read::EngineRead<'_>) -> bool;

/// 범위와 작용 대상이 다른 팝업(대상이 보이는 상위 자리로 여는 팝업)과 그 대상 생존 판정.
/// 범위가 살아 있어도 대상이 사라지면 닫는다. 범위가 보이지 않으면 그리기 단계의 대상 검사가 돌지 않으므로
/// 이 판정은 그리기와 무관하게 정리 단계에서 한다.
const TARGET_CHECKS: [(crate::adapters::ui::popup::PopupId, TargetAlive); 2] = [
    (
        crate::adapters::ui::popup::kinds::preset_apply::APPLY_TAB_POPUP_ID,
        crate::adapters::ui::popup::kinds::preset_apply::tab_popup_target_alive,
    ),
    (
        crate::adapters::ui::popup::kinds::preset_apply::APPLY_PANE_POPUP_ID,
        crate::adapters::ui::popup::kinds::preset_apply::pane_popup_target_alive,
    ),
];

/// 인스턴스 데이터로 작용 대상 생존을 판정한다.
type InstanceTargetAlive = fn(
    &crate::adapters::ui::popup::PopupPayload,
    &crate::runtime::engine::engine_read::EngineRead<'_>,
) -> bool;

/// 인스턴스마다 작용 대상이 다른 팝업과 그 대상 생존 판정. 대상은 인스턴스 데이터에 있다.
const INSTANCE_TARGET_CHECKS: [(crate::adapters::ui::popup::PopupId, InstanceTargetAlive); 3] = [
    (
        crate::adapters::ui::menus::rename_popup::RENAME_POPUP_ID,
        crate::adapters::ui::menus::dialog::rename_popup_target_alive,
    ),
    (
        crate::adapters::ui::popup::kinds::confirm_force_detach_workspace::CONFIRM_FORCE_DETACH_WORKSPACE_POPUP_ID,
        crate::adapters::ui::popup::kinds::confirm_force_detach_workspace::target_alive,
    ),
    (
        crate::adapters::ui::popup::kinds::confirm_close_remote::CONFIRM_CLOSE_REMOTE_POPUP_ID,
        crate::adapters::ui::popup::kinds::confirm_close_remote::target_alive,
    ),
];

/// 범위 대상이나 작용 대상이 사라진 열린 팝업을 닫는다. 매 프레임 그리기 전에 돈다.
/// 닫힌 팝업은 closed_queue에 들어가 같은 프레임의 on_close 훅이 대상·대기 상태를 비운다.
fn close_orphans(
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
) {
    let window = state.window_key.get();
    state.popups.refresh_layout(window, engine);
    state.popups.close_scope_orphans();
    let gone: Vec<crate::adapters::ui::popup::PopupId> = TARGET_CHECKS
        .iter()
        .filter(|(id, alive)| state.popups.is_open(id) && !alive(state, engine))
        .map(|(id, _)| *id)
        .collect();
    for id in gone {
        // intent-exempt: 작용 대상이 사라진 팝업의 수명 정리. 범위 고아 정리와 같은 단계이며 포커스·선택은 바꾸지 않는다.
        state.popups.close_with(id, PopupCloseReason::TargetGone);
    }
    let gone_instances: Vec<crate::adapters::ui::popup::PopupInstanceId> = INSTANCE_TARGET_CHECKS
        .iter()
        .flat_map(|(id, alive)| {
            state
                .popups
                .instances_of(id)
                .filter(|p| !alive(&p.payload, engine))
                .map(|p| p.instance)
        })
        .collect();
    for iid in gone_instances {
        // intent-exempt: 작용 대상이 사라진 팝업의 수명 정리. 범위 고아 정리와 같은 단계이며 포커스·선택은 바꾸지 않는다.
        state
            .popups
            .close_instance(iid, PopupCloseReason::TargetGone);
    }
}

/// 테스트에서 별도 정의 목록을 쓸 수 있도록 훅 조회 함수를 받는다.
fn drain_on_close_hooks_with_lookup(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    lookup: impl Fn(crate::adapters::ui::popup::PopupId) -> Option<PopupCloseHook>,
) {
    let mut round = 0u32;
    loop {
        let queue = state.popups.take_closed_queue();
        if queue.is_empty() {
            return;
        }
        round += 1;
        if round > ON_CLOSE_DRAIN_MAX_ROUNDS {
            tracing::warn!(
                "popup on_close hook drain exceeded {ON_CLOSE_DRAIN_MAX_ROUNDS} rounds — \
                 aborting (hooks may be closing each other in a loop)"
            );
            return;
        }
        for closed in queue {
            if let Some(hook) = lookup(closed.id) {
                hook(ctx, state, engine, &closed);
            }
        }
    }
}

/// 이번 프레임의 누름. winit 이 남긴 스냅샷(버튼·좌표·직전 포커스 노드)을 쓰고, 없으면(egui 입력에 직접 넣은
/// 누름) 처음 부른 때의 상태로 스냅샷을 찍어 남긴다. host·plugin 팝업이 같은 스냅샷 하나를 읽는다. 스냅샷은
/// 프레임 끝에 지운다(`egui_bridge`).
pub(crate) fn frame_press(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::core::CoreState,
    layout: Option<&crate::adapters::ui::LayoutContext>,
) -> Option<crate::adapters::ui::popup::key_input::route::RoutedPress> {
    use crate::adapters::ui::popup::key_input::route::RoutedPress;
    let (pos, button) = RoutedPress::egui_press(ctx)?;
    let snapshot = match state.press_snapshot {
        Some(snapshot) => snapshot,
        None => {
            let snapshot = state.take_press_snapshot(engine, pos, button);
            state.press_snapshot = Some(snapshot);
            snapshot
        }
    };
    Some(RoutedPress::from_snapshot(snapshot, layout))
}

/// 팝업 정의에 따라 그리고 닫기 훅을 처리한다. 오버레이와 같은 LayoutContext를 쓴다.
pub(crate) fn draw_popup_layer(
    ctx: &egui::Context,
    state: &mut MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    draw_ctx: &crate::adapters::ui::LayoutContext,
) {
    // intent-exempt: 저장된 원격 행의 연결 팝업은 연결 상태를 따라 매 프레임 열고 닫는다. 사용자 포커스는 옮기지 않는다.
    crate::adapters::ui::popup::kinds::remote_row::sync(state, engine, draw_ctx);
    sync_open_when(state, engine);
    crate::adapters::ui::overlays::modifier_hint_overlay::sync(ctx, state, engine);

    // intent-exempt: 매 프레임 번역·크기를 렌더링 전에 갱신한다. Intent 큐는 한 프레임 지연을 만든다.
    for def in crate::adapters::ui::popup::defs::all_defs() {
        let fixed_title = def
            .title_fn
            .is_none()
            .then(|| crate::i18n::t(def.title_key).to_string());
        // 제목·크기 함수는 `state`를 읽고 인스턴스는 `state.popups` 안에 있어 값을 먼저 모은다.
        let updates: Vec<(Option<String>, Option<egui::Vec2>)> = state
            .popups
            .entries_of(def.id)
            .map(|p| {
                (
                    def.title_fn.map(|f| f(state, engine, &p.payload)),
                    def.sizer.map(|f| f(state, engine, &p.payload)),
                )
            })
            .collect();
        for (p, (title, size)) in state.popups.entries_of_mut(def.id).zip(updates) {
            match (title, &fixed_title) {
                (Some(t), _) => p.title = t,
                (None, Some(t)) => p.title.clone_from(t),
                (None, None) => {}
            }
            if let Some(sz) = size
                && !p.size_user_overridden
            {
                p.set_needed_size(sz);
            }
        }
    }

    // 바에서 연 도구 메뉴는 이번 패스의 항목 자리와 지금 크기로 다시 놓는다. 입력 판정보다 앞이다.
    crate::adapters::ui::chrome::sidebar::tools::follow_tools_anchor(ctx, state, engine.settings);
    // 알림 팝업은 단축키가 연 첫 패스에 자리를 정하고, 매 프레임 room(타이틀바 아래 창) 안에 둔다.
    crate::adapters::ui::notices::notification::follow_notifications(ctx, state);

    // intent-exempt: 범위 대상이나 작용 대상이 사라진 팝업의 수명 정리. 포커스·선택은 바꾸지 않는다.
    close_orphans(state, engine);

    // 이 프레임의 누름은 키 주인을 정하기 전에 읽는다. winit 이 남기지 않은 누름도 여기서 포커스 노드를 옮긴다.
    let press = frame_press(ctx, state, engine, Some(draw_ctx));

    // 키(Escape 포함)는 포커스 노드인 팝업 하나만 받는다. 이번 프레임 범위·표시 판정과 포커스 정규화 뒤 여기서
    // 한 번 정하고 host 본문과 plugin 렌더가 같은 값을 쓴다.
    state.popups.prepare_frame_for_draw(ctx, Some(draw_ctx));
    state.refresh_plugin_key_candidates(Some(draw_ctx));
    state.normalize_focus(engine);
    state.decide_frame_key_owner(Some(draw_ctx));
    // 그리기가 이 몫의 노드를 확정하는 자리다. 키 없는 몫도 여기서 정한 노드를 패스 출력과 함께 운반한다.
    state.closed_segment_focus = Some(state.pass_focus_node(engine));

    let notice = state.pass_notice();
    state.popups.set_pass_notice(notice);
    let mut popups = std::mem::replace(&mut state.popups, crate::adapters::ui::PopupManager::new());

    // content_fn이 state를 가변 대여하므로 plugin 팝업 영역(상자와 덮는 범위)을 미리 복사한다.
    let plugin_occluders: Vec<crate::adapters::ui::popup::key_input::occlusion::Occluder> =
        state.popup_paint.plugin.regions().copied().collect();

    state.restore_notices.drawn = None;
    let mut draw_result = popups.draw_routed(
        ctx,
        &mut |cx, ui| {
            // 창의 메뉴 슬롯만 넘긴다. 본문은 창 상태나 엔진을 직접 받지 않는다.
            if cx.id == crate::adapters::ui::menus::fallback_menu::ID {
                return state
                    .dialogs
                    .fallback_menu
                    .as_mut()
                    .map_or(super::PopupAction::Close, |menu| {
                        menu.draw(ui, &mut cx.keys, cx.instance)
                    });
            }
            if let Some(def) = crate::adapters::ui::popup::defs::find(cx.id) {
                (def.draw_fn)(ui, state, engine, cx)
            } else {
                crate::adapters::ui::PopupAction::None
            }
        },
        Some(draw_ctx),
        &EditBindings::from_settings(&engine.settings.keybindings),
        &plugin_occluders,
        press.as_ref(),
    );
    // 타이틀바가 이 패스의 첫 draw에서 비운 값에 더한다. 창 가장자리 누름과 커서가 함께 읽는다.
    state.resize_edge_widget_hovered |= draw_result.resize_grip_hovered;
    if let Some(snapshot) = &mut state.press_snapshot
        && let Some(blocker) = draw_result.press_occluder
    {
        snapshot.occluder = Some(blocker);
    }
    let mut dispatch_closed: Vec<(PopupInstanceId, PopupCloseReason)> = Vec::new();
    let mut dispatch_unfocused: Vec<PopupInstanceId> = Vec::new();
    for (iid, action) in std::mem::take(&mut draw_result.actions) {
        match action {
            crate::adapters::ui::PopupAction::Close => {
                dispatch_closed.push((iid, PopupCloseReason::Content))
            }
            crate::adapters::ui::PopupAction::CloseBy(reason) => {
                dispatch_closed.push((iid, reason))
            }
            crate::adapters::ui::PopupAction::ReleaseFocus => dispatch_unfocused.push(iid),
            crate::adapters::ui::PopupAction::None => {}
        }
    }

    state.popup_paint.host.covers = draw_result.covers;
    // egui_bridge가 최종 레이어 순서를 정할 때 사용한다.
    state.popup_layers = draw_result.layers;
    state.popup_paint.host.boxes = draw_result.hit_rects;
    state.popup_paint.host_outline_scopes =
        crate::adapters::ui::notices::restore_notice::outline_scopes(&popups, ctx.viewport_rect());
    // 대상 목록은 host 팝업이 먼저 채우고 plugin 팝업·드롭다운이 뒤에 더한다.
    state
        .webview_overlay
        .targets
        .extend(draw_result.overlay_targets);

    state.popups = popups;
    state.restore_notices.column = match (draw_result.column_rect, state.restore_notices.drawn) {
        (Some(stacked), Some(drawn)) => Some(stacked.union(drawn)),
        (stacked, drawn) => stacked.or(drawn),
    };
    crate::adapters::ui::overlays::modifier_hint_overlay::persist_released(
        state,
        &draw_result.released,
    );
    for iid in dispatch_unfocused {
        state.popups.set_instance_focused(iid, false);
    }

    // 무대는 별도 콘텐츠이며 원본 팝업은 열린 채 아래에 남는다.
    if let Some(stage) = draw_result.fullscreen_requested {
        if state.open_fullscreen_stage(stage) {
            // 렌더링 시작 뒤 무대 상태가 바뀌었으므로 표시할 다음 프레임을 요청한다.
            ctx.request_repaint();
        } else {
            tracing::warn!("popup fullscreen button targets unknown stage '{stage}'");
        }
    }

    // 팝업 자체 닫기는 Intent를 거치지 않고 즉시 처리한다. 그리기가 닫은 인스턴스는 이미 닫혔다.
    for (iid, reason) in dispatch_closed {
        crate::input::tree::dispatch::close_popup(
            state,
            super::key_input::focus::PopupNode::Host(iid),
            reason,
        );
    }

    drain_on_close_hooks(ctx, state, engine);
    // 닫힌 인스턴스의 egui 포커스와 창 하한은 메인 창 패스 끝(plugin 팝업을 그린 뒤)이 한 번에 정한다.
}

#[cfg(test)]
mod on_close_drain_tests {
    use super::*;
    use crate::adapters::ui::popup::ClosedPopup;
    use crate::state::tests::test_state;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn ctx() -> egui::Context {
        tasty_egui_theme::new_context()
    }

    /// 실제 정의 목록 대신 테스트용 조회 함수를 넣어 닫기 반복·상한을 검사한다.
    type Lookup = HashMap<crate::adapters::ui::popup::PopupId, PopupCloseHook>;

    fn lookup_from(
        map: Lookup,
    ) -> impl Fn(crate::adapters::ui::popup::PopupId) -> Option<PopupCloseHook> {
        move |id| map.get(id).copied()
    }

    static PLAIN_HOOK_FIRES: AtomicU32 = AtomicU32::new(0);
    fn plain_hook(
        _ctx: &egui::Context,
        _state: &mut MainViewState,
        _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
        _closed: &ClosedPopup,
    ) {
        PLAIN_HOOK_FIRES.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn drain_fires_hook_once_for_queued_close() {
        PLAIN_HOOK_FIRES.store(0, Ordering::SeqCst);
        let (mut state, mut engine_session) = test_state();
        let engine = engine_session.borrow_mut();
        state
            .popups
            .open("notifications", tasty_model::popup_kind::PopupScope::Window); // close() 는 open 이었던 popup 만 큐에 push.
        state.popups.close("notifications");

        let mut map: Lookup = HashMap::new();
        map.insert("notifications", plain_hook);
        drain_on_close_hooks_with_lookup(&ctx(), &mut state, &engine.read(), lookup_from(map));

        assert_eq!(PLAIN_HOOK_FIRES.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn reentrant_close_from_hook_fires_the_other_hook() {
        static A_FIRES: AtomicU32 = AtomicU32::new(0);
        static B_FIRES: AtomicU32 = AtomicU32::new(0);
        A_FIRES.store(0, Ordering::SeqCst);
        B_FIRES.store(0, Ordering::SeqCst);

        fn hook_a(
            _ctx: &egui::Context,
            state: &mut MainViewState,
            _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
            _closed: &ClosedPopup,
        ) {
            A_FIRES.fetch_add(1, Ordering::SeqCst);
            state.popups.close("search_bar");
        }
        fn hook_b(
            _ctx: &egui::Context,
            _state: &mut MainViewState,
            _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
            _closed: &ClosedPopup,
        ) {
            B_FIRES.fetch_add(1, Ordering::SeqCst);
        }

        let (mut state, mut engine_session) = test_state();
        let engine = engine_session.borrow_mut();
        state
            .popups
            .open("search_bar", tasty_model::popup_kind::PopupScope::Window); // hook_a 가 닫을 대상 — 먼저 열어둬야 close() 가 큐에 push.
        state
            .popups
            .open("notifications", tasty_model::popup_kind::PopupScope::Window); // 최초 트리거 대상도 open 이어야 close() 가 큐에 push.
        state.popups.close("notifications"); // 최초 트리거.

        let mut map: Lookup = HashMap::new();
        map.insert("notifications", hook_a);
        map.insert("search_bar", hook_b);
        drain_on_close_hooks_with_lookup(&ctx(), &mut state, &engine.read(), lookup_from(map));

        assert_eq!(A_FIRES.load(Ordering::SeqCst), 1);
        assert_eq!(B_FIRES.load(Ordering::SeqCst), 1);
    }

    /// 훅이 자기 자신을 매 라운드 재오픈+재닫음하면 무한 재진입이 되므로,
    /// `ON_CLOSE_DRAIN_MAX_ROUNDS` 를 넘기면 경고 후 중단해야 한다(무한루프 방지).
    #[test]
    fn self_reopening_hook_is_capped_by_max_rounds() {
        static LOOP_FIRES: AtomicU32 = AtomicU32::new(0);
        LOOP_FIRES.store(0, Ordering::SeqCst);

        fn looping_hook(
            _ctx: &egui::Context,
            state: &mut MainViewState,
            _engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
            _closed: &ClosedPopup,
        ) {
            LOOP_FIRES.fetch_add(1, Ordering::SeqCst);
            state
                .popups
                .open("notifications", tasty_model::popup_kind::PopupScope::Window);
            state.popups.close("notifications");
        }

        let (mut state, mut engine_session) = test_state();
        let engine = engine_session.borrow_mut();
        state
            .popups
            .open("notifications", tasty_model::popup_kind::PopupScope::Window); // close() 는 open 이었던 popup 만 큐에 push.
        state.popups.close("notifications"); // 최초 트리거 — 1라운드째 큐에 이미 있음.

        let mut map: Lookup = HashMap::new();
        map.insert("notifications", looping_hook);
        drain_on_close_hooks_with_lookup(&ctx(), &mut state, &engine.read(), lookup_from(map));

        assert_eq!(LOOP_FIRES.load(Ordering::SeqCst), ON_CLOSE_DRAIN_MAX_ROUNDS);
        // 상한을 넘긴 마지막 배치는 이미 큐에서 꺼냈으며 다시 넣지 않는다.
        assert!(state.popups.take_closed_ids().is_empty());
    }
}

#[cfg(test)]
#[path = "tests/frame_orphan_tests.rs"]
mod orphan_tests;
