//! 창이 키를 egui·터미널로 보내는 두 게이트가 시험이 밟는 판정 함수를 그대로 쓰는지 확인한다. 팝업 시험
//! (`adapters::ui::popup::window_key_gate_tests`)은 창 없이 같은 함수(단계 4 `key_nodes::window_key_decision` 뒤
//! `window_feeds_key`, `apply_escape_decision`, `window_holds_terminal_keys`)로 키를 보낸다. 판정 함수 안의 변이는 그 장면 시험이 잡는다. 호출부가 그 함수를
//! 거치지 않고 키를 보내는 우회는 장면 시험이 보지 못하므로 호출부의 모양을 여기서 고정한다.
//!
//! 잡지 못하는 것: 호출부 앞에 같은 키를 다른 길로 egui·PTY 에 보내는 코드를 더하는 것(첫 게이트만 본다).

use super::{fn_body, repo_root, strip_comments};
use crate::local_path::LocalPathExt as _;

fn read(rel: &str) -> String {
    strip_comments(
        &std::fs::read_to_string(repo_root().join_local(rel))
            .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
            .replace("\r\n", "\n"),
    )
}

fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn at(body: &str, needle: &str, what: &str) -> usize {
    assert_eq!(
        body.matches(needle).count(),
        1,
        "{what}: `{needle}` 이 하나가 아니다"
    );
    body.find(needle).unwrap_or_default()
}

/// egui 전달 게이트: `feed_egui_keyboard` 는 egui 로 보내기 전에 `window_feeds_key`(단계 4 판정을 받은 K9 게이트)의
/// 결과로만 돌아간다.
#[test]
fn the_egui_feed_goes_through_the_window_feed_gate() {
    let src = read("src/view/main.rs");
    let body = squeeze(&fn_body(&src, "fn feed_egui_keyboard(").expect("feed_egui_keyboard"));
    let gate = at(
        &body,
        "letfed=self.state.window_feeds_key(self.key_decision,egui_surface,binds);",
        "egui 전달 게이트",
    );
    at(
        &body,
        "letSome(bound)=fedelse{self.note_unfed_key(event);return(false,false);};",
        "게이트 결과로 돌아가기",
    );
    let feed = at(
        &body,
        "self.base.gpu.handle_egui_event(",
        "egui 로 보내는 호출",
    );
    assert!(gate < feed, "egui 로 보낸 뒤에 게이트를 본다");
    at(
        &body,
        "letbinds=matches!(event,WindowEvent::KeyboardInput{..}|WindowEvent::Ime(_));",
        "키 주인을 묶는 키 종류",
    );
    assert_eq!(
        body.matches("return(false,false)").count(),
        1,
        "egui 전달 게이트 말고 보내지 않고 돌아가는 갈래가 생겼다. 시험이 보는 게이트가 하나가 아니다"
    );
}

