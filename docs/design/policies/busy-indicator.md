# Busy Indicator (실행 중 표시)

탭·워크스페이스에서 작업이 실행 중인지 표시한다. [사용자 포커스](focus.md)와 무관하게 판단한다.

## 판정 — 해제 두 조건 · 진입 조건 하나

busy는 이전에 확인한 상태를 기억한다. 입력 직후 에코만 있으면 idle을 유지하지만, 이미 작업 중인 프로그램은 입력만으로 idle이 되지 않는다([터미널 (Terminal)](../../surfaces/terminal/index.md)).

터미널 surface를 다음 순서로 판단한다.

1. PTY 전경 프로세스가 셸 자체이거나 알려진 셸 이름(`is_known_shell_name`)이면 idle.
2. 마지막 활동 출력이 `BUSY_OUTPUT_WINDOW`(2초)보다 오래됐으면 idle.
3. 첫 활동 출력 전에는 idle이다. 출력이 없는 후속 입력이나 제목 변경은 이미 받은 출력의 에코 판정을 바꾸지 않는다. 같은 전경 프로세스의 직전 판정이 busy가 아니고, 마지막 활동 출력이 도착 당시 직전 입력의 에코 구간(입력부터 200ms까지)에 있거나 OS 크기 통지 뒤 재그리기 구간(700ms, [그릴 때 적용](render-on-draw.md#적용이-일으킨-출력))에 있으면 idle.
4. 나머지는 busy.

**활동 출력**은 터미널 제목만 바꾸는 시퀀스 말고 다른 시퀀스나 글자가 하나라도 든 PTY 출력이다. 제목 시퀀스는 OSC 0·1·2, Sun 형식 OSC `l`·`L`, XTWINOPS 제목 스택 push·pop(`CSI 22;Ps t`·`CSI 23;Ps t`)이다. 문자열 종결자(ST, `ESC \`)는 어떤 문자열을 끝내든 항상 뺀다. ST 로 끝나는 제목이 아닌 문자열(OSC 8·52·133, DCS 등)은 그 문자열의 action 이 따로 활동으로 세어진다. termwiz 가 action 으로 내지 않는 APC·PM·SOS 문자열(kitty 그래픽 APC 는 제외)은 ST 만 남으므로 활동이 아니다. 판정은 바이트 수나 읽기 단위가 아니라 파싱된 action 종류로 하므로, 제목 OSC 가 두 번에 나뉘어 와도 결과가 같다. 제목 시퀀스와 다른 시퀀스(동기화 출력 `CSI ?2026 h/l`, 커서 이동, 질의 등)가 함께 오면 활동이다. 제목 변경 자체(탭 제목 갱신)는 그대로 처리한다.

활동 출력 시각(`last_activity_at`)은 busy 판정만 쓴다. idle-timeout 훅과 자식 Claude·Codex 출력 침묵 판정은 제목만 있는 출력을 포함한 모든 출력의 시각을 쓰되, OS 크기 통지 뒤 재그리기 출력은 빼고 그 전 출력부터 센다(`Terminal::silence_since`). 그래서 hook 보고 없이 입력을 기다리며 제목만 바꾸는 자식의 상태는 `active` 그대로지만, 근거가 `pty_busy`(확신도 `confirmed`)에서 `recent_output`(확신도 `heuristic`)으로 바뀐다.

(3)의 재그리기 구간은 Tasty가 OS PTY 크기를 바꾼 뒤의 출력이다. 창 크기 변경, 숨은 터미널이 보이게 될 때의 적용, 절전 복귀가 해당한다. 입력 에코처럼 idle을 busy로 바꾸지 않고 이미 busy인 상태는 유지한다. 구간 길이 700ms는 사용자 결정(2026-11-24)이며 Codex의 약 500ms resize debounce 측정이 근거다. 규칙과 구현 위치는 [그릴 때 적용](render-on-draw.md#적용이-일으킨-출력)에 있다.

(3)의 입력 에코 구간은 화면 다시 그리기 상한도 쓴다. 이 구간의 출력이 일으킨 다시 그리기는 출력 상한이 아니라 입력 상한을 따른다. 두 곳은 출력이 도착할 때 `TerminalState::record_activity`(`crates/tasty-terminal/src/lib.rs`)가 기록한 같은 값을 읽는다. 화면 다시 그리기는 `Terminal::last_output_is_input_echo`(`crates/tasty-terminal/src/accessors.rs`)로 조회한다. 규칙은 [GPU 렌더링 — 유발원과 상한 적용](../../dev-guide/gpu-rendering.md#유발원과-상한-적용)에 있다.

busy를 해제하는 조건은 (1)과 (2)다. 입력은 해제 조건이 아니다. 입력 이전의 프로그램 출력은 뒤따른 입력 때문에 에코로 바뀌지 않는다.

`Terminal`은 마지막으로 busy로 판단한 전경 PID를 기억한다.

- (1)·(2)로 idle이 되면 기록을 지운다. 같은 프로그램을 `fg`로 다시 실행해도 이전 busy 상태를 물려받지 않는다.
- 전경 PID가 바뀌면 새 프로그램에 이전 기록을 적용하지 않는다.
- 파서의 입력 처리로 상태 락이 경합하면 해당 조회에서는 busy로 추정한다([터미널 (Terminal)](../../surfaces/terminal/index.md)). 이 추정으로 기록을 만들거나 지우지는 않는다.
- 기록은 busy 판정 때만 갱신하므로 같은 상태를 연달아 조회해도 답이 같다.

| 상황 | 판정 |
|---|---|
| 셸이 프롬프트에서 대기 | (1)에 따라 idle |
| `vim` 화면이 멈춰 있거나 `claude`가 입력 대기 | (2)에 따라 idle |
| 입력을 기다리며 제목만 약 1초마다 바꾸는 프로그램(Codex의 `Action Required`) | 제목만 있는 출력은 활동이 아니므로 (2)에 따라 idle |
| idle인 `vim`·`claude`에 타이핑 시작 | 에코만 발생하면 (3)에 따라 idle |
| idle인 `claude`·`codex`가 보이는 창의 크기 변경 | 다시 그리는 출력은 재그리기 구간이라 (3)에 따라 idle |
| idle인 `claude`가 있는 숨은 탭으로 전환(숨은 동안 창 크기가 바뀜) | 보일 때 한 번 적용한 크기의 재그리기라 (3)에 따라 idle |
| `claude` 응답 중 다음 질문 입력 | 직전이 busy여서 (3)을 적용하지 않음. 출력이 멈춘 뒤 2초가 지나면 idle |
| `cargo build` 또는 `claude`가 계속 출력 | busy |
| idle인 마우스 트래킹 TUI에서 마우스 이동 | 마우스 보고도 입력이므로 (3)에 따라 idle. 직전이 busy라면 출력이 이어지는 동안 busy 유지 |
| DSR(`ESC[6n`)·DA·OSC 색상 질의를 반복하면서 출력하는 TUI | 터미널의 질의 응답은 입력이 아니므로 busy |

200ms보다 짧은 간격으로 계속 타이핑하면 그동안의 출력도 에코 구간에 들어가 busy 전환이 늦어질 수 있다. 타이핑이 멈춘 뒤 다음 폴링에서 다시 판단한다. 비터미널 surface(Markdown/Explorer/Image)는 항상 idle이다.

### (3) 의 억제 창을 갱신하는 write / 갱신하지 않는 write

PTY로 보내는 데이터는 같은 채널을 사용하지만, `last_input_at`은 터미널 바깥에서 들어온 입력만 갱신한다.

| 전송 종류 | 입력 시각 갱신 | 경로 |
|-------|-------------|------|
| 키 입력 / `send_key` / `send_bytes` (에이전트 IPC 포함) | 갱신 | `TerminalState::write_input` |
| 마우스 보고(`encode_mouse_report`) | 갱신 | 위와 동일 |
| 터미널 자체 응답 — DSR(커서 위치/상태) · DA/DA2 · DECRPTUI · XTVERSION · OSC 4/10/11 색상 · XTWINOPS 18/19 | 갱신하지 않음 | `TerminalState::send_terminal_response` |
| OS PTY 크기 통지(write가 아님) | 갱신하지 않음. 대신 재그리기 구간을 연다 | `tasty_terminal::flush_os_resize` |

터미널 자체 응답까지 입력으로 기록하면 200ms보다 짧게 질의를 반복하는 TUI가 계속 에코 구간에 머무른다. 출력이 있어도 `busy == false`가 되는 오류를 피하려고 두 경우를 구분한다. 실제 전송 경로와 `enqueued_count`·`WriteAck` 규칙은 같다.

## 집계 — OR

| 단위 | busy 판정 |
|------|-----------|
| Surface(terminal) | 위 판정 |
| Tab | 포함 surface 중 하나라도 busy |
| Workspace | 포함 surface 중 하나라도 busy. 개수도 제공 |

## 시각 표시

- **Tab**: 라벨 옆에 작은 점 1개. 포커스된 탭의 텍스트는 흐리게 표시하고 개수는 표시하지 않는다.
- **Workspace(사이드바)**: 펼친 행에 점과 개수(예: `● 3`). 다른 워크스페이스의 실행 상태를 알린다. 점과 숫자는 같은 `busy_count`를 읽어 어긋나지 않는다. 값이 0이면 숫자와 툴팁이 없고 칸만 남아 이름이 움직이지 않는다. 100 이상은 `99+`이고 툴팁은 정확한 값이다.
- **Surface 자체**: 포커스 테두리와 분할 영역이 있으므로 별도 표시는 두지 않는다.

## 폴링 / 플랫폼

PTY 전경 프로세스는 매 프레임이 아닌 약 1초마다 조회한다(`crates/tasty-terminal/src/foreground_process.rs`).

| 플랫폼 | 조회 방법 | 정확도 |
|--------|---------|--------|
| Linux | `/proc/<pid>/stat`의 tpgid → `/proc/<tpgid>/comm` | 정확 |
| macOS | `proc_pidinfo(PROC_PIDTBSDINFO)`의 `e_tpgid` → 같은 시스템 호출로 leader의 `pbi_name` | 정확 |
| Windows | `CreateToolhelp32Snapshot`으로 셸의 가장 얕은 비셸 자손 선택. 같은 깊이는 PID 오름차순. 없으면 가장 깊은 리프/셸로 대체 | 근사. ConPTY는 전경 PGID를 제공하지 않음 |

프로세스 조회는 fork 없이 시스템 호출이나 파일 읽기로 처리한다. Windows는 한 번의 폴링에서 시스템 프로세스 스냅샷을 만들고 모든 surface가 공유한다. 중첩 셸은 건너뛰고 가장 얕은 비셸 자손을 골라 짧게 실행되는 보조 프로세스 때문에 이름이 자주 바뀌는 것을 줄인다. Windows는 PID를 재사용하므로 부모 PID 연결이 순환할 수 있다(셸 자신이 순환에 들어가는 경우 포함). 탐색은 PID마다 한 번만 펼쳐 스냅샷 크기 안에서 끝나고, 이미 지난 PID로 돌아오는 연결은 무시한 채 나머지 자손에서 같은 규칙으로 고른다. Tasty 자신의 PID는 탐색에서 뺀다. Tasty가 모든 셸의 부모이므로 셸 아래에 Tasty가 보이는 것은 종료된 Tasty 부모의 PID를 셸 자손이 물려받은 경우뿐이다.

StatusBar의 프로세스명도 이 1Hz 캐시(`EngineRead::foreground_name`)를 읽으므로 표시가 최대 1초 늦을 수 있다.

## CLI/IPC

`surface.list`는 `busy: bool`, `workspace.list`·`tab.list`는 `busy_count: number`를 제공한다. `tree`는 workspace·pane·tab에 `busy_count`, tab과 surface(나뉘지 않은 tab의 `surface` 객체, `layout`의 `Leaf` 노드)에 `busy`를 준다(`annotate_tree_busy`). pane의 `busy_count`는 선택되지 않은 tab의 surface도 센다. 포커스와 관계없이 해당 surface의 상태를 반환한다.

## 비-목표

- 실행 중인 명령줄 조회. [OSC 133 셸 통합](../../features/terminal-output/index.md)에서 다룬다.
- busy 지속시간과 CPU·메모리 사용량 추적.

## 관련

- [focus](focus.md) · [notifications](../../features/notifications/index.md) · [terminal](../../surfaces/terminal/index.md)

## 명시적인 작업 보고

`tasty surface set-busy --surface 123 --busy true`로 시작을 보고하고 같은 대상에 `--busy false`를 보낸다. 대상 ID는 필수다. 읽기는 탭·사이드바·트리·`surface.list`가 공유한다. 응답의 `busy`는 적용 직후의 합산 결과다.

|대상|허용하는 호출|거절 문구|
|---|---|---|
|로컬 터미널|CLI·허가된 에이전트 및 플러그인|해당 없음|
|플러그인 WebView·RemoteSurface·egui mesh|해당 surface 소유 플러그인만|`only the owning plugin may report busy`|
|내장 탐색기·그래프·빈 자리|없음|`unsupported surface`|
|실체가 없는 복원 대기 또는 닫힌 대상|없음|`no live surface`|
|attach 미러|없음|`remote mirror is read-only`|

거절 문구 앞에 `surface.set_busy: `가 붙는다. `busy`는 JSON 불리언이다. 각 플러그인은 자기 ID의 보고만 바꾼다. CLI와 에이전트는 터미널마다 한 값을 공유한다. 작업 보고가 하나라도 남거나 전경 판정이 참이면 켜진다. 따라서 false로 보고한 뒤에도 다른 원인이 남아 있으면 응답은 true다. 작업 원인이 여러 개여도 사이드바에서 한 번만 센다.

보고는 저장하지 않는다. 닫으면 그 surface의 보고를 지우고, GUI 플러그인 내림 시 해당 플러그인의 보고를 지운다. GUI와 헤드리스 모두 폴링 때 실행 중인 플러그인만 남긴다. 종료와 재시작이 폴링 사이에 일어나고 내림 사건이 없으면 같은 ID의 값이 남을 수 있다. 셸의 보고에는 만료 시간이 없으므로 종료 처리에서도 false를 보낸다.
