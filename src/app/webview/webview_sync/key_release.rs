//! W2: WebView 는 키 쥘 곳(`key_focus::webview_key_holder_of`)이 그 surface 이고 이번 프레임에 드러날 때만 OS 키
//! 포커스를 쥘 수 있다. 동기화(`sync_webviews`)가 W1 모드 결정과 표시 술어 관측 뒤, 표시 적용 전에 이 판정 하나를
//! 부른다. backend 는 자기 자식이 실제로 포커스를 가졌을 때만 회수한다.

use crate::state::MainViewState;
use crate::state::focusing::key_focus::webview_key_holder_of;
use crate::state::pointer::webview_overlay::OverlayMode;

/// OS 키 포커스를 쥘 수 있는 WebView. 창의 `PlatformWebView` 와 시험용 WebView 가 구현한다.
pub(crate) trait KeyFocusWebView {
    fn holds_keyboard_focus(&self) -> bool;
    fn release_keyboard_focus(&self);
    /// 키 쥘 곳이 된 이 WebView 에 OS 키 포커스를 준다. 호출 직전에 창 소유와 native 보임을 다시 본다.
    fn give_keyboard_focus(&self) -> crate::webview::GiveOutcome;
    /// 이 WebView 를 가진 창의 OS 키 소유 관측.
    fn window_sample(&self) -> crate::webview::WindowSample;
    /// Linux: 이 WebView 를 가진 창의 X 서버 키 상태. 조회 실패면 `None` 이다.
    #[cfg(any(target_os = "linux", test))]
    fn key_map(&self) -> Option<crate::webview::KeyMap>;
}

impl KeyFocusWebView for crate::webview::PlatformWebView {
    fn holds_keyboard_focus(&self) -> bool {
        crate::webview::PlatformWebView::holds_keyboard_focus(self)
    }

    fn release_keyboard_focus(&self) {
        crate::webview::PlatformWebView::release_keyboard_focus(self)
    }

    fn give_keyboard_focus(&self) -> crate::webview::GiveOutcome {
        crate::webview::PlatformWebView::give_keyboard_focus(self)
    }

    fn window_sample(&self) -> crate::webview::WindowSample {
        crate::webview::PlatformWebView::window_sample(self)
    }

    #[cfg(any(target_os = "linux", test))]
    fn key_map(&self) -> Option<crate::webview::KeyMap> {
        #[cfg(target_os = "linux")]
        return crate::webview::PlatformWebView::key_map(self);
        #[cfg(not(target_os = "linux"))]
        None
    }
}

/// 키 쥘 곳이 아닌 WebView, 또는 이번 프레임에 숨는(모드가 `Hide` 이고 overlay 가 열림) 키 쥘 곳 WebView 가 OS 키
/// 포커스를 쥐면 회수하고 그 surface 의 회수 기록(`MainViewState::webview_key_released`)을 세운다. OS 키 포커스를 쥔
/// WebView 가 있으면 이 창이 OS 포커스를 가진 것이라(`host_window_has_os_focus`) 다른 앱의 포커스를 바꾸지 않는다.
/// 기록은 재회수를 막지 않는다(매 동기화의 `holds_keyboard_focus` 관측이 정한다). 기록은 그 surface 가 키 쥘 곳이
/// 되거나 사라지거나 native 포커스 알림이 오면(`note_native_webview_focus`) 지운다. 입구에서 포커스를 정규화해 그
/// 패스의 닫기와 plugin 덮음 갱신까지 반영한, 다음 입력이 볼 포커스 노드를 읽는다(`webview_key_holder`). 돌려준 키
/// 쥘 곳을 동기화가 native 편집 키 다리에 게시한다(`WebViewKeyBridge::set_key_holder`). `held` 의 surface 는 회수
/// 후보여도 이번에는 회수하지 않는다(`release_after_native_focus_notices` 의 보류). 돌려준 둘째 값은 보류한 회수
/// 후보가 있었는지다.
pub(crate) fn release_webview_key_focus<W: KeyFocusWebView>(
    state: &mut MainViewState,
    core: &crate::core::CoreState,
    overlay_mode: OverlayMode,
    overlay_open: bool,
    webviews: &[(u32, &W)],
    held: &std::collections::BTreeSet<u32>,
) -> (Option<u32>, bool) {
    let holder = webview_key_holder(state, core);
    let revealed = !(overlay_open && overlay_mode == OverlayMode::Hide);
    state
        .webview_key_released
        .retain(|sid| Some(*sid) != holder && webviews.iter().any(|(s, _)| s == sid));
    let mut held_any = false;
    for &(sid, wv) in webviews {
        if (holder != Some(sid) || !revealed) && wv.holds_keyboard_focus() {
            if held.contains(&sid) {
                held_any = true;
                continue;
            }
            wv.release_keyboard_focus();
            state.webview_key_released.insert(sid);
            state.webview_key_give.note_release(sid);
        }
    }
    (holder, held_any)
}

