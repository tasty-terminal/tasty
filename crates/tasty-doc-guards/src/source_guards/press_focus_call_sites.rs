//! 누름이 포커스 노드를 정하는 자리(J6)가 창의 누름 경로와 debug 포인터 주입에서 같은 함수를 거치는지 확인한다.
//! 포커스 노드를 옮기는 판정(`MainViewState::take_press_snapshot`)과 입력 끊기(`MainViewState::cut_key_frame`)의 동작은
//! 장면 시험(`adapters::ui::popup::route::tests::repro`)이 그 함수를 직접 불러 잰다. 창 호출부가 그 함수를 부르지
//! 않으면 장면 시험은 보지 못하므로 호출부의 모양을 여기서 고정한다.
//!
//! 잡지 못하는 것: 호출부가 함수를 부르되 결과를 버리는 다른 길을 더하는 것, 창 밖 별도 창의 누름 경로.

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

/// 창의 누름·키: 사건을 처리하기 전에(egui 전달·누름 스냅샷보다 먼저) 입력 몫을 끊고, 누름 처리가
/// 누름 스냅샷 함수로 포커스 노드를 옮겨 그 프레임에 남긴다. 말풍선 키보드 포커스도 그 함수가 끈다. 수식키 없는 Esc 누름은 자기 몫을 갖고(조건 8), egui 에
/// 실은 그 Esc 가 몫을 끝낸다는 표시는 egui 게이트를 지난 뒤에만 남긴다(뒤 경계).
#[test]
fn a_window_press_moves_the_focus_node_through_the_press_snapshot() {
    let src = read("src/view/main.rs");
    let cut = squeeze(&fn_body(&src, "fn cut_input_segment(").expect("cut_input_segment"));
    at(
        &cut,
        "WindowEvent::MouseInput{state:winit::event::ElementState::Pressed,..}=>Incoming::Press,WindowEvent::KeyboardInput{event:key,..}ifself.bare_escape_press(key)=>{Incoming::Escape}WindowEvent::KeyboardInput{..}|WindowEvent::Ime(_)=>Incoming::Key,_=>returnNone,",
        "끊을 사건",
    );
    at(
        &cut,
        "letcuts=match&held{Some((owner,_))=>self.state.cut_key_frame_at(engine,events,incoming,owner.node),None=>self.state.cut_key_frame(engine,events,incoming),};for_in0..cuts{self.base.gpu.cut_egui_input_here();}",
        "입력 끊기",
    );
    let feed = squeeze(&fn_body(&src, "fn feed_egui_keyboard(").expect("feed_egui_keyboard"));
    let gate = at(
        &feed,
        ".window_feeds_key(self.key_decision,egui_surface,binds)",
        "egui 게이트",
    );
    let mark = at(
        &feed,
        "self.state.mark_escape_segment(fed.is_some(),bare_escape);",
        "Esc 뒤 경계 표시",
    );
    assert!(gate < mark, "Esc 뒤 경계 표시가 egui 게이트보다 앞이다");
    // 단계 순서는 E0 함수(`run_key_event`)가 정하고, 단계마다 메인 창이 부르는 함수는 `MainKeySteps`에 있다.
    let handle = squeeze(&fn_body(&src, "fn handle_engine_event(").expect("handle_engine_event"));
    at(
        &handle,
        "tasty_view::main_view::MainView::handle_event(",
        "E0 함수 호출",
    );
    // App 이 적은 표지는 사건 입구에서 꺼내 그 사건에만 쓴다(다음 사건에 남지 않는다).
    at(
        &handle,
        "letkey_settled=std::mem::take(&mutself.key_settled);",
        "출발 노드 표지 꺼내기",
    );
    let order = squeeze(
        &fn_body(
            &read("crates/tasty-view/src/key_event.rs"),
            "fn run_key_event<",
        )
        .expect("run_key_event"),
    );
    let settle = at(&order, "steps.dispatch_node_input(&event)", "단계 3·5");
    let intercept = at(
        &order,
        "steps.intercepts_after_edit_judgment(&event)",
        "단계 7",
    );
    let feed = at(&order, "steps.feed_egui(&event,judged)", "단계 8");
    assert!(
        settle < intercept && intercept < feed,
        "E0 함수가 정규화·끊기 → 단계 7 → egui 전달 순서로 부르지 않는다"
    );
    let steps = read("crates/tasty-view/src/main_input.rs");
    let step = |name: &str| squeeze(&fn_body(&steps, name).unwrap_or_else(|| panic!("{name}")));
    // 단계 3~5 는 사건마다 한 번이다. App 이 plugin 단축키 단계 앞에서 정했으면(`MainView::key_settled`) 창은 그 결과를
    // 읽고, 아니면 같은 함수(`MainView::settle_key_event`)로 정한다. 그 함수는 정규화 → 끊기 → 수신자 순서다.
    at(
        &step("fn dispatch_node_input("),
        "if!self.settled{self.host.settle_key_event(event);}",
        "단계 3~5 한 번",
    );
    let prepare = squeeze(&fn_body(&src, "fn prepare_key_event(").expect("prepare_key_event"));
    let settle = squeeze(&fn_body(&src, "fn settle_key_event(").expect("settle_key_event"));
    let captured = at(
        &settle,
        "self.prepare_key_event(engine,event,None,&mutDefault::default())",
        "창의 경로 고정",
    );
    let resolved = at(&settle, "plan.resolve(", "창의 고정 경로 실행");
    assert!(captured < resolved);
    let normalize = at(
        &prepare,
        "self.state.normalize_focus(engine);",
        "키의 정규화",
    );
    let cut_at = at(
        &prepare,
        "self.cut_input_segment(engine,event);",
        "입력 끊기",
    );
    let decide = at(
        &prepare,
        "key_nodes::PreparedKey::capture(",
        "끊긴 몫의 수신자",
    );
    assert!(cut_at < decide, "끊기 → 수신자 순서가 아니다");
    // 말풍선 포커스를 끄는 누름 처리는 누름이 포커스를 정하는 한 함수에 있다(단계 7 에 없다).
    assert!(
        !step("fn intercepts_after_edit_judgment(").contains("tutorial"),
        "단계 7 이 튜토리얼 입력을 다시 가로챈다"
    );
    let focus = read("src/state/focus_node.rs");
    let take = squeeze(&fn_body(&focus, "fn take_press_snapshot(").expect("take_press_snapshot"));
    at(
        &take,
        "self.apply_press_target(core,target);",
        "누름 대상 전이",
    );
    // 창 누름과 native 본문 누름이 함께 쓰는 누름 대상 전이(`apply_press_target`)가 끄고 정규화한다.
    let target = squeeze(&fn_body(&focus, "fn apply_press_target(").expect("apply_press_target"));
    let off = at(
        &target,
        "self.tutorial.keyboard_focus=false;",
        "누름의 말풍선 포커스 끄기",
    );
    let renormalize = at(&target, "self.normalize_focus(core);", "누름 뒤 정규화");
    assert!(
        off < renormalize,
        "말풍선 포커스 끄기 → 정규화 순서가 아니다"
    );
    let feed = step("fn feed_egui(");
    let keys = at(&feed, ".feed_keyboard(", "키의 egui 전달");
    let other = at(
        &feed,
        "self.host.feed_pointer(event)",
        "키가 아닌 사건의 egui 전달",
    );
    assert!(
        normalize < cut_at && keys < other,
        "정규화 → 끊기, 키 → 키가 아닌 사건의 egui 전달 순서가 아니다"
    );
    let mouse = read("src/view/main/mouse.rs");
    let handle = squeeze(&fn_body(&mouse, "fn handle_mouse_input(").expect("handle_mouse_input"));
    let capture = at(
        &handle,
        "ElementState::Pressed=>{letsnapshot=self.press_snapshot_now(engine,button);",
        "누름 전 스냅샷",
    );
    let deliver = at(&handle, "letdelivered=self.deliver_pointer(", "누름 전파");
    let keep = at(
        &handle,
        "self.state.keep_press_snapshot(snapshot);",
        "첫 스냅샷 보관",
    );
    assert!(capture < deliver && deliver < keep);
    let now = squeeze(&fn_body(&mouse, "fn press_snapshot_now(").expect("press_snapshot_now"));
    at(
        &now,
        "Some(self.state.record_press_snapshot(engine,pos,button))",
        "누름 스냅샷 함수",
    );
}

