# 마우스 입력 계층 (Input Layer)

마우스 이벤트(클릭·이동·스크롤)는 화면에서 위에 그려진 요소부터 처리한다.
입력을 받은 요소가 커서 아이콘도 결정한다. 아래에는 비활성 surface를 활성화하는 첫 클릭 등
이 원칙의 구체적인 조건을 정리한다.

키보드 입력은 좌표가 아니라 포커스 노드에서 시작한다. 그 규칙은 아래 [키 입력 경로](#키-입력-경로)에 있다.

## 기본 동작: 소비 (Consume)

z-order 최상위부터 hit-test 한다. 좌표가 어떤 레이어 영역 안이면 그 레이어가 이벤트를 **소비**하고, 하위로 전달하지 않는다. 투과(pass-through)는 기본이 아니다.

## 입력 계층 순서

마우스 핸들러(`src/view/main/mouse.rs`)는 상위부터 차례로 가드한다:

| 순서 | 레이어 | 판정 | 동작 |
|------|--------|------|------|
| **0** | **전체화면 무대** | `state.fullscreen_stage_active()` | 활성이면 **1~7 전부를 좌표 판정 없이 무조건 차단**(아래) |
| 1 | 모달/오버레이 | `overlay_open` | 열려 있으면 터미널 입력 차단 |
| 2 | Popup | `MainView::pointer_on_popup()` = 직전 프레임에 놓인 팝업 노드 중 그 좌표의 맨 위 대상(`MainViewState::popup_pointer_target`·`popup_owns_point`: host 상자·범위로 자른 접힌 버튼·자식 드롭다운 오버레이, plugin 상자, 덮는 팝업의 덮는 사각형을 host·plugin 합친 z 순서로 본다) | 팝업 노드 위면 소비(터미널 무시). 누름도 이 판정으로 순서 2c·3 보다 먼저 가린다 |
| 2b | 포커스를 받지 않는 팝업(Modifier-hint·복원 안내) | 순서 2 와 같다 | 창 팝업 인스턴스라 Popup 과 같은 판정이다. 드래그/그립 크기 조절/X·안내 버튼 클릭이 하위 surface 포커스로 새지 않는다 |
| 2c | **Divider press** (좌클릭 press) | `!egui_consumed && !banner_hovered` 이고 `find_*_divider_at` | 포커스를 바꾸지 않고 드래그 시작 — 비활성 surface 쪽 hit 띠도 첫 press 부터(아래 참고) |
| 3 | **비활성 surface 전환** (좌클릭 press) | `surface_id_at_position != focused` | 첫 클릭은 surface 전환이 소비 — 그 위 배너/egui 위젯과 무관(아래 참고) |
| 4 | egui 위젯 (타이틀바·사이드바·탭바·오버레이) | `egui_consumed`, 좌클릭 press 는 `left_press_on_titlebar` 도 | egui 가 소비하면 종료. 직전 패스에 그린 타이틀바 패널 위 좌클릭 press 도 여기서 끝난다(아래 참고) |
| 5 | Banner | `state.banner_hovered` | 배너 위면 소비(터미널 무시) — **단 비활성 surface 전환에는 적용되지 않음** |
| 6 | Divider | `find_*_divider_at`(threshold) | 분할 경계 안이면 소비(드래그 시작) |
| 7 | Terminal/Surface | — | 최하위, 콘텐츠가 처리 |

`handle_cursor_moved` / `handle_mouse_input` / `handle_mouse_wheel` 이 모두 같은 가드(`egui_consumed || overlay_open || pointer_on_popup() || state.banner_hovered`)로 상위 레이어를 먼저 거른 뒤 divider → terminal 로 내려간다. `handle_mouse_input` 은 여기에 타이틀바 좌클릭 press 판정을 더한다. 배너는 **자기 영역의 마우스를 소비**(뒤로 전파 X)하는 focus-less 오버레이라 popup 과 같은 precedence 에서 차단한다(Toast 는 입력을 통과시키므로 이 가드에 없다 — [banner 시스템](../design/systems/banner.md)).

**순서 6 은 버튼 없는 hover motion 보고에도 적용된다.** DECSET 1003(AnyEventMouse)을 켠 앱에 커서 이동을 보고하기 전에 press 경로와 **같은 threshold**(`state::mouse::DIVIDER_HIT_THRESHOLD`)로 divider 밴드를 먼저 판정하고, 밴드 안이면 보고하지 않는다 — 밴드는 gap(1~2px)보다 넓어 양쪽 surface rect 안쪽까지 겹치므로, 이 가드가 없으면 "커서는 ↔ 인데 그 아래 TUI 는 hover 를 계속 받는" 불일치가 생긴다. OS 창 리사이즈 가장자리 밴드와 divider 드래그 진행 중에도 같은 이유로 보고하지 않는다. 대상은 focused surface 한정이다([터미널 (Terminal)](../surfaces/terminal/index.md)) — 순서 3(비활성 surface 전환)이 클릭에 대해 세운 "배경 캡쳐 TUI 로 마우스가 새지 않게" 원칙을 hover 에도 적용한 것이며, 다만 hover 는 포커스를 옮기지 않는다. **버튼을 누른 채 시작한 드래그 motion 은 이 가드들의 적용 대상이 아니다** — 대상 surface 가 press 시점에 고정되므로 밴드/이웃 surface 로 나가도 원래 surface 기준으로 계속 보고된다.

**분할선 hit 띠의 좌클릭 press 는 click-to-activate 보다 먼저 드래그를 시작한다(순서 2c).**
hit 띠는 분할선 양쪽 surface 안쪽까지 겹친다. 전환을 먼저 보면 비활성 surface 쪽 띠의 첫 press 가
전환에 쓰여 분할선을 잡으려면 두 번 눌러야 한다. native WebView 위 띠도 같은 규칙이다.
이 press 는 포커스·선택·마우스 리포트를 바꾸지 않는다. egui·배너가 받은 press(`egui_consumed`,
`banner_hovered`)와 modal·popup(modifier-hint 포함) 위 press 는 이 단계를 건너뛴다. 그래서 분할선 띠와
겹치는 이웃 pane 탭 바는 egui 가 그 press 를 받으면 탭 바가 우선한다.

**진행 중인 divider 드래그는 egui 의 이동 소비보다 우선한다.** `handle_cursor_moved` 는 드래그 중이면
통합 가드로 반환하지 않고 분할선 비율을 갱신한다. host 가 드래그를 시작한 press 를 egui 위젯도
클릭 후보로 잡으면(`is_using_pointer`) 이후 이동이 모두 `egui_consumed` 로 오기 때문이다.
배율 2 에서 html pane 아래 분할선을 잡을 때 이 경로로 분할선이 움직이지 않는 것을 관측했다.

**진행 중인 divider 드래그는 surface 콘텐츠보다 우선한다(순서 6 > 순서 7).**
egui-mesh surface는 포인터 이동과 버튼 이벤트를 `egui_mesh_target_at` 경로로 plugin에 전달한다.
이는 콘텐츠 처리이므로 `dragging_divider.is_some()`일 때는 건너뛴다.
`handle_cursor_moved`와 `handle_mouse_input`의 forward 조건에 모두
`dragging_divider.is_none()`이 필요하다. 이 조건이 없으면 커서가 mesh 영역에 들어갈 때
divider 갱신이 멈추고, release도 plugin이 소비해 드래그가 끝나지 않는다.
터미널과 explorer surface는 이 mesh 전달 경로를 사용하지 않는다.

**Modifier-hint**(modifier 홀드 시 뜨는 패널)는 키보드 포커스를 받지 않는 창(Window) 범위 팝업 인스턴스다(선언 `keyboard = None`). 그 위 마우스는 다른 팝업처럼 포인터 대상 판정(`popup_owns_point`)에 들어가 통합 가드(소비·휠·커서)를 거친다. 누름은 복원 안내와 같이 순서 2 의 팝업 노드 판정으로 click-to-activate·분할선 press 보다 먼저 가린다. 패널 위 좌클릭은 하위 surface 로 포커스를 옮기지 못하고(banner 와 차이), 드래그 이동·그립 크기 조절·X 클릭이 터미널 포커스·selection·마우스 리포트로 새지 않는다. 패널을 눌러도 키보드 포커스와 다른 팝업의 포커스는 바뀌지 않는다([포커스 정책](../design/policies/focus.md)).

### 순서 2 — 덮는 팝업은 그 범위의 포인터 입력을 모두 가진다

포인터 대상은 위에서부터 찾고, 덮는 팝업(선언 `covers_scope` 이거나 창 위로 펼친 팝업, [popup 시스템](../design/systems/popup.md#덮는-팝업과-포인터))을 만나면 그 배치 범위 아래로 내려가지 않는다. 그 범위 안에서는 팝업 상자 밖이어도 대상이 그 팝업이다. 그래서 덮인 범위 위의 누름·뗌·휠·hover·마우스 리포팅 이동 보고·커서 모양·링크 hover·링크 복사 키·분할선 잡기·click-to-activate·배너(host·plugin)는 모두 입력을 받지 않는다. 뗌은 누름이 간 곳을 따른다 — 팝업이 가져간 누름의 뗌은 그 뒤 팝업이 닫혀도 아래로 가지 않는다(`blocked_press_buttons`). 파일 놓기도 같은 판정이라 덮인 범위에만 놓을 수 없다.

winit 쪽은 직전 프레임에 그린 사각형으로 판정한다(`popup_owns_point`). egui 쪽은 덮는 팝업마다 덮는 사각형을 채우는 hover 감지 레이어(`popup::press::block_pointer`)를 그 팝업 레이어 바로 아래에 둔다. egui 의 hit test 는 포인터 둘레를 다 덮는 위젯이 있는 레이어 아래를 보지 않으므로 사이드바·탭 바·탐색기·상태바 위젯이 누름·hover·휠을 받지 않는다. 이 레이어는 끌기를 감지하지 않는다. 감지하면 팝업 상자 중 콘텐츠 밖(제목줄·테두리) 누름을 이 레이어가 가져가 덮는 팝업을 옮기거나 크기를 바꿀 수 없다. 두 쪽 모두 열린 다음 프레임부터 막는다.

### 순서 0 — 전체화면 무대는 좌표를 묻지 않는다

[전체화면 무대](../design/systems/fullscreen-stage.md)가 활성이면 그 위 어떤 레이어도 뒤에 있는 요소의 입력을 받지 못한다. 이 단이 표의 다른 단들과 다른 점은 **hit-test 가 없다**는 것이다 — popup(`popup_owns_point`)·배너(`banner_hovered`)는 "포인터가 그 위인가" 를 묻지만, 무대는 화면 전체를 덮으므로 물을 이유가 없고 뒤 위젯은 그려지지도 않은 상태라 그 좌표로 판정하는 것 자체가 그리지 않은 위젯에 입력을 전달하게 된다. "투과는 기본이 아니다" 원칙의 최상위 사례다.

판정은 `MainView::mouse_overlay_open()`(= `settings_open_requested || fullscreen_stage_active()`) 한 곳으로 모아, 통합 가드·click-to-activate press 가드·휠·커서 이동·OS 가장자리 리사이즈 양보·링크 hover 계산이 전부 같은 값을 보게 했다. 커서 아이콘도 무대 중에는 `winit_cursor_icon_at` 이 조기 반환한다(무대 프레임의 커서는 egui `platform_output` 이 정한다).

`settings_open_requested`는 설정 창이 열려 있는 동안 유지되는 값이 아니다.
egui 패스(`src/adapters/ui/draw.rs`)가 프레임 N에서 이 열기 요청을 설정하고,
다음 프레임의 `MainView::handle_redraw` 첫 단계인 `dispatch_pending_modal_opens`가 지운다.
따라서 버튼을 누른 뒤 실제 모달 창이 생기기 전까지의 입력을 막는다.
`MainViewState::keyboard_overlay_open`도 같은 값을 같은 용도로 사용한다.

설정 창은 별도 winit 창이며, 열린 뒤에는 메인 창이 입력을 받지 않는다.
모달의 지속적인 활성 상태가 필요한 호출자는 `view::View::is_modal_active()`를 쓴다.
`crates/tasty-doc-guards/tests/fullscreen_stage_render_gate.rs`는 위 호출 순서를 소스에서
검사한다. 순서가 뒤집히면 요청을 읽는 네 지점에서 값이 항상 false가 될 수 있다.
이 프레임 사이 동작을 런타임으로 측정하는 시험은 없다.

**키보드는 별도로 처리한다.** 마우스 계층과 달리 키보드에는 `handle_keyboard_input` 파이프라인의 **0단계 게이트**가 있다(double-tap 1~3단계보다 앞). 무대 중 ESC 는 그 자리에서 무대만 닫고 즉시 `return` 하므로 4단계(settings/notifications 닫기)에 도달하지 않는다 — "무대 종료 ESC 는 뒤로 전파되지 않는다" 는 입력 규칙이다. 입력 계약 전체(IME·진입 시 정리·OS 레벨 UI·모달과의 공존)는 [fullscreen-stage.md § 입력 계약](../design/systems/fullscreen-stage.md#입력-계약).

### 비활성 surface 클릭 = 전환 우선 (click-to-activate swallow)

**포커스되지 않은 surface 영역을 좌클릭하면, 그 위에 배너/egui 위젯이 있든 없든 그 첫 클릭은 "surface 전환" 이 통째로 소비한다** (macOS click-to-activate 모델). 이 단계는 통합 가드(`egui_consumed || … || banner_hovered`) **위**, modal/popup **아래**에 위치한다(`src/view/main/mouse.rs::handle_mouse_input`). 따라서:

- modal(`overlay_open`)·popup(`popup_owns_point`)은 surface 비소속 독립 상위 레이어라 전환보다 **먼저** 배제된다 — 팝업/모달을 클릭해도 뒤 surface 로 포커스가 넘어가지 않는다.
- Banner 소비(순서 5)는 *동작*(action 위젯·마우스 리포트 차단)에는 적용되나 *비활성 surface 포커스 전환*에는 적용되지 않는다 — 배너 카드를 클릭해도 소속 surface 로 포커스가 간다. 이로써 마우스-캡쳐 배너 같은 persistent 배너가 떠 있어도 surface 전환이 막히지 않는다.
- **트레이드오프**: 비활성 surface 첫 클릭은 전환에만 쓰이고 그 자리 selection/cursor/마우스 리포트로 흐르지 않는다(한 번 더 클릭). 배경 캡쳐 TUI 로 마우스가 새는 것을 막는다.
- 분할선 hit 띠 안의 press 는 이 단계 전에 드래그로 소비된다(순서 2c). 띠 밖만 전환 대상이다.
- gating 은 `surface_id_at_position(x,y) != focused_surface_id` — 이미 활성인 surface 안 클릭은 전환 단계를 건너뛰어 정상(selection/리포트/divider)으로 흐른다. egui 크롬(사이드바·탭바)은 surface rect 밖이라 `surface_id_at_position == None` → 전환 대상 아님 → `egui_consumed` 로 소비.

**타이틀바 좌클릭 press 는 사건 좌표로 가린다.** `egui_consumed` 는 egui 가 직전 패스에 받은 포인터 위치로 정한다(`wants_pointer_input`). 포인터 이동과 press 가 프레임 사이에 함께 오면 타이틀바 버튼 위 press 도 소비되지 않은 것으로 나와 터미널 클릭(선택, 클릭 커서 이동)이 돈다. egui 는 다음 패스에 같은 press 를 처리하므로 한 press 를 두 곳이 받는다. 그래서 타이틀바를 그릴 때 패널 배치 영역을 그 패스 배율로 물리 좌표에 옮겨 `MainViewState::titlebar_rect` 에 두고, 좌클릭 press 의 물리 사건 좌표가 그 안이며 지금 창 안이면 위에 남긴다(`left_press_on_titlebar`, 위·왼쪽 포함, 아래·오른쪽 제외). 짝 release 는 다른 위 press 와 같이 `blocked_press_buttons` 로 위에 남는다. 전체화면 무대처럼 타이틀바를 그리지 않는 패스는 그 영역을 지운다. 판정은 egui 판정을 다시 계산하지 않는 라우팅 규칙이다. 배율이 바뀌면(`Resized`·`ScaleFactorChanged` 처리에서 `sync_scale_factor` 가 바뀐 배율을 알리면) 옛 배율로 적은 영역을 지운다. 다음 패스가 새 배율로 다시 적을 때까지는 egui 판정만 쓴다. 이 판정보다 앞선 단계(메뉴 닫기, OS 테두리 리사이즈, 분할선 우선 press, click-to-activate)는 그대로 먼저 본다.

### 팝업 사각형 / `banner_hovered` 프레임 간 전달

`PopupManager::draw()`(`src/adapters/ui/popup/draw.rs`, modifier-hint 포함) / `BannerManager::draw()`(`src/adapters/ui/banner.rs`)는 렌더 시점에 호출되고 마우스 이벤트는 이벤트 시점에 처리돼 타이밍이 다르다. 팝업은 배치·clamp 를 마친 사각형(host 는 `PopupDrawResult.hit_rects`·`covers` → `state.host_popup_hittest`·`host_popup_covers`, `src/adapters/ui/popup/frame.rs`; plugin 은 `plugin_popup_hittest`·`plugin_popup_covers`, `src/plugin_bridge/popup_render.rs`)을 프레임 간 상태로 남기고, 마우스 핸들러는 이벤트 좌표로 `popup_owns_point` 를 물어 그 좌표의 맨 위 대상을 찾는다. 직전 위치의 hover 값을 쓰지 않으므로 덮이지 않은 곳으로 옮긴 직후의 누름이 이전 hover 로 막히지 않는다. 배너는 draw 결과(`BannerDrawResult.hovered`)를 `state.banner_hovered`(`src/adapters/ui/overlay.rs` 의 draw 패스에서 기록)에 저장해 참조한다. (상세 모델은 [popup 시스템](../design/systems/popup.md) · [banner 시스템](../design/systems/banner.md).)

## 커서 결정

이벤트를 소비한 레이어가 커서를 결정한다(`src/state/mouse.rs::winit_cursor_icon_at`).

| 레이어 | 커서 |
|--------|------|
| egui 위젯 | egui 결정(보통 Default/PointingHand) |
| Popup 타이틀바 | Grab(드래그 이동) |
| Popup 콘텐츠 | Default(또는 콘텐츠별) |
| Banner | Default(또는 내부 action 위젯별) |
| Divider (수직 분할) | ResizeHorizontal |
| Divider (수평 분할) | ResizeVertical |
| Terminal | Text |
| 그 외 surface | None(시스템 기본) |

## 구현 메커니즘 — 렌더링 z-order 가 위 정책과 어긋나지 않으려면

위 표는 **입력 소비** 순서다. 이 순서가 뜻대로 동작하려면 **렌더링** z-order 가 먼저 그 순서와 일치해야 한다(가려진 레이어가 입력을 가로채면 안 되므로). egui 는 CSS `z-index` 같은 임의 값이 없어, 이 절은 tasty 가 렌더링 z-order 를 그 값 없이 어떻게 강제하는지 기술한다.

### (a) `Order` — 5단 고정 tier

egui 는 `egui::Order` enum(`Background` / `Middle` / `Foreground` / `Tooltip` / `Debug`, egui 0.31.1 `layers.rs`)으로 그리기 순서를 5단으로 고정한다 — **enum 선언 순서 그대로**, 매 프레임 무조건 그 순서로 그린다. tasty의 Popup·Modifier-hint·Banner·탭바·상태바는 `Order::Foreground` 안에 있다. 이들의 상대 순서는 `Order`만으로 정할 수 없다. 사이드바의 SidePanel은 Background에 속한다. Divider/Terminal(6/7)은 다른 tier(`Middle` 이하)라 애초에 범위 밖이다.

### (b) 같은 tier 안의 순서 — `Areas::order` + `move_to_top`

같은 `Order` tier 안에서는 `Memory::Areas::order: Vec<LayerId>`(egui 내부, `memory/mod.rs`)가 실제 그리는 순서를 정한다 — 이 Vec 의 **뒤쪽일수록 나중에 그려져 위에 보인다**. 이 Vec 에 편입되려면 그 레이어가 **`egui::Area`로 등록**돼야 하고(`.show(ctx, ...)` 호출 시 내부적으로 `move_to_top` 또는 `set_state`가 `order.push`), 등록된 레이어끼리는 매 프레임 `end_pass()`가 `order.sort_by_key(|l| (l.order, wants_to_be_on_top.contains(l)))`(안정 정렬)로 재배치한다. `Context::move_to_top(layer_id)`(`ctx.move_to_top`)를 호출하면 그 프레임에 "맨 위로" 플래그(`wants_to_be_on_top`)가 서고, 이미 등록된 id 면 그 프레임의 정렬에서 플래그 안 선 다른 레이어들보다 뒤(위)로 간다.

**주의 — `move_to_top` 을 여러 레이어에 순서대로 반복 호출해도, 그 여러 레이어 "끼리의" 상대 순서는 바뀌지 않는다.** 안정 정렬은 플래그가 같은(모두 true) 레이어들을 **서로 tie** 로 묶어, 그 tie 안에서는 각 레이어가 세션 중 **최초로 등록된** 시점의 상대 순서를 그대로 유지한다. 즉 "4개 레이어에 A→B→C→D 순서로 `move_to_top` 을 매 프레임 호출하면 A<B<C<D 계층이 만들어진다"는 직관은 **egui 0.31.1 에서 성립하지 않는다** — 실제로 성립하려면 그 레이어들이 서로 다른 `wants_to_be_on_top` 상태(일부만 true)여야 한다.

### (c) 미등록 레이어 함정

`egui::Area`로 등록하지 않은 레이어는 `Areas::order`에 없다.
`ctx.layer_painter(layer_id)`로 직접 그리면 `GraphicLayers::drain()`이 같은 tier의
등록된 레이어를 모두 그린 뒤에 처리한다. 따라서 등록된 레이어보다 위에 보인다.
`Ui::new(...).layer_id(...)`의 호출 순서를 바꾸는 것만으로는 이 순서를 고칠 수 없다.

### (d) tasty 의 중앙 집중식 강제 — `enforce_foreground_z_order`

`src/gfx/gpu/egui_bridge.rs::enforce_foreground_z_order`(`run_egui_frame` 안 `ui::draw_popups` 직후, 매 프레임 1회 호출)가 Foreground tier 안 Banner/egui위젯(상태바·탭바)의 상대 순서를 강제한다. (b)의 한계 — `move_to_top` 반복 호출로는 계층을 못 만든다 — 때문에, 실제로는 `Context::set_sublayer(parent, child)`(`end_pass` 가 안정 정렬 *이후* child 를 parent 위치 바로 뒤로 splice — 등록 시점과 무관한 강제 인접 배치, egui 내부적으로 `Window` 안 하위 `Area` 배치에 쓰는 것과 같은 API)를 조합한다:

- `banner_layer` 를 부모로, `status_bar`/각 pane 의 `tab_bar` 를 자식으로 묶어 **Banner < {상태바, 탭바}** 를 등록 시점과 무관하게 고정한다.
- `set_sublayer` 는 **1단 들여쓰기만** 지원한다. parent 가 다른 sublayer 의 child 이면 동작이 egui 문서상 unspecified 다(실측: `Areas::end_pass` 가 `sublayers` HashMap 을 순회하는 순서에 좌우돼 비결정적으로 깨질 수 있음). 그래서 다른 그룹을 이 체인에 엮지 않는다.

**Modifier-hint < Popup** 은 팝업 관리자(`PopupManager::draw`)가 정한다. 포커스를 받지 않는 팝업(modifier-hint·복원 안내)을 그리기 순서 맨 앞에 두고 `restack_layers` 로 egui 순서를 맞춘다. egui 는 누른 영역을 맨 위로 올리므로, 포커스를 받지 않는 팝업을 누른 프레임에는 모든 팝업 레이어를 함께 올려 순서를 지킨다. 덮는 범위를 막는 레이어를 누른 프레임과, 팝업 상자 안이지만 콘텐츠 Area 밖(제목줄·테두리 띠)을 누른 프레임도 같다. 그 자리는 egui가 상자 아래 막는 레이어를 누른 영역으로 보고 올리므로, 함께 올리지 않으면 막는 레이어가 본문을 덮어 본문이 포인터를 받지 못한다. modifier-hint 는 사용자가 modifier 를 처음 누르는 프레임에야 등록되므로 배너보다 늘 늦게 등록되고, 안정 정렬에서 배너 위에 남는다.

결과적으로 Banner(5) < {상태바·탭바}(4) < Modifier-hint(2b) < Popup(2) 이 재현된다. Modal(1)은 별도 OS 창이라 범위 밖, Divider/Terminal(6/7)은 다른 `Order` tier 라 범위 밖이다.

Popup 과 Modifier-hint 를 겹쳐 Popup 이 위에 보이는 것은 `the_hint_stays_below_other_popups` 가 egui 레이어 판정(`layer_id_at`)으로 확인한다.
Banner와 탭바를 겹친 비교에서도 `enforce_foreground_z_order`가 있을 때 탭 칩이 위에 보였다.
각 요소를 단독으로 표시하는 경우도 확인했다.

상태바는 탭바와 같은 `set_sublayer(banner_layer, ...)` 관계를 쓴다. 다만 Banner 카드가
zone 상단에 고정되고 `set_clip_rect(zone)`에 잘리므로 상태바와 직접 겹치는 배치는
만들지 못했다. 같은 구현을 쓴다는 근거와 실제 화면에서 확인한 범위를 구분한다.

### 레이어별 Order/Area 등록 현황 (조사 결과)

| # | 레이어 | `Order` | 등록과 처리 |
|---|--------|---------|------------|
| 1 | 모달/오버레이(`overlay_open`) | 해당 없음 | 별도 OS 창. rename 다이얼로그는 popup 경로(#2) |
| 2 | Popup | Foreground | `egui::Area` 등록 |
| 2 (예외) | `plugin_bridge/popup_render.rs` mesh popup | Foreground | 펼친 덮지 않는 셸은 기본 미등록. host popup과 z-order를 비교할 때 조건부 등록(아래 절) |
| 2 (예외) | 덮는 mesh popup의 셸·덮음 막이 | Foreground | 막이는 `egui::Area`. 셸은 Area가 아니지만 host popup이 없어도 처음 그린 패스부터 막이 바로 뒤로 `Areas::order`에 등록(아래 절) |
| 2 (예외) | 접힌 mesh popup의 보기 버튼 | Foreground | 셸 id로 `egui::Area` 등록(`display::draw_collapsed`). 처음 보이거나 다시 보인 패스에 egui가 이 Area만 올린다 |
| 2b | Modifier-hint·복원 안내 | Foreground | 팝업 관리자가 `egui::Area` 등록(포커스를 받지 않는 팝업) |
| 4 | 사이드바·탭바·상태바 | 혼재 | SidePanel은 Background 미등록. 탭바·상태바는 Foreground 등록 |
| 5 | Banner | Foreground | 등록됨. `enforce_foreground_z_order`가 탭바·상태바 아래로 배치 |
| 6 | Divider | Middle | raw painter. 표의 입력 순위는 좌표 판정으로 처리 |
| 7 | Terminal/Surface | 터미널은 egui Order 밖, 비터미널 egui 영역은 Background | egui 영역만 등록. native WebView는 별도 표시 경로 |

### Background tier(사이드바 SidePanel·Explorer·Markdown·Html)는?

Background 안에서는 현재 서로 겹치는 레이어를 검증할 배치가 없다. 사이드바는 고정
도킹되고 surface 콘텐츠는 각 pane/tab 영역에 그려진다. Foreground의 순서 제어가
Background에도 적용되는 것은 아니다. plugin이 자유 위치 오버레이를 추가하는 등
겹침이 생기면 해당 tier의 등록 순서와 실제 화면을 따로 확인한다.

### `plugin_bridge/popup_render.rs` — 의도적 예외

`draw_plugin_popups`의 mesh popup 셸(`Id::new("plugin_mesh_popup").with(instance_id)`)은
기본적으로 raw `layer_painter`를 쓴다. 전체 화면 scrim을 등록된 Foreground 위젯보다
위에 그리기 위해 Area에 등록하지 않는다. 위젯 트리 없이 `collect_mesh_popup_input`이
raw 이벤트를 plugin으로 전달하므로 host Area의 스크롤·hover 라우팅도 필요하지 않다.
덮는 팝업은 셸 아래에 덮음 막이 Area를 두고, `push_popup_layers`·`PassLift`
(`popup_render/cover_layers.rs`)가 막이 < 셸 순서를 맞춘다. 덮는 팝업의 셸은 host popup이 없어도 처음
그린 패스부터 막이 바로 뒤로 `Areas::order`에 등록된다. 막이 Area가 처음 보이거나 다시 보인 패스,
누름(주·보조·가운데 버튼)이 든 패스에는 그 패스의 plugin 레이어를 모두 지금 순서대로 함께 올린다.
다만 다시 보인 막이가 이미 자기 셸 위에 있으면 그 패스에는 함께 올리지 않고 아래 되돌림만 건다. 함께 올린
레이어끼리는 순서가 그대로라 막이 < 셸과 plugin popup끼리의 순서가 남는다. 접힌 popup은 셸 id로 보기 버튼 Area를
띄워 셸이 먼저 순서에 들므로, 덮지 않고 접혀 있던 popup을 펼쳐 덮게 되면 막이가 셸 뒤에 등록된다.
막이가 자기 셸 뒤에 있는 것을 본 패스에는, 이번 패스까지 쌓인 순서 벡터(`Memory::layer_ids`)에서 그 셸
자리부터 뒤에 있는 plugin 레이어를 그 막이만 빼고 올린다. 셸 앞 레이어와 막이가 제자리라 막이가 셸 바로
아래로 오고, 펼친 popup이 아래든 위든 다른 popup과의 순서는 그대로다. 한 패스에 막이 하나를 되돌리므로,
자기 셸 위에 있는 막이가 n개면 아래 목록의 일이 없는 조용한 패스 n개가 걸린다.

막이 < 셸이 틀리는 패스는 다음과 같다.

- 펼친 패스. egui가 처음 보인 막이 Area를 스스로 올려, 그 패스에는 되돌릴 수 없다.
- 자기 셸 위에 있던 막이가 다시 보인 패스. 되돌림만 걸지만 egui가 다시 보인 막이 Area를 올려 막이도 함께
  오르므로 셸 위에 남는다.
- 되돌릴 패스에 누름이나 다른 막이의 다시 보임이 겹친 패스. 모두 함께 올리는 쪽을 따르고 막이도 함께
  올리므로 막이가 셸 위에 남는다(막이를 빼고 모두 올리면 막이가 plugin 레이어 맨 아래로 가 다른 popup의
  셸 아래에 남는다).
- plugin popup 쪽이 누름으로 보지 않는 버튼(뒤로·앞으로)으로 막이를 누른 패스. egui는 어느 버튼이든 눌린
  Area를 올리지만 `PassLift`는 올림을 걸지 않아 그 막이만 오른다. 다른 막이를 되돌리는 패스와 겹치면 순서가
  맞던 popup의 막이도 자기 셸 위로 갈 수 있다. 예: `[A막이, A셸, B셸, B막이]`에서 B를 되돌리는 패스에 A 막이를
  뒤로 버튼으로 누르면 `[A셸, B막이, A막이, B셸]`이 된다. 그런 막이는 다음 조용한 패스부터 되돌림 대상이고,
  이 예는 조용한 패스 1개 뒤 `[A막이, A셸, B막이, B셸]`로 돌아온다. 주·보조·가운데 버튼 누름은 함께 올리는
  패스라 막이 < 셸이 남는다.

그래서 "다음 패스에 바로잡힌다"는 자기 셸 위에 있는 막이가 하나이고 다음 패스에 누름·다시 보임·뒤로·앞으로
버튼 누름이 없을 때만 맞는다. 그런 일이 이어지면 그런 일이 없는 첫 패스에 바로잡히고, 그런 막이가 n개면
조용한 패스 n개가 걸린다.

이 popup을 Area에 등록하려면 상대 순서도 함께 정해야 한다. 등록만 하면 먼저 등록된
Banner나 상태바보다 아래에 그려질 수 있다.

더 나중에 열리거나 클릭된 host popup(`file_picker` 등)은 예외다.
`enforce_host_plugin_popup_z_order`(`src/gfx/gpu/egui_bridge.rs`)가 공유
`z_seq`(`tasty_host_plugin::next_popup_z_seq()`)를 비교하고 `ctx.set_sublayer()`로
host popup을 위에 배치한다. 부모는 아래 묶음에서 이번 패스까지 쌓인 순서 벡터
(`Memory::layer_ids`)상 맨 뒤인 레이어 하나다. 덮는 plugin popup은 막이와 셸 두 레이어라,
둘 다 부모로 걸면 (d)의 1단 제약처럼 `end_pass`의 HashMap 순서에 따라 패스마다 결과가 달라진다.
순서에 없는 아래 레이어(Area 없는 일반 셸)는 egui가 순서 있는 레이어 뒤에 그리므로, 묶음 순서대로
`move_to_top`해 순서에 넣고 그중 마지막을 부모로 한다. 이 호출은 parent와 child를 모두
`Areas::order`에 등록한다. host popup이 없으면 일반 plugin 셸은 미등록 경로로 그리고(덮는 popup의
셸은 위처럼 등록된다), plugin popup의 `z_seq`가 더 크면 같은 방식으로 plugin 묶음을 host 묶음 위에 둔다.
부모 선택은 이번 패스에 이미 순서에 있는 레이어의 올림 예약(`move_to_top`)을 보지 못한다. 아래 묶음
일부만 이번 패스에 올라가면(예: host가 아래일 때 host popup 본문을 누른 패스) 벡터 위치로 고른 부모가
패스 끝 순서의 맨 위가 아닐 수 있어, 그 패스 하나는 위 묶음이 이번 패스에 오른 아래 묶음 레이어 아래로
갈 수 있다. 위 묶음은 모두 부모 하나의 자식이라 `end_pass`가 한꺼번에 부모 바로 뒤에 붙인다.
plugin이 아래일 때 plugin 레이어 일부만 오르는 패스는 다음 셋이다.

- 막이를 셸 아래로 되돌리는 패스. 셸 자리부터 뒤만 올리고 막이는 제자리라, 벡터 맨 뒤 레이어가 올리지 않은
  막이면 그 패스 하나는 위 묶음이 plugin 레이어 일부(셸 자리부터 올린 레이어) 아래로 간다.
- 접힌 popup의 보기 버튼 Area가 처음 보이거나 다시 보인 패스. egui가 그 Area만 올리고 `PassLift`는 올림을
  걸지 않는다. 예: `[A셸(접힘), B막이, B셸, H]`에서 A만 숨었다 다시 보이면 B셸을 부모로 골라
  `[B막이, B셸, H, A셸]`이 되어, 그 패스 하나는 접힌 A가 host popup H 위에 그려진다.
- 뒤로·앞으로 버튼으로 막이를 누른 패스. egui가 그 막이만 올린다.
자세한 규칙은 [popup.md의 Host ↔ Plugin popup z-order](../design/systems/popup.md#host--plugin-popup-z-order)를 따른다.

### `overlay_open` — 정의 3 개

"오버레이가 열려 있는가" 는 **하나의 판정이 아니다.** 이름과 모양이 비슷한 정의가 셋 있고,
용도가 달라 조건도 다르다. **새 상태를 추가할 때는 세 정의를 각각 확인한다.
키보드 판정은 호출하는 곳의 처리 순서도 확인해야 한다.**

| 정의 | 조합 | 묻는 질문 |
|------|------|-----------|
| `MainViewState::keyboard_overlay_open()` (`src/state.rs`, 순수 술어는 같은 파일 하단) | settings + 포커스 노드인 input dialog + focused host popup + 키 주인 plugin popup | 키/IME 를 host egui 로 들여보낼지(= 터미널 포워딩을 막을지). 경로 키는 이 값 대신 [키 경로의 수신자](#키-경로와-수신자)로 정한다 |
| `MainView::mouse_overlay_open()` (`src/view/main/mouse.rs`) | settings + **무대** | 메인 화면의 좌표로 마우스를 처리할지 |
| `MainViewState::has_egui_overlay_open()` (`src/state.rs`) | dialog + plugin popup + popup(visible) + **무대** + tutorial | WebView(OS 네이티브 자식 뷰) 위에 대상 오버레이가 있는지. 숨길지는 이 값과 별도의 오버레이 모드(`state::webview_overlay`)가 정한다. 모드가 숨김이면 모두 숨기고, 아니면 보인 채 대상 영역을 backend 에 넘긴다([WebView](../design/systems/webview.md#모드-결정)). 토스트는 여기에 들어가지 않고 카드와 겹치는 WebView 중 키를 받지 않는 것만 숨긴다([토스트](../design/systems/toast.md#native-webview-위의-토스트)) |

왜 조합이 다른가:

- **키보드/IME 판정**은 키 이벤트를 egui와 중앙 디스패처(터미널/단축키) 중 어디로 보낼지 정한다. 이 앱은 키를 기본적으로 egui 에 주지 않으므로, "지금 텍스트 입력을 받는 오버레이가 있는가" 라는 넓은 정의가 필요하다.
- **마우스** 는 `src/view/main.rs` 의 이벤트 분기에서 **항상 무조건** egui 로 먼저 전달되고 `egui_consumed` 로 결과를 받는다 — 라우팅 전제 자체가 없다. 그 결과는 직전 패스의 포인터 위치 기준이라, 타이틀바 좌클릭 press 는 위 '타이틀바 좌클릭 press' 단락의 사건 좌표 판정을 함께 쓴다. Popup 위 클릭은 이미 `egui_consumed`/`popup_owns_point`(위치 기반)로 정확히 처리되므로, 여기 남은 항은 **모달(별도 OS 창) 전용** 보강 게이트일 뿐이다. `has_input_dialog_open()`(rename, popup 시스템으로 구현됨)과 `popups.has_focused()` 는 정책상 Popup 이 비모달이라 위치 밖 클릭까지 막을 이유가 없어 안 들어간다.
- **WebView** 는 입력이 아니라 **표시** 질문이다. WebView 는 OS 네이티브 자식 뷰라 wgpu 표면 **위**에 있어 "안 그리는 것" 만으로는 사라지지 않는다 — 숨기려면 `set_visible(false)` 가 필요하고 그 게이트가 이 함수다. 그래서 popup 을 `has_focused()` 가 아니라 `has_visible_open()` 으로 넓게 본다. WebView 의 OS 키 포커스 회수와 넘김은 이 값이 아니라 포커스 노드에서 읽는다(`webview_sync::key_release::release_webview_key_focus`, `webview_sync::key_give::give_webview_key_focus`). 페이지를 보인 채 두는 모드에서는 대상이 보이는 동안 WebView 영역의 포인터를 호스트가 받으므로, 페이지 위 클릭도 egui 의 바깥 클릭으로 처리된다.

**plugin egui-mesh popup 의 키보드 계층**: 이 popup 은 host 인스턴스가 아니라 `popups.has_focused()` 로 잡히지 않지만, 키보드 계층에서는 **focused host popup 과 동급**이다 — 창의 포커스 노드이면 키/IME 가 egui 로 들어가고 터미널로는 안 간다. 열려 있기만 한 plugin popup(다른 범위, passive)은 키를 가져가지 않는다. 그 **키와 IME 조합**은 `collect_mesh_popup_input` 이 `ctx.input` 에서 수집해 plugin 프로세스로 forward 하므로, 게이트가 닫혀 있으면 forward 소스가 비어 입력이 통째로 터미널로 전달된다. IME 는 조합 세션 네 단계를 모두 전달한다 — Commit 만 실으면 egui `TextEdit` 이 조합 결과를 조용히 버린다([egui-mesh-channel § 입력 게이트](../dev-guide/egui-mesh-channel.md)). 게이트 지점(winit 이벤트 핸들러)은 `PluginManager` 에 접근할 수 없어 포커스 칸과 렌더 프레임이 남긴 plugin 후보로 정하는 `MainViewState::plugin_popup_owns_keys()` 를 읽는다 — 마우스 쪽 팝업 사각형과 같은 프레임 간 전달 패턴이다(위 "프레임 간 전달" 절). 같은 술어를 IME 라우팅(`view::main::ime`)과 plugin surface 단축키 게이트(`app::plugin_glue::shortcut`)도 공유한다. `set_ime_allowed` 판정은 이 술어가 아니라 창의 포커스 노드에서 만든 IME 대상을 읽는다(`ime_permission::window_ime_allowed`). plugin popup 은 host egui 위젯이 없으므로 그 대상은 선언 `keyboard` 로 정한다. 겹친 popup 중 **누가** 키를 갖는지는 z 순서가 아니라 창의 포커스 노드가 정한다([popup.md § 포커스](../design/systems/popup.md#포커스)).

#### 무대는 창 키 경로의 정면 함수가 함께 본다

`has_egui_overlay_open` 에 무대가 들어가 있어도 나머지 둘은 각자의 조건을 확인한다 — 그 함수의
프로덕션 소비처는 WebView 표시 하나뿐이다. `keyboard_overlay_open()` 에는 무대 항이 없다. 창 키 경로는
그 술어를 직접 부르지 않고 정면 함수 `MainViewState::window_keys_to_overlay()`(`src/state.rs`, 본문
`keyboard_overlay_open() || fullscreen_stage_active()`)를 부른다. 술어를 직접 부르는 곳은 아래 1·2 둘뿐이다.

| # | 지점 | 무대 | 근거 |
|---|------|--------|------|
| 1 | `window_keys_to_overlay` 정의(`src/state.rs`) | 정의에 포함 | 아래 3의 지점이 모두 이 함수를 부른다 |
| 2 | `src/state/popup_key_owner.rs` `window_holds_terminal_keys`(경로 키가 아닌 사건의 터미널 포워딩 게이트). 호출부는 같은 파일의 `window_key_holds_terminal` 이고, 그 함수를 `handle_keyboard_input`(`src/view/main/keyboard.rs`)이 부른다 | **없음** | 호출부 함수 **앞**의 0단계 게이트(`try_consume_fullscreen_stage_key`)가 무대 사건을 먼저 처리하고, 그 게이트가 넘기는 키는 그 함수가 정본이다. 그 게이트가 사라지면 이 식도 무대 항이 필요해진다 |
| 3 | 정면 함수를 부르는 곳: `window_feeds_egui`(egui feed 게이트, `src/state/popup_key_owner.rs`), IME(`src/view/main/ime.rs`), 경로 키가 아닌 winit 사건의 plugin 명령 게이트(`src/adapters/ui/input/key_nodes.rs`), `ui.state` 의 `keyboard_shortcuts_gated`(`src/adapters/ipc/handler/debug_state.rs`), 외부 끌어내기(`src/view/main/file_drag.rs` `poll_outbound_drag`), 편집 키 판정(`src/view/main/edit_keys.rs`), 플러그인 surface 편집 키(`src/view/main/plugin_surface_keys.rs`) | 정면 함수 | egui feed 는 방향이 반대다(무대 콘텐츠는 egui 위젯이라 키가 egui 로 가야 한다). IME 는 무대만 떠 있으면 조합 Commit 이 터미널로 샌다. plugin 단축키는 `dispatch_window_event_to_view` 이전에 돌아 0단계 게이트를 거치지 않는다. native WebView 가 넘긴 키와 native 편집 키는 이 함수를 읽지 않는다. 넘긴 키는 `webview_keys::forwarded_key_gate_open`, 편집 키는 `WebViewKeyBridge::input_blocked` 가 정한다([WebView 호스트 계약](../design/systems/webview.md)). 편집 키·플러그인 surface 편집 키는 무대에 들어간 키가 뒤쪽 화면에서 다시 쓰이지 않게 한다. 끌어내기는 OS 드래그라 렌더한 오버레이로 덮을 수 없어 취소한다. 보고 값은 무대 중에 "막히지 않았다"고 보고하지 않게 한다 |
| 4 | `mouse_overlay_open()` 정의 | 정의에 포함 | 마우스 다섯 호출부 전부가 이 하나를 본다 |
| 5 | `has_egui_overlay_open()` 정의 | 정의에 포함 | WebView 가 무대 위로 뚫고 나오지 못하게 |

무대를 `keyboard_overlay_open()` 안에 넣지 않은 이유는 2 다 — 그 지점은 무대에 대해 다른
답(0단계 게이트가 이미 처리)을 쓴다. `crates/tasty-doc-guards/tests/fullscreen_stage_input_gate.rs` 의
`every_overlay_open_composite_is_stage_aware` 가 (a) 정면 함수 본문이 무대를 보는지, (b) 술어를 직접 부르는
곳이 1·2뿐인지, (c) 정면 함수 호출부 집합이 3과 같은지를 소스에서 확인한다. 시험 파일과 소스 가드는 호출부로
세지 않는다. 새 호출부가 생기면 그 테스트가 실패하고, 그때 이 표도 함께 갱신한다. 2 의 예외도 그 테스트가
"0단계 게이트가 유지되는가" 로 함께 검증한다.

탐색기 타입어헤드와 html 주소 입력칸처럼 그리기 중 키를 받을지 정하는 판정은 정면 함수를 부르지 않는다. 그리는
입력 몫의 키 노드(`MainViewState::pass_key_node`, 그 몫이 팝업에 묶이지 않았을 때의 몫 포커스 노드)가 자기 노드
(`Surface`·`HtmlAddress`)인지로 정한다. 그 몫의 포커스 노드가 무대면 받는 surface 가 없으므로 무대에 들어간 키가
뒤 탐색기로 가지 않는다. 그리기 경로에서 지금 포커스·키 게이트를 읽는 자리는 소스 가드
`source_guards::draw_pass_key_reads` 가 호출 자리(파일·감싼 함수·호출 줄) 명부로 고정한다.

알려진 미해소 사안: popup 바깥 클릭이 popup 을 닫으면서, 그 클릭이 겨냥한 하위 액션도 같은 클릭에서 함께 발생한다. 닫힘만 소비하고 액션을 막을지는 UX 판단이 필요해 별개 사안으로 분리돼 있다.

### 새 Foreground 레이어를 추가할 때 체크리스트

1. `egui::Area::new(...).order(Order::Foreground)...show(ctx, |ui| { ... })` 로 그린다 — bare `Ui::new(...).layer_id(...)` 금지((c) 참고).
2. 이 레이어가 위 정책 표의 어느 순서에 들어가는지 정하고, `enforce_foreground_z_order` 의 `set_sublayer` 체인에 끼워 넣는다. 기존 그룹(Banner↔{상태바,탭바})에 합류시키거나, 새 그룹을 만들 때는 **1단 들여쓰기 제약**((d) 참고)을 넘지 않게 그룹을 겹치지 않게 나눈다.
3. 정말 모달처럼 항상 최상단이어야 하는 예외라면(예: 위 plugin popup) Area 미등록을 의도적으로 유지하고 그 이유를 주석/문서로 남긴다.
4. 겹치는 배치를 만들어 `tasty screenshot` 으로 실측 확인한다(디자인 시나리오만으로 단정하지 않는다, `docs/dev-guide/self-verification.md`).

**전체화면 무대는 이 체크리스트의 2 번 대상이 아니다.** 무대(`src/adapters/ui/fullscreen.rs`)는
1 번대로 등록된 `Area`(`Order::Foreground`)로 그리지만 `enforce_foreground_z_order` 체인에는
들어가지 않는다 — 무대는 **별개 프레임**에서 그려지고(`Gpu::render` 의 무대 분기) 그 프레임에는
host chrome·popup·오버레이가 아예 그려지지 않아 같은 tier 안에서 순서를 다툴 상대가 없기
때문이다. 3 번(Area 미등록으로 최상단을 얻는 예외)에 기대지 않은 것도 같은 이유다. 상세
[`design/systems/fullscreen-stage.md`](../design/systems/fullscreen-stage.md).

## 키 입력 경로

키보드 입력은 좌표가 아니라 창의 포커스 노드에서 시작한다. 키 하나는 포커스 노드에서 engine 쪽으로 오르는
노드 목록(키 경로)을 따라가고, 그 키를 처음 쓰는 노드가 받는다. 팝업이 쓰지 않는 키는 그 팝업이 붙은 노드와
그 위 level의 단축키로 올라간다. 메인 창에 적용하고, 설정·plugins·preset·quit 같은 별도 창은 그 창의
입구(`judged_window_event`)와 [별도 창 입력 패스](#별도-창-입력-패스)대로 처리한다.

### 키 사건 순서

사건 하나의 출발 노드는 한 번 정한다(`MainView::settle_key_event`: 정규화 → 입력 몫 끊기 → 수신자, 결과는
`MainView::key_decision`). winit 키는 App 입구(`App::route_window_input`)가 plugin 명령 판정(`try_plugin_shortcut`) 앞에서
정하고, MainView 입구(`MainView::handle_engine_event`)는 같은 사건에서 다시 정하지 않는다(`MainView::key_settled`). 그 밖의
사건과 편집 보류 재생은 view 의 단계(`MainKeySteps::settle_key_node`)가 같은 함수로 정한다. egui
적재(`feed_egui_keyboard`)와 키 처리(`handle_keyboard_input`)는 그 결과를 읽고, App plugin 명령 단계는 같은 자리에서
한 번 정한 게이트와 경로 level(`key_nodes::settle_key`, `MainView::key_plugin_step`)을 읽는다. 편집 보류 재생
(`ReplayStep::Original`·`ReplayStep::Input`)은 원래 사건 때 값을 쓰지 않고 재생 시점에 다시 정한다(`src/app/edit_key_replay.rs`). 단계 순서의 정본은
`run_key_event`(`src/view/key_event.rs`)와 메인 창 단계 구현 `MainKeySteps`(`src/view/main/key_event_steps.rs`)이고
`source_guards::edit_key_judgment_order`·`press_focus_call_sites`가 고정한다. egui 적재는 `MainViewState::window_feeds_key`,
터미널로 보낼지는 `MainViewState::window_key_holds_terminal`이 정한다. vi 복사 모드는 그 터미널 노드의 내용이라 키가 그 터미널에서 끝날 때만 받고(`view::main::vi_key_node::vi_key_step`), 대상 터미널이 보이지 않게 되면 포커스와 무관하게 다음 키에서 끝난다.

### 보류 줄

보류 검사는 어느 단계도 사건을 읽기 전, 창 입력 맨 앞의 한 자리다. 메인 창은 App 입구(`App::route_input_steps`의 첫 줄),
설정·plugins·preset 창은 그 창 입구(`judged_window_event`의 첫 줄)다. 열린 줄이 사건을 받는다. 메인 창의 줄은 plugin 편집
보류 줄(`PluginEditHolds`)과 창의 줄(`EditKeyState`: 편집 보류, 정착 줄) 중 열린 하나다. 한쪽이 열린 동안 온 사건은 그 줄에
서므로 다른 쪽을 만들지 못해 둘은 함께 열리지 않는다. 키·IME·수식키·포커스 사건의 입력 몫은 줄 끝에 서고, 포인터 입력도
이미 줄 선 것이 있으면 뒤에 선다(`held_order`).

정착 줄: 줄이 닫혀 있어도, 정착되지 않은 앞 입력(포커스를 옮길 수 있는 앞 입력)이 있으면 키·IME 사건은 그 입력을 가져간
패스 뒤로 미룬다. 보류의 정본은 `EditKeyState::hold_front` 와 재생 호출(`App::replay_edit_steps`, 별도 창
`view::replay_edit_keys`)이고, 줄의 상태 규칙은 `edit_keys_hold_tests.rs`(`a_key_after_unsettled_egui_input_waits_for_its_pass`
등)가 잰다. 그래서 [팔레트를 닫는 Esc, 글자]의 글자는 Esc 를 그린 패스 뒤에 그때의 포커스 노드(터미널)에서 정한다. 패스 뒤
노드에서 다음 키의 수신자는 `window_key_gate_tests.rs`의
`the_next_key_after_a_focus_moving_pass_is_received_at_the_node_it_left` 가 본다. 대가로 클릭 뒤 같은 묶음의 키는 한 패스 늦다. 터미널로
가는 키는 egui 에 싣지 않아 뒤 키를 붙잡지 않는다.

줄이 풀리면 원래 키(편집 판정을 받은 키)는 판정한 편집으로 view 에 한 번 넘기고, 줄 선 입력은 모두 받은 순서대로 창 입력
처음부터 다시 지난다(`ReplayStep::Input`·`ReplayStep::Debug`, 별도 창은 `view::replay_edit_keys`). 재생 중 사건이 새 보류를 만나면 그 사건과
남은 재생 사건이 그 줄 앞에 그대로 선다(재생은 한 호출 안에서 끝나 그 사이 새 입력이 끼지 않는다). 출발 노드와 수신자는
재생 시점에 다시 정한다. quit 창은 팝업 관리자가 없어 맨 앞 검사 없이 지금의 편집 보류(단계 6 안)만 쓴다. 단계 6 안의
줄 서기(`EditKeyState::judge`의 `queues`)는 quit 창과 egui 전용 창이 쓰고, 메인 창과 세 창에서는 맨 앞 검사가 먼저 받는다.

debug egui 주입(키·포인터·글자·클립보드, 메인 창과 별도 창)도 같은 줄에 선다. 주입과 winit 사건은 둘 다 줄 항목
(`edit_keys::LineEntry`)이라 맨 앞 판정 함수를 함께 부른다: plugin 줄은 `App::queue_behind_plugin_edit`, 창의 줄은
`EditKeyState::hold_front`(줄 뒤 서기 `queue_behind`, 보류·정착 판정)다. 그래서 보류·정착·붙여넣기 기다림 중단
(`HeldEvent::interrupts_await`)이 주입에도 같다. 주입 키 이름은 줄에 서기 전에 egui 키로 바꾸고, 바꿀 수 없는 이름은
줄에 서지 않는다(`ipc::debug_egui_key::key_input`). 장면은 `edit_keys_hold_tests.rs`의
`a_debug_input_takes_its_place_in_the_hold_line`·`a_debug_key_after_unsettled_input_waits_for_its_pass`·
`a_debug_press_behind_a_queued_key_while_a_paste_reads_waits`, `plugin_paste_await_tests.rs`의
`a_debug_button_press_ends_a_paste_await`, `debug_egui_key.rs`의 `an_unmapped_key_name_on_an_open_line_is_not_injected` 가
정본이다.

줄 밖 입력: X11
`DeviceEvent::Key`는 입력이 아니라 관찰이라 줄에 서지 않는다. 누름 때 explorer 입력 주인을 도착 시각과 함께 물리 키마다
차례로 기록하고, 키를 처리할 때 그 키가 도착한 시각의 관찰과 짝지어 그때의 주인으로 걸러 소비한다(`ExplorerImeKeys::take`).
그래서 같은 물리 키의 두 누름이 줄에 서도 각자 자기 관찰을 쓰고, 줄 섰다 재생한 키도 재생 시점 주인을 쓴다.

### 별도 창 입력 패스

설정·plugins·preset 창의 키 사건은 메인 창과 같은 키 사건 순서(`run_key_event`)를 창 입구(`judged_window_event`)에서
지난다. 사건 시점 노드는 팝업 인스턴스 하나이거나 창 위젯이고, 노드를 정하는 함수는
`PopupManager::window_key_node`(`src/adapters/ui/popup/window_segments.rs`) 하나다. 덮인 노드는 포커스 노드가 될 수 없다는
메인 창 규칙도 같고, 덮음은 `PopupManager::window_uncovered`(그 안의 `window_cover_above`) 한 자리가 적용한다. 관리자
포커스 표시도 그 노드를 읽는다(`show_window_focus`). 단계 3~5 에서 누름·키 사건은 egui 입력에 들어가기 전에 그
노드로 입력을 끊고(끊는 조건은 메인 창과 같은 `PopupManager::cut_key_frame`), 누름은 그 자리에서 포커스를 옮긴다. 덮는
팝업의 덮음 막이를 누르면 그 팝업을 누른 것이고, 그 누름을 그리는 패스는 포커스를 다시 정하지 않는다. 단계 4 수신자는 메인
창과 같은 `key_route::route_key`가 그 노드에서 정한다(`PopupManager::settle_window_key`,
`key_nodes::separate_window_receiver`). 경로의 노드는 `key_nodes::separate_window_levels` 가 정하고, 단계 4 결과
`WindowReceiver`(팝업·창 위젯·창 자체 처리·없음) 하나가 뒤 단계를 모두 가른다: 편집 판정(`window_edit_target`), egui
적재(`JudgedWindowSteps::feed_egui`), 창 자체 처리(`JudgedWindowSteps::run_receiver`). egui 에 실은 키의 몫은 출발 노드로
묶는다. 장면은 `window_input_tests.rs`의
`a_key_a_covering_popup_does_not_use_reaches_no_window_node`·`an_engine_key_under_a_covering_popup_reaches_the_window_s_own_handling`·
`a_paste_under_a_covering_popup_starts_no_edit_in_the_background_field`, `judged_event.rs`의
`a_key_a_covering_popup_does_not_use_is_not_loaded_into_egui`·`a_key_a_covering_popup_uses_is_loaded_into_egui`·
`a_bare_escape_an_ignoring_uncovering_popup_passes_up_skips_the_window_content` 이 정본이다. 더블탭 검출기는 단계 11 맨 앞에서 메인 창과 같은 자리(`view::key_event::key_ends_at_latch`,
`judged_event::window_tap_front`)로 수신 노드와 관계없이 모든 키를 받고, 검출한 동작은 그 사건 경로의 level
(`key_nodes::separate_window_levels`)로 거른다. 그래서 engine level 인 toggle_settings 더블탭은 덮는 팝업 아래에서도 돌고,
창 내용인 녹화 캡처는 창 노드가 받을 때만 둔다(`judged_event.rs`의
`a_toggle_settings_double_tap_under_a_covering_popup_closes_the_window`·`a_double_tap_under_a_covering_popup_leaves_the_window_capture_alone`). egui 에 실은 bare Esc 는 그 몫을 끝내고, 수신자가 팝업이면 메인 창과 같은
넘김 기록으로 그 Esc 를 키 주인에 넘기고 같은 규칙으로 포커스를 푼다(`PopupManager::apply_window_escape`,
`PopupState::receive_escape`). debug 주입은 위의 줄 항목 판정을 지난 뒤 같은 입구를 지나고, 실을 사건이 없으면(빈
클립보드의 붙여넣기) 끊지도 묶지도 않는다(`view::window_input::inject_window_key`). 주입 누름이 옮긴 노드는 다음 주입 키에도
같다(`window_input_tests.rs`의 `a_debug_press_on_a_popup_moves_the_node_for_the_next_debug_key`). 패스는 메인 창과 같은 순서 함수로 열고 닫으며
(`GpuState::run_window_pass`), `run` 전에 결속 없는 몫의 키 주인을 관리자에 둔다(`PopupManager::begin_window_run`).
장면별 기대는 `window_input_tests.rs`와 `judged_event.rs` 시험이 정본이다. quit 창은 팝업 관리자가 없어 노드가 창 위젯
하나다.

### 경로 키

키 경로를 지나는 사건은 경로 키뿐이다. 경로 키인지와 지금 경로로 남는 사유(뗌, 수식키 단독 누름)는
`key_class::classify_key`가 정한다. egui 키 판정이 egui-winit 변환과 같은지는 `key_class_tests.rs`가 잠금 버전 소스와
대조한다. egui 키가 없는 누름(egui 키 없이 글자만 내는 키 등)도 경로 키다(`RouteKey::key` 가 `None`). 포커스 노드에서
시작해 `Text` 노드가 명령 수식키 없이 받으면 egui 에 실려 egui-winit 이 글자 사건으로 넣고, 그 밖의 노드는 쓰지 않아
위로 오른다. 그래서 오버레이가 열린 채 `Keys` 팝업이 포커스여도 그 키는 조상 바인딩에 닿는다. 클립보드 조합(Ctrl/⌘+C·X·V)과 편집 바인딩 키도 경로 키이고, 편집 대상은 그 수신자다
(`edit_target`: 단계 6 의 host egui 편집 판정·plugin 팝업 편집 요청·plugin surface 편집 요청, 단계 8 의 plugin 붙여넣기
대상). 그래서 `Keys` 팝업이 포커스여도 편집 키는 그 팝업이 쓰지 않아 경로를 올라가고, 경로가 surface 에 닿지 않고 끝나면
plugin surface 편집 대상도 없다. App 의 plugin surface 편집 보류 정리도 같은 경로 끝 surface 를 읽는다
(`key_nodes::edit_key_surface`). 수식키 없는 Esc 는 편집 바인딩과 겹쳐도 편집 대상이 아니고 수신자의 Esc 처리로 간다
(`Routed::escape`). 별도 창은 팝업 관리자를 가진 창만 같고, 관리자가 없는 종료 확인 창의 Esc 는 편집 판정 보류를 거친다
(`window_input::window_edit_target`, 장면은 `judged_event.rs`의
`a_bare_escape_in_the_quit_window_waits_for_the_pass_of_an_unhandled_press`·`a_bare_escape_in_a_managed_window_reaches_its_receiver_without_an_edit_hold`). 보류했다 재생하는 원래 키는 보류 때
판정한 편집으로 경로를 정한다(`EditBindings::with_judged`). 재생 사이에 설정이 바뀌어도 그 판정을 쓴다.

뗌은 짝 누름의 수신자에게 간다(`state::held_keys`). 창이 egui 에 실은 누름은 뗌이 올 때까지 기록하고, 그 뗌은 지금
게이트와 관계없이 egui 입력 순서대로 싣는다(egui 의 눌림 기록이 풀려 다음 누름은 반복이 아니다). plugin wire 수집은 그
뗌·반복을 그 키의 첫 누름을 받은 plugin 팝업 인스턴스에만 보낸다(키 주인이 아니어도, 범위가 숨어도,
`plugin_bridge::PluginKeyBindings`, 장면은 `popup_render.rs`의 `a_repeat_after_a_focus_move_stays_with_the_popup_that_took_the_press`·
`a_release_while_the_scope_is_hidden_reaches_the_popup_that_took_the_press`). 지금 키 주인은 남의
누름의 뗌을 받지 않는다.
egui 에 싣지 않은 누름(터미널·egui-mesh 는 누름만 받는다)의 뗌은 egui 로 보내지 않는다. 그래서 단축키가 포커스를 옮긴
뒤의 뗌이 원래 수신자의 눌림을 푼다. OS 포커스를 잃을 때(`WindowEvent::Focused(false)`, X11·Windows 의 합성 짝뗌은 App 이
거른다)와 모달이 열릴 때(`App::open_modal`, 모달 중 뗌은 단계 0·1 에서 막힌다)는 뗌 사건을 기다리지 않고 기록한 눌림을
그 자리에서 모두 푸는 뗌을 egui 입력 끝에 싣는다. 그 뗌도 같은 수집 규칙으로 누름을 받은 팝업에 한 번 간다. 다음 첫 누름은
새 누름이다. 장면은 `popup_render.rs`의 `a_key_release_goes_to_the_popup_that_took_its_press_in_order`·
`a_new_press_after_a_release_on_another_popup_is_not_a_repeat`·`a_focus_loss_release_reaches_the_popup_that_took_the_press_once`
가 정본이다. Escape 뗌은 Esc 몫 기록(`note_unfed_escape_release`)이 맡는다. 경로 키가 아닌 사건은 키 경로 이전의
게이트(`window_feeds_egui`·`window_holds_terminal_keys`·`window_keys_to_overlay`)를 그대로 지난다. 수식키 없는 Esc 도
경로 키다. 그 판정은 `RouteKey::bare_escape` 하나이고(논리 키가 없으면 물리 키) 편집 바인딩보다
먼저 본다. 수신자는 `key_route::route_escape`가 정하고, 그 결과는 단계 11 `MainViewState::apply_escape_key`가 적용한다.
App plugin 게이트와 WebView 전달 게이트도 같은 경로 결과를 읽는다.

설정 열기 요청 래치 중(출발 노드 `FocusNode::SettingsRequest`)에는 분류 전에 래치 노드가 모든 누름을 끝낸다
(`key_nodes::settle_key`, 수신자 `KeyReceiver::SettingsRequest`). 뗌은 지금 경로다. App plugin 게이트는 닫히고,
단계 6 편집 판정은 그 키를 판정하지 않으며(`key_nodes::settings_latch_receives`), egui 에도 싣지 않는다. 단계 11 은 맨 앞
`MainViewState::end_key_at_settings_latch`에서 그 누름을 끝내 무대·더블탭·단축키·vi·끝 목적지로 보내지 않고, bare Esc 면
적용 함수가 래치를 취소한다. 더블탭 감지기는 래치가 끝낸 누름을 세지 않고 비운다(`view::key_event::key_ends_at_latch`). 넘김과 그리기는
[popup.md의 Esc 소유권](../design/systems/popup.md#plugin-popup--host-popup-부모-자식)을 따른다.

### 키 경로와 수신자

출발 노드는 `key_path::key_start_node`가 정한다(창의 포커스 노드가 기본이고, 우선순위는 그 함수가 정본이다).
경로의 노드(`key_nodes::window_key_path`)와 level(`key_path::focus_path_levels`)은 같은 범위 목록
(`key_path::start_scope_levels`)으로 만든다. 팝업이 붙은 범위와 덮음·펼침은 `key_path::popup_place`가, 팝업이 포커스일
때 남는 level은 `key_path::popup_scope_levels`가 정한다.

수신자는 `key_route::route_key`가 정한다. 출발 노드가 쓰는 키는 그 노드가, 쓰지 않는 키는 경로의 단축키 단계
(`KeyReceiver::Shortcut`)가 받고, 그 끝은 그 함수가 정한다. 노드마다 쓰는 키는 `key_route::start_takes`에, 입력칸 팝업의
명령 키 규칙은 `key_route::text_or_up`에 있다. egui 수신자가 팝업이면 그 몫을 그 팝업에 묶고
(`MainViewState::window_feeds_key`), 끝이 surface 인 경로 키는 그 surface 의 입력 갈래로 보낸다
(`MainViewState::surface_input_destination`, `MainView::handle_keyboard_input`). PTY 전송은 그중 터미널 갈래
(`InputDestination::Terminal`)다. 장면별 기대는 `key_route_tests.rs`와
`key_nodes_tests.rs`가 정본이다.

bare Esc 는 `key_route::route_escape`가 노드마다 내용 → 그 level 단축키 → 그 범위 노드에 붙은 덮지 않는 팝업 순서로
본다. 붙은 팝업은 `key_nodes::window_key_path`가 명령 대상의 같은 level 범위에 보이는 덮지 않는 host·plugin 인스턴스를 한 z
순서로 위에 있는 것 먼저 붙인다(`MainViewState::attached_popup_nodes`). 탐색기 Esc 단축키는 탐색기가 그 Esc 를 쓸 때만 후보다
(`key_nodes::matching_levels`, 판정 함수는 실행부 거절 조건과 같은 `shortcuts::explorer_cancels_address_check`·
`explorer_takes_clear_selection`). 쓰지 않으면 붙은 팝업이나 위 level 단축키로 간다(`explorer_escape_tests.rs`).

### 단축키 level

단축키 필드마다 level이 있다(`key_level::KEYBINDING_LEVELS`). 키 경로에 없는 level의 후보는 매칭 전에 비운다
(`key_path::focus_path_levels`, `key_path::path_keybindings`). 창 단축키, 더블탭, plugin 명령이 같은 값으로
거른다. 그래서 덮는 팝업이 포커스면 덮인 범위의 단축키가 돌지 않는다.

### plugin 명령과 WebView 전달 키

plugin 명령 판정은 지금처럼 App 입구에서 view보다 먼저다. 게이트(`PluginKeyGate`)만 키 경로를 쓴다.

winit 키는 포커스 노드에서, native WebView가 넘긴 키는 그 키를 받은 surface에서 시작한 경로로 판정한다. 넘긴 편집 키의
WebView 편집 우선순위도 받은 surface 로 정한다(`shortcuts::webview_edit_for_surface_key`). 넘긴 키는 창 전체 차단을 먼저
거치고, 받은 surface 가 창의 키 쥘 곳(`key_focus::webview_key_holder_of`)이 아니면 키 종류와 관계없이 처리하지 않는다. 조건의
정본은 `key_nodes::settle_key`, `key_nodes::received_key_blocked`, `app::webview_keys`의
`forwarded_key_gate_open`이고, 장면별 기대는 `app/plugin_glue/shortcut_state_tests.rs`와
`app/webview_keys_state_tests.rs`가 정본이다.

## 관련

- [popup 시스템](../design/systems/popup.md) — 팝업 z-order·스코프·포커스
- [전체화면 무대](../design/systems/fullscreen-stage.md) — 별개 프레임으로 그려지는 창 독점 표면
- [banner 시스템](../design/systems/banner.md) — 배너 마우스 소비·스코프·발화 정책
- [dev-guide/popup-implementation](../dev-guide/popup-implementation.md) — 팝업 추가 절차
- [multi-window](multi-window.md) — 윈도우 단위 구조
