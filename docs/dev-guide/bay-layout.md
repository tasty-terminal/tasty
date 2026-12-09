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

메인 창의 배치는 `src/adapters/ui/bay.rs`가 만든다.

- `main_layout`이 사이드바의 보임 여부와 `[bars]` 설정에서 Bay 하나짜리 배치를 만든다. 변은 `[bars] sidebar`
  (좌 또는 우)이고 두께는 그 변의 폭 단계(UI 배율과 무관한 px)다. 배치를 읽는 쪽은 `sidebar_side`로 변을 얻는다.
- 배치는 프레임마다 `prepare_redraw`가 PTY 격자를 맞추기 전에 확정한다(`MainViewState::settle_bay_layout`).
  배치가 바뀌었으면 OS 배율 변경과 같은 갈래로 새 터미널의 기본 격자를 한 번 갱신한다(전체화면 무대 중에는
  무대 종료 뒤로 미룬다, `take_default_grid_resync`). 그 프레임의 PTY 격자, 입력 준비, 사이드바·다시 여는 탭,
  렌더가 같은 배치를 읽는다. halt 화면은 `prepare_redraw` 없이 렌더하므로 렌더 직전에 배치만 정한다.
- `work_area`가 타이틀바 아래 사각형을 `bounds`로 넘겨 가운데 사각형을 받고 상태바 높이를 뺀다.
  터미널 격자, 마우스 판정, 그리기가 모두 이 사각형을 쓴다.
- `reopen_area`는 `work_area`를 상태바 높이 0으로 불러, 상태바 줄까지 포함한 작업 영역을 egui
  좌표로 낸다. 숨긴 사이드바를 다시 여는 탭이 이 영역에서 사이드바가 있던 변에 선다.
- `boot_area`가 첫 터미널 격자를 계산할 영역을 낸다. 타이틀바와 상태바를 빼지 않는다.
- 메인 창의 최소 크기는 `MIN_WINDOW_SIZE`(640×480 논리 px)이고 첫 창과 새 창이 같은 상수를 쓴다. 좌·우에 wide
  사이드바를 함께 두어도 가운데가 남는 크기다.
- 사이드바는 egui 패널이 아니라 같은 `solve` 결과의 사이드바 사각형(`bay_rect`)에 그린다. 배경 층에 `Ui::new`로
  루트 UI(id `workspace_sidebar`)를 만들고, 그 아래에 공용 뷰 `tasty_sidebar::show_bay`가 사각형을 `round_ui`로 맞춘
  Bay UI를 열어 그 사각형으로 자른다. 이 id 계층은 egui `SidePanel`과 같아서 안쪽 스크롤 상태와 위젯 id가 패널로
  그리던 때와 같고, 루트가 `Area`가 아니라 크기 재는 패스와 영역 응답이 없다. 구분선은 공용 뷰
  `tasty_sidebar::paint_bay_separator`가 그 사각형의 작업 영역 쪽 변 전체에 `Middle` 층으로 긋는다. 갤러리 표본도
  같은 공용 뷰를 쓴다.
- 펼친 사이드바의 안쪽은 위젯 목록이다. `crates/tasty-sidebar/src/widgets.rs`의 등록부가 위젯의
  id, 놓을 수 있는 변, 길이를 갖고 `draw_stack`이 `solve_stack`의 결과대로 위젯을 그린다
  ([사이드바](../features/sidebar/index.md#영역-구성)).

## 다른 창의 골격

설정 창(전체 폭 헤더, 좌측 메뉴, 메뉴 오른쪽의 푸터), 플러그인 창(전체 폭 헤더, 좌측 목록),
종료 확인 창(하단 버튼 줄)의 골격을 같은 `BayLayout`으로 적을 수 있다.
`crates/tasty-bay-layout/src/tests.rs`에 있는 `the_*_window_skeleton_can_be_written_as_a_layout` 시험이 세 골격을
배치로 적고 사각형의 위치를 확인한다. 이 창들은 지금 egui 패널로 골격을 직접 조립한다.
