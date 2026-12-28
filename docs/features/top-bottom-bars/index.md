# 상단바·하단바 (Top and bottom bars)

- **Status**: Implemented
- **주체**: 로컬 사용자
- **설계**: 없음
- **코드**: `crates/tasty-settings/src/bars/`(설정과 위젯 목록 해석 `resolve.rs`), `src/adapters/ui/chrome/bay.rs`(배치), `src/adapters/ui/chrome/bars.rs`(본체 래퍼), `crates/tasty-sidebar/src/bar.rs`(공용 뷰)
- **화면**: [아래 절](#화면)

## 목적

[MainView](../main-view/index.md)의 위 변과 아래 변에 바를 하나씩 둔다. 바는 한 줄이고, 로고·알림·도구 모음 위젯을 사용자가 적은 순서대로 가로로 놓는다. [사이드바](../sidebar/index.md)와 같은 Bay 배치에 들어가며, 사이드바에 있던 로고와 알림을 바로 옮겨 놓을 수 있다.

## 내부 동작

### 켜기와 보임

- 바는 설정 `[bars.top] on`·`[bars.bottom] on`(기본 거짓)으로 켠다. 꺼진 바는 배치에 없고 아무것도 그리지 않는다.
- 켜진 바의 보임은 창마다의 상태(`MainViewState::top_bar_visible`·`bottom_bar_visible`)다. 새 창은 보임으로 시작하고, 이 값은 저장하지 않는다. 주차된 엔진을 다시 붙인 창은 그 뷰 상태의 값을 그대로 쓴다(사이드바와 같다).
- 바의 Collapse 항목을 누르면 그 바가 접힌다. 접힌 바는 자리를 차지하지 않고 작업 영역이 그 자리를 쓴다. 배치는 다음 프레임 앞에서 다시 정하고, 바뀌면 PTY 격자와 새 터미널의 기본 격자가 사이드바 접기와 같은 경로로 따라간다([Bay 레이아웃](../../dev-guide/bay-layout.md#메인-창)).
- 접힌 바는 작업 영역 변에 다시 여는 탭을 남긴다. 상단바 탭은 작업 영역 위 변 오른쪽 끝, 하단바 탭은 아래 변 왼쪽 끝에서 `bar-reopen-corner-inset`만큼 들어가 선다(`tasty_ui_widgets::bar_reopen_rect`). 탭을 누르면 그 바가 다시 보인다. 툴팁(상단 탭은 아래, 하단 탭은 위)은 "Show top bar"·"Show bottom bar"(4언어, `sidebar.show_top_bar_button`·`sidebar.show_bottom_bar_button`)다. 꺼진 바(`on = false`)는 Bay가 없으므로 접힘 값과 무관하게 탭도 없다. 상단 탭은 맨 오른쪽 pane 탭 줄 오른쪽 끝 빈 칸 안에 놓여, 탭이 넘치든 아니든 빈 칸만 덮고 스크롤 화살표·`+`·탭은 덮지 않는다. 탭 층·누름 양보·WebView 구멍은 사이드바 탭과 같은 규칙을 바마다 적용한다(`sidebar::reopen::draw_reopen_tabs`). 하단 탭은 상태바 왼쪽 끝에 서므로, 하단바가 접힌 동안 상태바의 보이는 첫 칸(브랜치, 원격 미러면 원격 칸, 저장소 밖이면 그다음 보이는 칸)은 탭 끝과 `space-xs` 뒤(UI 배율 1에서 48px, `tasty_ui_widgets::bar_reopen_status_lead`)에서 시작하고 바를 다시 열면 제자리로 돌아간다. 탭이 작업 영역을 덮는 규칙의 유일한 예외다.
- 상단바가 왼쪽 위 모서리를 가져 사이드바가 밴드 아래에서 시작하면, 접은 사이드바의 탭은 접기 버튼과 같은 창 안 높이에 선다. 사이드바가 모서리를 가지면 탭은 작업 영역 위 끝 안쪽에 선다. 사이드바에 접기 버튼(머리 행 버튼·Collapse 항목)이 없으면 탭은 변의 위 끝 기본 자리다.
- 명령 `toggle_top_bar`·`toggle_bottom_bar`는 Collapse 항목과 같이 그 바를 접고, 접힌 바를 다시 연다. 설정의 `on`은 바꾸지 않고, 꺼진 바에서는 아무것도 하지 않는다(키를 받지 않고 넘긴다). 기본 키는 없고 키 설정 탭의 General과 명령 팔레트("Toggle top bar"·"Toggle bottom bar")에서 쓴다. 키 진입점과 팔레트는 같은 상태 변경 함수(`MainViewState::toggle_bar`)를 부른다.
- 사이드바 접기(`toggle_left_sidebar`·`toggle_right_sidebar`)는 그 사이드바만 바꾸고 상·하 바에는 닿지 않는다. 사이드바를 접어도 상·하 바와 그 툴팁은 그대로 그린다.

### 자리와 두께

- 두께는 디자인 토큰 `band-height`에 UI 배율(`appearance.ui_scale`)을 곱해 반올림한 논리 px다(`bay::band_thickness`). 두께 설정은 없다.
- 상단바는 타이틀바 바로 아래에 서고 작업 영역은 그 아래에서 시작한다. 하단바는 창 아래 끝에 서고 상태바는 하단바 바로 위, 작업 영역 맨 아래 줄에 선다.
- 네 모서리는 `[bars.corners]`가 정한 변이 갖는다. 모서리를 가진 바는 창 끝까지 이어지고, 맞닿은 바는 그 바 앞에서 끝난다. 모서리를 가진 바가 접히거나 꺼지면 맞닿은 바가 그 모서리까지 이어진다. 기본은 네 모서리 모두 좌·우 변(사이드바)이다. 계산 규칙은 [Bay 레이아웃](../../dev-guide/bay-layout.md#규칙)에 있다.
- 메인 창 최소 크기(640×480)는 좌·우 wide 사이드바와 상·하 바를 가장 큰 UI 배율로 함께 두어도 작업 영역이 남는 크기다.

### 위젯

- 놓을 수 있는 위젯은 로고(`logo`), 알림(`notifications`), 도구 모음(`toolbar`)이다. 워크스페이스 목록은 사이드바에만 놓인다.
- 위젯 항목은 `{ kind, length, n }`이다. 길이는 UI 배율 1의 px(1 ~ 8192, 위는 8192)이고, 그리는 길이는 그 값 × UI 배율이다. 없거나 1 미만이거나 정수가 아니면 종류의 가로 시작 길이(로고 100, 알림 232, 도구 모음 376)로 읽는다. 바 양 끝 여백과 위젯 사이 1px 선은 위젯 길이와 따로 자리를 차지한다.
- 여백과 선을 포함한 내용 폭이 바보다 길면 바가 가로로 스크롤한다. 스크롤바는 앱의 다른 스크롤 영역과 같은 얇은 스크롤바이고 다른 표시는 없다. 짧으면 위젯이 바 시작에 서고 나머지는 바 바탕이다.
- 위젯 안 내용이 길이보다 길면 위젯 끝에서 자른다. 도구 모음은 라벨이 먼저 말줄임되고 아이콘·개수·chevron은 크기를 지킨다.
- **한 번만 놓는 위젯.** 로고·워크스페이스·알림은 창 전체에서 한 번, 도구 모음은 번호마다 한 번만 놓인다. 변 순서 왼쪽 → 위 → 오른쪽 → 아래, 목록 앞에서부터 보고 두 번째부터 버린다. 바의 켜짐과 무관하다. 그래서 로고를 상단바에 놓으려면 사이드바 목록에서 빼야 한다(앞선 사이드바의 로고가 남는다).
- **도구 모음 항목.** 도구 모음은 `[bars.toolbars]`의 그 번호(`n`) 목록을 그린다. 앱 항목은 `tools`·`plugins`·`accounts`·`settings`·`collapse`(그 바를 접음)이고, 같은 항목이 여러 도구 모음에 있어도 된다. 항목은 설정 창 Appearance › Toolbars에서 고친다. 앱이 모르는 id(손으로 적은 플러그인 id 등)는 저장 목록 그대로 남고, 그 자리에 `unknownItem` 글리프만 있는 아이콘 항목(Collapse와 같은 sm 크기)으로 선다. 툴팁은 id이고 누르면 아무 일도 없다. 번호가 없거나 범위 밖인 도구 모음은 새 번호(`[bars] next_toolbar`부터)와 빈 목록을 받는다.

### 바가 여는 것

- **툴팁**: 작업 영역 쪽에 뜬다. 상단바 항목은 아래, 하단바 항목은 위다. 대상은 도구 모음 항목(Collapse 포함)과 알림 요약이다. 보이게 그린 툴팁 사각형은 사이드바 툴팁과 같은 목록(`MainViewState::sidebar_tooltips`)에 더해져, WebView 위에서는 그 자리를 구멍으로 비운다.
- **도구 메뉴**: Tools 항목은 드롭다운이다. 상단바에서는 항목 아래에 왼쪽 끝을 맞춰 열고, 하단바에서는 항목 위에 왼쪽 끝을 맞춰 열며, 위로 열 자리가 모자라면 항목 아래로 연다. 메뉴를 연 바가 접히거나 꺼지거나 그 바의 위젯 목록이 바뀌면 메뉴가 닫힌다. 자리 규칙은 [도구 메뉴](../tools-menu/index.md#트리거)에 있다.
- **알림 요약**: 누르면 알림 팝업을 연다. 상단바는 요약 아래, 하단바는 요약 위(상태바와 작업 영역을 덮는다)에 `space-xs` 띄워 열고 왼쪽을 요약에 맞춘다. 단축키·명령 팔레트도 요약이 바에 보이면 같은 자리에 연다([알림](../notifications/index.md)).
- **Plugins·Settings**: 사이드바의 같은 항목과 같이 플러그인 창과 설정 창을 연다.
- 바 위젯에는 컨텍스트 메뉴가 없다.

### 입력

- 바와 위젯은 포인터만 받는다. 키보드 포커스를 받지 않으므로 Tab으로 닿지 않는다.
- 하단바는 창 아래 가장자리 전체에, 창 좌·우 끝까지 이어진 바는 좌·우 가장자리에도 걸린다. 도구 모음 항목·알림 요약·가로 스크롤바 위의 누름은 창 크기 조절보다 그 조작이 먼저이고, 빈 바탕의 누름은 크기 조절이다([윈도우 크롬](../window-chrome/index.md#리사이즈-엣지-위젯-우선순위-단일-모델)).
- 튜토리얼이 Tools·Plugins·Settings 버튼을 가리킬 때는 왼쪽 사이드바 → 오른쪽 사이드바 → 상단바 → 하단바 순서로, 같은 바 안에서는 목록 순서로 이번 패스에 보인 첫 버튼을 고른다(`bars::tutorial_anchor`). 사이드바를 접고 상단바에 도구 모음을 둔 상태면 상단바 버튼을 강조한다.

### 적용 시점

설정 파일을 직접 고치면 다시 시작한 뒤 열린 창에 들어간다. debug 빌드의 `tasty debug settings apply`는 라이브 설정을 바꾸고 다음 프레임 배치에 바로 들어간다. 키와 값 규칙은 [설정](../settings/index.md)에 있다.

## 인터페이스

- **사용자**: 설정 창 Appearance › Bars·Toolbars([설정 — 바 배치](../settings/index.md#바-배치--appearance--bars)), 설정 파일의 `[bars.top]`·`[bars.bottom]`·`[bars.corners]`·`[bars.toolbars]`. 바의 Collapse 항목(접기), Tools·Plugins·Accounts·Settings 항목, 알림 요약. 명령 `toggle_top_bar`·`toggle_bottom_bar`(키 설정·명령 팔레트).
- **AI Agent**: 바를 조작하는 IPC는 없다. debug 빌드의 `debug.info`가 포커스된 메인 창의 `top_bar_height`·`bottom_bar_height`(논리 px, 접혔거나 꺼졌으면 0)를 낸다([debug IPC](../../dev-guide/debug-ipc.md)).

## 비-목표

- 플러그인 위젯, 매립형 팝업 위젯.
- 바 두께 설정.

## Acceptance Criteria

- Given 기본 설정 When 메인 창을 연다 Then 상단바·하단바가 없고 `debug.info`의 `top_bar_height`·`bottom_bar_height`는 0이다.
- Given `[bars.top] on = true` When 메인 창을 연다 Then 타이틀바 아래에 상단바가 서고 `top_bar_height`는 UI 배율 small·medium·large에서 27·32·38이다.
- Given `[bars.bottom] on = true` When 메인 창을 연다 Then 상태바가 하단바 바로 위에 선다.
- Given 사이드바와 상단바에 알림 위젯이 하나씩 When 설정을 읽는다 Then 사이드바의 알림이 남고 상단바의 알림은 버려진다. 사이드바가 꺼져 있어도 같다.
- Given 꺼진 상단바와 켜진 하단바에 로고가 하나씩, 사이드바에 로고가 없음 When 설정을 읽는다 Then 상단바의 로고가 남고 하단바의 로고는 버려진다.
- Given 번호 없는 상단바 도구 모음 When 설정을 읽는다 Then 새 번호의 빈 도구 모음이고 `next_toolbar`가 오른다.
- Given `length`가 없거나 0·음수이거나 `"fill"`이 아닌 글자(`length = "x"`, 상·하 바의 `"fill"`)인 위젯 When 설정을 읽는다 Then 그 종류의 시작 길이로 읽는다. `length = true`·`n = "1"`·`on = 1`처럼 타입이 틀린 값은 다른 설정 키와 같은 파싱 오류 경로(파일 전체를 기본값으로 읽음)로 간다.
- Given 상단바의 Collapse 항목 When 누른다 Then 상단바가 접히고 작업 영역이 그 자리를 차지하며 `top_bar_height`는 0이다.
- Given 상단바의 Tools 항목 When 누른다 Then 도구 메뉴가 항목 아래에 왼쪽 끝을 맞춰 열리고 그 항목만 누른 바탕으로 남는다.
- Given 상단바 항목 When 포인터를 올린다 Then 툴팁이 항목 아래에 뜬다. 하단바 항목은 위에 뜬다.
- Given 상단바의 알림 요약 When 누른다 Then 알림 팝업이 요약 아래 `space-xs`에 왼쪽을 맞춰 열린다. 하단바는 요약 위다.
- Given 켜진 상단바와 `toggle_top_bar`에 묶은 키 When 키를 누른다 Then 상단바가 접히고, 다시 누르면 열린다. 꺼진 상단바에서는 아무것도 바뀌지 않는다.

> GUI 컴포넌트라 시각은 스크린샷으로, 배치 값은 `debug.info`와 `tasty debug settings apply`로 확인한다.

## 구현

- 설정: `crates/tasty-settings/src/bars/`(`BandSettings`, `CornerSettings`, 위젯 항목 `widget.rs`, 네 변·도구 모음 해석 `BarsSettings::resolve`와 디스크 정규화 `BarsSettings::normalize_bars`, `resolve.rs`). 디스크 정규화와 라이브 값 해석이 같은 해석 함수를 쓴다.
- 배치: `src/adapters/ui/chrome/bay.rs`(`main_layout_shown`, `BarsShown`, `band_thickness`, `bay_rect`), 프레임 확정 `src/state/frame_layout.rs`(`settle_bay_layout`).
- 그리기: `src/adapters/ui/chrome/bars.rs`(`draw_bars`, 도구 모음 항목 `toolbar_items`, 사이드바 입력 `SidebarWidgets`, `tutorial_anchor`), 공용 뷰 `crates/tasty-sidebar/src/bar.rs`(`draw_bar_view`). 갤러리 표본도 같은 공용 뷰를 쓴다.

## 화면

- **상위 화면**: [MainView 전체 레이아웃](../main-view/index.md#화면)의 위 변과 아래 변
- **시각 소스**: tasty-page `vendor/ui_kits/terminal/bay.jsx`

### 레이아웃

```
┌────────────────────────────────────────────────┐
│ 타이틀바                                        │
├────────────────────────────────────────────────┤
│ [tasty.] │ 알림 요약 │ Tools ▾ Plugins Settings ^│  상단바
├──────┬─────────────────────────────────────────┤
│ 사이드바│ 작업 영역(탭 줄·surface)                 │
│      │                                         │
│      ├─────────────────────────────────────────┤
│      │ 상태바                                   │
├──────┴─────────────────────────────────────────┤
│ 하단바                                          │
└────────────────────────────────────────────────┘
```

모서리 소유에 따라 사이드바가 바 사이를 창 끝까지 잇거나 바가 사이드바 위·아래를 잇는다. 그림은 위·아래 모서리를 모두 상·하 바가 가진 경우다.

### UI 요소 인벤토리

- **바**: 바탕 `bg-sidebar`, 작업 영역 쪽 변에 1px 구분선(`separator`, `border-width`), 양 끝 여백 `band-pad-x`, 위젯 사이 세로 1px 선(위아래로 `band-separator-inset` 들임).
- **로고**는 귤색 키캡과 워드마크를 한 줄에 놓은 버튼이다. 누르면 [사이드바의 로고 버튼](../sidebar/index.md)과 같은 Tasty 정보 팝업이 열린다. 접기 버튼은 따로 두지 않는다.
- **알림**: 1행 요약. 바 높이 가운데에 서고, 미리보기 줄과 요약 자체의 가로선이 없다. 동작은 [알림](../notifications/index.md).
- **도구 모음**: 가로 ghost 버튼, 간격 `toolbar-item-gap-inline`.
  - Tools — 라벨 뒤 `chevronDown`(`toolbar-dropdown-glyph-size`). 메뉴가 열린 동안 그 항목만 누른 바탕. → [도구 메뉴](../tools-menu/index.md)
  - Plugins — 주의가 필요한 플러그인이 있으면 개수 Badge. → [플러그인](../plugin-system/index.md#화면)
  - Settings → [설정](../settings/index.md)
  - Collapse — 아이콘만 있는 버튼, 라벨은 툴팁. 글리프는 상단바 `chevronUp`, 하단바 `chevronDown`.

### 상태별 시각

- **꺼짐**: 바가 없다.
- **접힘**: 바가 자리를 차지하지 않고, 그 변에 다시 여는 탭이 선다.
- **넘침**: 바 아래쪽에 얇은 가로 스크롤바.
- **항목**: rest·hover·press, 드롭다운이 열린 항목은 누른 바탕.

### 시각 소스

tasty-page `vendor/ui_kits/terminal/bay.jsx`(`Bar`·`Widget`·`LogoWidget`·`NotificationsWidget`·`Toolbar`·`ToolbarItem`·`placeDropdown`·`placeNotifications`·`keepInRoom`), `vendor/ui_kits/terminal/bar_commands_copy.js`와 갤러리 `vendor/gallery/layouts/bars.jsx`. 앱 갤러리 표본: Layouts › Bars and widgets `bar-widgets-logo-notifications-toolbar`, `notifications-popup-from-a-top-or-bottom-bar`, `bar-toggle-commands`, `bar-and-widget-overflow`. 토큰 대응은 [디자인 토큰 매핑](../../design/systems/design-token-mapping.md)에 있다.
