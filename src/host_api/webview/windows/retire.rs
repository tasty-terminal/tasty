//! 닫는 view의 WebView2 controller를 바로 닫지 않고 빈 문서로 바꾼 뒤 닫는다.
//!
//! controller를 닫으면 브라우저에 걸려 있던 하위 요청이 `WebResourceRequested`를 거치지 않거나 설정한 응답이
//! 적용되지 않은 채 네트워크로 나갈 수 있다. 그래서 자식 창을 숨기고 `about:blank`로 탐색해 옛 문서의 요청을 끝낸
//! 뒤, 그 탐색이 성공으로 끝나면(또는 [`FALLBACK_MS`]가 지나면) 닫는다. 그동안 등록한 처리기는 그대로 남아 요청을
//! 막는다. 빈 문서 탐색이 실패·취소로 끝나면 옛 문서의 요청이 끝났다고 볼 수 없어 시간 초과까지 기다린다.
//! 기다리는 동안 자식 창은 숨기고 입력을 끊는다. 부모 창보다 먼저 사라지지 않도록 메시지 전용 창으로 바꾼다. 앱 종료
//! 중에는 메시지가 더 돌지 않으므로 기다리지 않고 [`close_now`]로 바로 닫는다.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GUITHREADINFO, GetGUIThreadInfo, HWND_MESSAGE, IsChild, KillTimer, PostMessageW,
    SW_HIDE, SetParent, SetTimer, ShowWindow, WM_APP, WM_NCDESTROY, WM_TIMER,
};
use windows::core::{BOOL, PWSTR, w};

/// 빈 문서 탐색이 끝나지 않아도 닫는 시간.
const FALLBACK_MS: u32 = 3000;
/// 닫기 예약 타이머 id. 이 창 클래스에서 다른 타이머를 쓰지 않는다.
const TIMER_ID: usize = 0x5254;
/// 빈 문서 탐색이 끝났음을 창 프로시저에 알리는 메시지.
const WM_RETIRE: u32 = WM_APP + 0x52;

/// 닫기를 기다리는 view.
struct Retiring {
    profile: Option<super::super::http_profile::Profile>,
    controller: ICoreWebView2Controller,
    surface_id: u32,
    /// 빈 문서 탐색이 실패·취소로 끝났다. 시간 초과로 닫을 때 사유를 가른다.
    blank_failed: Rc<Cell<bool>>,
}

thread_local! {
    /// 키는 그 view의 자식 창이다.
    static RETIRING: RefCell<HashMap<isize, Retiring>> = RefCell::new(HashMap::new());
}

