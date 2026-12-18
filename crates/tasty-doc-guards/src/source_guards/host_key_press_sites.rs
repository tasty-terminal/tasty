//! host 가 가져간 키의 누름 장부(`src/host_api/webview/press_book.rs`) 호출 자리. 세 OS 페이지 입구는 가져간 키의
//! 일련번호를 그 누름에 묶고(Linux GTK `forward_bound`, Windows·macOS `native_forwarded`), Windows·macOS 는 그 자리에서
//! 정한 첫 누름과 key-up 도 장부에 적고(`native_decided`, `native_released`), 반복과 key-up 은 그 view 의 열린 누름의
//! 결정을 따른다(`native_open`). 다리는 view 철거에서 그 view 의 참조를
//! 지우고(`view_retired`), 문서 교체에서 지운 번호마다 처리된 결과를 먼저 적는다(`forward_settled`). 입구는 GTK·
//! WebView2·WKWebView 콜백이라 lib 시험이 부르지 못한다. 장부가 하는 일은 `press_book`·`forward_press` 시험이 보고, 이
//! 검사는 호출 자리만 본다. Windows 는 메시지 훅과 Accelerator 두 입구가 같은 `KeyReplay::forwarded` 를 부르므로 입구마다
//! 호출을 따로 고정한다. 가져간 첫 누름은 새 누름 ID 를 사본에 넘기고 밀려난 번호를 장부에 알린다. host 가 처리하지 않을
//! 키의 버림은 앱에서 세 백엔드를 거쳐 사본을 실제로 지우는 데까지 이어진다. 계약: `docs/design/systems/webview.md`.

use super::{fn_bodies_of, fn_body, repo_root, strip_comments};
use crate::local_path::LocalPathExt as _;

fn source(rel: &str) -> String {
    std::fs::read_to_string(repo_root().join_local(rel))
        .unwrap_or_else(|e| panic!("{rel} 을 읽지 못했다: {e}"))
        .replace("\r\n", "\n")
}

fn squeeze(body: &str) -> String {
    strip_comments(body).split_whitespace().collect()
}

fn body(rel: &str, signature: &str) -> String {
    let body = fn_body(&source(rel), signature)
        .unwrap_or_else(|| panic!("{rel}에서 `{signature}` 본문을 읽지 못했다"));
    squeeze(&body)
}

fn has(body: &str, needle: &str, what: &str) {
    assert_eq!(
        body.matches(needle).count(),
        1,
        "{what}: `{needle}` 가 한 번이 아니다"
    );
}

#[test]
fn every_page_entrance_names_the_press_of_a_forwarded_key() {
    let gtk = body(
        "src/host_api/webview/linux/key_press.rs",
        "pub(super) fn connect(",
    );
    has(
        &gtk,
        "ifletSome(id)=bridge.forward_key(surface_id,key,physical,mods){letfirst=page.is_some_and(|d|d.opened);bridge.forward_bound(id,surface_id,page.and_then(|d|d.press),first);ifletSome(evicted)=key_replay.note_forwarded(id,ev){bridge.copy_evicted(evicted);}",
        "Linux 가져간 키의 누름과 밀려난 사본",
    );
    // 사본 큐가 밀어낸 번호를 그대로 돌려준다(시각 0 사건은 사본을 두지 않아 밀어낼 것도 없다). 본문 전체를 고정해
    // 반환을 끊거나 조건으로 감싸면 실패한다. 이 헬퍼는 gdk 사건을 받아 lib 시험이 부르지 못한다.
    assert_eq!(
        body(
            "src/host_api/webview/linux/key_replay.rs",
            "pub(super) fn note_forwarded("
        ),
        "{ifev.time()==0{returnNone;}letevicted=self.forwarded.borrow_mut().push(id,(**ev).clone());ifevicted.is_some(){tracing::warn!(\"webviewkeyreplayqueueoverflowed;theoldestforwardedkeywillnotbereplayed\");}evicted}",
        "Linux 사본 큐가 밀어낸 번호"
    );
    for (rel, key, forwarded) in [
        (
            "src/host_api/webview/windows/key_replay.rs",
            "key_id.book_key()",
            "{letpress=(self.sink).native_forwarded(id,self.surface_id,key_id.book_key());letevicted=self.hold.borrow_mut().forwarded(id,press,key);ifletSome(evicted)=evicted{tracing::warn!(\"WebViewsurface{}:toomanykeyswaitingforaresult;droppedtheoldest\",self.surface_id);(self.sink).copy_evicted(evicted);}}",
        ),
        (
            "src/host_api/webview/macos/key_replay.rs",
            "u64::from(code)",
            "{letpress=(self.sink).native_forwarded(id,self.surface_id,u64::from(code));letevicted=self.hold.borrow_mut().forwarded(id,press,held);ifletSome(evicted)=evicted{tracing::warn!(\"webview:toomanykeyswaitingforaresult;droppedtheoldest\");(self.sink).copy_evicted(evicted);}}",
        ),
    ] {
        has(
            &body(rel, "pub(super) fn decide("),
            &format!("(self.sink).native_decided(self.surface_id,{key},pass);"),
            "그 자리에서 정한 첫 누름",
        );
        // 새 누름 ID 를 그대로 사본에 넘기고, 사본이 돌려준 밀려난 번호를 조건 없이 장부에 알린다. 본문 전체를 고정해
        // 중간에 넣은 조건·반환도 실패한다.
        assert_eq!(
            body(rel, "pub(super) fn forwarded("),
            forwarded,
            "가져간 첫 누름과 밀려난 사본: {rel}"
        );
        has(
            &body(rel, "pub(super) fn repeat("),
            &format!(
                "letopen=(self.sink).native_open(self.surface_id,{key});self.hold.borrow_mut().repeat(open,"
            ),
            "반복",
        );
        has(
            &body(rel, "pub(super) fn release("),
            &format!(
                "letclosed=(self.sink).native_released(self.surface_id,{key});self.hold.borrow_mut().release(closed,"
            ),
            "key-up",
        );
    }
}

