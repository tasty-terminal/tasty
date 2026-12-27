# 윈도우 크롬 (Window chrome / CSD)

- **Status**: Implemented
- **주체**: 로컬 사용자 (GUI 전용 — 윈도우 조작)
- **설계**: [창의 OS 통합과 종료](../../architecture/shutdown-sequence.md)
- **코드**: `crates/tasty-platform/src/window_chrome.rs` (CSD 속성·`resize_direction_at`), `crates/tasty-platform/src/window_chrome/os_close.rs` (OS 닫기 버튼 판정), `src/adapters/ui/titlebar/` (`mod.rs`/`view.rs`/`caption.rs`), `crates/tasty-sidebar/src/view.rs`와 `src/adapters/ui/chrome/sidebar/` (`full.rs`, 리사이즈 위젯 우선권 적재), `src/view/main/pointer/mouse.rs` (통합 리사이즈 hit-test), `src/view/os_resize_press.rs` (테두리 리사이즈가 가져간 버튼 기록), `src/view/settings/chrome.rs` (Linux 설정창 제목 줄·가장자리)
- **화면**: [아래 절](#화면)

## 목적

[MainView](../main-view/index.md) 윈도우의 **CSD(Client-Side Decorations) 타이틀바**와 OS별 데코레이션 전략. 창을 만들 때 OS 장식을 끄거나(Windows·Linux) 콘텐츠를 타이틀바까지 넓혀(macOS) 타이틀바·캡션 버튼·리사이즈 보더를 OS별로 직접 처리한다(`apply_csd_attributes`, macOS 이벤트 루프의 `with_default_menu(false)`는 메뉴 설정이라 별개다). Windows·macOS·Linux의 창 동작을 각각 지원한다. Linux 설정창도 같은 방식으로 앱이 제목 줄을 그린다([아래 절](#linux-설정창-제목-줄)).

## 내부 동작 (headless-valid)

### OS별 데코 전략 (`apply_csd_attributes`)

윈도우 생성 시 OS별로 다른 winit 속성을 적용한다:

- **macOS**: `titlebar_transparent` + `fullsize_content_view` + `title_hidden`. 타이틀바를 투명화하고 콘텐츠를 y=0 까지 확장하되 **OS 신호등(close/min/zoom)은 그대로 유지** — 클릭/hover/풀스크린/접근성/다크모드 디밍은 OS 가 처리. (`with_decorations(false)` 는 신호등까지 없애므로 안 씀.)
- **Linux**: `with_decorations(false)`. WM/컴포지터 데코를 끄고 tasty 가 DE 가변 캡션 버튼을 직접 그린다. 가장자리 리사이즈는 `drag_resize_window`, 이동은 `drag_window`(winit 0.30 표준).
- **Windows**: `with_decorations(false)` + `with_undecorated_shadow(true)`. OS 캡션/보더 제거 후 드롭 섀도는 복원, tasty 가 우측 캡션 버튼(min/max/restore/close)을 직접 그린다. 가장자리 리사이즈는 Linux 와 동일한 단일 MainView 경로로 처리(아래 "리사이즈 엣지").

### 타이틀바 (`titlebar/`)

순수 view(`draw_titlebar_view`)가 `TopBottomPanel::top` 으로 full-width 타이틀바를 그리고, 입력을 `TitlebarAction` 으로 보고 → wrapper 가 winit 조작으로 브리지한다.

- **드래그 이동** (`StartDrag` → `drag_window`) — 빈 타이틀바 영역 드래그.
- **더블클릭 maximize** (`ToggleMaximize` → `set_maximized`).
- **캡션 버튼** (Linux/Windows, tasty 가 그림): `Minimize`/`ToggleMaximize`/`Close`. macOS 는 OS 신호등이라 tasty 가 안 그림(`controls=None`).
- MainView 의 **Close** 는 네이티브 `CloseRequested` 와 동일 라이프사이클(`AppEvent::CloseWindow`)로 라우팅 — 캡션 클릭 자체는 사용자 입력이며, 에이전트의 창 닫기는 별도 window.close 요청으로 처리한다.
- macOS 만 좌측 신호등 폭(`MACOS_TRAFFIC_LIGHT_INSET`)만큼 드래그 hit 영역을 제외.
- 타이틀바 위 좌클릭은 터미널로 내려가지 않는다. 포인터를 옮기자마자 누른 클릭도 그렇다(egui 판정이 직전 패스 위치를 보는 시간차를 사건 좌표로 막는다, [입력 계층](../../architecture/input-layer.md)).

### 상단 inset

MainView 타이틀바는 항상 그려지며 `top_inset`(= `titlebar_height` 토큰)을 반환한다 — `adapters::ui::bay::work_area` 가 작업 영역을 그만큼 아래에서 시작시킨다(상태바 `bottom_inset` 과 대칭). 상단바가 보이면 그 아래에 밴드 두께가 더해진다([Bay 레이아웃](../../dev-guide/bay-layout.md#메인-창)).

### 리사이즈 엣지 (위젯 우선순위 단일 모델)

데코 없는 Windows/Linux 창의 가장자리 리사이즈는 **단일 MainView 경로**로 통일된다(`src/view/main/pointer/mouse.rs`). 누름은 **가장자리 실제 인터랙티브 위젯 위가 아님 AND 커서가 가장자리 margin 안 AND 비최대화·비전체화면 AND 설정 열기 요청·전체화면 무대·배너 hover 없음**일 때만 리사이즈를 시작한다(`resize_should_yield_to_content`). 일반 팝업은 누름을 양보하는 조건이 아니다(OS 창 테두리는 팝업 범위 밖이다). 예외로 그립으로만 크기를 바꾸는 팝업(지금은 [단축키 도움말 패널](../../design/systems/modifier-hint.md#입력--포커스와-마우스))의 그립이 가장자리 띠와 겹치면 그립이 이긴다. 누르면 창이 아니라 패널 크기가 바뀌고 커서도 그립 모양이다. 커서 표시는 크기 고정과 팝업을 따로 본다(`handle_cursor_moved`).

- `egui_consumed`(egui-winit `wants_pointer_input()`)는 **패널/Area 전체의 bounding rect** 단위라 리사이즈 게이트에 쓰지 않는다 — 상시 렌더되는 타이틀바(36px)/상태바(24px) 스트립 전체가 `RESIZE_EDGE_MARGIN`(8px)보다 두꺼워, 그 값을 그대로 쓰면 버튼 없는 빈 여백에서도 리사이즈가 막힌다.
- 대신 `MainViewState.resize_edge_widget_hovered`(**위젯 단위**)로 게이트한다. 타이틀바 창 버튼(`titlebar/view.rs::draw_window_buttons`)·Windows 캡션 버튼(`titlebar/caption.rs`)·상태바 클릭 요소(`status_bar.rs`)·사이드바 클릭 요소(`crates/tasty-sidebar/src/view.rs`와 `crates/tasty-sidebar/src/widgets/` — 헤더 접기 버튼, Tools/Plugins/Settings/New Workspace, 카테고리 헤더, 워크스페이스 행 전부, 사이드바가 넘칠 때의 세로 스크롤 트랙. 두 사이드바가 서면 둘 다)·상단바·하단바 조작부(`crates/tasty-sidebar/src/bar.rs` — 도구 모음 항목, 알림 요약, 바가 넘칠 때의 가로 스크롤바 손잡이·트랙)가 각자 `Response::hovered()` 를 매 프레임 이 필드에 적재(타이틀바가 프레임당 첫 draw 라 리셋, 이후는 OR 누적)하고, 단축키 도움말 패널의 크기 조절 그립은 팝업 관리자의 판정(`PopupDrawResult::resize_grip_hovered`)을 `popup/frame.rs::draw_popup_layer` 가 더한다 — 실제 버튼/행 위에서만 리사이즈가 양보되고, 빈 여백은 항상 리사이즈로 동작한다. 사이드바의 배경 우클릭 캐처(`bg_resp`, 빈 영역에서 컨텍스트 메뉴만 여는 캐처)는 타이틀바 드래그 rect 와 동일한 이유로 의도적으로 미적재 — 빈 시각 공간은 리사이즈에 양보해야 한다. 상·하 바도 같다: 하단바는 아래 가장자리 전체에 걸리고, 모서리를 가지거나 옆 바가 숨어 창 좌·우 끝까지 이어진 바는 좌·우 가장자리에도 걸린다. 위젯·스크롤바 위의 누름은 위젯이나 스크롤이 받고, 위젯 없는 빈 바탕의 누름은 리사이즈다. 접힌 바를 다시 여는 탭(왼쪽·오른쪽 사이드바·상단바·하단바 각각)은 직전 패스에 보이게 그린 탭 사각형과 층으로 판정해 그 위 누름을 탭에 준다(`mouse.rs::pointer_on_reopen_tab` → `sidebar::reopen::pointer_on_any_tab`).
- `resize_direction_at` 는 좌표가 가장자리 margin(`RESIZE_EDGE_MARGIN`) 안이면 8방향 `ResizeDirection` 을 돌려주는 순수 함수(OS 무관 컴파일·테스트).
- `handle_mouse_input` 이 좌클릭 press 에서 hit-test → `Some(dir)` 이면 `drag_resize_window(dir)` 후 early-return.
- `handle_cursor_moved` 가 hover 방향을 `MainViewState.pending_resize_cursor` 에 저장하고, egui 프레임(`run_egui_frame`)이 `set_cursor_icon` 으로 ↔ 커서를 적용한다(egui 가 매 프레임 winit 커서를 덮으므로 프레임 내 적용 필수). 이 경로는 `egui_consumed` 대신 `is_using_pointer()` 기반 hover 판정을 쓰므로(egui-winit `CursorMoved` 처리) 애초에 빈 여백에서 리사이즈 커서가 정상적으로 뜬다 — 클릭에서도 같은 위젯 우선순위를 사용한다.
- **커서 우선순위**: 창 버튼, 상태 표시줄, 좌우 사이드바와 상하 바의 조작부가 누름을 받으면 그 패스에서는 위젯 커서를 유지한다. 가장자리 방향은 보존하므로 포인터가 움직이지 않아도 조작부가 사라지면 다음 패스에서 크기 조절 커서가 돌아온다. 빈 가장자리에서는 리사이즈 커서(↔ 등)가 surface 커서(터미널 I-beam)·링크 hover(PointingHand)보다 **우선**한다. terminal surface 가 윈도우 우측 끝까지 full-bleed 로 닿아 8px 보더 픽셀을 자기 영역으로 포함하므로(`adapters::ui::bay::work_area` 우측 inset 없음), 프레임 직후 커서 덮어쓰기(`src/gfx/gpu.rs`)를 `pending_resize_cursor.is_none()` 으로 게이트해 보더 위에서만 리사이즈 커서를 보존한다. 보더 밖에선 `None` 이라 surface/링크 커서 동작 무변경, macOS 는 이 필드가 항상 `None` 이라 무영향.
- **macOS 는 데코 있는 창**이라 OS 가 네이티브 보더에서 리사이즈를 처리한다 → 위 hit-test/커서 저장 블록은 `#[cfg(not(target_os = "macos"))]` 가드로 macOS 에서 컴파일·실행되지 않는다.

### Linux 설정창 제목 줄

Linux 설정창(`SettingsView`)은 OS 장식이 Tasty 테마를 따르지 않으므로 창을 만들 때 `apply_csd_attributes`로 장식을 끄고, 같은 렌더러(`draw_titlebar_view`)로 제목 줄을 그린다. macOS·Windows 설정창은 OS 장식을 그대로 쓴다.

- **모양**: 디자인 정본의 `settings-titlebar-linux`를 따른다. 메인 Linux 타이틀바와 같은 높이(`titlebar-height`)·배경·아래 1px 선·원형 버튼이고, 제목 글자 없이 오른쪽 끝에 닫기 버튼 하나만 둔다. 창 이름은 L1 밴드의 "Settings" 라벨이 맡는다.
- **키보드 포커스**: 설정창은 egui가 키 입력을 받으므로 닫기 버튼이 Tab 포커스를 받고 Space·Enter로 눌린다. 포커스를 받은 닫기 버튼에는 `focus-ring-width` 링(`border-focus`)을 버튼에서 `focus-ring-offset`만큼 띄워 그린다. 이름 툴팁(`titlebar.close`)은 hover와 포커스 때 디자인 시스템 Tooltip으로 버튼 아래, 오른쪽 변을 버튼에 맞춰 띄운다. 메인 창은 키 입력이 터미널로 가므로 이 표시가 없고, 창 버튼도 Tab 정지점이 아니다(`TitlebarProps::keyboard_focus`). 드래그 영역은 두 창 모두 포인터만 받아 Tab 정지점이 아니다. 설정창에서 Tab이 들르는 곳은 닫기 버튼뿐이다. 설정창 팝업이 그 패스의 키 주인이면 제목 줄도 본문처럼 키 입력을 보지 않고(`body_keys::with_body_keys`), 창 버튼은 그 패스의 Tab 포커스를 받지 않는다(`TitlebarProps::popup_owns_keys`). 그래서 팝업 안에서 누른 Tab이 닫기 버튼에 포커스를 남기지 않고, 팝업이 닫힌 뒤의 Space·Enter도 설정창을 닫지 않는다.
- **창 크기**: Linux 설정창은 장식 모드를 알기 전에 만들므로 창 생성 속성의 inner·최소 크기가 늘 1100 × `settings-window-csd-height`(700 + 제목 줄 36 = 736)다. 앱이 제목 줄을 그리면 제목 줄 아래 1100 × 700은 다른 OS와 같다. 만든 직후 서버 장식이 확인되면 최소 높이를 `settings-window-height`(700)로 바꾸고 현재 높이에서 36을 뺀 높이(하한 700)를 요청한다. 그 뒤 장식 모드가 바뀔 때도 최소 높이를 그 모드의 값(736 또는 700)으로 바꾸고, 현재 높이에 36을 더하거나 뺀 높이를 그 모드의 최소 높이 아래로 내려가지 않게 요청한다(`fit_window_height`). 그래서 사용자가 키운 떠 있는 창은 제목 줄만큼만 늘거나 준다.
- **요청이 적용되지 않는 창**: 타일 배치·최대화·전체화면에서는 컴포지터나 창 관리자가 크기를 정한다. Wayland의 winit은 이 상태의 크기 요청을 적용하지 않고 현재 크기를 `Some`으로 돌려준다. X11의 winit은 요청을 창 관리자에 보내고 늘 `None`을 돌려주며, 창 관리자가 크기를 바꾸면 `Resized`가 온다. 그래서 inner 높이가 700이나 736이 아닐 수 있다.
- **그 자리 적용**: Wayland는 떠 있는 창의 요청 크기를 그 자리에서 적용하고 `Resized` 없이 다시 그리기만 요청한다. 설정창은 돌려받은 크기를 적어 그 패스 뒤에 GPU 표면으로 넘긴다(`resize_surface`). 그리고 GPU가 실제로 쓰는 표면 크기(텍스처 한계보다 크면 줄어든다)로 그린 패스가 끝날 때까지 가장자리 위젯 영역을 무효로 두어, 옛 크기의 영역으로 리사이즈 양보를 판정하지 않는다. 그 사이에 `Resized`가 오면 적용 크기 기다림만 풀린다. 영역은 그 사건 뒤의 새 패스가 다시 기록할 때까지 무효다.
- **닫기**: 제목 줄의 닫기는 설정 모달만 닫고 초안을 버린다(OS 닫기와 같다, [설정 화면](../settings/screens/settings.md)). 메인 창의 `AppEvent::CloseWindow`로 가지 않는다. 저널이 halt 된 동안에도 이 버튼의 클릭만 받는다.
- **이동·크기**: 빈 제목 줄의 드래그는 egui가 그 영역의 드래그를 시작한 패스에 왼쪽 버튼만 눌려 있을 때만 `drag_window`다(`TitlebarProps::primary_drag_only`, 메인 창은 버튼을 가리지 않는다). 오른쪽·가운데·추가 버튼이 하나라도 함께 눌려 있으면 어디서 눌렀든 이동하지 않는다. egui가 드래그 후보를 만든 누름의 버튼을 공개하지 않아, 여러 버튼이 섞인 드래그는 모두 움직이지 않는 쪽으로 정했다. 오른쪽 클릭을 끝낸 뒤의 왼쪽 드래그는 이동이다. 최소화·최대화 버튼이 없고 빈 영역 더블클릭도 최대화하지 않는다. 창 가장자리 누름은 `drag_resize_window`로 OS 리사이즈를 시작하고 최소 크기는 창 속성 그대로다. 닫기 버튼이나 가장자리 밴드와 겹치는 egui 위젯(본문 스크롤바 등) 위의 누름은 위젯이 받는다. 저널이나 편집 키 보류 뒤 재생된 누름으로는 OS 이동·리사이즈를 시작하지 않는다. 이동을 막는 재생 여부는 마지막 마우스 왼쪽 누름(winit `MouseInput` Left)의 표지로 정한다. egui-winit은 터치 시작도 왼쪽 누름으로 바꾸지만 표지를 갱신하지 않으므로, 터치로 시작한 드래그는 직전 마우스 왼쪽 누름의 표지를 따른다. 재생된 터치는 직전 마우스 누름이 실시간이면 이동하고, 실시간 터치는 직전 마우스 누름이 재생이면 이동하지 않는다. 판정 조건은 `src/view/settings/chrome.rs`의 `SettingsChrome`과 그 시험이 정본이다. 장식 판정(`decoration_step`: 높이 맞춤과 제목 줄 그리기)과 닫기 결과(`close_outcome`)는 순수 함수로 시험한다. 위젯 영역 기록(`record_pass`), `Resized` 처리(`note_resized`), 표면 크기 전달(`resize_surface`)과 제목 줄 그리기(`draw_bar`)는 `Window` 없이 시험한다. 다음 호출부는 `Window`나 winit 사건이 필요해 단위 시험 밖이다: 창 생성 직후의 높이 맞춤과 `draw_titlebar`의 서버 장식 그리기 생략(`decoration_step`의 `fit`·`draw` 적용), `render`가 `resize_surface`에 넘기는 `gpu.resize`·`gpu.size` 호출, `take_event`의 `Resized` 갈래가 `note_resized`를 부르는 것, 저널이 멈춘 동안 `ScaleFactorChanged` 갈래가 부르는 `rescale_close`(winit `InnerSizeWriter`를 시험에서 만들 수 없어 시험은 `rescale_close`를 직접 부른다), `render`가 팝업 키 주인으로 정하는 `titlebar_keys`, 제목 줄 닫기로 정해진 결과를 `SettingsView`의 `committed`에 넣는 대입(`SettingsView`가 `GpuState`와 `Window`를 가져야 만들어진다).
- **Wayland 서버 장식**: 컴포지터가 서버 장식을 고르면(xdg-decoration 협상, winit `Window::is_decorated`) 앱 제목 줄을 그리지 않고 가장자리 입력도 OS에 맡긴다. 그때 닫기는 OS 제목 줄의 닫기다. 장식 모드가 바뀌면 다음 그리기에 반영한다. 컴포지터에 subcompositor가 없거나 winit 프레임 생성이 실패한 Client 모드도 winit이 서버 장식과 같은 값을 돌려주므로 그때는 제목 줄이 없다(닫기는 Cancel·설정 단축키). MainView 는 이 값을 보지 않는다.

### 플러그인 창의 닫기 버튼

플러그인 창은 모든 OS에서 OS 장식을 쓴다. 헤더의 닫기(X)는 OS 제목 줄에 닫기 버튼이 없거나, 있는지 확인되지 않을 때만 보인다. 이 창은 Esc로 닫히지 않으므로 X가 겹치는 것보다 닫을 버튼이 없는 쪽이 나쁘다. 네 탭이 같은 규칙을 따른다.

| 환경 | OS 닫기 버튼 | X |
|---|---|---|
| macOS, Windows | 있음 | 없음 |
| Wayland, winit이 제목 줄을 그림(GNOME 등) | 있음 | 없음 |
| Wayland, 컴포지터가 장식을 맡음, KWin(KDE) | 있음 | 없음 |
| Wayland, 컴포지터가 장식을 맡음, 그 밖(Hyprland, sway 등) | 확인되지 않음 | 있음 |
| Wayland, 프레임을 만들지 못함 | 없음 | 있음. KWin에서는 없음(아래 한계) |
| X11, 제목 줄 있음(GNOME, KDE, Xfce, Openbox 등) | 있음 | 없음 |
| X11, 제목 줄 없음(타일링 창 관리자, 창 관리자 없음) | 없음 | 있음 |
| X11, i3 또는 이름을 알리지 않는 창 관리자 | 없거나 확인되지 않음 | 있음 |
| Linux 전체화면 | 없음 | 있음 |

- **판정**: `crates/tasty-platform/src/window_chrome/os_close.rs`의 `judge`가 창을 잰 값과 창 관리자·컴포지터의 이름으로 정한다. winit의 `Window::is_decorated`는 X11에서 요청한 값을, Wayland에서 컴포지터가 장식을 맡았거나 프레임 생성에 실패했을 때도 참을 돌려주므로 쓰지 않는다. Wayland에서는 winit이 제목 줄을 직접 그릴 때만 `outer_size`가 `inner_size`보다 크다. 같으면 컴포지터가 KWin일 때만 버튼이 있다고 본다. 컴포지터는 Wayland 소켓 상대 프로세스의 이름으로 가린다. 환경 변수는 다른 세션에서 물려받았을 수 있으므로, 샌드박스 안처럼 그 이름을 읽지 못하거나 상대가 중계 프로세스 waypipe일 때만 `XDG_CURRENT_DESKTOP`에 `KDE`가 있는지 본다. X11에서는 창 관리자 틀의 위쪽 두께가 옆 두께보다 제목 줄만큼 커야 한다. 창 관리자 이름은 `_NET_SUPPORTING_WM_CHECK`가 가리키는 창의 `_NET_WM_NAME`이다. 강제로 끝난 창 관리자가 남긴 값은 없는 창을 가리키므로 창 관리자가 없는 것으로 본다.
- **시점**: X11 창 관리자는 창이 나타날 때 제목 줄을 붙인다. 그 전에 그리는 첫 프레임에는 X를 두지 않아, 제목 줄이 있는 창에서 X가 보였다 사라지지 않는다. 제목 줄을 붙이지 않는 것으로 확인되면 X가 나타난다. 창 관리자가 없거나 이름을 알리지 않으면 첫 프레임부터 X가 있다. 그 뒤에도 다시 그릴 때와 창이 움직이거나 크기가 바뀔 때 다시 재어, 열린 동안 제목 줄이 생기거나 없어지면 X가 따라간다.
- **전체화면**: Linux에서는 제목 줄이 없어 X가 보인다. macOS에서는 포인터를 화면 위로 올리면 제목 줄과 닫기 버튼이 내려오므로 X를 두지 않는다.
- **한계**: 데스크톱 설정으로 제목 줄에서 닫기 버튼만 뺀 경우는 알 수 없어 있는 것으로 본다. KWin에서 winit이 프레임을 만들지 못한 창은 KWin이 장식을 맡은 창과 구별할 수 없어, 닫기 버튼이 없는데도 X를 숨긴다. waypipe가 아닌 중계 프로세스가 Wayland 소켓을 이으면 컴포지터와 구별하지 못해, 실제 컴포지터가 KWin이어도 X를 보인다.

## 인터페이스

- **사용자 트리거**: 타이틀바 드래그(이동), 더블클릭(maximize), 캡션 버튼 클릭(min/max/close), 가장자리 드래그(리사이즈). macOS 신호등은 OS 처리.
- **AI Agent**: 없음 — 윈도우 데코/이동/리사이즈는 사용자 행동([포커스 정책](../../design/policies/focus.md)). 멀티 윈도우 *생성* 자체는 [main-view](../main-view/index.md).

## 비-목표 (Out of scope)

- **타이틀 텍스트 표시** — 현재 타이틀바는 드래그 영역 + OS별 컨트롤만(중앙 타이틀 없음).
- **윈도우 생성/생명주기** — [main-view](../main-view/index.md).
- **둥근 모서리/그림자 프레이밍**(Linux) — 윈도우 투명화 필요, 별도 후속.
- **단축키 정의** — `KeybindingSettings`.

## Acceptance Criteria

- Given 각 OS When 윈도우 생성 Then macOS=신호등 유지+콘텐츠 확장, Linux/Windows=OS 데코 제거 + tasty 캡션 버튼.
- Given 타이틀바 빈 영역 When 드래그 Then 윈도우가 이동한다.
- Given 타이틀바 When 더블클릭 Then maximize 토글된다.
- Given 캡션 close 버튼 When 클릭 Then 네이티브 닫기와 동일 경로로 윈도우가 닫힌다.
- Given 터미널 위에 있던 포인터 When 캡션 버튼으로 옮기자마자 누르면 Then 버튼 동작만 일어나고 터미널에 선택·커서 이동 입력이 가지 않는다. 단 최대화·전체화면이 아닌 Windows 창에서 닫기 버튼 오른쪽 끝(창 가장자리 리사이즈 띠 `RESIZE_EDGE_MARGIN` 8 물리 px)은 직전 hover 가 버튼이 아니면 OS 리사이즈가 먼저 누름을 가져간다(egui 에도 전달하지 않는다, [입력 계층](../../architecture/input-layer.md)의 타이틀바 단락).
- Given 창 가장자리 When 드래그 Then 해당 방향으로 리사이즈된다.
- Given 앱이 제목 줄을 그리는 Linux 설정창(X11, Wayland Client 장식) When 창을 연다 Then OS 장식 없이 앱 제목 줄 하나가 선택한 Tasty 테마로 그려지고, 시스템 테마만 바꿔도 따라가지 않는다.
- Given Linux 설정창 제목 줄 When 닫기 버튼을 누른다 Then 설정 모달만 닫히고 편집 중인 초안은 버려진다.
- Given OS 제목 줄에 닫기 버튼이 있는 환경 When 플러그인 창을 연다 Then 네 탭의 헤더에 X가 없고, OS 닫기 버튼으로 닫은 뒤 다시 열 수 있다.
- Given 창 관리자가 없거나 제목 줄에 닫기 버튼이 없는 환경 When 플러그인 창 헤더의 X를 누른다 Then 플러그인 관리자가 없어도 창이 닫힌다.
- Given Linux 설정창 제목 줄 When 빈 영역을 더블클릭한다 Then 창 크기는 바뀌지 않는다.
- Given Linux 설정창 When Tab으로 닫기 버튼에 포커스를 준다 Then 버튼 둘레에 포커스 링과 Close 툴팁이 보이고, Space를 누르면 초안을 버리고 닫힌다.
- Given 앱이 제목 줄을 그리는 Linux 설정창 When 떠 있는 창(타일·최대화·전체화면 아님)으로 연다 Then 창 inner 높이는 736이고 그보다 줄지 않는다.
- Given Linux 설정창 제목 줄의 빈 영역 When 실시간 왼쪽 누름으로 시작한 드래그가 시작되는 패스에 왼쪽 버튼만 눌려 있다 Then 창이 움직인다(오른쪽 클릭을 끝낸 뒤의 왼쪽 드래그 포함). When 저널이나 편집 키 보류 뒤 재생된 왼쪽 누름으로 시작한 드래그다 Then 창은 움직이지 않는다. 재생 여부는 마지막 마우스 왼쪽 누름(winit `MouseInput` Left)의 표지로 정한다. When 터치로 시작한 드래그다 Then 직전 마우스 왼쪽 누름의 표지를 따른다(egui-winit이 터치 시작을 왼쪽 누름으로 바꾸지만 표지는 갱신하지 않는다). 재생된 터치는 직전 마우스 누름이 실시간이면 창이 움직이고, 실시간 터치는 직전 마우스 누름이 재생이면 움직이지 않는다. When 드래그가 시작되는 패스에 오른쪽·가운데·추가 버튼 가운데 하나라도 눌려 있다(오른쪽만 끌기, 그 버튼을 어디서든 누른 채 왼쪽으로 끌기, 왼쪽을 누른 채 오른쪽을 더 눌러 끌기) Then 창은 움직이지 않는다.
- Given Linux 설정창에서 팝업이 키 입력을 가진 동안 When Tab·Space·Enter를 누른다 Then 제목 줄 닫기 버튼은 그 키로 포커스를 받거나 눌리지 않고, When 팝업이 닫힌 뒤 Space·Enter를 누른다 Then 설정창은 닫히지 않는다.
- Given 서버 장식을 고른 Wayland 컴포지터 When Linux 설정창을 연다 Then 앱 제목 줄은 그려지지 않는다.

> OS별 시각·동작이라 각 플랫폼 스크린샷 + 수동 윈도우 조작으로 검증. `resize_direction_at` 은 단위 테스트(OS 무관).

## 구현

- CSD 속성: `crates/tasty-platform/src/window_chrome.rs` (`apply_csd_attributes`, `resize_direction_at`, `RESIZE_EDGE_MARGIN`).
- 타이틀바: `src/adapters/ui/titlebar/mod.rs`(wrapper `draw_titlebar`/`top_inset`/`os_controls`/`resize_cursor`), `view.rs`(순수 view + `TitlebarAction`/`WindowButton`/`ControlSide`), `caption.rs`(Windows 캡션).
- 가장자리 리사이즈: `src/view/main/pointer/mouse.rs`(`handle_mouse_input`/`handle_cursor_moved` hit-test), `MainViewState.pending_resize_cursor`/`resize_edge_widget_hovered`(`src/state.rs`), 커서 적용 `src/gfx/gpu/egui_bridge.rs`, 커서 우선순위 게이트 `src/gfx/gpu.rs`(`pending_resize_cursor.is_none()`).
- 리사이즈 위젯 우선권 적재: `src/adapters/ui/titlebar/view.rs`(`TitlebarDrawResult::resize_priority_hovered`)·`caption.rs`(`CaptionDrawResult::hovered`, Windows)·`crates/tasty-ui-widgets/src/chrome/status_bar.rs`(`StatusBarDrawResult::resize_priority_hovered`, 본체 wrapper `src/adapters/ui/chrome/status_bar.rs` 가 적재)·`crates/tasty-sidebar/src/view.rs`(`SidebarFullDrawResult::resize_priority_hovered`)·`crates/tasty-sidebar/src/bar.rs`(`BarDrawResult::resize_priority_hovered`) → `titlebar::draw_titlebar`/`status_bar::draw_status_bar`/`sidebar::full::draw_full_sidebar`/`bars::draw_bars` 가 `MainViewState.resize_edge_widget_hovered` 에 적재(타이틀바만 리셋, 나머지는 OR).

## 화면

화면정의서 — **윈도우 크롬 화면 (CSD 타이틀바)**.

- **시각 소스**: tasty-page `vendor/ui_kits/terminal/` (`chrome.jsx`, `titlebar/titlebar_linux.jsx`)

[MainView](../main-view/index.md#화면) 최상단의 OS별 타이틀바. 동작은 부모 기획, 여기선 OS별 시각 배치.

### 트리거

윈도우가 열리면 항상 최상단에 표시(`top_inset` 만큼 작업 영역을 밀어냄).

### UI 요소 인벤토리 (OS별)

```
macOS  :  ●●●                          (OS 신호등, 좌상단 고정 · 나머지 드래그 영역)
Linux  :                    [ _ ] [ ▢ ] [ ✕ ]   (DE 가변 캡션, tasty 가 그림 · 우측 기본)
Windows:                    [ _ ] [ ▢ ] [ ✕ ]   (캡션 버튼 tasty, OS 캡션 제거 + 드롭섀도)
```

- **드래그 영역** — 타이틀바 빈 공간(이동/더블클릭 maximize). macOS 는 좌측 신호등 폭만큼 제외.
- **OS 컨트롤**:
  - macOS — **OS 네이티브 신호등**(tasty 가 그리지 않음).
  - Linux — tasty 가 그리는 DE 가변 버튼(기본 우측 min·max·close).
  - Windows — tasty 가 그리는 캡션 버튼(min/max/restore/close).
- **하단 1px 보더**(`titlebar_border` 토큰).
- 중앙 타이틀 텍스트 **없음**.

### 상태별 시각

- **활성 / 비활성 창** — `titlebar_bg` vs `titlebar_bg_inactive`, 버튼 글리프도 `titlebar_fg`(inactive) 차이.
- **maximize 상태** — Windows/Linux maximize 버튼 글리프가 restore 형태로 바뀜.
- **hover** — 캡션 버튼 hover 배경(close 는 강조색).

### 시각 소스

tasty-page `vendor/ui_kits/terminal/chrome.jsx`(공통)·`titlebar/titlebar_linux.jsx`(Linux 캡션) — 타이틀바 높이·색 토큰·버튼 배치의 단일 출처. macOS 신호등 geometry 는 OS 고정(테마 토큰 아님).

## 관련

- [architecture/boot-sequence.md](../../architecture/boot-sequence.md) "로딩 프레임" — 이 창이 표시되기 전, 부팅 상태 머신이 그리는 워드마크+스피너+phase 문구 로딩 화면.
- [architecture/shutdown-sequence.md](../../architecture/shutdown-sequence.md) "종료 화면" — 창이 사라지기 전, 종료 상태 머신이 같은 로고·진행 표시를 종료 문구와 함께 그리는 화면.

## 생성 실패 처리

새 창이나 모달의 생성 실패로 기존 창과 터미널을 종료하지 않는다.
사용자의 새 창·설정·plugin 창 요청 실패는 남아 있는 main 창에 해당 작업의 안내를 표시한다.
에이전트 요청 실패는 IPC 오류로 요청자에게만 반환한다.

부팅에서 첫 창을 만들지 못하면 title/body/hint 진단을 로그에 남기고 exit(1)한다.
창과 GPU가 준비된 뒤 engine 생성이 실패하면 실패 화면을 유지하며 종료 버튼·Esc·Enter로 exit(1)한다.
GPU를 준비하지 못하거나 실행 중 GPU 오류가 나면 호스트를 끝내지 않고 창을 모두 닫았다가 메인 창과 디스플레이 창을 다시 연다. 모달과 플러그인 창은 다시 열지 않는다.
다시 여는 일정과 예외로 끝내는 경우는 [GPU 오류와 창 다시 열기](../../dev-guide/gpu-rendering.md#gpu-오류와-창-다시-열기)에 있다.
종료 확인 모달 생성이 실패하면 확인을 생략하고 종료하며, 로그와 가능한 toast로 알린다.

observer worker 생성 실패는 요청 오류로 반환하고 runner 생성 실패는 로그와 running:false로 알린다.
별도 plugin 프로세스의 스레드 실패는 기존 panic과 host의 사망 감지·복구를 사용한다.

## 에이전트 창의 OS 표시

`WindowRequestOrigin`은 focus와 실패 안내를 함께 구분한다.
에이전트 창은 숨김·비활성 상태로 생성한 뒤 `window_stacking::show_behind`로 표시한다.
기준은 등록 직전 focused main 창이며 없으면 활성화 없이 표시한다.

| OS | 구현과 한계 |
|---|---|
| macOS | NSWindowBelow와 기준 windowNumber로 표시한다. winit set_visible은 키 창으로 올리므로 직접 사용하지 않는다. 다른 창이 없을 때 연 에이전트 창은 키 창이 되지 않는다. 다른 앱에서 Tasty로 옮겨 오면 키 창이 되지만, Tasty가 이미 앞에 있으면 창을 클릭하거나 Dock 아이콘으로 다시 열어야 한다(2026-12-20 macOS 27.2.1에서 확인). 기준 창 바로 뒤에 놓이는지는 실 기기에서 확인하지 않았다. |
| Windows | winit 비활성 show 앞뒤에 SetWindowPos(NOACTIVATE/NOMOVE/NOSIZE)를 사용한다. 네이티브 show만 하면 winit의 VISIBLE 상태와 달라질 수 있다. 실 기기 결과는 확인되지 않았다. |
| X11 | map 전 _NET_WM_USER_TIME=0, map 후 _NET_RESTACK_WINDOW Below(source 2)를 요청한다. 첫 Focused 이벤트에서 초기 user-time 힌트를 제거한다. openbox에서는 focus 유지와 뒤쪽 배치가 확인됐지만 바로 아래 대신 맨 아래였다. 기준 창을 트레이로 숨겼으면(unmap) restack을 보내지 않고 보이기만 한다. openbox 3.6.1이 unmap된 형제를 가리키는 restack 요청에 SIGSEGV로 죽었기 때문이다. |
| 네이티브 Wayland | 활성화 요청을 하지 않는다. 최종 focus와 쌓임은 compositor가 정한다. |

네이티브 호출 실패는 경고를 남기고 winit 기본 show로 복구한다.
winit 버전을 바꿀 때 OS별 show·active 처리와 X11 지원 API를 다시 대조한다.
