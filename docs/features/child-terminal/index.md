# child-terminal (호스트 내재화 자식 터미널 관리 · `tasty terminal`)

- **Status**: Implemented
- **주체**: AI Agent
- **설계**: [Attach 메커니즘](../../dev-guide/attach-behavior.md) (soft 점유 소비자)
- **코드**: `src/runtime/child_terminal.rs` (registry) · `src/adapters/ipc/handler/terminal.rs` (IPC) · `crates/tasty-cli/src/commands/terminal.rs` (CLI)
- **화면**: 없음 — headless 전용 (자식은 일반 terminal surface 로 렌더; soft 점유 테두리는 [surface-highlight](../surface-highlight/index.md)/점유 계약)

## 새 자식의 대상 워크스페이스

`tasty terminal spawn-targets --surface 513 --workspaces 514,515`는 513에서 새로 만드는 자식의 대상을 두 워크스페이스로 제한한다. 부모와 같은 창에서 열려 있는 워크스페이스의 숫자 ID를 쓴다. 이름을 바꾸거나 같은 이름으로 새로 만든 워크스페이스에 권한을 넘기지 않는다. 다른 부모가 같은 목록을 쓸 수 있다. 제한 설정으로 점유나 제어권을 얻지 않는다.

- 조회는 `tasty terminal spawn-targets --surface 513`, 해제는 `tasty terminal spawn-targets --surface 513 --clear`다. 설정이 없으면 기존 규칙만 적용한다. 선언에 빈 배열은 쓸 수 없다. 마지막 대상이 닫혔으면 조회 결과는 빈 배열이고 새 자식은 만들 수 없다. 이때에도 해제는 명시적으로 요청한다.
- IPC `terminal.spawn_targets`는 `surface`에 부모 ID를 받고 조회 시에는 다른 인자가 필요 없다. 변경할 때에는 `workspaces`에 ID 배열이나 `clear: true` 중 하나를 보낸다. 응답 `{surface, workspaces}`에서 미설정은 null이다. 변경은 자식 관계 저장소가 쓰기를 마친 뒤 답한다. 에이전트 호출에는 surface.write가 필요하다.
- 제한은 `terminal.spawn`의 최종 pane 소속과 원격 `attach.agent_call`의 spawn에만 적용한다. 창이 다르면 대상 창에서도 부모의 마지막 저장 결과를 사용한다. 기존 자식, 입양, 재시작, 이동에는 적용하지 않고 손자에게 상속하지 않는다. 레이아웃을 복원하면 같은 ID로 살아 있는 대상만 다시 쓸 수 있다. 제한 밖 요청은 -32602로 거절한다. 허용된 대상도 기존 점유·attach 권한 검사를 통과해야 한다.
- Codex의 등록 키는 계속 `codex:<thread>`다. 실행 위치는 별도로 조회한다. 연결된 부모의 `origin_surface`를 로컬 요청과 원격 호출의 부모 정보로 전달한다. 서버에 전달하는 플러그인 인자에는 넣지 않는다. 호스트도 저장된 세션 ID를 대조하고 중복이나 불일치를 거절한다. 실제 서피스가 없는 외부 부모는 기존 규칙을 따른다. 선언은 부모에 대한 생성 조건이며 호출자 인증 수단이 아니다.

## 목적

에이전트가 자식 터미널을 만들고 메시지를 보내고 종료할 수 있도록 호스트가 공통 기능을
제공한다. 자식 목록과 점유 관리는 호스트가 맡고, Codex·Claude 명령 구성은 각 플러그인이 맡는다.

attach 플러그인이 점유한 원격 workspace에서 자식을 만들 때 시작 명령을 함께 지정할 수 있다. 자식 등록이 저장된 뒤 명령 본문을 보내고, Enter를 보내기 직전에 같은 터미널과 점유인지 다시 확인한다. 그 사이 연결이 끊기거나 점유가 바뀌면 남은 입력을 취소한다.

## 내부 동작 (headless-valid)

### 자식 목록과 상태 기록

`ChildTerminalRegistry`는 부모별 자식 목록, 자식의 부모, 부모별 다음 index, 자식의
idle/needs_input 상태를 보관한다. 마지막 상태 보고 시각 `last_state_report_at`도 저장해
훅이 얼마나 오래 오지 않았는지 판단한다. 등록할 때 초기화하고 `terminal.set_state`마다
갱신하며, 재시작 후에도 해석하도록 Unix epoch 밀리초를 쓴다.

목록은 `~/.tasty/child-terminals.json`에 영속한다. 등록·제거 시 즉시 저장하며, 이전 파일에
보고 시각이 없으면 `serde(default)`로 빈 맵을 사용한다. 이 목록은 session token 추적
(`session.rs`)이나 셸 서브프로세스 추적(`runner_host`의 `shell_children`)과 별개다.
호스트는 접근할 때마다 실제 surface 목록과 대조해 사라진 자식을 제거한다. 재시작 후 첫
접근에서도 이전 세션의 잔재를 정리한다.