/// 터미널 게이트: `handle_keyboard_input` 은 Esc 를 창의 Esc 처리로 보낸 뒤 경로 키면 단계 4 수신자가 egui 수신자일
/// 때, 지금 경로로 남는 사건이면 `window_holds_terminal_keys` 가 참일 때 터미널로 보내지 않는다.
#[test]
fn the_terminal_goes_through_the_window_hold_gate() {
    let src = read("src/view/main/keyboard.rs");
    let body = squeeze(&fn_body(&src, "fn handle_keyboard_input(").expect("handle_keyboard_input"));
    let escape = at(
        &body,
        "ifself.apply_escape_key_event(event){return;}",
        "Esc 처리",
    );
    let hold = at(
        &body,
        "letoverlay_open=self.state.window_key_holds_terminal(self.key_decision);",
        "터미널 게이트",
    );
    // 지금 경로로 남는 사건은 게이트가 참이면 갈래 판정(`input_destination`)이 오버레이 갈래로 멈춘다. 경로 키는 단계 4
    // 수신자의 surface 갈래다. 갈래 모양은 `source_guards::input_destination_call_sites` 가 본다.
    let deliver = at(&body, "MainView::deliver_key(", "settled target");
    assert!(escape < hold && hold < deliver);
    let port = squeeze(&fn_body(&src, "fn focused_destination(").unwrap());
    at(
        &port,
        "self.view.state.input_destination(self.engine,overlay)",
        "focused hold gate",
    );
    let native = read("crates/tasty-view/src/surface_key.rs");
    let route = squeeze(&fn_body(&native, "fn deliver_key(").unwrap());
    at(&route, "InputDestination::Overlay=>return,", "overlay stop");
    at(
        &route,
        "InputDestination::Terminal(id)=>port.terminal(id,event)",
        "terminal receiver",
    );
    let consume =
        squeeze(&fn_body(&src, "fn apply_escape_key_event(").expect("apply_escape_key_event"));
    at(
        &consume,
        "letescape_held=self.base.gpu.egui_escape_held();",
        "창의 Esc 처리가 직전 egui 패스의 Escape 눌림 상태를 넘긴다",
    );
    // egui-winit 은 반복 값을 버린다. 이 호출이 없으면 누르고 있는 Esc 가 모두 새 누름이 된다.
    let repeat = at(
        &consume,
        "ifself.escape_fed{crate::adapters::ui::popup::body_keys::note_os_repeat(self.base.gpu.egui_input_events_mut(),event.repeat,);}",
        "창의 Esc 처리가 OS 사건의 반복 값을 싣는다",
    );
    let apply = at(
        &consume,
        ".apply_escape_key(&value,self.key_decision,self.escape_fed,self.base.gpu.egui_input_events_mut(),escape_held,)",
        "창의 Esc 처리가 사건 시점 수신자와 단계 8 적재 결과로 Esc 를 적용한다",
    );
    assert!(repeat < apply, "Esc 를 넘긴 뒤에 반복 값을 싣는다");
    let feed =
        squeeze(&fn_body(&read("src/view/main.rs"), "fn feed_egui_keyboard(").expect("feed"));
    let mark = at(
        &feed,
        "self.state.mark_escape_segment(fed.is_some(),bare_escape);",
        "단계 8 뒤 경계",
    );
    let note = at(
        &feed,
        "self.escape_fed=fed.is_some()&&bare_escape;",
        "단계 8 적재 결과를 단계 11 에 남긴다",
    );
    assert!(mark < note, "뒤 경계 → 적재 결과 순서가 아니다");
}

/// 설정 열기 요청 래치 노드가 받은 누름은 단계 11 맨 앞(`end_key_at_settings_latch`)에서 끝나 무대·더블탭·
/// Esc·단축키·끝 목적지 단계보다 앞이다. 단계 11 은 GPU 가 있는 `MainView` 라 시험 대역이 없어 부르는 순서를 본다.
/// 래치 끝 판정 자체(Esc 는 취소, 다른 키는 끝남)는 `key_nodes_tests` 의 상태 시험이 본다.
#[test]
fn a_double_tap_during_the_settings_latch_does_nothing() {
    let src = read("src/view/main/keyboard.rs");
    let body = squeeze(&fn_body(&src, "fn handle_keyboard_input(").expect("handle_keyboard_input"));
    let latch = at(
        &body,
        "latched=self.state.end_key_at_settings_latch(&value,self.key_decision,self.escape_fed,self.base.gpu.egui_input_events_mut(),escape_held,);latched},);iflatched{self.mark_dirty();}ifends{return;}",
        "래치 노드에서 끝",
    );
    for then in [
        "self.try_consume_fullscreen_stage_key(engine,event)",
        "self.try_consume_double_tap_key(engine)",
        "self.apply_escape_key_event(event)",
        "MainView::deliver_key(",
    ] {
        let at_then = at(&body, then, "래치 뒤 단계");
        assert!(latch < at_then, "래치 끝이 `{then}` 보다 뒤에 있다");
    }
}

