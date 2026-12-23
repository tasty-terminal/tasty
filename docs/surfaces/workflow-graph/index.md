# workflow 그래프 (`workflow_graph`)

- **Status**: Implemented
- **kind**: `workflow_graph` — host 내장
- **렌더 경로**: host-egui
- **주체**: 로컬 사용자(관찰) · AI Agent(생성)
- **설계**: [다중 에이전트 협업 (Agent collaboration)](../../features/agent-collaboration/index.md)
- **코드**: 등록 `register_workflow_graph`(`src/runtime/surfaces/surface_registry/builtins.rs`), 모델 `WorkflowGraphSurface`(`crates/tasty-model/src/surface/workflow_graph_surface.rs`), 화면 `src/adapters/ui/surface/workflow_graph/` — 캔버스·조작 도구·상세 틀은 [공통 그래프 뷰](../../design/systems/graph-view.md)(`crates/tasty-ui-widgets/src/lists/graph_view/`), workflow 조회는 `GraphSource` 구현 `WorkflowGraphSource`
- **화면**: [screens/graph.md](screens/graph.md)

## 목적·지원 범위

workspace 의 workflow 를 노드/엣지 그래프로 관찰하는 surface 다. 노드를 편집하거나 task 를 실행하지 않는다. workflow 의 도메인·실행·협업 API(`agent.*`)와 workflow 목록 popup 은 [다중 에이전트 협업](../../features/agent-collaboration/index.md)에 있고, 이 문서는 그 데이터를 보여 주는 surface 의 계약만 다룬다.

## 상태 소유자

- 구조 트리의 leaf 는 다른 kind 와 같이 `SurfaceDescriptor` 와 실행 객체 칸을 든 `SurfaceLeaf` 다.
- 관찰 대상(`workflow_id`·`workspace_id`)과 방향은 engine 의 surface 실행 객체 `WorkflowGraphSurface` 가 가진다. 화면에서 다른 workflow 를 고르거나 방향을 바꾸면 View 가 `EngineAction::WorkflowSelection` 을 보내고, App 이 요청에 담긴 `SurfaceBinding` 이 아직 그 surface 를 가리킬 때만 적용한 뒤 레이아웃을 dirty 로 표시한다(`src/app/engine_action.rs`).
- workflow 데이터는 host 의 task store 가 가진다. surface 는 아래 조회 서비스로 읽기만 한다. 노드를 바꾸거나 task 를 실행하는 경로는 없다.
- 줌·팬·선택·마지막 조회 결과는 창의 View 상태 `MainViewState::workflow_graph_views`(surface id 별 `WorkflowGraphView`)에 있고 저장하지 않는다(아래 저장·복원).

### 조회 소유와 취소

View는 `EngineRead::workflow_source()`로 읽기 요청을 등록하고 완료된 스냅샷만 받는다.
App 소유 워커가 task 조회와 workflow 집계를 메모리 저장 실행기(`tasty_memory::writer`)에 요청 하나로 넣고 결과를 기다린다.
동시에 실행하는 워커는 App 전체 4개, engine별 1개이며 대기 큐는 engine별 16개다.
큐가 가득 차면 View의 수신 핸들이 요청을 보존해 다음 폴링에 다시 등록한다.

명시한 `workspace_id`가 다른 창의 engine에 속해도 조회할 수 있다. App은 완료 전달 전에
대상 workspace의 실제 소유 engine과 journal incarnation/runtime epoch를 다시 대조하고,
러너 표시도 그 소유자의 상태를 사용한다. View는 요청을 낸 engine과 표시 대상 workflow를
대조한다. surface activation 변경·숨김·닫힘은 진행 중인 수신 핸들을 버린다.