/// Linux X11: 엇나간 키를 창으로 보내려고 X focus 를 부모 창으로 돌린 WebView(`WebViewKeyBridge::take_focus_returned`)를
/// 회수 기록(`MainViewState::webview_key_released`)과 주기 기록의 회수 시도(`KeyFocusGive::note_release`)에 옮긴다.
/// 다음 W2 가 할 회수를 앞당긴 것이다.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn note_focus_returned_by_stray_keys(
    state: &mut MainViewState,
    bridge: &crate::webview::WebViewKeyBridge,
) {
    for sid in bridge.take_focus_returned() {
        state.webview_key_released.insert(sid);
        state.webview_key_give.note_release(sid);
    }
}

/// 탭·workspace 전환으로 활성 탭에서 빠진 webview 의 포커스를 회수하고, 그 회수 시도를 주기 기록에 적는다
/// (`KeyFocusGive::note_release`).
pub(crate) fn release_hidden_pages<W: KeyFocusWebView>(
    state: &mut MainViewState,
    webviews: &[(u32, &W)],
    release: impl IntoIterator<Item = u32>,
) {
    for sid in release {
        if let Some((_, wv)) = webviews.iter().find(|(s, _)| *s == sid) {
            wv.release_keyboard_focus();
            state.webview_key_give.note_release(sid);
        }
    }
}

/// 주소 띠가 키보드 포커스를 새로 얻었고 그 surface 의 페이지가 OS 키 포커스를 쥐었으면 회수하고, 그 회수 시도를
/// 주기 기록에 적는다(`KeyFocusGive::note_release`). 띠가 포커스를 가진 동안에만 OS 포커스를 조회한다
/// (`HtmlAddressBands::sync_page_focus`).
pub(crate) fn release_page_under_band<W: KeyFocusWebView>(
    state: &mut MainViewState,
    webviews: &[(u32, &W)],
) {
    let find = |sid: u32| webviews.iter().find(|(s, _)| *s == sid).map(|(_, wv)| *wv);
    if let Some(sid) = state
        .html_address
        .sync_page_focus(|sid| find(sid).is_some_and(|wv| wv.holds_keyboard_focus()))
        && let Some(wv) = find(sid)
    {
        wv.release_keyboard_focus();
        state.webview_key_give.note_release(sid);
    }
}

