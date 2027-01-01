# 공통 그래프 뷰

노드와 간선을 레이어로 배치해 관찰하는 화면은 `crates/tasty-ui-widgets/src/lists/graph_view/`의 공통 그래프 뷰로 그린다. workflow surface, workflow 목록 popup의 상세 그래프, 자식 터미널 그래프(surface와 popup), 갤러리 workflow 예제가 같은 함수를 호출한다. 데이터의 의미(작업 상태, 관계)와 문구는 호출자가 넣는다.

## 나눈 책임

| 층 | 위치 | 맡는 일 |
|---|---|---|
| 데이터 계약 | `graph_view/model.rs` | `GraphData`·`GraphNodeData`·`GraphEdgeData`. 식별자, 간선 끝(노드 인덱스), 노드 종류, 간선 연결 상태만 읽는다 |
| 뷰 상태 | `graph_view/state.rs` | `GraphView`: 배율, 이동, 선택한 노드 식별자, 자동 맞춤 키, 레이아웃 캐시. 시간과 조회 주기는 모른다 |
| 캔버스 | `graph_view/canvas.rs` | `draw_graph_canvas`: 점 격자, 직교 간선, 화살촉, 카드 자리, 선택 링, 이동·배율·선택 입력, 호버 툴팁 |
| 조작 도구 | `graph_view/chrome.rs` | 줌 클러스터, 미니맵, LOD 칩. 버튼은 `GraphChromeAction`을 돌려주고 적용은 호출자가 한다 |
| 틀과 Drawer | `graph_view/frame.rs` | `GraphFrame`(탭 surface 또는 popup), `graph_with_drawer`(폭 288의 오버레이, 480 미만에서 전체 폭), `drawer_body`와 상세 행 함수, 버린 출력 한 줄(`drawer_output_cut`)과 그 양의 표기(`drop_size`) |
| workflow 카드 | `graph_view/workflow_card.rs` | `WorkflowStatus`, 상태 색, `paint_workflow_card`. 카드 문구는 `WorkflowCardView`로 받는다 |

카드 내용, 간선 잉크, 흐림 판정은 `GraphPainter`가 정한다. 본체 workflow는 `src/adapters/ui/surface/workflow_graph/canvas.rs`의 `WorkflowPainter`, 갤러리는 `catalog/components/workflow/canvas.rs`의 `SamplePainter`를 쓴다.

노드를 묶는 틀이 있는 그래프는 `GraphData::run_shape`와 `frame_keys`를 구현한다. 그러면 뷰가 `tasty_dag_layout::layout_run`으로 배치하고 틀 선, 틀, 카드 순서로 그린다. 틀의 모습(`paint_frame`), 틀 선의 잉크(`frame_edge_ink`), 머리 띠 호버 문구(`frame_hover_text`)는 `GraphPainter`가 정하고, 머리 띠를 누르면 `frame_keys`의 키가 선택된다. workflow 실행의 job 틀은 공용 `paint_job_frame`으로 그려 본체와 갤러리가 같은 함수를 쓴다.

## 네트워크 창에서 선택하는 동작

- `GraphData::own_layout`은 상위 머신과 추가 링크를 구분한 배치를 제공한다. `hash_shape`에는 배치를 바꾸는 정보만 넣는다. 기본 배치는 기존 DAG 또는 실행 틀이다.
- `GraphCanvasProps::navigation`을 주면 카드들이 Tab 한 자리를 공유한다. 호스트가 방향키·Home·End의 목적지를 정하고 Enter·Space가 선택한다. `GraphPainter`는 파선 간격과 실패 링크 위 표식, 미니맵 표시 조건을 정할 수 있다.
- `GraphView::reveal_node`는 요청마다 한 번 두 축을 옮겨 카드 둘레에 `graph_reveal_margin`을 남긴다. 확대율과 선택은 유지한다. `focus_node`는 키 포커스도 옮긴다. 선택이 있고 상세가 일부만 가리면 애니메이션이 끝났을 때의 상세 폭을 뺀다. 선택을 해제했거나 상세가 전체를 가리면 캔버스 전폭을 쓴다.
- 호스트는 `graph_with_drawer`와 `GraphNavigation`에 같은 `cover`를 준다. 값이 없으면 캔버스 폭을 따른다. 네트워크 창은 창 폭으로 가림 여부를 정한다. 전체를 가릴 때 캔버스와 줌 입력을 막고 닫기에 포커스를 둔다. 닫으면 해당 카드로 돌아간다.
- 구성 탭에서 Esc는 그래프 안에 포커스가 있으면 상세를 닫고 카드로 돌아간다. 집계 태그에서는 상세를 닫고 태그에 머문다. 입력 칸과 헤더 탭에서는 선택과 포커스를 유지한다.

## 데이터 소스

본체는 `src/adapters/ui/surface/graph_source.rs`의 `GraphSource`로 조회를 감싼다. 조회 주기, 진행 중 수신 핸들, 마지막 성공 스냅샷, 오류를 소스가 가진다. workflow는 `WorkflowGraphSource`가 구현한다. 화면 상태 `WorkflowGraphView`는 `source: WorkflowGraphSource`와 `canvas: GraphView` 두 필드로 나뉜다.

workflow 소스는 일반 노드를 사용한다. 자식 터미널 그래프는 외부 부모와 끊긴 연결을 별도 노드로 표시한다.

- `machine_scoped_id(machine, local_id)`: 머신을 넘는 그래프에서 같은 지역 식별자가 겹치지 않게 머신을 식별자 앞에 붙인다.
- `GraphNodeKind::{External, Gap}`: surface가 아닌 바깥 항목과 끊긴 구간을 대신하는 노드 종류.
- `EdgeLink::Broken`: 연결이 끊긴 간선.

## 위젯 crate 경계

공통 그래프 뷰는 `tasty-i18n`, 전역 `theme()`, 본체 타입을 쓰지 않는다. 줌 버튼 툴팁과 LOD 칩 문구는 `GraphChromeLabels`로, 카드 문구는 `WorkflowCardView`로 받는다. 레이아웃은 `tasty-dag-layout`을 직접 부른다. 길이는 Theme 토큰의 `LogicalPx`에서 꺼내 egui 좌표로 계산한다.

## 갤러리

갤러리의 `graph-view-one-component-two-graphs`, `graph-drawer-over-the-canvas`, `graph-drawer-narrow-and-popup-minimum` 예제가 공통 뷰의 상태를 보여 준다: 빈 그래프, 작은 그래프, 큰 그래프, 선택과 상세, 좁은 폭의 전체 상세, LOD 세 단계. 다른 workflow 예제도 캔버스·카드·미니맵·줌 클러스터·Drawer 틀은 같은 함수를 쓴다. 본체 바이너리에만 있는 workflow 헤더, 러너 배지, 사이클 배너, 상세 내용, 간선 잉크 규칙은 갤러리가 같은 모양으로 다시 그린다.

자식 그래프 팝업과 탭은 CLI와 같은 트리 필터를 사용하고 `tasty_ui_widgets::child_graph`의 카드와 공통 캔버스를 그린다. `child-graph-popup` 갤러리 표본도 같은 카드를 사용한다.

자식 그래프는 부모에서 자식 방향으로 배치하며, 같은 부모의 자식은 등록 번호 순서대로 보여 준다. 상태가 바뀌어도 카드 위치와 배율을 유지한다. 갤러리의 `child-graph-surface-header`에서 앱과 같은 기준 터미널 선택기를 열고 창·워크스페이스·페인·탭별 터미널을 검색할 수 있다.