/// debug 포인터 주입: 누름이면 `press_focus`(끊기 → 누름 스냅샷 → 남기기)를 거친 뒤 egui 입력에 넣는다. `press_focus` 의
/// 동작은 `view::main::debug_input` 의 시험이 그 함수를 직접 불러 잰다.
#[test]
fn a_debug_pointer_press_moves_the_focus_node_through_the_press_snapshot() {
    let src = read("src/view/main/debug_input.rs");
    let body = squeeze(
        &fn_body(&src, "fn debug_inject_egui_pointer(").expect("debug_inject_egui_pointer"),
    );
    let focus = at(
        &body,
        "press_focus(&mutself.state,engine,&mutself.base.gpu,pos,map_egui_button(*button),);",
        "누름의 포커스 처리",
    );
    let push = at(
        &body,
        "push_egui_pointer_at(&mutself.base.gpu,pos,action,modifiers);",
        "egui 입력에 넣기",
    );
    assert!(focus < push, "포커스 처리 → egui 입력 순서가 아니다");
    let segment = read("src/view/main/input_segment.rs");
    let press = squeeze(&fn_body(&segment, "fn press_focus(").expect("press_focus"));
    let cut = at(
        &press,
        "for_in0..state.cut_key_frame(core,sink.queued_events(),Incoming::Press){sink.cut_queue_here();}",
        "입력 끊기",
    );
    let take = at(
        &press,
        ".take_press_snapshot(core,pos,button);",
        "누름 스냅샷 함수",
    );
    let keep = at(
        &press,
        "state.keep_press_snapshot(snapshot);",
        "스냅샷 남기기",
    );
    assert!(
        cut < take && take < keep,
        "끊기 → 스냅샷 → 남기기 순서가 아니다"
    );
}