/// 프레임 동기화의 회수 판정. 대기열 앞의 아직 소비하지 않은 native 누름 알림을 알림 소비와 같은 전이
/// (`webview_keys::consume_native_focus_requests`, binding 이 맞지 않는 surface 의 알림은 `bound` 가 거른다)로 먼저
/// 소비한 뒤 회수를 판정한다. 그 뒤에도 남은 누름은 모두 전달 키 뒤에 있어 지금 적용할 수 없다(앞 키가 탭·덮개·포커스를
/// 바꿀 수 있다). 남은 알림을 지금 상태의 예측표로 도착 순서대로 적용할 때 키 쥘 곳이 되는 surface 만 회수를
/// 보류하고(`WebViewKeyBridge::pending_holders`, 대기 알림 예측과 같은 걸음) 나머지는 그대로 회수한다. 이번 프레임에 숨는 WebView(모드가 `Hide` 이고 overlay 가 열림)는 보류하지 않는다. 보류한 후보가
/// 있었는지를 돌려주고, 같은 동기화의 주기 자리가 그 값으로 의무를 정한다(`key_give::settle_key_focus_due`).
/// Windows 는 winit 이 누름 메시지와 다시 그리기를 한 회차 안에서 차례로 처리하므로, 누름 알림 뒤 회차 끝 소비
/// 전에 동기화가 올 수 있다. 그 동기화가 앞 포커스 노드로 판정하면 방금 누른 WebView 의 OS 키 포커스를 회수해
/// 뒤따르는 글자 키가 그 페이지에 가지 않는다. 돌려준 값은 키 쥘 곳, 알림으로 포커스가 바뀌었는지, 보류한 회수
/// 후보가 있었는지다.
pub(crate) fn release_after_native_focus_notices<W: KeyFocusWebView>(
    state: &mut MainViewState,
    core: &crate::core::CoreState,
    bridge: &crate::webview::WebViewKeyBridge,
    bound: &dyn Fn(u32) -> bool,
    overlay_mode: OverlayMode,
    overlay_open: bool,
    webviews: &[(u32, &W)],
) -> (Option<u32>, bool, bool) {
    let changed = crate::app::webview::webview_keys::consume_native_focus_requests(
        state, core, bridge, bound,
    );
    let hidden = overlay_open && overlay_mode == OverlayMode::Hide;
    let held: std::collections::BTreeSet<u32> = if hidden {
        std::collections::BTreeSet::new()
    } else {
        bridge.pending_holders(&state.press_forecast(core, bound))
    };
    let (holder, held_any) =
        release_webview_key_focus(state, core, overlay_mode, overlay_open, webviews, &held);
    (holder, changed, held_any)
}

/// 미룬 회수·주기를 다시 판정할 때인지. 의무가 있고 대기열을 다 소비했으면(소비, 그 view 를 지운 `retire_view`, 동기화의
/// 선두 알림 소비 어느 쪽으로 비었든) 의무를 지우고 참이다. 호출자는 그 창의 프레임 동기화를 한 번 예약한다(외부 다시
/// 그리기를 기다리지 않는다). 대기열이 비기 전에 동기화가 판정을 마쳤으면 그 동기화가 이미 의무를 지웠다.
pub(crate) fn key_focus_retry_due(
    state: &mut MainViewState,
    bridge: &crate::webview::WebViewKeyBridge,
) -> bool {
    if !state.webview_key_focus_due || bridge.has_focus_requests() {
        return false;
    }
    state.webview_key_focus_due = false;
    true
}

/// 다음 native 입력이 볼 키 쥘 곳(`webview_key_holder`)을 창의 다리에 게시한다. native 콜백(Windows 메시지 훅, macOS
/// 키 진입점, Linux 키 신호)은 host 상태를 읽지 못하고 게시값으로 편집 키를 판정하므로, 콜백이 다음에 읽기 전에 키
/// 쥘 곳을 바꿀 수 있는 자리마다 부른다: 창 이벤트 처리 뒤(`App::publish_webview_key_holders`), 루프 끝 소비 전,
/// 누름 알림 전이 뒤(`webview_keys::press_and_publish`), 전달 키 처리 뒤(`webview_keys::dispatch_and_apply`), 프레임
/// 동기화. 자리 목록은 원본 가드(`webview_key_holder_publish_sites`)가 고정한다. `bound` 는 실제 소비 입구가 알림을
/// 거르는 binding 판정(`webview_sync::webview_binding_current`)이고, 게시하는 키 쥘 곳과 결과표가 같은 판정을 따른다.
/// 선택된 surface 라도 binding 이 맞지 않으면(엔진이 실행 인스턴스를 바꿨고 옛 view 가 남음) 키 쥘 곳은 없다. 옛
/// view 의 편집 키가 새 인스턴스의 선택으로 열리지 않게 한다. 돌려준 값은 게시한 키 쥘 곳이다.
pub(crate) fn publish_key_holder(
    state: &mut MainViewState,
    core: &crate::core::CoreState,
    bridge: &crate::webview::WebViewKeyBridge,
    bound: &dyn Fn(u32) -> bool,
) -> Option<u32> {
    let published = webview_key_holder(state, core).filter(|&sid| bound(sid));
    bridge.set_key_holder(published);
    // 키 쥘 곳과 같은 정규화 뒤 상태로 대기 알림의 결과표를 함께 게시한다(N1).
    // TODO: S6c 입력 순서 경계 설계가 대체할 임시 장치.
    bridge.set_press_forecast(state.press_forecast(core, bound));
    published
}

