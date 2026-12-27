# IPC 로 tasty 조작·검증

Tasty가 실행되면 로컬 IPC 서버의 포트 파일로 접속할 수 있다. 기본 release 포트 파일은 `~/.tasty/tasty.port`이며, 전체 메서드는 [API 문서](../reference/api.md)에 있다.

```python
import socket, json, subprocess
def call(method, params=None):
    record = json.loads(subprocess.check_output(["tasty", "port", "--record"]))
    req = {"connection_token": record["token"], "jsonrpc": "2.0", "id": 1,
           "method": method, "params": params or {}}
    with socket.create_connection(("127.0.0.1", record["port"]), timeout=5) as s:
        s.sendall((json.dumps(req) + '\n').encode())
        return json.loads(s.makefile('rb').readline())
```

```bash
tasty list workspaces
tasty send text "hello" && tasty send key enter
```

## 함정 1 — `\r`(Enter) 전송

| 전송 경로 | `"text\r"` 의미 | Enter 전송법 |
|-----------|----------------|-------------|
| CLI `tasty send text "..."` | CR (0x0D) ✅ — CLI 가 `\r` `\n` `\t` `\\` `\0` 을 해석한다 | `"text\r"` |
| Python/JSON-RPC | CR (0x0D) ✅ | `{"text": "...\r"}` |
| CLI `tasty send text $'...'` | CR (0x0D) ✅ | `$'text\r'` |

**Bash 도구에서 `tasty send text "cat\r"` 는 CR 을 보낸다** — CLI 가 전송 전에 C 식 이스케이프를 풀기 때문이다(`crates/tasty-cli/src/request.rs` 의 `unescape`).

## 함정 2 — 응답은 `read_line` 으로 (`read_to_end` 금지)

IPC 응답은 개행으로 끝나는 JSON 한 줄이다. 서버가 바로 연결을 닫지는 않으므로 `read_line`으로 읽는다. `read_to_end`로 EOF를 기다리면 응답을 받은 뒤에도 설정한 read timeout까지 멈출 수 있다. 예를 들어 timeout이 10초면 그만큼 기다리게 되며, 이를 서버 처리 지연이나 throttling으로 오해하지 않는다.

```rust
// ❌ server close 까지 read timeout 만큼 대기
stream.read_to_end(&mut buf).ok();
// ✅ 한 줄만
BufReader::new(&stream).read_line(&mut line).ok();
```

```python
line = s.makefile('rb').readline()   # ✅ 줄 단위
```

`tests/common/mod.rs::call()` 가 표준 구현 — 새 테스트/디버그 repro 도구는 이것을 따른다.

## 함정 3 — 언어 전환은 재시작 뒤 화면에 반영된다