프로세스가 시작해 이 파일을 처음 읽을 때 원격 출처 부모(`attach:o<n>`)의 목록·다음 번호와 그 자식의
관계·상태를 지우고 파일에도 쓴다. 파일에 쓰지 못해도 이 프로세스가 쓰는 값에서는 지운다. 출처 번호는
서버 프로세스 메모리에서만 발급한다. 카운터는 프로세스마다 0에서 시작하고 첫 연결이 1을 받으므로, 남겨
두면 같은 번호를 받은 새 출처의 자식으로 읽힌다. 자식 surface는 닫지 않고 부모 없는
surface로 남는다([attach 동작](../../dev-guide/attach-behavior.md#출처)). 이 정리는 IPC를 받기 전의 시작
읽기에서만 하고, 그 뒤 윈도우·headless engine이 만든 원격 출처 자식은 지우지 않는다.

프로세스의 registry 하나가 시작할 때 이 파일을 읽고, 윈도우마다 engine 이 그 값을 나눠 받아 따로
고친다. 저장은 명령마다 파일을 다시 읽어 합친다(아래 "저장"). 항목마다 그 surface 가 속한 레이아웃을 함께
저장한다. 메인 윈도우면 레이아웃 슬롯(`slot_of`), 디스플레이 윈도우면 그 디스플레이 레이아웃(`display_of`)이다. surface 는 한 engine 에만 있으므로 engine 은 자기 레이아웃의 항목과, 자기가
등록·변경·해제했거나 살아 있는 것을 본 surface 의 항목만 소유한다. 슬롯이 없는 headless engine 은
하나뿐이므로 읽은 항목을 모두 소유한다.

- **저장**: 파일을 다시 읽어 소유한 surface 의 항목은 메모리 값으로, 나머지는 파일 값으로 합친 뒤
  쓴다. 메모리도 합친 결과로 바꾼다. 그래서 한 윈도우의 저장이 다른 윈도우가 등록한 관계를 지우지 않는다.
- **정리**: 이 engine 이 소유했는데 지금 이 engine 에 없는 surface 만 지운다. 다른 윈도우의 surface 나
  재시작 뒤 아직 열지 않은 윈도우의 surface 는 이 engine 에 없어도 지우지 않는다. 그런 항목은 그 윈도우가
  다시 열려 정리하거나 surface 가 닫힐 때 지운다.
- **시작할 때**: `restore_layout = false` 이면 첫 engine 을 만들기 전에 파일의 관계를 모두 버린다(이전
  실행의 surface 는 어느 윈도우에도 돌아오지 않는다). 켜져 있으면 시작 복원(journal bootstrap)이 슬롯을
  정한 뒤, 복원한 engine 을 그 슬롯에 다시 묶고 다시 열 수 있는 슬롯(journal 이 아는 은퇴하지 않은
  슬롯)·디스플레이 레이아웃과 지금 열린 것 밖의 항목을 지운다. 슬롯 표시가 없는 이전 형식의 항목은 첫 복원 윈도우의 슬롯에
  속한 것으로 본다.
- **윈도우를 닫을 때**: `restore_layout = false` 라 슬롯을 다시 열지 않으면 그 윈도우가 소유한 항목(빈
  부모 목록·다음 번호 포함)을 지운다. 켜져 있으면 윈도우를 다시 열 수 있으므로 그대로 둔다. 디스플레이 윈도우는
  이 설정과 관계없이 workspace 가 하나도 남지 않았을 때만 지운다. 플러그인 창은 이 설정과 관계없이 지운다.

### External 부모

부모가 이 Tasty의 surface가 아닐 때(예: 다른 프로세스의 에이전트 대화) 플러그인은 `parent_external`
문자열로 부모를 지정한다. 호스트는 이 키를 해석하지 않고 같은 문자열끼리 같은 부모로 본다. 키는
1~256 byte이며 공백·제어문자를 넣을 수 없다. 어떤 provider의 식별자로 키를 만들지는 플러그인이 정한다.

- **저장**: Surface 부모와 같은 registry의 별도 필드(`external_children`·`external_parent_of`·
  `external_next_index`)에 둔다. 비어 있으면 파일에 쓰지 않으므로 Surface 부모만 쓰는 파일은 이전 형식과
  같고, 이전 버전은 이 필드를 무시한다. 가짜 부모 surface를 만들지 않는다.
- **소유**: 항목은 자식 surface 의 소유·슬롯을 따른다. 저장·정리·창 닫기·시작 시 정리는 Surface 부모와
  같은 규칙으로 자식을 지운다.
- **번호**: 부모별로 0부터 준다. 여러 윈도우가 같은 키에 자식을 달 수 있으므로 번호를 예약할 때 파일을
  먼저 합치고, 저장할 때 다음 번호는 큰 값을 남긴다. 마지막 자식이 release·kill·닫기·정리로 빠지면 그
  부모의 목록과 다음 번호를 지우므로 다음 spawn은 0부터 받는다. 다른 윈도우에 자식이 남아 있거나, 파일의
  다음 번호가 알려진 자식 번호보다 커서 다른 윈도우가 예약만 하고 아직 등록하지 않은 번호가 있을 수 있으면
  번호를 유지한다. 중복 번호를 막기 위해 재시작을 미루는 쪽을 택한다.
- **점유**: soft 점유의 소유자로 External 키를 기록한다. 포커스 시점 정리는 사라진 부모 surface만 보므로
  External 소유 점유는 release·kill·surface 닫기로만 풀린다.
- **부모 생략 폴백**: `single_parent`는 surface 부모만 센다. External 부모의 자식에는 항상
  `parent_external`을 명시한다.

### 상태 보고와 화면 알림

`terminal.set_state --state needs_input`는 자식 상태만 갱신한다. 화면 표시를 담당하는
[AttentionStore](../surface-highlight/index.md)의 `AttentionKind::NeedsInput`와는 별개다.
Claude 플러그인은 같은 훅에서 `terminal.set_state`와
`surface.completion { kind: "needs_input" }`를 함께 호출한다
(`tasty-official-plugins/crates/tasty-plugin-claude/src/hook.rs::apply_hook`). 사용자가 탭을 보면 해제되는 것은
화면 알림이며, `tasty terminal state`의 상태 보고는 바뀌지 않는다.

### spawn과 점유

spawn은 지정한 workspace의 pane에 `terminal` 탭을 만들고 registry에 등록한다.
새 자식에는 부모(surface 또는 External 키)를 소유자로 하는 soft 점유를 설정한다. soft 점유는 표시만 하고
입력을 막지 않는다(`attached=false`). 부모가 사라지면 포커스 시점의 지연 정리로 해제한다.

`command`는 선택 사항이다. 생략하면 탭 생성·등록·soft 점유·`child_surface_id` 반환까지만
진행한다. Codex·Claude 플러그인은 이 ID를 받은 뒤 session token과 surface ID를 포함한
명령을 구성해 `surface.send`로 보낸다. 호스트는 지정된 명령 문자열을 그대로 전송한다.

점유는 부모를 기록하며 설정하고(`occupy_soft`·`acquire_soft`), 같은 부모를 확인한 뒤 해제한다(`release_soft_occupancy`·`release_soft`). 부모를 확인하지 않는 `release_occupancy(child)`는 사용자가 직접 점유를 풀 때만 쓴다. 외부 `occupancy.*` IPC는 없다
([Attach 메커니즘](../../dev-guide/attach-behavior.md)).

### adopt와 release

adopt는 새 PTY를 만들지 않고 기존 surface를 자식으로 등록한다. 대상 존재, 자기 자신인지,
이미 등록됐는지, 부모의 조상인지, hard 점유 중인지, 다른 부모가 soft 점유했는지를 순서대로 검사한다.
부모-자식 관계는 트리이므로 대상이 부모의 surface 부모 사슬에 있으면 순환이 생겨 거절한다. registry가
관계를 파일에 쓰는 자리도 같은 순환을 거절하므로 원격 spawn 결과 등록 같은 다른 adopt 경로도 순환을 만들지
못한다. 이미 저장된 순환은 끊지 않는다. 시작 읽기가 그 surface를 경고 로그로 남기고, 사슬을 걷는 쪽이
지난 surface를 기억해 멈춘다. 검사에서 거절하면 registry는 변경하지 않는다. 통과하면 관계를 파일에 저장하고,
저장이 끝난 뒤 soft 점유를 설정하고 답한다. 저장이 실패하면 점유하지 않고 오류로 답한다. 저장하는 사이
대상이 닫히거나 바뀌었으면 관계만 저장됐다는 오류로 답한다(`src/runtime/child_terminal/effects.rs`).

release는 자식 관계와 soft 점유만 제거하고 탭은 남긴다. registry에서 제거해 저장하고,
저장이 끝난 뒤 부모까지 확인하는 `release_soft(child, parent)`로 점유를 해제한다. 따라서 hard
점유를 해제하지 않는다. 점유가 이미 풀려 있어 해제에 실패하더라도 경고만 기록하고
관계 제거는 성공한다. kill은 surface를 닫고, 닫힌 surface를 정리하면서 관계와 soft 점유를 제거한다.
kill도 hard 점유는 해제하지 않는다. child가 원격 attach로 hard 점유되어 있으면 `surface.close`와
같은 사유로 거절하고 관계·점유·탭을 그대로 둔다. 점유를 강제로 풀면 holder가 workspace 전체에서
분리되기 때문이다. 예외로 원격 holder가 만든 자식(`attach:o<n>` 부모)을 그 holder의 호출을 처리하는 plugin이
kill하면 holder가 스스로 닫은 것으로 처리한다(`src/app/journal/commands/close.rs`의 `attach_child_kill`).

Claude의 PTY 오류 스캐너는 `terminal.parent`로 관계가 남아 있는지 확인한다. release 후에도
surface는 살아 있으므로 `surface.locate`로 대신 판단하면 감시를 끝낼 수 없다.
release는 해당 자식의 `claude-error` 알림도 중단한다
([Claude 플러그인](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md)의 PTY 오류 스캔 범위 참고).

## 훅과 출력 관측을 함께 사용하는 상태 판정


`terminal.children`과 `terminal.state`는 훅으로 보고받은 상태와 호스트 관측을 함께 사용한다.
두 경로는 `EngineRef::child_liveness{,_with_live}`를 공유한다.
registry의 `active`는 idle이나 입력 대기 보고가 없다는 뜻이므로 실제 실행의 증거가 부족할 수 있다.
상태를 보완하기 위해 busy 캐시·최근 조회한 전경 이름·출력 시각을 함께 사용한다.
이 값들은 프로세스의 생존이나 종료를 직접 검사한 결과가 아니다.
`confirmed`도 특정 관측 분기에 붙이는 응답 분류이며, OS의 종료·회수 확인을 뜻하지 않는다.
마지막 훅 보고 시각은 등록 시 초기화하고 각 보고 때 갱신하며, 재시작 후에도 해석할 수 있도록
Unix epoch 밀리초로 저장한다. 관측 조합은 registry 밖의 순수 함수에서 판단한다.

### 판정 우선순위

위에서 아래로 먼저 맞는 규칙이 이긴다.

| # | 조건 | `state` | `confidence` | `evidence` |
|---|---|---|---|---|
| 1 | surface 가 라이브 트리에 없음 | `exited` | `confirmed` | `surface_gone` |
| 2 | hook 이 `needs_input` 보고 | `needs_input` | `reported` | `hook_needs_input` |
| 3 | hook 이 `idle` 보고 | `idle` | `reported` | `hook_idle` |
| 4 | busy 캐시가 true | `active` | `confirmed` | `pty_busy` |
| 5 | 로컬 TerminalStore에 없음(deferred·mirror 등) | `active` | `unobserved` | `pty_not_started` |
| 6 | 캐시된 전경 이름이 알려진 셸 이름 | `stale` | `confirmed` | `foreground_is_shell` |
| 7 | 로컬 출력 후 경과시간을 알 수 없음 | `active` | `unobserved` | `observation_unavailable` |
| 8 | 무출력 < 임계값 | `active` | `heuristic` | `recent_output` |
| 9 | 무출력 ≥ 임계값 && hook 침묵 < 임계값 | `active` | `heuristic` | `recent_hook_report` |
| 10 | 무출력 ≥ 임계값 && hook 침묵 ≥ 임계값 | `stale` | `heuristic` | `output_and_hook_silent` |

- 2·3은 명시적으로 받은 보고를 출력 관측보다 우선한다. 보고의 진위나 최신성을
  검증했다는 뜻은 아니며, 보고가 오래됐어도 이 두 분기가 우선한다.
- 4의 busy 캐시는 최근 출력뿐 아니라 터미널 상태 락 경합 때문에 true가 될 수도 있다.
  mirror는 원격에서 전달받은 busy 캐시를 사용한다.
- 5는 로컬 Terminal이 없을 때 무출력 시간만으로 stale을 만들지 않도록 한다.
  이 조건만으로 deferred와 mirror를 구별하지 않는다.
- 6은 마지막 전경 조회의 이름을 사용한다. 현재 프로세스를 다시 조회하거나
  에이전트의 종료 상태를 OS에서 기다린 결과가 아니다.
- 무출력 시간은 Tasty가 OS PTY 크기를 바꾼 뒤 앱이 다시 그리는 출력을 세지 않는다(`Terminal::silence_since`, [그릴 때 적용](../../design/policies/render-on-draw.md#적용이-일으킨-출력)). 그래서 부모가 자식 workspace를 열어 보기만 해서는 `recent_output` 근거의 `active`가 켜지거나 늘어나지 않는다.
- 임계값은 무출력 `CHILD_OUTPUT_SILENCE` = 120s, hook 침묵 `CHILD_HOOK_SILENCE` = 300s다.
  busy의 짧은 출력 구간인 `BUSY_OUTPUT_WINDOW`(2s)와 용도가 다르다.
- hook 보고 기준 시각이 없으면 침묵으로 간주한다. 무출력 시간도 이미 임계값을 넘겼고
  최근 보고를 확인할 수 없을 때 stale로 분류한다.

### 미등록 surface

`terminal.state`는 registry에 등록되지 않은 surface도 조회할 수 있다.
응답은 registry 원값에 관측을 합친 판정이다. 예를 들어 로컬 Terminal이 있고
busy가 아니며 캐시된 전경 이름이 셸이면 `stale`/`foreground_is_shell`을 반환한다.
이름 캐시만으로 해당 surface에서 실행 중인 프로그램이 없다고 단정할 수는 없다.
라이브 트리에는 있지만 로컬 Terminal이 없으면 앞선 훅·busy 분기를 거친 뒤 `active`/`pty_not_started`로 남는다.

### `stale` 의 의미와 한계

`stale`은 surface가 있지만 전경 이름이 셸이거나 출력·훅 보고가 오래 없다는 분류다.
`exited`는 surface가 라이브 트리에 없다는 분류다. 어느 쪽도 OS 프로세스의 종료·회수를
직접 확인한 값은 아니다. `terminal.adopt`로 등록한 자식은 처음부터 일반 셸일 수도 있다.

무출력 시간만으로는 SIGSTOP, 긴 추론, 출력 없는 긴 명령을 구별할 수 없다.
`reported`는 훅으로 받은 상태, `unobserved`는 필요한 관측이 없어 active로 남긴 상태다.
`confirmed`를 포함한 이 분류만으로 작업 성공이나 재시작 가능 여부를 결정하지 않는다.

### 출력 전용

`stale`/`exited` 는 호스트가 관측으로만 만들어내는 값이다. `terminal.set_state` 는
여전히 `idle`/`needs_input`/`active` 세 값만 받는다 — hook 이 파생 상태를 registry 에
밀어넣을 수 있으면 호스트 관측과 훅 보고를 구분할 수 없게 된다.

### 조회만이 소비처가 아니다 — push 축

Claude 플러그인의 `error_scan`은 출력 정지가 일정 시간 이어지면 `terminal.state`를 조회한다.
상태가 `active` 또는 `stale`이면 `claude-error-stalled` → `notify-error` 경로로 부모의
[완료 알림 로그](../../dev-guide/external-interaction.md#child-완료-알림--completion-log)에 남긴다.
이 이벤트 이름은 기존 구독을 유지하기 위한 것이며 오류가 검출되지 않은 정지도 포함한다.
알림 문구는 오류 뒤 정지, 오류 없이 정지한 경우, 백그라운드 작업을 기다리는 경우를 구분한다.
오류 뒤 정지는 `[error]`, 나머지 둘은 `[warning]` 표지로 시작한다.
훅 `claude-error-stalled`는 `active`·`stale` 모두에서 모든 부모에게 발화한다. 공식 Claude 플러그인 0.3.6부터는
오류 없는 정지(백그라운드 작업 대기가 아닌 것)이고 상태가 `active`가 아니면(`stale`), 그 자식에 살아 있는 idle 체크를 건 부모와
그 조용한 구간에 idle 줄을 이미 받은 부모의 로그에는 정지 줄을 쓰지 않는다(`notify-error` 응답 `{"skipped":"idle_check"}`).
같은 조용함을 두 알림이 따로 알리지 않기 위해서다. 체크가 없는 자식, 체크를 걸지 않은 다른 부모는 예전처럼 정지 줄을 받는다.
오류 뒤 정지와 백그라운드 작업 대기의 무출력 알림은 idle 체크와 무관하다.

오류 직후 정지는 `STALL_QUIET`(30초), 오류 없는 정지는 플러그인 설정 `no_output_notice_secs`(기본 600초)로 확인한다. 이 설정은 `stale` 분류의 `CHILD_OUTPUT_SILENCE`와 별개다.
정지 시간·중복 여부·쿨다운을 먼저 확인하므로 매 tick마다 상태 조회를 보내지는 않는다.
한 정지 구간에서는 한 번만 알리고 출력이 다시 시작되면 재알림을 허용한다.
백그라운드 작업을 기다리는 자식(대기 Stop 뒤)은 기다리는 작업의 출력 파일을 찾아 모두 `no_output_notice_secs` 동안 바뀌지 않으면 작업 이름을 적어 알린다. 파일을 찾지 못하면 화면 출력을 10분과 설정값 중 큰 값으로 본다. 어느 쪽이든 대기 한 번에 한 번만 알린다. Monitor 작업은 이벤트가 있을 때만 출력하므로 이 판정에서 뺀다. Monitor만 남기고 턴을 끝낸 자식은 `idle`이 되고 부모에게 완료 줄이 한 번 간다. Monitor 이벤트로 열린 턴 뒤에도 `idle`로 돌아오며, 새 `spawn`·`tell` 없이는 완료 줄이 더 나가지 않는다. Monitor와 다른 백그라운드 작업이 섞이면 `active`(대기)다.
에이전트는 `tasty claude quiet --surface <N> [--task <id>] --secs <초>`로 예상 무출력 기간을 선언할 수 있다. 양수는 그동안의 무출력 알림을 쌓았다가 선언이 끝날 때 한 줄로 묶어 보내고, `-1`은 작업이 끝나거나 `--clear`할 때까지 버린다. 상태 변경·오류 알림은 선언과 관계없이 바로 나가며 오류 알림은 그 surface의 선언을 모두 끝낸다([무출력 알림 선언](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md#무출력-알림-선언-claudequiet)).
세부 규칙은 플러그인 레포의 [Claude 통합 정지 알림](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md#정지-알림-claude-error-stalled--부모-completion-log)에 있다.
나중에 실제 `needs_input` 훅이 와도 그 알림은 별도로 전달한다.

공식 Claude 플러그인 0.3.6부터 부모는 자식에 idle 체크를 걸 수 있다(`tasty claude idle-check --surface <자식> [--caller-surface <부모>]`, IPC `claude.idle_check`).
체크는 대상에 아무것도 보내지 않는다. `tell`과 `--prompt`를 준 `spawn`·`respawn`도 체크를 자동으로 걸지만 범위가 좁다. `--prompt`를 준 `spawn`·`respawn`은 물리 surface 부모에게만 걸고, Codex 부모·부모 없는 자식·`child-profile`·`reboot`·늦게 묶인 원격 spawn에는 걸지 않는다. `tell`은 보내기에 성공하고 받을 부모가 있으며 자기 자신에게 보낸 것이 아닐 때 건다(세부는 아래 정본 링크).
idle 체크는 위 정지 알림과 다른 시계다. 판정은 `terminal.state`의 `state`만 보고, `active`를 볼 때마다(근거 무관, `pty_not_started`·`observation_unavailable` 포함) 120초를 다시 센다.
호스트의 `CHILD_OUTPUT_SILENCE`(120초)·`CHILD_HOOK_SILENCE`(300초)와 다른 시계라, 마지막 출력부터 idle 줄까지는 120초보다 길 수 있다.
등록(또는 마지막 `active` 관측) 뒤 120초 동안 `active`도 확정된 턴 종료도 없고 그 회차의 상태가 `active`·`exited`가 아니면 부모 로그에 한 줄을 쓰고 체크가 끝난다.
다시 등록하기 전에는 더 쓰지 않으며 쿨다운은 없다. 줄은 다음 형식이고, 번역 문구라 언어마다 다르며 표지 `[warning] `만 고정이다.

```
[warning] surface <N>: idle check — no active state for <초>s and no finished-turn signal (state now: <상태>). The check has ended; look into the child, and if it should keep working, register a new check with: tasty claude idle-check --surface <N>
```

- 줄 없이 끝나는 경우: 그 체크가 기다리는 턴의 확정 종료(Stop·StopFailure, 게이트가 pass하거나 판정 시간 초과로 확정된 Stop, `session-end`), 원격 자식의 그 지시 결과(`turn_ended`·`turn_failed`)와 원격 `exited`, 대상 `exited`·surface 없음·`kill`·release, `respawn`.
- 끝내지 않는 경우: 백그라운드 작업을 기다리는 Stop, 게이트가 block한 Stop, `subagent-stop`.
- `tell`이 실행 중인 대상에 갔으면 진행 중이던 턴의 끝이 아니라 메시지를 처리한 턴의 끝에서, 입력을 기다리던 대상에 답한 `tell`이면 그 답을 처리한 턴의 끝에서 끝난다.
- surface 전체 무출력 선언(`claude.quiet`)이 열려 있는 동안과 백그라운드 작업 대기(대기 Stop 기록)가 있는 동안은 `active`처럼 기준 시각을 옮긴다.
- 완료·입력 대기·종료 줄(`notify-done`)과 별개 줄이며 서로 끄지 않는다.
- 상태는 대상 surface meta `claude-idle-checks`(플러그인 소유)에 남긴다. 플러그인이 다시 시작되면 되살려 120초를 다시 센다. Tasty를 다시 시작하면 surface ID가 바뀌어 체크가 사라진다.
- 제품은 자동으로 재시도하거나 복구하지 않는다. 줄을 받은 부모의 대응은 [부모 Claude 운영 규약](../../dev-guide/external-interaction.md#부모-claude-운영-규약--idle-체크-줄과-입력-대기-답)에 있다.

세부 규칙은 플러그인 레포의 [Claude 통합 idle 체크](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md#idle-체크-claudeidle_check--부모-completion-log)에 있다.

추정 `stale`도 알림 대상이다(idle 체크를 건 부모에게는 위처럼 idle 줄이 대신한다). 긴 추론과 실제 정지는 구별되지 않을 수 있으므로 부모가
상태를 확인해야 하며 이 알림만으로 작업을 재시작하지 않는다. `stale` 자체도 훅 유실을
증명하지 않는다. 재사용 후보를 세는 `spawn_census`는 `confidence: confirmed`인 `stale`만 포함한다.
이는 캐시된 셸 이름을 근거로 한 목록이며 종료나 훅 유실이 확인됐다는 뜻은 아니다.
이 감시는 `terminal.set_state`를 호출하지 않고 관측 결과를 읽기만 한다.
Codex에는 이 출력 스캐너가 없으므로 같은 감시가 있다고 설명하지 않는다.

### 능동 프로빙 배제

대상 surface 에 입력을 주입해 반응을 보는 능동 프로빙은 사용자 입력 재현이라 release
금지 대상이고([사용자 통제와 데이터 원칙](../../principles/control-and-data.md)), 자식 에이전트의 프롬프트
상태도 오염시킨다. 판정은 **수동 관측만** 쓴다.

### 비용

추가 프로세스 스냅샷은 없다. 전경 프로그램 이름은 1Hz 일괄 폴링이 이미 채우는
`foreground_names` 캐시에서만 읽는다 — 자식마다 `Terminal::foreground_process_info()`
를 개별 호출하면 O(surfaces × processes) 를 되살리는 회귀다
(`src/runtime/terminal_activity.rs` 폴링 주석).

## 인터페이스

- **AI Agent (IPC/CLI)** — 모든 대상은 ID 로 직접 지정(포커스 독립, [포커스 정책](../../design/policies/focus.md)):
  - `tasty terminal spawn --workspace <ws> --command "<cmd>" [--surface <parent>] [--pane] [--cwd] [--role] [--nickname]` ↔ `terminal.spawn`
  - `tasty terminal tell "<text>" [--surface]` ↔ `terminal.tell`
  - `tasty terminal children [--surface] [--format table|json]` ↔ `terminal.children` — 기본 출력은 [부모 ID 표](../../dev-guide/cli-structure.md#부모-id-표-formatparent_tablers)다. 아래 "children 출력" 참조
  - `tasty terminal tree [--surface <base>] [--full-tree] [--format table|json]` ↔ `terminal.tree` — 기준 surface의 조상과 모든 깊이 자손을 여러 단계 부모 ID 표로 낸다. 아래 "트리 조회" 참조
  - `tasty terminal parent --surface <child>` ↔ `terminal.parent`
  - `tasty terminal state --surface <child>` ↔ `terminal.state` — 자식 단건 상태(`idle`/`needs_input`/`active`/`stale`/`exited`) 조회. `terminal.children` 의 항목별 `state` 와 **같은 판정 헬퍼**(`EngineRef::child_liveness`)를 쓰므로 목록과 단건의 답이 갈리지 않는다. 이미 registry 에서 정리된(reconcile 로 사라진) surface 도 라이브 트리와 직접 대조해 `"exited"` 로 판별한다 — `ChildTerminalRegistry::state_of` 자체의 미등록 surface `"active"` fallback 계약은 그대로 둔 채, 상위 판정 계층이 그 위에서 죽은 surface 를 걸러낸다
  - `tasty terminal kill [--surface] --child <n>` ↔ `terminal.kill` — child surface 를 먼저 닫고, 실제로 닫혔을 때만 관계를 지우고 `killed_surface_id` 로 답한다. mirror workspace 의 child 처럼 닫기가 원격 실행 큐로 넘어가면 `{"forwarded": true, "surface_id", "child_index"}` 로 답하고 관계와 soft 점유를 남긴다. 원격이 surface 를 닫으면 구조 delta 반영이 soft 점유를 지우고, 관계는 그 뒤 reconcile 이 정리한다. 닫기가 실패하면 그 오류를 돌려주고 관계·soft 점유는 그대로다
  - `tasty terminal respawn [--surface] --child <n> [--cwd] [--command] [--role] [--nickname]` ↔ `terminal.respawn`
  - `tasty terminal broadcast "<text>" [--surface] [--role]` ↔ `terminal.broadcast`
  - `tasty terminal set-state --surface <child> --state <idle|needs_input|active>` ↔ `terminal.set_state` (에이전트 hook 진입점). **파생 상태(`stale`/`exited`)는 입력으로 받지 않는다** — 출력 전용이다(아래 "상태 판정")
  - `tasty terminal adopt --target <surface> [--surface <parent>] [--cwd] [--role] [--nickname]` ↔ `terminal.adopt` — 새 탭을 만들지 않고, 이미 존재하는 임의의 surface 를 지금 시점에 명시적으로 child 로 등록(soft 점유)한다
  - `tasty terminal release [--surface <parent>] --child <n>` ↔ `terminal.release` — child 관계와 soft 점유만 해제한다. surface(탭) 자체는 닫지 않는다(`terminal.kill`과 달리)
  - `tasty terminal set-nickname [--surface <parent>] --child <n> (--nickname <name> | --clear)` ↔ `terminal.set_nickname` — 실행 중인 child의 nickname만 바꾸거나 지운다. PTY·명령·상태·soft 점유는 그대로다. IPC는 `nickname`(1~256 byte, 제어문자 불가, 빈 문자열 불가) 또는 `clear: true` 중 하나를 받고, 응답은 `{parent, child_index, child_surface_id, nickname}`(지웠으면 `nickname: null`)이다. 저장이 끝난 뒤 답한다. 새 값은 쓰기 성공 결과를 받은 뒤에 조회 값(`terminal.children`)에 들어오고 그다음 응답이 온다. 그 전에는 조회 값에 없으므로 같은 창의 다른 저장에 실리지 않는다. 저장이 접수되지 않았거나 쓰기 실패 결과를 받아 `-32603`으로 답하면 값은 적용되지 않으며, 그 사이 다른 요청(respawn 설치 등)이 명시한 값도 지우지 않는다. 단, writer가 그 쓰기의 결과를 확정하지 못한 `-32603`(메시지 `child registry outcome unknown`. writer가 결과 전에 끝났거나 그 명령의 panic을 잡은 경우)은 값이 파일에 남았을 수 있다. 같은 값을 다시 정하면 그 저장 결과로 확정된다. 같은 자식의 nickname 요청(set_nickname·respawn --nickname·respawn --cwd --nickname)은 모두 명시 대입으로 저장되어 접수 순서대로 쓰이고 마지막에 명시한 값이 조회·파일에 남는다. respawn이 지금 값과 같은 값을 명시해도 앞서 대기 중인 set_nickname 값을 덮는다. respawn의 `--nickname`도 조회 값에는 쓰기가 성공한 뒤에 들어오며, 저장이 실패한 값은 조회 값과 이후 저장에 남지 않는다. 저장은 필드 차이가 비어도 값을 쓰므로 같은 값을 다시 정한 요청도 저장 결과로 답한다. 확인한 자식의 번호가 그 사이 다른 자식에게 넘어갔으면(조회 값이든 저장 시점의 파일이든) 고치지 않고 `-32603`으로 답한다. 자식 surface가 다른 창에 열려 있으면 `-32602`로 거절한다. 숫자 부모 없이 `workspace`를 주었는데 그 workspace가 요청을 받은 창에 없으면(라우터는 찾지 못한 workspace를 포커스 창으로 보낸다) 그 창의 자식을 고치지 않고 `-32602`로 거절한다. Agent 호출자는 `surface.write` 권한이 필요하다. mirror workspace의 원격 자식은 이 인스턴스의 기록만 바뀌고 원격 서버의 기록에는 전하지 않는다
- **External 부모** — 플러그인은 IPC로 직접 쓰고, CLI는 `--parent-external <key>`로 노출한다(`--surface`와 함께 쓸 수 없다). Claude·Codex 플러그인 명령의 일반 spawn·tell은 부모를 스스로 정하므로 사용자가 키를 입력하지 않는다. 이 옵션은 키를 직접 관리하는 스크립트·에이전트용이다:
  - CLI: `tasty terminal spawn --workspace <ws> --parent-external <key> --command "<cmd>"`, `tasty terminal children|tree|kill|respawn|broadcast|release|set-nickname --parent-external <key> [--workspace <ws>]`. `--workspace`는 `--parent-external`과 함께만 받으며 다중 창 라우팅에 쓴다. `--parent-external`을 주면 caller의 `TASTY_SURFACE_ID`를 숫자 부모로 채우지 않는다.
  - `terminal.spawn`은 `parent`(별칭 `surface`) 대신 `parent_external`을 받는다. `workspace`는 그대로 필요하다.
  - `terminal.children`·`tree`·`release`·`kill`·`respawn`·`broadcast`·`set_nickname`은 `surface` 대신 `parent_external`을 받는다(`tree`에서는 그 키가 트리의 기준이다). `tell`은 자식 surface를 직접 지정하므로 바뀌지 않는다.
  - 숫자 부모와 `parent_external`을 함께 주면 `-32602`(`pass either '<key>' or 'parent_external', not both`)로 거절한다.
  - `parent_external`이 문자열이 아니거나 비었거나 256 byte를 넘거나 공백·제어문자를 담으면 `-32602`로 거절한다. 생략으로 읽어 부모 생략 폴백으로 넘기지 않는다. mirror workspace 자식을 닫는 `terminal.kill`도 원격으로 넘기기 전에 같은 규칙으로 판정하므로, 잘못된 키는 다른 부모의 자식을 닫지 않고 같은 오류로 끝난다.
  - `terminal.parent`는 `parent_surface_id`와 함께 `parent_external`(없으면 `null`)을 돌려준다.
  - `terminal.adopt`는 `parent_external`을 받지 않는다.
  - 창이 둘 이상인 GUI에서는 `parent_external`만으로 창을 고를 수 없으므로 `workspace`(이름 또는 ID)를 함께 준다. 없으면 라우팅 단계에서 거절한다.

### children 출력

`tasty terminal children`, `tasty claude children`, `tasty codex children`은 옵션 없이 같은 표를 낸다. 지정한 부모의 직계 자식만 내므로 표는 한 단계이고 `parents`는 모든 행에서 같다. 행은 surface id 숫자 순이다.

```text
| id | parents | nickname | state | cwd | last_report_at | index | confidence | evidence |
|---|---|---|---|---|---|---|---|---|
| 12 | 7 | lane-a | idle | /work/a | 2026-01-05T11:40:00Z | 1 | reported | hook_idle |
```

| 열 | 값 |
|---|---|
| `id` | 자식 surface id |
| `parents` | 조회한 부모. surface id이거나 외부 부모 키(`codex:<thread>`)다 |
| `last_report_at` | 등록 또는 마지막 상태 보고 시각. 초 단위로 내린 UTC다 |
| `index` | `kill`, `respawn`, `release`, `set-nickname`의 `--child`가 받는 번호 |
| `confidence`, `evidence` | 아래 판정 응답 필드. `state`와 함께 읽는다 |

`role`, `remote`, `liveness`, `foreground_process`, `foreground_pid`는 `--format json`으로 본다. `--format json`은 IPC 응답을 그대로 낸다. 모양은 명령마다 다르다([plugin 쌍의 차이](../../dev-guide/paired-agent-handlers.md)). `terminal.children`의 각 항목에는 판정 필드 외에 `parent`(부모 surface id 또는 외부 키)와 `last_report_at`(밀리초, 없으면 `null`)이 있다.

### 자식 그래프

터미널에 포커스를 두고 `Alt+G`를 누르거나 도구 메뉴 또는 터미널 우클릭 메뉴에서 **자식 그래프 열기**를 고른다. 팝업은 그 터미널에 속한다. 탭에서 보려면 `child_graph` 종류의 surface를 열고 기준 터미널을 고른다. 검색 목록에는 열린 창과 보관 중인 창의 터미널이 나온다.

기본 보기에는 기준의 조상과 자손이 표시된다. **전체 트리 표시**를 켜면 형제를 포함한다. 설정의 **기타 → 자식 그래프**에서 새 그래프의 기본값을 정할 수 있다. 카드 선택은 그래프 배율을 유지하며 상세를 연다. 선택한 터미널이 만든 workflow가 있으면 상세에서 workflow 목록을 열 수 있다. 하나만 있어도 목록을 거친다. 뒤로 가면 목록과 원래의 자식 그래프로 차례대로 돌아온다.

원격 기준 터미널을 연결 해제한 뒤에는 그래프 탭에서 **재연결**을 누른다. 같은 프로필의 원래 워크스페이스에서 해당 터미널을 찾는다. 원격 Tasty가 재시작돼도 같은 번호의 터미널이 복구됐다면 다시 선택한다. 터미널이 사라졌을 때는 이유와 번호를 표시한다. 기존 미러는 유지하며, 이 시도를 위해 새로 연 연결은 미러를 만들기 전에 닫는다.

### 트리 조회

그래프 중계를 지원하는 attach 연결에서는 머신을 넘어 조회한다. mirror로 열린 surface는 로컬 번호를 유지하고, 직접 mirror하지 않은 원격 surface는 프로세스 식별자와 원격 번호로 표시한다. JSON의 `gaps`에는 조회할 수 없었던 연결과 사유가 실린다. 원격 범위와 연결 판정은 [attach 동작](../../dev-guide/attach-behavior.md)을 따른다.

`tasty terminal tree`(`terminal.tree`)는 기준에서 본 child 트리를 낸다. 기준은 `surface`(CLI는 생략하면 caller의 `TASTY_SURFACE_ID`) 또는 `parent_external` 키 하나다. IPC 요청은 둘 중 하나를 반드시 준다. `terminal.children`처럼 기준을 생략하면 유일한 부모로 대신하는 동작은 없고, 두 명령이 같은 것은 CLI의 `TASTY_SURFACE_ID` 기본값뿐이다. 보이는 노드는 `runtime::child_graph::visible`이 정한다. 자식 그래프 탭·팝업과 CLI가 같은 필터와 원격 조회를 사용한다.

- `full_tree`가 없거나 `false`면(`null`은 생략과 같다) 기준에서 root까지의 조상과 기준의 모든 깊이 자손을 낸다. 조상의 다른 자식(형제·삼촌)은 내지 않는다. `true`면 기준의 root 아래 전체를 낸다. 다만 root가 원격 출처 노드(`attach:o<n>`)면 형제를 펼치지 않고, 출처 노드와 기준까지의 경로, 기준의 자손만 낸다. 출처 번호는 client 연결마다 하나라 그 아래 형제가 원격 머신의 서로 다른 부모에 속할 수 있기 때문이다.
- 부모 관계는 모든 창과 parked 세션의 열린 surface로 판정한다. 다른 창에 열린 부모도 간선이다. 어느 창에도 열려 있지 않은 부모 surface는 registry에 키가 남아 있어도 닫힌 것으로 보고, 그 자식을 root로 둔다. 열려 있지 않은 자식은 내지 않는다. 관계는 요청을 받은 창의 사본에 병합된 범위이고, 판정 필드는 그 창에 열린 자식만 싣는다. 다른 창이 새로 등록한 관계는 요청을 받은 창이 자기 registry를 저장할 때 병합되므로 그 전에는 나오지 않을 수 있다.
- surface가 아닌 부모(`codex:<thread>` 등)는 `kind: "external"` 노드 하나이고 그 위로 따라가지 않는다. 기준이 External 키면 그 키 아래 자식 전체가 나온다.
- 원격 출처 부모 키(`attach:o<n>`)는 `kind: "remote"` 노드이고 `origin`(출처 번호)을 싣는다. 연결 양쪽이 그래프 조회를 지원하고 해당 자식의 등록과 점유를 확인하면 원격 부모를 따라간다. 조회가 끊긴 위치와 이유는 응답의 `gaps`에 담는다. `attach:`로 시작하지만 출처 번호가 없는 키는 노드로 만들지 않고 그 자식을 root로 둔다.
- 조상을 따라가다 이미 지난 노드로 되돌아가는 부모 간선(순환)은 잘라서 그 자식을 root로 둔다.
- registry의 두 표(자식 → 부모 키 표, 부모 → 자식 목록)가 일치하는 관계만 그리고, 어긋난 링크는 `registry_mismatch`로 진단한다. 부모 키 표에는 부모가 있는데 그 부모 목록에 자식이 없으면 그 자식을 root로 둔다. 다른 부모 목록에만 있는 항목은 자식이 제 부모 아래 그려지므로 진단하지 않는다.
- 그리지 않은 부모 간선은 `diagnostics`에 `{kind, child, parent}`로 싣는다. `kind`는 `cycle`, `parent_closed`, `malformed_parent`, `registry_mismatch`다.

응답은 `base`, `full_tree`, `nodes`, `diagnostics`를 싣고, 원격 조회 결과에는 `gaps`를 추가한다. 로컬 노드는 root부터 깊이 우선 전위 순서(형제는 surface id 순)로 나열한다. 추가로 발견한 원격 surface는 미러가 있으면 그 로컬 ID, 없으면 `인스턴스/원격 surface ID`로 식별한다. 각 노드는 `id`(surface id 또는 키), `kind`(`surface`·`external`·`remote`), `parent`(root면 `null`)를 싣는다. 부모 아래 등록된 자식 노드는 `terminal.children` 항목과 같은 `index`·`role`·`nickname`·`cwd`·`last_report_at`과 원격 자식 필드를 더 싣는다. 판정 필드(`state`·`evidence`·`confidence`)는 요청을 받은 창에 열린 자식만 싣는다. 다른 창의 자식은 그 창이 관측하므로 판정 필드가 비어 있다. 예외로 연결이 끊긴 원격 자식은 창과 관계없이 판정 필드가 `unknown`·`remote_disconnected`·`unobserved`다. 모든 등록 자식에 대해 원격 여부를 조회하고, 원격 연결 필드(`remote`·`liveness`)는 원격 자식에만 있다. 로컬 자식에는 두 필드가 없다.

기본 출력은 "children 출력"과 같은 열의 부모 ID 표이고 `parents`는 행마다 그 노드의 부모다. root 행의 `parents`는 `-`다. External 노드는 `id` 칸과 그 노드를 부모로 가리키는 `parents` 칸에 `external:<키>`로 적어, 숫자 키(`"12"`)와 surface 12를 구별한다. 원격 출처 노드(`attach:o<n>`)와 surface는 접두 없이 적는다. `terminal children` 표의 `parents`는 접두 없이 키 그대로다. `--format json`은 IPC 응답을 그대로 내며, `diagnostics`는 JSON에서만 본다.

```text
| id | parents | nickname | state | cwd | last_report_at | index | confidence | evidence |
|---|---|---|---|---|---|---|---|---|
| external:codex:t1 | - | - | - | - | - | - | - | - |
| 2 | external:codex:t1 | a | idle | /w | 2026-01-05T11:40:00Z | 0 | reported | hook_idle |
| 3 | 2 | me | active | /w | 2026-01-05T11:41:00Z | 0 | heuristic | recent_output |
```

기준 surface가 열려 있지 않거나, 기준이 없거나, `full_tree`가 boolean도 `null`도 아니거나, 기준 키가 출처 번호 없는 `attach:` 키거나, 숫자 기준 없이 명시한 `workspace`를 요청을 받은 창이 갖고 있지 않으면 `-32602`다. 이 검사는 registry 정리(닫힌 자식 기록 정리) 앞에서 하므로, 거절한 요청은 받은 창의 registry를 바꾸지 않는다. Agent 호출자는 `surface.read` 권한이 필요하다. 창이 둘 이상인 GUI에서 `parent_external`만으로 기준을 주면 `workspace`를 함께 준다.

### 판정 응답 필드

`terminal.children` 의 각 항목과 `terminal.state` 단건 응답은 판정에 사용한 세 필드를 모두
포함한다. 두 경로가 같은 직렬화 지점(`liveness_fields`,
`src/adapters/ipc/handler/terminal.rs`)을 거치므로 키 집합과 값이 구조적으로 일치한다.

| 필드 | 값 |
|---|---|
| `state` | `exited` \| `needs_input` \| `idle` \| `active` \| `stale` |
| `evidence` | `surface_gone` \| `hook_needs_input` \| `hook_idle` \| `pty_busy` \| `pty_not_started` \| `foreground_is_shell` \| `observation_unavailable` \| `recent_output` \| `recent_hook_report` \| `output_and_hook_silent` |
| `confidence` | `confirmed` \| `reported` \| `heuristic` \| `unobserved` |

나오는 조합은 위 "판정 우선순위" 표의 행 그대로다 — 임의 조합은 생기지 않는다.

`state`와 `confidence`, `evidence`를 함께 읽어야 한다. 예를 들어 `active`는 busy 캐시가
true인 경우(`pty_busy`/`confirmed`)와 필요한 관측이 없는 경우
(`observation_unavailable`/`unobserved`)에 모두 나온다. busy에는 락 경합도 포함되므로
현재 출력 중이라는 뜻으로만 읽어서는 안 된다.

`confirmed`는 종료 확정 표시가 아니다. 재사용·종료 여부를 정할 때는 해당 자식의
현재 상태와 작업 결과를 따로 확인한다. 특히 `heuristic`인 `stale`은 SIGSTOP·긴 추론·
무출력 명령과 구별되지 않는다.

원시 관측값(`busy`, 무출력 경과시간 등)은 싣지 않는다 — `evidence` 가 "어떤 관측으로
판정했는가" 를 이미 알려주므로 목적이 달성되고, 원시값을 계약으로 굳히면
임계값 조정이 소비자 계약 변경이 된다.

**소비자 정합**: claude plugin 의 `claude.children` remap 은 화이트리스트라 세 필드를
명시적으로 옮긴다(`tasty-official-plugins/crates/tasty-plugin-claude/src/handlers.rs`). codex plugin 의
`codex.children` 은 passthrough 라 자동 반영된다.

### `--child <n>` 은 index 지 surface_id 가 아니다

`--child` 는 부모별로 0 부터 발급되는 **child index**(`ChildTerminalRegistry::next_index_for`)를
받는다. `terminal.children` 이 반환하는 `surface_id` 와는 다른 번호 공간이며, 둘 다 정수라
혼동하기 쉽다. 두 공간은 **실제로 겹칠 수 있다** — 새 인스턴스는 surface id 도 1, 2, 3… 이라
`--child 2` 가 index 2 인지 surface 2 인지 구조적으로 구분되지 않는다. 그래서 넘어온 값을
surface_id 로 자동 해석하지 않고, **인자 의미는 index 로 고정한 채 에러 메시지가 안내**한다:

| 넘긴 값 | 응답 |
|---|---|
| 같은 부모의 `child_surface_id` | `… 4 is a child_surface_id, not a child index — use \`--child 2\`` |
| 다른 부모의 `child_surface_id` | `… under a different parent — use \`--surface 9000 --child 4\`` (External 부모면 `--parent-external <key> --child 4`) |
| 그 외(오타·범위 밖·이미 정리됨) | `… (valid child indices: 0, 2; 2 children)` |
| 그 외 + 등록된 child 가 0 | `… (no children registered under surface 9000)` |

release, set-nickname, `--cwd` 없는 respawn이 이 메시지를 쓴다. kill과 `--cwd`를 준 respawn은 안내 없이
`child <n> not found for parent <id>`, `child <n> not found under surface <id>`로만 답한다. 실패는 `exit=1` + stderr 이므로, 일괄
처리 스크립트는 **호출당 종료코드를 확인해야 한다** — 버리면 전건 실패를 성공으로 오인한다.

### `--surface` 생략과 다중 윈도우

`kill`/`release`/`respawn`/`broadcast`/`set-nickname` 은 `--surface`(parent) 를 생략할 수 있다 — host 가
현재 engine 의 `runtime.child_terminals.single_parent()` 로 폴백한다(parent 가 정확히 1개일 때만
성공, 0 개·2 개 이상이면 에러). 셈에 넣는 parent 는 그 engine 이 소유했거나 그 engine 에 살아 있는
surface 뿐이다. 저장 병합으로 받아 온 다른 윈도우의 항목은 세지 않는다. 이 폴백은 **그 engine(= 하나의 main window) 안에서만**
유일성을 본다 — main window 가 2 개 이상 열린 세션에서는 애초에 어느 window 를 봐야
하는지가 정해지지 않는다. 그래서 이 5 개 메서드가 `--surface` 없이(그리고 라우팅 가능한
다른 리소스 id 도 없이) 호출됐는데 main window 가 2 개 이상이면, focused window 로 조용히
새지 않고 라우팅 단계(`App::find_request_owner`)에서 명시적 에러로 거부한다(단일 윈도우
세션은 기존처럼 생략 가능 — 하위 호환). 구현: `src/app/request_owner.rs`
`ambiguous_parent_fallback_requires_surface`.

## 비-목표 (Out of scope)

- **에이전트 특화 로직** — codex/claude 바이너리 command 빌더, hook/trust, telemetry 는 플러그인에 잔류한다. 호스트는 임의 command 만 붙인다.
- **`terminal launch`(새 workspace 생성)** — 에이전트 편의 명령이라 범위 밖.
- **soft 입력 독립성(잔여 입력 비오염)** — 현재는 단순 `surface.send` 로 붙인다.

## Acceptance Criteria

- Given workspace `<ws>` When `terminal.spawn{parent=P, command}` Then 자식 터미널이 생성·registry 등록되고 `occupancy_of(child)==Soft`·`holder.parent==P`·`attached=false`.
- Given soft 점유된 child C When `terminal.kill` Then `occupancy_of(C)==None` + surface 닫힘.
- Given 원격 attach로 hard 점유된 workspace의 child C When `terminal.kill` Then "hard-occupied" 에러 반환 + child 관계·holder 점유·surface 모두 그대로.
- Given mirror workspace의 surface를 adopt한 child C When `terminal.kill` Then GUI는 `forwarded:true`(`killed_surface_id` 없음), headless는 mirror 사유 오류를 반환하고 child 관계·soft 점유·surface 모두 그대로.
- Given 죽은 자식이 남은 registry When `terminal.children` Then reconcile 로 목록에서 제거.
- Given 윈도우 두 개 When 각 윈도우에서 `terminal.adopt` 로 자식을 등록한다 Then 파일에 두 관계가 모두 남는다(`child_terminal.rs` 의 `children_registered_in_two_windows_both_survive_a_restart`).
- Given 재시작 뒤 윈도우 하나만 열렸다 When 그 윈도우에서 `terminal.children` 이 정리를 돌린다 Then 아직 열지 않은 윈도우의 관계는 지우지 않는다(`reconcile_keeps_children_of_windows_it_does_not_own`).
- Given 두 윈도우에 각각 부모가 하나씩 있다 When 한 윈도우가 저장해 다른 윈도우의 항목을 받은 뒤 `--surface` 없이 `terminal.children` 을 부른다 Then 그 윈도우의 부모 하나로 폴백한다(`single_parent_counts_only_this_windows_parents_after_a_merge`).
- Given 파일에 자식 관계가 있다 When 설정을 받아 시작 시 정리를 부른다 Then `restore_layout = true` 면 관계가 남고 `false` 면 모두 버린다(`boot_clear_follows_the_restore_layout_setting`).
- Given `restore_layout = false` When 재시작을 세 번 하며 매번 자식을 하나 등록한다 Then 파일에는 마지막 실행의 관계만 남고 `--surface` 생략 폴백이 동작한다(`relations_do_not_pile_up_across_restarts_without_layout_restore`, 시작 시 정리는 설정을 받아 부른다).
- Given `restore_layout = true` 이고 슬롯 1·2만 다시 열 수 있다 When 시작 복원이 끝난다 Then 슬롯 3 의 관계를 지우고 슬롯 1·2 와 슬롯 표시 없는 항목은 남긴다(`boot_prune_keeps_relations_of_slots_that_can_reopen`). journal 경로에서는 스트림이 있어도 은퇴한 슬롯의 관계를 지운다(`resumed_bootstrap_forgets_child_relations_of_slots_that_cannot_reopen`).
- Given `restore_layout = false` When 윈도우를 닫는다 Then 그 윈도우의 관계·빈 부모 목록·다음 번호를 지우고 다른 윈도우의 것은 둔다(`a_released_window_removes_its_parent_keys`).
- Given 이미 존재하는 임의의 surface(spawn 으로 만들지 않은 일반 터미널 탭 포함) When `terminal.adopt{surface=P, target}` Then `occupancy_of(target)==Soft`·`holder.parent==P`·`terminal.children` 목록에 나타남.
- Given 이미 등록된 child 또는 hard 점유 중인 대상 When `terminal.adopt` Then 에러 반환 + registry 불변.
- Given A가 B의 부모(또는 A→B→C 사슬) When `terminal.adopt{surface=B, target=A}`(또는 `surface=C`) Then 에러 반환 + registry·soft 점유 불변. 순환이 아닌 adopt는 그대로 성공한다(`terminal.rs`의 `adopt_rejects_direct_cycle`·`adopt_rejects_indirect_cycle`·`adopt_allows_non_cycle_after_chain`, registry 쪽 `adopt_refuses_a_parent_cycle_and_leaves_the_registry_unchanged`).
- Given 점유된 child C When `terminal.release` Then `occupancy_of(C)==None` + `terminal.children` 목록에서 사라짐 + surface(탭)는 여전히 열려있음(닫히지 않음).
- Given 등록되지 않은 child index When `terminal.release` Then 에러 반환.
- Given 실행 중인 child C When `terminal.set_nickname`으로 nickname을 바꾸거나 `clear: true`로 지운다 Then `terminal.children`의 C 항목 `nickname`이 새 값(또는 `null`)이고 다른 필드는 그대로다(`set_nickname_updates_the_registry_and_children_output`). 없는 index·잘못된 nickname 인자는 `-32602`이고 값이 바뀌지 않는다. 저장이 접수되지 않으면 오류로 답하고 조회 값도 그대로다.
- Given root(1) → 2 → 기준(3) → 4 → 5, 1 → 6 → 7 When `terminal.tree{surface=3}` Then 노드는 1~5이고, `full_tree: true`면 1~7이다(`tree_shows_ancestors_and_every_descendant_but_not_uncles`).
- Given 다른 창에 열린 부모 P 아래 자식 C When C를 기준으로 `terminal.tree` Then P가 C의 부모 노드다. 그 창의 열린 surface 없이 판정하면 C가 root이고 `parent_closed` 진단이 남는다(`a_parent_open_in_another_window_is_an_edge_only_with_every_windows_surfaces`).
- Given A → B → A 순환 When `terminal.tree` Then 되돌아가는 간선 하나를 잘라 `cycle` 진단으로 남기고 끝난다(`a_cycle_is_cut_at_the_edge_that_returns_to_the_path`).
- Given 부모 키 표에는 3의 부모 2가 있지만 2의 자식 목록에 3이 없는 registry(2·3 열림) When 3을 기준으로 `terminal.tree` Then 3은 root이고 `diagnostics`에 `registry_mismatch`(child 3, parent 2)가 있다(`a_link_only_in_the_parent_index_is_a_registry_mismatch_diagnostic`).
- Given 다른 윈도우가 등록한 자식 When 이 윈도우에서 `terminal.set_nickname` Then `-32602`로 거절하고 그 관계는 이 윈도우의 정리 뒤에도 남는다(`set_nickname_refuses_a_child_open_in_another_window`).
- Given 포커스 창에 External 부모 K의 자식 0 When 어느 창에도 없는 `workspace`와 K로 `terminal.set_nickname` Then `-32602`로 거절하고 nickname은 그대로다(`set_nickname_refuses_a_workspace_this_window_does_not_hold`).
- Given 창 둘 When 어느 창에도 없는 `workspace`와 External 키로 `terminal.tree` Then 포커스 창의 사본으로 답하지 않고 `-32602`로 거절한다. 같은 키와 맞는 `workspace`는 답한다(`a_tree_request_for_a_missing_workspace_is_refused_with_two_windows`, `a_workspace_this_window_does_not_hold_is_refused`). 거절한 요청은 registry를 정리하지 않아 닫힌 소유 자식 기록이 남는다(`a_refused_tree_request_leaves_the_registry_as_it_was`).
- Given C 와 무관한 다른 surface 가 hard 점유 중 When `terminal.release{child=C}` Then 그 hard 점유는 영향받지 않음.
- Given External 부모 A·B에 자식이 하나씩 있다 When `terminal.children{parent_external=A}`·`terminal.release{parent_external=A, child=0}` Then A의 자식만 나오고 해제되며 A의 다음 번호는 0으로 돌아가고 B는 그대로다(`external_parents_list_report_and_release_only_their_own_children`).
- Given 두 윈도우가 같은 External 부모에 자식을 단다 When 각자 번호를 예약하고 저장한다 Then 번호가 겹치지 않고, 마지막 자식이 빠진 저장이 파일의 다음 번호를 지운다(`two_engines_share_an_external_parent_without_duplicate_indices`).
- Given 다른 윈도우가 같은 External 부모에 번호를 예약만 했다 When 이 윈도우가 마지막 자식을 빼고 저장한다 Then 파일의 다음 번호가 남아 예약 번호를 다시 주지 않는다(`a_pending_reservation_in_another_engine_survives_the_last_release`).
- Given External 부모가 소유한 soft 점유 When 부모 surface가 없는 상태에서 포커스 정리를 한다 Then 점유가 남는다(`focus_cleanup_keeps_an_external_parent_that_has_no_surface`).
- Given 숫자 부모로 기록된 이전 journal 레코드 When 읽는다 Then Surface 부모로 해석한다(`a_child_recipe_with_a_numeric_parent_still_reads`).
- Given mirror workspace 자식과 Surface 부모 하나 When `terminal.kill`에 숫자·배열·빈 문자열·공백 포함 같은 잘못된 `parent_external`을 준다 Then 원격으로 넘기지 않고 일반 해석이 `-32602`로 거절하며 어떤 자식도 닫지 않는다(`an_invalid_external_parent_does_not_fall_back_to_another_parent`).
- Given 실행 중인 child C When `terminal.state{surface=C}` Then 응답이 `state`·`evidence`·`confidence`·`surface_id:C` 를 싣고 `state` 는 `exited` 가 아니다(값은 위 판정 우선순위 표).
- Given `terminal.kill`로 종료된 child C When `terminal.state{surface=C}` Then `state` 가 `"exited"` 다 (`"active"`가 아님).

## spawn 준비와 실제 PTY 종료

spawn은 registry 등록·soft 점유 준비 후 command를 전송한다. 준비나 동기 전송 단계에서 오류가 나면 이번 호출이 만든 surface만 표준 agent close 경로로 정리하고 자신의 registry/점유도 회수한다. adopt의 실패는 기존 surface나 같은 부모가 이미 갖고 있던 soft 점유를 변경하지 않는다.

headless의 실제 PTY 종료도 GUI와 같은 host process-exit 경로를 사용한다. SessionEnd 없이 종료해도 process-exit 훅을 발생시키고 soft 점유를 정리한다. headless도 HookFired의 task waiter를 처리하며 view 전용 ProcessExited broadcast는 GUI에 남는다. 종료 원인만으로 작업 성공을 추론하지 않는다.