/// 메인 창의 egui 패스(일반 프레임과 전체 화면 무대)는 모두 `run_main_pass` 하나로, 별도 창 패스는 `run_window_pass`
/// 하나로 열고 닫는다. 두 함수만 끊은 자리로 입력을 나누고, 같은 자리에서 입력 몫과 누름 스냅샷을 꺼낸다. 패스 하나 = 끊은 자리 하나 = 몫 하나가 깨지지 않게
/// 호출부와 나누는 자리를 고정한다. 몫을 함께 꺼내는 동작은 `press_cut_tests` 의 무대 장면 시험이 잰다.
#[test]
fn every_main_window_pass_opens_and_closes_through_one_function() {
    let gpu = read("src/gfx/gpu.rs");
    let bridge = read("src/gfx/gpu/egui_bridge.rs");
    for (src, sig) in [
        (&gpu, "fn render_fullscreen_stage("),
        (&bridge, "fn run_egui_frame("),
    ] {
        let body = squeeze(&fn_body(src, sig).unwrap_or_else(|| panic!("{sig}")));
        at(&body, "self.run_main_pass(", sig);
        assert!(
            !body.contains("take_egui_input(") && !body.contains("take_pass_input("),
            "{sig}: 입력을 직접 꺼낸다"
        );
    }
    let pass = squeeze(&fn_body(&bridge, "fn run_main_pass(").expect("run_main_pass"));
    at(
        &pass,
        "super::input_pass::run_input_pass(&mutMainPass{gpu:self,window},state,adjust,ui)",
        "공유 패스 순서",
    );
    let take = squeeze(&impl_fn(&bridge, "for MainPass<'_>", "fn take_input("));
    assert_eq!(
        take,
        concat!("{self.gpu.take_pass_input", "(self.window,true)}"),
        "나눈 입력 꺼내기"
    );
    // 별도 창 패스(설정·플러그인·프리셋)도 같은 순서 함수로 열고 같은 나누기로 입력을 꺼낸다.
    let window = read("src/gfx/gpu/window_pass.rs");
    let pass = squeeze(&fn_body(&window, "fn run_window_pass<").expect("run_window_pass"));
    at(
        &pass,
        "run_input_pass(&mutWindowHost{gpu:self,window},&mutpass,|_|{},ui)",
        "별도 창 공유 패스 순서",
    );
    let take = squeeze(&impl_fn(&window, "for WindowHost<'_>", "fn take_input("));
    assert_eq!(
        take,
        concat!("{self.gpu.take_pass_input", "(self.window,true)}"),
        "별도 창 나눈 입력 꺼내기"
    );
    let mut splitting = Vec::new();
    for (path, text) in super::rust_sources() {
        let code = squeeze(&strip_comments(&text));
        // 이 가드 자신의 문자열이 세이지 않도록 이어 붙인다.
        let n = code
            .matches(concat!("take_pass_input", "(self.window,true)"))
            .count()
            + code.matches(concat!(".split", "_pass(")).count();
        if n > 0 {
            splitting.push((path.display().to_string(), n));
        }
    }
    let allowed = [
        "src/gfx/gpu/egui_bridge.rs",
        "src/gfx/gpu/window_pass.rs",
        "src/gfx/gpu/text_selection.rs",
        "src/adapters/ui/popup/window_input_test_support.rs",
        "src/view/window_input_tests.rs",
    ];
    assert!(
        splitting
            .iter()
            .all(|(p, n)| *n == 1 && allowed.iter().any(|a| p.ends_with(a))),
        "끊은 자리로 입력을 나누는 자리가 run_main_pass 밖에 있다: {splitting:?}"
    );
}

/// debug 키 주입: 메인 창 입구가 App 의 주입 입구(`App::enter_debug_input`, 보류 줄 검사 뒤 `MainView::enter_debug_input`)를
/// 거쳐 `inject_key`(끊기 → 넣기)로 키를 넣는다. 포인터(`press_focus`)·글자(`key_focus`) 주입과 진입 순서가 같다.
/// `inject_key` 의 동작은 `adapters::ui::popup::route::tests::pass_focus` 가 그 함수를 직접 불러 잰다.
#[test]
fn a_debug_key_injection_cuts_the_segment_before_the_key() {
    let src = read("src/app/ipc/window_required.rs");
    let code = squeeze(&fn_body(&src, "fn ipc_main_egui_injection(").expect("메인 창 egui 주입"));
    at(
        &code,
        "\"debug.inject_egui_key\"=>matchsuper::debug_egui_key::key_input(params){",
        "키 요청 읽기",
    );
    at(
        &code,
        "Some(input)=>self.enter_debug_input(focused_id,input)?,",
        "App 주입 입구",
    );
    let input = read("src/view/main/debug_input.rs");
    let entry = squeeze(&fn_body(&input, "fn enter_debug_input(").expect("메인 창 주입 입구"));
    at(
        &entry,
        "DebugEntered::Key(inject_key(&mutself.state,engine,&mutself.base.gpu,key,pressed,modifiers,))",
        "끊고 넣는 주입",
    );
    let input = read("src/view/main/debug_input.rs");
    let inject = squeeze(&fn_body(&input, "fn inject_key<").expect("inject_key"));
    let cut = at(
        &inject,
        "segment_focus(state,core,sink,incoming);",
        "입력 끊기",
    );
    let push = at(
        &inject,
        "push_egui_key(sink,key,pressed,modifiers)",
        "키 넣기",
    );
    assert!(cut < push, "끊기 → 넣기 순서가 아니다");
    let text = squeeze(&fn_body(&input, "fn debug_inject_egui_text(").expect("text"));
    let text_cut = at(
        &text,
        "key_focus(&mutself.state,engine,&mutself.base.gpu);",
        "글자 주입의 입력 끊기",
    );
    let text_push = at(&text, "push_egui_text(&mutself.base.gpu,text)", "글자 넣기");
    assert!(
        text_cut < text_push,
        "글자 주입이 끊기 → 넣기 순서가 아니다"
    );
}

