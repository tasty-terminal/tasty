# IPC / CLI API 레퍼런스

주요 IPC·CLI를 네임스페이스별로 정리한 목록이다. 모든 메서드를 나열하지는 않는다.
정확한 메서드·권한은 `crates/tasty-ipc/src/method_meta.rs`의 `METHOD_TABLE`/`DEBUG_METHODS`와
`src/adapters/ipc/handler.rs`를 기준으로 한다. 상세 동작은 연결된 기능 문서를 참고한다.

## 접속

대상 인스턴스와 같은 CLI와 데이터 루트를 사용한다. 격리 인스턴스는 TASTY_HOME을 맞춘다. 연결 레코드와 첫 요청 원문은 출력하거나 로그에 남기지 않는다.

```python
import json
import socket
import subprocess
record = json.loads(subprocess.check_output(["tasty", "port", "--record"]))
port = record["port"]

def call(method, params=None):
    request = {"connection_token": record["token"], "jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=5) as connection:
            connection.sendall((json.dumps(request) + "\n").encode())
            with connection.makefile("rb") as responses:
                line = responses.readline()
                if not line.endswith(b"\n"):
                    raise EOFError("JSON-RPC 응답이 끝나기 전에 연결이 닫혔습니다.")
                return json.loads(line.decode("utf-8"))
    except TimeoutError as error:
        raise TimeoutError("IPC 연결 또는 응답 대기 시간이 지났습니다.") from error
```

- 전송: loopback TCP, 동적 포트(`~/.tasty/tasty.port`), 줄단위 JSON-RPC 2.0. 근거 [IPC 서버](../architecture/ipc-server.md).
- 대부분의 CLI 서브커맨드가 동명 IPC 를 감싼다. 대상은 가능한 한 ID로 직접 지정한다. 생략 시의 기본 대상은 메서드별 규칙을 따른다([focus 정책](../design/policies/focus.md)).
- **포커스 독립**: release 표면엔 포커스 변경 API 가 없다. 사용자 입력 재현(키/마우스 주입, popup 강제 open, `window.focus`)은 debug 전용 → [debug-ipc](../dev-guide/debug-ipc.md).

응답은 TCP 수신 횟수가 아니라 개행으로 구분한다. 위 예제의 5초는 각 소켓 대기의 상한이며,
조금씩 계속 도착하는 응답까지 포함한 전체 호출 기한은 아니다. EOF·연결 오류·잘못된 JSON은
호출자에게 예외로 전달된다.