/// GTK 대기 이벤트를 건마다 소비하지 않고 비우는 펌프(native 메뉴 poll, binding 이 맞지 않은 view 의 Drop)를
/// 지금 상태로 게시한 뒤 돈다. 그 펌프 안의 native 키 신호는 게시값으로 판정하는데, 펌프는 그리기·Draw 효과가 덮개와
/// 포커스를 바꾼 뒤이자 프레임 동기화 게시 전에 돈다. 앞 게시값으로 판정하면 닫힌 덮개의 표가 유효한 키를 막고 새
/// 덮개 밑 페이지의 키를 연다. 그런 펌프는 Linux(GTK)에만 있어 게시도 Linux 에서만 한다. Windows·macOS 의 메뉴
/// 조회와 view Drop 은 native 입력을 소비하지 않으므로 펌프만 돈다(시험은 Linux 경로를 잰다). `bound` 는 펌프 전에
/// 모은 binding 판정(`MainView::current_bindings`)이다.
pub(crate) fn publish_before_gtk_pump<R>(
    state: &mut MainViewState,
    core: &crate::core::CoreState,
    bridge: &crate::webview::WebViewKeyBridge,
    bound: &Bindings,
    pump: impl FnOnce() -> R,
) -> R {
    #[cfg(any(target_os = "linux", test))]
    publish_key_holder(state, core, bridge, &|sid| bound.contains(&sid));
    // 다른 OS 는 게시할 일이 없어 인자를 쓰지 않는다.
    #[cfg(not(any(target_os = "linux", test)))]
    let _ = (state, core, bridge, bound);
    pump()
}

/// binding 이 맞지 않은 view(`stale`)를 하나씩 지운다: 지금 상태로 게시하고 그 view 를 버린 뒤 그 surface 의 대기열
/// 항목을 지운다(`WebViewKeyBridge::retire_view`). view 의 Drop 이 펌프를 돌면(`publish_before_gtk_pump`) 아직 남은
/// 다음 view 가 그 안에서 누름 알림·전달 키를 넣을 수 있다. 모든 view 의 항목을 먼저 지우고 한꺼번에 버리면 그 항목이
/// 대기열에 남아, 같은 surface 로 새로 만든 view 가 옛 view 의 항목을 받는다(항목에는 view 신원이 없다). 창의 마지막
/// view 를 버리면 누름 장부의 열린 누름을 닫는다(`WebViewKeyBridge::webviews_gone`). 같은 surface 를 곧바로 다시 만드는
/// 동기화(명시적 다시 읽기)에서도 새 view 가 옛 누름의 결정을 이어받지 않는다.
pub(crate) fn drop_stale_views<W>(
    state: &mut MainViewState,
    core: &crate::core::CoreState,
    bridge: &crate::webview::WebViewKeyBridge,
    bound: &Bindings,
    webviews: &mut std::collections::HashMap<u32, W>,
    stale: &[u32],
) {
    #[cfg(any(target_os = "linux", test))]
    let had_views = !webviews.is_empty();
    for &sid in stale {
        let view = webviews.remove(&sid);
        publish_before_gtk_pump(state, core, bridge, bound, || drop(view));
        bridge.retire_view(sid);
        state.webview_key_give.forget(sid);
    }
    #[cfg(any(target_os = "linux", test))]
    if had_views && webviews.is_empty() {
        bridge.webviews_gone();
    }
}

