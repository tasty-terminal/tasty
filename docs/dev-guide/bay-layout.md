# Bay 레이아웃 (`tasty-bay-layout`)

창의 네 변에 놓는 자리(Bay)와 가운데 영역이 **어디에 얼마만큼 놓이는지** 계산한다.
사각형만 만들고 아무것도 그리지 않는다.

- crate: [`crates/tasty-bay-layout`](../../crates/tasty-bay-layout)
- 공개 API: `solve(layout, bounds, scale_factor) -> SolvedLayout`, `solve_stack(available, lengths) -> SolvedStack`

## 공개 API

```rust
pub fn solve(layout: &BayLayout, bounds: PhysicalRect, scale_factor: f32) -> SolvedLayout;

pub struct BayLayout {
    pub left: Option<Bay>,      // 없는 변은 None
    pub right: Option<Bay>,
    pub top: Option<Bay>,
    pub bottom: Option<Bay>,
    pub corners: BayCorners,    // 모서리마다 CornerOwner
}

pub struct Bay {
    pub thickness: LogicalPx,   // 좌·우는 폭, 상·하는 높이
    pub hidden: bool,
}

pub enum CornerOwner { LeftRight, TopBottom }

pub struct SolvedLayout {
    pub left: Option<PhysicalRect>,   // 자리를 차지하지 않으면 None
    pub right: Option<PhysicalRect>,
    pub top: Option<PhysicalRect>,
    pub bottom: Option<PhysicalRect>,
    pub center: PhysicalRect,
}
```

두께는 `LogicalPx`, 사각형은 `PhysicalRect`다([typed-length](../concepts/typed-length.md)).
egui 좌표가 필요하면 호출자가 `PhysicalRect::to_logical`로 내린다.

## 규칙

- **숨긴 Bay와 없는 Bay는 자리를 차지하지 않는다.** 두 경우의 결과는 같다.
- **모서리는 `BayCorners`에 적힌 쪽이 갖는다.** `LeftRight`면 좌·우 Bay가 그 모서리까지
  이어지고, `TopBottom`이면 상·하 Bay가 이어진다. 네 모서리를 따로 정한다.
- **모서리를 가진 Bay가 자리를 차지하지 않으면 맞닿은 Bay가 그 모서리를 갖는다.** Bay를
  숨겨도 배치 데이터는 바뀌지 않으므로 다시 보이면 원래 소유로 돌아간다.
- **두께의 물리 px는 `thickness × scale_factor`다.** 물리 픽셀 경계에 맞추지 않는다.
- **가운데 사각형의 폭과 높이는 1px 아래로 내려가지 않는다.** 창이 Bay 두께의 합보다 작으면
  좌·상 Bay가 먼저 자리를 얻고 우·하 Bay는 남은 길이만 얻는다. 최소 창 크기를 지키지 않는
  환경에서 뒤따르는 격자 계산을 보호하는 계산이고 배치 정책이 아니다. Bay가 얻는 길이는 0 아래로
  내려가지 않으므로 `bounds`가 1px보다 작아도 가운데의 원점은 `bounds`의 원점보다 앞서지 않는다.
- Bay와 가운데 사각형은 `bounds`를 겹침 없이 채운다. 가운데 보호가 걸린 경우는 예외다.

## Bay 안의 위젯 목록

Bay 안에는 위젯을 한 줄로 늘어놓는다. `solve_stack`이 위젯별 자리를 계산한다.

```rust
pub fn solve_stack(available: LogicalPx, lengths: &[StackLength]) -> SolvedStack;

pub enum StackLength { Fixed(LogicalPx), Fill(f32) }   // Fill의 값은 가중치
pub struct StackSpan { pub offset: LogicalPx, pub length: LogicalPx }
pub struct SolvedStack { pub spans: Vec<StackSpan>, pub content: LogicalPx, pub overflows: bool }
```

- 한 축의 길이만 다룬다. 좌·우 Bay는 세로, 상·하 Bay는 가로로 호출자가 쓴다.
- 단위는 `LogicalPx`다. egui 좌표에서 변환 없이 쓴다.
- 고정 길이를 빼고 남은 길이를 채움 위젯이 가중치대로 나눈다. 채움 위젯이 없으면 남은 길이는 빈 자리다.
- 고정 길이의 합이 `available`을 넘으면 채움 위젯은 0을 받고 고정 위젯은 줄지 않는다.
  `overflows`가 참이면 호출자가 Bay를 `content` 길이로 스크롤한다. 넘침은 고정 길이의 합으로만 판정한다.