#[test]
fn the_bridge_settles_forwards_of_a_retired_view_or_page() {
    let keys = "src/host_api/webview/keys.rs";
    has(
        &body(keys, "pub fn retire_view("),
        "self.book.borrow_mut().view_retired(surface_id);",
        "view 철거",
    );
    has(
        &body(keys, "pub fn retire_page("),
        "for&keyin&retired{book.forward_settled(key,false);}",
        "문서 교체",
    );
}

/// Windows 메시지 훅·Accelerator, macOS keyDown 입구가 가져간 키를 각자 `KeyReplay::forwarded` 로 넘긴다. 한 입구의
/// 호출이 빠져도 다른 입구가 같은 메서드를 써서 컴파일은 통과하므로 입구마다 고정한다. `forward_key` 호출부터
/// `forwarded` 호출까지(반복·편집 갈래의 진입 조건 포함)를 통째로 고정해, 가져간 결과에 조건을 붙여도 실패한다. Windows
/// 두 입구는 입구 함수 본문 전체와 공용 판정 `route_key_down` 본문을, macOS 는 입구 본문 전체를 본다.
#[test]
fn every_native_entrance_hands_its_forwarded_key_to_the_replay() {
    // Windows 두 입구는 함수 본문 전체를 고정한다. 판정 블록 앞의 조기 반환이나 조건 추가도 실패한다.
    assert_eq!(
        body(
            "src/host_api/webview/windows/host_input.rs",
            "pub(crate) fn filter_message(",
        ),
        "{ifmsg.is_null(){returnfalse;}letmsg=unsafe{&*msg.cast::<MSG>()};message_arrived();release_inactive_pages();note_click(msg);note_key_up(msg);iftake_posted(msg){dispatching_posted(msg);returnfalse;}ifhold_key_up(msg){returntrue;}letSome(km)=key_down_message(msg.message,msg.wParam.0,msg.lParam.0)else{returnfalse;};letroute=route_of(msg.hwnd,|r|{(r.surface_id,r.sink.clone(),r.document.clone(),r.click.clone(),r.replay.clone(),)});letSome((surface_id,sink,document,click,replay))=routeelse{returnfalse;};letSome(key)=vk_to_winit_key(km.vk)else{returnfalse;};letmods=current_winit_mods();letkey=ifmatches!(key,winit::keyboard::Key::Character(_))&&!(mods.control_key()||mods.alt_key()||mods.super_key()){layout_character_key(km.vk,km.scan).unwrap_or(key)}else{key};letphysical=win32_scancode_to_physical(km.scan,km.extended);letkey_id=KeyId::new(km.vk,km.scan,km.extended);letcopy=WinKey::Msg(MsgCopy::of(msg));letconsumed=ifkm.repeat{matchreplay.repeat(key_id,copy){RepeatRoute::Held|RepeatRoute::Drop=>true,RepeatRoute::Pass(_)=>false,RepeatRoute::Unknown(_)=>{route_key_down(&*sink,surface_id,key,physical,mods,true,|_,_|{KeyDownRoute::Consumed}).consumed()}}}else{letroute=route_key_down(&*sink,surface_id,key,physical,mods,false,|action,key|{KeyDownRoute::Forwarded(sink.defer_edit(surface_id,action,key,mods,document))},);matchroute{KeyDownRoute::Forwarded(id)=>replay.forwarded(id,key_id,copy),KeyDownRoute::Pass=>replay.decide(key_id,true),KeyDownRoute::Consumed=>replay.decide(key_id,false),}route.consumed()};if!km.repeat{route_of(msg.hwnd,|r|{letmutkeys=r.page_keys.borrow_mut();keys.retain(|(k,_,_)|*k!=key_id);if!consumed{keys.push((key_id,r.document.get(),MsgCopy::of(msg)));}});}ifproves_activation(km.vk,mods,consumed){click.key_press(km.vk,Instant::now());}consumed}",
        "Windows 메시지 훅"
    );
    assert_eq!(
        body(
            "src/host_api/webview/windows/key_replay.rs",
            "pub(super) fn accelerator_key_handler(",
        ),
        "{AcceleratorKeyPressedEventHandler::create(Box::new(move|_sender,args|->windows::core::Result<()>{letSome(args)=argselse{returnOk(())};letmutkind=COREWEBVIEW2_KEY_EVENT_KIND::default();unsafe{args.KeyEventKind(&mutkind)}?;letup=kind==COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP||kind==COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_UP;if!up&&kind!=COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN&&kind!=COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN{returnOk(());}letmutstatus=COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();unsafe{args.PhysicalKeyStatus(&mutstatus)}?;letmutvk:u32=0;unsafe{args.VirtualKey(&mutvk)}?;ifreplay.take_echo(vk,up,&status){returnOk(());}letSome(key)=vk_to_winit_key(vk)else{returnOk(());};letextended=status.IsExtendedKey.as_bool();letkey_id=KeyId::new(vk,status.ScanCode,extended);letphysical=win32_scancode_to_physical(status.ScanCode,extended);letmods=current_winit_mods();letrepeat=!up&&status.WasKeyDown.as_bool();letlayout=dom_character_key(vk,status.ScanCode);letcdp=WinKey::Cdp(CdpKey::new(up,vk,&key,layout.as_ref(),&physical,mods,repeat,));ifup{ifreplay.release(key_id,cdp){unsafe{args.SetHandled(true)}?;}returnOk(());}letrun_edit=|action,key|{KeyDownRoute::Forwarded(sink.defer_edit(surface_id,action,key,mods,document.clone(),))};letconsumed=ifrepeat{matchreplay.repeat(key_id,cdp){RepeatRoute::Held|RepeatRoute::Drop=>true,RepeatRoute::Pass(_)=>false,RepeatRoute::Unknown(_)=>{route_key_down(&*sink,surface_id,key,physical,mods,true,run_edit).consumed()}}}else{letroute=route_key_down(&*sink,surface_id,key,physical,mods,false,run_edit);matchroute{KeyDownRoute::Forwarded(id)=>replay.forwarded(id,key_id,cdp),KeyDownRoute::Pass=>replay.decide(key_id,true),KeyDownRoute::Consumed=>replay.decide(key_id,false),}route.consumed()};ifconsumed{unsafe{args.SetHandled(true)}?;}Ok(())},))}",
        "Windows Accelerator"
    );
    assert_eq!(
        body(
            "src/host_api/webview/keys.rs",
            "pub(crate) fn route_key_down("
        ),
        "{ifrepeat{returnifsink.consumes_repeat(surface_id,&key,&physical,mods){KeyDownRoute::Consumed}else{KeyDownRoute::Pass};}ifsink.blocks_edit_key(surface_id,&key,&physical,mods){returnKeyDownRoute::Consumed;}ifletSome(action)=sink.edit_action(surface_id,&key,&physical,mods){returnrun_edit(action,key);}matchsink.forward_key(surface_id,key,physical,mods){Some(id)=>KeyDownRoute::Forwarded(id),None=>KeyDownRoute::Pass,}}",
        "Windows 공용 판정"
    );
    assert_eq!(
        body(
            "src/host_api/webview/macos/key_replay.rs",
            "pub(super) fn forward_key_to_host(",
        ),
        "{letivars=self.ivars();ifivars.replay.is_replayed(event){returnfalse;}letmods=nsevent_mods_to_winit(event.modifierFlags());letchars=event.charactersIgnoringModifiers();letSome(key)=chars.and_then(|c|ns_chars_to_winit_key(&c.to_string()))else{returnfalse;};letcode=event.keyCode();letphysical=macos_keycode_to_physical(code);letheld=HeldEvent{event:event.retain(),entry,};ifevent.isARepeat(){returnmatchivars.replay.repeat(code,held){RepeatRoute::Held|RepeatRoute::Drop=>true,RepeatRoute::Pass(_)=>false,RepeatRoute::Unknown(_)=>{ivars.key_bridge.consumes_repeat(ivars.surface_id,&key,&physical,mods)}};}ifivars.key_bridge.blocks_edit_key(ivars.surface_id,&key,&physical,mods){ivars.replay.decide(code,false);returntrue;}letnative=super::super::WebViewEditAction::ALL.into_iter().find(|a|a.is_engine_key(&key,mods));letforwarded=matchivars.key_bridge.edit_action(ivars.surface_id,&key,&physical,mods){Some(action)=>Some(ivars.key_bridge.defer_edit(ivars.surface_id,action,key,mods,ivars.document.clone(),)),None=>ivars.key_bridge.forward_key(ivars.surface_id,key,physical,mods),};matchforwarded{Some(id)=>{ivars.replay.forwarded(id,code,held);ifletSome(window)=self.window(){ivars.key_bridge.input_order.forwarded(window,ivars.surface_id,id,code);}true}None=>{lethandled=native.is_some_and(|action|super::edit_command::run_editing_command(self,action));ivars.replay.decide(code,!handled);handled}}}",
        "macOS keyDown 입구"
    );
}

