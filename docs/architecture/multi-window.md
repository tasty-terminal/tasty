# 멀티 윈도우 아키텍처

tasty 는 **단일 프로세스 · 메인 스레드 단일 winit 이벤트 루프**로 여러 OS 윈도우(모달 포함)를 돌린다. 창 스레드가 네이티브 이벤트를 기다리거나 창의 GPU 자원을 만들거나 화면을 제출하거나, 닫힐 때까지 돌아오지 않는 네이티브 메뉴·파일 드래그를 여는 동안에는 세션 스레드(`tasty-session-owner`, `src/app/native_owner.rs`)가 engine·journal·공유 서비스·플러그인 관리자·IPC 서버를 넘겨받아 요청과 출력을 처리하고, 창 콜백이 시작될 때 돌려준다. 소유자는 언제나 한 스레드다. `App`(winit `ApplicationHandler`)이 도메인·외부통신·GUI 세 부분을 합성한다.

## 구조

```text
App (프로세스 실행 조정; GUI에서는 winit ApplicationHandler)
├── services: AppServices       공유 저장소·registry·TaskService·port
├── state: AppState             boot/shutdown·요청 진행 값
├── hub: Hub                    IPC 서버·포트 파일
├── journal: JournalApplication journal worker와 완료·publication 조정
├── remote: Remote              GUI attach client·SSH 시도와 실제 연결 자원
├── engines: EngineRegistry     GUI engine의 단일 소유 표와 관계
│   └── EngineSession          CoreState + live/runtime/task/hook/remote/receipt
└── view: ViewRegistry          GUI View·active_modal·focused_view_id
    └── views: HashMap<WindowId, Box<dyn View>>
```

headless는 로컬 ViewRegistry나 attach client를 만들지 않는다. 실행 루프가 EngineSession을 소유하며 AppServices·journal·서버 attach를 사용한다.