같은 대상의 일시적인 조회 실패는 마지막 정상 화면을 유지한다. 응답에 대상 workspace가
빠진 경우도 조회 실패로 보아 화면을 유지한다. workspace가 사라졌거나 소유 세대가 바뀐 경우(`ReadError::Retired`)에는
기존 데이터를 지운다. 원격 조회가 시간을 넘긴 경우(`Gap::Timeout`)는 일시적인 실패로 보아 화면을 유지하고, 연결 끊김·거절·미지원·한도 초과처럼 그 밖의 원격 실패는 데이터를 지우고 이유를 적는다. 지정한 mirror를 찾지 못한 경우는 아래 [headless·원격 제약](#headless원격-제약)을 따른다. 저장 실행기의 결과를 기다리는 워커도
수신 핸들 취소나 App 종료를 관측하면 결과를 기다리지 않고 반환한다.
이미 실행 중인 저장소 요청은 강제로 중단하지 않는다.

## 생성·갱신·종료

- `tasty new tab --pane <PANE> --type workflow_graph`, `tasty split --level surface --surface <SID> --type workflow_graph` 로 만든다. [surface 변환](../../features/convert-surface/index.md) popup 에도 다른 kind 와 같이 나온다.
- params: `workflow_id` · `workspace_id` · `direction`(`td` 이면 위→아래, 그 밖의 값과 생략은 좌→우). 모두 선택이다. `workspace_id` 를 생략한 로컬 surface 는 이 호스트의 [workflow workspace](../../dev-guide/agent-runner.md#workflow-workspace)를 본다. 모든 task 가 그 workspace 에서 돌기 때문이다. `workflow_id` 도 생략하면 거기서 진행 중인 workflow 를 고른다(없으면 가장 최근 갱신). mirror workspace 의 surface 는 `workspace_id` 를 생략하면 자기가 속한 workspace 를 본다([포커스 정책](../../design/policies/focus.md)). 생성 인자의 정본은 이 절이다.
- 생성은 모델만 만들고 조회를 시작하지 않는다. 조회는 surface 가 화면에 보일 때 View 가 시작한다.
- 화면 갱신 주기와 캐시는 [화면 문서의 갱신과 비용](screens/graph.md#갱신과-비용)에 있다.
- 숨김·닫힘은 진행 중인 조회 수신 핸들을 버린다(위 조회 소유와 취소). 숨긴 surface 는 다시 보일 때 새로 조회한다. 닫으면 engine 이 모델을 지우고 창은 `release_surface_views` 로 그 surface 의 View 와 조회 예약을 지운다.
- 지정한 workflow 가 사라지면 "workflow not found" 상태를 보이고 다른 workflow 로 자동 전환하지 않는다. workspace 가 사라지거나 소유 세대가 바뀌면 이전 데이터를 지운다(위 조회 소유와 취소, [화면 상태](screens/graph.md#상태별-시각)).

## 저장·복원

`direction` 과 (지정했다면) `workflow_id` / `workspace_id` 만 레이아웃에 저장된다(`register_workflow_graph` 의 `snapshot`). 헤더에서 고른 workflow 도 `workflow_id` 로 저장된다. 복원(`restore`)은 생성과 같은 규칙으로 모델을 만들고, 저장한 workflow 가 그 사이 사라졌으면 복원은 성공하고 "workflow not found" 상태를 보인다. 줌/팬/선택은
저장하지 않는다 — 재시작 후 그래프 모양이 달라져 있을 수 있어 예전 뷰포트를 복원하면 엉뚱한
빈 곳을 보게 된다. 복원 직후에는 auto-fit 이 돈다.

## IPC·CLI

이 kind 전용 IPC 는 없다. 생성·분할·닫기는 공통 명령([작업 영역](../../features/work-area/index.md#인터페이스))을 쓰고, workflow 데이터의 조회와 조작은 `agent.*`([다중 에이전트 협업](../../features/agent-collaboration/index.md))을 쓴다.

## headless·원격 제약

- **headless**: host 내장 kind 라 헤드리스에도 등록된다. 생성·조회(`tasty list surfaces`)·닫기·저장·복원은 모델만으로 동작한다. workflow 조회는 View 가 보일 때만 시작하므로 헤드리스에서는 조회 워커가 이 surface 때문에 돌지 않는다. workflow 데이터는 `agent.*` 로 직접 읽는다.
- **attach mirror**: 서버는 mirror workspace 의 `workflow_graph` surface 를 placeholder descriptor 로 보내면서 생성 인자(`workflow_id`·`workspace_id`·`direction`)를 `graph`에 싣는다. 클라이언트는 서버의 대상 번호를 보관한다. 지정하지 않으면 그래프가 속한 mirror를 조회한다. 지정하면 조회 때마다 같은 연결의 작업 공간 또는 같은 창 엔진에서 같은 프로필과 서버 작업 공간 번호에 일치하는 유일한 mirror를 찾는다. 프로필이 없는 연결은 자기 작업 공간만 조회할 수 있다. 대상을 찾지 못하면 연결 끊김으로 표시하고 기존 결과를 지운다. mirror workspace 의 workflow 는 graph-hop 의 원격 workflow 조회로 읽는다(`src/runtime/workflow_query.rs`). 서버가 `ipc.stream.graph-hop.workflow` 를 싣지 않으면 workflow 조회는 `unsupported` 로 보인다([attach 동작 — 자식 그래프와 workflow 조회](../../dev-guide/attach-behavior.md#자식-그래프와-workflow-조회)).

## 화면

- [screens/graph.md](screens/graph.md) — 그래프 캔버스, 상호작용, 상태별 시각, 갱신 주기

탭 surface의 캔버스는 포커스 바탕 쌍으로 칠하고 값은 [포커스 표현](../../design/policies/focus.md#surface-포커스-표현)의 판정을 따른다. 헤더·상세·노드 색은 포커스로 바뀌지 않는다. 워크스페이스 팝업의 그래프는 surface가 아니므로 캔버스가 `workflow-canvas-bg` 그대로다.

## 검증 기준

- Given 진행 중인 workflow 가 있는 호스트 When 어느 로컬 workspace 에든 `tasty new tab --pane <PANE> --type workflow_graph` 로 params 없이 만든다 Then 호스트의 workflow workspace 에서 진행 중인 workflow 를 관찰한다.
- Given `direction` 을 바꾼 workflow surface When 앱을 다시 시작한다 Then 방향과 지정한 대상은 복원되고 줌·팬·선택은 복원되지 않는다.
- Given 특정 `workflow_id` 를 관찰하는 surface When 그 workflow 가 지워진다 Then "workflow not found" 상태가 되고 다른 workflow 로 자동 전환하지 않는다.
- Given 그래프를 보여 주는 surface When 조회가 일시적으로 실패한다 Then 마지막으로 성공한 그래프가 그대로 남는다(`src/adapters/ui/surface/workflow_graph/view.rs` 의 `changing_workflow_target_discards_the_old_read_and_same_target_failure_keeps_its_snapshot`).
- Given 원격 workflow 를 보여 주는 surface When 원격 조회가 시간을 넘긴다 Then 마지막 그래프가 남는다. 연결이 끊기거나 거절되면 지운다(`a_timed_out_remote_read_keeps_the_graph_and_other_remote_failures_clear_it`).
- Given 조회가 진행 중인 surface When 다른 탭으로 가려지거나 닫힌다 Then 진행 중인 수신 핸들을 버리고, 가려진 surface 는 다시 보일 때 새로 조회한다(`retired_workspace_and_replaced_activation_clear_display_and_cancel_pending_reads`).
- Given 노드를 선택한 포커스된 그래프 When `Esc` 를 누른다 Then 포인터 위치와 무관하게 선택이 해제된다. 이 키는 `KeybindingSettings` 를 거치지 않는다([화면 문서](screens/graph.md#상호작용)).
- Given 서버의 mirror workspace 에 `workflow_id` 를 지정한 `workflow_graph` 가 있다 When client 가 그 workspace 를 attach 한다 Then client 에도 같은 `workflow_id` 와 방향의 workflow 그래프 surface 가 생기고, 그 mirror workspace 의 workflow 를 graph-hop 원격 조회로 읽는다(`src/app/attach/attach_client/survivors/tests.rs` 의 `a_workflow_graph_placeholder_restores_its_target_and_the_old_names_do_not`).