/// `hwnd`의 view를 숨기고 빈 문서로 바꾼 뒤 닫는다. 준비가 하나라도 실패하면 바로 닫는다.
/// `parent`는 view 안에 있던 키보드 포커스를 옮길 창이다.
pub(super) fn retire(
    hwnd: HWND,
    parent: HWND,
    controller: ICoreWebView2Controller,
    webview: &ICoreWebView2,
    surface_id: u32,
    profile: Option<super::super::http_profile::Profile>,
) {
    // controller는 숨기지 않는다. 숨긴 view에서는 빈 문서 탐색이 몇 초씩 끝나지 않은 적이 있다(Windows 측정).
    // SAFETY: Drop과 같은 main thread에서 유효한 자식 창과 그 부모에 부른다.
    unsafe {
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // 포커스가 이 view(WebView2 창은 이 창의 자식이다) 안에 있으면 부모로 옮긴다.
        if GetGUIThreadInfo(0, &mut info).is_ok()
            && (info.hwndFocus == hwnd || IsChild(hwnd, info.hwndFocus).as_bool())
            && let Err(e) = SetFocus(Some(parent))
        {
            tracing::debug!("WebView surface {surface_id}: focus move before close failed: {e}");
        }
        // 반환값은 앞선 표시 상태일 뿐 실패가 아니다.
        let _was_visible = ShowWindow(hwnd, SW_HIDE);
        // 반환값은 앞선 사용 가능 상태일 뿐 실패가 아니다. 끈 창과 그 자식은 입력을 받지 않는다.
        let _was_disabled = EnableWindow(hwnd, false);
        // TASTY_WEBVIEW 자체를 옮겨 controller의 부모와 메시지 처리기를 유지한다.
        // 이전 부모가 닫혀도 빈 문서 완료나 타이머를 받을 때까지 요청 차단기가 남는다.
        // SAFETY: 현재 UI 스레드가 소유하고 숨긴 유효한 자식 창이다.
        if let Err(error) = SetParent(hwnd, Some(HWND_MESSAGE)) {
            tracing::warn!("WebView surface {surface_id}: retirement reparent failed: {error}");
        }
    }
    let blank_failed = Rc::new(Cell::new(false));
    match start_blank(hwnd, webview, surface_id, blank_failed.clone()) {
        Ok(()) => {
            // SAFETY: 이 스레드가 만든 자식 창에 타이머를 건다.
            if unsafe { SetTimer(Some(hwnd), TIMER_ID, FALLBACK_MS, None) } == 0 {
                tracing::warn!("WebView surface {surface_id}: close timer failed; closing at once");
                close(hwnd, controller, true);
                return;
            }
            let entry = Retiring {
                profile,
                controller,
                surface_id,
                blank_failed,
            };
            RETIRING.with(|map| map.borrow_mut().insert(hwnd.0 as isize, entry));
        }
        Err(e) => {
            tracing::warn!(
                "WebView surface {surface_id}: blank document before close failed ({e}); \
                 closing at once"
            );
            close(hwnd, controller, true);
        }
    }
}

/// 빈 문서 탐색을 시작하고, 그 탐색이 성공으로 끝나면 `hwnd`에 [`WM_RETIRE`]를 보낸다. 실패·취소로 끝나면
/// `failed`를 세우고 시간 초과(또는 창 파괴)가 닫게 둔다.
fn start_blank(
    hwnd: HWND,
    webview: &ICoreWebView2,
    surface_id: u32,
    failed: Rc<Cell<bool>>,
) -> windows::core::Result<()> {
    let blank: Rc<Cell<Option<u64>>> = Rc::default();
    let blank_start = blank.clone();
    let start = NavigationStartingEventHandler::create(Box::new(
        move |_sender, args| -> windows::core::Result<()> {
            let Some(args) = args else { return Ok(()) };
            let mut uri = PWSTR::null();
            // SAFETY: args는 이 콜백 동안 유효하다. 반환 URI는 호출자가 해제한다.
            unsafe { args.Uri(&mut uri)? };
            // SAFETY: uri는 위 호출이 채운 NUL 종료 문자열이다.
            let is_blank = unsafe { uri.to_string() }.is_ok_and(|u| u == "about:blank");
            // SAFETY: WebView2가 CoTaskMemAlloc으로 할당한 문자열을 한 번만 해제한다.
            unsafe {
                windows::Win32::System::Com::CoTaskMemFree(Some(uri.0 as *const _));
            }
            if is_blank && blank_start.get().is_none() {
                let mut id = 0u64;
                // SAFETY: 위와 같다. 출력 값은 지역 변수다.
                unsafe { args.NavigationId(&mut id)? };
                blank_start.set(Some(id));
            }
            Ok(())
        },
    ));
    let window = hwnd.0 as isize;
    let done = NavigationCompletedEventHandler::create(Box::new(
        move |_sender, args| -> windows::core::Result<()> {
            let Some(args) = args else { return Ok(()) };
            let mut id = 0u64;
            // SAFETY: args는 이 콜백 동안 유효하다. 출력 값은 지역 변수다.
            unsafe { args.NavigationId(&mut id)? };
            if blank.get() != Some(id) {
                return Ok(());
            }
            let mut is_success = BOOL(0);
            // SAFETY: 위와 같다.
            unsafe { args.IsSuccess(&mut is_success)? };
            if !is_success.as_bool() {
                let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                // SAFETY: 위와 같다. 조회 실패면 기본값을 남긴다.
                if let Err(e) = unsafe { args.WebErrorStatus(&mut status) } {
                    tracing::trace!("WebView2 WebErrorStatus query failed: {e}");
                }
                tracing::debug!(
                    "WebView surface {surface_id}: blank navigation before close failed \
                     (status={status:?}); closing when the timer fires"
                );
                failed.set(true);
                return Ok(());
            }
            // 처리기 안에서 controller를 닫지 않고 창 프로시저로 넘긴다.
            // SAFETY: 이 스레드의 자식 창에 메시지를 넣는다. 창이 이미 없으면 실패만 한다.
            // 실패하면(창이 이미 없음) 시간 초과나 창 파괴가 닫는다.
            if let Err(e) = unsafe {
                PostMessageW(
                    Some(HWND(window as *mut _)),
                    WM_RETIRE,
                    WPARAM(0),
                    LPARAM(0),
                )
            } {
                tracing::trace!("WebView close message post failed: {e}");
            }
            Ok(())
        },
    ));
    let mut token: i64 = 0;
    // SAFETY: webview와 처리기는 호출 동안 유효하고 main thread에서 부른다. 토큰은 지역 변수다.
    unsafe {
        webview.add_NavigationStarting(&start, &mut token)?;
        webview.add_NavigationCompleted(&done, &mut token)?;
        webview.Navigate(w!("about:blank"))
    }
}