경계 입력의 정확한 처리는 `crates/tasty-bay-layout/src/stack.rs`의 시험이 정본이다.

## 호출자가 맡는 것

- **Bay가 아닌 띠.** 타이틀바와 상태바는 이 crate가 모른다. 호출자가 그 띠를 뺀 사각형을
  `bounds`로 넘기거나 받은 가운데 사각형에서 뺀다.
- **두께의 출처.** crate는 Theme·설정을 의존하지 않고 호출자가 값을 넣는다.
- **그리기.** 구분선, 배경, 스크롤은 사각형을 받은 쪽이 그린다.

## 메인 창

메인 창의 배치는 `src/adapters/ui/chrome/bay.rs`가 만든다.

- `main_layout_shown`이 바마다의 보임(`BarsShown`: 왼쪽·오른쪽 사이드바·상단바·하단바)과 설정 전체(`Settings`)에서 배치를
  만든다. `main_layout`·`boot_layout`은 상·하 바를 보임으로 두는 단축이다.
  - **사이드바**: `[bars.left] on`·`[bars.right] on`이 켠 변마다 Bay가 서고 두께는 그 변의 폭 단계(UI 배율과
    무관한 px)다. 꺼진 변은 보임과 무관하게 Bay가 없고, 접으면 숨김이다. 보임은 창 상태(`MainViewState::sidebar_visible`,
    좌·우 따로)에서 온다. 배치를 읽는 쪽은 `sidebar_sides`로 사이드바가 선 변들을 얻고, 사이드바 읽기(`sidebar_shown`·
    `sidebar_width`·시험 전용 `sidebar_edge_x`)는 변을 받는다. 좌·우만 보므로 상·하 Bay와 무관하다.
  - **상단바·하단바**: 그 바가 켜졌을 때(`[bars.top] on`·`[bars.bottom] on`)만 Bay가 있고, 꺼진 바는 보임과
    무관하게 배치에 없다. 두께는 `band_thickness`, 곧 디자인 토큰 `band-height`에 UI 배율을 곱해 반올림한 논리 px
    (`band_height()`)다. 배율은 같은 설정 스냅샷의 `appearance.ui_scale_factor()`에서 읽으므로 바 설정과 배율을
    한 인자(`&Settings`)로 받는다. 보임은 창 상태(`MainViewState::top_bar_visible`·`bottom_bar_visible`)에서 온다.
  - **모서리**: `[bars.corners]`의 네 값(`top_left`·`top_right`·`bottom_left`·`bottom_right`)을 `BayCorners`로
    옮긴다. 값이 상·하 변 이름(`"top"`·`"bottom"`)이면 `TopBottom`, 그 밖은 `LeftRight`다. 기본은 네 모서리 모두
    좌·우 변이다. 모서리를 가진 바를 숨기거나 끄면 위 "규칙"대로 맞닿은 바가 그 모서리까지 이어진다.
- 배치는 프레임마다 `prepare_redraw`가 PTY 격자를 맞추기 전에 확정한다(`MainViewState::settle_bay_layout`).
  배치가 바뀌었으면 OS 배율 변경과 같은 갈래로 새 터미널의 기본 격자를 한 번 갱신한다(전체화면 무대 중에는
  무대 종료 뒤로 미룬다, `take_default_grid_resync`). 그 프레임의 PTY 격자, 입력 준비, 사이드바·다시 여는 탭,
  렌더가 같은 배치를 읽는다. halt 화면은 `prepare_redraw` 없이 렌더하므로 렌더 직전에 배치만 정한다.
- `work_area`가 타이틀바 아래 사각형을 `bounds`로 넘겨 가운데 사각형을 받고 상태바 높이를 뺀다.
  터미널 격자, 마우스 판정, 그리기가 모두 이 사각형을 쓴다. 상단바가 보이면 작업 영역은 타이틀바와 밴드 아래에서
  시작하고, 하단바가 보이면 상태바는 하단바 바로 위, 작업 영역 맨 아래 줄에 선다. 탭 줄·상태바·WebView 좌표는
  pane·터미널 사각형을 따라가므로 따로 고칠 곳이 없다.
- `reopen_area`는 `work_area`를 상태바 높이 0으로 불러, 상태바 줄까지 포함한 작업 영역을 egui
  좌표로 낸다. 숨긴 사이드바를 다시 여는 탭이 이 영역에서 사이드바가 있던 변에 선다.