/// 창의 패스 경로(무대·일반 화면)는 지금 무대 상태로 고른다(`MainViewState::pass_draws_stage`). 그 몫의 포커스 노드가 그 화면에 없으면(닫힌 무대의 몫,
/// 그리기 전에 연 무대 앞 몫) 패스 입력을 꺼낸 자리에서 사용자 입력을 뺀다(`MainViewState::drop_input_without_its_node`).
/// 남긴 뗌은 egui 가 쥔 단추 것만 두고, 그 앞에 클릭 거리 밖 이동을 넣고 끌기·드롭 payload 를 지워 클릭·끌기 끝·드롭을
/// 만들지 않게 한다(`end_press_without_click`).
/// 몫 노드로 경로를 고르면 닫힌 무대의 몫이 빈 무대 프레임을 제출한다. 동작은 `adapters::ui::popup::route::tests::pass_focus`
/// 의 무대 장면이 잰다.
#[test]
fn the_window_picks_the_stage_pass_by_the_live_stage_and_drops_input_without_its_node() {
    let gpu = read("src/gfx/gpu.rs");
    let render = squeeze(&fn_body(&gpu, "fn prepare_frame(").expect("render"));
    at(
        &render,
        "ifstate.pass_draws_stage(){returnself.render_fullscreen_stage(state,engine,window,surface);}",
        "무대 경로 선택",
    );
    assert!(
        !render.contains("pass_focus_node"),
        "패스 경로를 몫의 포커스 노드로 고른다"
    );
    let node = read("src/state/focus_node.rs");
    let pick = squeeze(&fn_body(&node, "fn pass_draws_stage(").expect("pass_draws_stage"));
    assert_eq!(
        pick, "{self.fullscreen_stage_active()}",
        "무대 경로를 지금 무대 상태가 아닌 값으로 고른다"
    );
    let dropper = squeeze(
        &fn_body(&node, "fn drop_input_without_its_node(").expect("drop_input_without_its_node"),
    );
    let retain = at(
        &dropper,
        "events.retain(|e|!delivers_input(e));",
        "입력 사건만 빼기",
    );
    let end = at(
        &dropper,
        "end_press_without_click(ctx,events);",
        "남긴 뗌 정리",
    );
    assert!(retain < end, "입력을 뺀 뒤 남긴 뗌을 정리한다");
    let ender =
        squeeze(&fn_body(&node, "fn end_press_without_click(").expect("end_press_without_click"));
    for (needle, what) in [
        (
            "egui::Event::PointerButton{button,pressed:false,..}=>ctx.input(|i|i.pointer.button_down(*button)),",
            "egui 가 쥐지 않은 단추의 뗌 빼기",
        ),
        ("ctx.stop_dragging();", "끌기 끝 없이 끌기 풀기"),
        (
            "egui::DragAndDrop::clear_payload(ctx);",
            "드롭 payload 지우기",
        ),
        (
            "events.insert(first,egui::Event::PointerMoved(origin+egui::vec2(away,0.0)),);",
            "클릭 후보 지우기(뗌 앞 이동)",
        ),
    ] {
        at(&ender, needle, what);
    }
    let delivers = squeeze(&fn_body(&node, "fn delivers_input(").expect("delivers_input"));
    for needle in [
        "egui::Event::Key{pressed,..}|egui::Event::PointerButton{pressed,..}=>*pressed,",
        "egui::Event::Touch{phase,..}=>{!matches!(phase,egui::TouchPhase::End|egui::TouchPhase::Cancel)}",
        "_=>false,",
    ] {
        at(&delivers, needle, "누름을 끝내는 사건은 남긴다");
    }
    assert!(!delivers.contains("PointerGone"), "포인터 사라짐을 뺀다");
    let shared = read("src/gfx/gpu/input_pass.rs");
    let pass = squeeze(&fn_body(&shared, "fn run_input_pass(").expect("run_input_pass"));
    let take = at(
        &pass,
        "letmutraw_input=host.take_input();",
        "패스 입력 꺼내기",
    );
    let drop = at(
        &pass,
        "state.drop_input_without_its_node(host.egui_ctx(),&mutraw_input.events);",
        "노드 없는 입력 빼기",
    );
    let run = at(
        &pass,
        "host.run(raw_input,state,|ctx,state|{deliver_navigation(ctx,&mutnavigation);state.release_closed_focus(ctx);ui(ctx,state);state.note_pass_ime(ctx);});",
        "egui 패스",
    );
    assert!(
        take < drop && drop < run,
        "입력 꺼내기 → 빼기 → 패스 순서가 아니다"
    );
}

