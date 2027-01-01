# Plugin Protocol Changelog

이 문서는 외부 plugin 작성자가 의존하는 wire schema의 변경 이력을 기록한다.

## 정책

- `HOST_API_VERSION`은 같은 메이저에서 호스트가 제공하는 마이너까지 지원한다 (`crates/tasty-plugin-manifest/src/types.rs::HOST_API_VERSION`).
- 마이너 추가는 같은 메이저의 이전 플러그인과 호환되어야 한다. 새 필드는 **optional + default**, 새 enum variant는 `#[serde(other)]`로 fallback 가능한 형태로만 허용한다.
- major 증가가 필요한 변경은 별도 RFC가 동반되어야 한다 (필드 의미 변경/제거, required 필드 추가, 에러 코드 의미 변경 등).
- 본체와 공식 플러그인은 다른 커밋에서 빌드된다. 번들 플러그인은 루트 `official-plugins.lock.toml`이 가리키는 공식 플러그인 레포 릴리스이고, 그 릴리스는 잠금 파일의 `tasty_rev`에서 빌드됐다. 그래서 호스트는 `tasty_rev`부터 현재까지의 protocol과 호환돼야 하고, 플러그인은 그 뒤에 더해진 필드·변형을 모르는 채로 동작한다. 잠금 파일과 현재 계약의 대조는 push·CI에서 하지 않고 릴리스 때 한다. 그 대조도 이 크레이트의 버전 값만 비교하므로 버전을 그대로 둔 schema 변경은 잡지 못한다([플러그인 패키징 — 계약 호환 가드](../../docs/dev-guide/plugin-packaging.md#계약-호환-가드)). 아래 과거 항목 중 "in-tree 재빌드"나 "본체와 함께 재빌드"를 근거로 구버전 조합의 영향을 생략한 문장은 분리 전 사실이며 지금은 성립하지 않는다.
- 자세한 break 분류와 deprecation 절차는 [docs/dev-guide/plugin-packaging.md#생태계-정책--업데이트--호환성-분류 §4](../../docs/dev-guide/plugin-packaging.md#생태계-정책--업데이트--호환성-분류) + [docs/dev-guide/api-conventions.md](../../docs/dev-guide/api-conventions.md) 의 "안정성 정책" 절 참조.

본 changelog는 [Keep a Changelog 1.1](https://keepachangelog.com/en/1.1.0/) 형식을 따른다.

## [Unreleased]

## [0.18.1] - 2027-01-01

### Added

- Windows GUI에서 소유 플러그인이 `webview.set_script {surface_id, name, source}`로 스크립트를 등록하면 `{url, bytes}`를 받는다. `source: null`로 해제하면 `{removed}`를 받는다. 이름은 ASCII 1–64자, 스크립트는 UTF-8 8 MiB 이하이며 surface당 최대 4개, 합계 16 MiB다. 미지원 호스트의 오류(-32000)나 구 호스트의 미등록 메서드 오류를 포함해 등록 실패 시 기존 인라인 HTML로 대체한다. 매니페스트와 기존 호출 형식이 그대로이고 지원 여부는 호출로 판별하므로 `HOST_API_VERSION`을 유지한다. [WebView 계약](../../docs/design/systems/webview.md#플러그인-스크립트-등록)

- 플러그인이 계정 창에 보일 페이지를 매니페스트의 `[[contributes.account_pages]]`(`id`·`title_key`·`popup_id`)로 선언한다. 페이지는 같은 매니페스트의 egui-mesh 팝업이고 기존 `popup.set_context`·`popup.closed`로 그려지고 닫힌다. 새 메서드는 없다. 이 선언을 위해 호스트 API를 `1.2`로 올렸다. API `1`·`1.1` 플러그인도 계속 사용할 수 있고, 계정 페이지를 선언하는 플러그인은 `api_version = "1.2"`를 적는다. [plugin 개발](../../docs/dev-guide/plugin-development.md)을 참고한다.
- 플러그인 → 호스트 알림 `popup_paint_frame`에 선택 필드 `focus_exit`(`"forward"`·`"backward"`, 타입 `FocusExitWire`)를 더했다. Tab이 팝업 내용의 마지막 정지점을, 또는 Shift+Tab이 첫 정지점을 지난 프레임에만 싣는다. SDK의 `EguiMeshPopup`이 채우므로 플러그인 코드는 바꾸지 않고 새 SDK로 다시 빌드하면 된다. 호스트는 계정 창의 페이지에서만 이 값을 써서 포커스를 창의 다음 자리로 옮긴다. 이전 SDK로 빌드한 플러그인은 이 값을 보내지 않으며 Tab이 페이지 안에서만 돈다. `PluginEvent::PopupPaintFrame`을 직접 만드는 Rust 소스는 `focus_exit: None`을 더해야 다시 컴파일된다. 호스트 API `1.2`에 든다. [egui-mesh 채널](../../docs/dev-guide/egui-mesh-channel.md#계정-창의-페이지)을 참고한다.

## [0.18.0] - 2026-12-25

### Changed

- (BREAK) `events::payloads::SplitRatioChanged`에서 `group_id`를 빼고 분할 트리를 가진 workspace 또는 탭의 ID인 `owner_id`와 루트에서의 경로 `path`(`SplitSide`의 배열)를 넣었다. 호스트가 `split.ratio_changed`를 로컬 workspace의 분할에 대해 처음 발행하므로(mirror workspace에서는 발행하지 않는다) 옛 필드로 받던 이벤트는 없다. 이 타입을 직접 만들거나 필드를 읽는 Rust 소스는 고쳐야 다시 컴파일된다. [사건 목록](../../docs/reference/event-catalog.md)을 참고한다.
- (BREAK) egui-mesh 그림 형식을 egui 0.37에 맞춰 버전 2로 올렸다. 글꼴 텍스처를 컬러 이미지로 싣는다. egui 0.31로 빌드한 플러그인의 egui-mesh 화면·팝업·배너는 표시되지 않으므로 이 버전의 SDK로 다시 빌드한다. 크레이트 버전은 0.3.0이다.

## [0.17.0] - 2026-12-18

### Added

- `surface.focused`를 처리하는 콜백에서도 배너를 열 수 있다. `surface` 범위의 배너는 자기 surface뿐 아니라 터미널에도 열 수 있다.
- 플러그인 설정에 정수 범위와 항목 간 조건을 선언하고 입력 중 오류를 표시할 수 있다. 호스트 API를 `1.1`로 올려 이 설정 선언과 기존 `settings_check` 호출 제거를 함께 기록한다. API `1` 플러그인도 계속 사용할 수 있다.
- 플러그인은 `lazy_webview`로 첫 표시까지 WebView 생성을 미루고 `release_hidden_webview`로 숨은 탭의 뷰를 해제할 수 있다. 생성할 때마다 소유 플러그인에 `surface.webview_created`를 보낸다.
- WebView가 드러났을 때와 테마·단축키 변경 뒤 첫 표시 때 `surface.shown`을 발행한다. GUI에서 소유 플러그인의 `webview.set_url` 응답에 선택 필드 `surface_shown`을 더했다. [사건 목록](../../docs/reference/event-catalog.md)과 [API](../../docs/reference/api.md)를 참고한다.
- 플러그인이 자기 창을 선언하고 여는 타입 `window::{Declaration, Owner, Opened}`를 추가했다. 메서드는 `window.declare`·`window.open`·`window.undeclare`다. [plugin 개발](../../docs/dev-guide/plugin-development.md)을 참고한다.
- 연결된 창 사이에 전달한 사용자 동작을 알리는 payload `events::payloads::WindowRelayed`와 `RelayDirection`·`RelayEvent`를 추가했다.
- 종료 사유에 `LifecycleReason::OwnerClosed`·`PluginStopped`, `PopupCloseReason::PluginStopped`, `BannerCloseReason::PluginStopped`를 추가했다.

## [0.16.2] - 2026-12-16

### Changed

- (BREAK) 배너는 실행 중 `banner.declare`로 등록한다. 표시 요청에 대상 범위와 ID를 담은 `target`을 보내며, 사용자 동작을 처리하는 요청의 `origin_request_id`를 전달한다. 표시 대상이 사라지면 `ScopeGone`으로 닫힌다.
- 헤드리스 호스트는 원격 화면에 보이지 않는 긴 텍스트의 삼각형을 전송 전에 줄인다. TMSH 형식은 버전 1을 유지한다.

## [0.15.2] - 2026-12-13

### Added

- 초기화 끝 이벤트를 추가했다. 플러그인은 `PluginEvent::Hello`의 `capabilities`에 `start::CAPABILITY_START_FINISHED`(`"start_finished"`)를 넣어 약속하고, `on_start`가 돌아오면 첫 요청을 처리하기 전에 `PluginEvent::StartFinished`(`{"kind":"start_finished"}`)를 한 번 보낸다. SDK 런타임은 이 기능을 늘 알리고 끝 이벤트를 보내지 못하면 요청을 처리하지 않고 종료한다. 호스트는 같은 연결에서 끝 이벤트보다 먼저 받은 호출을 초기화 중 호출로 본다. 경계는 호스트가 끝 이벤트를 받은 위치이고, 호스트는 플러그인이 보낸 capability 와 끝 이벤트를 따로 검증하지 않는다. 구버전 호스트는 이 이벤트를 `PluginEvent::Unknown`으로 읽고 capability 를 모르는 값으로 무시하므로 wire 는 호환되고 `api_version`은 유지한다. 다만 `PluginEvent`를 와일드카드 없이 빠짐없이 match 하는 Rust 소스는 새 변형을 처리해야 다시 컴파일된다. [plugin 개발 — 초기화 단계](../../docs/dev-guide/plugin-development.md#초기화-단계-on_start).

### Removed

- (BREAK) 모듈 `settings_check` 를 제거했다. 타입 `SettingsCheckParams`·`SettingsCheckSource`·`SettingsCheckResponse`·`SettingsCheckItem`·`SettingsCheckVerdict`, 함수 `settings_check_method(namespace)`, 상수 `SETTINGS_CHECK_METHOD_SUFFIX` 가 함께 없어진다. host 는 `<namespace>.settings_check` 를 보내지 않고 매니페스트 `[contributes.settings_check]` 표를 읽지 않는다(남아 있어도 오류 없이 무시한다). 0.15.0과 0.15.1의 host 에는 이 호출을 시작하는 화면이 없었다. 이벤트 `plugin.settings_changed` 와 payload `events::payloads::PluginSettingsChanged { changed, removed }` 는 그대로다. 이 변경은 이후 호스트 API `1.1`의 설정 선언과 함께 버전 이력에 반영했다. [plugin 개발 — 설정 페이지](../../docs/dev-guide/plugin-development.md#설정-페이지).

## [0.15.0] - 2026-12-06

### Added

- 저장 전 설정 검사 타입 `settings_check::{SettingsCheckParams, SettingsCheckSource, SettingsCheckResponse, SettingsCheckItem, SettingsCheckVerdict}`와 메서드 이름 `settings_check_method(namespace)`(`<namespace>.settings_check`)를 추가했다. 매니페스트 `[contributes.settings_check]`로 선언한 plugin 에 host 가 `ipc.invoke`로 `{values, current, changed, source, locale}`를 보내고 `{ok, reason?, items?}`를 받는다. 응답의 모르는 필드는 읽지 않는다. 호스트 이벤트 `plugin.settings_changed`와 payload `events::payloads::PluginSettingsChanged { changed, removed }`도 추가했다. 설정 파일 쓰기에 성공한 저장으로 바뀐 plugin 에만 owner unicast 로 간다. 새 struct·새 이벤트 키 추가라 기존 wire 형식은 그대로이고 `api_version`은 유지한다. [plugin 개발 — 자기 설정 변경 이벤트](../../docs/dev-guide/plugin-development.md#자기-설정-변경-이벤트), [이벤트 목록](../../docs/reference/event-catalog.md).
- 호스트 이벤트 `surface.zoom_requested`와 payload `events::payloads::SurfaceZoomRequested { surface_id, kind, change, trigger, zoom: Option<f64> }`를 추가했다. 사용자가 플러그인이 등록한 `zoomable` kind의 surface에서 확대·축소·되돌리기 단축키나 명령 팔레트를 실행하면 host는 설정 값을 바꾸지 않고 이 이벤트를 한 번 낸다. 발행·확인 규칙은 `surface.refresh_requested`와 같다. plugin → host 메서드 `webview.set_zoom { surface_id, zoom: number|null }`도 추가했다. surface를 소유한 plugin만 자기 WebView surface의 실행 중 배율을 정하며, 값은 설정 파일에 쓰지 않고 그 surface가 없어지면 함께 없어진다. 응답은 기록한 요청값이다. 새 이벤트 키·새 struct·새 메서드 추가라 기존 wire 형식은 그대로이고 `api_version`은 유지한다. [이벤트 목록](../../docs/reference/event-catalog.md), [API](../../docs/reference/api.md).

## [0.14.2] - 2026-11-28

### Added

- 호스트 이벤트 `surface.unfocused`와 payload `events::payloads::SurfaceUnfocused { surface_id, next_surface_id: Option<u32> }`를 추가했다. 화면에 낸 프레임에서 host 키 포커스가 plugin surface를 떠날 때 그 surface에 한 번 오고, 키가 팝업·무대로 가면 `next_surface_id`가 `null`이다. 다른 surface로 옮겨 가면 그 surface의 `surface.focused`보다 먼저 온다. plugin surface인지는 그 surface를 화면에 낸 프레임에서 정하고, 레이아웃에서 사라진 surface에는 어떤 경로로 사라졌든 오지 않는다. 로컬에서 닫힌 surface는 `surface.closed`가 알리고, 원격 쪽 변경으로 사라진 attach webview mirror 문서는 `surface.closed` 대신 `surface.destroy` 요청을 받는다. 새 이벤트 키와 새 struct라 기존 wire 형식은 그대로이고, 와일드카드(`surface.*`)로 구독한 구버전 SDK 플러그인도 envelope를 `on_event`로 받아 무시할 수 있다(SDK는 키를 해석하지 않는다). 추가이므로 `api_version`은 유지한다. [이벤트 목록](../../docs/reference/event-catalog.md).

## [0.14.1] - 2026-11-26

### Changed

- 창 범위 plugin 팝업은 결속한 창이 닫히면 `PopupCloseReason::HostShutdown`으로 닫힌다. 릴리스된 plugin이 아는 기존 값이라 wire 형식은 그대로이고 `api_version`은 유지한다.

### Added

- 실행 중 팝업 선언과 열기를 추가했다. Tasty 0.14.1 host부터 처리하며, 이 크레이트 버전은 0.2.16 그대로다. plugin → host 메서드 `popup.declare`(`METHOD_POPUP_DECLARE`, params `PopupDeclareParams { popup_id, decl: PopupDeclSpec }`, 응답 빈 객체)와 `popup.show`(`METHOD_POPUP_SHOW`, params `PopupShowParams { popup_id, target: PopupShowTarget, context }`, 응답 `PopupShowResult { instance_id }`)다. `PopupDeclSpec`은 `scope_kind`·`size`만 필수인 부분 선언이고 host가 기본 선언 위에 준 필드만 덮는다. `target`은 필수이며 종류가 선언의 `scope_kind`와 같아야 한다. 지금 여는 대상은 `window { id }`·`focused_window`·`surface { id }`이고 창 범위 인스턴스는 그 창에만 그려진다. 같은 0.2.16인 Tasty 0.10.2~0.14.0 host는 두 메서드를 모르고 매니페스트의 `min_tasty_version`도 읽지 않고 무시하므로, 그 host에서 도는 plugin은 호출 실패를 처리하거나 팝업 호출을 건너뛰어야 한다. `min_tasty_version = "0.14.1"` 선언이 로드를 막는 것은 그 키를 판정하는 Tasty 0.14.1 이상 host뿐이다. 새 메서드 추가이므로 `api_version`은 유지한다. [design/systems/popup.md §plugin popup 의 실행 중 선언과 열기](../../docs/design/systems/popup.md#plugin-popup-의-실행-중-선언과-열기).

- 편집 결과 회신을 추가했다. `PluginEvent::Hello`에 `capabilities: Vec<String>`(기본값 빈 목록, 비면 직렬화 생략)을 더했고, 회신을 약속하는 플러그인은 `edit::CAPABILITY_EDIT_OUTCOME`(`"edit_outcome"`)을 넣는다. 호스트는 그 플러그인에만 입력 이벤트 `RawInputEventWire::EditRequest { edit_id, edit }`(`edit`은 `EditRequestWire`: `copy` | `cut` | `paste` | `paste_text { text }`, 모르는 동작은 `Unknown`)를 보내고, 플러그인은 요청마다 `PluginEvent::EditOutcome { target, edit_id, result, copied }`를 한 번 보낸다. `result`는 `EditResultWire`(`acted` | `not_acted` | `unknown`, 모르는 값은 `unknown`)다. Copy·Cut이 복사한 글자는 `copied`에 실리고 그 요청에 대해서는 `CopyText`를 따로 보내지 않는다. 기존 `Copy`·`Cut`·`Paste`·`PasteText` 이벤트는 그대로다. 구버전 SDK는 `EditRequest`를 `RawInputEventWire::Unknown`으로, 구버전 호스트는 `EditOutcome`을 `PluginEvent::Unknown`으로 읽고, `capabilities` 필드는 모르는 필드로 무시한다. 선택 필드와 변형 추가이므로 `api_version`은 유지한다. [플러그인 개발 — 편집 결과 회신](../../docs/dev-guide/plugin-development.md#편집-결과-회신).

- `task_turn::ATTEMPT_MARKER_PREFIX`(`"[tasty-task-attempt:"`)를 추가했다. 호스트가 agent task 지시 끝에 붙이는 회차 표지의 앞부분이고, provider 플러그인이 프롬프트에서 이 앞부분으로 회차 토큰을 찾는다. 플러그인이 각자 두던 사본을 계약 크레이트로 옮겼고 값은 그대로다. wire 형식 변경이 아니므로 `api_version`은 유지한다. [agent runner](../../docs/dev-guide/agent-runner.md).

- `bed_focus::BED_FOCUSED_PROPERTY`(`"--tasty-bed-focused"`)를 추가했다. 호스트가 바탕 포커스 상태인 동안 문서 `:root`에 정의하는 CSS 속성 이름이다. 호스트와 바탕 kind 페이지가 각자 사본을 두던 값을 계약 크레이트로 옮겼고 값은 그대로다. wire 형식 변경이 아니므로 `api_version`은 유지한다. [WebView §바탕 포커스 상태](../../docs/design/systems/webview.md#바탕-포커스-상태).

- `PluginRequest`에 `dropped_requests: u64`를 추가했다. 호스트 요청 큐가 포화되면 기다리지 않고 요청을 버리며, 다음으로 큐에 넣는 요청에 그 수를 전달한다. 기본값은 0이고, 0이면 직렬화에서 생략한다. 알 수 없는 필드는 기본 Serde 동작으로 무시된다. 선택 필드 추가이므로 `api_version`은 유지한다. [IPC 서버](../../docs/architecture/ipc-server.md).

  SDK는 `Plugin::on_host_dropped_requests` 콜백과 `HostHandle::dropped_by_host()` 조회, `warn` 로그로 이 수를 알린다. 콜백의 기본 구현은 아무것도 하지 않는다.

- `IpcCallResult`에 `error_code: Option<i32>`를 추가해 `ipc.result`로 JSON-RPC 오류 코드도 전달한다. 호출자는 메시지 문자열뿐 아니라 코드로 실패를 구분할 수 있다. 필드가 없는 구버전 호스트의 응답은 `None`으로 읽는다. 선택 필드 추가이므로 `api_version`은 유지한다. [CLI / IPC API 규약 — 명명 + 안정성](../../docs/dev-guide/api-conventions.md).

- `PluginEvent::BannerInvalidated { instance_id }`를 추가했다. `PopupInvalidated`와 같은 방식으로 배너의 다음 렌더링을 요청한다. SDK가 egui의 `viewport_output`에서 받은 재렌더 요청을 호스트에 전달할 때 사용한다. `#[serde(other)]`가 있는 구버전 호스트는 `PluginEvent::Unknown`으로 읽어 무시한다. 변형 추가이며 `api_version`은 유지한다.

- `RawInputEventWire::PasteText { text }`와 `RawInputEventWire::Cut`을 추가했다. `PasteText`는 호스트가 OS 클립보드에서 읽은 붙여넣기 텍스트를 나르고, SDK는 `egui::Event::Paste(text)`로 바꿔 포커스된 `TextEdit`에 넣는다. `Cut`은 잘라내기 요청이며 SDK는 `egui::Event::Cut`으로 바꾼다. 기존 `Paste`는 내용 없는 형식 붙여넣기 신호로 그대로 둔다. `#[serde(other)]`가 있는 구버전 SDK는 두 이벤트를 `RawInputEventWire::Unknown`으로 읽어 버린다. 변형 추가이며 `api_version`은 유지한다.

- `PluginEvent::CopyText { target, text }`와 대상 `CopyTargetWire`(`Surface { surface_id }` | `Popup { instance_id }`)를 추가했다. 플러그인의 egui가 복사·잘라내기로 만든 텍스트를 호스트에 알린다. 이 텍스트를 클립보드에 쓰는 일은 호스트 구현이 맡는다. 화면이 바뀌지 않아 프레임 알림이 생략돼도 이 알림은 나간다. `CopyTargetWire`도 `#[serde(other)] Unknown` fallback을 가지며 호스트는 모르는 대상의 결과를 버린다. 구버전 호스트는 `PluginEvent::Unknown`으로 읽어 무시한다. 변형 추가이며 `api_version`은 유지한다.

## [0.10.2] - 2026-08-29

### Added
- `PluginEvent::PopupInvalidated { instance_id }` — [`PluginEvent::SurfaceInvalidated`]의 egui-mesh popup 대응. plugin이 out-of-band로(egui `viewport_output`의 self-repaint 요청 등) popup의 무입력 재-forward를 요청할 때 쓴다. `#[serde(other)]` fallback(`PluginEvent::Unknown`) 대상이라 구버전 host는 안전하게 무시한다. (additive, api_version 유지)
- `PluginEvent::SharedBufferReleased { id }` — plugin 이 자기 측 shared buffer 매핑을 폐기했음을 host 에 알리는 fire-and-forget 이벤트 (egui-mesh buffer 성장 재생성 시 SDK `ensure_buffer` 가 송신). host 는 대응 매핑을 해제한다 — 통지가 없으면 구세대 버퍼가 plugin 수명 내내 host 에 남는다 (soak s6 누수 조사에서 발견). 인스턴스 *닫힘* 경로는 host 가 frame 메타 기반으로 자체 해제하므로 이 이벤트는 생존 중 교체 전용.
- `PluginEvent::Unknown` (`#[serde(other)]` fallback) — 미지의 event kind 를 받아도 host 가 메시지 단위 파싱 실패 없이 무시하도록 하는 forward-compat 안전장치. 본 정책("새 enum variant 는 fallback 가능한 형태로만")의 구조적 이행이며, 이후 variant 추가가 additive 로 안전해진다. (구버전 host + 신버전 plugin 조합은 in-tree 재빌드 정책상 실사용 영향 없음)
- egui-mesh 텍스처 delta 체인 필드 (전부 optional + default — additive, api_version 유지):
  - `PluginEvent::PaintFrame` / `PopupPaintFrame` / `BannerPaintFrame` 에 `frame_seq: u64`(SDK 렌더 코어의 송신 frame 단조 시퀀스, shared buffer 재생성과 무관) + `full_textures: bool`(이 frame 의 textures_delta 가 plugin 의 전체 텍스처 상태를 full image 로 담음) 추가. host 는 `frame_seq == last + 1` 로 delta 체인 연속성을 검증하고, full frame 은 체인과 무관하게 수락한다.
  - `SurfaceSetContextParams` / `PopupSetContextParams` / `BannerSetContextParams` 에 `need_full_textures: bool` 추가 — host 가 텍스처 상태를 복구해야 할 때(신규 Renderer / 체인 단절) plugin SDK 에 전체 텍스처 상태의 full 재전송을 요청한다. SDK 는 이 플래그에서 출력 dedup 을 우회한다.
  - 구버전 plugin(필드 미송신)은 `frame_seq = 0` 으로 파싱돼 host 가 항상 체인 단절로 취급한다 — in-tree egui-mesh whitelist plugin 은 본체와 함께 재빌드되므로 실사용 영향 없음.
- IPC alias 정규화 layer — 옛 메서드 이름이 새 이름과 같은 핸들러로 라우팅된다.
- `AuthAck { ok, reason }` + `AuthAckEnvelope { auth_ack }` — plugin이 `AuthMessage` 송신 후 호스트로부터 받는 단일 노티. ok=true면 메인 루프 진입, ok=false면 즉시 거부. 메인 루프의 `PluginRequest`와 다른 envelope(`auth_ack` 키)로 파서가 분리된다. SDK 측에서 `PluginError::HandshakeRejected`/`HandshakeTimeout`으로 매핑됨. (additive, api_version 유지)
- `PluginEvent::PaintFrame` 에 `byte_len: u32`(optional + default 0, additive) 추가 — SharedBuffer 는 `size.next_power_of_two()` 로 할당돼 뒤쪽에 이전 frame 의 잔여 capacity 바이트가 남을 수 있다. 로컬(같은 프로세스) GPU 디코드는 self-terminating 파싱이라 이를 무시했지만, attach mesh mirror(host가 원본 mesh 바이트를 네트워크로 그대로 재중계하는 경로, [`docs/dev-guide/egui-mesh-channel.md` "attach mesh mirror 소비 경로"](../../docs/dev-guide/egui-mesh-channel.md#attach-mesh-mirror-소비-경로))는 정확한 payload 경계가 필요해 추가됐다. 구버전 plugin(필드 미송신)은 `0`으로 파싱되고, attach 쪽은 그 경우 버퍼 전체 capacity 를 fallback 으로 쓴다.

### Changed
- `surface.meta_set` / `meta_get` / `meta_unset` / `meta_list`이 `surface.meta.set` / `meta.get` / `meta.unset` / `meta.list`(점 표기)로 정규화됨. 핸들러/method_meta는 새 이름만 등록.

### Deprecated
- `surface.meta_set` / `surface.meta_get` / `surface.meta_unset` / `surface.meta_list` — 0.7 tag 직전에 alias가 제거된다. 새 호출자는 점 표기 사용.

### Removed
- `METHOD_SURFACE_LIFECYCLE = "surface.lifecycle"` + `SurfaceLifecycleParams` + `SurfaceLifecycleEvent` + `SurfaceCloseReason` — Event Bus 1.0 `surface.closed`로 일원화. 옛 매니페스트 `[[contributes.surface_observer]]`도 함께 제거. plugin은 `event_subscribe = ["surface.closed"]`로 마이그레이션. (api_version 유지 — 머지 전이라 baseline에는 추가된 적 없음)

### Fixed
- (없음)

## [api_version = 1, baseline] — 2026-05-12

baseline 시점의 schema를 기록한다. 이후 모든 변경은 `[Unreleased]`에 적은 뒤 릴리스 시 버전 헤더로 옮긴다.

> **호스트 결합**: tasty 본체 **0.7.0** (2026-06-04) 부터 `api_version = 1` 시리즈가 안정 선언된다. 이후 본 시리즈에서는 추가만 가능하며, schema break 는 `api_version = 2` 도입과 함께 별도 트랙으로 분리된다 ([`docs/dev-guide/api-conventions.md` "안정성 정책"](../../docs/dev-guide/api-conventions.md#안정성-정책)).

### 핵심 메시지

- `AuthMessage { plugin_id, token }` — 호스트 listener에 첫 줄로 송신
- `PluginEvent` — plugin → 호스트 알림 (`Hello`, `Log`, `IpcCall`, surface event 등)
- `PluginRequest { id, method, params }` — 호스트 → plugin 요청 (`ping`, `surface.*`, `command.invoke`, `ipc.invoke`, `ipc.result`, `shutdown`)
- `PluginResponse { id, result, error, error_code }` — plugin → 호스트 응답 (JSON-RPC 형식)
- `IpcCallResult { call_id, result, error }` — 호스트가 `ipc.result` 요청 안에 담아 plugin에 전달
- `IpcInvokeParams { method, params, caller_plugin_id }` — `ipc.invoke` 요청 본문

### UI 트리

- `UiNode` (텍스트/버튼/Tree/Splitter 등)
- `UiEvent` (사용자 입력 노티)
- `ButtonStyle`, `LabelStyle`, `SelectionMode`, `SplitDir`

### 메서드 상수

- `METHOD_PING` / `METHOD_SURFACE_CREATE` / `METHOD_SURFACE_EVENT` / `METHOD_SURFACE_RESTORE` / `METHOD_SURFACE_SNAPSHOT` / `METHOD_SURFACE_DESTROY` / `METHOD_COMMAND_INVOKE` / `METHOD_IPC_INVOKE` / `METHOD_IPC_RESULT` / `METHOD_SHUTDOWN`

이 baseline은 phase1 plugin extension 완료 시점의 schema에 해당한다.
