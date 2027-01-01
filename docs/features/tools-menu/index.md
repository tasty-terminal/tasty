# 도구 메뉴 (Tools menu)

- **Status**: Implemented
- **주체**: 로컬 사용자 (원격 접속 사용자는 mirror 로 봄)
- **설계**: 없음
- **코드**: `src/adapters/ui/menus/tools_menu.rs`, `src/adapters/ui/chrome/sidebar/tools.rs`
- **화면**: [아래 절](#화면)

## 목적

[사이드바](../sidebar/index.md)와 [상단바·하단바](../top-bottom-bars/index.md) 도구 모음의 **도구 버튼**(Tools)이 여는 메뉴. 빌트인 + 플러그인 기여 도구 항목을 한곳에 모아 실행 진입점을 제공한다. 각 항목의 세부 동작은 해당 기능 문서에서 설명한다.

## 내부 동작

### 두 출처

- **빌트인 항목** (`BUILTIN_TOOLS`, 플러그인 무관 — 최상위 12행, 아래 순서):
  - Command palette → 명령 팔레트 popup
  - Display windows → 하위 메뉴만 연다
    - New display window → 새 디스플레이 창
    - Display windows… → 디스플레이 창 목록 popup
  - Ports → 포트 팝업의 즐겨찾기 탭
  - Remote connections → 원격 접속 popup
  - Network… → 독립 네트워크 윈도우
  - Presets → 레이아웃 프리셋 창
  - Setup → 설정 마법사 창
  - Tutorial → 튜토리얼 토픽 popup
  - Workflows → workflow 목록 popup (**workspace 스코프** — 아래 참조)
  - Open child graph → 명령 대상 surface 의 자식 그래프 popup
  - Open File → 네이티브 파일 피커
  - Screenshot queue → 연속 캡처 대기열 popup
- **플러그인 기여 항목**: 활성 plugin 이 `[[contributes.tool]]` 로 선언한 항목. `MainViewState::tool_registry` 에 동기화된다. 계정 관리 화면은 도구 대신 [계정 창](../plugin-system/index.md#계정-창)의 페이지로 등록할 수 있다. 도구만 선언한 플러그인은 계정 창에 나오지 않는다.

### 레이아웃 / 크기

빌트인 섹션 + (둘 다 있으면 구분선) + 플러그인 섹션. 메뉴 크기는 **현재 등록된 항목으로 매 프레임 다시 잰다**(`tools_menu::measure`). 높이는 위아래 안쪽 여백 `popup-content-margin` 둘, 행 높이 `menu-item-height` × 최상위 항목 수, 구분선 여백의 합이며 여분을 더하지 않는다. 그래서 위아래 여백이 같다. 높이가 자리를 넘으면 그 자리 높이로 자르고 행을 스크롤하며, 스크롤바 폭을 더한 뒤 폭의 하한·상한을 적용한다.

### 항목 실행 (`run_tool`)

- **빌트인**: 해당 popup 을 연다 (`BuiltinAction::Popup` — 중앙 정렬 + 포커스). 대상 스코프를 여는 시점에야 아는 항목은 `BuiltinAction::WorkspacePopup` 으로 갈라져 `OpenRequest::new(id, PopupScope::Workspace(활성 workspace ID)).centered().focused()` 로 연다(현재 Workflows 하나). 별도 winit 창(`Window`, Network, Presets, Setup)·새 디스플레이 창(`NewDisplay`)·파일 피커(`FilePicker`)도 각각 자기 분기를 쓴다. 자식 그래프(`ChildGraph`)는 명령 대상 surface 가 없으면 아무것도 열지 않는다.
- **플러그인**: `ToolAction` 종류별로 실행한다(`invoke_tool_on`). `event` 는 이벤트를 발행한다. `open_popup` 은 `<plugin_id>/<popup_id>` popup 을 열며 대상 surface 의 cwd 를 함께 넘긴다. `open_surface` 는 대상 pane 에 그 종류의 새 탭을 연다. `open_window` 는 플러그인이 선언한 별도 창을 열며, 대상 surface 를 쓰지 않고 항목을 누른 창에서 요청한다.
- **이벤트**: 항목의 실행 요청을 받아들이면 [`tool.invoked`](../../reference/event-catalog.md#plugin--extension--tool-scopesystem) 이벤트를 낸다.
- **실행 대상**: 플러그인 항목의 대상 surface 는 누른 시점에 정한다(`MainViewState::command_surface_target`). 실행할 때 포커스를 다시 읽지 않는다.
- **생성 대기 중인 항목**: mirror workspace 에서 새 탭·분할 결과를 기다리는 초안이 선택돼 있으면 그 초안이 대상이다. popup 을 여는 항목(`surface`·`window` 선언 모두)은 활성이고, 누르면 초안에 걸어 두었다가 생성된 surface 를 대상으로 연다. 대기 중 사용자가 다른 surface 를 골라도 생성된 surface 에서 연다. 같은 초안에 건 명령은 누른 순서대로 실행한다. 요청이 실패하거나 연결 세대가 끝나거나 기준 surface 가 사라지거나 합쳐진 결과에서 생성 surface 를 하나로 정할 수 없으면 실행하지 않고 info 로그만 남긴다. 실행 직전에 생성된 surface 가 이미 닫혔어도 같다. `event`·`open_window` 항목은 대상 surface 를 쓰지 않으므로 바로 실행한다. `open_surface` 항목은 pane 에 탭을 여는 명령이라 구조 명령과 같이 판정한다. 새 탭·surface 분할 초안이면 초안이 기댄 기존 pane 에 바로 열고(cwd 원본은 누른 때 초안 뒤 탭에서 골라져 있던 surface), 새 pane 초안이면 걸어 두었다가 생성된 surface 의 pane 에 연다([attach 동작](../../dev-guide/attach-behavior.md)). 초안이 이미 끝났으면 열지도 알리지도 않는다. 보관과 정산은 `state::attach_pending::deferred`, 실행은 `tools_menu::run_deferred_tools`(App 의 팝업 열기 단계가 팝업 요청을 꺼내기 전에 부른다)다.
- **대상 없는 플러그인 항목**: 대상 surface 도 생성 대기 초안도 없으면 `surface` 범위로 선언한 popup 을 여는 항목은 숨기지 않고 비활성으로 그리며 눌러도 열지 않는다. 판정은 `tools_menu::tool_action_blocked` 하나이고 `debug.tool.invoke`(`-32602`), plugin 명령 단축키(경고 로그, 키는 다음 처리자로 넘긴다), 명령 팔레트(아래)가 같은 판정을 쓴다.

## 인터페이스

- **사용자**: 사이드바 또는 상·하 바의 도구 버튼 클릭 → 메뉴 표시, 항목 클릭 → 실행.
- **키보드**: ↓·Tab 은 다음 항목, ↑·Shift+Tab 은 앞 항목을 고른다. 비활성 항목은 건너뛰고, 끝에서는 반대쪽 끝으로 이어진다. Enter·Space 는 고른 항목을 실행하며, 키를 누르고 있어 생긴 반복 입력은 실행하지 않는다. 고른 항목이 스크롤 밖이면 항목 전체가 보일 만큼만 스크롤한다. 고른 항목이 전혀 보이지 않을 때 Enter·Space 는 그 항목을 보여 주기만 한다. → 와 Enter·Space 는 하위 메뉴를 열고 들어가며 ← 와 첫 Esc 는 하위 메뉴를 접는다. 하위 메뉴의 자세한 규칙은 [직접 그리는 메뉴](../../dev-guide/context-menu.md#하위-메뉴의-펼침)에 있다.
- **포인터**: 포인터를 활성 항목 위로 움직이면 그 항목이 골라진다. 키와 포인터가 고르는 항목은 하나다. 메뉴가 멈춰 있는 포인터 아래에서 열리거나 스크롤되면 고른 항목은 그대로다.
- **각 항목은 그 기능으로 연결**:
  - Command palette → [`features/command-palette/`](../command-palette/index.md)
  - New display window · Display windows → [`architecture/multi-window.md`](../../architecture/multi-window.md#창-역할)
  - Ports → [`features/listening-ports/`](../listening-ports/index.md)
  - Remote connections → [`features/remote-profiles/`](../remote-profiles/index.md)
  - Network… → [네트워크 윈도우](../network-nodes/index.md#네트워크-윈도우)
  - Presets → [`features/layout-presets/`](../layout-presets/index.md)
  - Setup → [`features/settings/`](../settings/index.md#첫-실행-설정)
  - Tutorial → [`features/tutorial/`](../tutorial/index.md)
  - Workflows → [`features/agent-collaboration/screens/workflow-list-popup.md`](../agent-collaboration/screens/workflow-list-popup.md)
  - Open child graph → [`features/child-terminal/`](../child-terminal/index.md#자식-그래프)
  - Open File → [`features/native-file-picker/`](../native-file-picker/index.md)
  - Screenshot queue → [`features/clipboard/`](../clipboard/index.md#연속-캡처와-대기열-붙여넣기)
  - 플러그인 기여 도구 → **[번들 플러그인 문서](../../plugins/index.md)** (예: [clipboard-viewer](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/clipboard-viewer/index.md) · [git-viewer](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/git-viewer/index.md)). 이 메뉴 문서에는 항목을 나열하지 않는다 — 공식 플러그인 메뉴는 해당 플러그인 쪽에서 다룬다.

## 비-목표

- 각 도구 항목의 *내용/동작* — 메뉴는 목록 + 실행 진입점만. 내용은 각 기능 문서.
- 플러그인 도구의 기여 메커니즘 — `features/plugin-system/` 영역.

## Acceptance Criteria

- 사이드바 도구 버튼 클릭 시 빌트인 최상위 12개(Command palette / Display windows / Ports / Remote connections / Network / Presets / Setup / Tutorial / Workflows / Open child graph / Open File / Screenshot queue)가 이 순서로 표시된다.
- Given 열린 메뉴 When Display windows에 포인터를 두거나 그 행을 누른다 Then 옆에 New display window와 Display windows…가 이 순서로 펼쳐지고, 창이나 목록은 열리지 않는다. 두 항목은 최상위에 없다.
- Given 하위 메뉴가 열린 메뉴 When Esc를 누른다 Then 하위 메뉴만 접히고 Display windows가 골라진다. 다음 Esc가 메뉴를 닫는다.
- Given 상단바의 Tools 항목 When 누른다 Then 메뉴가 항목 아래에 항목 왼쪽 끝을 맞춰 열린다. 하단바에서는 항목 위에 열리고, 위쪽 자리가 모자라면 항목 아래에 열린다.
- Given 상단바에서 연 메뉴 When 그 상단바를 접거나 그 바의 위젯 목록을 바꾼다 Then 메뉴가 닫힌다.
- 활성 플러그인이 `[[contributes.tool]]` 로 선언한 항목이 빌트인 아래 구분선과 함께 추가된다.
- 항목 클릭 시 해당 popup(빌트인) 또는 plugin action(플러그인)이 실행된다.
- Given 열린 메뉴 When ↓ 를 누른다 Then 비활성 항목을 건너뛴 다음 항목이 골라지고, Enter 를 새로 누르면 실행된다. 마지막 항목에서는 첫 항목이 골라진다.
- Given 키로 고른 항목이 있는 메뉴 When 포인터를 다른 활성 항목 위로 움직인다 Then 그 항목이 골라지고 앞서 고른 항목의 배경은 사라진다.
- Given 고른 항목이 있는 메뉴 When 다른 플러그인 항목이 추가·제거되어 자리가 바뀐다 Then 같은 항목이 골라진 채 남고 Enter 는 그 항목을 실행한다. 고른 항목이 사라지거나 비활성이 되면 아무것도 골라지지 않고, 다음 ↓·↑ 는 처음 연 메뉴처럼 첫 항목·마지막 항목을 고른다.
- Given 항목을 누르고 있는 메뉴 When 떼기 전에 목록이 바뀐다 Then 누른 항목이 아닌 다른 항목은 실행되지 않는다.
- 최상위 항목 수에 따라 메뉴 높이가 달라진다. 하위 메뉴의 항목은 본 상자의 폭·높이·스크롤에 들어가지 않는다.
- 메뉴 폭은 가장 넓은 항목 라벨에 행 패딩(`menu-item-padding-x` 양쪽), 안쪽 고리(`popup-content-margin` 양쪽), 테두리를 더한 값이다. 테두리를 포함해 `tools-menu-min-width`(160)보다 좁아지지 않고 `tools-menu-max-width`(240)보다 넓어지지 않는다.
- 상한에 걸린 라벨은 끝을 말줄임표로 줄인다. 번역 라벨도 언어별 폭 없이 같은 규칙으로 맞춘다.
- 항목 행은 공용 MenuItem(`menu-item-height` 28, 행 사이 간격 0)이다. 글자는 `menu-item-fg`(text-secondary)이고 고른 항목 하나만 `surface-active` 배경(`menu-item-radius`)과 `menu-item-fg-hover`(text-on-active) 글자로 그린다. 호버 배경은 따로 없다. 예외로 고른 항목이 하위 메뉴 안에 있으면 그 하위 메뉴를 연 항목이 `menu-item-bg-hover` 배경을 유지한다.

> GUI 메뉴라 시각 검증은 스크린샷으로 한다. `debug.tool.list`/`debug.tool.invoke`(debug IPC)는 플러그인 항목만 다룬다. 빌트인 항목과 하위 메뉴는 메뉴를 열어 포인터와 키보드로 확인한다.

## 구현

- `src/adapters/ui/menus/tools_menu.rs` — `BUILTIN_TOOLS`, `draw_tools_menu`, `run_tool`(입력 시점 대상으로 실행하거나 초안에 걸어 둔다), `invoke_tool_on`, `run_deferred_tools`, `measure`.
- `crates/tasty-ui-widgets/src/lists/menu_body.rs` — 메뉴 본문(`MenuBody::tools`). 크기 계산, 행, 스크롤, 고른 항목, 포인터 처리를 [우클릭 메뉴](../../dev-guide/context-menu.md#tasty가-직접-그리는-메뉴)와 함께 쓴다. 갤러리 예제도 같은 함수를 부른다.
- `src/adapters/ui/menus/menu_keys.rs` — 두 메뉴의 키 바인딩. 판정한 누름만 본문에 넘긴다.
- `src/state/attach_pending/deferred.rs` — 생성 대기 초안에 건 명령의 보관과 정산(`DeferredCommands`), 명령 대상(`CommandSurfaceTarget`).
- `src/adapters/ui/chrome/sidebar/tools.rs` — `open_tools_menu` (도구 버튼 → 메뉴 popup). 열기 전에 `measure_on_open`으로 크기를 재고, 그리는 동안에도 매 프레임 다시 재어 플러그인 항목 변화를 따른다. 고른 항목은 자리가 아니라 도구의 이름(내장은 `label_key`, 플러그인은 `ToolItem::key`)으로 이어 간다.
- 플러그인 항목: `MainViewState::tool_registry` (plugin `[[contributes.tool]]` 동기화).

## 화면

화면정의서 — **도구 메뉴 화면**.

- **트리거 위치**: 도구 모음의 **Tools** 항목. 도구 모음은 [사이드바](../sidebar/index.md#화면)(왼쪽·오른쪽)와 [상단바·하단바](../top-bottom-bars/index.md#화면) 어디에든 놓이고 놓인 자리는 `[bars]` 설정이 정한다. 기본 배치는 왼쪽 사이드바 맨 아래의 도구 모음 1이다
- **시각 소스**: tasty-page `vendor/ui_kits/terminal/overlays/tools_menu.jsx`

아래에서는 메뉴의 배치를 설명한다. 항목별 동작은 연결된 기능 문서를 참고한다.

### 트리거

사이드바 하단 **도구 버튼**이나 상·하 바 도구 모음의 **Tools** 항목 클릭 → 버튼 옆에 메뉴 popup 이 뜬다. 도구 버튼은 드롭다운 항목이라 라벨 뒤에
`chevronDown`(`toolbar-dropdown-glyph-size`)이 붙고, 메뉴가 열린 동안 그 항목만 누른 바탕으로 남는다.

- **자리**: 정본 키트 `placeDropdown`(`vendor/ui_kits/terminal/bay.jsx`, 본체 `tasty_sidebar::place_dropdown`)을 따른다.
  사이드바에서는 항목 위에 열고, 왼쪽 사이드바는 항목 왼쪽 끝, 오른쪽 사이드바는 항목 오른쪽 끝에 맞춘다. 상단바에서는
  항목 아래에, 하단바에서는 항목 위에 열고 둘 다 항목 왼쪽 끝에 맞춘다. 상단바가 아닌 바(사이드바·하단바)에서 위로 열
  자리가 타이틀바 아래 창(room) 위 끝을 넘으면 항목 아래로 연다. 맞춤과 간격은 테두리를 포함한 메뉴 바깥 사각형으로 잰다.
- **room 안**: 그다음 `keepInRoom`으로 축마다 따로 room 안에 둔다. room보다 큰 메뉴만 그 축에서 room 크기로
  줄고, 줄어든 본문은 세로로 스크롤한다.
- **매 프레임**: 열 때 한 번이 아니라 매 프레임 그 프레임의 항목 자리·지금 항목으로 잰 크기·창 크기로 다시 놓는다
  (`sidebar::tools::follow_tools_anchor`, 팝업 입력 판정보다 앞). 메뉴를 연 바가 숨거나 꺼지거나 다른 변으로 옮겨지면
  메뉴를 닫는다. 그 바의 유효 위젯 목록이 열 때와 달라져도 닫는다. 목록 위치만으로는 앞 위젯이 지워졌을 때 메뉴가
  다른 도구 모음으로 옮겨 붙기 때문이다. 목록이 같고 바 스크롤·창 크기로 항목 자리만 바뀌면 메뉴가 따라 움직인다.

### 레이아웃

```
┌─────────────────────────┐
│ Command palette…         │  → command-palette
│ Display windows        › │  → 하위 메뉴 ┌─────────────────────┐
│ Ports…                   │              │ New display window  │  → 디스플레이 창
│ Remote connections…      │              │ Display windows…    │  → 디스플레이 창 목록
│ Network…                 │              └─────────────────────┘
│ Presets                  │
│ Setup…                   │  → 설정 마법사
│ Tutorial…                │  → tutorial
│ Workflows                │  → workflow-list (workspace 스코프)
│ Open child graph         │  → 자식 그래프
│ Open File…               │  → file-picker
│ Screenshot queue…        │  → 연속 캡처 대기열
├─────────────────────────┤  (빌트인 ↔ 플러그인 구분선)
│ Clipboard Viewer         │  → (플러그인 기여)
│ …(plugin 항목)           │
└─────────────────────────┘
```

### UI 요소 인벤토리

- **빌트인 항목** (각 → 해당 기능):
  - **Command palette** — 명령 팔레트를 연다. → [`features/command-palette/`](../command-palette/index.md)
  - **Display windows** — 하위 메뉴를 연다. 오른쪽 끝에 꺾쇠가 있다. → [`architecture/multi-window.md`](../../architecture/multi-window.md#창-역할)
    - **New display window** — 새 디스플레이 창을 연다.
    - **Display windows…** — 디스플레이 창 목록을 연다.
  - **Ports** — 포트 팝업의 즐겨찾기 탭을 연다. → [`features/listening-ports/`](../listening-ports/index.md)
  - **Remote connections** — 원격 접속 도구를 연다. → [`features/remote-profiles/`](../remote-profiles/index.md)
  - **Network…** — [네트워크 윈도우](../network-nodes/index.md#네트워크-윈도우)를 열거나 이미 열린 윈도우를 앞으로 가져온다.
  - **Presets** — 레이아웃 프리셋 창을 연다. → [`features/layout-presets/`](../layout-presets/index.md)
  - **Setup** — 첫 실행과 같은 고정 크기의 전용 창에서 설정 마법사를 다시 연다. → [`features/settings/`](../settings/index.md#첫-실행-설정)
  - **Tutorial** — 튜토리얼 토픽 popup 을 연다. → [`features/tutorial/`](../tutorial/index.md)
  - **Workflows** — 활성 워크스페이스의 workflow 목록 popup 을 연다. → [`features/agent-collaboration/`](../agent-collaboration/index.md)
  - **Open child graph** — 명령 대상 surface 의 자식 그래프 popup 을 연다. → [`features/child-terminal/`](../child-terminal/index.md#자식-그래프)
  - **Open File** — 네이티브 파일 피커를 연다. → [`features/native-file-picker/`](../native-file-picker/index.md)
  - **Screenshot queue** — 연속 캡처 대기열 popup 을 연다. → [`features/clipboard/`](../clipboard/index.md#연속-캡처와-대기열-붙여넣기)
- **구분선** — 빌트인과 플러그인 항목 사이 (둘 다 있을 때만).
- **플러그인 기여 항목** — 활성 플러그인이 `[[contributes.tool]]` 로 추가한 항목 (예: Clipboard Viewer). **이 문서엔 항목을 나열하지 않는다** — 공식(번들) 플러그인 메뉴는 [번들 플러그인 문서](../../plugins/index.md)에서 다룬다.

### 상태별 시각

- **빌트인만 / 플러그인 포함**: 플러그인 항목 유무에 따라 구분선·높이가 달라진다 (동적 크기).

### 시각 소스

tasty-page `vendor/ui_kits/terminal/overlays/tools_menu.jsx` — 메뉴 치수·항목 행·구분선의 단일 출처. 스크린샷: tasty-page `vendor/screens/tools_menu.png`, `tools_menu-ko.png`.