/// `keep`이 거절한 surface의 native WebView와 그 surface별 동기화 기록을 함께 지운다.
pub(super) fn retain_webview_state(view: &mut crate::view::MainView, keep: impl Fn(u32) -> bool) {
    retire_rejected_webviews(
        &mut view.webviews,
        &view.webview_key_bridge,
        &mut view.state.webview_key_give,
        &keep,
    );
    view.webview_runtime.retain(|&sid, _| keep(sid));
    view.webview_applied_settings.retain(|&sid, _| keep(sid));
    view.webview_bed_focus.retain(|&sid, _| keep(sid));
    view.webview_loaded_urls.retain(|&sid, _| keep(sid));
    // 시도 횟수도 같이 지운다 — surface 를 닫았다 열면 예산이 새로 생긴다.
    view.webview_create_attempts.retain(|&sid, _| keep(sid));
}

/// `keep`이 거절한 surface의 native WebView를 지우고 그 surface의 다리 대기열 항목과 키 포커스 주기 기록을 지운다.
/// 창의 마지막 WebView 가 사라지면 누름 장부의 열린 누름을 닫는다(`WebViewKeyBridge::webviews_gone`).
pub(crate) fn retire_rejected_webviews<W>(
    webviews: &mut std::collections::HashMap<u32, W>,
    bridge: &crate::webview::WebViewKeyBridge,
    give: &mut crate::state::focusing::key_focus_give::KeyFocusGive,
    keep: &impl Fn(u32) -> bool,
) {
    let dropped: Vec<u32> = (webviews.keys().copied())
        .filter(|&sid| !keep(sid))
        .collect();
    webviews.retain(|&sid, _| keep(sid));
    for &sid in &dropped {
        bridge.retire_view(sid);
        give.forget(sid);
    }
    #[cfg(any(target_os = "linux", test))]
    if !dropped.is_empty() && webviews.is_empty() {
        bridge.webviews_gone();
    }
}

/// binding 이 맞는 WebView 의 sid 집합(`webview_sync::webview_binding_current`).
pub(crate) type Bindings = std::collections::HashSet<u32>;

impl crate::view::MainView {
    /// 창 view 를 빌린 채 도는 펌프(`MainView::poll_pending_native_menu`)는 세션을 함께 볼 수 없어 그 전에 binding 이
    /// 맞는 sid 를 모은다.
    pub(crate) fn current_bindings(
        &self,
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    ) -> Bindings {
        let current = |&sid: &u32| {
            super::webview_binding_current(&self.webviews, &self.webview_runtime, engine, sid)
        };
        self.webviews.keys().copied().filter(current).collect()
    }
}

/// 다음 입력이 볼 키 쥘 곳. 포커스를 정규화한 뒤 포커스 노드와 복원 안내 안쪽 키 포커스로 대응표
/// (`webview_key_holder_of`)를 읽는다. 프레임 동기화(`release_webview_key_focus`)와 native 포커스 알림 소비
/// (`webview_keys::consume_native_focus_requests`)가 이 값 하나를 다리에 게시한다.
pub(crate) fn webview_key_holder(
    state: &mut MainViewState,
    core: &crate::core::CoreState,
) -> Option<u32> {
    state.normalize_focus(core);
    webview_key_holder_of(
        state.focus_node(core),
        crate::adapters::ui::notices::restore_notice::has_keyboard_focus(&state.popups),
    )
}

/// native 포커스 알림(사용자가 그 native 페이지를 누름)이 그 surface 의 회수 기록을 지운다. 누름이 포커스 노드를 그
/// surface 로 옮기지 못하면 다음 동기화가 다시 회수한다.
pub(crate) fn note_native_webview_focus(state: &mut MainViewState, sid: u32) {
    state.webview_key_released.remove(&sid);
}
