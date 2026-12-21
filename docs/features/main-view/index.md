# MainView (메인 윈도우)

- **Status**: Implemented
- **주체**: 로컬 사용자(GUI 직접) · AI Agent(IPC/CLI 로 내부 surface/tab/workspace 조작) · 원격 접속 사용자(내부 surface/workspace 점유)
- **설계**: 없음
- **코드**: `crates/tasty-view/src/`, `src/view/main.rs`, `src/app/startup/window_lifecycle.rs`
- **화면**: [아래 절](#화면)

## 목적

tasty 의 주 윈도우. 워크스페이스를 호스팅하고 사이드바·탭·surface·상태바로 사용자가 실제 작업하는 메인 화면이다. `View` + `sealed::Sealed` 를 직접 구현한다 ([구조 계층](../../concepts/hierarchy.md)).

## 내부 동작

### 무엇을 호스팅하나

`MainView` 는 UI 상태(`MainViewState`)를 보유하고, 창에 연결된 도메인 트리(`CoreState` — Workspace › Pane › Tab › Surface)를 표시한다. `CoreState` 는 App 이 소유하며 창 ID 로 찾아 MainView 에 넘긴다. 메인 창은 **여러 Workspace** 를 갖고 사이드바에서 전환하며, 디스플레이 윈도우는 같은 MainView 로 Workspace 하나만 보여 주고 사이드바와 상·하 바가 없다([창 역할](../../architecture/multi-window.md#창-역할)) (계층·두 레벨 레이아웃은 [hierarchy](../../concepts/hierarchy.md)).

### 모듈 경계와 실행 스레드

```mermaid
flowchart LR
    subgraph native["네이티브 창 스레드"]
        Win["winit 창과 OS 입력"]
        Input["tasty-view<br/>네이티브 입력 순서와 수신자 지정<br/>키 인코딩·선택·vi·IME"]
        Panels["앱의 egui 패널과 플러그인·WebView 어댑터"]
        Paint["tasty-view MainView::paint<br/>일반·전체화면 합성, 터미널·egui GPU 패스"]
        Cells["tasty-cell-renderer<br/>셀 인스턴스와 글리프 atlas"]
        Win --> Input --> Panels
        Paint --> Cells
    end
    subgraph session["같은 프로세스의 세션"]
        Gate["IPC 인증과 요청 기한"]
        Journal["구조 journal과 멱등 응답"]
        Roots["SessionRoots<br/>원래 EngineSession과 PTY"]
        Gate --> Journal --> Roots
        Gate --> Roots
    end
    TCP["기존·신규 TCP 연결"] --> Gate
    Panels -->|"사용자 명령"| Journal
    Roots -->|"프레임 준비 중 읽기"| Panels
    Panels -->|"보이는 셀과 선택 좌표"| Paint
    Gate -.->|"창 작업과 원래 응답 채널"| Win
```

`MainViewState`는 창별 탐색·팝업·편집 상태를 가진다. 앱은 프레임을 준비할 때 해당 세션을 읽고 가시 행을 캡처한다. GPU 패스는 이 행을 소유하고 선택·IME·검색 값은 호출 중에만 빌린다. 창과 GPU 사이에는 함수 호출을 사용한다.

창이 OS 이벤트를 기다리거나 GPU 장치 생성·표면 구성·획득·제출에 들어가면 `tasty-session-owner`가 같은 세션과 저널, TCP 수신기를 맡는다. 처리한 구조 변경은 원래 저널에 확정한다. 창 전용 캡처는 원래 요청 채널로 복귀하며, 그동안 다른 연결에서 탭과 PTY를 조작할 수 있다. 부팅 때도 같은 소유자가 최초 세션의 저장·복원을 진행해 창에서 로딩 진행 상황을 표시할 수 있다.

### 멀티 윈도우

`create_new_window` 로 **MainView 를 여러 개** 띄울 수 있다. 각 MainView 는 독립 winit Window(1:1)이고 자기 `MainViewState` 를 가지며 독립 EngineSession의 구조 projection이 연결된다. View 는 `views: HashMap<WindowId, Box<dyn View>>`, engine 은 `App.engines` 가 관리한다([multi-window](../../architecture/multi-window.md#engine-registry와-parked--pty-생존)).

release는 같은 데이터 홈에 프로세스 하나만 둔다. 같은 홈으로 다시 실행하면 두 번째 프로세스는 창을 만들지 않는다. 사용자 실행 증거가 있고 살아 있는 MainView가 있으면(네이티브 Wayland는 실행기 토큰과 컴포지터의 `xdg_activation_v1` 제공도 있어야 한다) 그 활성화를 OS에 요청하고(Windows·X11은 보이기·최소화 해제도 요청한다), 그 조건이 안 되면 새 창 경로로 처리한다. 증거가 없으면 `tasty new window`와 같은 새 MainView 하나를 요청한다([같은 홈의 다시 실행](../layout-persistence/index.md#같은-홈의-다시-실행)).

### headless 와의 관계

MainView는 EngineRead와 자기 View 상태로 그리는 GUI다. headless는 MainView 없이 App·EngineSession·실행 서비스를 사용한다. CoreState에는 구조 descriptor가 있고 PTY 같은 실행 자원은 EngineRuntime에 있다. (→ [헤드리스 정의 경계](../../dev-guide/headless-build-boundaries.md))

### 크롬 합성

화면은 **사이드바 + 작업 영역(탭 스트립 + surface 들) + 상태바** 로 구성되고, 설정으로 켠 **상단바·하단바**가 더해질 수 있다. 윈도우 테두리는 CSD 타이틀바다. 사이드바와 상·하 바는 같은 Bay 배치에서 자리를 받는다([Bay 레이아웃](../../dev-guide/bay-layout.md#메인-창)). 각 영역의 상세는 화면 문서에서 하위 feature 로 연결한다.

### 입력

키보드/마우스/IME/vi-copy(키보드 복사 모드)/텍스트 선택/클립보드/링크 hover 등 사용자 입력을 받아 처리한다. 세부 동작은 각 해당 feature 문서.

## 인터페이스

- **사용자**: GUI 직접 입력(단축키/마우스). 사이드바·탭·surface 조작.
- **AI Agent (IPC/CLI)**: 이 윈도우 *안의* surface/tab/workspace 를 ID 로 생성·조회·닫기 등. `window.create`로 창도 생성할 수 있다. 에이전트가 만든 창은 사용자의 현재 포커스를 바꾸지 않는다.
- **원격 접속 사용자**: 내부 surface/workspace 를 attach 로 점유.

## 비-목표

- 단일 surface/workspace 만 가지는 경량 View 는 별도 — MainView 는 풀 셸이다.
- 모달/에디터 계열 윈도우(설정·preset 등)는 MainView 가 아니라 다른 View 구현체.

## Acceptance Criteria

- 복원할 레이아웃이 없으면 MainView가 기본 Workspace와 터미널 Surface 1개로 열린다.
- 사이드바에서 Workspace 를 전환하면 작업 영역이 해당 Workspace 로 바뀐다.
- 새 윈도우(단축키) 시 독립 `CoreState` 를 가진 MainView 가 추가로 열린다.
- AI Agent 가 IPC/CLI 로 특정 MainView 의 surface/tab/workspace 를 ID 로 조작할 수 있다.

> 윈도우 셸이라 시각 검증은 스크린샷, 멀티 윈도우/도메인 동작은 IPC/CLI 시나리오로 검증.

## 구현

- struct: `src/view/main.rs` `MainView` (`ViewBase` + `MainViewState` + 입력 상태). 연결된 `CoreState` 는 `src/app/engine_registry.rs` 의 `EngineRegistry` 가 소유한다.
- 렌더: `src/app/frame/view_frame.rs` `App::redraw_main_window` 가 `src/view/main/redraw.rs` 의 `prepare_redraw` · `prepare_render_inputs` · `finish_redraw` 를 순서대로 부른다(`View::render` 는 trait 호환용 빈 구현).
- 멀티 윈도우 생성: `src/app/startup/window_lifecycle.rs` `create_new_window` → `views.insert`.
- 다시 실행 요청 처리: `src/app/startup/external_activation.rs`(실행 중 쪽), `src/boot/single_instance/`(두 번째 프로세스·인스턴스 파일·D-Bus).
- 사이드바/크롬: `src/adapters/ui/chrome/sidebar/`(래퍼), `src/adapters/ui/chrome/bars.rs`(상단바·하단바 래퍼), `crates/tasty-sidebar/`(뷰와 위젯).

## 화면

화면정의서 — **MainView 화면 (전체 레이아웃)**.

- **시각 소스**: tasty-page `vendor/ui_kits/terminal/` (`chrome.jsx`, `work.jsx`)

이 화면은 **합성 화면** 이다 — 이 문서에는 영역의 위치와 역할을 적고, 세부 동작은 각 기능 문서로 연결한다.

### 레이아웃

```
┌──────────────────────────────────────────────┐
│ 타이틀바 (CSD, OS별)                            │  → window-chrome
├──────────┬───────────────────────────────────┤
│          │ 탭 스트립                            │  → workspace-tabs
│ 사이드바  ├───────────────────────────────────┤
│          │ 작업 영역 (Pane/Tab/Surface)        │  → hierarchy (상위/하위 레이아웃)
│          │                                    │
│          ├───────────────────────────────────┤
│          │ 상태바                              │  → workspace-status-bar
└──────────┴───────────────────────────────────┘
```

상단바·하단바를 켜면 상단바는 타이틀바 아래에, 하단바는 상태바 아래 창 맨 아래에 선다. 그림은 기본 배치(바 꺼짐)다.

### 영역

- **타이틀바** (최상단, OS별 CSD) → [`features/window-chrome/`](../window-chrome/index.md)
- **상단바** (타이틀바 아래, 켰을 때만) → [`features/top-bottom-bars/`](../top-bottom-bars/index.md)
- **사이드바** (좌측·우측, 켠 변마다) → [`features/sidebar/`](../sidebar/index.md). 세로 길이는 모서리 소유를 따른다: 사이드바가 모서리를 가지면(기본) 타이틀바 아래부터 창 아래 끝까지이고, 상·하 바가 모서리를 가지면 그 바 사이다.
- **작업 영역** (중앙) — Workspace/Pane/Tab/Surface 도메인 + 두 레벨 레이아웃 → [`features/work-area/`](../work-area/index.md). 탭 스트립 시각은 [`features/workspace-tabs/`](../workspace-tabs/index.md).
- **상태바** (작업 영역 하단. 하단바가 있으면 그 바로 위) → [`features/workspace-status-bar/`](../workspace-status-bar/index.md)
- **하단바** (창 맨 아래, 켰을 때만) → [`features/top-bottom-bars/`](../top-bottom-bars/index.md)

### 상태별 시각

- Workspace 0개/전환 등 상태는 각 하위 feature(사이드바·탭) 문서에서 다룬다. MainView 화면 자체는 영역 배치만 정의한다.

### 시각 소스

tasty-page `vendor/ui_kits/terminal/` — 전체 셸의 치수·색·영역 배치 단일 출처. 스크린샷: tasty-page `vendor/screens/sidebar-full.png`, `terminal-surface.png` 등.