/// 메인 창 패스의 입력 순서는 제품과 창 입력 하네스가 함께 쓰는 `run_input_pass` 하나다. 몫 열기 → Find 입력칸 알림 →
/// 입력 꺼내기 → 몫 필터 → (뺐거나 포커스 위젯의 surface 본문이 키를 받지 않으면) 편집 폐기 알림 → Find 붙여넣기 수령 → 패스 → 몫 닫기 → 그리기 중 전환 봉인 순서를
/// 고정한다. 함수 안의 동작은 pass_focus 시험이 같은 함수로 잰다. 이 가드는 순서와, 제품 주체(`MainPass`)가 각 자리에서
/// GPU 상태의 같은 대상을 부르는지를 잡는다. 하네스의 주체는 시험이 직접 쓴다.
///
/// 편집 판정의 끊은 자리 수(`EditKeyState::set_cuts`)는 이 함수 밖의 제품 삽입 자리에서 알린다. 판정·재판정 입구
/// (`with_key_cx`)와 Wayland 텍스트 도착(`edit_keys_text_arrived`)이 판정·삽입 전에 창의 끊은 자리 수를 넘기는지 고정한다.
/// 하네스는 이 두 자리를 흉내 내므로 시험은 이 호출을 빼는 변이를 잡지 못한다.
#[test]
fn the_input_pass_order_is_shared_by_the_product_and_the_harness() {
    let shared = read("src/gfx/gpu/input_pass.rs");
    let pass = squeeze(&fn_body(&shared, "fn run_input_pass(").expect("run_input_pass"));
    let mut last = 0;
    for (needle, what) in [
        ("state.begin_key_pass(host.escape_held());", "몫 열기"),
        (
            "host.held_pastes().set_find_fields(state.find_fields());",
            "Find 입력칸 알림",
        ),
        ("letmutraw_input=host.take_input();", "입력 꺼내기"),
        (
            "letdropped=state.drop_input_without_its_node(host.egui_ctx(),&mutraw_input.events);",
            "몫 필터",
        ),
        (
            "letscoped_tab=state.scope_tab(host.egui_ctx(),&raw_input.events);",
            "현재 노드 Tab 이동",
        ),
        (
            "letbody_closed=!state.focus_body_takes_keys(host.egui_ctx());",
            "포커스 위젯 surface 본문 문",
        ),
        (
            "ifdropped||body_closed{host.input_dropped();}",
            "편집 폐기 알림",
        ),
        (
            "letfind_open=state.find_paste_open(host.egui_ctx());",
            "Find 붙여넣기 문",
        ),
        (".receive_find(focused,find_open);", "Find 붙여넣기 수령"),
        ("adjust(&mutraw_input);", "입력 조정"),
        ("letdrawn=state.fullscreen_stage_id();", "그린 화면"),
        (
            "letoutput=host.run(raw_input,state,|ctx,state|{deliver_navigation(ctx,&mutnavigation);state.release_closed_focus(ctx);ui(ctx,state);state.note_pass_ime(ctx);});",
            "패스(위젯 전에 닫힌 레이어 포커스 놓기, 패스마다 IME 출처 적기)",
        ),
        ("state.settle_ime_source();", "최종 IME 출력의 출처"),
        ("state.close_input_pass(host.egui_ctx());", "몫 닫기"),
        (
            "state.seal_after_drawing_transition(drawn,cuts,raw_left);",
            "그리기 중 전환 봉인",
        ),
    ] {
        let pos = at(&pass, needle, what);
        assert!(last <= pos, "{what} 의 순서가 바뀌었다");
        last = pos;
    }
    for (name, body) in [
        (
            "fn begin_key_pass(",
            "{self.tutorial.callout_drawn=false;self.closed_segment_focus=None;self.popups.begin_key_pass(escape_held);}",
        ),
        ("fn find_fields(", "{&self.find_fields}"),
        (
            "fn drop_input_without_its_node(",
            "{MainViewState::drop_input_without_its_node(self,ctx,events)}",
        ),
        (
            "fn find_paste_open(",
            "{MainViewState::find_paste_open(self,ctx)}",
        ),
        (
            "fn focus_body_takes_keys(",
            "{MainViewState::focus_body_takes_keys(self,ctx)}",
        ),
        (
            "fn fullscreen_stage_id(",
            "{MainViewState::fullscreen_stage_id(self)}",
        ),
        (
            "fn close_input_pass(",
            "{MainViewState::close_input_pass(self,ctx);}",
        ),
        (
            "fn seal_after_drawing_transition(",
            "{MainViewState::seal_after_drawing_transition(self,drawn,cuts,raw_left);}",
        ),
    ] {
        assert_eq!(
            squeeze(&impl_fn(&shared, "for MainViewState", name)),
            body,
            "메인 창 상태의 {name}"
        );
    }
    let bridge = read("src/gfx/gpu/egui_bridge.rs");
    for (name, body) in [
        ("fn escape_held(", "{self.gpu.egui_escape_held()}"),
        ("fn held_pastes(", "{&mutself.gpu.held_pastes}"),
        ("fn egui_ctx(", "{&self.gpu.egui_ctx}"),
        ("fn input_dropped(", "{self.gpu.edit_keys.input_dropped();}"),
        ("fn focus_tag(", "{self.gpu.focus_tag()}"),
        (
            "fn run(",
            "{self.gpu.egui_ctx.run(raw_input,|ctx|{super::ime_field::draw(&mutself.gpu.ime_field,ctx,state,&mutui)})}",
        ),
        (
            "fn cuts_and_raw_left(",
            "{letraw_left=self.gpu.egui_state.egui_input().events.len();(&mutself.gpu.egui_input_cuts,raw_left)}",
        ),
    ] {
        assert_eq!(
            squeeze(&impl_fn(&bridge, "for MainPass<'_>", name)),
            body,
            "제품 주체의 {name}"
        );
    }
    let edit = read("src/gfx/gpu/edit_keys.rs");
    let cx = squeeze(&fn_body(&edit, "fn with_key_cx<").expect("with_key_cx"));
    let cuts = at(
        &cx,
        "self.edit_keys.set_cuts(self.egui_input_cuts.len());",
        "판정 입구의 끊은 자리 수",
    );
    let judge = at(&cx, "letresult=f(", "판정");
    assert!(cuts < judge, "판정 뒤에 끊은 자리 수를 넘긴다");
    let arrived =
        squeeze(&fn_body(&edit, "fn edit_keys_text_arrived(").expect("edit_keys_text_arrived"));
    let cuts = at(
        &arrived,
        "self.edit_keys.set_cuts(self.egui_input_cuts.len());",
        "텍스트 도착의 끊은 자리 수",
    );
    let insert = at(
        &arrived,
        ".text_arrived(text,&self.egui_ctx,events,Instant::now());",
        "삽입",
    );
    assert!(cuts < insert, "삽입 뒤에 끊은 자리 수를 넘긴다");
}