`tasty debug settings apply --json '{"general":{"language":"ko"}}'`는 설정 창에서 언어를 고른 뒤 저장하는 것과 같은 설정 변경 경로를 쓴다. 응답의 `applied: true`는 메모리 적용과 `config.toml` 저장이 끝났다는 뜻이다. 실패는 오류 응답으로 온다([설정 변경 요청의 완료 의미](../architecture/data-flows.md#에이전트plugin-설정-변경-요청의-완료-의미)). 적용되면 `config.toml`에 저장되지만 실행 중인 GUI의 라벨은 바뀌지 않는다. 언어 표는 부팅 때 한 번 정하며, 설정 창도 같은 이유로 "재시작 후 적용" 안내를 보인다. 반면 그 뒤에 새로 실행한 CLI는 저장된 언어로 출력한다.

다른 언어의 화면을 검증하려면 다음 순서를 따른다.

1. 격리 인스턴스에서 `settings apply`로 언어를 바꾼다. 인스턴스를 띄우기 전에 그 홈의 `config.toml`에 `general.language`를 직접 적어도 된다.
2. 기록한 PID로 인스턴스를 종료하고 같은 `TASTY_HOME`으로 다시 실행한다.
3. 다시 실행한 인스턴스에서 화면을 캡처한다. 재시작 전의 캡처는 이전 언어 그대로이므로 판정에 쓰지 않는다.

## Windows Escape 전달 진단

Windows에서 Esc로 콘솔 앱의 작업이 멈추지 않으면 GUI 키 라우팅, ConPTY의 바이트 해석, 앱의 작업 중단을 나누어 확인한다. `pty.write`와 `pty.send_key`는 GUI 키 라우팅을 거치지 않는다. 이 경로가 성공했다고 실제 키보드 입력을 검증했다고 보고하지 않는다.

Tasty는 Windows PTY에서도 Escape를 bare `0x1B`로 보내고, Ctrl+J와 기본 인코딩의 Shift+Enter는 win32-input 시퀀스로 보낸다. 전경 앱에 앱별 LF 규칙이 적용되면 Shift+Enter는 win32-input 대신 bare LF를 보낸다(Claude Code 플러그인은 첫 활성화 때 `claude` 규칙을 등록한다)(`crates/tasty-view/src/terminal_key.rs`의 `decide_key_to_terminal`, `win32_key_press`. 형식은 [터미널 키보드 입력](../surfaces/terminal/index.md#키보드-입력)의 Windows 줄바꿈 키). ConPTY 입력 파서는 win32-input 시퀀스를 한 번 받으면 그 사실을 기록하고, 그 뒤로는 조각 끝의 단독 Esc를 바로 키로 확정하지 않고 미완성 시퀀스로 남길 수 있다(Microsoft Terminal의 `InputStateMachineEngine.cpp`, `stateMachine.cpp`의 `ProcessString`). 이 상태는 앱이 아니라 PTY에 남으므로 같은 PTY의 다음 작업에도 이어진다. 그래서 재현 조건에는 버퍼에 Esc가 몇 개 함께 들어갔는지보다 앞서 win32-input을 보냈는지가 들어가야 한다.

- 새 PTY와 앞서 win32-input을 받은 PTY를 나눈다. 실제 키로 재현할 때는 Ctrl+J를 쓰거나, Shift+Enter를 쓰려면 그 앱의 LF 규칙을 끄고, PTY에 win32-input 시퀀스가 실제로 들어갔는지 수신 기록으로 확인한다. LF 규칙이 적용된 Shift+Enter는 이 선행 조건을 만들지 않는다. 같은 PTY에서 먼저 bare Esc 하나로 중단되는지 보고, Shift+Enter나 Ctrl+J의 win32-input을 보낸 뒤 새 작업에서 bare Esc를 여러 번 보낸다. 같은 상태에서 win32-input Esc(VK_ESCAPE 누름·뗌)와도 비교하고, 그다음 작업에서도 bare Esc 실패가 이어지는지 본다.
- 수신은 자신이 만든 PTY에서 콘솔 입력 모드와 `ReadConsoleInputW`(또는 `PeekConsoleInputW`)의 key-down/up, virtual key, 문자, modifier로 기록한다. bare Esc가 VK_ESCAPE(27) 키 이벤트로 도착하는지 확인한다.
- Codex 같은 앱에서는 메뉴 닫기, 키 수신, 실제 작업 중단을 따로 판정한다. 작업 중단은 앱의 상태 기록(Codex는 롤아웃의 `turn_aborted`)과 화면의 중단 표시를 함께 본다.
- OS 빌드, Tasty 실행 파일, 앱 버전, 앞선 입력, 보낸 형식과 수신 결과를 함께 기록한다. PTY에서 재현되지 않는 문제는 격리 debug 인스턴스에서 실제 창의 키 경로로 조사한다. 사용자 세션에는 진단 키를 보내지 않는다.

Windows 11 Pro 10.0.26300, Tasty 0.14.0, Codex CLI 0.171.0에서 화면 없는 Tasty PTY, 격리 `CODEX_HOME`, 로컬 모의 응답 스트림으로 잰 결과다. Shift+Enter와 Ctrl+J의 win32-input을 새 PTY 두 개에서 따로 쟀다.

| 조건 | Shift+Enter 검사 | Ctrl+J 검사 |
|---|---|---|
| 트리거 입력 전 bare Esc | 중단 1/1 | 중단 1/1 |
| 트리거 입력 뒤 bare Esc 반복 | 중단 0/3 | 중단 0/3 |
| 같은 PTY의 다음 작업에서 bare Esc | 중단 0/1 | 중단 0/1 |
| 같은 조건에서 win32-input Esc | 중단 2/2 | 중단 2/2 |

같은 상태에서 콘솔 입력 모드는 224(0xE0)였고, `PeekConsoleInputW`로 보면 bare Esc는 키 이벤트가 없고 win32-input Esc는 VK_ESCAPE 누름·뗌 두 이벤트가 있었다. 이 재현은 Tasty GUI 키 라우팅을 거치지 않으므로 팝업이나 IME가 Esc를 소비하는 문제와는 구분되지만, 실제 물리 키의 GUI 경로는 재지 않았다. Tasty는 이 상태에서도 Escape를 bare `0x1B`로 보내므로, Windows PTY에 Shift+Enter나 Ctrl+J의 win32-input이 들어간 뒤 Esc로 작업이 멈추지 않는 것은 남아 있는 한계다.

## 대화형 작업 수행 — 도구 한계 우회

에이전트는 전용 Tasty surface에서 대화형 프로그램을 실행하고 화면을 읽으며 입력을 보낼 수 있다.

### 핵심 명제

Tasty surface에는 실제 PTY(Windows에서는 ConPTY)가 연결된다. `send`, `read screen`, 상태 확인을 반복하면 실행 중인 프로그램과 대화할 수 있다.

### 왜 되는가 — 두 장벽을 실 PTY 가 둘 다 뚫는다

파이프로 출력만 받는 실행 도구는 프로그램 실행 중에 추가 입력을 보내기 어렵고, OpenSSH처럼 `/dev/tty`에서 비밀번호를 읽는 프로그램에는 제어 터미널이 필요하다.

Tasty에서는 `send`와 `read screen`을 별도 요청으로 반복하고, 프로그램은 PTY로 전달된 입력을 읽는다. 한 번의 도구 호출에서 모든 대화를 끝낼 필요는 없다.

### 적용 예

ssh 비밀번호/`sudo` 암호/OTP 프롬프트, 대화형 REPL, 설치 마법사, `git rebase -i` 같은 풀스크린 에디터 등 — 파이프 도구로는 손댈 수 없던 대화형 절차를 surface 안에서 진행할 수 있다.

> SSH 연결은 [원격 attach](../features/remote-attach/index.md)와 [로컬 신뢰 정책](../design/systems/memory.md)에 따라 키 인증을 사용한다. PTY가 비밀번호 프롬프트를 처리할 수 있다는 설명이 비밀번호 자동화를 권장하는 것은 아니다.

### 한계

- **실시간이 아니다(폴링)** — `send` 와 `read` 사이에 프로그램이 아직 프롬프트를 안 띄웠을 수 있다. `send` 전후로 `read screen` 해 상태를 확인하고, 화면 상태와 보낸 키가 어긋나는 desync 를 경계한다.
- **ghost-suggestion 혼동 주의** — Claude Code CLI 등은 빈 입력창에 아직 아무도 타이핑하지 않은 자동완성 제안(dim 텍스트)을 그려둔다. `read screen`(`surface.screen_text`/`pty.read`)은 이런 dim 셀을 **기본 제외**해 실제 입력된 텍스트만 반환하므로, child 의 입력 버퍼 상태를 오독할 위험이 낮다. 제안 텍스트 자체를 보고 싶을 때만 `--show-dim`. 이 제외는 커서 행에 한정되지 않고 흐리게 그린 모든 셀에 적용된다. 응답의 `dim_omitted_rows` 가 0 보다 크면 dim 때문에 바뀐 행이 있다는 뜻이므로 `--show-dim` 결과와 비교한다.
- **전체 화면 Claude Code 는 지난 대화를 화면 읽기로 돌려주지 않는다** — Claude Code 2.1.314 는 alternate screen 에 그리므로 `alt_screen: true`, `scrollback_len: 0` 이다. 화면 밖으로 밀린 답변은 원본에도 남지 않는다. 지난 턴 본문은 화면이 아니라 결과 전달 경로나 출력 조회(`read since-mark`)로 받는다.
- **비밀번호는 에코되지 않는다** — 비번 입력은 surface 에 표시되지 않으므로 입력이 들어갔는지 화면으로 확인할 수 없다. 다음 화면 상태(프롬프트 통과/재요청)로만 역추론한다.
- **자격증명을 만들어내지는 못한다** — 능력 ≠ 비밀 우회. 모르는 비밀번호/OTP 를 surface 가 대신 알아내 주지 않는다.

### 제약 (불가침 — 반드시 지킨다)

대화형 작업도 "에이전트 행동"이므로 [사용자 통제와 데이터 원칙](../principles/control-and-data.md#사용자에이전트원격-사용자)과 [포커스 정책](../design/policies/focus.md)의 적용을 받는다.

- **사용자 활성 쉘 금지** — `foreground_process` 가 사용자 작업이거나 `busy:true` 인 surface 는 건드리지 않는다.
- **전용 테스트 surface 에만** — `tasty new tab --pane <pane_id>` 로 만든 surface 에서만 입력 주입을 한다.
- **끝나면 정리** — 작업이 끝난 테스트 surface 는 닫는다.

> `send`/`read` 는 release 정식 명령이다(debug 전용이 아니다). 입력 *시뮬레이션* 류의 `debug.*` 명령만 `#[cfg(debug_assertions)]` 게이트로 debug 빌드에 한정된다 — 혼동하지 않는다.
