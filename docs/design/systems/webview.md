# WebView 호스트 계약

WebView는 winit 창 안에 놓이는 별도의 OS 자식 창이나 뷰다. Linux는 X11 child window, macOS는 WKWebView subview, Windows는 child HWND를 사용한다. 콘텐츠는 OS의 웹 엔진이 그리고 호스트는 위치·표시·수명·키보드 입력을 관리한다.

이 문서는 세 백엔드가 공통으로 제공할 동작을 설명한다. 선택 이유는 이 문서에 있다.

<a id="계약의-형태--trait-이-아니라-이름이다"></a>

## 공통 API와 플랫폼별 구현

PlatformWebView는 OS별 타입 중 cfg가 하나를 선택한다. 공통 호출부가 쓰는 메서드와 시그니처는
해당 OS 컴파일이 검사한다. 같은 빌드에서 런타임 다형성을 쓰지 않으므로 아래 표의 연산은 trait 없이
같은 이름의 메서드로 맞춘다.

예외는 오버레이 합성 확장(`WebViewOverlayBackend`)이다. 이 trait은 "지원 안 함" 기본 구현을 가진다.
구현하지 않은 OS도 그대로 컴파일되고, WebView 동기화는 시험용 backend로 같은 경로를 검사한다.
호출은 정적 디스패치이며 `dyn`을 쓰지 않는다. 계약은 아래 "egui 오버레이와 native WebView" 절에 있다.

컴파일 성공은 실제 크기·focus·navigation·종료 행동이 같다는 증거가 아니다.
백엔드 변경 때는 아래 계약으로 세 구현을 비교하고 해당 OS에서 동작을 확인한다.

<a id="표면--열둘--drop"></a>

## 제공하는 연산

