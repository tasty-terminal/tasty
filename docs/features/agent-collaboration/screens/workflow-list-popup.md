# workflow 목록 popup

- **부모 기획**: [../index.md](../index.md)
- **시각 소스**: tasty-page `vendor/ui_kits/terminal/overlays/workflow_surfaces.jsx` 의 `WorkflowWindow` · `WorkflowList` · `WorkflowRowSummary`
- **popup id**: `workflow_list` · **스코프**: `PopupScope::Workspace`

workflow를 확인하고 task의 질문에 답하는 팝업이다. 탭 하나를 통째로 점유하는
[workflow 그래프 surface](../../../surfaces/workflow-graph/index.md) 와 같은 데이터를 보지만, 목록에서 시작해
하나를 고르면 같은 영역이 그 그래프로 교체된다(`DrillDown`). back bar 로 목록에 돌아온다.

`PopupScope::Workspace`에 속하므로 다른 workspace로 전환하면 숨겨지고, 돌아오면
보던 상태 그대로 다시 나타난다. 범위는 workspace ID라 에이전트가 workspace 순서를 바꾸거나 앞쪽 workspace를 닫아도 연 workspace를 따라간다.

## 트리거

- 도구 메뉴 → `Workflows`
- 단축키 — `KeybindingSettings.toggle_workflow_list`(기본 `Alt+Y`).
  설정 → 단축키 → General 에서 바꾼다([../../keybindings/index.md](../../keybindings/index.md)).

여는 경로는 둘 다 `UiIntent::OpenPopup` / `TogglePopup` +
`OpenRequest::new(id, PopupScope::Workspace(활성 workspace ID)).centered().focused()` 로 연다. 스코프는 정의가
아니라 **여는 시점**에 정해지므로 등록 범위는 안전한 기본(`Window`)이다.

release에는 에이전트가 이 popup을 강제로 여는 IPC가 없다. 사용자 조작을 재현하는
기능은 [debug IPC](../../../dev-guide/debug-ipc.md)로 제한한다. 에이전트는
`agent.workflow_list` / `agent.workflow_get`으로 같은 데이터를 조회한다.

## UI 요소 인벤토리

| 영역 | 요소 |
|------|------|
| 타이틀바 | gitTree 아이콘 · "Workflows" · 닫기. 드래그 핸들 |
| 검색·필터 줄 | 검색 입력(실행 이름 / 도는 곳의 이름) · 상태 **다중선택** 드롭다운(rollup 8 종) |
| 토글 줄 | "조치 필요" 체크박스. 검색·상태 필터와 함께 적용한다. |
| 안내 줄 | 읽지 못한 원격 호스트와 그 이유, 오래된 실행을 뺀 호스트와 그 수. 있을 때만 토글 줄과 목록 사이에 놓인다 |
| 열린 질문 | 개수가 표시된 접기 버튼과 질문 행. 질문이 없으면 숨긴다 |
| 목록 | 질문과 workflow 행이 함께 스크롤된다. 둘 다 없으면 빈 상태를 표시한다 |
| 푸터 | `보이는 수 of 전체 수 workflows`(caption) · 닫기 버튼 |
| 디테일 | back bar(← + workflow 이름 + actions 슬롯에 줌 클러스터 · 러너 배지) + [그래프 화면 한 벌](../../../surfaces/workflow-graph/screens/graph.md)의 캔버스·시트 |

### 열린 질문

필터와 안내 아래, workflow 행 위에 이 호스트의 열린 질문을 모은다. 먼저 열린 순서이며 시각이 같으면 task 실행 ID순이다. 마스터가 다른 머신에 맡긴 task의 질문도 나온다. 함께 맡긴 자리들이 동시에 물으면 가장 먼저 열린 질문부터 하나씩 나온다. attach로 보는 다른 호스트의 실행과 workflow에 속하지 않은 task는 들어오지 않는다.

질문 첫 줄 아래에는 task 이름, workflow 이름, 기다린 시간을 표시한다. 오른쪽에는 담당 역할과 남은 시간 또는 기한 경과를 표시한다. 세션 자체의 질문에는 질문 대신 세션의 대기 안내와 세션에서 직접 답하라는 문구가 나온다.

글 필터는 질문 전문, 표시 문구, task·workflow·workspace 이름, 담당 역할과 세션 안내를 대소문자 구분 없이 찾는다. 상태 필터와 조치 필요 체크박스는 workflow 행에만 적용한다. 푸터의 수도 workflow만 센다.

