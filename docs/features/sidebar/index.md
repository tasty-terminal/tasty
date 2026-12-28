# 사이드바 (Sidebar)

- **Status**: Implemented
- **주체**: 로컬 사용자 (원격 접속 사용자는 mirror 로 봄)
- **설계**: 없음
- **코드**: `src/adapters/ui/chrome/sidebar/`(상태를 읽는 래퍼), `crates/tasty-sidebar/`(뷰와 위젯)
- **화면**: [아래 절](#화면)

## 목적

[MainView](../main-view/index.md)의 왼쪽·오른쪽 패널(설정 `[bars.left]`·`[bars.right]`의 `on`, 기본 왼쪽만). 두 변에 함께 설 수 있다. 워크스페이스를 전환·관리하고, 도구/플러그인/설정으로 들어가는 진입점을 모아둔 영역.

## 내부 동작

### 두 상태 — 보임 / 숨김

사이드바는 사이드바마다 보이거나 숨는다(창 상태 `MainViewState::sidebar_visible`, 왼쪽·오른쪽 따로, 저장하지 않음). 그 사이드바의 접기 버튼(머리 행 버튼이나 Collapse 항목), 그 변의 명령(`toggle_left_sidebar`: 기본 `ctrl+shift+b`, mac 프리셋 `alt+shift+b` / `toggle_right_sidebar`: 기본 키 없음)과 그 명령의 팔레트 항목, 다시 여는 탭이 그 사이드바의 상태만 바꾼다. 두 사이드바를 함께 다루는 명령은 없다. 명령은 그 변의 사이드바가 켜졌을(`on`) 때만 접고 펼치며, 꺼진 사이드바에서는 아무것도 바꾸지 않고 키를 다음 처리자로 넘긴다(`MainViewState::toggle_bar`, 상·하 바 명령과 같은 함수). 옛 `[keybindings] toggle_sidebar`는 변환 없이 무시되고 다음 저장에서 빠진다. 숨기면 그 사이드바는 아무것도 그리지 않고 작업 영역이 그 자리를 차지한다. 좁은 아이콘 레일은 없다.

숨긴 동안 작업 영역에서 그 사이드바가 있던 변(왼쪽 사이드바면 왼쪽 변, 오른쪽 사이드바면 오른쪽 변)에 그 사이드바의 다시 여는 탭이 선다(`src/adapters/ui/chrome/sidebar/reopen.rs`, 위젯은 `tasty_ui_widgets::bar_reopen_button`). 두 사이드바를 모두 접으면 탭이 둘이다. 누르면 그 사이드바만 다시 보인다. 포인터를 올리면 "사이드바 보기"(`sidebar.show_button`) 툴팁이 작업 영역 쪽(왼쪽 변이면 오른쪽, 오른쪽 변이면 왼쪽)으로 뜬다. 탭은 포인터만 받고 키보드 정지점이 아니다. 키보드로는 그 변의 명령으로 연다.

- **자리.** 탭은 작업 영역(`bay::reopen_area`: 타이틀바 아래에서 Bay가 남긴 영역, 탭 줄·surface·상태 바 포함)의 변을 따라 선다. 세로 자리는 그 사이드바의 접기 버튼(머리 행 버튼, 없으면 목록 순서로 첫 Collapse 항목) 높이 기록(`MainViewState::sidebar_reopen_along`, 사이드바마다)에서 정하고, 창이 낮아져도 기록은 바꾸지 않는다. 기록은 버튼이 일부라도 보인 패스에 버튼의 클립 전 위 끝을 적는다. 스크롤로 버튼 윗부분만 가려졌으면 가려진 경계가 아니라 버튼 위 끝이고, 완전히 가려진 패스에는 마지막 기록이 남는다. 설정이 바뀌어 그 사이드바의 접기 원천(`CollapseSource`)이 달라지면 기록을 버린다. 상단바가 보일 때의 환산과 접기 버튼이 없을 때의 기본 자리도 있다. 정확한 규칙은 `src/adapters/ui/chrome/sidebar/reopen.rs`의 `draw_tab`과 그 시험(`src/adapters/ui/chrome/sidebar/tests/reopen_tests.rs`의 `the_tab_stands_where_the_collapse_button_was`, `the_sidebar_tab_keeps_the_collapse_height_below_a_top_bar`, `two_folded_sidebars_reopen_from_their_own_tabs`, `src/adapters/ui/chrome/tests/bars_tests.rs`의 `the_reopen_height_keeps_the_collapse_button_top_while_it_scrolls_away`)이 정본이다.
- **층.** 탭은 탭 줄·상태 바 위, 팝업 아래다. 배너 층의 하위 층으로 탭 바·상태 바와 묶이고 그 묶음의 맨 위에 선다(`gpu/egui_bridge.rs`의 `enforce_foreground_z_order`). 배너 카드가 탭 자리와 겹치는 프레임에는 탭을 그리지 않고 누름도 받지 않는다.
- **덮는 자리.** 탭이 서 있는 동안 그 아래(기본 높이에서 왼쪽 변이면 맨 왼쪽 pane 탭 줄의 첫 탭 왼쪽 일부, 오른쪽 변이면 맨 오른쪽 pane 탭 줄 오른쪽 끝의 빈 칸)는 눌리지 않는다. 작업 영역은 탭을 위해 비켜서지 않는다. 오른쪽 탭은 맨 오른쪽 pane 탭 줄의 마지막 16px을 덮는다. 그 자리는 탭 줄 오른쪽 끝의 빈 칸(`tab-strip-action-slot`, 예전 분할·검색 버튼 자리)이다. 탭이 넘쳐도 그 빈 칸은 줄지 않고 오른쪽 끝에 남으며 오른쪽 스크롤 화살표와 `+`는 그 왼쪽에 선다. 그래서 넘치든 아니든 오른쪽 탭과 상단바 탭은 빈 칸만 덮고 화살표·`+`·탭은 덮지 않는다(정본 탭 줄 규격과 다시 여는 탭 노트가 같은 규칙이다).
- **창 크기 조절.** 탭 위에서는 창 가장자리 리사이즈보다 탭이 먼저다. 창은 지금 포인터 아래 맨 위 층이 탭(어느 사이드바·바의 것이든)인지로 판정한다(`view/main/mouse.rs`의 `pointer_on_reopen_tab`). 탭 밖 가장자리에서는 리사이즈가 그대로다. 탭이 포인터 아래에서 사라지거나 숨긴 채 변을 바꿔 반대편으로 옮기면 포인터가 움직이지 않아도 리사이즈 커서를 다시 정한다.
- **같은 프레임.** 한 프레임의 사이드바·탭·작업 영역은 프레임 앞에서 확정한 배치(`bay::sidebar_shown(layout, side)`)를 함께 읽는다. 버튼·탭·단축키가 바꾼 보임은 다음 프레임 배치부터 반영된다.

### 폭

full 의 폭은 그 사이드바가 선 변의 폭 단계가 정한다. 단계는 `narrow` 176 · `medium` 212(기본) · `wide` 256 셋이고 값은 디자인 토큰 `sidebar-width-*`다(`tasty_settings::sidebar_width_for`). 폭은 UI 배율(`appearance.ui_scale`)과 관계없는 px이고, 배율은 사이드바 안쪽 내용(글자·행·간격)에만 적용된다. 숨김은 0 이다. 끌어서 폭을 바꾸는 경로는 없다(`resizable(false)`). 부팅은 펼친 상태로 시작하므로 첫 터미널 격자도 켜진 사이드바 모두의 폭을 뺀 영역으로 계산한다. 이 폭은 메인 창 배치의 Bay 두께로 들어가고(`adapters::ui::bay::main_layout`), 작업 영역과 부팅 격자가 그 배치에서 나온다([Bay 레이아웃](../../dev-guide/bay-layout.md)).

폭 단계는 변마다 따로 저장한다(최상위 표 `[bars]`의 `[bars.left] width`, `[bars.right] width`, 기본 `"medium"`). 값은 문자열이며, 모르는 값은 medium으로 읽고 설정 정규화(첫 GUI 부팅, 파일 읽기, 새 창)가 medium으로 고친다. 설정 창 Appearance › Bars의 `Width`에서 고르거나, `config.toml`을 고친 뒤 다시 시작하거나 debug 빌드의 `tasty debug settings apply`로 바꾼다([설정 — 바 배치](../settings/index.md#바-배치--appearance--bars)).

### 변 — 왼쪽 / 오른쪽

사이드바는 `[bars.left] on`·`[bars.right] on`이 켠 변마다 선다(기본 왼쪽만 켜짐). 둘 다 켜면 두 사이드바가 함께 서고 작업 영역은 그 사이다. 둘 다 끄면 사이드바가 없다. 폭은 그 변의 단계(`[bars.right] width` 등)다. 설정 창 Appearance › Bars의 `Use this bar`가 변마다 켜고 끈다. 예전 `[bars] sidebar`는 은퇴한 키라 경고 로그를 남기고 무시하며(값을 옮기지 않으므로 그 키만 적은 파일은 왼쪽 사이드바로 시작한다) 다음 저장에서 빠진다.

- **내용.** 오른쪽 사이드바도 위젯 순서와 읽는 방향이 왼쪽과 같다. 변을 따라 바뀌는 것은 구분선 자리, 접기 글리프, 여는 것의 방향뿐이다.
- **두 사이드바의 상태.** 두 사이드바는 한 패스에 각자 그린다(`adapters::ui::draw`의 `draw_sidebars`). 왼쪽 사이드바는 루트 id `workspace_sidebar`와 범위 `SidebarScope::MAIN`을 그대로 쓰고, 오른쪽 사이드바는 변을 넣은 새 값(`workspace_sidebar_right`, `bars::RIGHT_SIDEBAR_SCOPE`)을 쓴다. 그래서 스크롤 위치·카드 hover·활성 행 추적·앵커·도구 메뉴가 두 사이드바 사이에 섞이지 않는다. 튜토리얼은 왼쪽 → 오른쪽 → 위 → 아래 순으로 처음 그린 후보를 가리킨다.
- **구분선.** 1px 구분선은 사이드바마다 작업 영역과 만나는 변(오른쪽 사이드바면 사이드바 왼쪽)에 선다. 사이드바를 그리는 사각형이 작업 영역과 같은 배치 결과(`bay::bay_rect`)이고 선은 그 변의 전체 길이이며, 색은 양쪽 모두 `separator`, 굵기는 `border-width`다.
- **접기 글리프.** 사이드바가 접히는 창 변을 가리킨다: 왼쪽 사이드바는 `chevronsLeft`, 오른쪽 사이드바는 `chevronsRight`. 사이드바 crate는 자기가 선 변을 모르고 props의 작업 영역 방향(`WorkAreaSide`)으로 정한다.
- **여는 것.** 작업 영역 쪽으로 연다. 알림 팝업은 오른쪽 사이드바에서 팝업 오른쪽 끝이 요약 왼쪽에서 `space-xs` 떨어진 자리에 열리고, 도구 메뉴는 버튼 오른쪽 끝에 맞춘다. 사이드바 항목(접기 버튼·알림 요약·워크스페이스 행)의 툴팁은 두 변 모두 작업 영역 쪽에 뜬다. 왼쪽 사이드바면 항목 오른쪽, 오른쪽 사이드바면 항목 왼쪽이다. 행 툴팁은 모든 행에서 이름을 보이고, 로딩 중인 행이면 로딩 줄을 더한다. 행 안 작은 표시(거절 표지·점유 점·숫자 칸·REMOTE 줄)의 툴팁은 그 표시를 설명하므로 두 변 모두 표시 위에 오른쪽 변을 표시에 맞춰 뜨고(`Tooltip::above_end`), 그 위에서는 행 툴팁이 뜨지 않는다. 컨텍스트 메뉴는 두 변 모두 포인터 자리에 열린다.
- **WebView 위 툴팁.** 작업 영역 쪽으로 뜬 툴팁은 WebView 위에 설 수 있다. 사이드바가 이번 패스에 실제로 보인 툴팁 사각형을 창 상태(`MainViewState::sidebar_tooltips`)에 남기고, 다시 여는 탭과 같은 구멍 목록에 더해 WebView가 그 자리를 그리지 않고 포인터 입력도 받지 않게 한다(`sidebar::full::webview_holes`). 툴팁이 사라진 패스에는 구멍도 빠진다.
- **좁은 창.** 메인 창의 최소 크기(640×480, `bay::MIN_WINDOW_SIZE`)는 좌·우에 wide 사이드바를 함께 두어도 가운데가 남는 크기다. 팝업은 작업 영역 쪽 자리에 놓인 뒤 팝업 관리자가 제 크기를 지킨 채 축마다 따로 창 안으로 민다(정본 키트 `keepInRoom`). 작업 영역이 팝업보다 좁으면 팝업이 연 사이드바 위에 겹치고, 창보다 큰 팝업만 창 크기로 줄인다.

예전 `appearance.sidebar_width` 는 읽었지만 적용되지 않던 키라 폐기했다. 이 키가 남은 config.toml 도 오류 없이 읽고, 경고 로그(`settings key appearance.sidebar_width is no longer used …`, 대신 정하는 설정 `bars.left.width, bars.right.width`)를 남긴 뒤 무시한다. 다음 저장에서 키가 빠진다(`Settings::RETIRED_KEYS`).

### 영역 구성

펼친 사이드바는 그 변의 설정 위젯 목록(`[bars.left] widgets`·`[bars.right] widgets`)을 위에서부터 쌓는다. 기본은 왼쪽 사이드바의 로고(40)·워크스페이스(채우기)·알림(60)·도구 모음 1(120)이다(정본 `DEFAULT_BARS`). 위젯 항목은 `{ kind, length, n }`이고 해석은 설정 crate의 `BarsSettings::resolve` 하나가 한다(디스크 정규화와 라이브 읽기가 같은 함수, [상단바·하단바 — 설정](../top-bottom-bars/index.md)). 자리 계산은 [Bay 레이아웃](../../dev-guide/bay-layout.md#bay-안의-위젯-목록)의 `solve_stack`이 한다.

| 위젯 | `kind` | 자식 id salt | 길이 |
|---|---|---|---|
| 머리(로고) | `logo` | `tasty.header` | 설정 px |
| 워크스페이스 | `workspaces` | `tasty.workspaces` | 설정 px 또는 `"fill"`(남는 높이 전부) |
| 알림 | `notifications` | `tasty.notifications` | 설정 px |
| 도구 모음 | `toolbar` | `(tasty.toolbar, n)` | 설정 px |

- 길이는 사용자 값이고 UI 배율 안의 px다(설정 값 × `appearance.ui_scale`). 내용을 따라 늘거나 줄지 않는다. 내용이 길이보다 길면 위젯 끝에서 잘리고, 짧으면 위젯 시작에 선다. 유효한 정수는 1 ~ 8192이고 그 밖(없음·0·음수·엉뚱한 문자열·로고 등의 `"fill"`)은 그 종류의 시작 길이(로고 40, 알림 60, 도구 모음 120, 워크스페이스 채우기)로 읽고 정규화가 고친다. 8192 위는 8192다.
- 기본 사이드바는 머리 행이 40, 알림이 60, 도구 모음이 120이다.
- 고정 길이의 합이 사이드바보다 길면 사이드바 전체가 세로로 스크롤된다. 워크스페이스 목록은 제 길이 안에서 따로 스크롤한다.
- 워크스페이스 위젯은 좌·우 사이드바에만 선다. 로고·워크스페이스·알림은 창 전체에서 한 번만, 도구 모음은 번호마다 한 번만 놓인다. 여러 번 적혔으면 변 순서 왼쪽 → 위 → 오른쪽 → 아래, 목록 앞의 첫 것만 남는다(꺼진 바도 센다). 목록은 본체가 해석해 위젯 한 건씩(`SidebarWidgetSpec`: 종류·길이·도구 모음 항목·번호·열린 Tools)으로 넘기고(`adapters::ui::bars::SidebarWidgets`), 사이드바 crate는 받은 목록만 그린다.
- **머리 행 접기 버튼.** 사이드바에 로고가 있고 그 사이드바 도구 모음 어디에도 Collapse 항목이 없으면 로고 줄 끝에 접기 버튼을 그린다(기본 배치). Collapse 항목이 하나라도 있으면 로고만 그린다. 다시 여는 탭은 그 사이드바의 접기 버튼(머리 행 버튼 또는 목록 순서로 첫 Collapse 항목)의 마지막 높이에 서고, 둘 다 없으면 변의 기본 자리다. 설정이 바뀌어 원천이 달라지면 옛 높이를 버린다(`MainViewState::sidebar_collapse_source`).
- **위젯 사이 선.** 첫 위젯이 아닌 위젯은 위 끝에 1px 선(`border-width`, `separator`, 사이드바 전폭, 들임 없음)을 갖는다. 예외는 워크스페이스 목록 하나다. 이 목록은 카테고리 설정과 관계없이 제 머리(카테고리 꺼짐이면 heading과 그 아래 선, 켜짐이면 첫 카테고리 헤더의 위 테두리)로 시작하므로 그 위에는 선이 없다. 첫 위젯 앞과 마지막 위젯 뒤에도 선이 없어 위젯이 하나이거나 없으면 선도 없다. 그래서 기본 배치는 머리 행 아래에 선이 없고 알림 위·도구 모음 위에 하나씩 있다. 첫 자리의 알림·도구 모음은 위 선이 없고, 첫 자리가 아닌 머리 행은 위 선이 생긴다. 선은 사이드바 목록(`widgets::draw_stack`)이 위젯 자리 위 끝에 긋고, 그리기만 하며 포인터를 받지 않는다(정본 `bay.jsx` 위젯 사이 선 규칙, tasty-page 6a46b01ddd). 상·하단바의 위젯 사이 선(모든 이웃 사이, `band-separator-inset` 들임)은 따로다([상단바·하단바](../top-bottom-bars/index.md)).
- **도구 모음.** `[bars.toolbars]`의 그 번호 목록을 위에서부터 그린다. 앱 항목은 `tools`(드롭다운)·`plugins`(확인 필요 배지)·`accounts`·`settings`·`collapse`(아이콘만, 그 사이드바를 접음)다. 앱이 모르는 id는 저장 목록에 그대로 남고, 행 시작(`space-xs` 들임)에 `unknownItem` 글리프만 있는 아이콘 항목으로 선다. 툴팁은 id이고 누르면 아무 일도 없다. 빈 목록은 바탕과 길이만 차지한다. 항목은 설정 창 Appearance › Toolbars에서 고친다. 같은 사이드바의 도구 모음 둘은 자식 id·앵커·Tools 메뉴가 위젯 자리로 갈린다.

위젯별 내용:

- **머리**에는 로고 버튼과 접기 버튼이 있다. 귤색 키캡과 `tasty` 글자, 그 사이 여백까지 한 번에 눌리는 영역이다.
  - 로고를 누르면 **Tasty 정보** 팝업에 현재 버전과 프로그램 설명이 나온다. 홈페이지와 GitHub 버튼은 기본 브라우저에서 각각 Tasty 홈페이지와 소스 저장소를 연다.
  - 닫기 버튼이나 제목줄의 ×를 누르면 닫힌다. 팝업에 포커스가 있으면 Enter나 Esc로도 닫을 수 있다. 다른 안내가 열려 있으면 그 안내가 끝난 뒤 표시하며, 로고를 여러 번 눌러도 같은 정보가 중복으로 쌓이지 않는다.
- **워크스페이스**: "Workspaces" heading + 워크스페이스 카드 목록 + New workspace 버튼.
  - **카테고리 토글 on** (설정 → 일반 → "워크스페이스 카테고리", `workspace_categories_enabled`): 같은 영역이 **카테고리 섹션으로 그룹 렌더**된다 — 카테고리 헤더 + 소속 카드 — 그리고 New workspace 버튼은 숨는다. 섹션·헤더의 동작과 시각은 [`features/workspace-category/`](../workspace-category/index.md) 가 정의한다.
- **알림과 도구 모음**: 현재 창의 미확인 알림 요약, 구분선 아래 그 도구 모음의 항목 버튼(기본 도구 / 플러그인 / 설정). 알림 요약은 레벨별 숫자와 최신 미확인 제목을 표시한다. 워크스페이스 attention 배지와 별도이며 [알림](../notifications/index.md)에서 동작을 정의한다.

### 워크스페이스 조작

- **전환**: 카드 클릭 → 해당 Workspace 활성.
- **활성 카드 자동 스크롤**: 전환(클릭·quick-switch 단축키·카테고리 경계 이동 등, 전부 단일 관문
  `MainViewState::switch_workspace` 경유) 으로 활성 Workspace 가 바뀌었을 때 그 카드가 목록
  `ScrollArea` 뷰포트 밖이면 자동으로 스크롤해 보이게 한다. 활성 인덱스가 실제로 바뀐
  프레임에만 최소 이동으로 보정하므로(egui `scroll_to_rect`, align 없음) 사용자가 수동으로
  스크롤해 둔 상태를 매 프레임 덮어쓰지 않는다. 숨기고 다시 여는 일 자체는 활성 Workspace 와
  목록 스크롤 위치를 바꾸지 않는다. 숨긴 동안 전환했으면 다시 열 때 같은 규칙이 적용되어, 마지막으로
  그린 활성 인덱스와 지금 활성 인덱스가 다르고 그 카드가 그려지면 스크롤한다. 원래 Workspace 로
  돌아왔거나 활성 카드의 카테고리가 접혀 있으면 스크롤하지 않는다.
- **재정렬**: 카드 drag-and-drop (full). 카테고리 토글 on 이면 다른 카테고리 섹션에 드롭해 소속을 옮기는 경로가 추가된다 → [`features/workspace-category/`](../workspace-category/index.md).
  같은 목록·카테고리 안에서는 표시선의 삽입 슬롯에 놓인다. 이동 전 슬롯을 이동 후 전역 인덱스로
  바꿀 때 아래 방향은 한 칸 보정하며, 자기 앞뒤 슬롯은 순서를 바꾸지 않는다.
- **생성**: New workspace 버튼(좌클릭) / 우클릭 → 프리셋으로 생성 — 카테고리 토글 off 일 때. on 이면 버튼이 숨고 카테고리 카테고리 헤더 메뉴의 Add workspace 로 생성한다 (경로 전체는 → [`features/workspace-category/`](../workspace-category/index.md)).
- **hover**: 포인터를 올리면 카드 전체를 `overlay-hover`로, 누르면 `overlay-active`로 채운다. 선택 카드는 `surface-active` 위에 같은 overlay를 합성한다. 채움은 점·스피너·키캡·글자 아래에 깐다. 이름·mirror 글리프·부제의 색은 `RowState`가 상태별로 고른다. hover 판정은 카드 전체의 클릭 응답을 따른다.
- **실행 중 surface 개수**: 펼친 행의 점 칸 바로 뒤, 이름 앞에 채움 없는 mono 숫자로 표시한다. 기준은 실행 중 점과 같은 `busy_count`다. 숨은 탭의 터미널을 세고 플러그인 surface와 markdown·explorer는 세지 않는다. 값이 0이면 숫자와 툴팁이 없고 칸은 비워 두므로 이름 위치가 그대로다. 100 이상은 `99+`이고 그 행의 칸만 늘어나 이름·REMOTE 줄·부제·설명이 함께 밀린다. 숫자 칸에 포인터를 올리면 `sidebar.running_surfaces_tooltip` 툴팁이 정확한 값을 보여 준다. 행의 전환·드래그·우클릭은 숫자 칸 위에서도 같다. 드래그 고스트에는 숫자가 없다.
- **attach 인디케이터**: 다른 client(원격 사용자)가 그 Workspace 를 점유 중이면 status dot 둘레의 attached ring(`border_attached`, 활성 행은 `status-dot-attached-ring-active` — red 는 error 전용) ([점유 모델](../../concepts/actors.md)). 점 칸에 포인터를 올리면 `attach.occupied_workspace` 툴팁을 띄운다. 카드 전체가 클릭 위젯이라 egui 는 그보다 먼저 등록한 hover 영역을 hover 로 보지 않는다. 점 칸과 아래 REMOTE 줄의 툴팁 영역은 카드 응답 뒤에 등록한다.
- **mirror 인디케이터**: 그 Workspace 가 원격 인스턴스의 로컬 mirror([remote-attach](../remote-attach/index.md))이면 이름과 subtitle 사이 별도 줄에 `workspace-mirror-fg` 글리프(`>_→`, 활성 행은 `workspace-mirror-fg-active`)와 Tag `info` "REMOTE" 를 표시한다. 좌측 status dot 은 실행상태(running/idle) 전용이라 mirror 색을 싣지 않으며, notif(우상단)·attached(둘레 ring)와 시각 채널이 분리된다. full 의 REMOTE 줄에 포인터를 올리면 `attach.mirror_workspace` 툴팁을 띄운다. 로딩 중인 카드의 툴팁 둘째 줄은 점 칸과 REMOTE 줄에서는 띄우지 않아 두 툴팁이 겹치지 않는다.

## 인터페이스

- **사용자**: 클릭(전환/버튼), 드래그(재정렬), 숨기기와 다시 열기.
- **워크스페이스 영역의 카테고리 조작은 다른 기능으로 위임** (토글 on 시 헤더 클릭/우클릭·섹션 간 드래그): → [`features/workspace-category/`](../workspace-category/index.md)
- **하단 버튼은 다른 기능으로 위임** (세부 동작은 각 기능 문서 참고):
  - 알림 요약 → [`features/notifications/`](../notifications/index.md)
  - 도구 버튼 → [`features/tools-menu/`](../tools-menu/index.md)
  - 플러그인 버튼 → [`features/plugin-system/`](../plugin-system/index.md)
  - 설정 버튼 → [`features/settings/`](../settings/index.md)

## 비-목표

- 워크스페이스/Pane/Tab/Surface 자체의 동작 정의 — 사이드바는 *전환·목록* 만. 도메인은 [구조 계층](../../concepts/hierarchy.md) 및 해당 feature.
- 도구/플러그인/설정 *창의 내용* — 버튼은 진입점일 뿐, 내용은 각 feature.
- 카테고리 자체의 동작(CRUD·전환·접힘 영속·키캡) — 사이드바는 그룹 렌더의 *자리* 만 제공, 동작은 [`features/workspace-category/`](../workspace-category/index.md).

## Acceptance Criteria

- 사이드바의 접기 버튼을 누르거나 그 변의 명령(`toggle_left_sidebar`·`toggle_right_sidebar`)을 쓰면 그 사이드바만 숨고, 작업 영역에서 그 사이드바가 있던 변에 다시 여는 탭이 선다(세로 자리는 위 "자리" 항목의 정본 함수와 시험). 탭을 누르거나 그 명령을 다시 쓰면 그 사이드바만 보인다. 꺼진 사이드바의 명령은 아무것도 하지 않는다.
- 두 사이드바를 켜면 둘 다 서고, 작업 영역·첫 터미널 격자는 두 폭을 함께 뺀다. 오른쪽만 접으면 같은 프레임에 터미널 격자가 오른쪽 폭만큼 넓어진다.
- 숨기고 다시 열어도 활성 Workspace 와 목록 스크롤 위치는 그대로다.
- 다시 여는 탭은 키보드 포커스를 받지 않고, 탭 위에서는 창 리사이즈가 시작되지 않는다. 배너 카드가 탭 자리를 덮으면 탭이 그려지지 않고 눌리지 않는다.
- 워크스페이스 카드 클릭 시 해당 Workspace 로 전환된다.
- Given 평면 목록 A B C D When A를 C와 D 사이의 표시선에 놓는다 Then 순서는 B C A D가 된다. 위 방향과 목록 처음·끝도 표시선의 슬롯과 결과가 일치한다.
- Given 워크스페이스 카드를 드래그 중 When 자기 바로 앞이나 바로 뒤 슬롯에 놓는다 Then 순서 변경을 요청하지 않는다. 카테고리 안에서 전역 인덱스가 떨어져 있는 이웃 카드도 같다.
- Given 카테고리 normal에 a0 a1, 다음 섹션에 b0 b1이 있다 When a0를 normal의 마지막 카드 아래에 놓는다 Then 표시선은 normal 안의 a1 아래에 있고 normal 순서는 a1 a0가 된다. 슬롯 후보는 포인터가 속한 섹션의 카드만 사용한다.
- Given 빈·접힌 카테고리에 카드를 드래그한다 When 그 섹션에 포인터가 있다 Then 표시선은 해당 헤더 아래에 있다. 다른 카테고리로의 드롭은 기존 소속 변경·전역 인덱스 유지 계약을 따른다.
- 워크스페이스 이름·부제 변경 팝업이 열린 동안 에이전트가 다른 Workspace 를 닫거나 옮겨 인덱스가 바뀌어도, 저장한 값은 팝업을 연 Workspace 에 적용된다. 그 Workspace 가 닫히면 팝업이 닫힌다.
- Given 워크스페이스 우클릭 메뉴가 열림 When 에이전트가 다른 Workspace 를 닫거나 옮겨 인덱스가 바뀐다 Then 고른 항목(이름 변경·이동·프리셋 저장·닫기·연결 끊기·카테고리 이동)은 메뉴를 연 Workspace 에 적용된다. 그 Workspace 가 먼저 닫혔으면 아무것도 하지 않는다.
- Given 원격 mirror 카드 When 우클릭 Then 맨 아래 묶음에 **워크스페이스 연결 끊기**(로컬 mirror 만 정리)와 **워크스페이스 닫기**(원격 서버에서 닫기)가 함께 있다. 로컬 카드에는 닫기만 있다([원격 attach](../remote-attach/index.md#mirror-닫기와-연결-끊기)).
- 카테고리 토글 off: New workspace 버튼으로 새 Workspace 가 생성된다 (우클릭 시 프리셋).
- 카테고리 토글 on: New workspace 버튼이 숨고, 워크스페이스 영역이 카테고리 섹션으로 그룹 렌더된다 (섹션·생성 경로의 세부 AC 는 [`features/workspace-category/`](../workspace-category/index.md)).
- 다른 client 가 점유 중인 Workspace 카드에 점유 인디케이터가 표시된다.
- 도구/플러그인/계정/설정 버튼이 각각 도구 메뉴 / 플러그인 창 / 계정 창 / 설정 창을 연다.

> GUI 컴포넌트라 시각 검증은 스크린샷, 전환/생성 동작은 IPC/CLI(workspace 조작) + 스크린샷 병행.

## 구현

- `src/adapters/ui/chrome/sidebar/full.rs` (사이드바), `src/adapters/ui/chrome/sidebar/reopen.rs` (다시 여는 탭), `src/adapters/ui/draw.rs` (보임 분기와 접기 버튼 높이 기록), `crates/tasty-sidebar/src/view.rs` (props·action 타입), `crates/tasty-sidebar/src/widgets/` (펼친 쪽의 헤더/목록/하단 위젯 — 카테고리 on 시 섹션 헤더는 `workspaces.rs`), `src/adapters/ui/chrome/sidebar/tools.rs` (도구 버튼 → 도구 메뉴).
- 헤더 로고: `assets/icons/tasty-icon.svg`. 하단 버튼 아이콘: `icons::{TOOLS, PLUG, USER, SETTINGS}`.

## 화면

화면정의서 — **사이드바 화면**.

- **상위 화면**: [MainView 전체 레이아웃](../main-view/index.md#화면) 의 왼쪽 또는 오른쪽 영역
- **시각 소스**: tasty-page `vendor/ui_kits/terminal/chrome.jsx`

아래에서는 영역의 위치와 역할을 설명한다. 버튼이 여는 기능은 각 문서에서 다룬다.

### 레이아웃 (full)

```
┌──────────────────┐
│ tasty    [접기]   │  헤더 — 워드마크 + 귤색 키캡 로고 + 접기 버튼
│ Workspaces       │  ← 섹션 heading (위에 위젯 사이 선 없음, 아래에 제 선)
│ ┌──────────────┐ │
│ │ workspace A  │ │  워크스페이스 카드 (클릭 전환 / 드래그 재정렬 /
│ │ workspace B ●│ │   점유 시 인디케이터 ●)
│ └──────────────┘ │
│ [+ New workspace]│
│        ⋮         │  (남는 높이 전부 워크스페이스 영역)
├──────────────────┤
│ 🔔 알림 요약      │  → features/notifications/ 참조
├──────────────────┤
│ ⚙ 도구            │  → features/tools-menu/ 참조
│ 🔌 플러그인        │  → features/plugin-system/ 참조
│ ⚙ 설정            │  → features/settings/ 참조
└──────────────────┘
```

#### 카테고리 토글 on

워크스페이스 카테고리 토글이 on 이면 워크스페이스 영역만 아래처럼 바뀐다 (헤더·하단은 동일).

```
│ ▼ Workspaces     │  ← normal 카테고리 헤더 (클릭 접힘 토글 / 우클릭 메뉴)
│ ┌──────────────┐ │
│ │ workspace A  │ │  소속 카드 (다른 섹션으로 드래그 → 카테고리 이동)
│ └──────────────┘ │
│ ▶ work           │  ← 접힌 카테고리 (헤더만)
│        ⋮         │  ([+ New workspace] 버튼 없음 — 헤더 메뉴로 생성)
```

헤더의 요소 구성·색·키캡 등 시각과 동작은 [`features/workspace-category/`](../workspace-category/index.md) 가 단일 출처다.

### UI 요소 인벤토리

- **헤더**: 워드마크 `tasty` + 귤색 키캡 로고(`tasty-icon.svg`) + **접기 버튼**(사이드바 숨기기).
- **워크스페이스 영역** (남는 높이): 토글 off — `Workspaces` heading → 워크스페이스 카드 목록 → `New workspace` 버튼. 토글 on — **카테고리 섹션**(헤더 + 소속 카드)으로 그룹. → [`features/workspace-category/`](../workspace-category/index.md)
  - 카드: 클릭=전환, 드래그=재정렬(토글 on 이면 다른 섹션 드롭 = 카테고리 이동), 점유 중이면 인디케이터.
  - `New workspace`(+) 버튼은 **워크스페이스 카테고리 토글 off 일 때만** 표시. on 이면 카테고리 헤더 메뉴의 Add workspace 로 생성 (배경 우클릭은 새 카테고리·원격 워크스페이스 추가). → [`features/workspace-category/`](../workspace-category/index.md)
  - 카테고리 헤더 — 토글 on 에만 존재. 접힘 토글·컨텍스트 메뉴의 요소와 동작은 → [`features/workspace-category/`](../workspace-category/index.md)
- **하단 버튼**:
  - **도구** (`icons::TOOLS`) — 클릭 시 **도구 메뉴**를 연다 (리스닝 포트 등 빌트인 진단/유틸 항목 모음). → [`features/tools-menu/`](../tools-menu/index.md)
  - **플러그인** (`icons::PLUG`) — **플러그인 관리 창**을 연다 (설치/활성·비활성). → [`features/plugin-system/`](../plugin-system/index.md)
  - **계정** (`icons::USER`) — **계정 창**을 연다 (플러그인이 등록한 계정 페이지). → [`features/plugin-system/`](../plugin-system/index.md#계정-창)
  - **설정** (`icons::SETTINGS`) — **설정 창**을 연다 (탭별 환경설정). → [`features/settings/`](../settings/index.md)

### 상태별 시각

- **보임 / 숨김**: 숨기면 사이드바 대신 작업 영역에서 사이드바가 있던 변에 다시 여는 탭(길이 `bar-reopen-length`, 깊이 `bar-reopen-depth`, 글리프는 작업 영역 쪽을 가리킨다)만 남는다. 탭에는 개수·점·배지가 없다. 갤러리 specimen: `bar-reopen`.
- **카테고리 on**: 워크스페이스 영역이 섹션 헤더로 그룹되고 `New workspace` 버튼이 사라진다. 카테고리 조합 홀드 시 헤더에 숫자 키캡. 헤더·키캡의 시각과 갤러리 specimen 위치는 [`features/workspace-category/`](../workspace-category/index.md) 참조.
- **워크스페이스 점유**: 다른 client 가 점유 중인 카드에 인디케이터 표시.
- **드래그 중**: 카드 재정렬 드래그 스냅샷.
- **오른쪽 변**: 구분선이 사이드바 왼쪽에 서고 접기 글리프가 `chevronsRight`다. 갤러리 specimen: Layouts › Bars and widgets `sidebar-width-steps-and-the-right-edge`(`right-edge`).

### 시각 소스

tasty-page `vendor/ui_kits/terminal/chrome.jsx` — 사이드바 치수·색·로고·버튼 배치의 단일 출처. 다시 여는 탭은 `vendor/ui_kits/terminal/bar_reopen.jsx` 와 갤러리 `vendor/gallery/layouts/bar-reopen.jsx` 의 `bar-reopen-button-one-tab-on-each-edge`. 스크린샷: tasty-page `vendor/screens/sidebar-full.png`, `sidebar-workspaces.png`.