| 연산 | 입력 | 출력 | 백엔드 차이 |
|------|------|------|-------------|
| `new` | 부모 창 handle · `WebViewBounds` · `scale_factor` · `surface_id` · `Rc<dyn WebViewKeySink>` · `Option<EntryResponseSource>` | `Result<Self, WebViewCreateError>` | Linux 만 `HasDisplayHandle` 을 추가로 요구한다(X11 display 포인터). macOS 는 sink 자리에 `Rc<WebViewKeyBridge>` 를 받고 실패 셋을 전부 `Permanent` 로 분류한다 |
| `set_bounds` | `WebViewBounds` · `scale_factor` | — | macOS 는 Cocoa 가 논리 좌표를 그대로 받아 물리 변환을 쓰지 않는다 |
| `set_visible` | `bool` | — | |
| `release_keyboard_focus` | — | — | 회수는 조건부다 — 아래 "포커스" |
| `load_url` | `&str` | — | Linux 는 로드가 끝난(`Done`) 상태에서 지금 문서의 `#fragment` 주소를 받으면 `Loading` 을 세우지 않는다. `Failed`·`Loading` 상태의 같은 경우와 표기 정규화 차이는 남은 한계다. WebKitGTK 가 이 이동을 load 신호 없이 처리해서다(측정, [html surface §문서 주소와 히스토리](../../surfaces/html/index.md#내부-동작)). macOS·Windows 는 이 경우를 따로 다루지 않으며 미측정이다 |
| `load_html` | `&str` | — | |
| `nav_state` | — | `NavState` | |
| `take_pending_navigations` | — | `Vec<PendingNavigation>` | `user_gesture` 는 Linux 가 `is_user_gesture`, Windows 가 `IsUserInitiated` 에서 옮긴다. macOS 와 Windows 의 같은 문서 fragment 이동은 그 뷰가 받은 OS 클릭으로 정한다 — 아래 "탐색" |
| `set_zoom` | `f64` | — | |
| `set_javascript_enabled` | `bool` | — | 스크립트 게이트가 붙은 webview 에서는 값을 전역 sandbox 설정으로 `gate.set_sandbox` 에 넘기고, 적용하는 값은 문서별 판정이다([HTML Viewer (`com.tasty.html`)](../../surfaces/html/index.md)). macOS 는 전역 preference 를 켜 두고 문서별 값을 navigation 정책의 webpage preferences 로 준다 |
| `attach_script_gate` | `ScriptGate` | — | 첫 로드 전에 부른다. Linux 만 page cache 를 꺼서 뒤로·앞으로 가기도 응답 단계를 거치게 한다([HTML Viewer (`com.tasty.html`)](../../surfaces/html/index.md)) |
| `reload` | — | — | |
| `go_back` · `go_forward` | — | — | 세션 히스토리로 이동한다. 사용자 탐색 큐와 에이전트 히스토리 큐가 부른다([html surface §사용자 탐색·에이전트 히스토리 이동](../../surfaces/html/index.md#내부-동작)) |
| `nav_info` | — | `WebViewNavInfo` | commit 주소의 출처는 Linux 가 WebKitGTK `load-changed` Committed, macOS 가 WKWebView `didCommitNavigation`, Windows 가 WebView2 `ContentLoading` 이다. 주소 선택은 공통 `committed_document_url`(로드가 끝났으면 엔진 현재 주소, 로드 중·실패면 마지막 commit 주소)이다. 이동 가능 여부는 WebKitGTK `can_go_back`·`can_go_forward`, WKWebView `canGoBack`·`canGoForward`, WebView2 `CanGoBack`·`CanGoForward` 다. Windows 는 조회 실패를 웹뷰별 첫 번째만 warn 으로 남긴다. macOS·Windows 는 실 기기 미측정이다([html surface §문서 주소와 히스토리](../../surfaces/html/index.md#내부-동작)) |
| `debug_stop` | — | — | debug 빌드 전용이다. 로드 중지를 재현한다. 사용자 진입점이 없는 조작이라 사용자 탐색 큐와 나눈다 |
| `set_color_scheme` | `ColorScheme` | — | |
| `set_bed_focused` | `bool` | — | 바탕 kind 페이지에 바탕 포커스 상태를 둔다(아래 "바탕 포커스 상태"). Linux는 사용자 스타일시트, macOS·Windows는 스크립트로 둔다 |
| `set_remote_content_allowed` | `bool` | — | 전역 설정 값이다. 실제로 막을지는 이 값과 스크립트 게이트의 문서 단위 원격 허용을 OR 한 실효값으로 정한다(아래 "원격 리소스 차단") |
| `Drop` | — | — | 아래 "수명" |

## 생성 — 부모 handle 과 실패 분류

부모 창은 raw-window-handle로 전달한다. Linux는 Xlib만, macOS는 AppKit ns_view,
Windows는 Win32 hwnd를 받는다. 지원하지 않는 handle은 Permanent 오류다. Linux는 X11(XWayland 포함)로 떴을 때 WebView를 표시한다. 어느 쪽으로 뜨는지는 [선택 규칙](linux-display-backend.md#선택-규칙)이 정한다. 네이티브 Wayland로 떴거나 GTK 초기화에 실패하면 WebView를 만들지 못하고 페이지 영역에 안내가 나온다. 안내의 종류는 [표시 경로 안내](linux-display-backend.md#표시-경로-안내)에 있다.

Linux는 winit Xlib 연결에서 자식창을 만든 뒤 XSync로 서버 처리를 기다리고 별도 GDK 연결에서 조회한다.
XFlush만으로는 연결 사이 순서가 보장되지 않는다.
foreign_gdk_window가 FFI NULL을 Err로 반환하며 panic하는 foreign_new_for_display 바인딩은 직접 쓰지 않는다.
실패하면 방금 만든 X 창을 정리한다. native menu의 XID 변환도 같은 helper를 사용한다.

WebViewCreateError의 Permanent는 즉시 중단하고 Transient는 최대 8 회 시도한다.
창 생성·파괴 이벤트가 다음 시도를 깨울 수 있어 무한 재시도를 하지 않는다.
소스 검사는 알려진 생성→동기화→조회 순서와 NULL 처리만 확인하며 모든 X 경합이나 자원 정리를 증명하지 않는다.

### 첫 표시와 숨긴 탭의 수명

플러그인이 WebView kind에 `lazy_webview = true`를 선언하면 호스트는 열거나 복원한 탭이 처음 표시될 때 네이티브 뷰를 만든다. 기본값은 false다. 이 선언은 화면 생성과 복원 시점의 소유 플러그인에서 가져온다. 같은 kind를 다른 플러그인이 나중에 등록해도 기존 화면의 수명과 이벤트 수신자는 그대로다.

소유 플러그인의 저장 설정 `release_hidden_webview`가 true이면 그 화면이 다른 탭이나 워크스페이스 뒤로 숨을 때 뷰를 해제한다. 팝업이 잠시 가린 화면은 유지한다. 다시 보일 때 마지막으로 요청한 주소 또는 HTML을 다시 로드하고 현재 설정과 스크립트 허용 규칙, 포커스를 적용한다. 페이지 내부 탐색 이력과 입력 중인 값은 복원을 보장하지 않는다. 플러그인은 [생성 이벤트](../../reference/event-catalog.md)를 구독해 상태를 복원할 수 있다.

## 원격 파일 entry 응답 모드

`new`의 선택적 `EntryResponseSource`는 native context를 만들기 전에 정한다. `None`은 일반 WebView이고, `Some`은 원격 파일 entry의 완성된 수신 본문을 제공하는 모드다. source는 `EntryBodyStore`의 weak owner를 참조한다. 서버 파일 URL은 출처·주소 표시·스크립트 판정용이며 client 파일을 여는 명령으로 쓰지 않는다. 전송·크기·연결 계약은 [HTML 전송 계약](../../dev-guide/html-transfer.md), 문서별 스크립트 정책은 [HTML surface](../../surfaces/html/index.md)에 있다.

Linux는 이 모드마다 별도 ephemeral `WebContext`에 `tasty-html-entry` scheme을 등록한다. 하위 파일 협상이 없으면 callback은 현재 store의 정확한 entry URI(fragment 제외)에 대한 GET에만 수신·검사가 끝난 immutable 본문과 MIME을 응답한다. 협상한 경우 같은 문서 identity 아래 root 상대 URI의 GET을 bounded 비동기 대기에 연결하고, 완성된 immutable 응답만 제공한다. 가상 entry URL의 host는 connection epoch·surface·binding·document로 나누고 경로에도 request·transfer를 담는다. 다른 origin·identity·method는 실패시키며 client 파일·네트워크로 대체하지 않는다. navigation 정책은 인가 root 밖의 이동과 새 창 요청도 거절한다. 실제 main-resource identity로 분류한 하위 문서 이동은 이전 source를 retire하고 멈춘 뒤 새 전송·크기 판정·script scan으로 시작한다.

응답에는 `Content-Security-Policy`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`를 붙인다. entry 전용 CSP는 외부 script·CSS·HTTP(S)·상대 리소스·fetch·frame·worker 등을 허용하지 않는다. 하위 파일 모드의 CSP는 같은 origin의 script·CSS·이미지·font·media·fetch·frame을 허용하되 HTTP(S)·worker·object를 막는다. script 실행 여부는 client의 문서별 script gate가 결정한다. DNS prefetch·hyperlink auditing·WebRTC·media stream과 file URL의 파일/범용 접근도 끈다. `allow_remote_content=true`로 설정해도 이 모드의 문서 URI 경계와 CSP는 풀리지 않는다. 일반 WebView의 비동기 content filter 준비만으로 entry 격리를 구현하지 않는다.

완성 본문과 scan은 같은 수신 할당을 사용한다. script Allow 재로드는 그 본문을 재사용하고, 사용자·에이전트 Reload는 새 문서 세대로 다시 받는다. store 교체·close·연결 세대 교체 뒤의 응답은 이전 문서로 게시하지 않는다. disconnect는 완료 본문을 보존하되 새 Reload를 막는다. weak owner가 사라지거나 현재 문서의 URI 경계 밖이면 callback은 실패한다. 인가된 하위 파일의 미완 본문은 native 응답을 보류한다.

현재 attach entry viewer capability는 Linux·Windows·macOS GUI client가 광고한다. Windows는 전용 user-data folder·InPrivate context에서 응답 interception으로 entry와 같은 root의 하위 파일 GET에 답한다. 격리 debug 인스턴스 두 개의 실제 GUI mirror에서 entry·하위 파일 표시, 하위 문서 이동의 새 전송·scan, root 밖 참조 거절, 크기 질문 허용, script 허용과 Reload를 확인했다. macOS는 view마다 nonpersistent `WKWebsiteDataStore`를 두고 `WKURLSchemeHandler`로 entry와 같은 root의 하위 파일 GET에 답한다. headless 서버와 GUI client의 격리 debug 인스턴스에서 실제 GUI mirror의 entry·CSS·이미지 표시, root 밖 참조 거절, 하위 문서 이동의 새 전송·scan, 크기 질문 배너, script 허용과 Reload를 확인했다. 크기 질문의 허용·거절 클릭은 macOS 자동 입력을 쓰지 않아 측정하지 않았다. Reload로 새로 만든 WKWebView는 배율 2 화면의 창에서 정상 표시됐으나, 배율 1 외장 화면의 창에서는 문서 전달과 내부 snapshot이 정상인데도 창에 그려지지 않는 경우를 관측했고 원인은 확인하지 않았다. macOS handler는 main-thread task를 보유해 완료 wakeup에서 polling하고, stop에서 waiter를 제거한 뒤 후속 callback을 보내지 않는다. Windows는 apartment 안에 resource args·deferral·waiter를 보유하며 완료·실패·view close에서 응답을 결정하고 deferral을 끝낸다. 두 어댑터 모두 대기 요청을 256개로 제한하고 완료 직전 native owner를 재검사한다. main-frame 하위 문서 탐색은 cache 유무와 관계없이 새 전송·scan으로 넘긴다. 이 파일 entry 모드는 HTTP(S)를 다루지 않는다. 원격 HTTP(S)는 [별도 native backend](#원격-http-native-backend-가용성)가 맡는다.

## 원격 HTTP 직접 경로

원격 HTTP(S) 문서 view의 HTTP 요청은 모두 문서 endpoint를 거친다. proxy 설정 밖으로 나갈 수 있는 WebRTC(ICE UDP)와 DNS prefetch(client resolver 조회)는 OS별로 다음과 같이 다룬다. Linux는 HTTP view와 TLS 확인용 보조 view에 WebRTC·media stream·DNS prefetch 끄기를 명시한다. hyperlink auditing은 proxy를 거치는 요청이라 HTTP view에서는 끄지 않는다. 실측 범위는 [HTTP bridge](../../dev-guide/html-http-bridge.md#linux-native-context-component)에 있다. Windows(WebView2)와 macOS(WKWebView)는 두 기능을 끄는 설정이 없다. proxy를 지정한 두 view에서는 DNS prefetch 조회가 관측되지 않았다. WebRTC는 원격 HTTP view에만 문서 생성 시 모든 frame에서 WebRTC 생성자를 지우는 같은 스크립트(`src/host_api/webview/http_native/webrtc_mitigation.js`)를 넣어 줄인다. 측정한 경로에서만 확인한 완화이며 차단을 보장하지 않으므로 스크립트를 허용한 문서의 잔여 경로로 남는다. Windows는 등록이 거절되면 view 생성이 실패한다. 로컬·entry view는 이 스크립트를 받지 않는다. 근거와 측정 범위는 [Windows HTTP context](../../dev-guide/windows-http-context.md#direct-network-paths)와 [macOS HTTP context](../../dev-guide/macos-http-context.md#direct-network-paths)에 있다.

## macOS HTTP context

macOS 26 이상 GUI client는 원격 HTTP(S) 문서마다 비영속 `WKWebsiteDataStore`를 만들고 문서 endpoint를 HTTP CONNECT proxy로 지정한다. WebKit은 proxy를 지정해도 loopback 주소에 직접 연결하므로 원격 loopback 호스트는 `*.tasty.localhost` 별칭으로 열고, 직접 loopback 요청은 content rule로 막는다. 인증·별칭·인증서·Reload 계약과 실측은 [macOS HTTP context](../../dev-guide/macos-http-context.md)에 있다.

## Windows 큰 HTML 본문 — host 전용 주소

WebView2 `NavigateToString`은 본문이 UTF-16으로 2 MiB(2,097,152 B)를 넘으면 `E_INVALIDARG`(0x80070057)로 거절하고 탐색을 시작하지 않는다. mermaid 블록이 있는 markdown 문서는 플러그인이 mermaid 스크립트(약 3.5 MB)를 본문에 넣어 이 상한을 넘는다. 그래서 `load_html`은 거절된 본문을 host 전용 주소로 한 번 다시 싣는다(`host_document`, `windows/host_document.rs`). 다시 싣기는 `NavigateWithWebResourceRequest`로 보내고 요청에 로드 번호 머리글 `X-Tasty-Host-Load`를 단다.
- 주소는 `http://v<surface>-<view>.tasty-host-document.invalid/<load>`다. `.invalid`는 이름 해석이 되지 않는 예약 최상위 도메인이다. 응답은 `WebResourceRequested`에서 메모리 스트림으로 보낸다. 처리기가 요청 정보 조회에 실패하면 응답을 설정하지 못한 채 반환한다. 예약 판정 전의 `Request`·`Uri` 조회와 404 선택 전의 `Request`·`Method`·`ResourceContext` 조회가 그렇다. `SetResponse`가 실패해도 응답이 설정되지 않는다. WebView2가 그 뒤에 하는 일은 확인하지 않았다. 응답 헤더는 `Cache-Control: no-store`, `Referrer-Policy: no-referrer`, `X-Content-Type-Options: nosniff`다.
- 다시 싣는 조건은 넷을 모두 만족할 때다. 거절 코드가 `E_INVALIDARG`, 본문이 UTF-16으로 상한 초과, 거절된 로드가 지금 로드, 그 view가 허용됨. 허용은 script gate와 주소 띠가 없는 plugin kind(`RemoteSurface`)의 view만이고, entry 응답 view와 HTTP 직접 경로 view는 필터를 달지 않는다. 다시 싣기도 거절되면 [탐색 상태](#탐색-상태와-실행-소유)의 호출 거절처럼 chrome을 Failed로 끝낸다.
- 필터는 http·https와 포트가 붙은 예약 호스트를 모든 요청 출처에서 받는다. 예약 주소의 main 탐색은 둘만 받는다. 호스트가 보낸 다시 싣기와 commit된 문서의 Reload(WebView2가 보고한 탐색 종류)다. `Navigate`는 탐색 ID를 돌려주지 않고, 탐색 종류(둘 다 새 문서)와 사용자 시작 여부(API 호출도 참)로는 페이지가 시작한 탐색과 가를 수 없다. 그래서 `NavigationStarting`의 요청 머리글(`RequestHeaders`)에서 `X-Tasty-Host-Load`를 읽는다. 페이지에는 새 탐색 요청에 이 머리글을 다는 입력이 없다. 그러나 WebView2는 리다이렉트·다시 읽기·이력 이동에서 앞 요청의 머리글을 다시 보내고, 로드 번호는 문서 주소에도 드러난다. 그래서 판정은 머리글이 있는지가 아니라 그 번호다. 머리글의 로드 번호가 보낸 문서와 맞고, 리다이렉트가 아니며, 그 문서가 아직 어느 탐색에도 묶이지 않았을 때만 받고 그 탐색 ID에 묶는다. commit된 문서의 Reload는 그 탐색 ID를 읽었을 때만 받는다. 머리글이 없는 새 탐색(페이지가 먼저 같은 주소로 가는 탐색 포함)은 본문을 받지 않는다. 예외는 commit된 문서의 탐색 ID 있는 Reload다. 그 Reload는 머리글이 정상적으로 없어도 받고, 머리글 조회가 실패하면 받지 않는다. 조회가 실패하면 닫힌 쪽으로 읽는다. `IsRedirected` 실패는 리다이렉트, `NavigationId` 실패는 묶지 못한 것으로 보고 다시 싣기든 Reload든 받지 않는다. 머리글이 없다는 것은 `Contains`가 성공하고 거짓을 준 때뿐이다. `RequestHeaders`·`Contains`·`GetHeader` 오류와 번호가 아닌 값은 읽지 못한 것으로 보고 받지 않는다. 호스트는 예약 주소를 `load_url`로 열지 않는다. 예약 주소인지는 시작 처리기와 같이 URL 파서로 해석한 호스트만으로 본다. 백분율 부호화한 점·대문자·끝 점도 예약이고, 역슬래시 뒤나 경로·질의에만 접미사가 있는 주소는 예약이 아니다. 해석에 실패한 주소는 원문의 호스트 후보(scheme 뒤 `/`·`\`를 건너뛴 다음 첫 `/`·`?`·`#`·`\` 앞, 그 마지막 `@` 뒤, 첫 `:` 앞)만 백분율 부호를 풀어 본다. 그 로드는 탐색을 보내지 않고 [탐색 상태](#탐색-상태와-실행-소유)의 호출 거절처럼 Failed로 끝난다. 요청 정보 조회가 성공한 요청 가운데 받은 main 탐색의 문서 요청만 본문을 받고, 아래 [플러그인 스크립트 등록](#플러그인-스크립트-등록)에 해당하는 요청을 제외한 나머지(하위 리소스·iframe·POST·표에 없는 주소)는 404다. 본문을 실은 응답을 넘기지 못하면(요청 정보 조회 실패로 응답을 설정하지 못했거나, 200 응답 생성 실패로 404를 보냈거나, `SetResponse` 실패) 그 탐색은 무엇이 commit돼도 Failed로 끝나고 보이던 문서의 본문을 지우지 않는다.
- 본문은 commit된 문서와 보낸 뒤 아직 끝나지 않은 문서만 남긴다. 다시 읽기는 남긴 본문으로 다시 응답한다. 같은 문서 fragment 이동은 요청 없이 `HistoryChanged`에서 지금 문서의 주소를 읽어 알린다. 다른 문서가 commit되면 지운다. 오류 페이지 commit은 지우지 않는다. 렌더 process가 끝나면 commit된 본문만, browser process가 끝나면 모두 지운다.
- 위 둘이 아닌 예약 주소 탐색(본문 안 상대 링크, 페이지가 스스로 연 주소, 그 주소로의 리다이렉트, 이력 이동)은 `NavigationStarting`에서 chrome을 Loading으로 바꾸기 전에 취소한다. 취소는 이미 받은 main 탐색의 기록을 지우지 않는다. 그 탐색의 문서 요청은 계속 본문을 받는다. 취소한 탐색이 chrome의 지금 로드인지는 [탐색 상태](#탐색-상태와-실행-소유)의 규칙으로 가린다. 지금 로드면 그 로드를 Failed로 끝내고, 아니면 그 완료는 chrome을 바꾸지 않는다. 예약 주소로 여는 새 창은 열지 않는다.
- 다시 싣기의 `NavigationStarting`은 API 호출이라 WebView2가 사용자 시작으로 보고하지만 `user_gesture`는 거짓으로 둔다.
- 출처가 about:blank에서 view마다 다른 예약 호스트로 바뀐다. 남은 한계: 문맥 메뉴의 뒤로·앞으로 가기로 지운 앞 문서에 가면 그 탐색은 취소된다. 본문 안 `//host` 형태 링크는 http로 풀린다. 스크롤 위치 복원은 WebView2 기본 동작에 맡긴다. 클립보드 복사는 보안 문맥이 아니라 페이지의 대체 경로(`execCommand`)를 탄다.

## 플러그인 스크립트 등록

Windows GUI에서 소유 플러그인은 [`webview.set_script`](../../reference/api.md)로 같은 surface의 HTML 여러 개가 공유할 스크립트를 등록한다. 큰 HTML을 다시 싣는 조건과 무관하게 작은 문서에서도 쓴다. 호스트는 전달받은 UTF-8 바이트만 메모리에 두며 파일이나 네트워크에서 스크립트를 가져오지 않는다. 등록은 실행을 요청하거나 스크립트 설정을 바꾸지 않는다.

- 대상은 현재 소유 플러그인이 등록한 WebView kind로, 주소 띠와 스크립트 게이트가 없고 HTML mirror가 없는 surface다. entry 응답과 HTTP 직접 경로에는 이 필터가 없다.
- 이름은 1–64자이며 첫 글자는 ASCII 영숫자, 이후에는 ASCII 영숫자와 `._-`를 허용한다. 하나에 최대 8 MiB, surface당 최대 4개, 합계 16 MiB다. 교체할 때 이전 크기를 빼고 계산하며 거절해도 이전 등록은 유효하다.
- 주소는 `http://r<surface>-<token>.tasty-host-document.invalid/<name>`이다. 토큰은 등록마다 무작위 128비트를 16진수 32자리로 쓴다. 이름과 내용이 같으면 같은 주소를 준다. 내용을 바꾸면 새 주소를 주고 옛 주소는 무효가 된다. 이름으로 해제하거나 surface를 닫거나 소유 플러그인이 종료되면 해당 등록이 사라진다. 표는 `RemoteSurface`가 소유하며 native view는 약한 참조만 가진다. 숨김 뒤 view를 새로 만들어도 등록은 유지된다. 이미 전달한 코드를 회수하지는 않는다.
- 소유자가 요청한 `load_html`의 첫 주 문서 탐색에서만 응답을 연다. 큰 HTML은 로드 머리글까지 대조한 `HostLoad`, 작은 HTML은 `about:blank` 또는 HTML data URI로 시작할 때다. 다음 주 문서 탐색, `load_url`, 작성자나 문서 세대 변경, view 종료로 닫는다. WebView2가 SCRIPT 요청의 프레임을 구별해 주지 않아 하위 프레임 탐색이 시작돼도 다음 소유자 로드까지 닫는다. 브라우저의 Reload만으로는 다시 열리지 않는다.
- 예약 호스트 필터에서 GET과 SCRIPT 종류, 현재 문서 허용, 그 surface에 등록된 전체 주소와 WebView2가 준 URI의 일치를 모두 확인한다. 성공하면 `Content-Type: text/javascript; charset=utf-8`, `Content-Length`, `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`로 매번 응답한다. 문서 본문과 스크립트 어느 쪽에도 해당하지 않으면 404다. 스크립트 응답은 문서 commit과 탐색 성공 판정에 관여하지 않는다. 예약 호스트 밖의 원격 차단 정책도 그대로다.

`NavigateToString`은 탐색 ID를 돌려주지 않는다. 소유자 요청과 시작 사이에 이전 문서가 같은 형태의 탐색을 먼저 시작하면 그 탐색이 허용을 소비할 수 있다. 스크립트 요청에는 별도로 무작위 주소가 필요하다. 등록 주소를 외부에 공개하거나 스크립트에 비밀을 넣지 않는다. Windows에서 작은 문서의 실제 시작 URI와 SCRIPT 요청 전달 여부는 실기 확인이 필요하다. 시작 scheme은 debug 로그에 남는다. [예제와 확인 절차](../../dev-guide/plugin-development.md#webview-스크립트-재사용)를 참고한다.

## 좌표 — 논리와 물리를 타입 이름에 남긴다

`WebViewBounds`(논리) 와 `PhysicalWebViewBounds`(물리)는 `to_physical` / `from_physical`
로만 오간다. 레이아웃과 플랫폼 창 API가 각자 `* scale_factor` ·
`/ scale_factor` 를 손으로 적으면 한쪽만 고쳤을 때 조용히 어긋나기 때문이다. 두 타입이
`f32` 가 아니라 `f64` 인 이유(플랫폼 API 와 `scale_factor` 가 `f64` · 소비자가 `as i32` 로
절단)는 타입 정의에 붙어 있다. 왕복은 단위 시험이 세 OS 모두에서 고정한다.

크기 변경은 container와 실제 렌더 target 양쪽에 도달해야 한다.

| 플랫폼 | 크기 전달 |
|--------|-----------|
| macOS | WKWebView setFrame |
| Windows | SetWindowPos와 controller.SetBounds |
| Linux | XMoveResizeWindow와 gtk_window.size_allocate |

Linux foreign GdkWindow 구성에서는 GTK resize·size request만으로 allocation이 갱신되지 않았다.
foreign bind와 직접 size_allocate는 함께 유지하거나 함께 제거한다.

native 창의 위 끝은 포커스 띠 kind(html, `bed_focus`를 선언하지 않은 plugin webview)면 leaf 위쪽 띠 행(정수 물리 px) 아래이고, 그 아래에 host 주소 띠 높이를 더한다. 띠 행은 kind 분류로 계산하므로 chrome이 그려지기 전 첫 프레임에도 비어 있다(`src/app/webview/webview_sync/page_geometry.rs`의 `edge_reserved`). bed kind(markdown)는 띠 행을 비우지 않는다. 주소 띠(`address_band`)를 켠 bed kind도 그 높이(`html_content_top`)는 더하므로, bed kind에서 0인 것은 띠 행 예약뿐이다. 페이지 높이는 `page_bounds`(같은 파일)가 정한다. 띠 행을 빼기 전 본문(leaf 높이에서 주소 띠와 아래 여백을 뺀 값)이 양수였는데 띠 행 예약으로 1 물리 px 미만이 되면 native 창을 숨긴다. 그 본문이 1 px 미만의 양수여도 같다(예: 본문 0.75가 띠 2 px로 -1.25가 되는 경우). 1 px 창을 leaf 아래로 밀어 남기지 않는다. 띠 행을 빼기 전 본문이 이미 0 이하이면(주소 띠·여백이 본문을 다 썼다) 띠 예약과 무관한 기존 동작대로 띠가 없을 때와 같은 자리(leaf 위 끝 + 주소 띠)에 1 px 창을 둔다. 띠 행 예약이 0이면(bed kind) 본문이 1 px 미만의 양수여도 그 자리에 1 px 창을 유지한다(`src/app/webview/webview_sync/tests/edge_tests.rs`의 `an_edge_that_takes_a_sub_pixel_body_hides_the_page`). Windows는 물리 사각형을 반올림해 창에 준다(`PhysicalWebViewBounds::pixels`). 논리 px로 내렸다 올린 값이 61이 아니라 60.999…가 되어 자르면 한 줄 위에 놓이기 때문이다. native 창은 egui보다 위에서 마우스를 직접 받는다. Linux는 WebView를 leaf rect의 좌우·아래에 꽉 채우고, 분할선 hit 띠와 창 리사이즈 밴드가 겹치는 부분만 `set_native_holes`로 X 창의 input shape에서 뺀다. 구멍은 `state::webview_edges::{host_input_zones, webview_input_holes}`가 host 판정과 같은 정수 픽셀 구간으로 계산한다. 분할선은 `find_divider_at`의 열린 구간 `|p - d| < reach`, 창 가장자리는 `resize_direction_at`의 `x <= band`·`x >= 너비 - band`다. WebView 기준 좌표는 `set_bounds`와 같이 반올림한 X 창 사각형에서 잰다. Linux 백엔드는 이 구멍을 XFixes `SetWindowShapeRegion`으로 X 창에 물리 px 그대로 설정한다. GDK input shape는 GDK 논리 px 단위라 배율 2에서 홀수 경계를 나타내지 못한다. macOS는 같은 구멍을 `KeyWebView`의 `hitTest:` 제외에 더한다(그림 mask에는 넣지 않는다). macOS에서 그 구멍이 포인터에서만 빠지고 그림에는 남는 것은 이 트리의 `host_api::webview::macos` 단위 시험(`host_input_zones_are_subtracted_from_the_pointer` · `host_input_zones_stay_in_the_drawing`)이 지킨다. 실제 마우스 끌기로 확인하는 macOS VM 시험은 이 트리에 없다 — 위 단위 시험은 실제 끌기가 아니다. Windows는 이 처리가 없다. 두 OS 모두 `webview_edge_inset`의 pane 외곽 여백도 둔다. 같은 호출(`set_native_holes`)은 포커스를 받지 않는 팝업(복원 안내·단축키 도움말, 덮지 않고 바깥 클릭으로 닫히지 않는 plugin 팝업)의 사각형(`quiet_popup_rects`)도 `notice_clip_holes`로 받아 그림과 포인터에서 함께 뺀다. Linux는 그 영역을 `ShapeBounding`에서 빼고 `ShapeInput`에서는 host 입력 영역과 합쳐 뺀다. Windows·macOS는 그 영역만 창 region·layer mask와 hit-test에서 뺀다([레이아웃 저장](../../features/layout-persistence/index.md)의 복원 안내 절). 단축키 도움말 구멍의 macOS·Windows 동작은 측정하지 않았다.
X 창에는 물리 px를 주고, GTK resize·size_allocate에는 GDK 창 배율로 나눈 논리 px(올림)를 준다. GTK 크기 단위는 논리 px라 물리 px를 그대로 주면 GDK 배율이 2일 때 페이지 viewport가 X 창의 두 배가 된다. winit 배율과 GDK 배율은 출처가 달라(`Xft.dpi`·`WINIT_X11_SCALE_FACTOR` / `GDK_SCALE`·XSETTINGS) 서로 대신하지 않는다. 이 규칙은 `GDK_SCALE=2`에서 측정했고, XSETTINGS로 배율이 정해지는 GNOME 세션에서는 측정하지 않았다.
활성·비활성 탭 생성, 전환, 확대·축소, 분할에서 부모와 렌더 자식 크기를 비교한다.
원인을 ConfigureNotify 누락 하나로 확정하지 않는다.

<a id="스레드--셋-다-send-지만-강제의-세기가-다르다"></a>

## 스레드 제약과 추가 검사

세 타입 모두 `Rc` · raw pointer · COM 객체를 필드로 가져 **auto-trait 상 자연 `!Send`** 다.
안전한 Rust 로는 다른 스레드로 옮길 수 없다. 추가 검사는 백엔드마다 다르다.

| 백엔드 | 컴파일 시점 | 실행 시점 |
|--------|-------------|-----------|
| Linux | `!Send` | `assert_origin_thread()` 가 생성 스레드와 현재 스레드를 비교해 **release 에서도** panic 한다 |
| macOS | `!Send` + `MainThreadMarker::new()` 가 생성 자체를 main thread 로 제한 | 없음(생성이 이미 막는다) |
| Windows | `!Send` | 없음. `CoInitializeEx(COINIT_APARTMENTTHREADED)` 가 같은 스레드 가정을 세운다 |

Linux는 X11 핸들을 잘못된 스레드에서 쓰면 정의되지 않은 동작(UB)이 생길 수 있어 release에서도 생성 스레드를 검사한다.

<a id="수명--부모가-먼저-죽을-수-있다"></a>

## 수명 — 부모 창이 먼저 닫히는 경우

PlatformWebView의 Drop이 OS 자원을 정리하며 부모 winit 창이 먼저 사라진 경우도 처리한다.

- Linux: 정리 구간에 GDK error trap을 설치한다. webview.destroy → gtk_window.hide+GTK pump →
  gtk_window.close+pump → GDK 연결 sync → XDestroyWindow+XSync+pump 순서다. hide·close는 예약형이므로 pump가 실제 순서를 완성한다.
  X 창은 winit 연결로 파괴하고 GDK는 자기 연결로 요청을 낸다. X 서버는 연결 사이의 처리 순서를 보장하지 않으므로 파괴 전에 GDK 연결을 sync한다.
  trap은 push 이후의 요청만 잡는다. drop 직전 `set_visible(false)`의 hide처럼 trap 전에 낸 GDK 요청도 이 sync가 파괴보다 먼저 처리시킨다.
  남은 X 오류는 warning으로 기록한다. trap만 두고 순서를 생략하지 않는다.
- macOS: removeFromSuperview 뒤 ARC가 자원을 정리한다.
- Windows: 자식 창을 숨기고 입력을 끊은 뒤(view 안의 키 포커스는 부모 창으로 옮긴다) `about:blank`로 탐색하고 3초 타이머를 건다. 그 탐색이 성공으로 끝나거나, 탐색이 끝났는지와 관계없이 타이머가 울리면 controller.Close 뒤 DestroyWindow를 호출한다(탐색이 실패·취소로 끝나면 타이머를 기다린다)([원격 콘텐츠 차단](../../surfaces/html/index.md#원격-콘텐츠-차단)이 닫는 순간에도 유지되게 하는 순서다. 빈 문서로 바뀐 뒤 닫는 경우에만 그렇다). 탐색을 시작하지 못하거나 타이머를 걸지 못하면 기다리지 않고 바로 Close 뒤 DestroyWindow를 호출한다. 기다리는 자식 창은 메시지 전용 창(`HWND_MESSAGE`) 밑으로 옮기므로 부모 창이 먼저 파괴되어도(창 닫기) 빈 문서 완료나 타이머까지 기다린다. 옮기지 못하면 warning으로 기록하고, 자식 창이 부모와 함께 파괴될 때 그 파괴 알림에서 바로 Close한다. 앱 종료가 시작된 뒤 닫는 view는 event loop가 끝나 탐색 완료·타이머가 오지 않으므로 기다리지 않고 바로 Close 뒤 DestroyWindow를 호출한다. 이미 닫힌 경우는 trace로 기록한다.

종료 회귀를 재현할 때는 실제 native webview가 생성된 것을 먼저 확인하고 탭 닫기와 창 닫기를 구별한다.
보이던 webview가 overlay 없이 곧바로 제거되는 경로(원격 attach mirror의 surface 변환처럼 구조 변경이 왕복 뒤에 도착하는 경우)도 따로 확인한다.

<a id="탐색-상태--소유는-도메인-모델이다"></a>

## 탐색 상태와 실행 소유

`PlatformWebView`와 native handle, geometry·표시 cache는 `MainView`가 소유한다.
[App의 동기화 adapter](../../../src/app/webview/webview_sync.rs)는 원 Engine의 실행 차용과 그 View의 native handle을 함께 받아 gate 설치, host-load 표시, load·reload, 탐색 상태 반영을 실행한다. 첫 로드 전에 script gate와 sandbox 값을 설치한다. surface 실행 인스턴스가 바뀌면 기존 native binding과 navigation proof를 폐기한다.

NavState(Idle·Loading·Done·Failed)는 tasty-model의 OS 비의존 값이다.
App adapter가 native backend의 현재 상태를 읽어 구조 트리 leaf 칸에 든 `RemoteSurface`의 관측값에 반영하고, egui chrome은 `SurfaceRead::remote_webview()`의 조회 값으로 표시한다. CoreState의 확정 구조가 native handle이나 탐색 실행을 소유하지 않는다.
`nav_state`는 현재 상태를 읽고 `take_pending_navigations`는 쌓인 요청을 꺼내 비운다.
Done·Failed 전이는 마지막에 시작하거나 요청한 로드의 종료만 따른다. 앞 로드의 늦은 종료는 새 로드의 Loading을 바꾸지 않고, web process 종료는 세대와 관계없이 Failed다. Windows `Navigate`·`NavigateToString` 호출이 거절되면 탐색이 시작되지 않아 종료 신호가 없으므로 그 로드를 Failed로 끝낸다. 요청 뒤 거절까지 새 main 탐색이 시작하지 않았으면 거절된 로드가 자기 세대를 현재로 남겨, 그보다 앞서 시작한 탐색의 늦은 종료가 Failed를 바꾸지 못하게 한다. 거절 전에 시작한 탐색이 있으면 그 세대를 두고 그 탐색의 종료를 따른다. 늦게 나간 앞 요청의 거절은 새 로드를 덮지 않는다. Windows 완료의 `NavigationId`를 읽지 못하면 그 완료는 chrome 상태를 바꾸지 않는다. host 전용 주소 탐색을 시작 전에 취소했으면 다음 경우에만 그 탐색을 지금 로드로 보고 Failed로 끝낸다. 요청 뒤 아직 시작한 탐색이 없는 구간(세대가 빈 구간)에서는 리다이렉트가 아닌 시작이 지금 호스트 로드가 보낸 탐색일 때다. 그 근거는 다시 싣기 머리글의 번호가 지금 호스트 로드 번호와 같은 것이다. 머리글을 읽지 못한 시작은 그 로드의 다시 싣기를 보냈고, 그 시작이 아직 없으며, 취소한 시작이 그 다시 싣기의 주소일 때만 그렇게 본다. 보이는 문서 주소의 Reload가 머리글을 읽지 못해 취소돼도 기다리는 로드와 세대는 그대로다. 지목도 그대로지만, 그 취소가 호스트 `reload()` 기록을 꺼내면(아래 예외, 종류도 읽지 못한 경우 등) 지목은 지운다. 머리글이 없는 시작(페이지 탐색)과 앞 로드의 번호를 다시 보낸 다시 읽기·이력 이동·리다이렉트는 지금 로드가 아니다. 이 구간의 지금 로드는 탐색 ID를 읽지 못했어도 Failed로 끝내고, 그때 세대는 거절된 로드의 세대로 둔다. 기다리던 탐색을 잃은 로드를 Loading에 두지 않기 위해서다. 세대가 있을 때는 그 탐색 ID가 지금 세대인 리다이렉트만 지금 로드이고, 탐색 ID를 모르는 취소는 지금 로드로 보지 않는다. 취소는 지금 로드이고 리다이렉트가 아닐 때만 원격 차단 지목을 소비한다. 예외로 호스트 `reload()`의 Reload일 수 있는 시작을 취소하면(머리글 조회 실패, 탐색 ID 없음, 리다이렉트 조회 실패, 종류 조회 실패) 그 기록을 꺼내고, 지금 로드든 아니든, 리다이렉트로 보든 아니든 그 Reload가 세운 지목을 지운다. 지목 판정은 `IsRedirected` 조회 실패를 리다이렉트가 아닌 것으로, `NavigationKind` 조회 실패를 가릴 수 없는 종류로 본다. 본문·세대 판정은 앞의 실패를 리다이렉트로, 뒤의 실패를 Reload가 아닌 탐색으로 본다. 남기면 관계없는 다음 main 탐색이 호스트 요청처럼 받아진다. 지목의 일반 규칙은 [원격 리소스 차단](#원격-리소스-차단)에 있다. 앞 탐색의 리다이렉트 취소는 새 요청을 Loading으로 두고 세대를 바꾸지 않는다. host 전용 문서 표도 ID를 읽지 못한 commit·완료로는 지금 main 탐색의 기록·본문·취소 기록을 바꾸지 않는다. OS별 세대 출처는 [HTML Viewer (`com.tasty.html`)](../../surfaces/html/index.md)에 있다(Linux는 신호 순서).
드러날 자리에서 로드를 기다려 숨긴 WebView는 backend가 탐색 상태를 바꾼 이벤트 루프 회차 끝에 그 창을 그 변화마다 한 번 다시 그린다(`src/app/webview/webview_sync/reveal_wake.rs`). 다시 그린 프레임은 먼저 `RemoteSurface`에 반영된 기존 관측값으로 chrome·타일을 그리고 그다음 동기화한다(`src/app/frame/view_frame.rs`의 `redraw_main_window`). 그 동기화가 Done을 보면 입력 없이 페이지를 드러낸다. 숨김이 아닌 모드에서 대상 팝업이 떠 있으면 드러냄이 Done을 본 동기화보다 늦다. 페이지는 Done과 표시 조건이 함께 충족될 때 드러낼 후보가 된다(`src/app/webview/webview_sync.rs`의 `reveal`). 연결된 원격 entry가 아직 받는 중이면 Done을 봐도 후보가 아니다. 후보가 된 동기화에서 직전에 그린 오버레이 그림의 페이지 목록이 새 후보 목록과 다르면 그림이 준비되지 않은 것이다(`overlay_reveal_ready`, `src/state/pointer/webview_overlay.rs`). 그 동기화는 후보 페이지를 숨긴 채 다음 프레임을 요청하고(`src/app/webview/webview_sync/overlay_settle.rs`의 `settle_reveal`·`apply_reveal`), 그림은 이 동기화가 정한 후보 목록(`planned_pages`)으로 다음 프레임에 만든다. 그림 위치가 주 표면이거나 이미 보이는 오버레이 창이면 그 프레임에 그림이 present된 뒤의 동기화가 페이지를 드러낸다. 같은 동기화에서 대상 팝업이 처음 떠 별도 오버레이 창이 필요하면 아래 "창 단위 오버레이 host"의 순서를 따른다. 숨긴 host에 present한 그림의 모드·그림 위치가 그때 판정과 맞아야 host를 보이고(`src/app/webview/webview_sync/overlay_host_settle.rs`의 `drive_host` 준비 판정), 보이는 host에 present한 그림이 다시 그때 조건과 맞아야 페이지를 드러낸다. 두 present가 각각 그때 조건을 충족하면 Done을 본 동기화 뒤 최소 두 프레임이 들고(시험 `a_popup_bootstraps_the_host_then_reveals_after_its_present`), 그 사이 조건이 바뀌면 더 든다. 예를 들어 첫 추가 프레임에 host 상한 때문에 모드가 투명에서 불투명으로 낮아지면 그 프레임에는 host가 숨은 채 남고, 두 번째 추가 프레임에 host가 보이며, 세 번째에 페이지를 드러낸다(시험 `a_lower_ceiling_downgrades_without_blocking_the_main_surface`). 아래 "모드 결정"의 오버레이 드러냄 조건과 같은 순서다. native Failed를 처음 반영한 동기화는 페이지를 숨긴 채 다시 그리기를 요청하고, 다음 프레임이 오류 타일을 그린다. 받기를 마친 원격 파일 entry의 native 실패도 같은 오류 타일로 보인다(`received_chrome_state`, `src/adapters/ui/surface/html_receive.rs`).

web process가 끝나면 backend는 그 사실을 따로 기록하고(`take_content_process_ended`), 동기화 adapter가 다음 동기화에서 꺼낸다. 호스트가 HTML 본문으로 실은 페이지(markdown처럼 주소가 아닌 본문을 `load_html`로 실은 경우)는 마지막으로 실은 본문 기록을 지워 같은 본문을 다시 싣는다. 엔진은 그 로드에서 web process를 새로 띄운다. 이런 페이지는 새로고침 수단이 문서 안에 있고, 플러그인이 같은 본문을 다시 보내도 adapter가 로드를 건너뛰므로 다른 복구 경로가 없다. 주소로 연 페이지와 attach mirror 문서는 사용자가 이동한 위치를 덮지 않도록 다시 싣지 않고 Failed로 둔다. Windows는 렌더러 process 종료만 기록한다. 브라우저 process가 끝난 WebView2는 같은 WebView로 다시 탐색할 수 없기 때문이다. 세 backend 모두 종료 처리기에서 상태를 기록한 뒤 창에 그리기를 한 번 요청한다(순서는 `src/host_api/webview/process_end.rs`의 `end_process`). Windows는 `ProcessFailed` 처리기가 두 종료 모두에서 `RedrawWindow`의 `RDW_INTERNALPAINT`로 요청한다. 처리기가 이미 처리 중인 WM_PAINT 안에서 불리면 뒤따르는 paint는 따로 보장하지 않는다. Linux는 `web-process-terminated` 처리기가 winit 부모 X 창에 노출을 만드는 `XClearArea`를 보내고, winit은 그 Expose를 RedrawRequested로 넘긴다. 이 신호는 이벤트 루프 회차 안의 GTK 처리에서 오고 그 회차는 그리기를 요청하지 않기 때문이다. Linux의 깨움에는 두 조건이 있다. GDK는 winit과 다른 X 연결로 이벤트를 받으므로 GTK 처리는 WebView 폴링이 도는 동안에만 일어난다(`src/app/webview/webview_keys.rs`의 `webview_poll_needed`: 보이는 페이지가 있고, 창이 최소화되지 않았고, OS 포커스를 가진 동안). OS 포커스를 잃은 창은 다른 이벤트가 없으면 종료 신호를 처리하지 않을 수 있다. 처리기가 돌아도 `XClearArea`는 부모 창 중 노출됐거나 backing store에 남은 영역에만 Expose를 만들므로, 최소화했거나 그 영역이 모두 가려진 창은 깨우지 못할 수 있다. macOS는 `webViewWebContentProcessDidTerminate:`가 부모 winit 뷰에 `setNeedsDisplay`를 요청하고, winit은 그 뷰의 `drawRect:`를 RedrawRequested로 넘긴다. 이 요청들은 입력 없이 쉬고 있는 창을 깨운다. Linux는 앞의 두 조건을 채운 창(포커스를 가졌고 부모 영역이 보이는 창)에서만 그렇다. 깨움으로 온 프레임은 먼저 기존 관측값으로 그린 뒤 동기화에서 같은 본문을 다시 싣거나 Failed를 반영한다(`src/app/frame/view_frame.rs`의 `redraw_main_window`). 이어지는 프레임은 그 동기화가 반영한 탐색 상태로 표시를 고른다(`src/app/webview/webview_sync.rs`의 탐색 상태 반영, `src/adapters/ui/surface/webview_chrome.rs`). 같은 동기화에서 본문을 다시 실었으면 그 로드가 상태를 Loading으로 바꾸므로 오류 타일 대신 로딩 표시가 온다. 오류 타일은 Failed가 남아 반영된 경우에만 그린다.

macOS에서 측정한 결과(2026-11-26, macOS arm64 테스트 머신의 격리 인스턴스, debug 빌드): 보이는 markdown view의 web content process만 SIGKILL로 끝내면, develop `ce512bf9fe` 빌드는 입력 없이 60초 동안 다시 싣지 않았고 조작 하나를 주자 다음 동기화에서 같은 본문을 다시 실었다. `6130b4f1b5`와 같은 트리의 빌드는 입력 없이 같은 본문을 다시 실어 종료 뒤 0.1초 안에 로드를 마쳤다(세 번, 터미널 옆 분할과 탭 하나 배치). Windows에서 측정한 결과(2026-11-26, develop `2e7d9fd802`에 그리기 요청을 더한 debug 빌드, Windows x64 테스트 머신의 격리 인스턴스): 보이는 markdown view의 WebView2 렌더러 process만 끝내면 입력 없이 같은 본문을 다시 실어 종료 뒤 0.1초 안에 로드를 마쳤다(두 번). 이 빌드는 지금 처리기와 같이 상태를 기록한 뒤 그리기를 한 번 요청한다. Linux에서 측정한 결과(2026-11-26, aarch64 Linux의 Xvfb 격리 인스턴스, debug 빌드): 보이는 markdown view의 `WebKitWebProcess`만 끝내면, develop `ce512bf9fe` 빌드는 입력 없이 60초 동안 끝난 process의 마지막 그림을 둔 채 다시 싣지 않았다. `8843ade029`와 같은 내용의 빌드는 입력 없이 같은 본문을 다시 실어 종료 뒤 1초 안에 로드를 마쳤다(세 번, 같은 두 배치). Linux·macOS 측정 빌드의 종료 처리기는 지금과 같게 동작한다.

명시적 새로고침이 지금 실린 본문을 그대로 다시 보내면(`webview.set_url`의 `explicit_reload`) 동기화는 그 native WebView를 버리고 같은 프레임에 새로 만든다(`src/app/webview/webview_sync/explicit_rebuild.rs`). web content process가 살아 있는 채 그리기만 멈추면 공개 API로 감지되지 않고 종료 콜백도 오지 않는다. 같은 본문은 다시 싣지 않으므로, 새 view를 받는 것 말고는 새로고침으로 벗어날 수단이 없다. 버리는 순서는 binding이 맞지 않은 view와 같다(그 view를 뺀 키 소유 게시 → Drop → 대기열 정리, 탐색 증명 무효화). 숨김 보류 기록도 지운다. 새 view는 첫 문서로 그 본문을 싣고 세션 저장소는 비어 있으므로 스크롤 위치를 이어받지 않는다. 본문이 다르면 지금처럼 같은 view에 싣는다. 요청의 출처는 최신 요청이 정하므로 일반 요청이 뒤에 오면 앞의 명시적 요청은 효과가 없다. 호스트가 주소로 보낸 요청, 원문 entry 주소를 싣는 attach html viewer mirror 문서, HTTP 세션 문서는 대상이 아니다. attach markdown mirror처럼 plugin이 렌더한 본문을 `webview.set_url`로 싣는 문서는 plugin이 표지를 보내면 다시 만든다. 주소 제외는 호스트가 보낸 요청을 기준으로 하며, 사용자가 본문 문서에서 다른 곳으로 이동한 native 위치는 보지 않는다. Windows가 큰 본문을 호스트 전용 주소로 다시 싣는 문서도 요청은 본문이라 대상이다. 새 view가 새 web content process를 받는지는 엔진의 process 배치가 정하고 이 코드가 정하지 않는다. 지원 여부는 capability `ipc.webview-explicit-reload`(`crates/tasty-ipc/src/webview_reload.rs`)가 알린다.

플러그인 배너와 HTML 안내는 `debug.webview.overlay`의 `banner` 대상이다. 팝업과 같은 경로로 각 카드의 사각형과 페이지의 교집합만 잘라낸다. 주소 띠 아래에서 페이지가 시작하며 카드의 표시·교체·종료는 페이지 위치를 바꾸지 않는다. [배너 시스템](banner.md)의 Surface 큐에서 현재 보이는 카드만 대상이다.

HTML 배너는 [값 snapshot과 요청](../../../src/runtime/surfaces/html_script.rs)을 사용한다. 스크립트 안내의 Allow·Dismiss·Reshow와 원격 콘텐츠 안내·주소 칸 표지의 RemoteAllow·RemoteDismiss·RemoteReshow 요청은 표시 당시 `DocumentRecord`, `SurfaceBinding`, 원 `HtmlScriptState`의 weak identity에 묶이고 한 번만 소비된다. App은 현재 surface와 문서가 일치할 때만 요청을 적용한다. 프레임에서는 배너 렌더 뒤 요청을 적용하고 `finish_redraw` 뒤 같은 호출 흐름에서 native 동기화를 수행하므로, 허용 상태 갱신이 reload보다 먼저다. 문서별 허용 정책은 [HTML Viewer (`com.tasty.html`)](../../surfaces/html/index.md)을 유지한다.

사용자 navigation proof의 원본은 AppServices가 보유한 `NavigationProofs`다. App adapter는 plugin 통지 전에 원 View·surface·페이지 작성자·resource identity를 기록하고, 프레임 끝에 owner takeover와 사라진 surface를 반영한다. IPC `RequestScope`는 원 View의 weak identity와 현재 Engine 실행 문맥으로 proof를 한 번 소비한다. 닫힌 View나 교체된 resource의 기록은 새 대상에 사용할 수 없다.

PendingNavigation은 URL과 user_gesture를 포함한다. Linux는 WebKit is_user_gesture,
Windows는 IsUserInitiated를 사용하며 실패 시 warning과 false로 처리한다. 같은 문서 fragment 이동은 아래 별도 경로를 탄다.
macOS의 WKNavigationAction 공개 API에는 같은 값이 없다. `navigationType`·`buttonNumber`·`modifierFlags`는 스크립트가 만든 합성 이벤트에도 채워질 수 있어 근거로 쓰지 않는다.
대신 WebView가 OS에서 직접 받은 왼쪽 클릭을 근거로 한다(`click_gesture::ClickGesture`).
- `KeyWebView`의 `mouseDown:`이 클릭을 기록하고 `mouseUp:`이 시각을 뗀 때로 옮긴다. 이 경로는 누름 알림(`note_press`)과 같다. 페이지 스크립트의 `dispatchEvent`·`click()`·`location.hash` 변경은 NSResponder를 거치지 않으므로 클릭을 만들지 못한다.
- 클릭 뒤 1초 안에 탐색 결정에 들어온 main frame 탐색 하나만 `user_gesture`가 참이다. 1초는 WebKit이 사용자 제스처를 타이머로 넘겨주는 상한(`UserGestureToken::maximumIntervalForUserGestureForwarding`)과 같다. 클릭 처리기 안의 `location.hash` 변경(Markdown 폴더 버튼)이 여기에 해당한다.
- 서브프레임 탐색은 참이 되지 않고 클릭을 소비하지도 않는다. 시간이 지난 클릭은 버린다.
- macOS에서 키보드로 링크·버튼을 활성화한 탐색(Enter·Space)은 새 클릭을 만들지 않는다. 앞선 OS 클릭이 1초 안에 아직 소비되지 않았다면 그 클릭으로 참이 될 수 있다. Linux 엔진은 키 입력도 제스처로 보고하고, Windows의 같은 문서 이동은 아래의 키 증명을 쓴다. macOS에서 전체 키보드 접근 설정 없이 Tab이 버튼에 가는지는 측정하지 않았다.
- 사용 API의 최소 macOS(MacOSX SDK 26.2 헤더): `NSResponder` `mouseDown:`·`mouseUp:`은 가용성 표기가 없다. `WKNavigationAction`의 macOS용 `buttonNumber`·`modifierFlags`는 개별 표기 없이 클래스의 `API_AVAILABLE(macos(10.10))`을 따른다. `loadFileURL:allowingReadAccessToURL:`은 `macos(10.11)`이다. 모두 macOS 11 이전부터 있다. 실행은 macOS 27.2에서만 확인했다.
- 호스트가 시작한 `load_url`·`load_html`·`reload`·`go_back`·`go_forward`는 남은 클릭을 지운다. 에이전트·IPC 로드가 앞선 클릭을 이어받지 않게 하기 위해서다.
- 남은 한계: 클릭 뒤 1초 안에 페이지 스크립트가 시작한 다른 탐색도 참이 된다. Linux·Windows 엔진의 제스처 전달과 같은 성질이다. 호스트 로드 요청과 그 탐색 결정 사이에 사용자가 클릭하면 그 호스트 탐색이 클릭을 소비할 수 있다. 증명은 소유 plugin 작성 페이지·URL 일치·한 번 소비 규칙을 함께 통과해야 쓰인다.
- debug 로그(`WKNavigationAction input`)가 탐색마다 `navigationType`·`buttonNumber`·`modifierFlags`·main frame 여부를 남긴다. 판정에는 쓰지 않으며 실측 대조용이다.

Windows의 같은 문서 fragment 이동은 `NavigationStarting`으로 오지 않는다. Markdown 주소창·링크의 `location.hash` 신호가 여기에 해당한다(`same_document`).
- 신호는 `HistoryChanged`다. `SourceChanged`는 fragment가 없던 문서의 첫 이동에만 왔고, 이어지는 이동(`#X`→`#Y`)에는 `HistoryChanged`만 왔다(Windows 11 측정).
- 주소는 페이지에서 `ExecuteScript`로 읽는다. `load_html`(NavigateToString) 문서의 `Source`는 비어 있다. host 전용 주소로 다시 실은 문서는 그 주소다. 문서 생성 스크립트가 문서의 첫 주소를 기억하고, 이동마다 `#` 앞이 같은 문서에서 바뀐 주소만 돌려준다. 그래서 새 문서의 기록 변경은 탐색으로 쌓이지 않는다. 페이지가 기억한 값을 바꿔도 돌려주는 주소는 `location` 값이다.
- 문서 생성 스크립트 등록은 완료를 기다리지 않고 첫 문서를 싣는다. Windows 11(WebView2 157)에서 새 view 160개(html 64, markdown 96)의 첫 문서를 쟀다. 모수에는 바탕 포커스 장벽이 없는 빌드도 들어 있다. 첫 탐색 시작(`NavigationStarting`)이 등록 완료보다 최대 237ms(html) 먼저 온 경우에도 첫 문서는 모두 첫 주소를 기억하고 있었다. 지금 빌드의 markdown은 첫 탐색이 바탕 포커스 장벽 뒤에 시작했고, 측정에서는 늘 등록 완료 뒤였다(장벽은 바탕 포커스 스크립트 등록만 기다린다). 첫 fragment 이동은 두 경로로 확인했다. html은 페이지 스크립트가 로드 중에 `location.hash`를 바꿨고, 첫 `HistoryChanged`가 64회 모두 큐에 들어갔다. 한 tick 간격으로 이어 옮기면 첫 `HistoryChanged`가 이미 뒤 주소를 읽어 하나로 합쳐질 수 있다(지금 빌드 html 32회 중 31회). markdown은 주소창 Go를 OS 합성 클릭으로 누른 64회 중 버튼에 닿은 클릭마다 큐에 들어갔다. 나머지 markdown 32회는 이동 없이 첫 문서의 기억 여부만 쟀다. 다만 모든 경우에 문서 로드 완료가 등록 완료보다 뒤였다. 그래서 등록 완료 전에 문서가 만들어지는 경우는 관측하지 못했고, WebView2가 이 순서를 보장하는지도 확인하지 않았다. 등록 호출이 즉시 실패하면 view 생성이 실패한다. 완료 단계에서 실패하면 warn만 남고 그 view의 같은 문서 이동은 보고되지 않는다(`windows/same_document.rs`의 `install`, 코드 확인, 미측정).
- `user_gesture`는 macOS와 같은 `ClickGesture` 규칙이다(1초, 한 입력에 한 탐색, 호스트 로드가 지움). Windows 키 증명은 첫 `HistoryChanged`보다 다음 누름이 먼저 와도 누름마다 자기 시각으로 하나씩 증명한다(최대 8개 기억). 칸이 하나면 뒤 탐색이 거짓이 되어 같은 프레임에서 앞 탐색의 증명 기록을 지우고, 피커가 다음 입력까지 passive로 남는다(Windows에서 재현). Space 자동 반복은 쌓지 않는다. 뗄 때 click이 하나만 나기 때문이다. 포인터 증명은 칸 하나 그대로라, 두 번째 클릭이 첫 `HistoryChanged`보다 먼저 오면 뒤 탐색이 거짓이 되는 같은 경합이 원리상 남는다. Windows 마우스 두 번 12회(간격 5·30·80ms) 측정에서는 관찰되지 않았다. 이벤트에 `IsUserInitiated`가 없어서다. host 입력 경로의 메시지 훅이 WebView로 가는 `WM_LBUTTONDOWN`·`WM_LBUTTONUP`과, 페이지로 통과시키는 Enter·Numpad Enter·Space를 기록한다. 페이지 스크립트가 만든 이벤트는 창 메시지가 아니라 증명을 만들지 못한다. host 입력 경로를 쓰지 못한 view는 입력을 볼 수 없어 거짓이다.
- 키 증명에서 빠지는 것: 수식키(Ctrl·Shift·Alt·Win)가 눌린 키, 훅이 소비한 키, IME 조합 키(`VK_PROCESSKEY`). 자동 반복은 증명에 넣는다. Chromium은 Enter 반복마다 버튼을 누르므로, 반복을 빼면 반복이 낸 거짓 탐색이 첫 누름의 기록을 지운다. Space는 뗄 때 click이 생기므로 뗌이 시각을 옮긴다. 뗌은 같은 키의 누름에만 대응하고 한 번만 옮기며, 이미 소비된 증명을 되살리지 않는다.
- 증명이 없는 Folder 버튼의 결과: host 입력 경로를 쓰지 못한 view, 수식키와 함께 누른 경우, macOS 키보드, 스크립트만으로 낸 이동에서는 `user_gesture`가 거짓이라 피커가 passive로 열린다. passive 피커는 키 입력을 받는 WebView를 숨기지 않으므로([passive 팝업](popup.md#passive-팝업)) 페이지 밑에 깔려 보이지 않는다. 그 뒤 같은 surface에서 증명이 있는 입력(마우스 Folder 등)이 오면 그 피커가 포커스를 받아 페이지 위에 보인다. 증명이 없으면 `file_picker.trigger`가 `-32000`(busy)으로 거절되고 plugin은 warn 로그만 남긴다. 터치·펜이 `WM_LBUTTON*`으로 오는지는 재지 않았다.
- 연타의 결과: 입력마다 탐색이 생기고 증명은 surface마다 마지막 하나만 남아, 첫 탐색의 `trigger`는 기록이 뒤 URL로 바뀌어 passive 피커를 연다. 마지막 탐색의 `trigger`가 증명을 소비해 그 피커에 포커스를 준다. 중간 탐색은 증명이 맞지 않아 busy다(Linux·Windows 임시 로그로 관찰). 페이지가 눌림을 처리하는 동안 주소를 읽으면 뒤 이동의 스크립트가 `null`을 돌려 탐색이 하나만 남기도 한다. 누른 만큼 탐색이 나오지 않으면 남은 증명은 1초 안에 사라지고, 그 사이 페이지 스크립트의 이동이 참이 될 수 있다. macOS는 공용 코드로 같은 판정을 타며 측정하지 않았다.
- 큐에 쌓으면 부모 창에 `RedrawWindow(RDW_INTERNALPAINT)`를 요청한다. Windows에는 WebView 폴링이 없어, 요청하지 않으면 다음 입력이나 타이머까지 큐를 꺼내지 않는다(측정 3~5초).
이 값과 webview.set_url의 페이지 작성자를 이용한 파일 열기 판정은
[파일 핸들러의 origin 규칙](../../features/file-handler/index.md#origin-소유권과-비동기-완료)을 따른다.
그 절에 기록의 한 번 소비·작성자 전이·늦게 도착한 navigation 한계를 함께 둔다.

## 키보드 — 별도 계약

macOS와 Windows의 native keycode·문자·modifier 변환은 각 플랫폼의 `keyboard` 모듈에 둔다. native callback과 기존 키 전달 계약은 같은 변환 함수를 사용한다.

native 자식 창의 키는 winit으로 자동 전달되지 않는다. 각 backend가 논리 키·PhysicalKey·modifier를
WebViewKeySink에 보내고 공통 bridge가 소비 여부를 동기 반환한다. 소비한 키는 페이지로 보내지 않는다.
메인 윈도우 전환 키는 전환에 참가하는 창에서만 host가 가져간다. 디스플레이·플러그인 창에서는 페이지가 받는다.
Linux의 편집 명령은 키를 받은 WebView에서 처리하고(아래 편집 액션), macOS·Windows의 native WebView가 받은 편집 키와 host가 가져간 조합은 bridge의
native 입력 대기열에 넣어 호스트 루프 회차 끝에 처리한다(`webview_keys::consume_native_inputs`).

| 메서드 | 역할 |
|--------|------|
| blocks_edit_key | 받은 surface가 대기 알림 뒤 키 쥘 곳(`WebViewKeyBridge::holder_after_pending`)이 아니거나 host 모달인 동안의 편집 키를 막는다(`WebViewKeyBridge::input_blocked`) |
| edit_action | 사용자 편집 바인딩이면 실행할 편집 명령을 반환한다 |
| forward_key | host가 가져갈 조합을 대기열에 넣고 그 일련번호를 반환한다 |
| note_press | 그 WebView의 실제 버튼 누름을 알린다 |
| note_focus | 누름 없는 포커스 획득을 알린다 |

Windows key-down 판정 순서는 편집 키 차단 → 편집 명령 → host 가져감이다(`keys::route_key_down`, 메시지 훅과
`AcceleratorKeyPressed`가 함께 쓴다). 자동 반복은 첫 누름의 결과를 따른다.

누름 알림 출처는 플랫폼마다 누름 자리 하나와 포커스 획득이다.
- Linux: WebView `button-press-event`(누름).
- macOS: `KeyWebView`의 `mouseDown:`(누름)과 `becomeFirstResponder`(포커스 획득).
- Windows: host 입력 경로 메시지 훅의 `WM_LBUTTONDOWN`·`WM_LBUTTONDBLCLK`(`click_gesture::note_webview_button`, 누름)와 controller `GotFocus`(포커스 획득).
  - `GotFocus`는 이미 포커스를 가진 것으로 보는 controller를 다시 누르면 오지 않는다. 그래서 누름 알림은 메시지 훅이 낸다.
  - host 입력 경로를 쓰지 못한 view(옛 runtime 등)는 메시지 훅 대신 TASTY_WEBVIEW 창이 받는 자식 창 `WM_PARENTNOTIFY`(왼쪽 버튼 누름)로 누름을 알린다(등록·분배 `parent_press::dispatch`, 알림 `click_gesture::note_parent_notify`).

native 입력 순서: 누름 알림과 host가 가져간 조합은 bridge의 대기열 하나에 도착 순서대로 쌓이고, 호스트 루프가
그 순서로 소비한다(`webview_keys::consume_native_inputs`). 누름 한 건은 창 누름과 같은 누름 대상 전이
(`MainViewState::apply_press_target`)를 받는다. 그 surface 경로를 덮는 덮개가 있으면 덮개를 누른 것과 같고(선택은 그대로),
없으면 팝업 포커스와 주소 띠의 키 포커스를 놓고 선택을 그 surface로 옮긴다(`MainViewState::press_surface_body`). 누름 없는
포커스 획득은 덮인 surface면 아무것도 하지 않고, 아니면 선택만 옮긴다(`webview_keys::apply_native_press`). 앞 입력이 탭을
바꿔 그 surface가 표시되지 않거나(`MainViewState::surface_displayed`) 그 WebView를 교체해 binding이 맞지 않으면
(`webview_sync::webview_binding_current`) 알림은 어떤 전이도 하지 않는다. 전이 뒤 정규화한 키 쥘 곳을 bridge에
게시한다(`webview_keys::press_and_publish`). view를 지우면 그 surface의 대기열 항목을 지우고
(`WebViewKeyBridge::retire_view`), 유지한 HTTP 세션이 새 문서로 바뀌면 옛 문서의 항목을 지우고 지운 키는 페이지로 다시
넣지 않고 끝낸다(`WebViewKeyBridge::retire_page`). 두 자리는 누름 장부에서도 그 view가 가져간 번호를 정리한다. 문서가
바뀌면 Windows·macOS에서 교체로 정리되는 키 가운데 결과 대기 사본이 남아 있던 키만 처리된 키로 끝나 뒤 반복을
소비하고, 붙잡은 key-up은 한 번 나간다. 사본 상한에 이미 밀려난 번호는 결정이 바뀌지 않는다
(`WebViewKeyBridge::retire_page`, `windows_retained_http_replace_lets_a_held_release_out_once`). view를 지우면
Windows·macOS는 그 view의 누름이 함께 닫힌다(`WebViewKeyBridge::retire_view`, `book_retired_view_keeps_the_decision`).
host가 가져간 조합은 전달 키 처리를 대기열 자리에서 받는다. 그
WebView의 binding이 맞지 않으면 어느 단계보다 먼저 막고, 그 뒤 게이트(`forwarded_key_target`)를 본다.
소비하는 곳은 호스트 루프 회차 끝과, Linux에서 이벤트 한 건마다 소비하는 App의 GTK 펌프(`App::pump_gtk_events`)다. 소비
중에 온 입력은 대기열 끝에 쌓이고 같은 소비가 이어서 처리한다(`WebViewKeyBridge::begin_consuming`). 그 밖의 GTK 펌프(halt
펌프, 메뉴 종료 펌프, view를 지울 때의 펌프)는 대기열을 건마다 소비하지 않는다. halt 펌프는 키·포커스를 전달하지
않고, 나머지 펌프가 한꺼번에 처리한 [누름, 편집 키]는 아래 대기 알림 예측이 판정한다. 남는 한계: 프레임 동기화는
대기열 앞의 누름만 소비하므로 전달 키 뒤의 누름은 회차 끝 소비까지 적용되지 않는다(아래 [포커스](#포커스--회수는-조건부다)의
보류와 재예약).

대기 알림 예측: native 콜백은 host 상태를 읽지 못하고 게시값으로 편집 키를 판정한다. 키 쥘 곳을 바꿀 수 있는 자리마다
키 쥘 곳과 함께 누름 알림 한 건의 surface별 결과표(`MainViewState::press_forecast`)를 게시하고
(`key_release::publish_key_holder`, 자리 목록은 `webview_key_holder_publish_sites` 가드), 편집 키를 판정할 때 다리는
게시된 키 쥘 곳에서 출발해 대기열의 누름 알림을 도착 순서대로 그 표로 적용한다(`press_forecast::holder_after_notices`).
적용은 실제 소비처럼 선택을 따라간다: 유효한 포커스 획득은 팝업을 놓지 못해도 선택을 그 surface로 옮기고, 팝업이 풀리는지는
걸음 중의 선택이 바뀌고 팝업 범위가 그 surface 경로 밖인지로 판정한다(`normalize_focus`).
표는 실제 소비와 같은 판정을 읽는다: 창 전체를 막는 노드(`MainViewState::window_blocks_pages`, 실제 소비도 이 판정으로
알림을 버린다), 표시된 탭, 덮개, WebView binding(`webview_sync::webview_binding_current`, 맞지 않은 surface의 알림은
무효다). 게시하는 키 쥘 곳도 같은 binding 판정을 따른다: 선택된 surface라도 binding이 맞지 않으면(엔진이 실행
인스턴스를 바꿨고 옛 view가 남음) 키 쥘 곳이 없다. Linux에서 대기열을 건마다 소비하지 않는 GTK 펌프(메뉴 종료 펌프,
view를 지울 때의 펌프)는 그 직전에 지금 상태로 게시한다(`key_release::publish_before_gtk_pump`). Windows·macOS의 메뉴
조회와 view 지움은 native 입력을 소비하지 않아 게시하지 않는다. binding이 맞지 않은 view는 하나씩 지운다
(`key_release::drop_stale_views`): 게시하고 그 view를 버린 뒤 그 surface의 대기열 항목을 지운다. 앞 view의 Drop 펌프
동안 남은 view가 넣은 항목이 같은 surface로 새로 만든 view에 가지 않는다. 그래서 소비 전의 [B 누름, B 편집 키]는 B에서 실행되고 A 편집 키는 막힌다.
전달 키의 효과는 예측하지 않는다(그 키를 소비한 자리의 게시가 정한다). 이 예측은 임시 장치이고 입력 순서 경계가
정해지면 바뀐다.

Linux·Windows backend는 Rc<dyn WebViewKeySink>를, macOS backend는 Rc<WebViewKeyBridge>를 받는다. 정책 교체와 큐 관리는 구체 bridge가 맡는다.
callback은 main thread에서 실행하므로 Rc·RefCell을 사용한다.
HostShortcutPolicy는 ShortcutSources의 host·page_reserved·plugin·address·refresh 목록을 받는다.
address(주소창 포커스 `explorer_focus_address`)는 bridge가 받은 주소 띠 surface 목록(mirror가 아닌 html)에서만 가져가고, markdown 같은 다른 WebView 페이지에는 남긴다.
설정 field·quick-switch·사용자 script·활성 plugin의 effective binding 생성은 webview_claims가 맡는다.

웹 화면에서 동작하는 host·plugin·새로고침 바인딩은 수식키 유무와 관계없이 가져간다(예: `rename_tab`의 `F2`). 바인딩에 없는 키와 웹 화면에서 동작하지 않는 동작의 키(아래 동작하지 않은 키)는 페이지 입력에 남긴다. 설정 캡처는 수식키 없는 글자 키를 받지 않지만 설정 파일로 넣은 글자 키 바인딩은 그 글자의 입력을 대신한다. host가 가져간 refresh 키는 모델 focus가 아니라 키를 받은 WebView surface를 대상으로 한다([공통 새로고침](../../features/keybindings/index.md#공통-새로고침--refresh)).
find·copy·cut·paste·select_all·page_undo·page_redo는 host 액션 field에서 제외하고 이 예약 조합과 동등한 plugin 조합도 제외한다.

### 만든 키 보내기

[Sub events](../../features/keybindings/index.md#sub-events-서브탭)의 키 보내기는 사용자가 그 창에서 누르지 않은 키를 만든다. OS가 이 키를 WebView에 주지 않으므로
`MainView::sub_key_fallback`이 `PlatformWebView::send_key`로 직접 넣는다. 창 단축키 판정은 넣기 전에 끝났으므로 backend는 이 키를
bridge에 다시 묻지 않는다. 대상은 지금 binding이 맞는 WebView뿐이고, 숨은 WebView와 키로 옮길 수 없는 값은 넣지 않고 `false`다.
OS 포커스와 창의 첫 응답자는 바꾸지 않는다.

메인 윈도우에서 누른 조합으로 디스플레이 윈도우의 HTML·Markdown이 한 번에 한 페이지씩 움직이고, 조합과 보낼 키가 같아도 되풀이하지 않는 것을
macOS 27, Windows 11, Linux(Xvfb의 X11)의 격리한 debug 인스턴스에서 확인했다. 원격 mirror의 Markdown은 Linux에서만, 디스플레이 윈도우 두 개는
macOS와 Windows에서만 확인했다. Windows의 키는 OS 합성 입력이다. IME를 켠 채 페이지 입력칸에 글자를 보내는 경우와 창 관리자가 있는 Linux 세션은 확인하지 않았다.

| 플랫폼 | 넣는 방법 | 페이지가 처리하지 않은 키 |
|--------|-----------|---------------------------|
| Linux | 시각 0, `send_event`인 GDK 키 사건을 위젯에 넣는다(`linux/key_send.rs`) | WebKit이 다시 보낸 누름을 `KeyReplay::send`의 표지로 알아보고 판정하지 않는다 |
| macOS | `NSEvent`를 만들어 `WKWebView`의 `keyDown:`·`keyUp:`을 부른다(`macos/key_send.rs`) | WebKit이 같은 사건 객체를 앱에 다시 보내면 키 창인 메인 윈도우로 간다. local event monitor가 그 객체를 버린다. monitor를 만들 수 없으면 키를 넣지 않는다 |
| Windows | DevTools `Input.dispatchKeyEvent`로 누름과 뗌을 보낸다(`windows/key_send.rs`) | `AcceleratorKeyPressed`로 돌아온 키를 다시 넣은 키와 같은 반송 표지로 알아본다 |

### 편집 액션

`copy`·`cut`·`paste`·`select_all`·`page_undo`·`page_redo`의 현재 바인딩은 `ShortcutSources::edit`로 들어간다. backend는 `forward_key`보다
먼저 `edit_action`을 묻는다. Linux는 키를 WebKit 입력 큐에 넘기고 웹 확장이 입력 순서대로 받았다고 알린 뒤 실행한다. 순서 경로를 쓸 수 없으면 Copy·Cut·Paste는 실행하지 않고 키를 엔진과 페이지로 보내며, 나머지 명령만 콜백 안에서 바로 실행한다.

macOS와 Windows에서 native WebView가 받은 편집 키는 다른 전달 키와 같은 대기열에 넣는다. 맨 앞 키에 대해서만 포커스된 문서의 선택 유무와 편집 가능한 항목인지 묻는다. 같은 출처의 하위 프레임과 열린 shadow root도 따라간다. 답을 기다릴 때만 화면의 키 처리 타이머를 예약한다. 복사할 범위가 없거나 읽기 전용 입력에 붙여넣으려 할 때처럼 실행할 수 없으면 원래 키를 돌려준다. 250ms 안에 답하지 못해도 원래 키를 돌려주고 늦은 답은 쓰지 않는다. 문서가 바뀌거나 포커스를 잃으면 키를 버린다.

교차 출처 프레임이나 스크립트가 꺼져 확인할 수 없는 경우는 기존 엔진 명령을 한 번 요청한다. 명령이 접수된 뒤에는 중복 실행을 피하기 위해 키를 다시 보내지 않는다. 클립보드에 붙여넣을 형식이 있는지는 조회하지 않는다. 호스트 창과 팔레트가 직접 실행하는 경로는 명령을 요청하지 못한 경우에만 실패를 돌려준다.

모두 아래 규칙을 따른다. 대상 frame·편집 가능
여부는 엔진이 정한다: 포커스된 입력란·textarea·contenteditable·하위 frame이 대상이고, 입력란이 없으면 본문
선택·문서 전체 선택이다. 선택 없는 복사·잘라내기 명령은 클립보드를 바꾸지 않고(Linux 키 경로는 명령 없이 키를 엔진에 넘긴다, 아래), 읽기 전용 입력과 본문은 잘라내기·붙여넣기로
바뀌지 않는다. 페이지 스크립트 허용과 무관하다. Windows에서는 페이지 keydown 취소가 명령을 막는다(아래).

| 플랫폼 | 실행 경로 | 엔진에 그대로 두는 키 |
|--------|-----------|------------------------|
| Linux (WebKitGTK) | `webkit_web_view_execute_editing_command`(Copy·Cut·Paste·SelectAll·Undo·Redo). Copy·Cut은 아래 선택 확인을 거친다 | 없음 |
| Windows (WebView2) | DevTools `Input.dispatchKeyEvent`의 `commands`(copy·cut·paste·selectAll·undo·redo). 페이지는 키 정보가 없는 keydown을 한 번 받는다 | Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y |
| macOS (WKWebView) | NSResponder `copy:`·`cut:`·`paste:`·`selectAll:`·`undo:`·`redo:`. 뷰가 `undo:`·`redo:`에 응답하지 않으면 응답자 체인으로 보낸다 | 없음 |

복사·잘라내기·붙여넣기·전체 선택 바인딩은 엔진이 같은 키(Ctrl+C/X/V/A, Ctrl/Shift+Insert, Shift+Delete)를 처리하더라도
Tasty가 실행하고 키를 넘기지 않는다([웹 화면의 키 처리 원칙](../policies/key-mapping.md#웹-화면의-키-처리-원칙)). 엔진에 그대로 두는
키는 Windows의 실행 취소·다시 실행 엔진 키뿐이며, 웹 앱이 실제 키 keydown으로 자기 실행 취소를 처리하게 둔다.
WebKitGTK의 기본 Copy·Cut은 선택이 없어도 빈 내용으로 클립보드를 차지해 기존 값을 지우고, 이 임베딩의
WebKitGTK는 Ctrl+Z·Ctrl+Shift+Z를 스스로 실행하지 않는다. 그래서 Linux에서는 Ctrl+Z 계열도 바인딩에 있으면 Tasty가 받는다.
Linux에서 Tasty가 받은 편집 키의 keydown은 확장의 document capture 리스너에서 멈춘다.
페이지의 window capture 처리기와 document capture 처리기만 keydown을 받고, 요소·bubble 단계 처리기는 받지 않는다
(`copy`·`cut` 이벤트는 엔진 명령이 그대로 보낸다). 확장은 앞선 처리기의 `preventDefault()`를 보지 않으므로 Linux에서는
페이지가 keydown 취소로 이 명령을 막을 수 없으며, 페이지 keydown 취소가 명령을 막는 Windows와 다르다. 바인딩에서 지운
키는 엔진 기본 동작으로 돌아간다.

Linux의 편집 바인딩은 web process 확장을 거쳐 입력 순서대로 실행하고, Copy·Cut은 그 시점에 범위 선택이 있을 때만
실행한다. 범위 선택이 없으면 Tasty 단축키가 동작하지 않은 것으로 보고 키를 막지 않는다. 그 키는 엔진 기본 Copy·Cut과 페이지
keydown으로 가며, 엔진 기본 Copy는 빈 내용으로 클립보드를 차지한다. `EditorState`는 편집 불가 본문에서 선택이 없어도 복사 가능으로 답하고 최대 수백 ms 늦으므로 쓰지 않는다.
WebKitGTK의 기본 Copy는 선택이 없어도 빈 내용으로 클립보드를 차지한다(측정).

- 확장: `src/host_api/webview/linux/selection_extension.c`. build.rs가 `webkit2gtk-web-extension-4.1`로 빌드하고 본체가
  바이트로 내장한다. 실행 시 `<Tasty 홈>/webkit-extensions/<내용 해시>/`에 모듈 하나만 꺼낸다. 디렉터리는 이 사용자 소유
  0700이어야 하고 다른 항목이 있으면 쓰지 않는다(WebKit은 그 디렉터리의 모든 `.so`를 불러온다). 기본 WebContext는
  첫 WebView 전에, entry·HTTP(S) WebContext는 만든 직후에 지정한다. 별도 설치·패키징 단계는 없다. WebKit sandbox
  설정은 바꾸지 않는다.
- 순서: 키 입력과 포인터 입력은 WebKit UI process의 큐에서 한 번에 하나씩 web process로 가지만, UI가 보내는 메시지와
  편집 명령은 큐를 앞지른다. 그래서 키 경로는 이렇게 한다.
  - UI는 바인딩 키를 받으면 무장 메시지(nonce, WebKitGTK keyCode, Ctrl·Shift·Alt·Meta 비트)를 보내고 키를 그대로
    WebKit 큐에 넘긴다. 무장이 키보다 먼저 가도 무장만 하므로 순서와 무관하다. 무장한 조합은 확장이 소유하며, 그 조합이
    바인딩이 아닌 키로 다시 눌리면 UI가 소유를 풀고 그 키는 엔진 기본 동작으로 간다.
  - WebKitGTK는 GDK META_MASK만 DOM `metaKey`로 옮긴다. 그래서 UI는 WebKit 기본 처리 전에 Super·Hyper·MOD4가 든 키
    이벤트(누름·뗌)에 META_MASK를 더한다. 원래 비트는 지우지 않는다. 지우면 엔진의 Ctrl+C 바인딩이 Ctrl+Super+C에도
    맞는다(측정). 더하면 엔진 동작은 바뀌지 않았고 DOM에서 C·Super+C·Ctrl+C·Ctrl+Super+C가 구분됐다(측정, X11). UI
    분류는 META_MASK를 쓰지 않으므로 WebKit이 다시 보낸 키도 같은 키로 분류된다. Wayland와 별도 Meta 키가 있는
    keymap은 측정하지 않았다.
  - 확장은 문서마다 capture 단계 native `keydown` 리스너를 붙인다(WebKitDOM window 리스너는 keydown을 받지 못했다, 측정).
    주 문서는 `document-loaded`에서, iframe·frame 문서는 그 frame의 `load`(capture)에서 붙인다. 무장 메시지를 받을 때마다
    지금 있는 모든 frame 문서를 다시 순회해 빠진 문서에 붙인다. 무장이 키보다 먼저 도착하므로, load가 아직 끝나지 않은
    frame 문서도 키가 오기 전에 리스너를 가진다. 깊이 상한은 없다. 주 문서의 준비 알림은 주 문서만의 준비를 뜻한다. 리스너는 소유한 조합이면 기본 동작과 이후 전파를 막는다. 그래서 뒤의 페이지 처리기가 명령
    전에 선택을 바꾸지 못한다. Copy는 범위 선택, Paste는 편집 가능한 포커스, Cut은 둘 다 있어야 한다.
    조건이 빠지면 원래 키를 막지 않고 엔진과 페이지에 넘긴다. WebKit이 그 키를 UI로 다시 보내도 다시 무장하지 않는다.
    확장은 해당 명령의 조건이 충족됐는지 WebView로 보낸다. 무장은 입력 순서대로 답한다. UI가 무효로 만든 무장과 앞 문서에서 만든 무장도 남아서
    자기 키를 소비하고 UI가 그 답을 버리므로, 큐에 남은 옛 키가 더 새 무장을 가져가지 않는다. 맞은 무장보다 앞에
    있던 무장(페이지가 멈춘 키)은 버린다. 기다리는 무장은 64개까지다. 하나가 더 오면(웹 프로세스가 멈췄거나 페이지 처리기가 키를 계속 멈춰 답이 오지 않는 경우) 확장은
    기다리던 무장을 모두 버리고 그 page를 닫는다. 닫힌 동안에는 무장을 모두 거절하고, 조합의 소유는 남으므로 큐에 있던
    키를 포함해 소유한 키를 모두 명령 없이 막는다. 거절 응답에는 그 page의 닫힘 회차를 싣는다. UI는 첫 거절 응답으로
    그 page를 실제로 닫을 때 기다리던 무장을 모두 버리고 경고를 남긴 뒤, 그 회차의 다시 여는 키를 WebKit 입력 큐에
    넣는다. 그 회차의 다시 열림 알림을 먼저 받았으면 닫지 않고 키도 넣지 않는다. 넣기를 예약한 뒤 이미 다시 열렸으면
    보내지 않는다. 다시 여는 키는 사용
    영역 문자(U+E000에 회차를 4096으로 나눈 나머지를 더한 값)에 Ctrl·Shift·Alt·Meta를 붙인 조합이다. UI는 닫은 뒤 무장을
    보내지 않고, 키는 입력 순서대로 web process에 가므로 이 키는 그 전에 넘긴 모든 키와 무장 뒤에 확장에 닿는다. 확장은
    지금 회차의 다시 여는 키가 오면 page를 다시 열고 UI에 알린다. UI는 같은 page·회차의 알림에만 다시 무장한다. 늦게 온
    거절은 두 갈래로 판정한다. UI에 그 page의 다시 열림 기록이 있으면 회차로 비교해, 확장이 이미 다시 연 회차 이하면
    버리고 더 뒤 회차면 그 무장을 언제 보냈든 그 회차로 닫는다. 기록이 없을 때만(다른 page의 알림이 기록을 바꾼 경우
    등) 무장 번호로 비교해, 다시 연 닫힘까지 보낸 무장의 거절은 버리고 그 뒤 무장의 거절은 닫는다. 그래서 UI가 큐에
    넣은 다시 여는 키로 회복할 때 큐에 있던 옛 키는 다시 연 뒤의 명령을 가져가지 않는다. 예외로 페이지가 만든 keydown이
    다시 여는 키로 인식되면 확장이 그 회차를 일찍 열어, 같은 page의 기다리던 편집 명령이 앞당겨지거나 하나가 실행되지
    않을 수 있다. 그 영향은 그 page 자신의 편집 명령에 그치고 다른 page나 host로 넘지 않는다. 실제 WebKit에서 페이지가
    합성한 이벤트가 다시 여는 키로 인식되는지는 측정하지 않았다. web process가 끝나면 UI는 닫힘·다시 열림 기록을
    비운다. 새 process의 확장은 회차를 처음부터 센다. 판정은 확장의
    `edit_arms.h`(`edit_arms_arm`·`edit_arms_key`·`edit_arms_cancels`)와 UI의 `linux/edit.rs`(`EditGuard::overflow`·
    `EditGuard::reopen`)에 있다. 닫힌 동안 UI는 그 page의 바인딩 편집 키를 명령 없이 소비하고, 누를 때마다 다시 여는 키를
    다시 넣는다. 그래서 페이지 처리기가 다시 여는 키를 멈춰 닫힌 채 남아도, 멈춤이 풀린 뒤의 누름에서 다시 열린다(그
    누름은 명령 없이 소비된다). 페이지가 키를 계속 멈추면 닫힌 채 남는다. 바인딩이 아닌 입력과 키를 거치지 않는 host
    명령(팔레트·IPC)은 닫힌 동안에도 쓸 수 있고, 페이지를 자동으로 닫거나 다시 읽지 않는다. 맞는 무장이 없으면 명령 없이 막기만 한다.
    UI는 실패한 무장 하나만 지우고, 키 답을 받았을 때만 그보다 앞선 무장을 버린다. UI 쪽 기록도 64개까지이며 넘으면
    가장 오래된 기록을 버려 그 명령은 실행되지 않는다.
  - UI는 그 메시지를 받으면 명령을 실행한다. web process는 keydown을 처리하는 동안(이벤트 ack 전) 메시지를 보내므로
    편집 명령은 다음 키보다 먼저 간다. 그래서 앞서 입력한 Shift 선택 키·Ctrl+A 뒤의 Copy와 Copy 뒤의
    Ctrl+V·사용자 Paste·Undo 바인딩이 키 입력 순서대로 실행되며, UI에서 키를 보류하지 않는다.
  - 이 순서는 키 사이의 순서다. WebKit의 키 큐와 포인터 큐는 따로라서 드래그와 키 사이의 순서는 보장하지 않는다.
    드래그를 끝낸 뒤 누른 Copy는 그 선택을 복사한다(측정). 드래그와 바인딩 Copy가 한 묶음으로 바로 이어 들어오면
    (측정: xdotool 한 번의 호출로 드래그 직후 Ctrl+C) 키가 드래그의 선택보다 먼저 처리되는 경우가 있고, 그때는 선택이
    없으므로 실행하지 않고 클립보드를 그대로 둔다. 같은 회차에 통과한 경우도 있어 시점에 따라 다르다. 같은 묶음에서
    바인딩하지 않은 엔진 Ctrl+C도 선택을 보지 못하고 빈 내용을 복사했으므로(측정) 엔진의 경계와 같다. 이 경계를 위한
    별도 동작은 두지 않는다.
- 판정: 활성 요소가 iframe·frame이면 포커스가 있는 문서까지 내려가고, 그 문서의 native DOM selection 종류가 `Range`일 때만
  선택이 있다. 입력란(email·number처럼 `selectionStart`가 없는 종류 포함)·읽기 전용 입력·textarea·이미지만 고른 범위도
  같다. 다른 출처 frame도 읽는다. 페이지 스크립트를 실행하지 않으므로 스크립트 허용 여부와 결과가 같다. WebKitDOM은
  2.40부터 deprecated지만, 스크립트가 꺼지면 `window-object-cleared`가 오지 않아 script world로 frame을 얻을 수 없다(측정).
- 메시지는 nonce·page id·keyCode·수정자 비트·Copy·Cut 여부·선택 여부·닫힘 회차만 담는다. 선택 내용은 보내거나 기록하지 않고 클립보드를 읽지 않는다.
- 실패 시 닫힘: 새 문서가 commit되면 그 문서의 리스너 준비 알림이 올 때까지, 또는 키를 keyCode로 옮길 수 없으면 키 경로의
  Copy·Cut·Paste는 실행하지 않고 키를 엔진과 페이지로 보낸다. keyCode는 WebKitGTK가 keydown에 넣는 Windows 가상
  키 코드이며, UI는 바인딩으로 받을 수 있는 keyval을 WebKitGTK 2.50 `windowsKeyCodeForGdkKeyCode` 표와 같은 값으로 옮긴다.
  대상은 글자·숫자, Shift를 누른 숫자 기호(`!`→1 등)와 US 배치 기호 쌍(`;:`·`=+`·`,<`·`-_`·`.>`·`/?`·`` `~ ``·`[{`·`\|`·
  `]}`·`'"`), Tab·Enter·Escape·Space·Backspace·Insert·Delete·Home·End·PageUp·PageDown·방향키(keypad 이동 keyval 포함),
  keypad 숫자·연산자, F1~F24다. WebKit 표에 없는 키(F25 이상, keypad Space·`=` 등)는 keyCode가 0이므로 옮기지 않는다.
  WebKitGTK가 keyCode를 0으로 주는 키(키릴 문자 등 측정함)는 keyIdentifier `U+XXXX`가 실제 keyval을 대문자로 바꾼 Unicode와 같으므로, VK가 없고
  ASCII가 아닌 Unicode가 있으면 그 code point로 맞춘다. 바인딩 인식은 그대로 물리 US 위치로 한다. Unicode가 없는 키(dead
  key 등)는 확장이 DOM에서 같은 키로 알아볼 수 없으므로 순서 경로에 넣지 않는다. IME 조합·AltGr 단계·Wayland는 측정하지
  않았다. 다른 명령은 바로 실행한다. 확장이 없으면 준비
  알림이 오지 않으므로 계속 이 경로를 쓴다. 본문을 그대로 복사하는 대체 경로는 없다.
- 무효화(`EditGuard`): 응답 page가 다르거나, 무장 뒤 그 WebView에 클릭·포커스 이탈·숨김·호스트의 로드·재로드·뒤로·앞으로·
  문서 로드 시작·commit이 있었거나 WebView를 버렸으면 실행하지 않는다. 뒤의 키는 무효로 하지 않는다(큐가 정렬한다). 응답
  시점에 `edit_reply_blocked`를 물어 host 모달이 열렸거나 창 전체가 막혔거나 덮개가 그 surface를 덮었으면 실행하지 않는다. 키 쥘 곳이
  옮겨 간 것만으로는 버리지 않는다. 소유한 키는 확장이 기본
  동작을 막아 처리된 키가 되므로 WebKit이 UI로 다시 보내지 않는다. 같은 X 시각에 연달아 누른 키도 각각 무장한다.
- host가 키 없이 요청한 Copy·Cut(팔레트·IPC)은 포커스 frame의 선택을 직접 묻는다. nonce·page id가 맞고, 그 사이 새 키나
  위 무효화가 없을 때만 실행한다. 확장이 없거나(`Unavailable`) 1초 안에 답하지 않으면 실행하지 않고 warn 로그를 남긴다.
- 페이지 처리기(스크립트 허용 시): window capture 처리기와 Tasty보다 먼저 등록된 document capture 처리기는 Tasty보다
  먼저 keydown을 받는다. Tasty보다 나중에 등록된 document capture 처리기도 같은 단계에서 받는다(WebKitDOM에는
  `stopImmediatePropagation`이 없다). 요소·bubble 단계 처리기는 받지 않는다. 먼저 받은 처리기가 바꾼 선택은 판정에
  반영되고, 그 처리기의 `preventDefault()`는 명령을 막지 않는다. 바인딩 조합의 수정자 키(Ctrl 등) 자체의 keydown과
  바인딩이 아닌 키는 모든 페이지 처리기가 그대로 받으므로, 그 keydown에서 페이지가 지운 선택도 판정에 반영된다.
  넘침 회복 때 위 처리기들은 다시 여는 keydown(사용 영역 문자에 Ctrl·Shift·Alt·Meta를 붙인 조합)을 볼 수 있다. UI는
  첫 거절로 실제로 닫을 때 하나, 그 뒤 닫힌 동안 바인딩 편집 키를 처리할 때마다 하나를 예약한다. 그 회차의 다시 열림을
  앞서 받았으면 첫 거절에서 예약하지 않고, 예약 뒤 다시 열렸으면 보내지 않으므로 페이지가 보는 수는 예약한 수 이하다. Tasty 리스너가 그 keydown을 받으면 기본 동작과 이후
  전파를 막는다. 리스너 앞의 처리기가 전파를 막아 리스너에 닿지 않으면 확장은 그 keydown을 막지 않는다. 앞서 넣은 다시 여는 키가
  이미 다시 열지 않았고 뒤에 넣는 키도 리스너에 닿지 않으면 그 page는 닫힌 채 남는다.
  확장은 DOM keyCode가 0이고 keyIdentifier가 사용 영역 문자(U+E000~U+EFFF)의 코드 포인트로 해석되며 수정자가
  Ctrl·Shift·Alt·Meta 넷 모두인 keydown만 다시 여는 키로 보고, 그런 keydown은 넘침과 상관없이 늘 취소한다. 그런 문자를 내는 키를 네 수정자와 함께 누른 입력이 확장 리스너에 닿아 다시 여는 키로 인식되면
  페이지 기본 동작과 편집 바인딩에 쓰이지 않는다.
- 남은 범위: window capture 처리기가 `stopPropagation`이나 `stopImmediatePropagation`을 부르거나, 같은 document에서
  먼저 받은 처리기가 `stopImmediatePropagation`을 부르면 키가 Tasty 리스너에 닿지 않아 Tasty는 실행하지 않는다. 그
  처리기가 기본 동작도 막지 않았으면 다른 브라우저처럼 엔진 기본 동작이 실행된다. 무장과 그 키 사이에 main document나
  frame이 새 문서를 commit하면 그 문서에 리스너가 붙기 전이라 엔진 기본 Copy 키(Ctrl+C·Ctrl+Insert)를 엔진이 처리한다.

Windows의 DevTools 명령은 같은 WebView에 비동기로 전달되며, `controller.Close()` 뒤에는 호출이 실패한다.

엔진에 그대로 두는 키(Windows의 Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y)는 바인딩에 있어도 Tasty가 명령을 실행하지 않는다. 페이지 keydown과
취소 규칙이 엔진 기본 처리와 같게 유지되고 같은 입력이 두 번 실행되지 않는다. 그 밖의 바인딩된 엔진 키는 Tasty 명령 하나만
실행되고 엔진 기본 처리는 일어나지 않는다. 바인딩에서 지워도 엔진 기본 편집 키는 계속 동작한다.
Tasty 바인딩 해제는 Tasty가 더한 키를 없앨 뿐이다. 그 밖의 바인딩(예: `alt+c`, `ctrl+shift+c`)은 페이지 keydown
대신 편집 명령으로 실행된다. 페이지 텍스트의 실행 취소·다시 실행은 `page_undo`·`page_redo`이며 Explorer 파일 이력의
`explorer_undo`·`explorer_redo`와 별개다. 두 쌍은 같은 조합을 써도 충돌로 보지 않는다(`SHARED_COMBO_PAIRS`).
macOS는 사용자가 바인딩을 지워도 다른 명령이 쓰지 않는 ⌘Z·⇧⌘Z를 WKWebView 편집 명령으로 실행한다.
문자·단어 이동과 확장 선택·삭제, Tab 이동은 엔진 기본 키를 쓰며 Tasty 액션을 두지 않는다.

host 창이 키를 받았거나(native 자식이 포커스를 갖지 않은 상태) 명령 팔레트에서 편집 액션을 실행하면 포커스
surface의 WebView에 같은 명령을 실행한다(`run_webview_edit`). 터미널 붙여넣기나 다른 surface의 남은 선택으로 넘기지 않는다.
포커스 surface에 WebView가 없으면 `copy`·`cut`·`paste`·`select_all`은 host 동작을 실행하고, `page_undo`·`page_redo`는 대상이 없어
아무것도 실행하지 않는다.

host 모달이 열려 있거나 키를 받은 surface가 창의 키 쥘 곳(`key_focus::webview_key_holder_of`)이 아닌 동안에는 native 자식이 OS 포커스를
가졌어도 편집 바인딩 키와, 바인딩에 없더라도 엔진이 스스로 편집으로 처리하는 키(Windows·Linux의 Ctrl+C/X/V/A,
Ctrl/Shift+Insert, Shift+Delete, Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y와 엔진 키 표의 Ctrl+Shift+V 서식 없는 붙여넣기,
Windows의 Alt+Backspace·Alt+Shift+Backspace 실행 취소·다시 실행, Linux의 Ctrl+/ 전체 선택)를 실행하지도 페이지에
보내지도 않는다(`WebViewKeySink::blocks_edit_key`). 이 추가 키는 막는 동안에만 쓰며 평소에는 엔진 처리에 그대로 둔다. macOS는 바인딩과 표준 Cmd 편집 키를 함께 막는다.
모달 상태는 모달을 열고 닫을 때(`set_active_modal`·`take_active_modal`), 키 쥘 곳과 대기 알림 결과표는 그 값을 바꿀 수 있는
자리마다 bridge에 알린다(`key_release::publish_key_holder`, 자리는 위 대기 알림 예측). 편집 키는 받은 자리에서 그때 게시된 값과
대기열의 누름 알림으로 판정한다. Linux 편집 명령은 확장의 순서 확인 뒤 같은 전달 게이트(`WebViewKeySink::edit_reply_blocked`:
host 모달, 창 전체 차단, 그 surface를 덮는 덮개)로 다시 본다. 편집이 아닌 키는 이 판정과 무관하다.

페이지 편집 키는 네이티브 콜백이 먼저 처리한다. 나머지 조합은 키를 받은 페이지에서 Engine까지 가까운 범위부터 실행한다.
같은 범위에서는 플러그인 명령이 호스트 단축키보다 먼저다. 예를 들어 공통 새로고침은 Surface에 있어 플러그인의 Global 명령보다 먼저 실행된다.
콜백이 큐에 넣은 명령 ID와 호스트 키 설정은 그 키가 처리될 때까지 유지된다. 실행 전에 플러그인이 비활성화되거나 명령이 사라지면 다음 후보를 시도한다.

Windows의 DevTools 명령은 페이지에 키 정보가 없는 keydown을 한 번 보낸다. 그 keydown에서 페이지가
`preventDefault()`를 부르면 엔진이 명령을 실행하지 않는다. 이는 실제 키를 눌렀을 때 Chromium의 취소 규칙과 같으며,
Tasty는 이 취소를 덮어쓰지 않는다. 취소는 keydown을 받은 문서 기준이라 상위 문서의 처리기는 포커스된 하위 frame의
명령을 막지 않는다. WebView2 runtime 156에서 이 명령 경로로 확인한 범위: 포커스된 입력·textarea·contenteditable·
하위 frame 대상, 읽기 전용 유지, 선택 없는 복사의 클립보드 유지, 입력란 범위의 전체 선택, 실행 취소·다시 실행,
페이지 스크립트 차단과 무관함. Windows의 물리 키보드 입력은 이 측정에 포함하지 않았다.

macOS WKWebView에서는 CGEvent로 한글 두벌식 입력을 보냈다. 스크립트를 차단한 HTML의 입력란과 로컬 하위 frame 입력란, Markdown 찾기 칸에서 ‘가’가 조합됐다. 공백으로 확정한 뒤 ⌘A와 삭제 키로 해당 칸만 비워지는 것을 확인했다. 이 측정은 물리 키보드나 조합 중 붙여넣기를 포함하지 않는다.
예약 조합은 사용자의 현재 바인딩이다. markdown 페이지는 `find` 바인딩을 `settings.get_keybinding`으로 읽어 문서에 넣고
`command.host_shortcut_changed`를 받으면 문서를 다시 만든다. html 표면의 사용자 페이지는 이 정보를 받지 않는다.
host가 페이지에 남긴 modifier 없는 키도 `find` 바인딩이면 markdown 페이지가 찾기로 처리한다(`F3` 등). 글자 입력과 겹치는 조합은 입력칸·IME 조합 중에는 처리하지 않는다.
대소문자와 modifier 순서는 실제 binding parser로 비교한다.
다른 host 액션에 사용자가 같은 조합을 준 경우까지 추가 제외하지는 않는다.
plugin 조합은 키를 받은 surface의 실행 범위로 거른다. plugin surface(`RemoteSurface`)에서는 그 plugin의 Global·Surface
명령 조합만, 다른 WebView에서는 모든 plugin의 Global 명령 조합만 가져간다(`match_plugin_shortcut`·`match_global_shortcut`과 같은 범위).
bridge는 동기화 때 WebView surface와 소유 plugin 목록을 받는다(`set_surface_owners`). 비활성 plugin은 제외한다.

동작하지 않은 키: Tasty 단축키가 동작하지 않은 키는 페이지·엔진으로 넘긴다([웹 화면의 키 처리 원칙](../policies/key-mapping.md#웹-화면의-키-처리-원칙)).
native 콜백은 가져갈지를 동기로 정하고 실행은 나중에 host 큐에서 일어나므로 두 단계로 처리한다.

- 정책에서 뺀다: 웹 화면 포커스에서 실행되지 않는 동작의 조합은 처음부터 가져가지 않는다. Explorer 포커스에서만
  실행되는 `explorer_*` 동작과 `copy_path`, 넘어온 키 처리에 없는 `fullscreen_stage_exit`, 카테고리를 끈 동안의 카테고리 전환
  축과 `toggle_categories_collapsed`, 위 실행 범위 밖의 plugin 조합이다(`webview_claims`). 모든 OS에 적용된다.
- 처리 결과를 본다: 가져간 키의 plugin·새로고침·host 처리가 모두 동작하지 않으면(예: zoom 대상이 아닌
  kind의 확대, 대상 페이지를 잡지 못한 새로고침) Linux는 그 키의 사본을 키를 받은 WebView에
  다시 넣는다(`linux/key_replay.rs`). 사본과 host 큐 이벤트는 bridge가 가져갈 때 매긴 일련번호로 짝짓는다. 같은 surface에서
  다시 만든 WebView처럼 짝이 없는 결과로는 아무 키도 다시 넣지 않는다. 사본 큐가 넘쳐 밀려난 키는 host가 처리하지도
  다시 넣지도 않는다. 키를 두 번 실행하는 것보다 버리는 편을 택한다(상한 `FORWARDED_LIMIT`, `PressBook::copy_evicted`,
  `an_evicted_copy_blocks_its_event_in_the_press_book`). 다시 넣은 키는 host 판정을 건너뛰고 WebKit 기본 처리와 페이지 keydown으로 간다. 페이지가
  처리하지 않아 WebKit이 그 키를 UI로 다시 보낼 때도 판정하지 않는다. WebKit은 원래 X 서버 시각 그대로 다시 보내고 새 누름은
  이미 판정한 누름보다 시각이 늦으므로, 마지막으로 판정한 시각 이하의 누름(같은 시각이면 같은 키)을 이미 판정한 키로 본다.
  반송은 길어야 몇 초 안에 돌아오므로 이 판정에는 나이 상한(5분)이 있다. 마지막 판정 뒤 5분이 지났거나 마지막 판정 시각보다
  5분 넘게 이른 시각의 누름은 새 누름이다. 그래서 X 서버 시각이 반 순환(약 24.8일) 넘게 흐른 뒤의 누름도 새 누름으로 판정한다.
  같은 시각에 기억하는 키는 16개이고, 넘친 뒤에는 그 시각의 모든 키를 판정한 키로 본다. 같은 키를 두 번 실행하는 것보다
  버리는 편을 택한다. 시각이 0(CurrentTime)인 키는 순서를 알 수 없다. host로 가져간 시각 0 키는 처리하지 못해도 다시 넣지 않고
  소비한다. 다시 넣은 키의 반송을 시각으로 구분할 수 없어 같은 키가 되풀이될 수 있기 때문이다. 조건부 편집 동작(Copy·Cut·Paste)의
  시각 0 키는 무장할 때 표지를 남기고, 확장이 그 키를 처리했다고 답하면 지운다. 표지는 범위 선택이 없어 키가
  엔진·페이지로 갔을 때만 남아, 같은 키의 반송을 2초 동안 한 번 판정한 키로 보아 다시 무장하지 않는다. 확장이 늘 처리하는
  SelectAll 같은 동작은 반송이 없으므로 표지를 남기지 않는다. 다시 넣는 시점은 host 큐를 처리할 때이므로, 같은
  폴링 사이에 뒤이어 누른 키보다 늦게 페이지에 도착할 수 있다. 입력 게이트(모달·전체화면 무대·설정 열기 요청, 받은 surface가 키 쥘 곳이 아님)로 처리하지 않은 키와
  WebView가 사라진 키는 다시 넣지 않는다.
- Linux에서 WebView에 X 키 포커스를 돌려준 뒤 처음 페이지로 가는 누름은 GTK 위젯의 처리 결과를 확인한다. WebKit이 키를 받았으면 그 자리에서 끝난다. GTK3 WebKit이 이전 키의 반송을 위해 남긴 표시 때문에 위젯이 첫 누름을 넘기면, 같은 사건의 기본 전파를 계속해 페이지가 받도록 한다. 호스트 단축키 판정은 한 번만 한다.
- Windows는 가져간 key-down의 원래 이벤트를 같은 일련번호로 붙잡았다가(`windows/key_replay.rs`, 상한 64, 넘치면 가장
  오래된 누름을 버림. 아래 사본 상한) 동작하지 않았다는 결과가 오면 다시 넘긴다. 누름·반복·key-up은 VK가 아니라 물리 키(scan code와
  extended 비트)로 짝짓는다. 주 Enter와 숫자패드 Enter처럼 VK가 같은 키가 섞이지 않는다. scan code가 없는 합성 입력만
  VK로 구분한다. host 입력 훅이 소비한 키는 그 창 메시지(hwnd·message·
  wParam·lParam)를 `PostMessageW`로 같은 창에 다시 보낸다. 다시 온 메시지는 보낸 목록과 대조해 판정 없이 통과시키므로
  (목록은 대상 창마다 두고 상한은 WebView 하나가 결과 전에 붙잡을 수 있는 이벤트 수 4,224개다. WebView를 닫으면 그 창의 목록을 지운다)
  winit이 Translate·Dispatch해 원래 입력과 같은 길(엔진 기본 동작 포함)로 간다. WM_CHAR는 그때의 키보드 상태로 만들어져,
  결과 전에 Shift 등을 뗐으면 다른 글자가 될 수 있다. `AcceleratorKeyPressed`로 가져간 키(옵션 없는 view, 중첩 메시지
  루프)는 원래 메시지를 얻을 수 없어 DevTools `Input.dispatchKeyEvent`로 같은 키(key·code·vk·수식키, 글자 없는
  `rawKeyDown`)를 합성한다. DOM key는 판정 시점의 배열·Shift·CapsLock으로 `ToUnicodeEx`가 만드는 문자다(US 배열의
  Ctrl+Shift+1은 "!", dead key는 "Dead"). Ctrl·Alt는 빼고 읽고, 둘을 함께 누르면 AltGr일 수 있어 그대로 읽는다. 문자가
  없는 키는 named key 이름이다. 이 경로의 키는 Ctrl·Alt 조합과 글자가 아닌 키라 글자를 넣지 않는다. AltGr(Ctrl+Alt)로 글자를
  만드는 키는 이 경로에서 글자가 들어가지 않는다. 다시 넘긴 키가 `AcceleratorKeyPressed`로 돌아와도 판정하지 않도록 재주입
  하나마다 표지를 하나 둔다. 다시 보낸 key-down·key-up 모두 표지를 둔다. key-up의 반송이 판정되면 같은 키의 다음 누름 기록을 지울 수 있기 때문이다(실제 key-up은 `AcceleratorKeyPressed`를 올렸고, 다시 보낸 key-up의 반송은 따로 측정하지 않았다). 측정에서 다시 보낸 key-down은 그 메시지를 Dispatch하는 동안(다음 메시지가 훅에 오기 전) 원래 lParam과
  같은 상태(scan·extended·Alt·이전 상태·반복 수)로 반송됐다. 그래서 다시 보낸 메시지의 표지는 훅이 그 메시지를 꺼낸 때부터 다음
  메시지가 훅에 오거나 host가 중첩 메시지 루프(`wait_with_pump`·`TrackPopupMenu`·`DoDragDrop`)에 들어갈 때까지만 두고, 그 사이 첫
  `AcceleratorKeyPressed`에만 쓴다. 키와 상태가 모두 같아야 반송으로 본다. Ctrl·Shift 상태는 비교하지 않는다. 원래 메시지(MSG)에는 없지만 훅이 다시 보낸
  메시지를 꺼낼 때 GetKeyState로 읽을 수는 있다. 중첩 루프 진입에서 표지를 끝내므로 남은 창은 같은 Dispatch 안에서 다른 실제 키가
  먼저 오는 경우뿐이고, 이 경우의 비교는 Windows 실제 실행 측정 없이 정하지 않는다.
  반송이 없는 글자 키의 표지는 다음 훅 메시지나 중첩 루프 진입에서 지워지므로, 뒤에 오는 같은 물리 키의 다른 누름(중첩 메시지 루프의
  실제 Ctrl+R 등)은 판정을 받는다. 그 전, 같은 Dispatch 안에서 다른 실제 키가 먼저 오면(중첩 루프가 아닌 경로) 표지에 쓰일 수 있다. Dispatch 안에서 반송이 오지 않고 중첩 메시지 루프에서 늦게 오는 runtime이라면 반송이 다시 판정될 수 있다. 합성 키의 표지는
  1초 두며 scan code가 없는 이벤트에만 쓴다. 실제 키보드 이벤트에는 scan
  code가 있으므로, 반송되지 않고 남은 표지가 훅 없는 view의 다음 실제 누름이나 반복을 삼키지 않는다. 측정에서 합성 키는
  `AcceleratorKeyPressed`로 반송되지 않았다. 반송을 올리고 그 이벤트에 scan code를 채우는 WebView2 runtime이라면 반송이 표지에
  쓰이지 않아 다시 판정되고, 동작하지 않는 키는 결과마다 다시 합성되는 루프가 될 수 있다. 다른 runtime 판은 측정하지 않았다. debug 빌드는 환경변수 `TASTY_DEBUG_WEBVIEW2_NO_HOST_INPUT`에 값이 있으면 host 입력 경로 없이 view를 만들어 이
  경로를 재현한다. release 빌드에는 이 분기가 없다. WebView2 debug 빌드에서 OS 합성 키 입력(scan code 포함)으로 두 경로
  모두 확인한 범위: 동작하지 않은 키(측정 당시 있던, 포인터 아래 링크를 복사하는 단축키에 실행 대상이 없던 경우)의 수식키 없는 키·Ctrl 조합·Alt+Shift 조합이 원래
  key·code·keyCode로 페이지 keydown 1건이 되고(US 배열의 Ctrl+Shift+1은 key "!"), 10회 연타는 10건, 길게 누르기는 첫 누름
  1건과 `repeat` 반복이 된다. 동작한 키(이름 바꾸기 팝업, 탭 전환, 길게 누른 단축키)는 첫 누름·반복 모두 페이지에 가지 않는다.
  다시 넘긴 키 직후 1초 안에 같은 물리 키의 다른 단축키(F9 뒤 Shift+F9)를 누르면 그 단축키가 동작한다. host 입력 경로에서는
  편집 명령으로 실행한 Ctrl+C에서 Ctrl만 떼고 C를 계속 누르면 c keydown·반복이 페이지에 가지 않고, 페이지로 넘긴 1을 누른 채
  Ctrl을 더해도 반복은 탭을 바꾸지 않고 페이지로 간다. 훅 없는 view(host 입력 옵션을 쓸 수 없을 때의 대체
  경로)는 수식키 없는 글자 키를 `AcceleratorKeyPressed`로 받지 못한다. 이 경로의 한계다. Ctrl+C의 첫 누름은 기록하지만 Ctrl을
  뗀 뒤의 C 반복은 이 view를 거치지 않아 판정 없이 페이지로 간다. 1의 첫 누름은 보지 못해 기록이 없으므로, Ctrl을 더한 1의
  반복은 그 자리의 수식키로 판정되어 소비된다(탭은 바뀌지 않는다). 사람 손 입력·IME 조합·AltGr·결과 전에 surface를 닫는 경우·VK가 같은
  두 물리 키를 결과 전에 함께 누르는 경우는 실제 실행으로 확인하지 않았다. 결과가 훅 처리 직후 1ms 안에 와서 결과 전 순서를
  만들 수 없었던 다음 경로는 실제 실행으로 확인하지 않았다: 결과 전에 포커스를 옮긴 뒤 늦은 결과, 앞 누름의 key-up을 보지 못한 채
  같은 키를 새로 누르는 경우, 다시 보낸 R의 표지가 남은 채 중첩 메시지 루프에서 실제 Ctrl+R이 오는 경우, 다시 보낸 key-up,
  키 4개의 반복 64개씩을 한꺼번에 다시 보내는 경우, 여러 WebView의 결과를 한꺼번에 다시 보내는 경우. 이 경로에서 단위 시험이
  확인하는 것은 그 view의 붙잡은 이벤트가 다시 넘길 이벤트로 나오는지(재전송 대상 창은 원래 메시지의 hwnd다)와 표지·기록의 상태 전이뿐이다. 포커스를 잃은 WebView2가 다시
  보낸 키를 페이지에 넣는지, WebView2가 다시 보낸 key-up을 `AcceleratorKeyPressed`로 반송하는지는 측정하지 않았다.
- macOS에서 WebView 단축키가 호스트로 넘어가면 그 창의 후속 키·클릭·드래그·스크롤 이벤트를 보관한다. 호스트가 단축키를 처리하고 창의 네이티브 키 포커스를 동기화하면 AppKit 큐 앞에 원래 순서대로 되돌린다. 팔레트를 열며 연달아 입력한 글자도 검색칸으로 간다. 단축키 자체의 반복·뗌은 기존 누름 판정을 따른다. 창 비활성화, 원래 문서나 뷰의 제거, 모달 차단 때는 보관한 입력을 버린다.
- macOS는 가져간 `NSEvent`를 같은 일련번호로 붙잡았다가(`macos/key_replay.rs`, 상한 64, 넘치면 가장 오래된 누름을 버림)
  동작하지 않았다는 결과가 오면 그 WKWebView 하위 클래스의 super 구현에 다시 넘긴다. `performKeyEquivalent:`로 받은
  키는 super `performKeyEquivalent:`에 넘기고, 처리되지 않았으면 super `keyDown:`에 넘긴다. `keyDown:`으로 받은 키는
  super `keyDown:`에 넘긴다. 메뉴와 다른 뷰는 다시 판정하지 않는다. WebKit은 페이지가 처리하지 않은 key-down을 같은
  `NSEvent`로 앱에 다시 보내므로, 다시 넘긴 이벤트(시각·keyCode)를 5초 동안 기억해 판정하지 않고 super에 맡긴다.
  표지는 각 이벤트를 super에 넘기기 직전에 남기며, 개수 상한은 결과 전에 붙잡을 수 있는 이벤트 수(누름 64개 × 첫 누름·반복
  64개·key-up)와 같아 한 번에 넘기는 이벤트의 표지가 넘기기 전에 밀려나지 않는다. 이 상한은 5초 창 전체를 덮지는 않는다.
  5초 안에 결과 여러 묶음으로 4,224개를 넘는 이벤트를 다시 넘기면 앞 표지가 만료 전에 밀려, 늦게 온 반송이 새 키로 판정될 수
  있다. 실사용 반복 속도로는 닿지 않는 한계로 둔다. 다시 넘기는 도중 다시 들어온 키도 판정하지 않는다. debug 빌드에서 OS 합성 키(`CGEvent`) 입력으로 확인한 범위:
  동작하지 않은 키(측정 당시 있던, 포인터 아래 링크를 복사하는 단축키에 실행 대상이 없던 경우)의 수식키 없는 키·Ctrl 조합·Cmd+Shift 조합이 원래 key·code·수식키로
  페이지 keydown 1건과 keyup 1건이 되고, 10회 연타는 10건, 길게 누르기는 첫 누름 1건과 `repeat` 반복 5건이며, Cmd 조합을
  다시 넘겨도 같은 키가 두 번 기록되지 않는다. 동작한 키(이름 바꾸기 팝업, 탭 전환, 활성 카테고리 전환)는 페이지 keydown이
  없다. 키가 어느 입구(`performKeyEquivalent:`·`keyDown:`)로 들어왔는지는
  로그가 없어 측정으로 가르지 않았다. 사람 손 입력·IME 조합·결과 전에 surface를 닫는 경우는 실제 실행으로 확인하지 않았다.
- 결과 전에 온 자동 반복과 key-up도 그 누름과 함께 붙잡는다(Windows·macOS). 한 누름에 붙잡는 반복은 64개까지이고 넘친
  반복은 붙잡지 않고 소비한다. 그래서 결과가 동작하지 않음이어도 65번째 이후 반복은 페이지로 가지 않는다. 결과는 보통 한
  폴링 안에 오므로 실사용 반복 속도로는 이 상한에 닿지 않는다. 이 상한은 결과가 오지 않을 때 메모리가 늘지 않게 하는 안전
  상한이다. 동작하지 않았으면 누름·반복을 순서대로 넘기고,
  동작했으면 버린다. 붙잡은 key-up은 결과와 관계없이 key-down 뒤에 넘긴다. key-up은 판정하지 않고 페이지로 보낸다:
  Linux는 key-release를 엔진에 그대로 두고(`linux/key_press.rs`), Windows·macOS는 결과 전이면 붙잡았다가, 결과 뒤면 바로
  넘긴다. 그래서 Tasty 단축키가 동작한 키도 페이지는 key-down 없이 key-up만 받는다. 예외는 사본 상한에 밀려 버린 누름의
  key-up이다(아래 "사본 상한").
- Windows·macOS의 누름 기록: 자동 반복은 그 view에서 그 물리 키를 뗄 때까지 첫 누름의 결과를 따른다. 넘겼으면 반복도
  엔진·페이지로 가고, 동작했거나 입력 게이트에 막혔으면 소비한다. 누름과 결정은 창의 누름 장부(`press_book::PressBook`의
  `native_*`)에, 붙잡은 사본은 `key_hold::KeyHold`에 있다. 열린 누름의 결정을 개수로 밀어내지 않는다
  (`windows_decided_limit_is_not_kept`).
  판단 전에 포커스를 옮겨도 그 키는 원래 웹 화면에 들어간다: 포커스 변화는 누름과 사본을 바꾸지 않고, 늦게 온 결과는 키를 받은
  view에 평소대로 다시 넘긴다. 창이 OS 포커스를 잃을 때는 예외로, 페이지에 도달했고 아직 떼지 않은 키에 key-up을 보내 끝낸다
  (`PlatformWebView::release_page_keys`). 뗌이 다른 앱으로 갈 수 있기 때문이다. 앞 누름의 key-up을 보지 못한 채 같은 키를 새로 누르면 앞 누름을 닫고 새 누름을 연다. 앞 누름은
  뒤 반복·key-up을 받지 않고 이미 붙잡은 이벤트만 그 결과대로 넘기거나 버린다. 다른 view가 받은 같은 키는 그 view의 누름이다
  (`a_new_down_on_c_keeps_b_copy_and_order`). WebView를 다시 만들면 붙잡은 키와 그 view의 누름이 함께 사라져 옛 결과는 아무것도
  넘기지 않는다.
- 사본 상한: 결과를 기다리는 사본이 상한을 넘으면 가장 오래된 키는 host가 처리하지 않고, 그 키의 반복과 key-up도 페이지에
  가지 않는다. 처리하는 도중에 밀려난 키는 이미 실행한 효과만 남는다. 상한과 조건은 `key_hold::HELD_LIMIT`,
  `PressBook::copy_evicted`·`forward_blocked`, `webview_keys::consume_native_inputs`가 정본이다
  (`an_evicted_forward_never_runs_its_host_action`, `a_forward_evicted_during_its_callback_ends_as_discarded`).
- 번호로 탭·워크스페이스·카테고리를 고를 때 존재하지 않는 번호는 키를 소비하지 않는다. 이미 선택한 번호는 소비한다. 다음·이전 전환은 이동할 다른 대상이 있어야 키를 소비한다.

키 설정·카테고리 사용 여부(`workspace_categories_enabled`)와 PluginCommandRegistry·PluginsConfig의 전역 revision이 바뀔 때만 정책 스냅숏을 다시 만든다.
modifier가 있으면 winit과 같은 US physical-key 변환을 쓰고 표 밖 키는 논리 키로 돌아간다.
key-up은 전달하지 않고 host의 modifier 저장값도 바꾸지 않는다.
macOS·Windows의 자동 반복은 다시 실행하거나 큐에 넣지 않는다. 반복은 그 view에서 그 물리 키의 첫 누름 결과를 따르므로
첫 누름 뒤 수식키를 떼도 다시 판정하지 않는다(위 "누름 기록"). 예외로 그 view에 그 키의 열린 누름이 없거나 결과를
기다리는 누름의 사본이 없으면 그 자리의 수식키로 판정한다. 정확한 갈래는 `key_hold::KeyHold::repeat`가 정본이다.
Linux/GDK의 key press에는 repeat 표시가 없어
정상 press 오판을 피하려고 반복도 일반 press로 처리한다.
Windows WebView2는 `AcceleratorKeyPressed`를 Ctrl이나 Alt를 누르고 있거나 글자로 바뀌지 않는 키에서만 올린다
([ICoreWebView2Controller](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2controller)).
그래서 Windows는 controller를 `AllowHostInputProcessing`
([ICoreWebView2ControllerOptions4](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2controlleroptions4))
을 켜서 만든다. 이 옵션의 키보드 포커스 창은 host GUI 스레드에 있으므로 페이지로 갈 key-down이 winit 메시지 루프를 먼저 지난다.
winit 메시지 훅(`webview/windows/host_input.rs`)이 Translate·Dispatch 전에 그 메시지의 창이 어느 WebView 자식 창 아래인지 찾고,
그 WebView의 `WebViewKeySink`로 위와 같은 순서(반복 → 입력 차단 → 편집 명령 → host 가져가기)를 판정한다.
소비한 key-down은 보내지 않으므로 WM_CHAR도 생기지 않는다. key-up, IME가 처리하는 키(`VK_PROCESSKEY`), 변환표 밖 키,
WebView 밖으로 가는 메시지는 판정하지 않고 그대로 보낸다. 그래서 Ctrl·Alt 없이 누르는 글자·숫자·기호 키(Shift 조합 포함)에 준
편집 바인딩도 웹 화면에서 받는다. host 액션도 다른 OS와 같이 수식키 유무와 관계없이 가져간다.

이 view에서도 `AcceleratorKeyPressed`는 같은 판정(`keys::route_key_down`)을 한다. 훅이 소비한 key-down은 Dispatch되지 않으므로
WebView2가 그 키로 이 이벤트를 올리지 않는다. 훅이 통과시킨 키는 이 이벤트에서 한 번 더 판정하지만, 판정은 소비하지 않을 때 상태를
바꾸지 않아 같은 결과(통과)가 된다. 그래서 바인딩이 두 번 실행되지 않는다. 훅을 지나지 않은 키는 이 이벤트가 판정한다.
controller 생성을 기다리는 `wait_with_pump` 같은 중첩 메시지 루프, 창 이동·크기 조절 modal loop, `DoDragDrop`,
다른 스레드가 `SendMessage`로 보낸 키가 여기에 해당한다. 이 경우 Ctrl·Alt 조합과 글자가 아닌 키는 기존처럼 받지만,
이 이벤트가 오지 않는 Ctrl·Alt 없는 글자 키 바인딩은 그동안 페이지에 입력된다.

훅 경로에서 Ctrl·Alt·Super 없이 누른 글자 키는 다른 OS와 같이 현재 배열의 논리 문자로 비교한다(`windows/keyboard.rs`의
`layout_character_key`). GUI 스레드의 입력 언어(`GetKeyboardLayout(0)`)와 키 상태(Shift·CapsLock)로 `ToUnicodeEx`를
부르며, 0x4 플래그로 dead key 상태를 바꾸지 않아 뒤따르는 메시지의 조합이 그대로 남는다. 이 플래그는 Windows 10 1607부터
지원되므로 그보다 오래된 Windows에서는 dead key 조합이 깨질 수 있다. dead key는 어떤 바인딩과도 맞지 않는 `Key::Dead`가
되어 페이지로 간다. 배열이 문자를 만들지 않거나 제어 문자를 만들면 VK의 US 배열 문자(`vk_to_winit_key`)를 쓴다.
Ctrl·Alt·Super 조합은 계약대로 물리 키의 US 배열 문자로 비교한다(`tasty_key_match::shortcut_lookup_key`). AltGr는
`GetKeyState`가 Ctrl+Alt로 읽으므로 이 규칙을 따른다. `AcceleratorKeyPressed` 경로는 Ctrl·Alt 조합과 글자가 아닌 키만 받으므로
VK 변환값을 그대로 쓴다.

옵션 인터페이스(`ICoreWebView2Environment10`, `ICoreWebView2ControllerOptions4`)가 없는 옛 runtime이거나 이 옵션으로
만든 controller 생성이 실패하면 경고를 남기고 옵션 없이 다시 만든다. 그 view는 `AcceleratorKeyPressed`로 판정하므로
Ctrl·Alt 없는 글자 키 바인딩은 페이지에 입력된다. 사용자 세션의 runtime 156에서는 옵션을 켠 생성이 성공했고,
session 0에서 실행한 하네스에서는 같은 생성이 `REGDB_E_CLASSNOTREG`로 실패했다. 이 실패 경로의 Tasty 실제 실행은 측정하지 않았다.
폴백은 그 view가 닫힐 때까지 유지되며 warn 로그 외의 표시는 없다.

키 도착만으로 모델 focus를 바꾸지 않는다. X11에서는 포인터가 자식 위에 있다는 이유로 키가 올 수 있다.

Linux X11에서 키 쥘 곳이 아닌 webview가 받은 키(엇나간 키)는 Tasty 창으로 다시 보낸다(`linux/key_press.rs`의
`route_stray`, `linux/stray_send.rs`). 판정은 재전송·반송 표지 검사 바로 뒤, 수식키·편집·host 판정보다 앞이다. 키를 받은
surface가 다음 키가 볼 키 쥘 곳(대기 알림까지 적용한 값, `holder_after_pending`)이 아니거나 OS 모달이 열렸으면
엇나간 키다(`WebViewKeySink::stray_decision`). 그 키는 같은 X 연결로 부모 X 창에 `XSendEvent`(propagate 거짓, 누름은
`KeyPressMask`, 뗌은 `KeyReleaseMask`)로 보내고, 부모에 키 사건을 고른 winit이 창 키로 처리한다. 사건의 `window`는 부모,
`root`는 부모 창 화면의 root, `subwindow`는 운반 표지(아래)다. state에는 core 수식키·버튼 비트(0–12)와 keyboard group(13·14)만 두고
GDK 가상 비트(Super·Meta 등)는 뺀다. 좌표는 부모 기준 `XQueryPointer`가 같은 화면이면 그대로, 다른 화면이면 0·0과
`same_screen` 거짓이다. 조회 오류면 보내지 않는다.

state는 X 규약대로 그 키가 바뀌기 전의 상태이고 입력기도 읽으므로 고치지 않는다. 그런데 서버의 `XkbStateNotify`는 다시 보낸
키보다 먼저 winit에 닿으므로, 키만 보내면 winit은 수식키를 누르는 동안 눌리지 않은 것으로, 뗀 뒤에는 눌린 것으로 안다. 그래서
수식키를 보낸 뒤에는 같은 연결과 같은 보호 구간에서 서버의 지금 XKB 상태를 읽어 부모 창에 `XkbStateNotify`로 알린다
(`linux/modifier_notify.rs`). 수식키인지는 keysym으로 판정한다. gdk 바인딩의 `is_modifier()`는 C 구조체의 비트필드와 다른 자리를
읽어 쓸 수 없다. 이 알림이 없을 때 포인터가 페이지 위면 단축키 도움말이 누르는 동안 뜨지 않고 뗀 뒤에 뜨는 것을 창 관리자가 없는
X11과 openbox에서 측정했다. 격리한 GNOME XWayland에서는 알림이 없어도 정상이었고 이유는 확인하지 않았다.

- 보장하는 장면은 판정 때 대기열이 비고 소비 중이 아니며, 송신 때 창 소유가 유효한 경우다(그 밖은 아래 경계).
- X focus가 부모 창 밖이거나 None·PointerRoot면 보내지 않는다(새로 판정한 누름이면 그 반복·뗌도 버린다). Tasty가 X focus를 갖지 않은
  동안의 키를 Tasty 창 키로 만들지 않는다. 이 검사는 창으로 보낼 키(창 행)의 것이다. 페이지가 받은 누름의 반복·뗌(같은
  페이지의 페이지 행)은 이 검사 없이 그 페이지에 둔다. 서버를 잡지 않고 먼저 한 번 보고, 창 안이면 서버를 잡은 동안 창
  소유·부모 창 확인, 포커스 돌림, 포인터 조회, 송신을 한다. 돌림·조회·송신은 각 요청의 X 오류를 잡으려 보호 안에서
  `XSync`하고(요청마다 오류 칸), 놓을 때 놓는 요청을 바로 보낸다(`ServerGrab`, 아래 포커스 넘김과 같은 잡기). 포커스
  넘김 backend는 바깥 오류 칸 하나가 잡기 전에 열려 놓은 뒤 `XSync`로 끝나므로 두 경로의 요청 경계가 다르다. 보호 안의
  확인에서 창이 소유를 잃었으면(다른 클라이언트가 그 사이 다른 창을 활성화함) 포커스를 돌리지도 키를 보내지도 않는다.
- X focus가 자식 창(어느 webview든) 안이면 winit은 활성 창을 모르므로, 같은 연결로 먼저 `XSetInputFocus(부모)`를 보낸 뒤
  키를 보낸다. 돌리는 요청의 X 오류는 그 요청 번호로 따로 잡고, 오류가 없을 때만 돌렸다고 본다. 돌렸으면 송신 결과와
  상관없이 X focus를 품었던 부모의 자식 창(키를 받은 webview든 다른 webview든)의 surface를 다음 동기화가 그 surface의 회수
  기록과 포커스 넘김 기록의 회수 시도에 넣는다(`stray_send::settle`, `key_release::note_focus_returned_by_stray_keys`).
- 송신 결과 정산(`stray_send::settle`): 보내지 못한 것이 새로 판정한 누름이면 그 누름을 버림으로 적어 반복·뗌을 버린다.
  열린 누름의 창 결정을 따른 누름(반복, `StrayDecision::follows`)이면 그 사건만 버린다. 실패한 사건은 결정을 바꾸지 않고
  (표본 표시·펌프 번호 그대로), 이후 사건은 그때의 결정과 아래 펌프 규칙을 따른다. 뗌은 판정 때 이미 누름을 닫았다.
- 운반 표지(`stray_send::carry_to_parent`): 창으로 다시 보내는 키(운반)마다 GUI 스레드에서 단조 증가하는 31비트 번호를
  주고 `subwindow`에 `0x8000_0000 | 번호`를 싣는다(`press_book::carry_tag`). X 자원 ID는 위 3비트를 쓰지 않아 실제 사건의
  `subwindow`와 겹치지 않는다. 보내기 전에 그 누름의 결정을 다시 읽어 버린 누름이면 보내지 않고, 번호를 다 썼으면 보내지
  못한 것으로 본다. 표지 없이 보내지 않는다. 보냈으면 창의 운반 표에 번호와 누름을 적고(열린 누름이 없는 뗌의 운반은 누름
  없이), 표가 상한(`press_book::CARRY_LIMIT`)을 넘으면 가장 오래된 번호를 회수한다. 보내지 못한 번호는 다시 쓰지 않는다. 표지는 출처 인증이
  아니다. 위조 표지는 표에 없는 번호로 끝나거나 그 번호의 운반 하나를 소비할 뿐 결정·다른 누름을 바꾸지 않는다.
- 이미 합성된 GDK 사건(`send_event` 참)은 다시 보내지 않고 페이지 경로에 둔다.
- 반복·뗌은 누름의 결정을 따른다. 그 사이 키 쥘 곳이 바뀌어도 그렇다. 창 단위 누름 장부(`press_book::PressBook`, 창의
  모든 webview가 공유)가 물리 키의 누름부터 뗌까지(누름)마다 ID를 주고 그 ID로 결정·표본 표시·운반을 적는다. 키마다 열린
  누름은 하나이고(X keycode 색인), 닫힌 누름의 기록은 창으로 보낼 뗌의 송신 결과가 나오고(`PressBook::send_settled`) 그
  누름을 가리키는 운반이 도착하거나 회수될 때까지 남는다. 그래서 같은 키의 앞 누름의 늦은 사건이 뒤 누름의 기록을 덮거나
  닫지 않는다. 창으로 보낸 누름의 반복·뗌은 어느 webview에 와도 창으로 보내고, 보내지 못한 누름의 반복·뗌은 버리고,
  페이지가 받은 누름의 반복·뗌은 그 페이지에 오면 그 페이지에 둔다. 다른 페이지가 받은 누름의 반복·뗌은 그 입구에서
  새로 판정한다(결정을 옮기는 조건은 `PressBook::gtk_key`가 정본이다). GTK 누름에는 반복 표시가 없어 열린 누름의 누름을 반복으로 본다. 뗌은 누름을 닫는다.
  뗌을 놓친 누름은 아래 X 서버 키 상태 표본과 GTK 펌프를 근거로 다음 입력에서 교체된다(조건은 `PressBook::gtk_key`·
  `PressBook::sample`과 `press_book` 시험이 정본이다). 창 소유 표본이 `NotOwned`면(창이 실제로 OS 키 소유를 잃음) 열린
  누름을 모두 닫는다. 창의 마지막 webview가 사라져도 키 상태를 물을 곳과 폴링이 없어 열린 누름을 모두 닫는다. 철거하는
  순간(`key_release::drop_stale_views`·`retire_rejected_webviews`) 닫으므로 같은 surface를 곧바로 다시 만들어도 새 webview가
  옛 누름을 이어받지 않는다.
- 창 입구 귀속(`App::window_key_arrived`): 부모 창(winit)이 받은 키 사건은 창 사건 처리의 맨 앞, 포커스 합성 거름·모드
  분기·보류보다 앞에서 처음 도착할 때 한 번 장부에 귀속한다. 출처는 포크 winit이 알린 X 사건 출처
  (`KeyEventExtX11::x11_origin`)로 실제 사건·운반·외부 합성·출처 불명으로 가르고, 분류 순서와 조건은 `window_key_origin`과
  시험 `a_window_key_origin_resolves_in_order`가 정본이다. 실제 사건은 그 키의 열린 누름에, 운반은 표지의 번호로 그 누름에
  귀속하고 운반은 색인을 바꾸지 않는다. 원격 XIM이 돌려준 사건도 표지가 있으면 그 번호의 누름에 귀속한다. 표에 없는 번호,
  외부 합성, 출처 불명은 장부를 바꾸지 않고 창 키 경로로 간다(`PressBook::window_key`). winit 포커스 합성은 장부 밖이다.
  귀속한 누름이 버린 누름이면 그 사건을 여기서 소비해 어느 모드·보류에도 넘기지 않는다(포커스가 터미널로 가도 그 반복이
  터미널에 들어가지 않는다). 보류했다가 다시 부르는 사건(재생)은 다시 귀속하지 않는다. 출처 불명인 실제 뗌은 누름을 닫지
  않으므로 그 누름은 다른 입구의 뗌이 닫거나, 아래 표본·펌프를 근거로 다음 입력에서 교체된다.
- 보내지 못한 누름도 X 서버 키 상태 표본을 받는다. GTK 펌프 앞에서 표본을 기다리는 누름이 있으면 키 상태를 한 번 묻고
  (`begin_gtk_pump_with_samples`, `WebViewKeyBridge::sample_before_pump`) 뗀 것으로 보인 누름에 표시한다. 표시와 그 뒤 GTK
  펌프는 뗌을 놓친 누름을 다음 입력에서 교체할 근거가 되고, 표시 뒤 펌프는 시작할 때 GDK 연결을 서버와 맞춘다. 표본 대상,
  조회 실패 표시, 교체 조건은 `PressBook::sample`·`PressBook::gtk_key`·`PressBook::awaits_gtk_pump`와 `press_book` 시험이
  정본이다.
- 다른 페이지 C에 온 반복·뗌(그 페이지가 받은 누름의 짝), 판정 때 대기열에 항목이 있거나 소비 중인 경우, 같은 펌프의
  뒤 GTK 클릭·전달 키와 재전송 키의 상대 순서는 이 경로가 보장하지 않는다(입력 순서 경계 설계의 몫).
- 키를 보낸 뒤 winit이 읽기 전에 활성 창이 바뀌면 그때의 활성 창이 받는다. 다시 보낸 키 가운데 비기본 keyboard group(XKB
  그룹 전환), AltGr(ISO_Level3) 조합, 포인터가 다른 화면에 있을 때의 키는 보장 밖이다.
Linux만 webview가 있는 창이 활성·비최소화이고 보이는 webview나 native 작업(호스트가 넘기는 문서 응답의 로드·리소스
완료, `webview_keys.rs`의 `received_work_pending`)을 기다리는 숨은 webview가 있을 때 16ms GTK poll을 사용하고, 그 밖의
숨김·비활성 때 취소한다. 다만 Linux에서 아래 포커스 넘김을 미루는 동안과, 엇나간 키 장부가 표본이나 표시 뒤 펌프를 기다리는
누름을 가진 동안(`WebViewKeyBridge::stray_wakes`)은 webview가 있는 창이면 숨김·비활성이어도 이어진다.
macOS의 performKeyEquivalent도 실제 first responder가 자기 뷰 안에 있을 때만 가로챈다.

## 포커스 — 회수는 **조건부**다

host는 실제 focus가 해당 자식 안에 있을 때만 부모 winit 창으로 회수한다. 회수하는 경로는 세 가지다.

- 동기화마다: OS 키 포커스를 쥔 webview를 회수할지는 판정 하나(`webview_sync::key_release::release_webview_key_focus`,
  키 쥘 곳은 `key_focus::webview_key_holder_of`)가 정한다. 조건은 그 함수와 W2 시험(`popup::route::tests::webview_release`)이
  정본이다. 같은 구간에 다시 쥐거나 늦게 나타난 webview도 회수한다. 판정은 표시 술어 관측 뒤, 표시 적용 전이다.
  판정 전에 대기열 앞의 아직 소비하지 않은 누름 알림을 알림 소비와 같은 전이로 먼저 소비한다
  (`key_release::release_after_native_focus_notices`). Windows는 winit이 누름 메시지와 다시 그리기를 한 회차 안에서
  차례로 처리하므로, 그러지 않으면 방금 누른 webview를 앞 포커스 노드로 판정해 회수하고 뒤따르는 글자 키를 잃는다.
  전달 키 뒤에 남은 누름은 아직 적용되지 않았으므로(앞 키가 탭·덮개·포커스를 바꿀 수 있다), 남은 알림을 지금 상태의
  예측표로 도착 순서대로 적용할 때 키 쥘 곳이 되는 surface만 회수를 보류하고(`WebViewKeyBridge::pending_holders`, 대기
  알림 예측과 같은 걸음) 나머지는 회수한다. 덮개가 가지는 누름, 창 전체를 막는 노드 밑의 누름, binding이 맞지 않은
  누름, 앞 노드(주소 띠·팝업)를 놓지 못하는 포커스 획득은 보류하지 않는다. 앞 키가 상태를 바꿔 그 알림이 소비될 때
  그 surface가 키 쥘 곳이 되면, 회수는 되돌리지 않고 아래 포커스 넘김이 그 조건대로 다시 판정한다(회수 시도가 판정을 다시
  여는 사건이다). 이번 프레임에 숨는 webview(모드 `Hide`, overlay 열림)는 보류하지 않는다. 보류한 후보가 있었는지를
  돌려주고, 같은 동기화의 포커스 넘김 자리가 아래 넘김 보류와 합쳐 의무(`MainViewState::webview_key_focus_due`)를 한 번
  정한다(`key_give::settle_key_focus_due`). 대기열이 비면(소비, `retire_view`, HTTP 문서 교체의 `retire_page`, 동기화의
  선두 소비 어느 쪽이든) 동기화를 한 번 예약한다(`key_release::key_focus_retry_due`). 판정을 마친 동기화는 의무를 지운다.
- 주소 띠가 키보드 포커스를 새로 얻을 때: 그 surface의 페이지가 OS 키 포커스를 쥐었으면 회수한다
  (`key_release::release_page_under_band`). 띠가 포커스를 가진 동안에만 OS 포커스를 조회한다.
- 탭·workspace 전환으로 surface가 활성 탭에서 빠질 때: 그 surface만 전이마다 한 번 회수한다.
  숨기기 전에 회수한다. 숨긴 뒤에는 backend가 focus가 이미 자식 밖에 있다고 판정할 수 있다.
  창이 비활성이면 창이 활성이 될 때까지 미루고, 그 사이 다시 활성 탭에 들어오거나 닫힌 surface는 뺀다.

overlay 판정(`has_egui_overlay_open`)은 host [passive 팝업](popup.md#passive-팝업)을 세지 않는다. 열린 plugin 팝업은
passive여도 overlay 항이다(`MainViewState::has_egui_overlay_open`). 구멍으로 보이는 plugin 팝업만 뺀다. host passive 팝업은 토스트 카드와 같이 겹치는
webview만 숨긴다.
포커스를 받지 않는다고 선언한 팝업(`keyboard: None`)은 제외한다. 이 팝업은 webview를 숨기지 않고 그 사각형을 webview에서 구멍으로 뺀다([passive 팝업](popup.md#passive-팝업)). plugin 팝업은 범위를 덮지 않고 바깥 클릭으로 닫히지 않을 때만 이렇게 다루고, 나머지는 오버레이 대상이다.

탐색이 끝나지 않아 활성 탭의 webview를 숨기는 경우, 토스트 카드나 passive 팝업(포커스를 받지 않는다고 선언한 팝업(`keyboard: None`)은 제외한다, [passive 팝업](popup.md#passive-팝업))과 겹쳐 그 webview만 숨기는 경우([토스트](toast.md#native-webview-위의-토스트), 키를 받는 webview는 숨기지 않는다), surface를 닫는 경우는 회수하지 않는다.
다시 보이거나 overlay가 닫혀도 회수한 자리에 native 자식 focus를 되돌리지 않는다. 키 쥘 곳 webview가 다시 보이면 아래
포커스 넘김이 그 조건대로 OS 키 포커스를 준다.

### 포커스 넘김

키 쥘 곳 webview에는 OS 키 포커스를 준다(`webview_sync::key_give::give_webview_key_focus`). 판정 자리는 프레임 동기화의
표시 적용(`apply_reveal`) 뒤 한 곳이다. 회수가 모두 그 앞이라 두 자식이 포커스를 다투지 않는다. 다음이 모두 참이면 준다.

- 대상: 이번 동기화가 다리에 게시한 키 쥘 곳(`key_release::publish_key_holder`의 반환값)이 그 surface다. binding이 맞지
  않으면 키 쥘 곳이 없다.
- 보임: 이번 표시 결정(`apply_reveal`이 돌려준, 보이도록 정한 surface들)에 그 surface가 있다. W2의 드러남(`Hide`가 아님)만으로는
  주지 않는다. 그림이 준비되지 않아 표시를 미룬 webview에는 주지 않는다.
- 창: 이번 동기화의 창 소유 표본(`WindowSample`, 아래)이 `Owned`다. backend가 호출 직전에 같은 관측을 한 번 더 하고 그
  결과가 앞선다. 다른 앱의 포커스를 가져오지 않으려고 보는 것은 이 두 관측이다. Linux는 서버 보호 안에서 확인과 변경을
  함께 한다. Windows는 foreground 관측 뒤 가시성 조회와 `MoveFocus`가 이어져 그 사이에 활성 창이 바뀔 수 있다. 그 구간
  안에서 다른 앱을 활성한 Windows 측정(W2d, 10회)에서는 포커스를 가져온 회가 없었다.
- 순서: 대기열에 native 입력이 남지 않았고 소비 중이 아니다(`has_focus_requests` 거짓). 남았으면 판정하지 않고 의무를
  세운다(위 회수의 의무와 같은 하나).
- 사건: 포커스 넘김 기록(`state::key_focus_give::KeyFocusGive`)이 그 surface를 판정함으로 갖지 않는다. 이미 OS 키 포커스를 쥐었으면
  부르지 않고 판정함으로 둔다.
- Linux 엇나간 키: 창으로 다시 보낸 열린 누름(장부의 창 누름, 이하 창 행) 가운데 눌린 것으로 세는 행이 없다
  (`WebViewKeyBridge::window_key_held`). 이 조건은 물리 눌림의 확인이 아니라 행의 상태다. 키가 눌린 동안 주면 그 키의 반복이 페이지 창에 와 다시 창으로 보내며 X focus를 부모로 돌리고 다음 동기화가 다시 주는 왕복이
  생긴다. 창 행이 있으면 판정 때 X 서버 키 상태(`KeyFocusWebView::key_map`, winit 연결의 `XQueryKeymap` 한 왕복)를 물어
  눌려 있지 않은 키의 행을 뗀 것으로 표시한 뒤 본다(`WebViewKeyBridge::settle_window_keys`). 조회가 실패하면 서버가 뗌을
  봤다는 근거 없이 창 행을 모두 같은 표시로 바꾼다. 키가 여전히 눌려 있어도 다른 대기 행이 없으면 아래 펌프 뒤 다시
  판정한다. 표시한 행은 그 표시 뒤에 시작한 GTK 펌프 한 번이 끝날 때까지 눌린 것으로 센다: 서버가 그 뗌을
  처리했어도 GDK 연결의 콜백은 아직 오지 않았을 수 있고, 주고 나서 그 뗌이 창으로 다시 보내지면 X focus를 부모로 돌려
  다시 주게 된다. 그 펌프는 시작할 때 GDK 연결을 서버와 맞춰(`sync_gdk_with_server`, `gdk_display_sync`) 서버가 이미
  처리한 사건을 받아 쌓인 GTK 사건을 다 처리한다(`App::pump_gtk_events`, `WebViewKeyBridge::begin_gtk_pump`·`end_gtk_pump`).
  표시 전부터 돌던 펌프의 끝은 세지 않는다. 그 사이 그 키의 뗌이 페이지 창에 오면 행선을 창으로 정하고 행을 지운다. 실제
  송신은 위 엇나간 키의 재전송 규칙을 따른다: X focus가 부모에 남아 있으면(아직 주기 전) 포커스를 돌리지 않고 보낸다. 그
  사이 다른 창이 활성이 되어 X focus가 부모 창 밖이면 송신이 거절될 수 있고, 같은 부모의 자식에 X focus가 있으면 재전송이
  먼저 부모로 돌리기를 요청한다(`XSetInputFocus(부모)`). 그 요청에 X 오류가 있어도 송신은 시도하고, 오류가 없을 때만
  돌렸다고 본다. 표시 행이 그 펌프를 기다리는 동안 온 그 키의 누름은 반복으로 취급해 창으로 보내고 행을 둔다. 뗌이 그
  펌프에 오면 그 앞의 누름은 실제로 반복이다. 뗌이 GTK에 오지 않았으면(입력기 소비, 다른 클라이언트의 잡기) 조회 뒤 같은
  펌프 안의 실제 새 누름도 창으로 간다. 이 경우는 보장 밖이다. 펌프가 끝난 뒤 남은 그 표시 행에 뗌이 먼저 오면 그 뗌은
  행을 따라 창으로 가고 행을 지운다. 누름이 먼저 오면 새로 판정하고, 그 누름이 키 쥘 곳 페이지에 와 페이지 행으로 덮으면
  이후 같은 페이지의 반복·뗌은 그 행을 따른다. 그 펌프가 끝난 뒤에도 남은 표시 행은 세지 않는다(뗌이 GTK에 오지 않음: 입력기 소비, 다른
  클라이언트의 잡기). 기다림이 끝난 표시 행에 그 키의 누름이 오면 새로 판정한다. 눌린 것으로 세는 창 행이 남아 있으면 판정하지 않고
  미룬다(`WebViewKeyBridge::hold_give`). 서버 키 상태는 X 서버가 처리한 논리 상태라, 동기 grab 등으로 서버의 키보드 처리가
  멈춘 동안에는 물리 뗌보다 늦게 바뀔 수 있다(그동안 미룸이 이어진다). 미룸이 끝나는 자리는 하나다
  (`WebViewKeyBridge::hold_ended`: 미뤘고 눌린 것으로 세는 창 행이 더 남지 않음). 창 입구 귀속(`App::window_key_arrived`)과
  Linux 펌프마다의 확인(`key_give::held_give_settled`, GTK 사건 처리 뒤, 미루는 동안 남은 창 행을 서버 키 상태로 맞춘다)이
  이를 보고 창을 다시 그린다. 판정 자리와 펌프 자리는 같은 규칙으로 센다. 다음 동기화는 그때의 키 쥘 곳으로 다시
  판정한다(키 쥘 곳 없음·미표시·창 소유 표본이 `Owned`가 아님·대기열 보류·이미 쥠이면 호출하지 않는다). 그래서 페이지 창이
  받은 뗌이 표를 지우고 창으로 다시 보낸 뗌이 창 입력으로 끝나지 않아도(XIM 필터가 소비), 뗌이 창 경로에 오지 않아도, 창
  소유를 잃어 표가 비어도 다음 동기화가 온다. 미루는 동안은 webview가 있는 창이면 숨김·비활성이어도 WebView 폴링 타이머를
  이어 가 펌프와 이 확인이 다시 온다.

사건 하나당 호출은 한 번이다. 기록은 매 넘김 자리에서 사건을 먼저 반영한 뒤 판정한다. 판정함을 비우는 사건은 키 쥘 곳이
바뀜, 그 surface의 보임 구간 시작(앞 동기화 표시 결정에 없던 surface), 이 패스에 그 surface에 회수를 부름(주소 띠, 탭
회수, W2, Linux 엇나간 키의 포커스 돌림), view 수명 끝(`retire_view` 두 자리, `retire_page`), Tasty 창의 OS 활성을 다시
관측함(표본 `NotOwned` 뒤 `Owned`)이다. 사건 없이 OS 포커스가 부모로 간 경우(외부 도구, 페이지 UI가 닫히며 부모에 남김)는
누를 때까지 그대로다. 실패한 호출도 같은 사건에서 다시 부르지 않는다.

창 소유 표본은 winit의 Focused 저장값(`host_window_has_os_focus`)이 아니라 backend의 창 단위 native 관측이다. 키 쥘 곳
webview가 없으면 창의 다른 webview로 잰다. `Unknown`은 저장값을 바꾸지 않아, 다른 창을 활성화한 적 없이 None·PointerRoot를
거쳐 돌아오면 사건이 아니다. 창 단위 관측이라 자식↔부모 전환(회수 직후 포함)에서도 `Owned`가 이어진다. 호출이 비활성
(`Refused(NotActive)`)으로 끝나면 `NotOwned`로 저장해 다음 `Owned`가 재활성 사건이 된다. 두 동기화 사이에 비활성→활성이 모두
끝나면 표본이 `Owned`로 이어져 사건을 놓친다(Tasty 추가 호출 없음). Linux X11에서 키 쥘 곳 webview가 X focus를 쥔 채 다른 앱으로 가면 부모 창은 이미 focus 밖이라 winit 사건이 없다. 그래서 Linux에서는 창의 WebView 폴링(`App::pump_webview_key_events`)에서 그 창의 일반 폴링 조건(`webview_poll_needed`)이 내려가는 패스(창의 OS 활성이 끝남, 최소화, 보이는 webview·native 작업이 없어짐)에서 창을 다시 그린다. 이 다시 그리기는 다음 동기화가 창 소유를 다시 관측하게 할 뿐이다. 그때 X focus가 다른 창으로 옮겨 가 있으면 `NotOwned`로 기록한다. 창이 여전히 OS 포커스를 쥐었으면 `Owned`, X focus가 None·PointerRoot면 `Unknown`일 수 있다. 마지막 WebView가 사라진 창은 그 패스를 건너뛴다(폴링 판정을 하지 않는다). 포커스 넘김을 미루는 동안이면 그 패스 뒤에도 폴링 타이머가 남을 수 있다(`webview_poll_pass`). Windows·macOS는 창 포커스 사건이 오므로 이 다시 그리기가 없다.

| 플랫폼 | 창 소유 표본 `Owned` / `NotOwned` / `Unknown` | 호출 직전 확인 | 주는 호출 | 결과 |
|--------|-------------------------------------------|----------------|----------|------|
| Linux | `XGetInputFocus`가 부모 X 창이나 그 자손 / 그 밖의 실제 창 / None·PointerRoot | 서버 보호(`XGrabServer`) 안에서 자기 X 창의 map 상태, X focus가 부모 창 안 | WebView 위젯의 GDK native 창(`webview.window()`의 XID)에 `XSetInputFocus(RevertToParent, CurrentTime)` | 보호 안 재확인이 자기 X 창 안이면 `Given`, 아니면 `Raced`. `Given`·`Raced`로 끝날 호출에서 그 구간 그 연결·그 요청 번호 이후의 X 오류가 있었으면 `Failed`. 앞 확인의 조회가 실패하면 그 확인의 거절이다(map 상태를 읽지 못하면 `NotViewable`, X focus가 부모 창 안인지 확인하지 못하면 `NotActive`) |
| macOS | `isKeyWindow` / key window 아님 / 창 없음 | key window, `isHiddenOrHasHiddenAncestor` | `makeFirstResponder` | 거절이면 `Failed`, 뒤 first responder가 자기 계층 안이면 `Given`, 아니면 `Raced` |
| Windows | `GetForegroundWindow`의 root가 부모 root / 다른 창 / foreground 없음 | 표본 `Owned`, `IsWindowVisible`과 controller `IsVisible` | controller `MoveFocus(PROGRAMMATIC)` | 실패 HRESULT는 `Failed`, 직후 `GetFocus`가 자기 계층 안이면 `Given`, 아니면 `Requested` |

- 보장: 페이지가 키를 받는다고 말할 수 있는 것은 `Given`뿐이다. `Requested`는 요청만 성공한 것이다. `NotViewable`이면
  나중에 native 표시가 늦게 반영되어도 그 보임 구간 안에서는 다시 부르지 않는다. 포커스를 옮긴 사건과 포커스 넘김 사이에
  친 글자는 부모 창이 실제로 받았다면 html 노드에서 편집 바인딩만 처리되고 페이지로 가지 않는다. 그래서 그 페이지가 키를
  받는 것은 포커스 넘김이 `Given`으로 끝난 뒤다(`Requested`·거절이면 받는다고 말하지 않는다).
- Linux 서버 보호: 확인과 변경 사이에 다른 클라이언트가 포커스를 얻는 경합을 막는다(`linux/key_give.rs`). GTK 초기화가
  Xlib 전역 오류 처리기를 바꾸므로, 보호 구간 동안만 처리기를 바꿔 그 연결·그 요청 번호 이후의 오류만 이 호출의 것으로
  보고 나머지는 앞 처리기로 넘긴다. 대상이 우리 X 자식 창이 아니라 GDK native 창인 것은 GDK가 그 위젯의 키 사건을 그
  창에서 고르기 때문이다.
- 반향: Windows·macOS는 포커스 넘김 호출 동안 같은 surface의 포커스 획득 알림을 대기열에 넣지 않는다(`WebViewKeyBridge::begin_give`).
  다른 surface의 알림과 누름·전달 키는 그대로 넣는다. macOS `becomeFirstResponder`는 호출 안에서 한 번 온다. Windows
  `GotFocus`는 호출 뒤 비동기로 오거나(훅 없는 view) host 입력 경로에서 오지 않을 수 있다. 호출 밖에
  온 포커스 획득은 모두 사용자 획득으로 소비한다. 그래서 [L에 포커스 넘김, 키 쥘 곳 R로 옮김, 늦은 GotFocus(L)]은 Windows에서 선택이
  L로 돌아온다. 소비한 포커스 획득이 선택을 바꾸지 않았는데 그 surface가 키 쥘 곳이 아니면서 OS 키 포커스를 쥐었으면 창을
  다시 그려 다음 동기화가 회수한다(`webview_keys::press_needs_sync`).
- 이 포커스 넘김은 큐가 빈 동기화의 게시 키 쥘 곳만 다룬다. 포커스를 옮긴 직후 다음 동기화 전의 글자, 대기열에 섞인 클릭·전달
  키와의 순서는 입력 순서 경계 설계가 맡는다.

| 플랫폼 | 자식 focus 확인 | 회수 대상 |
|--------|----------------|-----------|
| Linux | XGetInputFocus에서 부모 체인을 따라 자기 X 창인지 확인. None·PointerRoot 제외 | 부모 X 창 |
| macOS | firstResponder가 자기 뷰 또는 하위 뷰인지 확인 | contentView(winit 뷰), nil 사용 금지 |
| Windows | GetFocus가 자기 HWND 또는 IsChild인지 확인 | 부모 HWND |

탭 회수 미룸과 오버레이 층의 창 활성 판정은 `host_window_has_os_focus`가 맡는다(포커스 넘김의 창 소유 표본과 다르다). base.focused가 참이거나, 어느 webview의
holds_keyboard_focus가 참이면 창이 활성이다. base.focused는 winit의 Focused 이벤트를 따르는데,
Linux/X11에서는 자식 창이 focus를 가져가면 winit이 부모 창에 Focused(false)를 보낸다(실측).
Windows의 winit도 WM_KILLFOCUS를 Focused(false)로 바꾼다(winit 소스 확인).
그래서 base.focused만으로는 회수가 필요한 바로 그 상태에서 회수가 막힌다.

holds_keyboard_focus는 위 표의 자식 focus 확인을 다시 쓰며 다른 앱이 OS focus를 가진 동안에는 거짓이어야 한다.

| 플랫폼 | 다른 앱이 focus를 가질 때 거짓인 이유 |
|--------|--------------------------------------|
| Linux | X focus는 서버 전역이다 |
| Windows | GetFocus는 호출 스레드의 큐가 비활성이면 널을 돌려준다 |
| macOS | first responder는 비활성 창에도 남으므로 key window 여부를 함께 확인한다 |

Linux의 GTK 펌프 폴링(`webview_poll_needed`)도 같은 판정을 쓴다. base.focused만 보면 자식이 X focus를 쥔 동안
GDK가 받은 클릭과 키가 다음 루프 깨움까지 처리되지 않는다(아래 "Linux 클릭 반영 지연").

탭 전환 경로의 OS 조회는 base.focused가 거짓이고 회수할 대상이 있을 때만 하고, 회수할 surface가 없는 프레임에는 조회하지 않는다. 키 쥘 곳 경로는 동기화마다 키 쥘 곳이 아니거나 숨는 webview의 holds_keyboard_focus를 조회한다.
창 활성 판정 없이 backend의 회수 조건(자식 focus 확인)만 쓰면 macOS에서 IPC로 overlay를 열거나 탭을 바꿀 때 비활성 창의 first responder가 바뀐다.
컴파일만으로 이 동작을 확인할 수 없으므로 활성·비활성 창에서 각각 재현한다.
Linux/X11(Xvfb)에서는 X focus를 자식 창에 직접 넣은 상태와 다른 X 클라이언트가 focus를 가진 상태를 확인했다.
실제 클릭은 X focus를 부모 창에 남겨 앞의 상태를 만들지 않았다. Windows·macOS는 실행 환경에서 확인하지 않았다.

## 바탕 포커스 상태

바탕을 바꿔 포커스를 보이는 kind 중 페이지가 바탕을 칠하는 것(번들 markdown)은 호스트가 surface마다 값을 정해 페이지에 넘긴다. 값은 [포커스 정책](../policies/focus.md)의 바탕 판정(`state::surface_focus::bed_focused`)이고, 세션의 포커스와 점유로 정한다. 페이지는 값을 추론하지 않는다.

### 페이지 쪽 계약

- 상태 표지는 CSS 사용자 정의 속성 `--tasty-bed-focused` 하나다. 이름은 호스트와 페이지가 함께 쓰는 계약이라 `tasty-plugin-protocol`의 `bed_focus::BED_FOCUSED_PROPERTY`에 한 번만 정의한다. 바탕 포커스 상태인 동안 `:root`에 빈 값으로 정의되고, 아니면 정의되지 않거나 무효 값(`initial`)이다. 호스트가 넣는 것은 그 속성으로 만든 고정 규칙(`crate::webview::bed_focus`)뿐이며 색 값은 넘기지 않는다. Linux는 `:root{--tasty-bed-focused: ;}`를 넣고 뺀다. Windows는 두 상태를 모두 적은 `:root:root{--tasty-bed-focused: ;}`·`:root:root{--tasty-bed-focused:initial;}` 중 하나를 둔다(아래 "Windows 구현"). macOS는 `:root` 인라인 스타일에 그 속성만 빈 값 또는 `initial`로 쓴다(아래 "macOS 구현").
- 페이지는 두 상태의 값을 자기 CSS에 함께 둔다. `--x-on: var(--tasty-bed-focused) <focus 값>;`은 표지가 없으면 무효가 되고, `--x: var(--x-on, <unfocus 값>);`이 그때 unfocus 값을 쓴다. 표지가 없을 때가 unfocus이므로 호스트가 아무것도 넣지 못한 페이지는 unfocus 값이다.
- 테마가 바뀌면 지금처럼 문서를 다시 만든다. 표지는 테마와 무관하다.
- 받는 kind: `focus_mark`가 바탕으로 분류한 WebView kind, 곧 `bed_focus`를 선언한 kind다. 번들 plugin 중에는 markdown뿐이며 client가 그리는 mirror markdown도 같다. html은 원격·mirror를 포함해 받지 않고, 호스트는 html 페이지에 스타일시트도 스크립트도 넣지 않는다. 제3자 webview 플러그인도 `bed_focus`를 선언하면 받는다.

### 호스트 쪽 순서

- 새 WebView는 첫 문서를 싣기 전에 값을 둔다(`webview_sync::bed_focus::apply_initial`). 포커스가 있으면 첫 렌더부터 focus 값이다.
- 그 뒤 프레임마다 목표 값을 계산하고, 마지막으로 둔 값과 다를 때만 백엔드를 부른다. 계산은 표시 판정보다 먼저 한다. 숨긴 WebView도 갱신하므로 다시 보일 때 숨기기 전 값을 쓰지 않는다.
- 상위층은 백엔드를 `BedFocusSink`로 본다. `set_bed_focused(bool)`로 값을 두고, `take_bed_focus_failed()`로 마지막으로 둔 값이 실패했는지, `take_bed_focus_document_loaded()`로 지난번 뒤로 문서 탐색이 성공으로 끝났는지 받아 표시를 지운다. surface마다 둔 값, 실패 여부, 다시 보낸 횟수를 기록한다(`webview_sync::bed_focus::BedFocusRecord`, `step`). 실패를 받으면 같은 동기화에서 같은 값을 한 번 다시 보낸다. 그 뒤에도 실패하면 목표 값이 바뀌거나 그 view의 문서 탐색이 성공으로 끝날 때까지 보내지 않는다. 바뀐 값은 다시 보낼 횟수를 새로 갖고, 탐색 완료 하나마다 한 번 더 보낸다. 실패가 계속되는 WebView에 프레임마다 다시 보내지 않기 위해서다. 브라우저 프로세스가 끝난 WebView에는 탐색 완료가 오지 않아 더 보내지 않는다. 그 surface가 더 이상 값을 받지 않으면 기록만 지운다. Linux는 넣고 빼는 호출이 같은 호출 안에서 끝나 실패도 탐색 완료도 보고하지 않으므로 값이 바뀔 때만 둔다. Windows는 `NavigationCompleted`가 성공일 때 탐색 완료를 기록한다. macOS는 `didFinishNavigation`에서 탐색 완료를 기록한다.

### Linux 구현

WebKitGTK `UserContentManager`에 User 단계 사용자 스타일시트로 표지를 넣고 뺀다(`linux/bed_focus.rs`). 스크립트를 실행하지 않는다. 스타일시트는 UserContentManager에 남아 그 뒤 싣는 문서(파일 변경 재로드, 테마 변경, `surface.refresh_requested`)에도 첫 렌더부터 적용된다. 그래서 문서 교체와 비동기 완료 순서를 맞출 필요가 없다. 넣고 빼는 호출은 같은 스레드에서 순서대로 web process에 전달된다.

측정(WebKitGTK 2.50.4, Xvfb):

- 문서를 다시 싣지 않고 계산된 바탕이 바뀌고 `scrollY`가 그대로다.
- 시트를 먼저 넣고 실은 문서는 첫 계산값부터 focus 값이다.
- JS를 끈 문서에서 `evaluate_javascript`는 `Cannot execute JavaScript in this document`로 실패한다. 스크립트로 표지를 쓰는 방식은 markdown의 `sandbox_scripts = true`에서 동작하지 않는다. 스타일시트 방식은 JS 설정과 관계없다.

### Windows 구현

WebView2에는 사용자 스타일시트가 없어 스크립트로 둔다(`windows/bed_focus.rs`). 규칙을 문서의 adopted stylesheet 하나에 넣는 고정 스크립트(`bed_focus::bed_state_script`)를 지금 문서에는 `ExecuteScript`로, 그 뒤 싣는 문서에는 `AddScriptToExecuteOnDocumentCreated`로 실행한다. 값이 바뀔 때마다 새 문서 생성 스크립트를 등록하고, 가장 최근 요청의 등록이 끝나면 그 전 등록을 지운다. 등록 완료 순서가 뒤바뀌어도 마지막 요청의 값만 남는다.

문서 생성 스크립트 등록은 비동기로 끝난다. 그래서 마지막 요청의 등록이 끝나거나 실패할 때까지 호스트가 보내는 탐색(`load_url`·`load_html`·`reload`·`go_back`·`go_forward`)을 백엔드가 붙잡았다가 그때 받은 순서대로 보낸다(`bed_focus::BedFocusDelivery`). 새 WebView의 첫 문서도 `apply_initial`의 등록이 끝난 뒤에 실리므로 첫 렌더부터 그때의 값이다. 앞선 요청의 등록 완료는 탐색을 풀지 않는다. 페이지 안에서 시작한 탐색(링크 클릭, 페이지 스크립트)은 붙잡지 않는다. 붙잡고 보내는 시점은 debug 로그에 남는다.

백엔드는 등록과 지금 문서 적용을 따로 센다. 등록은 값이 바뀔 때와 등록이 실패해 다시 할 때 새 세대로 하고, 그때만 탐색을 붙잡는다. `ExecuteScript`나 등록이 즉시 실패하거나 완료 콜백이 실패를 알리면, 마지막 등록 세대 또는 마지막 적용일 때만 실패로 표시한다. 상위층이 같은 값을 다시 보내면 실패한 쪽만 다시 한다. 적용만 실패했으면 등록 세대를 올리지 않고 장벽도 다시 세우지 않는다. 그래서 진행 중인 등록의 완료가 붙잡은 탐색을 푼다. 등록이 실패했으면 그 사이 풀린 탐색의 문서에도 값이 없으므로, 새 세대로 다시 등록해 탐색을 붙잡고 지금 문서에도 다시 적용한다. 재시도 횟수는 상위층이 정한다(위 "호스트 쪽 순서"). 실패 경고는 view마다 첫 번째만 warn이고 그 뒤는 debug다.

실패한 등록도 붙잡은 탐색을 푼다. 탐색을 계속 막아 두지 않기 위해서다. 그 문서는 앞서 끝난 등록의 값으로 시작한다. 끝난 등록이 하나도 없으면 호스트 규칙 없이 시작하므로 페이지 자신의 값이다. 번들 markdown은 Windows에서 표지를 스스로 선언하므로(아래) focus 값으로, 선언하지 않는 페이지는 unfocus 값으로 시작한다. 다시 보낸 적용이 지금 문서에 실행되면 바뀐다. 다시 보낸 것도 실패하면 목표 값이 바뀌거나 다음 탐색이 성공으로 끝날 때까지 그 값이다.

render process가 끝나기 전에 시작한 등록은 그 뒤 복구 재로드가 붙잡혀 있는 동안 완료가 오지 않았다. process가 끝난 뒤 시작한 등록은 실패로 끝났다(아래 측정). 그래서 process가 끝나면 장벽을 내려 붙잡았던 탐색을 보내고, 새 문서가 성공으로 실릴 때까지 탐색을 붙잡지 않는다. 복구 탐색이 영영 나가지 않는 일을 막기 위해서다. 그렇게 실린 문서에 값이 실행됐는지 알 수 없으므로 적용을 실패로 두어 상위층이 다시 보내게 한다. 그때 마지막 세대 등록이 끝나지 않았으면 등록도 실패로 두어, 상위층이 새 세대로 다시 등록하게 한다. 그 완료가 끝내 오지 않아도 다음 문서가 앞 값으로 시작하지 않는다. 늦게 온 앞 세대의 완료는 그 스크립트를 지우기만 한다.

등록 완료가 오지 않는 채 process도 끝나지 않으면 장벽은 view를 닫을 때까지 남고, 그동안 호스트 탐색이 나가지 않는다. 시간 제한은 두지 않는다. 시간 제한은 정상적으로 느린 등록의 첫 렌더 보장을 깨기 때문이다. 이 경우는 측정하지 않았다.

view가 사라지면(`PlatformWebView`의 drop) 붙잡은 탐색을 버리고, 그 뒤 늦게 온 등록·적용 완료는 아무것도 하지 않는다.

규칙은 focus면 표지를 빈 값으로, 아니면 `initial`로 둔다. 사용자 정의 속성의 `initial`은 `var()`를 무효로 만들어 페이지의 unfocus 값이 쓰인다. 번들 markdown 페이지는 Linux가 아닌 OS에서 표지를 스스로 선언하므로(`tasty-official-plugins/crates/tasty-plugin-markdown/src/render/bed_focus.rs`의 `HOST_SENDS_MARKER`), 규칙의 구체성을 `:root`보다 높여(`:root:root`) 그 선언을 덮는다. 페이지가 선언하지 않아도 같은 값이 된다.

측정(Windows 11, WebView2, 격리 debug 인스턴스, 계산값은 개발자 도구 포트의 `Runtime.evaluate`로 읽음):

- 포커스를 옮기면 문서를 다시 싣지 않고 바탕·표 본문 칸·zebra가 Mocha·Latte의 두 상태 값으로 바뀐다. 주소칸 입력값·찾기어·스크롤 위치·선택이 그대로다.
- 포커스 이동 명령이 돌아온 직후 첫 조회에서 이미 바뀌어 있었다. 명령 왕복이 약 200ms라 그보다 짧은 지연은 재지 않았다.
- 파일 변경으로 문서를 다시 실으면 첫 `requestAnimationFrame`의 계산값이 그때의 상태 값이다(focus·unfocus 모두). 상태를 다섯 번 빠르게 바꾼 뒤 다시 실어도 마지막 값이다.
- 숨긴 WebView(다른 workspace로 전환, `visibilityState` hidden)도 값을 받고, 다시 보이면 그 값이다.
- `sandbox_scripts = true`로 페이지 스크립트를 끈 문서에서도 두 스크립트가 실행돼 같은 값으로 바뀐다. 페이지에 넣은 `<script>`는 실행되지 않음을 함께 확인했다.
- hard 점유 중인 포커스 markdown은 unfocus 값이고 점유가 풀리면 focus 값으로 돌아온다.
- html surface는 포커스를 옮겨도 adopted stylesheet와 스크립트 흔적이 없다.
- split으로 새로 만든 비포커스 markdown은 첫 문서의 첫 `requestAnimationFrame` 계산값이 unfocus 값이다. 개발자 도구 포트에서 새 페이지를 시작 대기 상태로 붙잡아 측정 스크립트를 넣은 뒤 재었다. 로그에서는 첫 `NavigateToString`이 붙잡힌 뒤 등록이 끝나고(30~160ms) 문서가 실리기 시작했다.
- 새 surface 다섯 개(복원 포함)를 만드는 동안 바탕 포커스 경고가 없었다. 첫 문서 전 `about:blank`에 보낸 `ExecuteScript`도 실패하지 않았다.
- WebView2 브라우저 프로세스를 끝내 남은 markdown의 호출이 모두 실패하게 한 뒤 포커스를 옮기면, 등록·적용이 한 번 실패하고 한 번 다시 보낸 뒤 멈춘다. 그 view의 바탕 포커스 경고는 첫 번째 하나이고 나머지는 debug다. 포커스를 되돌려 목표 값이 바뀌면 다시 한 번 보내고 한 번 다시 보낸 뒤 멈춘다(모두 debug).
- render process를 끝내고 곧바로 그 markdown으로 포커스를 옮기면, 복구 재로드가 붙잡히지 않고 나간다. 그 사이의 등록은 실패하고, 재로드 뒤 다시 보내 포커스 view만 focus 값이 된다(다섯 번 반복).
- 미측정: 사람 손의 클릭으로 옮긴 포커스, mirror markdown, 새 surface를 포커스와 함께 만드는 경로(split과 새 탭은 포커스를 옮기지 않는다), 적용만 실패하고 등록은 성공하는 경우, 등록을 기다리는 동안 view가 사라지는 경우, 일시 실패로 재시도를 다 쓴 뒤 탐색 완료로 다시 보내는 경우, render process 종료 전 등록이 끝내 완료되지 않아 복구 문서 뒤 다시 등록하는 경우(넷 다 단위 시험으로만 확인), render process 종료 전에 시작한 등록의 완료가 복구 문서가 실린 뒤에 오는지.

### macOS 구현

WKWebView에는 공개 사용자 스타일시트 API가 없어 스크립트로 `:root` 인라인 스타일에 계약 속성을 쓴다(`macos/bed_focus.rs`). 바탕 포커스 상태면 빈 값, 아니면 `initial`이다. 인라인 선언은 페이지 스타일시트의 `:root` 선언보다 앞서므로, 이 OS에서 페이지가 표지를 스스로 선언해도(아래) 호스트 값이 이긴다. 앞 상태의 값을 먼저 지운 뒤 새 값을 둔다.

- 지금 문서에는 `evaluateJavaScript`로 쓴다. 그 뒤 싣는 문서(파일 변경 재로드, 테마 변경)에는 같은 스크립트를 main frame 문서 시작 사용자 스크립트로 두어 첫 렌더 전에 쓴다. 값이 바뀔 때마다 그 사용자 스크립트를 바꾼다. 컨트롤러에는 스크립트 하나를 빼는 공개 API가 없어 모두 뺀 뒤 다른 스크립트(WebRTC 완화)를 다시 넣는다.
- 두 스크립트 모두 페이지와 분리된 client content world에서 실행한다. markdown `sandbox_scripts = true`는 전역 `setJavaScriptEnabled:`를 끄는데, 이때 page world의 `evaluateJavaScript`는 `A JavaScript exception occurred`로 실패했다. 문서 시작 사용자 스크립트는 page world에서도 실행됐다.
- html은 Linux와 같이 받지 않으며 스크립트를 넣지 않는다.
- 지금 문서 적용은 값이 바뀌거나 실패해 다시 할 때마다 번호를 올린다(`bed_focus::BedFocusApply`). 마지막 적용의 완료가 실패를 알리면 실패로 표시해 상위층에 알린다. 상위층이 같은 값을 다시 보내면 적용만 다시 하고 문서 시작 스크립트는 바꾸지 않는다. 앞선 적용의 늦은 실패는 무시한다. 실패 경고는 view마다 첫 번째만 warn이고 그 뒤는 debug다.
- 문서 시작 스크립트는 같은 호출 안에서 바뀌고 실패를 알리지 않는다. 그래서 Windows의 등록 세대와 탐색 장벽(`BedFocusDelivery`)이 없다.

측정(macOS, 격리 debug 인스턴스, debug `webview.snapshot`의 WebView 그림·문서 계산값과 `ui.screenshot`의 호스트 그림):

- Mocha 포커스 문서 `#000000`·표 `#1e1e2e`/`#181825`, 비포커스 `#1e1e2e`·`#181825`/`#1e1e2e`. Latte 포커스 `#ffffff`, 비포커스 `#dce0e8`. 전환 동안 문서를 다시 싣지 않았다(load 시작 수 불변). 측정 해상도(약 0.06초) 안에서 전환 뒤 첫 장부터 새 값이었다.
- 파일 변경 재로드 직후 연속 캡처(포커스 30장·비포커스 40장)에서 반대 상태 값은 0장이었다. 숨긴 WebView도 갱신돼 다시 보인 첫 장부터 지금 상태 값이었다. hard 점유 중에는 unfocus 값이었다.
- `sandbox_scripts = true`에서도 재로드 없는 전환과 재로드 뒤 값이 모두 맞았다.
- html 시험 페이지(`--tasty-bed-focused`로 바탕을 고르는 페이지)는 포커스와 관계없이 표지를 받지 않았고 `:root`에 style 속성이 생기지 않았다.
- split으로 새로 만든 비포커스 markdown은 다섯 번 모두 잡힌 첫 문서 장부터 unfocus 값이었다(포커스 값 0장). 문서가 0.03~0.07초 만에 다 실려 `readyState`가 `complete`인 장만 잡혔다. 이 채널은 문서 안의 첫 `requestAnimationFrame`을 직접 재지 못한다.
- 포커스를 다섯 번 왕복하면 이동 뒤 첫 장부터 새 값이었고 문서를 다시 싣지 않았다. `sandbox_scripts = true`에서도 재로드 없는 왕복 두 번이 양쪽으로 바뀌었다. 포커스·비포커스 상태의 파일 재로드에서 반대 상태 값은 0장이었다. `bed focus script failed`는 0줄이었다.
- 지금 문서 적용이 실패하는 경로는 실제 실행에서 일으키지 못해 단위 시험으로만 확인했다.
- 스크롤을 내린 상태의 위치 유지, 주소칸 입력·찾기어·선택 유지, 포커스와 함께 새로 연 문서의 첫 프레임은 측정하지 않았다. debug 휠 주입이 native WebView에 닿지 않고, 키 입력 자동화를 쓰지 않았으며, split·새 탭이 포커스를 옮기지 않는다. 문서를 다시 싣지 않는 것은 load 시작 수로 확인했다.

번들 markdown 페이지는 Linux가 아닌 OS에서 페이지 CSS에 표지를 스스로 선언한다(`tasty-official-plugins/crates/tasty-plugin-markdown/src/render/bed_focus.rs`의 `HOST_SENDS_MARKER`). 위 인라인 선언이 그 선언보다 앞선다.

## egui 오버레이와 native WebView

### 모드와 현재 상태

대상 팝업이 보이는 동안 native WebView를 다루는 방식은 세 모드 중 하나다. 모드는 사용자 설정이 아니라 환경이 정한다.

| 모드 | 조건 | 보이는 것 |
|---|---|---|
| 투명 | backend가 투명 합성을 보고함 | 페이지 위에 팝업 셸·scrim·그림자·둥근 모서리가 지금 디자인 그대로 합성된다 |
| 불투명 | backend가 팝업 영역을 불투명하게 대신 보일 수단만 보고함 | 팝업 상자와 드롭다운 상자의 사각형 안만 호스트 그림이다. 그 밖의 페이지는 바뀌지 않는다 |
| 숨김 | backend가 지원하지 않음, 적용 실패, 전체화면 무대·튜토리얼 | 모든 native WebView를 숨기고 그 자리에 html surface의 boundary 타일이 보인다([html surface](../../surfaces/html/index.md)) |

공통 판정·영역 계산·표현·GPU 분리·창 단위 오버레이 host 연결은 구현돼 있다. OS별 현재 상태는 다음과 같다.

| OS | 보고하는 모드 | 수단 |
|---|---|---|
| Linux(X11) | XFixes 2.0과 SHAPE 확장이 있으면 투명을 보고하고, 창 단위 host 상한으로 낮춘다. 합성 관리자가 있으면 투명, 없거나 창 관리자가 오버레이 창 위치를 바꾸면 불투명이다. XFixes·SHAPE가 없으면 숨김 | 투명은 창 단위 host(주 창의 transient인 ARGB 관리 창)가 페이지 위에 그린다(아래 "Linux 투명 구현"). 불투명은 WebView X 창 shape에 구멍을 내 주 표면을 보인다(아래 "Linux 불투명 구현") |
| macOS | 불투명 | WKWebView layer mask와 입력 제외(아래 "macOS 측정 사실과 범위") |
| Windows | 투명 | 소유 창에 픽셀 알파 합성. 실패 시 HWND region으로 불투명 표시 |

macOS는 주 표면의 불투명 경로를 쓰고 debug의 강제 투명 모드에서만 창 단위 host를 쓴다. Linux와 Windows는 투명 합성이 가능한 경우 창 단위 host를 쓴다.

숨김이 필요한 이유는 z-order다. WebView는 OS 자식 창(Linux X 창, Windows child HWND, macOS subview)이라 wgpu 주 표면보다 항상 위에 있고, egui는 주 표면 하나에만 그린다. 숨기지 않으려면 WebView에서 팝업 영역을 잘라 내거나(clip) 팝업을 별도 OS 층에 다시 그려야 한다.

포커스를 받지 않는 팝업(복원 안내·단축키 도움말, 덮지 않고 바깥 클릭으로 닫히지 않는 plugin 팝업)의 사각형(`quiet_popup_rects`)에는 잘라 내는 경로가 이미 있다. `set_native_holes`가 받은 영역을 WebView의 그림과 포인터에서 함께 뺀다. 테두리를 상자 바깥에 그리는 plugin 셸과 복원 안내는 불투명 영역과 같은 계산(`outlined_box`)으로 소속 범위 안의 1px 테두리까지 빼고, 테두리를 안쪽에 그리는 팝업(단축키 도움말, 접힌 팝업)은 상자만 뺀다. 접힌 plugin 팝업의 프레임이 소속 범위보다 크면 그려지는 부분, 곧 범위로 자른 프레임만 뺀다. 테두리 자리의 누름은 페이지로 가지 않으며, host의 입력 판정은 테두리를 넣지 않은 상자로 한다. Linux는 XFixes `ShapeBounding`·`ShapeInput`, Windows는 child HWND 창 region, macOS는 `KeyWebView` layer mask와 `hitTest:` 제외다. Linux 불투명 모드는 같은 X 창 shape에, Windows 불투명 모드는 같은 child HWND 창 region에, macOS 불투명 모드는 같은 layer mask에 팝업 상자를 합쳐 뺀다(아래 플랫폼별 구현). Linux와 Windows는 격리 debug 인스턴스에서 안내 clip 단독의 동작을 확인했다. macOS는 같은 mask 계산을 입력 없는 소유 probe로 확인했으며, Tasty 안내 clip 단독의 실제 GUI 동작은 측정하지 않았다. 단축키 도움말 구멍은 Linux 격리 debug 인스턴스에서 WebView가 숨지 않고 키보드 포커스를 유지하는 것을 확인했고, macOS·Windows 동작은 측정하지 않았다.

### 모드 결정

`has_egui_overlay_open`의 의미와 소비자는 바꾸지 않는다. 그 값이 참이면 WebView 동기화(`settle_overlay`)가 별도로 모드를 정한다.

- 활성 WebView마다 `overlay_support()`를 묻고 가장 낮은 값을 쓴다. 하나라도 지원하지 않으면 숨김이다.
- 전체화면 무대나 튜토리얼이 보이면 숨김이다. 창 전체를 덮는 층이라 페이지를 보일 이유가 없다.
- 숨김이 아니면 활성 WebView마다 `apply_overlay`를 부른다. 하나라도 실패하면 그 프레임부터 숨김이고 `tracing::warn!`을 남긴다. 실패는 대상 팝업이 모두 닫힐 때까지 유지한다. 그동안 다시 시도하지 않고 경고도 한 번만 남긴다. 오버레이 창의 surface를 잃고 다시 설정해도 얻지 못한 경우도 같은 실패로 다룬다.
- 숨김으로 돌아가거나 팝업이 닫히면 적용했던 WebView에 `clear_overlay`를 부른다. 한 프레임에서 앞의 WebView 적용이 성공하고 뒤의 WebView가 실패하면, 첫 적용이어도 그 프레임에 모든 WebView에 `clear_overlay`를 불러 앞의 입력 차단·그림 영역을 되돌린다.
- 고른 모드의 그림 위치가 오버레이 창이면 창 단위 host가 낼 수 있는 상한(아래 "창 단위 오버레이 host")보다 높지 않게 한 단계씩 낮춘다(투명 → 불투명 → 숨김). 낮출 때마다 그 모드의 그림 위치를 다시 묻고, 주 표면이면 host와 관계없이 그 모드를 쓴다. host를 아직 만들지 않았으면 상한을 모르는 것이라 낮추지 않는다. 만들지 못했거나 이 OS가 만들지 않으면 상한은 숨김이다.
- 매 프레임 다시 정하므로 환경이 바뀌면(예: Linux 컴포지팅 매니저 종료) backend가 낮춘 보고를 다음 프레임부터 따른다.
- 표시 판정은 `reveal_wanted(mode, overlay_open, active, under_toast)`다. 숨김이 아니면 대상 팝업이 떠 있어도 활성 WebView를 보인다. 비활성 탭과 토스트·passive 팝업 규칙은 모드와 관계없이 그대로다.
- 모드와 함께 그 모드의 그림 위치(`OverlayPaintSource`)를 정한다. 활성 WebView가 모두 `overlay_paint_source(mode)`로 주 표면을 보고하면 주 표면이고, 하나라도 오버레이 창이면 오버레이 창이다. 주 표면은 backend가 페이지의 대상 영역에 구멍을 내 주 pass가 그린 팝업을 보이는 방식이다. 오버레이 창은 주 pass 뒤 별도 창에 그리는 방식이다. 같은 모드도 backend에 따라 위치가 다를 수 있다.
- 대상 팝업이 떠 있고 숨김이 아니면, 같은 프레임에 같은 모드·그림 위치·페이지 사각형으로 만든 그림이 지금과 같은 크기의 주 표면 프레임과 함께 present된 뒤에만 페이지를 드러낸다(`overlay_reveal_ready`). 주 표면 위치는 주 pass present가, 오버레이 창 위치는 오버레이 창 present가 그 증거다. job을 만든 뒤 표면 크기가 바뀐 present나 다른 그림 위치의 기록은 쓰지 않는다. 그림은 직전 동기화가 정한 모드·그림 위치·페이지(`OverlayFrame::planned_pages`)로 만들기 때문에, 팝업이 처음 뜬 프레임이나 페이지 사각형이 바뀐 프레임에는 그림이 없다. 그 프레임에는 페이지를 숨긴 채 다음 프레임에 넘기고 다시 그리기를 요청한다. 그래서 팝업 그림보다 페이지가 먼저 보이는 프레임은 없다. 대신 그림 위치가 주 표면이거나 이미 보이는 오버레이 창이면 한 프레임 동안 숨김 모습이 보인다. 별도 오버레이 창을 처음 만드는 경우는 숨김이 더 이어진다(위 "탐색 상태와 실행 소유"의 드러냄 순서, 아래 "창 단위 오버레이 host"). 그림 위치가 오버레이 창인데 창이 없으면 그림이 올라가지 않으므로 팝업이 떠 있는 동안 페이지는 숨김 그대로다.

### 대상 층

대상 종류는 `TargetKind` 하나에 정의한다. 대상은 egui 프레임이 그리면서 `OverlayFrame::targets`에 기록한다.

| 종류 | 기록 위치 | 상자 |
|---|---|---|
| `HostPopup` | `PopupManager::draw` | 보이는 non-passive host 팝업. 텍스트 입력 다이얼로그(이름 바꾸기)도 host 팝업이다. 포커스를 받지 않는다고 선언한 팝업(`keyboard: None`)은 제외한다([passive 팝업](popup.md#passive-팝업)) |
| `PluginPopup` | `draw_prepared_plugin_popups` | plugin 팝업 셸. `keyboard: none`이면서 범위를 덮지 않고 바깥 클릭으로 닫히지 않는 팝업은 구멍으로 보이므로 제외한다(`PopupManager::plugin_cuts_webview_hole`). 오버레이는 같은 레이어의 직전·현재 영역을 합치고, 호스트 팝업의 히트 테스트는 이번 프레임 배치를 사용한다 |
| `Dropdown` | 프레임 끝 `webview_overlay::end_frame` | 열린 egui 팝업 레이어(`popup_below_widget`·`ComboBox` 등)다. 팝오버 래퍼(`with_popover_frame`)가 연 드롭다운은 부모 레이어와 가장자리를 함께 기록한다. 메뉴가 펼친 하위 상자는 egui 팝업이 아니므로 본문이 남긴 기록(`overlay_edge::frame_menu_boxes`)으로 더한다 |

| 층 | 모드 적용 |
|---|---|
| 위 세 종류와 plugin mesh 팝업 콘텐츠 | 적용 |
| 전체화면 무대, 튜토리얼 | 적용하지 않고 숨김 |
| 토스트 카드, passive 팝업 | 범위 밖이다. 겹친 WebView만 숨기는 규칙을 그대로 쓴다. 이 둘은 포커스를 받지 않는 층이라 페이지 입력을 가로채지 않는다. 포커스를 받지 않는다고 선언한 팝업(`keyboard: None`)은 제외한다. 이 팝업은 WebView를 숨기지 않고 그 사각형을 WebView에서 구멍으로 뺀다([passive 팝업](popup.md#passive-팝업)). plugin 팝업은 범위를 덮지 않고 바깥 클릭으로 닫히지 않을 때만 이렇게 다루고, 나머지는 오버레이 대상이다 |

### 불투명 모드 표현

디자인 결정은 2026-10-21에 받았다. 사용자 설정·표시기·새 문자열은 없다. 갤러리 Overlays의 "Over a web page — opaque mode" 예제가 같은 판정 함수로 그린다.

- 모서리는 각지게 한다(`webview-opaque-radius` → radius-none → 0). 그림자는 없다(`webview-opaque-shadow` → shadow-none). 기존 1px 테두리는 유지한다.
- 판정은 상자 단위다. 상자 사각형이 보이는 불투명 모드 페이지와 면적을 공유하면 상자 전체에 적용한다. 변이 맞닿기만 하면 겹침이 아니다. 사이드바와 페이지에 걸친 메뉴도 상자 전체가 각진다.
- 드롭다운은 자기 사각형이 페이지와 겹치거나 부모 셸이 불투명이면 불투명이다. host 팝업은 콘텐츠를 그리는 동안 `with_opaque_parent`로 자기 판정을 알린다.
- scrim은 범위(surface 또는 창) 안에 불투명 모드 페이지가 하나라도 보이면 그리지 않는다. 페이지 밖만 어두워지는 얼룩을 피하기 위해서다. 페이지가 없거나 투명 모드면 지금처럼 그린다.
- 판정 기준인 페이지 영역은 직전 동기화가 불투명 모드로 드러내려는 WebView 사각형(`OverlayFrame::pages`)이다. 팝업이 처음 뜬 프레임에는 비어 있어 원래 모양으로 그리지만, 위 표시 판정 때문에 그 프레임에는 페이지가 보이지 않는다. 다음 프레임부터 각진 모양으로 그린 그림이 올라간 뒤 페이지가 보인다.
- 불투명 영역은 상자와 그 바깥(`StrokeKind::Outside`)에 그리는 1px 테두리다(`OverlayTarget::opaque_rect`, `outlined_box`). 소속 범위 밖 테두리는 넣지 않는다. 입력 판정과 각진 모서리 판정은 테두리를 넣지 않은 상자(`rect`)로 한다. egui 드롭다운은 테두리를 상자 안쪽에 그리므로 상자 그대로다.
- 불투명 영역은 egui가 실제로 칠하는 픽셀과 같아야 한다. 넓으면 페이지와 테두리 사이에 host 배경 한 줄이 보이고, 좁으면 페이지가 테두리를 덮는다. egui 테셀레이터는 테두리 종류와 관계없이 상자 네 변을 반올림해 픽셀에 맞추고(`round_rects_to_pixels`), egui-wgpu는 clip을 같은 반올림으로 scissor로 바꾼다. 그래서 상자와 소속 범위를 같은 배율(`pixels_per_point`)로 반올림한 뒤 테두리를 더한다(`painted_box`). 이 배율은 창 배율과 같다(egui zoom은 1로 고정, UI 확대는 Theme 크기에만 들어간다).
- 배율이 정수가 아니면 1px 테두리의 바깥 끝이 픽셀 중간에 온다. 그 행은 계조로 칠해지고 아래 바깥 넓힘이 구멍에 넣는다. 그래서 그 행에는 테두리 계조가 주 표면 배경 위에 섞여 보이고 페이지는 보이지 않는다(피할 수 없는 한계).

### 영역과 backend 계약

`WebViewOverlayBackend`(`src/host_api/webview/overlay.rs`)의 네 메서드다. 기본 구현은 지원 안 함이다.

| 메서드 | 계약 |
|---|---|
| `overlay_support() -> OverlayMode` | 지금 낼 수 있는 가장 좋은 모드. 매 프레임 묻는다. 실제로 측정해 확인한 모드만 보고한다 |
| `overlay_paint_source(mode) -> OverlayPaintSource` | 지원하는 모드의 그림 위치. 페이지에 구멍을 내 주 표면을 보이면 `MainSurface`, 별도 오버레이 창에 그리면 `OverlaySurface`다. 기본값은 `OverlaySurface`다 |
| `apply_overlay(&OverlayRequest) -> Result<(), OverlayApplyError>` | 대상 팝업이 보이는 프레임마다 부른다. 실패하면 `Unsupported` 또는 `Failed(이유)`를 돌려준다 |
| `clear_overlay()` | 오버레이를 끄고 페이지의 입력과 그림을 원래대로 돌린다. `set_native_holes`의 분할선·안내 카드 구멍은 이 호출과 별개로 유지한다 |

`OverlayRequest`:

- `mode`: 불투명 또는 투명이다. 숨김은 요청하지 않는다.
- `regions`: 호스트가 칠할 영역이다. WebView 창(`set_bounds`와 같이 반올림한 정수 사각형) 기준 물리 픽셀이고, 바깥쪽 정수 픽셀로 넓힌 뒤 창 밖은 자른다. 불투명 영역은 픽셀 경계에 맞춘 값이라, 물리로 되돌릴 때 생기는 f32 곱셈 오차(1/256 px 이하)만 정수로 붙인 뒤 넓힌다. 불투명 모드는 팝업·드롭다운 상자와 그 바깥 1px 테두리만 넣는다. 투명 모드는 그림자까지 넓힌 상자와 scrim 범위를 넣는다. 매 프레임 현재 배율로 다시 계산한다.
- `host_takes_pointer`: 참이면 WebView 영역 전체의 클릭·휠을 호스트가 받아야 한다. 대상 팝업이 보이는 동안 늘 참이다.
- `scale_factor`: 그 프레임의 배율이다.

입력·키보드·포커스·캡처 계약:

- **포인터**: 대상 층이 보이는 동안 WebView 영역 전체의 클릭·휠은 호스트로 온다(`host_takes_pointer`). 입력 의미는 숨긴 상태와 같다. 페이지 클릭은 egui의 바깥 클릭으로 도착하고, 그 처리는 팝업 정의를 그대로 따른다. `close_on_outside_click`(plugin은 `dismiss_on_outside_click`)이 참이면 닫고, 거짓이면 닫지 않고 언포커스만 한다. `sticky_focus` 는 포커스 판정이 읽지 않는다([팝업 §포커스](popup.md#포커스), [§sticky_focus](popup.md#sticky_focus)). 어느 경우에도 그 클릭은 페이지로 가지 않는다. 대상 층이 사라지면 다음 프레임부터 포인터가 페이지로 간다.
- **키보드·IME**: 페이지가 OS 키 포커스를 지키는지는 위 "포커스" 절의 회수 판정(`release_webview_key_focus`)이 정하고, 대상 층이 닫혀 키 쥘 곳 페이지가 다시 보이면 포커스 넘김이 그 조건대로 OS 키 포커스를 준다(위 "포커스 넘김"). Linux에서 포인터가 페이지 위에 있으면 X 서버가 키를 WebView로 보내므로, 포인터를 호스트로 돌리는 처리가 이 라우팅도 막아야 한다. WebView가 넘긴 host 조합은 전달 키 게이트(`webview_keys::forwarded_key_target`, [키 경로](../../architecture/input-layer.md#plugin-명령과-webview-전달-키))가, 편집 키는 bridge 판정(`WebViewKeyBridge::input_blocked`)이 정한다. 닫을 때 회수한 자리에 native 자식 포커스를 되돌리지 않는다.
- **포커스**: 새 OS 층(오버레이 창 등)은 OS 포커스나 창 활성화를 가져가지 않는다. 창이 비활성일 때 first responder·포커스를 바꾸지 않는 판정(`host_window_has_os_focus`)을 그대로 따른다. 포커스 넘김은 이 판정 대신 native 창 소유 표본을 쓴다(위 "포커스 넘김").
- **그리기**: 팝업은 주 표면에도 계속 그린다. 오버레이 창은 페이지 위 영역만 칠하므로 한 픽셀은 scrim과 정확히 한 번 합성된다(아래 GPU 분리).
- **캡처**: `ui.screenshot`은 주 표면을 읽으므로 팝업은 지금처럼 캡처에 남고 WebView 픽셀은 지금처럼 없다. 페이지와 팝업이 함께 보이는지는 OS 화면 캡처로 확인한다. 원격 attach mesh 중계는 host 팝업 픽셀을 보내지 않아 영향이 없다.

### GPU 분리 — 오버레이 paint job

직전 동기화의 모드가 숨김이 아니면 프레임 끝(`end_pass` 전)에 그 모드·그림 위치·`planned_pages`로 paint job을 만든다(`prepare_paint_job`). 아직 페이지를 드러내기 전이다. 그림 위치가 오버레이 창이면 그 창이 있을 때만 만들고, 대상 레이어의 shape를 복제해 담는다([GPU 렌더링 §WebView 오버레이 pass](../../dev-guide/gpu-rendering.md#webview-오버레이-pass)). 그림 위치가 주 표면이면 창 없이 shape 없는 job을 만들고, 렌더가 주 pass present 뒤에 그 기준을 기록한다. 주 표면에는 어느 경우에도 원래대로 모두 그린다.

- 오버레이는 메인 창과 같은 인스턴스 순서로 팝업을 그린다. 플러그인 본문은 해당 셸 위치에서 페이지 영역으로 잘라 합성하고, 드롭다운도 메인 창에서 정한 레이어 순서를 따른다.
- 각 shape와 plugin mesh primitive의 clip을 드러낼 페이지 사각형과 교차한다. 좌표는 옮기지 않는다. 페이지 밖의 scrim·그림자·mesh 콘텐츠는 주 표면에만 있어 두 번 합성되지 않는다.
- 오버레이 창은 주 창 클라이언트 영역과 원점·물리 크기가 같아야 한다. 크기가 다르면 그 프레임을 그리지 않고 오버레이 실패로 다룬다.
- shape가 없어도 오버레이 창을 투명으로 지운 프레임을 올린다. 이것도 그 모드·페이지로 준비된 그림이며, 지난 프레임 팝업이 오버레이 창에 남지 않는다.
- egui 텍스처 해제는 주 pass와 오버레이 pass가 모두 끝난 뒤에 한다.
- 오버레이 창은 아래 창 단위 host가 붙인다. 창이 없거나 host를 숨겨 두었으면 복제한 그림을 그리지 않고 기록도 남기지 않는다. 숨긴 채 준비 중인 host에 그린 그림은 화면에 없으므로 페이지를 드러내는 기록이 아니라 host를 보일 기록(`OverlayFrame::prepared`)으로 남긴다. 구멍 방식으로 주 표면을 보고하는 backend는 오버레이 창이 필요 없다.

### 창 단위 오버레이 host

페이지 단위 계약(`WebViewOverlayBackend`)과 나눈다. 오버레이 창은 주 창 클라이언트 영역과 같아야 하고 WebView는 창마다 여럿이라, 창 하나에 host 하나를 둔다. 둘은 `OverlayFrame`의 모드·그림 위치로만 만난다.

- 계약(`src/host_api/webview/overlay_host.rs`의 `OverlayNativeHost`): `surface_target`(wgpu surface 대상, Linux·macOS), Windows의 `present_bitmap`(픽셀 전달), `composite`(합성 계약), `follow`(보유한 부모 창의 현재 위치·크기에 맞춤, 같으면 OS 호출 없음), `set_shown`, `raise`(그 창의 WebView native 창 위로). 포커스·창 활성화·포인터를 받지 않고 이벤트 루프 스레드에서만 쓴다. 숨김 중에는 그림이 보이지 않아야 하고, 숨긴 동안에도 surface에 present할 수 있어야 한다. 보인 직후에는 지난 구간 그림이 없어야 하며, 마지막 준비 그림 또는 완전히 투명한 빈 그림을 허용한다. 페이지는 보이는 host에 이번 그림을 present한 뒤에만 드러낸다. 공통 훅은 이번 구간 그림을 숨긴 채 present한 뒤에만 `set_shown(true)`를 부른다(아래 "순서"). 주 창 최소화·작업 공간·다른 앱과의 순서는 host가 주 창에 묶여(managed transient, 소유 창 또는 같은 창 안 자식) OS가 함께 처리한다. 공통 훅은 이를 묻지 않는다.
- 만들기는 `create_overlay_host(&Arc<Window>)`다. OS별 구현은 `overlay_host/{linux,macos,windows}.rs`의 `create`다. Linux는 ARGB 관리 창(아래 "Linux 투명 구현"), macOS는 winit 뷰 안의 형제 NSView(`SwapchainAlpha`)를 만들고 Windows는 주 창 소유의 layered 창을 만든다.
- 수명: host는 부모 창의 `Arc<Window>`를 보유한다. `OverlaySurfaceParts`는 surface를 host보다 먼저 선언해 먼저 drop한다. 그래서 unsafe로 만든 surface가 사는 동안 부모 창(과 그 display 연결)이 살아 있다.
- 붙이기(`GpuState::attach_overlay_surface`): App의 Instance·Adapter와 창의 Device를 그대로 쓴다. Windows는 아래의 비트맵을 쓴다. Linux와 macOS에서 어댑터가 그 surface에 present할 수 없거나 surface 형식 목록에 주 surface 형식이 없으면 붙이지 않는다. 크기는 주 surface와 같고 present mode는 주 surface와 같은 규칙(Mailbox가 있으면 Mailbox, 없으면 Fifo)이다. alpha 설정은 caps에 있는 값 중 PreMultiplied, PostMultiplied, 첫 값 순서로 고른다. 이것은 그리는 규칙이며 합성 판정이 아니다.
- 상한(`overlay_surface_ceiling`)은 host 합성 계약과 alpha 설정으로 정한다.

| `composite()` | alpha 설정 | 상한 |
|---|---|---|
| `ExternalArgb`(외부 합성기가 ARGB 알파 반영, 그 OS·조건에서 측정한 host만) | 무엇이든 | 투명 |
| `SwapchainAlpha` | PreMultiplied·PostMultiplied | 투명 |
| `SwapchainAlpha` | 그 밖 | 불투명 |
| `OpaqueOnly` | 무엇이든 | 불투명 |
| `Unavailable` | - | 숨김 |

- 상태(`OverlayHostSlot`)와 훅: 같은 프레임의 WebView 동기화 바로 뒤에 `settle_overlay_host` 하나가 맞춘다. 필요하다는 것은 동기화한 모드가 숨김이 아니고 그림 위치가 오버레이 창인 것이다.

| 상태 | 조건 | 동작 |
|---|---|---|
| 아무 상태 | 창에 WebView가 없음 | 붙어 있으면 버리고 `Absent`. 그 밖에는 OS를 부르지 않는다 |
| `Absent` | 필요함 | 만들어 붙이고 숨긴 채 따라가며 준비한다. 성공이면 `Attached`, `Unsupported`면 `Unavailable`, 실패면 `FailedThisEpisode`와 경고 1회 |
| `Attached`(보이는 중) | 필요함 | 따라간다. 직전에 보이지 않던 페이지를 드러냈으면 다시 올린다 |
| `Attached`(숨김) | 필요함, 이번 프레임에 숨긴 채 지금 모드·그림 위치의 그림을 present함 | 따라간 뒤 보이고 올린다 |
| `Attached`(숨김) | 필요함, 그 밖 | 숨긴 채 따라가며 준비한다. 다음 오버레이 pass가 이 host에 그린다 |
| `Attached` | 필요 없음 | 숨기고 준비도 멈춘다. 버리지 않는다 |
| `Attached` | surface를 잃음 | `FailedThisEpisode`. 그 실패는 오버레이 pass가 기록했다 |
| `FailedThisEpisode` | 대상 팝업이 닫힘 | `Absent`. 다음 구간에 한 번 다시 시도한다 |
| `Unavailable` | - | 창 수명 동안 다시 시도하지 않는다 |

- 순서: 팝업이 처음 뜬 동기화는 host가 없어 모드를 낮추지 않고 페이지를 숨긴 채 다시 그리기를 요청한다. 같은 프레임 훅이 host를 만들어 숨긴 채 준비한다. 다음 프레임 렌더가 숨긴 host에 지운 뒤 현재 그림을 그려 present하고, 그 훅이 기록의 모드·그림 위치가 지금과 같으면 host를 보이고 올린다. 그다음 프레임 렌더가 보이는 host에 present한 뒤 동기화가 페이지를 드러낸다. 그러므로 숨긴 채 그리기 → 보이기 → 그리기 → 드러내기 순서이고 GPU나 OS를 기다리지 않는다. 숨겨 두었던 host를 다시 쓸 때도 같은 순서다. 숨기기 전 그림이 OS 층에 남아 있어도 보인 직후 지난 그림이 노출되지 않아야 한다. 마지막 준비 그림 또는 완전히 투명한 빈 그림을 허용한다. 모드가 바뀌어 기록이 맞지 않으면 보이지 않고 한 번 더 준비한다. 숨긴 채 그리다 실패하면 보이지 않고 오버레이 pass의 실패 기록으로 숨김에 내려간다. 만들지 못하면 다음 동기화가 상한 숨김으로 모드를 낮추고, 구멍 방식 불투명은 그대로 쓴다.
- 숨긴 채 present한 그림이 보이기 전에 OS 합성에 반영되는지는 앱이 알 수 없다. present 반환은 GPU 제출이고 화면 반영 확인이 아니다. 숨긴 상태의 present 가능 여부와 보이기 직후 첫 화면은 OS host마다 측정해야 하며, 측정하지 않은 OS host는 투명 합성을 보고하지 않는다. 2026-10-22 macOS 실험(NSView + CAMetalLayer, 입력 없음)에서 숨겼다 다시 보인 layer는 다음 present 전에 숨기기 전 그림을 보였고, 숨길 때 layer contents를 비우면 그 뒤 present도 보이지 않았다. 추가 실험에서는 숨긴 상태의 acquire·present 33회가 모두 반환했지만, 빠르게 다시 보인 5회 모두 지난 그림이 관측됐다. GPU 작업 완료 직후 보인 경우도 5회 중 2회 지난 그림이 남았다. 따라서 현재 macOS는 불투명을 유지하며, GPU 작업 완료만으로 새 그림의 화면 반영을 보장하지 않는다.
- 새로 드러낸 페이지 위로 host를 올리는 것은 Linux GTK `show_all`과 macOS 새 WKWebView가 위로 올라오기 때문이다. 올린 프레임에는 한 번 더 그린다.
- 주 창 `Resized`·`ScaleFactorChanged`는 `GpuState::resize`가 오버레이 surface도 같은 크기로 다시 설정하고 host를 따라가게 한다. `Moved`는 붙은 host만 따라가게 한다. 종료 때 WebView를 숨기는 경로가 host도 버린다.
- 비용: WebView가 없는 창은 OS 호출이 없다. 합성 계약은 대상 팝업이 WebView 위에 떠 있고 그림 위치가 오버레이 창일 때만 묻는다.

### debug 재현

debug 빌드의 `debug.webview.overlay`(CLI `tasty debug webview-overlay [--force off|hide|opaque|transparent]`)는 마지막 동기화의 모드·그림 위치·host 상태(`host`)·대상·페이지와 present한 그림의 기준(모드·그림 위치·페이지·표면 크기)을 돌려준다. `--force`는 backend의 지원 보고를 덮어쓴다. 지원하지 않는 backend에 `opaque`를 강제하면 적용이 `Unsupported`로 실패하고 숨김과 경고 경로를 그대로 지난다([debug IPC](../../dev-guide/debug-ipc.md)).

### 기각한 대안

- **스냅샷으로 대체**(WebKitGTK `get_snapshot`, WKWebView `takeSnapshot`, WebView2 `CapturePreviewAsync`): 정지 화면이고 비동기 왕복 동안 첫 프레임이 비어 보인다.
- **겹치는 WebView만 숨기기**(토스트·passive 팝업 방식): 서피스 타입 전환 팝업은 대상 surface 가운데에 떠서 정작 그 WebView가 숨는다.
- **offscreen 엔진 교체**(CEF OSR, WPE): 번들 크기·업데이트 부담과 입력·IME 중계 비용이 크다.

### Linux X11 측정 사실과 범위

2026-10-16 측정이다. 환경은 xrdp 세션(GNOME Shell, 컴포지팅 매니저 있음)과 Xvfb(창 관리자·컴포지팅 매니저 없음), GPU는 NVIDIA Vulkan과 비교용 lavapipe·llvmpipe GL이다. 실험 프로그램은 Tasty와 같은 방식으로 WebView를 만들었고 제품 코드에서 측정한 값이 아니다.

- 부모 창 아래의 ARGB 자식 창은 컴포지팅 매니저 유무와 관계없이 알파가 합성되지 않았다. GPU 없이 X 픽셀을 직접 넣어도 같아 원인은 X 서버 쪽이다. 자식 창 방식으로는 불투명 사각형만 된다.
- 투명 합성은 최상위 override-redirect ARGB 창이고 컴포지팅 매니저(`_NET_WM_CM_S0` 소유자)가 있을 때만 됐다. 이 방식은 빈 입력 shape가 필수다. 2026-10-22 소유 Xvfb와 격리 GNOME Shell(mutter 46, llvmpipe 합성) 실험에서 override-redirect 창은 부모 창 이동을 따라가지 않았고, 부모 창 최소화·다른 작업 공간 전환·다른 앱 활성화 뒤에도 화면에 남았다. 부모 창을 `WM_TRANSIENT_FOR`로 둔 관리 창(utility·dialog 종류, 입력 힌트 거짓, 작업 표시줄·페이저 제외, 장식 없음)은 최소화·작업 공간·다른 앱과의 순서를 부모 창과 함께 따랐고 만들 때 활성 창을 바꾸지 않았다. 이동은 두 방식 모두 앱이 옮겨야 한다. 다른 창 관리자는 측정하지 않았다.
- 오버레이 wgpu 표면은 주 표면과 같은 `Device`로 configure됐다. NVIDIA Vulkan과 GL은 `Opaque`만 보고했는데도 컴포지팅 매니저가 알파를 반영했다. 드라이버 동작에 기대는 결과다.
- GTK `show_all`이 WebView X 창을 맨 위로 올린다. `set_visible(true)`가 `show_all`을 부르므로 WebView를 보일 때마다 오버레이를 다시 올리고 같은 프레임에 다시 그려야 한다. 이 실험의 override-redirect 창에서는 배경 None으로 리사이즈 중 검정 프레임을 피했다. 현재 관리 창은 아래 투명 구현의 알파 0 배경을 쓴다.
- 입력: WebView에 팝업과 같은 사각형 input 구멍을 내면 그 클릭은 winit으로 온다. WebView 전체를 input 구멍으로 하면 본문 클릭·휠·키가 winit으로 와 바깥 클릭 dismiss가 가능하다. 구멍이 없으면 포인터가 본문 위일 때 키가 WebView로 간다. 키는 XTEST로만 넣었고 egui 텍스트 입력 경로는 확인하지 않았다.
- 불투명 방식에서는 본문이 scrim으로 어두워지지 않아 WebView 밖만 어두운 얼룩이 생기고, 상자 밖 그림자와 둥근 모서리 바깥은 표현할 수 없었다. 투명 방식에서 두 표면에 같은 scrim을 그리면 WebView 밖 영역이 두 번 어두워졌다.
- 이동 중 오버레이 가장자리 몇 px의 1프레임 잔상을 관측했다. tearing은 측정하지 않았다.

### Linux 불투명 구현

`src/host_api/webview/linux.rs`의 `WebViewOverlayBackend` 구현과 shape 합성(`src/host_api/webview/linux_shape.rs`)이다.

- `overlay_support`(`linux/overlay_backend.rs`): XFixes 2.0과 서버 SHAPE 확장을 생성 때 확인해 둘 다 있으면 투명, 아니면 숨김이다. 둘 중 하나가 없으면 분할선·안내 카드 구멍도 두지 않는다. 투명을 낼 수 있는지는 창 단위 host 상한이 정하고, 낼 수 없으면 공통 동기화가 불투명으로 낮춘다.
- `overlay_paint_source`: 불투명은 주 표면이라 오버레이 창을 만들지 않는다. 투명은 오버레이 창이다.
- `apply_overlay`: 숨김이면 `Unsupported`다. 요청 영역과 `host_takes_pointer`를 저장하고 shape를 다시 맞춘다. `clear_overlay`는 저장을 지우고 다시 맞춘다.
- shape 합성: X 창의 shape는 하나라서 `set_native_holes`의 입력 구멍·그림 구멍과 오버레이 영역을 한 함수(`linux_shape::compose`)로 합친다. 그림(`ShapeBounding`)에서는 안내 카드와 불투명 모드의 팝업 상자를 뺀다. 투명 모드는 페이지 그림을 그대로 두고 입력만 가져간다. 입력(`ShapeInput`)은 `host_takes_pointer`면 빈 region이고, 아니면 모든 구멍을 뺀다. 마지막 적용값과 같으면 X 요청을 보내지 않는다. 동기화는 `apply_overlay`를 `set_bounds`보다 먼저 부르므로 창 크기가 바뀐 프레임은 뒤의 `set_native_holes`가 새 크기로 다시 맞춘다. 오버레이를 지우면 native 구멍만 남은 shape로 돌아간다.
- 구멍이 닫힌 뒤 그리기: 그림 구멍이 줄거나 사라지면 X 서버가 드러난 자리를 검은 배경으로 칠하고 노출을 보낸다. GDK가 GL로 그리는 환경 중에는 일부만 다시 그린 결과가 화면에 나오지 않는 곳이 있어(Mesa 소프트웨어 GLX에서 측정), `refresh_shape`가 X 연결과 GDK 연결을 차례로 왕복시켜 노출이 GDK에 들어오게 한 뒤 페이지 전체를 다시 그리게 한다. 앞 그림 구멍 중 하나라도 새 그림 구멍 하나에 다 들어가지 않으면 드러난 것으로 본다(`ShapeState::take_revealed`). 그래서 새 구멍 여럿이 앞 구멍을 나눠 덮으면 드러난 자리가 없어도 한 번 더 그릴 수 있다. 입력만 자른 영역이 닫힐 때는 다시 그리지 않는다.
- 키: 입력 shape가 비면 포인터가 페이지 위에 있어도 X 서버가 키를 부모 창으로 보낸다. 그래서 오버레이가 포인터를 가져간 동안 `receives_keyboard_input`은 X 포커스가 WebView 안에 있는지만 본다. 포커스 회수와 넘김(위 "포커스" 절)은 공통 동기화가 그대로 맡는다. 이 backend는 포커스를 옮기지 않는다.
- 표시: GTK `show_all`이 매 프레임 불려도 X 창 shape는 유지됐다(아래 측정).

2026-10-22 격리 debug 인스턴스(Xvfb, 창 관리자 없음)에서 확인한 범위다. 배율은 1, 그리고 `WINIT_X11_SCALE_FACTOR`로 준 2와 1.25다. 첫 불투명 측정의 배율 2는 `GDK_SCALE=2`를 함께 줬다. 아래 픽셀 경계 측정의 배율 2·1.25는 `GDK_SCALE`을 주지 않았다(배율 1.25 실행 로그의 GDK 배율은 1).

- 명령 팔레트·서피스 종류 전환 팝업·Tools 메뉴에서 모드는 불투명, 그림 위치는 주 표면이고 페이지가 보였다. 팝업 상자와 1px 테두리 밖의 페이지 픽셀은 열기 전과 같았다. 상자는 각지고 그림자가 없었다.
- X 창 shape를 직접 읽어 확인했다. 그림 구멍은 요청 영역과 같았고 입력 shape는 비었다. 팝업이 닫히면 native 구멍만 남은 shape(분할선 입력 띠)로 돌아갔다.
- 팝업이 떠 있는 동안 페이지 링크 클릭은 팝업을 닫기만 했고 페이지 탐색이 없었다. 휠과 `End` 키는 페이지를 움직이지 않았다. 포인터를 페이지 위에 둔 채 친 글자는 팔레트 입력란에 들어갔다. 같은 클릭·휠·키는 팝업이 없을 때 페이지에 갔다.
- 창 크기 변경, 좌우로 나눈 두 WebView, 배율 2에서 구멍과 그림이 따라왔다. 다른 X 클라이언트가 포커스를 가진 동안 debug 경로로 팝업을 열고 닫아도 X 포커스는 그대로였다.
- 불투명 영역을 egui 픽셀 경계에 맞춘 코드(위 불투명 영역 규칙, `painted_box`)로 명령 팔레트와 서피스 종류 전환 팝업을 배율 1·2·1.25에서 측정했다. 두 팝업 모두 상자의 y가 0.5 논리 px에 놓인 경우다. 테두리 바깥 1px 링의 네 변 픽셀은 열기 전 페이지와 모두 같았고, 테두리 맨 바깥 행·열에 주 표면 배경색은 없었다. X 창 shape의 구멍은 egui가 그린 테두리 바깥 끝과 같았다. 배율 1에서 상자 위 변이 150.5면 구멍은 테두리가 시작하는 150부터이고 그 위 149행은 페이지다. 배율 1.25의 테두리 바깥 계조 행은 테두리 색이 주 표면 배경 위에 섞인 색이다(위 비정수 배율 한계). egui 드롭다운·plugin 팝업과 배율 1.1·1.2·1.75는 실제 실행하지 않았고 epaint 테셀레이터와 대조하는 단위 시험만 있다.
- 창 관리자가 있는 세션, IME, X 포커스가 WebView 자식 안에 있는 상태(이 Xvfb에서는 페이지를 눌러도 포커스가 부모 창에 남았다)는 이 실행에서 확인하지 않았다.

### Linux 투명 구현

창 단위 host(`src/host_api/webview/overlay_host/linux.rs`)다. 주 창마다 오버레이 창 하나를 둔다.

- 만들기: host가 자기 X 연결을 열어 합성 관리자 선택(`_NET_WM_CM_S<화면>`) 소유자, XFixes, SHAPE, 32bit TrueColor visual을 확인한다. 하나라도 없으면 `Unsupported`라 그 창은 창 수명 동안 불투명(주 표면)을 쓴다. 합성 관리자가 나중에 생겨도 그 창에서는 다시 만들지 않는다.
- 창: root의 자식인 32bit ARGB 관리 창이다. 배경 픽셀은 알파 0이다. 서버가 map·노출 때 투명하게 칠하므로 이전 구간 그림이나 아래 화면 사본을 노출하지 않는다. `WM_TRANSIENT_FOR`는 주 창, 입력 힌트는 거짓, `_NET_WM_USER_TIME`은 0이다. `_NET_WM_STATE`는 작업 표시줄·페이저 제외, 종류는 utility, 장식은 없고 입력 shape는 비었다. 전역 위(ABOVE) 상태는 두지 않는다. 창 관리자가 주 창과 함께 최소화·작업 공간 이동·다른 앱과의 순서를 처리한다.
- 합성(`composite`): 합성 관리자 소유자가 있으면 `ExternalArgb`다. 오버레이 surface의 alpha 설정이 `Opaque`여도 합성 관리자가 알파를 반영한다. 소유자 변화는 만들 때 신청한 XFixes 선택 이벤트로 알고, 사라지면 `Unavailable`과 `tracing::warn!`, 돌아오면 info다. 서버 왕복 요청은 쓰지 않는다.
- 따라가기(`follow`): 주 창 configure 이벤트가 온 뒤에만 주 창 위치를 다시 읽고(서버 왕복 두 번) 오버레이 창을 옮긴다. 숨긴 동안의 준비·크기 변경에서도 맞추므로 숨긴 채 present하는 표면과 X 창의 크기가 같다. 이동·크기는 창 관리자가 옮기지 않으므로 host가 맞춘다.
- 창 관리자 거절: 창 관리자는 프로그램이 요청한 관리 창 위치를 바꿀 수 있다. 오버레이 창 configure가 응답을 기다리는 요청과 다르면 그 주 창 위치에서는 `Unavailable`과 경고다. 주 창이 다른 위치로 움직이면 다시 시도한다(`overlay_host/linux/fit.rs`). 거절된 위치로 보인 첫 프레임은 어긋난 그림이 한 번 보일 수 있다.
- 표시: 보이기는 map이며 별도 채우기를 보내지 않는다. 숨기기는 ICCCM withdraw(unmap과 root에 보내는 합성 UnmapNotify)다. 관리자가 이전 map 요청을 뒤늦게 처리한 MapNotify를 숨김 상태에서 받으면 다시 withdraw한다. 배경 None과 단순 unmap 조합에서는 뒤늦게 map된 창에 아래 화면의 불투명 사본이 남는 것을 관측했다.
- 올리기(`raise`): 아무것도 하지 않는다. WebView X 창은 주 창의 자식이라 최상위 오버레이 창 위로 오지 못한다. `XRaiseWindow`를 보내면 창 관리자가 주 창 무리를 다른 앱 위로 올릴 수 있다.
- 수명: host가 X 연결을 소유하고 Drop에서 창·colormap을 지운 뒤 연결을 닫는다. surface가 host보다 먼저 drop되는 공통 순서를 따른다.
- 입력: WebView X 창 입력 shape는 불투명과 같이 비고, 오버레이 창 입력 shape도 비어 있어 포인터와 포인터로 정해지는 키는 부모(winit) 창으로 간다.

2026-10-22 소유 Xvfb와 격리 GNOME Shell(mutter 46, 합성 관리자 있음, NVIDIA Vulkan, 오버레이 surface alpha `Opaque`)에서 debug 인스턴스로 확인한 범위다. 배율은 1과 `WINIT_X11_SCALE_FACTOR=1.25`다.

- 명령 팔레트·서피스 종류 전환(surface scope)·이름 바꾸기 다이얼로그·파일 피커와 경로 막대 드롭다운·plugin mesh 팝업(egui-mesh 데모)에서 모드는 투명, 그림 위치는 오버레이 창이었다. 페이지가 보였고 둥근 모서리와 그림자가 페이지 위에 그려졌다.
- scrim은 열기 전후 OS 캡처로 판정했다. 페이지와 WebView 밖 부모 영역 모두 열기 전 값의 절반(a 0.5 검정 한 번)이었고 두 번 어두워진 픽셀은 0이었다. 좌우로 나눈 두 WebView와 배율 1.25, 합성 관리자가 돌아온 뒤도 같았다. surface scope 팝업은 그 surface 페이지만 어두워졌다.
- 팝업이 떠 있는 동안 페이지 링크 클릭은 팝업만 닫았고 페이지 탐색은 없었다. 휠과 `End`는 페이지를 움직이지 않았고, 포인터를 페이지 위에 둔 채 친 글자는 팔레트·다이얼로그 입력란에 들어갔다. mesh 팝업 버튼 클릭은 plugin으로 갔다. 닫은 뒤에는 같은 링크 클릭이 페이지로 갔다.
- 오버레이 창 생성·표시 뒤에도 활성 창은 주 창 그대로였다. 주 창 이동·크기 변경을 따라갔다. 주 창 최소화와 다른 작업 공간 전환 때 함께 숨었고 복원 때 다시 보였다. 다른 앱이 활성이면 그 앱 아래, 주 창이 다시 활성이면 주 창 바로 위였다.
- 팝업을 띄운 채 새 WebView 탭을 만들거나 탭을 바꿔 다른 WebView를 보여도 오버레이 창은 위에 남았고 새 페이지 위에 팝업이 그려졌다.
- 전체화면 주 창과 사용자가 일부를 화면 밖으로 끌어낸 주 창에서는 mutter가 오버레이 창을 작업 영역 안(위 패널 아래, 화면 안)으로 옮겼다. 위 거절 처리로 불투명으로 내려갔고 전체화면을 풀자 투명으로 돌아왔다.
- 합성 관리자(GNOME Shell)를 끄면 경고와 함께 불투명으로 내려갔고, 다시 띄우자 투명으로 돌아왔다. 합성 관리자가 없는 Xvfb에서는 오버레이 창을 만들지 않고 불투명이었다.
- 숨긴 채 준비 present한 뒤 map 직전·직후에서 제품 프로세스만 멈추고 합성 관리자의 화면을 캡처했다. 처음 표시·다시 열기·숨김 중 1280×720에서 1400×850으로 크기 변경 모두 map 직후 창의 모든 픽셀이 알파 0이었다. 준비 그림도 남지 않았으며 다음 보이는 present에서 팝업이 나타났다. 별도 빨강 픽셀을 넣은 대조군은 화면에 나타났으므로 캡처가 창 전체를 누락한 것은 아니다. 이는 mutter에서 정지시킨 경계의 관측이며 모든 드라이버·합성 관리자의 순간적인 프레임을 보장하지 않는다.
- 새 숨김 준비 순서에서 NVIDIA Vulkan과 lavapipe Vulkan을 각각 강제해 처음 만든 창·다시 표시하는 창·숨김 resize의 acquire/present 3회씩을 계측했다. 모두 반환했고 숨긴 acquire는 NVIDIA 0.2~0.6ms, lavapipe 5.3~7.6ms였다. present 호출은 각각 1.5~1.7ms와 2.7~3.0ms였으며 GPU 완료나 화면 반영 시간은 아니다. 디버거 계측이 포함된 표본이다. 두 드라이버 모두 전체화면 거절 때 불투명, 복귀 뒤 투명이며 resize 뒤 실패 상태가 없었다.
- `tasty screenshot --window`는 팝업을 담고 WebView 픽셀은 없었다. 팝업을 띄운 채 창 닫기 요청으로 종료했을 때 경고·X 오류 없이 끝났다.
- 다른 창 관리자·합성 관리자(KWin, picom 등), 실행 중 배율 변경, 다중 모니터, IME, 사용자 데스크톱 세션은 확인하지 않았다. 창 관리자 거절 감지는 mutter에서만 실제로 일으켰다.

### Windows 투명 구현

주 창이 소유하는 `WS_POPUP` 창에 `WS_EX_LAYERED`, `WS_EX_NOACTIVATE`, `WS_EX_TRANSPARENT`, `WS_EX_TOOLWINDOW`를 설정한다. 이 창은 포커스와 포인터를 받지 않는다. WebView2의 입력은 아래 불투명 모드와 동일하게 막는다. 안내 카드용 구멍은 유지하고 팝업 영역은 페이지에서 잘라 내지 않는다.

주 창의 클라이언트 원점을 `ClientToScreen`으로 읽어 위치를 맞춘다. 오버레이 pass의 미리 곱한 알파를 유지한 채 BGRA 픽셀을 위에서 아래 순서로 DIB에 복사하고 `UpdateLayeredWindow`로 크기와 그림을 함께 바꾼다. 원격 데스크톱에서 host를 만들 때나 GPU 읽기·창 갱신이 실패할 때는 그 팝업 구간에 불투명 경로를 쓴다.

Windows 144 DPI에서 HTML 위에 명령 팔레트를 열면 페이지의 `#20AC2B`가 막 아래 `#105615`로 보였다. 크기를 바꾸고 음수 좌표의 모니터로 옮긴 뒤에도 같았다. 막 위의 `WindowFromPoint`는 주 창을 가리켰다. Esc 메시지로 닫으면 원래 색과 자식 창 입력이 돌아왔다. 불투명·숨김 전환과 다시 열기에서도 전면 창은 유지됐다. 서로 다른 배율 사이의 이동, 실제 IME 조합, 안내 카드와 동시에 표시한 화면은 이 측정에서 제외했다.

### Windows 불투명 수단

불투명 모드에서는 주 표면에 팝업을 그린다.

- 그림: 대상 팝업 영역을 WebView child HWND의 창 region에서 뺀다. 안내 카드 구멍(`set_native_holes`)과 같은 region 하나를 쓰므로 두 입력을 함께 보관해 전체 사각형에서 둘을 모두 뺀다(`window_region.rs`). 한쪽 갱신이 다른 쪽 구멍을 지우지 않는다. `clear_overlay`는 안내 카드 구멍만 남긴 region으로 돌리고, 구멍이 없으면 region을 지운다. HWND 크기나 배율이 바뀐 프레임에는 새 region을 적용하고, 같으면 다시 설정하지 않는다.
- 포인터: 대상 팝업이 보이는 동안 `EnableWindow(false)`로 WebView child HWND를 끈다. 꺼진 창과 그 자식 WebView2 창은 포인터를 받지 않으므로 그 자리의 클릭·휠은 부모(winit)로 간다. 끈 뒤 `IsWindowEnabled`로 다시 읽어 바뀌지 않았으면 적용 실패다. `clear_overlay`가 다시 켠다. 포커스는 옮기지 않는다.
- 실패: region이나 창 상태를 적용하지 못하면 `Failed`를 돌려주고, 공통 경로가 숨김으로 돌아가며 `clear_overlay`로 되돌린다.
- 확인 범위: Windows 11 기기의 사용자 데스크톱 세션에서 격리 debug 인스턴스로 html·markdown 페이지 위에 host 팝업을 열어 확인했다. 창은 활성화하지 않았고 전면 창은 측정 내내 다른 앱 그대로였다. 팝업이 열린 동안 WebView child HWND는 꺼졌고, 창 region은 팝업 상자만 뺀 사각형이었다. 팝업 바깥 페이지 위 점과 팝업 안 점의 `WindowFromPoint`는 모두 winit 창이었다. 닫은 뒤에는 region이 지워지고 창이 다시 켜졌으며 같은 점이 WebView2 렌더 창으로 돌아왔다. 창 크기를 바꾸면 새 크기의 region이 적용됐고 이동만 하면 그대로였다. 화면 캡처에서 팝업 바깥은 페이지, 팝업 상자 안은 주 표면이 그린 팝업이었다.
- markdown 페이지 위 서피스 종류 전환 팝업: 첫 행(터미널)을 누르면(debug 입력 주입) 팝업이 닫히고 `tasty list surfaces`에서 그 surface가 Terminal로 바뀌었으며 WebView child HWND가 사라졌다.
- 키 경로: 앱이 전면이 아니어서 실제 장치 키는 이 앱에 오지 않는다. 그래서 OS가 키를 보내는 자리인 GUI 스레드 포커스 창에 키 메시지를 직접 넣어 확인했다. 페이지 렌더 창에 클릭 메시지를 넣으면 포커스가 WebView2로 갔고 PageDown이 페이지를 움직였다. 팝업을 열자 포커스가 winit 창으로 돌아왔다. 그 상태의 PageDown은 페이지를 움직이지 않았고 Esc는 팝업을 닫았다. 닫은 뒤에도 포커스는 winit 창에 남았다(자동 복원 없음). 페이지를 다시 누르자 포커스가 WebView2로 돌아왔고 PageDown이 페이지를 움직였다.
- 측정하지 않은 것: 실제 마우스·키보드 장치 입력(사용자 커서와 전면 창을 바꾸지 않으려고 OS hit test, 포커스 창 메시지, debug 입력 주입으로 나누어 확인했다), IME 조합(OS가 조합을 보내는 포커스 창이 팝업 동안 winit 창인 것만 확인했다), 배율 변경, 안내 카드와 팝업 구멍이 동시에 있는 실제 화면, 팝업이 열린 채 최소화·복원.
- 소유 창 구현 전의 실험에서는 같은 기기(NVIDIA RTX 5090, 드라이버 616.56, WebView2 155)에서 WebView2 위에 빨간 불투명 상자·50% 검정 띠·완전 투명 영역을 그리는 측정 프로그램으로 두 후보를 쟀다.
  - 후보 1(WebView2 형제 위 자식 창에 wgpu surface): Vulkan surface는 alpha 모드로 `PreMultiplied`를 보고하고 그 설정으로 그렸지만 화면에서는 투명 영역이 검정이었다. 이 경로에서는 surface caps의 알파 모드가 실제 합성을 뜻하지 않는다. DX12는 `Opaque`만 보고하고 검정이었다. `WS_EX_LAYERED`를 붙이거나 `LWA_ALPHA`를 걸어도 같았다. GL은 layered 자식 창에 그림이 보이지 않았다.
  - 같은 그림을 wgpu로 그려 CPU로 읽고 `UpdateLayeredWindow`(픽셀 알파)로 layered 자식 창에 올리면 띠가 페이지와 반씩 섞이고 투명 영역에 페이지가 보였다. 다만 wgpu surface가 아니라 프레임마다 GPU에서 CPU로 읽는 별도 그림 경로다. layered 자식 창은 Windows 8 이상을 선언한 manifest가 있어야 만들어지고, manifest가 없는 실행 파일(지금 Tasty와 같다)에서는 창 생성이 `0x800700CB`로 실패했다. 또 `HTTRANSPARENT`로 통과한 hit test는 winit 부모가 아니라 형제 WebView2 렌더 창으로 갔다(같은 스레드 `WindowFromPoint`). 그래서 포인터를 호스트로 보내려면 지금처럼 WebView child HWND를 끄는 처리가 계속 필요하다.
  - 후보 2(CompositionController): 이 기기에서 만들어졌다. 같은 DirectComposition 트리에 wgpu DX12 비주얼을 올리면 `Opaque`라 투명 영역이 검정이었다. 미리 곱한 알파의 D3D11 composition swapchain을 올리면 띠가 섞이고 투명 영역에 페이지가 보였다. 이 경우 WebView2는 HWND 없이 그려지므로 모든 포인터가 호스트 창으로 오고 페이지 입력은 호스트가 전달해야 한다.
  - 두 후보 모두 투명을 내려면 wgpu surface가 아닌 새 그림 경로나 WebView2 호스팅 방식 변경이 필요하다. 소유 창 구현은 WebView2 호스팅을 유지하고 그림 경로만 바꿨다. 측정은 이 기기 한 대, 배율 1, 한 GPU 드라이버 조합이다.

### Windows 소유 창 합성 실험

Windows의 RTX 3060 Ti(드라이버 32.0.16.1088)에서 로컬 HTML을 표시한 Tasty 창을 소유자로 지정하고 최상위 layered 창을 올렸다. 페이지가 `#20AC2B`일 때 불투명 빨강은 `#FF0000`, 50% 검정 막은 `#105615`, 투명 부분은 원래 색으로 관측됐다. 표시 전후 전면 창은 같았다. 240×90 비트맵으로 `UpdateLayeredWindow`를 60번 호출한 평균은 0.027ms다. CPU에서 미리 만든 그림의 제출만 잰 값이다. GPU 읽기, 전체 창 크기, 첫 프레임, 이동과 크기 변경은 포함하지 않았다.

이 경로는 별도의 픽셀 버퍼가 필요하다. 현재 wgpu-hal 24.0.4의 DX12 surface는 알파 모드로 `Opaque`만 제공한다.

### macOS 측정 사실과 범위

2026-10-22 측정이다. 환경은 Apple M2 Pro, macOS 27.0.1, 배율 2 디스플레이, wgpu Metal이다. 측정은 Tasty가 아니라 입력 없는 소유 probe가 했다. probe는 제품 host(`overlay_host/macos.rs`)와 mask 계산(`page_mask.rs`)을 그대로 가져다 쓰고, WKWebView는 Tasty와 같은 방식(winit 뷰에 `addSubview`)으로 붙였다. 앱은 Accessory 정책으로 띄웠고 activate하지 않았으며 창도 비활성으로 열었다. 받은 창 이벤트는 `Focused(false)`뿐이었다. 픽셀은 probe가 자기 창을 `CGWindowListCreateImage`로 읽었다. 화면 기록 권한이 없어 `screencapture`는 실패했고, 권한은 요청하지 않았다.

- **불투명(구멍)**: WKWebView layer에 구멍을 뺀 겹치지 않는 사각형들로 `CAShapeLayer` mask를 걸면 구멍 안에 주 표면 픽셀이 보이고 나머지는 페이지다. mask는 `hitTest:`를 바꾸지 않는다. 그래서 포인터 제외는 따로 한다.
- **포인터**: `hitTest:`가 nil인 위쪽 뷰는 건너뛰어지고 아래 형제나 winit 뷰가 결과가 된다. 판정은 `hitTest:` 조회로 확인했다. 이벤트를 만들지 않았으므로 실제 클릭·휠 전달은 측정하지 않았다. 대상 팝업이 보이는 동안 `KeyWebView`는 뷰 전체에 nil을 돌려준다.
- **형제 host**: wgpu가 host 뷰에 `CAMetalLayer` 하위 layer를 만든다. caps alpha는 `Opaque`·`PostMultiplied`이고, `PostMultiplied`로 설정하면 layer가 opaque=false가 된다. alpha 0으로 지우면 아래가 그대로 보였다. 반투명 색은 premultiplied source-over로 디스플레이 색공간에서 합성됐다(빨강 α0.5·파랑 α0.25의 측정값이 premultiplied 계산과 맞고 straight 계산과 맞지 않았다).
- **순서·크기**: host를 붙인 뒤 `addSubview`한 WKWebView는 host 위에 왔고, `raise` 뒤에는 다시 host가 위였다. 창 크기를 바꾸면 host 뷰와 Metal layer가 새 크기를 따라갔고 contentsScale은 2였다. 숨기면 합성에서 빠졌고, drop하면 superview에서 빠졌다.
- **한계**: host를 숨겼다가 다시 보이면 첫 present 전까지 지난 present가 보였다. Metal layer의 contents를 비우면 그 뒤 present도 보이지 않았다. host만으로는 "보인 직후 첫 present 전에는 지난 그림이 보이지 않아야 한다"를 지킬 수 없으므로 macOS는 투명 모드를 보고하지 않는다. `--force transparent`로만 이 경로를 탄다.

macOS가 보고하는 모드는 불투명이고 그림 위치는 주 표면이라 창 단위 host를 쓰지 않는다. 적용은 팝업 상자를 안내 카드 구멍과 합쳐 한 mask로 만든다. layer가 없어 적용하지 못하면 `Failed`를 돌려주고 공통 경로가 숨김과 경고로 처리한다. 측정하지 않은 항목은 다음과 같다.

- Tasty 실행 상태의 동작(제품 경로 `debug webview-overlay`·팝업 열기). 기존 debug 기동은 시작 창을 활성으로 열고 winit 기본값이 앱을 activate해 포커스를 가져갈 수 있다. 활성화 없이 띄우는 기존 방법이 없어 자동 기동하지 않았다.
- 실제 클릭·휠·키보드·IME, 팝업을 닫은 뒤 포인터 복귀.
- 배율이 다른 디스플레이 사이 이동, 전체화면, 최소화.

<a id="도메인-라이브러리로는-아무것도-새지-않는다"></a>

## 도메인과 OS 구현의 경계

native WebKit·AppKit·WebView2 타입은 호스트 OS adapter에 둔다.
도메인에서는 NavState 같은 OS 비의존 값만 사용한다.
의존성은 crates/*/Cargo.toml과 webview 타입의 실제 사용처를 확인한다. 주석에 이름이 등장하는 것과 타입 의존은 구별한다.
headless가 사용하지 않는 GUI 의존성은 [빌드 경계](../../dev-guide/headless-build-boundaries.md)를 따른다.

<a id="이-문서가-못-말하는-것"></a>

## 플랫폼별 검증 한계

각 OS의 컴파일은 공유 호출부와 타입을 검사한다. 실제 클릭·단축키·IME·크기·종료·리소스 차단까지 검사한 것은 아니다.
기존 근거에서 Linux/X11의 실행 확인과 macOS·Windows의 소스·컴파일 확인은 구별돼 있다.
macOS의 실제 클릭 제스처 판정, macOS 메뉴바와 키 중복 처리는 실제 환경에서 확인해야 하는 항목이다.
Windows의 같은 문서 fragment 이동과 클릭 증명은 Windows 11 사용자 세션에서 OS 합성 클릭(`mouse_event`)으로 확인했다. 대상은 로컬 Markdown의 폴더 버튼·주소 Go, mirror의 폴더 버튼·새로고침이다. mirror는 같은 머신의 격리 인스턴스와 SSH 터널로 붙인 Linux 격리 인스턴스로 쟀고, 새로고침은 같은 머신에서만 쟀다. 사람 손의 클릭과 Markdown 문서 안 링크 클릭은 측정하지 않았다.
Windows의 키 증명은 Windows 11 사용자 세션에서 OS 합성 입력(`SendInput`)으로 확인했다. 대상은 로컬 Markdown의 폴더 버튼(Enter·Numpad Enter·Space, 연타, 누르고 있기, Shift+Enter)과 파일 링크다. 연타는 임시 로그로 간격 0~15ms와 CPU 부하에서 입력·`HistoryChanged`·주소의 순서를 함께 쟀다. 입력 없는 페이지 스크립트의 `location.hash`·`click()`·합성 키 이벤트는 개발자 도구 포트로 실행해 증명이 없음을 확인했다. mirror는 같은 머신의 격리 인스턴스로 쟀다. 폴더 버튼의 Enter·Space, 피커 표시 위치, Esc 닫힘, 뒤이은 마우스 재열기, 파일 선택과 Open 뒤 서버 문서 전환이 대상이다. 서버 전환은 서버 plugin 로그의 파일 값과 탭 목록 제목으로 판정했고, 서버 화면의 문서는 보지 않았다. 사람 손 입력, IME 조합, SSH 터널을 거친 mirror의 키보드 활성화는 재지 않았다.
이 문서의 소스 설명만으로 해당 플랫폼의 실행 검증을 대신하지 않는다.

## 설정 출처 — kind 를 등록한 plugin

webview surface 의 zoom·JS·원격 콘텐츠·색 구성표는 그 kind 를 등록한 plugin 의 설정에서 읽는다.
번들·커스텀 plugin 을 구분하지 않으며 kind 이름으로 고정한 대응표가 없다. 등록할 때
`webview_kind::register_webview_kind` 가 kind 마다 설정 소유 plugin 과 기본값을 기록하고,
`HtmlWebViewSettings::resolve` 가 생성 때와 매 동기화 때 값을 정한다. 같은 kind 를 다른 plugin 이
다시 등록하면 surface 등록부처럼 나중 등록이 설정 출처가 된다.

| 저장 키 (`plugin_settings.<plugin_id>.*`) | 값 | 호스트 기본값 | 요청하는 연산 |
|---|---|---|---|
| `zoom` | 수치(%), 25..=500 | 100 | `set_zoom` |
| `sandbox_scripts` | bool, 켜면 JS 끔 | 켬(JS 끔) | `set_javascript_enabled` |
| `allow_remote_content` | bool | 끔 | `set_remote_content_allowed` |
| `color_scheme` | `follow`·`light`·`dark` | `follow` | `set_color_scheme` |

값은 위에서부터 먼저 있는 것을 쓴다.

1. 사용자가 저장한 값. 저장된 값의 타입이 다르면 없는 것으로 본다.
2. 그 plugin 의 설정 페이지(`[[contributes.settings_pages.items]]`)에서 같은 `storage_key` 를 쓰는 항목의 `default`. 설정 창이 보여 주는 기본값과 적용값이 갈리지 않게 먼저 본다.
3. kind 선언의 `[surface_kinds.webview_defaults]`. 설정 창에 노출하지 않을 기본값을 정할 때 쓴다. markdown 은 `sandbox_scripts = false` 로 JS 를 기본으로 켠다.
4. 호스트 기본값.

생성할 때는 표시 여부와 관계없이 네 값을 모두 적용한다. 이후에는 각 WebView에 마지막으로 요청한 값과 비교한다. 스크립트와 원격 콘텐츠 허용은 숨은 탭에도 즉시 반영한다. 배율과 색 구성은 보이는 탭에만 요청한다. 숨은 동안 여러 번 바뀌면 다시 보이는 첫 프레임에 위치·크기를 갱신하면서 마지막 값만 한 번 적용한다. 원래 값으로 돌아왔으면 다시 요청하지 않는다.

zoom 단축키·명령 팔레트는 설정 값을 바꾸지 않는다. kind 가 `zoomable = true` 이고 plugin 이 등록한 kind 이면 host 는 그 surface 로 [`surface.zoom_requested`](../../reference/event-catalog.md#surface-scopesurface) 요청만 보내고, 실행 중 배율과 그 값을 언제까지 둘지는 plugin 이 정한다. plugin 은 [`webview.set_zoom`](../../reference/api.md) 으로 자기 WebView surface 의 배율을 정하며, 이 값은 그 surface 객체에만 남고 설정 파일에 쓰지 않는다. 그 값이 있으면 위 순서보다 앞서고, `null` 을 보내면 위 순서로 돌아간다. 설정 창에서 `zoom` 을 저장해도 host 는 plugin 이 든 값을 지우지 않는다. 어느 kind 가 단축키 대상인지는 그 kind 매니페스트의 `zoomable` 선언이 정하고, 요청에 반응하는지는 그 plugin 이 `surface.zoom_requested` 를 구독해 처리하는지에 달렸다. 번들되는 공식 플러그인의 판은 `official-plugins.lock.toml`([공식 플러그인 잠금 파일](../../dev-guide/plugin-packaging.md#공식-플러그인-잠금-파일))이 정하므로, 어느 번들 plugin 이 해당하는지는 그 판의 매니페스트를 본다.

html 은 이 값을 전역 sandbox 로 받고 문서마다 스크립트를 판정하는 게이트(`attach_script_gate`)를 따로 붙인다. 게이트는 `script_gate` 를 선언한 kind(번들 html)에만 붙으므로 선언하지 않은 커스텀 webview kind 의 `sandbox_scripts` 는 문서 판정 없이 그대로 JS 켜기·끄기로 적용된다.

## 원격 리소스 차단

일반 WebView의 allow_remote_content=false는 페이지 내부 HTTP·HTTPS 요청과 서브프레임을 제한한다. main frame navigation은 주소창·에이전트가 연 로드, 원격이 열린 문서가 시작한 이동, 원격 문서에서 사용자가 누른 링크만 연다([html surface의 top-level 탐색](../../surfaces/html/index.md#top-level-탐색)).
원격 파일 entry 모드는 [별도 응답 경계](#원격-파일-entry-응답-모드)를 사용하며 이 설정으로 하위 파일이나 HTTP(S)를 활성화하지 않는다.
Linux는 `^https?://` WebKit content filter를 홈의 webkit-content-filters 저장소에 비동기 컴파일한다.
완료 callback은 그때의 차단 상태를 다시 읽고, 상태가 바뀌면 기존 필터를 제거한 뒤 필요하면 붙인다.
macOS는 WKContentRuleList, Windows는 WebResourceRequested 거절을 사용한다. data URI는 원격 규칙에 해당하지 않는다.

Windows에서 지목하는 호스트 요청(허용한 `load_url`, 이력이 있는 이력 이동, `reload`)은 다음 main 탐색 하나를 지목(`Designation::Next`)해 그 탐색에 원격 차단 예외를 준다. 이 지목은 새는 쪽이 아니라 닫히는 쪽으로 다룬다.
- 새 호스트 로드·이동 요청은 앞 요청을 대신하므로 앞 지목과 호스트 Reload 기록을 지운다. 지목하는 요청만 그 뒤에 자기 지목을 세운다. 거절한 `load_url`, 이력이 없는 이력 이동, `load_html` 뒤에는 지목이 남지 않는다.
- 호스트 `reload()`의 기록이 남은 채 예약 주소 탐색을 시작 전에 취소하면, 그 취소가 그 Reload의 것일 수 있을 때 기록을 꺼내 지목을 지운다. 그 Reload의 것일 수 있는 취소는 둘이다. 하나는 종류(`NavigationKind`)를 읽지 못한 취소다(리다이렉트 여부와 관계없다). 다른 하나는 Reload로 읽었고 리다이렉트가 아니거나 리다이렉트 조회(`IsRedirected`)가 실패한 취소다. 어느 호출의 것인지 가릴 수 없는 취소는 이렇게 지운다. 그 취소가 chrome의 지금 로드여도 지운다. 종류를 Reload가 아닌 것으로 읽은 취소와 리다이렉트로 읽은 Reload 취소는 기록을 그대로 둔다. 이 취소의 지목은 그 취소가 chrome의 지금 로드이고 리다이렉트가 아닐 때 소비하는 규칙만 따른다([탐색 상태](#탐색-상태와-실행-소유)).
- 대가: 바탕 포커스 장벽에 함께 보류된 앞 요청의 탐색이나 앞 Reload의 취소 뒤에 시작하는 뒤 Reload는 지목 없이 시작해 원격 차단 예외를 받지 못할 수 있다. 종류를 읽지 못한 예약 주소 탐색의 취소는 호스트 Reload와 관계없는 탐색이어도 기록을 꺼내 지목을 지우므로, 그 뒤에 시작하는 정상 호스트 Reload도 원격 차단 예외를 받지 못할 수 있다. `ICoreWebView2NavigationStartingEventArgs3`을 얻지 못하는 런타임에서는 모든 시작의 종류를 읽지 못하므로 이 경우가 늘 생길 수 있다. 둘 다 가릴 수 없는 취소를 닫히는 쪽으로 다루어 받는 대가다. host 전용 주소의 문서는 리소스 처리기가 원격 차단보다 먼저 로컬로 응답하므로 그 Reload의 본문은 막히지 않는다.

막을지는 `전역 설정 || 문서 단위 원격 허용` 실효값 하나로 정한다. 문서 단위 값은 스크립트 게이트가 응답 결정에서 정하며, backend의 `remote_block` 모듈이 게이트 전이마다 다시 읽어 적용한다. Windows는 요청마다 게이트를 읽는다. entry mirror는 늘 막고 HTTP view는 endpoint가 정한다. 규칙과 수명은 [html surface의 원격 콘텐츠 차단](../../surfaces/html/index.md#원격-콘텐츠-차단)에 있다.

Linux는 필터 컴파일이 끝나기 전까지 차단하지 못하는 시간이 있으며 실패하면 경고를 남긴다. 첫 로드에서 원격 리소스가 차단되는지는 실제 화면·요청으로 확인한다.
안전 바인딩에 없는 API만 FFI로 호출하고 boxed filter handle은 Drop에서 unref한다.
상류가 해당 API를 제공하면 직접 FFI를 대체한다.

## Linux 클릭 반영 지연 — 첫 클릭은 소비되지 않는다

native WebView는 winit 창의 X 자식이라 포인터는 X 서버가 자식 창에 바로 보낸다. host가 포인터를
넘기는 경로는 없고, GDK가 자기 X 연결로 받은 이벤트를 host가 `pump_gtk_events`로 처리할 때 페이지에
도달한다. 그래서 클릭이 늦게 보이면 원인은 펌프 시점이다.

측정(Xvfb·창 관리자 없음, 2026-10-09). TOC 접기 버튼을 xdotool로 한 번 누르고, 루트 창 픽셀을 10ms마다
읽어 펼침 상태가 바뀐 시각을 잰다. 클릭 전 X focus를 바꿔 가며 조건마다 4회 측정했다.

| 클릭 전 X focus | 반영까지(수정 전) | 반영까지(현재) |
|---|---|---|
| PointerRoot | 0.10~0.39초 | 0.10초 |
| host 창 | 0.10~0.38초 | 0.10초 |
| WebView 자식 | 1.46~1.95초 | 0.10초 |
| 다른 창 | 1.46~1.48초 | 0.46~1.47초 |

- 측정한 모든 클릭(수정 전 48회, 현재 16회)이 페이지에 반영됐다. 소비되어 사라진 클릭은 없었다. 늦게 반영되는
  동안 다시 누르면 두 번째 클릭이 첫 클릭의 결과를 되돌리거나(토글), 열린 팝업의 바깥 클릭이 되어
  "첫 클릭이 먹힌다"처럼 보인다.
- 주소창·본문을 눌러도 X focus는 host 창이나 PointerRoot에 그대로 남았다. WebView 자식이 focus를 쥐는
  상태는 측정에서 `XSetInputFocus`로 만들었다.
- 다른 창이 focus를 가진 줄은 창 관리자가 없는 Xvfb에서만 생긴다. 창 관리자가 있으면 클릭이 창을 활성화해
  Focused(true)가 루프를 깨운다. 실제 데스크톱 세션에서는 측정하지 않았다.
- `debug inject window-mouse`·`egui-mouse`는 host 창의 입력 경로에 들어가므로 WebView 자식에 닿지 않는다
  (`injected:true` 를 돌려주지만 페이지는 바뀌지 않음). Xvfb에서 WebView에 클릭을 넣는 수단은 XTest(xdotool)다.

## 원격 HTTP native backend 가용성

원격 HTTP(S) viewer는 Linux X11·Windows·macOS 26 이상 GUI client에서 사용한다. Wayland 세션의 XWayland도 X11 경로다. 격리 GNOME 세션에서 가용 판정이 참인 것까지 확인했고 XWayland의 실제 attach는 미측정이다. Linux는 native factory가 받는 실제 Xlib 창·display와 X11 GDK 준비를 확인한다. Windows는 WebView2 factory가 있는 GUI 창이면 선언한다. macOS는 실측한 26 이상에서 `WKWebsiteDataStore`의 proxy 설정과 Network proxy 함수가 있을 때 선언한다. 등록한 창에서 판정하여 engine 수명에 보관하고, parked 상태에서는 해제하며 복원 때 다시 판정한다. 서버 HTTP/HTTPS/Reload protocol 지원은 GUI·headless 공통이고 client renderer 가용성과 구별한다. native Wayland와 macOS 11–25 client는 이 capability를 선언하지 않는다. 인증 proxy 앞단·인증서 확인·스크립트 정책은 [Windows HTTP context](../../dev-guide/windows-http-context.md)와 [macOS HTTP context](../../dev-guide/macos-http-context.md)에 있다. 실제 전송과 script/size consent는 기존 수신·배너 widgets를 사용하며 신규 UI나 포커스 이동은 없다. [원격 HTTP viewer](../../surfaces/html/index.md#원격-https-native-viewer)의 설정·trust boundary를 따른다.

## 페이지 메시지

`webview.post_message`는 소유 플러그인이 `webview.set_url`로 직접 요청한 문서의 최상위 창에 `tasty:message` 이벤트를 보낸다. 받는 페이지는 `event.detail`에서 JSON 값을 읽는다. 본문을 다시 싣거나 탐색 이력을 만들지 않는다.

- 호스트는 살아 있는 로컬 WebView, 등록한 kind, 호출자와 페이지 작성자, 사용자가 저장한 설정을 적용한 JavaScript 허용 값과 문서별 게이트를 검사한다. 헤드리스, 미생성, 종료, 원격 미러, 준비 전 요청은 거절한다.
- 주소는 URL 파싱 뒤 fragment를 빼고 비교한다. 직접 넣은 HTML은 그 요청으로 연 빈 주소의 문서에 한정한다. 첫 로드가 끝나면 문서에 난수 표식을 쓰고 성공 응답 뒤에만 요청을 받는다. 새 문서 탐색은 주소가 같아도 권한을 지운다. 문서가 유지되는 fragment 변경과 브라우저가 거절한 이동은 기존 문서에 머문다. 이벤트 실행 직전에도 표식을 대조한다.
- WebView마다 실행 중인 요청은 최대 64개, 직렬화한 JSON의 합계는 4 MiB다. 넘치는 새 요청은 거절한다. 완료 콜백이 실행되거나 폐기되면 자리를 반환한다. 응답 후 문서가 바뀌었거나 실행이 실패해도 새 문서에 다시 보내지 않는다. 비동기 오류는 본문 없이 호스트 로그에 남긴다. 이벤트 수신 여부는 페이지가 별도로 확인해야 한다.
