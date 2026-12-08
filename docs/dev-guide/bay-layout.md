# Bay 레이아웃 (`tasty-bay-layout`)

창의 네 변에 놓는 자리(Bay)와 가운데 영역이 **어디에 얼마만큼 놓이는지** 계산한다.
사각형만 만들고 아무것도 그리지 않는다.

- crate: [`crates/tasty-bay-layout`](../../crates/tasty-bay-layout)
- 공개 API: `solve(layout, bounds, scale_factor) -> SolvedLayout`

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

## 호출자가 맡는 것

- **Bay가 아닌 띠.** 타이틀바와 상태바는 이 crate가 모른다. 호출자가 그 띠를 뺀 사각형을
  `bounds`로 넘기거나 받은 가운데 사각형에서 뺀다.
- **두께의 출처.** crate는 Theme·설정을 의존하지 않고 호출자가 값을 넣는다.
- **그리기.** 구분선, 배경, 스크롤은 사각형을 받은 쪽이 그린다.

## 메인 창

메인 창의 배치는 `src/adapters/ui/bay.rs`가 만든다.

- `main_layout`이 사이드바의 숨김·접힘과 `ui_scale`에서 좌측 Bay 하나짜리 배치를 만들고,
  프레임을 시작할 때 `AppState::bay_layout`에 넣는다.
- `work_area`가 타이틀바 아래 사각형을 `bounds`로 넘겨 가운데 사각형을 받고 상태바 높이를 뺀다.
  터미널 격자, 마우스 판정, 그리기가 모두 이 사각형을 쓴다.
- `boot_area`가 첫 터미널 격자를 계산할 영역을 낸다. 타이틀바와 상태바를 빼지 않는다.
- 사이드바는 egui `SidePanel`로 그린다. 폭은 같은 배치에서 읽는다. egui가 패널 영역으로
  포인터 입력과 커서를 판정하므로 패널 등록을 유지한다.

## 다른 창의 골격

설정 창(전체 폭 헤더, 좌측 메뉴, 메뉴 오른쪽의 푸터), 플러그인 창(전체 폭 헤더, 좌측 목록),
종료 확인 창(하단 버튼 줄)의 골격을 같은 `BayLayout`으로 적을 수 있다.
`crates/tasty-bay-layout/src/tests.rs`에 있는 `the_*_window_skeleton_can_be_written_as_a_layout` 시험이 세 골격을
배치로 적고 사각형의 위치를 확인한다. 이 창들은 지금 egui 패널로 골격을 직접 조립한다.