- 응답을 받을 때까지 연결을 연 채 둔다. 요청을 보낸 뒤 쓰기 쪽만 닫으면(half-close, 예: `nc -N`) 서버는 클라이언트가 떠난 것으로 보고, 1초보다 오래 걸리는 요청의 응답을 보내지 않는다([IPC 서버](../architecture/ipc-server.md#입장-상한)).
- 연결을 닫아도 보낸 요청은 취소되지 않는다. 호스트가 바쁘면 나중에 실행된다.
- 응답이 없다고 짧은 제한 시간으로 같은 요청을 반복하지 않는다. 호스트가 멈춘 동안 반복한 요청은 큐에 쌓였다가 회복 뒤 몰아 실행되고, 쓰기 명령이면 같은 입력이 반복 횟수만큼 재생된다. 호스트 회복은 `system.info` 같은 읽기 요청 하나를 응답이 올 때까지 기다려 확인하고, 쓰기 명령은 재시도하지 않는다([IPC 서버](../architecture/ipc-server.md#기한)).

## 권한

Agent caller 는 메서드별 권한 토큰이 필요하다(`method_meta`). Local(CLI/사용자)은 이 메서드 권한 검사에서 면제되고, plugin caller 는 토큰 없이 plugin 에 연 메서드(`plugin_callable`)를 부른다. 호출자별 판정·토큰 목록은 [dev-guide/plugin-permissions](../dev-guide/plugin-permissions.md). 런타임 권한 상승(capability elevation)·audit 은 [features/capability-elevation](../features/capability-elevation/index.md).

## 네임스페이스

### 구조 — workspace / pane / tab / surface / split / tree
`workspace.{list,create,update,move}` · `pane.{list,close}` · `split` · `tab.{list,create,close,move}` · `tree`. 도메인은 [work-area](../features/work-area/index.md).

`tree`와 `surface.list`는 plugin 때문에 빈 자리가 된 surface(`type` `Empty`·`Pending`)에 사유가 있을 때만 `empty_reason`(`plugin_disabled`·`plugin_removed`·`plugin_disconnected`)과 `empty_reason_plugin_id`를 같은 키로 싣는다. 형태와 유지 규칙은 [Empty](../surfaces/empty/index.md#ipccli)에 있다.

`workspace.overview`(read, 인자 없음)는 원격 client 가 워크스페이스 목록과 상태를 한 번에 받는 조회다. `workspace.list`·`surface.list`·`attach.list` 를 따로 부르면 호출마다 시점이 다르지만, 이 메서드는 한 번의 상태 읽기로 답한다. GUI 는 모든 창과 parked engine 을 그 호출 안에서 읽는다. 응답은 `{workspaces, capabilities}` 다. `workspaces` 의 각 항목은 `id`·`name`·`subtitle`·`busy_count`·`mirror`·`ws_holder`(워크스페이스째 점유한 attach client)·`ws_yields`(그 점유자가 다른 client 의 attach 에 자리를 내주면 `true`, 아니면 키를 싣지 않는다)·`surfaces` 이고, `surfaces` 의 각 항목은 `id`·`kind`·`title`(attach 트리와 같은 표시 이름)·`busy`·`holder`·`granted_seq` 다. 점유가 없으면 `ws_holder`·`holder`·`granted_seq` 키를 싣지 않는다. `capabilities` 는 `system.info` 가 선언하는 기능 이름 목록이다. 응답 형식은 `tasty-attach-protocol` 의 `WorkspaceOverview` 다. 지원 여부는 `system.info` 의 `ipc.workspace-overview` 로 미리 알 수 있고, 이 메서드를 모르는 구 서버는 `-32601`(`METHOD_NOT_FOUND`)로 답한다. client 는 오류 메시지가 아니라 이 코드로 미지원을 판정한다. 권한은 `workspace.list` 와 같은 `surface.read` 다. CLI 명령은 없다. 원격 기기는 handshake v2 요청 채널로도 같은 응답 형식을 받는다. 그 채널은 이 메서드만 받고, 응답이 한 프레임(1 MiB)을 넘으면 `net.response_too_large` 로 답한다([원격 attach — 원격 요청 채널](../features/remote-attach/index.md#원격-요청-채널)).

### Surface 상호작용
- 입력: `surface.{send,send_key,send_combo,send_to,send_wait_idle,wake,respawn_terminal}`. 화면 없는 PTY에는 `pty.write`와 `pty.send_key`를 쓴다([헤드리스 PTY](../features/headless-pty/index.md#인터페이스))
- 읽기/마크: `surface.{set_mark,read_since_mark,parse_since_mark,read_since_scan_mark,screen_text,cursor_position,foreground_process,is_typing,locate}`. `foreground_process`와 `surface.list`는 운영체제가 제공한 이름을 보존한다. Windows의 `node.exe`도 접미사를 포함한다. `foreground_process`는 전경의 `name`·`pid`와 함께 그것이 터미널의 셸인지(`is_shell`)를 같은 조회 결과로 돌려준다. 전경 PID가 터미널의 루트 셸 PID이거나 이름이 알려진 셸이면 `true`이고(busy 판정이 유휴로 보는 조건과 같다), 터미널이 없거나 조회할 수 없으면 세 값이 모두 `null`이다. 원격 attach mirror는 로컬 PTY가 없어 서버가 보낸 원격 전경 이름을 `name`으로 답하고, `pid`는 이 머신의 프로세스가 아니므로 `null`, `is_shell`은 이름으로만 판정한다. 첫 값을 받기 전이나 구버전 서버에서는 지금처럼 세 값이 `null`이다. `screen_text`(및 `pty.read`)는 dim(ghost-suggestion, 예: Claude Code 자동완성 제안) 셀을 기본 제외 — `show_dim:true`(CLI `--show-dim`)로 포함.
  - `read_since_mark` 은 **위치를 받을 수 있다.** `cursor`(절대 바이트 위치) + `stream`(스트림 표지)을 주면 마크 대신 그 위치부터 읽고, **소비자가 읽기 위치를 보관한다** — 여러 소비자가 서로의 조회 범위를 바꾸지 않는다. 안 주면 예전 그대로 `set_mark` 이 세운 마크에서 읽는다. `max_bytes` 로 한 번에 읽을 **원문** 바이트를 줄일 수 있고(상한은 보존 크기 1 MiB), 생략하면 보존 전체다. **하한은 1 이다 — `0` 은 한도 없음이 아니라 1 바이트로 올린다**(0 이면 기다리는 바이트가 있어도 매번 빈 답이라 소비자가 못 나아간다). 음수·정수 아닌 값은 인자 오류로 거절한다.
    - 응답은 두 형태 모두 `stream` · `cursor`(실제로 읽기 시작한 위치) · `next_cursor` · `raw_bytes` · `retention_start` · `retention_end` · `skipped` 를 함께 싣는다. **`skipped` 가 0 이 아니면 그만큼이 보존 범위를 벗어나 더 이상 조회할 수 없다** — 마크가 잘려 나가도 이제는 조용히 처음부터 주지 않는다.
    - **전진은 `next_cursor` 가 정한다.** `text` 의 길이는 읽은 원문 구간의 길이가 아니다(손실 디코딩이 U+FFFD 를 넣고 `strip_ansi` 가 바이트를 뺀다). 그 길이로 이어 읽으면 스트림과 어긋난다.
    - `cursor` 에는 `stream` 이 **반드시** 따라야 한다 — surface id 는 재사용되고 `respawn_terminal` 은 id 를 그대로 둔 채 터미널을 바꾸므로, 표지가 없으면 옛 위치가 남의 출력에 조용히 적용된다. 표지가 안 맞는 위치 · 스트림 끝을 넘은 위치 · 터미널이 없는 surface 는 **빈 답이 아니라 거절**이고, `error.data.reason` 이 `stream_mismatch` · `cursor_ahead_of_stream` · `cursor_without_stream` · `no_terminal` 로 갈린다 — [터미널 출력 구조화 (Terminal output)](../features/terminal-output/index.md).
    - CLI 는 `tasty read since-mark --cursor N --stream S [--max-bytes N]` 이다. 구 서버는 이 인자를 **조용히 버리고** 공유 마크에서 읽으므로, 서버는 capability `ipc.output-cursor` 로 이 계약을 선언하고 CLI 는 위치 인자를 실은 요청을 보내기 전에 그 이름을 묻는다 — 없으면 보내지 않고 구조화된 거절(`sent:false`)로 끝난다([터미널 출력 구조화 (Terminal output)](../features/terminal-output/index.md)).
  - `read_since_scan_mark` 는 **다른 커서**를 쓴다 — 주기적으로 출력을 훑는 소비자(번들 claude plugin 의 에러 스캐너)용이고, 읽으면 커서가 그만큼 전진하므로 같은 구간이 두 번 오지 않는다. `set_mark` 이 그 커서를 밀지 않고 그 반대도 아니다. 소비자가 하나라는 전제 위에 있어 CLI 명령은 제공하지 않는다 — [터미널 출력 구조화 (Terminal output)](../features/terminal-output/index.md#출력-스캐너-전용-커서).
    - 응답은 `text`·`surface_id` 에 키를 더하기만 한다. 로컬 터미널이 있으면 `read_since_mark` 와 같은 이름·뜻의 `stream` · `cursor` · `next_cursor` · `raw_bytes` · `retention_start` · `retention_end` · `skipped` 를 늘 싣는다. 응답 유실은 같은 `stream` 안에서 실행 순서대로 처리하는 서로 다른 스캔 결과끼리, 앞 결과의 `next_cursor` 를 다음 결과의 `cursor − skipped` 와 견주어 가린다 — 보존 한도로 잘리기만 해도 `cursor` 가 뛰므로 `cursor` 만 견주면 잘림을 유실로 잘못 본다. 둘이 다르면 그 사이의 응답을 잃은 것이다. 같은 멱등 키로 다시 받은 응답(`idempotent_replay: true`)은 이미 처리한 응답의 중복이라 이 비교에 넣지 않는다(같은 `cursor` 가 다시 오므로 넣으면 유실로 잘못 본다). `stream` 이 바뀌면 이전 위치와 견주지 않는다. `stream` 은 터미널 교체(`cursor` 가 0 부터 다시) 외에 attach mirror 의 재연결과 손실 통지 뒤 재동기화에서도 바뀐다(이 둘은 위치를 그대로 두고 표지만 새로 낸다). `skipped` 는 커서가 읽지 않은 사이 보존 한도(1 MiB)로 잃은 원문 바이트다. 로컬 터미널이 없는 surface 는 지금처럼 `{text: "", surface_id}` 만 답한다.
    - **`text_origins`** 는 `text` 의 각 부분이 일반 출력인지 OS 크기 적용 뒤 재그리기 출력인지 알린다. 모양은 `{"ranges": [{"start", "end", "origin"}], "gaps": [{"at", "reason"}]}` 이고 오프셋은 반환한 `text` 의 UTF-8 바이트 위치(문자 경계)다. `ranges` 는 `text` 를 순서대로 빈틈없이 덮고 이웃한 같은 값은 합친다(빈 `text` 면 빈 배열). `origin` 은 `normal` · `redraw` · `mixed`(한 문자에 두 출처의 바이트가 함께 들었다) · `unknown`(출처를 정할 수 없는 바이트가 들었다) 넷이다. `gaps` 는 폭 0 표시의 정렬 배열이다. `trimmed` 는 오프셋 0 에서 앞부분을 잃었다는 뜻이고(`skipped > 0`), `redraw_removed` 는 `strip_ansi` 가 지운 escape 의 원문에 재그리기 바이트가 있었다는 뜻이다. 일반 출력이나 `unknown` 바이트만 지운 자리는 표시하지 않는다. `text` 가 비어도 표시는 남는다. 분류는 청크가 들어올 때 [적용이 일으킨 출력](../design/policies/render-on-draw.md#적용이-일으킨-출력) 규칙으로 정한다.
    - `text_origins` 는 다음 경우 키째 빠진다: 대상이 attach mirror 터미널일 때(로컬 사본이라 출처를 믿을 수 없다), 읽은 원문 바이트의 출처를 하나도 정할 수 없을 때, `ranges` 와 `gaps` 항목 수의 합이 `TEXT_ORIGINS_MAX_ENTRIES`(`crates/tasty-terminal/src/text_origins.rs`)를 넘을 때. 이때도 `text` · 커서 전진 · 연속성 키는 그대로다. 정확한 조건은 `crates/tasty-terminal/src/tests/scan_origins_tests.rs` 와 `src/adapters/ipc/handler/structure/surface/tests/mark_scan_tests.rs` 가 정본이다.
    - 메서드 자체는 0.11.0 부터 있다. 연속성 키와 `text_origins` 는 0.14.1 부터 있다. 0.14.1 보다 오래된 서버는 두 키만 답한다.
    - 호스트는 분류를 응답에 실을 뿐이다. 정지 알림에서 재그리기를 빼는 효과는 이 필드를 읽는 claude plugin 과 함께일 때 난다. 표준 원격 spawn 의 정지 스캐너는 실행 서버의 claude plugin 이 그 서버의 PTY 를 읽으므로, 효과가 나려면 실행 서버에 이 필드를 싣는 Tasty 와 이 필드를 읽는 plugin 이 둘 다 있어야 한다.
  - `lines:N`(CLI `--lines N`) 생략 시 보이는 화면 전체. 지정하면 **내용 기준 마지막 N 줄** — 내용 아래의 공백 행은 건너뛰고, 화면 내용이 N 에 모자라면 스크롤백에서 채운다(합쳐도 모자라면 있는 만큼). 내용 *중간* 의 빈 줄은 출력의 일부이므로 보존하고 줄 수에도 포함한다. 빈 행 판정은 `show_dim` 과 같은 값으로 하므로 `--show-dim` 유무가 반환 줄 수를 바꾸지 않는다. alternate screen(TUI)이 떠 있을 때도 부족분은 primary 스크롤백으로 채운다 — alt screen 은 자체 스크롤백이 없기 때문이다.
  - **N 보다 적게 왔을 때 왜인지 물을 수 있다.** 응답에 `is_terminal`(그 surface 뒤에 터미널이 있는가) · `scrollback_len`(현재 스크롤백 줄 수) · `alt_screen`(대체 화면인가)이 함께 실린다. `scrollback_len: 0` 이면 **받은 것이 가진 전부**이고(정상 포화), 0 이 아닌데 N 보다 적게 왔다면 그건 결함이다. 터미널이 아닌 surface(markdown/html/explorer/image)나 없는 surface 는 `is_terminal: false` 와 두 필드 `null` 로 나온다 — **`0` 이 아니다**(0 은 "스크롤백이 비었다" 라는 다른 사실이다). 같은 필드가 `pty.read` 응답에도 실린다.
  - **dim 제외는 화면 전체에 적용된다.** 기본 `show_dim:false` 는 커서 행의 제안만이 아니라 SGR 2(흐림)로 그린 모든 셀을 뺀다. 앱이 본문을 흐리게 그린 상태면 기본 읽기는 거의 빈 화면처럼 보인다. 응답의 `dim_omitted_rows` 가 dim 셀을 빼서 내용이 달라진 보이는 화면 행 수를 알린다(스크롤백 행은 세지 않는다. `show_dim:true` 면 0, 터미널이 아니면 `null`). 0 보다 크면 `show_dim:true` 로 다시 읽어 비교한다.
  - **attach mirror 터미널은 서버 원본을 읽는다.** `screen_text`·`read_since_mark`·`set_mark` 의 대상이 mirror 면 holder 연결로 서버 터미널을 읽어 답하고 `remote: true`·`remote_surface_id` 를 붙인다. stream·cursor·`skipped` 는 서버 값이다. 한 번에 받는 원문이 더 작을 수 있으므로 `next_cursor` 로 이어 읽는다. 서버가 지원하지 않으면 `remote_read_unsupported`, 연결이 없으면 `remote_disconnected`, 10초 안에 답이 없으면 `remote_timeout`, 화면이 한 프레임을 넘으면 `too_large` 로 거절한다. mirror 의 `set_mark` 는 서버의 공유 마크를 바꾸지 않는다([Attach 메커니즘](../dev-guide/attach-behavior.md#mirror-터미널-읽기-ipcstreamterminal-read)).
- 명령(OSC 133): `surface.{commands,last_command,command_at}`
- 메타: `surface.meta.{set,get,unset,list}` · `surface.set_cwd`
  - 지금 열린 surface 에만 쓰고 읽는다. 닫혔거나 없는 `surface_id` 는 다른 surface 대상 요청과 같은 `-32602`(`no live surface <id> (named by '<호출한 메서드>')`)로 거절하고 저장소에 항목을 만들지 않는다. surface 를 닫으면 그 surface 의 metadata 도 함께 지운다.
- 작업 표시: `surface.set_busy {surface_id, busy}` → `{surface_id, busy}`. 권한은 `surface.write`이며 로컬 터미널 또는 소유 플러그인의 화면에서만 가능하다. 응답은 전경 프로세스와 모든 보고를 합친 값이다. [대상과 해제 규칙](../design/policies/busy-indicator.md#명시적인-작업-보고).
- 주의 환기(attention): `surface.completion`(발동) · `surface.attention.{get,clear}`(조회·해제). 해제는 `kind` 선택 필터를 받고, 하드 점유 중인 surface 와 mirror surface 는 거절한다(그 상태의 소유자가 다른 인스턴스다) — [surface-highlight](../features/surface-highlight/index.md)
- 출력 옵저버: `output.observe_{start,stop,list,info}`
- 동작·파서는 [terminal-output](../features/terminal-output/index.md), 파서 카탈로그 [output-parsers](output-parsers.md). (IME `surface.ime_*` 는 debug 빌드 전용 local-only — release 표면에 없다.)

### 메모리 (`memory.*` / `memory.secret.*`)
regular(`put/get/delete/list/exists/count/scopes/stats/query/export/import`) · secret(`put/get/delete/list/exists/count/scopes/stats`) · `gc` · blackboard(`bb_*`) · plan(`plan_*`) · cache(`cache_*`) · goal(`goal_*` — surface 스코프 단일 목표 문장, `surface_id` 명시 필수).
모델·권한은 [design/systems/memory](../design/systems/memory.md).
`surface:<id>` scope 에 새 항목을 만드는 `memory.put` · `memory.secret.put` · `memory.import` 는 열린 surface 에만 쓰고, 닫혔거나 없는 surface 는 `-32602` 로 거절한다. `memory.import` 는 항목 하나라도 걸리면 요청 전체를 거절하고 아무 항목도 넣지 않는다. 읽기·삭제는 그대로 받는다(남은 옛 항목 정리용) — [design/systems/memory](../design/systems/memory.md).
저장소 자체가 실패하면 `-32603 memory db error: …` 이고 `error.data.storage_failure` 가 원인을 싣는다(`busy` · `disk_full` · `io` · `corrupt` · `permission_denied` · `other`) — 실패한 쓰기는 quota 도 변경 알림도 남기지 않는다([storage](../design/systems/storage.md) "저장 실패의 의미").
부팅이 `memory.db` 를 못 열어 in-memory 대체로 떴으면 쓰기 계열의 성공 응답에 `durable: false` 가 더해진다(`ok` 는 그대로, 정상 저장소에서는 칸 없음 — [저장 계약과 writer 명부](../design/systems/storage-contract.md)).
같은 저장소에 쓰는 `agent.*` · `approval.*` · `surface.meta.*` · `telemetry.*` · `session.*` 의 쓰기 응답도 같다([저장 계약과 writer 명부](../design/systems/storage-contract.md)).
`memory.*` · `memory.secret.*` · `surface.meta.*` · `approval.*`(기록을 쓰거나 읽는 메서드)와 에이전트 협업·task 의 `agent.barrier_*` · `agent.budget_*`(`budget_set` 제외) · `agent.rate_limit_*` · `agent.task_*` · `agent.workflow_*` · `agent.report_append`, telemetry 조회·cap 관리(`telemetry.summary` · `telemetry.timeseries` · `telemetry.top` · `telemetry.session_summary` · `telemetry.anomaly.list` · `telemetry.cap.*`), 감사 조회(`plugin.audit_query` · `plugin.audit_summary`), 세션(`session.*` · `plugin.grant_agent_permission` · `plugin.revoke_agent_permission` · `plugin.list_agent_permissions`), 명령 기록 조회(`surface.commands` · `surface.last_command` · `surface.command_at`) 는 memory writer 가 commit 한 뒤 응답한다. 응답 시한이 지나거나 연결이 끊겨도 이미 접수한 요청은 취소되지 않는다. 같은 `idempotency_key` 의 Mutate 요청을 결과 전에 다시 보내면 `-32061` 로 답한다. writer 를 거치며 생기는 경우의 응답은 다음과 같다([storage-contract](../design/systems/storage-contract.md#ipc-응답)).

| 경우 | 코드 | 메시지 | `error.data` |
|---|---|---|---|
| 큐 포화(접수 거절, 다시 시도할 수 있다) | `-32603` | `memory writer queue is full (<요청 수> requests, <바이트> bytes held)` | `{"storage_failure":"busy","writer":"saturated"}` |
| 종료 중 접수 거절 | `-32603` | `memory writer is not accepting requests` | `{"storage_failure":"other","writer":"closed"}` |
| commit 결과 불명(원인 오류 있음) | 원인 오류의 코드 | 원인 오류의 기존 문구(`memory db error: …`) | 원인 오류의 `data`에 `"outcome":"unknown"`을 더한다 |
| worker 소실로 결과 불명 | `-32603` | `memory writer ended before the request finished; it may have been stored` | `{"storage_failure":"other","outcome":"unknown"}` |
| 요청 본문 panic | `-32603` | `memory request panicked` | `{"storage_failure":"other"}` |
| 저장 실패·busy 재시도 시한 초과·요청 거절 | 기존 매핑 그대로 | 기존 매핑 그대로 | 저장 실패만 `storage_failure` |

### 에이전트 협업 (`agent.*`)

일반 메서드는 `agent`(AgentManage) 권한이 필요하다.

| 메서드 | 역할과 제한 |
|---|---|
| `workflow_validate` | `workflow_submit`과 같은 검사만 한다(`workflow`·`inputs?`). 실행도 task 정의도 저장하지 않고 자원을 예약하지 않는다. 응답은 `valid`·`warnings`·`jobs`(`id`·`slots`). 정의 오류는 `-32602`이고 `error.data.location`에 정의 안의 위치가 실린다. 값을 주지 않은 필수 입력은 `warnings`로 알린다 |
| `task_list` | 이 호스트의 task 실행 전부(`total`·`tasks[]`)를 만든 순서로 낸다. 원소는 아래 [task 실행의 보기](#task-실행의-보기)다 |
| `task_questions` | 이 호스트에서 지금 답을 기다리는 질문(`total`·`questions[]`)을 먼저 열린 것부터 낸다. 답하거나 닫힌 질문은 없다. `workspace_id?` 를 주면 그 workspace 의 task 만 남고, 없는 workspace 면 비어 있다. 원소는 아래 [열린 질문](#열린-질문)이다. CLI 는 `tasty agent task-questions [--workspace <id>] [--json]` 이다 |
| `task_get` | task 실행 하나(`id`). 응답은 `task`(보기)·`workflow`(그 실행이 든 `run_id`·`slot`, 없으면 `null`)·`revision`·`output`(성공한 실행의 확정 출력. int64 는 10진 문자열이다)·`session`(이어 쓸 수 있는 agent 세션) |
| `task_cancel`, `task_retry` | task 실행이 든 자리를 취소하거나, 그 자리와 뒤의 자리를 모두 다시 돌린다(`id`). `workflow_cancel`·`workflow_retry` 에 그 자리만 준 것과 같고 거절도 같다. 응답은 `task`(보기)·`run_id`·`slot`. `task_retry` 의 `task` 는 명령 뒤 그 자리의 지금 task 실행의 보기다. 자리가 새로 요청했으면 준 `id` 와 다른 실행이고, 아직 요청하지 않았으면 `null` 이다 |
| `task_references` | 그 task 정의를 쓰는 실행의 id(`task_id` → `runs`) |
| `task_reduce` | 끝난 task 실행들의 결과를 한 번 합친다(`inputs`(task 실행 id 목록)·`strategy`) |
| `task_create` | task 하나만 실행하는 workflow 를 제출한다(`task`(task 의 내용이나 저장한 task 의 id)·`inputs?`·`durability?`). 응답은 `run_id`·`slot`(`"task"`)·`task_run`·`task_id`·`task_version` 이고, 실행을 아직 요청하지 않았으면 `task_run` 은 `null` 이다. task 의 내용에 `"local": true` 가 있으면 그 workflow 도 `local` 이다. 실행을 만들지 않고 넘겼으면 [넘긴 제출의 답](#넘긴-제출의-답)이다. `command.kind=custom`의 인라인 `poll.interval_ms`는 task별 조회 완료 뒤 최소 대기(ms, 기본500)다. 최초·복원 조회와 기한은 [조회 간격과 기한](../dev-guide/agent-runner.md#조회-간격과-기한)을 따른다 |
| `task_run` | 호스트 러너의 시작·중지·상태 조회(`action`). 러너는 호스트에 하나이고 `workspace_id` 를 받지 않는다. 호스트 재시작 후 자동으로 켜지지 않으므로 플러그인이 러너를 다시 시작할 수 있다. |
| `barrier_*`, `rate_limit_*` | 작업 간 대기와 호출 빈도 조정 |
| `pool_{acquire,release,list,clear_fault}` | [자원 풀](../features/agent-collaboration/index.md#자원-풀). `pool_acquire`(`pool`·`owner: {surface_id?, pid?, started_at?}`·`input?`·`wait?`·`timeout_ms?`·`for_ms?`·`requester?: {pid, started_at?}`)는 요소 하나를 받아 `{acquired: true, pool, element: {id, value}, owner, since_ms}` 를 돌려주고(`since_ms` 는 그 배정의 시각이고 배정마다 다르다), 빈 요소가 없거나 `wait` 없이 온 요청 앞에 기다리는 요청이 있으면 `{acquired: false, pool, reason: "unavailable"}` 이다. `wait: true` 면 자리가 날 때까지 먼저 온 순서로 기다리고(앞 요청의 배정이 확정된 뒤에 다음 요청이 받는다) `timeout_ms` 가 지나면 `reason: "timed_out"` 으로 답한다. 그 전에 시작한 풀 스크립트가 기한 뒤에 성공하거나 배정을 저장하는 동안 기한이 지나도 요소를 받지 않고 같은 답이다. CLI `pool-acquire` 는 `acquired: false` 응답을 그대로 출력하고 0 이 아닌 종료 코드로 끝난다. 받은 요소의 주인은 `owner` 가 적은 터미널(열려 있는 surface 이거나 시작 시각을 읽을 수 있는 프로세스)이고 IPC 연결에는 묶지 않는다. 그 surface 가 닫히거나 그 프로세스가 끝나거나 `for_ms` 가 지나면 반납된다. `for_ms` 를 준 배정의 만료 기준 시각은 응답의 `owner.expires_at_ms` 이고, 실제로 반납되는 때는 [자원 풀](../features/agent-collaboration/index.md#자원-풀)의 "터미널에서 쓰기"에 있다(세는 시점은 [러너 가이드의 자원 풀](../dev-guide/agent-runner.md#자원-풀)의 확정). 받는 중에 surface 가 닫히면 그 요청은 요소를 받지 않고 끝난다. 같은 `idempotency_key` 로 다시 보낸 요청의 답은 아래 표에 있다. `owner` 에 `surface_id` 도 `pid` 도 없거나 그 대상을 확인할 수 없으면 `-32602` 다. `requester` 로 적은 프로세스가 끝나면 기다리기를 그만둔다. `pool_release`(`pool`·`element`)는 터미널이 쥔 요소를 반납하고 `{released: true}` 로 답한다. `pool_list`(`pool?`)는 풀마다 등록한 스크립트·`baseline`·요소(`id`·`value`·`state`·`owner?`·`since_ms?`·`fault?`. `owner`·`since_ms` 는 배정이 확정된 요소에만 있고 `preparing` 에는 없다)·기다리는 터미널 요청 수(`waiting`)를, `pool_clear_fault`(`pool`·`element?`)는 푼 문제 표시의 수(`cleared`)를 돌려준다. 스크립트 실패에는 빈 요소가 모두 `update` 에 실패하고 `create` 로 하나 만든 요소도 실패하거나 만들 수 없는 경우가 든다. 메서드별 성공 응답과 오류 코드는 아래 [풀 메서드의 결과](#풀-메서드의-결과)에 있다. 정의 파일을 다루는 IPC 는 없다(CLI `pool-def-*` 가 파일을 직접 쓴다) |
| `budget_{reserve,get,release,list,set}` | 장비 예산 장부. `budget_reserve`(`cpu?`·`memory?`·`holder`·`owner_pid?`·`owner_start?`·`ttl_ms?`·`wait?`·`request_key?`)는 외부 예약을 세우고 항목(`id`·`state`·`reasons` 등)을 곧바로 돌려준다. 주인(`owner_pid` 또는 `ttl_ms`)이 없거나, `ttl_ms` 가 0 이거나, `owner_start` 가 그 PID 의 시작 시각과 다르거나, 이 목록 밖의 키(`limit` 등)가 있으면 `-32602` 다. 같은 `request_key` 로 다시 온 등록은 기존 항목을 돌려준다. `wait` 인데 예산 전체보다 크면 항목 없이 `{"state":"no_candidate"}` 다. `budget_get`(`id`·`heartbeat?`)은 항목 하나(없으면 `-32602`, `error.data.code: "not_found"`)다. `heartbeat: true` 면 기한·heartbeat 가 지난 항목을 먼저 지운 뒤 heartbeat 를 적고 판정을 저장하며, 없으면 장부를 읽고 판정만 한다. `budget_release`(`id`)는 `released`, `budget_list` 는 예산·사용량·압박 상태·항목 목록(이 장비의 다른 Tasty 인스턴스가 예산을 설정해 돌고 있으면 `other_instances` 도), `budget_set`(`cpu?`·`memory?`(문자열, `null` 은 그 축 비우기)·`clear?`·`session?`)은 설정 `agent.budget_*` 를 저장하고 `budget`·`sessions`·`warnings` 를 돌려준다. `budget_set`(`limits: {"<이름>": <양>|null}`)은 이름 붙인 한도 `agent.budget_limits` 를 고치고(`null` 은 그 한도 지우기) `limits` 를 돌려준다. `limits` 는 다른 인자와 함께 줄 수 없다. `budget_list` 는 정의한 한도마다 `limits: {"<이름>": {total, used}}` 를, 사용량 값을 정한 세션 종류마다 `sessions: {"<종류>": {cpu_millis, memory_mib}}` 를 싣는다. `session`(provider namespace)이 있으면 예산이 아니라 그 종류 세션 하나의 사용량 값 `agent.budget_sessions.<종류>` 를 고친다. `budget_list` 의 항목 가운데 `kind: "direct"` 는 대기열 밖에서 뜬 세션이다(`surface_id`·`generation`·`session_kind`·`owner?`)([agent-runner](../dev-guide/agent-runner.md#장비-예산)) |
| `workflow_list` | 이 호스트의 workflow 실행 전부(`total`·`workflows[]`). `created_by_surface` 를 주면 그 surface 가 만든 실행만, `request_key` 를 주면 그 키로 접수한 실행만 낸다. `include_tasks: true` 면 `task_runs`(task 실행 id → 보기)를 더하고, 아니면 실행의 `inputs` 와 job 의 `result` 를 뺀다. `unreadable` 은 기록을 해석하지 못한 실행의 id 이고 `total`·`workflows` 에 들지 않는다. `request_key` 를 주면 접수를 정하는 중인 실행도 여기에 든다. 비어 있지 않으면 `workflows` 가 비었어도 그 키의 실행이 없다고 할 수 없다. 저장소를 열지 못해 임시 저장소를 쓰는 호스트는 그 키의 실행을 찾지 못하면 빈 목록 대신 `-32603` 으로 답한다([workflow 명령의 거절](#workflow-명령의-거절)) |
| `workflow_get` | 실행 하나(`run_id`·`report?`). 응답은 `workflow`([실행의 보기](#workflow-실행의-보기))·`task_runs`(task 실행 id → 보기)·`runner`(러너 상태). `report: true` 면 그 대신 네트워크에서 맡긴 쪽에 올리는 것과 같은 모양인 `report`(`key`(제출의 요청 키)·`state`·`ended`·`jobs`(끝난 job 의 결과)·`too_large`·`slots`(자리 → 지금 상태. 자리가 둘 이상인 실행에만 있다))만 답한다. 올릴 수 있는 크기를 넘으면 큰 출력부터 뺀다. bool 이 아니면 `-32602` 다 |
| `workflow_submit` | workflow 를 검사하고 실행 하나를 접수한다(`workflow`·`inputs?`·`durability?`·`from_below?`·`answerers?`·`answer_handoff_ms?`). 로컬 실행과 마스터에 직접 내는 제출은 [답할 세션과 넘기는 시간](#열린-질문)을 지정할 수 있다. `from_below` 는 네트워크의 마스터가 아래에서 올라온 제출을 자기에게 낼 때 쓰는 인자로, 그 제출의 요청 키다. 그 키로 온 같은 제출의 실행이 있으면 그 `run_id` 로 답하고, 없으면 이 머신이 마스터일 때만 실행을 만든다. 답은 `run_id` 뿐이다. `inputs` 는 workflow 가 `inputs` 로 선언한 입력의 값(이름 → 값)이고 선언한 타입으로 검사한다. 필수 입력이 빠졌거나 정의가 틀리면 `-32602` 이고 `error.data.location` 에 위치(`/jobs/<i>/graph/tasks/<j>/...`)가 실리며 아무것도 실행하지 않는다. 자리에 적은 task 의 내용은 task 정의로 저장하고 실행은 그 판을 고정한다. 응답은 `run_id`·`name`·`request_key`·`warnings`·`jobs[]`(`id`·`slots`)이고, 실행을 만들지 않고 넘겼으면 [넘긴 제출의 답](#넘긴-제출의-답)이다. 이 호스트가 실행을 맡았고 러너가 꺼져 있으면 `warnings` 에 실행이 늦어질 수 있다는 안내와 시작 명령 `tasty agent task-run --action start` 가 실린다. 넘긴 제출과 `from_below`·`workflow_validate` 응답에는 이 경고가 없다. 요청의 멱등 키를 실행의 `request_key` 로 남기고, 요청의 `caller_surface_id`(부가 정보, 없거나 틀리면 무시)를 `created_by_surface` 로 남긴다. `metadata.workflow_admission: "try"` 인 task 는 실행을 만들자마자 열리는 자리가 그것 하나일 때만 쓸 수 있고, 받을지 [정해진 뒤에](../dev-guide/agent-runner.md#바로-받을-수-있을-때만-받는-제출) 답한다. 자원을 바로 받지 못하거나 이 호스트의 러너가 꺼져 있으면 실행을 남기지 않고 `{admission: "busy", reason}` 으로 답한다. memory 대체 모드에서는 `durability: "best_effort"` 를 밝힌 제출만 받는다. 저장됐는지 확인하지 못하면 `-32603` 과 `error.data.outcome: "unknown"` 이다. `workspace_id` 를 주면 `-32602` 로 거절한다([agent-runner](../dev-guide/agent-runner.md#workflow-실행)) |
| `workflow_cancel`, `workflow_retry` | 실행의 자리 하나를 취소하거나, 그 자리와 뒤의 자리를 모두 [다시 돌린다](../design/systems/workflow.md#실패와-재시도)(`run_id`·`slot`). `workflow_cancel` 은 `slot` 이 없거나 `null` 이면 [실행 전체를 취소](../design/systems/workflow.md#취소)하고 `run_id` 만 답한다. 취소를 저장한 뒤에 답하며, 도는 task 는 그 뒤에 끝난다. 결과만 받는 자리(`given`)는 `pending` 으로 남고 실행은 `finished` 가 된다. `slot` 이 문자열이 아니면 `-32602` 다. `workflow_retry` 는 `slot` 이 있어야 한다. `workflow_retry` 는 성공한 앞 자리의 출력 대신 읽을 값을 `outputs`(앞 자리 id → 값, 선택)로 받는다. 객체만 받고 `null` 은 `-32602` 로 거절한다. 받을 수 없는 값이면 `-32602` 와 `error.data.location`(`/outputs/<자리 id>`)으로 답한다. `workflow_cancel` 의 `cause`(선택)는 맡긴 머신이 실행을 멈추느라 보내는 취소의 표시이고 값은 `"stopped"` 하나다. 다른 값은 `-32602` 로 거절한다. 응답은 `run_id`·`slot`. 거절은 아래 [거절](#workflow-명령의-거절)을 따른다. 다른 머신에 [함께 맡긴 자리](../design/systems/workflow.md#같은-머신-연결)의 취소는 그 머신이 받은 뒤에 답한다. 자리의 상태는 그 머신의 보고가 올라온 뒤에 바뀌고, 닿지 않으면 오류로 답하며 자리는 그대로다 |
| `workflow_delete` | 끝난 workflow 실행 하나를 하위 실행과 함께 지운다(`run_id`·`dry_run?`). `dry_run` 은 bool 이고 빠지면 `false`, 다른 타입이면 `-32602` 로 거절한다. 응답은 `run_id`·`deleted`(지운 실행 id)·`dry_run`. 끝나지 않은 실행은 `run_open`, 다른 실행이 부른 하위 실행은 `child_run` 으로 거절한다. 프로세스가 끝난 것을 아직 확인하지 못한 task 실행이 있으면 `-32602` 다 |
| `workflow_report` | workflow 하나의 report(`run_id`·`slot?`·`attempt?`·`include_raw?`). 응답은 `workflow`(실행의 보기)와 `tasks[]` 다. `tasks[]` 는 자리마다 `slot`·`job` 과, 기록에서 만든 자동 항목 `auto`, 회차별 custom 기록 `attempts[].custom` 을 싣는다. retry 로 닫힌 회차는 그때 굳힌 자동 항목을 `attempts[].auto` 로 싣는다. 실패한 Run 회차도 `exit_code` 와 출력 꼬리(`raw`)를 싣는다. 표준 출력·오류는 `include_raw` 일 때만 싣는다. `attempt` 는 `slot` 이 있어야 한다([agent-runner](../dev-guide/agent-runner.md#workflow-report)) |
| `task_submit_result` | v2 `agent` task 의 지금 회차에 구조화 결과를 제출한다(`id`·`attempt_id`·`token`·`output`. `token` 은 지시에 실린 회차 토큰). 도착할 때 출력 타입으로 검사하고 턴이 끝날 때 결과로 확정하며, 응답 `final: false` 는 task 가 아직 끝나지 않았다는 뜻이다. 대기가 열려 있는 동안의 제출은 `input_wait_open` 으로 거절한다. 거절은 `-32018` 과 `error.data.reason`(`not_running`·`stale_attempt`·`conflict`·`turn_ended`·`not_the_session`·`wrong_token`). 세션 토큰으로 부른 agent 는 자기 세션의 task 에만 낼 수 있다([agent-runner](../dev-guide/agent-runner.md#agent-task)) |
| `task_answer` | 입력 대기에 답한다(`id`·`wait_id`, 그리고 `answer` 나 `choice` 중 하나, `comment?`). 선택지가 있는 대기는 `choice`, 없는 대기는 `answer` 를 받는다. `human_input` task 는 답을 출력으로 삼아 끝나고 응답은 `task`·`wait_id`·`answer` 다. 거절은 `-32025` 와 `error.data.reason`(`not_waiting`·`already_answered`·`wait_closed`·`self_answer`·`invalid_answer`)이고, 기한이 지난 뒤의 답은 task 를 `input_timeout` 으로 실패시키고 `wait_closed` 로 답한다. [agent-runner — 입력 대기](../dev-guide/agent-runner.md#입력-대기) |
| `task_handoff` | `id`·`wait_id`·`reason`(비어 있지 않은 이유)으로 열린 질문을 사용자에게 넘긴다. 답을 맡은 세션, 사용자 CLI, 플러그인이 호출한다. 응답은 `id`·`wait_id`·`handed_over`(이미 사용자 몫이면 `false`)다. 빈 이유는 `-32602`, 거절은 `-32025`와 `error.data.reason`의 `not_waiting`·`wait_closed`·`not_assigned`(역할 없음)·`not_the_answerer`(다른 세션)다 |
| `task_await_input` | 실행 중인 v2 `run`·`agent` task 가 지금 회차에 입력 대기를 연다. `run` 은 `address`·`prompt`·`choices?`·`timeout_ms?`(`address` 는 러너가 자식에게 준 `TASTY_TASK_INPUT` 값), `agent` 는 `address` 대신 지시에 실린 `id`·`attempt_id`·`token` 을 낸다(회차·토큰·세션 거절은 `task_submit_result` 와 같은 `-32018`, 이미 제출한 회차는 `already_submitted`). agent 의 답은 다음 턴의 지시로 온다. 응답은 `id`·`wait_id`·`opened` 이고 같은 내용을 다시 보내면 같은 대기를 `opened: false` 로 돌려준다. 거절은 `-32025` 와 `error.data.reason`(`not_running`·`stale_attempt`·`unsupported_kind`·`input_wait_open`·`invalid_wait`) |
| `task_input_state` | 입력 대기 하나의 지금 상태(`id`·`wait_id`). `status` 는 `open`·`closed`·`superseded` 이고, 닫혔으면 `closed`(이유)와 답으로 닫힌 경우 `answer`·`by` 를 싣는다. 선언한 쪽이 답을 기다리며 읽는다 |
| `report_append` | 실행 중인 v2 작업 회차의 report 에 텍스트 기록 하나를 더한다(`address`·`text`). `address` 는 러너가 자식에게 준 `TASTY_TASK_REPORT` 값이나 agent 지시에 실린 주소이며 토큰을 담는다. 크기 한도를 넘어 잘리거나 저장하지 않아도 성공이고 응답 `result` 가 `stored`·`omitted` 로 알린다. 토큰이 맞지 않거나 회차가 끝났으면 `-32018` 과 `error.data.reason`(`token_mismatch`·`closed`). agent task 의 세션이 세션 토큰으로 부르므로 `agent` 권한으로 연다. 세션 호출은 `task_submit_result` 처럼 자기 세션에 지시를 보낸 회차에만 쓰고, 아니면 `not_the_session` 이다. 세션이 아닌 agent id 는 `-32001`([agent-runner](../dev-guide/agent-runner.md#workflow-report)) |
| `task_turn_report` | provider 플러그인이 훅에서 턴 시작·끝(`final_answer` 또는 `error`)을 알린다. 그 provider namespace 를 소유한 플러그인만 부를 수 있고(그 밖은 `-32001`), surface 에 묶인 agent task 회차가 없으면 아무것도 하지 않는다 |

다음 네 메서드는 **로컬 호출만 허용**하며 플러그인은 호출할 수 없다. 모두 [METHOD_TABLE](../../crates/tasty-ipc/src/method_meta.rs)에 `local_only()`로 등록되어 있다. 라우터가 처리하는 메서드는 모두 이 표에 등록한다. 미등록 메서드의 `UnknownMethod` 거부와 의도한 접근 제한을 구분하기 위해 `tests/it/ipc_router_table_parity.rs`로 누락을 검사한다.

| 메서드 | 로컬로 제한하는 이유 |
|---|---|
| `task_await` | 완료까지 호출을 대기시킨다. `approval.await`와 마찬가지로 플러그인 SDK의 단일 워커를 막지 않도록 제한한다. 기본 timeout은 10분이고 `timeout_ms:0`은 무한 대기다. |
| `task_set_result` | 외부에서 작업 완료를 알린다. 결과와 종결 상태를 함께 기록하며, 타입을 정한 작업은 `attempt_id` 로 보고할 실행 회차를 지정한다. 플러그인의 Custom task는 러너가 상태를 관리하므로 플러그인이 직접 완료 상태를 바꾸지 않고 완료 판정 전략을 선언한다. |
| `workflow_answer` | 마스터가 맡은 머신에 질문의 답을 전달한다(`run_id`·`slot`·`wait_id`·`by`와 `answer` 또는 `choice`, 선택 필드 `comment`). 응답과 `-32025` 거절은 `task_answer`와 같다. 응답자는 마스터에서 확인한 값이다 |
| `workflow_fill` | 네트워크가 이 머신에 맡긴 실행에, 다른 머신에서 돈 task 가 끝난 모양을 채운다(`run_id`·`inputs`: 자리 id → `{state, attempt_id?, output?, route?, skip?, error?}`). 마스터가 요청 채널로 부르고 플러그인이 쓸 일이 없다. 응답은 `run_id`. 이미 채운 자리는 처음 값이 남고 나머지만 채운다. 그런 자리가 없는 실행이거나 값의 모양이 틀리면 `-32602` 이고 하나도 채우지 않는다. 끝난 실행에는 아무 일도 하지 않는다 |

이 절에서 `id` 는 task 실행 id(`tr-…`)이고 `run_id` 는 workflow 실행 id 다. 둘 다 호스트 전체에서 하나이며, 어느 메서드도 workspace 를 받지 않는다. 모든 task 는 어떤 workflow 실행의 한 자리에서 돌고, 호스트의 workflow workspace 에서 돈다.

#### 넘긴 제출의 답

`local` 이 아닌 workflow 나 task 를 [네트워크의 마스터](../features/network-nodes/index.md)가 아닌 머신에 내면 `workflow_submit` 과 `task_create` 는 실행을 만들지 않고 제출을 "위로 올릴 목록"에 담는다. 두 메서드의 답이 같고 `run_id` 가 없다.

```json
{"handed_over": {"origin": "<기기 ID>", "seq": 3}, "in_network": true, "request_key": "...", "name": "...", "warnings": [], "jobs": []}
```

`handed_over` 는 제출 항목을 처음 만든 기기 ID 와 순번이다. `in_network` 가 `false` 면 제출한 머신이 네트워크에 속해 있지 않아, 네트워크에 들어갈 때까지 제출이 그 머신에 남고 돌지 않는다. 항목은 `network.pending` 에 나온다. 같은 `request_key` 로 같은 제출을 다시 내면 새로 담지 않고 이미 담은 항목으로 답한다. 담긴 것과 정의나 입력이 다르면 `-32602` 다. 그 제출을 `network.pending_run_local` 로 이 머신에서 돌렸으면 새로 담지 않고 그 실행의 `run_id` 로 답한다. 키 없이 내면 Tasty 가 키를 만들어 `request_key` 에 싣는다(실행을 만든 답에서는 키 없이 냈으면 `null` 이다). CLI 는 `handed_over` 를 보고 표준 오류에 안내를, `in_network` 가 `false` 면 경고를 더 쓴다.

넘기지 못하면 오류로 답하고 항목도 실행도 남지 않는다. 정의와 입력이 넘기기에 너무 크면 `-32602`, 지금 목록에 담지 못하면 `-32603` 이다.

#### 넘긴 제출의 조회와 로컬 실행

세 메서드 모두 local-only 이고 거절은 `-32026` 과 `data.reason` 이다. `seq` 는 `handed_over.seq` 다.

- `network.handed_over {seq?}`: `seq` 가 없으면 이 머신이 넘긴 제출 전부를 `{items}` 로 답하고 아무것도 묻지 않는다. 항목의 `answer` 는 `{state, received_at_ms}` 뿐이다. `seq` 를 주면 항목 하나를 마지막 답 전체와 함께 답하고, 마스터가 끝났다고 하지 않았으면 상태와 결과를 묻는다. 답은 뒤의 주기 통신에 실려 오므로 `question.expected_at_ms` 뒤에 다시 부른다. 다른 노드의 간격이 길면 답은 그보다 늦다. 답을 기다리는 동안 되풀이해 불러도 오던 답을 받는다. 없는 순번은 `no_such_item` 이다.
- `network.pending_run_local {seq, origin?}`: 위로 실어 보낸 적이 없는 제출을 목록에서 빼 이 머신에서 돌린다. 답은 아래 항목이다. 이미 바꾼 제출이면 실행을 새로 만들지 않는다. `local.run_id` 가 `null` 이면 아직 실행을 만들지 못했고 Tasty 가 다시 해 본다. 거절은 `already_sent`(이 제출이나 요청 키가 같은 앞의 제출을 위로 실어 보낸 적이 있다), `not_from_here`(`origin` 이 다른 노드다), `no_such_item`, `local_run_refused`(이 머신이 정의를 거절했다. 같은 요청을 다시 하면 다시 해 본다), `shutting_down` 이다.
- `network.record_add {run_id}`: `pending_run_local` 로 만든 실행이 끝났으면 그 기록을 마스터로 올릴 목록에 담고 `{run_id, recorded_at_ms}` 로 답한다. 이미 담았으면 그때의 시각으로 답한다. 거절은 `not_a_local_run`(`local` workflow 의 실행 포함), `is_master`, `item_too_large` 다. 실행이 없거나 끝나지 않았으면 [workflow 명령의 거절](#workflow-명령의-거절)과 같다.

```json
{"origin": "<기기 ID>", "seq": 3, "request_key": "...", "name": "...", "handed_over_at_ms": 0,
 "state": "taken", "master": "<기기 ID>",
 "question": {"asked_at_ms": 0, "expected_at_ms": 0},
 "answer": {"key": "...", "state": "finished", "ended": true, "run_id": "...", "jobs": {}, "received_at_ms": 0},
 "local": {"taken_at_ms": 0, "run_id": "...", "refused": null, "ended_at_ms": null, "recorded_at_ms": null}}
```

`state` 는 `not_asked`(상위가 아직 당기지 않았다), `not_taken`(실어 보냈지만 가져갔다는 확인이 없다), `taken`(바로 위가 가져갔다), `local`(로컬 실행으로 바꿨다)이다. `question`·`answer`·`local` 은 없으면 `null` 이고, 답을 받으면 `question` 이 `null` 이 된다. 제출을 가져간 마스터의 네트워크에 있지 않으면 `expected_at_ms` 가 `null` 이다. `answer.state` 는 실행의 상태(`open`·`finished`)이거나 `waiting`(받았고 아직 실행이 아니다), `refused`(까닭은 `answer.refused`), `not_found` 다. `answer.jobs` 는 job 이름마다의 결과 문서이고 끝나지 않은 job 은 `{state}` 만 있다. 답이 너무 크면 큰 출력부터 `null` 로 비우고 `output_missing` 에 적는다.

#### 주기 통신의 모양

노드 사이의 요청 채널에서 상위가 하위에 보내는 `network.pull` 이다. IPC 메서드로는 없다. 응답의 `status` 는 `network.pending` 의 `pulling[].status` 와 `network.show` 의 `poll[].status` 에 그대로 보인다.

- 요청: `{master, config_id, ack, replies?, status_only?, left_results?}`. `replies` 는 이 하위로 내려보내는 답 `{origin, seq, body}` 의 목록이다. `status_only: true` 면 상태만 답하고 `ack` 와 항목과 답을 주고받지 않는다. `left_results: true` 면 그 네트워크를 벗은 노드가 벗을 때의 상위에게 그 마스터가 맡긴 workflow 의 끝난 결과를 싣고 `ack` 를 듣는다. `status_only` 와 함께 있어도 같다.
- 응답: `{status, items, next, took_replies?}`. `took_replies: true` 는 요청에 실린 답을 저장했다는 뜻이다. 보낸 쪽은 이것을 받은 뒤에만 답을 지운다.
- `status`: `{role, master, config_id, departed?, undelivered?, settling?, silent?, unheard?, unapplied?, stopped?, local_runs?}`. 비었거나 0이면 뺀다. `departed` 는 소속을 벗은 까닭(`released`·`rejected`·`left`), `undelivered` 는 해제를 전하지 못한 노드다. `settling` 은 소속을 벗고 맡은 workflow 를 멈추거나 해제를 전파하는 중인 노드, `silent` 는 그 아래의 흐름에서 주기 통신에 답하지 않는 노드, `unheard` 는 그 흐름에서 위의 노드가 시작한 뒤 아직 답을 받지도 이어서 3번 실패하지도 않은 노드, `stopped` 는 소속을 벗은 뒤 멈춘 것을 확인한 workflow 다. `local_runs` 는 끝나지 않은 로컬 실행의 수다.
- 허브의 `status.unapplied` 는 [구성 적용 재시도](../features/network-nodes/index.md#닿지-않은-구성-적용)를 판정할 하위의 응답 `{device_id, master, config_id, departed?}` 목록이다. `network.show` 의 `unreached` 는 마스터가 다시 보낼 수 있도록 남긴 `{device_id, config_id}` 목록이다. 두 목록은 비면 생략한다.

#### workflow 명령의 거절

`workflow_get`·`workflow_report`·`workflow_cancel`·`workflow_retry`·`workflow_fill`·`workflow_delete`·`task_cancel`·`task_retry` 의 거절은 `-32023` 이고 `error.data` 에 `reason`·`run_id`·`slot` 이 실린다. 실행이나 자리의 기록이 있지만 해석하지 못하면 `-32603` 이다. 저장소를 열지 못해 임시 저장소를 쓰는 호스트는 그 실행이 원래 저장소에 있을 수 있으므로 `run_not_found` 대신 `-32603` 과 `error.data` 의 `store_durable: false`·`cause` 로 답한다.

| `reason` | 뜻 |
|---|---|
| `run_not_found`, `slot_not_found` | 그 실행이나 자리가 없다 |
| `job_not_open` | 앞 job 을 기다리는 job 의 자리다 |
| `job_result_frozen` | 결과를 굳힌 job 의 자리다 |
| `slot_state` | 그 상태의 자리에는 할 수 없는 명령이다. 이미 끝난 실행 전체를 취소할 때와, 재시도할 자리의 뒤 자리가 아직 돌고 있을 때도 이것이다 |
| `fallback_ran` | 대신할 자리가 이미 돌았거나 돌고 있다 |
| `not_selected` | 경로가 선택되지 않은 자리다 |
| `bundle_open` | 다시 돌 자리와 같은 머신에 함께 맡긴 자리가 아직 다 끝나지 않았거나, 다시 돌 자리의 뒤 자리가 아직 도는 묶음에 들어 있거나, 다시 돌 자리의 끝난 모양을 아직 도는 다른 묶음에 보냈거나 보내는 중이다 |
| `element_returned` | 함께 다시 돌 자리가 받은, 제출한 쪽이 쥐고 준 풀 요소가 이미 풀로 돌아갔다 |
| `child_run_open` | 앞 회차의 하위 실행이 아직 끝나지 않았다 |
| `run_open` | 실행이 아직 끝나지 않았다 |
| `child_run` | 다른 실행이 부른 하위 실행이라 부른 실행과 함께만 지우고, 부른 자리로만 취소한다 |
| `task_run_gone` | 자리의 task 실행 기록이 지워져 새 회차를 열 수 없다 |

#### workflow 실행의 보기

`run_id`·`name`·`version`·`state`(`open`·`finished`)·`created_at`·`finished_at`·`request_key`·`created_by_surface`·`answerer`(역할)·`answering`(`sessions?`·`handoff_after_ms?`, [제출한 값](#열린-질문))·`inputs`·`jobs[]`·`edges[]`·`parent`(이 실행을 부른 `run_id`·`slot_id`)·`children[]`(이 실행이 부른 하위 실행의 `slot_id`·`round`·`run_id`)·`ran_on`(다른 머신에서 [로컬 실행](#넘긴-제출의-조회와-로컬-실행)으로 돌고 기록만 옮겨 온 실행의 `device_id`·`recorded_at`·`received_at`)을 싣는다. 값이 없는 필드는 뺀다.

- `jobs[]`: `id`·`needs`·`start_when`·`state`(`pending`·`active`·`succeeded`·`failed`·`cancelled`·`not_started`)·`opened_at`·`finished_at`·`slots[]` 와, 시작하지 않은 job 을 막은 앞 job `not_started`, 끝난 job 의 결과 문서 `result`(`state`·`outputs`·`output_missing`).
- `slots[]`: `id`·`work`(`kind: "task"` 는 고정한 task 의 id 와 판, `kind: "call"` 은 부르는 job, `kind: "given"` 은 다른 머신에서 돌고 끝난 모양만 받는 자리)·`on_failure`·`state`(`pending`·`requesting`·`requested`·`unknown`·`succeeded`·`failed`·`cancelled`·`skipped`)·`task_run`(요청한 task 실행의 id)·`attempt_id`·`exit_code`(끝난 명령의 종료 코드)·`skip`·`error`·`cancel_cause`([취소한 까닭](../design/systems/workflow.md#같은-머신-연결). `requested`·`stopped`)·`finished_at`. `ran_on` 이 있는 실행의 자리는 `task_run` 이 없고 task 의 출력을 `output`(`{value}`)에 싣는다. 대신할 자리가 성공했으면 `recovered: true`, 앞 자리의 상태 때문에 저절로는 열리지 않으면 `blocked: true` 다.
- `edges[]`: `from`(`{"slot": id}` 나 `{"job": id}`)·`to`(자리 id)·`kind`(`depends_on`·`fallback`·`binding`·`reduce`·`transition`·`from_job`). 전이는 `selection`(`pending`·`selected`·`not_selected`·`unavailable`)을 싣는다.

자리의 `state` 는 workflow 가 보는 상태다. 도는 중인 task 의 대기열, 입력 대기, 후처리는 `task_runs` 의 보기에서 읽는다.

#### task 실행의 보기

`run_id`(task 실행 id)·`task_id`·`task_version`·`workspace_id`·`name`·`state`·`command_kind`·`command_text`·`created_at`·`started_at`·`finished_at`·`attempt`·`attempt_id`·`activity`([단계와 시간](../dev-guide/agent-runner.md#대기와-실행-시간)) 와, 있을 때만 `exit_code`·`error_tail`·`output_tail`·`output_dropped`(잘려서 `output_tail` 에 없는 바이트 수. stdout·stderr 의 합)·`output`(출력 값의 글. 종료 코드가 곧 출력이면 싣지 않는다)·`provider`·`surface_id`·`awaiting_input_since`·`postprocess`·`input_wait`·`answer_command`·`wait_closed`·`budget_wait`·`placed_on`(실행을 맡긴 머신 `{machine, device_id?}`)·`together`(한 머신에 [함께 맡긴](../design/systems/workflow.md#같은-머신-연결) task. 자리 id 마다 `{command_kind, command_text, exit_code?, error_tail?, output_tail?, output_dropped?}`) 를 싣는다. 회차 토큰과 입력 값은 싣지 않는다.

`state.kind` 는 `ready`·`running`·`unknown`·`succeeded`·`failed`·`cancelled` 다. `unknown` 인 실행은 결과를 알 수 없게 된 이유를 `state.reason` 에 싣는다(예: run 명령을 지켜보던 감독 프로세스가 결과를 남기지 못하고 끝남). Tasty 가 꺼졌다 켜진 것만으로는 run 의 결과를 잃지 않는다. run 의 결과에 있는 `output.pid` 는 명령의 PID 다. unknown 은 종결이 아니며 `task_retry`·`task_cancel` 로 정한다.

`task_command.kind = "run"`은 surface 없이 자식 프로세스를 실행한다. stdout/stderr 는 각각 마지막 64KiB 를 기록에 남기고 `workflow_report` 의 `include_raw` 로 읽는다. 보기의 `error_tail`·`output_tail` 은 그 끝부분이다. 실행이 끝나는 때는 명령이 끝나고 stdout·stderr 가 모두 닫힌 때다. 실행 중에 `task_cancel` 하면 명령이 이미 끝났어도 그 명령이 띄운 프로세스(Unix 프로세스 그룹 전체, Windows job)를 끝내고, 모두 끝난 것을 확인한 뒤 그 task 의 풀 요소와 예산 예약을 반환한다. 러너가 꺼져 있으면 `task_cancel` 은 종료를 기다리지 않고 응답하며, 종료 확인과 반환은 백그라운드에서 한다. 반환 전까지 점유는 그대로다. 그 사이 `task_retry` 한 task 는 이전 회차의 프로세스가 모두 끝난 것을 확인할 때까지 `ready` 로 남고 시작하지 않는다.

네트워크의 다른 머신에 맡긴 실행도 `command_kind`·`command_text`·`exit_code`·`error_tail` 은 이 머신에서 돌았을 때와 같은 자리에 싣는다. `command_text` 는 정의에 적은 명령이고, `error_tail` 은 `Run exited with code 3` 같은 사유만 담는다. stdout·stderr 는 실패한 실행의 것만 돌아온다. 각각 마지막 64 KiB 이고, 이 머신에서 실패한 실행처럼 `output_tail` 과 `workflow_report` 의 `include_raw`(`raw.stdout`·`raw.stderr`)로 읽는다. 잘렸으면 `raw` 의 `truncated` 가 `true` 고 `dropped_bytes` 가 버린 양이다. 함께 맡긴 task 의 출력이 많아 한 번에 보낼 수 있는 크기를 넘으면 큰 것부터 비우고 `text` 를 빈 글로 둔다. 모두 비웠으면 `output_tail` 없이 `output_dropped` 만 있다. `tasty agent task-get` 은 잘린 출력에 `(truncated, N bytes dropped)` 를 붙인다. 이 머신에서 돈 실행도 같다. 성공하거나 취소된 실행의 stdout·stderr 는 맡은 머신에만 남으므로 거기서 본다. 출력에는 비밀 값이 섞일 수 있다. 실패한 실행의 출력 끝부분은 맡긴 마스터의 실행 기록에도 남는다.

여러 task 를 함께 맡긴 실행은 task 마다의 명령과 종료 코드, 실패 사유, 출력을 `together` 에 싣는다. 그 실행의 `state` 는 맡긴 일이 끝났는지를 나타내므로, task 가 실패했는지는 `together` 나 `slots[]` 에서 읽는다.

작업은 풀 요소를 `pool_element` 타입 입력 필드로 받고([자원 풀](../features/agent-collaboration/index.md#자원-풀)), metadata 의 `resources.limits`(`{"<이름>": <양>}`)에 쓰는 이름 붙인 한도를, `on_unavailable`(`"wait"`·`"fail"`·`{"wait_ms": N}`)에 바로 받지 못할 때의 동작을 적는다. metadata 에 없어진 표기 `lease`·`semaphore`·`holder` 를 쓰거나 `on_unavailable` 을 잘못 적으면 `task_create`·`workflow_submit` 이 `-32602` 로 거절한다.

네트워크의 머신에 맡긴 실행을 확인하지 못했거나 그 머신이 멈춰 새 회차를 열었으면, 앞 회차를 `task_get` 의 `task.unconfirmed[]` 에 `{attempt_id, number, started_at, finished_at, reason, cause, device_id, machine}` 으로 남긴다. `reason` 이 `run_stopped` 면 맡은 머신이 실행을 멈추고 정리까지 확인한 것이고 `cause` 는 `stopped` 다. `run_unconfirmed` 면 앞 실행이 끝났는지 모르는 것이고 `cause` 는 `no_record`(기록이 없다)·`start_unknown`(시작했는지 모른다)·`result_lost`(끝났지만 결과를 모른다. run 의 감독 프로세스가 결과를 남기지 못하고 끝난 경우다)·`stop_unconfirmed`(멈추라고 했지만 멈춘 것을 확인하지 못했다)다.

`task_get` 의 `revision` 은 기록을 쓸 때마다 커지는 값이다. `task_await` 의 종결 응답은 `state`·`result` 와 함께 `attempt_id`·`revision` 을 싣는다. 이 둘은 종결 사건 `agent.task_finished` 의 같은 이름 필드와 같은 값이다([사건 목록](event-catalog.md#agent-scopesystem-experimental)).

#### 열린 질문

`workflow_submit` 의 `answerers` 는 역할 이름을 세션에 묶는 표다. 예를 들어 `{"review":{"provider":"claude","surface_id":7}}` 은 정의의 `"answerer":"review"` 에 해당하는 질문을 7번 세션에 보낸다. `answer_handoff_ms` 는 질문이 열린 뒤 사용자에게 넘길 때까지의 양의 정수 밀리초다(기본 600000). 두 인자는 로컬 실행과 마스터에 직접 내는 제출에서 받는다. 다른 머신으로 넘길 제출·`from_below`·`workflow_validate` 는 `-32602` 로 거절한다. 정의에 적은 역할을 묶지 않으면 제출 응답의 `warnings` 에 사용자에게 간다는 안내가 있다.

마스터의 `task_get`은 `task.awaiting_input`으로도 열린 질문을 보인다. 다른 머신에 함께 맡긴 자리는 `task.together`에 자리별로 대기를 싣고, 목록에는 먼저 열린 하나를 싣는다. 답과 넘김에는 마스터의 task 실행 id와 표시한 `wait_id`를 사용한다. 혼자 맡기면 `<마스터 회차>:<리프 대기 id>`(예: `2:1.1`), 함께 맡기면 `<마스터 회차>:<자리 id>/<리프 대기 id>`(예: `2:build/1.1`)다. 회차나 형식이 맞지 않는 답은 리프에 보내지 않고 `-32025`의 `not_waiting`으로 거절한다. 전송 실패는 `-32603`과 `data.reason`의 `not_sent`(보내지 못함) 또는 `no_answer`(응답을 받지 못함)다. 같은 답을 다시 보내도 리프는 처음 답만 기록한다.

`task_questions` 의 원소는 `run_id`(task 실행 id)·`workspace_id`·`name`(task 이름)·`owner`·`awaiting_input` 과, 있을 때만 `workflow_run_id`·`job`(그 task 가 든 workflow 실행과 job 의 id)·`surface_id`(묻는 agent 세션)다. 마스터가 자기 머신에 맡긴 실행에는 질문한 세션의 `surface_id`를 싣고, 다른 머신에 맡긴 실행에는 싣지 않는다.

`owner` 는 `{"kind":"user"}` 또는 `{"kind":"agent","role":"review","id":"claude_s7","surface_id":7}` 모양이다. provider 질문은 사용자 몫이다. 사용자에게 넘어오면 `awaiting_input.handoff` 에 `reason`(`no_session`·`timeout`·`handed_over`), `role`, `at`(Unix 시각 밀리초), 선택 필드 `note`(오류 또는 직접 넘긴 이유)와 `by`(직접 넘긴 호출자)를 싣는다. `task_get` 에서는 `task.input_wait.handoff` 로 읽는다.

`awaiting_input` 은 `source`·`since`(열린 시각)와 다음 필드다.

- `source` 가 `node`(`human_input` task)나 `declared`(실행 중인 `run`·`agent` task 의 선언)면 `prompt`·`wait_id`·`answer_command`(답하는 CLI 한 줄)를 싣고, 있을 때만 `choices`·`deadline_ms`·`deadline_passed` 를 싣는다.
- `source` 가 `provider` 면 agent 세션이 자기 화면에서 묻는 것이다. 질문 내용과 `answer_command` 가 없고, 해당 세션에 직접 답한다.

전역 훅 조건 [`task-question`](../features/hooks/index.md#global-hook-조건)의 명령은 사용자 몫의 질문만 받는다.

#### 풀 메서드의 결과

메서드마다 성공 응답, 인자 오류(`-32602`), 도메인 오류와 그 조건이다. 요소를 받지 못한 `pool_acquire` 의 `acquired: false` 는 오류가 아니라 성공 응답이다. 값이 `null` 인 필드는 주지 않은 것으로 읽는다. 선택 필드면 생략한 것과 같고(`wait: null` 은 `false`), 필수 필드면 없는 것이라 `-32602` 다.

| 메서드 | 성공 응답 | 인자 오류 `-32602` | 도메인 오류 |
|---|---|---|---|
| `pool_acquire` | 받았으면 `{acquired: true, pool, element, owner, since_ms}`. 빈 요소가 없거나, `wait` 를 켜지 않은 요청인데 그 풀에 기다리는 요청이 있으면 `{acquired: false, pool, reason: "unavailable"}`, `wait` 로 기다리다 `timeout_ms` 가 지나면 `{acquired: false, pool, reason: "timed_out"}` | `pool` 이 없거나 풀 이름 규칙에 맞지 않는다. `wait` 가 bool 이 아니다. `owner.surface_id`·`owner.pid`·`requester.pid` 가 u32 범위의 정수가 아니거나, `timeout_ms`·`for_ms`·`started_at`(`pid` 를 함께 준 때만 읽는다)이 u64 범위의 정수가 아니다(음수·소수·문자열도 여기에 든다). `owner` 에 `surface_id` 도 `pid` 도 없다(`owner` 가 없거나 object 가 아닌 때도 같다). 그 surface 가 열려 있지 않다. 그 프로세스의 시작 시각을 읽을 수 없거나 `owner.started_at` 과 다르다 | `-32004`: 그 이름의 정의가 없다. `-32009`: 같은 `idempotency_key` 로 다시 온 요청이고 저장된 답이 `acquired: true` 인데, 그 배정이 더는 살아 있지 않다. 터미널이 같은 배정(주인과 `since_ms` 가 같다)을 아직 쥐고 있고, 그 터미널의 surface 가 닫히지 않았고, 반납하는 중이 아니며, `for_ms` 를 준 배정이면 만료 시각(`owner.expires_at_ms`)에 아직 이르지 않았을 때만 살아 있는 것으로 보고 저장된 답을 돌려준다. 다른 일이 그 요소의 주인을 바꿔 기록하는 동안 surface 가 닫히면, 반납이 아직 시작되지 않았어도 `-32009` 다. 같은 터미널이 돌려줬다가 다시 받은 것은 다른 배정이다. 저장된 답이 `acquired: false` 면 이 확인 없이 그대로 돌려준다. `-32012`: 그 밖에 요청을 처리하지 못했다(정의를 읽을 수 없음, 풀 스크립트 실패, 배정 표 파일 읽기·쓰기 실패, 요청 중단) |
| `pool_release` | `{released: true}` | `pool` 이 없거나 풀 이름 규칙에 맞지 않는다. `element` 가 없거나 빈 문자열이거나 문자열이 아니다 | `-32009`: 터미널이 쥔 요소가 아니거나 지금 반납할 수 있는 상태가 아니다. 받는 중이거나 반납 뒤 정리 중인 요소, workflow 제출을 접수하느라 임시 주인에게 옮긴 요소가 여기에 든다. 옮긴 요소는 `pool_list` 에 그 터미널의 것으로 보여도 반납할 수 없다. `-32012`: 반납을 배정 표 파일에 쓰지 못했고 요소는 그 터미널이 그대로 쥔다. 쓰는 동안 그 터미널의 surface 가 닫혔으면 쓰지 못했어도 `{released: true}` 다([배정 표와 목록의 관계 2](../dev-guide/agent-runner.md#자원-풀)) |
| `pool_list` | `{pools: [...]}`. 풀 하나의 정의나 요소 목록을 읽지 못한 것은 그 풀의 `error` 에 싣는다 | `pool` 을 줬는데 풀 이름 규칙에 맞지 않는다(`null` 은 전체 조회다) | `-32012`: 정의 폴더를 정하거나 읽을 수 없다 |
| `pool_clear_fault` | `{cleared: <푼 표시의 수>}` | `pool` 이 없거나 풀 이름 규칙에 맞지 않는다. `element` 가 빈 문자열이거나 문자열이 아니다(`null` 은 풀 전체다) | 없다 |

### 사건 피드 (`events.*`)

`events.fetch {offset, max, filter, wait_ms}`는 Event Bus를 지난 사건을 위치로 조회하며 로컬 호출만 허용한다. 서버는 소비자별 커서를 저장하지 않는다. 소비자가 위치를 보관해 매 요청에 보낸다.

| 항목 | 동작 |
|---|---|
| `filter` | 구독과 같은 문법: 정확 일치 또는 `<ns>.*` |
| `wait_ms` | 새 사건을 기다리는 시간. 기본 0은 즉시 응답이며 상한은 60초다. |
| 응답 | `{events, next_offset, epoch, truncated, skipped, ahead_of_stream, stream_end}`. 각 사건에도 자신의 `offset`이 포함된다. |
| 보관 범위 | 메모리에만 최대 1024건 또는 16 MiB까지 보관한다. 둘 중 먼저 닿은 한도를 넘으면 오래된 사건을 내보낸다. |

보관 범위보다 오래된 위치로 요청하면 `truncated: true`와 건너뛴 수 `skipped`를 반환한다. 서버가 재시작하면 `epoch`이 바뀌므로 이전 인스턴스에서 받은 위치와 구별할 수 있다.

요청 위치가 현재 끝인 `stream_end`보다 뒤에 있으면 `ahead_of_stream: true`를 반환한다. 이때 `next_offset`은 요청 위치 그대로이며, `wait_ms`를 지정했다면 기다린 뒤 응답한다. 나머지 응답 필드는 이 표시가 추가되기 전과 같다([Event Bus 1.0 카탈로그](event-catalog.md)).

CLI는 `tasty events fetch`와 `tasty events follow`다. `follow`는 다시 연결할 때 `--epoch`으로 인스턴스를 구별한다. 연결이 끊기면 재연결에 쓸 인자를 출력하며, `--reconnect`를 지정하면 자동으로 다시 연결한다. 키 목록과 등급은 [event-catalog](event-catalog.md)를 참고한다.

### 휴먼 핸드오프 (`approval.*`)
`request,respond,await,cancel,get,list,history,summary.{set,get}`. `request` 의 metadata `kind` 에 host 전용 값 `capability_elevation` 을 주면 `-32602`(`invalid_request: …`)로 거절한다. host 가 발행한 권한 상승 요청에 agent·plugin 이 `respond`·`cancel` 하면 `-32019`(`user_response_required`)로 거절한다. [human-handoff](../features/human-handoff/index.md).

### 텔레메트리 (`telemetry.*`)
`record,record_batch,summary,timeseries,top` · `cap.{set,list,remove,status,reset}` · `anomaly.list` · `session_summary`. [telemetry](../features/telemetry/index.md).

### 세션 / attach

로컬 운영자는 `attach.list.workspaces[]`의 `workspace_id`와 `granted_seq`로 `attach.workspace_control {workspace_id,granted_seq,shared}`을 호출한다. `shared`는 필수 불리언이다. 현재 점유에만 적용되며 연결이 끝나면 폐기한다. 오래된 번호에는 -32020을 반환한다. 설정 `[remote_attach] allow_local_layout`이 켜져 있으면 새 점유는 `shared: true`로 시작한다. 터미널 입력과 문서 내용 변경 권한은 계속 점유자에게 있다.

`attach.list.soft_surfaces[]`의 개별 표시를 로컬에서 해제하려면 `attach.release_marker {surface_id,granted_seq}`를 사용한다. 일치하는 개별 표시만 지우고 부모·자식 관계와 워크스페이스 점유는 유지한다. 번호가 다르면 `released: false`다.

`attach.occupy_workspace {workspace_id}`는 로컬 워크스페이스와 하위 화면을 soft 점유한다. 같은 주체가 다시 요청하면 같은 granted_seq를 반환한다. 다른 점유가 있으면 -32020으로 거절한다. `attach.release_workspace {workspace_id}`는 점유자 또는 로컬 사용자가 표시를 해제한다. 인증된 에이전트는 SurfaceWrite 권한이 필요하다. `attach.list`의 soft_workspaces에는 workspace_id, owner, granted_seq가 있다. 로컬 호출의 자기 신고 agent ID는 점유자 식별에 사용하지 않는다.

`session.{issue,revoke,list}` · `attach.{acquire,release,force_detach,force_detach_workspace,into_gui,list}`. `attach.into_gui` 는 GUI 전용이며 헤드리스는 접수하지 않고 `-32017` 로 거절한다. `attach.force_detach {surface_id}` · `attach.force_detach_workspace {workspace_id}` 는 GUI 강제 끊기와 같은 경로로 점유를 풀고 `{force_detached, surface_id|workspace_id, holder, notified}` 로 답한다(헤드리스도 같다). workspace 점유의 멤버 surface 는 그 workspace 점유 전체를 풀고 `workspace_id` 를 싣는다. `notified: true` 는 `force_detached` 통지를 holder 연결의 송신 큐에 넣었다는 뜻이다(전달 보장은 아니다. 앞선 쓰기가 실패하거나 기한에 걸리면 통지는 쓰이지 않는다). 통지를 처리한 holder 의 client 는 재연결하지 않는다. `notified: false` 는 점유가 없었거나(닫을 연결도 없다), holder 연결이 이미 없었거나, 큐가 차서 통지를 넣지 못했다는 뜻이다. 큐가 찬 연결은 서버가 닫는다(쓰는 중인 프레임이 있으면 그 쓰기가 끝나거나 기한에 걸린 뒤). 통지를 받지 못한 holder 는 연결 끊김처럼 다시 붙을 수 있다. CLI 는 `tasty remote detach --workspace|--surface|--all`([force-detach](../dev-guide/attach-behavior.md#force-detach)). 연결되지 않은 저장된 원격 행을 쓰는 요청(입력·원본 읽기·구조 변경·`terminal.spawn` 등)은 그 행을 연결한 뒤 실행하며, 연결하지 못하면 `-32000` 과 `data.reason`(`window_parked`·`connect_timeout`·`user_disconnected`·`server_detached`(원격 Tasty 가 강제로 끊은 행과 그 표지로 막힌 같은 대상의 행)·`busy`(연결을 기다리는 요청이 상한에 찼다)·`remote_workspace_missing`·연결 실패 이유)으로 답한다([저장된 원격 행을 쓰는 요청](../features/remote-attach/index.md#저장된-원격-행을-쓰는-요청)). 사용자가 끊은 행(`user_disconnected`)은 아래 `remote.connect` 로만 다시 붙는다. attach 는 [remote-attach](../features/remote-attach/index.md), 신원 토큰은 [capability-elevation](../features/capability-elevation/index.md).

### 기타 호스트
- 알림: `notification.{list,create}` — [notifications](../features/notifications/index.md)
- 훅: `hook.{set,list,unset}` · `global_hook.{set,list,unset}` · `surface.fire_hook`
- 웹훅(인바운드 HTTP): `webhook.{register,list,info,unregister,sweep,config}` (`register`만 plugin 과 `network` 권한을 가진 Agent 도 허용, 나머지는 local-only) — [webhook](../features/webhook/index.md)
- 메시지 패싱: `message.{send,read,count,clear}`
- 파일 핸들러: `file_handler.{reload,detectors,dispatch}` — `detectors` 는 finalize 된 detector 와 출처별 contribution 조회(local-only, 읽기 전용). `dispatch` 응답은 접수(`accepted`, `run`)이고 최종 결과는 `run.result {run}` 으로 조회한다 — [file-handler](../features/file-handler/index.md#접수-뒤-최종-결과)
- 원격 조회·연결은 `remote.workspaces {profile}`, `remote.attach {profile, remote_workspace}`로 요청한다. `ssh`는 허용하지 않는다. 직접 포트 연결인 `attach.into_gui`는 debug 전용이다.
- 요청 결과: `run.result {run}` — `file_handler.dispatch`·`markdown.navigate`·`attach.into_gui`·기존 워크스페이스 `remote.attach`·`remote.connect` 접수의 진행·최종 결과(`state`: `running`/`succeeded`/`failed`/`cancelled`/`unknown`, `result` 영어 한 줄. `unknown`은 mirror 대상 요청을 보낸 뒤 원격 결과 전에 연결이 끝난 경우). plugin 도 권한 토큰 없이 부를 수 있고 자기가 시작한 run 만 읽는다 — [file-handler](../features/file-handler/index.md#접수-뒤-최종-결과)
- 훅 핸들러: `hook_handler.{list,get,upsert,remove,reload,dispatch,result}` (local-only) — 훅/웹훅 공유 핸들러 레지스트리 조회(비활성 포함)·단건 조회(action 본문 포함)·user 핸들러 제자리 수정/제거·user config(`~/.tasty/hook-handlers.toml`) 재로드·id로 수동 실행(IpcSequence/ShellCommand). `get` 의 `action` 과 `upsert` 의 `action` 은 같은 모양이라 왕복한다. upsert/remove 는 성공 시 user config 를 즉시 atomic write 하고, 쓰기에 실패하면 성공으로 보고하지 않는다. dispatch 응답은 접수(`accepted`, `run`)이고 최종 결과는 `result {run}` 으로 조회한다(`state`: `succeeded`/`partial`/`failed`/`unknown`). 실행기 대기열이 찼으면 접수 전에 `-32603`으로 거절한다 — [hooks](../features/hooks/index.md#수동-dispatch의-최종-결과), [셸 명령 실행 상한](../features/hooks/index.md#셸-명령-실행-상한)
- 완료 판정 전략: `completion_strategy.list` (local-only) — `agent.task_create` 의 `Custom.poll` 이름 참조가 가리키는 완료 판정 전략 레지스트리 조회(비활성 포함). reload/dispatch 대응물 없음(판정 함수이지 실행할 작업이 아님) — [agent-runner](../dev-guide/agent-runner.md)
- 이미지: `image.{save,export_png,next,prev,paste,reload,list}`(열기는 아래 `surface.file.open {kind: "image"}`) — [image plugin](../surfaces/image/index.md)
- 저장된 원격 행 연결: `remote.connect {workspace_id}` → `{attaching, workspace_id, run}` — 저장된 원격 행(로컬 workspace id)을 명시적으로 연결한다. 사용자가 끊은 행, 서버가 강제로 끊은 행, 다른 client 의 점유로 거절된 행도 그 표지를 지우고 붙는다. 이미 연결된 행이면 연결을 시작하지 않아 표지를 지우지 않고 `attaching: false` 와 성공으로 끝난 `run`, 연결 중인 행이면 그 시도에 합류한 `run` 을 준다. 그 시도가 직전 연결을 자동 요청으로 잇는 연결을 이미 보내는 단계면 새 명시적 시도로 바꾸고(재연결 중인 행은 새 재연결 구간을 시작한다) `run` 은 새 시도의 결과를 받는다. 결과는 `run.result` 로 읽는다. 준비된 연결이 설치되기 전에 서버가 강제로 끊었고 그 끊김이 출력 회차의 관측 때 이미 확정돼 있으면 그 `run` 과 합류한 `run` 은 `failed` 로 끝나고, `result` 는 그 행을 쓰는 요청의 `server_detached` 거절과 같은 문장(`the remote Tasty force-detached this remote workspace; connect it with remote.connect (tasty remote connect --workspace <id>) or from the remote workspace row`)이다. 관측 뒤에 확정된 끊김은 이 실패로 끝내지 않고 그 회차의 평소 설치 판정을 받는다. 실제로 설치되면 `run` 은 성공으로 끝나고 다음 회차에 행이 강제 끊김으로 멈춘다. 그 판정이 버리거나 실패로 끝낸 시도는 그 결과로 끝나고, 미룬 시도는 유효한 동안 남고, 강제 끊김이 확정되고 그 연결의 준비 결과가 거둬진 뒤의 관측에서 위의 실패로 끝난다. 시도가 그 전에 취소되거나 버려지거나 실패로 끝나지 않으면, 준비 결과가 아직 거둬지지 않은 회차는 다시 미룬다. 바로 거절하는 경우는 `-32000` 과 `data.reason`(`not_a_saved_row`(로컬 workspace·에이전트 mirror·없는 id)·`remote_workspace_missing`·`window_parked`)이다. 목록 조회(`remote.workspaces`·`remote.refusals`)는 행을 연결하지 않는다. 포커스는 옮기지 않는다. GUI 전용, 멱등 분류 Idempotent — [저장된 원격 행을 쓰는 요청](../features/remote-attach/index.md#저장된-원격-행을-쓰는-요청)
- 네트워크 노드: `network.{role_get,role_set,labels_get,labels_set,labels_refresh,configure,configure_status,show,exclude_list,exclude_add,exclude_remove,membership,membership_leave,pending,pending_run_local,handed_over,record_add,reject_list,reject_add,reject_remove,decline_new_get,decline_new_set,profile_changed}` (local-only) — [network-nodes](../features/network-nodes/index.md). `role_get` → `{role}`, `role_set {role: "master"|"hub"|"leaf"}` → `{role}`, `labels_get` → `{labels}`, `labels_set {labels: [..]}` → `{labels}`(목록 전체를 바꾼다). `configure {timeout_ms?, max_response_bytes?, under?}`는 마스터에서만 받고(`max_response_bytes`는 65536~1048576, 기본 1048576. `under`는 아래만 다시 구성할 "연결됨" 노드의 기기 ID) 구성을 시작해 `{config_id, state: "running"}`으로 답한다. `configure_status {config_id?}`는 진행 중이면 같은 모양, 끝났으면 `{config_id, state: "completed"|"failed", reason, elapsed_ms, nodes, links, membership}`다(`membership`은 성공한 구성에서 노드마다의 해제와 구성 적용 결과 `{released: [{device_id, result}], applied: [{device_id, result}]}`이고 그 밖에는 `null`). `labels_refresh {device_id?}`는 마스터에서만 받고 "연결됨" 노드(준 노드 하나나 전부)에 라벨을 다시 묻기 시작해 `{config_id, state: "running"}`으로 답한다. 끝난 상태는 `configure_status`로 읽고 `{config_id, state, reason, nodes: [{device_id, labels}|{device_id, error}]}`다. `membership` → `{membership}`(이 머신의 소속 `{master, parent, depth, config_id, below}`, 속해 있지 않으면 `null`). `pending` → `{items, last_pulled_at_ms, pulling, received}`(이 노드의 "위로 올릴 목록". `items`의 항목은 `{origin, seq, slot, kind, body, state: "not_asked"|"not_taken", sent}`이고 넘긴 제출의 `kind`는 `"submission"`, `body`는 `{key, workflow, inputs}`다. 넘긴 제출에 대한 질의는 `"workflow_query"`에 `{key}`, 로컬 실행의 기록은 `"local_run"`에 `{key, workflow, inputs, recorded_at_ms, run}`이다. CLI는 제출 항목과 로컬 실행 기록의 정의와 입력, 결과를 빼고 `name`·`request_key`를 항목에 바로 보인다. `pulling`은 이 노드가 당기는 하위마다의 주기 통신 상태, `received`는 마스터의 받은 항목 `{waiting, handled}`이고 마스터가 아니면 `null`). `pending_run_local {seq, origin?}`, `handed_over {seq?}`, `record_add {run_id}`는 [넘긴 제출의 조회와 로컬 실행](#넘긴-제출의-조회와-로컬-실행)에 있다. `show {failed?}`는 마스터의 저장된 그래프 `{config, nodes, links, poll}`다(`poll`은 하위마다의 주기 통신 상태 `{device_id, last_pulled_at_ms, failures, opens, error, status}`이고 실패한 구성의 지도에는 없다. `status`의 필드는 [주기 통신의 모양](#주기-통신의-모양)에 있다. `failed: true`는 마지막으로 실패한 구성의 지도이고 없으면 `null`, 구성을 한 번도 하지 않았으면 `config`가 `null`이고 마스터 자신만 있다). `exclude_list` → `{exclude}`, `exclude_add {device_id}`·`exclude_remove {device_id}` → `{exclude}`(마스터의 제외 목록, 기기 ID는 소문자 16진수 64자. `exclude_add`·`exclude_remove`는 마스터에서만 받는다). `reject_list` → `{reject_masters}`, `reject_add {device_id}`·`reject_remove {device_id}` → `{reject_masters}`(이 머신이 편입을 거부하는 마스터의 기기 ID. 지금의 마스터를 넣으면 소속을 벗는다). `decline_new_get` → `{decline_new}`, `decline_new_set {decline_new: bool}` → `{decline_new}`([임시 거부](../features/network-nodes/index.md#임시-거부). `true`인 동안 네트워크의 새 작업을 접수하지 않는다. 켤 때는 접수를 정하던 제출 가운데 아직 시작하지 않은 것을 거두고, 그런 제출이 남지 않은 뒤에 답한다. 답은 기다림이 끝난 순간의 상태다. 저장하지 않으므로 시작할 때는 `false`다). `membership_leave` → `{left: true, master, below}`(소속을 지우고 흐름상 하위에 해제를 보낸 결과. `below`의 항목은 `{device_id, delivered, answer}`이거나 전하지 못해 적어 둔 `{device_id, delivered: false, kept: true, detail}`)이고 소속이 없으면 `{left: false, reason: "no_membership"}`다. `profile_changed {name}` → `{name}`(이 프로그램 밖에서 고친 접속 프로필의 이름을 알린다. 마스터와 소속이 있는 허브는 그 프로필을 쓰는 머신의 연결을 한 번 열어 기기 ID를 확인하고, 그 결과를 기다리지 않고 답한다. `tasty tool remote-profile`이 프로필을 저장한 뒤 부른다). 구성의 해제 결과는 `released`·`not_released`·`kept`·`undelivered`다. 받지 않은 요청은 `-32026`과 `data.reason`이다. `system.info`는 `device_id`(기기 키를 쓸 수 없으면 `null`)·`network_role`·`network_labels`를 싣는다
- 원격 연결 프로필: `remote.profile.{list,get,add,detect,remove,list_local,import}`(`list_local`=로컬 `~/.ssh/config` alias 열거·읽기 전용, `import`=그 alias 를 ssh 프로필로 등록·셸 감지 없음)(구 `tool.ssh.*`/`ssh.profile.*`는 alias로 한시 호환) — [remote-profiles](../features/remote-profiles/index.md)
- webview: `webview.set_url {surface_id, url, label?, explicit_reload?}` — GUI 호스트가 소유 플러그인에 돌려주는 `surface_shown: true`는 [표시 사건](event-catalog.md) 지원을 뜻한다. 이 값이 없을 때는 사건을 기다리지 않는다. `url`이 `http(s)://`·`file://`이면 그 주소를, 아니면 raw HTML로 싣는다. `label`은 WebView가 숨겨졌을 때 host chrome이 보일 이름이며, 빼면 지운다. label이 없으면 chrome은 탐색 가능한 URL만 보이고 raw HTML은 보이지 않는다 — [html plugin](../surfaces/html/index.md#상태별-시각). 선택 인자 `explicit_reload`(bool, 생략·`null`·`false`는 일반 요청, 그 밖의 값은 invalid params)는 명시적 새로고침의 요청임을 알린다. 보낸 `url`이 GUI가 그 surface에 마지막으로 실은 HTML 본문과 같으면 native WebView를 새로 만들어 그 본문을 다시 싣는다. 주소 요청, 원문 entry 주소를 싣는 attach html viewer mirror 문서, HTTP 세션 문서는 대상이 아니다. attach markdown mirror처럼 plugin이 본문을 보내는 문서는 대상이다. 뒤에 온 일반 요청이 앞선 명시적 요청을 대신한다. 응답 `ok`는 접수이며 로드와 재생성은 다음 동기화에서 한다. 같은 명시적 요청을 다시 보내면 view가 다시 만들어질 수 있으나 보이는 본문은 같다(멱등 분류 Idempotent). 헤드리스는 요청 URL만 기록한다. 구 서버는 이 인자를 무시하고 성공으로 답한다. 지원하지 않는 호스트에서 대체 동작이 필요하면 플러그인은 `ipc.webview-explicit-reload` capability를 먼저 확인한다. 인자를 무시해도 기존 동작이면 충분한 플러그인은 조회 없이 보낼 수 있다 — [WebView 탐색 상태](../design/systems/webview.md#탐색-상태와-실행-소유)
- `webview.post_message {surface_id, data}`는 플러그인 전용이다. `data`에는 null을 포함한 JSON 값을 보낸다. 대상은 소유 플러그인이 직접 실은 현재 최상위 문서이며 스크립트를 허용해야 한다. `window.addEventListener("tasty:message", e => render(e.detail))`로 받는다. `{"ok":true}`는 비동기 실행 접수를 의미한다. 탐색·종료·실행 오류로 전달되지 않을 수 있다. 외부 호출은 -32016, 인자 오류는 -32602, 소유권·스크립트·준비·용량 조건 위반은 -32000이다. [전달 조건과 상한](../design/systems/webview.md#페이지-메시지)
- `webview.set_script {surface_id, name, source}`는 소유 플러그인 전용이다(`surface.write`, Idempotent). 문자열을 등록·교체하면 `{url, bytes}`, 명시적으로 `null`을 보내면 `{removed}`를 받는다. 등록이 없으면 `removed`는 false다. 이름·필수 인자·타입 오류는 -32602, 대상·소유권·한도 위반과 미지원은 -32000, 외부 호출은 -32016이다. Windows GUI에서만 지원하며 호출 오류 시 기존 인라인 HTML을 사용한다. [대상과 한도, 수명](../design/systems/webview.md#플러그인-스크립트-등록)
- webview: `webview.set_zoom {surface_id, zoom}` — plugin 전용(CLI·네트워크 IPC 호출자는 plugin 전용 오류 `-32016`을 받는다 — [api-conventions](../dev-guide/api-conventions.md), 권한 `surface.write`). 호출한 plugin 이 소유한 WebView surface 의 실행 중 배율(%)을 정한다. 대상 kind 가 지금 등록된 정의에서 WebView 렌더링이 아니거나 호출 plugin 이 소유자가 아니면 거절한다. `zoom` 은 생략할 수 없고, 수치면 WebView 배율 범위로 잘라 기록하며 `null` 이면 놓아 설정 값으로 돌아간다. 값은 설정 파일·snapshot 에 쓰지 않고 그 surface 객체가 없어지면 함께 없어진다. 응답 `{zoom}` 은 기록한 요청값이고 적용은 다음 동기화에서 한다(적용 결과가 아니다). 헤드리스도 같은 확인·응답으로 기록한다 — [WebView 설정 출처](../design/systems/webview.md#설정-출처--kind-를-등록한-plugin)
- 파일 열기 `surface.file.open {kind, surface_id, path, file_base?}`는 기존 화면 ID를 유지하면서 지정한 종류로 화면을 바꾼다. 필수 파일 경로 필드를 `file`로 등록했거나 문서 원문 미러를 선언한 종류를 받는다. 로컬 상대 경로의 기준 폴더는 CLI가 보낸다. 원격에서는 원격 경로를 사용한다. 응답은 `{ok, surface_id, path}`다.
- 파일 목록 `surface.file.list {kind}`는 모든 창에서 같은 종류의 파일 경로가 있는 화면을 모아 `{entries: [{surface_id, path}]}`로 돌려준다. 파일 열기와 목록은 GUI에서 지원한다.
- html 스크립트·원격 콘텐츠 상태: `surface.script_gate {surface_id}` — html surface의 현재 문서 감지 결과·지문·허용 기록·배너 단계와 표지를 읽는다. `remote` 객체는 원격 콘텐츠 차단 상태다: `global`(전역 설정)·`supported`(문서 단위 허용을 받는 view인지, mirror·HTTP view는 `false`)·`view`(`local`·`mirror`·`http`)·`refs`·`remote_scripts`(정적 감지)·`observed`(OS가 하위 리소스 차단을 알림)·`allowance`·`allowed`·`effective`(원격이 실제로 열려 있는지. 로컬 문서는 전역 또는 이 문서 허용, mirror는 늘 `false`, HTTP view는 전역 설정)·`marker`(`blocked`·`allowed`·`null`)·`banner`(단계와 표지). 조회는 배너를 띄우거나 사용자 열람으로 기록하지 않는다. html이 아닌 surface는 거절하며 헤드리스 빌드에서는 `-32017`이다 — [html plugin](../surfaces/html/index.md)
- html 스크립트 허용: `surface.script_gate_allow {surface_id, url?, fingerprint?}` → `{surface_id, result, reload, document}` — 에이전트가 현재 문서의 스크립트를 배너 버튼과 같은 기록·재로드로 허용한다. `result`는 `allowed`·`already_allowed`이고 포커스·선택·활성 탭은 바꾸지 않는다. `url`·`fingerprint`(조회 응답 값)가 현재 문서와 다르면 거절한다. 거절은 `-32022`와 `error.data.reason`(`document_changed`·`loading`·`no_document`·`no_fingerprint`)이다. html이 아닌 surface는 invalid params, 헤드리스 빌드에서는 `-32017`이다. 권한 `surface.write`, 멱등 분류 Mutate — [html plugin](../surfaces/html/index.md)
- html 원격 콘텐츠 허용: `surface.html_remote_allow {surface_id, url?, fingerprint?}` → `{surface_id, result, reload, document}` — 에이전트가 현재 문서에 원격 콘텐츠를 원격 안내 버튼과 같은 기록·재로드로 허용한다. 허용은 그 문서(URL·지문)에만 묶이고 스크립트 허용과 따로 기록한다. `result`·`url`·`fingerprint`의 의미와 포커스·선택·활성 탭·안내 표지를 바꾸지 않는 점은 스크립트 허용과 같다. 거절은 `-32022`와 `error.data.reason`(`unsupported_view`·`globally_allowed`·`document_changed`·`loading`·`no_document`·`no_fingerprint`)이다. `unsupported_view`는 mirror·HTTP view라 이 허용이 차단에 영향을 주지 않는 경우, `globally_allowed`는 전역 설정이 이미 원격을 허용하는 경우다. html이 아닌 surface는 invalid params, 헤드리스 빌드에서는 `-32017`이다. 권한 `surface.write`, 멱등 분류 Mutate — [html plugin](../surfaces/html/index.md)
- html 문서 주소: `surface.html_nav {surface_id}` — html surface가 보여 주는 문서의 commit 주소(`url`, 리다이렉트 뒤 최종 주소와 `#fragment` 포함, 로드 중·실패 뒤에는 이전 주소), 호스트가 넣은 주소(`requested_url`), 탐색 상태(`nav_state`), 뒤로·앞으로 이동 가능 여부(`can_go_back`·`can_go_forward`)를 읽는다. html이 아닌 surface는 거절하며 헤드리스 빌드에서는 `-32017`이다 — [html plugin](../surfaces/html/index.md).
- html 히스토리 이동: `surface.html_back {surface_id}` · `surface.html_forward {surface_id}` · `surface.html_reload {surface_id}` → `{surface_id, queued}` — 에이전트용 뒤로·앞으로·새로고침. 대상 창의 큐에 넣고 다음 redraw에서 호스트 출처 로드로 실행하므로 스크립트 배너는 사용자가 그 surface를 선택할 때까지 보류된다. 포커스·선택은 바꾸지 않는다. 대상 확인을 통과하면 항상 `queued: true`다. 갈 곳이 없으면(히스토리 처음·끝, 문서 없는 새로고침) 적용할 때 판정해 아무것도 하지 않으므로 결과는 `surface.html_nav`로 확인한다. html이 아닌 surface·없는 surface·mirror workspace의 html leaf는 거절하고 원격으로 전달하지 않으며, 헤드리스 빌드에서는 `-32017`이다. 권한 `surface.write`, 멱등 분류 Mutate — [html plugin](../surfaces/html/index.md).
- 스크린샷: `ui.screenshot {path, surface_id?, window_id?}` (local-only, focus 독립 — 대상을 ID 로 지정) — [screenshot-methods](../ai-verification/screenshot-methods.md)

### 시스템 상태와 요청 압력

`system.info`는 시스템 정보를, `system.pressure`는 요청 압력을 반환한다. `system.pressure`는 local-only다.

응답은 `queue_before_gate` · `handler_after_gate` · `plugin_round_trip` · `db` · `connections` · `db_pragmas` · `stream_push` · `queue_admission` · `queue_dispatch` · `keyed_requests` · `slow_requests` · `gate_refusals` · `memory_writer` · `state_writer` · `state_db` · `state_snapshots` · `file_writer` · `file_writes` · `file_snapshots` · `file_commands` · `file_operations` · `webhook_registry`([webhook](../features/webhook/index.md)) · `journal` 항목이며 각각 세는 대상이 다르다.

- **큐 대기(`queue_before_gate`)**: 권한 검사 전에 기록하므로 뒤에 거부될 요청도 센다. `waits`는 대기를 기록한 명령 수로 `wait_us_mean` 의 분모이며 `wait_us_hist.counts` 의 합과 같다. `commands` 는 회차가 끝날 때 오르므로 조회 순간에는 아직 도는 회차만큼 `waits` 보다 작다 — [IPC 서버](../architecture/ipc-server.md).

- **실행한 핸들러(`handler_after_gate`)**: 게이트를 통과해 실행된 요청만 센다.

- **plugin 응답(`plugin_round_trip`)**: host→plugin 요청 중 **응답이 실제로 매칭된 것만** 센다(취소·만료된 것은 끝점이 없어 못 잰다).

- **저장소(`db`)**: `MemoryStore` 의 트랜잭션 commit 과 WAL checkpoint 지연이고, commit 은 **성공한 것만** 센다(거부는 롤백이라 남긴 것이 없다) — checkpoint 는 다른 커넥션과 경합해 못 끝낸 횟수를 `checkpoints_busy` 로 따로 센다. `writes_per_commit`(`le` 구간 상한 · `counts`)은 commit 하나에 확정된 쓰기 수의 분포이고, VACUUM 은 `vacuums` · `vacuum_us_sum` 으로 commit 과 따로 센다([텔레메트리](../features/telemetry/index.md#db-지연)).

- **TCP 연결(`connections`)**: 이 포트에 붙은 TCP 연결 전부를 세고(요청을 안 보내는 attach·mesh 스트림 포함), 누계·순간값 중 `live` 만 내려가는 순간값이며(평균 `accept_wait_bound_us_mean` 은 파생값이라 내려갈 수 있다) `limit` 은 서버가 집행하는 동시 연결 상한, `refused_saturated` 는 그 상한에 걸려 **요청이 되기도 전에** 거절된 연결의 누계다(그래서 `ipc_calls` 에 안 남는다).
  이 항목의 유일한 시간 `accept_wait_bound_us_sum` · `_max` · `_mean`(기록 수 `accept_waits` = `accepted + refused_saturated`)은 연결이 OS 의 accept 큐에서 기다렸을 수 있는 시간의 **상한**이다 — accept 루프가 큐를 마지막으로 비어 있다고 본 뒤 지난 시간이고, 루프가 빈 큐에서 100 ms 자므로 호출마다 연결을 여는 client 에게는 그만큼까지가 되며 다른 어느 항목에도 안 잡힌다([IPC 서버](../architecture/ipc-server.md)).

- **저장 실행기(`memory_writer`)**: memory.db 전담 writer 의 누계다 — `admitted` · `rejected_saturated` · `rejected_closed`, 묶음 수 `batches` 와 요청 합 `batch_requests` · `batch_size_max` · 분포 `batch_sizes`(`le` · `counts`), `superseded` · `retries` · `flushes`, 지금 잡힌 `held_items` · `held_bytes` 와 최댓값 `peak_items` · `peak_bytes`. writer 가 없는 구성이면 `null` 이다([저장 실행기](../design/systems/storage-contract.md#저장-실행기)).
- **공통 writer 추가 관측**: `memory_writer`·`state_writer`·`file_writer`는 `admitted_bytes`·`batch_bytes`·`batch_bytes_max`, `batch_wait`·`batch_execution`·`executor_execution`(`samples`·`sum_us`·`max_us`·`le_us`·`counts`), `completed_ok`·`completed_rejected`·`completed_failed`·`completed_unknown`·`completed_lost`, `queued_items`·`queued_bytes`, `pending_items`·`pending_bytes`·`oldest_pending_age_us`를 같은 형식으로 싣는다. 마지막 나이는 미완료 요청이 없으면 null이고, 완료했지만 읽지 않은 결과는 pending에서 제외하되 held 예산에 남긴다. 시간 구간과 표본·재시도·대체·읽기·물리 commit의 차이는 [저장 실행기 관측](../design/systems/storage-contract.md#저장-실행기-관측)을 따른다.

- **Journal(`journal`)**: GUI·헤드리스가 공유하는 journal worker의 비소비 캐시다. worker 없는 시험 구성은 `null`, Store가 아직 열리지 않았으면 `store: null`이다. 접수·대기·실행 중 Work 단계 수, 입력 바이트 추정치, 고정 시간 분포, 실제 SQL physical/structural commit·논리 요청 수를 구분한다. `dirty_age_us`와 SQLite busy 재시도 수는 관측 불가라 `null`이며 `unpublished_age_us`는 durable 이후 ACK 대기 구간이다. 조회는 DB I/O·executor 잠금 없이 동작한다([단위·실패·분포 계약](../architecture/journal-metrics.md)).

- **state.db 저장 실행기(`state_writer` · `state_db`)**: `state_writer` 는 GUI 의 state.db writer(최근 파일·튜토리얼 진행) 누계로 `memory_writer` 와 같은 필드를 싣는다. `state_db` 는 그 writer 가 성공한 commit 의 `commits` · `commit_us_sum` · `commit_us_max` · `commit_us_mean` 과 `writes_per_commit`(`le` · `counts`)이다. 부팅의 첫 읽기는 세지 않는다. 헤드리스와 state.db 를 열지 못한 실행은 둘 다 `null` 이다([state.db 실행기](../design/systems/storage-contract.md#statedb-실행기)).

- **최근 목록 snapshot(`state_snapshots.recent_files`)**: state writer가 구성된 GUI에서 캐시 전체의 `dirty`·`dirty_age_us`를 읽는다. 첫 표시 변경부터 모든 종류의 최신 표시 revision이 확정될 때까지 연속된 마이크로초이며 새 변경·실패·결과 불명·접수 거절·오래된 성공으로 초기화하지 않는다. 대기 요청이 없어도 미저장 변경의 나이는 유지된다. 조회는 receipt를 수거하지 않는다. headless·state writer 미구성은 null이다([state.db 실행기](../design/systems/storage-contract.md#statedb-실행기)).

- **파일 실행기(`file_writer` · `file_writes` · `file_commands`)**: `file_writer`는 snapshot과 ordered command의 공용 writer 통계다. `file_writes`는 설정·snapshot backend의 replaced/failed/unknown이며 복합 명령을 한 번의 파일 교체로 세지 않는다. `file_commands.presets`는 accepted/rejected/completed/unknown/pending이고 completed에는 알려진 저장소 오류도 포함된다. 원 파일 명령의 완료와 물리 교체 건수는 다르다([파일 실행기](../design/systems/storage-contract.md#파일-실행기)).

- **물리 파일 작업(`file_operations`)**: 실제 file worker 범위에서 공용 helper를 호출한 replace/delete의 attempts/succeeded/failed/unknown, duration, 고정 오류 분류다. replace의 payload_bytes/published_bytes는 제출/성공 게시 바이트 합이며 삭제 바이트는 null이다. helper 전에 거절된 읽기·파싱 실패는 교체 시도가 아니다. executed_commands의 알려진 성공/실패/불명/partial은 backend 분류이며, 불투명한 반환값은 unclassified다. writer가 없으면 전체가 null이다. 부팅 load·CLI나 공용 helper 밖 작업은 포함하지 않는다([계측 경계](../design/systems/storage-contract.md#file-worker의-물리-파일-작업-계측)).

- **파일 snapshot(`file_snapshots`)**: GUI·headless의 settings/file_handlers/hook_handlers 및 GUI의 explorer_favorites/port_favorites마다 visible/committed/pending/dirty/dirty_age_us를 제공한다. settings는 SettingsSaves가 소유한 메모리 적용·저장 확정 상태다. 구성되지 않은 registry는 null이다. dirty는 visible > committed이며 age는 첫 미확정 변경부터 최신 표시 revision이 확정될 때까지 연속된 마이크로초다. 실패·결과 불명·새 변경·오래된 성공은 시간을 초기화하지 않고, 최신 성공 수거 뒤 null이 된다. pending=0인 저장 실패도 dirty가 유지된다. 조회는 receipt를 소비하지 않는다([저장 계약](../design/systems/storage-contract.md)).

- **저장소 초기 설정(`db_pragmas`)**: **누계가 아니라 열 때 한 번 되읽은 설정**이다 — `memory_db` · `state_db` 마다 `in_memory` · `degraded` 와 pragma 별 `requested` · `effective` · `took` · `error` 를 싣고(열리지 않은 DB 는 `null`, 헤드리스의 `state_db` 는 늘 `null`), `degraded` 는 오류가 아니라 열린 채로 쓰이는 상태다([저장 계약과 writer 명부](../design/systems/storage-contract.md)). `memory_db` 에는 `init_failure`(파일을 못 열어 in-memory 대체로 떴으면 `{cause, error}`, 아니면 `null` — 대체면 `degraded` 도 `true`, [저장 계약과 writer 명부](../design/systems/storage-contract.md))가 더 있다.

- **스트림 전송(`stream_push`)**: 서버가 attach·mesh 스트림으로 보낸 프레임을 센다. `frames_dropped`(연결이 살아 있는데 큐가 차서 버린 프레임 누계) · `clients_lagged_out`(연속 drop 한도로 끊은 연결 누계)는 안 내려가며 `backlog`(지금 살아 있는 연결들의 큐에 쌓여 아직 안 쓰인 프레임 수의 합)만 내려가고, `sink_capacity` 는 연결 하나의 큐 상한이다([Attach 메커니즘](../dev-guide/attach-behavior.md)).

- **명령 큐 입장(`queue_admission`)**: 지금 큐에 든 `queued_bytes` · `queued_commands` · `queued_injected`(내려간다) · `peak_bytes` · 상한에 걸려 **큐에 들어가지도 못한** 요청의 누계 `refused_bytes` · `refused_depth` · 집행하는 상한 `limit_bytes` · `limit_injected_depth` 를 싣고, IPC 서버가 없는 조립이면 `null` 이다([IPC 서버](../architecture/ipc-server.md)).

- **명령 실행(`queue_dispatch`)**: 큐에서 **꺼낸** 쪽이다 — `rounds` · `rounds_stopped_by_count` · `rounds_stopped_by_time` · `expired_before_run`(큐에서 기한이 지나 실행하지 않은 명령 — 소켓 요청은 `-32067` 로 답한 것이고, 호스트 주입 명령도 센다. 주입 명령은 `-32067` 로 답해지지 않고 호출자 스레드에서 `InjectError::Expired` 로 끝난다 — [IPC 서버](../architecture/ipc-server.md)) · `started` · `in_flight`(실행을 시작했고 명령 처리 또는 응답 대기가 끝나지 않은 요청, 내려간다) · `in_flight_max`([IPC 서버](../architecture/ipc-server.md)).

- **멱등 키 요청(`keyed_requests`)**: **멱등 키를 실은 요청만** 판정마다 센다 — `executed` · `replayed` · `conflicted` · `discarded` · `in_flight`(진행 중인 같은 요청에 합류, `queue_dispatch.in_flight` 와 다르다)([IPC 서버](../architecture/ipc-server.md)). 세 항목의 분할 근거는 [IPC 서버](../architecture/ipc-server.md).

- **느린 요청(`slow_requests`)**: 느린 요청을 개별 기록한다.
  큐 대기 · 호스트 처리 · plugin 대기의 합이 `threshold_us`(100 ms) 이상인 요청만 메모리 안 고정 용량 링(`capacity` 32)에 한 줄씩 싣는다.
  줄은 `request_seq`(호스트가 요청마다 매기는 프로세스 전역 번호 — JSON-RPC `id` 도 Event Bus `trace_id` 도 아니다) · `host`(`method` · `caller` · `queue_wait_us` · `host_us` — 게이트 포함이라 `handler_after_gate` 와 집계 대상이 다르다 · `outcome` = `ok`/`error` 와 `error_code` — 호출자가 실제로 받은 답이라 `-32067` · `-32001` · 정상이 갈리고, 아직 답이 안 나갔으면 둘 다 `null` 이다, [IPC 서버](../architecture/ipc-server.md)) · `plugin_hops`(hop 마다 `plugin_id` · `host_request_id`(= plugin 이 받은 JSON-RPC id) · `wait_us` · `outcome` = `ok`/`error`/`expired`/`cancelled`) · `total_us` 이고, 항목에 `admitted`(켜진 뒤 링에 든 누계) 가 함께 나간다.
  집계 대상은 호스트 IPC 큐를 지난 요청이고 `system.pressure` 자신은 안 넣는다.
  params · 토큰 · 멱등 키 · RPC `id` 는 싣지 않는다([IPC 서버](../architecture/ipc-server.md)).

- **요청 거부(`gate_refusals`)**: 진입 게이트의 판정 누계다 — `judged`(게이트에 든 요청 전부, Local 과 큐를 안 지나는 plugin host-call 도 센다) · `permission_denied`(`-32001` — 권한 부족만이 아니라 plugin · agent 가 부른 없는 메서드와 그들에게 열리지 않은 메서드도 든다.
  Local 호출은 없는 메서드여도 안 든다) · `cap_blocked`(`-32007`) · `throttled`(`-32010`).
  한 요청은 많아야 한 칸이고 재시작하면 0 이며, 봉투 검사(멱등 키 길이) 거절은 안 센다([IPC 서버](../architecture/ipc-server.md)).
  `queue_before_gate`와 `handler_after_gate`의 차이를 거부 수로 읽으면 안 된다 — 게이트를 통과하고도 app 층에서 답하고 돌아가는 갈래가 있다.
  거부된 수는 `gate_refusals` 에 센 값으로 있다.

관측이 없는 평균은 `null`이다. 시간 항목 셋에는 `*_hist` 가 붙어 같은 관측의 분포를 싣는다 — `bounds_us`(10 µs~1 s 의 반-십진 열한 칸, `le`)와 `counts`(한 칸 더 길고 **누적이 아니다** — 합이 관측 수, 마지막 칸은 상한을 넘은 것들). 분위수는 호스트가 계산하지 않는다. `db` · `connections` · `stream_push` · `queue_admission` · `queue_dispatch` · `keyed_requests` · `slow_requests` · `gate_refusals` 에는 시간 분포가 없다.

CLI는 `tasty list pressure`다. 자세한 기준은 [telemetry](../features/telemetry/index.md)를 따른다.

`system.hub_review`는 로컬 GUI 전용이다. `url`에 [설치 링크](../installation.md#tasty-hub-설치-링크)를 전달한다. `{"queued":true}`는 확인 요청을 접수한 결과다. 설치에는 별도로 사용자 승인이 필요하다.

`system.gpu_stats`는 local-only이며, GPU 리소스 수의 스냅샷을 반환한다. wgpu 전역 리포트, 창별 렌더러 카운트, 창별 explorer view 수(`explorer_views`)가 메모리 누수 검증에 쓰인다. 창별 `stats`에는 마지막으로 present한 프레임의 터미널 인스턴스 수(`instances.bg`·`instances.glyph`, 터미널을 그리지 않은 전체화면 무대 프레임은 0)도 있고, 창별 `repaint`는 창이 생긴 뒤의 present에 성공한 프레임 수(`presents`), 유발원별 요청 수(`requests`)와 그린 프레임 수(`frames`), 요청 없이 그린 프레임 수(`unattributed_frames`) 누계다. 유발원 키는 `interactive`·`terminal_output`·`input_echo`·`egui`·`attach_mirror`이고, 세는 기준은 [GPU 렌더링](../dev-guide/gpu-rendering.md#진단)에 있다. CLI는 `tasty list gpu-stats`다. 검증 절차: [memory-leak-soak](../dev-guide/memory-leak-soak.md)
- 타이머 관측: `timer.list` (local-only, 조회 전용 — 등록된 주기 작업의 키/주기/다음 데드라인/precision 스냅샷 + 지금 인스턴스를 깨우고 있는 hard deadline 요약. 본체 허브 + plugin manager 허브 합산. CLI `tasty list timers`) — [timer-hub](../dev-guide/timer-hub.md)
- Plugin 설정 read-back: `settings.get_plugin_setting {storage_key}` — 자기 자신의 `plugin_settings` 값만 조회(caller 로 스코프 강제)
- CLI 사용자에게 묻기: `cli_prompt.ask {channel, kind, message, choices?, default?, timeout_ms?}` → `{answered: true, value}` 또는 `{answered: false, reason: "timeout"|"cancelled"}`. 플러그인만 부르고 답·취소·기한 만료 뒤에 응답한다. `kind`는 `confirm`(값 불리언)·`choice`(값은 `choices` 중 하나)·`text`(값 문자열)다. `cli_prompt.pending {channel}` → `{question}`(없으면 null. 있으면 `ask_id`·`plugin_id`·`kind`·`message`·`choices`·`default`·`remaining_ms`), `cli_prompt.answer {channel, ask_id, value}` 또는 `{channel, ask_id, cancelled: true}` → `{accepted: true}`는 local-only이며 질문을 받은 dynamic plugin CLI가 부른다. 거절은 `-32026`과 `data.reason`이다. 기한·상한과 채널은 [CLI 사용자에게 묻기](../dev-guide/plugin-development.md#cli-사용자에게-묻기)에 있다.
- 터미널 입력 규칙: `settings.get_input_rules {}` → `{rules}`; `settings.set_input_rule {app, shift_enter_newline}` / `settings.remove_input_rule {app}` → `{changed}`. 응답은 실행 시점의 설정에 적용하고 저장한 뒤에 오며, 적용·저장 실패는 오류다([완료 의미](../architecture/data-flows.md#에이전트plugin-설정-변경-요청의-완료-의미)). 세 메서드는 local-only이며 전역 설정이다. `settings.initialize_input_rule {app, shift_enter_newline}`는 plugin(토큰 없음)과 `ui.settings_page` 권한을 가진 Agent 도 호출할 수 있고 호출자/앱별 한 번만 빈 규칙을 채운다. 이미 있는 규칙과 이후 사용자 삭제를 보존한다. plugin 호출은 `on_start` 안(호스트가 그 프로세스의 끝 이벤트를 받기 전)에서만 받고, 그 밖과 끝 이벤트를 알리지 않는 plugin 의 호출은 `-32024`로 거절한다. 경계는 호스트가 끝 이벤트를 받은 위치이고, 호스트는 그 메시지를 보낸 프로세스가 정말 `on_start`에서 돌아왔는지 검증하지 않는다([초기화 단계](../dev-guide/plugin-development.md#초기화-단계-on_start)). 받은 호출은 변경을 적용하기 전에 접수 회신을 받는다: `changed`는 접수 시점 설정으로 정하고, 회신은 host가 그 plugin의 회신 큐에 넣었다는 것까지만 뜻하며, 적용·저장 결과는 plugin에 다시 보내지 않는다. 회신을 큐에 넣지 못하면 그 변경은 적용하지 않는다. Local·Agent 호출은 위와 같이 적용·저장 뒤 응답한다. CLI는 `tasty settings get-input-rules`, `set-input-rule`, `remove-input-rule`, `initialize-input-rule` — [terminal](../surfaces/terminal/index.md).
- 원격 전송 저장 정책: `settings.get_remote_transfer` / `settings.set_remote_transfer {dir?, max_mb?}` (local-only, focus 독립 — 전역 설정) — 원격 bulk 파일 전송 수신측 저장 폴더(`dir`, 빈 값=기본 `~/.tasty/transfers/`)와 폴더 최대 용량(`max_mb`, MiB). set 은 지정 필드만 실행 시점의 설정에 적용하고 메모리 적용과 `config.toml` 저장이 끝난 뒤 응답한다. 응답 `remote_transfer`는 적용 뒤의 값이며, 저장 실패는 `-32603`(`data.saved: false`)이다([완료 의미](../architecture/data-flows.md#에이전트plugin-설정-변경-요청의-완료-의미)). CLI `tasty settings {get-remote-transfer,set-remote-transfer}`. — [remote-attach](../features/remote-attach/index.md)
- 설정 문서 파일: `settings.export_document`·`settings.import_document`·`settings.get_import_recovery` (local-only, focus 독립 — 전역 설정). 문서는 기기 사이에 설정을 옮기는 TOML 파일이다.
  - 섹션 이름: `language`, `keybindings`, `general`, `terminal_input`, `appearance`, `theme`, `notification`, `accessibility`, `overlay`, `modifier_hint`, `remote_attach`, `bars`, `task_pipeline`, `anomaly_detection`, `child_graph`, `performance`, `plugin_settings`. 문서에는 모바일 앱만 쓰는 `easy_controls`, `key_remote`, `layouts`도 있을 수 있으며 데스크톱은 가져오지 않는다.
  - `settings.export_document {path, sections?, device_name?, overwrite?}` → `{path, sections, repaired, skipped}`. `path`는 절대 경로다. `sections`가 없으면 모든 섹션을 쓴다. 파일이 이미 있으면 `overwrite: true`가 아닌 한 `file_exists`로 거절한다. `overwrite` 없이 배타적 rename과 hard link를 모두 지원하지 않는 파일 시스템(macOS의 FAT32·exFAT 등)에 쓰면 대상 파일을 직접 만들어 쓰므로, 쓰는 도중 앱이 끝나면 덜 쓴 파일이 남을 수 있다. `repaired`는 문서 규격에 맞게 고쳐 쓴 값, `skipped`는 쓰지 못한 섹션(`{name, error}`)이다.
  - `settings.import_document {path, sections?, dry_run?}` → `{path, dry_run, document_sections, sections, dropped, plugins_not_installed, plugins_adjusted, new_theme, theme, not_applied, restart_required}`. 고른 섹션의 값이 현재 값을 대체한다. `sections`가 없으면 문서에서 이 기기가 쓸 수 있는 섹션 전부다. 응답은 파일을 바꾸고 메모리에 적용한 뒤에 온다. `dry_run: true`면 같은 응답을 주고 아무것도 바꾸지 않는다.
    - `document_sections`: 문서의 섹션마다 `{name, platform, app_version, saved_at, state, problem, error}`. `platform`·`app_version`·`saved_at`은 그 섹션을 쓴 플랫폼과 앱 버전, 저장한 UTC 시각(RFC 3339)이다. `state`는 `available`·`not_on_this_platform`·`unreadable`이고 `error`는 읽을 수 없는 이유다. `problem`은 그 분류로 `unknown_section`(이 앱이 모르는 섹션)·`newer_schema`(더 새로운 형식)·`invalid_value`(유효하지 않은 값)다. 읽을 수 있으면 둘 다 `null`이다.
    - `sections`: 가져온 섹션마다 `{name, changed, changes, reset, default_taken, defaulted, plugins_not_installed, unusable}`. `changed`는 저장한 값이 바뀐 경로이고, `changes`는 바뀐 값의 수다. `changes`에서 플러그인의 설정과 명령은 하나를 1로 세고, 저장된 값이 없으면 설치된 플러그인이 선언한 기본값으로 본다. 그래서 선언의 기본값을 저장하거나 지우기만 하면 `changed`에 경로가 있어도 `changes`에는 들지 않는다. 플러그인이 더는 선언하지 않는 값은 저장된 그대로 견준다. `reset`과 `default_taken`은 그 가운데 섹션에 없어서 바뀐 값의 수이며 서로 겹치지 않는다. `reset`은 기본값으로 돌아간 값이고(플러그인이 더는 선언하지 않는 값은 지워져도 들지 않는다), `default_taken`은 섹션의 다른 동작이 기본 키의 일부나 전부를 쓰고 있어 기본 키를 모두 얻지 못한 동작이다. 테마 섹션에서는 둘 다 0이다. 언어 코드가 없는 언어 섹션은 기기의 언어를 따른다는 뜻이며, 데스크톱은 지금 언어를 그대로 둔다. `defaulted`는 문서에 없어 기본값을 쓴 값의 문서 안 경로이고, 바뀌지 않은 값과 표 전체의 경로도 있다. `plugins_not_installed`는 아래 목록 가운데 이 섹션의 것이고, `unusable`은 그 밖의 이유로 쓰지 않은 값의 수다.
    - `dropped`: 쓰지 않은 값 `{path, reason}`. `plugins_not_installed`: 이 기기에 설치하지 않아 값을 버린 플러그인 `{id, values}`로, `values`는 버린 설정값과 명령 단축키의 수다. 같은 값의 경로는 `dropped`에도 있다. 이 기기에 이미 저장돼 있던 미설치 플러그인의 값은 바꾸지 않는다. `plugins_adjusted`: 플러그인 선언에 맞춰 값을 바꾼 플러그인 `{id, name, keys}`. `name`은 매니페스트의 이름이고 `keys`는 바꾼 값의 저장 키다. 선언에 맞지 않는 값과, [관계 규칙](../dev-guide/plugin-development.md)을 맞추려고 선언의 기본값으로 돌린 값이다.
    - `new_theme`: 새로 만든 테마의 id 또는 `null`. `theme`: 테마 섹션을 가져왔으면 고른 테마 `{id, label, new, clears_edited_colors}`이고 아니면 `null`이다. `clears_edited_colors`는 이 기기에서 고친 색이 지워지는지다. `not_applied`: 파일은 바꿨지만 앱에 적용하지 못한 값 `{path, reason, message}`. 워크스페이스 카테고리를 끄는 값만 해당하며 `reason`은 `rejected`(초기화 거절)·`superseded`(더 새 설정 변경이 대체)·`unfinished`(앱 종료)다. `restart_required`: 다시 시작해야 바뀌는 값의 경로.
  - `settings.get_import_recovery {}` → `{recovery}`. 중단된 가져오기를 이번 실행에서 마지막으로 처리한 결과이며 없었으면 `null`이다. `recovery.outcome`은 `rolled_back`(`restored`: 되돌린 파일, `kept`: 중단 뒤 고쳐져 그대로 둔 파일), `damaged`(`backup`: 해석하지 못해 옮긴 기록), `failed`(`error`: 되돌리지 못한 이유)다. `failed`면 다음 기동이나 다음 가져오기에서 다시 시도하며, 그때까지 설정과 플러그인 설정의 저장은 오류로 거절한다.
  - 인자 오류는 `-32602`다. 실행 오류는 `-32000`이고 언제나 `data.reason`이 있다. 두 메서드 공통: `not_ready`(앱 기동이 끝나지 않음), `not_accepted`(파일 작업 큐가 가득 찼거나 종료 중), `outcome_unknown`(결과를 알 수 없음). 내보내기: `file_exists`, `themes_unreadable`, `not_exportable`, `not_saved`, `clock`. 가져오기: `busy`(다른 가져오기가 진행 중), `file_unreadable`, `too_large`(4 MiB 초과), `newer_version`, `not_a_settings_document`, `nothing_to_import`, `section_not_in_document`, `section_not_on_platform`, `section_unreadable`, `no_theme_name`, `themes_unreadable`, `invalid_settings`, `not_saved`. 내보내기의 `not_saved`에는 원인을 알면 `data.cause`(`read_only`·`permission_denied`·`disk_full`)가 있다. 가져오기의 `not_saved`에는 바꾸다 실패한 파일이 있으면 그 이름이 `data.file`에 있고, 쓰기 전에 열거나 잠그지 못한 파일이 있으면 그 경로가 `data.not_opened`에 있다. 복구 기록 `settings-import.json`을 연 뒤에 쓰지 못했으면 둘 다 없고 이유는 `message`에만 있다. `not_a_settings_document`가 TOML이 아닌 파일 때문이면 `data.not_toml`이 참이다. 문서를 읽은 뒤의 가져오기 오류에는 `data.document_sections`도 있다. 가져오기의 `outcome_unknown`만 파일이 일부 바뀐 채일 수 있고 다음 기동이나 다음 가져오기에서 되돌린다. 나머지는 아무것도 바꾸지 않는다.
  - 내보내기와 가져오기는 다시 실행하면 결과가 달라질 수 있는 변경 메서드다. 응답을 받지 못해 다시 보낼 때는 같은 `idempotency_key`를 쓴다([API 규약](../dev-guide/api-conventions.md)).
  - CLI: `tasty settings export <PATH> [--section NAME]... [--device-name NAME] [--overwrite]`, `tasty settings import <PATH> [--section NAME]... [--dry-run]`, `tasty settings import-recovery`. 상대 경로는 CLI를 실행한 폴더 기준이다. 파일 계약은 [설정 문서 가져오기](../design/systems/storage-contract.md#설정-문서-가져오기).

### Plugin 관리 (`plugin.*`, local-only)
`list,show,install,remove,enable,disable,upgrade_builtins` · `grant_agent_permission`/`revoke_agent_permission`/`list_agent_permissions`(조회는 plugin·Agent 도 부른다) · `request_permission`(`approval` 권한으로 plugin·Agent 도 부른다. Agent caller 는 자기 자신만 대상, 다른 `agent_id` 는 `-32602`) · `audit_{query,summary,follow,clear}`(**deny 만 기록된다** — allow 는 저장하지 않으므로 평시 조회 결과는 비어 있는 것이 정상이다, [저장소 시스템 (Storage System)](../design/systems/storage.md)) · `extension.list`. [plugin-system](../features/plugin-system/index.md) · [capability-elevation](../features/capability-elevation/index.md).

### Lua 스크립트
release IPC 없음 — 등록한 스크립트를 단축키 또는 이벤트 트리거로 실행한다(docs/features/hooks/index.md). 임의 Lua 주입은 debug 빌드 전용 `debug.lua.eval`. [lua-hooks](../features/lua-hooks/index.md).

### Plugin 확장 네임스페이스
plugin 이 `[[contributes.ipc_namespace]]` 로 prefix 를 선언하면 `<prefix>.<method>` 가 그 plugin 으로 forward 된다(예: `claude.*`, `codex.*`). [plugins/](../plugins/index.md).

### Debug 전용 (debug 빌드만, `DEBUG_METHODS`)
`ui.state` · `debug.{info,cell_info,screen_attrs,glyph_color,feed_bytes,inject_mouse,inject_key,tool.*,popup.*,event_bus.*,extension.invoke_hook}` · `window.focus`/`view.focus` · `system.shutdown`. release 미노출 → [debug-ipc](../dev-guide/debug-ipc.md).

(`ui.screenshot` 은 debug 전용이 아니라 focus 독립 정식 기능이다 — 위 "기타 호스트" 참조. [screenshot-methods](../ai-verification/screenshot-methods.md).)

## CLI 매핑

CLI 는 위 IPC 를 감싼다(`tasty list workspaces`, `tasty send text`, `tasty memory put`, `tasty agent task-create`, `tasty approval request`, `tasty plugin list`, `tasty events follow`, `tasty screenshot --path …` …). debug 서브커맨드는 debug 빌드만. 환경별 접속/실행/종료 패턴은 [environments](environments.md).

CLI 인자는 UTF-8이어야 한다. UTF-8이 아닌 인자가 있으면 몇 번째 인자인지(실행 이름 뒤를 1부터)만 알리고 종료 코드 2로 끝나며, 아무것도 실행하거나 보내지 않는다. 실행 이름(argv[0])이 UTF-8이 아니면 번호 없는 진단으로 같은 종료 코드 2로 끝난다([인자 수신](../dev-guide/cli-structure.md#인자-수신-argvrs)).

## 관련

- [event-catalog](event-catalog.md) — IPC 와 별개 채널인 Event Bus
- [사용자 통제와 데이터](../principles/control-and-data.md#사용자에이전트원격-사용자) · [포커스 정책](../design/policies/focus.md) — 사용자/에이전트 행동 구분(이 표면의 설계 축)

<a id="system-and-window-observations"></a>

## 시스템과 창의 조회 범위

`system.info`의 `workspace_count`와 0부터 시작하는 `active_workspace`는 선택된 engine의
기존 필드다. `scope="engine"`, `workspace_ids`, `active_workspace_id`(없으면 null),
`layout_slot`으로 어떤 engine인지 구분한다. `version`은 프로세스 전체의 버전이다.
`instance_id`는 프로세스가 시작될 때 만드는 무작위 hex 32자로, 같은 프로세스에서는 같고 다른 프로세스와는 다르다.
SSH 너머의 attach 상대가 자기 자신인지 판정하는 데 쓴다. `system.info`에만 포함한다.
`workspace_id` 같은 기존 대상 키로 engine을 고르면 포커스를 바꾸지 않고 조회할 수 있다.
대상을 생략하면 기존 라우팅 기본값을 따른다.

`capabilities`는 이 서버가 협상할 수 있는 기능을 `{name, version}` 목록으로 제공한다.
같은 패키지 버전도 빌드 기능 조합이 다를 수 있어 버전 번호만으로 지원 기능을 판단하지 않는다.
이 필드를 모르는 client는 무시할 수 있다. 서버 기능이므로 `system.info`에만 포함하고
`window.list`에는 반복하지 않는다([CLI / IPC API 규약 — 명명 + 안정성](../dev-guide/api-conventions.md)).

`window.list`에는 각 작업 공간 창(메인·디스플레이)의 `id`, `focused`, `title`과 함께 같은 engine 조회 필드가
들어간다. parked engine은 OS 창 ID가 없어 목록에 포함하지 않는다. `workspace.list`는
parked engine까지 포함한 전체 workspace 목록이며 그 길이가 전체 개수다.
`focused`는 대상을 생략한 요청이 포커스 창으로 쓰는 창이면 참이고, 다른 앱이 앞에 와도 그대로다. 포커스된
창이 닫히면 남은 창 하나가 이어받는다. 사용자가 연 창은 열자마자 이 창이 되므로 OS의 포커스 통지보다 먼저 참일 수
있다. 에이전트가 연 창(`tasty new window`)은 포커스를 가져가지 않으므로, 이 창이 되더라도 OS가 포커스를 준
적이 없으면 `focused`가 거짓이다. 그동안에도 대상을 생략한 요청은 그 창으로 간다.
이 조회를 위해 포커스를 바꿀 필요는 없다.

헤드리스 빌드에는 창이 없어 `window.list`·`view.list`·`window.create`를 제공하지 않는다.
호출하면 빈 목록이 아니라 `-32017`(이 빌드 조합에 없는 메서드) 오류로 답하고 `result`는 싣지 않는다.
빈 목록은 "창이 0개인 GUI"로 읽혀 호출자가 창을 만들려 하기 때문이다. 헤드리스에서 engine을
조회할 때는 `system.info`를 쓴다(`scope="engine"`). 메서드별 분류는
[헤드리스 IPC 표면](../dev-guide/headless-ipc-surface.md)에 있다.
