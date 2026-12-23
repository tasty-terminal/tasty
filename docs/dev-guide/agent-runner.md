# Agent task runner

## 원칙과 현재 동작

[플러그인 경계](../principles/plugins.md)에 따라 특정 제품에 대한 실행 규칙은 해당 플러그인이 소유한다. 공용 child_env가 지우는 제품 세션 변수는 설치·활성 플러그인의 매니페스트 선언에서 온다. 일반 task·후처리·재시도 계약 자체를 특정 제품 기능으로 보지는 않는다.

workspace마다 스레드 하나가 준비된 task를 실행하고 완료 여부를 확인해 workflow를 진행한다.
상태 전이·영속 저장·custom reducer의 기본 셸 runner(`run_custom_shell`)는
[`tasty-agent`](../../crates/tasty-agent/)가 맡고 실제 task 실행은 host가 맡는다.
IPC/CLI 명세는 [API의 agent namespace](../reference/api.md)를 따른다.

Codex 부모가 `tasty codex spawn`으로 만든 Codex 자식의 턴 결과는
[Codex 부모에게 결과 반환](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/codex/index.md#codex-부모에게-결과-반환)으로 자동으로 돌아간다.
runner의 성공 판정과 부모 대기열 수락은 서로 다른 증거다.

## 구성

| 파일 | 역할 |
|------|------|
| `crates/tasty-agent/src/runner.rs` | `TaskExecutor` trait + `RunnerLoop::tick`(순수 로직) |
| `crates/tasty-agent/src/platform/` | cross-platform pid liveness probe(`process_alive`) |
| `crates/tasty-task-runtime/src/runner_host.rs` | `HostExecutor` — `TaskExecutor` host 구현 + `RunnerContext`(memory + agent_seq + host_ipc injector). 풀 요소 배정은 `runner_host/elements.rs`, 종결 뒤 반환은 `runner_host/acquire.rs`, command 종류별 dispatch 는 `runner_host/dispatch.rs`, handle 완료 확인은 `runner_host/poll.rs` |
| `crates/tasty-task-runtime/src/runner_thread.rs` | `RunnerRegistry` — 호스트 러너의 켜기·끄기·상태, task 를 지정받은 workspace 마다 두는 러너 스레드, 재시작 후 정리 |
| `crates/tasty-task-runtime/src/service.rs` | `TaskService` — `AppServices.tasks` 로 조립되는 작업 실행 서비스. `RunnerRegistry`·`HookTaskWaits` 를 소유하고 `RunnerContext` 를 만든다. engine별 자원(task ID 순번·완료 대기 허브·사건 큐)은 `EngineSession.task_scope` 의 `TaskScope` 로 받는다. `TaskAwaiter` 는 대기자 등록 → 저장소 조회 → 대기 순서의 완료 대기 계약이다 |
| `crates/tasty-task-runtime/src/task.rs` | `TaskService` 의 작업 API(생성·조회·취소·재시도·상태/결과 기록·reducer 입력 수집·삭제·정리, workflow 목록·조회, 훅 완료 반영 `resolve_hook_task_wait`). 서비스를 받지 않는 workflow 화면용 목록 함수 `task_list_in`·`workflow_list_in` 은 writer 요청 본문 안에서 저장소를 받아 서비스와 같은 구현으로 읽는다. 연산 본문은 `task_tx.rs` 의 `TaskTx` 가 writer 복합 연산 하나 안에서 실행하고, 대기자 깨우기·정리 시작 같은 효과는 `TaskEffects` 로 모으며, `terminal_recovery.rs` 가 commit 후 또는 결과 불명 뒤의 확인 읽기로 종결 의무를 전달한다 |
| `crates/tasty-ipc/src/host_call.rs` | `HostIpcInjector` — runner thread 가 plugin IPC 를 동기 호출하는 통로 |
| `src/adapters/ipc/handler/agent/` | `task`/`barrier`/`pool`/`ratelimit` IPC 핸들러 |

App의 `task_completion` adapter는 현재 등록된 완료 전략을 실행 크레이트의 `CompletionResolver`에 제공한다. runtime은 전역 App registry나 Core/View를 조회하지 않는다. workflow 대상 workspace 목록도 App이 명시 값으로 전달한다.

## 모델

`TaskExecutor` 는 `dispatch`(비차단 실행 시작 → 핸들) + `poll`(1 tick 현재 상태) 두 메서드. 호스트는 polling interval 마다 `RunnerLoop::tick` 호출:

```text
1. Running task → executor.poll(handle)
   Active → 유지 / Done(result) → Succeeded / Failed(err) → Failed
2. Ready task → executor.dispatch(task)  → DispatchOutcome 3-way:
   Started(h)    → handle 보관 + Ready→Running
   Deferred      → 이번 tick 불가(빈 풀 요소 없음 등). state 전이 X, 다음 tick 재평가
   PermanentFail(e) → ImmediateFail handle wrap → 다음 tick poll 에서 Failed 흡수
```

state 전이는 `tasty-agent` 의 `is_valid_transition` 표를 따른다. `Ready→Failed` 직접 전이는 불허라, dispatch 실패도 *먼저 Running 으로* 보낸 뒤 다음 tick 에서 Failed 로 흡수한다.

`Started` 뒤 Ready→Running 전이가 확정되지 않으면(저장 실패·결과 불명) 실행은 이미 시작됐으므로 같은 task 를 다시 dispatch 하지 않는다. 러너는 그 handle 과 시작할 회차 id 를 `RunnerLoop::spawned` 에 두고 다음 tick 의 snapshot 으로 이어 간다.

| 다음 snapshot | 처리 |
|---|---|
| Running, 같은 회차(결과를 모르던 전이가 확정됨) | 그 handle 을 지켜본다(poll·완료 보고·점유 반환은 일반 Running 과 같다) |
| Ready, 같은 회차 | Running 전이를 다시 시도한다. 실패하면 그대로 두고 다음 tick 에 다시 본다 |
| 종결(취소 등) | `release_permit` 으로 실행을 멈추고 점유를 돌려준다 |
| 회차가 다르거나 Waiting·Unknown | 이 실행은 저장소에서 시작한 적 없는 회차라 멈추고 점유를 돌려준다. 그 뒤 Ready 가 되면 새로 시작한다 |
| snapshot 에 없음 | 목록을 읽지 못했을 수 있어 그대로 둔다 |

v1 task 는 회차 id 가 없어 상태만 본다. 시작 뒤 handle 저장이 확정되지 않아도 executor 는 그 task 를 지켜보는 것으로 기록한다. 결과를 모르던 저장이 실제로 확정된 경우 남은 handle 정리(`settle_unwatched_handles`)가 실행 중인 프로세스를 끝내지 않게 하기 위해서다.

handle 을 저장하지 못했으면 값을 executor 에 남겨 그 task 를 놓을 때까지 tick 마다, 그리고 러너가 끝날 때 다시 저장한다(`runner_host/unsaved_handles.rs`). 그 사이 맡긴 곳(`placed`)이 적힌 handle 이 저장됐으면 덮지 않는다. 저장될 때까지 그 task 는 시작하는 중으로 보므로, 러너 밖의 취소 정리는 저장된 앞의 handle(끝난 전처리)만 보고 점유를 돌려주지 않고 workflow 삭제도 거절된다. 러너가 끝날 때의 저장까지 실패하면 이 표시는 러너가 사라진 뒤에도 남고, 같은 workspace 의 다음 러너가 시작할 때 지워진다. 저장되기 전에 호스트가 꺼지면 남은 프로세스를 찾을 기록이 없다. 그때 task 레코드가 Running 이면 다음 러너 시작이 되살릴 handle 이 없고, 프로세스는 Tasty 밖에서 끝날 때까지 돈다.

2단계는 `Ready` 인지만 보고 그 task 가 "어떤 main 의 아직 만들어지지 않은 fallback 참조 대상" 인지는 알 방법이 없다 — `fallback{task}` 는 참조 대상(fallback)이 참조자(main)보다 먼저 존재해야 하는 2단계 `task_create` 흐름이라, 그 사이에 tick 이 끼면 아직 아무도 참조하지 않는 fallback 후보가 정상적으로 `Ready` 로 dispatch 돼버릴 수 있다(TOCTOU). `task_create(..., reserved_for_fallback: true)`(`TaskStore::create_reserved_for_fallback`)로 만든 task 는 `TaskGraph::dormant_as_pending_fallback` 이 이 필드를 최우선으로 존중해 `Ready` 로 노출하지 않으므로, 애초에 이 2단계 dispatch 루프의 대상이 되지 않는다 — 상세는 [features/agent-collaboration §Task workflow](../features/agent-collaboration/index.md).

### DispatchHandle

`PolledDispatch { workspace_id, poll_method, poll_params, state_field, terminal_states, failure_states, interval_ms, deadline_ms }`(범용 폴링 — dispatch 시점에 완성된 `poll_params` 로 terminal 상태 도달까지 `poll_method` 반복 호출; `failure_states` 적중은 성공이 아니라 실패로 종결) · `ShellProcess { pid }`(`Run` task 자식; `Child` 객체는 Clone 불가라 executor 의 `shell_children` map 에 별도 보관) · `BarrierPoll { workspace_id, name }` · `ReduceImmediate`/`CustomImmediate`/`ImmediateFail`(dispatch 시점 즉시 결정) · `AwaitDispatchAnswer { workspace_id, task_id, ipc_method }`(응답을 기다리는 실행 요청 — 시작한 Custom 요청이 응답 대기 상한을 넘겨 늦은 응답을 기다리는 중, agent task 새 세션의 `<provider>.spawn` 응답을 기다리는 동안 러너가 드는 handle, agent task 의 `<provider>.tell` 이 늦은 응답을 기다리는 동안의 저장 handle(러너는 `AgentTurn` 을 든다). 아래 "호스트 응답 지연") · `AwaitExternal { wait_key, deadline_ms }`(push-kind 완료 전략, 아래 참조 — `poll` 은 계약대로 **항상 Active**, 종결은 외부에서 store 를 직접 전이시킨다). `deadline_ms` 는 dispatch 시점 `now + timeout_ms` — handle 자체에 실려 영속되므로, 이 handle 을 만든 `hook_task_waits` 매핑(비영속)이 재시작으로 사라져도 재시작 후 reload 가 독자적으로 만료 판정을 할 수 있다(아래 "호스트 재시작 후 정리 + 핸들 영속" 참조). 이 필드 도입 이전에 영속된 구 포맷은 `#[serde(default)]` 로 `0`(=즉시 만료)이 된다.

`AwaitAnswer { wait_id, deadline_ms? }` 는 `human_input` task 의 답 대기다. 프로세스가 없고 executor 의 poll 을 부르지 않는다. 러너 루프가 task 레코드의 대기 필드로 기한을 판정한다(§입력 대기).

`AgentTurn` 은 agent 세션의 턴 하나를 호스트의 턴 표(비영속)로 확인한다(§agent task). 후처리는 `PostprocessPending { run, not_before_ms }`(실행 시작을 기다린다)·`PostprocessProcess { pid, run }`(실행 중)·`PostprocessResolved`(프로세스 없이 결과가 정해진 실행) 셋을 쓴다(§후처리 CLI).

### 조회 간격과 기한

`Custom.poll.interval_ms`(생략 시 500ms)는 task별 상태 조회가 끝난 뒤 다음 조회까지의 최소 대기다.
최초 조회는 dispatch 뒤 첫 runner tick에서 즉시 한다. 느린 요청이 끝나거나 tick을 놓쳐도
한 번만 조회하며 밀린 횟수를 따라잡지 않는다. 0은 매 tick 한 번의 조회를 허용한다.
러너는 500ms 대기와 깨움 신호로 진행하므로 짧은 간격의 정확한 실행 시각을 보장하지 않는다.
같은 method·인자를 가진 task도 스케줄·응답·결과를 각각 가진다.

`RunnerLoop`는 task ID와 handle을 `TaskExecutor::poll_task`에 넘기고, `HostExecutor`가
`HoldingClock`으로 다음 시각을 검사한다. 기본 executor 구현은 기존 `poll`에 위임한다.
즉시 dispatch 응답과 늦게 도착한 응답 뒤의 `PolledDispatch` 모두 같은 경로를 쓴다.
조회 시각은 executor 메모리에만 두고, 취소·종결의 자원 해제 때 버린다. 재시작·runner 재개는
저장된 handle의 간격·기한·인자를 그대로 읽어 최초 조회를 즉시 하고 이후 간격을 지킨다.
원 실행 명령은 다시 보내지 않으며 이전 task의 성공 응답도 재사용하지 않는다.

다음 조회가 아직 이르더라도 `deadline_ms` 이상인 tick은 endpoint 호출 없이 timeout으로 끝낸다.
조회가 due이면 기존 응답 우선 계약을 따른다: 실패 상태가 성공 상태보다 우선하고, 성공 응답은
기한을 지난 뒤 받아도 성공이다. 비종결 응답과 호스트 응답 지연은 기한을 검사한다. 진행 중인
동기 IPC 대기를 task 기한으로 끊지는 않는다. 호스트 지연을 다시 조회할 때도 완료 뒤 간격을
지킨다. `stale`·`needs_input` 등은 지정한 성공/실패 목록에 없으면 계속 Active다.

### HostExecutor 매핑

| TaskCommand | dispatch | poll |
|-------------|----------|------|
| `Run { command, cwd }` | `Command::spawn`(stdout/stderr `Stdio::piped()`) → pid → `ShellProcess`. 빈 command Err. stdout/stderr 를 각각 별도 드레인 스레드로 즉시 읽기 시작(파이프 교착 방지 — 아래 "출력 캡처" 참조) | watcher thread 의 `child.wait()` 결과 cell 조회 → exit 0 이면 두 드레인 스레드를 join 해 캡처 결과를 실은 Done / 아니면 Failed(캡처 결과를 에러 메시지에 포함) |
| `Custom { ipc_method, params, poll: None }` | host IPC dispatch(timeout 5s) → 등록된 완료 판정 전략 중 `ipc_method` 를 `default_for_methods` 로 지목한 전략이 있으면 그 kind 를 채택(아래 "완료 판정 전략 레지스트리" 기본 전략 선택 — poll 이면 `PolledDispatch`, push 면 아래 push 행과 동일), 없으면 `CustomImmediate` | 매칭된 kind 에 따라 poll/push 행과 동일 / 아니면 즉시 Done |
| `Custom { ipc_method, params, poll: Some(PollSpecRef::Inline(spec)) }` | host IPC dispatch → `map_from_request`/`map_from_response` 로 `poll_params` 완성 → `PolledDispatch` | `poll_method` 호출 → `state_field` 가 `failure_states` 중 하나면 **Failed**(상태값 + 응답 요약을 에러 메시지에) / `terminal_states` 중 하나면 Done(응답 전체가 산출물) / 아니면 Active(`deadline_ms` 초과 시 Failed) |
| `Custom { ipc_method, params, poll: Some(PollSpecRef::Named{strategy}) }`, poll-kind | 완료 판정 전략 레지스트리에서 `strategy` 를 이름 해석(`resolve_strategy`) → 얻은 `PollSpec` 으로 위 Inline 행과 동일 처리. 미등록/비활성이면 해석 실패 → dispatch 자체가 `PermanentFail`(Running 진입 전에 드러남) | 위와 동일 |
| `Custom { ipc_method, params, poll: Some(PollSpecRef::Named{strategy}) }`, push-kind | `dispatch_push_strategy` — 원 dispatch `params.surface_id` 대상 surface 에 `notify_via` 훅 핸들러를 `hook.set(..., once: true)` 로 1 회성 등록해 `hook_id` 획득 → `RunnerContext.hook_task_waits` 에 `(workspace_id, task_id, deadline)` 등록 → `AwaitExternal`. `surface_id` param 이 없으면 `PermanentFail` | 항상 Active(계약) — 종결은 `PendingHostEvent::HookFired` 소비부(`TaskService::resolve_hook_task_wait`, exit code 로 성공/실패 분기)와 timeout 안전망(`runner_thread::expire_overdue_hook_waits`)이 담당 |
| `Reduce { inputs, strategy }` | input 결과 collect → `reduce_with_custom` → `ReduceImmediate`. `inputs` 는 Task DAG 의 암묵적 의존성(`TaskGraph`, `crates/tasty-agent/src/task/graph.rs`)이라 dispatch 시점엔 이미 전부 종결(terminal) 상태다 — `Ready` 로 올라오기 전에 readiness 평가가 그 종결을 강제한다 | 즉시 Done |
| `WaitBarrier { name }` | `BarrierPoll { name }`. barrier 는 호스트 범위에서 찾는다. 이름은 `name`, 없으면 입력 snapshot 의 `execution.barrier`(아래 §입력 binding) | `Open`→Active / `Closed`→Done / `TimedOut`→Failed |
| `Agent { provider, session, instruction }` | 새 세션: `<provider>.spawn` 을 따로 띄운 스레드가 보내고 기다린다 → `AwaitDispatchAnswer`(`ipc_method` = `<provider>.spawn`). 응답이 오면 그 스레드가 턴 표에 묶고 poll 이 `AgentTurn` 으로 이어 간다. 기존 세션: 지시를 handle 의 `pending_instruction` 에 담은 `AgentTurn` | 지시를 아직 안 보냈으면 세션이 idle 이고 묶을 수 있을 때 `<provider>.tell`. 그 뒤 턴 표의 종료 보고·`<provider>.state` 로 판정(아래 §agent task) |

### 호스트 응답 지연

러너의 host IPC 호출은 5초(`HOST_DISPATCH_TIMEOUT`)까지 응답을 기다린다. 메인 루프가 바빠 그 안에 답이 없을 때 task 를 실패로 확정하지 않도록, 실패를 `InjectError` 갈래로 나눠 다룬다.

| 단계 | 큐 대기 중 만료(`Expired`, 미실행) | 시작 후 상한 경과(`Timeout`, 결과 불명) | 그 밖(`Refused`·RPC 오류·`Send`·`Disconnected`) |
|---|---|---|---|
| `PolledDispatch` 의 poll(`claude.state` 등, 다시 물어도 되는 조회) | Active — 다음 poll 에서 다시 묻는다 | Active — 다음 poll 에서 다시 묻는다 | Failed |
| Custom 실행(`claude.spawn` 등, 다시 보내면 두 번 실행될 수 있는 요청) | `DispatchOutcome::Deferred` — 점유를 반환하고 Ready 로 둔 채 다음 tick 에 다시 보낸다 | `AwaitDispatchAnswer` — 다시 보내지 않는다 | `PermanentFail` |
| agent task 의 `<provider>.tell`(기존 세션에 지시, 다시 보내면 지시가 두 번 간다) | 턴 묶음을 풀고 Active — 다음 poll 에서 세션이 idle 이면 다시 보낸다(`timeout_ms` 가 지났으면 `timed_out`) | 늦은 응답 대기 — 다시 보내지 않는다 | Failed `agent_unavailable` |

- poll 의 재시도에 따로 횟수 상한은 없다. poll 기한(`PollSpec.timeout_ms` → `deadline_ms`)이 있으면 그 기한이 지난 뒤의 지연은 `<poll_method>: poll timeout (last poll: <오류>)` 로 실패한다. 기한이 없으면 응답 상태가 비종결일 때와 같이 계속 기다린다.
- `AwaitDispatchAnswer` 는 `HostIpcInjector::dispatch_keeping_late_answer` 가 넘긴 응답 통로(`LateAnswer`)를 executor 가 task 별로 보관하고 poll 마다 확인한다. 응답이 오면 즉시 응답을 받은 경우와 같은 경로(`custom_after_answer`)로 완료 전략 handle(`PolledDispatch`·`AwaitExternal`, 전략이 없으면 Done)을 만들고, 저장 handle 을 그것으로 바꿔 재시작 뒤에도 그 handle 로 복원한다. poll 기한은 요청을 처음 보낸 시각부터 잰다. 응답이 RPC 오류면 Failed 다. 늦은 응답을 기다리는 동안에는 따로 기한을 검사하지 않는다(전략은 응답을 받은 뒤에 해석한다). 응답이 오거나 통로가 닫히거나 task 를 `cancel` 할 때까지 Running 이다.
- 통로가 답 없이 닫혔거나, 재시작 등으로 이 executor 가 통로를 갖고 있지 않으면 결과를 알 수 없다. `PollOutcome::Lost` → task `unknown`(`reason` 머리말 `dispatch outcome unknown:`)이다. 요청이 반영됐는지 확인한 뒤 `retry`·`cancel` 로 정한다(아래 "한계"의 `unknown` 과 같다).
- agent task 의 `<provider>.tell` 이 상한을 넘기면 executor 가 그 응답 통로를 task 별로 보관하고, 턴 묶음은 남겨 그 사이 시작한 이 회차의 턴을 받는다. 러너는 `AgentTurn` 을 그대로 들고 있고 저장 handle 만 `AwaitDispatchAnswer`(`ipc_method` = `<provider>.tell`)로 바꾼다. 그래서 응답을 기다리는 동안 재시작하면 위와 같이 `unknown` 이다. 응답이 성공이면 저장 handle 을 `AgentTurn` 으로 되돌리고 턴 판단을 잇는다. RPC 오류면 지시가 전달되지 않았으므로 묶음을 풀고 `agent_unavailable` 로 끝난다. 통로가 답 없이 닫히면 `unknown`(`dispatch outcome unknown: '<provider>.tell' …`)이다. 기다리는 동안에도 `timeout_ms` 가 지나면 `timed_out` 이다.
- agent task 의 `<provider>.spawn` 은 이 표가 아니라 아래 §agent task 의 별도 대기(30초 + 정리 대기)를 쓴다. 대기는 러너 스레드가 아니라 spawn 마다 띄운 스레드가 하므로, 그동안 같은 러너의 다른 task 의 dispatch·poll 이 진행된다. 러너가 드는 handle 은 `AwaitDispatchAnswer` 이고 executor 가 응답 자리를 task 별로 보관한다. 응답이 오면 위 Custom 처럼 `AgentTurn` 으로 이어 가고 저장 handle 도 바꾼다. 응답 전에 재시작하면 위와 같이 `unknown` 이다.

> 자식 에이전트 완료 판정(`claude.spawn`/`codex.spawn` · `claude.tell`/`codex.tell`)과 셸 명령 완료(`host/command-completed`)가 이 범용 `Custom { poll }` 메커니즘의 실사용자다 — 코어는 특정 에이전트를 모른 채 임의 IPC dispatch→폴링/훅-보고를 표현한다. CLI auto_wait(`AutoWaitDecl`/`PollingDecl`)와 동형 스펙으로 폴링 semantics 를 통일한다.
>
> 훅 보고(push) 예 — 전략을 이름으로 지목한다:
> ```json
> {"kind":"custom","ipc_method":"surface.send","params":{"surface_id":7,"text":"npm test"},
>  "poll":{"strategy":"host/command-completed"}}
> ```
>
> 자식 에이전트 예 — **`poll` 을 아예 생략한다.** claude plugin 매니페스트가 `claude.spawn` 을 `default_for_methods` 로 지목한 전략을 이미 선언해 두었으므로, dispatch 시 `resolve_default_for_method` 가 그것을 집어 `PolledDispatch` 로 전이한다(위 표의 `poll: None` 행). 자식이 terminal 상태에 도달할 때까지 러너가 대신 기다린다:
> ```json
> {"kind":"custom","ipc_method":"claude.spawn",
>  "params":{"surface_id":560,"workspace":"11","cwd":"/home/me/work/sample",
>            "prompt":"이 디렉토리의 테스트를 고쳐라"}}
> ```
> `params.surface_id` 는 **부모** surface(자식을 매달 대상)이고, spawn 응답의 `child_surface_id` 가 `map_from_response` 로 poll 호출의 파라미터가 된다. `codex.spawn` 도 같은 모양이며, 두 plugin 의 전략 값 차이(poll 파라미터 키 이름 · 상태 목록)는 [features/agent-collaboration §자식 에이전트를 DAG 노드로](../features/agent-collaboration/index.md#자식-에이전트를-dag-노드로) 참조. 해당 plugin 이 비활성이면 전략이 레지스트리에 없으므로 `poll` 생략은 `CustomImmediate`(= dispatch 성공 즉시 Succeeded)로 떨어진다.
>
> 이어서 지시를 주는 노드도 같은 모양이다 — `tell` 에도 기본 전략(`tell-wait`)이 있어 자식이 그 지시를 마칠 때까지 러너가 기다린다. Claude 자식이 백그라운드 작업을 남기고 응답을 끝낸 경우는 마친 것으로 보지 않는다. 단 남은 작업이 Monitor뿐이면 마친 것으로 보므로 Monitor가 남은 채 다음 노드가 시작될 수 있다([features/agent-collaboration](../features/agent-collaboration/index.md#이어서-지시-주기-tell)). 여기서는 대상이 **자식** surface 다(spawn 노드의 `surface_id` 는 부모였다):
> ```json
> {"kind":"custom","ipc_method":"claude.tell",
>  "params":{"surface_id":561,"message":"방금 고친 테스트를 다시 돌려라"}}
> ```
>
> **현재 되는 것.** 자식을 띄우고(spawn) 이어서 지시를 주고(tell) 각각의 완료를 기다리는 것까지 위 그대로 동작하고, 자식이 죽으면 그 노드는 실패한다. spawn→tell 을 한 workflow 로 이을 때 tell 노드의 `surface_id` 는 아래 `${task.<id>.output<pointer>}` 로 넘긴다.

### `Run` 출력 캡처

`Run` 은 Surface(Tab)를 만들지 않는 bare subprocess다 — argv 를 그대로 `Command::spawn` 에 넘기고(셸 word-splitting 없음), exit code 도 명령 자신의 것이다. tty 가 필요한 명령은 지원 대상이 아니다(그건 `pty.*` primitive 의 몫). 환경은 아래 "runner 자식의 환경" 규칙을 따른다.

- **드레인 스레드 필수**: `Stdio::piped()` 만 붙이고 파이프를 읽지 않은 채 `child.wait()` 하면 자식이 OS 파이프 버퍼(플랫폼별 16~64KB)를 채우고 block, 부모는 그 자식의 종료를 기다리므로 교착한다. dispatch 가 stdout/stderr 를 각각 별도 스레드(`agent-shell-{stdout,stderr}-pid<N>`)로 즉시 드레인 시작하고, watcher(`agent-shell-watcher-pid<N>`)는 `child.wait()` 후 두 드레인 스레드를 join 한다 — task 당 스레드 3개(watcher + drain 2개).
- **스트림당 64KiB tail**: 각 드레인 스레드는 EOF 까지 계속 읽되 마지막 64KiB 만 보관한다(head 는 버림). 상한을 넘기면 `truncated: true` + `dropped_bytes` 를 함께 기록. 64KiB × 2스트림인 이유는 캡처 결과가 `run_result` 로 memory store 값 하나(1MiB 상한)에 JSON 직렬화되기 때문 — ANSI escape 팽창까지 고려한 최악의 경우도 1MiB 아래.
- **성공/실패 모두에 담김**: 성공(exit 0)은 `TaskResult.output = {"pid", "stdout": {"text","truncated","dropped_bytes"}, "stderr": {...}}`. 실패(비0 exit)는 `PollOutcome::Failed` 가 문자열 하나만 나르는 계약이라, 캡처한 stdout/stderr tail 을 에러 메시지 본문에 그대로 이어붙인다 — `cargo build` 같은 명령의 컴파일 에러 본문도 이 경로로 드러난다.
- **알려진 한계**: tail 전용이라 긴 빌드의 *첫* 에러는 놓칠 수 있다(요약/실패 지점은 보통 출력 뒤쪽). ANSI 는 벗기지 않고 보존한다.

### runner 자식의 환경

`Run` task, 전처리 CLI, 후처리 CLI, reduce 의 custom 전략 셸(`run_custom_shell` — runner 의 reduce task 와 `agent.task_reduce` 모두)의 자식은 같은 규칙(`crates/tasty-agent/src/child_env.rs`)으로 Tasty 프로세스의 환경을 받는다. 규칙이 한 곳에 있어 네 경로가 같이 바뀐다.

- 지우는 것 1 — 바깥 제품 세션의 표지·비밀. 남기면 자식이 부르는 에이전트가 자신을 바깥 세션의 자식으로 오인하고 세션 비밀이 무관한 프로세스로 샌다. 터미널 셸에서도 지우는 판정(`tasty_utils::process::is_stripped_inherited_env`)이다: 본체가 정하는 `CMUX_*`, 설치·활성 플러그인이 매니페스트 `contributes.strip_inherited_env` 로 선언한 변수(번들 Claude 플러그인의 `CLAUDECODE`·`CLAUDE_CODE_SESSION_ID`·`CLAUDE_PLUGIN_OPTION_*`·Claude 값의 `AI_AGENT` 등, 번들 Codex 플러그인의 `CODEX_THREAD_ID`). 플러그인을 비활성화·제거하면 그 선언은 적용되지 않는다([플러그인 제작 가이드](plugin-development.md#상속-환경변수-제거-contributesstrip_inherited_env)).
- 지우는 것 2 — 바깥 Tasty 인스턴스의 신원: `TASTY_SESSION_TOKEN`·`TASTY_SURFACE_ID`·`TASTY_PARENT_HOME`·`TASTY_AGENT_ID`. 이 Tasty 를 다른 Tasty 의 터미널에서 띄웠으면 이 값들은 그 인스턴스의 surface·세션 토큰·완료 알림 경로를 가리킨다. 터미널 셸은 `TASTY_SURFACE_ID`·`TASTY_PARENT_HOME` 을 자기 값으로 덮어쓰지만 runner 의 자식에는 덮어쓸 surface 가 없어 지운다. 그래서 자식이 부른 `tasty` 는 다른 인스턴스의 신원으로 요청하지 않는다. 목록은 터미널 셸·훅과 같은 `tasty_utils::process::OUTER_IDENTITY_ENV` 이고, 판정은 훅 실행과 같은 `is_child_stripped_env` 다.
- 그대로 넘기는 것: 그 밖의 `TASTY_*`(예: `TASTY_HOME`, 부팅 때 정한 `TASTY_LOCALE`)와 `CLAUDE_CODE_OAUTH_TOKEN`·`ANTHROPIC_API_KEY` 같은 사용자 설정·인증. `TASTY_HOME` 이 남으므로 자식이 부른 `tasty` 는 이 인스턴스에 닿는다.
- Tasty 가 더하는 task 별 변수는 v2 task 의 report 주소 `TASTY_TASK_REPORT`(아래 §workflow report)와 v2 `run` task 와 전처리 CLI 의 입력 대기 주소 `TASTY_TASK_INPUT`(아래 §입력 대기) 둘이다. v1 task 와 `agent.task_reduce` 의 custom 셸에는 넣지 않는다. task 에는 자기 surface 가 없다. 터미널 셸과 달리 `TASTY_PARENT_HOME` 도 이 인스턴스의 값으로 넣지 않는다: 작업의 자식은 터미널 surface 가 아니고, 자식이 띄운 에이전트의 완료 알림은 그 알림을 기다리는 호출자의 것이다.

### `Run` 결과를 reduce 하기 — `--extract-path`

`agent.task_reduce`(CLI `tasty agent task-reduce`)의 in-process 전략(`concat_text`/`merge_json`/`all`/`first_success`)은 각 input 의 `output` 을 구조 무관하게 통째로 다룬다 — `Run` task 의 `output` 이 위 "출력 캡처" 의 `{pid, stdout:{text,...}, stderr:{...}}` 구조라는 걸 모른 채 `concat_text` 로 이어 붙이면 직렬화된 JSON 조각이 그대로 이어붙어 유효한 JSON 도, 사람이 읽을 텍스트도 아닌 결과가 나온다. `merge_json` 도 같은 구조를 가진 두 `Run` 결과를 merge 하면 `pid`/`stdout`/`stderr` 키가 전부 겹쳐 뒤 input 이 앞 input 을 통째로 덮어쓴다.

`--extract-path <JSON Pointer>`(예: `/stdout/text`)를 주면, reducer 전략을 적용하기 전에 각 input 의 `output` 에서 그 경로(RFC 6901 JSON Pointer)만 뽑아낸다 — `crates/tasty-agent/src/reducer.rs::extract_paths`. 예:

```sh
tasty agent task-reduce --inputs t-a,t-b \
  --strategy concat_text --extract-path /stdout/text
# → {"value": "out1\nout2\n", "warnings": []}
```

- 생략 시 기존 동작(전체 `output` 그대로) 유지 — 하위 호환.
- 지정된 경로가 없는 input(예: `Run` 이 아닌 다른 kind 의 결과)은 reduce 전체를 실패시키지 않는다 — 그 input 만 `output: null` 로 취급하고 나머지는 정상 진행하되, 응답의 `warnings` 배열에 `input #<i>(task <id>)에 경로 '<path>'가 없어 null로 처리했습니다` 를 남긴다.
- workflow 안의 `TaskCommand::Reduce`(위 `HostExecutor 매핑` 표) 는 이 옵션이 없다 — `--extract-path` 는 독립 호출 `agent.task_reduce`/`task-reduce` CLI 전용이다.

### 선행 task 출력을 파라미터로 넘기기 — `${task.<id>.output<pointer>}`

`depends_on` 은 실행 **순서**만 묶는다. 선행 task 의 결과를 후행 task 의 **입력**으로
넘기려면 placeholder 를 쓴다 — dispatch 직전에 upstream 의 `result.output` 에서 값을
뽑아 `task.command` 에 주입한다(`crates/tasty-task-runtime/src/task_output_ref.rs` 가 문법 소유자,
치환은 `runner_host/command_inputs.rs`).

```text
${task.<task_id>.output<JSON Pointer>}
```

포인터는 위 `--extract-path` 와 **같은 RFC 6901**(`serde_json::Value::pointer`)이라
경로 문법을 두 개 외울 필요가 없다. 포인터를 생략하면(`${task.t-a.output}`) 출력 전체다.

`claude.spawn` 의 child surface id 처럼 **런타임에야 정해지는 값**이 주 용도다 —
`task_create` 시점엔 알 수 없어 정적 params 로는 표현할 수 없다.

```sh
# A: 자식 spawn → output {"child_surface_id": 3, ...}
tasty agent task-create --name spawn-child \
  --command '{"kind":"custom","ipc_method":"claude.spawn",
              "params":{"surface_id":1,"workspace":"ws","cwd":"/tmp","prompt":"..."}}'

# B: 그 자식에게 tell — A 의 응답을 참조. depends_on 은 필수다(아래).
tasty agent task-create --name tell-child --depends-on "$T_A" \
  --command '{"kind":"custom","ipc_method":"claude.tell",
              "params":{"surface_id":"${task.'"$T_A"'.output/child_surface_id}",
                        "message":"..."}}'
```

**타입이 보존된다.** 문자열 값이 *정확히* placeholder 하나뿐이면 뽑아낸 JSON 값으로
통째 교체된다 — 숫자는 숫자로 남는다. `"3"` 처럼 문자열로 떨어지면 `claude.spawn` 의
`require_surface_id`(`as_u64`) 같은 타입 검사가 거부한다. 다른 텍스트에 섞여 있으면
그때만 문자열 보간이다(`"review PR ${task.t-a.output/pr_number}"` → `"review PR 42"`).
객체/배열/불리언도 통째 교체 대상이다.

적용 자리는 `Custom.params`(JSON 트리 전체) 와 `Run.command` 인자 / `Run.cwd` 다.

- **참조하려면 `depends_on` 에 넣어야 한다.** 없으면 `task_create` 가 `invalid_params`
  로 거부한다 — 안 그러면 upstream 이 끝나기 전에 dispatch 돼 값이 없는 채로 실패하는
  race 가 된다. 인정 출처는 `depends_on` ∪ `Reduce.inputs`. 자동으로 엣지를 추가하는
  대안은 택하지 않았다(선언하지 않은 의존성이 `task_graph` 렌더와 workflow 그룹핑에 조용히
  나타난다).
- **해석 실패는 dispatch 실패**(`PermanentFail`)다 — 참조 task 없음 / `result` 없음 /
  포인터 미스 전부. 조용한 `null` 은 downstream 에서 원인과 먼 자리에서 터진다.
- **문법이 깨진 참조도 거부**한다(`${task.` 로 시작하는데 형식 불일치). 리터럴로
  흘리면 프롬프트에 `${task.t-x.ouput/id}` 가 그대로 박혀 나간다. 생성 시점 검증과
  dispatch 치환이 같은 파서를 쓰므로 둘의 판정이 갈릴 수 없다.
- **치환된 command 는 store 에 되쓴다** — `task-get`/`task-list` 가 원본 placeholder
  대신 실제로 호출된 값을 보여준다.
- **치환은 1-pass 다** — 주입된 값 안의 placeholder 처럼 보이는 텍스트는 다시 해석되지 않는다.

## 완료 판정 전략 레지스트리 (`src/completion_strategy/`)

이 레지스트리는 `Custom` 작업의 IPC 완료 조건을 관리한다. `Custom.poll`의 이름 참조
(`PollSpecRef::Named`)와 `default_for_methods`의 기본 전략을 여기서 찾는다.
호스트 내장 TOML, 플러그인 매니페스트, 사용자 설정 `~/.tasty/completion-strategies.toml`이
전략을 등록하며 레지스트리는 실제 등록 순서대로 `Some` 필드를 덮어쓴다.
출처 순서를 레지스트리 자체가 강제하지 않으며 owner도 마지막 기여자로 바뀐다.

ID는 `<owner>/<short>`다. 호스트와 사용자는 `host`·`user`를 사용한다.
플러그인은 `completion_strategy_owner_id`가 고른 첫 IPC namespace를 우선 사용하고,
namespace가 없으면 매니페스트 ID를 쓴다. 전역 인스턴스는 `global()`로 얻는다.

설정 병합과 ID 규칙은 공유 훅 핸들러 레지스트리(`src/hook_handler/`)와 같다.
다만 레지스트리는 독립적이며, push 전략의 `HookHandlerId` 외에는 훅 핸들러 타입을
가져오지 않는다.

| 전략 종류 | 완료 조건 | 조회 함수 |
|---|---|---|
| poll | `tasty-agent::PollSpec`에 따라 상태를 조회한다. | `resolve_poll_spec(id)`는 poll만 반환하고 push에는 `NotPollKind` 오류를 낸다. |
| push | `notify_via: HookHandlerId`로 지정한 훅 신호를 기다린다. 필수 `timeout_ms`로 신호 유실에 대비한다. | `resolve_strategy(id)`는 poll과 push 모두 반환한다. `Custom` dispatch가 이 함수를 쓴다. |

push 전략은 등록할 때 `notify_via` 훅의 존재와 소유자를 검사한다. 자기 소유 또는
`host` 소유 훅만 쓸 수 있다. 플러그인 전략의 `poll_method`와 `default_for_methods`도
자기 소유자로 등록한 IPC namespace 안에 있어야 한다. host/user 전략은 플러그인
namespace를 가리킬 수 없다. `_host` 권한 우회를 막기 위한 제한이며,
`tasty_ipc::method_meta::is_registered_plugin_prefix`로 확인한다.

**기본 전략 선택**: 전략의 `default_for_methods`에 자신을 기본값으로 쓸 IPC 메서드를
적는다. 같은 메서드를 여러 활성 전략이 지정하면 priority가 작은 순, 소유자
user → plugin → host 순, ID 순으로 고른다. 선택되지 않은 전략은 warn 로그에 남긴다.

**push 완료 신호 처리**: dispatch는 원래 `params.surface_id`의 surface에
`hook.set(event: "command-completed", once: true)`를 호출해 훅을 한 번 등록한다.
받은 `hook_id`에 `(workspace_id, task_id, deadline)`을 연결해
`RunnerContext.hook_task_waits`에 넣고 작업을 `AwaitExternal`로 전환한다.
이 저장소는 `Arc<HookTaskWaits>`로 runner thread와 직접 공유하므로 `Core`를 거치지
않고 접근할 수 있다. `RunnerContext.task_waker_hub`도 같은 공유 방식을 쓴다. 이 허브는 호스트에 하나인 `TaskScope`(`crates/tasty-task-runtime/src/service.rs`)의 것이고 모든 engine 이 같은 것을 든다.

- 훅이 발생하면 `resolve_hook_fired_task_waits` → `TaskService::resolve_hook_task_wait`가
  `hook_id`로 작업을 찾는다. `CommandCompleted`의 종료 코드가 0이거나 없으면
  Succeeded, 0이 아닌 값이면 그 코드를 담은 오류와 함께 Failed로 끝난다.
  종료 코드가 없는 push 신호도 Succeeded로 처리한다.
- 각 runner thread는 매 tick `expire_overdue_hook_waits`에서
  `HookTaskWaits::take_expired`를 호출한다. 전역 sweep은 워크스페이스 구분 없이 기한이 지난
  항목을 Failed로 끝내되, 등록 당시의 TaskWakerHub와 agent_seq를 사용한다. 다른 workspace의
  runner가 만료를 처리해도 원 engine 허브로 종결 사건을 보내고 원 순번으로 inline fallback ID를 발급한다.
  tick·만료·startup cleanup/reload의 성공한 상태 전이가 반환한 task와 downstream 중 종결 항목은
  저장소 락을 놓은 뒤 통지한다.

현재 push 전략은 `host/command-completed` 하나다. 훅의 action인 `notification.create`는
알림을 추가하는 동작이며 작업의 완료 여부를 정하지 않는다. 작업 연결은 `hook_id`로 찾는다.

**poll의 성공·실패 판정**: `failure_states`에 도달하면 작업을 Failed로 끝내고 노드의
`OnFailure` 설정(abort / continue_downstream / fallback)을 적용한다.
`terminal_states`와 `failure_states`에 같은 값이 있으면 실패를 우선한다.
`failure_states`를 생략하면 빈 목록이므로 `terminal_states`의 상태를 모두 성공으로 본다.

번들 Claude/Codex 전략은 자식 프로세스가 끝나거나 surface가 사라진 상태인 `exited`를
실패로 본다. Claude의 `needs_input`은 성공으로 남긴다. 사용자 승인을 받아 계속할 수
있는 상태이며, spawn/tell 완료 알림도 이 상태를 `idle`처럼 처리한다.

이 성공·실패 구분은 **workflow 러너 전용**이다. CLI auto_wait로 변환하는
`CompletionStrategyDecl::to_polling_decl`은 `failure_states`를 넘기지 않는다.
CLI 폴링은 `terminal_states`에 도달하면 대기를 끝내며 자식의 상태로 CLI 종료 코드를
정하지 않는다. 따라서 자식이 끝났다는 이유만으로 `tasty claude spawn`을 0이 아닌
종료 코드로 끝내도록 바꾸지 않는다.

IPC/CLI: `completion_strategy.list`(전 범위 조회, 비활성 포함) / `tasty completion-strategy list`. reload/dispatch 대응물은 없다(user config 재로드 미노출, 수동 실행 기능 없음). 내장 host 기본값은 `src/completion_strategy/defaults/default-completion-strategies.toml`:

- `host/command-completed` — OSC 133 셸 통합 기반 push 전략. `notify_via = "host/command-completed"` 는 `src/hook_handler/defaults/default-hook-handlers.toml` 에 등록된 훅 핸들러를 가리킨다(둘 다 host defaults 로 함께 설치되므로 항상 존재). `timeout_ms = 300000`(5분). 전제: 대상 surface 가 OSC 133(셸 통합 스크립트)을 로드하고 있어야 발화한다 — 미로드 surface 를 대상으로 `hook.set --event command-completed`(이 전략의 내부 dispatch 경로 포함)를 걸면 거부는 아니고 warn 로그만 남는다(`shell_integration_boundary_seen`, 시간 기반 추정이라 오탐 가능). `Custom` task 의 dispatch `params` 는 `surface_id` 를 포함해야 한다(예: `surface.send`).

## 호출 경계

`RunnerContext` 는 `TaskService` 안에서만 다룬다. `RunnerRegistry` 는 `TaskService` 가 소유하고 engine 생성 때 `TaskScope` 에 같은 `Arc` 를 넘기는 것 외에는 서비스 밖으로 나가지 않는다. 바깥 코드는 서비스(`AppServices.tasks`)와 engine 의 `TaskScope` 를 통해 다음 API 만 부른다.

- IPC 핸들러(`src/adapters/ipc/handler/agent/task.rs`): 구성 표의 작업 API, runner 제어 `host_runner_start`/`host_runner_cover`/`host_runner_stop`/`host_runner_status`, 제출 때의 `ensure_runner`, `AwaitExternal` 대기 정보를 읽는 `dispatch_handle`.
- `agent.task_await` dispatch(GUI `src/app/requests_in/ipc/app_methods/task_await.rs`, headless `src/boot/headless_dispatch.rs`): 호스트 범위의 `awaiter` 를 워커로 넘긴다. 워커가 task 를 id 로 찾아 그 task 가 지정한 workspace 로 기다린다.
- 부팅(`src/boot.rs`, `src/app/startup/boot_machine/work.rs`): `purge_stale_agent_state_on_boot`.
- engine 생성(`src/boot.rs`, `src/app/startup/window_lifecycle.rs`): `TaskScope` 생성자는 registry `Arc` 를 필수 인자로 받고 그 registry 가 든 호스트 범위를 돌려준다. 첫 창·추가 창·headless engine 모두 `TaskService::runner_registry` 의 같은 `Arc` 를 넘기므로 task ID 순번·종결 허브·사건 큐가 하나다.
- workspace 삭제와 창(Engine) 해제는 runner 를 멈추지 않는다. 호스트가 끝날 때만 `TaskService::poll_host_shutdown`(GUI `src/app/shutdown/shutdown_machine.rs`, headless `src/boot.rs`)이 러너 전체에 중지를 요청하고 그 끝을 본다. `RunnerStopReceipt`와 `poll_runner_stops`는 끝난 worker만 join하며 UI에서 blocking stop을 호출하지 않는다.
- 호스트 이벤트 소비(`src/app/dispatch/host_events.rs`, `src/intent/headless.rs`): `resolve_hook_task_wait`.
- workflow 화면: 서비스를 받지 않으므로 runner 상태는 `TaskScope::runner_liveness`, 목록은 `workflow-read` worker 가 writer 요청 하나 안에서 `task_list_in`·`workflow_list_in` 으로 읽는다.

## RunnerRegistry

`TaskService` 의 비공개 필드다. 시작·정지·조회는 위 `runner_*` API 로만 하고, 화면은 `TaskScope::runner_liveness` 로 실행·crash 여부만 읽는다. 러너의 제어는 호스트에 하나다(`agent.task_run` 은 workspace 를 받지 않는다). 켜져 있는 동안 task 를 지정받은 workspace 마다 thread 가 하나씩 돈다. 켤 때 저장된 task 가 지정한 workspace 전체의 thread 를 시작하고(`host_runner_start`), 켜져 있는 동안 새 workspace 를 지정한 제출은 그때 그 thread 를 시작한다(`ensure_runner`). thread 를 workspace 마다 나눠 두므로 한 workspace 의 dispatch 가 host IPC 응답을 기다리는 동안에도 다른 workspace 의 task 는 시작된다. 지정한 workspace 가 지금 없어도 thread 는 돈다:

- `start(ctx, ws) -> bool` — 이미 실행 중이면 false(idempotent). crashed 면 정리 후 재시작 허용.
- 명시 IPC stop(`agent.task_run` stop)은 `host_runner_stop(scope)`로 러너 thread 전체에 정지만 요청하고 바로 응답한다. 메인 스레드에서 join하지 않는다. runner tick의 Custom dispatch는 메인 스레드의 host 응답을 기다리므로, 메인이 join하면 둘이 서로를 기다리고 dispatch마다 5초 상한까지 메인 루프가 멈춘다. 정지 요청 뒤 runner는 아직 보내지 않은 Ready dispatch를 보내지 않는다. 이미 진행 중인 dispatch, Running task의 poll, 후처리 정리 대기가 끝날 때까지는 worker가 살아 있을 수 있어 종료 시간의 상한을 약속하지 않는다. worker가 끝나기 전까지 응답과 `status`의 `state`는 `stopping`이며, 이 동안 `start`는 새 runner를 띄우지 않는다. 기준은 회수가 아니라 worker 종료다. 핸들러는 receipt를 비차단으로 한 번 확인해(끝난 worker만 join) 이미 끝난 worker(crash 포함)를 그 자리에서 회수하고 `stopped`로 답한다. 나머지는 메인 루프의 `poll_runner_stops`(`App::runner_stop_poll_deadline`, headless 루프)가 회수한다. 정지 중인 thread 가 끝나기 전에 다시 켰으면, 같은 회수가 그 thread 가 끝난 뒤 그 workspace 의 thread 를 시작한다. 정지 완료는 `status`로 확인한다. 동기 `stop`·`join_blocking`은 시험 전용(`cfg(test)`)이다.
- 수명 종료의 stop 요청은 원 hub와 실행 control을 고정한 receipt를 반환한다. `Waiting`은 미회수, `Joined`는 정상 join, `WorkerFailed`는 실패한 worker의 실제 join이다. 옛 receipt가 같은 숫자 workspace ID의 새 owner를 지우지 않는다.
- `host_status(ctx)` — 호스트 러너의 상태. `running` 은 켜져 있고 crash 한 thread 가 없다는 뜻이고, `crashed`·`stopping`·`list_failures` 는 thread 가운데 하나라도 그러면 그렇다. 두 카운트는 호스트 전체의 task 에서 센다. `status(ctx, ws)` 는 workspace 하나의 thread 와 그 workspace 를 지정한 task 수이고 `workspace_id` 를 준 `task_list`·`task_graph` 와 `workflow_get` 응답이 싣는다 — `running`/`crashed`/`stopping`/`ready_count`/`running_count`/`store_error`/`list_failures`. `stopping`은 정지를 요청했지만 worker가 아직 끝나지 않은 상태다. IPC 응답은 이를 `state`(`running`·`stopping`·`stopped`·`crashed`, crash가 가장 앞선다)로 함께 싣는다. 두 카운트는 `Option` 이다 — store 를 못 읽으면 `None`(응답에선 `null`)이고 `store_error` 가 이유를 싣는다. `list_failures` 는 러너 스레드의 연속 조회 실패 횟수(러너가 없으면 0).

TaskScope의 Drop은 task 취소가 아니다. runner stop도 task 상태를 바꾸지 않고 Run의 OS 자식을 끝내지 않는다. 예외로 진행 중인 후처리 실행은 그룹을 끝내고 `cancelled` 보고를 저장한다(아래 §후처리 CLI). workspace 가 사라지거나 창이 닫혀도 runner 는 멈추지 않는다. task 와 workflow 의 기록은 workspace 저장 범위가 아니라 호스트 범위(`Scope::Global`)에 있고, task 는 실행할 workspace 를 속성으로 가진다. 그래서 workspace 를 지워도 기록이 남고 `run` task 의 프로세스는 계속 돌며 러너가 끝까지 지켜본다. 호스트 종료는 모든 runner 를 기다린다. 종료 대기 상한을 넘기면 남은 worker를 미회수로 기록하며 join 완료로 간주하지 않는다.

호스트 종료의 stop 뒤에는 늦은 runner 시작을 거절한다. 이미 등록된 hook wait와 awaiter는 지우지 않으며, 늦은 hook 완료도 등록 당시의 `TaskWakerHub`와 `agent_seq`로 전달한다.

러너 스레드는 `RunnerLoop::tick` 뒤 워크스페이스별 신호를 기다린다. 제출 판정과 상태 전이, 하위 실행 생성과 종결 확인, 명령·전처리·후처리·원격 실행 결과가 준비되면 저장 또는 결과 게시 뒤 깨운다. 이미 한 건이 대기 중이면 추가 신호를 합친다. 같은 작업을 다시 시작하지 않도록 다음 tick이 저장된 회차와 handle을 확인한다. 외부 조회와 유실 복구를 위한 대기 상한은 작업이 있을 때 500ms이며, 후처리 재시도 기한이 먼저 오면 그때 깬다. 모두 종결된 유휴 상태에서는 다음 열린 실행 재판정까지 최대 5초를 기다린다. 정지 요청은 같은 신호로 대기를 깨우고 별도 정지 표시가 우선한다.

하위 호출은 회차별로 완료된 순번을 실행기 메모리에 보관한다. 재시작하면 저장된 연결로 다시 채운다. 조건 반복은 마지막 실행만 읽고 목록은 모두 끝날 때 결과를 입력 순서로 조립한다. 같은 묶음에서 정의를 한 번 파싱하고 기존 작업 목록을 공유한다. 실행 판정은 해당 실행에 속한 작업을 읽으며 실행 도중 생기는 inline fallback은 전체 목록에서도 찾는다.
 tick 안 memory lock 은 *짧은 구간* 만(list → release → dispatch/poll(lock 밖) → re-lock for set_state) — 사용자 CLI 동시 호출과 락 경합 최소화.

정지 신호는 tick 앞과 tick 뒤의 `recv_timeout` 에서 받고, tick 안에서는 Ready task 를 하나 dispatch 하기 전마다 `TaskExecutor::stop_requested` 로 다시 확인한다. 참이면 남은 Ready task 를 보내지 않고 tick 을 끝낸다. Custom dispatch 하나는 메인 스레드의 응답을 최대 5초(`HOST_DISPATCH_TIMEOUT`) 기다리므로, tick 끝에서만 정지를 보면 정지가 Ready task 수 × 5초만큼 늦어진다. `HostExecutor` 는 `RunnerControl` 의 정지 표시와 scope 정지 표시를 읽는다. 이미 시작한 dispatch 하나는 그 상한 안에 끝난다.

tick 머리의 `TaskStore::list` 가 실패하면 **빈 목록으로 흡수하지 않고 로그를 남긴다.** `tick` 은 넘겨받은 task 슬라이스만 순회하므로(terminal 흡수 · Running poll · Ready dispatch 전부) 빈 목록으로 진행하는 것과 이번 tick 을 건너뛰는 것의 동작은 같다 — permit 회수도 snapshot 에서 terminal 로 바뀐 task 를 봤을 때만 일어난다. 그래서 흐름은 종전대로 빈 snapshot 으로 돌리고(다음 tick 에 회복되면 밀린 전이를 한꺼번에 흡수한다) 관측 가능성만 더한다: 첫 실패는 `warn`, 연속 6회(약 3초)째부터는 `error` 로 올리고 그 뒤로는 약 60초 주기로만 반복한다. 조회가 회복되면 `info` 로 연속 실패 횟수와 함께 남긴다. `error` 인 이유는 이 상태가 지속되면 workflow 는 정지해 있는데 `task_list` 응답의 `ready_count`/`running_count` 는 여전히 진행 중으로 보이기 때문이다.

`agent.task_run`(start/stop/status)은 `METHOD_TABLE` 에서 plugin 이 토큰 없이 부를 수 있게 열려 있다(Agent 는 `AgentManage` 권한) — 호스트가 재시작 시 runner 를 자동으로 켜지 않으므로(아래 "재시작 계약"), plugin 이 runner 를 스스로 되살릴 수단이 필요하기 때문이다. `task_set_result` 는 `local_only()` 로 등재돼 있다 — 러너가 Custom task 의 생명주기를 단독 소유하므로 plugin 이 같은 task 를 별도로 전이시키면 쓰기 주체가 둘이 되어 러너의 완료 판정과 경합한다. plugin 은 완료 판정 전략 선언(아래 "완료 판정 전략 레지스트리")으로 우회한다.

## workflow workspace

호스트마다 workflow workspace 가 하나 있고 모든 task 는 그 workspace 에서 돈다: `run` 의 프로세스, `agent` 가 여는 새 세션의 surface, `custom` 이 호스트의 workspace 를 필요로 하는 자리가 모두 그 workspace 다. 다른 머신이 맡긴 task 도 맡은 머신의 workflow workspace 에서 돈다.

- 제출(`agent.task_create`·`agent.task_graph_submit`·`agent.workflow_submit`·`agent.workflow_run`)은 workspace 를 지정하지 않는다. 요청에 `workspace_id` 가 있으면 `-32602` 로 거절하고, 정의의 명령 안에 적은 `workspace_id` 도 모르는 필드로 거절한다. `custom` 의 `params` 는 IPC 메서드의 인자이므로 그 안의 workspace 는 그대로 전달된다.
- 저장된 task 의 `workspace_id` 는 제출을 받은 때의 workflow workspace id 다. `task-graph`·`task-purge`·`task-reduce` 는 `--workspace` 를 생략하면 지금의 workflow workspace 를 쓴다. `task-list`·`workflow-list` 의 `--workspace` 는 목록을 거르는 값으로 남는다.
- 그 workspace 는 닫을 수 없고(`workspace.close` 거절) 다른 창으로 옮길 수 없다. 안의 탭과 surface 는 닫을 수 있다. 목록 명령(`tasty list workspaces`, `tasty list tree`)은 그 줄에 `[workflow]` 를 붙이고, IPC `workspace.list` 의 그 줄에는 `workflow: true` 가 있다.
- 데스크톱 앱은 그 workspace 를 어느 창에도 두지 않고 디스플레이 0번으로 보관한다. [디스플레이 창 목록](../features/layout-persistence/index.md#workflow-workspace의-디스플레이)에서 열어 볼 수 있고, 그 창을 닫아도 workspace 와 그 안의 터미널은 남는다. 안의 surface 를 모두 닫으면 새 workspace 로 채운다(id 가 바뀐다).
- headless 는 다른 workspace 와 같은 engine 에 그 workspace 를 두고, 그 id 를 호스트 범위 메모리의 `tasty.workflow.workspace` 에 적는다. 다시 시작한 뒤 그 id 의 workspace 가 복원돼 있으면 그대로 쓰고, 없으면 이름이 `Workflow` 인 workspace 를 새로 만든다. 마지막 surface 가 닫혀 workspace 가 없어져도 새로 만든다.
- 그 workspace 가 없는 동안(시작 직후, 안의 마지막 surface 가 닫힌 뒤 새로 만들어지기 전, 만들기에 실패한 뒤)의 제출은 닫힌 id 를 쓰지 않고 `the workflow workspace of this host is not ready` 로 거절한다. 만들기나 열기가 한 번 실패하면 되풀이하지 않고, 이렇게 거절된 제출이 있을 때마다 한 번 더 시도한다(headless 의 `workspace.create`, 데스크톱 앱의 디스플레이 0번 열기 모두 같다). 거절된 제출은 다시 내야 한다.
- 호스트가 저절로 만드는 그 workspace 의 첫 터미널에는 `general.startup_command` 를 보내지 않는다. 사용자가 그 workspace 안에서 연 터미널은 열 때 다른 터미널과 같이 받는다. 다시 시작해 복원하는 터미널은 누가 열었든 받지 않는다.
- 러너를 켜면(`task-run --action start`) 지금의 workflow workspace 는 task 기록이 없어도 러너 스레드를 갖는다. 켜는 일은 요청을 받은 자리에서 끝나므로 켜는 요청과 겹친 첫 제출도 실행되고, 답이 오기 전에 온 stop 은 그대로 꺼진 상태로 남는다.
- `general.restore_layout` 이 꺼져 있으면 다시 시작할 때 그 workspace 는 내용 없이 새로 생긴다.

## 재시작 계약

**자동 시작은 하지 않는다.** 호스트 재시작 후 러너는 꺼져 있다 — `agent.task_run --action start` 로 수동(또는 plugin) 재개해야 한다. 대신 다음 두 가지를 보장한다:

1. **재시작 후 정리는 부팅 시 1회, runner 없이도 수행한다.** `purge_stale_agent_state_on_boot`(`TaskService`, `crates/tasty-task-runtime/src/service.rs`)가 headless(`src/boot.rs`, host IPC injector 등록 + `CoreState` 확보 직후)와 GUI(`src/app/startup/boot_machine/work.rs` 의 `advance`, 첫 engine 을 만든 뒤 IPC 서버를 시작하기 전) 양쪽 부팅 경로에서 호출된다. 지금 있는 workspace 와 저장된 task·handle 이 지정한 workspace 전체(지금 없는 workspace 포함, `runner_thread::designated_workspaces`)에 대해 아래 "호스트 재시작 후 정리 + 핸들 영속" 절의 두 정리(`purge_stale_holders`/`reload_handles`)를 수행한 뒤 Waiting task 전체의 readiness 를 다시 평가하고(`TaskStore::resettle_waiting` — 완료 쓰기 뒤 하류 반영 전에 멈췄거나 그래프 레코드를 쓴 뒤 readiness 반영 전에 멈춘 task 를 마무리한다. 이미 맞는 상태면 바꾸지 않는다), `reload_handles` 가 되살린 handle 목록은 버린다(이 시점엔 그걸 넘겨받아 poll 할 runner 가 없다 — 다음 수동 start 가 다시 reload 한다). task 가 없는 workspace 는 각 정화 함수가 candidates 없음으로 조기 반환하므로 실질적으로 no-op 이다. 여러 번 호출해도 안전(idempotent): `alive` 분류는 부수효과가 없고, `dead`/`stale`/`precise` 분류는 이미 정리된 뒤엔 대상이 남지 않는다.
2. **정지 상태는 조회로 드러난다.** `task_run --action status`(호스트 전체) 뿐 아니라 `task_list`/`task_graph` 응답에도 `runner: { running, crashed, state, ready_count, running_count, store_error, list_failures }` 를 동반한다 — runner 가 꺼져 있어도(`running: false`) `ready_count`/`running_count` 는 store 를 직접 조회한 실제 값이라, "비-terminal task 는 있는데 아무도 안 돌리고 있다"가 이 응답만으로 드러난다. **그 조회 자체가 실패하면 두 카운트는 `null`** 이고 `store_error` 가 이유를 싣는다 — 0 을 돌려주면 "task 가 없다" 와 값이 같아져 이 계약이 거짓이 된다. 러너는 살아 있는데 계속 못 읽는 상태는 `list_failures`(연속 실패 횟수)로 드러난다: `running: true` 이면서 이 값이 크면 workflow 는 정지 상태다. `task_get` 응답은 task 가 `AwaitExternal` handle 로 외부 신호를 기다리는 중이면 `awaiting_external: { wait_key, deadline_ms }` 를 함께 실어 "그냥 running" 과 구분한다(`AwaitExternal` 의 poll 은 계약상 항상 Active 라 state 만으로는 대기 이유를 알 수 없다). CLI(`tasty agent task-{list,get,run}`)는 이 값들을 사람이 바로 읽는 텍스트로 렌더한다(`crates/tasty-cli/src/format.rs`) — runner 가 멈춰 있고 대기 중인 task 가 있으면 재개 커맨드까지 안내 문구로 보여준다.

`hook_task_waits`(hook_id → task_id 매핑)는 **비영속**(프로세스 메모리 전용)이다 — 재시작하면 사라진다. hook ID 는 재시작 뒤 다시 발급될 수 있으므로 재시작 후 `AwaitExternal` task 는 **훅으로는 깨어나지 않고**, 그 handle 에 실린 `deadline_ms`(위 참조)로 마감된다.

- reload 시점에 이미 만료된 handle 은 즉시 `Failed`(`host restart: push completion strategy deadline already expired`)다.
- 아직 만료되지 않은 handle 은 복원하면서 저장된 기한을 `HookTaskWaits::register_restored` 로 같은 공유 대기에 다시 건다. 이 항목은 hook ID 로 찾을 수 없고 기한으로만 회수된다. 기한이 지나면 재시작 없는 경로와 같은 `expire_overdue_hook_waits` 가 `push completion strategy timed out waiting for external report` 실패를 `complete_task` 로 기록한다. 그래서 `task-await` 대기자를 깨우고 하류 readiness 를 다시 평가하는 경로도 같다.
- 회수는 공유 대기의 락 안에서 항목을 제거하므로 여러 workspace 러너가 같은 항목을 두 번 종결하지 않는다. 부팅 정리와 수동 start 가 둘 다 reload 해도 같은 task 의 기한은 하나로 남는다. 같은 task 를 기다리는 hook 매핑이 아직 있으면(프로세스 재시작 없이 러너만 다시 시작한 경우) 그 매핑이 만료를 맡으므로 따로 걸지 않고, 새 회차가 hook 을 걸면 이전 회차의 복원 기한은 지운다.
- 기한 전에 외부 상태 변경으로 task 가 끝났거나 다른 회차로 넘어갔으면, 회수 시 task 가 그 회차로 `Running` 인지 확인해 시간 초과를 기록하지 않는다. 그 확인을 위해 task 를 읽지 못했거나, 다시 내면 기록될 수 있는 저장 오류(저장소 한도 초과 포함)로 시간 초과를 기록하지 못하면 대기를 되돌려 다음 검사에서 다시 한다. 회차가 바뀌었거나 task 가 없어 보고가 거절된 경우와, 다시 내도 기록되지 않는 오류(값이 저장 한도를 넘는 등)는 되돌리지 않는다(`hook_wait::timeout_may_be_recorded_later`).
- 기한 검사는 hook 대기와 마찬가지로 실행 중인 러너(어느 workspace 든)의 tick 이 한다. 부팅 정리 뒤 러너가 하나도 시작되지 않았으면 기한이 지나도 task 는 `running` 으로 남고, 첫 러너가 시작되면 그 첫 tick 에서 시간 초과 실패로 끝난다. 러너가 꺼져 있다는 사실은 위 2번의 `runner` 조회로 드러난다.

### 자동 GC

`purge_stale_agent_state_on_boot`(`crates/tasty-task-runtime/src/runner_thread.rs`)의 같은 루프 안에서, 위 두 정리 직후 `gc_stale_tasks(ctx, workspace_id)` 가 한 번 더 돈다(지정한 workspace 가 지금 없는 task 도 대상이다) — task 삭제 경로(`agent.task_delete`/`agent.task_purge`, `crates/tasty-agent/src/task/store/sweep.rs::{delete_checked,plan_sweep,apply_sweep_plan}`)와 정확히 같은 참조 안전 로직을 태우는 자동 스윕이다.

- **임계값**: `AGENT_TASK_GC_MIN_AGE_MS`(`runner_thread/task_gc.rs`, 잠정 7일) — 상태와 무관하게 `now - 기준시각 >= 임계값` 인 task 가 후보. 기준시각은 terminal task 는 `finished_at`, 그 외(`waiting`/`ready`)는 `created_at`. 값 자체는 provisional — 실사용 데이터가 쌓이면 재검토 대상.
- **상태를 terminal 로 제한하지 않는 이유**: 방치된 `waiting` task(예: 입력이 끝나지 않는 `Reduce`)를 terminal-only 로 제약하면 영원히 못 지우고, 그게 참조로 자기 입력들을 붙잡아 그 입력들도 영영 GC 대상에서 빠진다. `running` 은 `plan_sweep` 이 항상 후보에서 제외하므로 별도 처리가 필요 없다. handle 이 남은 task(종료 확인 중)도 `keep` 으로 넘겨 제외한다.
- **`PutOpts.expires_at` 류의 memory 자체 TTL 은 쓰지 않는다** — TTL 만료는 참조 무결성·상태 검사를 완전히 우회한 채 그냥 지워버려, dangling 참조·자원 누수를 다시 끌어들이기 때문이다. 항상 `plan_sweep`(순수 함수, 후보 선정) → `apply_sweep_plan`(실제 삭제) 을 거치고, 실제로 지워진 task 마다 `tasty.agent.handle.<id>`/`tasty.agent.run_result.<id>` side-key 도 `evict_task_side_keys` 로 정리한다.
- [task 실행 요청](#task-실행-요청)의 실행 기록은 종결된 지 임계값을 넘은 것만, 요청 키 색인과 한 묶음으로 지운다(`TaskStore::delete_old_runs`). 풀 요소나 handle 을 쥔 실행은 남기고, 배정 표를 읽지 못하는 동안에는 지우지 않는다.
- workflow 실행의 task 는 실행 단위로만 지운다. 실행이 끝났고 그 task 가 모두 임계값을 넘었고 정리 중이 아니며 실행 밖에서 참조하지 않을 때 task·job 기록·실행 기록을 함께 지우고, 아니면 실행 전체를 남긴다([workflow 실행](#workflow-실행)).
- `plan_sweep` 은 fixed-point 로 "후보 집합 밖에서 참조되는 task"만 반복 제외한다 — 즉 서로를 참조하는 방치 task 끼리는(예: `waiting` `Reduce`(X)가 그 input(Y)을 참조) 후보 집합 안에서 함께 드레인되고, 후보 밖의 살아있는 task 가 참조하는 대상만 보존(`retained`)된다.

## host→plugin 동기 IPC (`HostIpcInjector`)

runner thread 는 `PluginManager` 를 소유하지 않아 직접 못 부른다. 소유자는 언제나 한 스레드다. 평소에는 메인 스레드이고, 창 스레드가 네이티브 이벤트나 화면 제출을 기다리는 동안에는 세션 스레드가 넘겨받는다([멀티 윈도우](../architecture/multi-window.md)). injector 경유: `IpcCommand`+`sync_channel(1)` 을 App IPC 큐에 push → waker 로 App 깨움 → tick 의 routing 이 plugin 에 forward → 응답이 sync_channel 회신 → runner 의 `recv_timeout(5s)`. `AppServices::set_host_ipc_injector`(`src/app/services.rs`)가 부팅 때 1회 등록(`src/boot.rs` headless + `src/app/startup/boot_machine.rs` gui 양쪽).

주입은 IPC 서버와 **같은 큐 개수·바이트 제한**을 거친다. 큐에 든 호스트 주입 명령이 이미 상한만큼이거나(메인 루프가 서 있는 동안 시간 초과로 돌아간 호출이 남긴 명령이 쌓인 경우) 큐의 바이트 합이 넘치면, 명령은 큐에 들어가지 않고 `InjectError::Refused` 로 즉시 돌아온다 — `InjectError::nothing_ran()` 이 참이라 실행되지 않았음을 알 수 있고, 시간 초과(결과 불명)와 갈린다. runner 의 `dispatch_plugin` 은 그 오류를 문자열(문구에 "nothing ran")로 task 결과에 올리고 다시 걸지 않는다(만료·시간 초과의 처리는 위 "호스트 응답 지연"). 상한 값과 근거는 [IPC 서버](../architecture/ipc-server.md). 주입은 제 대기 상한(5 s)을 명령의 기한으로도 싣는다 — 상한까지 큐에서 못 나간 명령은 나중에도 실행되지 않고 `InjectError::Expired`(문구 `… while still queued (nothing ran)`)로 돌아오며, 상한 전에 시작된 명령만 `InjectError::Timeout`(결과 불명)이다. 근거는 [IPC 서버](../architecture/ipc-server.md).

## 동기화 primitive 통합

| primitive | 통합 위치 | 결합 |
|-----------|----------|------|
| 자원 풀 | RunnerLoop dispatch | 계약의 `pool_element` 타입 입력 필드. 필드마다 요소 하나가 task 에 이어져야 실행한다(아래 "자원 풀") |
| `Barrier` | dispatch/poll | `WaitBarrier { name }` task(workflow 안 명시 gate) |
| `RateLimit` | IPC dispatcher 미들웨어 | `(agent, "ipc_calls")` 호출당 1 차감 |
| 장비 예산 | RunnerLoop dispatch | `task.metadata.resources = { cpu?, memory?, limits? }`. 풀 요소와 함께 한꺼번에 차지한다. `limits` 는 이름 붙인 한도다(아래 "장비 예산") |

### dispatch 게이트 (자원 풀 · 장비 예산)

러너는 task 의 조건을 한 번의 dispatch 시도에서 한꺼번에 차지한다(`claim_resources`,
`runner_host/elements.rs`). 조건은 요소 입력 필드(`pool_element` 타입)마다의 풀 요소, 이름 붙인 한도, 장비
예산이다. 하나라도 바로 받지 못하면 task 의 대기 정책(`metadata.on_unavailable`, 아래 "장비 예산")대로
기다리거나 실패하고, 기다리는 동안에는 새로 받은 요소도 예약도 쥐지 않는다. 없어진 표기(`metadata.lease`·
`metadata.semaphore`·`metadata.holder`)를 쓴 채 저장돼 있던 task 는 여기서 제출 때와 같은 이유로 실패한다. 순서는
다음과 같다.

1. 앞 task 의 요소와 터미널이 받아 둔 요소를 그 task 로 잇는다. 이미 배정된 요소의 주인을 바꾸는 연결이라
   풀의 빈 요소를 차지하지 않는다. 앞 task 가 아직 끝나지 않았으면 다음 tick 에 다시 본다. 주인 바꾸기를 배정
   표 파일에 쓰지 못했으면 요소는 앞 주인에게 그대로 있고, task 는 대기 정책을 따른다: `"wait"` 와 `wait_ms` 는
   기다렸다가 쓸 수 있게 되면 넘겨받고, `"fail"` 은 실패한다.
2. `take` 로 받을 풀의 정의를 읽는다. 정의가 없거나 잘못됐으면 예산을 보기 전에 task 가 실패한다. 예산이
   모자라 기다리는 것이 잘못 적은 풀 이름을 가리지 않는다.
3. 예산과 이름 붙인 한도를 승인받는다. 모자라면 풀에서 아무것도 받지 않고 기다린다. 다른 요청이 그 풀의
   목록을 읽거나 고르는 중이면(풀 하나에서 한 번에 하나만 한다) 승인받지 않고 다음 tick 에 다시 본다. 차례를
   얻지 못한 것은 빈 요소가 없는 것이 아니므로 `"fail"` 인 task 도 실패시키지 않고 미룬다. `"fail"` 은 차례를
   얻어 목록을 본 뒤 실제로 빈 요소가 없을 때만 실패한다. `wait_ms` 는 차례를 얻지 못한 시간도 세고, 그 시간이
   지나면 실패한다. 배정 표 파일을 읽지 못하는 동안에도 승인받지 않는다(이때는 대기 정책을 그대로 따른다).
4. 승인받은 그 시도에서 `take` 요소를 풀에서 받는다. 받지 못하면 승인받은 예약을 대기 항목으로 되돌린다
   (`runner_yield`, 최초 대기 시각은 그대로이고 연속 실패 수가 1 는다). 풀린 몫은 기다리던 다른 요청이 받는다.
   그 사이 다른 요청이 풀을 읽기 시작했으면 차례를 기다리지 않고 예약을 되돌린 뒤(`acquire_now`) 3번처럼
   미룬다. 풀이 스크립트를 실행하든 아니든 같다. 정의는 받을 때 다시 읽으므로, 고정 목록이던 풀이 그 사이
   스크립트를 실행하는 풀로 바뀌었거나 앞 정의의 스크립트가 아직 차례를 쥐고 있을 수 있기 때문이다. 예약을 쥔
   러너는 다른 요청의 스크립트를 기다리지 않는다. 이 task 의 풀 스크립트가 실제로 도는 동안에는 차지하는
   중이므로 예약을 유지하고, 빈 요소가 없다는 답이 오면 되돌린다.

회차를 시작하지 못하고 Ready 로 남는 경우(Custom 요청이 큐에서 만료)에는 이번 시도에 풀에서 새로 받은 요소와
예약을 돌려주고 다음 tick 에 다시 얻는다. 넘겨받은 요소는 그 task 의 것이라 그대로 둔다.

한계가 둘 있다. 풀 스크립트(`read`·`create`·`update`)가 도는 동안에는 예산과 한도의 예약을 쥐고 있으므로, 그
시간만큼 다른 task 가 그 몫을 받지 못한다. 상한은 스크립트의 `timeout_ms` 다. 그리고 `take` 필드가 여럿인 task 는
풀을 차례로 받으므로, 앞의 풀이 `create`·`delete` 를 등록했고 뒤의 풀에 빈 요소가 없으면 앞 풀의 요소를 만들었다가
돌려주며 지우는 일이 5초(`RETRY_AFTER`)마다나 뒤 풀이 바뀔 때마다 되풀이된다.

빈 요소가 없다고 확인한 풀은 반납이나 문제 표시 해제가 있거나 5초(`RETRY_AFTER`)가 지날 때까지 다시 묻지
않고, 그동안 예산도 승인받지 않는다. 이미 이어진 요소(앞 task 에서 넘겨받은 것, 자동 재시도 앞 회차의 것)는
task 가 기다리는 동안에도 그 task 의 것이다. task 가 끝나면 요소를 뒤 task 로 넘기거나 풀로 돌려주고 예약을
반환한다. 아래에서 **점유**는 task 에 이어진 풀 요소와 예산 예약을 함께 가리킨다.

실행 중인 Run·전처리·후처리가 밖에서 종결되면(취소 등) 그 프로세스 묶음을 끝내고, 끝난 것을 확인한 다음
tick 에 자원을 반납한다(`release_permit` → `stop_run`, `maintain`). 생사를 모르는 프로세스가 쥔 자원을
다른 task 에 넘기지 않기 위해서다. Run 묶음은 후처리와 같은 규칙이다. Unix 는 자식을 새 프로세스
그룹의 리더로 띄워 그룹 전체에 SIGKILL 을 보내고, Windows 는 자식을 job 에 넣어 job 을 끝낸다
(`runner_host/run_group.rs`). 후처리와 달리 Run 은 호스트가 다시 시작해도 계속 실행되므로 호스트
수명에 묶지 않고, Windows job 도 닫혀도 프로세스를 끝내지 않는다.

Run 의 끝과 취소 때 끝내는 범위는 다르다.

- **Run 의 끝**: 같은 호스트에서 시작한 Run 은 리더가 끝나고 stdout·stderr 가 모두 EOF 일 때 끝난다
  (watcher). 리더가 끝나도 그룹 구성원이 출력을 쥐고 있으면 Run 은 Running 이고 점유도 유지한다.
  출력을 닫고 남은 구성원(`cmd >/dev/null 2>&1 &` 같은 데몬)은 Run 이 아니어서, Run 이 끝나면
  남아 있어도 점유를 반환한다. 데몬을 띄우는 명령이 점유를 끝없이 쥐지 않게 하는 계약이다.
- **취소 때 끝내는 범위**: Run 이 끝나기 전에 취소하면 리더가 이미 끝났어도 그룹 전체에 SIGKILL 을
  보내고, 리더가 끝나고 그룹이 빈 것(`kill(-pgid, 0)` 이 ESRCH)을 확인한 뒤에 반환한다. 리더가 끝난
  뒤의 그룹 신호는 이 호스트의 watcher 가 아직 출력을 기다리는 Run(`run_group::adopt` 부터 `forget`
  까지, 러너가 멈춰도 유지)과 끝난 것을 확인하지 못한 전처리·후처리에만, 리더의 PID 가 비어 있는 것을
  확인하고 보낸다. 그룹에 구성원이 남아 있는 동안 그 id 는 새 프로세스에
  쓰이지 않는다. 그래서 그 PID 에 시작 시각이 다른 프로세스가 있으면 그룹은 이미 빈 것으로 보고, 지금의 그룹에는
  신호를 보내지 않는다. 시작 시각을 조회할 권한이 없다는 답(Linux 의 EACCES·EPERM, Windows 의
  ERROR_ACCESS_DENIED)도 다른 프로세스가 그 PID 를 쓰는 것으로 본다. Windows 는 이 호스트가 시작했고 시작 시각을
  아는 Run 의 job 을 아직 쥐고 있으면, 리더가 끝났거나 그 PID 를 다른 프로세스가 쓰거나 리더를 읽지 못해도(권한
  거절 포함) job 종료를 요청한다. 쥐고 있는 job 핸들을 쓰므로 지금 그 PID 를 쓰는 프로세스에는 닿지 않는다.
- **리더를 읽지 못했을 때**: 권한 거절이 아닌 실패로 시작 시각을 읽지 못하면 Unix 에서는 신호를 보내지 않는다.
  Windows 는 위의 job 을 쥐고 있으면 바로 종료를 요청하고, 없으면 신호를 보내지 않는다. 종료 대기 중에는 점유와
  handle 을 유지한다. 끝낼 대상을 판정하지 못했으면 다음 확인(러너의 다음 tick, 기다리고 있는 정리의 다음 확인,
  다음 러너 시작)에서 다시 판정해, 종료 대상이 확인된 경우에만 신호를 보낸다. 이미 종료를 요청한 경우에는 러너의
  종료 대기와 저장된 handle 의 대기 루프에서 종료 여부를 확인한다. 러너가 지켜보던 Run 은 종료를 요청하기 전에
  watcher 가 이미 끝을 확인했으면 리더를 읽지 못해도 바로 반환한다.
- **끝낼 것이 없을 때**: 러너가 지켜보던 Run 은 바로 반환한다. 저장된 handle 로 하는 정리는 리더가 끝났어도
  Unix 는 그룹에 구성원이, Windows 는 재시작 뒤 다시 열어 끝낸 job 에 프로세스가 남아 있으면 점유를 남긴다.
  Windows 에서 이 호스트가 만든 job 은 남은 구성원을 확인하지 않는다.
- **재시작 뒤 넘겨받은 Run**: 출력을 볼 수 없어 리더의 끝을 Run 의 끝으로 본다. 리더가 살아 있을 때
  취소하면 같은 규칙으로 그룹 전체를 끝내고 그룹이 빈 뒤에 반환한다.
- **취소 직후의 재시도**: 러너가 취소를 보기 전에 재시도가 저장되면 task 는 이미 새 회차를 기다린다. 러너는
  기다리는 task 에 앞 회차의 handle 이 남아 있으면 앞 회차를 평소 취소처럼 놓는다. Run·전처리·후처리와 다른
  머신에 맡긴 실행은 끝난 것을 확인한 뒤에 새 회차를 시작한다. 응답을 기다리는 custom 요청과 agent 세션은
  확인할 프로세스가 없어 바로 놓고 새 회차를 시작한다. 그 요청이나 세션의 일은 아직 이어지고 있을 수 있다.
- **전처리**: 러너가 취소를 보면 전처리 묶음을 끝내고, 리더를 회수하고 묶음이 빈 것을 확인한 tick 에 반환한다.
  리더를 회수한 뒤에도 구성원이 남았으면 Run 처럼 묶음에 다시 신호를 보낸다. 실패한 전처리의 점유도 같은 확인
  뒤에 반환한다. 저장하는 handle 의 `preprocess` 키에 전처리의 PID 와 시작 시각을 적어, 러너 밖의 정리(러너가
  멈추는 중이거나 꺼진 동안의 취소)와 재시작 뒤의 정리도 같은 확인을 한다.
- **후처리**: 취소하거나 시간 초과로 끝낸 후처리도 전처리처럼 리더를 회수하고 묶음이 빈 것을 확인한 tick 에
  반환한다. 구성원이 남았으면 묶음에 다시 신호를 보낸다. 시간 초과는 그때까지 보고하지 않아 task 는 Running 이고
  재시도도 시작하지 않는다. 스스로 끝난 후처리(종료 코드나 출력 검증으로 실패한 것 포함)는 남은 구성원을 기다리지
  않는다.
- **전처리·후처리의 묶음을 확인하지 못하는 경우**: Windows 는 전처리·후처리 job 에 남은 구성원을 확인하지 않는다.
  job 종료를 요청하고 직접 자식을 회수하면 끝난 것으로 본다. job 을 만들지 못했거나 자식을 넣지 못했으면 직접 자식만
  끝낸다. 시작 시각을 읽지 못한 전처리·후처리는 어느 OS 에서나 직접 자식의 회수로 판단한다. 그때는 남은 프로세스가
  자원을 쓰는 동안 다른 task 가 같은 점유를 얻을 수 있다.
- **전처리 뒤의 본 작업**: 전처리가 성공해도 본 작업을 시작하기 전에 저장된 task 를 다시 읽는다. 그 사이
  종결됐거나 회차가 바뀌었으면 시작하지 않고, 읽지 못했으면 다음 tick 에 다시 읽는다. 시작할 때는 읽기 전에
  시작하는 중이라고 표시하고 본 작업의 handle 을 저장한 뒤에 지운다. 러너 밖의 취소 정리는 이 표시가 있는 동안
  저장된 전처리 handle 만 보고 반환하지 않는다.
  전처리가 성공했으면 본 작업이 시작된 뒤에는 남은 구성원을 확인하지 않는다. 출력을 닫고 남은 구성원을 Run 으로
  보지 않는 위의 계약과 같은 성격이다. Linux 는 성공한 전처리의 그룹에 SIGKILL 을 보내지만 구성원이 끝난 것을
  기다리지 않고, macOS 는 리더를 먼저 회수하므로 그 신호도 보내지 않는다.
- **러너가 끝날 때**: 자기가 띄웠거나 앞 호스트에서 넘겨받은 전처리와 자기가 띄운 후처리를 끝내고 3초까지
  기다린 뒤, 종결된 task 에 남은 handle 을 한 번 정리해 점유를 반환한다. 3초는 프로세스를 기다리는 기한이다.
  기한이 지나면 다음 handle 의 정리를 시작하지 않지만, 이미 시작한 저장소 요청은 그보다 길어질 수 있다. 3초
  안에 끝나지 않은 프로세스의 handle, 기한 안에 정리하지 못한 handle, 취소 뒤 재시도까지 저장돼 종결 상태가
  아닌 task 의 앞 handle 은 점유와 함께 남고 다음 러너 시작이 정리한다. 실행 중인 회차의 점유는 놓지 않는다.
  시작하지 못해 점유를 돌려주는 중인 회차만 예외로, task 가 아직 Running 이어도 한 번 더 반환한다.
- **점유를 돌려주지 못했을 때**: 러너가 지켜보던 회차의 반환과 재시작 복원의 반환, 저장된 handle 로 하는
  정리(`settle::finalize` 와 러너 밖의 취소 정리)는 모두 점유를 먼저 반환하고 handle 을 지운다. task 를 읽지
  못했거나 반환을 저장하지 못하면 handle 을 남겨, 러너 tick 이나 다음 러너 시작이 다시 정리한다. 지켜보던
  러너는 돌려주지 못한 예산 예약을 tick 마다 한 번 다시 반환하고(`HostExecutor::retry_releases`), 모두
  돌려줄 때까지 그 task 의 새 회차를 시작하지 않는다. 시작하지 못해 실패할 task 도 그때까지 Running 으로 둔다.
  러너가 끝날 때도 한 번 더 반환한다. 재시작 때 이어 갈 수 없는 회차(`purge_stale_holders`)는 반환하지 못해도
  바로 실패로 끝내고, 저장된 handle 이 있으면 위와 같이 다시 정리한다. 러너가 tick 마다
  다시 하는 반환은 처음 실패할 때만 경고하고 이어지는 실패는 debug 로 남긴다. 러너 시작의 정리 단계
  (`purge_stale_holders`, reload)와 그 뒤의 첫 tick 은 실패를 따로 세므로, 한 번의 시작에서 같은 점유의 경고가
  단계마다 한 번씩 남을 수 있다. 풀 요소의 반납은 풀 관리자의 배정 표를 바꾸며 task 저장소에 쓰지 않는다.
  task 의 상태를 읽지 못해 정리하지 못한 요소는 그대로 남고, 다음 tick 의 재시도나 주기 점검(아래 "자원 풀")이
  정리한다.
- **요소 배정의 기록**: 요소의 배정은 풀 관리자가 task id 와 입력 필드 이름으로 기억하고
  `pools/.assignments.json` 에도 쓴다(`crates/tasty-task-runtime/src/pool/persist.rs`). handle 레코드에는 적지 않는다.
  호스트가 다시 떠도 task 의 배정은 그대로 남고, 러너는 task id 로 그 task 에 이어진 요소를 찾는다.

한계:

- 예산 예약의 반환을 저장하지 못한 채 러너가 끝나거나 호스트가 꺼지면, 다음 러너 시작은 저장된 handle 과
  Running task 로만 남은 예약을 찾는다. handle 을 저장하기 전에 반환이 실패했고 task 가 Running 이 아니면
  그 예약은 `budget-release` 로 풀 때까지 남는다.
- handle 을 저장하기 전에 호스트가 꺼진 회차는 재시작 정리(`purge_stale_holders`)가 host restart 실패로 끝내고
  요소를 풀로 돌려준다. 그 회차의 프로세스가 살아 있어도 요소는 다른 요청에 배정될 수 있다.
- 전처리 뒤의 본 작업을 띄우고 그 handle 을 저장하기 전에 호스트가 꺼지면, 저장된 것은 끝난 전처리의 handle 뿐이다.
  다음 정리는 남은 본 작업을 알지 못한 채 task 를 `unknown` 으로 끝내고 점유를 반환한다. 러너가 끝날 때까지
  그 handle 을 저장하지 못한 경우도 다음 러너 시작은 남은 본 작업을 알지 못한다. 다만 `unknown` 으로 끝내는 것은
  task 가 Running 일 때다. 이미 취소된 task 는 상태를 그대로 두고 handle 과 점유만 정리하며, 취소 뒤 재시도까지
  저장된 task 는 앞 handle 을 정리한 뒤 새 회차를 시작한다.
- 스스로 새 세션·그룹으로 옮긴 프로세스는 끝내는 대상에 들지 않는다. 그런 프로세스가 출력을 쥐고
  그룹이 비면 그룹 id 가 다시 쓰일 수 있는데(PID 가 한 바퀴 돈 뒤), 그 경우는 막지 않는다.
- Windows 는 시작 시각을 아는 Run 의 job 에 PID·시작 시각에서 정한 이름을 붙이고 job 핸들을 리더
  프로세스에도 넣어 둔다. 그래서 리더가 살아 있으면 Tasty 가 다시 시작한 뒤에도 그 job 을 열어
  끝내고, job 이 빈 것을 확인한 뒤에 반환한다. 끝내려고 연 프로세스의 시작 시각이 저장값과 다르면
  (리더가 끝나고 PID 가 다시 쓰였다) 아무것도 끝내지 않는다. job 을 열지 못하거나(이름을 붙이지 못한
  job) 그 이름의 job 에 저장한 프로세스가 없으면 그 job 은 건드리지 않고 직접 자식만 끝내며 리더의
  종료만 확인한다. 그때 손자 프로세스는 남을 수 있다. 시작 시각이 없는 레코드는 아래처럼 신호를
  보내지 않는다. job 에 넣기 전에 자식이 만든 프로세스는 어느 경우에도 대상에 들지 않는다.

끝낼 프로세스는 저장한 PID 와 프로세스 시작 시각으로 같은 프로세스임을 확인한 뒤에만 정한다
(`tasty_agent::platform::process_start`). Run·후처리 handle 레코드는 시작 시각을 `started_at` 키에
함께 저장한다. 시작 시각이 없는 레코드(이 키를 남기기 전에 만든 handle)는 같은 프로세스인지 알 수
없어 신호를 보내지 않고 이전처럼 점유만 반환한다. 이 키가 생기기 전 버전에서 시작해 업그레이드 뒤에도
살아 있는 Run 에만 생기는 한계다. 확인과 신호 사이에 리더가 끝나고 PID 가 다시
쓰이는 짧은 틈은 막지 않는다.

시작 시각은 Linux 가 `/proc/<pid>/stat` 의 22번째 필드(부팅 이후 clock tick), macOS 가
`sysctl(KERN_PROC_PID)` 의 `kp_proc.p_starttime`(마이크로초), Windows 가 `GetProcessTimes` 의 생성
시각에서 읽는다. macOS 의 `proc_pidinfo(PROC_PIDTBSDINFO)` 는 같은 값을 주지만 회수 전 종료
상태(좀비)와 다른 사용자의 프로세스에서 실패해 쓰지 않는다. 그러면 좀비 리더를 끝난 프로세스로
보게 되어 Linux 와 판정이 달라진다.

macOS 실 기기 측정(Darwin 27.0 arm64, 격리 debug GUI 인스턴스):

- 시작 시각은 살아 있는 프로세스에서 `ps -o lstart` 의 초와 일치했고 같은 PID 를 다시 읽어도 같았다.
  좀비와 root 프로세스도 읽었고, 회수한 PID 는 읽지 못했다.
- 아래 측정은 점유가 permit 1개짜리 동시 실행 제한이던 때의 것이다. 반환 시점을 정하는 경로는 지금의 풀
  요소와 같다.
- `sh -c 'sleep 300 & …; exit 0'` Run 에 permit 1개 제한을 걸고 취소했다. 리더가 끝나고 sleep 이
  출력을 쥔 상태에서 그룹 SIGKILL 을 보냈다(01:15:01.202). kqueue 로 잡은 sleep 종료는 .203 이었다. permit 은
  다음 tick 인 .707 에 반환됐고 기다리던 task 가 그 permit 을 얻었다.
- 리더가 살아 있는 Run(`sh -c 'sleep 300 & …; wait'`)은 호스트를 종료해도 남았다(부모가 launchd 로
  바뀐다). 다시 띄우고 러너를 시작한 뒤에도 permit 을 쥐고 있었다. 이 Run 을 취소하면 리더와 sleep 이 같은
  ms 에 끝났고, 그 뒤 tick 에 permit 이 반환됐다.
- 호스트가 꺼진 동안 저장한 `started_at` 을 1µs 바꿔 PID 재사용을 흉내 냈다. 부팅 정리는 그 handle 을 다른
  프로세스로 보았다. task 를 `unknown` 으로 끝내고 permit 을 반환했으며, 살아 있는 리더와 sleep 에는 신호를
  보내지 않았다.
- 좀비만 남은 그룹에 `kill(-pgid, 0)` 을 보내면 macOS 는 EPERM 을 돌려준다. 구현은 EPERM 을 구성원이 남은
  것으로 보므로, 회수되어 ESRCH 가 될 때까지 점유를 쥔다.

러너가 없을 때(러너를 멈췄거나 Tasty 재시작 뒤 아직 켜지 않음) 취소하면 `TaskService::task_cancel`
이 정리를 시작하고 기다리지 않고 응답한다(`settle_ended_tasks_in_background`). 별도 스레드가 취소한
task 와 함께 취소된 하류 중 handle 이 남은 task 의 프로세스 묶음을 끝내고, 종료를 확인하면 handle 을
지우고 그 task 가 쥔 풀 요소와 예산 예약을 반환한다. 확인하기 전까지 점유는 그대로 남아 다른
task 에 배정되지 않는다. IPC 는 앱의 처리 경로에서 차례로 처리되므로, SIGKILL 이 늦게 듣는
프로세스(D 상태 등)를 기다리느라 다른 IPC 를 막지 않게 하려는 것이다. 이 스레드는
`BACKGROUND_CONFIRM_WAIT`(10분)까지 기다리고, 넘으면 둘 다 남겨 러너에 맡긴다. 스레드가
끝없이 남지 않게 하는 상한이다.

취소 후 정리는 종결 알림의 최초 전달·UUID 확인 처리와 별개다. 다른 요청의 지연된 후속 처리가
알림을 먼저 전달하고 확인 처리했어도, 취소 후 확인 읽기는 현재 종결 task와 남은 handle에서 정리
의무를 확인한다. 알림 행이 없어도 정리를 시작하며 같은 사건을 다시 발행하지 않는다. 새 회차가
Running이면 정리 대상으로 삼지 않고, handle 삭제와 점유 반환은 기존 회차·프로세스 대조를 따른다.
알림 토큰은 강한 읽기에서 공유하고 정확 UUID의 확인 쓰기 성공 또는 순서가 보장된 부재 확인
뒤에 registry에서 회수한다. 지연된 읽기 결과는 이미 전달한 공유 토큰을 계속 보유해 같은 사건을
다시 발행하지 않는다. 실패·결과 불명 확인 쓰기는 재확인 전까지 토큰을 남기며, 이 수명 관리가
취소 후 정리의 실행 여부를 결정하지 않는다.
백그라운드 정리는 확인 읽기에서 함께 읽은 task revision·회차와 handle 전체를 보존한다.
프로세스에 신호를 보내기 전에 현재 task가 같은 종결 기록이고 handle도 그대로인지 확인하며,
신호는 캡처한 PID·시작 시각에만 보낸다. 종료 뒤에도 같은 task·handle인지 다시 확인한 단위 안에서
handle을 CAS 삭제하고 자기 점유를 반환한다. 그 사이 retry나 다른 정리가 기록을 바꿨으면 지연된
정리는 새 handle·프로세스·점유를 건드리지 않고, 남은 이전 handle은 기존 러너 정리가 확인한다.

reload(러너 시작·부팅 정리)의 NotRunning 정리는 같은 정리를 그 자리에서 하며
`KILL_CONFIRM_WAIT`(2초)까지 기다린다(`settle_ended_task`). 2초는 SIGKILL·job 종료와 회수에
충분하면서 부팅이 오래 멈추지 않을 만큼 짧게 정한 값이다. 러너가 있으면 다음 tick 이 종결을
흡수해 위의 러너 경로로 정리한다.

두 상한 안에 확인하지 못한 handle 은 러너가 tick 마다 다시 본다(`settle_unwatched_handles`). 대상은
러너가 넘겨받지 않았고 task 가 없거나 Running 이 아닌 handle 이다. 신호를 한 번 보내고 기다리지 않고
종료를 확인해, 확인한 tick 에 위와 같이 정리한다. 러너가 켜져 있는 동안은 점유가 다음 재시작까지
묶이지 않는다. 시작 시각이 없는 옛 레코드는 같은 프로세스인지 알 수 없어 기다리지 않고 정리한다.

이 정리들은 확인한 handle 의 회차 id·프로세스(PID·시작 시각)가 지울 때도 그대로일 때만 handle 을
지우고 점유를 반환한다(`settle::finalize`, 한 잠금 안). 그 사이 다른 정리가 지웠거나 다른 회차의
handle 이 들어왔으면 손대지 않는다. 그리고 task 에 이전 회차의 handle 이 남은 동안 러너는 그 task 의
새 회차(retry 로 다시 Ready 가 된 task)를 시작하지 않고 Ready 로 둔다(`HostExecutor::dispatch` 가
미룬다). 풀 요소는 회차가 아니라 task 에 이어져 있어서 새 회차는 앞 회차가 쥔 요소를 그대로 쓰게 되고,
끝나지 않은 옛 프로세스 묶음과 새 회차가 같은 요소를 함께 쓰게 되기 때문이다. 이렇게 기다리는 task 는
`task_get`·`task_list` 의 `phase` 가 `waiting_previous_attempt` 다.

handle 이 남은 Running 아닌 task(종료 확인 중)는 지우지 않는다. `task_delete` 는 그 task 나 cascade 로
함께 지울 참조자 중 하나라도 그렇다면 `-32602` 로 거절하고 이유(exit confirmation)를 싣는다.
`task_purge` 와 자동 GC 는 그런 task 를 Running 처럼 후보에서 빼고, purge 는 `skipped`·`skipped_count`
로 알린다(`TaskStore::plan_sweep` 의 `keep`). 지우면 handle 이 함께 지워져 확인 뒤 점유를 반환할
정리가 없어진다.

호스트가 다시 시작해도 task 에 이어진 요소의 배정은 배정 표 파일에서 되살아난다. 터미널이 받은 요소는
프로세스에 묶인 것만, 그 프로세스가 살아 있고(생사를 판정하지 못할 때 포함) 사용 시간이 남았을 때 남는다(아래
"자원 풀"의 "재시작").

### 자원 풀

풀은 이름 하나와 요소 목록이다. Tasty 는 자원이 무엇인지 모른다. 빈 요소를 고르고 요소의 주인을
기억하고 반납을 받을 뿐이고, 요소를 만들고·준비하고·치우는 일은 사용자가 풀에 등록한 스크립트가 한다.
정의 형식과 스크립트 입출력, CLI 는 [에이전트 협업](../features/agent-collaboration/index.md#자원-풀)에 있다.
여기서는 러너와 호스트의 동작을 적는다.

- **정의와 배정 표**: 정의는 머신 단위로 데이터 홈의 `pools/<이름>.json` 이고 요청 때마다 읽는다
  (`crates/tasty-agent/src/pool.rs`). 요소 목록의 정본은 읽기 스크립트의 출력(없으면 정의의 고정 목록)이고,
  풀 관리자(`PoolManager`, `crates/tasty-task-runtime/src/pool.rs`)는 배정만 가진다. 배정 표는 메모리에 두고,
  표에 반영할 변경을 저장할 때 `pools/.assignments.json` 에 쓴다(임시 파일에 쓴 뒤 이름을 바꾼다. 메모리만 바꾸고
  쓰지 않는 변화는 아래 3). 받는 중이거나 반납 뒤
  정리 중인 배정은 쓰지 않는다. 배정을 확정하는 일과 주인을 바꾸는 일은 각각 한 군데에서, 파일을 쓰는 차례를
  쥔 채 한다(`pool/owner.rs`). 배정 표 파일과 목록(`agent.pool_list`)의 관계는 다음 넷이다.
  1. 배정 표 파일이 정본이다. 호스트가 다시 뜨면 이 파일을 읽어 배정을 되살린다. task 의 배정은 그대로
     되살린다. 터미널의 배정은 프로세스를 적은 것만, 그 프로세스가 살아 있고 사용 시간이 남았을 때 되살린다
     (프로세스의 생사를 판정하지 못하면 살아 있는 것으로 본다). surface 만 적은 터미널의 배정과 접수 중의 임시
     주인은 되살리지 않는다(아래 "재시작").
  2. 새 주인과 받은 시각은 파일에 쓴 뒤에 목록과 답에 드러난다(확정, 주인 바꾸기). 터미널의 명시적
     반납(`agent.pool_release`)은 파일에 쓴 뒤에 성공을 답한다. 쓰지 못하면 실패를 답하고 요소는 앞 주인이 그대로
     쥔다. 쓰는 동안 그 주인의 surface 가 닫힌 경우만 다르다. 그 배정은 끝난 것이라 쓰지 못했어도 3 의 반납으로
     풀로 돌아간다(명시적 반납은 요소가 돌아갔으므로 성공을 답한다).
  3. 그 밖의 상태 변화에서는 목록이 메모리의 상태를 보이고, 배정 표에 반영할 변경이 있을 때 뒤의 쓰기가 파일을
     맞춘다. 호스트가 스스로 하는
     반납(주인의 프로세스 종료, 사용 시간 만료, surface 닫힘, task 나 접수가 받았다가 돌려주는 것, 끝난 task 의
     정리), 접수가 요소를 쥔 동안의 처리, 거절된 확정의 정리, 반납 뒤 정리의 진행과 끝이 여기에 든다. 그 쓰기가
     실패하면 터미널을 살피는 스레드(`agent-pool-reaper`)가 표를 다시 쓴다. 쓰기가 따르지 않는 변화도 있다.
     접수가 쥔 요소의 원래 surface 가 닫힌 것은 배정에 표시만 하고, 그 자리에서 반납할 다른 배정이 없으면 표를
     쓰지 않는다. 그 표시는 다음에 표를 쓸 때 파일에 반영된다. 그래서 목록이 잠시(다음 쓰기까지, 쓰기가 실패하면
     다시 쓸 때까지) 파일과 어긋날 수 있다. 파일에는 앞 주인의 배정이 적혀 있는데 목록은 그 요소를 주인 없는
     `preparing` 이나 `releasing` 으로, 정리를 마친 뒤에는 `free` 나 `fault` 로 보이거나 목록에서 뺀다.
  4. 그 어긋남 동안 호스트가 멈추면 다시 뜰 때 1 대로 파일을 따른다. 그래서 이미 풀린 것으로 보였던 배정이
     되살아날 수 있다(아래 "남은 한계"). 같은 요소가 두 주인에게 나가지는 않는다. 새 배정과 목록에 드러나는 확정된 새
     주인은 표 전체를 파일에 쓰는 데 성공한 뒤에만 생기고 그 쓰기는 풀린 배정을 함께 빼므로, 파일에 앞 주인이
     남아 있는 요소는 다른 주인에게 나간 적이 없다. 터미널의 요소를 접수 중의 임시 주인에게 옮기는 것만 파일을
     쓰지 않는데, 임시 주인은 목록에 드러나지 않는다.
  - 확정(`confirm`): 줄의 맨 앞인지 확인 → 기한·중단 확인 → 파일에 쓰기 → 기한·중단 다시 확인 → 메모리에
    드러내기 → 드러낸 그 값(요소·주인·`since_ms`)으로 답 만들기. 줄에 선 요청은 드러내는 그 차례까지 줄의
    자리를 지키므로, 뒤 요청은 앞 요청이 확정되거나 그만둔 뒤에야 풀을 본다. 쓰지 못했거나 쓰는 동안 기한이
    지났거나 중단됐으면 그 주인과 시각을 드러내지 않고, 요소는 반납된 것처럼 정리한다(정리하는 동안 목록에는
    주인 없는 `releasing` 으로 보인다). 파일에 먼저 적힌 것은 답하기
    전에, 쓰는 차례를 쥔 채로 지운다. 반납 뒤 정리(삭제 판정)가 끝나기를 기다리지 않으므로, 거절한 배정이 정리가
    도는 동안 파일에 남지 않는다(지우기 전에 호스트가 멈춘 경우는 아래 "남은 한계"). 지우는 쓰기가 실패하면 아래의 다시 쓰기가 맡는다. 사용
    시간(`for_ms`)은 드러내는 때부터 센다. 파일에는 쓰기 직전부터 센 시각이 먼저 적히므로, 먼저 그
    시각으로 드러내고, 다시 센 시각을 파일에 쓴 뒤에 메모리와 답을 그 시각으로 바꾼다. 쓰지 못하면 첫 쓰기의
    시각 그대로다. 그래서 목록과 답은 파일에 적힌 것보다 늦은 시각을 보이지 않는다. 더 늦은 시각을 보이면,
    호스트가 다시 뜬 뒤 파일의 시각에 요소가 풀려 보인 시간 안에 다른 요청에 나갈 수 있기 때문이다. 다시 센
    시각을 쓰는 동안에는 그 배정에 표시(`recounting`)를 하고, 터미널을 살피는 스레드(`reap`)는 표시가 있는
    배정을 건너뛴다. 메모리의 시각이 아직 첫 쓰기의 것이라, 그 시각으로 반납하면 다시 센 시각이 파일에 적히고도
    요소가 그보다 일찍 돌아가기 때문이다. 쓰기가 끝나면 표시를 지우고, 그 뒤로는 메모리의 시각(쓰지 못했으면
    첫 쓰기의 것)으로 본다.
  - 주인 바꾸기(`transfer_if`): 파일에 먼저 쓰고, 쓴 뒤에 새 주인을 드러낸다(터미널의 요소를 접수 중의 임시
    주인에게 옮기는 것은 파일을 쓰지 않는다). 쓰는 동안 요소는 앞 주인의
    것으로 보이고 반납과 다른 주인 바꾸기를 받지 않는다. 쓰지 못하면 앞 주인이 그대로 쥐고, 쓰지 못했다고
    답한다(쥐지 않은 요소라는 답과 구분된다). 쓰는 동안 앞 주인인 터미널의 surface 가 닫혔으면 그 배정은 끝난
    것이라 쓰지 못했을 때 풀로 돌려준다. task 에서 task 로 넘기는 것을 쓰지 못한 요소에는 표시를 해서, 앞
    task 의 요소를 한꺼번에 돌려주는 정리(`release_task`)가 건드리지 않게 한다. 터미널이 쥔 요소(임시 주인이
    터미널에게서 가져온 것 포함)는 그 터미널의 배정이 살아 있을 때만 옮긴다. surface 가 열려 있고, 프로세스가
    살아 있고, 사용 시간이 남아 있어야 한다. 만료된 배정은 1초마다 도는 스레드가 아직 반납하지 않았어도 쥔
    것으로 보지 않는다. 두 번 본다: 쓰기 전에, 그리고 임시 파일을 다 쓴 뒤 이름을 바꾸기 직전에. 볼 때마다
    시간이 걸리는 프로세스 조회를 먼저 모두 하고 사용 시간은 그 뒤에 읽은 한 시각으로 모두 본다(`first_lapsed`).
    그래서 요소 여럿을 옮길 때 뒤쪽 배정을 조회하는 동안 앞쪽 배정의 사용 시간이 다한 것을 놓치지 않는다. 쓰는 동안 그 터미널이
    끝났으면 이름을 바꾸지 않으므로 파일은 그대로이고 넘기지 않는다. 이름을 바꾼 뒤에는 다시 판정하지 않고,
    파일에 적힌 것을 사실로 한다. 그 뒤에 되돌리면, 되돌려 쓰기 전에 호스트가 멈췄을 때 파일에는 메모리가 거절한
    주인이 남기 때문이다. 그래서 이름을 바꾸는 그 순간에 끝난 배정만 넘긴 뒤에 끝난 것으로 다뤄진다. 접수가 확보한 요소 여럿은 한 번의 쓰기로 함께 옮긴다(`transfer_all`).
    하나라도 옮길 수 없거나 쓰지 못하면 하나도 옮기지 않는다. 임시 주인이 쥔 동안 원래 surface 가 닫힌 요소는 그 사실을 배정에
    적어 두고(`Origin::closed`), 그 뒤로는 task 로 옮기지도 그 터미널로 되돌리지도 않는다. 접수가 풀로
    돌려준다. 파일을 바꾸기 직전의 확인을 이미 지난 이전은 위와 같이 그대로 둔다.
  - 되돌리기(`revert`): 접수하지 못한 제출이 가져갔던 요소 가운데 원래 터미널의 배정이 살아 있는 것을 그
    터미널에게 돌려놓는다. 파일 쓰기에 기대지 않는다. 메모리를 먼저 되돌리고 파일을 맞춘다. 터미널로 돌아간
    배정은 그 터미널이 받았던 시각(`since_ms`)까지 되살아나므로 같은 배정이다. 처음 받을 때의 멱등 키로 다시
    물으면 그 배정으로 답한다. 터미널로 되돌렸으면 그 수명을 살피는 스레드(`agent-pool-reaper`)가 돌고 있는지
    확인하고 없으면 띄운다.
  적히지 않은 배정은 재시작 뒤 잊혀 같은 요소를 또 내주게 되므로 새 배정과 파일을 쓰는 주인 바꾸기는 쓰지 못하면 하지
  않는다. 반납과 되돌리기를 쓰지 못한 것은 경고를 남기고, 1초마다 도는 스레드(`agent-pool-reaper`)가 표를 다시
  쓴다. 표는 통째로 쓴다. 배정마다 앞의 것보다 큰 시각(`since_ms`)을 줘서, 같은 주인이 같은 요소를 다시 받은
  것도 다른 배정으로 가른다. task 저장소에는 배정을 적지 않는다.
- **주인**: 요소는 언제나 주인 하나에만 이어진다(`Owner`). 주인은 셋 가운데 하나다. task 의 요소 입력 필드
  하나(workspace·task id·필드 이름), 터미널(Tasty surface 이거나 PID 와 시작 시각으로 가리키는 프로세스),
  workflow 제출을 접수하는 동안의 임시 주인이다. 임시 주인의 배정은 계획이 저장된 뒤에 task 로 옮긴다. 그동안 파일에는,
  터미널이 쥐고 있던 요소면 그 터미널의 것으로 남기고(접수 중에 호스트가 멈추면, 그 배정이 파일에 남아 있을 때
  위 "정의와 배정 표"의 1 대로 그 터미널의 것으로 되살아난다) 새로 받은 요소면 적지 않는다. 그 터미널의 surface 가 닫힌 뒤에 쓰는 표에는 그 배정을 넣지 않는다. 주인은 반납을 거치지 않고 바꿀 수 있다(`transfer`·`take_from_terminal`).
- **저장소 본문 밖에서 바꾼다**: 배정 표에 반영할 변경은 배정 표 파일을 쓴다. task 저장소의 writer 본문은 다시
  실행될 수 있어 저장소 밖의 효과를 내지 않으므로([저장 계약](../design/systems/storage-contract.md#memorydb-실행기)),
  어떤 본문도 배정을 바꾸지 않는다. 끝난 task 의 요소를 정리하는 본문은 task 의 상태와 배정을 읽어 무엇을 할지만
  적고(`PoolOps`, `runner_host/pool_ops.rs`), 본문이 끝난 뒤에 호출자가 적힌 것을 실행한다
  (`RunnerContext::settling`). 본문이 다시 실행되면 앞 실행이 적은 것은 버린다. 적힌 일은 실행하는 때의 배정을
  보고 한다(그 주인이 그때 쥔 요소만 옮기거나 돌려준다). 판정과 실행이 나뉘므로 셋을 지킨다.
  - writer 가 본문의 결과를 확정했을 때만 실행한다. 확정하지 못했으면(저장 실패로 되돌려졌거나 결과를 모른다)
    본문이 함께 한 일(handle 삭제, 예산 반환)도 확정되지 않았으므로 요소를 건드리지 않고, 다음 정리나 주기
    점검이 다시 본다.
  - 판정한 때부터 실행을 마칠 때까지 그 task 에 표지를 세운다(`PoolManager::clearing_task`). 러너는 표지가 선
    task 를 시작하지 않고 다음 tick 으로 미룬다. 재시도된 task 는 앞 회차의 요소를 그대로 쓰므로(같은 배정이다),
    표지가 없으면 판정 뒤에 재시도된 task 가 요소를 쥐고 시작한 다음에 뒤늦은 반납이 그 요소를 풀로 돌려준다.
  - 요소를 넘긴 뒤에 받는 task 를 저장소에서 다시 본다(`settle_ended_receiver`). 넘길 곳을 정한 뒤에 그 task 가
    취소되거나 지워졌으면 그 task 의 정리는 요소가 오기 전에 지나갔으므로, 넘긴 쪽이 그 요소를 이어서 정리한다.
    러너가 그 task 의 회차를 시작하고 있는 중이면(시작 표시가 있다) 건드리지 않는다. 취소가 저장되기 전에 task 를
    읽고 프로세스를 띄웠으나 handle 을 아직 저장하지 못한 회차가 그 요소를 쓰고 있을 수 있다. 그 회차의 끝을
    처리하는 쪽이 정리한다.
  접수는 계획을 저장한 뒤에 요소를 task 로 옮긴다(아래 "workflow 제출의 접수"). 그래서 파일에 task 의 것으로 적힌
  요소는 언제나 저장된 task 의 것이다. 본문이 끝난 뒤 적힌 일을 하기 전에 호스트가 멈추면 요소는 끝난 task 에
  이어진 채 남고, 다시 뜬 뒤 러너의 주기 점검이 정리한다.
- **task 의 요소**: 러너는 dispatch 때 task 의 요소 입력 필드마다 요소가 이어졌는지 보고(`claim`,
  `runner_host/elements.rs`), 없으면 그 필드의 binding 대로 받는다. `take` 는 풀에서 새로 받는다. `from_input` 은
  그 실행의 입력 값이 `take` 면 새로 받고 `held` 면 터미널이 쥔 요소를 넘겨받는다. `from_task`(`read: "element"`)는
  앞 task 의 요소를 넘겨받는다. 새로 받는 것은 예산과 한도를 승인받은 시도에서만 받는다(위 "dispatch 게이트").
  새로 받을 것이 여럿이면 차례로 받고, 하나라도 받지 못하면 이번에 받은 것을 돌려준다. 이미 이어진 요소(넘겨받은 것, 앞 회차가 쥔 것)는 그대로 둔다. task 의 요청은 터미널 요청의
  줄에 서지 않고 다음 tick 에 다시 요청하므로 task 사이에는 순서를 보장하지 않는다.
- **넘기기와 반납**: task 가 끝난 것을 확인하면 그 task 의 요소를 정리한다(`settle_task_elements`,
  `runner_host/holdings.rs`). 누가 받는지는 정의의 연결만으로 정하고 앞 task 에는 표기하지 않는다. 성공한 task 의
  요소는, 그 필드를 `from_task`·`read: "element"` 로 받는 끝나지 않은 task 가 정확히 하나일 때 그 task 의 입력
  필드로 옮긴다. 옮기는 것을 배정 표 파일에 쓰지 못했으면 요소를 풀로 돌려주지 않고 끝난 task 에 이어 둔다.
  받는 task 가 dispatch 될 때 스스로 넘겨받거나 주기 점검이 다시 옮긴다. 저장된 handle 을 뒤늦게 정리하는
  길(`release_own_holdings`)을 포함해 어떤 정리도 이렇게 이어 둔 요소를 풀로 돌려주지 않는다. 받는 task 가
  끝났거나 없어져 넘길 곳이 없어진 뒤에야 돌려준다. 그 밖의 요소(받는 task 가 없는 것, 실패·취소된 task 의 것)는 풀로 돌려준다. 실패한 task 의
  요소는 실패가 확정될 때 돌려주고, 취소됐거나 결과 불명(`unknown`)으로 끝난 task 의 요소는 그 프로세스가 끝난
  것을 확인할 때까지 이어 두었다가 확인한 뒤에 돌려준다. 끝나지 않은 task 의 요소는 그대로 둔다. 자동
  재시도로 Ready 로 돌아간 task 가 여기에 들어, 다음 회차가 같은 요소를 쓴다. 받는 task 가 먼저 dispatch 되면
  스스로 넘겨받는다(`pull_passed`). 앞 task 가 끝나지 않았으면 다음 tick 에 다시 보고, 앞 task 가 성공하지
  않았거나 그 필드에 이어진 요소가 없으면 `pool: …` 로 실패한다. 앞 task 의 자리가 비어 있어도, 그 사이 끝난
  task 의 정리(종결 처리나 다른 러너의 주기 점검)가 받는 필드로 이미 옮겼으면 넘겨받은 것으로 본다. 넘겨받기를 배정 표 파일에 쓰지 못했으면
  요소는 앞 task 에 이어진 채로 있고, 받는 task 는 대기 정책을 따른다(`"wait"`·`wait_ms` 는 기다리고 `"fail"` 은
  실패한다). 게이트에서 실패해 실행하지 못한 task 는 쥔 요소를 모두
  돌려준다(`release_elements`).
- **제출 때의 검사**: 요소 타입은 object `input_schema` 의 최상위 필드에만 쓸 수 있고 optional·default·nullable 을
  붙일 수 없다. 요소 필드의 binding 은 `take`, `from_task`·`read: "element"`(필드 이름 하나짜리 `pointer`,
  `convert` 없음), `from_input`(`pointer`·`convert` 없음) 가운데 하나여야 한다. `from_task` 가 가리키는 task 에는 그
  이름의 요소 입력 필드가 있어야 한다. 없어진 계약 키 `pass` 는 모르는 필드로 거절한다. 요소 하나나 요소 타입 workflow 입력 하나를 두 task 가 받는 정의는
  거절한다(`shared_element`, `crates/tasty-agent/src/task/binding/pool.rs`). 요소 타입 workflow 입력의 값은
  `{"take": …}` 나 `{"held": {"pool", "id"}}` 여야 하고, 타입에 풀을 적었으면 같은 풀이어야 한다. job 의
  `result` 는 `read: "element"` 를 받지 않는다.
- **workflow 제출의 접수**: 정의에 요소 타입이 있으면 접수를 별도 스레드(`agent-pool-admission`)에서 한다
  (`admit_with_elements`, `src/adapters/ipc/handler/agent/workflow_run.rs`). `held` 로 준 요소는 접수와 함께
  터미널에서 그 task 로 옮기고, 터미널이 쥔 요소가 아니면 접수하지 않는다. 받을 수 있을 때만 받는 실행(다른
  머신이 맡긴 실행)의 `take` 요소도 접수 전에 받고, 받지 못하면 접수하지 않고 `busy` 로 답한다. 확보하는 동안
  요소는 임시 주인의 것이다. 계획을 저장하지 못하면 확보한 요소를 원래 터미널이나 풀로 되돌린다. 배정 표 파일을
  쓰지 못하는 동안에도 살아 있는 터미널의 요소는 그 터미널의 것으로 돌아가고 풀에 나오지 않는다. 원래 터미널이
  그 사이 사라졌으면(surface 가 닫혔거나 프로세스가 끝났거나 사용 시간이 다했다) 그 요소는 풀로
  돌려준다(`return_to_terminal`). 계획이 저장되면 그 뒤에, writer 본문 밖에서 요소를 task 로 옮긴다(`connect`).
  한 번의 쓰기로 모두 옮기거나 하나도 옮기지 않는다. 미리 확보한 요소가 없는 제출(요소를 모두 실행할 차례에
  받는 것)은 옮길 것이 없으므로 배정 표를 건드리지 않고 표지도 세우지 않는다. 배정 표를 쓸 수 없는 동안에도
  접수되고, 그 task 는 실행할 차례에 대기 정책대로 받는다. 계획이 저장된 때부터는 task 가 러너에게 보이므로,
  확보한 요소가 있는 접수는 계획을 저장하기 전에 그 workspace 에 표지를 세우고 접수를 마친 뒤에
  내린다(`PoolManager::admission_gate`). 표지가 서 있는 동안 러너는 그 workspace 의 task 를 시작하지 않고 다음
  tick 으로 미룬다(`dispatch`). 미룬 task 가 풀 스크립트를 기다리는 요청을 갖고 있으면 그 tick 에도 물은 것으로
  쳐서(`keep_element_job`) 요청이 버려지지 않게 한다. 러너는
  표지를 먼저 보고 그 뒤에 저장소와 이어진 요소를 읽는다. 표지가 없다고 본 뒤에 읽은 것은 접수가 끝난 뒤의
  상태다. 표지는 메모리에만 있다.
  요소를 옮기지 못하면(배정 표 파일을 쓰지 못했거나 그 사이 원래 터미널이 사라졌다) 그 실행은 접수하지 않는다.
  확보한 요소를 원래 터미널이나 풀로 되돌리고, 저장한 실행을 없던 것으로 한다(`TaskTx::workflow_withdraw`:
  task·job 레코드·실행 머리·활성화 레코드를 지우는 것과 접수할 때 잡은 예산 예약을 돌려주는 것이 원자 묶음
  하나다. 실행만 사라지고 실패로 끝나는 일이 없다). 표지가 서 있어 그 실행의 task 는 하나도 시작되지 않았다.
  러너는 저장소에 없는 실행의 task 를 시작하지 않는다. 답은 저장소의 실제 상태로 정한다(`withdraw`).
  - 지웠으면 그 이유를 담은 실패로 답한다. 받을 수 있을 때만 받는 실행에는 `busy` 와 이유다.
  - 지우는 요청이 실패했거나 결과를 모르면 그 실행이 저장돼 있는지 읽는다. 없으면 위와 같이 실패로 답한다.
    사라진 실행을 접수했다고 답하지 않는다. 있으면 그 실행은 접수된 것이므로 접수했다고 답하고 응답의
    `warnings` 에 요소를 잇지 못했다는 것과 지우지 못했다는 것을 싣는다. 요소는 이미 원래 주인(그 터미널의 배정이 끝났으면 풀)에게 돌아갔고, 그
    task 는 실행할 차례에 binding 대로 스스로 받는다(`held` 는 그 터미널에게서 넘겨받고 `take` 는 풀에서 받는다).
  - 저장돼 있는지도 읽지 못하면 접수했다고도 못했다고도 답하지 않고 그 저장 오류로 답한다.
  접수하는 동안 호스트가 멈추면 다시 뜬 호스트는 마지막으로 쓰인 배정 표를 따른다(위 "정의와 배정 표"의
  1·4). 요소를 task 로 옮기는 쓰기 전에 멈췄으면 파일에 그 task 의 배정은 없다. 터미널이 쥐고 있던 요소는 원래
  터미널의 배정이 파일에 남아 있을 때만 그 터미널의 것으로 되살아난다(되살리는 조건은 아래 "재시작"과 같다. 그
  사이 그 터미널의 surface 가 닫혔고 그것을 반영한 표가 쓰였으면 파일에 없다). 새로 받은 요소는 파일에 적히지
  않았으므로 빈 것이다(아래 "남은 한계"). 옮기는 쓰기를 마친 뒤에 멈췄으면, 접수의 답을 보내기 전이어도 그
  요소는 task 의 것으로 되살아난다. 그 밖의 `take` 요소는 실행할 차례에 받는다.
- **주기 점검**: 러너는 1초마다(`SWEEP_EVERY`) task 에 이어진 요소 가운데 러너가 쥐거나 지켜보지 않는 task 의
  것을 본다(`sweep_elements`). 종결된 지 5초(`SWEEP_AFTER_MS`)가 지났고 handle 이 남지 않은 task 의 요소를 위와
  같은 규칙으로 넘기거나 돌려주고, 실행했던 task 의 요소였으면 경고를 남긴다. 저장소에 없는 task 의 요소도
  돌려준다. 모두 위 "저장소 본문 밖에서 바꾼다"대로 본문이 끝난 뒤에 한다. 이 점검은 모든 workspace 의 배정을
  보므로, 다른 러너가 시작하는 중이거나 handle 을 아직 저장하지 못한 회차의 task 도 눈에 들어온다. 그런 task 는
  취소가 저장돼 있으면 저장소와 저장된 handle 만으로는 끝난 것으로 보이므로, 시작 표시(`is_starting`)가 선
  task 의 요소는 건드리지 않는다. 시작 표시는 러너를 가리지 않고 handle 을 저장할 때까지 서 있다.
- **스크립트를 실행하는 풀**: 풀 스크립트는 오래 걸릴 수 있어 러너 스레드에서 실행하지 않는다. 별도
  스레드(`agent-pool-acquire`)가 요청하고 러너는 tick 마다 결과가 왔는지만 본다. 그 사이 task 가 종결되거나
  지워져 러너가 더 묻지 않게 된 요청은 그만두고, 그 요청이 받은 요소와 유지하던 예약은 돌려준다. 러너가 결과를
  읽기 전에 사라진 요청이 받은 요소도 풀로 돌아간다(`ElementJob` 의 drop). 빈 요소가 없다는
  답을 받은 풀은 반납이나 문제 표시 해제가 있거나 5초(`RETRY_AFTER`)가 지날 때까지 다시 묻지 않는다.
  스크립트가 없는 풀(정의의 고정 목록)은 그 자리에서 받는다. 그 요청은 풀 스크립트를 실행하지 않기로 하고
  보낸다(`acquire_now` 의 `scripts: false`). 스크립트가 없다고 본 뒤에 정의가 스크립트를 쓰도록 바뀌었으면 풀
  관리자가 받을 때 읽은 그 정의를 보고 받지 않으며, 러너는 예약을 되돌리고 다음 tick 에 요청 스레드로 다시
  받는다. 그래서 러너 스레드는 정의가 언제 바뀌어도 풀 스크립트를 직접 실행하지 않는다. 풀 하나에서 목록 읽기와 고르기는 한 번에
  하나만 한다. 터미널의 요청과 반납 뒤 정리는 그 차례를 기다린다. task 의 요청은 어느 풀에서도 기다리지 않고
  다음 tick 에 다시 본다(위 "dispatch 게이트").
- **터미널의 요청**: `agent.pool_acquire` 는 작업 스레드에서 받고 응답은 그 뒤에 보낸다
  (`src/adapters/ipc/handler/agent/pool.rs`). 주인은 요청의 `owner` 가 적은 surface 나 프로세스이고 IPC 연결에는
  묶지 않으므로, 받은 명령이 끝난 뒤에도 요소는 그 터미널의 것이다. surface 는 열려 있어야 하고 프로세스는 시작
  시각을 읽을 수 있어야 한다. `wait` 요청은 도착한 순서로 줄을 서고, 줄에 기다리는 요청이 있는 동안 기다리지
  않는 터미널 요청은 받지 못한다. 줄의 맨 앞 요청은 배정이 확정될 때까지(풀 스크립트가 도는 동안 포함) 자리를
  지키고, 뒤 요청은 그 뒤에 풀을 본다. 줄에 선 뒤 작업 스레드를 띄우지 못한 요청은 줄에서 빠진다. `timeout_ms` 가
  지난 요청은 풀의 차례를 기다리던 중이어도 새 스크립트를 시작하지 않고 요소도 받지 않는다. 기한 전에 시작한
  스크립트가 기한 뒤에 성공해도, 배정 표 파일을 쓰는 동안 기한이 지나도 받지 않고 `timed_out` 으로 답하며, 그
  요소는 반납된 것처럼 정리한다. `requester` 로 적은
  프로세스가 끝나면 그 요청은 기다리기를 그만둔다. surface 가 닫히면 그 surface 에 묶인 배정을 반납하고, 그
  surface 가 받는 중인 요청(줄에서 기다리는 것, 스크립트가 도는 것)도 그만두게 한다(`surface_closed`). 그 요청이
  방금 받은 요소는 풀로 돌아간다. `for_ms` 를 준 배정은 응답에 실린 만료 시각(`owner.expires_at_ms`)을 따른다.
  세는 시점은 위 "정의와 배정 표"의 확정에 적었다. 줄에서 기다린 시간과 풀 스크립트가 돈 시간은 넣지 않는다. 프로세스가 끝났거나 `for_ms` 가 지난 배정은 1초마다 도는 스레드(`agent-pool-reaper`)가
  반납한다. 프로세스의 생사를 판정할 수 없으면 살아 있다고 본다. 같은 멱등 키로 다시 온 요청에는, 저장된 답이
  요소를 받았다는 것이면 그때의 배정이 지금도 살아 있을 때만 그 답을 돌려준다. 답에 실은 배정 시각(`since_ms`)과
  주인이 지금 배정과 같고 사용 시간이 남아 있어야 한다. 그 사이 반납됐거나 사용 시간이 다했거나(아직 거두기
  전이어도) task 로 넘어갔거나 같은 터미널이 그 요소를 다시 받았으면 `-32009` 로 답한다(`checked_replay`).
  `agent.pool_release` 는 터미널이 쥔 요소만 반납한다. task 에 이어진 요소는 task 가 끝나야 돌아온다. 반납의
  성공과 실패는 위 "정의와 배정 표"의 2 를 따른다(`release_terminal`). 응답과 오류 코드는
  [풀 메서드의 결과](../reference/api.md#풀-메서드의-결과)에 있다. 쓰는 동안 그 배정은 주인을 바꾸는
  중(`Moving`)이라 다른 반납과 주인 바꾸기를 받지 않는다. 마지막 배정을 반납해 쓸 표가 비는 때에는 파일이
  없다고 확인됐을 때만 쓰기를 건너뛴다. 파일이 있는지 볼 수 없으면(폴더에 들어갈 수 없는 경우 등) 전에 쓴 표가
  남아 있을 수 있으므로 쓰지 못한 것으로 한다(`write_unless`).
- **받지 못하는 경우**: 빈 요소가 없고 생성 스크립트가 없거나 `null` 을 내면 task 의 대기 정책(아래
  [장비 예산](#장비-예산)의 "대기 정책")대로 기다리거나 실패한다. 생성 스크립트의 거절은 기억하지 않아 요청마다
  다시 묻는다. 풀 정의가 없거나 읽을 수 없을 때, 생성·읽기 스크립트가 실패했을 때, 넘겨받을 요소가 없을 때는
  정책과 상관없이 task 가 `pool: <이유>` 로 실패한다. 갱신 스크립트가 실패한 요소는 문제 표시를 달고 배정에서
  빼며, 러너는 다른 빈 요소를 받는다. 있는 빈 요소가 모두 갱신에 실패하면 생성 스크립트가 있는 풀은 요소
  하나를 만들어 본다(요청마다 한 번). 만든 요소의 갱신도 실패하거나, 생성 스크립트가 없거나 `null` 을 내면 빈
  요소가 없다고 하지 않고 마지막 실패의 원인을 담아 실패한다(기다려도 풀리지 않는다). 대기 정책은 실제로 빈
  요소가 없을 때 쓴다. 다른 요청이 그 풀을 읽는 중이어서 차례를 얻지 못한 것은 빈 요소가 없는 것이 아니라서
  `"fail"` 인 task 도 미루고, `wait_ms` 만 그 시간을 센다. 배정 표 파일을 읽지 못하거나 주인 바꾸기를 쓰지 못하는
  동안에는 대기 정책을 그대로 따른다(`"fail"` 이면 실패한다). 문제 표시는 호스트
  메모리에만 있고 `pool-list` 에 이유와 함께 보이며 `pool-clear-fault` 나 호스트 재시작으로 풀린다.
- **반납 뒤 줄이기**: 삭제 스크립트가 있는 풀은 반납 때마다 별도 스레드(`agent-pool-settle`)가 요소 목록을 읽어
  `baseline` 을 넘는 만큼을 지운다(`shrink`). 지울 요소는 생성 스크립트로 나중에 만든 것부터 고르고, 그 가운데
  그때 비어 있는 것(방금 반납된 것 포함)만 지운다. 쓰이고 있는 것은 그것이 반납될 때 다시 본다. 삭제가 실패한
  요소에는 문제 표시를 단다. 생성한 순서는 배정 표 파일에 함께 쓴다. 정리가 끝날 때까지 반납된 요소의 상태는
  `releasing` 이다.
- **재시작**: 호스트가 다시 뜨면 부팅 정리(`purge_stale_agent_state_on_boot`)가 배정 표 파일을 읽는다
  (`PoolManager::watch_restored`). 러너를 켜지 않았고 풀 요청이 없어도 여기서 읽으므로, 되살린 터미널 배정의
  수명을 그때부터 살핀다. task 의 배정은 그대로 되살리고
  러너가 task id 로 찾는다. 끝난 task 의 것은 위 주기 점검이, 이어 갈 수 없는 Running 회차의 것은 아래
  `purge_stale_holders` 가 돌려준다. 터미널의 배정은 프로세스를 적은 것만, 그 프로세스가 살아 있고 사용 시간이
  남았을 때 되살리고(프로세스의 생사를 판정하지 못하면 살아 있는 것으로 본다), 되살렸으면 그 수명을 살피는 스레드(`agent-pool-reaper`)를 바로 띄운다. surface 만 적은
  배정은 돌려준다. 문제 표시는 되살리지 않는다. 파일이 있는데 읽거나 해석하지 못하면 누가 무엇을 쥐었는지 모르는
  것이므로, 읽을 수 있을 때까지 어느 풀에서도 배정하지 않고 그 파일을 덮어쓰지 않는다. 요청 때마다 다시 읽으며,
  파일을 고치거나 지우면 배정을 다시 한다.
- **남은 한계**: 배정 표 파일과 메모리는 한 번에 바뀌지 않는다. 다음 사이에 호스트가 멈추면 다시 뜬 뒤의
  상태가 답과 다를 수 있다.
  - 확정이 파일에 쓴 뒤 기한·중단을 다시 확인해 거절하기로 하고 그 배정을 파일에서 지우기 전에 멈춘 경우, 또는
    지우는 쓰기가 실패해 다시 쓰기 전에 멈춘 경우: 요청은 받지 못했다고 답을 들었거나 답을 듣지 못했는데, 다시
    뜬 뒤 그 배정이 그 터미널(프로세스를 적었고 위 "재시작"의 조건에 맞을 때)의 것으로 되살아난다. 그 터미널이 `pool-release` 로
    반납하거나, 프로세스가 끝나거나 사용 시간이 다하면 풀린다. 쓰기 전에 거절할지를 확정할 수는 없다. 기한과
    중단은 쓰는 동안에도 올 수 있고, 적지 않은 배정을 먼저 드러내면 재시작 뒤 같은 요소가 두 번 나간다.
  - 접수가 계획을 저장한 뒤 요소를 옮기기 전이나, 옮기지 못해 그 실행을 지우기 전에 멈춘 경우: 제출한 쪽은
    답을 받지 못했고, 실행은 저장된 채 남는다. 다시 뜬 뒤에 그 실행을 접수하지 못한 것으로 가릴 표시는 저장소에도
    파일에도 없다(저장 앞에 표시를 적으면 저장되지 않은 task 의 요소가 파일에 생긴다). 그 실행은 접수된 것으로
    남고, task 는 실행할 차례에 binding 대로 요소를 스스로 받는다. `held` 요소는 위 "정의와 배정 표"의 1 대로 되살아난 그
    터미널의 배정이 있으면 넘겨받고, 없으면 `pool: …` 로 실패한다.
  - 접수가 계획을 저장한 뒤 요소를 옮기거나 그 실행을 지우기 전에, 맡긴 머신이 멱등 키로 그 실행을 조회한
    경우(제출의 답을 잃고 다시 묻는 때다): 조회는 저장된 실행을 그대로 답하므로 맡긴 쪽은 접수된 실행으로 적고
    지켜본다. 그 뒤 요소를 잇지 못해 실행이 지워지면 맡긴 쪽에는 다른 머신에 다시 맡기는 대신 사라진 실행이 결과
    불명으로 남는다. 요소는 원래 주인(그 터미널의 배정이 끝났으면 풀)에게 돌아가 있다.
  - 끝난 task 의 정리 본문이 끝난 뒤 적힌 일을 하기 전에 멈춘 경우: 요소가 끝난 task 에 이어진 채 남는다. 러너의
    주기 점검이 정리하므로, 다시 뜬 뒤 러너가 하나도 돌지 않는 동안에는 그대로 남는다(다른 요청에 나가지
    않는다).
  - 목록이 파일보다 앞서 있는 동안(위 "정의와 배정 표"의 3) 멈춘 경우: 다시 뜬 호스트는 파일을 따른다. 풀린
    것으로 보였던 배정이 파일에 남아 있었으면, 프로세스를 적은 터미널의 배정은 그 프로세스가 살아 있고(생사를
    판정하지 못할 때 포함) 사용 시간이 남았을 때 그 프로세스의 것으로 되살아나고, 그 프로세스가 끝나거나 `pool-release` 로 반납하거나 사용
    시간이 다하면 풀린다. task 의 배정은 그 task 의 것으로 되살아난다. 끝난 task 의 것은 주기 점검이 다시
    돌려주고, 끝나지 않은 task 의 것은 그 task 가 쥔 채 실행할 차례에 이어진 요소로 쓴다. surface 만 적은
    터미널의 배정은 되살아나지 않는다. 같은 요소가 두 주인에게 나가지 않는다.
- **없어진 표기**: `metadata.lease`·`metadata.semaphore`·`metadata.holder` 는 제출·생성 때 이유와 함께 `-32602` 로
  거절한다(`check_pool_requests`). 잘못 적은 `metadata.on_unavailable` 도 같다. 인라인 fallback 의 metadata 도
  함께 본다. 이 표기를 쓴 채 이미 저장돼 있던 task 는 실행 차례에 같은 이유로 실패한다(`claim`).
- **다른 머신에 맡긴 task**: 제출 때 요소 입력을 두 머신에 나눈다(`crates/tasty-agent/src/task/workflow/placed.rs`).
  `take` 필드는 맡은 머신의 풀에서 받고 task 가 끝나면 그 머신의 풀로 돌아간다. 그런 필드를 같은 그래프의
  다른 task 가 `from_task`·`read: "element"` 로 받는 정의는 `…/bindings/<필드>` 위치로 거절한다. 그 밖의 요소 필드(앞 task 가 넘긴 것, workflow 입력)는 이 머신의 task 가 쥔 채 요소
  문서만 값으로 넘긴다. 고르는 머신은 후보마다 `agent.budget_list` 와 `agent.pool_list` 로 이름 붙인 한도와 풀을
  받을 수 있는지 묻는다(`Reach::offers`, `runner_host/network/machine.rs`). 한도나 풀을 정의하지 않았거나, 한도의
  전체 양이 요구보다 작거나, 풀의 정의나 요소 목록을 읽지 못하는 후보는 뺀다. 모든 후보가 그러면 기다리지 않고
  task 가 실패한다. 한도가 다 쓰였거나 빈 요소가 없고 생성 스크립트도 없는 후보는 이번에는 건너뛴다. 요소의
  배정은 고른 머신이 접수할 때 하고(위 "workflow 제출의 접수"), 그때 받지 못하면 `busy` 로 답해 고르는 쪽이 다른
  머신을 보거나 기다린다. 넘기는 요소 문서에 `same_machine: true` 가 있으면 후보는 이 머신뿐이다. 이 머신이 맞는
  라벨로 머신 목록에 없으면 task 가 바로 실패한다.

<a id="호스트-재시작-정화--핸들-영속"></a>

### 호스트 재시작 후 정리 + 핸들 영속

executor 의 `held_handles`·`held_budget` 는 in-memory only이라 재시작 시 비지만, 풀 배정 표 파일과 store 의 handle·예산 예약은 영속이라 leak 가능. `judge_at_start`(`crates/tasty-task-runtime/src/runner_thread.rs`)로 묶여 있고, **runner thread 없이도** 호출 가능하다 — 부팅 경로(위 "재시작 계약")와 `run_loop` 진입부(수동/plugin start) 양쪽이 이 함수 하나를 공유한다:

- `purge_stale_holders` — Running task 중 풀 요소를 입력으로 받는 것(`wants_elements`)의 요소와 예산 예약을 release 하고 task=Failed("host restart"). 돌려주지 못한 것이 있어도 실패로 끝낸다. 저장된 handle 이 있으면 남겨서 켜져 있는 러너의 tick(`settle::settle_unwatched_handles`)이나 다음 러너 시작이 그 handle 로 다시 돌려준다. handle 이 없으면 다시 돌려줄 근거가 없다(위 "dispatch 게이트"의 한계). 단 저장된 handle(지금 회차의 것)로 다시 감시할 task 는 건드리지 않는다(`runner_host/holdings.rs::handle_resumes`). 본 작업 중이면 `ShellProcess`, 후처리 실행을 시작한(`started`) 회차면 같은 실행 번호의 `PostprocessProcess` 다. 그 점유는 아래 reload 가 정한다. 후처리를 기다리는(`pending`, 재시도 대기 포함) 회차도 뺀다. 실행 중인 프로세스는 없지만 reload 가 예약대로 후처리를 실행하므로 점유를 쥔 채 이어 간다(그때 저장된 handle 은 직전 본 작업의 `ShellProcess` 나 직전 실행의 `PostprocessProcess` 다). 점유가 없는 같은 단계의 task 와 결과가 같다. 다른 머신에 맡긴 회차(`poll_method` 가 `machines.run` 인 `PolledDispatch`)도 뺀다. 그 실행은 이 호스트가 꺼진 동안에도 돌기 때문이다. 전처리 중이던 회차(`preprocess` 를 적은 `AwaitDispatchAnswer`)도 빼고, 아래 reload 가 전처리가 끝난 것을 확인한 뒤 반환한다. 예산 요구량이 있는 회차는 예산용 판정(`budget_judgement`)이 이어 간다고 보면(기한 안의 `AwaitExternal`, `PolledDispatch`, `BarrierPoll` 등) 뺀다. 정리 대상의 요소와 예약은 task id 로 찾아 반환한다(`release_own_holdings`).
- `reload_handles`(key `tasty.agent.handle.<task_id>`, 호스트 전체 scope) — `ShellProcess` 는 저장한 PID·시작 시각으로 같은 프로세스가 살아 있는지 검사(`process_start::is_same_process`, 시작 시각이 없는 옛 레코드는 PID 생존만 본다. alive 복원 / dead 는 영속 `run_result`로 저장된 결과를 반영, 없으면 `unknown`). 같은 호스트에서 러너만 멈췄다 켜면 이전 감시자가 출력 수집과 결과 저장을 마칠 때까지 기다린다. 같은 workspace·작업·PID의 저장 결과가 있으면 새 러너가 해당 종료 코드와 출력을 회수한다. 결과 레코드의 `pid`·`started_at` 이 handle 의 PID·시작 시각과 다르면 다른 회차의 결과라 쓰지 않는다. handle 에 시작 시각이 없으면 PID 만 본다. 되찾은 결과가 본 작업의 성공이고 후처리가 남았으면 점유와 handle 을 남기고 러너가 후처리를 이어 실행한다. 호스트 자체를 재시작하면 기존 감시자는 사라진다. 프로세스가 살아 있는 동안 task 는 Running 이고 풀 요소와 예산 예약을 쥔다. 러너 시작 때 executor 가 handle 과 예산 예약을 넘겨받아(`adopt_run`·`adopt_budget`) 끝날 때 반환한다. 풀 요소의 배정은 풀 관리자가 task id 로 이어 가므로 넘겨받을 것이 없다. 끝날 때 회수할 결과가 없으면 `unknown`(`reason`: `run result lost: pid N ended after a host restart …`)이 된다. 저장된 결과가 없는 죽은 pid 도 `unknown`(`… ended before the runner resumed watching it …`)이다. 호스트가 내려간 동안 끝난 경우와, 부팅 정리 뒤 러너를 켜기 전에 끝난 경우(부팅 정리는 살아 있는 handle 을 복원만 하고 감시하지 않는다)가 여기에 든다. 이렇게 task 를 끝내면(저장 결과 또는 `unknown`) 그 task 가 쥔 점유를 반환한다(`release_own_holdings`). 성공한 task 가 넘기기로 한 요소는 받는 task 로 옮긴다. 러너를 켜지 않으면 감시할 주체가 없어 끝난 뒤에도 다음 러너 시작까지 점유가 남는다. handle 이 남았는데 task 가 이미 Running 이 아니면(러너가 꺼진 동안 `cancel` 했는데 그때 정리를 마치지 못한 경우 등) 위 "dispatch 게이트" 의 러너 없는 취소와 같은 정리(`settle_ended_task`)를 한다. 남은 프로세스 묶음을 끝내고 종료를 확인한 뒤 handle 을 지우고 그 task 가 쥔 풀 요소와 예산 예약을 반환한다. 부팅 정리와 러너 시작(러너를 멈췄다 다시 켤 때) 모두 이 경로를 지난다. `PolledDispatch`/`BarrierPoll` 은 insert-only 복원(다음 tick poll). `AwaitDispatchAnswer` 는 응답 통로가 재시작을 넘지 못하므로 바로 `unknown`(`dispatch outcome unknown: …`)으로 확정한다. 전처리 중이던 회차면 남은 전처리 묶음을 먼저 끝낸다. 2초 안에 끝난 것을 확인하지 못하면 handle 과 점유를 남기고 러너가 넘겨받아, tick 마다 다시 확인하고 끝난 것을 확인하면 `unknown` 으로 확정해 반환한다. 부팅 정리처럼 넘겨받을 러너가 없으면 다음 러너 시작이 다시 확인한다. PolledDispatch 첫 poll 이 injector 미준비면 `INJECTOR_GRACE_MS=30s` 안에서 Active 유지. `AwaitExternal { deadline_ms, .. }` 은 `deadline_ms` 가 이미 지났으면 즉시 `Failed`(구 포맷도 `deadline_ms` 기본값 0 이라 이 분기), 아직이면 insert-only 복원하고 저장된 기한을 공유 대기에 다시 건다. poll 은 관여하지 않고, 켜져 있는 러너의 tick 이 기한을 검사해 지나면 시간 초과로 끝낸다(위 "재시작 계약" 참조). 그때 task 를 읽지 못했거나 다시 내면 기록될 수 있는 저장 오류로 실패를 기록하지 못하면 대기를 되돌려 다음 검사에서 다시 한다(조건은 위 "재시작 계약").
- **읽지 못한 것은 없는 것으로 보지 않는다**(`runner_thread/unread.rs`). 저장된 handle·보고·실행 결과·task 나 그 목록을 읽지 못했거나 결과를 기록하지 못한 회차는 끝났다고 판정하지 않고 handle 과 점유를 남긴다. 켜져 있는 러너는 tick 마다 그 회차만 다시 판정해(`retry_unread`) 이어받거나 끝낸다. 목록을 읽지 못했으면 러너가 지켜보지 않는 회차를 모두 다시 본다. 부팅 정리는 다시 볼 tick 이 없어 다음 러너 시작에 맡긴다. 이어받은 뒤의 조회도 저장된 보고나 결과를 읽지 못하면 다음 tick 에 다시 읽는다. 복원한 `AwaitExternal` 의 기한이 지났을 때 task 를 읽지 못했거나 다시 내면 기록될 수 있는 저장 오류로 시간 초과를 기록하지 못하면 다음 검사로 미룬다. 읽기 오류가 이어지면 회차마다 처음 한 번만 경고하고 그 뒤는 debug 로 남긴다.

`ReduceImmediate`/`CustomImmediate`/`ImmediateFail` 은 영속 안 함(다음 tick 즉시 흡수 + reload 시 재dispatch side-effect 위험).

### 장비 예산

한 Tasty 인스턴스가 이 장비의 CPU·메모리 예산을 대기열 요청에 나눠 준다. 대기열 요청은 요구량을 선언한 runner task 의 dispatch 와 `agent.budget_reserve`(CLI `tasty agent budget-reserve`)로 스스로 줄을 서는 외부 예약 둘뿐이다. 그 밖의 경로(직접 띄운 세션, 새 탭·분할·셸, 예약 없는 다른 프로그램)는 막지도 기다리게 하지도 않는다. 그 가운데 provider 플러그인이 띄운 세션은 장부에 사용량으로만 잡혀 대기열 요청의 남은 몫 계산에 들어간다(아래 바로 뜬 세션). 장부 규칙은 `crates/tasty-agent/src/budget.rs`·`budget/judge.rs`·`budget/direct.rs`, runner 쪽은 `crates/tasty-task-runtime/src/budget.rs`·`budget/sessions.rs`·`runner_host/budget_gate.rs`, 본체의 세션 알림은 `src/app/settings/session_budget.rs` 다.

**예산 설정.** 설정 `[agent]` 의 `budget_cpu_millicores`(밀리코어 정수)·`budget_memory_mib`(MiB 정수)다. 축마다 없으면 그 축은 제한이 없고, 둘 다 없으면(기본) 모든 대기열 요청을 바로 승인하며 대기 사유도 압박 보류도 없다. CPU 상한은 1,000,000(1,000 코어)이다. `tasty agent budget-set --cpu 8 --memory 32Gi` 가 설정 창과 같은 설정 변경 경계로 저장하고, `--clear-cpu`·`--clear-memory`·`--clear` 가 축을 비운다. 값은 예산 쪽이라 밀리코어·MiB 로 내림하며, 0 이 아닌 값이 0 으로 내려가면 응답 `warnings` 에 알리고 그대로 저장한다. 예산을 바꿔도 이미 승인된 예약은 그대로다.

**바로 뜬 세션.** provider namespace 를 소유한 플러그인이 `terminal.spawn` 으로 만든 surface 와 `terminal.respawn` 으로 PTY 를 바꾼 surface 가 세션이다. `tasty claude spawn`·`tasty codex spawn` 과 runner agent task 의 새 세션이 모두 이 경로다. 누가 띄웠는지는 가리지 않고, 화면의 새 탭·분할·일반 셸은 세션이 아니다. 세션은 예산이 모자라거나 넘어도 기다리지 않고 바로 뜬다. 장부에는 승인 판정 없이 늘 잡힌 항목(`kind: "direct"`, `surface_id`·`generation`·`session_kind`)으로 서고, 그 양만큼 대기열 요청의 남은 몫이 준다. 장부는 provider 기동 성공이 아니라 surface 의 존재를 센다.

- 양: 설정 `[agent.budget_sessions.<종류>]` 의 `cpu_millicores`·`memory_mib`(종류는 provider namespace, 예 `claude`·`codex`)다. `tasty agent budget-set --session claude --cpu 0.5 --memory 1Gi` 가 저장하고(사용량이라 올림, 비운 축은 0, 두 축이 0 이면 그 종류를 지운다) 응답 `sessions` 에 종류별 값을 싣는다. 적지 않은 종류는 0 이라 장부에는 개수만 보인다. 값을 바꾸면 그 뒤 뜬 세션부터 적용하고 이미 뜬 세션의 항목은 뜰 때 값 그대로다.
- 키와 반환: 항목의 키는 (surface id, 세대 표지)다. 세대 표지는 `<런타임 epoch>:<PTY 세대>` 이고 본체가 생성·교체를 확정하며 `terminal.spawn`·`terminal.respawn` 의 성공 응답에 `child_generation` 으로 싣는다(공식 플러그인은 본체 응답을 그대로 돌려준다). respawn 은 옛 세대 항목을 지우고 새 세대 항목을 넣는다. 항목은 그 surface 가 닫힐 때(사용자 닫기, IPC 닫기, PTY 종료 뒤 정리 모두 같은 닫힘 통지) 빠지고, 풀린 몫으로 기다리던 요청을 판정한다.
- 쓰기: 메인 루프는 세션이 열리고 닫힌 것만 알리고 저장을 기다리지 않는다. 알림은 순서대로 쌓이고, 장부를 쓰는 쪽(runner tick, runner 예산 게이트, spawn 귀속, `agent.budget_list`)이 자기 쓰기 안에서 쌓인 알림을 처음부터 반영한 뒤 저장이 확정되면 지운다. 같은 알림을 다시 반영해도 결과가 같다. 그래서 runner 가 돌지 않는 장비에서는 `budget-list` 를 부를 때 반영된다. 저장되기 전에 프로세스가 죽으면 그 알림은 잃는다.
- runner agent task 의 새 세션: 세션 몫은 위 종류별 값 U 이고 surface 항목으로 산다. 턴 몫은 task 가 선언한 요구량 T(`metadata.resources`)이고 회차 예약으로 산다. dispatch 게이트는 T + U 를 잡고(요구량 선언이 없어도 U 가 있으면 게이트를 지난다), spawn 응답이 오면 응답의 `child_surface_id`·`child_generation` 과 같은 항목을 그 task 의 것으로 표시(`owner`)하며 예약에서 U 를 돌려준다. 그 사이에는 U 가 두 번 잡힌다(모자라게 잡히는 순간은 없다). 응답에 표지가 없거나 그 항목이 이미 닫혔거나 세대가 바뀌었으면 아무것도 옮기지 않고 U 만 돌려준다. 회차가 끝나면 T 만 반환하고 세션 항목은 surface 가 닫힐 때 빠진다. spawn 이 surface 없이 실패하면 회차 종결이 T + U 를 함께 반환한다. 기존 세션을 쓰는 task(`existing`·`from_task`)는 T 만 잡는다. task 가 포기한 뒤 늦게 뜬 세션을 닫을 때는 `surface.close` 에 `expected_generation` 을 함께 보내, 그 사이 PTY 가 바뀐 surface 는 닫지 않는다(`-32602`, `error.data.code: "generation_mismatch"`).
- v1 `custom` 명령으로 `<provider>.spawn` 을 부르는 task 는 runner 가 응답을 해석하지 않아 귀속하지 않는다. 그 세션은 직접 항목으로 남고, task 가 요구량을 선언했으면 회차 동안 둘 다 잡힌다. 세션을 예산에 정확히 넣으려면 agent task 를 쓴다.
- 재시작: 장부의 세대 표지는 옛 프로세스의 것이라 새 응답과 맞지 않는다. 부팅 때 첫 엔진이 복원한 surface 밖의 세션 항목은 지우고, 남은 항목은 옛 표지 그대로 두어 그 surface 가 닫히거나 플러그인이 PTY 를 다시 띄울 때 바뀐다. 재시작 전 응답이 뒤늦게 와도 아무것도 옮기지 않는다.

**단위.** CPU 는 정수·소수 코어(`"2"`, `"0.5"`) 또는 `<정수>m`, 메모리는 `Ki`·`Mi`·`Gi`·`Ti`(1024 기반)를 붙인 정수나 접미사 없는 바이트 정수다. 요구량은 올림한다. 0 보다 크고 1m 보다 작은 CPU 는 거절한다.

**runner 게이트.** `task.metadata.resources = { cpu?, memory?, limits? }` 가 요구량이고, 선언이 없거나 두 축이 모두 0 이고 이름 붙인 한도도 없으면 장부를 거치지 않고 지금처럼 진행한다. 예산과 이름 붙인 한도는 풀 요소와 한꺼번에 차지한다(위 "dispatch 게이트"). 예산이나 이름 붙인 한도가 모자라면 task 의 대기 정책(아래)대로 기다리거나 실패하고, 기다리는 동안 풀에서 요소를 받지 않는다. 승인받은 뒤 풀 요소를 받지 못하면 예약을 대기 항목으로 되돌린다. 잘못된 선언(다른 필드, 형식 오류)은 그 회차를 `resources: …` 로 실패시키고 풀 요소를 돌려준다. 예산 값과 가용 메모리는 장부를 쓰는 writer 본문 안에서 읽고, 저장 실패로 본문이 다시 돌면 그때 다시 읽는다(IPC 등록·조회도 같다). 승인된 예약은 회차가 끝날 때 풀 요소의 정리와 함께 반환한다(`release_resources`). 반환을 저장하지 못하면 러너가 기록을 남겨 다음 tick 에 다시 반환한다. runner task 의 대기 항목은 그 task 자신의 dispatch 시도에서만 승인된다. 다른 판정에서는 순서와 보호 몫 계산에 쓰이고, 직전 시도에서 풀 요소에 막히지 않은 항목(연속 실패 수 0)이 남은 몫에 들면 자기 몫을 남겨 두어 뒤 요청(외부 예약 포함)이 그 몫을 먼저 가져가지 못한다. 보호 대상의 몫은 보호 몫으로 한 번만 뺀다. 러너는 5초마다(`PRUNE_INTERVAL_MS`) 그 workspace 의 대기 항목 중 task 가 더 이상 Ready 가 아닌 것(취소·삭제 등)을 지우고, 승인 항목 중 task 가 끝났거나 지워졌고 종료가 확인된 것(러너가 예산 표지·handle 을 쥐거나 종료를 기다리지 않고 저장 handle 도 없다)을 반환한다. 멈춘 러너의 대기 항목은 순서·보호에서 빠진다.

**이름 붙인 한도.** 머신마다 이름으로 정하는 계수기다. 설정 `[agent.budget_limits]` 의 `<이름> = <전체 양>` 이고, 이름은 소문자 `a-z`·숫자·`_`·`-` 1~64자, 양은 1 이상의 정수다. `tasty agent budget-set --limit <이름>=<양>` 이 정하고 `--clear-limit <이름>` 이 지운다(IPC `agent.budget_set {limits: {"<이름>": <양>|null}}`). 예산과 같은 설정 변경 경계로 저장하며 `cpu`·`memory`·`clear`·`session` 과 한 요청에 함께 줄 수 없다. 설정을 읽을 때 이름이 틀렸거나 양이 0 인 항목은 버린다. task 는 `metadata.resources.limits = {"<이름>": <쓰는 양>}` 에 쓰는 양(1 이상의 정수)을 적는다. 승인된 runner 예약이 쓰는 양의 합이 전체 양을 넘지 않을 때만 승인한다(`LimitRoom`, `budget/judge.rs`). 전체 양이 10 인 한도를 3·6·2 씩 쓰는 task 는 앞의 둘이 승인되고 셋째는 남은 1 에 들지 않아 기다린다. CPU·메모리 예산을 설정하지 않아도 한도는 판정한다. 이 머신이 정의하지 않은 이름과 전체 양보다 큰 요구는 기다려도 받을 수 없으므로 그 회차를 `resources: …` 로 바로 실패시킨다(`limits_never_fit`). 외부 예약(`budget_reserve`)은 이름 붙인 한도를 쓰지 않는다.

**대기 정책.** `metadata.on_unavailable` 이 풀 요소와 예산·이름 붙인 한도를 바로 받지 못할 때의 동작을 정한다(`UnavailablePolicy`, `crates/tasty-agent/src/pool.rs`). `"wait"`(기본)는 상한 없이 기다린다. `"fail"` 은 바로 실패한다. `{"wait_ms": N}` 은 처음 받지 못한 때부터 N 밀리초가 지나면 실패한다. 두 게이트에서 기다린 시간은 합쳐서 재고, 러너의 메모리에 있어 러너를 다시 시작하면 처음부터 잰다. 실패 사유는 받지 못한 것(`a free element of pool '<풀>'`, `the machine budget`)에 `is not available …` 을 붙인 글이다. 정의가 잘못된 요청(정의하지 않은 풀, 풀 스크립트 실패, 정의하지 않은 한도, 한도의 전체 양보다 큰 요구)은 정책과 상관없이 바로 실패한다. 예산 판정을 저장하지 못했을 때는 정책과 상관없이 다음 tick 에 다시 판정한다. 값을 잘못 적으면 제출·생성 때 `-32602` 로 거절한다.

**판정.** 한 번의 판정은 (1) 보호 대상의 자격 재확인 (2) 보호 대상 승인 시도 (3) 나머지를 처음 줄 선 시각 순으로 훑어 남은 몫에 드는 요청을 승인하는 순서다. 앞 요청이 안 들어가도 뒤의 작은 요청은 들어가면 승인한다. 16분(`PROTECT_AFTER_MS`)보다 오래 기다린 요청 중 가장 오래된 하나가 보호 대상이 되고, 그 몫을 남겨 두려고 다른 요청이 `protected_for` 로 기다린다. runner 항목이 앞 게이트(자원 풀)에서 연달아 2번 막히면 보호를 잃는다. 판정 전에는 늘 주인이 사라졌거나 기한·heartbeat 가 지난 외부 항목을 지운다. 보호 몫은 "예산 − 바로 뜬 사용량" 안에서만 잡는다. 그 안에 들 수 없으면 보호를 멈추고(`blocked_by_direct`) 일반 순서로 승인한다. 예산 전체보다 큰 요청은 `no_candidate` 다.

**메모리 압박 보류.** 예산이 설정된 장비에서만, 대기열 요청의 새 승인에만 건다. 판정마다 가용 메모리(Linux `/proc/meminfo` 의 `MemAvailable`, 다른 OS 는 `sysinfo`)를 읽어, 진입선 E = max(4 GiB, 전체의 10%) 아래면 새 승인을 `memory_pressure` 로 보류하고 해제선 R = min(1.5 × E, E + (전체 − E) / 2) 이상으로 회복하면 푼다. Linux 에서 `MemAvailable` 이 0(1 MiB 미만)이면 잰 값 0 으로 보아 보류한다. 필드가 없거나 읽지 못했을 때, 그리고 `sysinfo` 가 가용 0 을 줄 때(가용 값을 주지 않는 OS)는 잴 수 없음이다. 잴 수 없으면 `pressure_unmeasured`, 전체가 E 이하인 장비는 `pressure_disabled_small_memory` 로 보류하지 않는다. 요구량 0 task 와 직접 띄운 것에는 걸리지 않는다.

**외부 예약.** `budget-reserve --cpu 4 --memory 16Gi --holder ci` 는 곧바로 예약(`id`·`state`·`reasons`)을 돌려주고, `--wait` 면 5초마다 `agent.budget_get {id, heartbeat: true}` 로 묻다가 승인되면 승인된 예약을 둘째 줄로 출력한다. heartbeat 조회는 먼저 기한·heartbeat 가 지난 항목을 지운 뒤 heartbeat 를 적으므로, 30초 넘게 끊겼던 id 는 `not_found` 다. heartbeat 없는 `budget_get` 은 장부를 읽고 판정만 하며 쓰지 않는다. heartbeat 응답을 받지 못하면(연결 끊김, 이 명령의 연결에 거는 10초 읽기 기한 초과) CLI 가 다시 연결해 받은 id 로 계속 묻는다. 기다리는 사이 예산이 줄어 `no_candidate` 가 되면 CLI 가 자기 예약을 반환하고 등록 때와 같은 `{"state":"no_candidate"}` 와 종료 코드 1로 끝난다. 대기 중 CLI 가 끝나 heartbeat 가 30초 끊기면 대기 항목을 지운다. 예약은 주인 프로세스(`--owner-pid`, 기본은 명령을 실행한 프로세스의 부모)의 PID 와 시작 시각을 등록 때 읽어 두고, 그 프로세스가 없거나 PID 가 다른 프로세스에 다시 쓰이면 반환한다. 시작 시각을 읽지 못하면(권한·읽기 실패) 판정할 수 없어 남긴다. `--ttl-ms` 를 주면 그 시간 뒤에 반환한다. 원시 IPC 는 `owner_pid`·`ttl_ms` 가 둘 다 없거나, `ttl_ms` 가 0 이거나, 읽는 필드(`cpu`·`memory`·`holder`·`owner_pid`·`owner_start`·`ttl_ms`·`wait`·`request_key`) 밖의 키(`limit` 등)가 있으면 거절한다. CLI 는 실행마다 `request_key` 를 한 번 만들어 멱등 키로도 싣고, 전송이 실패했거나 읽기 기한이 지나 결과를 모르면 다시 연결해 같은 키로 다시 보낸다. 같은 키로 다시 온 등록은 기존 항목을 돌려준다. `budget-release --id` 는 예약 id 로만 반환하고, 이미 반환된 id 는 `released: false` 다.

**재시작.** 장부는 instance memory(scope Global)의 `tasty.budget.entry.<id>`·`tasty.budget.state` 에 있다. 러너 시작(`judge_at_start`)이 handle 복원 뒤 그 workspace 의 승인된 runner 예약을 맞춘다. 부팅 정리는 장부 전체를 맞춘다. 복원하지 않은 workspace 의 승인 예약도 같은 규칙으로 판정하고, 모든 runner 대기 항목을 멈춤으로 표시해 순서·보호에서 뺀다(그 workspace 의 러너가 시작하면 지운다). task 가 Running 이고 지금 회차의 저장 handle 이 복원 대상(`ShellProcess`·후처리 규칙은 `handle_resumes` 와 같고, 기한 안의 `AwaitExternal`·`PolledDispatch`·`BarrierPoll`)이면 유지하고, 러너가 예약과 그 회차의 handle 을 넘겨받아 끝날 때 반환한다(`adopt_run`·`adopt_budget`). handle 이 없거나 다른 회차의 것이거나 기한이 지난 `AwaitExternal` 이면 반환한다. 종결한 task 라도 handle 이 남았으면 그 프로세스가 끝난 것을 아직 확인하지 못했으므로 남긴다. handle 은 한 번만 읽어 판정하고 반환에도 그 handle 을 쓴다. task·handle 을 읽지 못하면 남겨 두고 다음 복원이나 정리가 다시 판정한다. 풀 요소의 재시작 정리도 같다(위 "읽지 못한 것은 없는 것으로 보지 않는다"). handle 복원도 task 를 읽지 못하면 handle 을 지우지 않는다. 기한이 지나 실패로 확정한 회차는 자기 풀 요소와 예약도 반환한다. 요구량을 선언한 Running 회차는 풀 요소의 재시작 정리도 이 판정을 따른다. 유지하거나 판정할 수 없으면 점유를 풀지 않고 실패로 바꾸지 않으며, 러너가 5초마다 지켜보지 않는 그런 회차를 다시 판정해 반환으로 바뀌면 점유와 예약을 돌려주고 host restart 실패로 바꾼다. 러너 없는 취소 뒤 정리(`release_own_holdings`)도 예약을 반환한다. 예약 반환을 저장하지 못하면 handle 을 남기고 오류를 기록하며, 러너 tick 의 끝난 task 예약 반환이 다시 반환한다. 장부에 부팅 id(Linux `/proc/sys/kernel/random/boot_id`, 다른 OS 는 부팅 시각)를 적어 두고, 앱 시작 때 다르면 외부 예약을 모두 반환한다.

**조회.** `budget-list` 는 예산(`budget`), 승인된 대기열 요청 합(`used`), 바로 뜬 사용량 합(`direct`), 압박 상태(`pressure`: `normal`·`hold`·`pressure_unmeasured`·`pressure_disabled_small_memory`, 예산이 없으면 없음), 이름 붙인 한도마다 전체 양과 승인된 항목이 쓰는 양(`limits: {"<이름>": {total, used}}`, 정의한 한도가 없으면 없음)과 항목 목록을 낸다. 항목은 `id`·`state`(`waiting`·`granted`)·`kind`(`runner`·`external`·`direct`)·`cpu`·`memory`·`first_waiting_at` 과 대기 사유 `reasons`(`insufficient_cpu`·`insufficient_memory`·`protected_for`(`request`)·`no_candidate`·`memory_pressure`·`blocked_by_direct`·`insufficient_limit`(`name`)·`undefined_limit`(`name`)), 보호 대상이면 `protected: true` 를 싣는다.

**세션의 잰 평균.** 설정 창 Resource budget 페이지는 종류별 사용량 값 옆에 그 종류 세션의 잰 평균을 보인다. 참고 값이고 장부와 설정에 쓰지 않는다. 창을 열 때 `BudgetRuntime::live_sessions`(이 실행에서 열린 것을 본 세션의 surface 와 종류)에서 PTY 가 있는 세션의 프로세스 pid 를 모으고, `tasty_task_runtime::budget::session_averages` 가 `sysinfo` 로 프로세스 표를 한 번 읽어 세션 프로세스 트리마다 메모리(상주 크기 합)와 CPU(쓴 CPU 시간 합 ÷ 세션 프로세스가 떠 있던 시간)를 재고 종류별로 평균한다. 읽지 못한 세션은 평균에서 빠지고, 뜬 지 1초가 안 된 세션은 CPU 를 재지 않는다. 이미 끝난 자손이 쓴 CPU 시간과 닫힌 세션의 값은 들어가지 않는다. 재시작 전에 열린 세션은 장부 항목이 남아 있어도 다시 열리기 전까지 재지 않는다(`crates/tasty-task-runtime/src/budget/usage.rs`).

**다른 인스턴스.** 장부는 인스턴스마다(그 홈의 memory) 따로다. 같은 장비에서 두 인스턴스가 저마다 예산을 나눠 주면 합이 장비를 넘을 수 있으므로, 예산이 있는 인스턴스는 홈 밖의 사용자별 등록부에 자기 기록(`<pid>.json`: `pid`·프로세스 시작 시각 `start`·`home`)을 둔다. 등록부는 `$XDG_RUNTIME_DIR/tasty-budget`, 그 변수가 없는 unix 는 임시 디렉터리의 `tasty-budget-<uid>`(0700, 내 소유의 실제 디렉터리일 때만 쓴다), Windows 는 임시 디렉터리의 `tasty-budget` 이다. 기록은 예산을 적용할 때(부팅, 설정 변경) 쓰고, 예산을 비우거나 정상 종료하면 지운다(화면 없는 빌드는 종료 때 지우지 않고 읽는 쪽에 맡긴다). 다른 살아 있는 인스턴스의 기록이 있으면 `budget-list` 응답이 `other_instances`(`pid`·`start`·`home` 목록)를 싣고 설정 창 Resource budget 페이지가 경고 상자를 보인다. 끝난 프로세스의 기록은 읽는 쪽이 지우고(PID 와 시작 시각으로 판정), 생존을 판정할 수 없는 기록은 싣지도 지우지도 않는다. 등록부는 알리기만 하고 판정에 쓰지 않는다. 다른 사용자의 인스턴스는 보이지 않는다(`crates/tasty-agent/src/budget/instances.rs`).

### rate_limit 미들웨어

`src/adapters/ipc/handler.rs` 의 미들웨어 체인:

```text
세션 판정 → ensure_allowed → check_cap_block → rate limit 소비·ipc_calls 기록(writer 실행 단위 하나) → audit Allow → route
```

차단 시 `-32010 throttled: tokens_left=N` + audit Deny. **면제**(`should_rate_limit`): `Local`(사용자 직접) · host 자기 호출(`_host`) · `telemetry.*`(재귀 폭주 방지) · `agent.rate_limit_*`(자가 회복 경로 — 막히면 영구 차단) · `system.info`. 미등록 `(agent, metric)` 은 면제(opt-in 모델). store 접근 실패는 fail-open(warn 후 통과 — 인프라 고장으로 전 IPC 차단은 과도).

## CLI 예

```sh
tasty agent task-run --action start    # 시작(실행 중이면 no-op)
tasty agent task-run                    # 상태 조회
tasty agent task-run --action stop      # 중단 요청(바로 응답, 자식 프로세스는 생존)
tasty agent task-run                    # state 가 stopped 인지 확인
```

`--action` 은 `clap::ValueEnum { Start, Stop, Status }` — 오타는 CLI 시점 거부.

```sh
tasty agent task-list --workspace 1                                   # 전체
tasty agent task-list --workspace 1 --state running                   # 단일 state
tasty agent task-list --workspace 1 --state waiting,ready,running     # 콤마 다중값 = "아직 안 끝난 task"
```

`task-list --state` 는 `task-purge --states` 와 **동일한 콤마 다중값 파싱**을 쓴다(플래그 이름만 단수/복수로 다르다 — 하위호환 때문에 유지). 여러 state 는 OR 매칭이고, 단일값은 예전과 같이 동작한다. IPC(`agent.task_list` / `agent.task_purge`)도 배열 `["waiting","ready"]` · 콤마 문자열 `"waiting,ready"` · 단일 문자열을 모두 받고, 단수/복수 키(`state` ↔ `states`)를 서로 폴백한다 — 콤마 목록을 단일값 필터로 넘겨 매칭이 0 건이 되고 "아직 안 끝난 task 가 있는가" 판정이 조용히 무력화되던 함정을 없앤 것. 매칭이 없으면 빈 목록, 필터 미지정이면 전체다.

**단, "빈 값" 의 의미는 두 커맨드가 다르다.** `task_list` 는 빈 값(`[]` / `""` / 콤마만)을 "필터 없음"(= 전체)으로 접지만, `task_purge` 는 **키가 있는데 이름이 하나도 없으면 "매칭 없음"** 으로 본다 — 즉 `{"states": [], "older_than_ms": ...}` 는 아무것도 지우지 않는다. 상태 목록을 동적으로 조립하는 호출자가 상태를 하나도 안 골랐을 때, 파괴적 명령에서 그걸 "상태 무관 전체 삭제" 로 승격시키지 않기 위해서다. `states` 키가 **아예 없거나 `null`** 이면 그건 그대로 "상태 필터 없음" 이므로 `older_than_ms` 만으로 전체가 후보가 된다(둘 다 미지정이면 `TaskService::task_purge` 가 거부).

```sh
tasty agent pool-acquire --pool worktrees --wait --timeout 60        # 요소 하나를 받아 이 터미널에 묶는다
tasty agent workflow-run build --input-element tree=worktrees/wt-1   # 받아 둔 요소를 workflow 입력으로 넘긴다
tasty agent workflow-run build --input-pool tree=worktrees           # 실행할 차례에 풀에서 새로 받게 한다
tasty agent pool-release --pool worktrees --element wt-1             # 넘기지 않은 요소를 먼저 돌려준다
tasty agent budget-set --limit build_run=2                           # 이름 붙인 한도를 정한다
```

`--input-pool` 과 `--input-element` 는 `pool_element` 타입으로 선언한 workflow 입력에만 쓰고 여러 번 줄 수 있다(위 "자원 풀" 참조).

```sh
tasty agent workflow-list                                   # 살아있는 전 workspace 의 workflow
tasty agent workflow-list --workspace 1                  # 한 workspace 로 한정
tasty agent workflow-list --include-tasks                   # 각 workflow 에 task id 목록 동봉
tasty agent workflow-get --id c:t-1716800000123-1           # 그 workflow 의 부모 ID 표
tasty agent workflow-get --id c:t-1716800000123-1 --format json  # 그 workflow 만의 nodes/edges
tasty agent workflow-get --id m:build --workspace 1 --format dot
```

`task-graph`·`workflow-get` 의 기본 출력은 [부모 ID 표](cli-structure.md#부모-id-표-formatparent_tablers)이고 열은 `id`, `parents`, `name`, `state` 다. 저장된 실행(`w:<실행 id>`)의 `workflow-get` 은 job 표를 먼저 쓰고 빈 줄 뒤에 task 표를 쓴다. job 표의 열은 `id`(job id), `parents`(`needs`), `start_when`, `state`, `note` 이고, `note` 는 시작하지 않은 job 을 막은 선행 job(`blocked by <job>(<상태>)`), 열린 job 이 기다리는 task(`waiting on <task>(<상태>)`), 다음 판정 대기(`judgment pending`)를 `; ` 로 이어 적는다. 이때 task 표에는 그 task 의 job 을 적는 `job` 열이 붙는다. job 의 결과 문서는 `--format json` 으로 본다. `parents` 에는 DOT 과 같은 간선의 원본을 모두 넣으므로 fallback·전이 원본도 부모로 보인다. 간선 종류는 `--format json` 이나 `--format dot` 으로 본다. 갈래에서 선택되지 않은 task 의 `state` 는 DOT 라벨과 같은 `not selected` 다. 표 본문은 stdout 에, `cycle`·`runner` 는 stderr 에 한 줄씩 쓴다. 순환이 있어도 모든 행을 낸다. `workflow-get` 의 `workflow` 요약은 표에 싣지 않는다.

`task-graph`·`workflow-get` 의 `--format dot` 은 응답의 `dot` 본문만 stdout 에 쓰고 `cycle`·`runner` 는 stderr 에 한 줄씩 쓴다(`crates/tasty-cli/src/format/graph_dot.rs`). stdout 을 그대로 Graphviz 에 넘기기 위해서다. 응답 전체(JSON)가 필요하면 `--format json` 이나 IPC `agent.task_graph`·`agent.workflow_get` 을 쓴다.

조회의 workflow 는 세 종류다: 저장된 workflow 실행(`kind: run`, id `w:<실행 id>`),
`metadata.workflow` 로 묶은 그룹(`keyed`, id `m:<값>`), 그래프 연결성에서 도출한 그룹
(`connected`, id `c:<root task id>`). 실행에 속한 task 는 뒤의 두 그룹에 들지 않는다. 뒤의 둘은
저장하지 않고 도출하므로 같은 task 집합이면 id 가 항상 같다.
`workflow-list` 는 `--workspace` 를 생략하면 호스트의 workflow 전부를 답한다
(응답 `scope: "host"`). workspace 를 지운 뒤에도 그 workspace 를 지정한 task 와 workflow 는
남아 목록에 나온다. 도출 규칙과 응답 필드는
[features/agent-collaboration](../features/agent-collaboration/index.md) 의 Task DAG 항목.
`task-create`·`task-graph-submit` 은 `TASTY_SURFACE_ID` 를 `caller_surface_id` 로 실어 그 surface 를
작업을 만든 surface 로 남긴다. 그 값은 `workflow-list` 응답의 각 workflow 에 `created_by_surfaces` 로 보인다.

무관한 그래프를 여럿 돌릴 때 그룹을 명시하려면 생성 시
`metadata` 로 태깅한다:

```sh
tasty agent task-create --name build --command '{"kind":"run","command":["true"]}' \
  --metadata '{"workflow":"release","workflow_name":"Release pipeline"}'
```

```sh
tasty agent task-delete --id t-...              # 참조 있으면 거부 + 참조자 목록
tasty agent task-delete --id t-... --cascade    # 참조자까지 함께 삭제
tasty agent task-purge --states succeeded,failed --older-than-ms 604800000 --dry-run
```

## v2 타입 계약 (`contract_version: 2`)

task 는 선택적으로 타입 계약(`TaskContract`)을 가진다. 계약이 없는 task 가 v1 이며, 결과 형식·reducer 동작·저장 형식이 바뀌지 않는다. v2 task 는 IPC `agent.task_graph_submit`(CLI `tasty agent task-graph-submit`)으로 그래프 단위로 만들거나 Rust API `TaskStore::create_typed` 로 하나씩 만든다. `task_create` 는 계약을 받지 않는다.

코드: 타입 `crates/tasty-contract/src/types.rs`(JSON Pointer `pointer.rs`, 명시 변환 `convert.rs`. `tasty-agent` 는 `task::types` 로 다시 내보낸다), 계약·결과 `crates/tasty-agent/src/task/contract.rs`, 입력 binding `crates/tasty-agent/src/task/binding.rs`(입력 매핑 `binding/mapping.rs`), 그래프 제출 `crates/tasty-agent/src/task/store/graph_submit.rs`(형식 읽기 `store/graph_parse.rs`), 실행 시 입력 해석 `crates/tasty-task-runtime/src/runner_host/typed_inputs.rs`, 회차 완료 기록과 handle 의 회차 `crates/tasty-task-runtime/src/runner_host/attempt_record.rs`, v2 reduce `crates/tasty-agent/src/reducer.rs::reduce_typed`, 후처리 계약·결과 확정 `crates/tasty-agent/src/task/postprocess.rs`, 후처리 단계의 완료 기록 `crates/tasty-agent/src/task/store/postprocess.rs`, 후처리 프로세스 실행 `crates/tasty-task-runtime/src/runner_host/postprocess.rs`, 전이와 경로 선택 `crates/tasty-agent/src/task/route.rs`, 자식 환경 `crates/tasty-agent/src/child_env.rs`, agent task 계약 `crates/tasty-agent/src/task/agent.rs`, 턴 표 `crates/tasty-task-runtime/src/agent_turns.rs`, agent task 실행 `crates/tasty-task-runtime/src/runner_host/agent.rs`.

### 계약 형식

```json
{"contract_version": 2,
 "types": {"Verdict": {"type": "enum", "values": ["pass", "revise", "review"]}},
 "input_schema": {"type": "object", "fields": {"retries": {"type": "int64", "default": 2}}},
 "output_schema": {"type": "object", "fields": {
   "verdict": {"ref": "Verdict"},
   "reviewer": {"type": "string", "nullable": true},
   "note": {"type": "string", "optional": true}}},
 "allowed_exit_codes": [0],
 "merge_conflict": "error"}
```

- 모르는 키는 계약·스키마 어디서든 거절한다. `contract_version` 은 2 만 받는다.
- 타입: `boolean`, `int64`, `float64`(`min`·`max`, 양끝 포함), `string`(`max_len`, 문자 수), `enum`(`values`, 비어 있지 않고 중복 없음), `object`(`fields`), `list`(`items`, `max_len`), `unit`, `json`, `{"ref": "<이름>"}`.
- 이름 붙은 타입은 `types` 에 선언하며 재귀를 허용하지 않는다.
- `nullable` 은 값 자리에 null 을 허용한다. `unit`·`json` 에는 쓸 수 없다. 필드 전용 키는 `optional`(생략 가능)과 `default`(생략 시 채울 값)다. 기본값은 선언할 때 그 필드 타입으로 검사한다.
- 선언하지 않은 필드는 오류다. int64 의 10진 문자열(아래) 외에는 암묵 변환이 없다. `42.0` 은 int64 가 아니고 정수는 float64 로 바꾸지 않는다.
- 한도: 스키마 깊이 32, 값 깊이 64, 값의 직렬화 크기 256KiB(`types.rs` 의 `MAX_SCHEMA_DEPTH`·`MAX_VALUE_DEPTH`·`MAX_VALUE_BYTES`).
  - 크기: memory 값 하나의 한도가 1MiB이고 v2 레코드에는 출력 외에 계약·raw 응답(run은 stdout·stderr 각 64KiB tail)·v1 투영이 함께 실리므로, 출력 하나를 그 4분의 1로 두었다.
  - 깊이: 검증·직렬화가 재귀하는 깊이를 막는 값이며 사람이 쓰는 스키마·결과에 충분한 여유를 둔 초기값이다.
- 오류(`TypeError`)는 종류, JSON Pointer 경로, 기대 타입, 실제 값 요약을 가진다. 결과 검증 실패는 task id 도 싣는다. IPC 는 `AgentError::TypeContract` 를 `-32602` 로 돌려주고 `error.data` 에 실패 단계와 타입 오류를 싣는다.

### int64 와 JSON 숫자

확정된 출력은 선언 타입을 아는 값(`TypedValue`, `crates/tasty-contract/src/types/value.rs`)으로 든다. 메모리 안에서 int64 는 i64 이고, reducer·결과 확정·이후 조건 평가는 이 값을 그대로 쓴다. 문자열은 wire 표현일 뿐이다. 변환은 `TypedValue` 의 `Serialize` 에 있어서 저장·IPC 응답·CLI 출력, 그리고 `typed_result` 만 따로 내보내는 경로까지 어떤 경로로 직렬화해도 int64 는 10진 문자열이 된다(proto3 JSON 과 같은 관례). 숫자를 f64 로 읽는 소비자(JavaScript 의 `JSON.parse` 등)를 지나도 i64 최솟값·최댓값과 9007199254740993 이 같은 정수로 돌아온다. wire 형식만으로는 int64 와 string 을 구별할 수 없으므로 역직렬화에는 스키마가 필요하다. `TypedValueSeed` 가 스키마를 받는 역직렬화이고, `Task` 의 역직렬화(`task/record.rs`)는 같은 레코드의 계약에서 출력 스키마를 얻어 읽는다. int64 자리에 정수가 아닌 값이 있으면 읽기 오류다.

- 입력으로는 JSON 정수 토큰과 10진 문자열을 모두 받는다. 문자열은 `-?(0|[1-9][0-9]*)` 꼴만 받고 `-0`·앞자리 0·`+`·공백·지수 표기는 `type_mismatch` 다.
- 범위를 넘는 값(토큰·문자열)과 |값| ≥ 2^63 인 정수형 실수는 `out_of_range`, 소수(`1.5`, `"1.5"`, `42.0`)는 `not_integer` 다.
- 기본값도 같은 경로로 내부 표현이 된다.
- `json` 타입 값은 무타입 JSON 이라 안의 숫자를 JSON 숫자 그대로 쓴다. 그래서 2^53 을 넘는 정수는 JavaScript 도구에서 정밀도를 잃을 수 있다. 정밀도가 필요하면 그 값을 `int64` 로 선언한다.
- v1 투영 `result.output` 은 무타입 JSON 이라 메모리에서도 wire 형식(int64 는 문자열)으로 둔다.
- float64 는 f64 로 정확히 표현되는 정수 토큰만 받는다(9007199254740993 은 거절). JSON 에는 NaN·Infinity 를 쓸 수 없어 IPC 요청은 파싱 단계에서 `-32700` 이 되고(`1e400` 처럼 f64 범위를 넘는 수도 같다) 결과가 기록되지 않는다. Rust API 에서도 serde_json 이 비유한 f64 를 null 로 바꾸므로 `null_not_allowed`(nullable 이면 null)가 된다. `not_finite` 는 이런 값이 `Value` 숫자로 들어오는 경우를 막는 방어 검사로, 현재 경로에서는 도달하지 않는다.

### 종류별 기본 출력과 결과

| command | 기본 출력 타입 | 출력 값 |
|---|---|---|
| `run` | `int64`(후처리가 없으면 다시 선언 불가) | 종료 코드(wire 에서는 `"0"` 같은 문자열). `allowed_exit_codes`(기본 `[0]`)에 든 코드면 성공. stdout·stderr 는 `raw.execution`, 숫자 종료 코드는 `raw.exit_code` |
| `custom` | `json` | IPC 응답(최종 응답). 완료를 따로 기다리면 dispatch 응답은 `raw.accepted` 에 따로 둔다(아래) |
| `wait_barrier` | `unit`(다시 선언 불가) | 확정된 null |
| `reduce` | 전략별(아래) | reducer 값 |
| `agent` | `string` | 턴의 최종 답변. string 이 아닌 출력은 명시 제출 값(아래 §agent task) |
| `human_input` | 선택지가 있으면 `{choice: enum, comment?: string}`(다시 선언 불가), 없으면 `json` | 받은 답(아래 §입력 대기) |

결과는 `typed_result` 에 저장한다: `has_output`·`output`(최종 출력), `raw`(`exit_code`, `execution`, 후처리가 있으면 `postprocess`, 완료를 따로 기다린 custom 이면 `accepted`), `error`(`stage`: `input`·`execution`·`postprocess`·`output_validation`·`persistence`·`route`, agent task 는 `code` 도 싣는다), `provenance`(`contract_version`, `kind`, `output_source`). `has_output: true` 이고 `output: null` 이면 unit 또는 nullable 출력이 확정된 것이고, `has_output: false` 는 출력이 없다는 뜻이다. v1 호환을 위해 `result` 에는 최종 출력이 `output` 으로 투영된다.

완료를 따로 기다리는 custom(`poll` 이 있거나 메서드에 기본 완료 전략이 있는 경우)은 dispatch 응답을 접수 응답으로 보고 저장한다. 레코드에는 시점마다 한 곳에만 있다.

| 시점 | 위치 |
|---|---|
| dispatch 뒤 결과 확정 전(실행 중·후처리 중, `task_get`·`task_list` 의 Running task) | task 의 `accepted` |
| 결과 확정 뒤(성공·실패·후처리 확정, 결과 없이 실패로 끝난 경우 포함) | `typed_result.raw.accepted`. task 의 `accepted` 는 비운다 |
| 결과 불명(`unknown`) | 결과를 확정하지 않으므로 task 의 `accepted` 에 남는다 |
| `retry` 뒤 | 어디에도 없다 |

`raw.execution` 은 완료를 알린 응답(poll 이면 마지막 poll 응답)이다. 응답으로 바로 끝나는 custom 은 그 응답이 출력이라 `accepted` 가 없다.

- 형식은 `{"response": <응답>}` 이다. 직렬화한 JSON 이 64 KiB(`ACCEPTED_RESPONSE_CAP`, Run 출력 한 줄기의 상한과 같다)를 넘으면 `{"text": <JSON 앞부분>, "truncated": true, "dropped_bytes": <버린 바이트 수>}` 로 둔다. 자르는 자리는 UTF-8 문자 경계다. 잘린 `text` 는 JSON 으로 읽을 수 없고 출력 검증에 쓰지 않는다.
- v1 task 에는 저장하지 않는다.
- 저장에 실패하면 경고 로그를 남기고 실행은 계속한다. 요청은 이미 실행됐기 때문이다.

custom 의 최종 응답과 agent 의 실행 보고(`raw.execution`)에도 같은 상한을 둔다. 출력은 `typed_result.output` 에 따로 저장하므로 raw 를 잘라도 출력은 바뀌지 않는다. 레코드에는 출력이 두 벌(`typed_result.output` 과 v1 투영 `result.output`) 있고 각각 출력 값 상한 안이라, raw 를 상한으로 막으면 레코드가 memory 값 상한(1 MiB) 안에 든다. agent 의 최종 답변은 출력과 별개로 길이 제한이 없어, 막지 않으면 유효한 제출이 있어도 레코드를 저장하지 못했다.

- 직렬화한 응답이 64 KiB(`EXECUTION_RESPONSE_CAP`, 접수 응답과 같다)를 넘으면 `raw.execution` 을 비우고 `raw.execution_truncated` 에 `{"text": <JSON 앞부분>, "truncated": true, "dropped_bytes": <버린 바이트 수>}` 를 둔다. 자르는 자리는 UTF-8 문자 경계다. 상한 안이면 `execution_truncated` 는 없다.
- 응답이 출력이 되는 custom 과 최종 답변·제출이 출력이 되는 agent 는 출력 값 상한(256 KiB, `MAX_VALUE_BYTES`)을 넘으면 `output_validation` 실패로 끝난다. raw 는 잘린 앞부분만 남으므로 응답이 memory 값 상한(1 MiB)보다 커도 결과를 저장한다. agent 의 출력이 제출이면 최종 답변이 아무리 길어도 출력은 그대로다.
- 후처리가 있는 custom·agent 는 응답(agent 는 실행 보고)을 회차에 저장해 후처리 입력(`raw.execution`)으로 쓴다. 입력은 자를 수 없으므로 응답이 출력 값 상한을 넘으면 후처리를 실행하지 않고 같은 `output_validation` 실패로 끝낸다.
- 다른 종류의 `raw.execution` 은 자르지 않는다. run 은 실행기가 stdout·stderr 를 각 64 KiB 꼬리로 모은다.

보고된 결과는 계약에 맞춰 확정하고, 유효한 출력 없이 성공으로 가려는 v2 task 는 Failed 로 끝낸다. 러너·재시작 복구·훅 완료·훅 만료·IPC `task_set_result` 가 모두 같은 완료 경로(아래 §실행 회차와 완료)를 지나므로 완료 경로마다 따로 검사하지 않는다. 비즈니스 값(`"revise"`, `false`)은 정상 출력이다. 출력 타입에 맞지 않는 값만 `output_validation` 실패가 된다. `retry` 는 `typed_result` 를 지운다.

### 실행 회차와 완료

v2 task 는 Running 이 될 때마다 새 회차(`attempt`: `id` 는 `<task id>#<번호>`, `number`, `started_at`)를 받는다. `retry` 는 회차를 지우지 않으므로 다음 실행은 번호를 이어 간다. v1 task 에는 회차가 없다.

v2 task 의 fallback 이 이미 실행됐으면(Ready·Running·Succeeded) 그 task 의 `retry` 는 `-32602` 로 거절한다. 본 작업이 다시 성공하면 `one_of` 소비자가 성공한 원본 둘을 보게 되고(input 단계 실패), 이미 끝난 fallback 의 결과와 전파를 되돌릴 수 없기 때문이다. 다시 실행하려면 새 task 로 제출한다. fallback 이 실패했거나 실행 전에 끝났으면(Failed·Skipped·Cancelled) 재시도할 수 있다. v2 task 의 `retry` 는 `reset_downstream: true` 도 `-32602` 로 거절한다. 하류는 이전 회차의 실패 전파나 경로 선택으로 이미 판정됐고, 되감으면 두 회차의 판단이 섞이기 때문이다. 재시도는 그 task 만 새 회차로 다시 실행하며 저장된 경로(`route`)와 skip 이유를 지운다. 경로가 선택되지 않아 건너뛴(`branch_not_selected`) v2 task 는 다시 판정해도 선택되지 않으면 `retry` 를 `-32602` 로 거절한다(메시지에 `not selected`). 받아들이면 곧장 같은 이유로 건너뛰어 아무것도 실행하지 않은 채 성공 응답만 남기 때문이다. v1 task 는 이 제한이 없다.

완료 보고(`Completion`: 회차 id·결과·성공/실패)는 저장소의 `complete` 하나로 기록한다.

- v2 는 결과 확정(출력 검증 포함)과 종결 상태, 성공했을 때 고른 경로(`route`, 아래 §전이 조건과 경로 선택)를 레코드 한 번의 쓰기로 저장한다. 쓰기가 실패하면 상태·결과가 그대로이고 하류 readiness·fallback 도 움직이지 않는다. 그 쓰기가 끝난 뒤에야 하류를 평가하고 대기자에게 종결을 알린다.
- 보고의 회차가 지금 회차와 다르면 적용하지 않는다(`stale_attempt`). 회차 id 를 생략하면 지금 회차로 본다.
- 이미 끝난 회차에 같은 내용(결과·종결 종류)의 보고가 다시 오면 같은 레코드를 `duplicate: true` 로 돌려주고 하류 반영만 다시 시도한다. 다른 내용이면 거절한다(`different_report`). 회차를 끝낸 보고의 지문(결과와 종결 종류의 FNV-1a 64 해시)은 `attempt.completion.digest` 에 남는다. 보고 없이 끝난 task(취소·건너뜀)에 온 보고는 `already_terminal` 로 거절한다.
- 거절은 IPC 에서 `-32018` 이고 `error.data` 에 `reason`·`attempt_id`(보고한 회차)·`current_attempt_id` 를 싣는다.
- 러너는 기록하지 못한 보고를 보관하고 다음 tick 에 같은 보고를 다시 낸다. 그동안 그 task 를 다시 poll 하지 않고 handle 과 점유(풀 요소·예산 예약)를 유지한다. 거절된 보고는 다시 내지 않는다.
- 결과 불명 응답은 성공으로 바꾸지 않는다. v1·v2 완료, IPC 전이, 일회성 훅 완료는 뒤따르는 강한 읽기로 영속 종결 의무를 확인한 다음 timeout 0 대기자와 사건 피드에 전달한다. 재시작 복구는 남은 의무와 복구 중 새로 생긴 의무를 같은 방식으로 처리한다. 이미 종결된 하류도 자체 의무가 있어 재보고가 반환한 전이 목록에 의존하지 않는다. 러너의 v2 동일 보고 재전송과 `after_unanswered` 판정은 유지하며, 알림 전달은 고유 ID로 중복을 막는다. 명령·외부 부수효과를 이 확인 때문에 다시 실행하지 않는다.
- 종결 의무는 [저장 계약](../design/systems/storage-contract.md#task-종결-알림의-영속-의무)의 additive schema를 따른다. 전달 뒤 정확한 의무 ID를 확인 처리한다. 같은 허브는 같은 ID를 한 번만 발행하며 별도 회차는 v1도 새 ID를 쓴다. 전달과 확인 사이에 프로세스가 종료되면 재시작 후 같은 `terminal_id`가 재발행될 수 있다. 외부 소비자는 이 ID로 재전달을 구분한다. 피드는 휘발성 bounded 큐이며 외부 수신 확인은 보장하지 않는다.
- 확인 읽기가 실패하거나 알 수 없는 schema를 만나면 알리지 않고 원본을 보존한다. 다음 task 변경의 확인 읽기 또는 부팅·러너 시작 때 다시 읽는다. 주기적으로 무조건 발행하지 않는다. 과거 회차의 의무는 과거 사건으로 전달하되 현재 task가 실행 중이면 그 대기자를 깨우지 않는다.
- 레코드가 memory 값 상한을 넘어 기록하지 못한 보고(`ValueTooLarge`)는 다시 내도 같은 크기라 보관하지 않는다. 출력을 싣거나 사유가 4 KiB(`SHRUNK_ERROR_LIMIT`)를 넘는 보고면 출력을 뺀 같은 회차의 실패(`<원래 사유의 첫 줄> (the full result could not be stored: <이유>)`, 종료 코드는 유지)로 바꿔 한 번 기록한다. 바꾼 사유는 4 KiB 안이다. 첫 줄이 길면 UTF-8 문자 경계에서 자르고 `...(truncated)` 를 붙인다. 그래서 바꾼 보고는 다시 바꿀 대상이 아니고, 그것마저 기록하지 못하면 다른 저장 오류처럼 보관해 다음 tick 에 다시 낸다. 재시작 복구의 보고도 같다. 후처리 실행 보고는 회차 진행과 맞도록 같은 실행 번호·종료 코드를 유지한 채 두 단계로 줄인다. 성공 보고는 먼저 진단용 본 작업 결과 사본(회차 진행의 `execution`, 그로 만드는 `raw.execution`·`raw.execution_truncated`)만 비운 성공으로 다시 기록한다. 그래도 넘치거나 실패 보고면 `result_too_large` 실패(`postprocess result_too_large: the postprocess result could not be stored: <이유>`, stdout·stderr 는 버리고 같은 사본도 비운다)로 바꾼다. 이 실패는 재시도가 남아도 다시 실행하지 않고 그 보고로 회차를 확정한다. 이미 바꾼 실패는 다시 바꾸지 않으므로 재기록은 많아야 두 번이다. 사유가 없는 성공 보고는 `the result could not be stored: <이유>` 가 된다. 계약 없는(v1) custom 은 응답이 곧 출력이라 자르지 않고 레코드에 한 벌 두므로, 직렬화가 약 1 MiB(레코드의 나머지 필드 몫을 뺀 크기)를 넘는 응답은 이 경로로 출력 없는 실패가 된다.

| 후처리 보고 | 처음 기록이 넘치면 | 그래도 넘치면 |
|---|---|---|
| 성공(`Collected`) | 본 작업 사본만 비운 성공. 정의 760 KiB·본 작업 custom 응답 240 KiB·출력 `"ok"` 는 1,107,029 B 로 넘쳤다가 795,606 B 의 Succeeded 로 기록됐다(시험 `a_collected_report_drops_the_main_result_copy_and_still_succeeds`) | `result_too_large` 실패. 정의 300 KiB·stdout 250 KiB(pointer 사용)는 1,113,107 B → 1,092,601 B → 308,563 B 의 Failed 였다 |
| 실패 | `result_too_large` 실패 | — |

- 저장소가 계속 실패하면 점유를 쥐는 시간에 상한이 없다. 재시도 횟수나 시간으로 포기하지 않는다. 포기하면 결과가 기록되지 않은 채 Running 인 task 의 점유를 풀어 같은 자원을 다른 task 에 넘기게 되기 때문이다. 묶이는 것은 보고가 보류된 task 가 쥔 점유다. 줄인 보고마저 기록하지 못하는 경우(레코드의 다른 필드가 커서 출력을 빼도 memory 값 상한을 넘는 경우)도 같다. 그 보고를 보관해 다시 내는 동안 task 는 Running 이고 점유를 쥔다. 새로 만드는 task 는 아래 §task 레코드 크기의 상한이 이 경우를 실행 전에 막는다. 남는 경우는 상한이 생기기 전에 저장돼 이미 Running 인 task, 결과 몫을 남기지 못할 만큼 memory 값 상한이 작은 경우(아래 표)다. 풀리는 시점은 셋이다.
  1. 저장이 회복돼 같은 보고가 기록되거나 거절될 때.
  2. 러너를 멈춘 뒤 다음 러너 시작·부팅의 정리가 Running task 를 마무리할 때. 보류됐던 보고는 메모리에만 있어 사라진다. Run 은 저장된 실행 결과로 확정하거나(없으면 `unknown`) 그때 점유를 반환한다. 다른 머신에 맡긴 task 는 이어 기다린다. 전처리 중이던 task 는 전처리가 끝난 것을 확인한 뒤 `unknown` 으로 끝내고 점유를 반환한다. 그 밖의 task 는 `purge_stale_holders` 가 점유를 회수하고 Failed 로 끝낸다.
  3. task 가 밖에서 종결됐을 때(취소 등). 다음 tick 의 종결 흡수가 보류 보고를 한 번 더 내고, 그 보고가 이미 끝난 task 라 거절되면 점유를 푼다. 저장소가 여전히 실패하면 이 경우에도 계속 쥔다.
- 재시작 복구(죽은 pid, 저장된 실행 결과, 기한이 지난 외부 완료 대기)는 handle 레코드에 함께 저장한 dispatch 회차 id(`attempt_id` 키)로 보고한다. 재시도 뒤 남은 옛 회차의 handle 은 `stale_attempt` 로 거절돼 지워지고 새 회차를 끝내지 않는다. 회차 id 가 없는 레코드(v1 task, 회차 저장 전에 만든 handle)는 지금 회차로 보고한다. 기록에 실패하면 handle 을 남겨 다음 reload 가 다시 보고한다.
- 완료 쓰기는 끝났지만 하류 반영 중에 실패하면 오류를 돌려준다. 러너는 같은 보고를 다시 내 하류 반영을 마치고, 다시 낼 보고가 없는 재시작 뒤에는 부팅·러너 시작의 readiness 재평가가 마친다.
- push 완료 전략의 훅 대기는 dispatch 한 회차 id 를 함께 저장한다. 늦게 온 훅이나 만료가 다음 회차를 끝내지 않는다.
- v1 task 는 결과를 쓴 뒤 상태를 전이한다. 상태 전이가 맞지 않는 보고는 결과를 쓰기 전에 거절한다.

| | v1 task | v2 task |
|---|---|---|
| 기록 | 결과 쓰기와 상태 전이, 두 번의 쓰기 | 결과 확정·종결 상태·완료 지문을 한 번의 쓰기 |
| 두 쓰기 사이 실패 | 결과만 남은 Running task 가 될 수 있다. 같은 보고를 다시 내면 결과를 덮어쓰고 전이한다 | 해당 없음. 쓰기가 실패하면 아무것도 바뀌지 않는다 |
| 회차 | 없음 | Running 전이마다 `<id>#<번호>` |
| 같은 보고 재전송 | 이미 종결이면 전이 오류(`-32602`) | `duplicate: true` 로 같은 응답 |
| 다른 회차·다른 내용 보고 | 구별하지 않는다 | `-32018` 거절 |

Running 인 v2 task 는 `agent.task_get` 과 `agent.task_list` 의 각 task 에 세부 단계 `phase` 를 싣는다(`Task::phase`). `postprocessing`·`retry_wait` 는 후처리(아래 §후처리 CLI), `awaiting_input` 은 입력 대기가 열린 `human_input`·`run`·`agent` task(아래 §입력 대기)와 세션이 입력을 기다리는 agent task(아래 §agent task), 그 밖은 `executing` 이다. Running 이 아니거나 v1 task 면 없다. 예외로 handle 이 남은 Ready task(v1 포함)는 `waiting_previous_attempt` 다(`tasty_task_runtime::task::task_phase`). 이전 회차의 프로세스가 끝난 것을 확인할 때까지 러너가 시작하지 않고 있다는 뜻이다(위 §dispatch 게이트 아래 취소·정리 설명). `task_get` 은 그 task 의 handle 키 하나만, `task_list` 는 handle 목록을 한 번 읽어 판정한다. 목록 읽기는 key 의 `LIKE` 접두사 검색이라 워크스페이스의 레코드 수에 비례한다. 완료는 한 번의 쓰기라 출력 검증·저장 중인 단계(`validating`)는 바깥에서 관측되지 않아 두지 않는다. CLI `task-list` 는 줄 끝에 `(phase)` 를, `task-get` 은 `phase:` 줄을 보인다.

단계가 바뀔 때 사건은 발행하지 않는다. task 사건은 종결(`agent.task_finished`)과 barrier 닫힘뿐이다. 진행 신호가 필요하면 workflow 에 신호를 보내는 task 를 끼운다. 신호 task 는 앞 task 가 끝난 뒤 실행되므로 그 경계의 신호가 된다. 실행 중 단계는 `task_get` 으로 조회한다.

```json
{"id": "built", "command": {"kind": "run", "command": ["tasty", "notify", "build finished", "--title", "release workflow"]},
 "depends_on": ["build"]}
```

- run 자식은 바깥 Tasty 의 신원 변수를 받지 않으므로 `tasty` 는 이 Tasty 에 닿는다([runner 자식의 환경](#runner-자식의-환경)).
- 외부로 알리려면 같은 자리에서 webhook 을 부른다(예: `["curl", "-fsS", "-X", "POST", "https://…"]`).
- 앞 task 가 실패해도 신호를 보내려면 앞 task 에 `on_failure: continue_downstream` 을 둔다.

v1 이 v2 결과를 읽는 경로는 `-32602`(`error.data.task_id` 에 참조 대상)로 거절한다. 대상은 v1 출력 placeholder(`${task.<id>.output…}`)로 v2 task 를 참조하는 생성, `inputs` 에 v2 task 가 든 v1 `Reduce` 생성, v2 task 를 입력으로 준 단발 `agent.task_reduce` 다. 이미 저장된 v1 task 가 v2 를 가리키면 실행 직전 치환·reduce 수집이 실패로 끝낸다. 허용 범위는 입력 binding 이 정한다.

inline fallback 은 v2 에서 거절한다.

### 전처리 CLI (`preprocess`)

run·agent task 는 본 작업 앞에 실행할 CLI 하나를 선언할 수 있다. 본 작업이 돌 자리를 준비하는 데 쓴다(파일 받기, 작업 폴더 만들기 등). 무엇을 준비하는지는 스크립트가 정하고 Tasty 는 명령 실행·입력 전달·시간 제한·실패 처리만 한다.

```json
{"id": "build",
 "preprocess": {"command": ["sh", "-c", "…"], "cwd": "/work", "timeout_ms": 60000},
 "command": {"kind": "run", "command": ["make"]}}
```

- `command`: 실행 파일과 인자. 셸을 거치지 않는다. `cwd` 는 생략하면 호스트 프로세스의 디렉터리다. `timeout_ms` 는 1 이상 24 시간(`MAX_PREPROCESS_TIMEOUT_MS`) 이하로 꼭 적는다. 그 밖의 키는 거절한다.
- 표준 입력으로 이 회차의 입력 값을 JSON 하나로 받는다(입력이 없으면 `null`). 환경은 run 과 같은 규칙으로 거른 것에 입력 환경 변수를 더한 것이다. 표준 출력은 쓰지 않는다.
- 게이트(자원 풀·예산)를 지나고 입력을 해석한 뒤에 시작한다. 도는 동안 task 는 Running 이고 러너의 handle 은 `await_dispatch_answer`(`ipc_method: "preprocess"`)다. 종료 코드 0 이면 그 자리에서 본 작업을 시작하고 저장된 handle 을 본 작업의 것으로 바꾼다.
- 0 이 아닌 종료, 시간 초과, 시작 실패면 본 작업을 시작하지 않고 회차가 실패한다. 직접 자식이 0 으로 끝났어도 그것이 만든 프로세스가 stdout 이나 stderr 를 쥔 채 시간이 초과되면 실패다. 사유는 `preprocess: …` 로 시작하고 stderr 의 끝 2 KiB 를 붙인다. 시간 초과와 취소 때는 전처리가 만든 프로세스 묶음을 끝낸다.
- 진행은 실행기 안에만 둔다. 전처리 도중 호스트가 다시 뜨면 전처리를 다시 실행하지 않고, 남은 전처리가 끝난 것을 확인한 뒤 회차를 결과 불명(Unknown)으로 끝낸다. 그때까지 task 는 Running 이고 점유를 쥔다(위 "호스트 재시작 후 정리").
- `"placement": "network"` task 의 전처리는 정의와 함께 넘어가 task 를 맡은 머신에서 돈다.
- 그 밖의 종류(custom·reduce·wait_barrier·human_input)에 적으면 `preprocess applies to run and agent` 로 거절한다.

코드: 선언 `crates/tasty-agent/src/task/preprocess.rs`, 실행 `crates/tasty-task-runtime/src/runner_host/preprocess.rs`.

### 후처리 CLI (`postprocess`)

run·custom task 는 본 작업 뒤 CLI 하나를 실행해 그 stdout 을 최종 출력으로 삼을 수 있다. 모델 접속·인증·질문 작성은 CLI 의 일이고, Tasty 는 명령 실행·입출력·타입 검증·실패 처리만 한다. 인증은 기존 환경을 쓴다.

```json
{"id": "judge",
 "command": {"kind": "run", "command": ["make-draft"]},
 "output_schema": {"type": "enum", "values": ["pass", "revise"]},
 "postprocess": {
   "command": ["judge-cli", "--json"],
   "cwd": "/work",
   "stdin": {"draft": {"from": "raw", "pointer": "/execution/stdout/text"},
             "request": {"from": "input"}},
   "stdout": {"format": "json", "pointer": "/verdict"},
   "timeout_ms": 120000,
   "retry": {"max_retries": 1, "delay_ms": 5000}}}
```

- `command`: 실행 파일과 인자. 셸을 거치지 않고 직접 실행한다. 셸이 필요하면 `["sh", "-c", ...]` 처럼 셸을 명시한다. 입력 값은 명령 문자열에 끼워 넣지 않고 stdin 으로만 간다. TTY 가 없는 CLI 만 지원한다.
- 환경변수: `Run` 과 같다(위 "runner 자식의 환경"). 바깥 Claude Code 세션의 표지·비밀과 바깥 Tasty 인스턴스의 신원 변수 네 개를 지우고 나머지는 넘긴다.
- `cwd`: 생략하면 run 의 `cwd`, 그것도 없으면 호스트 프로세스의 디렉터리.
- `stdin`: stdin 에 쓸 JSON object 의 필드별 출처. `from` 은 `input`(이 회차의 입력 snapshot, wire 형식), `raw`(본 작업 원본 `{exit_code?, execution?, accepted?}`) 이고 `pointer` 로 그 안의 위치를 고른다. 위치에 값이 없으면 실행하지 않고 `stdin_mapping` 실패다. 예전 출처 `artifacts` 는 없어졌다. 제출하면 `/postprocess/stdin/<필드>/from` 위치로 거절하고, 이미 저장된 task 에서는 빈 배열로 읽는다. 생략하면 `{}` 를 쓴다. 문서 하나를 쓰고 stdin 을 닫는다.
- `stdout.format`: `json`(기본)은 JSON 값 정확히 하나, `text` 는 UTF-8 문자열 그대로. json 형식이 실패해도 text 로 바꾸지 않는다. `stdout.pointer` 는 json 형식에서만 쓰며 그 위치의 값을 출력 후보로 고른다. 생략하면 값 전체다.
- `timeout_ms`: 필수, 1 ~ 86400000. 기본값을 두지 않는다(무기한 대기를 받지 않는 이유는 아래 상한 근거). 프로세스 종료와 stdin 쓰기, 상속된 stdout·stderr 파이프의 EOF 까지 포함한다.
- `retry`: 생략하면 재시도하지 않는다. `max_retries` 1 ~ 10, `delay_ms` 0 ~ 3600000.
- 출력 스키마를 생략하면 json 형식은 `json`, text 형식은 `string` 이다. run 의 int64 출력 제한은 후처리가 있으면 적용하지 않는다. reduce·wait_barrier 에는 둘 수 없다.

실행 순서:

1. 본 작업이 성공하면 task 는 Running 으로 남고 회차의 `attempt.postprocess` 에 본 작업 결과(`execution`)와 진행(`phase`)이 기록된다. 본 작업이 실패하면 후처리 없이 끝난다.
2. 호스트는 `phase` 를 `started` 로 기록한 뒤 프로세스를 띄운다. 러너는 본 작업이 끝난 tick 에 첫 실행을 시작한다.
3. 실행 보고가 재시도 대상 실패이고 횟수가 남았으면 `phase` 는 `pending`(다음 `run`, `not_before_ms`)이 되고 task 는 Running 이다. 아니면 그 보고로 결과를 확정하고 종결한다. 종결·`on_failure`·하류 반영은 이때 한 번 일어난다.
4. 풀 요소와 예산 예약은 본 작업부터 마지막 종결까지 쥔다. 다음 task 는 후처리가 끝난 뒤에야 Ready 가 된다.

재시도 예산을 다 쓴 후처리 실패는 task 의 실패로 끝난다. 후처리만 다시 실행하는 수동 재시도는 없다. 그 task 의 하류는 일반 실패와 같이 실패 정책을 따른다(`depends_on` 하류는 `upstream_unavailable` 로 건너뛰고, `on_failure` fallback 이 있으면 실행한다). 다른 갈래는 계속 진행하고, workflow 요약은 진행할 작업이 남아 있는 동안 진행 상태다. 끝까지 진행한 뒤 끝까지 성공한 다른 갈래가 있으면 `partially_failed`, 없으면 `failed` 다. 다시 실행하려면 `retry` 로 본 작업부터 새 회차를 연다.

`agent.task_get` 은 후처리 단계의 Running task 에 `phase`(`postprocessing`, 재시도 대기 중이면 `retry_wait`)를 싣는다. task 가 끝나면 `attempt.postprocess.phase` 는 `finished` 다. 보고로 확정했으면 그 실행 번호, 취소 등으로 먼저 끝났으면 마지막으로 시작한 실행 번호(없으면 0)를 `run` 에 둔다.

CLI `tasty agent task-get` 은 같은 정보를 줄로 보인다(`--json` 을 주면 `agent.task_get` 응답을 그대로 JSON 으로 낸다. `task-list --json` 도 같다). 진행 중에는 `state` 다음 줄에 단계와 실행 번호를, 끝난 뒤에는 마지막 실행의 결과와 재시도로 넘어간 실행의 원인을 보인다.

```text
state: running
phase: retry_wait (run 2)
```

```text
state: failed (postprocess nonzero_exit: exited with code 3)
postprocess: run 2 failed (nonzero_exit), exit_code 3
postprocess retried after: run 1 nonzero_exit, exit_code 3
```

stdout 해석과 성공 판정:

- 성공은 종료 코드 0 이고 stdout 이 형식에 맞으며 출력 후보가 출력 타입에 맞을 때다. `false`·`0`·`null`·`"revise"` 같은 값은 비즈니스 결과이며 실패가 아니다. `null` 은 출력 타입이 unit 이거나 nullable 일 때만 유효하다.
- stderr 는 진단 로그로만 쓰고 출력에 섞지 않는다. 마지막 16 KiB 만 남긴다.
- stdout 은 256 KiB 까지 모은다. 넘으면 앞부분이 온전한 JSON 이어도 실패한다(`stdout_too_large`). 상한은 task 레코드가 memory 값 상한(1 MiB) 안에 들도록 정했다.

실패 원인(`raw.postprocess.cause`, 오류 메시지는 `postprocess <원인>: ...`):

| 원인 | 뜻 | 재시도 |
|---|---|---|
| `spawn` | 실행 파일을 시작하지 못함(없는 실행 파일 등) | 예 |
| `stdin_write` | stdin 을 쓰지 못함. 읽지 않고 닫은 경우는 실패가 아니다 | 예 |
| `nonzero_exit` | 0 이 아닌 종료 코드 | 예 |
| `signal` | 숫자 종료 코드 없이 끝남 | 예 |
| `timeout` | 제한 시간 안에 종료·출력 EOF 가 오지 않음 | 예 |
| `stdout_too_large` · `stdout_read` · `invalid_utf8` | stdout 수집 실패 | 예 |
| `invalid_json` · `multiple_documents` · `empty_output` · `pointer_missing` | json 형식 해석 실패 | 예 |
| `stdin_mapping` | stdin 출처의 위치에 값이 없음 | 아니요 |
| `cancelled` | task 취소 또는 러너 정지로 중단 | 아니요 |
| `outcome_unknown` | 시작했지만 결과를 받기 전에 호스트가 재시작함 | 아니요 |
| `result_too_large` | 실행 보고를 실은 레코드가 memory 값 상한을 넘어 기록하지 못함(성공 보고는 본 작업 사본을 비워도 넘칠 때) | 아니요 |

출력 후보가 출력 타입에 맞지 않으면 `output_validation` 실패이고 재시도하지 않는다.

재시도하지 않는 이유: `output_validation` 은 CLI 와 계약이 어긋난 것이라 같은 입력으로 다시 실행해도 고쳐질 근거가 없다. `stdin_mapping` 은 재시도도 같은 본 작업 결과를 쓰므로 바뀌지 않는다. `cancelled` 는 사용자·러너의 중단 의도이고, `outcome_unknown` 은 다시 실행하면 같은 후처리가 두 번 실행될 수 있다. `result_too_large` 는 같은 본 작업 결과로 다시 실행해도 보고 크기가 줄어들 근거가 없다. 상한의 근거:

- stdout 256 KiB(`MAX_POSTPROCESS_STDOUT_BYTES`): 출력은 task 레코드의 `typed_result.output` 과 v1 투영 `result.output` 에 두 번 들어가고, pointer 를 쓰면 `raw.postprocess.stdout` 에도 들어간다. 레코드 하나가 memory 값 상한 1 MiB 안에 남도록 그 3분의 1 아래로 잡았다.
- stderr 16 KiB tail(`POSTPROCESS_STDERR_TAIL_BYTES`): 진단용이며 같은 레코드에 들어간다. 마지막 실행의 것만 남긴다.
- `timeout_ms` 24시간(`MAX_POSTPROCESS_TIMEOUT_MS`): 무기한 대기는 받지 않는다. 모델 호출 같은 긴 작업을 담되 점유를 하루 넘게 쥐지 않게 한다.
- 재시도 10번(`MAX_POSTPROCESS_RETRIES`)·대기 1시간(`MAX_POSTPROCESS_RETRY_DELAY_MS`): 재시도 동안 점유를 쥐므로 횟수와 대기를 유한하게 묶는다. 재시도로 넘어간 실행의 요약도 레코드에 쌓인다.
- 정상 종료 대기(executor 3초 = 그룹 종료 뒤 파이프 EOF 를 기다리는 2초 + 저장 시간, runner registry 4초): 멈춘 runner 가 앱 종료를 막지 않게 한다.

결과:

- `raw.exit_code`·`raw.execution` 은 본 작업 원본 그대로다(custom 응답의 raw 상한은 위 §결과 확정과 같다). 예외로, 레코드가 넘쳐 줄인 보고(본 작업 사본을 비운 성공, `result_too_large` 실패)면 `raw.execution`·`raw.execution_truncated` 가 비어 있다. `raw.postprocess` 에 `command`, 회차 안의 실행 번호 `run`, `exit_code`, `stderr`(tail)·`stderr_truncated`, 실패면 `cause`, pointer 를 썼으면 stdout 전체(`stdout`), 재시도로 넘어간 앞선 실행(`failed_runs`: 번호·원인·종료 코드·메시지)이 있다.
- `provenance.output_source` 는 `postprocess.stdout.json` 또는 `postprocess.stdout.text` 다. 모델 이름 같은 메타데이터는 CLI 가 stdout 에 담았을 때만 남는다.

프로세스 소유와 재시작:

- 실행·출력 수집은 작업 스레드에서 하며 저장소 잠금은 시작 기록과 결과 저장에만 잡는다. stdin 쓰기와 stdout·stderr 읽기는 서로 다른 스레드라 stdin 을 읽지 않는 CLI 나 출력이 큰 CLI 도 막히지 않는다.
- 시간 초과·취소는 그 실행이 만든 프로세스 그룹(Unix, 자식을 새 그룹 리더로 띄운다)이나 job(Windows)만 종료한다. 직접 자식이 끝난 뒤에도 자손이 파이프를 쥐고 있으면 EOF 를 기다리다 시간 초과로 그룹을 종료한다. Linux 는 끝난 리더를 회수하지 않고 관찰해 그룹을 종료할 때까지 그룹 id 가 재사용되지 않는다. 다른 Unix 는 종료를 요청할 때 리더를 이미 회수했으면 바로 종료하지 않고, 그 뒤의 러너 tick 이 그룹이 빌 때까지 신호를 보낸다. 스스로 새 세션·그룹으로 옮긴 프로세스나 Windows 에서 job 에 넣기 전에 만든 프로세스는 종료 대상에 들지 않는다.
- 취소하거나 시간 초과로 끝낸 실행의 점유는 실행이 끝난 것을 확인한 tick 에 놓는다. 확인 범위는 위 "dispatch 게이트"의 후처리 항목에 있다.
- 각 실행 보고는 `tasty.agent.postprocess_result.<task id>` 에 회차 id 와 함께 저장한다. 재시작하면 `phase` 로 복원한다. `pending` 은 점유를 쥔 채 예약대로 실행하고, `started` 는 같은 회차·번호의 저장된 보고가 있으면 그것으로 확정한다. 시간 초과나 취소로 멈춘 실행의 보고면, 저장한 handle 의 PID·시작 시각으로 프로세스 그룹이 빈 것을 확인한 뒤에 확정한다. 그때까지 task 는 Running 이고 점유를 쥔다. 이 확인은 그룹에 신호를 다시 보내지 않는다(리더가 끝나 그 id 가 다시 쓰였을 수 있다). 그동안 task 를 취소하면, 러너가 켜져 있을 때는 남은 구성원을 기다리지 않고 점유를 반환한다. 러너가 꺼져 있을 때는 취소 정리가 그룹이 빌 때까지 최대 10분(`BACKGROUND_CONFIRM_WAIT`)을 기다렸다가 반환하고, 그때까지 비지 않으면 handle 과 점유를 남긴다. 남은 것은 다음 러너 시작과 그 러너의 tick 이 그룹이 빈 것을 확인한 뒤 반환한다. 보고가 없으면 저장한 handle 의 PID·시작 시각(`started_at`)이 가리키는 같은 프로세스가 아직 살아 있는지 본다. 살아 있으면 그 handle 로 기다리며 task 는 Running, 점유는 그대로 쥔다(재시작한 호스트는 출력 파이프를 읽을 수 없으니 기다리는 것은 끝뿐이다). 끝났을 때 보고가 저장돼 있으면 위와 같이 확정하고, 없으면 `outcome_unknown`(`… ended after a host restart and its result could not be collected …`)으로 끝내고 점유를 반환한다. 살아 있지 않거나 시작 시각이 없는 handle 이면 reload 가 바로 `outcome_unknown` 으로 확정하고 점유를 반환한다(Run 의 결과 불명과 같다). 점유를 쥐었다고 `host restart` 실패가 되지 않는다. 결과 불명인 실행은 재시도 예산이 남아도 다시 실행하지 않는다. 다시 실행하려면 `retry` 로 새 회차를 연다(본 작업부터 실행한다).
- 러너가 멈추면(명시 stop·workspace 정리·앱 종료) 진행 중인 후처리를 `cancelled` 로 중단하고 보고를 저장한다. task 상태는 바꾸지 않으므로 다음 러너 시작이나 재시작까지 Running(`postprocessing`)으로 보인다. 그때 이 보고로 실패하며 재시도 예산이 남아도 다시 실행하지 않는다. 보고를 저장하기 전에 호스트가 끝났으면 `outcome_unknown` 이다.
- 정상 종료 때는 그룹 종료와 보고 저장을 기다린다. executor 는 작업 스레드를 최대 3초, runner registry 는 runner 스레드를 최대 4초 기다린 뒤 경고하고 돌아간다. 보통은 수십 ms 안에 끝난다.
- 비정상 종료(SIGTERM·SIGKILL 등, Tasty 에는 SIGTERM 처리기가 없다): Linux·macOS 는 후처리 그룹에 호스트 종료 감시자(`/bin/sh` 한 줄, `crates/tasty-task-runtime/src/runner_host/postprocess/host_watch.rs`)를 넣는다. 호스트가 끝나면 감시자가 그룹 전체에 SIGTERM 을 보내고 유예(`GRACE_SECS`) 뒤 SIGKILL 을 보내므로, 리더가 띄운 프로세스도 SIGTERM 을 무시하는 리더도 남지 않는다. 유예 타이머는 PATH 에 기대지 않는 `/bin/sleep` 이고, 그것이 없거나 실행되지 않으면 유예 없이 바로 SIGKILL 한다. 감시자는 기본 동작이 종료·정지인 신호 가운데 두 OS 의 `/bin/sh` 가 모두 이름을 아는 23개(HUP·INT·QUIT·ILL·TRAP·ABRT·BUS·FPE·USR1·SEGV·USR2·PIPE·ALRM·TERM·TSTP·TTIN·TTOU·XCPU·XFSZ·VTALRM·PROF·SYS·IO)를 무시하고, Linux 는 PWR·STKFLT 와 실시간 신호(SIGRTMIN~SIGRTMAX, glibc 에서 34~64)를 번호로, macOS 는 EMT 를 더 무시한다. 그래서 후처리가 자기 그룹에 보낸 이 신호들로는 끝나지 않는다. 감시자는 무시를 세운 뒤에 준비를 알리고 호스트는 그 뒤에야 명령을 실행하므로, 명령이 처음 보낸 그룹 신호도 감시자를 끝내지 않는다. 셸이 목록의 이름을 몰라 무시를 세우지 못하면 감시자는 준비를 알리지 않고 끝나며 명령은 실행되지 않는다. SIGKILL·SIGSTOP 은 막을 수 없고, glibc 가 스레드 구현에 쓰는 Linux 신호 32·33 은 목록에 없다. 후처리가 그룹에 이 신호를 보내면 감시자가 끝나거나 멈추고 그 뒤 호스트가 죽으면 그룹이 남을 수 있다. 호스트가 실행을 정리할 때(정상 끝남·취소·시간 초과) 감시자는 그룹에 신호를 보내지 않고 해제된다. Linux 는 리더를 회수하지 않고 관찰하므로 호스트가 그룹을 SIGKILL 로 끝내며 감시자도 함께 끝난다. macOS 는 리더가 먼저 끝나 회수한 뒤에는 이 자리의 그룹 SIGKILL 을 건너뛰고 감시자만 해제한다. 스스로 끝난 후처리면 그룹에 남은 구성원은 살아 있을 수 있다. 취소와 시간 초과면 그 뒤의 러너 tick 이 남은 구성원에 SIGKILL 을 보내고 그룹이 빈 뒤에 점유를 반환한다. 리더가 끝나도 남은 구성원(그룹을 떠난 자손 포함)이 stdout·stderr 를 쥐고 있으면, 그것이 끝나 출력이 닫히거나 `timeout_ms` 에 이를 때까지 후처리는 끝나지 않는다. 기한에 이르면 `timeout` 으로 실패한다. Linux 는 그때 그룹을 끝내고, macOS 는 다음 러너 tick 이 끝낸다. 예를 들어 `sh -c 'sleep 300 & exit 0'` 은 `sleep` 이 출력을 쥔다. `timeout_ms` 가 300초보다 길면 `sleep` 이 끝나 출력이 닫히는 약 300초 뒤에 후처리가 끝나고, 더 짧으면 기한에 `timeout` 으로 실패한다(시간 초과 정리). `sleep` 의 출력을 `>/dev/null 2>&1` 로 떼면 리더가 끝나는 대로 끝난다. 감시자를 띄우지 못하면 명령을 실행하지 않고 시작 실패(`spawn`)로 끝난다. macOS 는 감시자의 stdin 을 개인 임시 폴더의 FIFO 로 만든다(std 파이프는 CLOEXEC 를 나중에 세워 동시에 띄운 다른 자식에게 쓰기 끝이 샐 수 있다). 임시 폴더에 만들지 못하면 감시자를 띄우지 못한 것과 같다. 감시자가 그룹 구성원이라 기다리는 동안 그 그룹 id 는 다시 쓰이지 않는다. `/bin/sh` 가 없으면 Linux 는 리더만 호스트 수명에 묶어(`tasty_reaper::spawn_bound_to_host`, PDEATHSIG) 리더가 SIGTERM 을 받고, 그룹의 다른 프로세스는 리더가 전달하지 않으면 남는다. macOS 는 이때 묶지 않아 그룹 전체가 남는다. Windows 는 실행별 KILL_ON_JOB_CLOSE job 이 호스트 종료와 함께 닫혀 job 안의 프로세스가 끝난다. 재시작 뒤 리더가 살아 있으면 위처럼 끝날 때까지 점유를 쥐고 기다리며, 그동안 `cancel` 하면 그 그룹을 끝낸다. 리더가 끝난 뒤 남은 그룹 구성원은 정리하지 않는다. 저장된 보고가 없으면 재시작 판정은 리더만 보므로 구성원이 살아 있어도 task 는 `outcome_unknown` 으로 끝난다. 시간 초과나 취소 보고가 저장돼 있으면 위의 "각 실행 보고" 항목처럼 그룹이 빌 때까지 기다린 뒤 그 보고로 확정한다. 이어지는 두 경우도 저장된 보고가 없을 때다. Linux·macOS 에서 호스트가 유예 안에 다시 시작해 SIGTERM 을 무시한 리더가 아직 살아 있으면, 감시자의 SIGKILL 로 리더가 끝난 뒤 `outcome_unknown` 으로 끝나고 점유를 반환한다. 리더가 이미 끝났으면 SIGTERM 을 무시한 구성원이 유예 동안 남아 있어도 기다리지 않고 바로 `outcome_unknown` 으로 끝나 점유를 반환한다(그 구성원은 유예 뒤 감시자가 끝낸다). 예를 들어 `["sh", "-c", "sleep 300; echo x"]` 는 `sh`·`sleep` 이 모두 끝난다.

### 입력 binding

입력은 계약의 `bindings`(입력 필드 이름 → binding)로 채운다. binding 이 있으면 `input_schema` 는 object 여야 한다. 필수 필드는 binding 이나 `default` 가 있어야 하고, 둘 다 없으면 생성할 때 거절한다.

| 형식 | 뜻 |
|---|---|
| `{"literal": <값>}` | 고정 값. 생성할 때 필드 타입으로 검사한다 |
| `{"from_task": "<id>", "pointer": "/a/b", "convert": ...}` | 다른 task 의 최종 출력에서 JSON Pointer 위치의 값. `pointer` 를 생략하면 출력 전체 |
| `{"from_task": "<id>", "read": "session", "pointer": ...}` | agent task 가 쓴 세션 값 `{provider: string, surface_id: int64}`. 원본이 agent task 가 아니면 생성 때 거절한다. 값은 Tasty 가 그 task 에 연결한 surface 하나이고, 세션이 따로 연 것은 담지 않는다. 세션이 아직 열려 있는지는 확인하지 않는다 |
| `{"one_of": [{"from_task": ..., "pointer": ...}, ...], "convert": ...}` | 성공한 원본 하나의 값. 본 작업과 fallback 중 실행된 쪽을 받을 때 쓴다. 원본마다 `read` 를 줄 수 있다 |
| `{"take": "<풀>", "input": <값>}` | [자원 풀](#자원-풀)에서 요소 하나를 새로 받는다. `pool_element` 타입 필드만 채운다. `input` 은 생략할 수 있고 풀의 생성·갱신 스크립트에 넘어간다. `convert` 는 받지 않는다 |
| `{"from_task": "<id>", "read": "element", "pointer": "/<필드>"}` | 앞 task 의 요소. 앞 task 가 성공으로 끝날 때 넘어온다. `pointer` 는 그 task 의 요소 입력 필드 이름 하나다. `pool_element` 타입 필드만 채우고, 받은 task 가 그 요소의 새 주인이 된다 |

`pool_element` 타입 필드의 값은 요소 문서 `{pool: string, id: string, value: <타입>, same_machine?: boolean}` 이다. 타입은 `{"type": "pool_element", "pool"?: "<풀>", "value"?: <타입>}` 이고 `value` 를 생략하면 json 이다. 이 필드는 위의 `take`, `read: "element"`, 또는 요소 타입 workflow 입력을 통째로 읽는 `from_input`(`pointer`·`convert` 없음)으로만 채운다. 값은 task 기록이 아니라 풀 배정에서 읽는다.

- 원본 task 는 같은 그래프나 같은 workspace 의 v2 task 여야 한다. binding 은 의존성이기도 해서 원본이 끝나기 전에는 실행되지 않고, 삭제 보호·workflow 묶음·순환 검사·`task_graph` 의 `binding` 간선에 포함된다.
- 생성할 때 원본의 출력 타입에서 포인터 위치의 타입을 구해 필드 타입에 대입 가능한지 검사한다. 암묵 변환은 없다. `convert` 로만 바꾼다: `to_string`(int64·boolean·enum → 10진·`true`/`false`·값 문자열), `int64_to_float64`(정확히 표현되는 값만, 아니면 `out_of_range`), `assert`(값을 바꾸지 않고 실행 시 입력 스키마로 검사한다. `json` 출력 안을 가리킬 때 쓴다).
- 포인터가 optional 필드(기본값 없음)를 지나면 값이 없을 수 있다. 그러면 대상 필드도 optional 이거나 기본값이 있어야 한다. list 와 json 안의 위치는 실행 시 확인한다.
- `from_task` 는 그 원본 자신이 성공해야 한다. 원본이 실패하면 받는 task 는 건너뛴다(fallback 이 대신 성공해도 마찬가지). 원본이 경로 선택에서 빠졌으면(`branch_not_selected`) optional·기본값 필드는 비워 두고 필수 필드는 받는 task 를 건너뛴다. `one_of` 는 모든 원본이 끝날 때까지 기다리고 성공한 원본의 값을 쓴다. 성공한 원본이 없으면 필수 필드는 task 를 건너뛰고 optional 필드는 비워 둔다. 성공한 원본이 둘 이상이면 실행 시 input 단계에서 실패한다.
- `on_failure: continue_downstream` 과 `from_task` binding 은 함께 쓸 수 없다(값이 없는데 실행하게 된다). fallback 을 가진 task 를 `depends_on` 으로 기다리면서 그 task 만 `from_task` 로 받으면 거절하고 `one_of` 를 쓰라고 안내한다. v2 task 의 fallback 은 v2 task 여야 하고, fallback 이 실행된 v2 task 의 하위 작업은 대기하지 않고 건너뛴다.

#### 실행할 때

러너는 dispatch 직전에(풀 요소를 받고 v1 placeholder 를 치환한 뒤) binding 을 해석해 입력 값을 만들고 입력 스키마로 검사한다. 결과는 task 의 `input_snapshot` 에 저장한다: `resolved_at`, `value`(선언 타입대로 직렬화), `sources`(읽은 원본마다 필드·task·포인터와 값을 낸 원본 회차 `producer_attempt`), `execution`(실제로 넘긴 argv 요소·stdin 여부·custom params·agent 지시문과 새 세션 옵션·wait_barrier 의 barrier 이름), 실패 시 `failure`. 원본을 나중에 다시 실행해도 snapshot 은 바뀌지 않는다. `retry` 는 snapshot 을 지운다. 해석이나 검사에 실패하면 실행하지 않고 실패 단계 `input` 으로 끝난다(`error.location` 은 `/bindings/<필드>`).

입력은 `input_mapping` 이 정한 자리에만 값으로 들어간다. 원본 command 는 바꾸지 않으며 값 안의 `${...}`·`$(...)`·공백을 다시 해석하지 않는다.

| 키 | 대상 | 규칙 |
|---|---|---|
| `cwd` | `run` · 새 `agent` 세션 | 문자열 입력 포인터. 고정 cwd와 함께 쓸 수 없다. 실행 직전에 해석한 경로를 그대로 넘기며 제출할 때 존재 여부를 검사하지 않는다. |
| `args` | `run` | 입력 포인터 목록. 각 값을 argv 끝에 요소 하나로 붙인다. string·enum·int64·boolean 만 받는다(int64 는 10진, boolean 은 `true`/`false`). 원소가 `{"file": "<포인터>"}` 면 그 string 은 이미 있는 파일의 경로다(아래 입력 파일) |
| `stdin` | `run` | `true` 면 입력 전체를 wire 형식 JSON 한 문서로 stdin 에 쓴다(int64 는 10진 문자열). 별도 스레드에서 쓰고 닫으며, 명령이 읽지 않고 끝나도 결과는 종료 코드로 정한다 |
| `params` | `custom` | params 포인터 → 입력 포인터. params 의 그 자리에 값을 넣는다. 부모 object 는 원래 params 에 있어야 한다. 값은 내부 표현이라 int64 가 JSON 정수다. snapshot 의 `execution.params` 도 같은 JSON 정수라, 2^53 을 넘는 값은 JavaScript 같은 f64 소비자가 읽으면 바뀐다(정확한 값은 `input_snapshot.value` 의 10진 문자열) |
| `input_block` | `agent` | `true` 면 입력 전체를 wire 형식 JSON 블록(`Task input (JSON):` 머리말)으로 지시문 끝에 붙인다. snapshot 의 `execution.instruction` 이 실제로 보낸 지시문이다 |
| `session_options` | 새 `agent` 세션 | 옵션 객체를 담은 JSON Pointer. 빈 문자열은 입력 전체를 가리킨다. 정적 `session.options` 와 함께 쓸 수 없다. [새 세션 옵션](#새-세션-옵션) 참고. |
| `barrier` | `wait_barrier` | 기다릴 barrier 이름을 담은 입력 포인터. 그 자리는 string 이어야 한다. snapshot 의 `execution.barrier` 가 받은 이름이다 |

매핑하는 입력 위치는 항상 값이 있어야 한다. `reduce` 는 입력을 받지 않으므로 입력 스키마가 unit 이어야 한다. `wait_barrier` 도 `barrier` 매핑이 없으면 unit 이어야 한다. unit 이 아닌 입력을 받는 `agent` 는 `input_block`, 새 세션의 `cwd` 또는 `session_options` 매핑, 혹은 `from_input` 세션으로 입력을 사용한다.

#### run 입력 파일

run 은 이미 있는 파일의 경로를 argv 요소로 받을 수 있다. `input_mapping.args` 의 원소를 `{"file": "<입력 포인터>"}` 로 쓴다. 경로는 binding 이 주는 string(`literal` 이나 앞 task 의 출력)이다.

- Tasty 는 파일을 만들거나 지우거나 수명을 관리하지 않는다. 파일을 만드는 일과 정리하는 일은 workflow 를 짜는 쪽이 앞뒤 task 로 넣는다.
- 실행 직전(입력 해석 때) 그 경로가 지금 열리는 일반 파일인지만 본다. 내용은 읽지 않고, argv 에는 받은 경로를 그대로 넣는다. 파일을 여는 것은 프로그램이다.
- 상대 경로는 run 의 `cwd` 기준이다. `cwd` 가 없으면 상대 경로는 받지 않는다. Tasty 의 작업 디렉터리는 workflow 를 짜는 쪽이 알 수 없기 때문이다.
- 없거나, 디렉터리 같은 일반 파일이 아니거나, 열 수 없으면(권한 등) 실행하지 않고 실패 단계 `input`, `error.location` `/input_mapping/args/<i>/file` 로 끝난다. 메시지에 경로와 이유가 있다.
- 심볼릭 링크는 따라가 대상으로 판정하고, argv 에는 링크 경로를 그대로 넣는다. 디렉터리를 가리키는 링크와 끊긴 링크는 위와 같이 input 단계에서 실패한다.
- 확인한 뒤 프로그램이 열기 전에 파일이 사라지면 프로그램의 실패(실행 단계)다.
- 제출할 때 그 입력 위치가 string 이 아니거나 optional 이면 `/tasks/<i>/input_mapping/args/<j>/file` 로 거절한다. 모르는 키는 거절한다.

stdin 으로 파일 내용을 흘리는 방식 대신 경로를 argv 에 넣는다. 프로그램이 경로를 받으면 여러 파일을 받거나 파일 안을 오갈 수 있고(seek), 크기에 상한이 없으며, Tasty 가 내용을 복사하지 않는다. 내용이 stdin 으로 필요하면 프로그램 쪽에서 `sh -c 'my-tool < "$1"' sh` 처럼 바꾼다.

미리 만든 스크립트에서 쓰는 예. 파일은 스크립트가 만들고, 뒤 task 가 지운다.

```sh
#!/bin/sh
# lint-diff.sh <workspace id> — 지금의 diff 를 파일로 두고 검사한 뒤 지운다.
set -eu
diff_file=$(mktemp)
git diff > "$diff_file"
tasty agent task-graph-submit --graph "$(cat <<JSON
{"contract_version": 2, "tasks": [
  {"id": "lint", "command": {"kind": "run", "command": ["my-lint", "--diff"]},
   "input_schema": {"type": "object", "fields": {"diff": {"type": "string"}}},
   "bindings": {"diff": {"literal": "$diff_file"}},
   "input_mapping": {"args": [{"file": "/diff"}]},
   "on_failure": {"kind": "continue_downstream"}},
  {"id": "cleanup", "command": {"kind": "run", "command": ["rm", "-f", "$diff_file"]},
   "depends_on": ["lint"]}]}
JSON
)"
```

- `mktemp` 은 절대 경로를 돌려주므로 `cwd` 가 없어도 된다. 경로에 `"`·`\` 가 들어갈 수 있으면 JSON 문자열로 이스케이프해 넣는다.
- `lint` 가 실패해도 `cleanup` 이 돌도록 `continue_downstream` 을 쓴다.

wait_barrier 의 barrier 이름은 command 의 `name`(정적) 이나 `input_mapping.barrier`(입력) 중 정확히 하나로 정한다. 같은 그래프에서 두 방식을 섞어 써도 된다.

- 제출할 때 거절하는 경우(`-32602`, `error.data.location`):
  - 둘 다 있다: `/tasks/<i>/input_mapping/barrier`
  - 둘 다 없다: `/tasks/<i>/command`
  - `barrier` 가 가리키는 입력이 string 이 아니거나 optional 이다: `/tasks/<i>/input_mapping/barrier`
  - 정적 이름이 barrier 이름 규칙(memory 키 문자와 길이)에 맞지 않는다: `/tasks/<i>/command/name`
  - `barrier` 를 wait_barrier 가 아닌 task 에 썼다: `/tasks/<i>/input_mapping/barrier`
- 입력에서 받은 이름이 규칙에 맞지 않으면 실행하지 않고 실패 단계 `input`, `error.location` `/input_mapping/barrier` 로 끝난다.
- v1 `task_create` 의 wait_barrier 는 입력이 없으므로 `name` 이 필요하다(없으면 `-32602`).
- 이름의 barrier 가 없거나 시간이 지나면 지금처럼 실행 단계에서 실패한다. barrier 를 만드는 일은 그래프를 짜는 쪽이 정한다.

### task 레코드 크기

task 레코드는 memory 값 하나라 직렬화가 memory 값 상한(기본 1 MiB)을 넘으면 저장하지 못한다. 결과가 너무 크면 위 §실행 회차와 완료처럼 출력을 뺀 짧은 실패로 바꿔 기록하는데, 그 짧은 실패마저 들어가지 않으면 같은 보고를 계속 다시 내며 task 가 Running 에 머물고 permit 을 쥔다. 그래서 결과 없이도 레코드를 키우는 몫(정의, 실행 직전에 붙는 입력 snapshot, 치환한 command)을 결과 전 상한으로 막는다(`task/record_limit.rs`).

상한은 memory 값 상한(`config.toml` `[memory]` 의 `entry_max_mb`, 바이트로 `entry_max_bytes`)에 맞춘다. 결과 몫 256 KiB(`RESULT_ROOM_BYTES`)를 남긴 값과 768 KiB(`MAX_RECORD_BEFORE_RESULT_BYTES`) 중 작은 쪽이다. 그 값이 64 KiB(`MIN_RECORD_BEFORE_RESULT_BYTES`)보다 작으면 64 KiB 를 쓴다.

| memory 값 상한 | 결과 전 상한 | 결과 몫 보장 |
|---|---|---|
| 1 MiB(기본) 이상 | 768 KiB | 있다 |
| 320 KiB 초과 1 MiB 미만(설정은 MiB 단위라 쓰지 않는다) | 값 상한 − 256 KiB | 있다 |
| 320 KiB 이하(설정 `0`) | 64 KiB(최솟값) | 없다. 부팅 때 `memory entry limit leaves no room for a task result` 경고를 남긴다 |

- 정의에 드는 것: `name`, `command`(run 의 argv·`cwd`, custom 의 `params`, agent 의 지시 등), `metadata`(그래프면 넣어 준 `workflow` 포함), `on_failure`(inline fallback 정의), 계약(스키마, literal binding, 매핑, 후처리, 전이).
- 남은 256 KiB 는 짧은 실패 결과의 몫이다. 줄인 사유(4 KiB)의 사본 셋(상태·`typed_result.error`·v1 `result.error`), 접수 응답 머리, 회차 기록이 든다. 결과 전 레코드가 상한에 닿은 v2 custom 에 이스케이프가 가장 큰 사유(제어 문자, 바이트당 6배)로 줄인 실패와 다시 이스케이프하면 2배가 되는 64 KiB 접수 응답 머리를 함께 실은 레코드는 990,031 B 였다(시험 `a_shrunk_failure_always_fits_beside_a_definition_at_the_limit`).

| 시점 | 상한을 넘으면 |
|---|---|
| `agent.task_create`(CLI `task-create`) | 만들지 않는다. `-32602` 와 `invalid argument: task record too large: task <id>: the definition makes the task record <n> bytes, over the <상한> byte limit for a task before its result; …` |
| `agent.task_graph_submit`·`agent.task_graph_validate`(CLI `task-graph-submit`, `--dry-run`) | 아무것도 저장하지 않는다. `-32602`, `error.data` 의 단계는 `input`, `location` 은 그 task(`/tasks/<i>`) |
| 실행 직전 v1 출력 치환 | 실행하지 않고 `task output substitution: task record too large: task <id>: the command with substituted values makes the task record …` 실패로 끝낸다. 치환한 command 는 저장하지 않는다 |
| 실행 직전 v2 입력 해석 | 실행하지 않고 입력 단계 실패(`location` 은 `/bindings`)로 끝낸다. snapshot 의 `value`·`execution` 은 비운다 |
| 상한이 생기기 전에 저장된 레코드의 실행 | Running 으로 바꾸기 전에 재서 시작하지 않고 Ready 에서 바로 실패로 끝낸다. 사유는 고정된 `task record too large: the definition leaves no room for a result` 이고 상태에만 싣는다. 회차 기록·`started_at`·결과(v1 `result`, v2 `typed_result`)는 붙이지 않는다. 크기를 담은 자세한 사유는 warn 로그에 남긴다 |

- 사유는 모두 `task record too large: ` 로 시작해 다른 입력 오류와 구별된다.
- 상한은 저장할 그대로(초기 상태 포함) 잰다. 그래프는 활성화 전 상태(`waiting`)로 잰다.
- 이미 Running 인 옛 레코드는 바꾸지 않는다. 그 결과를 기록하지 못하면 위 보류 규칙을 따른다.
- 시작하지 않은 실패도 상태가 `ready` 에서 `failed` 와 고정 사유로 바뀌고 `finished_at` 이 붙는 만큼 커진다. memory 값 상한까지 남은 몫이 v1 은 94 B, v2 는 135 B(봉투 포함 전 직렬화 기준) 이상이어야 기록된다(시험 `an_old_record_just_under_the_memory_entry_limit_still_fails`). 그보다 작으면 실패도 기록하지 못해 Ready 로 남는다. 시작하지 않았으므로 회차 기록과 점유는 없고, 러너는 tick 마다 다시 시작을 시도하며 warn 로그를 남긴다(시험 `an_old_record_without_room_for_the_failure_stays_ready`). 레코드를 다시 쓰지 않는 `task-delete` 로 정리한다.
- 후처리 회차 진행(`attempt.postprocess` 에 저장하는 본 작업 응답, 256 KiB 까지)은 이 몫에 넣지 않았다.

### 그래프 제출

앞뒤 task 를 서로 참조하는 정의를 하나씩 만들면 중간에 일부가 실행될 수 있다. `agent.task_graph_submit` 은 그래프 전체를 받아 검증한 뒤 한꺼번에 활성화한다.

```json
{"graph": {"contract_version": 2,
   "types": {"Verdict": {"type": "enum", "values": ["pass", "revise"]}},
   "tasks": [
     {"id": "build", "command": {"kind": "run", "command": ["cargo", "build"]}},
     {"id": "report", "command": {"kind": "run", "command": ["notify"]},
      "input_schema": {"type": "object", "fields": {"code": {"type": "int64"}}},
      "bindings": {"code": {"from_task": "build"}},
      "input_mapping": {"args": ["/code"]}}]}}
```

- task 키: `id`(필수, 호출자가 정하는 task id), `name`, `command`, `depends_on`, `on_failure`, `metadata`, `input_schema`, `output_schema`, `bindings`, `input_mapping`, `allowed_exit_codes`, `merge_conflict`, `preprocess`, `postprocess`, `transitions`. 모르는 키는 거절한다. `command`·`on_failure` 안(`poll`·inline fallback 포함)의 모르는 키도 거절한다. 이 둘의 타입은 v1 `task_create` 와 저장된 기록도 읽으므로 타입 자체는 모르는 키를 무시한다. 그래프 제출만 값을 표지 값으로 바꿔 다시 읽어 보고 결과가 같은 키를 모르는 키로 본다(`params`·`metadata` 같은 JSON 값 필드 안의 키는 결과가 달라지므로 받는다). `types` 는 모든 task 가 함께 쓴다.
- 검증: id 형식과 중복(그래프 안·workspace), `depends_on`·fallback·reduce 입력·binding 원본의 존재, 계약과 binding 의 타입, 매핑, 전이(아래 절), 위 조합 규칙, 순환(전이 간선 포함). 그래프 task 의 command 에 v1 출력 placeholder(`${task.…}`)가 있으면 거절하고 binding 을 쓰라고 안내한다.
- 그래프 하나의 현재 상한은 1000개(MAX_GRAPH_TASKS)이며 초과하면 location: /tasks로 거절한다. 제출은 reply_task가 memory writer에 실행 단위 하나로 접수하고 완료 후 응답한다. 메인 루프는 writer 결과를 기다리지 않는다([저장 계약](../design/systems/storage-contract.md)).
- 실패하면 아무것도 저장하지 않고 `-32602` 로 답한다. `error.data` 는 실패 단계·task id·타입 오류와 함께 `location`(제출한 그래프 안의 JSON Pointer, 예: `/tasks/1/bindings/label`, 순환은 `/tasks`)을 싣는다. JSON 형식 오류(모르는 키, 필수 필드 누락, 타입이 다른 값)도 같다(`TaskGraphSpec::from_json`, `store/graph_parse.rs`). 형식 오류의 위치는 다음과 같다.
  - 모르는 키는 그 키다(`/tasks/0/bogus`, `/tasks/0/command/session/bogus`). 한 object 에 둘 이상이면 메시지가 말하는 키다.
  - 타입이나 값이 틀린 필드는 그 필드다(`/tasks/0/command/command`, `/tasks/0/on_failure/task`). 태그 enum(`kind`) 안의 오류도 `kind` 가 아니라 틀린 필드를 가리킨다. 틀린 것이 `kind` 값이면 `kind` 다.
  - 필수 필드가 빠졌으면 그 필드가 있어야 할 object 다(`/tasks/0/postprocess` 와 메시지 `missing field \`timeout_ms\``, `/tasks/0/command` 와 `missing field \`command\``). 명령 안에 적은 `workspace_id` 는 모르는 필드로 거절하고 그 자리(`/tasks/0/command/workspace_id`)를 알린다: 모든 task 는 호스트의 [workflow workspace](#workflow-workspace) 에서 돌므로 명령은 workspace 를 지정하지 않는다.
  - 위치를 더 좁힐 수 없으면 좁힌 데까지의 object 다(그래프 수준이면 `""`).
  - 판정은 정의를 조금씩 바꿔 다시 읽어 보는 방식이다. 키를 빼서 오류가 사라지는 자리로 내려가되, 빼서 그 키만 없다는 오류로 바뀌는 필수 키는 오류 메시지가 가리키는 값(모르는 키 이름, 틀린 값)을 그 키 안에서 바꿨을 때 오류가 달라질 때만 탓한다. 누락은 그 필드를 `null` 로 넣어 오류가 바뀌는 가장 깊은 object 다.
- 통과하면 task 를 활성화 전 상태로 모두 저장한 뒤 그래프 레코드(`tasty.agent.task_graph.<그래프 id>`, `tasty.task_graph/v1`) 하나를 쓰고 readiness 를 평가한다. 그래프 레코드가 없는 task 는 Ready 가 되지 않으므로 저장 도중 러너가 돌아도 실행되지 않는다. task 나 그래프 레코드를 쓰다 실패하면 저장한 task 를 지운다. 레코드를 쓴 뒤 readiness 반영이 실패하면 지우지 않고 `-32603` 으로 답하며 `error.data` 에 `graph_id`·`possibly_active: true`·`cause` 를 싣는다(복구는 아래 §한계). 응답은 `{valid, activated, graph_id, durability, tasks}` 다.
- 그래프 id 는 `g-<ms>-<순번>` 이며 task 의 `graph_id` 에 기록한다. `metadata.workflow` 가 없으면 그래프 id 를 넣어 workflow 로 묶는다. 그래프의 task 가 모두 삭제되면 그래프 레코드도 지운다.
- `agent.task_graph_validate` 는 같은 검증만 하고 저장하지 않는다(`{valid, activated: false, durability, tasks}`). CLI 는 `--dry-run` 이다.
- 그래프의 `durability` 는 `required`(기본) 또는 `best_effort` 다. memory 저장소가 대체 모드(`memory_init_fallback`, 재시작하면 사라진다)일 때 `required` 그래프는 검증·제출 모두 `-32602`(`error.data`: `location: /durability`, `store_durable: false`, `cause`)로 거절하고 아무것도 저장하지 않는다. `best_effort` 는 그대로 실행하되 재시작 복구를 약속하지 않는다. 판정은 `TaskService::task_graph_submit` 이 하므로(`AgentError::StoreNotDurable`) IPC 를 거치지 않는 호출자도 같다. 그래프 레코드에 `durability` 를 남기고, 제출 응답은 `durability` 와(대체 모드면) `durable: false` 를 싣는다.
- 러너는 켜지 않는다. 정지한 러너에서는 활성화된 task 가 Ready 로 남는다.

그래프 한도의 측정:

- 지금은 3단계와 하류 전파(`TaskStore::settle_waiting`)가 저장소 목록을 한 번 읽고 작업본을 갱신한다. 메모리 안의 readiness 그래프 재구성은 task 마다 남아 있어 비용은 여전히 제곱이지만 상수가 작다. `TaskStore::submit_graph` 를 같은 머신에서 번갈아 잰 값(dev 프로필, 3회 최소~최대)은 이전 구현이 200 개 178~539ms · 1000 개 3781~5441ms, 지금 구현이 200 개 38~85ms · 1000 개 181~488ms 다. 당시 구현의 1000개가 이전 200개와 같은 범위여서 상한을 정했다. 이 비교는 writer 이행 전의 알고리즘 측정이다. 초과는 `-32602`(`location: /tasks`)로 거절한다.
- 호스트 IPC 실측(격리 GUI 인스턴스, dev 빌드, 러너 정지, 제출 동안 다른 연결이 10ms 간격으로 `system.ping`, 측정 전 ping 기준선 0.09~0.10s):

  | 형태 | 제출 시간 | 제출 중 ping 최대 |
  |---|---|---|
  | 독립 1000(기존 task 1000 개가 있는 workspace, 1회) | 0.356s | 0.258s |
  | 독립 1000(새 workspace, 2회) | 1.515s / 0.390s | 1.404s / 0.285s |
  | 사슬 1000(새 workspace, 2회) | 0.354s / 0.391s | 0.247s / 0.285s |

  위 수치는 memory writer 이행 전 동기 IPC 경로의 과거 측정이며 현재 지연 보장이 아니다. 현재 경로의 상한은 1000이며 실행 위치는 위 writer 계약을 따른다. 이 문서에 현재 경로를 다시 실측한 값은 없다.

### workflow 실행

`workflow-submit`과 `workflow-run`의 `--dry-run`은 읽기 전용 `agent.workflow_validate`를 호출한다. 제출과 같은 정적 검사를 수행하고 `valid`, `activated: false`, `jobs`와 `tasks` 개수, `warnings`를 반환한다. 실행 ID를 발급하거나 요청 키를 제출에 사용하지 않는다.

사전 검사 범위와 실행 중 오류 처리의 기준은 [Workflow 엔진의 책임](../principles/performance-and-settings.md#workflow-엔진의-책임)을 따른다. 아래는 현재 제출과 실행에 적용되는 계약이다.

`agent.workflow_submit`(CLI `tasty agent workflow-submit <file|->`)은 job 여러 개를 실행 하나로 접수한다. job 은 그래프 제출의 그래프 하나이고, 앞 job 이 끝나고 시작 조건이 참이면 열린다.

```json
{"contract_version": 2, "name": "batch",
 "types": {"Verdict": {"type": "enum", "values": ["pass", "revise"]}},
 "jobs": [
   {"id": "issue_a", "graph": {"tasks": [{"id": "a_review", "...": "그래프 제출의 task 하나"}]},
    "result": {"verdict": {"from_task": "a_review", "pointer": "/verdict"}}},
   {"id": "merge", "needs": ["issue_a"], "start_when": "all_finished",
    "graph": {"tasks": [{"id": "merge_decide", "...": "",
      "bindings": {"a": {"from_job": "issue_a", "pointer": ""}}}]}}]}
```

- 키: `contract_version`(2), `name`, `version`(저장한 정의를 구분하는 이름표, 실행에는 쓰지 않는다), `types`(모든 job 이 함께 쓴다), `inputs`(아래 workflow 입력), `tasks`(아래 task 선언), `jobs`, `durability`. job 은 `id`(`[a-z0-9_-]` 1~64자), `needs`(같은 실행의 job id), `start_when`(`all_succeeded` 기본 · `all_finished`), `graph`(`tasks`), `result`(이름 → `{from_task, read?, pointer?}`, 이름은 `[a-z0-9_]` 1~64자, 64개 이하). 모르는 키는 거절한다.
- 검증: 그래프 제출의 검증을 job 마다 하고(`command`·`on_failure` 안의 모르는 키 거절 포함), 실행 전체에서 task id 가 서로 다르고 저장된 task 와도 겹치지 않는지, 지운 task 를 가리키던 참조가 저장된 task 에 남아 있는 id 가 아닌지(쓰면 실행 밖 참조가 새 task 에 다시 붙는다), job id 중복, `needs` 의 존재, job 사이 순환, task 합 1000 개 이하를 본다. 일반 참조(`depends_on`·`from_task`·전이·fallback·reduce 입력)는 같은 job 의 task 만 가리킨다. 다른 job 의 값은 `from_job` 으로만 받고 `from_job` 은 `needs` 안의 job 만 가리킨다. 저장 레코드 크기(결과 문서 골격 64 KiB, 실행 기록)도 미리 계산한다. 하나라도 실패하면 아무것도 저장하지 않고 `-32602` 와 `error.data.location`(제출 정의 안의 위치)으로 답한다. 메모리 저장소 대체 모드와 `durability`, 출력 placeholder, 점유 TTL 검사는 그래프 제출과 같다.
- 예약 키: 실행의 task 에는 엔진이 `metadata.workflow_run`(실행 id)·`metadata.workflow_job`(job id)을 넣는다. `task_create`·`task_graph_submit`·`workflow_submit` 은 task 의 `metadata` 나 `on_failure.inline` 정의(중첩 포함)의 `metadata` 에 이 두 키가 있으면 생성 때 거절한다. 실행 밖 task 의 참조(`depends_on`·binding·fallback·reduce 입력과 inline fallback 정의의 `depends_on_override`·fallback·reduce 입력)는 실행의 task 를 가리킬 수 없다. 실행의 task 와 그 inline fallback 은 같은 job 의 task 만 가리키고, 실패 때 inline fallback 을 만드는 순간에도 저장된 행과 다시 대조한다. 실행의 task 에는 `metadata.workflow` 를 넣지 않고, 호출자가 job task 에 그 키를 주면 거절한다.
- 접수: 모든 job 의 task 와 실행 기록(`tasty.agent.workflow_run.<실행 id>`, `tasty.workflow_run/v1`), job 기록(`tasty.agent.workflow_job.<실행 id>.<job id>`, `tasty.workflow_job/v1`, 처음엔 `pending`)을 원자 묶음 하나로 쓴다. 실패하면 아무 행도 남지 않는다. 실행 id 는 `w-<ms>-<순번>`, job 의 그래프 id 는 그래프 제출과 같은 `g-<ms>-<순번>` 이다. 요청의 멱등 키를 실행 기록의 `request_key` 로 남긴다. CLI 는 늘 멱등 키를 싣고(`--request-key` 로 정한다), 같은 키로 다시 보내면 첫 응답을 받는다. 보존 기간이 지난 뒤에는 `workflow-list --request-key <키>` 로 실행을 찾는다.
- 판정: job 은 `needs` 가 모두 끝났을 때 한 번 판정한다. `all_succeeded` 는 모두 성공일 때, `all_finished` 는 늘 연다. 열면 그래프 활성화 레코드를 쓰고 readiness 를 평가한다. 열지 않으면 job 을 `not_started` 로 끝내고 막은 job 과 그 상태(`not_started.blocking`)를 남기며, 그 job 의 task 는 `skipped`(skip 이유 `job_not_started`)가 된다. "열렸다"의 정본은 활성화 레코드이고, 이미 활성화된 job 은 다시 열지 않는다. job 은 task 가 모두 종결일 때만 끝난다(`unknown`·막힌 대기는 종결이 아니다). 끝난 상태는 성공 → `succeeded`, 실패·부분 실패 → `failed`, 그 밖(취소·skip 섞임) → `cancelled` 다. 모든 job 이 끝나면 실행이 `finished` 가 된다. 판정 하나에 필요한 쓰기는 메모리에서 모두 계산해 원자 묶음 하나로 쓰고, 바뀐 것이 없을 때까지 다시 훑는다.
- 판정이 도는 곳: 실행의 task 가 종결 알림을 남기면 알림 ack 와 같은 writer 단위에서 판정하고, 판정 묶음이 확정됐을 때만 ack 한다. 거절·저장 실패면 알림이 남는다. 러너는 5초마다 열린 실행을 다시 판정하고, 그 판정이 무언가 확정했으면 남은 종결 알림을 다시 전달해 ack 한다(새 종결 task 가 없어도). 호스트 시작 복원과 접수 직후에도 판정한다. 러너가 멈춘 workspace 는 다음 러너 시작이나 호스트 시작까지 판정이 미뤄진다.
- 결과 문서: job 이 끝나면 job 기록에 `{state, outputs, output_missing}` 를 굳힌다. `outputs` 는 `result` 의 이름마다 그 task 출력의 값이고, `read` 가 `session` 이면 그 agent task 가 쓴 세션 값(`{provider, surface_id}`)이다. 세션 값은 task 가 실패했어도 세션에 닿았으면 싣는다. 값이 없으면 `null` 과 함께 `output_missing` 에 `{name, reason}` 을 넣는다. 이유는 `not_succeeded`(task 가 성공하지 않음)·`no_session`(task 가 세션에 닿지 못함)·`absent`(출력에 그 위치가 없음)·`job_not_started`·`too_large` 다. 문서는 `min(256 KiB, memory 항목 상한 − 기록 봉투)` 안이어야 하며, 넘으면 직렬화 크기가 큰 출력부터(같으면 이름 순) `null` 로 비우고 `too_large` 와 원래 `bytes` 를 남긴다.
- workflow 입력: `inputs` 는 실행할 때 값을 받는 변수를 이름 → object 필드 선언(`type`·`optional`·`default`, `types` 의 이름 참조 가능)으로 적는다. 값은 제출 요청의 `inputs`(이름 → 값)로 주고, CLI 는 `--input NAME=VALUE`(문자열), `--input-file NAME=PATH`(파일의 글을 문자열로), `--input-json NAME=JSON` 으로 받는다. `--input-file` 은 명령을 실행하는 순간 그 머신에서 파일을 읽어 값으로 보내므로, 실행은 파일 경로가 아니라 그때의 글을 갖는다. 파일은 UTF-8 이어야 하고 읽지 못하면 제출하지 않는다. 제출 때 값을 선언한 타입으로 검증하고 기본값을 채운다. 빠진 필수 입력, 타입이 다른 값, 선언하지 않은 이름, 선언 없는 workflow 에 준 값은 `/inputs…` 위치로 거절한다. 검증한 값은 실행 기록의 `inputs` 에 남고 실행 내내 바뀌지 않는다. task 는 binding `{"from_input": "<이름>", "pointer"?: "<JSON Pointer>", "convert"?: ...}` 으로 읽는다. 타입 검사와 값이 빠질 수 있는 경우의 규칙은 `from_task` 와 같다. 선언하지 않은 입력을 읽거나 workflow 밖의 task 가 `from_input` 을 쓰면 `…/bindings/<필드>/from_input` 위치로 거절한다. 입력은 의존성이 아니라서 대기 판정이 없다.
- task id: 정의가 적은 task id 는 그 정의 안에서만 쓰는 이름이다. 엔진은 저장할 때 앞에 실행 id 를 붙여 `<실행 id>.<id>` 로 만들고(예: `w-1797230996847-000000.check`), 정의 안의 참조(`depends_on`·binding 의 `from_task`·`one_of`·세션 `from_task`·reduce 입력·fallback·전이 대상·`result`)도 같이 바꾼다. 그래서 같은 정의를 여러 번 실행해도 저장된 task 와 id 가 겹치지 않는다. 제출 응답의 `task_ids`, `workflow_get`, `task_get`·`task_cancel` 같은 task 명령은 저장 id 를 쓴다. 이 실행이 선언하지 않은 id 는 바꾸지 않으므로 다른 실행이나 실행 밖의 task 를 가리키는 참조는 그 이름 그대로 거절된다.
- task 선언과 참조: 최상위 `tasks: {"<이름>": {…}}` 에 task 를 이름(`[a-z0-9_-]` 1~64자)으로 선언하고, job 그래프의 task 가 `{"id": "<task id>", "use": "<이름>", …}` 으로 참조한다. 선언은 task 가 받는 입력의 형식과 하는 일을 담는다(`command`·`input_schema`·`output_schema`·`input_mapping`·`metadata`·`name`·`allowed_exit_codes`·`merge_conflict`·`postprocess`). 값이 어디서 오는지와 그래프 안의 자리는 참조하는 쪽이 적는다(`id`·`bindings`·`depends_on`·`on_failure`·`transitions`). 선언에 참조하는 쪽의 키를 적거나 참조하는 쪽에 선언의 키를 적으면 그 키의 위치(`/tasks/<이름>/<키>`, `/jobs/<i>/graph/tasks/<j>/<키>`)로 거절하고, 없는 이름을 참조하면 `…/use` 로 거절한다. 선언은 다른 선언을 참조하지 않는다. 참조는 읽을 때 선언으로 풀리므로 그 뒤의 검증과 저장은 task 를 직접 적은 정의와 같고, 같은 선언을 한 job 에서 다른 값에 이어 여러 번 쓸 수 있다. task 를 job 안에 직접 적는 방식도 그대로 쓴다.
- task 정의: task 는 정의 파일과 따로 저장할 수 있고, job 그래프의 자리는 `{"id": "<자리 id>", "task": "<task id>", "bindings", "depends_on", "on_failure", "transitions"}` 로 그 task 를 가리킨다. inline fallback 도 `{"task": "<task id>"}` 로 가리킬 수 있다. 이때 엔진이 fallback 에서 받는 내용은 `name`(필수)·`command`·`metadata` 뿐이라 다른 키가 있는 task 는 제출이 거절된다.
  - 파일: Tasty 데이터 폴더의 `tasks/<task id>/<판 id>.json`. 내용은 `name`·`command`·`input_schema`·`output_schema`·`input_mapping`·`allowed_exit_codes`·`merge_conflict`·`preprocess`·`postprocess`·`metadata`·`placement`·`labels` 다. 다른 task 나 workflow 를 가리키는 내용(하위 workflow 호출, `reduce`, `session.kind` 가 `from_task` 인 agent)과 `workspace_id` 는 거절한다.
  - 타입: task 정의는 workflow 정의의 `types` 없이 읽힌다. 정의에서 task 를 꺼낼 때 `{"ref": "<이름>"}` 으로 쓴 타입을 내용에 풀어 적고(`types` 는 정의에 그대로 남는다), `task-def-save` 는 이름으로만 적은 타입이 있으면 그 위치와 함께 거절한다.
  - 판: 판 id 는 키를 정렬한 내용의 SHA-256 앞 16바이트(16진수 32자)다. 같은 내용은 같은 파일이고 판은 고쳐 쓰지 않는다. 정의가 task 를 가리키면 가장 늦게 저장한 판(지금 판)을 쓴다. 예전 내용을 다시 저장하면 그 판이 지금 판이 된다.
  - id: `task-def-save --id <id>` 로 준 id(`[a-z0-9_-]` 1~64자), 주지 않으면 내용에서 만든 `t-<판 id>` 다. `t-` 뒤에 16진수 32자인 id 는 그 내용의 id 일 때만 받는다.
  - 명령: `tasty agent task-def-save <파일> [--id I]` 는 `{id, version, path}` 를, `task-def-list` 는 `{tasks: [{id, name, current, path, versions}]}` 를 낸다(`versions` 는 오래 저장한 순). `task-def-get <id[@판 id]>` 는 `{id, version, path, task}` 를 낸다. `task-def-delete <id>` 는 모든 판을 지우며, 저장된 workflow 정의가 그 task 를 가리키면 `이름@버전` 을 알리고 거절한다. 정의나 정의 폴더를 읽지 못하면 그 위치를 알리고 지우지 않는다. 네 명령은 폴더만 다루고 호스트와 통신하지 않는다.
  - 손으로 고친 파일: 내용이 파일 이름의 판 id 와 맞지 않으면 그 위치를 알리고 읽지 않는다. 내용을 바꾸려면 `task-def-save` 로 저장한다.
- 배치: job 그래프의 task(선언한 task 포함)는 `placement` 로 어디서 돌지를 정한다. 적지 않거나 `"local"` 이면 이 머신의 runner 가 바로 실행한다. `"network"` 면 [머신 목록](../features/machines/index.md)에 등록된 머신 가운데 하나에 실행을 맡기고 출력만 돌려받는다. `labels: [..]` 는 고를 머신이 모두 가져야 하는 라벨이고 `"network"` 와 함께만 쓴다. `placement` 와 `labels` 는 선언 쪽 키다(`use` 로 참조하는 자리에는 적지 않는다).
  - 맡길 수 있는 것은 `run` task 와 `agent` task 이고, 입력은 object `input_schema` 이거나 없어야 한다. 그 밖의 값은 `…/placement`, `…/labels`, `…/command/kind`, `…/input_schema` 위치로 거절한다.
  - `agent` task 는 부모 surface 를 적지 않은 새 세션(`"session": {"kind": "new"}`)만 맡길 수 있다. 맡은 머신에는 이 머신의 surface 도 다른 task 의 세션도 없으므로 `existing`·`from_task`·`from_input` 은 `…/command/session`, `parent_surface` 는 `…/command/session/parent_surface` 위치로 거절한다. 넘기는 정의에는 `close_when_done: true` 를 넣어, task 가 끝나면 맡은 머신이 그 세션을 닫는다. 그 세션은 이 머신에서 이어 쓸 수 없으므로 앞 대화가 필요한 일은 필요한 글을 입력 값으로 넘긴다(`--input-file`, `from_task` 출력). 후처리가 없으면 출력은 마지막 답변(string)이다.
  - 역할이 [네트워크의 `master`](../features/network-nodes/index.md)인 Tasty 에서는 네트워크 노드가 후보와 순서를 정한다. 후보는 연결된 노드와 머신 목록에 올라 있을 때의 이 머신이고, 라벨은 각 머신이 자기 설정에 적은 것이다. 요청은 허브를 거쳐 가며 순서는 가중치 식이나 추첨으로 정한다. 맡긴 뒤의 판정(한 번만 실행, 오류, 취소)은 아래와 같다. 이 갈래는 `tasty-network-nodes` 의 `WorkflowNodes` trait 만 부르고 실행을 요청 키로만 가리킨다. 아래의 "후보"와 "고르는 규칙"은 마스터가 아닌 Tasty 의 것이다.
  - 후보는 머신 목록에 있는 것뿐이다. 이 머신 자신도 목록에 올려 두었을 때만(`tasty tool machine add <이름> --this`) 후보가 되고, 그때는 다른 머신과 같은 규칙으로 고른다. 올려 두지 않으면 `"network"` task 는 이 머신에서 돌지 않는다.
  - 고르는 규칙: 라벨이 모두 맞는 머신만 후보다. 후보마다 예산 한도와 지금 쓰는 양을 물어, `metadata.resources` 의 요청을 더 받고도 한도 안인 머신을 남는 비율(CPU·메모리 가운데 더 빠듯한 쪽)이 큰 순서로 시도한다. task 가 쓰는 이름 붙인 한도와 맡은 머신에서 받을 풀(`take` 필드)을 정의하지 않은 후보는 빼고, 모든 후보가 그러면 기다리지 않고 실패한다([자원 풀](#자원-풀)의 "다른 머신에 맡긴 task"). 맡은 머신은 자기 예산 장부로 다시 판정해 받을 수 없으면 거절하고, 그러면 다음 머신으로 넘어간다. 제출을 보낸 뒤 답을 받지 못했으면 그 머신이 받았을 수 있으므로 다른 머신으로 넘어가지 않는다(아래 "한 번만 실행"). 받을 머신이 지금 없으면 3초 뒤 다시 고른다. 등록된 머신이 없거나 라벨이 맞는 머신이 하나도 없으면 기다리지 않고 실패한다.
  - 넘어가는 것: task 정의(명령·`input_mapping`·`postprocess`·`allowed_exit_codes`·`metadata`)와 해석을 마친 입력 값, 정의의 `types`. 맡은 머신은 자기 [workflow workspace](#workflow-workspace) 에서 그 task 하나를 단독 실행하고(`agent.workflow_submit` 의 `task`), 자원 요청은 그 머신의 예산에서 잡힌다. 파일이나 작업 폴더는 옮기지 않으므로 `cwd` 와 명령의 경로는 맡은 머신의 것이어야 한다.
  - 이 머신에 남는 것: task 의 `id`·`name`·`depends_on`·`bindings`·`on_failure`·`transitions`, 입력·출력의 타입. `metadata` 는 남지 않는다(자원 요청은 맡은 머신에서 판정한다). `take` 로 받는 요소 필드는 이 머신에서 일반 값이 되고 요소는 맡은 머신이 자기 풀에서 받는다. 저장되는 task 는 `ipc_method` 가 `machines.run` 인 custom task 이고 원래 정의는 그 `params.definition` 에 들어 있다. 출력의 타입은 적은 `output_schema`, 없으면 `postprocess` 의 형식(json·text), 그것도 없으면 종료 코드(int64)다.
  - 진행 상태: task 의 접수 응답(`accepted`)에 `{"state": "placing"|"waiting"|"running"|"unreachable", "machine", "request_key"|("workflow", "run_id"), "runner_instance"?, "reason"?}` 로 남는다. `runner_instance` 는 이 머신이 러너를 켠 때의 맡은 머신 호스트(`system.info` 의 `instance_id`)다(아래 "맡은 머신의 재시작"). 접수한 것을 알기 전에는 제출의 멱등 키(`request_key`)를, 안 뒤에는 `workflow` 와 `run_id` 를 싣는다. 네트워크의 머신에 맡겼으면 `device_id`(그 머신의 기기 ID)가 더 있고, 접수한 것을 안 뒤에도 `workflow`·`run_id` 대신 `request_key` 와 `"accepted": true` 를 싣는다. 다시 보내지 않기로 한 제출이면 `"submission": "ran"|"key_taken"` 을 더한다(아래 "제출의 오류"). 같은 값을 실행 handle 의 `placed` 에도 저장하고, 호스트가 다시 뜨면 handle 의 기록으로 같은 실행을 이어 기다린다. handle 에 `placed` 가 없으면 접수 응답에서 읽는다(0.17.3 까지는 접수 응답에만 적었다). 재시도가 접수 응답을 지우므로, 호스트가 다시 뜨거나 러너를 시작할 때 접수 응답의 맡긴 곳을 handle 로 옮겨 적는다. 이 저장이 실패한 채 다음 러너 시작 전에 취소와 재시도가 이어지면 맡긴 곳을 잃어, 앞 회차의 실행을 회수하지 못하고 점유를 먼저 놓을 수 있다. 맡긴 곳을 아는 기록은, 남은 실행이 없는 것을 확인해 `waiting` 으로 돌아갈 때만 비운다. 기록을 읽지 못하면 없는 것으로 보지 않고 다음 조회에서 다시 읽는다. 맡은 머신의 실행이 실패하면 그 사유를 실어 이 task 가 실패한다.
  - 한 번만 실행: 제출을 보내기 전에 보낼 머신과 멱등 키를 먼저 저장한다(`"state": "placing"`). 접수했는지 모르면(접속 끊김, `-32061`, 저장 실패가 아니면서 `data.outcome` 이 `unknown` 인 오류, 답을 받기 전에 이 호스트가 꺼진 경우) 다른 머신으로 넘어가지 않고, 그 머신에 다시 닿을 때까지 기다려 `agent.workflow_list` 에 그 `request_key` 를 주어 접수한 실행을 찾는다. 있으면 그 실행을 이어 기다리고, 없으면 그 머신에 같은 키로 다시 맡긴다. 같은 요청이라, 처음 제출이 뒤늦게 닿아도 그 머신은 다시 실행하지 않고 앞의 답을 돌려준다. 실행 기록의 `request_key` 로 찾으므로 맡은 머신이 다시 시작해 workspace 를 복원했거나 멱등 키의 보존 기간이 지났어도 같은 실행을 찾는다. 접수하지 않은 것을 확인한 뒤 다시 고를 때는 새 키를 쓴다. 맡은 머신은 자리가 없다는 답도 키와 함께 보관하므로 같은 키로는 자리가 난 뒤에도 그 답이 돌아오기 때문이다. 다시 고르기를 기다리던 중(`waiting`)에 이 호스트가 다시 시작해도 새 키로 시작한다. 조회한 머신에 해석하지 못한 실행 기록이 있으면(`agent.workflow_list` 응답의 `unreadable`) 그것이 이 제출의 실행일 수 있으므로, 실행이 없다고 보지 않고 자리를 지키며 다시 묻는다. 이 필드를 내지 않는 머신(0.17.3 까지)에서는 그런 기록이 있어도 실행이 없는 것으로 읽는다. 키에는 회차마다 무작위 값을 넣는다. workspace·task 의 id 는 같은 머신에 맡기는 다른 Tasty 에서도 같을 수 있는데, 키가 같으면 그쪽의 실행을 이어받거나 취소하게 되기 때문이다. 같은 요청을 한 번만 실행하는 것은 맡은 머신이 키를 기억하는 동안만 보장된다(아래 "키의 보존 범위").
  - 맡은 머신의 오류: 맡기기·이어받기·기다리기·취소가 [오류 계약](api-conventions.md)에 따라 같은 판정을 쓴다(`runner_host/network/machine.rs` 의 `meaning`). 다시 걸라는 답(`-32062`·`-32065`·`-32066`·`-32067`)이면 자리를 유지하고 3초 뒤 다시 보낸다. 결과를 모르는 답이면 조회로 확인한다. 최종으로 읽는 것은 실행이나 workspace 가 없다는 답(메시지가 `unknown workflow id:` 로 시작하거나 `no live workspace <id>` 인 `-32602`, 그리고 `run_not_found`)과, 제출한 정의를 받지 않는다는 답(제출의 `-32602` 등)뿐이다. 조회가 그 밖의 오류로 실패하면 자리를 지키고 다시 묻는다. 실행 기록이 있지만 해석하지 못했다는 답은 `-32603` 이라 실행이 없다는 답과 다르다(0.17.3 까지의 머신은 모양이나 형식 표지가 다른 기록에도 `-32602` 로 답하므로 메시지로 가른다).
  - 제출의 오류: 다음 답은 제출에만 따로 뜻이 있다.
    - 저장했는지 모름: `data` 에 `storage_failure` 와 `"outcome": "unknown"` 이 함께 있는 `-32603` 이다. 맡은 머신이 접수를 쓰다가 디스크 오류를 만나면(`disk_full`·`io` 등) 이 답을 낸다. 그 머신의 writer 가 요청을 끝낸 뒤의 답이므로 바로 멱등 키로 실행을 찾는다. 있으면 그 실행을 이어 기다리고, 없으면 아래의 저장하지 못함과 같다. 조회하지 못하면 접수했는지 모르는 제출로 둔다. 취소 중에 받은 답도 같다.
    - 저장하지 못함: `data.outcome` 이 없는 `-32603`(쓰기 큐 포화, 종료 중인 writer, 트랜잭션을 시작하지 못한 저장 실패, 저장소의 거절, 본문 panic)과 저장소의 용량·크기 상한 `-32007`(`quota_exceeded`·`value_too_large`)이다. 접수는 원자 묶음 하나라 남은 것이 없다. 다음 머신으로 넘어가고, 받을 머신이 없으면 3초 뒤 새 키로 다시 고른다. 맡은 머신은 이 오류도 키와 함께 보관하므로 같은 제출이 뒤늦게 닿아도 실행하지 않는다.
    - 이미 실행됐고 답이 없음(`-32064`): 다시 보내지 않고 키로 조회만 한다. 실행이 있으면 이어 기다리고, 없으면 "확인할 수 없는 실행"으로 끝낸다.
    - 다른 요청이 키를 씀(`-32063`): 같은 제출을 다시 보내지 않는다. 앞의 제출과 이번 제출의 모양이 다를 때(그 사이 이 머신의 Tasty 버전이나 맡은 머신의 workspace id 가 바뀐 경우) 생긴다. 새로 고르는 중이면 그 키의 실행을 조회해, 있으면 이어 기다리고 없으면 저장하지 못한 것과 같이 처리한다. 접수했는지 모르는 제출을 다시 맡기던 중이면 `-32064` 와 같다.
    - 그 밖의 코드는 실행 여부를 알 수 없는 것으로 보고 자리를 지킨다. 요청 게이트의 `-32000` 과 권한 정책의 `-32007`(`cap_blocked`)은 실행 전의 거절이지만 키와 함께 보관되지 않아, 앞의 제출이 뒤늦게 닿으면 실행될 수 있으므로 여기에 든다.
  - 키의 보존 범위: 맡은 머신은 키를 메모리에 10분, 256개, 응답 합계 4 MiB 까지 남긴다. 넘으면 오래된 것부터 지우며 처리 중인 요청의 키도 지울 수 있다. 다시 시작하면 모두 사라진다. 그 범위 안에서는 같은 제출이 여러 번 닿아도 한 번만 실행된다. 그 밖에서는 다음과 같다.
    - 이어받기: 접수를 마친 실행은 키가 사라진 뒤에도 실행 기록으로 찾으므로 또 맡기지 않는다. 조회할 때 아직 처리 중이거나 닿지 않은 제출은 조회에 나오지 않으므로, 키까지 사라진 뒤 다시 맡기면 두 번 실행될 수 있다.
    - 취소: 키를 먼저 차지한 뒤 조회하므로 그때까지 접수된 실행은 취소한다. 차지한 키가 사라진 뒤에 닿거나 처리되는 제출은 막지 못한다.
    - 다시 시작하면 그 머신이 이미 받은 요청은 함께 사라지지만, 아직 닿지 않은 요청(중간의 중계나 연결이 쥐고 있는 것)은 남는다. 그것이 새로 시작한 머신에 닿으면 실행될 수 있다.
  - 확인할 수 없는 실행: 맡겼거나 맡겼을 수 있는 실행을 그 머신이 모른다고 답하면 task 는 실패가 아니라 `unknown`(`reason` 머리말 `dispatch outcome unknown:`)으로 끝난다(아래 "한계"의 `unknown` 과 같다). 실패했을 때의 fallback 과 재시도를 시작하지 않으며, 맡은 머신에서 효과를 확인한 뒤 `retry`·`cancel` 로 정한다.
  - 맡은 머신의 재시작: 다시 시작한 Tasty 의 runner 는 저절로 켜지지 않는다. 이 머신은 runner 를 켠 때의 호스트를 `runner_instance` 로 적어 두고, 접수가 확인된 실행을 기다리는 동안 지금 호스트의 `instance_id` 를 3초마다 비교한다. 다르면 그 호스트의 runner 를 켜 달라고 요청하고 새 값을 적는다. 같은 주소에서 바로 다시 떠 조회가 한 번도 실패하지 않아도 알아보며, 같은 호스트면 접속이 끊겼다 이어졌어도 요청하지 않는다. 사람이 멈춘 runner 일 수 있기 때문이다. 접수했는지 모르는 제출을 이어받을 때 그 실행을 찾았으면, 실행의 상태를 먼저 읽고 같은 기준으로 정한다. 찾은 실행이 없어 다시 맡길 때는 호스트가 바뀌었으면 제출하기 전에 켠다. 적어 둔 값이 없거나(이 값을 적지 않던 버전의 기록) 그 머신이 `instance_id` 를 주지 않으면, 새로 접속했을 때 한 번 요청한다. 응답의 `running` 이 참이 아니면 켜지지 않은 것이므로(앞의 runner 가 멈추는 중 등) 3초 뒤에 다시 요청한다. 확인하는 것은 실행이 끝나지 않았고, 그 task 가 시작한 것으로 적혀 있거나(`waiting_on` 의 상태가 `running`) job 판정만 남았을 때(`judgment_pending`)뿐이다. task 가 아직 시작하지 않은 것으로 적혀 있으면(`ready`) 켜지 않는다. 그 머신이 프로세스를 띄운 뒤 적기 전에 꺼졌을 수 있어, 켜면 두 번 실행될 수 있기 때문이다. 그때는 맡은 머신에서 실행 여부를 확인하고 runner 를 켠다. runner 는 호스트에 하나라, 켜면 그 호스트의 다른 `ready` task 도 시작한다. 그 가운데 프로세스를 띄운 직후 적기 전에 꺼진 task 가 있으면 두 번 실행될 수 있다. 새 task 를 맡기느라 runner 를 켤 때도 같다.
  - 맡은 머신의 결과 불명: 맡은 머신의 task 가 `unknown` 이 되면 그 실행은 저절로 끝나지 않으므로 이 머신의 task 도 위의 "확인할 수 없는 실행"과 같이 `unknown` 으로 끝낸다. 이어서 그 머신의 실행을 취소하고, 정리를 확인한 뒤 점유를 돌려준다. 앞 호스트가 띄운 `run` 의 종료 코드는 다시 시작한 뒤에 받을 수 없으므로(아래 "한계"), 실행 중에 다시 시작한 호스트(GUI·headless)의 실행은 프로세스가 끝났을 때 이렇게 끝난다.
  - 취소: task 를 취소하면 맡은 머신의 실행도 취소한다. 러너가 꺼져 있거나 호스트가 다시 시작한 뒤라도 저장된 기록으로 취소한다. 그 머신이 실행의 프로세스까지 정리한 것을 확인할 때까지 task 의 handle 을 남기고 그 task 의 새 회차를 시작하지 않는다(아래 "점유가 먼저 풀리는 경우"와, 위 "진행 상태"에서 옮겨 적지 못한 0.17.3 의 기록은 예외). 취소 직후 러너가 취소를 보기 전에 재시도해도 같다. 앞 회차의 회수가 끝난 뒤에 재시도한 회차를 시작한다. 확인하지 못하면 3초마다 다시 시도한다(한 번에 10분까지. 러너가 켜져 있으면 이어서, 아니면 다음 러너 시작이나 호스트 시작 때 다시 한다). 취소가 아니어도 실행이 끝났을 때 프로세스가 남아 있으면(시한이 지난 task 등) task 의 결과는 바로 확정하고 점유만 같은 방법으로 남긴다.
    - 프로세스 확인: 실행이 `finished` 여도 프로세스는 아직 살아 있을 수 있다. 그래서 `agent.workflow_delete` 의 미리보기(`dry_run`)를 묻는다. 그 머신은 프로세스가 끝난 것을 확인하지 못한 task 가 있으면 거절한다. 미리보기는 아무것도 지우지 않는다. 이 조회는 배치를 맡을 수 있는 모든 버전(0.16.0 부터)에 있다. 0.17.3 까지의 머신은 취소와 동시에 시작되던 프로세스와 handle 목록 읽기 실패를 거절 사유로 보지 않으므로, 그 경우에는 프로세스보다 점유를 먼저 놓을 수 있다.
    - 접수했는지 모르는 제출: 먼저 멱등 키로 실행을 찾는다. 없으면 아직 처리되지 않았을 수 있으므로, 같은 키로 존재하지 않는 실행의 삭제 미리보기를 보내 키를 먼저 차지한다. 그러면 제출이 뒤늦게 닿아도 `-32063` 으로 거절되어 실행되지 않는다. 그 머신이 이미 아는 키라고 답하면 같은 제출을 다시 보내 앞의 답을 받고, 접수한 실행이면 취소한다. 앞의 답이 저장했는지 모른다는 것이면 조회로 정한다. 다시 보내지 말라는 답(`-32063`·`-32064`)은 받은 즉시 handle 의 `placed` 에도 적으므로, 적은 뒤에는 호스트가 다시 시작해도 다시 보내지 않는다. 저장하지 못하면 다음 시도에서 접속과 조회보다 먼저 다시 적는다. 저장하지 못한 바로 그 시도의 조회에서 실행을 찾았을 때만 다시 적지 않고 그 실행을 취소한다. 적기 전에 호스트가 꺼지거나 시도 상한(10분)에 닿으면, 다음 회수가 같은 키의 제출을 한 번 더 보낼 수 있다. 키가 남아 있으면 같은 거절을 다시 받아 실행되지 않고, 키를 차지하려던 요청과 다시 보낸 제출 사이에 키가 만료됐으면 새로 접수될 수 있다. 실행의 id 를 받으면 같은 시도에서 취소를 요청한다. 앞의 답이 `-32064` 면 다시 보내지 않고 조회하며, 조회에 없으면 남은 실행이 없는 것으로 본다. `-32063` 이면 다시 보내지 않고, 실행이 조회되거나 키가 만료돼 직접 차지할 때까지 점유를 남긴다. 막을 수 있는 범위는 위 "키의 보존 범위"와 같다.
    - 정리를 끝내는 답: 실행이나 workspace 가 없다는 답이면 취소할 대상이 없으므로 정리를 끝낸다. 그 머신이 목록에 없으면 닿을 길이 없어 확인할 수 없으므로 점유를 남기고, 같은 이름으로 다시 등록하면 이어서 취소한다.
    - 점유가 먼저 풀리는 경우: 다음 경우에는 맡은 머신의 프로세스가 아직 돌고 있어도 점유가 풀릴 수 있다.
      - 맡긴 `agent` task: 맡은 머신은 task 가 끝나면 세션을 닫으라고 요청하고 닫히기를 기다리지 않은 채 정리를 마친다. 이 머신에서 도는 `agent` task 와 같은 기준이다.
      - 응답을 잃은 custom 요청(맡긴 `agent` task 가 세션을 여는 요청 등): 맡은 머신이 요청의 응답을 기다리다 다시 시작하면 결과 불명으로 끝내며 점유를 놓는다. 요청이 시작한 일은 이어지고 있을 수 있지만 확인할 프로세스가 없다. 이 머신에서 도는 custom task 도 다시 시작하면 확인 없이 점유를 놓으므로 같은 기준이다.
- task 단독 실행: 제출 요청에 `task: "<이름>"`(CLI `--task <이름>`)을 주면 정의의 job 은 실행하지 않고 선언한 그 task 하나만 실행한다. 그 task 의 `input_schema` 필드가 그대로 이 실행의 입력이 되어 `inputs`(CLI `--input`·`--input-file`·`--input-json`)로 채운다. `input_schema` 는 object 이거나 없어야 한다. 실행은 job `task` 하나와 그 이름을 id 로 하는 task 하나(저장 id `<실행 id>.<이름>`)로 이뤄지고, task 의 출력은 job 결과의 `output` 으로 나온다.
- 정의 저장: 정의는 Tasty 데이터 폴더의 `workflows/<이름>/<버전>.json` 에 파일로 보관한다. `tasty agent workflow-def-save <파일> [--name N] [--version V]` 가 저장하고(이름·버전은 옵션, 없으면 정의의 `name`·`version`, 버전이 없으면 `1`), 저장한 파일에 그 이름과 버전을 적는다. 같은 이름·버전은 바꿔 넣는다. 이름은 `[a-z0-9_-]` 1~64자, 버전은 영문자·숫자·`.`·`_`·`-` 1~64자이고 `.` 으로 시작하지 않는다. 저장할 때 정의 안에 적힌 task(자리에 직접 적은 것, `tasks` 의 선언, inline fallback, 하위 호출이 품은 정의의 task)를 꺼내 내용에서 만든 id 로 task 정의에 저장하고 자리에는 `task` 만 남긴다. 선언의 이름은 내용에 `name` 이 없으면 `name` 이 된다. 저장한 정의에는 `tasks` 와 `use` 가 남지 않는다. task 정의가 될 수 없는 내용은 자리에 그대로 남는다. 출력의 `tasks` 가 꺼낸 task 다. `workflow-def-list` 는 `{definitions: [{name, version, path}]}` 를 이름 순, 이름 안에서는 오래 저장한 순으로 낸다. `workflow-def-delete <이름@버전>` 은 그 버전을, `<이름> --all` 은 모든 버전을 지우고, 버전 없이 `--all` 도 없으면 거절한다. 세 명령은 폴더만 다루고 호스트와 통신하지 않으므로, 다른 곳에서 받은 저장된 정의 파일을 같은 자리에 두면 그대로 목록에 나온다. `tasty agent workflow-run <이름[@버전]> [--input …] [--input-file …] [--input-json …] [--task T] [--request-key K]` 는 저장한 파일을 읽어 `workflow-submit` 과 같은 요청을 보낸다. 버전을 생략하면 가장 최근에 저장한 것을 쓴다. `--task` 는 정의의 job 자리가 가리키는 task 를 자리 id, task id, task 의 `name` 가운데 하나로 고른다. 하위 호출이 품은 정의와 fallback 의 task 는 보지 않는다. 서로 다른 task 가 둘 이상 맞으면 거절한다. 고른 글이 선언 이름의 형식(`[a-z0-9_-]` 1~64자)이 아니면 실행의 task 이름은 task id 가 된다. 저장한 정의에는 선언이 남지 않으므로, 어느 job 도 쓰지 않는 선언, 하위 workflow 호출 같은 task 정의가 될 수 없는 선언, 내용에 다른 `name` 을 적은 선언의 선언 이름은 `workflow-run --task` 로 고를 수 없다. 그런 선언은 `workflow-submit <파일> --task` 로 실행한다.
- 저장된 정의의 모양: 자리와 inline fallback 은 `task` 에 task id 를 적는다. task 정의가 될 수 없는 내용만 자리에 직접 적혀 있고, 하위 호출이 품은 정의도 같은 규칙이다. 이 모양이 아닌 파일은 `workflow-run` 과 하위 호출이 파일과 자리의 위치를 알리고 거절한다. 저장된 파일을 읽는 명령은 그 파일을 고쳐 쓰지 않는다.
- 참조 풀기: `workflow-submit` 과 `workflow-run` 은 요청을 보내기 전에 CLI 가 자리의 `task` 를 지금 판의 내용으로 바꾼다. 호스트는 task 내용이 자리에 직접 적힌 정의를 받는다. 그래서 task 를 다시 저장해도 이미 제출한 실행은 바뀌지 않고, 다음 제출부터 새 내용을 쓴다. `workflow-submit` 은 자리의 `"task": {내용}` 도 받고, 파일 안의 task 를 저장하지 않는다. IPC 로 직접 제출하는 쪽은 내용을 풀어서 보내야 한다.
- `from_job`: binding `{"from_job": "<job id>", "pointer": "<JSON Pointer>"}` 은 그 job 의 결과 문서를 읽는다. 문서 타입은 `state`(enum), `outputs`(이름마다 source 출력 타입의 nullable), `output_missing`(list)이다. 앞 job 이 실패해도 문서는 있다(`all_finished`). 문서는 있는데 pointer 자리가 없으면(null 출력 아래), 받는 필드가 선택 필드이거나 기본값이 있을 때 부재로 넘겨 생략·기본값을 받는다. 읽은 값이 `null` 이면 그대로 넘겨 받는 필드의 타입으로 검사한다. 문서가 없으면 입력 단계 실패다. 받는 task 의 입력 합이 256 KiB 를 넘으면 지금처럼 입력 단계 실패가 된다. 여러 문서를 받는 task 가 있으면 제출 응답 `warnings` 가 알린다.
- 기존 명령: 아직 열리지 않은 job 의 task 는 취소·재시도·상태 변경을 `job_not_open`, 끝난 job 의 task 는 재시도·상태 변경을 `job_result_frozen` 으로 거절한다. 실행의 task 는 하나씩 지우지 않는다(`workflow_owned`, cascade·`--force` 포함, Running·종료 대기 거절보다 먼저 판정한다). `task_get`·`task_list` 는 실행 task 에 `workflow_run`(`run_id`·`job_id`·`job_state`)을 싣는다(job 기록을 읽지 못하면 그 task 만 `job_state` 가 `null`). purge 와 자동 GC 는 실행이 끝났고 그 task 가 모두 조건을 채우고 정리 중이 아니며 실행 밖에서 참조하지 않을 때만 실행 전체를 지운다. 남기는 실행은 task 전체를 보고하고, 실행 기록을 읽지 못한 실행은 남긴 채 나머지를 정리한다. `agent.workflow_delete`(CLI `tasty agent workflow-delete --workspace N <실행 id> [--dry-run]`)는 끝난 실행의 task·job 기록·실행 기록을 원자 묶음 하나로 지우고 task 가 사라진 job 그래프 레코드도 정리한다. 거절 코드는 `-32023` 이고 `error.data.reason` 에 사유가 실린다(`crates/tasty-agent/src/task/store/workflow_own.rs`).
- 조회: `agent.workflow_get` 에 `w:<실행 id>` 를 주면 응답에 job 층 `run` 이 붙는다(job 상태·시작 조건·시작하지 않은 이유·결과 문서·`waiting_on`·`judgment_pending`)과 실행 집계 `job_state_counts`(job 상태별 job 수). 요약의 `state_counts` 는 지금처럼 task 수다. `judgment_pending` 은 판정을 메모리에서만 돌려 계산하고 쓰지 않는다. 형식은 [API 레퍼런스](../reference/api.md#에이전트-협업-agent)에 있다.

### task 실행 요청

저장된 [task 정의](#workflow-실행) 하나를 입력 값과 함께 실행해 달라고 요청하는 창구다(`crates/tasty-task-runtime/src/task_runs.rs` 의 `TaskRunDesk`). workflow 엔진(`tasty-workflow`)이 바라는 `TaskRuns` 를 루트의 `src/adapters/workflow_task_runs.rs` 가 이 창구로 잇는다. 엔진은 아직 제품에 이어지지 않아, 지금 이 창구를 부르는 것은 debug IPC `debug.task_runs`([debug IPC](debug-ipc.md)) 뿐이다. 위의 그래프·workflow 실행은 이 창구를 쓰지 않는다.

- 요청: 키, task id 와 판, 입력 값, 요소 입력 필드마다의 출처(풀에서 받기 · 터미널이 받아 둔 요소 · 끝난 실행의 요소 넘겨받기), 성공해도 돌려주지 않을 요소 필드. 누가 왜 요청했는지는 받지 않고 적지 않는다.
- 같은 키의 요청은 실행 하나다. 실행 기록(`tasty.task_run.<실행 id>`, `tasty.task_run/v1`)과 요청 키 색인(`tasty.task_run.key.<키>`)을 한 묶음으로 쓴다. 답을 받지 못한 쪽은 같은 키로 다시 요청한다.
- 실행 기록은 관계가 없는 task 레코드다. 정의의 command 와 규칙을 요청 때 베끼고, `ready` 에서 시작하며 `waiting`·`skipped` 가 없다. 러너·회차·결과·종결 알림·재시작 복구는 다른 task 와 같은 길을 쓴다. `task-list` 와 그래프에는 나오지 않는다.
- 오류는 지금 답하지 못한다는 뜻뿐이다(저장소나 정의 폴더를 읽지 못함, workflow workspace 가 아직 없음). 정의가 없거나 바뀌었거나, 형식이 틀렸거나, `placement` 가 `local` 이 아니거나, 다른 task 의 출력(`${task.…}`)을 가리키면 실행을 만들고 회차를 시작하기 전에 `input` 단계의 실패로 끝낸다. 이때 자원은 차지하지 않는다.
- reduce 정의의 입력은 `{"records": [...]}` 이다. 레코드는 [v2 reduce](#v2-reduce) 의 `all` 과 같은 모양이고 int64 는 JSON 숫자다. 그래서 정의에 `inputs` 와 `input_schema` 를 적으면 저장할 때 거절한다.
- 요소: 풀 배정은 memory.db 와 한 묶음으로 쓸 수 없으므로 실행을 먼저 저장하고, 요소는 회차를 시작하기 직전에 잇는다. 넘겨받을 요소는 그때까지 앞 실행의 것이다. 끝난 실행의 요소는 풀로 돌아가고, 성공한 실행의 "돌려주지 않을 필드"만 그 실행의 것으로 남는다. 그것은 다른 실행이 넘겨받거나 `release` 로 돌려준다.
- `release` 는 성공한 실행의 요소만 풀로 돌려준다. 끝나지 않은 실행과 없는 실행 id 에는 오류로 답하고 배정을 건드리지 않는다. 실패하거나 취소된 실행의 요소는 러너가 프로세스의 종료를 확인하고 돌려주므로 아무 일도 하지 않고 성공으로 답한다. 이미 돌려줬거나 다른 실행이 넘겨받은 요소도 같다. 돌려준 것은 배정 표 파일에 적힌 뒤에만 성공으로 답한다. 적지 못했거나 다른 실행으로 옮기는 중이면 오류로 답하고, 다시 부르면 이어서 처리한다.
- 취소는 끝난 실행이면 아무 일도 하지 않는다. 재시도는 실패·취소·`unknown` 인 실행에 새 회차를 열고, 요소를 요청한 출처에서 다시 받는다. 풀에서 받는 요소만 다시 받을 수 있다. 터미널이 받아 둔 요소는 앞 회차가 끝날 때 풀로 돌아갔으므로, 그 뒤에 다른 터미널이 같은 요소를 받아 쥐고 있어도 가져오지 않고 실패한다. 성공한 실행의 재시도는 아무 일도 하지 않는다.
- agent task 가 새로 연 세션의 부모 키는 `run:<실행 id>` 다.
- 종결된 지 7일이 지난 실행은 [자동 GC](#자동-gc) 가 색인과 함께 지운다. 풀 요소나 handle 을 쥔 실행은 남긴다. `agent.task_delete` 는 `cascade`·`force` 와 상관없이 실행 기록을 `-32602` 로 거절한다.

### 하위 workflow 호출

`kind: workflow`인 task는 같은 workspace에 하위 실행을 만들고, 모든 job이 끝나면 지정한 job의 결과 문서를 출력한다. 다음은 CLI가 읽는 상위 정의의 예다. `check@1`은 `path` 문자열 입력과 `verify` job을 선언한 저장 정의다.

```json
{"contract_version":2,"jobs":[{"id":"batch","graph":{"tasks":[
  {"id":"check_files",
   "input_schema":{"type":"object","fields":{"paths":{"type":"list","items":{"type":"string"}}}},
   "bindings":{"paths":{"literal":["a.txt","b.txt"]}},
   "command":{"kind":"workflow","definition":"check@1","job":"verify",
              "foreach":{"field":"paths","item":"path","concurrency":2}}}
]}}]}
```

- CLI는 제출할 때 `definition`에 적은 이름이나 `이름@버전`을 로컬 저장소에서 찾아 정의 객체로 바꾼다. 참조가 순환하면 경로를 표시한다. 정의 객체를 직접 적어도 된다. IPC는 객체를 받는다. 이미 제출한 실행은 저장 정의를 다시 읽지 않는다. 외부 파일의 내용까지 보관하지는 않는다.
- 호출 task의 object 입력을 그대로 하위 실행에 넘긴다. 입력이 없으면 빈 객체를 넘긴다. `input_mapping`, `postprocess`, `output_schema`는 호출에 쓰지 않는다. 출력 타입은 선택한 job의 `state`, `outputs`, `output_missing`에서 정한다. 하위 job의 실패·취소나 선택한 job의 미실행은 호출 실패다. 업무 판정은 결과의 값으로 전달한다.
- `foreach`는 입력에서 `field` 목록을 빼고 각 원소를 `item` 이름으로 넣는다. 나머지 입력은 모든 호출에 전달한다. `concurrency`는 동시에 열어 둘 실행 수다. 생략하면 모든 항목을 배정할 수 있다. 출력은 입력 순서의 결과 문서 목록이며 빈 입력은 빈 목록이다. 실패한 항목이 있어도 독립 항목을 끝까지 처리한다. 호출이 실패하면 오류에 항목 순번과 실행 ID가 남고 각 실행의 결과는 따로 조회할 수 있다.
- `repeat`는 하위 실행마다 결과 문서를 [전이 조건](#전이-조건과-경로-선택)과 같은 문법의 `until`로 판정한다. 첫 실행도 `max_iterations`에 포함한다. 조건을 만족하면 `exhausted: false`, 횟수를 다 써도 만족하지 못하면 `exhausted: true`를 마지막 결과 문서에 추가한다. `previous`를 지정하면 두 번째부터 직전 결과를 그 이름의 입력으로 넘긴다. 첫 회에는 생략할 수 있는 입력을 사용한다. 실행 실패를 자동 반복하지 않는다.
- `foreach.collect`는 생략하면 `strict`다. 하나라도 실패·취소되면 호출도 실패하며 부분 목록을 출력하지 않는다. `settled`는 모든 항목이 확정되면 결과 목록을 전달하고, `references`는 같은 목록에서 `outputs`를 빼고 전달한다. 두 모드에서는 자식의 실패·취소도 데이터로 전달하므로 다음 작업이 성공 기준을 판단한다. 부모 취소, 정의·저장 오류, 출력 크기 초과 같은 호출 자체의 오류는 성공으로 바꾸지 않는다.
- 두 선택 모드의 항목은 `index`(0부터 시작하는 int64), `run_id`, `job_id`, `state`, `job_state`, `output_missing`, `errors`를 담는다. `state`는 전체 하위 실행에서 실패, 취소, 선택한 잡 상태 순으로 판정한다. `job_state`는 지정한 잡의 상태다. `settled`의 `outputs`는 그 잡의 결과다. `errors`의 각 원소는 실패하거나 취소된 작업의 잡·작업·회차 ID와 상태, 실패 단계, 위치, 오류 코드와 종료 코드를 담는다. 값이 없으면 null이다. 실패 위치가 없으면 정의에서 해당 명령의 위치를 찾는다. 출력이 크면 `references`를 쓰고 같은 workspace에서 `workflow-report w:<run_id>`의 `run.jobs` 중 `job_id`가 가리키는 잡을 읽는다. 참조 목록에도 기존 값 크기 상한이 적용된다.
- `workflow-report`는 하위 실행 연결이 있는 현재 회차의 `tasks[].child_results`에 출력 본문을 뺀 조회용 요약을 싣는다. 순번은 JSON 숫자다. 확정 전에는 `running`, 삭제된 실행은 `missing`으로 보인다. 기본 모드에서 호출이 실패해도 성공 항목의 실행을 조회할 수 있다.
- 예를 들어 `"repeat":{"max_iterations":3,"previous":"prior","until":{"compare":{"path":"/outputs/verdict","op":"eq","value":"pass"}}}`로 판정한다. `foreach`와 `repeat`는 한 명령에 함께 쓸 수 없다. 항목마다 반복하려면 목록이 호출하는 정의 안에 반복 task를 둔다.
- `workflow-get --format json`의 `run.children`은 호출 task의 회차 ID별 하위 실행 ID 목록이다. 하위 실행의 `run.parent`에는 부모 실행·task·회차 ID와 0부터 센 순번이 있다. 조회할 때 실행 ID 앞에 `w:`를 붙인다. 대기 중인 부모가 쓰는 결과는 삭제할 수 없다.
- 호출은 저장된 조회 handle로 진행한다. 하위 실행과 양쪽 연결을 한 묶음에 저장하므로 러너를 다시 시작해도 같은 회차의 기존 자식을 이어 기다린다. 호출 task를 취소하면 해당 회차가 실행 중인 하위 작업과 아직 열리지 않은 job까지 취소한다. 외부 변경은 되돌리지 않는다.

### 전이 조건과 경로 선택

생산자 task 의 `transitions` 는 성공한 출력으로 후속 task 를 고른다. 대상이 함께 제출돼야 하므로 그래프 제출로만 정한다. 저장소의 단건 생성(`TaskStore::create_typed`)은 전이가 든 계약을 거절한다.

```json
{"id": "review", "output_schema": {"ref": "ReviewResult"},
 "transitions": {
   "cases": [
     {"when": {"compare": {"path": "/verdict", "op": "eq", "value": "pass"}}, "to": ["ship"]},
     {"when": {"in": {"path": "/verdict", "values": ["revise"]}}, "to": ["fix"]}],
   "otherwise": ["human"]}}
```

| 키 | 뜻 |
|---|---|
| `mode` | `exclusive`(기본): 참인 case 가 정확히 하나여야 한다. `all_matches`: 참인 case 를 모두 고른다 |
| `cases` | `{when, to}` 목록. `to` 는 같은 그래프의 task id 목록 |
| `otherwise` | 맞는 case 가 없을 때 고를 대상 |
| `no_match` | `"finish"`: 맞는 case 가 없으면 아무것도 고르지 않는다. `otherwise` 와 둘 중 하나를 반드시 적는다 |

조건(`when`)은 다음을 조합한다.

| 형식 | 뜻 |
|---|---|
| `{"compare": {"path", "op", "value", "input"?}}` | 출력의 JSON Pointer 위치와 상수 비교. `op` 는 `eq`·`ne`·`lt`·`le`·`gt`·`ge` |
| `{"in": {"path", "values", "input"?}}` | 그 위치의 값이 목록 중 하나 |
| `{"all": [...]}`·`{"any": [...]}`·`{"not": {...}}` | 논리 조합. 목록은 비어 있으면 안 된다 |

- 조건은 그 task 의 확정된 최종 출력만 읽는다. reduce `all` 은 `input` 에 입력 task id 를 주면 그 입력의 레코드 출력을 입력의 선언 타입으로 읽는다(`contract::reduce_all_record_output`). 다른 task 에서는 `input` 을 거절한다.
- 제출할 때 위치의 타입을 출력 스키마에서 구해 검사한다. 비교 대상은 boolean·int64·float64·string·enum 이다. float64 는 `lt`·`le`·`gt`·`ge` 만, boolean·string·enum 은 `eq`·`ne` 만, `in` 은 int64·string·enum 만 받는다. 상수는 그 위치의 타입으로 검사한다(예: enum 에 없는 값은 거절). 출력 타입이 json 인 위치는 읽지 않는다.
- exclusive 에서 같은 조건이거나 같은 위치의 `eq`·`in` 값이 겹치는 case 는 제출할 때 거절한다. 그 밖의 다중 참은 실행할 때 경로 오류다.
- 대상은 같은 그래프의 다른 task 여야 한다. `on_failure: continue_downstream` 인 task 와 다른 task 의 fallback 은 대상이 될 수 없다.
- 오류의 `location` 은 `/tasks/<i>/transitions/...` 이다.

성공으로 끝나는 회차에서 경로를 고르고 결과와 같은 쓰기로 `route` 에 저장한다: `attempt_id`, `matched`(참인 case 순번), `otherwise`, `selected`(고른 대상, 선언 순서·중복 없음). 고르지 못하면(값이 없거나 null, exclusive 다중 참, reduce 입력 레코드 없음) 그 task 는 실패 단계 `route` 로 Failed 가 되고 출력은 남긴다. 실패한 task 는 경로를 고르지 않으며 대상은 실패 전파를 받는다.

v2 task 의 readiness:

1. 전이로 들어오는 제어 엣지가 있으면, 그 원본이 모두 끝날 때까지 기다린다. 하나라도 이 task 를 골랐으면 다음으로 간다. 원본이 성공 결과를 내지 못했으면 실패 전파, 아무도 고르지 않았으면 선택되지 않음이다.
2. depends_on·`from_task`·`one_of`·reduce 입력의 원본이 모두 끝날 때까지 기다린다. 선택되지 않은 원본은 기다릴 필요가 없는 경로로 본다(합류).
3. 제어 엣지가 없고 위 원본이 모두 선택되지 않았으면 이 task 도 선택되지 않는다.
4. 원본이 실패·취소·실패 전파로 끝났으면 실패 전파다(depends_on 은 fallback 이 대신 성공하면 통과). 선택되지 않은 원본을 필수 `from_task` 로 읽거나 `one_of` 원본이 하나도 성공하지 않았으면 역시 실패 전파다.

선택되지 않은 task 는 실행 없이 Skipped 가 되고 `skip: {"reason": "branch_not_selected"}` 를 남긴다. 실패가 아니므로 실패 정책(fallback·continue_downstream)을 적용하지 않는다. main 이 실패 없이 끝나 실행할 일이 없는 v2 fallback 도 같은 이유로 끝난다. 실패 전파로 건너뛴 v2 task 는 `skip: {"reason": "upstream_unavailable", "source", "source_state"}` 를 남긴다. v1 task 의 판정과 레코드는 그대로다.

선택되지 않을 수 있는 task(전이 대상, 또는 들어오는 경로가 모두 그런 task 에서만 오는 task)의 출력을 필수 `from_task` 로 읽는 task 는, 그 원본 말고 다른 경로로도 실행될 수 있으면 제출할 때 거절한다. 대안 경로의 값은 `one_of` 로, 없어도 되는 값은 optional·`default` 로 적는다. 같은 갈래 안의 사슬처럼 들어오는 경로가 그 원본뿐이면 받는다.

workflow 요약(`agent.workflow_list`·`agent.workflow_get`)의 `state_counts.not_selected` 는 `skipped` 중 선택되지 않은 수다. `recovered` 는 `failed` 중 같은 그룹의 fallback 이 대신 성공한 수다(fallback 의 fallback 을 따라간다). `awaiting_input` 은 `running` 중 `phase` 가 `awaiting_input` 인 수로, rollup 에는 쓰지 않고 화면의 workflow 목록 행이 입력 대기 표시에 쓴다. 성공·선택되지 않음·fallback 이 대신한 실패만 있으면 `rollup_state` 는 `succeeded` 다. v1 task 의 fallback 에도 같다. 저절로 진행할 수 있는 작업(running·ready, `blocked` 가 아닌 waiting. unknown 은 넣지 않는다)이 남아 있으면 실패가 섞여 있어도 `rollup_state` 는 진행 상태이고, 더 진행할 수 없을 때 복구되지 않은 실패가 있으면 성공한 끝 작업(`succeeded_ends`)이 있을 때 `partially_failed`, 없을 때 `failed` 다. 판단 순서는 [agent-collaboration](../features/agent-collaboration/index.md)에 있다. `agent.task_graph` 는 전이를 `kind: "transition"` 간선으로 내고 `selection`(`pending`·`selected`·`not_selected`·`unavailable`)을 싣는다. 노드는 `skip` 을 싣고, DOT 형식은 전이 간선에 선택 상태를 라벨로 붙이고(선택된 간선은 굵게, 선택되지 않았거나 쓸 수 없는 간선은 반투명), 선택되지 않은 노드를 `not selected` 라벨과 파선 테두리로 그린다. workflow 화면은 전이 간선을 긴 파선으로 그리고 선택 상태를 굵기와 불투명도로, 선택되지 않은 노드를 `NOT SELECTED` 라벨로 보인다.

### agent task

`{"kind": "agent", "provider": "<namespace>", "session": ..., "instruction": "...", "timeout_ms"?: N}` 는 provider 세션에 지시 하나를 보내고 그 턴의 끝을 task 결과로 만든다. v2 계약이 필요하다(`task_create` 는 `-32602`).  새 세션은 호스트의 [workflow workspace](#workflow-workspace) 에 뜬다. 회차 기록, 제출 안내의 `--workspace`, 턴 표의 키도 그 workspace 를 쓴다.

`provider` 는 IPC namespace 이름이다(번들 예: `claude`·`codex`). 고정 목록은 없다. 그 namespace 를 소유한 설치 플러그인이 활성이면 결과 수집을 지원하는 provider 다(`tasty_agent::task::agent::check_provider`). 다른 provider 의 턴 보고는 `agent.task_turn_report` 의 소유 검사가 거절한다. 플러그인 관리자가 설치 목록과 설정으로 계산해 발행한 namespace 소유 표(`tasty_utils::plugin_namespaces`)를 읽으므로 플러그인 프로세스가 아직 준비되지 않았어도 판정은 같다. 첫 `<provider>.spawn`·`tell` 호출이 프로세스를 띄운다. 부팅은 엔진이 복원 task 의 러너를 만들기 전에 표를 발행한다([부팅 순서](../architecture/boot-sequence.md)). provider 플러그인은 `<provider>.spawn`·`<provider>.tell`·`<provider>.state` 를 구현하고 아래 턴 보고를 보내야 한다.

- Given 자격이 없는 provider When 생성하면 Then 계약 오류(입력 단계)로 거절하고 문구가 원인을 구분한다: `no installed plugin owns the '<p>' namespace`, `plugin '<id>' that owns the '<p>' namespace is disabled`, 표 발행 전 `plugin information is not loaded yet`. 모두 `agent provider '<p>' does not support result collection:` 으로 시작한다.
- Given 생성 뒤 플러그인이 비활성화·제거된 task When 실행하면 Then 실행 직전에 다시 판정해 `agent_unavailable` 로 실패하고 같은 원인 문구를 남긴다. 성공으로 끝나지 않는다.

| `session` | 동작 |
|---|---|
| `{"kind": "new", "parent_surface"?: N, "cwd"?: "...", "close_when_done"?: bool, "options"?: {...}}` | `<provider>.spawn` 으로 자식을 띄우고 지시를 첫 프롬프트로 준다. `parent_surface` 를 적으면 그 surface 의 자식이고(`surface: N`), 생략하면 surface 가 아니라 이 task 의 실행이 부모다: spawn 에 `parent_external` 로 workflow 실행의 task 면 `run:<실행 id>`, 실행 밖의 task 면 `task:<task id>` 를 준다. 그래서 같은 실행이 연 세션이 한 부모 아래 모이고, 사람이 보는 터미널이 없는 머신에서도 세션을 열 수 있다. provider 플러그인의 spawn 이 `parent_external` 을 받아야 한다(받지 않는 버전이면 spawn 이 거절해 `agent_unavailable` 로 끝난다). `close_when_done: true` 면 task 가 끝나 점유를 놓을 때(성공·실패·취소 모두) 이 task 가 연 세션을 `surface.close` 로 닫는다. spawn 응답의 세대 표지를 함께 보내, 그 사이 respawn 된 surface 는 닫지 않는다. 닫히는 세션은 이어 쓸 수 없으므로 다른 task 가 `from_task` 로 가리키거나 binding `read: session` 으로 읽으면 제출 때 거절한다. 닫을 세션의 기록은 실행기 안에만 있어, 세션이 열린 채 호스트가 다시 뜨면 그 세션은 닫지 않고 남는다. 그 자식의 첫 턴이 이 회차의 턴이다. spawn 은 다시 보내면 세션이 하나 더 생기므로 일반 호출(5초)보다 긴 30초까지 응답을 기다린다. 기다리는 일은 spawn 마다 띄운 스레드가 맡고, 러너는 poll 마다 응답이 왔는지만 본다(그동안 다른 task 가 진행된다). 응답이 오면 그 스레드가 바로 턴 표에 묶는다. 30초까지 답이 없으면 `agent_unavailable` 로 끝난다. 그 뒤에도 spawn 응답을 5분까지 기다려, 그 사이 뜬 세션은 task 가 `surface.close` 로 닫는다(이 task 가 만든 세션이라 회차에 묶이지 않은 채 남기지 않는다). 응답을 기다리는 중이나 응답을 넘겨받기 전에 task 를 취소하거나 러너를 멈춰도 같게 닫는다. 5분이 지나도 답이 없으면 결과를 알 수 없어 닫지 못한다. 응답을 기다리는 동안 호스트가 재시작하거나 러너를 다시 켜면 `unknown` 이다 |
| `{"kind": "existing", "surface_id": N}` | 세션이 idle 이고 다른 task 가 쥐지 않았을 때만 `<provider>.tell` 로 보낸다. 사용자의 턴이 진행 중이거나 입력을 기다리면 끼어들지 않고 기다린다(`timeout_ms` 가 지나면 `timed_out`). tell 이 5초 안에 답하지 않으면 실행되지 않았음이 확실할 때(큐 대기 중 만료)만 다시 보내고, 시작된 tell 은 다시 보내지 않고 늦은 응답을 기다린다(위 §호스트 응답 지연) |
| `{"kind": "from_task", "task": "<task id>"}` | 다른 agent task 가 쓴 세션을 이어 쓴다. 제출 때 `task` 가 같은 provider 의 다른 agent task 인지 검사하고(workflow job 안에서는 같은 job 의 task 만), 어긋나면 `/tasks/<i>/command/session/task` 위치로 거절한다. surface 는 dispatch 때 그 task 의 마지막 회차 기록에서 읽는다(회차의 세션 연결 `attempt.agent.surface_id`, 없으면 결과 원본 `raw.execution.surface_id`). 그래서 실패하거나 취소된 task 의 세션도 이어 쓸 수 있다. 그 task 가 세션을 쓴 적이 없거나(아직 실행 전, spawn 실패) `<provider>.state` 가 `exited` 면 지시를 보내지 않고 `agent_unavailable` 로 끝난다. 순서는 `depends_on` 이나 `transitions` 로 따로 정한다. 지시를 보내는 규칙은 `existing` 과 같다 |
| `{"kind": "from_input", "pointer": "<JSON Pointer>"}` | 입력 값 안의 세션 값(`{provider, surface_id}`)이 가리키는 세션을 이어 쓴다. 세션 값은 binding 이 다른 task 의 세션(`read: session`)이나 앞 job 의 결과 문서(`from_job`)에서 가져온다. 생성 때 입력 타입의 그 위치가 세션 값 타입인지 검사한다. 이 세션을 쓰는 task 는 `input_mapping.input_block` 없이도 입력을 가질 수 있다. dispatch 때 값의 `provider` 가 이 task 의 provider 와 다르거나 `<provider>.state` 가 `exited` 면 지시를 보내지 않고 `agent_unavailable` 로 끝난다 |

턴 귀속은 메모리의 턴 표(`AgentTurns`)가 한다. surface 하나에 회차 하나만 묶이므로 같은 세션의 agent task 는 차례로 실행된다. task id 는 workspace 마다 정해지므로 표는 회차를 (workspace, task) 로 찾고 풀며, 다른 workspace 의 같은 이름 task 와 섞이지 않는다. provider 플러그인은 훅에서 `agent.task_turn_report` 로 턴 시작(`turn_started`)과 끝(`turn_ended`: `final_answer` 또는 `error`)을 알린다. 이 메서드는 그 provider namespace 를 소유한 플러그인만 부를 수 있다(그 밖의 호출은 `-32001`). 기존 세션은 시작 보고를 받은 뒤의 종료만 이 회차의 것으로 본다(앞선 사용자 턴의 늦은 종료를 섞지 않는다). 지시 끝에는 회차 표지 줄(`[tasty-task-attempt:<회차 토큰>]`)을 붙이고(앞부분의 계약 값은 `tasty-plugin-protocol`의 `task_turn::ATTEMPT_MARKER_PREFIX`다. `tasty-agent`는 계층 규칙상 protocol에 의존하지 않아 같은 값을 두고, 루트 패키지 시험이 두 값을 대조한다), provider 플러그인은 시작 보고에 프롬프트에서 찾은 표지 토큰을 싣는다(`prompt_seen: true`·`attempt_marker`). 기존 세션의 시작 보고는 표지가 그 회차 토큰일 때만 받으므로, 묶은 뒤 지시가 전달되기 전에 사용자가 시작한 턴은 이 회차의 턴이 되지 않는다. 훅이 프롬프트를 넘기지 않은 시작 보고(`prompt_seen` 없음)는 가릴 수 없어 그대로 받는다. 이때는 묶음과 지시 전달 사이의 짧은 창에 시작한 사용자 턴이 섞일 수 있다. 다른 provider 의 보고와 종결 뒤 보고는 무시한다. Claude 세션에 Stop 게이트가 붙어 있으면 게이트가 응답을 이어 가게 한 Stop 은 턴 끝이 아니다. 플러그인은 게이트 판정이 턴 종료로 확정된 Stop 에서 그 Stop 의 최종 답변으로 끝을 한 번 보고한다([Claude 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md)의 턴 보고 표). 그래서 게이트 세션의 최종 답변은 게이트에 대한 마지막 응답이다. 게이트 세션에서 지시의 첫 답이 필요하면 명시 제출(`agent.task_submit_result`)을 쓴다. 회차에 적용된 턴 보고는 호스트 로그에 debug 레벨 한 줄(provider·surface·보고 종류·task id·회차 id)로 남는다. 실제 실행에서 보고 횟수와 귀속을 확인할 때 `TASTY_LOG="info,tasty::adapters::ipc::handler::agent::agent_turn=debug"` 로 켠다.

결과:

- 출력 타입이 `string`(기본)이면 최종 답변이 출력이다(`provenance.output_source`: `agent.final_answer`).
- 그 밖의 타입은 같은 회차에 명시 제출한 값이 출력이다(`agent.submitted`). 지시문 끝에 제출 방법(`tasty agent task-submit --workspace … --id … --attempt-id … --token … --output '<JSON>'`)과 출력 스키마를 붙인다. 후처리가 있으면 제출이 필요 없고 후처리가 받는 실행 결과에 최종 답변이 든다.
- `agent.task_submit_result` 는 값이 도착할 때 출력 타입으로 검사하고(실패하면 `-32602` 와 `output_validation`) 턴이 끝날 때 결과로 확정한다. 응답 `final: false` 는 task 가 아직 끝나지 않았다는 뜻이다. 같은 값을 다시 내면 `duplicate: true`, 거절은 `-32018` 과 `error.data.reason`: `not_running`·`stale_attempt`·`conflict`(같은 회차의 다른 값)·`turn_ended`·`not_the_session`(세션 토큰의 agent 가 그 task 의 세션이 아님)·`wrong_token`(회차 토큰이 다름).
- 회차마다 예측할 수 없는 회차 토큰(16바이트 난수, 16진수 32자)을 새로 만들어 지시의 제출 안내에 싣고(`--token`), 제출은 `token` 이 그 회차의 것과 같아야 받는다. 회차 id(`<task id>#<n>`)는 짐작할 수 있어 다른 회차나 다른 호출자가 실수로 낸 값을 막지 못하기 때문이다. 로컬 IPC 가 신뢰 경계라는 원칙은 그대로이고, 토큰은 보안 경계가 아니다(같은 컴퓨터의 호출자는 세션 화면이나 handle 기록에서 토큰을 읽을 수 있다).
- 원본 보고(`provider`·`surface_id`·`final_answer`·`submitted`)는 `raw.execution` 에 남는다. 직렬화가 64 KiB 를 넘으면 앞부분만 `raw.execution_truncated` 에 남는다(위 §결과 확정의 응답 상한).

| 상황 | 결과 |
|---|---|
| 턴이 끝났는데 필요한 결과가 없다(제출 없음, 최종 답변 없음) | Failed, `code: result_missing`, stage `output_validation`. 제출이 없었으면 그 턴의 마지막 답을 앞에서 2000자(`ANSWER_EXCERPT_CHARS`)까지 `raw.execution.final_answer` 에 남기고, 잘랐으면 `final_answer_truncated: true` 를 붙인다. 답이 출력 타입에 맞아도 제출하지 않았으면 결과가 아니다 |
| 턴이 오류로 끝났다(Claude StopFailure, Codex interrupt) | Failed, `agent_turn_error` |
| 세션이 끝났다(`exited`) | Failed, `agent_exited` |
| `timeout_ms` 초과 | Failed, `timed_out` |
| provider 를 호출할 수 없다, 재시작으로 턴 귀속을 잃었다 | Failed, `agent_unavailable` |
| 시작한 tell 의 응답 통로가 답 없이 닫혔다, tell·spawn 응답을 기다리는 동안 재시작했다 | Unknown, `reason` 머리말 `dispatch outcome unknown:`. 지시가 전달됐는지(spawn 이면 세션이 떴는지) 확인한 뒤 `retry`·`cancel` 로 정한다 |
| 입력 대기(`needs_input`) | Running 유지. 회차에 `agent: {provider, surface_id, awaiting_input_since}` 를 남기고 `task_get` 의 `phase` 는 `awaiting_input`(그 밖의 Running agent task 는 `executing`) |
| idle 인데 종료 보고가 없다 | Running 유지. 성공으로 보지 않는다 |

실패 코드는 `typed_result.error.code` 다. 업무 값 `"revise"` 같은 출력은 성공이다. 취소·실패·종결 때 턴 묶음만 풀고 세션은 닫지 않는다(사용자가 결과를 확인할 수 있게 둔다). 예외는 위의 `close_when_done: true` 로 연 세션과 늦게 뜬 spawn 세션 둘이다. 기존 세션(`existing`)은 어떤 경우에도 닫지 않는다. 턴 표는 영속하지 않으므로 호스트가 재시작되면 실행 중이던 agent task 는 `agent_unavailable` 로 끝난다. tell 의 늦은 응답이나 spawn 응답을 기다리던 task 는 지시가 전달됐는지 알 수 없어 `unknown` 이다.

세션은 provider 의 spawn 이 만드는 터미널 surface 이고, 그 셸 환경은 터미널 규칙을 따른다. 위 §runner 자식의 환경의 규칙은 러너가 직접 띄우는 프로세스에만 적용된다.

한계:

- Codex 세션이 샌드박스(네트워크·loopback 차단) 안에서 돌면 `tasty agent task-submit` 이 호스트에 닿지 못한다. 구조화 출력은 제출이 없어 `result_missing` 으로 끝난다. 기본 `string` 출력은 턴 보고로 받으므로 영향이 없다. 구조화 출력이 필요한 Codex agent task 는 loopback 을 허용하는 실행 모드로 띄운다.
- 훅이 프롬프트를 넘기지 않는 provider 의 기존 세션은 묶음과 지시 전달 사이에 사용자가 시작한 턴을 가리지 못한다(위 턴 귀속 문단).

#### 새 세션 옵션

정적 옵션은 `command.session` 에 `{"kind": "new", "options": {…}}` 로 적는다. 앞 task 의 출력으로 옵션을 정하려면 `bindings` 로 입력을 채우고 `input_mapping.session_options` 에 그 객체의 JSON Pointer(예를 들어 `"/launch"`)를 적는다. 정적 `options` 를 명시하면 빈 객체라도 같은 task 에서 매핑을 쓸 수 없다. 입력 포인터는 항상 존재하는 object 또는 `json` 타입 위치를 가리켜야 한다. 실행 시 그 자리에 객체가 없으면 spawn 전에 `input` 단계와 `/input_mapping/session_options` 위치를 기록하고 실패한다. 해석한 객체는 `input_snapshot.execution.session_options` 에 고정한다. typed `int64` 값은 custom params 와 같은 내부 표현인 JSON 정수로 전달된다.

Tasty 는 옵션을 `<provider>.spawn` 의 `params.options` 안에 그대로 넣는다. provider 플러그인이 모델·추론·토큰 등의 키와 값, 알 수 없는 키를 처리한다. 빈 객체나 옵션 생략 시 spawn 요청에서 `options` 키를 생략한다. 옵션을 쓰는 원격 배치에는 해당 필드를 지원하는 Tasty 와 provider 플러그인이 필요하다. 옵션이 없는 기존 task 는 같은 형식으로 복원하고 실행한다.

### 입력 대기

`human_input` task 는 프로세스를 띄우지 않고 사람(또는 다른 agent)의 답을 기다린다. v2 계약으로만 만든다(v1 `task_create` 는 `-32602`).

```json
{"id": "ask", "command": {"kind": "human_input", "prompt": "Ship it?",
   "choices": [{"key": "pass", "label": "Ship"}, {"key": "revise"}], "timeout_ms": 3600000},
 "transitions": {"cases": [
   {"when": {"compare": {"path": "/choice", "op": "eq", "value": "pass"}}, "to": ["ship"]}],
   "otherwise": ["fix"]}}
```

- 키: `prompt`(비어 있으면 거절), `choices`(선택, `{key, label?}` 목록. 비어 있거나 key 가 겹치면 거절), `timeout_ms`(선택, 0 은 거절. 없으면 기한이 없다). 선택지가 있으면 출력은 `{"choice": <key>, "comment"?: string}` 으로 고정이라 `output_schema` 를 함께 적으면 거절한다. 선택지가 없으면 계약의 출력 타입(기본 `json`)을 쓴다. `postprocess` 는 둘 수 없다.
- 대기 레코드: 대기는 회차의 `attempt.input_wait`(`wait_id`·`source`·`prompt`·`choices?`·`opened_at`·`deadline_ms?`) 하나다. `source` 는 `node`(human_input task)다. wait id 는 `<회차 번호>.<그 회차의 순번>` 이다. 닫힌 대기는 지우지 않고 `attempt.input_waits_closed`(최근 16개, `{wait_id, closed, closed_at, answer?, by?}`)로 옮긴다. `closed` 는 `answered`·`cancelled`·`input_timeout`·`attempt_ended`·`host_restart` 다.
- 열리는 시점: 대기는 Running 전이와 같은 레코드 쓰기로 열린다(`attempt::next_attempt`). dispatch 는 아무것도 쓰지 않고 handle `AwaitAnswer { wait_id, deadline_ms? }` 만 돌려준다. 그래서 Running 인데 대기가 없는 상태와 대기가 있는데 Running 이 아닌 상태는 저장되지 않는다. Running 저장이 실패한 동안에는 대기가 없어 답이 `not_waiting` 으로 거절되고, 러너의 다음 tick 이 같은 회차로 Running 과 대기를 함께 쓴 뒤부터 받는다.
- 답: `agent.task_answer {id, wait_id, answer | choice, comment?}`(CLI `tasty agent task-answer --id <task> --wait-id <id> (--choice <key> [--comment <text>] | --answer <JSON> | --text <문자열>)`). 선택지가 있는 대기는 `choice`, 없는 대기는 `answer` 를 받는다. 답은 그 task 의 출력 타입으로 검사하고, 받으면 대기 닫기·결과·Succeeded 전이를 한 레코드 쓰기로 하고 하류 readiness 와 전이 경로를 정한다. 답은 task 레코드 쓰기라 러너가 멈춰 있어도 받는다. 응답은 `task`·`transitioned`·`wait_id`·`answer` 다. 응답자는 호출자에서 정한다: 사용자 CLI 는 `{"kind":"user"}`, 세션 토큰의 agent 는 `{"kind":"agent","id":"<agent id>"}`, 플러그인은 `{"kind":"agent","id":"plugin:<plugin id>"}`.
- 거절: `-32025` 와 `error.data`(`reason`·`task_id`·`wait_id`). `reason` 은 `not_waiting`(그 wait id 의 대기가 열려 있지 않고 닫힌 기록도 없다), `already_answered`(`data.answer`·`data.by` 에 기록된 답과 응답자. 같은 답을 다시 내도 같다), `wait_closed`(`data.closed` 에 닫힌 이유), `self_answer`(대기를 연 회차의 세션이 스스로 답함), `invalid_answer`(선택지 밖의 값, 답과 선택의 혼용, 출력 타입 불일치)다. `wait_closed`(`input_timeout`)가 그 요청으로 확정된 경우 말고는 거절이 아무것도 쓰지 않는다.
- 기한 규칙은 하나다: 대기를 닫는 쓰기가 그 순간의 시각으로 기한을 판정한다(`input_wait::input_wait_expired`). 기한 전의 답은 받는다. 기한에 닿았거나 지난 뒤의 답은 받지 않고, 그 쓰기가 대기를 `input_timeout` 으로 닫고 task 를 Failed(`typed_result.error.code = "input_timeout"`)로 쓴 뒤 `wait_closed` 로 답한다. 러너는 tick 마다 레코드의 기한을 같은 함수로 보고 지났으면 같은 실패를 보고한다. 러너가 멈춰 있고 아무 쓰기도 없으면 상태는 그대로이고 조회가 `awaiting_input.deadline_passed: true` 를 보인다.
- 닫는 쓰기: task 가 Running 을 떠나는 쓰기(`set_state`·`complete`)가 열린 대기를 닫는다. 취소는 `cancelled`, 그 밖의 종결은 기한이 지났으면 `input_timeout`, 아니면 `attempt_ended` 다. 답·취소·기한 초과는 같은 대기 필드를 닫는 쓰기라 writer 순서로 하나만 이긴다.
- 재시작: 대기는 task 레코드에 있어 재시작을 넘는다. 저장 handle `AwaitAnswer` 는 Running 인 task 면 그대로 복원하고, 러너의 첫 tick 이 레코드의 기한으로 판정한다.
- 표시: `task_get`·`task_list` 의 task 와 `workflow_get`(json)의 노드는 기다리는 동안 `awaiting_input` 을 싣는다. 대기 필드에서 읽은 것은 `{source, prompt, since, wait_id, choices?, deadline_ms?, deadline_passed?, answer_command}` 이고, `answer_command` 는 바로 붙여 쓸 `tasty agent task-answer …` 한 줄이다(답 자리는 `--choice <key1|key2>` 나 `--text <answer>` 로 남긴다). agent 세션이 입력을 기다리는 경우(§agent task)는 `{source: "provider", since}` 이고 답은 사람이 그 세션에 직접 넣는다. 두 경우 모두 `phase` 는 `awaiting_input` 이고 요약의 `state_counts.awaiting_input` 에 센다. CLI `task-get` 은 내용·선택지·기한·답할 명령을 줄로 풀어 쓴다.
- 화면: workflow 그래프 화면은 대기 필드의 대기(`node`·`declared`)를 needs-input 카드로 그리고, 상세에 질문·선택지·기한·답 명령을 보인다([화면](../surfaces/workflow-graph/screens/graph.md#답을-기다리는-task)).

실행 중인 `run`·`agent` task 는 자기 회차에 대기를 선언할 수 있다(`source: declared`). 같은 task·같은 회차가 답을 받아 이어 간다. 아래는 `run`, 그 뒤가 `agent` 다.

- 주소: 러너는 v2 `run` task 의 자식과 전처리 CLI 의 환경에 `TASTY_TASK_INPUT=<workspace>/<회차>/<토큰>/<task id>` 를 준다. 토큰은 그 회차의 report 토큰과 같은 값이지만 주소 형식이 달라 `TASTY_TASK_REPORT` 값을 이 자리에 넣으면 회차 검사에서 거절된다. 회차가 끝나면 받지 않는다.
- 선언: `agent.task_await_input {address, prompt, choices?, timeout_ms?}`(CLI `tasty agent task-await-input --prompt <내용> [--choice KEY[=LABEL]]… [--timeout-ms N] [--wait]`, 주소는 `--address` 나 환경에서 읽는다). 응답은 `workspace_id`·`id`·`wait_id`·`opened` 다. 같은 내용(prompt·choices)의 대기가 이미 열려 있으면 그 대기를 `opened: false` 로 돌려주므로, 응답을 받지 못한 선언은 그대로 다시 보낸다. 거절은 `-32025` 와 `error.data.reason`: `not_running`, `stale_attempt`(주소의 회차·토큰이 지금 회차의 것이 아니다), `unsupported_kind`(custom·reduce·wait_barrier·human_input), `input_wait_open`(다른 내용의 대기가 열려 있다. `data.wait_id`), `invalid_wait`(빈 prompt, 틀린 선택지, `timeout_ms` 0).
- 답: human_input 과 같은 `agent.task_answer` 다. 답은 타입 검사 없이 그대로 기록하고(선택지가 있으면 `{choice, comment?}`) 대기만 닫는다. task 는 Running 으로 남고 상태 전이가 없다.
- 기다림: `agent.task_input_state {workspace_id, id, wait_id}` 가 대기의 지금 상태를 돌려준다. `status` 는 `open`(기한이 있으면 `deadline_ms`·`deadline_passed`), `closed`(`closed` 에 이유, 답으로 닫혔으면 `answer`·`by`), `superseded`(열려 있지도 않고 닫힌 기록에도 없다. 회차가 바뀌었거나 16개 목록에서 밀려났다)다. CLI `--wait` 는 선언한 뒤 이 메서드를 0.5초마다 읽는다. 읽기는 writer 순서의 지금 레코드라 선언 직후 이미 닫힌 대기도 첫 읽기에서 끝나고, 닫힌 대기는 회차의 닫힌 목록에 남아 다음 선언 뒤에도 옛 wait id 로 읽힌다. 답이면 답을 표준 출력에 한 줄 JSON 으로 쓰고 0 으로, 답 없이 닫혔거나 `superseded` 면 이유를 표준 오류에 쓰고 3 으로 끝난다. CLI 의 연결이 끊기면 기다림만 끝나고 대기는 남는다.
- 기한: 선언의 `timeout_ms` 가 지나면 human_input 과 같은 규칙으로 닫힌다. 러너의 tick 이나 늦은 답이 task 를 `input_timeout` 으로 실패시키고, 러너가 그 task 의 프로세스를 끝낸다. 취소·회차 종결도 열린 대기를 닫는다.
- 재시작: `run` 은 기존 복구 규칙을 따른다. 프로세스가 살아 있으면 대기는 열린 채 남아 답을 받는다.
- 선언한 회차의 세션이 자기 대기에 답하면 `self_answer` 로 거절한다(회차가 agent 세션에 묶여 있고 답하는 쪽이 그 세션의 토큰일 때).

`agent` task 는 주소 대신 지시에 실린 회차 id·토큰으로 선언한다. 지시 끝(회차 표지 앞)에 그 명령이 한 번 실린다.

- 선언: `agent.task_await_input {workspace_id, id, attempt_id, token, prompt, choices?, timeout_ms?}`(CLI `tasty agent task-await-input --workspace N --id <task> --attempt-id <회차> --token <토큰> --prompt <내용> …`, `--wait` 은 쓰지 않는다). 회차·토큰·세션 검사는 `task_submit_result` 와 같고 같은 코드(`-32018`)로 거절한다: `not_running`·`stale_attempt`·`wrong_token`·`not_the_session`·`turn_ended`, 그리고 이미 결과를 제출한 회차의 `already_submitted`. 토큰은 메모리의 턴 표에 있어 저장소에 쓰기 전에 대조한다. 대기 내용의 거절(`input_wait_open`·`invalid_wait`)은 `run` 과 같은 `-32025` 다.
- 제출 규칙: 대기를 쓰는 회차의 제출은 마지막 턴에서 한 번만 생긴다. 대기가 열려 있는 동안의 `task_submit_result` 는 `input_wait_open` 으로 거절한다(먼저 낸 값이 답을 받은 뒤의 결과와 섞이지 않게).
- 턴: 선언한 대기가 있는 동안 받은 정상 턴 종료는 회차의 끝으로 보지 않고 "선언한 턴이 끝났다"로만 적는다. 오류로 끝난 턴과 세션 종료는 지금처럼 회차를 끝낸다. 러너는 poll 마다 task 레코드의 그 대기를 읽고, 답으로 닫혔고 · 선언한 턴의 종료를 봤고 · 세션이 idle 이면 다음 턴을 연다. 답이 그 종료보다 먼저 와도 종료를 본 뒤에 연다.
- 다음 턴 열기: 한 번의 턴 표 갱신으로 시작·종료 표시를 비우고 지금 턴 표지를 새 값으로 바꾼 뒤, 답(JSON)과 새 표지 줄을 실은 지시를 `<provider>.tell` 로 보낸다. 제출 값은 건드리지 않는다. 표지는 회차 토큰과 같은 생성기·같은 길이의 영숫자다(공식 플러그인의 파서는 영숫자 토큰만 받는다). 턴 표는 회차 토큰과 지금 턴 표지를 따로 든다: 제출·선언의 자격은 회차 토큰으로, 턴 시작 판정은 지금 턴 표지로 한다. 첫 턴은 두 값이 같다.
- 늦거나 중복된 종료: 종료 보고에는 표지가 없어 본체가 가를 수 있는 것은 도착 순서뿐이다. 새 턴의 시작 보고 전에 온 종료는 버리고(`the bound turn has not started yet`), 새 턴의 종료가 기록된 뒤에 온 종료도 버린다(`already ended`). 새 턴의 시작과 종료 사이에 온 앞 턴의 중복 종료는 새 턴의 종료와 구별할 수 없어 새 턴의 첫 종료로 저장된다(알려진 한계. provider 가 한 턴의 종료를 두 번 보내고 두 번째가 새 시작보다 늦게 도착할 때만 생긴다).
- 기한: 선언에 `timeout_ms` 를 줄 수 있고 지나면 `input_timeout` 이다. 기다리는 동안 agent 턴 기한(command 의 `timeout_ms`)은 멈추고, 다음 턴을 열 때 기다린 시간만큼 늦춘다.
- 재시작: 턴 표는 영속하지 않아 지금처럼 회차를 `agent_unavailable` 로 실패시킨다. 열려 있던 선언 대기는 그 전에 `host_restart` 로 닫아 남긴다.

### v2 reduce

| 전략 | 출력 타입 | 규칙 |
|---|---|---|
| `all` | `list<{task_id, state, has_output, output?, attempt_id?}>` 고정 | 실패한 입력의 출력을 만들어 넣지 않는다. `attempt_id` 는 값을 낸 입력 회차(v1 입력은 없음)다. `output` 은 입력마다 타입이 달라 json 으로 선언되며, 각 입력의 선언 타입대로 직렬화한 값을 넣는다(int64 입력은 10진 문자열, json 입력은 그대로). 구체 타입으로 쓰려면 입력 task 를 지목해 그 출력 스키마로 다시 읽는다(`contract::reduce_all_record_output`) |
| `first_success` | 선언한 공통 타입 T(기본 json) | 모든 입력이 T 에 대입 가능해야 생성된다. v1 입력은 json 으로 본다. 성공 출력이 하나도 없으면 실패 |
| `merge_json` | object 또는 json | 모든 입력이 object 출력을 가져야 한다. 같은 경로의 다른 값은 기본 오류, `merge_conflict: "overwrite"` 면 뒤 입력이 이긴다. 같은 값은 충돌이 아니다. 숫자끼리는 표기가 아니라 수치로 비교한다(`1` 과 `1.0` 은 같고, 정수는 f64 로 바꾸지 않고 정확히 비교한다) |
| `concat_text` | string | 모든 입력이 string 출력을 가져야 한다. 다른 타입은 명시적으로 변환하라는 오류 |
| `custom` | 선언 타입(기본 json) | stdin 은 `all` 과 같은 레코드 배열(같은 직렬화 규칙). stdout 은 JSON 값 하나여야 하며 문자열로 대신하지 않는다 |

v1 reduce 는 기존 동작(`reduce_with_custom`) 그대로다.

custom 셸(v1·v2·`agent.task_reduce` 공통, `run_custom_shell`)의 입력은 별도 스레드에서 stdin 에 쓰고 stdout·stderr 는 종료를 기다리며 모은다. 그래서 입력을 다 읽기 전에 파이프 버퍼보다 많이 출력하는 셸도 막히지 않는다. 셸이 stdin 을 읽지 않고 끝나 쓰기가 파이프 끊김(`EPIPE`)으로 끝나도 실패가 아니며, 성패는 셸의 종료 상태로 정한다(0 이 아니면 `exit_code=<n>, stderr=<…>` 실패). 그 밖의 쓰기 오류는 실패다. 셸은 언제 끝날지 모르므로 메인 루프에서 기다리지 않는다. 러너의 reduce 는 러너 스레드에서, `agent.task_reduce` 의 custom 전략은 요청마다 만드는 스레드에서 결과 모으기부터 셸까지 실행하고 메인 루프는 답만 전한다. 실행 시간의 상한은 없다. 끝나지 않는 명령을 적으면 요청한 쪽이 연결을 끊어도 그 스레드와 셸이 명령이 끝날 때까지 남는다.

### workflow report

report 는 사람이 읽는 실행 기록이다.  task 마다 자동 항목(`auto`)과 회차별 custom 기록을 둔다. 뒤 task 가 읽는 데이터가 아니다. binding 은 출력 문서의 위치만 가리키므로 report 를 입력으로 받을 수 없다. 코드: 모델 `crates/tasty-agent/src/task/report.rs`, 저장 `crates/tasty-agent/src/task/store/report.rs`, 주소 발급·stderr 표지 `crates/tasty-task-runtime/src/runner_host/report.rs`, 조회 `crates/tasty-task-runtime/src/report.rs`.

자동 항목은 원본인 task 레코드가 살아 있는 동안 복사하지 않고 조회할 때 레코드에서 만든다. retry 로 닫히는 회차만 그 원본이 지워지기 직전에 한 번 굳혀 저장한다(아래).

| 필드 | 내용 |
|---|---|
| 공통 | `kind`, `state`(종결 상태), `started_at`·`finished_at`, `input`(실제 입력 snapshot, wire 형식), `output`(실제 출력, wire 형식), `failure: {stage, location, message}`, `skip`(skip 사유) |
| run | `exit_code` |
| agent | `provider`, `surface_id` |
| custom | `ipc_method` |
| reduce | `strategy`(전략 이름), `input_count` |
| wait_barrier | `barrier` |
| `include_raw` 일 때 | `raw: {stdout, stderr}` — 저장된 실행 결과의 출력. 기본으로는 싣지 않는다. 실패한 Run 도 성공과 같은 출력 꼬리를 싣는다 |

실패한 Run 도 결과에 종료 코드(`raw.exit_code`)와 실행 출력(`raw.execution` 의 stdout·stderr 꼬리, 성공과 같은 64 KiB 상한)을 저장한다. 그래서 그 회차의 자동 항목에도 `exit_code` 와 `raw` 가 있고, retry 때 굳힌 자동 항목도 같다. `failure.message` 는 `Run exited with code <n>` 과 뒤따르는 stdout·stderr 꼬리인데, 꼬리는 줄기마다 마지막 2 KiB(`FAILURE_MESSAGE_TAIL_CAP`)만 싣고 머리에 버린 바이트 수를 적는다. 메시지는 레코드의 상태·`typed_result.error`·v1 `result.error` 세 곳에 복사되므로, 64 KiB 꼬리를 그대로 두면 이스케이프가 많은 출력(빈 줄·ANSI·NUL)에서 레코드가 memory 값 상한(1 MiB)을 넘는다. 전체 꼬리는 raw 에 한 벌만 있다. 종료 코드 없이(신호로) 끝났으면 `exit_code` 는 `null` 이다. 종료 코드·출력을 저장하기 전에 기록한 레코드와 재시작용 실행 결과 셀(`run_result`)은 둘 다 없이 읽는다.

`retry` 는 다음 회차를 열면서 레코드의 결과·입력 snapshot 을 지운다. 그래서 retry 는 지우기 전에 닫히는 회차의 자동 항목(`raw` 포함)을 `tasty.agent.task_report_auto.<task id>.<n>` 에 한 번 저장하고, 그 회차 블록에 끝난 상태(`settled`)를 남긴다. 원본이 사라진 뒤의 유일한 사본이라 같은 값을 두 곳에 두지 않는다. 자동 항목은 task 레코드의 일부만 담으므로 레코드처럼 memory 값 상한 안에 들어간다. 굳힌 키를 만들 수 있도록 task 제출은 가장 긴 report 키(`tasty.agent.task_report_auto.<task id>.4294967295`)가 memory 키 길이 256 바이트 안에 드는 id 만 받는다. 이 검사 전에 저장된 더 긴 id 의 task 는 retry 때 경고만 남기고 굳히지 않는다.

custom 기록은 회차마다 memory 키 하나(`tasty.agent.task_report.<task id>.<n>`)에 둔다. task 레코드와 키를 나눠 report 크기가 상태 전이 쓰기를 막지 않게 한다.

- 블록: `{entries: [{seq, at, source, text, omit_by_limit?}], omitted_appends}`. `source` 는 `run`·`postprocess`·`agent`·`reduce_custom`·`stderr_marker` 중 하나이며 호출자가 밝힌 값이다(인증하지 않는다). 텍스트만 받는다. JSON 을 넣어도 문자열로 저장한다.
- 회차 토큰: 러너가 v2 task 를 dispatch 할 때 그 회차의 report 토큰(16바이트 난수, 16진수)을 만들어 task 레코드에 둔다. 주소는 `<workspace id>/<회차>/<source>/<토큰>/<task id>` 다.
- 받는 조건: 주소의 토큰·회차가 task 의 마지막 dispatch 회차와 같고 task 가 Ready 또는 Running 이며, 그 회차가 retry 로 닫히지 않았어야 한다(retry 뒤 다음 dispatch 전에는 레코드가 Ready 이고 토큰도 이전 회차 것이므로 블록의 `settled` 로 판정한다). 다른 task·이전 회차의 토큰은 `-32018` `reason: token_mismatch`, 끝난 회차는 `reason: closed`(`state` 에 지금 상태)다. Unknown 도 닫힌 회차다. 세션 토큰으로 부른 agent 세션은 `agent.task_submit_result` 처럼 자기 세션에 지시를 보낸 회차에만 쓴다. 턴 표에서 그 task 의 회차가 이 세션 surface 와 주소의 회차에 묶여 있지 않으면 토큰이 맞아도 `reason: not_the_session` 이다. 이 검사는 토큰·닫힘 검사 뒤에 하므로 끝난 회차에 대한 늦은 쓰기는 세션이어도 `closed` 다. 사용자 CLI 와 플러그인 호출은 주소의 토큰만 본다. 종결 전이는 저장소 잠금 안에서 task 레코드를 쓰므로, 그 쓰기 뒤의 append 는 모두 거절된다. 그래서 블록은 회차가 끝난 순간의 내용으로 확정된다.
- 상한: append 하나가 append 상한(기본 1 KiB)을 넘으면 UTF-8 경계에서 자르고 항목 끝에 `omit_by_limit`(잘린 바이트 수)를 붙인다. 블록의 저장 텍스트 합이 블록 상한(기본 16 KiB)을 넘게 되면 저장하지 않고 `omitted_appends` 만 늘린다. 이 판정은 append 마다 하므로, 큰 기록이 한 번 넘쳐 세어진 뒤에도 남은 자리에 들어가는 짧은 기록은 저장된다(`seq` 는 세어진 것까지 이어 매긴다). 어느 경우든 호출은 성공한다. 상한은 설정의 `[task_pipeline]` 이고 `report_append_bytes < report_block_bytes` 여야 한다(범위 64~65536, 128~131072). 설정 적용 때 어긋난 쌍은 거절하고, 설정 파일에 어긋난 쌍이 있으면 기본값으로 읽는다. 블록 상한의 위쪽은 JSON 이스케이프로 텍스트가 몇 배 커져도 memory 값 하나의 상한(1 MiB) 안에 들도록 정했다.
- 실패·취소·Unknown 회차의 블록도 그 상태로 남는다. Skipped 회차는 실행하지 않아 블록이 없다. retry 는 새 회차 블록(#2, #3 …)을 따로 만든다. task 를 지우거나 GC 하면 블록과 굳힌 자동 항목도 지운다.

경로별 append:

| 경로 | 방법 |
|---|---|
| run · 후처리 CLI · reduce custom 셸 | 자식 환경의 `TASTY_TASK_REPORT` 로 `tasty agent report append '<text>'`(source 는 각각 `run`·`postprocess`·`reduce_custom`) |
| run 의 stderr | `::tasty-report::<text>` 로 시작하는 줄 하나가 항목 하나다(source `stderr_marker`). 러너가 stderr 를 읽으면서 저장하고, 결과 기록 전에 stderr 읽기가 끝나므로 표지는 블록이 닫히기 전에 들어간다. 표지 줄은 저장된 stderr 에도 그대로 남는다. 줄 끝의 `\r` 은 뺀다. 한 줄은 64 KiB 까지만 읽고, 넘어서 버린 바이트 수(줄 끝 `\r` 제외)는 append 상한이 자른 수와 합쳐 `omit_by_limit` 에 남긴다. 블록에 남은 자리가 0 이 되면 그 뒤 표지 줄은 저장소 잠금과 쓰기 없이 세기만 하고, stderr 를 다 읽은 뒤(블록이 닫히기 전) `omitted_appends` 에 한 번에 더한다. 그 사이 설정에서 블록 상한을 올려도 그 회차의 나머지 표지 줄은 세기만 한다. stdout 은 보지 않는다 |
| agent | 지시문 끝에 사용법을 읽는 명령(`tasty agent report usage`) 한 줄과 그 회차의 주소를 붙인다. 에이전트는 `tasty agent report append --address '<주소>' '<text>'` 로 쓴다 |
| custom(IPC 메서드) · reduce 기본 전략 · wait_barrier | custom 기록이 없다. 자동 항목만 있다 |

#### 대기와 실행 시간

`workflow_list`의 최상위 `attention`은 반환한 그룹의 조치 대상을 한데 모은다. 그룹의 `attention`과 `activity_counts`는 직접 속한 작업 기준이다. `workflow_report`의 최상위 `attention`과 저장된 실행의 `run.attention`은 하위 실행까지 포함한다. 각 항목은 `workspace_id`, `workflow`, `task_id`, `attempt_id`, `wait_id`, `surface_id`, `reason`을 담는다. 입력 대기(`awaiting_input`), 결과 불명(`unknown`), 진행 불가(`blocked`), 폴백으로 복구되지 않은 실패(`failed`)를 작업 단위로 센다. 조치 대상 표시는 재시도 가능 여부나 복구 방법을 정하지 않는다.

`task_get`과 `task_list`의 `phase`는 v2 하위 호출과 배리어 대기를 각각 `child_wait`, `barrier_wait`로 구분한다. 후처리 단계에서는 `activity`로 첫 후처리 대기와 실행을 구분한다.

보고서의 `auto.activity`는 현재 상태를 세분한다. 실행 중에는 `executing`, `awaiting_input`, `barrier_wait`, `child_wait`, `postprocess_wait`, `postprocessing`, `retry_wait`로 구분한다. `auto.timing`은 현재 회차 기준이며 재시도 직전에 이전 회차 값을 저장한다. 최초 접수 또는 재시도부터 종결 또는 조회까지 `elapsed_ms = waiting_ms + executing_ms + unmeasured_ms`다. 실행 전 대기, 입력 대기, 배리어와 하위 실행 대기, 후처리 시작·재시도 대기를 대기로 센다. v2 run은 프로세스 시작부터 출력 수집까지를 기록하고 다음 폴링까지는 대기로 센다. 외부 작업의 내부 대기는 별도로 선언하지 않으면 실행에 포함된다. 에이전트와 외부 비동기 작업은 엔진이 관찰한 상태 전이 시각을 쓴다.

저장된 실행의 `run.timing`은 하위 실행까지 포함해 하나 이상의 작업이 실행된 구간의 합집합을 쓴다. 이전 회차나 구간 기록이 없는 부분은 겹침을 알 수 없어 미측정으로 표시한다. 한 회차에서 최근 실행 구간 64개를 넘으면 오래된 구간의 합만 유지한다. 이때 작업의 실행 합계는 유지하며 실행 전체에서 겹침을 판정할 수 없는 구간은 미측정으로 남긴다.

조회는 `agent.workflow_report`(`{id, workspace_id?, task?, attempt?, include_raw?}`, CLI `tasty agent workflow-report <workflow> [--workspace N] [--task <id> [--attempt <n>]] [--include-raw]`)다. 응답은 `{workflow, workspace_id, name, tasks: [{task_id, name, auto, attempts: [{attempt, state, custom, auto?}]}]}` 이다. 맨 위 `auto` 는 고른 회차(주지 않으면 지금 레코드)의 자동 항목이다. retry 로 닫힌 회차는 `attempts[]` 항목에도 굳힌 `auto` 가 실리고, 굳힌 값이 없는 회차(이 저장이 생기기 전에 닫힌 회차)는 `null` 이다. 지금 회차의 항목에는 `auto` 가 없다(맨 위와 같다). 굳힌 `raw` 도 `include_raw` 일 때만 싣는다. `attempt` 는 `task` 가 있어야 한다. append 는 `agent.report_append`(`{address, text}`, 응답 `{result: "stored", seq, omit_by_limit?}` 또는 `{result: "omitted", seq}`)다. agent task 의 세션은 세션 토큰으로 부르므로 `agent` 권한으로 열려 있다. 세션 호출은 자기 세션의 회차로 묶이고, 그 밖의 호출은 주소의 토큰이 쓸 블록을 정한다. CLI `tasty agent report append` 는 성공하면 아무것도 출력하지 않고 종료 코드 0 으로 끝난다(잘리거나 세기만 한 경우도 같다). 거절·연결 실패만 표준 오류에 쓰고 0 이 아닌 코드로 끝난다. 후처리와 reduce 셸에서는 표준 출력이 결과 자리이기 때문이다.

### 저장 형식

v2 task 는 `tasty.agent.typed_task.<id>` 키에 `{"record_format": "tasty.task/v2", "task": {...}}` envelope 로 저장한다. v1 키(`tasty.agent.task.<id>`)와 접두사가 겹치지 않아 v1 목록 조회(구버전 앱 포함)는 v2 레코드를 보지 않는다. 구버전 `Task` 모델은 envelope 를 task 로 읽지 못하므로 v2 레코드를 실행하지 않는다. 현재 저장소는 v1 namespace 에서 계약을 가진 레코드와 모르는 `record_format` 을 오류로 보고한다.


## 한계

호스트가 Run 의 자식이 끝나기 전에 죽으면 자식은 init(1) 등으로 넘어가 Tasty 가 종료 코드를 받을 수 없다. 재시작 뒤 그 task 는 결과를 꾸미지 않고 `unknown`(`state.reason` 에 사유)이 된다. 프로세스가 아직 살아 있으면 끝날 때까지 Running 으로 기다린 뒤 `unknown` 이 된다. `unknown` 은 종결이 아니다. 하류는 실패 전파 없이 기다리고(workflow 집계에서는 `blocked`), fallback 도 실행되지 않는다. 사람이 결과를 확인한 뒤 `retry`(새 회차로 다시 실행)나 `cancel` 로 정한다. 감시 프로세스를 두어 종료 코드를 남기는 방식은 쓰지 않는다. 풀 요소나 예산 예약을 쥔 Run 도 같다. 프로세스가 살아 있는 동안 점유를 유지하고, 끝난 것을 확인한 때 반환한다. `unknown` task 는 점유를 쥐지 않으며 `retry` 가 새 회차로 다시 얻는다. 감시할 Run handle 이 없는 Running task 의 점유는 부팅 정리(`purge_stale_holders`)가 반환하고 `Failed("host restart")` 로 끝낸다.

같은 이유로 **캡처한 stdout/stderr 도 유실된다** — 자식은 호스트 재시작 후에도 살아남지만(수명 계약은 그대로 유지), 파이프를 들고 있던 드레인 스레드는 호스트와 함께 사라지므로 그 사이의 출력은 다시 읽을 방법이 없다. 장시간 작업(빌드/배포)의 결과 보존이 중요해지면 `pty.*` 기반 별도 경로가 더 맞다.

그래프 제출에서 그래프 레코드를 쓴 뒤 readiness 반영을 마치기 전에 호스트가 죽거나 저장이 실패하면(응답 `-32603`, `error.data.possibly_active: true`), 그래프는 활성이고 일부 task 는 이미 실행됐을 수 있다. 반영하지 못한 의존 없는 task 는 Waiting 으로 남는다. 다음 부팅이나 러너 시작이 readiness 를 다시 평가해 남은 task 를 마저 활성화하므로, 그래프를 그대로 실행하려면 러너를 다시 시작하면 된다. 실행하지 않고 다시 제출하려면 다음 순서로 한다.

1. `task_list` 로 그 그래프(`graph_id`)의 task 상태를 확인한다.
2. 남은 Waiting task 를 `task_purge`(`states: ["waiting"]`)나 `task_delete` 로 지운다.
3. 지운 task 를 담은 그래프를 다시 제출한다. 새 그래프 id 가 붙는다. 이미 성공해 남아 있는 task 와 id 가 겹치면 거절되므로, 그런 task 를 다시 실행하려면 다른 id 를 쓴다. 남아 있는 task 를 원본으로 읽는 binding 은 그 id 를 그대로 참조할 수 있다.

그래프 레코드를 쓰기 전에 죽으면 활성화 전 task 가 남지만 실행되지 않으며 `task_delete`·`task_purge` 로 지운다.

### 시계 변경

러너와 협업 기능의 기한·간격은 벽시계(unix 밀리초)로 잰다. task 기한과 barrier 시간 제한은 레코드와 handle에 저장된다. 재시작 뒤 task 기한을 어떻게 쓰는지는 task 종류마다 다르다(표 아래). 조회 간격과 injector 준비 유예는 러너 메모리에만 있다. 판정은 그 값을 보는 때(러너 tick `TICK_INTERVAL` 500ms, 획득·조회 호출)의 시각으로 한다. 컴퓨터 시계가 바뀌어도 보정하지 않는다. 시계가 뒤로 가면 기한과 간격이 그만큼 늦게 지난다. 앞으로 뛰면 새 시각이 넘어선 기한만 일찍 지나고, 처리는 그 값을 검사하는 지점에서 일어난다. 다른 기능에 공통인 규칙은 [시각과 시간대](../design/systems/time.md#컴퓨터-시계가-바뀌면)에 있다.

| 대상 | 시계가 뒤로 가면 | 앞으로 뛰어 새 시각이 경계를 넘으면 |
|---|---|---|
| task 기한(Custom 조회, agent 턴, push 완료 대기의 `deadline_ms`) | 시간 초과가 그만큼 늦다 | 기한을 검사하는 지점(표 아래)에서 시간 초과로 끝난다 |
| barrier 시간 제한(timeout을 준 것만. 없으면 만료하지 않는다) | barrier가 그만큼 더 유지된다 | timeout을 넘긴 열린 barrier는 시간 초과로 끝난다 |
| 조회 간격(`interval_ms`, 지난 조회를 끝낸 시각 + 간격) | 다음 조회가 뒤로 간 만큼 미뤄진다. 그동안 기한 검사는 tick마다 한다 | 다음 tick에 조회한다 |
| injector 준비 유예(`INJECTOR_GRACE_MS`, 첫 미준비 응답 때 그 시각 + 30초로 잡는다) | 유예가 그만큼 길어진다 | 유예 기한을 넘긴 뒤 받은 미준비 응답에서 실패한다 |
| 후처리 재시도(`not_before_ms`, 직전 후처리 실행의 보고를 기록한 시각 + `retry_delay_ms`) | 재시도가 뒤로 간 만큼 늦다 | 그 시각을 넘긴 다음 tick에 재시도를 시작한다 |
| rate-limit 보충 | 마지막 보충 시각보다 이른 시각에는 보충하지 않으므로, 시계가 그 시각을 다시 지날 때까지 토큰이 늘지 않는다. 잔량이 0이던 agent는 그동안 제한 대상 IPC가 `throttled`로 거절된다 | 뛴 폭을 포함한 경과 시간만큼 보충되며 `burst`를 넘지 않는다 |
| [자동 GC](#자동-gc)(7일, 부팅 정리 때만 돈다) | 지우는 시점이 늦다 | 다음 부팅 때 새 시각 기준으로 7일을 넘긴 task가 후보가 된다(대기 중인 task 포함). Running, 종료를 확인 중인 handle이 남은 task, 후보 밖에서 참조하는 task는 지우지 않는다 |

task 기한은 실행 중에 종류마다 다음 지점에서 검사한다.

- Custom 조회: 다음 조회가 아직 이르면 tick마다 기한만 검사한다. 조회할 때가 되면 먼저 조회하고, 응답이 성공·실패 상태면 그 결과로 끝내며, 비종결 응답이나 호스트 지연 응답일 때 기한을 검사한다. injector가 아직 준비되지 않았다는 응답이면 기한을 검사하지 않고 injector 준비 유예를 따른다.
- agent 턴: 지시를 아직 보내지 않았으면 provider 상태가 `idle`이 아닐 때만 기한을 검사한다. `idle`이면 기한과 관계없이 지시를 보내고 진행 중으로 남는다. 보낸 지시가 큐에서 만료돼 전달되지 않았으면 그때 기한을 검사한다. 지시를 보낸 뒤에는 턴 종료 보고(답·오류)와 surface 종료를 먼저 보고, 둘 다 없을 때 기한을 검사한다.
- push 완료 대기: 실행 중인 러너의 tick이 기한이 지난 대기를 시간 초과로 거둔다.

재시작 뒤에는 저장된 handle로 다음과 같이 이어 간다.

- Custom 조회: handle을 복원하고 위 규칙대로 조회와 기한 검사를 이어 간다.
- push 완료 대기: 복원할 때 그 시각이 기한에 닿았으면 그 자리에서 실패로 끝낸다. 아직이면 기한을 공유 대기에 다시 건다.
- agent 턴: 턴 표를 저장하지 않으므로 기한과 관계없이 `agent_unavailable` 실패로 끝낸다.

## 관련

- [telemetry › AgentId](../features/telemetry/index.md#agentid--agent-식별) — `AgentId` 도출 · [reference/api](../reference/api.md) — agent namespace

## 저장 키에 사용하는 이름

barrier·rate-limit 이름과 task ID는 소문자 `a-z`, 숫자, `.`, `_`, `-`를 사용한다.
저장 키 전체는 256바이트 이하이며, 각 종류의 내부 접두사 길이만큼 이름의 한도가 줄어든다.
빈 값은 기존 규칙대로 허용한다. 생성뿐 아니라 조회·삭제·획득 등 이름을 받는 경로에 같은
검사를 적용하고 위반은 `-32602` 입력 오류로 반환한다.

공용 `tasty_agent::component_key`는 허용 문자와 전체 길이를 `tasty_memory`의 규칙으로
확인한다. 오류에는 입력한 값 기준의 위치·문자·남은 바이트 한도를 싣는다.
비ASCII 문자를 바이트로 잘라 잘못 표시하지 않는다. 새 저장소도 이 함수를 사용한다.
자원 풀 이름은 정의 파일 이름이 되므로 소문자 `a-z`, 숫자, `_`, `-` 1~64자만 받는다.