### 목록 행

행 하나는 workflow 실행 하나다. `task-create` 로 만든 단독 task 와 하위 workflow 호출이 연 실행도 행이 된다.
마스터가 네트워크에 맡길 task 를 자기가 맡으면 그 task 만 돌리는 이름 없는 실행이 마스터에 따로 생긴다([저장과 정리](../../../design/systems/workflow.md#저장과-정리)).
맡긴 실행이 같은 호스트에 남아 있으면 질문과 입력 대기를 맡긴 실행에만 표시한다. 맡은 실행은 입력 대기 외에 조치가 필요한 경우에만 별도 행으로 보인다.
`ListCtrl` 행 = gitTree 아이콘 + 실행 이름(정의에 이름이 없으면 실행 id) + `대기 시간 · 실행 시간 · 도는 곳 · 마지막 갱신` 설명 +
trailing 클러스터. 도는 곳은 이 호스트면 workflow workspace 의 이름, 원격 Tasty 면 그것을 보여 주는 mirror workspace 의 이름이다.
마지막 갱신은 오늘이면 시각만(`10:36:11`), 다른 날이면 날짜를 붙여(`12-27 10:36:11`), 다른 해면 연도까지(`2025-12-27 10:36:11`) 보는 컴퓨터의 시간대로 적는다.
시간은 실행을 만든 때부터 끝난 때(아직이면 지금)까지를 하위 실행까지 합쳐 센다. 병렬로 겹친 실행 시간은 한 번만 세고, 측정할 수 없는 구간이 있으면 그 시간도 붙인다.

- **조치 필요 수** — 입력 대기, 결과 불명, 진행이 막힌 대기, 폴백으로 복구되지 않은 실패를 모은다. 모두 입력 대기면 입력 대기 수로 표시한다. 조치 필요 필터는 해당 작업이 속한 행을 남긴다. 하위 실행의 작업은 하위 실행 행에 표시한다. 일반 순서 대기와 하위 실행을 기다리는 부모는 제외한다.
- **rollup 상태** — 노드와 같은 글리프·상태 이름을 쓴다. workflow의 대표 상태는 아래의
  8종이다. 작은 글자의 대비를 4.5:1로 유지하도록 라벨 색은 상태 accent 대신
  `-label` 색상에서 읽는다.
- **`완료/전체`** — job 을 세어 `{done}/{total} jobs` 로 적고 뒤에 시작하지 않은 job 이 있으면 그 수, 이어서 실행의 상태(`open`·`closed`)를 붙인다. 진행 막대는 쓰지 않는다.
  완료 수에는 성공뿐 아니라 실패·취소·시작하지 않음으로 끝난 job 도 포함한다.

이름 열은 `workflow-row-name-min-width`(120px)보다 좁아지지 않는다. 이름의 최소 폭과 trailing 클러스터가 한 행에
들어가지 않으면 클러스터의 조각을 다음 순서로 하나씩 뺀다. 행마다 자기 폭과 문구로 따로 정한다.

1. 집계의 꼬리(시작하지 않은 job 수와 실행의 상태)
2. 집계 `완료/전체`
3. rollup 의 단어. 글리프는 남는다.
4. 조치 필요의 단어. `! n` 은 남는다.

조각은 통째로 빠지고 말줄임하지 않는다. 이름은 120px 와 끝까지 남는 조각(rollup 글리프·`! n`·chevron)이 함께 들어가지
않을 때만 더 좁아진다. 클러스터에 마우스를 올리면 폭과 무관하게 전체 문구가 툴팁으로 나온다. 이름과 설명은 이름 열
안에서 말줄임한다. 요약은 공용 위젯 `draw_workflow_row_summary`, 최소 폭은 `ListCtrl::text_min_width` 가 맡는다.

### 상태 필터

체크박스 **다중선택** 드롭다운이다. 한 상태만 고를 수 있으면 "아직 안 끝난 workflow"(대기 +
준비 + 실행중)나 "끝난 workflow"(성공 + 건너뜀)를 한 번에 볼 수 없다 — 사람이 이 목록을 여는
용건이 대개 그 둘이다.

- **아무것도 안 켜면 전체 통과.** 기본값이 이것이라 "모든 상태" 를 따로 고르는 항목이 없다.
  트리거는 켜진 개수에 따라 세 갈래로 읽힌다(0 개 / N 개 / 전부). 위젯이 제공하는 일괄
  토글 행("전부 선택 / 전부 해제")도 이 화면에서는 **끈다** — 켜야 할 어휘가 8 종뿐이라
  아껴 주는 클릭이 거의 없고, 전체를 보는 방법이 이미 "아무것도 안 켜기" 로 있다.
- **하나 이상 켜면 OR 매칭** — 켜진 것 중 하나와만 같아도 보인다.
- popup 을 닫으면 다른 상태와 함께 기본값으로 되돌아간다.
- **키보드만으로 조작된다** — 트리거에서 `↓`/`Enter`/`Space` 로 열고, `↑`/`↓`/`Home`/`End`
  로 행을 옮기고, `Space`/`Enter` 로 토글하고(메뉴는 안 닫힌다), `Esc` 로 닫는다. 위젯 쪽
  규약이라 상세는 `crates/tasty-ui-widgets/src/controls/multi_select.rs`.

필터에는 rollup의 8종을 대기·준비·실행중·성공·부분 실패·실패·취소·건너뜀 순서로 표시한다.
더 진행할 자리가 없고 취소로 끝난 job이 있는 실행은 취소다. 다른 job이 실패했어도 취소로 보이고, 조치 필요 수에는 그 실패가 남는다.
개별 task의 알 수 없음은 workflow의 대표 상태로 나오지 않는다. 취소로 끝난 job이 없고 알 수 없음이 남으면 대기로 집계한다.
판정 순서는 [작업·workflow 조회](../index.md#작업workflow-조회)에 있다. 필터 값과 실제 rollup 값이 일치하는지는 시험으로 확인한다.

부분 실패(`partially_failed`)는 더 진행할 수 없고 복구되지 않은 실패가 있지만 끝까지 성공한
갈래도 있는 workflow 다. workflow 요약 전용 상태라 task 하나의 상태로는 나오지 않는다. 글리프 `◒`,
색 `workflow-status-partially-failed*`(accent-attention), 라벨 `workflow.status.partially_failed`
(en `PARTIALLY FAILED`, ko `일부 실패`, ja `一部失敗`)를 쓴다. workflow 화면의 workflow 선택 목록도 같은
글리프를 붙인다.

### 목록의 범위 — 호스트 전체

창이 workspace 스코프인 것과 **목록의 범위**는 별개다. 실행 기록은 workspace 에 속하지 않으므로 목록은 이 호스트의
실행을 모두 보이고, 이 창에 mirror workspace 가 있으면 그 원격 호스트의 실행도 함께 보인다. 같은 원격 호스트를 여러
mirror 가 보여 주면 실행마다 한 행만 남긴다. workspace 로 좁히는 토글은 없다.

원격 호스트에서는 행을 그리는 데 쓰는 요약만 읽고, 작업 카드와 출력은 행을 열 때 그 실행의 것만 읽는다. 요약도 한
번에 보낼 수 있는 크기(512 KiB)를 넘으면 그 호스트가 끝난 실행을 오래된 것부터 빼고 보내며, 목록은 뺀 수를 안내 줄에
적는다. 이 호스트의 실행은 빼지 않는다. 끝난 실행은 7일 뒤 호스트가 정리하므로 그 뒤에는 목록에서도 사라진다.

### 표시 순서 — 최근 갱신순

목록은 **가장 최근에 움직인 workflow 가 맨 위**다. 정렬 키는 실행의 생성·종료, job 의 시작·종료, 자리의 종료,
task 실행의 시작·종료 시각 가운데 가장 늦은 것의 내림차순이라 "방금 만든 것" 과 "방금 움직인 것" 을
둘 다 위로 올린다. 동률은 실행 id 내림차순이다. 정렬 방향을 바꾸는 UI 는 없다.

`agent.workflow_list` 의 응답 순서(만든 순서)는 이와 다르다. 표시 순서는 화면의 관심사이므로 popup 이 받은
목록을 자기 쪽에서 다시 정렬한다.

## 상호작용

| 조작 | 결과 |
|------|------|
| 열린 질문 머리글 클릭 | 질문 목록을 접거나 펼친다. 접어도 개수는 표시한다 |
| 질문 행 클릭 | 해당 실행의 그래프를 열고 질문한 task를 선택한다. [상세에서 답하기](../../../surfaces/workflow-graph/screens/graph.md#답을-기다리는-task)를 따라 답해도 팝업은 닫히지 않는다 |
| workflow 행 클릭 | 디테일로 전환(0ms). 줌/선택/레이아웃은 새 그래프 기준으로 새로 시작 |
| back bar `←` | 목록 복귀. 디테일이 들고 있던 그래프 상태는 버린다 |
| `Esc`(상태 필터 열림) | 드롭다운만 닫는다. 창도 디테일도 그대로고, 포커스는 트리거에 남아 `↓` 로 바로 다시 열린다 |
| `Esc`(디테일) | 목록으로 한 걸음. 창이 바로 닫히지 않는다 |
| `Esc`(목록) | 창을 닫는다 |
| 단축키 재입력 | popup 이 **포커스를 쥐고 있는 동안에는 닫히지 않는다**(아래) |
| 디테일 안 | pan / zoom / 선택 / 방향 전환. **대상 workflow 전환은 없다** — 목록에서 이미 골랐다 |
| 테두리 드래그(목록·디테일) | 팝업 크기 조절. 테두리 위에서 리사이즈 커서만 바뀌고 그립은 그리지 않는다. 최소 크기는 선언(`defs.rs`의 `workflow_list`)을 따르고 워크스페이스 범위 안에서 접히지 않을 만큼까지 커진다. 조절한 크기는 목록·디테일 왕복과 워크스페이스 전환 뒤에도 이어지고, 닫고 다시 열면 기본 크기다 |

`toggle_workflow_list` 는 토글 바인딩이지만 실사용에서는 **여는 쪽으로만** 동작한다: 이
popup 은 workspace 범위를 덮으므로 포커스를 쥔 동안 덮인 범위의 단축키(workspace level 인
`toggle_workflow_list` 포함)는 돌지 않는다([입력 계층의 키 입력 경로](../../../architecture/input-layer.md#키-입력-경로)).
명령 팔레트도 같다. 포커스를 다른 곳에 준 뒤 다시 누르면 정상적으로 닫힌다. 닫는
경로는 `Esc`(디테일에서는 목록으로 한 걸음) · 타이틀바 X · 푸터 Close 버튼이다.

상태 필터가 열려 있으면 `Esc`는 필터만 닫는다. 창의 `Esc` 처리에서 본문 렌더링까지
건너뛰면 드롭다운이 키를 처리할 수 없으므로 본문은 계속 그린다.

디테일은 surface와 같은 `draw_workflow_graph`를 사용하고, 대상 `workflow_id`와 `direction`은
popup 상태에서 받는다. 뒤로 가기 줄이 좁으면 러너 배지는 확대·축소 도구 아래로 내려간다. 기본 폭 560에서는 노드 상세가 오른쪽 288px를 덮고 본문 폭 480px 미만에서는 캔버스 전체를 덮는다. `Esc`를 누르면 노드 상세가 먼저 닫힌다. 그래프에서 다시 누르면 목록으로 돌아간다.

`WorkflowChrome::Popup`에서는 그래프 헤더와 캔버스의 줌 버튼을 숨기고 back bar에 줌 버튼과
러너 배지를 배치한다. back bar는 본문보다 먼저 그리므로 조작 결과를 같은 프레임에
본문에 전달한다. 대상 workflow는 목록에서 이미 골랐으므로 디테일에는 workflow 선택기가 없다.

## 상태별 시각

| 상태 | 화면 |
|------|------|
| workflow 가 하나도 없음 | gitTree 글리프 + "No workflows yet" + 제출한 workflow 와 단독 task 가 여기 나타난다는 안내 |
| 검색어에 맞는 workflow 가 없음 | search 글리프 + "No workflows match “{검색어}”" + 필터를 지우라는 안내 |
| 검색어 없이 상태 필터·"조치 필요"로 전부 걸러냄 | filter(funnel) 글리프 + "No workflows match the current filters"(`workflow.popup.no_match_filtered`) + 검색 무매치와 같은 안내(`workflow.popup.no_match_hint`). 공백뿐인 검색어도 검색어 없음으로 본다 |
| 목록 폴링 실패 | 마지막으로 성공한 목록을 그대로 둔다. 원격 호스트 조회만 시간을 넘기면 그 호스트의 행은 남기고 나머지 행은 새로 읽은 값으로 바꾼다. 소유 세대가 바뀌었으면 목록을 비우고 이유를 적는다. 시간 초과가 아닌 이유로 읽지 못한 원격 호스트의 행은 지운다(그래프 폴링과 같은 계약) |
| 읽지 못한 원격 호스트가 있음 | 다른 행이 남아 있어도 안내 줄에 `{mirror workspace 이름}: {이유}` 를 호스트마다 적는다. 다음 조회가 성공하면 없앤다 |
| 오래된 실행을 빼고 보낸 원격 호스트가 있음 | 안내 줄에 그 호스트의 이름과 뺀 실행의 수를 적는다 |
| 다른 workspace 활성 | popup 자체가 그려지지 않는다. 복귀 시 상태 그대로 다시 뜬다 |
| 디테일 안의 상태들 | [그래프 surface 문서](../../../surfaces/workflow-graph/screens/graph.md#상태별-시각) 와 동일 |

빈 목록 세 경우는 workflow surface 와 같은 공용 `tasty_ui_widgets::paint_workflow_empty`로 목록 영역(검색 줄·토글 줄과 푸터 사이)의 세로 가운데에 그린다. 갤러리 `workflow-states` 예제가 workflow 없음과 검색 무매치 두 경우를 같은 함수와 같은 문구 키로 보여 준다.

## 갱신과 비용

목록과 그래프 모두 **0.5 초** 주기로 다시 읽는다(runner tick 과 같은 주기). 다음 조회는 타이머 허브의
`Tick::WorkflowListPopup` 으로 예약한다([타이머 허브](../../../dev-guide/timer-hub.md#파라미터화된-키는-수명을-반드시-동기화한다)). 그래프 쪽 폴링 게이트는 surface 와 **같은 함수**(`GraphSource::poll_if_stale` 의 workflow 구현 `WorkflowGraphSource`)를
쓴다 — 주기와 실패 처리가 두 경로에서 갈라질 수 없게 한 지점으로 모았다.
다른 workspace로 전환해 가려졌거나 접힌 팝업은 조회를 예약하지 않고 진행 중인 수신 핸들을 버린다. 다시 보이면 곧바로 새로 읽는다.

목록도 [그래프의 App 조회 서비스](../../../surfaces/workflow-graph/index.md#조회-소유와-취소)를 사용한다.
그리는 함수에서 저장소를 잠그지 않는다. 창의 mirror workspace 목록이
바뀌면 이전 요청과 행을 버리고 다시 읽으며, 닫기·재열기는 이전 수신 핸들을 폐기한다.
일시적 읽기 실패에는 마지막 정상 목록을 유지하고, 소유 세대가 달라진 응답은 버린다.

## 영속

**없다.** popup 은 surface 가 아니라 레이아웃 snapshot/restore 대상이 아니고, 상태 전부가
인스턴스 데이터(`PopupPayload::WorkflowList`)라 닫으면 인스턴스와 함께 사라진다. 그래서 어떻게 닫든
다음 open 은 새 데이터로 **목록 뷰**에서 시작한다([popup-implementation](../../../dev-guide/popup-implementation.md)).

## 시각 소스

`ui_kits/terminal/overlays/workflow_surfaces.jsx` 의 `WorkflowWindow` / `WorkflowList` — 픽셀·토큰·
레이아웃 수치의 단일 출처. 크기 560 × 460 은 `component.workflow-popup-width` / `-height` 토큰이다.

디테일 뷰의 배치는 시안과 같다 — 헤더 없음, back bar actions 슬롯이 줌 클러스터와 러너
배지를 든다. 렌더는 여전히 그래프 화면 한 벌이고, **헤더와 조작 버튼의 위치**만 `WorkflowChrome` 두
갈래로 갈린다(탭 surface = `Surface`, popup 디테일 = `Popup`).

## 갤러리 specimen

`cargo run -p tasty-gallery` → **Layouts** 페이지의 `Workflows · list rows & workspace popup`
섹션. 열린 질문의 펼침·접힘·빈 목록·320px·기본 팝업(`open-questions-section`), 목록 행(`workflow-rows`, 부분 실패 `docs-publish` · 취소한 실행 `migrate-store` · 입력 대기 표시 포함), 다섯 폭의 좁은 행(`row-narrow-the-name-keeps-120`), 560 × 460 popup 목록 뷰와 안내 줄이 있는 목록 뷰(`workflow-window`), 목록·디테일 두 뷰를 나란히 놓은 Detail view(`workflow-window-detail`)를 전시한다.