/// `impl ... <header>` 블록 안의 함수 `name` 본문. 블록은 다음 `impl` 줄 앞까지다.
fn impl_fn(src: &str, header: &str, name: &str) -> String {
    let start = src.find(header).unwrap_or_else(|| panic!("{header}"));
    let block = &src[start..];
    let end = block.find("\nimpl ").unwrap_or(block.len());
    fn_body(&block[..end], name).unwrap_or_else(|| panic!("{header} {name}"))
}

/// 그리기 중 전환의 봉인(`seal_after_drawing_transition`)은 끊는 조건(`cut_key_frame` 의 루프)을 거치지 않고 세 저장
/// 위치에 남은 원시 길이로 한 칸씩 넣는다. 끊는 조건을 거치면 누름·키 조건이 맞지 않는 열린 몫을 봉인하지 못하고 닫는
/// 몫의 노드를 채운다. 칸에 적는 값은 pass_focus::seal 시험이 잰다.
#[test]
fn the_drawing_transition_seal_does_not_take_the_cut_conditions() {
    let node = read("src/state/focus_node.rs");
    let seal = squeeze(
        &fn_body(&node, "fn seal_after_drawing_transition(")
            .expect("seal_after_drawing_transition"),
    );
    assert!(!seal.contains("cut_key_frame"), "봉인이 끊는 조건을 거친다");
    let popups = at(
        &seal,
        "self.popups.seal_open_segment(raw_left);",
        "팝업 관리자의 뒤 몫",
    );
    let cuts = at(&seal, "cuts.cut_at(raw_left);", "GPU 끊은 자리");
    let queue = at(
        &seal,
        "self.segments_after_cut.push_back(SegmentAfterCut{screen:now,..SegmentAfterCut::default()});",
        "뒤 큐",
    );
    assert!(popups < cuts && cuts < queue);
}

/// `window_id` 로 메인 창을 지정한 egui 주입(포인터·글자·키)도 ID 를 생략한 주입과 같은 진입(`ipc_step_main_window`:
/// 포인터 `press_focus`, 글자·키 `key_focus`)을 거친다. 라우터가 보조 창 직접 경로보다 먼저 메인 창을 고른다. 그 진입의
/// 끊기 동작은 `a_debug_key_injection_cuts_the_segment_before_the_key` 와 pass_focus 시험이 잰다.
#[test]
fn a_window_id_injection_into_a_main_window_takes_the_main_window_entry() {
    let router = squeeze(&read("src/app/ipc/debug_methods.rs"));
    let main = at(
        &router,
        "ifletSome((window,wid))=self.debug_main_window_by_id(&cmd.request.params){returnself.ipc_step_main_window(cmd,window,Some(wid));}",
        "메인 창 진입",
    );
    let direct = at(
        &router,
        "returnself.ipc_handle_debug_egui_to_window(cmd,kind);",
        "보조 창 직접 경로",
    );
    assert!(
        main < direct,
        "메인 창을 보조 창 직접 경로보다 먼저 고르지 않는다"
    );
    // 창을 지정한 포인터 주입의 `surface_id` 는 창 종류를 고르기 전에 한 번 거절한다(메인 창도 창 전체 좌표만 받는다).
    let reject = at(
        &router,
        "ifmatches!(kind,EguiInjection::Pointer)&&cmd.request.params.get(\"surface_id\").is_some_and(|v|!v.is_null()){returnsuper::debug_egui_window::reject_surface_with_window(cmd);}",
        "surface_id 거절",
    );
    assert!(
        reject < main,
        "surface_id 거절이 메인 창 진입보다 뒤에 있다"
    );
    let window = squeeze(&read("src/app/ipc/window_required.rs"));
    at(
        &window,
        "self.ipc_step_main_window(cmd,focused_id,None)",
        "ID 생략 경로의 같은 진입",
    );
    let pick = squeeze(&read("src/app/ipc/debug_egui_window.rs"));
    at(
        &pick,
        ".find(|(w,view)|u64::from(**w)==wid&&view.as_main().is_some())",
        "메인 창 판정",
    );
    assert!(
        !pick.contains("as_main_mut"),
        "보조 창 직접 경로에 닿지 않는 메인 창 갈래가 남았다"
    );
}