`focused_view_id` 는 대상 없는 IPC 요청이 떨어지는 main 창이다. 창을 등록할 때는 그 창을 사용자가 만들었을 때만 옮긴다 — 에이전트가 만든 창은 옮기지 않는다([포커스 정책](../design/policies/focus.md#에이전트가-만든-창과-포커스), [포커스 정책 (운영 상세)](../design/policies/focus.md)).

모든 View는 하나의 `views` 맵에 보관한다. 모달도 별도 객체 집합으로 관리하지 않고 `active_modal`로 활성 View와 종류를 표시한다. 활성 모달의 원본은 이 필드 하나이며 창별 MainViewState에는 사본이 없다.

## View 트레잇 계층 (`src/view/`)

```text
View (sealed trait, : sealed::Sealed + std::any::Any)
├── ModalView         (supertrait)
│   ├── SettingsView   (설정 모달)
│   ├── SetupWizardView (다시 연 설정 마법사 모달)
│   ├── QuitView       (종료 확인 모달)
│   ├── PluginsView    (plugin 매니저 모달)
│   └── AccountsView   (계정 모달)
└── (그 외 — View + sealed::Sealed 직접 구현)
    ├── MainView       (터미널 호스트 — 워크스페이스/페인/탭/서피스)
    └── PresetView     (프리셋 편집기, modeless)
```

- **`View`**: 공통 인터페이스. `sealed::Sealed` supertrait 으로 크레이트 외부 구현 차단. `Any` 로 downcast.
- **`ModalView`**: 모달 계열의 default 동작 marker(`shown`/`set_shown`/`reveal_after_first_render`/`on_escape`). 그 외 구현체(`MainView`/`PresetView`)는 `View` + `sealed::Sealed` 를 직접 구현한다.
- **`ViewBase`**: 모든 구현체가 `pub base: ViewBase` 로 합성하는 공통 필드(gpu·winit·dirty·modifiers·focused·close_requested).

> 용어: 여기서 "윈도우"는 winit OS-level 윈도우다. Workspace·Pane·Tab·Surface 도메인 계층과 구분한다 — [구조 계층](../concepts/hierarchy.md).

## 창 역할

MainView는 역할(`WindowRole`, `src/view/main/role.rs`)을 하나 갖는다. `Main`은 메인 창, `Display`는 디스플레이 윈도우다. 디스플레이 윈도우도 MainView를 그대로 쓰고 역할만 다르다. 창을 만들 때 영속 레이아웃의 종류로 역할을 정한다. `window.list`와 `view.list`의 `kind`는 `main` 또는 `display`다. 디스플레이 창에는 `display_id`와 워크스페이스 하나가 있고 Bay가 없다. 메인 창의 `display_id`는 null이다. 사용자는 도구 메뉴·단축키·탭 메뉴로 새 디스플레이를 열고 목록 팝업에서 보관한 레이아웃을 다시 열거나 지운다(`src/app/display/mod.rs`의 `Request`). 디버그 빌드에서는 로컬 IPC `debug.display.open`이 새 창을 열거나 `display_id`로 지정한 보관 레이아웃을 열고, `debug.display.kept`가 상태와 요약을 반환하며, `debug.display.delete`가 보관된 항목을 지운다. 창은 `window.close`로 닫는다. 플러그인이 선언해 연 창(`src/app/plugins/plugin_windows.rs`)도 MainView를 쓰며 보관·복원하지 않는다([플러그인 창](../dev-guide/plugin-development.md#플러그인-창)). 모달·preset 창은 역할이 없다(`View::window_role`이 `None`).

창을 고르거나 세는 자리는 범위(`RoleScope`)를 밝힌다. MainView를 빌려 그 창 자신에게 일을 하는 자리(그리기·입력·그 창의 토스트)는 역할과 관계없다.

- **메인 창만**(`RoleScope::MainOnly`): `App::main_window_count`, 마지막 창을 닫을 때 park할지(`close_self_requesting_window`, 마지막 메인 창만 park), 대상 없는 스크린샷의 기본 창.
- **작업 공간 창 전부**(`RoleScope::Workspace`): `App::workspace_window_count`. 대상 없는 IPC 요청이 여러 창 중 하나를 골라야 하는지(GUI 경로와 native owner 경로)가 이 셈을 쓴다. 여러 창 가운데 하나를 찾는 자리(클립보드 전달 창, WebView를 가진 창, 결과를 받을 창 등)는 `View::main_in(RoleScope::Workspace)`로 고른다.
- **닫은 뒤 남는 창**: `App::remaining_workspace_windows_after_close(target)`는 대상과 함께 닫히는 창을 뺀 작업 공간 창 수다. 함께 닫히는 창은 대상에 연결된 디스플레이 창(`linked_windows`)과 닫히는 창이 주인인 플러그인 창이며, 이어서 닫히는 창까지 따라간다(`App::windows_closing_with`). 주인이 없는 플러그인 창은 남는 창으로 센다. 닫기 전에 계산한다. 닫기 버튼·OS 닫기·halt 중 닫기는 이 값이 0이면 종료 흐름으로 가고, IPC `window.close`는 거절한다(`App::close_keeps_a_workspace_window`). 단 halt 중이 아닐 때 사용자가 플러그인 창을 닫으면 이 값과 관계없이 종료 흐름으로 가지 않는다(`App::request_close_window`). 그 창이 주인인 플러그인 창은 함께 닫힌다. IPC `window.close`와 halt 중 닫기에는 이 예외가 없다. 이 판정은 창 맵에 있는 창의 닫기 요청에만 적용된다. 이미 닫힌 창의 요청은 셈을 하기 전에 버린다(`App::close_request_targets_an_open_window`).
- 안내·설정 결과 토스트·트레이 Show의 대상은 포커스 창이 작업 공간 창이면 그 창, 아니면 첫 메인 창이다(`role::focused_or_first_main`). 포커스 창이 닫히면 포커스는 메인 창 먼저, 없으면 다른 작업 공간 창으로 간다(`role::focus_after_close`).

## 윈도우 전환

일반 메인 윈도우는 단축키로 서로 오간다. 역할이 `Main`이고 플러그인이 연 창이 아닌 창만 참가한다(`App::is_ordinary_main_window`). 디스플레이 윈도우·플러그인 창·설정·preset 창은 출발지도 목적지도 되지 않는다.

- **순환**: 다음·이전은 창을 만든 순서로 돌고 끝에서 이어진다. 순서는 `EngineId`의 발급 순서다. 포커스나 번호가 바뀌어도, 창을 보관했다가 다시 열어도 같다. 번호가 없는 창도 돈다.
- **번호**: 사용자가 탭 우클릭 메뉴의 "윈도우 번호"에서 1~9나 미지정을 고른다. 새 창은 미지정이고 자동으로 매기거나 당기지 않는다. 다른 메인 윈도우가 쓰는 번호는 메뉴에서 꺼져 있고, 그 사이 겹치면 `App::set_window_switch_number`가 값을 바꾸지 않고 토스트로 알린다. 창이 닫히거나 번호를 해제하면 다시 쓸 수 있다.
- **번호의 수명**: 번호는 그 창의 `MainViewState`에만 있다. 설정과 레이아웃에 저장하지 않으므로 설정 가져오기가 바꾸지 않고, 프로세스를 다시 시작하면 미지정이다. 보관한 창은 번호를 지키며, 그동안 다른 창에 그 번호를 지정할 수 없다. 보관한 창으로는 전환하지 않는다.
- **판정과 실행**: App이 루프 회차마다 각 창에 목록(`Roster`, `src/state/main_window_switch.rs`)을 채운다. 키를 받은 창은 목록으로 대상과 소비 여부를 바로 정하고 `AppEvent::FocusMainWindow`를 보낸다. App은 모달이 없고 대상이 같은 세션의 창으로 열려 있을 때만 최소화를 풀고 OS에 포커스를 요청한다(`App::focus_main_window`).
- **포커스**: 내부 포커스(`focused_view_id`)는 OS가 `Focused`를 보낼 때 옮긴다. 요청이 실패하면 그대로다. 네이티브 Wayland에서는 컴포지터가 포커스 요청을 받아들이지 않을 수 있고, 최소화한 창을 풀 수 없다.

IPC와 CLI에는 이 전환을 두지 않는다([포커스 정책](../design/policies/focus.md)).

## 모달 (Modal modality)

설정, 설정 마법사, 플러그인, 계정, 종료 확인 중 프로세스 전역에서 하나만 열린다. 도구 메뉴에서 다시 연 마법사의 debug 종류 이름은 `setup_wizard`다. [첫 실행 마법사](boot-sequence.md)는 메인 창을 만들기 전에 열리므로 모달로 등록하지 않는다.

- Modal View 가 열리면 `set_active_modal` 로 ID·종류를 세우고, 닫히면 `take_active_modal` 로 비운다(`src/app/modal.rs`).
- 이벤트 디스패처는 다른 modeless View 에 `modal_active: true` 를 전달하고, 각 View 의 입력 핸들러가 이때 입력을 차단한다(Resized/RedrawRequested/ModifiersChanged/Focused 만 허용).
- 모달도 같은 `views` 맵에 있어 단일 이벤트 디스패처가 전부 처리한다.

## engine registry와 parked — PTY 생존

App이 가진 모든 engine은 `App.engines`(`EngineRegistry`, `src/app/engine_registry.rs`)에 있다. engine(`EngineSession`, `src/runtime/engine/engine_session.rs`)은 루트 하나가 값으로 소유한다. 루트는 창·parked·pending·retiring 넷이고, 세션 없이 채택 프로세스만 드는 `unreturned` 루트가 하나 더 있다. 창을 열거나 닫으면 세션이 다른 루트로 옮겨 간다. 실행 세션을 소유하는 `SessionRoots`와 UI 스레드에 남는 `ViewBindings`는 수명을 구분한다. 포커스 핸들은 윈도우 ID로, 보관된 화면 자료는 엔진 ID로 연결하며, 엔진 열거와 복원 순서는 실행 루트가 정한다. engine id → 루트는 `root_of` 색인 한 번으로 찾는다.

- **창**: 창 루트가 engine을 소유한다. 창 ID에서 engine id로 가는 별도 맵은 없다. MainView는 engine을 소유하지 않고 id도 들지 않는다. App이 창 ID로 창 루트의 engine을 찾아 View에 넘긴다(`ViewCtx.engine`, 창 루프의 `window_pairs`, 창 ID 접근의 `window_pair`).
- **parked**: 창이 없는 engine과 창을 다시 만들 때 쓸 MainViewState. 보관 순서를 유지한다. 모든 윈도우가 닫혀도 PTY 세션을 잃지 않는 근거다. 윈도우가 0개여도 프로세스(트레이)는 살아 있을 수 있다 — [system-tray 정책](../design/policies/system-tray.md).
- **임시(pending)**: 창에 배정되기 전의 engine 하나. 부팅과 새 창 생성이 이 관계를 거쳐 창에 붙인다.
- **retiring**: 창과 분리됐지만 저장·확정 retirement·실제 자원 회수가 남은 owner. Discard/Preserve 이후 Releasing 상태에서도 같은 retiring 루트에 남는다.
- **unreturned**: 회수가 끝난 세션에서 꺼낸, 원 standalone 등록으로 돌아가지 못한 채택 프로세스를 App이 끝날 때까지 드는 루트. engine을 소유하지 않아 workspace 자식이 없고, 회수가 끝난 engine id는 어느 루트도 가리키지 않는다.

한 engine은 창·parked·pending·retiring 루트 중 정확히 하나에 속한다. 전체 owner 순회(`all_sessions`)는 retiring까지 포함하고, 세션이 루트 사이를 옮겨도 순서가 바뀌지 않는다. 포커스된 창이 없을 때 플러그인 실패 알림은 창 engine을 먼저 고른다(`window_first_session_mut`). 창 전이는 세션을 루트 사이로 옮긴다.

`EngineSession`은 `CoreState`와 `LiveDomainState`·`EngineRuntime`, engine별 `HookRuntimeState`·`TaskScope`·`ObserverRouter`·`RemoteState`를 직접 소유한다.
`EngineRuntime`에는 Terminal/Pty 쌍의 단일 TerminalStore, child terminal 관계와 GUI의 readonly Terminal 사본이 있다.
park/unpark는 이 객체나 작업 대기 허브를 교체하지 않는다. 창의 사용자 선택·viewport는 MainViewState에 남는다.
headless도 같은 Session을 지역 변수로 소유하며 로컬 View를 만들지 않는다.

View는 `EngineRead`(`src/runtime/engine/engine_read.rs`)를 받는다. 실행 adapter는 `EngineMut`/`EngineRef`(`src/runtime/engine/engine_access.rs`)로 필요한 원본을 나눠 빌린다.
이 대여 타입들은 참조만 가지며 engine id·창 관계·종료 책임은 없다. 구조만 필요한 함수는 `CoreState`를 그대로 받는다.
Core에 상위 `EngineSession` 전체를 전달하지 않는다. Terminal 읽기는 기존 내용 잠금과 snapshot/tap 경계를 유지한다.

생성 조립은 `src/runtime/engine/engine_session/bootstrap.rs`가 담당한다. 설정·슬롯·registry·child 관계 읽기와 기본 shell 생성은
기존 시작 조건을 따른다. Session Drop은 hook·task·observer를 Terminal보다 먼저 정리하고, observer는 남은 worker를 join한다.
TaskScope Drop은 task 취소나 OS 자식 종료를 새로 요청하지 않는다. Terminal과 Pty는 store의 같은 항목에서 각각 소유하며 standalone에서도 Pty가 child kill/wait를 맡는다.
순수 journal replay와 외부 materialization은 분리돼 있다. 실제 종료·재시작 동작의 검증은 source 배치만으로 보장되지 않는다.

| 전이 | 동작 |
|------|------|
| 창 등록 | 임시 engine을 창 관계로 옮긴다(`register_window`). |
| park | 창 관계를 parked로 바꾸고 View 복원 자료(MainViewState)를 뒤에 붙인다. 마지막 창 닫기, macOS 최소화, GPU 오류가 쓴다. |
| unpark | 가장 먼저 보관한 메인 창의 parked engine이나 지정한 parked engine을 임시 관계로 옮긴다. 새 창이 이어받는다. |
| 은퇴 | 창 관계를 retiring으로 옮긴다. 보존 checkpoint 또는 stream retirement와 수락된 작업을 정리한 뒤 Releasing에서 원 runner·물리 자원 receipt를 기다린다. 완료한 owner만 제거한다. |

parked 상태에서도 engine은 살아 있으므로 레이아웃 슬롯 점유를 유지한다. 종료 때 저장은 창 engine과 parked engine을 한 번씩 본다. `App.engines`는 `App.view` 바로 뒤에 있어 프로세스 종료 때 모든 창 View가 먼저, 그 뒤 engine이 drop된다.

### engine 탐색

engine만 다루는 App의 순회는 `src/app/window_access.rs`의 `EngineScan`(읽기)·`EngineScanMut`(쓰기)를 거친다. 이 두 핸들은 `App::engines`/`App::engines_mut`로 얻고, 같은 함수에서 `App.services` 같은 다른 필드를 함께 빌려야 하면 `engines_mut!` 매크로로 `views`와 `engines` 필드만 빌린다. 창 View 작업(다시 그리기 표시, toast 등)이 함께 필요한 창 루프는 MainView와 그 engine을 쌍으로 주는 `window_pairs`를, 창 ID로 고른 접근(`find_main_with_surface`·`find_main_with_workspace` 등의 결과)은 `window_pair`를 쓴다. engine 기준 요청(`DispatchSource::Engine`)은 `resolve`가 MainViewState·engine과 창이 있으면 그 창의 `ViewBase`를 함께 돌려준다.

- 방문 순서는 창(`views` 순회 순서) → parked(보관 순서) → 임시 engine이다. 호출부가 필요한 관계만 고른다(`windowed_and_parked`, `windows_and_pending`, `primary` 등). 창 목록의 순서는 `HashMap` 순회 순서라 고정된 의미가 없다. 창 관계가 있어도 `views`에 View가 없으면 창 순회에 나오지 않는다.
- `EngineScan::all`은 창·parked·pending을 읽으며 retiring을 포함하지 않는다. 반면 `EngineRegistry::all_sessions`는 실제 owner 전체를 순회한다. 슬롯 점유·종료·미완 receipt를 다루는 코드는 후자를 사용한다. 탐색 API의 이름만으로 같은 집합이라고 가정하지 않는다.
- parked 보관과 복원은 `park`(뒤에 붙인다)·`unpark_first_main`(가장 먼저 보관한 메인 창 engine)·`unpark_engine`(지정한 engine)으로 한다.
- engine 은 생성할 때 받은 `EngineId` 를 관계가 바뀌어도 유지한다. engine 기준 요청과 특정 parked engine 은 보관 위치가 아니라 이 id 로 찾는다(`parked_session`, `DispatchSource::Engine`, attach mirror 출력 대상). 다른 engine 을 보관하거나 꺼내 위치가 바뀌어도 같은 engine 을 가리킨다.

engine의 존재 여부는 창 관계와 parked 관계를 함께 확인한다. 창이 없다는 이유만으로 원격 attach 세션을 끊으면 안 된다. mirror 이벤트도 parked engine에 적용하며 창을 복원하면 그 상태를 표시한다([원격 세션 수명](../features/remote-attach/index.md#창-없는-상태parked에서의-세션-수명), [Attach 메커니즘](../dev-guide/attach-behavior.md)).

### 창이 스스로 닫히는 자리 — `close_requested`

마지막 워크스페이스가 닫힌 MainView 는 `request_close()` 로 `ViewBase.close_requested` 만 세우고, App 이 그 플래그를 보고 창을 치운다(역할이 Main 인 마지막 창이면 파킹, 아니면 은퇴). **플래그는 세운 경로 안에서 소비한다** — 세운 채 이벤트 루프로 돌아가면 워크스페이스가 빈 창이 다음 창 이벤트를 받고, 그것이 `RedrawRequested` 면 렌더 경로가 active workspace 를 묻다 죽는다.

- **창 이벤트 경로**(winit 키 · 마우스 · redraw 안의 메뉴 continuation): `App::dispatch_window_event_to_view` 가 handler 직후 그 창을 치운다.
- **창 이벤트 밖의 App 경로**(`about_to_wait` 의 webview 포워딩 키 단축키 · 네이티브 메뉴 폴링): 그 App 함수가 MainView 를 부른 뒤 같은 함수 안에서 `App::close_self_requesting_windows` 를 부른다.

렌더 경로 쪽을 "빈 워크스페이스면 건너뛴다" 로 누그러뜨리지 않는다 — 그 창은 이미 닫혀야 할 창이고, 건너뛰어도 다음 IPC·입력 핸들러가 같은 전제로 active workspace 를 묻는다.

## 레이아웃 슬롯

슬롯을 가진 GUI engine은 한 **레이아웃 슬롯**에 연결되고, MainView는 연결돼 있는 동안 한 engine을 표시한다. parked·retiring처럼 창이 없는 owner도 회수가 끝날 때까지 슬롯을 유지한다. headless는 창 없이 engine 하나가 슬롯 하나를 잡는다. 각 EngineSession의 persistence/binding은 해당 슬롯(있는 경우)과 journal stream을 가리킨다. 창마다 워크스페이스 목록이 독립이라는 구조적 사실이 저장소까지 이어진 형태다 — 두 창이 같은 목록을 복제하거나 서로의 저장을 덮어쓰지 않는다.

**점유는 살아있는 engine 에서 파생된다.** 프로세스 내 실행 owner의 슬롯 점유를 위한 별도 레지스트리나 디스크 기록은 없다. 복원 원본인 DB manifest와 그 binding은 이 실행 중 점유 집합과 구별한다. 점유 집합은 sessions의 전체 owner에서 파생하며 창·parked·pending·retiring을 포함한다. 갓 만들어진 engine 은 창에 붙기 전까지 임시 관계에 머물기 때문에, 그 구간을 빠뜨리면 같은 슬롯이 두 번 배정된다. 따라서

- engine이 실제로 drop되면 그 슬롯은 그 순간 free 가 된다 — 해제 호출이 없으니 해제 누락도 없다.
- **parked engine 은 슬롯을 계속 쥔다.** 창이 없어도 engine 이 살아 있으므로 점유에 포함되고, 다시 창을 열 때 그 engine 이 같은 슬롯을 이어쓴다. 재배정했다면 남의 슬롯 파일을 덮어썼을 것이다.
- 프로세스가 죽으면 점유는 전부 사라진다 — 크래시가 슬롯을 영구 점유로 남기지 않는다.

결정의 근거·대안·재검토 조건은 [포커스 정책 (운영 상세)](../design/policies/focus.md), 배정 규칙과 창 닫힘 정책의 현재 동작은 [layout-persistence](../features/layout-persistence/index.md).

## 윈도우 간 GPU·통신

- 각 View는 자기 wgpu surface, 파이프라인, 글리프 아틀라스와 egui 컨텍스트를 가진다(`ViewBase.gpu`). surface 형식과 표시 방식도 창마다 고른다. wgpu instance와 첫 창의 surface로 고른 adapter는 `App`이 한 번 만들어 나눠 쓴다.
- wgpu device와 queue는 열린 창들이 나눠 쓴다(`src/gfx/gpu/shared_device.rs`). 첫 창, 새 창, 설정·마법사·종료 확인 모달, 플러그인 창이 모두 같은 길로 받는다. device 생성은 드라이버가 돌려줄 때까지 창 스레드를 세우므로, 쓰고 있는 device가 있으면 새 창은 만들지 않고 받는다.
  - 소유자는 창이다. `App`은 약한 참조만 가지므로 마지막 창이 닫히면 device와 그 메모리를 돌려주고, 다음 창이 새로 만든다.
  - 창을 닫으면 그 창의 버퍼와 텍스처를 놓은 뒤 빈 제출로 끝난 제출의 자원을 한 번 거둔다. 닫을 때 GPU가 아직 끝내지 않은 제출의 자원은 다음 제출이나 회수 때 돌아온다. Vulkan은 surface를 놓을 때 device가 유휴가 되기를 기다리므로 닫는 즉시 돌아온다.
  - 창의 surface를 구성하거나 크기를 바꾸거나 놓을 때 그 device의 앞선 제출이 끝나기를 기다린다. device가 하나이므로 다른 창의 제출도 기다린다.
  - device를 분실하면 그 device를 쓰던 모든 창이 새 device 하나로 옮겨 다시 그린다. 새로 여는 창도 그 device를 받는다. 절차는 [GPU 렌더링 §device 분실](../dev-guide/gpu-rendering.md#device-분실)에 있다.
  - device가 오류를 보고하면 창을 모두 닫고 engine을 보관했다가 새 device로 다시 연다. 절차는 [GPU 렌더링 §GPU 오류와 창 다시 열기](../dev-guide/gpu-rendering.md#gpu-오류와-창-다시-열기)에 있다.
  - surface 구성은 창 스레드에서 한다. 창마다 필요하고, 크기를 바꿀 때 창 스레드에서 하는 작업과 같다.
- 윈도우 간 직접 통신 없음 — 모두 도메인(Core)·Intent 큐를 경유.

## 단일 프로세스 · 단일 이벤트 루프 근거

| 관점 | 근거 |
|------|------|
| 상태 접근 | engine을 가진 스레드(창 스레드 또는 세션 스레드) 하나가 engine을 대여하고 공유 서비스는 필요한 Arc/Mutex를 사용한다. 창끼리 구조 사본을 동기화하는 IPC는 없다 |
| GPU 리소스 | wgpu adapter·device·queue를 창끼리 나눠 쓴다 |
| winit 호환 | winit 은 프로세스당 이벤트 루프 1개를 전제 |
| 크래시 격리 | 셸은 이미 별도 OS 프로세스(PTY) — 셸 크래시가 tasty 로 전파 안 됨 |
| 리소스 방어 | 스크롤백 상한 + PTY 읽기 채널 버퍼 제한 |

플러그인은 별도 프로세스로 실행한다. 설치한 플러그인은 권한 없이 플러그인에 연 호스트 API를 호출하며, OS 자원 접근을 격리하는 샌드박스도 없다([호스트 호출 계약](../dev-guide/plugin-permissions.md#호출자별-판정)).

## 관련

- [아키텍처 개요](index.md) — headless `gui` feature 분리
- [input-layer](input-layer.md) — 윈도우 내부 마우스 입력 계층
- [concepts/hierarchy](../concepts/hierarchy.md) — Workspace·Pane·Tab·Surface 도메인 계층
- [포커스 정책 (운영 상세)](../design/policies/focus.md) — 레이아웃 슬롯 점유 모델의 근거·대안
- [features/layout-persistence](../features/layout-persistence/index.md) — 슬롯 배정·저장·복원의 현재 동작