/// native WebView 가 넘긴 키: `pump_webview_key_events` 는 키를 따로 모으지 않고 창마다 native 입력 대기열 소비
/// (`consume_webview_focus_requests` → `consume_native_inputs`)로만 처리한다. 그 루프는 전달 키마다 처리 → 포커스 열기
/// 적용 → 결과 알림 순서로 돈다. 제품 소비자(`App`)의 적용은 winit 키와 같은 `apply_user_focus_opens` 다. 순서 자체는
/// `app::webview_keys` 의 소비 순서 시험과 `host_api::webview::keys::native_order_tests` 가 잰다. 이 가드는 펌프가 루프를
/// 거치지 않고 키를 처리하거나 제품 소비자의 적용이 다른 함수로 바뀌는 우회를 잡는다.
#[test]
fn forwarded_webview_keys_are_consumed_through_the_consumer_loop() {
    let src = read("src/app/webview_keys.rs");
    let pump = squeeze(&fn_body(&src, "fn pump_webview_key_events(").expect("pump"));
    at(&pump, "self.consume_webview_focus_requests();", "소비 루프");
    assert!(
        !pump.contains("dispatch_forwarded_webview_key(")
            && !pump.contains("finish_forwarded_webview_key(")
            && !pump.contains("take_inputs("),
        "펌프가 소비 루프 밖에서 키를 처리한다"
    );
    let drain =
        squeeze(&fn_body(&src, "pub(crate) fn consume_webview_focus_requests(").expect("drain"));
    at(
        &drain,
        "consume_native_inputs(self,id);",
        "창마다 소비 루프",
    );
    let consume = squeeze(&fn_body(&src, "fn consume_native_inputs(").expect("consume"));
    // 사본 상한으로 버린 키는 처리 콜백 없이, 처리하는 동안 밀려난 키는 처리 뒤 결과 대신 사본만 지운다(결과 알림은
    // 붙잡은 key-up 을 낸다).
    at(
        &consume,
        "ifconsumer.forward_blocked(id,key_id){consumer.discard(id,surface_id,key_id);continue;}letoutcome=dispatch_and_apply(consumer,id,*ev);ifconsumer.forward_blocked(id,key_id){consumer.discard(id,surface_id,key_id);}else{consumer.finish(id,surface_id,key_id,outcome);}",
        "전달 키: 막힌 키는 버림, 나머지는 처리·적용 뒤 처리 중 막혔으면 버림, 아니면 결과 알림",
    );
    let one = squeeze(&fn_body(&src, "fn dispatch_and_apply(").expect("dispatch_and_apply"));
    assert_eq!(
        one,
        "{letoutcome=consumer.dispatch(id,ev);consumer.apply_focus_opens(id);consumer.publish_key_holder(id);outcome}",
        "처리 → 포커스 열기 적용 → 키 쥘 곳 게시 순서가 아니다"
    );
    // 대역 소비자(시험 모듈)와 trait 선언에도 같은 이름이 있으므로 제품 소비자 impl 만 잘라 읽는다.
    let start = src
        .find("impl ForwardedKeyConsumer for App")
        .expect("제품 소비자");
    let end = start
        + src[start..]
            .find("pub(crate) enum ForwardedKeyOutcome")
            .expect("결과 형");
    let consumer = &src[start..end];
    let applies = squeeze(&fn_body(consumer, "fn apply_focus_opens(").expect("apply"));
    assert_eq!(applies, "{self.apply_user_focus_opens(id);}");
    let dispatches = squeeze(&fn_body(consumer, "fn dispatch(").expect("dispatch"));
    assert_eq!(dispatches, "{self.dispatch_forwarded_webview_key(id,ev)}");
    let blocked = squeeze(&fn_body(consumer, "fn forward_blocked(").expect("forward_blocked"));
    assert_eq!(
        blocked,
        "{self.view.views.get(&id).and_then(|w|w.as_main()).is_some_and(|main|main.webview_key_bridge.forward_blocked(key_id))}"
    );
    let discards = squeeze(&fn_body(consumer, "fn discard(").expect("discard"));
    assert_eq!(
        discards,
        "{self.discard_forwarded_webview_key(id,surface_id,key_id);}"
    );
    let discard = squeeze(
        &fn_body(&src, "fn discard_forwarded_webview_key(").expect("discard_forwarded_webview_key"),
    );
    // 누름 장부 버림 → 그 view 의 사본 버림 순서이고 결과는 알리지 않는다. 본문 전체를 고정해 WebView 조회 갈래에
    // 조건을 더하거나 호출을 바꾸면 실패한다.
    assert_eq!(
        discard,
        "{letSome(main)=self.view.views.get(&id).and_then(|w|w.as_main())else{return;};main.webview_key_bridge.forward_discarded(key_id);ifletSome(webview)=main.webviews.get(&surface_id){webview.discard_forwarded_key(key_id);}}",
        "누름 장부 버림 → 사본 버림(결과 알림 없음)"
    );
    let finishes = squeeze(&fn_body(consumer, "fn finish(").expect("finish"));
    assert_eq!(
        finishes,
        "{self.finish_forwarded_webview_key(id,surface_id,key_id,outcome);}"
    );
}