- 첫 터미널은 `initial_terminal_area`에서 격자를 잰다. 부팅과 첫 프레임 모두 `window_work_area`에서 타이틀바·Bay·상태바를 빼고, 터미널은 탭 줄 아래에서 시작한다.
  GPU 경로와 GPU가 아직 없는 경로(`BootFont::grid`)가 이 사각형의 폭과 높이를 함께 쓰므로 두 경로의 첫
  격자가 같은 바 배치를 반영한다.
- 메인 창의 최소 크기는 `MIN_WINDOW_SIZE`(640×480 논리 px)이고 첫 창과 새 창이 같은 상수를 쓴다. 좌·우에 wide
  사이드바를 함께 두고 상·하 바를 가장 큰 UI 배율의 두께로 더해도 가운데가 남는 크기다.
- 바는 egui 패널이 아니라 같은 `solve` 결과의 사각형(`bay_rect`)에 그린다. 사이드바는 배경 층에 `Ui::new`로
  루트 UI(id `workspace_sidebar`)를 만들고, 그 아래에 공용 뷰 `tasty_sidebar::show_bay`가 사각형을 `round_ui`로 맞춘
  Bay UI를 열어 그 사각형으로 자른다. 이 id 계층은 egui `SidePanel`과 같아서 안쪽 스크롤 상태와 위젯 id가 패널로
  그리던 때와 같고, 루트가 `Area`가 아니라 크기 재는 패스와 영역 응답이 없다. 상단바·하단바도 같은 방식으로 바마다
  루트 id를 따로 두고 그린다(`src/adapters/ui/chrome/bars.rs`). 구분선은 공용 뷰 `tasty_sidebar::paint_bay_separator`가 그
  사각형의 작업 영역 쪽 변 전체에 `Middle` 층으로 긋는다. 모서리를 가진 바가 창 끝까지 이어지므로 바끼리 겹쳐
  그리지 않는다. 갤러리 표본도 같은 공용 뷰를 쓴다.
- `Ui::new` 루트는 egui가 남은 자리로 보는 사각형을 줄이지 않는다. 그래서 바를 그리기 앞에 같은 변·같은 두께의 빈
  패널(`sidebar::full::reserve_bay_space`)로 자리만 잡아, egui가 바 위의 포인터를 "egui 위"로 판정하게 한다. 이
  패널은 그리지도 감지하지도 않는다.
- 상·하 바의 안쪽은 위젯을 왼쪽부터 가로로 놓는 한 줄이다(공용 뷰 `crates/tasty-sidebar/src/bar.rs`의
  `draw_bar_view`). 위젯 길이는 설정 길이 × UI 배율이고, 양 끝 여백 `band-pad-x`와 위젯 사이 1px 선
  (`band-separator-inset`만큼 위아래를 들임)은 위젯 길이와 따로 자리를 차지한다. 여백과 선을 포함한 내용 폭이 바보다
  길면 바가 가로로 스크롤하고, 짧으면 위젯이 바 시작에 선다([상단바·하단바](../features/top-bottom-bars/index.md)).
- 펼친 사이드바의 안쪽은 위젯 목록이다. `crates/tasty-sidebar/src/widgets.rs`의 등록부가 위젯의
  id, 놓을 수 있는 변, 길이를 갖고 `draw_stack`이 `solve_stack`의 결과대로 위젯을 그린다
  ([사이드바](../features/sidebar/index.md#영역-구성)). 그리는 목록은 본체가 설정 해석(`BarsSettings::resolve`)에서 그 변의
  위젯·길이·도구 모음 항목을 위젯 한 건씩 넘긴 것(`bars::SidebarWidgets`)이고, 사이드바 crate는 받은 목록만 그린다.

## 다른 창의 골격

설정 창(전체 폭 헤더, 좌측 메뉴, 메뉴 오른쪽의 푸터), 플러그인 창(전체 폭 헤더, 좌측 목록),
종료 확인 창(하단 버튼 줄)의 골격을 같은 `BayLayout`으로 적을 수 있다.
`crates/tasty-bay-layout/src/tests.rs`에 있는 `the_*_window_skeleton_can_be_written_as_a_layout` 시험이 세 골격을
배치로 적고 사각형의 위치를 확인한다. 이 창들은 지금 egui 패널로 골격을 직접 조립한다.
