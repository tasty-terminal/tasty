# workflow 그래프 surface 화면

- **부모 기획**: [workflow-graph](../index.md)
- **시각 소스**: tasty-page `vendor/ui_kits/terminal/overlays/workflow_view.jsx` · `vendor/ui_kits/terminal/overlays/workflow_surfaces.jsx` · `vendor/gallery/workflow/index.jsx` · `vendor/gallery/workflow/run-jobs.jsx`
- **kind**: `workflow_graph` (host builtin)

호스트의 workflow 실행을 노드와 엣지로 보여 준다. 실행 중에는 그래프가 자동으로 갱신된다.
사용자는 화면을 이동하거나 확대하고, 실행과 방향을 바꾸고, task를 선택해 질문에 답할 수 있다.
노드를 끌거나 연결하는 편집 기능은 없다.

## 트리거

```bash
tasty new tab --pane <PANE> --type workflow_graph
tasty split --level surface --surface <SID> --type workflow_graph
```

- 변환 팝업(`Alt+'`)에도 다른 kind 와 같이 나온다 — 파일 입력이 없어 즉시 변환된다
  ([surface 변환](../../../features/convert-surface/index.md)).
- 관찰 대상과 방향을 정하는 params 는 [생성·갱신·종료](../index.md#생성갱신종료)에 있다.

## UI 요소 인벤토리

| 영역 | 요소 |
|------|------|
| 헤더 | workflow 선택(목록이 2 개 이상일 때만 드롭다운) · job 진척(`{done} / {total} jobs done · {n} not started · open\|closed`. `font-label` caption 글꼴, `workflow-header-count-fg` 색) · 러너 배지 · 재개 힌트 · 새로고침 |
| 캔버스 | 점 격자 배경(탭 surface는 포커스 바탕 쌍, 팝업은 `workflow-canvas-bg`) · job 틀과 job 선 · 노드 카드 · 직교 엣지 · LOD 칩(좌하단) · 미니맵 + 줌 클러스터(`− % + \| fit dir`, 우하단) |
| 상세 | 선택 노드의 이름 · 닫기 · 상태 + 종류 태그 · (입력 대기면) 담당자와 넘김 사유 · 질문 · 선택지 · 기한 · 답변 폼 또는 결과 · 답 명령과 복사 버튼 · 세션 열기 · (알 수 없음이면) 이유 · 실패정책/시작/소요/대기 시간/실행 시간/미측정 시간(있을 때)/종료코드/작업 실행 ID · 명령/의존(개수)/에러/출력(에러·출력은 복사 버튼. 버린 출력이 있으면 머리글 아래 한 줄, 남긴 출력이 없으면 그 한 줄만 있고 복사 버튼이 없다) |

- **노드**는 실행의 자리 하나다. 자리 상태는 다음 모양을 쓴다. `pending` 은 waiting, `requesting` 과 task 실행이 아직
  시작하지 않은 `requested` 는 ready, 그 밖의 `requested` 는 running 이고 `succeeded`·`failed`·`cancelled`·`skipped`·`unknown` 은 이름이 같은 모양이다.
- **노드 상태**는 색·글리프·텍스트로 함께 표시한다. 축소하면 글리프와 텍스트가
  숨겨지므로 테두리와 배경에도 상태색을 쓴다. `waiting`·`cancelled`·`skipped`는
  중립 테두리를 유지해 실행 중인 노드와 구분한다.
- **건너뛴 이유**: 경로가 선택되지 않아 실행하지 않은 task(`skip.reason: branch_not_selected`)는
  skipped 카드 그대로 라벨만 `NOT SELECTED` 로 읽는다. 정상적인 미선택이라 새 상태색을 쓰지
  않는다. 선행 결과를 쓸 수 없어 건너뛴 task(`upstream_unavailable`)는 `SKIPPED` 라벨이다.
  어느 선행이 실패했는지는 상세의 의존성 행에서 읽는다.
- **호버 툴팁**은 `이름 — 라벨` 한 줄 뒤에 이유 줄을 붙인다. 첫 줄의 라벨은 카드와 같은 경우를
  고르지만 대문자가 아닌 문장형 문구(`workflow.tooltip.*`, 예: `Needs input`, `Postprocess · run 1`)다. 미선택은 "Why: Not selected by the
  upstream result", 선행 실패는 "Why: An upstream task did not succeed", 알 수 없음은 기록된
  이유(`Why: {reason}`)와 "Retry or cancel it to let the graph continue.", 입력 대기는 "Waiting for
  a person in the {provider} session · {대기 시간}" 이다. 이유가 없는 노드는 첫 줄만 보인다.
- **실행 중 세부 단계**(task 실행의 `phase`)는 카드에 이렇게 보인다. `executing` 은 일반 실행 중
  카드다. `awaiting_input`(agent 세션이 사람의 입력을 기다림)은 바·테두리·배경·글리프·라벨을 모두
  needs-input 노랑(`workflow-phase-awaiting*`)으로 바꾸고, 글리프 `!` 와 라벨 `NEEDS INPUT` 을 쓰며,
  소요 시간 자리에 기다린 시간을 보인다. compact 티어에서도 카드 색으로 읽힌다.
  `postprocessing`·`retry_wait` 는 실행 중 색 그대로 라벨만 `POSTPROCESS · RUN n`·`RETRY WAIT · RUN n`
  으로 바꾼다. n 은 후처리 실행 번호다.
- **카드 좌상단 아이콘**은 상태와 별개로 task 종류(`run` 터미널 / `custom` 플러그 / `reduce` 레이어 /
  `wait_barrier` 자물쇠 / `agent` 말풍선)를 나타낸다. Claude·Codex agent task 는 같은 `agent`
  아이콘을 쓰고, provider 는 상세 패널에서 읽는다. 상세의 종류 태그는 `Agent` 다.
  아직 task 실행을 요청하지 않은 자리는 고정한 판의 task 정의에서 종류와 명령을 읽어 보인다. 정의를 읽지 못하면 `run` 아이콘을 쓰고 종류 태그와 명령을 비운다. 하위 workflow 를 부르는 자리는
  `custom` 아이콘과 `call: <job>` 문구를 쓴다.
- **엣지**는 관계 5종을 색과 파선으로 함께 구분한다: `depends_on` 실선, `fallback` 6·3 파선,
  `reduce` 2·3 점선, `binding`(입력 연결, 상세 라벨 "binds input") 8·2·2·2 일점쇄선,
  `transition`(전이) 10·4 긴 파선. 같은 원본에서 `depends_on` 과 `binding` 이 함께 오면
  binding 한 줄만 그린다(binding 이 순서를 이미 뜻한다). 이 축약은 그리기에서만 하고
  `agent.workflow_get` 의 `edges` 는 두 선언을 모두 낸다. `one_of` binding 은 원본마다 한 줄이다.
  전이 엣지는 선택 상태에 따라 굵기와 잉크만 바뀐다: `pending` 1px, `selected` 2px,
  `not_selected`·`unavailable` 은 죽은 경로와 같은 `workflow-edge-dim` 실선 잉크로 둔다(숨기지 않는다). 관계는 파선 무늬가 알리고, 선택 노드의 강조색이 가장 앞선다.
- 파선 배열은 vendor 토큰 `workflow-edge-dash-*`(strokeStyle)를 본체 `WorkflowRelation::dash` 와 갤러리
  `Rel::dash` 두 곳에 옮겨 둔 것이다. 루트 패키지 시험 `edge_dashes_match_the_vendor_tokens` 와
  갤러리 `dash_tokens` 시험(`crates/tasty-gallery/src/catalog/components/viewers/workflow.rs`)이 각각 토큰 JSON 원본과 양방향으로 대조한다(토큰마다 관계 하나,
  실선 관계에는 토큰 없음). 색은 두 곳 모두 같은 Theme 접근자를 쓴다.
  선택 노드에 연결된 엣지는 강조색으로 표시한다.
- **러너 배지**는 `idle` / `active` / `stopped` / `crashed`를 구분한다.
  실행 중인 러너 배지는 실제 실행, 대기, 준비 수를 구분한다. 입력·배리어·하위 실행·후처리 시작·재시도 대기는 대기로 센다.
  `stopped`는 할 일이 남았는데 러너가 없는 상태다. `stopped`·`crashed`는 경고색을 쓰고,
  배지 옆에 재개 명령 `tasty agent task-run --action start`를 표시한다.
  안내는 비례폭 글꼴, 복사할 명령은 고정폭 글꼴을 쓴다. 폭이 640px 미만이면 이 설명을
  숨긴다. 러너를 실행하는 버튼은 없다.
- **노드 상세**에서는 현재 회차의 경과·대기·실행 시간을 구분한다. 실행 구간을 알 수 없으면 미측정 시간을 함께 표시한다.
- **노드 상세**에서는 상태 옆에 종류 태그를 표시한다. provider가 직접 물은 노드는 그 아래 노란 알림에
  "The {provider} session is waiting for a person · {대기 시간}. The graph continues after you answer
  it." 과 세션에서 직접 답하라는 안내, **세션 열기**(Open session) 버튼을 둔다. 알 수 없음 노드는 `Why unknown` 아래 기록된 이유와
  다시 실행하거나 취소해야 그래프가 이어진다는 안내를 둔다. 구역 캡션(명령 · 의존(Depends on · 개수) · Why unknown ·
  에러 · 출력)은 번역 문구의 대소문자를 그대로 쓰고 caption 크기(11)로 그린다. 실패정책·시작·소요·대기 시간·실행 시간·미측정 시간·종료코드·작업 실행 ID
  행과 명령·에러·출력 본문도 caption 크기다. 작업 실행 ID 값은 mono 이며 선택해 복사할 수 있다. 의존성 줄의 관계 라벨은 micro 크기다. 상세는 캔버스 오른쪽에서 288px 폭으로 겹쳐 열린다. 캔버스 폭이 480px 미만이면 전체를 덮는다. 제목과 닫기 버튼은 본문을 스크롤해도 남는다.
- **버린 출력**: 버린 출력이 있으면 출력 머리글과 로그 사이에 정보 아이콘과 한 줄로 버린 양을 보인다.
  로그의 스크롤 밖에 있어 로그를 내려도 남는다. 일부를 버렸으면 "Some output ({양} total) was dropped.",
  통째로 버렸으면 "All output ({양}) was dropped." 이고, 뒤의 경우에는 로그와 복사 버튼 없이 머리글과 그 한 줄만 있다.
  양은 표준 출력과 표준 오류에서 버린 바이트의 합이며 1024 단위로 B·KiB·MiB·GiB 를 쓴다. 정확한 바이트 수는
  `tasty agent task-get` 이 보인다. 다른 머신의 workflow 를 받아 올 때는 답이 한 프레임에 들도록 남은 출력을 큰 것부터
  통째로 더 비울 수 있고, 그 양이 버린 양에 더해진다. 그때 상세는 그 머신의 `tasty agent task-get` 보다 큰 양을
  보이거나, `task-get` 에는 끝부분이 남아 있어도 "All output ({양}) was dropped." 를 보일 수 있다.

## 상호작용

| 조작 | 결과 |
|------|------|
| 빈 캔버스 좌드래그 / 어디서든 중드래그 | pan. 노드 위 좌드래그는 pan 이 아니다(노드를 옮기는 화면으로 오독되지 않게) |
| 휠 | 세로 pan · `Shift`+휠 가로 pan · `Ctrl`(macOS `Cmd`)+휠 줌(포인터 아래 지점 고정) |
| 노드 클릭 | 선택 → 상세 표시. 빈 곳 클릭 또는 `Esc` 로 해제 |
| 상세의 의존성 행 클릭 | 그 노드로 선택 점프 |
| 선택지 클릭 또는 방향키 | 선택 하나를 고른다. 마지막과 첫 선택지 사이에서도 이동한다 |
| 보내기 또는 입력란에서 Enter | 작성한 답을 한 번 보낸다. 팝업은 열린 채로 결과를 표시한다 |
| 상세의 세션 열기 | 입력을 기다리는 agent 세션의 surface 가 보이도록 그 workspace·pane·탭·surface 를 선택한다. 사용자 조작으로만 일어나며 IPC·CLI 경로는 없다. workflow 목록 popup 에서 누르면 popup 을 닫는다 |
| 줌 클러스터 `fit` | 그래프 전체가 들어오게 맞춤(100% 를 넘겨 확대하지는 않는다) |
| 줌 클러스터 방향 버튼 | 좌→우 ↔ 위→아래 전환. 선택은 유지된다. 전환 버튼은 양방향 화살표다 |
| 헤더 새로고침 | 폴링 주기를 기다리지 않고 즉시 다시 읽는다 |
| 상세 닫기(`×`) | 선택 해제 — 상세가 접힌다 |

방향·fit·줌에는 키 단축키가 없고 캔버스 우하단 줌 클러스터가 담당한다. tasty 의 단축키는
전부 `KeybindingSettings` 를 거쳐야 하므로([key-mapping](../../../design/policies/key-mapping.md)),
캔버스가 자체 조합을 박으면 이미 배정된 전역 액션과 조용히 겹친다.

그래프 탭(`workflow_graph`·`child_graph` surface)에서 의견이나 글 답 입력란에 포커스가 있으면
[입력란이 쓰는 키](../../../design/policies/key-mapping.md#host-egui-입력칸)를 앱 단축키보다 먼저 받는다.
기본 프리셋의 `Ctrl+W`도 입력란에서 편집할 때는 탭을 닫지 않는다.

포커스된 workflow의 상세가 열려 있으면 포인터 위치와 무관하게 `Esc`로 닫는다. 팝업 안에서는 상태 필터, 노드 상세, workflow 목록 순으로 돌아간다. 상세 위의 드래그와 휠은 그래프에 전달되지 않는다.

상세를 열어도 맞춤 배율은 유지된다. 선택한 카드가 상세 뒤에 가려질 때만 카드를 보이는 영역으로 옮기고 미니맵과 줌 버튼은 상세 왼쪽에 배치한다.

줌 클러스터가 헤더가 아니라 캔버스 위에 있는 것은 **조작 대상 옆에 붙어야 손이 왕복하지
않기** 때문이다. 헤더 띠는 정체성(workflow 이름, 진행 상황, 러너 상태)만 싣는다.

### 좁은 폭

| 폭 | 접힘 |
|----|------|
| < 640px | 헤더가 **2 줄**(정체성 / 조작)로 접히고(재개 캡션 생략, 배지 알약만) |
| 캔버스 < 480px | 상세가 캔버스 전체를 덮는다 |
| 상세에 가리지 않은 폭 < 560px | 미니맵을 숨긴다 — 캔버스를 가리는 손해가 더 크다 |
| 상세에 가리지 않은 폭 < 400px | 줌 퍼센트 숫자를 숨긴다 — ± 버튼만 있어도 조작은 된다. 기준은 surface 폭이 아니라 **캔버스 폭**이다(상세가 열려 캔버스만 좁아진 경우도 같이 접힌다) |

접는 순서는 밀도가 아니라 **우선순위**다. 러너 배지(그래프가 진행 중인가)는 마지막까지 남는다.

팝업의 뒤로 가기 줄에서는 이름 열의 최소 폭을 남긴다. 나머지 폭에 확대·축소 도구와 러너 배지를 함께 놓을 수 없으면 배지를 도구 아래로 옮기고 줄 높이를 늘린다.

### LOD

줌 배율에 따라 카드 **내용만** 바뀐다. 박스 크기는 3 단계 전부에서 같다 — 줌아웃에서 카드를
실제로 줄이면 레이아웃 좌표까지 다시 계산해야 하고, 그러면 줌 조작 중 그래프가 흔들린다.

| 배율 | 표시 |
|------|------|
| ≥ 70% | 종류 아이콘 + 이름 + 글리프 + 상태 라벨 + 소요시간 |
| ≥ 40% | 종류 아이콘 + 이름 |
| < 40% | 상태 채움만(상태색을 카드 배경에 진하게 섞고 테두리도 상태색) |

축약 중일 때는 좌하단 칩이 "왜 축약되어 보이는가" 를 알린다.

### 실행의 job

task 를 job 단위로 묶어 그린다. 원격 Tasty 의 실행도 같다.

- **틀**: job 마다 1px 테두리(job 상태색. `pending`·`cancelled`·`not_started` 는 중립)와 높이 24 의 머리 띠(이름 · 상태 기호 · 대문자 라벨)를 두고, 테두리와 task 카드 사이를 12 띄운다. job 은 자기 색 없이 task 상태 모양을 빌린다: `pending` 은 waiting, `active` 는 running, `not_started` 는 skipped 모양이다. 치수는 토큰 `workflow-job-*`·`workflow-edge-lane-*`·`workflow-edge-port-gap`·`workflow-edge-frame-gap` 에서 읽는다.
- **미뤄진 결과**: task 가 모두 끝났지만 러너가 job 결과를 정하기 전에 멈춘 job 은 라벨 뒤에 ` · RESULT PENDING` 이 붙고, 상세가 다음 러너 시작 때 정해진다고 알린다.
- **needs 선**: 틀에서 틀로 가는 `depends_on` 모양 실선이다. 뒤 job 이 그 선행 때문에 시작하지 못할 때만 흐리다(선행이 `not_started` 이유에 있거나, 시작 조건이 `all_succeeded` 인데 선행이 성공 아닌 상태로 끝남).
- **job 결과 선**(`from_job`): job 틀에서 그 결과를 읽는 task 로 가는 binding 색 8·2·2·2·2·2 파선이다. 틀 사이 틈에서만 꺾이고, 읽는 task 가 건너뛰었거나 취소됐을 때만 흐리다.
- **job 상세**: 머리 띠를 누르면 상태 + `Job` 태그, 시작 조건(Start condition), task 진척(Tasks), Job id, 시작하지 못한 이유(Why not started — 막은 선행 job 과 그 상태), 아직 활성인 이유(Why still active — 끝나지 않은 task), 선행 job(Depends on)을 보인다. 선행 job 과 task 행은 누르면 그쪽으로 선택이 옮겨 간다.
- **job 의 task**: 아직 열리지 않은 job 의 task 는 waiting 카드 그대로이고 호버·상세가 job 을 기다린다고 알린다. 시작하지 않은 job 의 task(`skip.reason: job_not_started`)는 skipped 카드에 라벨 `JOB NOT STARTED` 다.
- job 이름은 job id 다(실행 정의에 따로 이름이 없다).

### 답을 기다리는 task

세션이 자기 화면에서 물은 질문(provider)은 누가 얼마나 기다렸는지와 **세션에서 직접 답** 안내를 표시한다. 이 머신의 세션은 **세션 열기**로 이동해서 답한다. 다른 머신의 세션에는 그 머신에서 답한다.

`human_input` task와 agent·run task가 선언한 대기에는 담당자 알림, 질문, 선택지, 기한이 나온다. 질문의 줄바꿈은 유지한다. `human_input`에는 실행 명령과 출력 구역이 없다.

- **사용자 몫**이면 이 호스트의 상세에서 답한다. 선택지 하나를 고른 뒤 의견을 덧붙일 수 있다. 선택지가 없으면 한 줄로 답한다. 폼 아래의 답 명령은 복사할 수 있다. 마스터가 다른 머신에 맡긴 자리도 여기서 답한다. 함께 맡긴 자리는 질문과 초안을 각각 보관한다. attach로 보는 원격 실행에는 선택지와 기한, 복사할 명령만 나온다.
- **agent 몫**이면 담당 역할과 기다린 시간을 표시하고 **세션 열기**로 답할 세션을 연다. 폼과 답 명령은 숨긴다. 사용자가 답하는 선언 대기에서는 질문한 agent의 세션을 열 수 있다.
- **사용자에게 넘어오면** 시간 초과(`timeout`), 세션 없음(`no_session`), 직접 넘김(`handed_over`) 중 해당 이유를 알린다. 직접 넘겼으면 agent가 적은 말도 보인다.
- 기한이 지나면 카드에 `DEADLINE PASSED`를 표시하고 폼, 답 명령, 세션 버튼을 숨긴다. 담당 역할이 있으면 그 역할과 기한 경과를 함께 알린다.

처음에는 보내기가 꺼져 있다(`idle`). 선택하거나 공백 이외의 글을 쓰면 보낼 수 있다(`ready`). 의견만으로는 보낼 수 없다. 보내는 중(`sending`)에는 편집과 중복 전송을 막고 200ms가 지나면 진행 표시를 띄운다. 성공하면 누가 어떤 답을 보냈는지 표시한다(`sent`). 선언한 agent는 다음 턴에 답을 읽는다.

다른 사람이 먼저 답했으면(`already_answered`) 응답자와 기록된 답을 표시한다. 대기가 닫혔으면(`wait_closed`) 알려진 이유를 표시한다. 대기 기록이 없으면(`not_waiting`) 제목만 남는다. 이 두 경우와 전송 성공에는 폼과 명령이 없다. 형식 오류(`invalid_answer`)에는 초안을 남기고 선택지나 입력란 아래에 오류를 표시한다. 수정하면 오류가 사라진다. 저장이나 전송에 실패하면 같은 곳에 이유가 나오고 초안을 다시 보낼 수 있다.

결과는 그래프 뷰가 유지되는 동안 남는다. 같은 task 실행에 새 대기가 열리면 이전 초안과 결과를 버린다. 실패·취소된 task의 “Why the wait closed”와 호버 이유에는 취소, 기한 경과, Tasty 재시작이 나온다. 실행 회차 종료(`attempt_ended`)는 답이 거절됐을 때만 표시한다.

### 예산을 기다리는 task

장비 예산이 있고 예산 게이트가 사유를 붙여 미룬 runner task 는 Ready 그대로다. 카드는 ready 모양(기호·색)을 유지하고 라벨만 `BUDGET WAIT` 로 바뀌므로 집계·필터·목록 행은 Ready 로 센다. 예산이 없거나 task 가 자원을 요구하지 않으면 일반 Ready 다.

- 호버는 `이름 — Waiting for room in the budget` 으로 시작하고 이유마다 한 줄을 붙인다. 이유는 일곱 가지다: CPU 부족 · 메모리 부족 · 둘 다 부족 · 더 오래 기다린 요청에 몫이 잡힘(`protected_for`) · 요청이 예산 전체보다 큼(`no_candidate`) · 시스템 여유 메모리 부족(`memory_pressure`) · 잡아 둔 몫을 직접 띄운 세션이 씀(`blocked_by_direct`). 장부가 한 항목에 사유 여럿을 붙이면 붙은 순서대로 모두 보이고, CPU 와 메모리가 함께 모자라면 한 사유로 합친다.
- 상세는 상태 줄 아래 "Reason for waiting" 과 이유마다 한 문장을 둔다. `protected_for` 면 "Reserved for" 아래 그 요청을 적는다: 이 실행의 task 면 이름 아래 id 를 둔 행(누르면 그 task 로 선택이 옮겨 간다), 그 밖의 요청(다른 실행의 task, 외부 예약)이면 장부 항목 id 를 mono 로 줄을 바꿔 끝까지 보인다.
- 이유는 경고나 오류 색으로 그리지 않는다. 예산 대기는 정상적인 줄 서기다.
- 원격 Tasty 의 workflow 도 그 컴퓨터의 예산 대기를 같은 모양으로 보인다.

## 상태별 시각

| 상태 | 화면 |
|------|------|
| 첫 폴링 전 | 캔버스 배경만. 0.5 초짜리 스피너 깜빡임을 만들지 않는다. 보여 줄 데이터가 없는 채로 조회가 실패하면 이유 문구를 함께 적는다 |
| 호스트에 workflow 없음 | "No workflows on this machine"(`workflow.empty.none`) + `workflow-submit` 명령 안내 |
| 지정한 workflow 가 사라짐 | "workflow not found: `<id>`" + 헤더에서 다른 workflow 를 고르라는 안내. **다른 workflow 로 자동 전환하지 않는다** |
| 죽은 경로 | 실패/취소/스킵의 하류 중 아직 terminal 이 아닌 노드는 흐리게, 그 엣지는 불투명도 없이 `workflow-edge-dim` 잉크로. `fallback` 엣지는 상류 실패가 발동 조건이라 전파하지 않는다 |
| 폴링 실패 | 마지막으로 성공한 그래프를 그대로 둔다(일시적 실패로 그래프가 사라졌다 나타나면 더 혼란스럽다). 원격 조회의 시간 초과도 여기에 든다. 소유 세대가 바뀌었거나 시간 초과가 아닌 이유로 원격을 읽지 못하면 그래프를 지우고 이유를 적는다 |

workflow 없음과 사라진 workflow 두 빈 상태는 공용 `tasty_ui_widgets::paint_workflow_empty`로 그린다. 갤러리 `workflow-states` 예제도 같은 함수와 같은 문구 키를 쓴다. 글리프(24, glyph-dim. 두 바탕과 popup이 같은 잉크) · 제목(body, text-secondary) · 안내(caption, text-muted, measure-sm 폭 줄바꿈)를 `spacing_sm` 간격으로 가운데에 쌓고, 안내의 백틱 구간은 code run으로 그린다. 안내는 줄마다 가운데에 맞추므로 다음 줄로 넘어간 명령도 가운데에 온다.

## 갱신과 비용

- **폴링 0.5 초.** runner tick 과 같은 주기다. 캔버스가 보이는 동안에만
  타이머 허브의 `Tick::WorkflowGraph` 를 예약하므로 배경 탭은 프레임을 소모하지 않는다
  ([타이머 허브](../../../dev-guide/timer-hub.md#파라미터화된-키는-수명을-반드시-동기화한다)).
- **사용자 조작은 주기를 기다리지 않는다.** 헤더에서 다른 workflow 를 고르거나 새로고침을
  누르면 폴링 캐시를 무효화해 **다음 프레임에 즉시** 다시 읽는다. 기다리게 두면 고른
  workflow 대신 이전 그래프가 최대 0.5 초 더 남아, 선택이 반영되지 않은 것처럼 보인다.
- **레이아웃 캐시 키는 `(workflow id, 노드 id 나열, 엣지 나열, job 구조, 방향, 치수)`.** 자리 상태는 키에 들어가지
  않는다 — 상태만 바뀌었는데 좌표를 다시 계산하면 0.5 초마다 노드가 미세하게 튄다. 좌표
  계산은 [`dag-layout`](../../../dev-guide/dag-layout.md) 이 한다.
- **auto-fit 은 `(workflow, 방향, 뷰포트 버킷)` 조합마다 한 번.** 폴링은 이 키의 어느 성분도
  건드리지 않으므로 데이터 갱신이 사용자의 시야를 리셋하지 못한다.

## 시각 소스

`ui_kits/terminal/overlays/workflow_view.jsx` · `workflow_surfaces.jsx` · `gallery/workflow/index.jsx` — 픽셀·토큰·
레이아웃 수치의 단일 출처. 토큰은 `component.workflow-*`([theme](../../../design/systems/theme.md)).

디자인 시안은 위→아래를 기본 방향으로 그렸지만 구현 기본값은 **좌→우** 다 —
`tasty agent workflow-get --format dot` 이 `rankdir=LR` 을 내보내 CLI 출력과 방향이 일치하고,
노드 카드가 가로로 긴 형태(168×48)라 LR 이 화면 폭을 아낀다. 방향은 토글로 바꿀 수 있다.

## 갤러리 specimen

`cargo run -p tasty-gallery` → **Layouts** 페이지의 `Workflows · canvas & nodes` /
`Workflows · running phase & unknown reason` / `Workflows · runs and jobs` / `Workflows · input waits` / `Workflows · budget wait` /
`Workflows · chrome, detail & surface` 섹션. 캔버스 · 노드 8 상태 · 종류 5 · LOD 3 티어 ·
엣지 5 관계 · 전이 선택 4 상태와 미선택 노드 · 줌 클러스터 + 미니맵 · 러너 배지 5 상태 · 노드 상세 · 빈 상태 ·
풀탭 서피스(넓은/320px) · 실행의 job 틀과 job 선 · job 상세 · 답 대기 출처별 상세를 전시한다.
`input-wait-answer-form`, `input-wait-answer-result`, `input-wait-owner`, `input-wait-answer-in-session`에서 폼과 결과, 담당자, 세션 안내를 본다. `input-wait-and-jobs-narrow`에는 320px 팝업도 있다.

캔버스 · 카드 · 미니맵 · 줌 클러스터 · 상세 자리 · 답변 폼과 결과는 본체와 같은 공통 그래프 뷰(`crates/tasty-ui-widgets/src/lists/graph_view/`)를
부른다. 갤러리는 main 바이너리를 의존할 수 없어 workflow 헤더 · 러너 배지 · 상세 내용 · 엣지 잉크 규칙은
**별도 구현**이다. 미러가 본체와 어긋난 지점,
시안 대비 의도적 차이(글리프 치환 · 재개 힌트 문구 · 기본 방향)는
[design-gallery-mapping](../../../design/systems/design-gallery-mapping.md#workflows--surface--canvas--node-layouts)
의 3자 매핑 표에 기록한다.