/// 조기 적용의 host·plugin 경로. 키 하나를 처리한 뒤 `App::apply_user_focus_opens` 에서 host Ui 요청이
/// `intent::popup::handle` 에, plugin 팝업 열기가 `open_pending_popups` 에 닿기까지 지나는 App 디스패치 함수
/// (`apply_user_focus_opens` ~ `EngineScanMut::resolve`, `dispatch_pending_popup_opens`)마다 둘 중 하나다. 공유: 제품 상태
/// 시험(`app::webview_keys::state_tests`)이 같은 함수를 `view` 없이 부르고, 그 범위의 동작을 시험이 단정한다. 본문 고정:
/// 지금 상태 시험이 부르지 않는 함수이고, 이 가드가 공백을 뺀 본문 전체를 비교한다(조건·기본값·호출을 바꾸면 실패).
///
/// | 함수 | 방식 |
/// |---|---|
/// | `App::apply_user_focus_opens` | 본문 고정 |
/// | `MainViewState::user_focus_open_queued` | 공유 |
/// | `App::dispatch_pending_intents` | 본문 고정 |
/// | `App::drain_pending_batches` | 본문 고정 |
/// | `EngineRegistry::of_window` | 본문 고정 |
/// | `MainViewState::take_pending_intents` | 공유 |
/// | `App::process_state_batches` | 본문 고정 |
/// | `EngineScanMut::resolve` | 본문 고정 |
/// | `EngineRegistry::resolve_root` | 본문 고정(`resolve`가 고르는 창·parked 루트) |
/// | `dispatch_state_intents` | 공유 |
/// | `App::classify_intent` | 공유(`dispatch_state_intents` 안) |
/// | `App::dispatch_one_intent` | 공유(`dispatch_state_intents` 안) |
/// | `intent::popup::handle` | 공유 |
/// | `App::dispatch_pending_popup_opens` | 본문 고정 |
/// | `open_pending_popups` | 공유 |
///
/// 이 표 밖: engine 접근 공용 함수(`EngineScanMut::from_fields`·`split`·`sessions`, `EngineRegistry::split_by_id`), View
/// 다운캐스트(`View::as_main`·`as_main_mut`), 공유 즉시 처리기의 `view` 가 Some 인 갈래(시험 창은 `ViewBase` 가 없어 None 을
/// 넘긴다)는 이 가드도 상태 시험도 보지 않는다. parked 세션(`drain_pending_batches` 의 parked 반복,
/// `parked_sessions_with_ids`)과 Domain 요청 처리(`run_domain_cascade`)는 R3 경로 밖이다.
#[test]
fn early_focus_opens_reach_the_handlers_the_state_test_calls() {
    let pinned = [
        (
            "src/app/edit_key_replay.rs",
            "fn apply_user_focus_opens(",
            "{letqueued=self.view.views.get(&id).and_then(|view|view.as_main()).is_some_and(|main|{main.state.user_focus_open_queued(self.plugin_manager.as_ref())});ifqueued{self.dispatch_pending_intents();self.dispatch_pending_popup_opens();}}",
        ),
        (
            "src/app/dispatch/intents.rs",
            "fn dispatch_pending_intents(",
            "{letbatches=self.drain_pending_batches();letmutdomain_batch:Vec<(crate::app::dispatch_domain::DispatchSource,crate::intent::DispatchedIntent,)>=Vec::new();self.process_state_batches(batches,&mutdomain_batch);self.run_domain_cascade(domain_batch);self.refresh_approval_presentations();#[cfg(feature=\"gui\")]self.redraw_windows_for_shared_lists();}",
        ),
        (
            "src/app/dispatch/intents.rs",
            "fn drain_pending_batches(",
            "{letmutwindowed=Vec::new();for(wid,w)inself.view.views.iter_mut(){ifletSome(main)=w.as_main_mut(){ifmain.state.close_frame_pending&&self.state.shutdown.is_none()&&!main.state.user_focus_open_queued(self.plugin_manager.as_ref())&&main.base.state.repaint.holds_mixed_frame(std::time::Instant::now()){continue;}letbatch=main.state.take_pending_intents();if!batch.is_empty(){windowed.push((*wid,batch));}}}letmutbatches:Vec<_>=windowed.into_iter().filter_map(|(wid,batch)|self.engines.of_window(wid).map(|id|(id,batch))).collect();for(id,s,_)inself.engines_mut().parked_sessions_with_ids(){letbatch=s.take_pending_intents();if!batch.is_empty(){batches.push((id,batch));}}batches}",
        ),
        (
            "src/app/engine_registry.rs",
            "fn of_window(",
            "{self.sessions.windows.get(&wid).map(|session|session.id)}",
        ),
        (
            "src/app/dispatch/intents.rs",
            "fn process_state_batches(",
            "{for(id,batch)inbatches{letcore=&mutself.services;letSome(DispatchCtx{state,mutengine,view,..})=engines_mut!(self).resolve(id)else{continue;};letdomain=dispatch_state_intents(core,state,&mutengine,batch,self.plugin_manager.as_ref(),view.as_deref(),);domain_batch.extend(domain.into_iter().map(|intent|{(crate::app::dispatch_domain::DispatchSource::Engine(id),intent,)}));ifletSome(view)=view{view.mark_dirty();}}}",
        ),
        (
            "src/app/window_access.rs",
            "fn resolve(self, id: EngineId)",
            "{matchself.engines.resolve_root(id)?{ResolvedRoot::Window(wid,engine)=>{letMainView{state,base,..}=self.views.get_mut(&wid)?.as_main_mut()?;Some(DispatchCtx{state,engine,view:Some(base),})}ResolvedRoot::Parked(state,engine)=>Some(DispatchCtx{state,engine,view:None,}),}}",
        ),
        (
            "src/app/engine_registry.rs",
            "fn resolve_root(",
            "{lettarget=self.root_of(id).filter(|root|matches!(root,RootId::Window(_)|RootId::Parked(_)));forsessioninself.all_sessions_mut(){iftarget.is_none()||session.id!=id{session.borrow_mut();}}matchtarget?{RootId::Window(wid)=>{letsession=self.sessions.windows.get_mut(&wid)?;Some(ResolvedRoot::Window(wid,session.borrow_mut()))}RootId::Parked(_)=>{let(state,session)=self.parked_session_mut(id)?;Some(ResolvedRoot::Parked(state,session))}RootId::Pending(_)|RootId::Retiring(_)|RootId::Unreturned=>None,}}",
        ),
        (
            "src/app/engine_registry.rs",
            "fn parked_session_mut(",
            "{let(view,session)=self.views.parked_pairs_mut(&mutself.sessions.parked).find(|(_,session)|session.id==id)?;Some((view,session.borrow_mut()))}",
        ),
        (
            "src/app/dispatch/popup_opens.rs",
            "fn dispatch_pending_popup_opens(",
            "{open_pending_popups(self.plugin_manager.as_mut(),crate::app::window_access::engines_mut!(self).sessions(),);}",
        ),
    ];
    for (path, signature, expected) in pinned {
        let body = squeeze(
            &fn_body(&read(path), signature).unwrap_or_else(|| panic!("{path} {signature}")),
        );
        assert_eq!(
            body, expected,
            "{path} 의 `{signature}` 본문이 바뀌었다. 조기 적용 경로의 동작을 상태 시험이 다시 보도록 공유하거나 이 표를 함께 고친다"
        );
    }
}