/// TASTY_WEBVIEW 창 프로시저가 부른다. 닫기를 기다리던 view면 빈 문서 완료·시간 초과·창 파괴에 닫는다.
pub(super) fn on_message(hwnd: HWND, msg: u32, wparam: WPARAM) {
    let due = msg == WM_RETIRE || (msg == WM_TIMER && wparam.0 == TIMER_ID) || msg == WM_NCDESTROY;
    if !due {
        return;
    }
    let Some(Retiring {
        profile: _profile,
        controller,
        surface_id,
        blank_failed,
    }) = RETIRING.with(|map| map.borrow_mut().remove(&(hwnd.0 as isize)))
    else {
        return;
    };
    let reason = match msg {
        WM_RETIRE => "blank document loaded",
        WM_TIMER if blank_failed.get() => "blank navigation failed, timed out",
        WM_TIMER => "timed out",
        _ => "window destroyed",
    };
    tracing::debug!("WebView surface {surface_id}: closing ({reason})");
    close(hwnd, controller, msg != WM_NCDESTROY);
}

/// retire 없이 controller와 child HWND를 바로 닫는다. 앱 종료처럼 메시지가 더 돌지 않을 때 쓴다.
pub(super) fn close_now(hwnd: HWND, controller: ICoreWebView2Controller, surface_id: u32) {
    tracing::debug!("WebView surface {surface_id}: closing at once (app shutting down)");
    close(hwnd, controller, true);
}

fn close(hwnd: HWND, controller: ICoreWebView2Controller, destroy: bool) {
    // SAFETY: 이 스레드의 controller와 자식 창을 한 번 닫는다. 이미 닫힌 핸들 오류는 trace만 남긴다.
    unsafe {
        // 타이머가 이미 울렸거나 걸지 못했으면 실패한다. 닫기에는 영향이 없다.
        if let Err(e) = KillTimer(Some(hwnd), TIMER_ID) {
            tracing::trace!("WebView close timer kill failed: {e}");
        }
        if let Err(e) = controller.Close() {
            tracing::trace!("WebView2 controller Close failed: {e}");
        }
        if destroy && let Err(e) = DestroyWindow(hwnd) {
            tracing::trace!("DestroyWindow failed: {e}");
        }
    }
}
