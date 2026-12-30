# 포커스 정책 (운영 상세)

포커스는 사용자가 보고 입력하는 창·워크스페이스·pane·탭·surface를 나타낸다. 에이전트의 IPC/CLI 요청은 이를 바꾸지 않으며 release에는 포커스 변경 API가 없다. 이유는 [사용자 통제와 데이터 원칙](../../principles/control-and-data.md#사용자에이전트원격-사용자), 계층 용어는 [구조 계층](../../concepts/hierarchy.md)을 따른다.

## 계층

```
App
└── ViewRegistry (여러 View, HashMap<WindowId, …>)
    ├── ModalView    — 활성 시 모든 입력 독점 (앱 전역 최대 1개)
    └── 그 외 (MainView / PresetView 등) — Modal 없을 때 OS 네이티브 포커스
        └── Pane / Surface — View 내부 포커스
```

각 MainView의 EngineSession은 EngineRegistry의 창 루트가 소유한다. Engine은 프로세스나 OS 창과 같은 뜻이 아니며 View 없이도 살아 있을 수 있다.

## Modal 포커스 차단

앱(ViewRegistry)이 활성 모달의 ID·종류를 `active_modal` 하나로 보유하고 `active_modal_id()` 로 ID를 읽는다.

- **Modal 없음**(`active_modal_id() == None`): 각 View 는 OS 네이티브 포커스를 따른다. View 들은 독립적으로 포커스를 받고(z-order 독립), 사이에 다른 앱 창이 있을 수 있다.
- **Modal 있음**(`active_modal_id() == Some(id)`): 이벤트 디스패처가 각 View 에 `modal_active: bool` 을 전달한다. Modal 이 아닌 View 는 입력 이벤트를 무시하고(`Resized`/`RedrawRequested`/`ScaleFactorChanged`/`ModifiersChanged`/`Focused` 만 통과), Modal View 만 `modal_active: false` 로 받아 정상 동작한다. Modal 을 닫으면 기존 포커스로 자연 복귀한다.

| 상태 | 구현체 | 동작 |
|----------|--------|------|
| Modal | `SettingsView` · `SetupWizardView` · `PluginsView` · `AccountsView` · `QuitView` (`ModalView`) | 전체 입력 차단, 닫기 전까지 다른 조작 불가 |
| Modeless | `MainView` · `PresetView` (`View` + `sealed::Sealed` 직접 구현) | 독립 포커스, 다른 윈도우와 공존 |

**OS 네이티브 윈도우 비활성화(Win32 `EnableWindow` 등)는 쓰지 않는다** — 플랫폼별 동작 차이로 크로스플랫폼 일관성이 깨진다. 앱 레벨 `modal_active` 게이트로 처리한다.

## 메인 윈도우 전환

사용자는 단축키로 다른 일반 메인 윈도우에 포커스를 옮긴다. 두 창의 워크스페이스·탭·surface 선택은 바뀌지 않는다. 모달이 열려 있으면 옮기지 않는다. 앱은 OS에 포커스를 요청하기만 하고, 내부 포커스는 OS가 창에 포커스를 줬을 때 바뀐다. 이 동작은 사용자 입력에만 있고 IPC·CLI에는 없다. 대상과 순서는 [윈도우 전환](../../architecture/multi-window.md#윈도우-전환)에 있다.

## View 내부 포커스

Modal/View 레벨과 별개로, 각 View 내부에서 Pane 간·Surface 간 포커스 이동과 탭 전환이 일어난다 (단축키/클릭). 단축키는 [`KeybindingSettings`](key-mapping.md) — 하드코딩 아님. 이 내부 포커스는 그 View 가 OS 포커스를 갖고 Modal 이 비활성일 때만 동작한다.

MainView 의 키 입력은 창의 포커스 노드(무대·팝업·복원 안내·주소 띠·튜토리얼·surface)에서 시작해 engine 쪽으로 오른다. 포커스 노드가 쓰지 않는 키는 그 노드가 붙은 범위와 그 위 level의 단축키로 가고, 덮는 팝업에 덮인 범위의 단축키는 돌지 않는다. 규칙은 [입력 계층의 키 입력 경로](../../architecture/input-layer.md#키-입력-경로)에 있다.

창은 현재 포커스 위치와 그 인스턴스의 노드 키를 함께 보관한다. IME 조합은 첫 글자가 든 preedit를 받은 노드에서 시작한다. 조합 중 다른 곳에 포커스를 줘도 열려 있고 입력 가능한 원래 팝업이 후속 preedit와 확정을 받는다. 호스트 입력칸은 조합 중이던 선택 범위에 확정 문자열을 넣고, 플러그인 팝업은 해당 인스턴스에서 IME 사건을 받는다. 원래 팝업이 닫히거나 가려지면 늦은 확정은 버린다. 키를 누른 뒤 포커스가 옮겨가면 그 누름에 대응하는 뗌도 원래 팝업으로 간다.

탭바를 기본 버튼으로 클릭하면 해당 pane으로 포커스를 옮긴다. 탭 자체뿐 아니라 빈 영역(탭 없는 자리와 오른쪽 끝의 비워 둔 두 칸)·스크롤 화살표·추가 버튼도 포함한다. 빈 영역에서는 탭을 바꾸지 않고 pane 포커스만 옮긴다.

HTML 탭의 lock 표지(스크립트 차단 안내를 닫은 뒤 탭 제목 뒤에 남는 자물쇠) 클릭은 예외다. 안내만 다시 띄우고 pane 포커스와 활성 탭을 바꾸지 않는다. 비활성 탭의 lock을 눌러도 그 탭으로 전환하지 않는다.

pane·surface 분할선 hit 띠를 좌클릭하면 포커스를 옮기지 않고 분할선 드래그를 시작한다. 비활성 surface 쪽 띠도 같다. 판정 순서는 [입력 계층](../../architecture/input-layer.md)에 있다.

우클릭 메뉴는 `pane_id`·`tab_index`로 대상을 전달하므로 포커스를 옮기지 않는다. 이 동작은 사용자가 GUI에서 직접 클릭한 결과이며, 에이전트가 포커스를 바꾸지 못하게 하는 IPC 규칙과는 별개다.

구현은 `src/adapters/ui/chrome/tab_bar.rs`의 `TabBarAction::focus_target_pane`과 `src/adapters/ui/chrome/tab_bar/apply.rs`의 `apply_tab_bar_actions`에 있다.

## 사용자 입력 명령의 대상 결속

사용자 입력 명령은 입력 시점의 대상으로 실행한다. 키 입력·명령 팔레트 Enter·native WebView가 넘긴 키에서
workspace·pane·탭·surface(생성 대기 초안이면 그 초안)를 정해 명령 대상 값(`CommandTarget`)으로 넘기고, 실행하는
쪽은 그 id로 대상을 찾으며 navigation의 포커스를 다시 읽지 않는다. 팔레트는 팝업이 닫힌 뒤 실행하므로 Enter와
실행 사이에 포커스가 바뀔 수 있고, WebView 키는 모델 포커스가 클릭에만 따라가므로 받은 surface와 모델 포커스가
다를 수 있다. 실행 전에 대상이 사라졌으면 다른 대상으로 넘기지 않고 info 로그만 남긴다. 초안이 대상일 때의
처리는 [attach 동작](../../dev-guide/attach-behavior.md), WebView 키의 단계는 [키 매핑](key-mapping.md)에 있다.

구조 요청(intent)도 같다. 분할·새 탭·닫은 항목 되살리기·새 workspace는 입력 때 정한 pane·surface id와 cwd 원본
surface를 싣고, 요청을 처리할 때 그 id로만 대상을 찾는다. plugin surface
열기(도구 메뉴·명령 팔레트·명령 단축키)는 입력 때 대상 surface가 있던 pane이 대상이고 cwd 원본도 그 surface다.
팔레트는 Enter 때 정한 pane·cwd 원본을 App의 처리 큐에 그대로 싣는다. 처리할 때는 대상이 살아 있는지와 생성 대기
초안이 아직 기다리는지만 본다. 열 pane이 사라졌으면 대상 surface가 살아 있어도 다른 pane으로 바꾸지 않고 실행·알림을
모두 생략한다. cwd 상속은 입력 때 정한 surface의 cwd를 처리할 때 읽는다. 입력 때 cwd 값을 담지 않으므로
입력 뒤 그 surface의 cwd가 바뀌었으면 바뀐 값을 쓴다. 그 surface가 사라졌으면 상속하지 않고 다른 surface로 바꿔
읽지 않는다. mirror로 넘기는 생성도 같아서, 넘기기 전에 원본이 사라졌으면 상속 안 함을 실어 보낸다. pane 메뉴의 새 탭(터미널·이미지·빈 탭 후속 markdown 프롬프트)과 HTML·이미지 파일
선택 새 탭도 메뉴를 고른 때 그 pane에서 선택된 surface를 원본으로 싣는다. 원본을 싣지 않는 요청은 처리할 때의
View 선택을 쓴다. 일부 IPC 호환 경로와 파일 열기 결과 탭(파일 경로로 열어 cwd를 상속하지 않는다)이 그렇다.

파일 열기 결과 탭도 입력이 정한 자리에 연다. 파일 열기 피커·끌어 놓기·터미널 로컬 링크는 입력 때의 pane에 열고,
원격에서 받은 파일은 받는 동안 어디로 옮겼든 새 로컬 workspace에 연다. origin 없이 탭을 여는 핸들러가 그 자리에 탭을
열 수 없으면(로컬 파일을 mirror에 여는 경우, 선택 pane이 없는 경우 등) 새 로컬 workspace를 만들어 연다. 사용자 요청만
그 workspace로 선택을 옮기고 에이전트 요청은 사용자 선택을 유지한다([파일 핸들러](../../features/file-handler/index.md#열-수-없는-자리)).

## CLI/IPC 포커스 독립 원칙

release IPC/CLI에는 사용자 포커스를 바꾸는 API가 없다.
요청은 대상 ID가 가리키는 engine에서 실행하고, 대상을 지정했는데 찾지 못하면 오류를 반환한다.
포커스된 창의 다른 대상으로 바꾸어 실행하지 않는다. 대상을 받지 않는 생성 요청이나 호환용 기본값은
아래 예외를 따르며, 명시 ID를 주는 방법을 우선한다.

### 목록 조회

창별 자원 목록은 모든 main·parked engine에서 모은다. `src/app/dispatch/list_global.rs`가 처리한다.
새 목록을 추가할 때 메서드 이름이 list로 끝나는지만 보지 말고 실제로 읽는 컬렉션과 대상 인자를 확인한다.
필터 인자는 대상 지정과 다르다. tree와 workspace.list는 같은 workspace 집합을 반환해야 한다.

| 자원 | 조회 방식 |
|---|---|
| workspace, pane, tab, surface, tree | 전체 engine 합산 |
| workspace.overview | 전체 engine의 workspace를 한 호출에서 합산 |
| PTY, output observer | 전체 engine 합산 |
| attach | 한 번의 engine 순회에서 surface·workspace 점유 배열을 함께 합산 |
| hook, global hook | 공유 ID 카운터로 ID를 보장한 뒤 합산 |
| notification | 전체 생성 ID 역순 최대 50개. 병합은 생성 ID 유지, UI·읽음·보존은 창별. notification.counts는 전 창 합, notification.read는 전 창에서 대상을 찾음 |
| approval | 창 생성 때 같은 approval_store Arc를 공유하므로 공유 목록 조회 |
| surface.file.list | 요청한 종류의 파일 화면을 모든 창에서 합산 |

합산한 active는 각 창의 활성 상태이므로 여러 개가 true일 수 있다.
일반 자원 ID는 IdGenerator의 engine 간 공유 카운터로 유일하게 만든다.
예외인 예약 카테고리 normal(ID 0)은 한 행으로 합친다. rename·delete·move 대상이 아니므로
창을 별도로 지정할 필요가 없다. count는 전 창 합, 위치는 고정값, collapsed는 모든 창에서 접혔을 때만 true다.

### 대상 해소

라우터는 surface·workspace·pane·tab·PTY·hook·global hook·output observer·preset source·split 대상을 해소한다.
같은 메서드의 핸들러와 같은 표현·우선순위로 읽는다. 예를 들어 split은 숫자 문자열을 먼저 해석하고
nickname은 메모리 저장소에서 해소한다. nickname 매핑은 창에 종속되지 않는다.
발신자 from_surface_id, 호출자 caller_surface_id, stream client ID는 대상 ID가 아니다.

명시한 대상이 없으면 무엇을 찾지 못했는지 오류를 반환한다. headless도 같은 검사를 수행한다.
headless의 사전 검사는 host 예약 prefix에 한정한다. plugin이 처리할 요청을 미리 거절하지 않기 위해서다.

순서 변경은 대상 ID와 목적지 to_index로 표현한다. tab.move는 pane_id와 탭 인덱스로 pane을 먼저 지정한다.
workspace.move·workspace_category.move의 옛 index-only 입력은 호환상 focused 창을 사용하지만,
ID와 옛 index를 동시에 주면 거절한다.

terminal.kill·release·respawn·broadcast·set_nickname의 parent 생략은 현재 engine에 parent가 정확히 하나일 때만 허용한다.
main 창이 둘 이상이면 engine 자체가 불분명하므로 --surface를 요구한다.
TASTY_SURFACE_ID는 호출자가 있는 surface이며 사용자 포커스와 다르다. CLI가 지원하는 --surface 기본값으로 사용할 수 있다.

### 검토 기준

활성 상태를 응답으로 조회하는 것은 허용한다. 요청 대상과 포커스는 별도로 취급한다.
생성·삭제에 내부적인 임시 focus 변경이 필요하면 원래 focus를 복원해야 한다.
새 대상 키는 ID 해석 경로에 등록하고, 대상이 아닌 키는 구체적인 사유와 함께 제외한다.

<a id="폴백으로-가는-메서드는-이름과-사유로-남는다"></a>

## 기본 라우팅을 사용하는 메서드

아래 표는 주인 창이 정해지지 않아도 답이 올바른 이유다.

| 분류 | 이유 |
|---|---|
| NotWindowOwned | 저장소가 창에 속하지 않음 |
| AggregatedList | 모든 engine의 목록을 합산함 |
| CreatesWithoutATarget | 새 대상을 생성함 |
| ScopedObservation | 창별 관측이며 응답에 소유 ID와 scope를 표시함 |
| TargetReadByDeserializer | serde 구조체가 대상을 읽어 단순 키 검사가 찾지 못함 |
| RoutedOutsideRequestTarget | 다른 단계에서 대상 해소 |
| DebugOnly | 사용자 조작 재현용 debug 기능 |
| PerWindowOpenDefect | 아직 해결되지 않은 창별 처리 문제 |

현재 명부의 PerWindowOpenDefect 항목은 없다. 이것이 모든 IPC 관측 문제의 해결을 뜻하지는 않는다.
system.info는 engine count/index를 유지하고 scope=engine, workspace_ids, active_workspace_id,
layout_slot을 함께 반환한다. window.list는 OS ID와 함께 이 값을 제공하고 전역 workspace 목록은 workspace.list가 담당한다.
버전은 프로세스 전역 값이다.

Git 조회는 창별 큐를 수집한 뒤 전역 attach 세션에서 local_surface_id를 찾는다.
따라서 큐 위치만 보고 조회 대상 오류라고 판단하지 않는다.
recent.query는 state.db의 공유 캐시에서 종류별 최근 항목 최대 10개를 읽으며 순서와 focus를 변경하지 않는다.
파일 열기는 명시 origin의 engine·pane을 비동기 완료와 picker 선택까지 유지하고,
대상이 사라졌으면 다른 창에 열지 않는다. 사용자 파일 열기와 에이전트 파일 열기의 선택 차이는 아래 절을 따른다.

<a id="라우팅-아래에도-층이-하나-더-있다--그-층은-대상을-안-고른다"></a>

## 핸들러의 활성 상태 조회

라우터가 창을 정한 뒤 핸들러도 그 창의 활성 상태를 읽을 수 있다. 응답·기본값·계측·알림에 사용하는 것과 명시한 요청 대상을 포커스로 바꾸는 것은 구분한다. `src/adapters/ipc/`와 plugin 호출 처리에서 사용하는 경우는 다음 여섯 부류다.

| 부류 | 하는 일 | 판정 |
|---|---|---|
| 보고 | 응답에 활성 상태를 싣는다(`"focused"` · `"active"` · `active_workspace`) | 위 "활성 상태 *조회* 는 허용" 그대로 |
| 기본값 채우기 | 대상은 인자로 지목됐고, **미지정 인자**만 포커스가 채운다(사용자 입력은 [대상 결속](#사용자-입력-명령의-대상-결속)대로 입력 때 정한 surface 의 cwd 를 쓴다) — 새 탭·split 의 cwd 상속(원격 attach 요청이 `inherit_cwd` 를 실으면 읽지 않는다), `surface_id`·`inherit_cwd` 를 안 실은 `workspace.create` 의 cwd 상속, `telemetry.record` 의 workspace, `approval.request` 의 workspace(단 `surface_id` 를 줬으면 그 surface 의 워크스페이스라 포커스를 안 읽는다) | 호출자가 명시하면 안 읽는다. 명시하지 않으면 같은 인자로 두 번 불러도 값이 다를 수 있다 |
| 계측 태그 | 공통 요청 게이트(`handler/gate.rs`)가 audit 귀속에 engine의 활성 workspace를 읽는다. telemetry는 같은 engine의 첫 workspace를 태그로 쓴다 | **판정에는 안 쓰인다** — 게이트가 빌린 engine의 관측 문맥이며, 요청이 작용한 대상이나 사용자의 포커스를 증명하지 않는다 |
| 알림 배치 | cap 임계·이상 탐지·승인 요청 알림이 활성 워크스페이스에 뜬다 | 사용자에게 보이라고 두는 자리라 에이전트 대상 결정이 아니다 |
| 명시한 포커스 대상 | plugin `popup.show` 의 `target` 이 `focused_window` 다. 요청 시점의 포커스 창으로 한 번 정한다 | 호출자가 대상 종류로 포커스를 골랐을 때만 읽는다. 포커스 창이 없으면 열지 않고 오류다. 대상을 생략한 기본값은 없다. 인스턴스는 그 창에만 그려진다 |
| 효과 scope | `debug.host_popup.open` 의 `workspace_scope` | debug 전용. 사용자 조작 재현이라 창 종속이 뜻 자체다 |

기본값에 활성 상태를 사용하는 요청은 인자를 생략하면 같은 호출도 결과가 달라질 수 있다. 재현 가능한 결과가 필요하면 인자를 명시한다. 요청이 대상을 지정했다면 기록도 그 대상에 귀속한다. 구체적인 예외와 이유는 이 문서을 따른다.

계측 태그의 workspace는 요청 대상이 아닐 수 있다. 따라서 이 필드만으로 해당 workspace에서 발생한 작업이라고 판단하지 않는다.

### 재는 명령

    # 테스트 전용 코드를 제외한 사본을 만든다(테스트에서도 같은 이름을 쓴다)
    cargo run -q -p tasty-doc-guards --bin strip-cfg-test -- \
        --blank-test-only-files <out> . src/adapters/ipc src/app
    # 다섯 포인터를 센다
    grep -rn 'focused_view_id\|active_workspace\|focused_pane\|active_tab\|focused_surface' <out>

    # 합산 집합의 소속 판정(docs/design/policies/focus.md) — 창 소유 컬렉션을 순회하는 핸들러를 뽑아
    # `src/app/dispatch/list_global.rs` 의 arm 과 대조한다. 대상 인자가 있는 것
    # (`surface_id` 등을 받는 것)은 라우터가 주인 창을 푸니 합산 대상이 아니다.
    grep -rn 'for ws in &engine.workspaces\|engine.workspaces.iter()' <out>/src/adapters/ipc
    grep -oE '"[a-z_.]+" =>' src/app/dispatch/list_global.rs

핸들러는 라우터가 정한 창 안에서 실행하므로 `focused_view_id`를 직접 읽는 곳이 0이어야 한다. 새 접근이 생기면 창 선택을 핸들러가 대신하고 있는지 확인한다.

`approval.request`의 기록은 명시 workspace_id, 지정 surface의 workspace, 활성 workspace 순서로 귀속한다.
외부 요청의 없는 surface는 라우터가 먼저 거절한다. 핸들러를 직접 부른 내부 경로는 같은 검사를 중복하지 않는다.
telemetry.record와 record_batch는 workspace_id를 생략하면 활성 workspace를 사용하므로 재현 가능한 기록에는 값을 명시한다.

비용 상한은 agent와 metric의 누적값이며 여러 workspace의 이벤트가 섞인다.
마지막 이벤트가 전체 비용의 소속이라고 볼 수 없어 자동 승인과 알림은 현재 활성 workspace를 사용한다.
영속 승인 기록까지 그 scope에 남는 한계가 있다. workspace별 상한 또는 신뢰할 수 있는 원인 surface가 생기면
이 귀속을 다시 정한다. audit의 활성 workspace 태그와 IPC telemetry의 첫 workspace 태그 역시 요청 대상의 증거가 아니다.

## 삭제로 인한 인덱스 이동에서도 포커스 대상은 보존된다

사용자가 보던 대상 자체가 사라졌을 때만 다른 대상으로 이동한다. 보지 않던 workspace·tab·pane을 닫아도 보고 있는 대상은 유지한다(이 문서).

세션 트리 노드의 선택 칸이 workspace ID(트리 뿌리), workspace별 pane ID, pane별 tab ID, tab별 surface ID를 든다. 쓰기는 `MainViewState.navigation`의 연산이 한다. 기존 응답의 index는 현재 구조에서 계산한다.

- 살아 있는 선택 ID는 앞쪽 항목 삭제나 재정렬로 바뀌지 않는다.
- 선택한 workspace·pane·탭·surface가 현재 부모에서 사라지면 이전 순서의 다음 생존 ID, 없으면 직전 생존 ID를 고른다. 여러 항목이 함께 삭제된 snapshot에도 같은 규칙을 쓴다.
- 이동은 원래 부모에서 삭제처럼 처리하고, 같은 부모 안의 재정렬은 살아 있는 선택을 유지한다. 분할은 첫 갈래부터 깊이 우선으로 센다. 연쇄 삭제 때는 가장 높은 사라진 계층의 형제를 택한 뒤 그 안의 첫 pane·첫 탭·첫 surface로 내려간다. 이때 대체 항목의 과거 선택은 복원하지 않는다. 구조 replace가 대상 B를 A로 대체했다면 그 결과의 ID 대응으로 B의 선택을 A에 연결한다.
- 이 보정은 origin과 무관하다. 사용자 생성 결과를 새로 선택하는 continuation과 삭제 보정은 별개다.
- category 복귀 기록은 workspace ID다. 조회할 때 현재 소속을 검사하고 없으면 카테고리의 첫 workspace를 고른다.
- 삭제된 pane의 탭바 offset, category 표시 자료, split hint는 결과 적용 시 회수한다.

Core의 결과 ID를 App의 공통 구조 adapter가 받아 navigation을 보정한다. 저널 구조 모델(`JournalModel`)은 선택을 담지 않고, 노드의 선택 칸은 구조 비교(digest) 밖이다. headless의 같은 ID 해소 알고리즘은 로컬 사용자 포커스가 아니라 명령 기본 문맥을 유지한다.

## 자기 자신 닫기 보호 (Self-Close Protection)

**명령으로 자신이 속한 리소스를 닫을 수 없다** — 에이전트가 target ID 를 잘못 지정해 자기 터미널을 종료하는 사고 방지.

- ID 지정 close(`close surface --surface <ID>` / `close pane --pane <ID>` / `close tab --tab <ID>`)에서 caller 자신이 속한 대상을 지정하면 거부한다.
- **자기 자신을 닫는 유일한 방법은 `tasty close self`** (`TASTY_SURFACE_ID` 로 자신을 식별, 해당 surface 만 닫음).
- 워크스페이스를 통째로 정리할 때는 `tasty close workspace --workspace <W>` 를 쓴다 — 안의 surface 를 하나씩 닫을 필요가 없다. 자기 자신 닫기 보호는 여기에도 걸린다: caller 의 surface 가 그 워크스페이스 안에 있으면 거부한다.

## 에이전트 닫기와 포커스

에이전트가 **사용자가 보고 있지 않은** 대상을 닫아도 사용자 화면은 움직이지 않는다.

- `workspace.close` 후 App이 navigation을 현재 구조와 대조한다. 선택 ID가 살아 있으면 유지하고 삭제된 선택만 보정한다. 새 제거 경로도 같은 결과 적용을 거친다.
- **활성 워크스페이스 자신을 닫을 때만** 이웃으로 이동한다.
- 에이전트가 닫은 것은 사용자의 "닫은 항목" 되돌리기 스택에 쌓이지 않는다. View의 `WorkspaceCloseOrigin`은 고정 ID의 Intent를 만드는 입력 표지다. App journal close admission이 원 Reply/Intent origin에서 `RetirementPlan.is_user_close`와 `remote_user_close`를 정하고, 확정된 계획을 undo·회수·완료 통지까지 유지한다. 원격 사용자 닫기는 undo를 허용하지만 로컬 plugin 이벤트의 User 이유로 바꾸지 않는다.
- 확정 workspace 닫기의 통지와 memory 정리는 origin에 따른 표시 정책과 구별한다. `ResourceRetirement`가 원 자원 receipt와 metadata 정리를 완료하고 App이 완료 통지를 해소한다. View는 선택·cache만 보정하며 새 제거 경로도 이 필수 정리를 우회하지 않는다([닫기 순서](../../architecture/close-sequence.md)).

### 파일 열기의 사용자 동작 판정

`FileDispatchOrigin`은 결과 탭 선택 여부와 후속 Intent의 출처를 정한다. 비동기 파일 식별이 끝날 때까지 이 값을 전달한다. plugin이 사용자 클릭을 IPC로 중계할 수 있으므로 IPC를 사용했다는 사실만으로 에이전트 요청이라고 판단하지 않는다.

- plugin이 `owner_popup_instance`를 보내면 호스트는 그 plugin이 팝업 소유자인지, 팝업이 포인터 버튼이나 키 누름으로 확정 입력을 받았는지 확인한다. 외부 IPC 호출자는 같은 값을 보내도 에이전트 요청이다.
- WebView 링크는 plugin이 통지받은 URL을 `user_navigation_url`로 보낸다. 호스트가 확인한 사용자 제스처이며, 현재 페이지를 소유 plugin이 작성했고, 그 plugin에 알린 마지막 탐색 시도일 때만 한 번 사용자 요청으로 인정한다. `file_picker.trigger`도 같은 필드와 규칙으로 피커를 사용자 요청으로 연다.
- `webview.set_url`은 에이전트도 호출할 수 있다. 에이전트가 작성한 페이지의 클릭은 사용자 요청으로 인정할 근거가 아니다. 페이지 작성자가 바뀐 뒤 늦게 도착한 탐색 이벤트의 구분은 아직 완전히 검증되지 않았다.
- 근거가 없는 plugin 중계 요청은 `Agent`다. macOS는 엔진 대신 WebView가 받은 OS 클릭으로 제스처를 정한다. Windows의 같은 문서 이동은 host 입력 경로가 본 OS 클릭과 페이지로 간 Enter·Space로 정한다([WebView 탐색](../systems/webview.md#탐색-상태와-실행-소유)). 에이전트 요청은 결과 탭을 선택하거나 파일 선택창·다운로드 확인창을 열지 않는다.

상세 조건과 한계는 [파일 열기 가이드](../../features/file-handler/index.md), 결정 이유는 [파일 핸들러 (File handler)](../../features/file-handler/index.md)에 있다.

workspace.close는 마지막 workspace, mirror workspace, hard 점유 surface가 포함된 workspace를 거절한다. 그 점유의 레이아웃 공유가 켜져 있으면 점유 때문에 거절하지 않는다.
호출자 자신을 포함한 대상도 자기 닫기 보호를 따른다. mirror는 attach 해제로 정리한다.
GUI 사용자가 mirror 카드에서 닫기를 고르면 서버 workspace 닫기로 forward하고, 연결 끊기는 로컬 mirror만 정리한다([원격 attach](../../features/remote-attach/index.md#mirror-닫기와-연결-끊기)).
GUI 창 종료는 window.close를 사용하되 headless에는 이 API가 없어 마지막 workspace를 닫을 수 없다.
확인용 force 플래그는 요구하지 않지만 되돌릴 수 없는 동작임을 도움말과 사용자 문서에 표시한다.
일부 점유 surface만 남기는 부분 workspace.close는 수행하지 않는다.

## 에이전트가 만든 창과 포커스

에이전트가 창을 만들어도 사용자가 보던 창은 그대로 focused 창이다.

- 창을 만든 주체는 `WindowRequestOrigin` **하나**가 정한다.
  - `User`: 부팅 첫 창 · 단축키 · 명령 팔레트 · CSD 버튼 · 트레이 · macOS dock.
  - `Agent`: IPC `window.create` / `view.create`. CLI `tasty new window` 와 hook 의
    `ipc_sequence` 도 여기로 온다.
  - 창 생성 실패를 누구에게 알릴지도 같은 값이 가른다. 새 경로도 이 값을 정해 넘긴다.
- `User` 창은 `focused_view_id` 를 새 창으로 옮긴다. `Agent` 창은 옮기지 않는다. 그래서 뒤이은
  대상 없는 요청(`tasty new workspace` 등)은 사용자가 보던 창에서 실행된다. 새 창에 워크스페이스를
  만들려면 그 창의 surface 를 `workspace.create` 의 `surface_id`(CLI `tasty new workspace --surface`)로
  지목한다 — `window_id` 는 창 자체를 다루는 요청(닫기 · 스크린샷 등)에만 쓴다
  ([CLI 크레이트 내부 구조 — 세 갈래 대칭](../../dev-guide/cli-structure.md)).
  그 `surface_id` 는 `cwd` 를 생략했을 때의 상속 원본도 정한다 — 지목했는데 그 창의 포커스 surface 를
  읽으면 결과가 사용자가 그 창에서 보는 탭에 좌우되기 때문이다
  ([CLI 크레이트 내부 구조 — 세 갈래 대칭](../../dev-guide/cli-structure.md)).
  - 예외: 가리키던 창이 없으면(main 창이 0 개였으면) 에이전트 창을 기본 대상으로 삼는다.
- 에이전트 창은 숨긴 채 만들어, 등록 뒤 사용자가 보던 창 **뒤에** 키 포커스 없이 보인다
  (`tasty_platform::window_stacking::show_behind`). OS 마다 할 수 있는 데까지다.
  - macOS · Windows: 사용자 창 바로 아래에 둔다. 키 포커스를 가져가지 않는다.
  - X11: 창 관리자에게 **요청한다** — `_NET_WM_USER_TIME = 0`(포커스를 주지 말라)과
    `_NET_RESTACK_WINDOW`(사용자 창 아래). 창 관리자가 무시하거나 "맨 아래" 로 다룰 수 있다.
    사용자 창을 트레이로 숨겼으면 restack 없이 보이기만 한다(숨긴 창을 형제로 가리키면 openbox 3.6.1이 죽는다).
    `_NET_WM_USER_TIME` 은 map 된 뒤 지운다 — 사용자가 나중에 그 창을 고를 때 걸림이 없게.
  - 네이티브 Wayland(`DISPLAY`가 없거나 X 연결에 실패한 경우, [선택 규칙](../systems/linux-display-backend.md#선택-규칙)): 할 수단이 없다. 컴포지터가 정한다.
  - 네이티브 호출이 실패하면 경고 뒤 winit 기본 경로로 보인다.
- 사용자가 에이전트 창을 직접 고르면 `WindowEvent::Focused(true)` 추적이 `focused_view_id` 를
  옮긴다.

근거와 플랫폼별 결과는 이 문서.

## 에이전트가 연 팝업과 포커스

사용자 조작 근거가 없는 팝업 열기 요청은 [passive 팝업](../systems/popup.md#passive-팝업)으로 열어 키보드 포커스를 옮기지 않는다. 승인 요청·권한 상승 요청이 이 경로를 쓴다. 사용자가 팝업을 누르면 포커스가 옮겨 간다. debug의 `debug.host_popup.open`은 사용자 조작 재현이라 포커스를 준다. 포커스를 받지 않는다고 선언한 팝업(단축키 도움말·복원 안내)은 예외다. 눌러도, debug로 열어도 키보드 포커스를 받지 않는다.

## 같은 홈으로 다시 실행했을 때 (release 단일 실행)

다시 실행한 두 번째 프로세스가 창을 올릴 수 있는 것은 OS가 사용자 실행에 붙여 준 활성화 증거가 있을 때뿐이다.
Tasty에는 포커스를 주는 IPC 메서드가 없다.

- 증거 없음(Linux에서 터미널·에이전트·스크립트로 `tasty` 실행, Windows에서 `AllowSetForegroundWindow`가 거절된 실행, macOS에서 바이너리 직접 실행): `window.create`와 같은 `Agent` 창 하나로 끝난다.
  위 "에이전트가 만든 창과 포커스" 규칙을 그대로 따르며 숨긴 창·최소화한 창·`focused_view_id`를 건드리지 않는다.
- 증거 있음(앱 목록·실행기·시작 메뉴로 실행. Windows는 포그라운드 프로세스나 그것이 시작한 프로세스면 `AllowSetForegroundWindow`가 성공하므로 앞에 있는 터미널에서 친 `tasty`도 여기에 든다. 실 기기 미측정): 실행 중인 Tasty가 대상 View의 활성화를 OS에 요청한다. 대상은 `focused_view_id`가 가리키는 View이고, 그 값이 없거나 이미 닫힌 창이면 가장 작은 id의 메인 창, 메인 창이 없으면 가장 작은 id의 디스플레이 창이다.
  Windows·X11(XWayland 포함)은 그 전에 모든 View에 보이기(`set_visible(true)`)와 최소화 해제(`set_minimized(false)`)를 요청한다. 트레이 보이기와 같은 호출이며, X11의 최소화 해제는 창 관리자가 처리한다. `focus_window()`는 부르지 않는다.
  - X11(Wayland 세션의 XWayland 포함): 창에 `_NET_STARTUP_ID`를 걸고 startup id의 `_TIME` 타임스탬프로 `_NET_ACTIVE_WINDOW`(source 1)를 보낸다. GNOME의 XWayland에서 실행기 토큰만 받아도 포커스가 옮겨 간다(실행 중 인스턴스에 `Activate`를 직접 보내 격리 세션에서 확인했고 두 번째 프로세스 경로는 미측정).
  - Windows: 두 번째 프로세스가 `AllowSetForegroundWindow`로 넘긴 권한으로 `SetForegroundWindow`를 부른다.
  - 네이티브 Wayland(실행 중인 Tasty의 이벤트 루프가 Wayland 백엔드일 때. 비어 있지 않은 `WAYLAND_DISPLAY` 또는 `WAYLAND_SOCKET`이 있고 `DISPLAY`가 없거나 X 연결에 실패한 경우, [선택 규칙](../systems/linux-display-backend.md#선택-규칙)): 두 번째 실행이 받은 xdg-activation 토큰으로 기존 창 surface에 `xdg_activation_v1.activate`를 보낸다(winit 포크의 `WindowExtWayland::activate_with_token`). winit이 보이기·최소화 해제를 무시하므로 Tasty는 창을 다시 보이거나 최소화를 풀지 못한다. 최소화한 창이 다시 보일지는 활성화 요청을 받은 컴포지터가 정한다(실행기 토큰을 받은 release 다시 실행의 화면 결과는 미측정). 기존 창에 활성화를 요청하는 대신 새 창 경로로 처리하는 경우가 둘이다. 토큰이 없으면 토큰 없는 새 창 경로이고, 컴포지터가 `xdg_activation_v1`을 제공하지 않으면 토큰을 가진 채 새 창 경로로 간다. 새 창 경로에서는 토큰을 생성 속성에만 싣고 등록 뒤 다시 요청하지 않는다.
  - 실행 중인 Tasty가 받은 요청에서 메인 창과 디스플레이 창이 하나도 없으면 증거를 실은 `User` 창 경로로 처리한다. 만드는 중인 창이 있으면 새로 만들지 않는다. Windows·X11은 그 창이 등록될 때 활성화를 요청하고, 네이티브 Wayland는 이 요청을 남기지 않으며 그 창의 생성 속성에도 토큰이 실리지 않는다. 이와 별개로 발신 쪽에서, Windows의 두 번째 프로세스는 MainView 창을 찾지 못하면 등록 메시지를 보내지 않고 `window.create`로 `Agent` 창 하나를 요청한 뒤 응답받은 창에 직접 `SetForegroundWindow`를 부른다. 이 경로는 받는 쪽의 활성화 요청 보관과 무관하다.
- 실행 중인 Tasty가 첫 실행 마법사를 띄우고 있으면 아직 IPC 포트가 없다. Windows에서는 두 번째 프로세스가 `AllowSetForegroundWindow`에 성공했을 때 마법사 창에 등록 메시지를 보내고 끝나며, 실행 중인 쪽은 그 창만 보이고 최소화를 풀어 `SetForegroundWindow`를 부른다. 권한이 없거나 Linux이면 포트가 생길 때까지 최대 20초 기다리고, 그 안에 마법사가 끝나지 않으면 부팅 오류 화면으로 알린다.
- 증거는 OS 판단의 근거일 뿐 위조 불가능한 증명은 아니다. X11 startup id는 같은 사용자의 어떤 프로세스든 만들 수 있다.
  한계와 근거는 이 문서의 "같은 홈의 다시 실행" 절에 있다.

## 에이전트가 만든 탭과 선택

에이전트가 탭을 만들어도 그 pane 의 활성 탭은 그대로다.

- 각 진입점은 `DomainIntent::CreateTab`의 `activate`로 사용자 후속 선택 의도를 전달한다.
  Core는 구조를 만들고 결과 ID를 반환하며, App의 사용자 continuation이 해당 View의 선택을 적용한다.
  원격 전송의 active/focused 값은 별도 명시 projection으로 합성한다.
  - IPC `tab.create`(CLI `tasty new tab`): `false`. 새 탭은 뒤에 붙기만 한다.
  - attach forward 의 `NewTab`: 서버 View 의 선택을 바꾸지 않는다. 서버 View 의 선택과 client
    View 의 선택은 서로 독립이다. 원격 사용자의 손 조작이면 client 가 역반영 뒤 자기 View 에서 새 탭을
    선택한다([원격 attach](../../features/remote-attach/index.md)). 원격 요청의 cwd 상속 원본도 서버
    선택이 아니라 client 가 요청 값 `inherit_cwd` 에 명시한다. 요청에 기준 surface 가 없을 때만 서버
    View 의 선택을 쓴다([surface cwd §3-1](cwd.md#3-1-mirror원격-attach-forward-경로도-같은-불변식-대상)).
  - 파일 열기의 origin 갈래: `FileDispatchOrigin` 에서 파생(위 "에이전트 닫기와 포커스" 의 파일
    열기 항목).
  - `Intent::NewTab`: 발화 origin 이 사용자면 `true`, 아니면 `false`. 에이전트 라벨로 오는
    발화점은 origin 없는 `file_handler.dispatch` 하나이고, 그 갈래는 이제 사용자가 보던 탭을
    바꾸지 않는다. markdown plugin 의 파일열기 팝업은 같은 호출에 자기
    popup 을 실어 사용자로 도착하므로 종전대로 새 탭을 선택한다(아래 "에이전트 닫기와 포커스" 의
    파일 열기 항목 · [파일 핸들러 (File handler)](../../features/file-handler/index.md)).
- terminal kind 는 `activate` 와 무관하게 background 다. 사용자의 새 터미널 탭은 이 인텐트가
  아니라 `MainViewState::add_tab` 이 연다.
- 에이전트가 만든 새 비터미널 탭은 사용자가 선택하기 전까지 렌더되지 않는다.
- 응답의 `active_tab` 은 "생성 뒤 그 pane 의 활성 탭" 이다 — 에이전트가 만든 탭이면 사용자가
  보던 탭의 인덱스다. 새 탭은 응답의 `surface_id` 로 다룬다.

<a id="원격이-점유한-surface-는-닫기-요청이-죽이지-않는다"></a>

## hard 점유 대상의 닫기 보호

hard 점유 대상은 원격 사용자가 사용 중이므로, 그 점유의 레이아웃 공유가 꺼져 있으면 로컬 사용자와 에이전트의 닫기 요청을 모두 거절한다. 닫은 항목 복원은 같은 명령으로 새 세션을 만들 뿐 기존 PTY 작업을 되살리지 못한다. 원본 장비에서 workspace 점유의 레이아웃 공유를 켰거나 [설정으로 허용](../../features/remote-attach/index.md#비-holder-구조-변경-허용)했으면 workspace·pane·tab·surface 닫기를 받는다. workspace 점유에 속하지 않고 단독으로 hard 점유된 surface는 항상 거절한다. 로컬 사용자는 점유 표시의 강제 끊기로, 에이전트는 `tasty remote detach`(IPC `attach.force_detach*`)로 점유를 회수한 뒤 닫을 수 있다([Attach 메커니즘](../../dev-guide/attach-behavior.md)).

닫기 진입점은 `MainViewState::refuse_if_hard_occupied`에 닫을 surface 집합을 넘긴다. workspace·tab·pane은 그 안의 모든 surface, surface 닫기는 해당 하나를 검사한다. 판정은 `OccupancyRegistry::blocks_surface_structure`가 한다.

이 검사는 사용자·에이전트의 닫기 요청에만 적용한다. 이미 종료된 셸의 사후 정리를 막으면 화면에 종료된 surface가 남으므로 공용 정리 함수에서는 거절하지 않는다.

IPC에는 토스트 대신 사유를 담은 오류를 반환한다. `surface.close_self`도 같은 검사를 받는다. 해당 메서드는 호출자 대신 params의 ID로 대상을 받으므로 예외를 두면 보호를 우회할 수 있다.

## 재정렬에서도 포커스 대상은 보존된다

워크스페이스와 탭 재정렬은 구조 순서만 바꾼다. 사용자가 선택한 ID는 그대로 유지하며 UI와 IPC가 필요한 index를 새 순서에서 계산한다. 카테고리 안의 표시 순서는 입력 단계에서 전체 workspace 위치로 변환한다. category CRUD나 소속 변경만으로 workspace 배열 순서와 선택 ID를 바꾸지 않는다.

## Surface 포커스 표현

어느 surface가 입력을 받는지는 surface 자체가 보여 준다. 원칙은 [사용자 통제와 데이터](../../principles/control-and-data.md#포커스-표현)에, 토큰 값은 [디자인 토큰 매핑](../systems/design-token-mapping.md)에 있다.

**표현 방법은 kind가 정한다.** `focus_mark(kind, capabilities)`가 고른다. host 내장 kind와 `bed_focus`를 선언한 plugin kind는 바탕이고, 나머지는 띠다. `bed_focus` 선언은 페이지가 바탕을 host 테마 값으로 칠한다는 약속이다. 아래 markdown·image는 번들 plugin의 kind다.

| 표현 | kind | 보이는 면 |
|------|------|-----------|
| 바탕 (`surface-bed-focused`·`-unfocused`) | terminal, empty | 칸 전체 |
| | explorer | 파일 영역. 탭 바·툴바·사이드바·상태 줄·미리보기는 그대로다 |
| | child_graph, workflow_graph | 탭 surface의 캔버스. 헤더·상세·노드는 그대로다 |
| | markdown | 페이지 문서 바탕과 표 row·zebra. 페이지가 없을 때 대신 보이는 chrome 타일도 같다. no page 글리프는 `glyph-dim`이다. 문서 쪽 값은 호스트가 페이지에 넘긴다([WebView §바탕 포커스 상태](../systems/webview.md#바탕-포커스-상태)). Linux·macOS·Windows에서 구현했다 |
| 바탕 | image | 이미지 플러그인 0.2.26부터 캔버스의 빈 부분을 투명하게 둔다. 호스트는 각 창의 바탕을 먼저 깔고 공유 mesh를 합성한다. 이전 플러그인의 불투명 캔버스에서는 바탕이 가려진다. |
| 띠 (`surface-focus-edge-focused`·`-unfocused`, 폭 `surface-focus-edge-width`) | html, `bed_focus`를 선언하지 않은 플러그인(webview·`egui-mesh`, mirror mesh 포함) | leaf 위쪽 행. 페이지·프레임·주소 띠는 그 아래에서 시작한다. chrome 타일은 `bg-panel`, no page 글리프는 `text-disabled`로 그대로다 |

markdown과 image는 kind 이름과 등록한 플러그인 id를 함께 본다. 번들 플러그인이 빠진 설치에서는 제3자가 같은 kind 이름을 등록할 수 있고, 그 페이지의 바탕은 호스트가 보장하지 못한다. `com.tasty.` id는 공식 플러그인 전용이라 제3자가 쓸 수 없다. 다른 플러그인이 등록한 markdown은 띠다.

**띠는 행을 예약한다.** 띠 kind leaf는 포커스와 상관없이 위쪽 행을 비우므로 포커스가 바뀌어도 내용이 움직이지 않는다. 행의 아래 경계는 정수 물리 px이고(`tasty_ui_widgets::surface_focus_edge_rows`), native 페이지의 위 끝·plugin 프레임·주소 띠가 모두 그 경계 아래에서 시작한다. 첫 프레임부터 같다. 행은 plugin 입력 영역이 아니고, 그 행을 누르면 leaf 클릭처럼 포커스만 옮긴다. plugin 프레임에서 버튼을 누르면 각 뗌은 그 버튼을 누른 leaf로 가므로 행 위에서 떼도 plugin이 뗌을 받는다. 누른 동안의 포인터 이동·휠은 마지막으로 누른 leaf로 간다(다른 leaf에서 다른 버튼(왼쪽·오른쪽·가운데)을 누르면 그 leaf로 옮겨 간다). 뒤로·앞으로처럼 plugin wire 밖의 버튼은 누름 기록에 들어가지 않으므로 이동·휠 대상을 바꾸지 않는다. 포인터가 창 밖으로 나간 뒤 온 뗌은 그 leaf에 좌표를 실어 마지막으로 보낸 사건(이동·누름·뗌)의 좌표 그대로 가고, 그 뒤 같은 leaf에 `PointerGone`이 다시 간다(뗌 → `PointerGone`, 사이에 다른 사건 없음). 뗌 좌표 때문에 plugin이 포인터를 안에 둔 채 남지 않게 하려는 것이다. 보낸 좌표가 없으면 기록만 지운다. 한계: egui InputState는 `PointerGone`에서 latest_pos만 비우고 interact_pos는 그 패스에 남기므로, 뗌을 받은 그 패스에는 뗌 자리의 hover가 한 번 보일 수 있다. plugin의 다음 패스에서 사라진다. interact_pos를 옮기려고 합성 이동을 넣으면 같은 패스의 끌기 값(Slider 등)이 그 좌표로 바뀌므로 넣지 않는다. 띠 행 예약이 남은 페이지 본문(leaf에서 주소 띠·배너와 아래 여백을 뺀 양수 높이)을 1 물리 px 미만으로 만들면 native 페이지는 숨는다. 띠 행을 빼기 전 본문이 이미 0 이하면 띠가 없을 때와 같은 자리에 1 px 창을 둔다([WebView](../systems/webview.md)).

- 띠 색은 그 화면의 host 키 포커스를 따른다. hard 점유여도 키 포커스를 가지면 켜진다. mirror는 client 자기 포커스다.
- 링(응답 대기·점유·완료)이 있는 leaf는 행 안에서 비포커스 띠 → 링 → 켜진 띠 순서로 칠한다. 링이 위 행을, 켜진 띠가 아래 행을 차지한다. 포커스된 leaf에 남은 완료 강조(해제 조건이 맞지 않은 동안)도 행 안에 보인다. 링은 띠 leaf에서 행 아래만 칠한다.
- native WebView는 host 층보다 위라서 webview leaf에서는 페이지가 덮은 곳의 링이 보이지 않고 행 안의 윗변만 보인다. html의 주소 띠·배너는 host가 그리므로 그 옆에서는 링 옆변이 보인다.
- 띠는 `Order::Middle` 층이라 탭 바와 host·plugin 팝업 아래다. host 팝업이 plugin 팝업 위인 프레임에는 plugin 본문이 egui보다 먼저 합성되므로, 띠는 실제로 합성되는 본문(본문이 있고 primitive가 남은 팝업)의 잘림 영역만 비운다. 팝업 본문은 한 프레임에 한 번, egui 패스 전에만 디코드하고 띠 구멍과 합성이 그 결과 하나를 쓴다. 합성 단계는 다시 디코드하지 않으므로 그 사이 plugin이 새 프레임을 써도 같은 프레임의 띠 구멍과 합성 본문은 같은 clip이다(첫 프레임, clip이 바뀌는 프레임 포함). 디코드 대상은 직전 프레임에 합성 영역을 받은 팝업이다. 그래서 접힌 채이거나 배치되지 않은 채인 팝업은 디코드하지 않지만, 접거나 대상 탭을 숨기는 전환 프레임에는 직전 영역을 근거로 한 번 더 디코드할 수 있다. 합성 영역을 처음 받은 프레임(처음 열림, 숨겼다 돌아옴, 접혔다 펼침)에는 본문을 합성하지 않으며 띠도 비우지 않는다. 이번 패스에 합성 영역을 받았고, 패스 전 디코드 대상 목록에 없고, 받은 프레임이 있는 팝업이 하나라도 있으면 그 패스 끝에 바로 다음 프레임을 요청한다(`popup_scope::redraw_for_undecoded_bodies`). 다음 패스에서 그 팝업은 디코드 대상에 들어가지만, 받은 프레임이 이전 배율로 그린 것이면 디코드가 보류되어 본문이 비어 있을 수 있다. 이 경로는 그때 다시 요청하지 않으며, 본문은 plugin이 새 배율로 그린 프레임이 올 때 채워진다. 아직 프레임을 받지 못한 팝업은 요청하지 않고, 프레임 도착이 다시 그리기를 부른다.
- mirror mesh는 서버가 descriptor에 실은 소유 plugin의 `bed_focus`로 분류한다([attach 동작](../../dev-guide/attach-behavior.md)). 값을 싣지 않는 옛 서버의 mirror mesh는 띠다.

내장 Mocha·Latte와 기본 대체 팔레트의 바탕 쌍, 띠 쌍, 켜진 띠와 각 강조·점유 테두리는 8비트 합성 후 OKLab 거리가 0.08 이상이어야 한다. 켜진 띠는 꺼진 띠와 다섯 바탕에서 명암비 3:1 이상이다. `tasty-themes`의 `contrast_tokens` 시험은 이 값과 터미널·Markdown 바탕의 일치를 검사한다. 사용자 테마에는 이 제한을 적용하지 않는다.

**띠가 구별을 보장하는 범위.** `bed_focus`를 선언하지 않은 plugin kind는 띠가 늘 구별을 보인다. 선언한 kind는 바탕으로 분류해 띠가 없고, 페이지가 약속대로 host 테마 값을 칠할 때만 포커스가 보인다. host는 그 페이지의 바탕을 확인하지 못한다.

워크스페이스 팝업의 workflow 그래프는 surface가 아니므로 캔버스가 `workflow-canvas-bg` 그대로다.

**포커스는 선택이 아니라 host 키 포커스다.** surface는 선택된 surface이면서 키가 그 본문이나 그 surface의 chrome(html 주소 띠)에 있을 때만 focused다. 키를 가진 팝업(범위·scrim과 무관), 무대, 복원 안내 안쪽 컨트롤, 튜토리얼 말풍선이 키를 가지면 focused surface가 없다. 복원 안내는 열리기만 하고 키를 가져가지 않으면 아무것도 바꾸지 않는다. 키를 가져가지 않는 팝업(agent가 연 passive 팝업, 컨텍스트 메뉴, Select·autocomplete 목록, 툴팁)은 아무것도 바꾸지 않는다. 판정은 `MainViewState::key_focus_surface`(`src/state/focusing/key_focus.rs`) 하나다. 이 판정은 창의 포커스 노드(`focus_node`, 키 경로의 출발점이 읽는 값)를 surface로 옮기는 대응표(`key_focus_of`)라 순서를 따로 판정하지 않는다. 설정 창 열기 요청은 선택 surface, 선택이 아닌 surface의 주소 띠는 없음으로 옮긴다. 이번 몫 키를 받은 팝업과 사건 시점 몫 값은 키 하나·몫 하나의 수신자라 대응표가 읽지 않는다. 이 값은 프레임마다 첫머리에 한 번 정한 값을 바탕·띠·터미널 커서·검색 잉크, 완료·입력 대기 강조 해제와 고아 soft 점유 정리, egui-mesh·attach mesh에 알리는 focused 값이 함께 읽는다. 키 포커스 값은 프레임 첫머리에 한 번 정하고, 그리기를 마칠 때 지금 값이 그 값과 다르면 다음 프레임을 그린다(`finish_redraw`의 `key_focus_moved_since_frame`). 그래서 프레임을 시작할 때 이미 키를 가진 팝업은 그 프레임부터 모든 표시와 동작이 따르고, 그리기 도중 키를 얻은 팝업(탭 바의 Find 버튼이 검색 바에 포커스를 주는 경우, 그리기 중 탭 전환)은 다음 프레임부터 따른다. 그 사이 한 프레임은 이미 정한 값으로 칠하므로 팝업 띠와 surface 표지가 함께 켜질 수 있다. 팝업 띠의 판정은 입력용(`popup_focus`)이라 프레임 값을 읽지 않는다. WebView 바탕과 plugin `surface.focused`·`surface.unfocused`는 화면에 낸 프레임의 값을 따른다. 입력 판단(`pass_key_node`, 팝업 키 주인)은 이 값을 읽지 않는다.

**값은 키 포커스와 점유가 정한다.** 바탕 값은 키 포커스 surface이고 내용을 숨기는 점유가 아닐 때 focus 값이다(`surface_focus::bed_focused`). 터미널 PTY 커서도 같은 값을 따르고 출력 중 억제는 그대로다(`surface_focus::TerminalFocusPaint`). egui-mesh·attach mesh surface가 받는 `focused` 불리언은 점유와 무관하게 그 프레임의 키 포커스만 따르고, 값이 바뀔 때 알린다(`key_focus::told_focused`). plugin `surface.focused` 이벤트는 이 불리언과 다르다. payload는 `surface_id`·`prev_surface_id`이고, 화면에 낸 프레임에서 키 포커스가 어느 surface로 들어간 진입만 알린다(제출된 키 포커스 진입, [이벤트 목록](../../reference/event-catalog.md)). 키 포커스가 plugin surface를 떠나는 전이는 `surface.unfocused`(payload `surface_id`·`next_surface_id`)가 알린다. 같은 낸 프레임 값을 읽고 키 포커스 판정은 다시 하지 않으며, plugin surface인지도 그 surface를 낸 프레임에서 정한다. 감지할 때 레이아웃에서 사라진 surface에는 어떤 경로로 사라졌든 내지 않는다. 로컬에서 닫힌 surface는 `surface.closed`가 알리고, 원격 쪽 변경으로 사라진 attach webview mirror 문서는 `surface.closed`를 내지 않고 그 plugin에 `surface.destroy` 요청을 보낸다. 정확한 조건은 [이벤트 목록](../../reference/event-catalog.md)과 `src/state/focusing/key_focus_exits.rs`에 있다.

- WebView가 받는 값은 bed kind의 바탕 값 하나다(`set_bed_focused`, `src/app/webview/webview_sync/bed_focus.rs`). 키 포커스이고 내용을 숨기는 점유가 아닐 때만 참이라 hard 점유 중에는 키 포커스가 있어도 거짓이다. 점유와 무관한 host focused 통지는 WebView에 없고, html·edge kind WebView는 이 값도 받지 않는다.
- 키 포커스 surface가 없으면(키를 가진 팝업 아래, attach 대기 선택) 모든 바탕이 unfocus 값이다.
- OS 창의 활성 여부는 보지 않는다. 비활성 창의 포커스 surface는 focus 값을 유지한다. 강조 해제만 OS 창 활성을 함께 본다.
- 강조 해제와 고아 soft 점유 정리는 내용을 숨기는 점유(hard lock, 점유 workspace의 멤버) 동안 미뤄지고 점유가 풀린 첫 프레임에 처리된다(`src/app/frame/frame_effect.rs` `FocusObserved`). leaf의 링은 하나다: 응답 대기, 점유, 완료 순이다(`surface_rings`).
- hard 점유된 surface와 점유 workspace의 멤버는 포커스를 가져도 입력을 받지 않으므로 unfocus 값이다. terminal은 점유 workspace에서도 surface lock을 받으므로 `is_hard_occupied`로 판정할 때와 결과가 같다.
- 프레임을 시작할 때 키 포커스가 바뀌었으면 전환은 그 프레임에 끝난다. 그리기 도중 팝업이 키를 얻으면 surface 표지는 팝업 범위와 관계없이 다시 그리는 다음 프레임에 바뀐다. 포커스 막대를 그리는 팝업(창 범위가 아닌 팝업, `src/adapters/ui/popup/draw.rs`)은 그 막대가 그 프레임에 먼저 켜진다. 창 범위 팝업(펼친 팝업 포함)은 막대를 그리지 않는다(위 "포커스는 선택이 아니라 host 키 포커스다" 문단의 한계).
- 전환에 애니메이션은 없다. 바탕·띠·커서는 값이 바뀐 프레임에 새 값으로 바로 칠한다.
- 전환해도 레이아웃은 변하지 않는다. 띠 행은 포커스와 상관없이 예약된다(위 "띠는 행을 예약한다").

**입력 판단과 분리한다.** 이 값은 칠에만 쓴다. 입력은 포커스 자체와 점유 입력 검사를 따로 본다. `ExplorerInput.focused`는 입력 판단이고 hard 점유 때도 낮추지 않는다.

바탕 위 글자는 바탕이 정한다. explorer 파일 영역의 행 글자는 [Explorer 화면](../../surfaces/explorer/index.md#파일-영역-바탕과-행-글자), terminal의 찾기 매치 글자는 [Terminal 색상](../../surfaces/terminal/index.md#색상--폰트)에 있다.

## 코드 위치

- Surface 포커스 표현: 키 포커스 판정과 프레임 값은 `src/state/focusing/key_focus.rs`, 판정과 분류는 `src/state/focusing/surface_focus.rs`(띠 예약 `reserves_edge`·`below_edge`), 띠 칠하기는 `src/adapters/ui/overlays/surface_focus_edge.rs`, 링 판정은 `src/adapters/ui/overlays/surface_rings.rs`, mesh 프레임 영역은 `src/state/mesh_frames.rs`, 바탕 값 접근은 `tasty_ui_widgets::surface_bed`, chrome 타일의 바탕 선택은 `src/adapters/ui/surface/webview_chrome.rs`의 `WebviewTile`이고, 타일 그리기는 그 바탕을 받는 `tasty_ui_widgets::webview_page_tile`이다.

- `active_modal_id()` / `modal_active` 게이트: `src/app/event_handler.rs`(`self.view.active_modal_id()`), View 디스패치.
- focus 대상 해석 / `TASTY_SURFACE_ID` / `this`: `crates/tasty-cli/src/request.rs`.
- `tasty close self`: `crates/tasty-cli/src/commands/new_close.rs`(`CloseCommands::CloseSelf`).
- 창 생성의 origin 분기: `WindowRequestOrigin`(`src/app/event.rs`) → `focus_after_register` · `origin_window_attributes`(`src/app/startup/window_lifecycle.rs`) — 등록 뒤 focused 창과 생성 속성(`with_active` · `with_visible`)이 여기서 파생된다. 에이전트 창을 사용자 창 뒤에 보이는 OS 호출은 `crates/tasty-platform/src/window_stacking.rs`.
- 다시 실행 요청: 두 번째 프로세스는 `src/boot/single_instance/second.rs`, 실행 중 쪽 판단은 `plan_activation`(`src/app/startup/external_activation.rs`), OS 활성화 요청은 `crates/tasty-platform/src/window_activation.rs`.
- 탭 생성의 선택 분기: `DomainIntent::CreateTab`의 `activate`를 Core 결과에 연결하고 App adapter가 사용자 continuation으로 처리한다. 값을 정하는 진입점은 App journal 명령 admission의 호출자 · `src/app/creation_intent.rs` · `open_surface_tab`(`src/file/dispatch.rs`).
- 워크스페이스 close의 origin: View producer는 `src/state/layout/workspace.rs`, 실제 원 reply/origin 분류와 retirement 계획은 `src/app/journal/commands/close.rs`다.
- 워크스페이스 제거 후 뒷정리: 확정 닫기의 `workspace.closed` 전달은 App의 완료 후처리이며 workspace 범위 memory 정리는 `ResourceRetirement`의 metadata 정리(`src/runtime/journaling/resource_retirement.rs`).

외부 소켓의 전 창 합산·namespace·App 조기 응답도 일반 handler와 같은 진입 검사와 허용된 요청의 사용량 집계를 한 번 거친다. 검사 완료 요청을 하위 라우터에 전달하므로 라우팅 층 수만큼 예산이 소비되지 않는다. [호스트 호출 계약](../../dev-guide/plugin-permissions.md).

순서 이동도 source를 ID로 고정한다. IPC·remote의 기존 `from_index`는 App adapter에서 `workspace_id` 또는 `tab_id`로 해소한 뒤 Core 명령을 만든다. `to_index`는 목적지 순서 좌표이며 기존 범위 밖·동일 위치 no-op을 유지한다. 먼저 실행된 이동이 목록을 재정렬해도 이미 수락한 명령의 source가 다른 객체로 바뀌지 않는다.

### 모델리스 플러그인 창

플러그인 창은 기존 메인 창과 같은 크롬을 사용한다. 직접 고른 도구와 호스트가 처리 중인 입력 콜백에서만 새 창을 활성화한다. 백그라운드 호출은 기존 창의 포커스를 유지한다. 팝업 대상은 해당 surface가 있는 창으로 고정한다. [창 선언과 수명](../../dev-guide/plugin-development.md#플러그인-창)을 참고한다.