/// debug 클립보드 주입: 지목한 창(생략하면 포커스된 메인 창)의 App 주입 입구(`App::enter_debug_input`)로 넣는다. 메인
/// 창은 `inject_clipboard`(끊기 → 넣기)로 넣고, 보조 창만 큐에 바로 넣는다(`window_input::enter_window_debug`). 동작은
/// `adapters::ui::popup::route::tests::key_transition` 의 붙여넣기 장면이 잰다.
#[test]
fn a_debug_clipboard_injection_into_a_main_window_cuts_the_segment_first() {
    let src = squeeze(&read("src/app/ipc/debug_egui_clipboard.rs"));
    at(
        &src,
        ".enter_debug_input(window,DebugInput::Clipboard(event))",
        "App 주입 입구",
    );
    let entry = squeeze(&read("src/app/ipc/debug_input_entry.rs"));
    let main = at(
        &entry,
        "letentered=w.enter_debug_input(&engine.read(),input);",
        "메인 창 입구",
    );
    let window = at(
        &entry,
        "crate::view::window_input::enter_window_debug(",
        "보조 창 입구",
    );
    assert!(window < main, "메인 창이 아닌 창만 보조 창 입구로 간다");
    at(&entry, "if!main{", "메인 창 판정");
    let input_src = read("src/view/main/debug_input.rs");
    let main_entry =
        squeeze(&fn_body(&input_src, "fn enter_debug_input(").expect("메인 창 주입 입구"));
    at(
        &main_entry,
        "DebugInput::Clipboard(event)=>{inject_clipboard(&mutself.state,engine,&mutself.base.gpu,event);",
        "메인 창의 끊고 넣는 붙여넣기",
    );
    let input = read("src/view/main/debug_input.rs");
    let body = squeeze(&fn_body(&input, "fn inject_clipboard<").expect("inject_clipboard"));
    let cut = at(&body, "key_focus(state,core,sink);", "입력 끊기");
    let push = at(&body, "sink.push_events(vec![event]);", "넣기");
    assert!(cut < push, "끊기 → 넣기 순서가 아니다");
}