/// native WebView 가 넘긴 키의 제품 디스패치는 제품 상태 시험(`app::webview_keys::state_tests`)이 부르는 창 단계를 같은
/// 수신 페이지와 게이트를 먼저 확인하고 입력 당시 후보를 순회한다. 같은 대상이 plugin과 host 실행까지 전달돼야 한다.
#[test]
fn forwarded_webview_keys_go_through_the_window_steps_the_state_test_calls() {
    let src = read("src/app/webview_keys.rs");
    let dispatch = squeeze(
        &fn_body(&src, "fn dispatch_forwarded_webview_key(")
            .expect("dispatch_forwarded_webview_key"),
    );
    let steps = [
        (
            "if!crate::app::webview_sync::webview_binding_current(&main.webviews,&main.webview_runtime,&engine.as_ref(),ev.surface_id,){returnForwardedKeyOutcome::Gated;}",
            "binding 검사(P3b)",
        ),
        (
            "forwarded_key_target(&mutmain.state,&engine,modal_active,ev.surface_id)",
            "수신 게이트",
        ),
        ("forcandidateinev.commands.ordered()", "입력 당시 후보 순서"),
        (
            "run_forwarded_plugin_binding(&mutmain.state,&engine,self.plugin_manager.as_mut(),scope,command,target,)",
            "결속된 플러그인 명령과 대상",
        ),
        (
            "native_refresh_outcome(&mutmain.state,&engine.read(),&ev)",
            "받은 페이지 새로고침",
        ),
        (
            "main.handle_received_shortcut(&engine.read(),&ev,&target,level)",
            "받은 노드의 호스트 단축키",
        ),
    ];
    let mut last = 0;
    for (needle, what) in steps {
        let pos = at(&dispatch, needle, what);
        assert!(last <= pos, "{what} 의 순서가 바뀌었다");
        last = pos;
    }
    let finish = squeeze(
        &fn_body(&src, "fn finish_forwarded_webview_key(").expect("finish_forwarded_webview_key"),
    );
    // 결과는 누름 장부에 먼저 적고(WebView 가 사라졌어도) 그 뒤 WebView 에 알린다.
    let book = at(
        &finish,
        "main.webview_key_bridge.forward_settled(key_id,outcome.resends_to_page());",
        "누름 장부 결과",
    );
    let resend = at(
        &finish,
        "webview.finish_forwarded_key(key_id,outcome.resends_to_page());",
        "재전송 판정",
    );
    assert!(book < resend, "누름 장부 결과가 WebView 결과보다 늦다");
    assert!(
        !finish[..book].contains("main.webviews.get("),
        "누름 장부 결과가 WebView 조회 안에 있다"
    );
    assert!(!dispatch.contains("command_target_for_surface("));
    let bridge = read("src/host_api/webview/keys.rs");
    let forward = squeeze(&fn_body(&bridge, "fn forward_key(").expect("forward_key"));
    at(
        &forward,
        "self.captured_commands(surface_id,&key,mods)?",
        "입력 단계에서 후보 결속",
    );
    let main = read("src/view/main.rs");
    let window = squeeze(&fn_body(&main, "fn prepare_key_event(").expect("prepare_key_event"));
    at(&window, "PreparedKey::capture(", "창 키의 사건 경로");
    at(
        &window,
        "WindowPluginBindings::for_path(",
        "같은 경로의 plugin 바인딩",
    );
    let received = squeeze(
        &fn_body(
            &read("src/adapters/ui/input/shortcuts/dispatch.rs"),
            "fn run_keybinding_shortcuts(",
        )
        .expect("run_keybinding_shortcuts"),
    );
    at(
        &received,
        "if!Self::handle_keybinding_shortcuts(",
        "내장 단축키 단계",
    );
}