/// host 가 처리하지 않을 키의 버림(`App::discard_forwarded_webview_key`)이 장부 다리와 세 백엔드를 거쳐 사본을 실제로
/// 지우는 데까지 간다. 위임 본문은 그 호출 하나뿐이라 도달하지 않는 조건으로 감싸거나 지우면 본문이 달라진다.
#[test]
fn a_discarded_forward_reaches_the_copy_on_every_backend() {
    for (rel, signature, expected) in [
        (
            "src/host_api/webview/keys.rs",
            "pub fn forward_discarded(",
            r#"{#[cfg(target_os="macos")]self.input_order.discard(id);self.book.borrow_mut().forward_discarded(id);}"#,
        ),
        (
            "src/host_api/webview/linux.rs",
            "pub fn discard_forwarded_key(",
            "{self.key_replay.discard(id);}",
        ),
        (
            "src/host_api/webview/windows.rs",
            "pub fn discard_forwarded_key(",
            "{self.key_replay.discard(id);}",
        ),
        (
            "src/host_api/webview/macos.rs",
            "pub fn discard_forwarded_key(",
            "{self.webview.ivars().replay.discard(id);}",
        ),
        (
            "src/host_api/webview/windows/key_replay.rs",
            "pub(super) fn discard(",
            "{self.hold.borrow_mut().discard(id);}",
        ),
        (
            "src/host_api/webview/macos/key_replay.rs",
            "pub(super) fn discard(",
            "{self.hold.borrow_mut().discard(id);}",
        ),
        (
            "src/host_api/webview/key_hold.rs",
            "pub(crate) fn discard(",
            "{self.held.retain(|h|h.id!=id);}",
        ),
    ] {
        assert_eq!(body(rel, signature), expected, "{rel} `{signature}`");
    }
    // Linux 는 사본 큐(`ForwardedCopies`)와 그것을 가진 `KeyReplay` 가 같은 이름을 쓴다.
    let rel = "src/host_api/webview/linux/key_replay.rs";
    let bodies: Vec<String> = fn_bodies_of(&source(rel), "pub(super) fn discard(")
        .iter()
        .map(|b| squeeze(b))
        .collect();
    assert_eq!(
        bodies,
        [
            "{self.copies.retain(|(n,_)|*n!=id);}",
            "{self.forwarded.borrow_mut().discard(id);}",
        ],
        "{rel} 의 버림"
    );
}