/// 창 입력의 키·IME 사건 하나를 view 가 처리한 뒤, 사용자 입력이 포커스를 주며 연 팝업 요청이 대기열에 있으면 그 자리에서
/// 대기열을 처리한다(`App::apply_user_focus_opens`). 그래야 같은 묶음의 다음 키가 사건 시점의 노드(연 팝업)로 끊긴다. 창
/// view 앞에서 소비한 plugin 단축키와 편집 보류 재생(원래 키·view 로 가는 줄 선 입력)도 같은 처리를 거친다. 판정
/// (`user_focus_open_queued`)은 host intent 대기열을 처리기와 같은 값(`intent::popup::opened_for`,
/// `PopupManager::request_takes_focus`)으로, plugin 팝업 열기 대기열을 여는 처리와 같은 술어
/// (`popup_scope::open_would_focus_window` → `focuses_this_window`)로 본다. 동작은 `adapters::ui::popup::route::tests::key_transition`
/// 이 잰다(그 시험은 이 함수 대신 같은 판정과 대기열 처리를 부른다).
#[test]
fn a_key_that_opens_a_focused_popup_applies_the_open_before_the_next_event() {
    let src = read("src/app/edit_key_replay.rs");
    let route = squeeze(&fn_body(&src, "fn route_input_steps(").expect("route_input_steps"));
    // 키 사건의 출발 노드는 plugin 단축키 단계 앞에서 한 번 정하고(`settle_window_key` → `MainView::settle_key_event`),
    // 창 view 는 그 사실을 받아 다시 정하지 않는다. 동작은 `app::plugin_glue::shortcut::state_tests` 의
    // `a_key_after_a_bare_escape_on_the_search_bar_runs_its_plugin_global_command` 가 App 입구 순서로 잰다.
    let settle = at(
        &route,
        "letsettled=self.settle_window_key(id,&event);",
        "plugin 단계 앞 출발 노드",
    );
    let view = at(
        &route,
        "self.dispatch_key_to_view(id,event,settled);",
        "view 처리",
    );
    assert!(settle < view, "출발 노드를 정한 뒤에 View에 전달해야 한다");
    let app = squeeze(&fn_body(&src, "fn settle_window_key(").expect("settle_window_key"));
    let capture = at(
        &app,
        "main.prepare_key_event(&engine.read(),event,self.plugin_manager.as_ref(),&mutcommands,",
        "메인 창의 경로 고정",
    );
    let resolve = at(&app, "plan.resolve(", "하나의 경로로 실제 수신자 선택");
    let store = at(
        &app,
        "main.store_key_event(engine.core,event,result);Some(commands)",
        "선택한 수신자 기록",
    );
    assert!(capture < resolve && resolve < store);
    let to_view =
        squeeze(&fn_body(&src, "fn dispatch_key_to_view(").expect("dispatch_key_to_view"));
    let key = at(
        &to_view,
        "letkey=matches!(event,WindowEvent::KeyboardInput{..}|WindowEvent::Ime(_));",
        "키 사건 판정",
    );
    let mark = at(
        &to_view,
        "main.key_settled=bindings.is_some();",
        "출발 노드를 정했는지 적기",
    );
    let dispatch = at(
        &to_view,
        "self.dispatch_window_event_to_view(id,event,bindings.unwrap_or_default());",
        "view 넘김",
    );
    assert!(
        mark < dispatch,
        "출발 노드 정착 → plugin 후보 → View 순서를 지켜야 한다"
    );
    let apply = at(
        &to_view,
        "ifkey{self.apply_user_focus_opens(id);}",
        "포커스 팝업 즉시 처리",
    );
    assert!(
        key < dispatch && dispatch < apply,
        "판정 → view → 즉시 처리 순서가 아니다"
    );
    let replay = squeeze(&fn_body(&src, "fn replay_edit_steps(").expect("replay_edit_steps"));
    assert_eq!(
        replay
            .matches("self.dispatch_key_to_view(id,event,None);")
            .count(),
        1,
        "편집 보류 재생의 원래 키 갈래가 즉시 처리를 거치지 않는다"
    );
    assert!(
        !replay.contains("dispatch_window_event_to_view"),
        "편집 보류 재생이 즉시 처리 없이 view 로 넘긴다"
    );
    let apply_fn =
        squeeze(&fn_body(&src, "fn apply_user_focus_opens(").expect("apply_user_focus_opens"));
    at(
        &apply_fn,
        ".is_some_and(|main|{main.state.user_focus_open_queued(self.plugin_manager.as_ref())});ifqueued{self.dispatch_pending_intents();self.dispatch_pending_popup_opens();}",
        "두 대기열 처리",
    );
    let state = read("src/state.rs");
    let queued =
        squeeze(&fn_body(&state, "fn user_focus_open_queued(").expect("user_focus_open_queued"));
    at(
        &queued,
        ".any(|intent|crate::intent::popup::gives_user_focus(self,intent))",
        "host intent 판정",
    );
    at(
        &queued,
        "crate::plugin_bridge::popup_scope::open_would_focus_window(&self.popups,mgr,open,)",
        "plugin 팝업 열기 판정",
    );
    let scope = read("src/plugin_bridge/popup_scope.rs");
    for (name, needle) in [
        (
            "fn focus_opened_popup(",
            "if!focuses_this_window(&window.popups,opener,instance_id){return;}",
        ),
        (
            "fn open_would_focus_window(",
            "Some(id)=>focuses_this_window(popups,open.opener(),id),",
        ),
        (
            "fn open_would_focus_window(",
            "iflacks_required_target(Some(decl),open.target_surface){returnfalse;}",
        ),
    ] {
        let body = squeeze(&fn_body(&scope, name).expect(name));
        at(&body, needle, "plugin 열기와 즉시 적용 판정의 같은 술어");
    }
    let opens = squeeze(
        &fn_body(&read("src/app/dispatch/popup_opens.rs"), "fn open_one(").expect("open_one"),
    );
    at(&opens, "letopener=open.opener();", "여는 처리의 출처");
    at(
        &opens,
        "focus_opened_popup(state,mgr,instance_id,opener);",
        "여는 처리의 포커스",
    );
    let popup = read("src/intent/popup.rs");
    let handle = squeeze(&fn_body(&popup, "pub fn handle(").expect("handle"));
    at(
        &handle,
        "UiIntent::TogglePopup(request)=>{toggle(state,request,intent.origin.is_user());}",
        "토글 처리가 사용자 출처를 전달한다",
    );
    let toggle = squeeze(&fn_body(&popup, "fn toggle(").expect("toggle"));
    at(
        &toggle,
        "matchopened_for(state,request)",
        "토글 처리의 열린 인스턴스",
    );
    for (name, needle) in [
        (
            "fn open(",
            "ifletSome((instance,_))=opened_for(state,request){",
        ),
        (
            "fn reopen(",
            "ifletSome((instance,same_scope))=opened_for(state,request){",
        ),
    ] {
        let body = squeeze(&fn_body(&popup, name).expect(name));
        at(&body, needle, name);
    }
    let gives = squeeze(&fn_body(&popup, "fn gives_user_focus(").expect("gives_user_focus"));
    for needle in [
        "lettakes=|r:&OpenRequest|state.popups.request_takes_focus(r,intent.origin.is_user());",
        "takes(r)&&opened_for(state,r).is_none()",
        "takes(r)&&!opened_for(state,r).is_some_and(|(_,same_scope)|same_scope)",
    ] {
        at(
            &gives,
            needle,
            "즉시 처리 판정의 열린 인스턴스와 포커스 술어",
        );
    }
    let manager = read("src/adapters/ui/popup.rs");
    let open_request = squeeze(&fn_body(&manager, "pub fn open_request(").expect("open_request"));
    at(
        &open_request,
        "letfocused=self.request_takes_focus(request,by_user);",
        "실제 열기의 포커스 술어",
    );
}

/// App plugin 단축키 단계는 그 사건의 출발 노드를 다시 정하지 않고(정규화는 호출자 몫), 게이트와 경로 level 도 다시
/// 계산하지 않는다. 창이 그 사건에 정한 값(`PluginKeyGate::Settled`, `key_nodes::settle_key`)을 읽는다. 재생한 키는 재생
/// 때 입구(`route_input_steps`)를 처음부터 다시 지나 그때 다시 정한다.
#[test]
fn the_app_plugin_step_reads_the_settled_decision() {
    let plugin_step = fn_body(
        &read("src/app/plugin_glue/shortcut/window_bindings.rs"),
        "fn for_path(",
    )
    .expect("window plugin binding capture");
    for recompute in [
        "normalize_focus",
        "focus_path_levels",
        "plugin_key_gate_open",
        "settle_key(",
    ] {
        assert!(
            !plugin_step.contains(recompute),
            "plugin 단계가 그 사건의 판정을 다시 계산한다: `{recompute}`"
        );
    }
    at(
        &squeeze(&plugin_step),
        "path.popup_nodes()",
        "창이 기록한 팝업 소유 노드",
    );
    at(
        &squeeze(&plugin_step),
        "path.levels().contains(KeyLevel::Surface)",
        "정착한 경로의 노드",
    );
}
