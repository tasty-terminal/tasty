//! 주기: 게시 키 쥘 곳이 html surface 이고 그 WebView 가 이번 동기화에 보이도록 결정됐으면, Tasty 창이 OS 키 포커스를
//! 가진 동안 그 WebView 에 OS 키 포커스를 준다. Tasty 창의 OS 활성을 다시 관측하면 다시 판정한다. 프레임
//! 동기화(`sync_webviews`)가 표시 적용 뒤 이 판정 하나를 부른다. 사건 하나당 호출은 한 번이다
//! (`state::key_focus_give`). 계약: `docs/design/systems/webview.md`.

use crate::app::webview::webview_sync::key_release::KeyFocusWebView;
use crate::state::MainViewState;
use crate::state::focusing::key_focus_give::KeyFocusGive;
use crate::webview::{GiveOutcome, WindowSample};

/// 사건을 반영한 뒤 주기를 판정한다. `published` 는 이번 동기화의 게시 키 쥘 곳(`key_release::publish_key_holder`),
/// `shown` 은 이번 표시 결정(`apply_reveal`)이다. 대기열에 native 입력이 남았거나 소비 중이면 판정하지 않고 참을
/// 돌려준다(호출자가 의무로 정산한다, `settle_key_focus_due`). 이미 OS 키 포커스를 쥐었으면 부르지 않고 판정한
/// 것으로 둔다. 주는 호출 동안 다리는 같은 surface 의 포커스 획득 알림을 넣지 않는다(`WebViewKeyBridge::begin_give`).
pub(crate) fn give_webview_key_focus<W: KeyFocusWebView>(
    record: &mut KeyFocusGive,
    bridge: &crate::webview::WebViewKeyBridge,
    published: Option<u32>,
    shown: &[u32],
    webviews: &[(u32, &W)],
) -> bool {
    record.apply_events(published, shown);
    let holder_view = published.and_then(|sid| webviews.iter().find(|(s, _)| *s == sid));
    // 창 소유 표본은 다른 사건과 함께 판정 전에 반영한다(재활성 사건). 키 쥘 곳 WebView 가 없어도 창의 다른
    // WebView 로 관측한다.
    let Some(sample) = holder_view
        .or(webviews.first())
        .map(|(_, wv)| wv.window_sample())
    else {
        return false;
    };
    record.observe_window(sample);
    // 창이 OS 키 소유를 잃으면 눌린 엇나간 키의 뗌이 오지 않을 수 있다.
    #[cfg(any(target_os = "linux", test))]
    if sample == WindowSample::NotOwned {
        bridge.clear_stray_keys();
    }
    let (Some(sid), Some(&(_, wv))) = (published, holder_view) else {
        return false;
    };
    if !shown.contains(&sid) || record.judged(sid) || sample != WindowSample::Owned {
        return false;
    }
    if bridge.has_focus_requests() {
        return true;
    }
    // Linux: 창으로 다시 보낸 키가 눌려 있는 동안 주면 그 키의 반복이 페이지 창에 와 다시 창으로 보내며 X focus 를
    // 부모로 돌리고, 다음 동기화가 다시 준다. 눌려 있는지는 X 서버의 키 상태로 본다(뗌이 창 경로에 오지 않았을 수
    // 있다). 미룬 주기는 미룸이 끝난 뒤(`held_give_settled`) 판정한다.
    #[cfg(any(target_os = "linux", test))]
    if bridge.window_key_held() {
        bridge.settle_window_keys(wv.key_map());
        if bridge.window_key_held() {
            bridge.hold_give();
            return false;
        }
    }
    if wv.holds_keyboard_focus() {
        record.judge(sid, None);
        return false;
    }
    #[cfg(any(windows, target_os = "macos", test))]
    bridge.begin_give(sid);
    let outcome = wv.give_keyboard_focus();
    #[cfg(any(windows, target_os = "macos", test))]
    bridge.end_give();
    if outcome == GiveOutcome::Refused(crate::webview::GiveRefusal::NotActive) {
        record.note_not_active();
    }
    record.judge(sid, Some(outcome));
    tracing::debug!(surface_id = sid, outcome = ?record.outcome(), "webview key focus give");
    false
}

/// Linux: 미룬 주기의 미룸이 끝났는지 펌프마다 본다. 창으로 보낸 키가 남아 있으면 X 서버의 키 상태(`key_map`)로
/// 맞춘다. 뗌이 창 경로에 오지 않은 경우(다른 클라이언트의 키보드 잡기 중 뗌, 페이지 창이 받아 다시 보낸 뗌이 창
/// 입력으로 끝나지 않음)와 창 소유 상실도 여기서 끝난다. 참이면 호출자가 그 창의 다음 동기화를 예약한다. 미루는 동안
/// 폴링이 이어지므로(`App::pump_webview_key_events`) 이 확인이 다시 온다.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn held_give_settled(
    bridge: &crate::webview::WebViewKeyBridge,
    key_map: impl FnOnce() -> Option<crate::webview::KeyMap>,
) -> bool {
    if bridge.give_is_held() && bridge.window_key_held() {
        bridge.settle_window_keys(key_map());
    }
    bridge.hold_ended()
}

/// 이번 동기화의 의무를 정한다. 회수 판정이 보류한 후보(`held_release`)나 대기열 때문에 보류한 주기(`held_give`)가
/// 있으면 대기열이 빈 뒤 동기화를 한 번 다시 예약한다(`key_release::key_focus_retry_due`).
pub(crate) fn settle_key_focus_due(state: &mut MainViewState, held_release: bool, held_give: bool) {
    state.webview_key_focus_due = held_release || held_give;
}

/// 소비한 포커스 획득 알림이 선택을 바꾸지 않았는데, 그 surface 가 게시 키 쥘 곳이 아니면서 OS 키 포커스를 쥐었는지.
/// 그러면 다음 동기화의 회수가 달라지므로 호출자가 그 창을 다시 그린다. 그 surface 가 키 쥘 곳이면 다시 그리지
/// 않는다(같은 사건이라 다시 주지 않는다).
#[cfg(any(windows, target_os = "macos", test))]
pub(crate) fn late_focus_needs_sync(
    published: Option<u32>,
    surface_id: u32,
    holds: impl FnOnce() -> bool,
) -> bool {
    published != Some(surface_id) && holds()
}

/// 기록의 마지막 결과가 OS 키 포커스를 준 결과인지.
#[cfg(test)]
pub(crate) fn last_given(record: &KeyFocusGive) -> bool {
    record.outcome() == Some(GiveOutcome::Given)
}
