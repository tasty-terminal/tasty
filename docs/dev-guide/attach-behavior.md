# Attach 메커니즘

첫 Control과 메시지 이름은 [Tasty Stream Protocol(stream/1)](stream-protocol.md)을 따른다.

## 원칙과 현재 동작

[결과 전달 원칙](../principles/feedback-and-recovery.md)에 따라 원격 요청의 성공·실패를 명확히 전달한다. 아래 Agent 파일 열기 실패·일부 적용 실패를 로그만 남기는 경로는 현재 구현의 미충족이며 계속 유지할 예외로 승인된 것이 아니다.

attach의 서버·클라이언트 처리와 연결·점유·복구 규칙을 설명한다.
사용법과 사용자에게 보이는 동작은 [원격 attach](../features/remote-attach/index.md)를 따른다.
서버는 loopback 연결을 받고, 로컬 직결과 SSH 터널의 선택은 클라이언트가 맡는다.

## 공용 클라이언트 상태

`tasty-type-attach`의 TargetKey는 프로필 이름과 상대 workspace ID로 대상을 식별한다. 모델에서 쓰는 RemoteBinding은 같은 타입이다. OperationOrigin도 재시도 중에 원래 주체를 보존한다.

`tasty-attach-client`는 화면과 소켓을 소유하지 않는다. CLI와 데스크톱 수신기는 같은 control 판정기로 연결 종료와 손실을 구분한다. 크기 재시도와 입력 확인, 작업 대기, 연결 세대별 종료, 원격 행의 거절 기록을 클라이언트에서 관리한다. mirror ID는 원격 ID를 키로 유지하고 로컬 트리에 남은 ID로 정리한다. 데스크톱은 이전 객체가 같은 종류인지 확인하고 교체할 자원을 회수한다.

`tasty-remote`는 전송과 시스템 SSH를 맡고 기존 호출 경로를 다시 내보낸다. Android 검사와 함께 `scripts/check-attach-client-deps.sh`가 클라이언트에 데스크톱·서버·SSH 구현이 들어오지 않았는지 검사한다.

## GUI client 모듈과 대기 상태

`src/app/attach/attach_client.rs`는 모듈 선언과 외부 호출용 export만 둔다. 하위 모듈은 사용하는 타입과 함수의 소유 모듈을 직접 import하며, 부모를 통한 glob import는 사용하지 않는다.

| 모듈 (`src/app/attach/attach_client/`) | 책임 |
|---|---|
| `attempts.rs` | endpoint·connection 대기 target의 등록, 일회성 인수, 취소, 교체 |
| `pending.rs` | 원 engine·View·선택·mapping·epoch 검증과 handshake/ID 예약 완료 대기 |
| `connection.rs` | mirror 설치·재연결·정리 |
| `output.rs` / `output/apply_event.rs` | 수신 순서와 epoch를 보존하며 창/parked engine에 출력 적용 / 종류별 회신 분배 |
| `projection.rs` | 예약한 논리 ID로 descriptor 트리 구성; Engine 대여 없음 |
| `navigation.rs` | 살아남은 remote/local ID로 선택 위치 복원(짓는 동안의 선택 작업판에 씀); 실행 자원 접근 없음 |
| `survivors.rs` | 서버 descriptor와 기존 자원을 비교해 재사용·교체·회수 |
| `resources.rs` | 터미널·종류 인스턴스 생성, 입력 binding, 플러그인 통지 |
| `forward.rs` | 원 target에 묶인 구조·입력·조회 요청 전달 |
| `bulk.rs` | bulk 전송과 원 connection epoch 검사 |
| `wire.rs` | control payload 해석·인코딩; App/Engine 접근 없음 |
| `html.rs` | opt-in HTML 요청 dispatch·응답 적용·문서 수명 정리; native viewer는 별도 capability |
| `user_waits.rs` | 사용자 요청 접수와 대기: 구조 요청의 View draft 등록과 journal 접수, mirror surface로 보낸 사용자 입력의 확인 receipt, 원격 구조 결과·Delta 적용 뒤 run·draft 정산과 포커스 대상 결정 |

내부 파서·트리 구성 보조 함수·출력 적용 함수는 해당 모듈에서만 보인다. 회귀 테스트도
소유 모듈의 `tests.rs` 아래에 두며, 테스트를 위해 제품 함수의 공개 범위를 넓히지 않는다.
루트 `tests.rs`는 테스트 전용 fixture만 제공한다.

ID 임대는 `IdReservations`와 waker만, 터미널 생성은 `TerminalStore`와 출력 관측 여부만
받는다. fallback 설치는 surface 저장소만, markdown kind 확인·생성은 종류 레지스트리만
받는다. 통지 정책은 toast callback만 받아 Engine에 접근하지 않는다.
연결 설치·출력 적용·survivor 교체는 구조와 여러 자원을 함께 변경하므로 `EngineMut`를
유지한다. 그 대여는 개별 파서나 자원 하나만 다루는 보조 함수로 전달하지 않는다.

AppState는 `MirrorAttempts` 하나를 보유하며 내부 맵을 직접 변경하지 않는다.
연결 교체·취소는 대기 target을 제거하고 Remote의 해당 ticket/token만 취소한다.
원격 완료는 원 token으로 한 번만 인수할 수 있고, 이미 취소된 token의 늦은 완료는
새 시도에 적용되지 않는다. 연결·터널·worker의 실제 수명과 회수는 `Remote`가 소유한다.
대기 객체의 target은 자원 소유권을 복제하지 않는다.
mirror publication의 허용 진입점은 `connection.rs`의 설치·재설치·제거와
`output.rs`의 구조 delta 적용으로 한정하며, 구조 writer 검사는 파일과 함수의 쌍으로 이를 대조한다.

## 서버 / 클라이언트 계층 (가장 먼저 읽을 것)

attach 는 **server**(피점유 — PTY/grid 소유)와 **client**(점유 — mirror 표시) 두 쪽이다.

- **서버측** (`src/remote/server.rs`, IPC `attach.*`) — **transport 를 모른다.** 항상 `127.0.0.1` 로만 client 를 받는다. 로컬에서 붙든 SSH 터널 너머에서 붙든 서버 입장엔 전부 loopback 이다. 서버는 SSH 를 전혀 모른다.
  - 연결마다의 push sink·입력 프레임 분류·bulk 연결 결속은 `StreamHub`(`crates/tasty-attach-host/src/stream_hub.rs`)가 든다. sink 는 채널이라 허브도 TCP 를 모른다 — 소켓을 읽고 쓰는 accept 스레드는 본체 adapter `src/adapters/production/tcp_ipc_server.rs` 에 있다. root Remote adapter가 원 등록 binding을 확인해 허브에 전달한다. 순수 tasty-core은 StreamHub를 소유하거나 호출하지 않는다([아키텍처 개요](../architecture/index.md)).
  - 점유된 workspace의 디렉터리·Git·markdown 조회와 응답 직렬화 예산은 `src/remote/server/content_queries.rs`가 담당한다. 호출자는 기존 `server` handler 경로를 사용한다.
  - handshake v2의 원격 요청 채널(`purpose = request`)도 같은 포트로 받는다. 연결 스레드의 처리기(`src/adapters/production/tcp_ipc_server/request_channel.rs`)가 허용 목록의 메서드만 IPC 명령 큐로 주 스레드에 보내고 호출자는 포워딩 포트의 일반 JSON-RPC와 같은 `Local`이다. 신뢰 경계는 attach와 같은 SSH와 handshake(레코드 토큰·기기 서명)이고 별도 권한 검사는 없다. 동작은 [원격 attach "원격 요청 채널"](../features/remote-attach/index.md#원격-요청-채널)에 있다.
- **클라이언트측** — "원격성" 을 전부 흡수한다. 두 종류:
  - **로컬 CLI client**: 포트 파일(`~/.tasty/tasty.port`)을 읽어 그 loopback 포트로 직결. **release CLI 에서 제거 → debug 전용**(`tasty debug attach`).
  - **loopback 직결 대상 지정**: GUI 원격 연결 팝업·IPC `remote.attach`·저장된 원격 행의 연결은 대상이 `127.0.0.1:PORT`·`localhost:PORT`·`[::1]:PORT` 면 SSH 없이 그 포트로 직결한다(`tasty_remote::browse::resolve_endpoint`, `src/app/attach/auto_attach.rs`). release 에도 있으며, 같은 머신의 다른 인스턴스를 mirror 할 수 있다. 자기 인스턴스 포트는 아래 self-attach 거절을 따른다.
  - **원격 client**: `ssh -L 127.0.0.1:<localport>:127.0.0.1:<remoteport> -N` 터널 후 그 **localport 로 직결**. 터널은 바이트 파이프라 스트림 프로토콜에 투명 — 원격 client 도 결국 자기 머신 loopback 에 붙는다(`tasty remote attach --profile <name>`).

### "로컬 attach 제거" 의 정확한 의미

> **attach 는 원격을 대상으로 한다** — 로컬 attach 의 CLI 진입점은 release 에서 제거하고 debug 격리하며, 자기 인스턴스(self) attach 는 거절한다. 같은 머신 다른 인스턴스로의 loopback 직결은 위 GUI·IPC·자동 attach 경로에 남는다. 이 결정의 *근거·대안·재검토 조건* 은 [원격 접속 프로필 + Passkey (remote_tool)](../features/remote-profiles/index.md). 아래는 그 결정이 구현에 어떻게 드러나는지다.

원격 attach 도 **서버 입장엔 loopback** 이다. 따라서 release 에서 "로컬 attach 제거" 는 **서버를 바꾼 게 아니라 client 의 로컬 진입점(`tasty attach` → `tasty debug attach`)만 제거**한 것이다. 서버의 attach 수신 경로는 로컬/원격 공용으로 보존된다. SSH 터널 + attach 세션 머신(`run_attach_*`)은 `crates/tasty-cli/src/local/attach.rs` 에 공용으로 남고, `remote`/`debug` 네임스페이스는 그 위에서 디스패치만 한다.

### `remote` / `debug` 는 CLI 디스패치 네임스페이스 (IPC 와 비대칭)

`remote attach`/`remote check`/`debug attach`는 CLI 명령 이름이다.
이 이름을 그대로 IPC 네임스페이스로 사용하지 않는다. CLI는 `attach.*`와 `system.info`를
이용하며, 원격 연결 여부와 debug 전용 진입점을 명령별로 구분한다.

## 점유 레지스트리 (`OccupancyRegistry`)

데스크톱의 `src/core/attach.rs`가 soft 표시를 관리하고 hard 권한은 `crates/tasty-attach-host/src/attach.rs`에 위임한다. 두 종류는 같은 순번을 사용한다. 휘발성(직렬화/복원 안 함 — 재시작 시 빈 registry → 전부 free).

이 registry 는 이 문서 의 **약한/강한(soft/hard) 2계층 점유**를 함께 담는다. **attach 는 강한(hard) 점유의 한 사례** — 아래는 그 hard 경로다. 약한(soft) 점유(advisory 마커, write 미차단; 현 소비자 = `terminal` 명령의 child-terminal)는 [`features/child-terminal`](../features/child-terminal/index.md) 를 보라. 두 계층은 같은 registry 에 있지만 별도 저장이다(hard=`surface_locks`/`workspace_locks`, soft=별도 soft 엔트리).

- 원본 장비에서는 강하게 점유된 화면의 이름과 경로를 요약한다. 터미널과 mesh 화면에서 읽기 전용 보기를 켜면 표시만 복원된다. 본문 입력은 계속 차단하며 점유 해제나 워크스페이스 이탈 시 보기 선택을 지운다. 로컬 최소화는 PTY와 원격 전송을 유지한다.
- 연결이 끊겨 형상을 유지하는 미러는 마지막 본문을 가리고 연결 끊김을 표시한다. 다시 연결되면 현재 표시 모드로 돌아간다.
- 점유된 로컬 워크스페이스에서는 연결한 client만 구조를 바꾸는 것이 기본이다. 원본 장비에서 점유 표시의 레이아웃 공유 버튼 또는 `tasty remote control --workspace <id> --granted-seq <번호> --shared true`를 사용하면 현재 연결 동안 두 쪽 모두 구조를 편집한다. false로 취소한다. 개별 단말 입력이나 내용 변경 권한은 주지 않는다.
- 로컬 사용자 명령 `tasty remote release-marker --surface <id> --granted-seq <번호>`는 개별 soft 표시만 해제한다. 하위 항목에 별도 점유가 있으면 전체 점유 요청을 거절한다.
- `tasty remote occupy --workspace <id>`는 로컬 워크스페이스에 soft 표시를 붙인다. 모든 하위 화면이 같은 순번을 공유한다. 구조 변경 후에는 현재 하위 화면에 적용한다. `tasty remote release --workspace <id>`는 이 표시를 해제한다. soft 표시는 로컬 입력을 막지 않지만 이미 점유한 화면에 대한 새 점유 요청은 거절한다. 하위 화면이 다른 주체에게 점유돼 있으면 전체 요청을 거절한다.
- `surface_locks: HashMap<SurfaceId, AttachLock>` — surface 단위 배타(hard) lock. `acquire` 가 동시 점유를 `AlreadyAttached{holder}` 로 거부.
- **양보와 인수**(`crates/tasty-attach-host/src/attach/takeover.rs`): workspace attach 는 `EngineMut::acquire_or_take_over_workspace` 로 점유를 잡는다. 살아 있는 holder 가 막으면 그 점유의 양보 선언(`set_workspace_yield`, 부여 순번에 묶인다)을 보고 `take_over_workspace` 가 해제와 획득을 한 호출에서 한다. soft 표시나 제3자의 멤버 점유가 있으면 아무것도 풀지 않고 거절한다. 요청이 밝힌 직전 연결이 지금 holder 면 인수하지 않고 `already_attached` 로 답한다. 자기 옛 연결을 양보로 기록하지 않기 위해서다.
  - 판단은 요청마다 그때의 holder 를 본다. 첫 Control 을 받기 전인 holder 도 양보를 밝혔으면 넘기고, 그 연결은 `force_detached` 통지 대신 같은 사유의 `attach_error` 를 받는다. 그래서 양보를 켠 client 의 요청 바로 뒤에 다른 요청이 오면 마지막 요청이 점유한다.
  - 넘긴 client 번호는 서버가 끝날 때까지 기억한다(`was_yielded`). `begin` 은 같은 인스턴스의 그 번호를 잇는 자동 요청을 사유 `force_detached` 로 거절하고, 거절한 요청의 번호도 같은 목록에 넣는다(`remember_refused_resume`). 접수 전에 연결이 끊겨 답을 보내지 못한 요청도 포함한다. 명시적 연결(`resume.explicit`)은 받는다. client 가 통지나 그 뒤의 거절을 놓쳐도 자리를 되찾지 못하게 하는 장치다. client 는 직전 연결을 저장하므로 놓친 채 앱을 다시 시작해도 같은 거절을 받는다. 기억하는 것은 넘긴 번호와 거절한 재시도 번호뿐이고 개수 제한이 없다. 양보하지 않은 연결의 자동 재연결은 기록 수와 무관하게 평소 정책을 따른다. 기록은 번호 구간별 비트 집합(`ClientSet`)이라 번호당 1비트를 쓰고, 기록이 없는 구간은 할당하지 않는다. 잊으면 통지를 놓친 client 가 새 holder 를 도로 끊기 때문에 지우지 않는다.
  - 요청이 대상을 고른 서버의 인스턴스(`expect_instance`)를 밝혔고 이 서버와 다르면, `begin` 은 점유를 잡거나 넘기기 전에 사유 `target_changed` 로 거절한다. 다른 Tasty 의 workspace 번호로 온 요청이 양보 점유자를 끊지 않게 한다. 팝업에서 형상이 남은 저장 행을 고르면 `connect_browsed_row` 가 목록을 준 인스턴스를 그 선택이 시작하는 시도의 끝점(`AttachEndpoint::expecting_instance`)에 단다. 멈춤을 미룬 행이면 `DeferredStop::expect_instance` 에 두었다가 멈춤 뒤의 시도에 단다. 값은 시도 하나에만 쓰므로 그 뒤의 자동 재시도와 목록 없는 연결은 프로필만 따른다.
  - client 는 행마다 마지막으로 연 연결의 번호와 서버 인스턴스를 `Remote.last_links` 에 둔다. 설치에 성공했을 때, 링크는 열렸지만 첫 답을 받지 못했을 때(`transport::UnansweredLink`. 번호를 받은 직후 시도가 취소돼 첫 답을 읽지 않은 경우도 든다. 서버 인스턴스를 읽지 못한 링크는 제외한다), 재연결 시간이 지나 준비된 연결을 설치하지 않고 버릴 때 갱신한다. 설치하지 않은 연결도 서버에는 점유자로 남을 수 있다.
  - 저장된 원격 행의 직전 연결은 연결 대상(프로필과 원격 workspace)마다 `remote-last-links.toml`(`src/core/remote_last_links.rs`)에도 저장한다. 값은 client 번호와 서버 인스턴스이고, 명시적 연결이었는지는 저장하지 않는다. 행이 아닌 mirror 의 연결은 저장하지 않는다. 기동 때 `hold_marked_targets` 가 `Remote.restored_links` 로 읽고, 행의 연결을 시작할 때 `restore_link` 가 `last_links` 에 채운다. 그 대상에 새 연결이 설치되면 읽어 둔 값은 더 쓰지 않는다. 자기 직전 연결이 없는 행의 자동 연결은 같은 대상에 저장된 값을 `resume` 에 싣는다(`last_link_of_target`). 다른 행이 양보 통지를 놓친 대상을 되찾지 않게 하기 위해서다. 한 행이 새 연결을 설치하면 `note_installed_link` 가 같은 대상의 다른 행의 `last_links` 항목을 지운다. 그래서 앞서 붙었던 행의 자동 연결도 자기의 옛 번호가 아니라 그 대상의 최신 연결을 싣는다. 다른 행의 자동 연결이 이미 큐에 있고 그 최신 연결을 싣지 않았으면 버린다(`discard_outdated_resumes`). 버린 시도가 뒤늦게 점유 거절을 돌려주면 다음 회차의 관측이 거둔다(`expect_late_occupied_refusal`, `collect_connection_results`). 남의 점유면 대상을 막고, 그 행이 버린 뒤 새로 시작한 자동 시도와 재연결 예약을 거둔다. 거두기 전에 같은 대상의 다른 행이 연결을 또 설치해도 이 거절은 남는다(`forget_late_refusals_of_target`). 재연결 시간이 지나 버린 시도(`expect_late_refusal`)의 늦은 거절은 버린 뒤 같은 대상에 설치된 연결이 무엇이었는지로 가른다. 설치한 행이 버린 그 행이든 같은 대상의 다른 행이든 같다. 자동 연결이 설치됐으면 강제 끊김만 버리고 점유 거절은 남긴다. 남의 점유면 뒤늦게라도 대상을 막아, 그때 붙어 있는 행도 연결은 유지하되 끊긴 뒤 자동으로 다시 붙지 않는다. 붙어 있는 행에는 점유 안내를 남기지 않고, 점유자가 이 앱의 연결이면 아무것도 바꾸지 않는다. 사용자가 요청한 연결이 설치됐으면 둘 다 버린다. 그 행이 사용자가 요청한 연결을 설치하거나 명시적으로 연결하면, 새 연결에 밀려 버린 시도의 것까지 그 행의 늦은 거절을 모두 지운다. 재연결 시간이 지나 버린 시도가 서버에서 받은 번호도 직전 연결로 남긴다. 서버가 그 연결을 양보로 넘기고 통지가 닿지 않았을 때, 다음 자동 연결이 그 번호를 이어야 서버가 알아보고 거절하기 때문이다. 답을 받지 못하고 끝난 링크와 준비된 연결이 해당하고, 만료 때 이미 도착한 것은 `keep_refusals_of_expired_row` 가, 뒤늦게 도착한 것은 `collect_connection_results` 가 남긴다. 다만 버린 뒤 그 행이 사용자가 요청한 연결을 설치하거나 명시적으로 연결했으면 늦은 번호를 받지 않는다. 그 행이 자동 연결을 설치했거나 같은 대상의 다른 행이 자동으로든 명시적으로든 연결을 설치했으면 `Remote.own_links` 에만 넣고 `last_links` 와 저장값은 덮지 않는다. 저장값이 같은 서버의 더 큰 번호일 때도 덮지 않는다(`remember_abandoned_link`). 같은 대상의 더 새 연결에 밀려 버린 시도의 번호는 남기지 않는다. 늦은 강제 끊김 거절은 아무것도 막지 않는다. 이미 실패를 받은 연결은 버리지 않고 같은 회차의 설치 단계가 평소대로 분류한다. 그 행의 `last_links` 항목은 자기 연결의 정리 지연을 가릴 수 있게 그 처리가 끝난 뒤에 지운다(`Remote.superseded_rows`). 재연결 중인 행은 지금 구간의 다음 예약 시도로, 세션 없는 행은 새 첫 연결로 이어지고, 기다리던 run 은 그 결과를 받는다. 재동기화 연결을 버린 행은 같은 회차의 이벤트를 적용한 뒤 재연결 중이 된다. 사용자가 요청한 연결, 끝점을 해석하는 시도, 서버가 이미 받아들인 연결은 버리지 않는다. 저장값에서 가져온 값은 그 행의 `last_links` 에 넣지 않으며, 사용자가 요청한 연결에는 싣지 않는다. 서버 인스턴스를 모르는 연결을 설치하거나 그 대상의 마지막 저장 행을 없애면 저장값도 지운다.
  - 요청에 실을 직전 연결은 연결을 큐에 넣을 때 정해지고 `PendingMirrorInstall.sent_resume` 에 남는다. 명시적 연결이 진행 중인 자동 시도를 만나면 보통은 합류해 그 시도를 명시적 출처로 올린다. 그 시도가 직전 연결을 `explicit` 없이 실어 이미 큐에 들어갔으면 버리고 명시적 시도를 새로 시작한다(`discard_automatic_resume`). 재동기화 연결도 같다. 버린 시도의 늦은 거절은 행을 다시 막지 않고, 그 시도를 기다리던 run 은 새 시도의 결과를 받는다. 서버가 이미 받아들여 설치만 남은 연결은 버리지 않는다. 연결이 살아 있는 행에 온 명시적 연결은 시도를 시작하지 않으므로 그 연결의 `last_links` 에 `explicit` 을 남기지 않는다. 나중에 끊긴 뒤의 재연결은 자동 요청으로 나간다.
- `workspace_locks` + `surface_to_workspace` — workspace 단위 점유. workspace 점유 시 멤버 *터미널* 은 `surface_locks` 에도 동일 holder 로 등록(서버측 placeholder 렌더·입력차단을 surface 단위와 동일 적용). 비터미널은 역매핑으로 같은 점유 주체와 순번을 상속한다. 터미널 입력 스트림은 부여하지 않는다.
- `release` (holder 본인) / `force_detach` (서버 권한 — 로컬 GUI·IPC·CLI·내부 정리, 아래 force-detach 절) / `release_all_for_client`(연결 생존 판정 실패 시 일괄 — workspace + 멤버 + 잔여 surface). 트리거는 4 종: **self-release**(holder 의 명시적 release) · **force-detach**(로컬 사용자·에이전트의 강제 해제) · **EOF-or-TTL**(연결 종료 EOF 또는 attach heartbeat TTL 만료 — 둘 다 `tcp_ipc_server.rs` read 루프(`run_stream_read_loop`)의 오류 분기를 거쳐 `StreamInbound::Disconnected` → `release_all_for_client` 로 합류한다; TTL 은 소켓 read timeout 이 heartbeat 미수신으로 만료되는 경우로, 실제 EOF 와 같은 경로로 연결을 끝낸다. 원인 분류는 로그에만 쓰인다([끊김 원인 로그](#끊김-원인-로그))) · **forwarded-op에 따른 workspace 제거**. 원 holder의 요청은 `app/journal/commands/inbound.rs`에서 admission·구조 commit·필요한 resource 완료를 거친다. `deliver_result`는 원 연결 binding을 확인하고 결과를 먼저 보낸 뒤, workspace가 사라졌으면 `detach_missing_workspace`(사유 `workspace_gone`)로 점유를 정리한다. 남아 있으면 delta를 보내고 성공한 publication 뒤 terminal tap을 연결한다. forward 외의 committed 변경도 `remote/structure_sync.rs::push_structure_changes`에서 사라진 workspace를 같은 `detach_missing_workspace`로 분리한다. 사유가 `workspace_gone`이라 client는 사용자·에이전트의 강제 끊기와 달리 연결 끊김처럼 다룬다.
- **끊긴 holder 는 재attach 를 막지 못한다** (이 문서). inbound 한 배치(`PumpOutcome`)의 적용 순서는 attach 연결이 먼저, 연결 종료 *정리*가 마지막이다 — 끊긴 client 의 잔여 입력 프레임이 그 client 의 점유가 살아 있는 동안 적용돼야 하기 때문이다. 그래서 한 배치에 "C1 끊김" 과 "C2 attach" 가 함께 실리면 C2 가 곧 사라질 C1 의 lock 에 막힌다. 이를 막기 위해 두 pump(`App::apply_stream_outcome` · `boot::headless_stream::apply`)가 배치 **머리**에서 `mark_clients_disconnected` 로 *사실만* 먼저 알리고, `acquire`/`acquire_workspace` 는 자기를 막고 선 holder 가 그 표시를 가지면 그 자리에서 점유를 회수한다. 회수는 경쟁이 있을 때만 하므로 경쟁이 없는 잔여 입력은 그대로 처리된다. 표시는 `release_all_for_client` 가 lock 과 함께 지워 한 배치를 넘지 않는다.
- **입력 격리**: `apply_send_to_surface` 와 terminal broadcast·respawn이 함께 쓰는 `TerminalInputAccess::send` 가 `is_hard_occupied` 면 서버 로컬 입력 거부(tell의 `write_then_submit` 도 같은 검사를 한다), client 입력만 `feed_attached_input` 우회 경로로 PTY 도달. (soft 점유는 write 를 막지 않는다 — hard 만 격리.)
- **점유는 핸드셰이크가 검증된 뒤에만 잡힌다** (이 문서). 점유를 잡는 유일한 진입점은 `dispatch_stream_attach` → `attach_workspace_for_stream`/`attach_surface_for_stream` 인데, 그 **앞에** 라이브러리 handshake(`tcp_ipc_server/stream_connection.rs::handle_stream_connection` 의 `remote_link::accept_handshake`)가 판·토큰·서명·자기 자신을 검사한다. 판이 `remote_link::PROTO`(2)와 다르면(proto 1 요청은 `legacy_protocol`, 다른 값은 `unsupported_protocol`) attach 를 dispatch 하지 않고 거절 ACK 를 보낸 뒤 닫는다 — 점유가 애초에 잡히지 않는다. 없을 때의 문제: 프로토콜이 안 맞는 client 는 그 점유를 **쓸 수 없는데도** 가져가고, 소켓을 닫지 않는 구버전/hung peer 면 아래 EOF 가 오지 않아 heartbeat 제한 시간까지 그 workspace 가 붙잡혀 정상 attach 가 `already_attached` 로 거절됐다. 거는 쪽은 거절 ACK 의 사유(`reason`)로 분기하고, 판 거절은 비호환(`remote_link::classify` 의 `Incompatible`)으로 다룬다.
- 자기 인스턴스와의 연결은 handshake가 거절한다. GUI 요청은 포트에 상관없이 접수하고 연결 결과는 `run.result`와 `remote.refusals`에서 조회한다. 점유는 검증 후에만 생긴다.
  같은 `Refusals`가 행별 안내(`RowNotice`: 이유·대상·연결 대상 `RemoteBinding`)도 보관한다. 자기 자신 거절은 `fail_pending_mirror`(`src/app/attach/attach_client/pending.rs`)가 거절 목록에도 기록하고, 첫 연결의 실패는 `on_first_connect_failed`가, 재연결의 영구 실패는 `on_reconnect_failure`가 남긴다. 실패가 어디서 왔는지(`tasty_remote::pending_connection::FailureOrigin`)로 갈래가 나뉜다. 라이브러리 handshake·연결 실패(`Library`)는 문구를 읽지 않고 라이브러리 분류만 본다. 영구 실패(`remote_link::is_permanent`, 틀린 토큰 등)면 그 안내(비호환은 `incompatible`, 자기 자신은 `self_instance`, 나머지는 `resolve_failure_kind`로 `unresolved` 등)를 남기고 끊긴 행으로 두며, 일시 거절(`busy`)은 상대가 보낸 설명에 도메인 사유가 들어 있어도 백오프로 다시 건다. 다른 client 의 점유로 난 거절은 첫 Control 의 사유 필드에서 읽은 타입(`Occupied{holder, server}`)이며, `own_holder` 가 자기 직전 연결(백오프)·이 앱의 그 밖의 연결(안내만)·남(`hold_occupied_row` 가 대상을 막는다)을 가른다. 이 앱의 그 밖의 연결은 다른 행의 연결과, 이 실행에서 기억했다가 `last_links` 에서 지우거나 덮은 연결(`Remote.own_links`)이다. ACK 뒤 attach 결과 Control 의 나머지 거절(`Message`)만 사유 문구로 분류한다(`connect_failure_kind`: `workspace_not_found`→`remote_workspace_missing`, `mirror_workspace`). 대상 변경(팝업·`new_workspace` 연결과, 팝업에서 고른 형상이 남은 저장 행의 연결만 대조한다)은 handshake 뒤 이쪽이 판정한 것(`transport::TargetChanged`)과 서버가 `expect_instance`로 거절한 것 모두 `Message`라 같은 함수가 `target_changed`로 분류한다. 팝업이 넘겨받은 저장 행의 첫 연결이면 그 안내가 행에 남는다. 없는 프로필은 `resolve_attach_way`가 `auto_attach/notice.rs::ProfileNotFound`로 돌려줘 `profile_missing`으로 구별하고, 숫자 포트만 게시한 상대(`remote_link::is_incompatible`)는 `incompatible`, 나머지 해석 실패(SSH 포트 발견과 터널의 대상 불일치 포함)는 `unresolved`다(`notice.rs::resolve_failure_kind`). `poll_auto_attach` 끝의 `sync_row_notices`가 창과 parked engine의 지금 행 연결 대상과 다른 안내를 지우고, 안내 세대가 바뀐 창의 `MainViewState.attach_notices`에 넘긴다. pending mirror 설치 성공이 그 행의 안내를 지운다. 창 쪽 사본(`adapters/ui/attach_notice.rs`)은 사이드바 행 표지와 연결 팝업이 읽는다. 안내를 띄우는 배너는 없다.

## 조회 팝업과 연결 시도의 소유

원격 workspace 조회·생성의 socket, SSH tunnel, attempt worker는 `tasty-remote::Remote`가 소유한다. 팝업은 목록과 요청 ID만 보관한다. App은 Browse 요청이 생성된 View identity와 EngineId를 고정하고, Connect에서 같은 원본을 확인한 뒤 PendingMirrorInstall로 전달한다. 연결 결과로 표시를 바꿀 때도 원 View와 selection generation을 확인한다.

저장된 행 연결의 SSH probe는 원 AttemptToken의 취소 scope에서 실행한다. 원 engine이나 행이 사라지거나 사용자가 연결을 끊으면(`remote.row_tokens`의 행 토큰 교체) 진행 중 시도를 취소하며, 늦게 받은 결과로 현재 연결을 덮지 않는다. 조회 결과 큐가 가득 차면 worker가 원 결과를 보유해 기다리되 취소 시 빠져나온다. 준비된 attach 연결은 실제 I/O retirement receipt를 App이 수집하도록 별도 bounded 결과 큐로 전달한다.

UI 대기 기한과 worker 종료는 별개다. 기한 만료는 취소 요청이며, Remote의 종료 관측은 실제 thread join 및 연결 retirement receipt를 사용한다. 원 raw 입력을 새 connection epoch에 재전송하지 않는다.

원격 프로필 감지는 AppServices의 `ProfileDetections`가 GUI와 IPC에서 함께 실행한다. 최대 8개 probe worker를 소유하고, 완료 후 시작 때의 프로필과 현재 항목이 같을 때만 감지 결과를 저장한다. 삭제·편집된 항목과 무관한 다른 프로필을 시작 snapshot으로 덮어쓰지 않는다. GUI의 프로필·Passkey 저장과 파일 읽기는 `remote_tool_files`가 실행하며, 비밀 표시 응답은 원 View와 팝업 identity에만 적용한다.

SSH의 `request_cancel`은 취소 flag만 설정한다. 실제 자식 kill/reap는 probe worker가 수행하고, 기존 동기 `cancel` API와 구별한다. worker가 끝나기 전에는 종료 완료로 표시하지 않는다.

이미지 업로드 worker는 Remote의 attempt 예산과 실제 join 관측에 포함된다. bulk 채널은 부모 attach 링크 아래에서 `Link::open_bulk_with_cancel`로 열며 원 attempt의 취소 신호로 진행 중인 handshake를 깨운다. 부모 링크의 잠금 대기 시간은 별도다. 열린 채널의 닫개를 원 attempt에 등록해 취소가 부모 링크를 닫지 않도록 한다. 업로드 결과를 붙여넣을 때는 원 connection epoch·remote/local mapping·terminal physical generation과 원 View identity를 함께 확인한다.

OS 화면 캡처는 App의 ScreenshotWorkers가 최대4개 worker를 소유한다. 현재 OS API에 취소 handle이 없으므로 종료 때 신규 요청을 막고 실제 완료한 worker만 join한다. 남은 수는 미완으로 보고하며 원 engine/View가 사라진 결과를 새 창이나 클립보드에 적용하지 않는다.

연결된 SSH tunnel은 `ClientTransport`가 내려갈 때 기존 ConnectionWorkers 회수 작업으로 넘긴다. 조회 취소·늦은 endpoint 결과·연결 admission 거절도 Remote가 별도 retirement receipt로 tunnel을 넘긴다. App 스레드에서는 tunnel의 blocking Drop을 실행하지 않으며, child wait 결과를 확인한 뒤에만 회수 receipt를 완료한다. 미완 retirement가 예산에 도달하면 새 연결 시도를 거절한다. CLI의 동기 SSH 터널 Drop 계약은 유지한다.

서버의 attach 출력 구독은 RemoteState가 receiver를 소유하고 정상 engine pump에서 전달한다. 한 pump는 모든 구독을 합쳐128 events/약1MiB를 처리하고 남은 일은 기존 waker로 예약한다(마지막 단일 event는 바이트 예산을 넘길 수 있다). 별도 tap forwarding thread를 만들지 않는다. 구독은 terminal physical generation·점유 granted_seq·StreamHub registration에 묶이고, 서로 다른 원본이면 receiver만 버린다. 이 정리는 PTY 입력이나 parser를 종료하지 않는다.

`Terminal::snapshot_and_stream`은 snapshot·행/열·ordered Output/Resize receiver를 같은 parser lock에서 만든다. 구독당 256개 event/1MiB를 넘으면 이미 큐에 든 prefix 뒤 Loss 한 번을 전달하고 종료한다. Remote는 선언과 무관하게 원 registration에 `Loss { frames: 1 }` 통지를 시도하고 그 연결만 끊는다. client는 다시 붙어 새 snapshot으로 재동기화한다(아래 "client 에게 공백을 알린다"). 느린 소비자가 parser를 블로킹하지 않으며 GUI 없는 서버도 같은 primitive를 쓴다. 기존 snapshot_and_tap API는 유지한다.

mesh context도 원 granted_seq·StreamHub registration·activation에 묶는다. holder나 grant가 바뀌면 이전 raw 입력과 texture/frame dedup 상태를 버린다. 입력은 구독마다 최대 1,024개 이벤트를 보관한다. 일반 입력은 합계 1 MiB까지, 조립한 큰 입력은 한 묶음까지 함께 보관하고, 다음 전송에서 둘 다 비운다. 대기 한도를 넘으면 원 연결을 끊는다. window의 로컬 geometry와 parked/headless의 context pump 역할은 유지한다.

bulk·capture 수신 내용은 연결별 owned 임시 파일에 순서대로 기록하고 commit에서 목적 파일로 복사한다. bulk의 폴더 용량 확인과 복사는 메인 루프 밖에서 접수 순서대로 하나씩 하므로(아래 "요청한 파일 일의 실행") 뒤 전송은 앞 전송이 저장한 파일을 센 뒤에 판정된다. 용량 확인이 끝나기 전에 온 조각은 임시 파일에 받아 두고, 용량을 넘으면 사유를 회신한 뒤 다음 조각이나 commit에서 등록되지 않은 전송처럼 거절한다. `max_mb`보다 큰 전송은 폴더를 세지 않고 바로 거절한다. 파일 전체를 Vec에 누적하지 않으며 IPC 큐 바이트 상한을 새 파일 크기 제한으로 사용하지 않는다. bulk의 기존 `remote_transfer.max_mb` 폴더 용량 정책은 유지한다. bulk는 declared total_size와 연속 seq를 검사하고, 잘못된 순서·길이·임시파일 I/O 실패는 명시 실패와 원 연결 종료로 처리한다. 동시에 열어 둔 미완 전송의 내부 입장 예산은 종류별256개다.

전송은 시작 때의 StreamHub registration과 workspace holder/granted_seq에 묶인다. bulk는 그 holder가 bulk 채널의 부모 attach 연결이어야 한다(수락 때 부모 grant와 대조한 부모 번호를 StreamHub bulk 결속에 함께 둔다). commit 시 그 관계가 사라졌으면 이전 전송을 현재 holder의 성공으로 저장하지 않는다. 취소·TTL·disconnect·engine 소멸은 owned 임시 파일을 지운다. 프로세스가 강제 종료되면 OS 임시 폴더에 파일이 남을 수 있으며, 이 경로는 재시작 복원용 영속 전송으로 취급하지 않는다.

### 요청한 파일 일의 실행

서버의 `list_dir`·`git_query`·`markdown_content` 조회와 bulk 전송의 용량 확인·저장은 `src/remote/host_jobs.rs`의 `HostJobs`가 worker에서 실행한다. GUI와 헤드리스가 같은 것을 쓴다. 메인 루프는 점유 확인과 대상 결정만 한다.

- 순서: 조회는 연결마다 줄이 하나라 한 연결의 조회는 물은 순서대로 답한다. 점유가 없거나 입력이 잘못되어 메인 루프에서 거절한 조회도 같은 줄로 답하므로 앞 조회를 앞지르지 않는다. 파일 전송은 모든 연결이 줄 하나를 쓴다. 조회와 전송, 서로 다른 연결 사이의 순서는 정하지 않는다.
- 상한: worker는 8개, 줄 하나에 기다리는 작업은 512개다. 접수하지 못한 요청은 줄을 거치지 않고 바로 답한다. 상한을 넘은 요청의 사유는 `server is busy with earlier requests`다. 응답 없는 마운트에 걸린 연결은 자기 줄과 worker 하나만 쓴다.
- 연결 끊김: 끊긴 연결을 정리할 때 아직 시작하지 않은 조회를 버린다. commit을 접수한 전송은 연결이 끊겨도 저장한다.
- 종료: 시작하지 않은 조회는 버린다. 접수한 전송은 종료 기한 안에서 끝나기를 기다린다.

## 초기 스냅샷 + delta

attach 직후 서버가 현재 visible 화면을 `snapshot_and_stream` 으로 구독 등록과 같은 lock 안에서 **1회** 직렬화 push(셀 속성 + 현재 펜 + 커서 + 모드 복원. vertical_align과 하이퍼링크는 칸과 펜 모두 제외). 이후 변화는 output tap delta(Data 프레임). 모드는 alt-screen(켜짐 1049h, 꺼짐 1047l)·DECCKM(1)·bracketed paste(2004)·마우스 트래킹(1000/1002/1003)·SGR 마우스(1006)·포커스 보고(1004)·커서 표시(25)를 켜짐과 꺼짐 모두 명시해 보낸다. 재동기화는 같은 mirror 에 snapshot 을 다시 넣으므로, 켜진 모드만 보내면 끊긴 사이 원본이 끈 마우스 트래킹이 mirror 에 남아 mirror 가 셸에 마우스 보고를 입력한다. alt-screen 꺼짐에 1049l 대신 1047l 을 쓰는 것은 1049l 이 저장 커서를 소비해, 이미 primary 인 mirror 에서 원본과 같이 남아 있던 저장 커서를 지우기 때문이다. 1047l 이 지키는 범위는 화면 복원과 원본·mirror 에 이미 같은 저장 커서까지다. 끊긴 사이 원본만 1049l 을 받아 mirror 에만 저장 커서가 남은 경우는 고치지 못해, 다음 1049l 에서 둘의 커서가 갈릴 수 있다. 마우스 비트는 켜는 것을 먼저 보내 실효 트래킹이 꺼짐을 거치지 않게 한다(거치면 mirror 만 캡처 안내를 다시 준비한다). 시험은 `crates/tasty-terminal/src/tests.rs` 의 `snapshot_as_vt_*` 재동기화 시험들이다. client 는 받은 바이트를 PTY 없는 mirror 터미널(`Terminal::new_detached` + `feed_bytes`)에 먹여 같은 termwiz 파서로 grid 재구성.

## workspace mux

한 연결로 N 터미널 출력을 나르므로 workspace 모드 Data 프레임은 **surface-prefixed**(`encode_mux`/`decode_mux`). surface 단위 단일 연결은 prefix 없음. attach 직후 서버가 `attached_workspace` Control 로 트리(분할 방향/비율) + per-surface 디스크립터를 보내고, client 는 원격↔로컬 surface_id 재매핑으로 트리를 재구성한다. client(GUI `crates/tasty-remote/src/transport.rs`, CLI `crates/tasty-cli/src/local/attach.rs`)는 attach 연결의 첫 Control 이 `attached_workspace`(단일 surface 면 `attached`) 또는 `attach_error` 라고 보고, 그 밖의 event 가 먼저 오면 attach 전체를 실패시킨다. 그래서 서버는 descriptor 전에 다른 Control 을 보내지 않는다. 점유는 `attach_activation::begin` 에서 잡히고 terminal 활성화가 끝난 `poll` 에서야 descriptor 가 나가므로, 그 사이의 점유는 준비 안 됨(`AttachLock.ready = false`)이다. Busy tick 의 상태 전송(`busy_activity_forwards`·`attention_forwards`·`surface_cwd_forwards`)은 준비된 lock 만 보는 `ready_locks_snapshot` 으로 후보를 만든다. 준비 전 점유는 후보에서도 전송 캐시에서도 빠지므로, 준비된 뒤 descriptor 다음 Busy tick 에서 점유 터미널마다 busy·attention·cwd 의 그때 값이 최초 값으로 한 번씩 나간다. 순서는 `src/app/attach/attach_activation/tests/order_tests.rs` 가 begin → Busy tick → poll → Busy tick 으로 재현해 본다. 문서 변경 신호(`markdown_changed`)·자식 통지(`child_notice`)·역점유 요청(`request_offer`)처럼 서버가 먼저 보내는 사건도 `ready_workspace_holders`·`ready_workspace_holder` 로 수신자를 고른다. 문서 변경은 descriptor 와 그 뒤의 조회가 담고(`first_event_tests.rs`), 자식 통지는 준비된 뒤에 나가며, 역점유 요청은 요청한 쪽에 오류로 답한다.

per-surface role 은 6종:

- `{remote_id, role:"terminal", cols, rows}` — mirror 가능한 터미널.
- `{remote_id, role:"mesh", kind, plugin_id, display_name, bed_focus}` — 같은 plugin 소유의 egui-mesh 로 등록된 kind(mesh mirror, 아래 절). `bed_focus` 는 서버의 소유 plugin 이 그 kind 에 선언한 능력이다. client 는 이 값으로 포커스를 바탕과 leaf 위 띠 중 어느 쪽으로 보일지 정한다([포커스 표현](../design/policies/focus.md#surface-포커스-표현)). client 는 미지 kind 를 `mesh` 로 접어 자기 등록부로 이 값을 알 수 없다. 값이 없는 옛 서버나 불리언이 아닌 값은 거짓(띠)으로 읽고, 옛 client 는 이 필드를 무시한다.
- `{remote_id, role:"explorer", root}` — root는 활성 탭의 현재 디렉토리이며 목록은 `list_dir` 채널로 lazy 조회([원격 attach (Remote attach)](../features/remote-attach/index.md)).
  점유 중인 탐색기는 선택 필드 `explorer_navigation`에 점유 번호 `grant`, 순서대로 나열한
  경로 쌍 `tabs: [[cwd, root], ...]`, 활성 탭 인덱스 `active`를 제공한다. 이를 받은 client는
  이동 시 `{event:"explorer_navigation", surface_id, state}`로 같은 구조를 돌려준다.
  서버는 현재 연결과 점유 번호가 일치할 때만 절대 경로를 적용한다(1~128탭, 경로 합계 64 KiB 이하).
  재연결 시 서버의 탭을 복원한다. 선택·스크롤은 공유하지 않는다. 필드가 없으면 root만 사용한다.
- `{remote_id, role:"markdown", kind, file, display_name}` — 소유 plugin 이 `mirror_content` 를 선언한 kind 의 문서. `kind` 는 서버 surface 의 kind 이고, role 이름 `markdown` 은 빌드 시기가 다른 양쪽이 짝을 맞추도록 그대로 둔 wire 값이다. 원문은 안 싣고 `markdown_content` 채널로 lazy 조회(아래 절, [원격 attach (Remote attach)](../features/remote-attach/index.md)). `file` 은 표시·제목 전용 opaque 문자열이라 client 가 그 경로로 자기 로컬 파일을 열지 않는다. 값은 plugin 의 `surface.create` snapshot 에서 오는데 그 도착이 `tab.create` 반환이나 convert 직후의 역반영보다 뒤다(핸드셰이크·역반영은 동기 경로라 host 가 기다리지 않는다). 그래서 snapshot 이 오기 전에는 서버 `RemoteSurface` 가 생성 인자의 `file` 을 대신 알린다(`attach_content_info`). 이 폴백이 없으면 갓 연·갓 변환한 surface 의 `file` 이 빈 문자열로 가고, 원문 조회도 빈 문서로 답해 mirror 가 reload 전까지 빈 문서를 보인다. 생성 인자에 `file` 이 없던 surface 는 여전히 빈 값이며 wire 상 "파일 없이 열린 surface" 와 같다. 원문은 아래 채널로 가져온다.
- `{remote_id, role:"html", kind, plugin_id, display_name, source, source_generation}` — HTML viewer 를 협상한 연결에서 소유 plugin 이 `mirror_viewer`·`remote_http_serve`·`address_band` 를 모두 선언한 kind. `project_html_entry_roles`(`src/remote/html_descriptor.rs`)가 placeholder 를 이 role 로 바꾼다([HTML 전송 계약](html-transfer.md)).
- `{remote_id, role:"placeholder", kind}` — 그 외 비-터미널, mirror 불가.

이 role 분류는 `build_workspace_tree_surfaces`(`src/remote/server.rs`)가 만든다. mesh 와 markdown 은 **두 단**이다 — `tasty-model` 이 `Surface::attach_mesh_info()`/`attach_content_info()` 로 후보만 모으고(crate 가 앱의 등록부와 허용 목록을 모른다), 앱 계층이 `is_registered_egui_mesh_kind`(등록부 대조)/`content_mirror_candidates`(소유 plugin 이 그 kind 에 `mirror_content` 를 선언했는가)로 재검증해 떨어진 후보를 placeholder 로 내린다.

## 입력 처리 확인과 View의 선행 배치

workspace descriptor의 `ipc.stream.input-ack`는 `InputCheckpoint{sequence}`와
`InputProcessed{sequence}`를 지원한다는 뜻이다. 프로토콜 동등 비교값은 바꾸지 않는다.
클라이언트는 사용자 입력을 큐에 넣은 뒤 확인 지점을 보낸다. 연결당 현재 확인과 후속
입력 묶음만 보관하며 후속 묶음의 최초 입력 시각을 유지한다. 서로 다른 surface의 송신 순서는
접수 시각 순서와 다를 수 있으므로 현재·후속 묶음 전체의 최소 접수 시각을 표시한다.
ACK가 확인하는 wire 순서 범위는 시각 정렬로 바꾸지 않는다. 에이전트 쓰기와 터미널의
자동 응답은 사용자 확인을 시작하지 않는다. 실패한 연결의 입력은 새 연결에 재생하지 않는다.

`PumpOutcome.input_events`는 Data·MeshContext·MeshInput·확인 지점을 받은 순서대로
유지한다. GUI·headless의 메인 루프가 그 순서로 전달한 뒤 확인 지점에 답한다. 확인은
PTY writer flush·셸 소비·명령 종료·렌더 완료를 보장하지 않으며, 대상 거절은 기존 오류
경로를 따른다. GUI는 `src/app/attach/attach_input.rs`, headless는 `src/boot/headless_stream.rs`가
이 순서로 적용한다. reader는 유효한 연결의 ACK를 즉시 관측한다. 구조 Delta의 ID 예약이
Pending이라 뒤 이벤트가 보류되어도 입력 확인 수명은 그 보류에 묶이지 않는다.

사용자 생성 요청은 `state::attach_pending`의 View draft에만 선행 배치한다. 별도
PendingId로 식별하며 CoreState·journal·surface 저장소에 임시 도메인 객체를 넣지 않는다.
실제 leaf와 임시 leaf는 같은 분할 기하를 사용한다. 기존 terminal은 대기 중 좁아진 화면에
잘라 그리고, 임시 분할을 이유로 원격 PTY를 resize하지 않는다. 입력 대상 조회는 선택된
임시 영역에서 None을 반환한다. IME는 조합 시작의 선택·임시 선택 세대를 확인한다.

서버가 사용자 생성을 거절하면 보이는 임시 탭·분할을 같은 자리의 오류 표시로 바꾼다.
오류 자리는 명령을 보관하거나 실행하지 않는다. 닫기 버튼이나 선택된 오류 자리의
`close_active`·`close_surface`는 그 자리만 제거한다. 실행 중인 이웃과 서버의 구조는 유지한다.
연결이 바뀌거나 기준 화면이 사라지면 그 자리를 정리한다. 결과가 불명확한 요청은 거절로 간주하지 않는다.

명령 대상 조회(`command_surface_target`)는 선택된 생성 대기 draft를 `Pending(PendingId)`로 돌려준다.
도구·팔레트·plugin 명령 단축키·`debug.tool.invoke`의 popup 동작과, 변환 대상 없이 연 변환 입력
popup(새 탭용)은 그 draft에 걸어 둔다(`attach_pending::deferred`). 변환 입력 popup은
선언 범위와 관계없이 걸고, 열 때 kind를 다시 찾아 없으면 경고 로그를 남기고 버린다.
surface 하나를 대상으로 하는 내장 액션(`find`, `refresh`, `convert_surface`,
`convert_to_explorer`, `enter_copy_mode`, `select_all`, `copy_path`, 탐색기의 `explorer_refresh`·
`explorer_go_up`·`explorer_back`·`explorer_forward`·`explorer_focus_address`·`explorer_toggle_preview`·
`explorer_toggle_hidden`·`explorer_properties`·`explorer_new_folder`·`explorer_new_file`·`explorer_rename`·
`explorer_trash`·`explorer_undo`·`explorer_redo`)도 단축키·더블탭·팔레트로 입력하면 걸어 둔다. 목록 이동과
선택 키(`explorer_cursor_*`, `explorer_extend_*`, `explorer_open`, `explorer_clear_selection`)와
복사·잘라내기·붙여넣기는 입력 성격이라 걸지 않는다. 걸 때
draft가 만들 surface kind가 그 액션을 받는지 본다(`find`는 terminal·explorer, `enter_copy_mode`는
terminal, `explorer_focus_address`는 explorer와 주소 띠(`address_band`)를 선언한 kind, `select_all`·`copy_path`와 나머지 탐색기 액션은
explorer, 변환·`refresh`는 모든 kind). 받지 않는 액션은 걸지 않고 info 로그만 남긴다. 실행 때 생성된
surface의 kind가 접수 때와 다르면 버린다. 선택 항목·이동 이력처럼 실행에 필요한 상태는 생성된 surface의
그때 상태를 쓰고, 상태가 없어 아무것도 하지 않았으면 info 로그를 남긴다. 클립보드·복사 모드·파일 작업처럼
창이 가진 것이 필요한 액션(`copy_path`, `enter_copy_mode`, `explorer_rename`, `explorer_trash`)은 그
창이 다음에 그릴 때 실행한다. 이 액션들은 생성된 surface를 인자로 받는 같은 함수로 실행하고 실행 때
포커스를 다시 읽지 않는다.

팔레트의 호스트 명령은 Enter 때 정한 대상(surface 또는 draft)으로 실행한다. 대상이 draft면 위처럼 걸거나
로그만 남기고, 그 사이 draft가 끝났으면 버린다. 대상이 surface이고 그 kind가 액션을 받으면 그
surface에서 실행한다. 받지 않으면 액션 ID 처리(`dispatch_action_by_id`)로 넘기지 않는다. 그 처리는 전달받은
Enter 대상으로 실행하므로, 넘기면 그 kind가 받지 않는 액션을 그 surface에 실행하게 되기 때문이다. info 로그만 남기고 끝내되, 그 surface에서 뜻이 있는 둘은
그 surface로 실행한다. html·markdown의 `select_all`은 그 페이지의 전체 선택이고, 터미널이 아닌 surface의
`enter_copy_mode`는 그 surface에 터미널이 아니라는 안내를 띄운다(단축키 경로와 같은 안내). surface
하나를 대상으로 하지 않는 명령(닫기·이름 바꾸기·탭 이동·프리셋·workflow 목록·파일 열기 등)도 Enter 때 정한
workspace·pane·탭으로 실행하고, 실행할 때 포커스를 다시 읽지 않는다. 그 사이 대상 workspace·pane·탭·surface가
사라졌으면 다른 대상으로 넘기지 않고 info 로그만 남긴다.

draft가 선택된 동안에는 기존 대상으로 넘어가지 않는다. `close_pane`·`close_active`는 활성 workspace
닫기로 넘어가지 않고, `rename_tab`·`apply_tab_preset`·`screenshot_to_clipboard`는 pane에 남은 기존 탭을
대상으로 잡지 않으며, 탐색기·html 주소창 단축키는 그 뒤의 기존 탐색기를 바꾸지 않는다. 모두 아무것도
하지 않고 info 로그만 남긴다. 이 동안 surface 종류(`focused_surface_type`)는 없음이라, 초안 뒤의 기존
surface 종류로 고르는 키(탐색기 목록 키 등)도 그 surface를 대상으로 잡지 않는다. zoom은 초안이 만들
kind에 걸고, 생성된 surface의 kind 글꼴에 적용한다. 생성이 실패하면 버리고 info 로그를 남긴다.

구조 명령(분할·새 탭·닫은 항목 복원)은 명령이 다루는 단위로 대상을 정한다. 그 단위가 이미 있으면 바로 보내고,
draft가 만들 단위면 걸어 두었다가 생성된 surface(또는 그 pane)를 명시해 실행한다.

| draft가 만드는 것 | pane 명령(pane 분할·새 탭·복원·plugin surface 열기) | surface 분할 |
|---|---|---|
| 새 탭 | draft가 기댄 기존 pane에 바로 보낸다 | 걸어 두고 생성된 surface를 나눈다 |
| surface 분할 | draft가 기댄 기존 pane에 바로 보낸다 | 걸어 두고 생성된 surface를 나눈다 |
| 새 pane | 걸어 두고 생성된 surface의 pane에 보낸다. cwd 원본은 그 surface다 | 걸어 두고 생성된 surface를 나눈다 |

plugin surface 열기(도구 메뉴·명령 팔레트·명령 단축키의 `open_surface` 동작)도 pane 명령 열을 따른다. 바로 보내면
그때 `command.invoked`를 알리고, 걸어 두면 생성된 surface에서 실행할 때 알린다. 바로 보내는 경우의 pane과 cwd 원본은
입력 때(팔레트는 Enter 때) 초안이 기댄 pane과 초안 뒤 탭에서 골라져 있던 surface다. 팔레트는 이 값을 App의 처리
큐에 그대로 싣고, 큐를 처리할 때는 초안이 아직 기다리는지만 판정한다. 그래서 그 사이 초안 뒤 탭의 선택이 바뀌어도
원본은 바뀌지 않고, 초안이 끝났으면 실행하지도 알리지도 않는다.

생성이 실패하거나 draft가 사라지면 걸어 둔 구조 명령도 info 로그를 남기고 버린다. 입력 때 이미 끝난 draft가
대상이면 걸지도 보내지도 않는다. 파일 열기 결과 탭은 걸지 않고 draft가 기댄 기존 pane에 연다. 원격(mirror)으로
넘기는 새 탭·pane 분할의 cwd 원본(`inherit_cwd`)은 입력 때 정한 surface다. 입력 뒤 같은 pane의 선택 탭이
바뀌어도 원본은 바뀌지 않는다. 넘기기 전에 그 surface가 닫혔으면 로컬 처리와 같이 상속 안 함(`"none"`)을 싣는다.
사라진 원본을 실어 원격이 생성 전체를 거절하게 하지 않는다. 변환은 입력 시점에 정한 surface를
대상으로 하므로 다른 draft가 선택돼 있어도 거절하지 않는다(걸어 둔 변환을 생성된 surface에서 실행할 때도
같다). 정산이 생성 draft를 local surface로 끝내면(`applied`,
`applied_before_result`) 선택·포커스 여부와 무관하게 그 surface로 실행 목록에 옮긴다. 실패한 draft와 `retain`이
지우는 draft(epoch 종료·anchor 사라짐)와 합쳐진 스냅샷으로 접힌 draft의 명령은 info 로그를
남기고 버린다. 실행은 App의 팝업 열기 단계가 접수 순서대로 하고, 그 surface가 이미 없으면 버린다. 창 액션은
창이 다음에 그릴 때 실행하므로, 같은 draft에 창 액션이 실행을 기다리는 동안 그 뒤에 접수한 명령은 실행 목록에
남겨 두었다가 창 액션이 실행된 다음 틱에 실행한다.

`StructuralResult.created_surface_id`는 서버가 생성 결과에서 알고 있는 정확한 remote ID다.
이 필드를 모르는 peer는 무시하고, 옛 서버는 생략한다. 성공 결과와 Delta의 실제 적용을
모두 확인한 요청만 완료한다. 생성 ID가 없으면 요청 종류·원래 anchor의 pane/tab·분할 축과
신규 leaf의 종류를 대조하며, 그 범위에서 요청과 생성 객체가 하나로 대응할 때만 연결한다.
무관한 영역의 Delta나 아직 송신하지 않은 요청은 이 연결의 근거가 아니다. 합쳐진 스냅샷은
실제로 겹칠 수 있는 송신된 임시 영역만 접는다. 어느 요청의 생성인지 모호하면 확정 구조를
보이고 요청 확인은 남기며 임의의 surface를 선택하거나 완료로 처리하지 않는다. 원 View·선택·epoch가 바뀐 결과는
다른 View나 새 연결의 선택을 바꾸지 않는다.

`StructuralResult.history_omitted`는 성공한 원격 사용자 닫기가 닫은 항목 기록에 내용 없이 남긴
terminal 수다([닫힌 항목 복원](../features/closed-tab-restore/index.md#내부-동작)). 서버는 처음 확정한
회신에만 싣고 idempotent replay 회신과 옛 서버는 생략한다. client는 연결 epoch·op_id에 대응하는
아직 정산하지 않은 사용자 요청의 View를 먼저 찾고, 그 View가 현재 창과 같을 때만 경고 toast로
한 번 알린다. 요청한 View가 사라졌거나 바뀌었으면 생략하며, parked engine에도 표시하지 않는다.
원 요청 View 확인은 결과 정산 전에 수행한다. 이 필드를 모르는 옛 client는 무시한다.

`StructuralResult.undo_save_failed`는 원격 디스크 공간 부족으로 닫은 항목의 복원 기록을
저장하지 못했을 때만 참이다. 닫기 자체는 성공했으므로 `ok`는 참으로 유지한다.
처음 요청한 창에만 한 번 경고한다. 재전송과 옛 서버에서는 필드를 생략한다.

`StructuralResult.workspace_closed`는 이 op의 적용이 대상 원격 workspace를 없앴을 때만 `true`로 싣는다.
마지막 surface 닫기가 탭·pane을 거쳐 workspace까지 넓어진 경우와 workspace 닫기가 해당한다. 값은 그 op에
커밋된 닫기 결과(`RetirementPlan.removed`)에서 오고, 회신 시점에 workspace가 없다는 관찰에서 오지 않는다.
그래서 부분 닫기 뒤 다른 op가 남은 surface를 닫아 workspace가 없어져도 앞 op의 회신에는 싣지 않는다.
옛 서버는 보내지 않고 옛 client는 무시한다.
`output.rs`는 결과와 Delta를 받은 순서대로 `user_waits.rs`의 정산을 호출하고, 정산이 돌려준
local surface만 포커스한다. 클라이언트의 사용자 입력 확인은 입력이 실제로 surface에
전달됐을 때만 시작한다.

대기 중인 draft·응답이 있는 workspace의 사이드바 항목은 `crates/tasty-sidebar/src/loading.rs`가
`loading_overlay_delay`가 지난 뒤에만 로딩 overlay로 덮는다. 지연 전에는 그 시각에 다시 그리도록
예약한다.

## 접수 회신 붙여넣기

workspace descriptor의 `ipc.stream.input-receipt`는 서버가 서버 파일 경로 하나를 대상 PTY에
붙여넣고 그 접수 결과를 요청마다 회신한다는 뜻이다. `InputProcessed`는 거절된 입력에도 오므로
붙여넣기가 실제로 들어갔는지 판정하는 데 쓰지 않는다. 프로토콜 동등 비교값은 바꾸지 않는다.

- **사용 표시**: 이 기능을 쓰는 연결은 `InputReceiptOptIn{}`을 보낸다. 서버는 받은 연결만 표시하고
  (`StreamHub::enable_input_receipt`), 표시는 연결이 끝나면 사라진다. 표시하지 않은 연결(CLI attach, 구 client)은
  새 메시지를 하나도 받지 않고, 토큰 때문에 연결이 끊기지도 않는다.
- **대상 토큰**: 서버는 터미널 구독을 만들 때마다(attach, workspace의 새 터미널 tap, 같은 surface의 터미널이
  교체된 뒤 다시 tap) 새 토큰을 발급한다. 표시한 연결에는 출력 snapshot 다음에 `InputTarget{surface_id, token}`으로
  알리고, 표시를 받는 순간 그 연결의 지금 구독마다 같은 메시지를 보낸다. 토큰은 구독
  (`src/remote/subscription.rs`의 `Subscription`)에 묶여 있어 그 연결·grant·터미널 세대가 그대로일 때만 맞는다.
  단일 surface 연결에서 터미널만 교체되면 다음 출력 poll이 새 터미널을 구독해 화면과 새 토큰을 보낸다.
  연결이나 점유가 바뀌면 구독을 이어받지 않는다. 옛 토큰으로는 새 터미널에 붙여넣을 수 없다.
  표시한 연결에 토큰을 넣지 못하면 서버는 그 연결을 끝낸다.
- **요청**: `ReceiptedPaste{epoch, sequence, surface_id, target_token, path}`는 그 surface의 마지막 토큰과 경로를
  싣는다. 완성된 입력 바이트는 싣지 않는다. `PumpOutcome.input_events`에서 Data·MeshInput·확인 지점·사용 표시와
  같은 순서로 처리된다.
- **접수**: GUI(`src/app/attach/attach_input.rs`)와 headless(`src/boot/headless_stream.rs`)는 같은 함수
  (`remote::subscription::admit_receipted_paste`)로 판정한다. GUI는 그 구독을 가진 engine을 넘기고, 가진 engine이
  없으면 engine 없이 부른다. 검사 순서는 표시, 토큰이 그 연결의 구독 것이고 그 구독의 grant·터미널 세대·연결이
  지금 것인지(출력 poll과 같은 판정), 일반 attach 입력과 같은 holder·준비 검사, 입력 접수다. 쓰기는 터미널 상태 잠금 하나 안에서 bracketed paste 모드를 읽고 경로를 감싸
  입력 큐에 넣는다(`Terminal::try_send_paste_with_ack`).
- **회신**: 요청마다 같은 `epoch`·`sequence`의 `InputReceipt{accepted, reason}`를 한 번 보낸다. 수락은 PTY
  입력 경로가 쓰기를 받았다는 뜻이고 셸 소비·명령 완료가 아니다. 거절 사유는 검사 순서대로 `unsupported`(사용
  표시 없음), `target_retired`(구독이 없거나, 토큰이 다르거나, 구독의 grant·터미널 세대·연결이 지금 것이 아님. 점유를
  푼 연결도 여기에 든다), `not_holder`(구독은 지금 것이지만 holder·준비 검사를 통과하지 못함),
  `input_closed`(입력 경로가 쓰기를 받지 않음)다. [구조 변경 적용이 멈춘](../architecture/ipc-server.md#원칙과-현재-동작)
  서버는 표시가 있는 연결의 요청을 검사하지 않고 `input_closed`로 거절한다.
- **회신을 넣지 못할 때**: 송신 큐가 가득 차 회신을 넣지 못하면 서버는 그 연결을 끝낸다
  (`StreamHub::reply_input_receipt`). 회신 없이 끝난 연결의 요청은 결과를 알 수 없다.
- **구버전**: 구 client는 표시를 보내지 않으므로 새 메시지를 받지 않는다. 구 서버는 capability를 알리지 않고
  표시를 모르는 variant로 버린다. GUI client는 capability가 있는 연결에만 표시를 보낸다. 대기열 실행을 시작할 때 연결과 구독 토큰을 고정하고 각 업로드 뒤에 다시 검사한다. 회신의 epoch와 sequence가 모두 같아야 다음 항목을 처리한다. 요청 송신 후 연결 종료나 30초 무응답은 결과 불명으로 기록한다.

## 키 인코딩은 서버 PTY를 따른다

mirror 키 입력은 서버 PTY에 그대로 들어가므로 수식키가 붙은 줄바꿈 키의 인코딩을 클라이언트 OS로 정하면 안 된다. Windows client가 ConPTY용 win32-input 시퀀스를 Linux PTY로 보내면 Claude Code 같은 응용 프로그램이 이를 Enter로 읽어 Shift+Enter가 제출이 된다.

- **서버**: workspace attach descriptor의 `pty_input`에 `win32-console`(Windows) 또는 `vt`(그 밖)를 싣는다(`tasty_ipc::stream::local_pty_input`).
- **client**: handshake에서 읽은 값을 연결의 `ConnectionSender`에 두고, `bind_mirror_input`이 mirror `Terminal::set_win32_console_input`으로 옮긴다. 재연결도 같은 함수를 거쳐 새 연결의 값으로 바뀐다. 키 디스패처는 focused terminal의 이 값으로 Shift+Enter·Ctrl+J 인코딩을 고른다([터미널 키보드 입력](../surfaces/terminal/index.md#키보드-입력)).
- **구 서버**: 키가 없거나 모르는 값이면 `vt`로 읽는다. 구 Windows 서버에 붙은 mirror만 Shift+Enter·Ctrl+J를 VT로 보낸다.
- **앱별 규칙**: 앱별 Shift+Enter 규칙은 서버가 보낸 foreground 이름으로 client 설정에서 판정한다([전경 이름 전파](#전경-이름-전파)). 규칙이 맞지 않거나, 이름을 아직 받지 못했거나, 서버가 이름을 보내지 않는 구버전이면 `pty_input` 기준 기본 인코딩을 쓴다.
- **시험**: `newline_keys_follow_the_target_console_encoding`(`crates/tasty-view/src/terminal_key.rs`), `a_mirror_takes_the_key_encoding_of_its_server`(`src/app/attach/attach_client/resources.rs`), `a_descriptor_without_pty_input_reads_as_vt`(`crates/tasty-attach-protocol/src/tests/control_tests.rs`), `workspace_descriptor_announces_the_resize_ack_capability`(`src/remote/server/attach_resize.rs`).

## 프레임 전송 지연 (Nagle 금지)

attach 스트림은 **프레임 하나 = 상호작용 하나**(키 입력 · 리사이즈 요청 · 구조 op · 출력 delta)다. 그래서 프레임 단위 전송 지연이 그대로 체감 지연이 된다 — 본문·헤더를 나눠 쓰거나 Nagle을 켜면 전송 지연이 늘 수 있다.

- **헤더와 payload를 한 버퍼로 보낸다** — `tasty_ipc::stream::write_frame` 이 `[tag][len][payload]` 를 한 버퍼에 합쳐 `write_all` 1 회로 보낸다. 헤더와 payload를 나눠 쓰면 Nagle과 delayed ACK 때문에 전송 지연이 생길 수 있다. write_all 호출 수가 실제 시스템 호출이나 TCP 세그먼트 수를 보장하지는 않는다. 코덱은 tasty-net-frame 이 정의하고, 그 크레이트의 유닛 테스트 `write_frame_emits_one_write_call` 이 시험 writer의 호출 횟수를 확인한다. tasty 쪽 `crates/tasty-ipc` 의 `stream::tests::the_reexported_codec_keeps_the_wire_bytes` 는 다시 내보낸 코덱의 바이트를 고정한다.
- **양쪽 소켓 모두 `TCP_NODELAY`** — 서버 `prepare_stream`(`src/adapters/production/tcp_ipc_server.rs`, 일반 JSON-RPC 연결 포함)과, 양 끝의 채널을 감싸는 tasty-network `RawChannel::from_tcp`·`from_tcp_as`(`tasty-network/crates/tasty-net-transport/src/channel.rs`, 직접 포트 채널과 SSH 터널 채널 모두)가 `set_nodelay(true)` 를 건다. 위에서 합쳐도 payload 가 MSS 를 넘으면 마지막 조각이 다시 Nagle 에 걸리므로 이중 방어다.
- 호스트 ↔ plugin 메인 채널도 같은 두 가지를 한다 — 한 줄을 한 번의 write 로(`tasty_plugin_protocol::write_line`), 양 끝 `TCP_NODELAY`. [`plugin-development.md` "전송 지연"](plugin-development.md#전송-지연-nagle-금지).

**SSH 터널은 이 지연을 흡수해 주지 않는다.** 터널 너머든 아니든 tasty 소켓의 양 끝은 항상 loopback이고, 위 지연은 그 loopback 구간에서 발생한다. 그리고 mirror 를 다시 mirror 하는 다단 구성(A → B → C)에서는 홉마다 입력·출력 양방향으로 얹히므로 지연이 홉 수에 비례해 누적된다.

## 밀어내기 실패와 누적 손실

`StreamHub::push`는 client 때문에 host를 멈추지 않는다. 큐가 가득 차면 프레임을 버리고
Dropped를 반환하며, 연속 실패가 LAG_LIMIT을 넘으면 연결을 끊는다.
호출자가 Dropped 뒤 다음 데이터를 계속 보낼 수 있으므로 연결이 살아 있어도 출력 중간이 빠질 수 있다.

| 값 | 의미 | 외부 조회 |
|---|---|---|
| `lag` | 연결별 연속 drop. 데이터 전송 성공 시 0 | 내부 연결 해제 판단 |
| `frames_dropped` | 살아 있는 연결에서 버린 프레임 누계 | system.pressure.stream_push |
| `clients_lagged_out` | 지연 한도로 끊은 연결 누계 | system.pressure.stream_push |
| `backlog` | 살아 있는 연결의 큐에 아직 남은 프레임 합 | system.pressure.stream_push |

backlog는 연결별 queued 카운터로 계산한다. push 성공에 증가하고 SinkReceiver가 꺼내면 감소한다.
끊긴 연결은 합에서 제외한다. sink_capacity와 함께 읽으면 현재 적체를 해석할 수 있다.
누계는 어느 client의 어느 출력이 빠졌는지를 알려주지 않으므로 별도 Loss 통지를 사용한다.

### client 에게 공백을 알린다 (`Loss` / `client_loss_notify`)

Loss를 보내는 경로는 둘이고, 선언 조건과 누적 수는 첫 경로에만 적용된다.

- StreamHub 누적 통지: client의 명시 선언으로 게이트한다. 서버는 `ipc.stream.loss-notify` capability를 알린다.
  client가 `ClientLossNotify {}`를 선언하면 직전 통지 뒤 이 연결에서 누적해 버린 프레임 수를 `Loss { frames }`로 보낸다.
  GUI mirror와 CLI surface/workspace dump·raw bridge가 선언한다. attach가 아닌 debug echo 스트림은 선언하지 않는다.
  선언하지 않은 peer에는 이 누적 Loss를 보내지 않는다. handshake 판(`remote_link::PROTO`)은 정확히 같은 판만 연결하므로
  기능 추가만으로 번호를 올려 구 peer를 거절하지 않는다.
- 터미널 구독 넘침: `poll_attach_subscriptions`(`src/remote/subscription.rs`)가 선언과 무관하게
  `Loss { frames: 1 }` 큐 삽입을 시도하고(삽입 결과는 보지 않는다) `StreamHub::unregister_bound`로 그 연결의 sink 등록을
  지워 연결이 끝난다. 큐에 들어간 통지도 writer가 꺼낼 때 binding 검사(`HeldFrame::is_current`)에서 건너뛸 수 있다.
  통지가 writer를 통과하면 client는 선언과 무관하게 Loss를 받는다. Loss를 읽는 client는 다시 붙어 snapshot으로
  복구하고, 통지가 건너뛰어졌거나 Loss를 읽지 못하는 client는 연결 끊김(EOF)만 본다. 이 경로의 `frames`는 고정 1이다.

아래 `pending_loss`·통지 시점·lag 설명은 StreamHub 누적 통지 경로의 것이다.

큐가 가득 차 통지도 넣을 수 없으면 `pending_loss`에 수를 보관한다.
`SinkReceiver`가 한 프레임을 꺼내는 즉시 통지를 넣어 마지막 보존 데이터 뒤에 도착하게 한다.
성공한 때만 pending 수를 지운다. push 앞과 pump_inbound 끝에서도 시도하므로
손실 뒤 늦게 선언한 client가 이미 큐를 비운 경우도 처리한다.

평소 write 스레드는 원자 `owes_notice`만 읽으며 통지가 있을 때만 sink map을 잠근다.
선언·drop·통지 성공 시 원자 사본을 갱신한다. 수신 측은 map의 Weak를 사용하며 sender를 소유하지 않는다.
따라서 registry에서 연결을 지우면 write 스레드도 채널 종료를 알 수 있다.

Loss를 보냈다고 lag를 초기화하지 않는다. 서버가 만든 통지 성공은 client가 데이터를 따라잡았다는 뜻이 아니다.
이 때문에 push 한 번당 한 칸만 비우는 client는 통지가 그 공간을 차지해 데이터 전송에 계속 실패할 수 있다.
두 칸 이상을 비우는 경우와 구분해 부하를 검증한다.

알려진 경합도 있다. push가 통지를 넣지 못한 직후 write 스레드가 공간을 만들면 데이터 한 장이 Loss보다
먼저 들어갈 가능성이 있다. 과거 실행 실험에서는 재현하지 못했다. 실제 앞지르기 관측이나 원자적 삽입 수단이
생기면 이를 다시 검토한다. 손실 client는 아래 재attach로 화면을 다시 받는다.

### 통지를 받은 client 가 하는 일 (재동기화 계약)

Loss는 surface나 데이터 종류를 담지 않는다. 한 연결이 여러 종류를 운반하면 가장 강한 복구 방법을 적용한다.

| 종류 | 복구 |
|---|---|
| PTY delta | 새 snapshot을 받기 전에는 불연속 출력을 정상 화면으로 간주하지 않음 |
| Resize·Activity·Attention·Cwd·구조 상태 | 새로운 값을 받을 때까지 오래된 상태로 표시 |
| mesh | 조립기와 캐시를 버리고 full texture부터 다시 구독 |
| bulk | 결과 불명인 중단으로 처리; 이미 commit됐을 수 있어 자동 재시도하지 않음 |

snapshot과 output tap을 같은 순간에 확보하는 경로가 attach이므로 재attach를 사용한다.
Detach를 보낸 뒤 이전 연결의 EOF를 확인하고 새로 연결한다.
서버는 Disconnected를 inbound에 넣은 뒤 소켓을 닫아 이전 점유 정리가 새 요청보다 먼저 처리되게 한다.
raw bridge는 서버가 DEFAULT_LINK_READ_TIMEOUT 안에 닫지 않으면 대기를 끝내고 연결을 다시 시도한다.

- GUI mirror는 손실을 표시하고 한 세션에서 재attach를 한 번에 하나만 진행한다.
  진행 중 추가 통지는 합산하며, 완료 뒤 다시 손실이 나면 재attach할 수 있다.
  기존 reconnect_session이 survivor ID와 scrollback을 유지하며 mesh frame·구독 중복 방지 캐시는 초기화한다.
  살아남은 terminal mirror의 grid는 새 descriptor의 서버 크기로 맞춘다(아래 "리사이즈 전파").
  실패하면 저장된 원격 행의 세션은 Reconnecting, 나머지는 정리한다.
- parked engine은 stream ID와 오래됨 표시만 갱신하고 연결은 유지한다. 창을 복원하면
  `resume_resync_in_window`가 재attach를 시작한다. AttachClientData 또는 3초 AttachView가 이 처리를 실행한다.
  이 호출 연결은 기존 단위 테스트만으로 검증되지 않는다. 실제로 park→손실→창 복원을 재현해야 한다.
- 창에서 시작한 재attach가 EOF를 기다리는 사이 park되면 저장되지 않은 세션이 정리될 수 있다.
  소스에서 확인한 한계이며 실행 재현이 확인된 것은 아니다.
- CLI dump는 최대 세 번 재attach하고 수집을 처음부터 시작한다. 그 뒤 손실은 결과를 출력하면서 stderr로 알린다.
  `--send`는 첫 attach에서만 실행한다. raw bridge는 제한 없이 재attach하고 매번 stderr로 알린다.
  전환 중 일반 stdin은 버릴 수 있지만 EOF와 Ctrl+\는 종료로 처리해야 한다.
- bulk는 Loss를 받으면 Detach 후 중단 오류를 반환한다. 서버 거부를 뜻하는 BULK_REJECT_PREFIX는 붙이지 않으므로
  이미지 업로드 UI의 수동 재시도는 가능하다.

Loss와 재연결 snapshot에서 mirror Terminal의 output stream ID를 바꾼다.
이전 ID를 가진 위치 읽기는 stream 불일치를 받으며, ID 없이 읽는 기존 소비자를 위해 위치 숫자는 이어 센다.
재attach snapshot 때문에 scrollback에 화면 한 벌이 중복될 수 있다.

parked 복구 검증은 두 격리 인스턴스에서 실제로 park 가능한 OS 경로를 사용한다.
client 수신을 늦춰 LAG_LIMIT 미만의 drop을 만든 뒤 복원하고, 지연 복구 로그와 새로운 attach를 확인한다.
Linux·Windows의 일반 최소화는 창을 유지하므로 macOS의 parked 동작을 확인한 것으로 보고하지 않는다.

## 갱신 cadence 분리

- **서버측 readonly 뷰**(피점유 — 대상 부하 절약): **3초 polling**(`Tick::AttachView`, `src/app/attach/attach_poll.rs`)으로 self-snapshot 적용.
- **client mirror**(내가 다루는 대상): 원격 출력이 올 때마다 즉시 갱신, 3초 tick 은 backstop(누락 출력 적용·끊긴 세션 정리)으로만.

hard 점유된 서버 surface의 드래그 선택과 복사는 허용한다.
좌표 변환과 복사 문자열은 EngineRef::visible_terminal이 반환하는 readonly mirror를 사용한다.
live 터미널을 읽으면 사용자가 보고 선택한 내용과 달라질 수 있다.
갱신이 같은 점유의 같은 화면을 다시 그리고 선택한 칸의 글자가 그대로면 mirror의 선택은 남는다.
다음 경우에는 mirror를 새로 만들어 이전 선택을 버린다. 같은 글자를 다시 썼어도, 선택과 다른 행에서 일어났어도 버린다.
- 원본이 화면을 바꾸거나 다시 시작했을 때: 대체 화면 진입·이탈, RIS, 화면 전체 지움(ED2, 홈에서의 ED0, 마지막 칸까지의 ED1), DECALN.
- 줄이나 글자를 옮겼을 때: 스크롤, 줄 삽입·삭제, 글자 삽입·삭제(ICH·DCH·삽입 모드 출력).
- 일반 화면의 스크롤백을 지웠을 때(ED3). 대체 화면의 ED3는 선택을 남긴다.
- 크기가 바뀌었을 때, 원본 터미널이 바뀌었을 때, 새로 점유됐을 때(부여 순번 기준), 선택한 칸이 바뀌었을 때.

그래서 화면 전체를 지운 뒤(ED2) 매번 다시 그리는 앱에서는 다른 행만 바뀌어도 선택이 사라진다. 선택이 남는 것은 커서를 옮겨 일부 행만 고치는 앱이다.
버린 선택은 그려지지 않고, 복사해도 클립보드를 바꾸지 않는다. 판정은 `src/remote/readonly.rs`의 `refresh_readonly_views`와 그 시험, 원본 쪽 기준은 `crates/tasty-terminal/src/tests/relayout_tests.rs`가 정본이다.
클릭 트래킹은 None으로 처리해 로컬 선택을 사용한다. 휠은 live scroll_offset이 바뀌는 문제 때문에 차단하고,
링크 실행은 지연된 화면에서 외부 파일·URL을 여는 부수효과 때문에 차단한다.
IME·vi 커서·링크·검색 하이라이트는 표시하지 않는다. soft 점유는 이 제한을 받지 않는다.

## 리사이즈 전파 (mirror geometry)

mirror grid 는 **client 가 구동(client-driven)** 한다(docs/features/remote-attach/index.md) — mirror 를 띄운 **로컬 pane 의 크기**가 grid 를 정하고, 원격 PTY 를 그 크기로 reflow 시킨다. "remote authoritative" 는 **메커니즘으로만 유지**: 원격 PTY 가 실제 크기를 확정하는 주체(reflow 담당)이고 그 settled 크기를 echo 로 되돌린다. 즉 **의도(intent)는 client, 확정(confirm)은 remote** 의 요청→확정 협상이다.

숨은 mirror는 크기 요청을 그릴 때로 미룬다(아래 forward 항목과 "숨은 mirror 와 바뀐 목표의 대기"). 규칙과 서버 적용의 예외는 [그릴 때 적용 정책](../design/policies/render-on-draw.md)에 있다.

- **client 구동 (forward)**: mirror 는 detached 터미널(PTY 없음)이라, 매 프레임 도는 로컬 레이아웃 리사이즈 스윕(View의 resize 요청 / `AppServices::resize_terminals`)이 detached 터미널을 로컬에 적용하는 대신, 그 창이 지금 그리는 mirror 의 목표 grid `(cols, rows)` 만 `RemoteState.pending_resize_forward`(로컬 surface id → grid)에 넣는다(목표가 이미 현재 mirror grid 면 넣지 않고 큐의 옛 항목도 지운다). 숨은 mirror 는 목표만 기록한다([그릴 때 적용](../design/policies/render-on-draw.md#적용-사례-숨은-터미널의-창-크기)). 이 한 곳에서 걸러 모든 리사이즈 진입점(창 resize·divider drag·단축키·redraw)을 커버한다. `App::dispatch_pending_resize_forwards`(`about_to_wait`, gui)가 drain 해 그 사이 숨겨졌거나(`App::drawn_mirror_surfaces`) grid 가 이미 목표인 항목은 버리고 나머지를 로컬 id 를 세션 매핑으로 원격 id 로 치환하고 `StreamControl::ClientResize{surface_id, cols, rows}` 를 `Control` 프레임으로 forward 한다. 세션의 last-forwarded dedup(`tasty_remote::resize_sync::ResizeSync`)이 응답 왕복(약 1 RTT) 동안의 매 프레임 재전송을 억제한다(coalesce). 응답 보장과 재시도는 아래 "크기 요청의 응답과 재시도"를 따른다.
- **서버 적용 (server)**: `StreamHub::pump_inbound` 이 `ClientResize` 를 `PumpOutcome.resize_requests` 로 분류 → 메인루프(gui `event_handler`/headless `boot`)가 anchor 워크스페이스의 **holder 를 검증**(hard 점유 = geometry 구동 권한, docs/dev-guide/attach-behavior.md)한 뒤 `EngineMut::apply_attached_workspace_resize` 로 원격 **실제 PTY** 를 `Terminal::resize` 한다(reflow).
- **로컬 grid 는 echo 로만 갱신 (desync 방지)**: client 는 목표 크기를 로컬 mirror grid 에 **낙관적으로 먼저 적용하지 않는다**. 원격 reflow 전 잘못된 grid 에 바이트가 재생되는 desync 를 막기 위해, mirror grid 는 아래 `Resize` echo 가 도착할 때만 바뀐다.
- **재attach 는 살아남은 mirror 를 서버 확정 크기로 맞춘다**: 재연결 설치는 kind 가 그대로인 terminal mirror 를 재사용하지만, 그 grid 를 새 연결 descriptor 의 `cols`/`rows`(서버 grid)로 맞춘 뒤 새 연결의 프레임을 적용한다. 이 descriptor 는 새 snapshot 과 같은 cut 의 크기라 snapshot 이 맞는 grid 에 그려진다. 끊긴 연결과 함께 echo 가 사라져 mirror 와 서버 grid 가 달라졌어도, 다음 리사이즈 스윕이 목표를 새 mirror grid 와 비교해 `ClientResize` 를 다시 보낸다(재연결 때 last-forwarded dedup 도 비운다). 크기 필드가 없는 descriptor 는 맞추지 않는다. 구조 delta 의 descriptor 크기는 출력과 같은 순서의 값이 아니므로 delta 적용은 살아남은 mirror 의 크기를 바꾸지 않는다.
- **원격→client 확정 echo**: terminal parser lock 아래 실제 grid 변경과 `AttachEvent::Resize` 등록을 순서대로 수행한다. `snapshot_and_stream`의 snapshot·구독 등록은 같은 lock cut이며, 출력과 resize는 하나의 bounded ordered stream을 따른다. Engine의 `RemoteState`가 receiver를 소유하고 `remote/subscription.rs::poll_attach_subscriptions`가 원 terminal generation·holder grant·StreamHub binding을 확인한 뒤 `StreamControl::Resize`를 보낸다. 별도 attach forwarder 스레드는 없다. client는 remote→local 매핑으로 해당 mirror를 갱신한다. overflow의 `Loss`는 연결 종료와 새 snapshot 복구로 이어지며, 이전 raw 출력을 재생하지 않는다.
- **순서 보존**: client reader 는 Data(출력)와 Resize 를 **한 버퍼에 도착 순서대로**(`MirrorEvent`) 쌓고, 메인 스레드가 순서대로 적용한다 — resize 앞뒤 출력이 올바른 그리드에서 재생되도록.

### 크기 요청의 응답과 재시도

`ipc.stream.resize-redraw` v1 서버는 PTY 크기가 실제로 바뀌었을 때만 `ResizeRedraw { surface_id }`를 보낸다. 이 이름이 attach descriptor에 있으면 mirror는 해당 통지로만 재그리기 구간을 연다. 구 서버에는 기존처럼 grid 크기가 바뀐 `Resize`를 쓴다. 구 클라이언트는 새 통지를 무시한다.

`ipc.stream.resize-ack` 를 알리는 서버는 모든 `ClientResize` 에 응답한다. client 는 이 응답으로 요청이 처리됐는지 판단한다.

| 서버가 받은 요청 | 응답 | 순서 |
|---|---|---|
| holder 의 요청이고 grid 크기가 바뀐다 | `Resize`(바뀐 크기) | attach tap — 출력과 같은 순서 |
| holder 의 요청이고 grid 가 이미 그 크기다 | `Resize`(현재 크기) | attach tap — 출력과 같은 순서 |
| 요청한 연결이 그 workspace 의 holder 가 아니거나 대상이 terminal 이 아니다 | `ResizeRejected`(요청 값) | 크기를 바꾸지 않으므로 허브로 바로 |
| 어느 engine 의 점유에도 그 surface 가 없다 | `ResizeRejected`(요청 값) | 위와 같음 |

- **서버 구현**: `EngineMut::apply_attached_workspace_resize`(`src/remote/server/attach_resize.rs`)가 `Answered`·`NotHere`·`Rejected` 를 돌려준다. 같은 크기 확인은 `Terminal::resize_or_confirm_attach` 가 parser lock 아래에서 현재 크기를 tap 에 넣는다. 회신 규칙은 `finish_resize_request` 한 곳에 있다 — 요청을 받은 engine 의 결과가 `Answered` 일 때만 회신하지 않고(tap 몫), 그 밖(받은 engine 의 거절, 어느 engine 도 받지 않음)은 거절을 회신한다. GUI 루프는 `answer_resize_on_engines` 로 창·parked engine 을 차례로 묻고 첫 수락 engine 에서 멈추며, headless 루프(`apply_mirror_state`)는 engine 이 하나라 그 결과를 그대로 넘긴다. 시험: `attach_resize.rs` 의 `only_an_answered_request_goes_without_a_rejection`·`the_gui_loop_asks_engines_in_order_and_rejects_what_none_took`, `boot/headless_stream.rs` 의 `the_headless_loop_rejects_only_requests_its_engine_did_not_take`(헤드리스 조합에서만 돈다).
- **응답이 보장하는 것**: grid 크기가 확정됐다는 것이다. OS PTY 크기 알림은 그 뒤 예약되며(`Pty::schedule_resize`), 그 적용 실패는 로그만 남기고 응답·재시도·배너에 반영하지 않는다.
- **연결별 확인**: client 는 `system.info` 를 조회하지 않는다. workspace attach descriptor 의 `stream_capabilities` 목록에 `ipc.stream.resize-ack` 가 있을 때만 응답을 기다린다. 목록이 없는 구 서버는 같은 크기·거절에 응답하지 않으므로 기다리지 않는다(dedup 만 동작). 구 client 는 `ResizeRejected` 를 역직렬화하지 못해 무시하고, 같은 크기의 추가 `Resize` 는 이미 그 크기라 결과가 같다.
- **대기와 짝짓기**: client 는 원격 surface 마다 마지막 요청 하나만 기다린다. 기다리는 요청과 크기가 같은 `Resize`·`ResizeRejected` 만 대기를 끝낸다. 연속 리사이즈에서 늦게 온 이전 요청의 응답은 크기가 달라 최신 대기를 풀지 않는다. 요청 식별자는 쓰지 않는다. 서버는 요청 크기를 그대로 적용하므로 같은 크기의 응답이 그 요청의 응답이다.
- **짝짓기의 한계 — 같은 크기로 돌아가는 요청**: A→B→A 를 빠르게 보내면(디바이더를 앞뒤로 끄는 경우) 첫 A 의 응답이 마지막 A 의 대기를 끝낸다. 그 뒤 서버가 B 까지만 처리하고 멈추면 mirror grid 는 B, 목표는 A 인데 dedup 이 A 를 기억해 다시 보내지 않고 대기도 없어 실패로 오르지 않는다. 데이터는 손상되지 않으며, 서버가 마지막 A 를 처리하면 맞춰지고 `Loss`·재연결이면 dedup 이 비워져 복구된다. 남는 영향은 "멈춘 서버 + ABA" 에서 배너가 뜨지 않는 것뿐이다. 아래 늦은 확정도 같은 성격이라 오래된 같은 크기 응답이 실패를 풀 수 있다. 같은 크기의 오래된 응답이 최신 요청을 확정하는 문제가 실제 사용에서 반복되거나 서버가 요청 크기를 바꿔 적용하게 되면, 크기 비교 대신 요청 세대 번호로 짝짓는 계약을 검토한다.
- **마감과 재시도**: 마감은 요청 후 5 초(`RESIZE_ACK_TIMEOUT`)다. 첫 요청이 마감까지 응답이 없거나 거절되면, 마감에 같은 요청을 한 번 다시 보내고 다시 5 초를 잰다. 거절을 받아도 바로 다시 보내지 않고 마감까지 기다린다. 다시 보낸 요청도 실패하면(마감 경과 또는 거절 즉시) 그 surface 를 실패 목록에 올리고 warn 로그를 남긴다. 자동 재시도는 한 번뿐이다. 응답 없는 서버에서는 첫 요청부터 약 10 초 뒤 실패로 판정된다.
- **숨은 mirror 와 바뀐 목표의 대기**: 마감이 지났을 때 그 mirror 가 그려지지 않거나(다른 탭·workspace, 최소화, 무대, parked) 요청 크기가 그 mirror 의 최신 레이아웃 목표와 다르면, 다시 보내지도 실패로 올리지도 않고 대기와 dedup 을 버린다(`ResizeSync::abandon_due`, 판정은 `MirrorView::hides`·`MirrorView::retargets`). 목표가 바뀐 요청을 다시 보내면 이미 맞춘 grid 를 옛 크기로 되돌리기 때문이다. 목표 대조는 자동 시도(첫 요청과 자동 재전송)에만 적용한다. 배너의 다시 시도는 사용자가 고른 요청이라 목표가 바뀌어도 아래 "수동 재시도"대로 판정한다. 숨은 mirror 는 시도 종류와 관계없이 버린다. 숨은 동안 온 거절은 기다리던 크기의 것일 때만 대기를 버린다(`ResizeSync::abandon_rejected`). 다른 크기는 늦게 온 이전 요청의 거절이라 최신 대기를 둔다. 마감 전 대기와 이미 확정된 실패는 그대로 둔다. 보이게 되면 스윕이 그때 목표로 다시 요청한다.
- **배너**: 실패 목록과 다시 시도 중인 surface 가 있으면 그 mirror 워크스페이스에 `attach-size-sync` Workspace 배너를 띄운다. App 이 `about_to_wait` 마다 세션별 목록을 로컬 surface ID 로 바꿔 각 창의 `AttachSizeSyncs` 에 넘기고(`sync_attach_size_sync_banners`, 바뀐 창만 다시 그림), overlay 가 활성 워크스페이스가 그 mirror 일 때 탭 제목으로 이름을 구해 배너를 맞춘다. 분할한 탭처럼 같은 이름이 여럿이면 배너는 이름을 한 번만 보이고 뒤에 ` ×k` 를 붙인다. 수(`N surfaces`)는 surface 수이고 `+n` 은 앞 두 항목 뒤에 남은 항목 수다. 모두 다시 시도는 이름과 관계없이 모든 surface 에 적용한다. 버튼은 `Intent::AttachSizeSync` 로 App 에 돌아와 그 세션에 적용된다(`apply_attach_size_sync_action`).
- **수동 재시도**: 배너의 다시 시도는 실패 목록의 요청을 다시 보내고 5 초를 잰다. 기다리는 동안 버튼은 비활성이고 앞에 Spinner 가 돈다. 자동 재시도 없이 판정하며, 실패하면 다시 목록에 올라 배너가 다시 시도 가능한 상태로 돌아온다. 성공한 `Resize` 는 그 surface 를 목록에서 빼고, 목록이 비면 배너가 사라진다.
- **닫기**: 배너의 × 는 실패 목록만 비운다. 진행 중인 다시 시도는 계속 기다리되 배너에서는 빠진다. 빠져도 수동 재시도로 판정한다(마감에 목표 대조로 버리지 않는다). 이후 새로 실패하면(그 다시 시도의 실패 포함) 배너가 다시 뜬다.
- **늦은 확정**: 기다리는 요청이 없는 실패 surface 에 실패한 크기와 같은 `Resize` 가 오면 목록에서 뺀다. 멈췄던 서버가 밀린 요청을 실패 판정 뒤에 처리한 경우다. 다른 크기의 `Resize` 는 실패를 풀지 않는다.
- **타이머**: 모든 세션의 가장 이른 마감 하나로 `Tick::AttachResizeAck` 를 건다(`sync_attach_resize_timer`). 루프가 깨면 `App::poll_attach_resize_sync` 가 마감을 처리한다. surface 마다 타이머를 따로 두지 않는다. 재연결·layout flush 처럼 파생 마감을 `arm_derived` 로 다시 거는 관례를 따르며, 정밀도(Strict)는 같고 surface 별 타이머 키를 정리할 일이 없다. 3 초 `Tick::AttachView` 는 5 초를 정확히 재지 못해 쓰지 않는다.
- **정리**: `Loss` 통지는 응답이 빠졌을 수 있어 대기와 dedup 을 버린다(실패 목록은 유지). 연결이 끊긴 세션은 다음 처리에서 대기를 버린다. 재연결 설치(`install_reconnected_survivors`)는 survivor 병합 → terminal mirror 를 descriptor 의 서버 크기로 맞춤 → 대기·dedup·실패 목록 초기화를 이 순서로 한다. 그래서 다음 리사이즈 스윕이 새 mirror grid 와 목표를 비교해 요청을 다시 보내고 그 응답을 새 연결에서 기다린다. 구조 delta 뒤에는 terminal mirror 로 남은 surface 의 상태만 유지한다(닫힘·kind 변경 정리). 세션이 사라지면 상태도 함께 사라진다.
- **재시도 수단 — 재전송**: 재시도는 같은 `ClientResize` 의 재전송이며 재attach 를 쓰지 않는다. surface 단위 재attach 는 없고(이미 workspace 점유에 속한 surface 의 surface attach 는 `AlreadyAttached` 로 거절된다), 있는 재attach 는 workspace 연결 전체를 다시 붙여 점유 공백·scrollback 중복·mesh full texture 재수신을 부른다. 결정 근거는 [원격 attach (Remote attach)](../features/remote-attach/index.md).
- **`StreamControl` 확장성**: `event` 태그 기반 enum. mid-session 이벤트는 새 `StreamTag` 없이 variant 로 추가한다 — 현재 `RequestOffer`·`OfferReply`(상대 자원의 목록·제공 요청과 회신), `InputCheckpoint`(client→server)·`InputProcessed`(server→client)(위 "입력 처리 확인과 View의 선행 배치" 절), `InputReceiptOptIn`·`ReceiptedPaste`(client→server)·`InputTarget`·`InputReceipt`(server→client)(위 "접수 회신 붙여넣기" 절), `Resize`(server→client, 확정 echo), `ResizeRedraw`(server→client, PTY 크기가 실제로 바뀐 뒤의 통지), `Activity`(server→client, busy/idle 활동 상태), `Cwd`(server→client, surface cwd — 아래 "surface cwd 전파" 절), `Foreground`(server→client, 전경 프로세스 이름 — 아래 "전경 이름 전파" 절), `ClientResize`(client→server, geometry 구동 요청), `ResizeRejected`(server→client, 적용하지 않은 크기 요청의 거절 — 위 "크기 요청의 응답과 재시도"), `ClientAttentionClear`(client→server, 주의 환기 해제 edge), `StructuralOp`(client→server, 구조 변경 forward), `StructuralResult`(server→client, forward 회신), `StructuralDelta`(server→client, 구조 역반영), `MeshContext`(client→server, mesh 구독+geometry/theme/focus — 아래 "mesh mirror 채널" 절), `MeshInput`(client→server, 누적 입력), `MeshFullResendRequest`(client→server, 텍스처 delta 체인 복구 요청), `MeshEditSupport`·`MeshEditOutcome`(server→client, 편집 요청 지원 여부와 결과), `MeshImeCursor`(server→client, 프레임에 묶인 입력 커서), `MeshError`(server→client, mesh 단발 실패 통지), `Attention`(server→client, 주의 환기), `NotificationSound`(server→client, 점유 대상의 알림음), `BulkBegin`/`BulkCommit`(client→server, bulk 전송)·`BulkResult`(server→client), `Loss`(server→client, 이 연결에서 버린 프레임 — 보내는 경로 둘은 위 "client 에게 공백을 알린다"), `ClientLossNotify`(client→server, 그 통지를 받겠다는 선언), `ClientTerminalEffects`(client→server, 터미널 효과와 알림음을 넘겨받겠다는 선언). 알 수 없는 event 는 역직렬화 실패로 무시(전방/후방 호환 — **다만 그 무시가 공짜일 때만 안전하다**: `Loss` 는 못 읽으면 "손실 없음" 으로 읽히므로 StreamHub 누적 통지는 위 선언으로 게이트한다. 터미널 구독 넘침은 선언과 무관하게 `Loss { frames: 1 }` 삽입을 시도하고 연결을 끝내므로, 통지가 건너뛰어졌거나 Loss 를 못 읽는 client 도 EOF 로 끊김을 본다) — 구버전 서버는 `ClientResize` 를 무시해 기존 remote-authoritative 로 graceful degrade 한다. 단발 핸드셰이크 디스크립터 가운데 `attached_workspace` 는 서버가 `AttachedWorkspaceDescriptor` 로 만들고, `attached`/`attach_error` 는 ad-hoc JSON 이다. client 는 셋 모두 JSON 값으로 위치 기반 파싱한다. `force_detached` 통지는 server→client 한 방향이다. 서버가 `ForceDetachedControl` 로 만들어 Detach 보다 먼저 큐에 넣는다(`src/remote/state.rs` 의 `notify_detached`). 서버 writer 는 이 통지를 연결을 끝내는 프레임으로 본다(`src/adapters/production/tcp_ipc_server/stream_writer.rs` 의 `frame_ends_connection`). 원격 client 는 `force_detach_notice` 로 읽어 강제 끊기와 workspace 소멸을 가른다(`crates/tasty-remote/src/transport.rs`).
- **wire 타입의 자리**: `StreamControl`·`StructuralOp`·capability 이름·descriptor 키와 `AttachedWorkspaceDescriptor` 는 serde 수준 의존만 가진 `tasty-attach-protocol` 크레이트에 있고, `tasty_ipc::stream` 과 각 모듈이 같은 이름으로 다시 내보낸다. 프레임 코덱·handshake(`stream.open`)·heartbeat·Data 프레임 sub-header 는 `tasty-ipc` 에 남는다. 의존 범위는 `crates/tasty-attach-protocol/tests/dependency_closure.rs` 가 지킨다.

## 활동(busy) 상태 전파

사이드바 워크스페이스 리스트의 "실행 중" status dot과 개수 숫자(`WorkspaceEntryView.busy_count`, `docs/features/remote-attach/index.md` "GUI mirror" 참조)은 surface 의 busy/idle 상태를 본다. mirror(detached) 터미널은 로컬 PTY 가 없어 `EngineMut::refresh_busy_surfaces`(foreground-process 폴링, `src/runtime/terminals/terminal_activity.rs`)가 절대 채울 수 없으므로, **원격이 직접 자기 surface 의 busy 상태를 계산해 client 로 forward** 한다 — resize 의 client-driven 협상과 반대로, busy 는 순수 **server→client** 단방향이다(원격 foreground 프로세스 이름은 애초에 client 에 존재하지 않는 정보라 client 가 요청할 수도 없다).

- **서버측 계산·forward**: 서버는 1Hz `Tick::Busy`(gui/headless 공통 — `crates/tasty-timer` 의 중앙 타이머 허브가 발화, [`timer-hub.md`](timer-hub.md) 참조)마다 `EngineMut::forward_busy_activity`(`remote/server.rs`)를 호출한다. 이 메서드는 `busy_activity_forwards`(`runtime/terminal_activity.rs`)가 계산한 **점유 중인 surface 의 busy 값 변화분**만 `StreamControl::Activity{surface_id, busy}` 로 그 workspace/surface 의 holder client 에 push 한다. `last_forwarded_busy` 캐시로 값이 실제로 바뀐 경우에만 forward(중복 억제)하되, surface 가 점유 해제됐다가 재점유되면(다른 client 일 수 있음) 캐시를 버려 값이 이전과 같아도 항상 fresh 하게 1회 다시 push한다. 캐시는 **(holder, 값)** 을 기억한다 — 점유 해제 엔트리를 버리는 것은 점유 공백이 tick 경계를 넘을 때만 효과가 있고, 해제와 다른 client 의 획득이 한 tick 창 안에 끝나면 엔트리가 살아남으므로 holder 가 달라진 것을 그 자체로 변화로 센다(cwd push 와 같은 규칙) — resize 의 `ResizeSync`(`crates/tasty-attach-client/src/resize_sync.rs`) `last_forwarded` dedup 과 동형이나 방향이 반대(client→server 아닌 server→client)다.
- **headless 는 별도 ticker 스레드가 필요 없다**: headless 메인 루프(`boot::run_headless`)가 `rx.recv_timeout(next_deadline)` 로 직접 타이머 허브의 다음 데드라인까지만 대기하다 `Tick::Busy` 를 스스로 드레인한다 — gui 전용 스레드나 이벤트 브리지에 의존하지 않는다([`timer-hub.md`](timer-hub.md) "headless — `run_headless`" 절 참조). **원격 attach 의 주 시나리오가 headless 서버**이므로 이 tick 이 없으면 활동 상태 forward 가 전혀 동작하지 않는다.
- **client 적용**: reader 스레드가 `Activity` Control 프레임을 `MirrorEvent::Activity(remote_surface_id, busy)` 로 버퍼링하고, `apply_attach_client_output` 이 세션의 `remote_to_local` 매핑으로 로컬 mirror surface id 를 찾아 `EngineMut::set_mirror_surface_busy` 를 호출한다. 이 값은 **`busy_surfaces`(로컬 폴링 결과)와 분리된 `mirror_busy_surfaces` 별도 집합**에 저장된다 — 같은 집합에 합쳤다면 1Hz `refresh_busy_surfaces` 가 매 tick 로컬 폴링 결과로 집합을 통째로 교체하며 mirror 값을 지워버렸을 것이다. `is_surface_busy`/`any_busy`/`busy_count`(사이드바·상태바·탭 바 busy dot·`surface.list` IPC 가 공유하는 단일 진입점)는 두 집합의 합집합을 본다.
- **정리**: mirror surface 가 없어지면(`cleanup_mirror_workspace`, `apply_mirror_structural_delta` 의 removed 처리) `EngineMut::forget_mirror_surface_busy` 로 `mirror_busy_surfaces` 에서도 제거해, 로컬 id 가 재사용될 때 stale busy 값이 새 surface 에 잘못 붙는 것을 막는다. 사용자가 mirror workspace 를 닫으면 workspace 가 먼저 사라져 `remove_mirror_workspace_from_engine` 이 아무것도 지우지 못하므로, 모든 닫기 경로가 지나는 `cleanup_surface_observations`(`src/runtime/surfaces/surface_cleanup.rs`) 도 닫힌 surface 의 busy·cwd·attention·mesh frame 항목을 함께 지운다. 반대로 원격이 닫아 delta 로 사라진 surface 와 teardown 으로 정리되는 surface 는 이 두 경로가 `OccupancyRegistry::forget_closed_surface` 로 soft 점유 등 로컬 점유 기록도 지운다(로컬 닫기 정리와 같은 함수).

## surface cwd 전파

mirror 터미널은 로컬 PTY가 없어 `TerminalStore::cwd`에서 OS PID 조회로 보완할 수 없다 — 원격 셸이 OSC 7 을 방출해 출력 바이트에 실려 올 때만 cwd 를 안다. 서버는 PTY 를 소유하므로 OSC 7 이 없어도 OS 조회로 안다. 그래서 busy·attention 과 같은 형태로 **서버가 cwd 를 push** 한다(server→client 단방향, [원격 attach (Remote attach)](../features/remote-attach/index.md)).

- **서버측 계산·forward**: 같은 1Hz `Tick::Busy` 에서 `EngineMut::forward_surface_cwd`(`remote/server.rs`)가 `surface_cwd_forwards`(`core/state/surface_cwd.rs`)의 계산 결과를 `StreamControl::Cwd{surface_id, cwd}` 로 holder 에 push 한다. 값은 서버 **자기 트리** 기준의 `EngineRef::surface_cwd` — terminal 은 OSC 7 캐시 → PTY 프로세스의 OS cwd, 그 외 kind 는 `source_cwd()`(explorer root · markdown 파일 부모) — 이고 **모든 kind** 가 대상이다. `inherit_cwd` 설정은 보지 않는다(관측이지 실행이 아니다). 연결 지점은 busy/attention 과 같은 3 곳(`src/app/ticks/busy.rs` 의 main window·parked engine, `src/boot.rs` 의 headless).
- **diff 캐시는 (holder, 값)**: `last_forwarded_cwd` 는 값과 함께 holder 를 기억한다. 값만 기억하면 같은 tick 창 안에서 점유가 풀리고 다른 client 가 잡았을 때 엔트리가 점유 해제 `retain` 을 살아남아 새 holder 가 초기값을 못 받는다. 초기 push 는 값이 `None` 이어도 나간다.
- **값 소멸은 `cwd: null`**: 원격도 cwd 를 모르게 되면 `null` 이 나가고 client 는 엔트리를 지운다 — 표현이 없으면 옛 원격 경로가 영구히 남는다.
- **client 적용**: `MirrorEvent::Cwd(remote_surface_id, cwd)` → 세션 `remote_to_local` 치환 → `EngineMut::set_mirror_surface_cwd`. 값은 `Terminal` 캐시가 아니라 **별도 맵 `mirror_surface_cwd`** 에 `RemoteCwd` 로 저장되고, `EngineRef::surface_cwd` 가 mirror surface 에 대해 이 값을 우선한다. 원격 경로라 로컬 실행 자리로는 나가지 않는다([surface-cwd §3-2](../design/policies/cwd.md#3-2-원격-출처-cwd-는-로컬-실행-경로로-새지-않는다)).
- **정리**: busy 와 같은 teardown 두 곳(`remove_mirror_workspace_from_engine` · delta 의 removed 처리)에 더해, delta 의 survivor **kind 전환 전부**에서 `forget_mirror_surface_cwd` 를 부른다 — busy 는 terminal 에서 출발한 전환만 정리하지만 cwd 는 비-terminal kind 에도 있다.
- **구버전 호환**: 구버전 client 는 `Cwd` 를 파싱 실패로 무시하고, 구버전 server 는 보내지 않아 맵이 빈다 — mirror convert 는 이 맵을 쓰지 않는다. convert 의 cwd 는 op 의 `inherit_cwd` 가 가리키는 대상 surface 의 서버 cwd 를 서버측 요청 해석(`app/journal/commands/inbound.rs`)이 직접 읽는다([mirror 구조 변경 forward](#mirror-구조-변경-forward)).

## 전경 이름 전파

서버와 클라이언트는 프로세스 이름 원문을 유지한다. 상태 표시줄과 마우스 캡처 안내 메뉴에서만 끝의 `.exe` 하나를 대소문자 구분 없이 생략한다. 접미사만 있는 이름은 그대로 표시한다.

mirror 터미널은 로컬 PTY 가 없어 1Hz `refresh_busy_surfaces` 가 전경 프로세스 이름을 얻지 못한다. 이름을 쓰는 기능(앱별 Shift+Enter 규칙, 상태바 프로그램 이름, 마우스 캡처 목록과 배너 더보기 메뉴, 프로그램이 바뀔 때 배너 닫기, 자식 생존 판정의 셸 복귀, 클릭 커서 이동, `surface.foreground_process`)이 mirror 에서도 로컬과 같게 동작하도록 **서버가 이름을 push** 한다(server→client 단방향).

- **서버측 계산·forward**: 같은 1Hz `Tick::Busy` 에서 `EngineMut::forward_surface_foreground`(`remote/server.rs`)가 `surface_foreground_forwards`(`core/state/surface_foreground.rs`)의 결과를 `StreamControl::Foreground{surface_id, name}` 로 holder 에 push 한다. 값은 서버의 `EngineRef::foreground_name` 이다. 연결 지점은 busy·attention·cwd 와 같은 3 곳(`src/app/ticks/busy.rs` 의 main window·parked engine, `src/boot.rs` 의 headless)이고, 준비 전 점유는 후보에서 빠져 descriptor 를 앞지르지 않는다(`src/app/attach/attach_activation/tests/order_tests.rs`).
- **diff 캐시는 (holder, 값)**: `last_forwarded_foreground` 는 cwd 와 같은 규칙이다. 초기 push 는 값이 `None` 이어도 나간다.
- **값 소멸은 `name: null`**: 서버가 이름을 모르게 되면(프로그램이 끝나 셸 조회가 실패하는 경우 포함) `null` 이 나가고 client 는 이름과 세대를 지운다. 표현이 없으면 Claude Code 가 끝난 뒤에도 옛 이름이 남아 셸에서 LF 가 나간다.
- **client 적용**: `MirrorEvent::Foreground(remote_surface_id, name)` → 세션 `remote_to_local` 치환 → `EngineMut::set_mirror_surface_foreground`. 값은 `live.foreground_names` 가 아니라 **별도 저장소 `mirror_foreground`** 에 둔다 — 1Hz 폴링이 `live.foreground_names` 를 통째로 교체하기 때문이다. 수신 버퍼 예산(`MirrorEvent::retained_bytes`)은 이름 문자열도 센다.
- **읽기**: `EngineRef`·`EngineMut`·`EngineRead` 의 `foreground_name` 과 `foreground_generation` 은 로컬 값이 없으면 mirror 값을 돌려준다. 그래서 호출처는 mirror 여부로 분기하지 않는다. 규칙과 목록은 **client 의 설정**으로 판단한다. 인코딩 주체와 설정 화면이 client 의 것이고, 이름 정규화(경로·대소문자·`.exe`)가 원격 OS 차이를 흡수한다.
- **세대**: mirror 이름이 바뀌면 그 저장소의 세대가 오르고 `None` 이면 세대도 지운다(로컬 폴링이 이름을 잃을 때와 같다). 마우스 캡처 배너는 이 세대로 원격 프로그램 변경을 감지해 닫힌다.
- **캡처 제외 목록**: `refresh_busy_surfaces` 가 `mouse_capture_disabled_surfaces` 를 교체할 때 mirror 이름도 함께 판정한다. 따로 계산하지 않으면 다음 tick 에 mirror 판정이 지워진다.
- **PTY 를 직접 조회하던 곳**: 클릭 커서 이동은 로컬에서 PTY 를 직접 조회하고, mirror 에서는 1Hz 캐시 값을 쓴다(`EngineRead::foreground_process_name_now`). `surface.foreground_process` 는 mirror 에 대해 받은 이름과 이름으로 판정한 `is_shell` 을 답하고, 이 머신의 프로세스가 아닌 원격 PID 는 `null` 이다.
- **자식 생존 판정**: 원격 자식의 mirror 도 이름이 셸이면 `Stale`/`Confirmed` 가 된다. 첫 값을 받기 전에는 이름이 없어 이 근거를 쓰지 않는다. holder 연결이 끊긴 동안에는 받은 이름이 남아 있어도 `terminal.children`·`terminal.state` 가 원격 자식을 `unknown` 으로 덮는다.
- **정리**: cwd 와 같은 지점에서 지운다 — `remove_mirror_workspace_from_engine`, delta 의 removed 처리, survivor 의 terminal 에서 출발한 kind 전환, 모든 닫기 경로의 `cleanup_surface_observations`. 재연결 설치(`install_reconnected_survivors`, 재동기화의 재attach 포함)는 살아남은 surface 의 이름을 지우고 세대를 올린다. 새 연결의 첫 값 전(구버전 서버면 계속)에는 이름 미상이고, 옛 연결에서 연 캡처 배너는 닫힌다. 같은 연결의 구조 delta 병합은 서버가 같은 값을 다시 보내지 않으므로 살아남은 terminal 의 이름을 유지한다.
- **구버전 호환**: 구버전 client 는 `Foreground` 를 파싱 실패로 무시한다. 구버전 server 는 보내지 않아 저장소가 비고, 이름을 쓰는 기능은 지금처럼 이름 미상으로 동작한다(규칙 미일치, 메뉴 비활성 형태).

## 주의 환기(attention) 전파

attention의 생성·해제·표시 규칙은 [주의 환기 기능](../features/surface-highlight/index.md)에 모아 둔다.
원격 전달은 다음 순서로 처리한다.

1. 서버의 `forward_attention`이 1Hz `Tick::Busy`에서 `attention_forwards`의 변화분을 읽는다.
   main·parked·headless 모두 실행한다. 캐시는 holder와 kind를 함께 비교한다.
2. `Attention { surface_id, kind }`를 해당 holder에 보낸다. 원격 ID와 completion/needs_input 또는 null을 사용한다.
   host 타입과 wire 타입은 `AttentionKind::to_wire`/`from_wire`로 변환한다.
3. client reader가 MirrorEvent에 넣고, 적용할 engine을 찾은 뒤 원격 ID를 로컬 ID로 바꾼다.
   `set_mirror_surface_attention`이 기존 AttentionStore에 적용하므로 같은 테두리·탭·배지가 사용된다.
4. mirror의 실제 사용자 확인은 레코드를 제거한 경우에만 `pending_attention_clear_forward`에 넣는다.
   `dispatch_pending_attention_clear_forwards`가 원격 ID로 바꾸어 ClientAttentionClear를 보낸다.
5. server의 `apply_attached_attention_clear`는 surface의 workspace holder인지 검증하고 기본 clear 함수를 부른다.
   서버 로컬 GUI에 적용되는 hard 점유 검사를 이 함수에 다시 넣지 않는다.

서버 push와 mirror 삭제는 로컬 raise/clear 함수를 사용하지 않는다.
raise에는 mirror 차단이 있고 clear에는 서버로 전달할 메시지 생성이 있기 때문이다.
삭제 시에는 `forget_mirror_surface_attention`으로 정리한다. kind 변환은 같은 surface이므로 레코드를 유지한다.

차분 전송은 같은 값의 재전송을 보장하지 않는다. send가 실패해도 다음 tick의 값이 같으면 다시 보내지 않는다.
손실은 이 문서의 Loss·재attach 규칙으로 처리한다. 새 surface의 null 초기값이 매핑보다 먼저 도착해
버려져도 양쪽에 레코드가 없으므로 결과는 같다. 신규 attach는 매핑을 동기 구성한 뒤 reader를 시작한다.

## raw 출력 효과의 처리자

서버와 attach client 는 같은 raw 바이트를 받으므로 그 바이트의 사용자 쪽 효과(OSC 52 쓰기·읽기, 알림 소리)는 한쪽만 낸다. GUI mirror 연결은 handshake 직후 효과를 맡겠다고 선언하고(`StreamControl::ClientTerminalEffects`), 그 뒤 이 연결로 넘어간 바이트의 클립보드 효과와, 점유 대상 workspace 에 속한 새 알림의 소리는 client 가 자기 클립보드와 자기 설정으로 낸다. 표시 위치로만 놓인 알림(`NotificationBelonging::Placed`)의 소리는 넘기지 않는다. CLI attach 는 선언하지 않으므로 GUI 서버에서는 서버가 낸다. GUI 서버에서는 알림 기록·attention·훅이 어느 경우든 서버에 남는다. headless 서버는 raw OSC·Bell 에서 서버 알림·attention·훅을 만들지 않고, IPC 등으로 서버가 만든 알림만 저장하고, 그중 점유 대상 workspace 에 속한 알림의 소리만 선언한 연결에 넘긴다. client 는 원격 프로그램의 OSC 52 쓰기가 오가는 동안 진행을 보여 준다. 벨 알림은 어느 쪽에서도 소리를 내지 않는다. 터미널 BEL의 소리는 이 규칙의 예외로, mirror 도 같은 바이트에서 BEL 을 받으므로 서버 창과 client 창이 각자 판정한다. 자기 창이 OS 포커스를 가졌고 그 창에서 키 입력을 받는 터미널이 BEL을 낸 터미널이며 자기 설정 `general.bell_sound`가 켜져 있을 때만 낸다([알림 소리](../features/notifications/index.md#알림-소리)).

정확한 조건은 아래 코드와 시험이 정본이다.

| 영역 | 코드 | 시험 |
|---|---|---|
| 선언과 사건 표지 | `StreamHub::accepts_terminal_effects`, `poll_attach_subscriptions`(`src/remote/subscription.rs`), `TerminalState::ingest`(`crates/tasty-terminal/src/lib.rs`), `effects_held_prefix`(`crates/tasty-terminal/src/attach_stream.rs`) | `attach_stream_tests.rs`의 `only_events_from_bytes_an_effects_owner_stream_carried_are_marked`, `a_sequence_begun_for_an_effects_owner_stays_its_effect_after_the_receiver_closes`, `an_owner_sequence_cancelled_by_esc_leaves_the_next_sequence_to_the_server`, `an_owner_sequence_opened_by_a_c1_introducer_ends_at_the_esc_that_cancels_it`, `a_control_byte_between_esc_and_the_introducer_keeps_the_cancel_boundary`, `an_esc_read_as_part_of_a_utf8_character_does_not_end_the_owner_osc`, `a_c1_introducer_without_esc_ends_the_owner_sequence` |
| 서버의 OSC 52 처리 | `src/app/services/impl_pty.rs`, `src/app/services/impl_clipboard.rs` | `impl_pty_tests.rs`의 `osc52_on_a_terminal_delivered_to_an_attach_client_leaves_the_server_clipboard_alone` |
| mirror 손실 처리 | `begin_resync`(`src/app/attach/attach_client/output.rs`), `Terminal::break_stream`, `apply_one_mirror_event`의 Data 분기 | `a_broken_stream_drops_the_unfinished_sequence`, `output_after_a_loss_marker_reaches_neither_the_mirror_nor_copy_progress` |
| 알림 소리 | `EngineMut::hand_notification_sound_to_attach_client`(`src/remote/notification_sound.rs`), `NOTIFICATION_SOUND_CAPABILITY`, `App::mirror_receives_notification_sounds`, `MirrorOutbox`, `NotificationBelonging`(`src/app/command.rs`) | `a_new_notification_sound_goes_to_the_attach_client_that_holds_its_surface`, `only_notifications_that_belong_to_the_workspace_hand_their_sound_to_its_holder`, `a_surface_from_another_workspace_does_not_pick_the_sound_holder`, `headless_hands_only_sounds_of_notifications_that_belong_to_the_workspace`, `a_notification_sound_becomes_its_own_event`, `notification_sounds_after_a_loss_marker_are_dropped`, `notification_sounds_neither_take_output_room_nor_desync`, `restoring_the_front_keeps_the_sound_limit`, `a_droppable_frame_is_dropped_without_a_loss` |
| OSC 52 복사 진행 | `CopyProgress`(`src/remote/copy_progress.rs`), `App::settle_attach_copies`·`fail_copies_of_ending_sessions`·`copy_result_scope`(`src/app/attach/attach_client/copy_waits.rs`), `attach_loading` | `copy_progress_tests.rs`, `copy_waits.rs`의 시험 |

선언을 처리하기 전의 짧은 구간, 구독 경계에 걸친 시퀀스, 이 기능 전 버전과 섞인 조합에서는 양쪽이 함께 처리하거나 어느 쪽도 효과를 내지 않을 수 있다. 서버 사용자의 직접 선택 복사, IPC `clipboard.set_text`, 로컬 스크린샷 복사는 raw 바이트 효과가 아니라 이 구분을 쓰지 않는다.

## mesh mirror 채널

`MeshContext.ime_cursor`를 요청한 클라이언트에만 서버가 포커스된 편집기의 후보창 위치를 보낸다. `MeshImeCursor`는 다음 `MeshData`의 surface·frame ID·generation·frame_seq와 일치해야 한다. 본문 기준 논리 좌표를 현재 배율과 화면 위치에 맞게 바꾼다. 새 프레임에 위치가 없거나 청크가 유실되면 이전 위치를 쓰지 않는다. 구버전 클라이언트는 이 필드를 생략하고 구버전 서버는 무시한다. 이 메시지는 복사 텍스트나 편집 결과를 담지 않는다.

egui-mesh surface(번들 image 와 커스텀 plugin 의 egui-mesh kind — 서버 등록부에서 같은 plugin 소유의 egui-mesh 로 확인된 것. markdown 은 WebView 본문을 사용해 대상이 아니다 — attach 시 mesh 가 아니라 아래 "markdown content 채널" 로 mirror 된다)가 mirror pane 에 뜨면, 원격의 실제 plugin 프로세스가 그리는 GPU mesh 프레임을 client 로 스트리밍해 렌더하고 client 입력을 원격으로 forward 한다. 개념·기능 범위는 [features/remote-attach](../features/remote-attach/index.md#surface-단위-vs-workspace-단위), 헤드리스 부트스트랩·로컬 egui-mesh 파이프라인 자체는 [egui-mesh-channel.md](egui-mesh-channel.md#attach-mesh-mirror-소비-경로), 여기엔 attach 프로토콜 전송 경로만 설명한다.

- **구독 = `MeshContext` (별도 핸드셰이크 없음)**: client 가 mesh surface 를 그리기 시작하면 `StreamControl::MeshContext{surface_id, width_px, height_px, pixels_per_point, theme, focused}` 를 보내는 것 자체가 구독 신호를 겸한다 — capability negotiation 을 위한 별도 확인/ack 프레임이 없다. 서버 `MeshMirrorRegistry::upsert`(`src/remote/mesh_mirror.rs`)가 이 정보를 최초 수신 시점에 등록하고, 이후 값이 실제로 바뀔 때만(geometry/theme/focus 변경 시) client 가 재전송한다(`forward_attach_mesh_context`, `src/view/main/attach_mesh_input.rs`) — 매 프레임 재전송하지 않는다.
- **`MeshInput` 누적**: 포인터/키/스크롤/IME 이벤트는 `AttachMeshForwardState.events`(client, dedup 없이 순서 보존)에 프레임마다 쌓였다가, 다음 redraw 의 `forward_attach_mesh_context` 호출에서 `RawInputWire{modifiers, events, ..}` 로 묶여 `MeshInput{surface_id, input}` 1회 전송된다. 서버는 `MeshMirrorRegistry::push_input` 이 `pending_events` 에 extend 하고 `last_modifiers` 를 갱신 + `dirty=true` 로 표시 — 구독이 없는 surface_id 면 `false` 를 반환해 서버 dispatch 가 `MeshError` 로 회신한다(아래).
- **frame 소비·forward (headless-as-server / gui parked engine)**: 실제 구동/relay 로직은
  `plugin_bridge::mesh_forward::forward_mesh_frames_for_engine`(`src/plugin_bridge/mesh_forward.rs`,
  gui/headless 공용)에 있다 — `mesh_mirror.take_dirty`/`take_pending_events`/`last_modifiers`
  를 읽어 로컬 `PluginManager` 에 `SurfaceSetContextParams.raw_input` 으로 흘려보내고, plugin
  이 그린 결과 mesh 프레임을 `StreamTag::MeshData` 청크로 client 에 push 한다(청크 분할
  이유: 텍스처 델타 포함 paint frame 이 `MAX_FRAME_LEN` 을 초과할 수 있음). 이 함수는 **로컬
  authoritative render loop(살아있는 window)가 없는 engine 전용** — 두 소비처가 있다:
  헤드리스 부트스트랩(`src/boot/headless_plugins.rs::pump_plugins` 가 매 tick 호출)과, gui
  인스턴스에서 macOS 최소화로 window 가 파괴되고 `App.engines` 에서 parked 관계가 된
  engine(`App::about_to_wait`, `src/app/event_handler.rs` 가 매 tick parked engine
  전부를 순회하며 호출 — `window_lifecycle.rs` 의 창 복원이 `unpark_first_main` 으로 1개씩만
  꺼내므로, 여러 window 가 동시에 최소화돼 있어도 나머지는 계속 이 순회 대상으로 남는다).
  plugin 이 입력 없이 다시 그려 달라고 하면(`SurfaceInvalidated`) 두 소비처 모두 호출 직전에
  그 surface 의 미러를 dirty 로 표시해(`MeshMirrorRegistry::mark_invalidated`) 같은 호출에서
  context 가 나간다(대기 입력이 없으면 빈 입력, 있으면 그 입력과 함께. [egui-mesh-channel.md](egui-mesh-channel.md#plugin-self-repaint-out-of-band-상태-변경)).
  client reader 스레드는 `tasty_ipc::mesh_stream::MeshFrameAssembler` 로 청크를 재조립해
  `MirrorEvent::Mesh(remote_surface_id, generation, frame_seq, full_textures, bytes, cursor)` 를
  메인 스레드 버퍼에 쌓고, `AttachMeshFrameStore::update`(`src/remote/mesh_frames.rs`)에
  저장된 것을 GPU 렌더 경로(`render_attach_mesh_surfaces`, `src/gfx/gpu/egui_mesh_prepare.rs`)
  가 소비해 화면에 그린다.
- **창이 있는 서버**의 `relay_subscribed_mesh`는 최초 렌더 또는 대기 입력이 있을 때 플러그인에 컨텍스트를 보내고, 평소에는 로컬에서 그린 프레임을 전달한다. 전체 텍스처가 필요한데 입력이 없으면 창의 다음 렌더에 요청한다.
- 긴 한 줄을 편집하면 화면 밖 글자의 정점까지 포함된 그림이 클라이언트의 수신 큐보다 커질 수 있다. 서버는 1 MiB가 넘는 mesh에서 가로 클립 영역 밖 한쪽에 세 정점이 모두 있는 삼각형을 전송 전에 뺀다. 픽셀 반올림을 고려해 양옆 한 물리 픽셀은 남긴다. 텍스트 자체, 표시 순서, 텍스처 갱신과 후보창 위치는 그대로다.
- **큰 입력**. 직렬화한 `MeshInput`이 1 MiB 이하면 Control 한 프레임으로 보낸다. 그보다 크고 8 MiB 이하이면 서버가 descriptor에 `mesh_input_chunks`를 알린 경우에만 클라이언트가 `MeshData`로 나눠 보낸다. 한 묶음의 모든 조각을 같은 연결에서 연속으로 보내고 마지막 조각 뒤에 입력 확인 지점을 둔다. 반대 방향의 화면 전송과 같은 헤더를 쓰며 입력에는 generation·frame_seq가 0이고 full_textures는 거짓이다. 서버는 연결마다 한 묶음만 순서대로 조립한다. 조각이 빠지거나 헤더가 어긋나면 일부만 전달하지 않는다. 원래 surface ID와 일치하는 입력만 일반 입력과 같은 순서로 점유와 구독을 검사한 뒤 플러그인에 전달한다.
- **편집 결과**는 descriptor의 `mesh_edit_relay`, 클라이언트의 `MeshContext.mesh_edit_relay`, 서버의 surface별 `MeshEditSupport`로 협상한다. 플러그인이 지원하지 않으면 원래 키가 전달된다. 서버는 요청 번호를 발급하고 점유·연결·활성화 세대에 묶인 구독에 원래 번호를 보관한다. 각 pump에서 로컬 편집 보류를 처리하기 전에 구독을 확인하고 `MeshEditOutcome`을 보낸다. 새 화면을 기다리지 않는다.
- 복사 텍스트는 UTF-8 경계로 96 KiB씩 분리한다. 클라이언트는 8 MiB 이하의 연속된 조각만 합친다. 요청한 창이 키를 잃거나 세션이 종료되면 폐기한다. 1초 안에 실행하지 않았다는 회신을 받은 경우에만 원래 키를 한 번 더 처리한다. 유실·시간 초과·상태 불명은 재생하지 않는다.
- **`MeshFullResendRequest` 복구**: 텍스처 델타 체인이 깨졌다고 판단되면(로컬 `EguiMeshRenderTarget` 의 generation 검증 실패 등) client 가 `attach_mesh_full_requests`(`GpuState`)에 surface_id 를 쌓고, `App::dispatch_pending_mesh_full_resend_forwards`가 `MeshFullResendRequest{surface_id}` 를 서버로 forward 한다. 서버는 이를 받으면 `MeshMirrorRegistry::request_full_resend` 로 해당 surface 의 다음 프레임을 풀 텍스처 포함(full_textures=true)으로 강제한다. 서버는 표시만 세우므로 같은 요청을 여러 번 받아도 풀 프레임은 한 번 나가고, 재요청은 진행 중인 요청을 취소하지 않는다. 그래서 client 는 단절을 발견하면 바로 한 번 보내고, 풀 프레임을 받지 못한 동안에는 0.5초에서 시작해 두 배씩, 최대 5초 간격으로만 다시 보낸다(`src/gfx/gpu/egui_mesh_prepare/full_request.rs`). 간격이 차지 않은 동안에는 요청도 redraw 표시도 만들지 않고 그 시각에 다시 그리도록 예약한다. 매 프레임 다시 보내면 바쁜 서버에 요청이 쌓여 서버 회차를 잡아먹고, client 도 응답을 기다리며 계속 다시 그린다. 풀 프레임을 받으면 간격은 처음으로 돌아간다. 로컬 plugin 경로는 응답이 latest-wins 버퍼에서 덮일 수 있어 지금처럼 매 tick 다시 요청한다([egui-mesh-channel](egui-mesh-channel.md)).
- **`MeshError` — 명시적 단발 실패**: 구독 안 된 surface 로의 `MeshInput`(홀더 불일치 포함, `EngineMut::apply_attached_mesh_input` 의 holder 검증) 등은 조용히 drop 하지 않고 `MeshError{surface_id, reason}` 를 1회 회신한다(설계 결정: 조용한 drop 보다 명시적 실패가 디버깅에 유리). client 측 소비는 현재 로그 레벨 처리만(재시도/toast 없음) — 세션이 정상이면 애초에 발생하지 않는 방어적 경로.
- **View/App 실행 경계를 건너는 forward 요청**: `MainView`는 `EngineRead`로 표시 값을 읽고 입력·geometry를 모은 뒤 원 `SurfaceBinding`을 담은 프레임 효과 `InputEffect::RemoteMesh`/`DrawEffect::RemoteMeshFull`을 큐에 넣는다. App의 프레임 효과 적용이 binding을 확인해 `RemoteState.pending_mesh_*`를 갱신한다. View가 실행 큐나 socket writer를 직접 빌리지 않는다. 이후 `App::about_to_wait`의 `dispatch_pending_mesh_*_forwards`가 owning 세션의 remote ID로 치환해 전송한다. resize도 App의 `resize_terminals` 실행에서 forward 큐에 넣고 같은 세션 경계를 따른다.
- **surface 디스크립터의 display_name**: `build_workspace_tree_surfaces` 가 보내는 mesh 디스크립터는 `{remote_id, role:"mesh", kind, plugin_id, display_name, bed_focus}` — `Surface::attach_mesh_info()`(kind/plugin_id 만 반환)와 별개로, 이미 존재하는 `Surface::display_name()`(`EguiMeshSurface` 는 실제 파일명 등을 반환)도 함께 조회해 실어보낸다. client 의 `MirrorMeshInfo` 구성(`merge_survivor_mapping`)은 이 필드를 우선 쓰고, 필드가 없는 경우(구버전 서버 등)에만 `kind` 문자열로 fallback한다.

## markdown content 채널

markdown surface 는 webview kind 라 plugin 에 egui-mesh paint 채널이 없다([WebView 호스트 계약](../design/systems/webview.md)). 그래서 mirror 는 렌더 결과가 아니라 **원문 문자열**을 나르고, client 의 markdown plugin 이 자기 테마·자기 recent 로 다시 그린다. 결정의 근거·대안·재검토 조건은 [원격 attach (Remote attach)](../features/remote-attach/index.md), 여기서는 전송 경로를 설명한다.

- **핸드셰이크는 좌표만 싣는다**: `{remote_id, role:"markdown", kind, file, display_name}`. 원문은 트리 디스크립터를 문서 크기만큼 부풀리므로 싣지 않는다 — client 가 필요할 때 아래 채널로 따로 가져온다(lazy).
- **client 의 surface 구성**: `merge_survivor_mapping`(`src/app/attach/attach_client/survivors.rs`)이 `role:"markdown"` leaf 를 `EmptySurface` 대신 descriptor 의 `kind` 로 만든다(`DocumentMirror::materialize`, `src/app/attach/attach_client/documents.rs`) — 조건은 client 에 등록된 그 kind 가 `mirror_content` 를 선언했는가 하나다. kind 이름이나 plugin id 는 보지 않는다. `kind` 를 싣지 않는 이전 빌드 서버의 descriptor 면 `mirror_content` 를 선언한 철회되지 않은 kind 중 이름 순으로 첫 kind 를 쓴다. descriptor 의 kind 가 **아직 등록되지 않았으면**(꺼져 있던 plugin 을 세션 중에 켜는 경우 등) leaf 는 kind 대기 placeholder(`EmptySurface::new_deferred_plugin`)가 되고, 표시 시점에 `src/app/startup/window_lifecycle/pending.rs` 가 부르는 `reify_displayed_mirror_resources`(`src/app/attach/attach_client/resources.rs`)가 mirror surface 의 placeholder 만 골라 kind 등록 뒤 registry 의 `restore` 로 실제화한다(일반 layout 복원은 이 경로가 아니라 journal 의 `activate_restored_surface` 를 쓴다) — plugin 에는 `surface.restore` 의 data 로 생성 params 와 같은 모양이 가서 plugin 은 어느 경로든 `remote` 키로 mirror 문서임을 안다(탭 제목은 그 경로에 생성 params 가 없어 plugin 이 응답의 `display_name` 으로 돌려준다). 그 kind 가 이미 등록돼 있는데 `mirror_content` 를 선언하지 않았으면 대기하지 않고 빈 surface 로 남는다. 이 실제화는 `restore` 전에 등록된 kind 가 처음 받은 role 의 능력(원문은 `mirror_content`, viewer 는 `mirror_viewer`)을 선언했는지 검사해 선언했을 때만 한다(`documents::deferred_available`). role 은 placeholder 가 보관한 생성 params 의 원격 모드(`remote.file`·`remote.html_entry`)에서 다시 읽는다. `kind` 가 없는 이전 빌드 서버의 descriptor 는 선언한 kind 가 없으면 대기하지 않고 빈 surface 로 남는다. 생성 params 는 `{display_name, remote:{file}}` 이다: 최상위 `file` 이 아니라 `remote.file` 에 싣는 것은 plugin 이 그 경로로 **자기 로컬 파일을 읽지 않게** 하려는 것이다(최상위 `file` 은 로컬 열기·cwd 도출·recent 기록을 모두 켠다). 구조 delta 로 트리가 다시 와도 이미 같은 종류의 문서이던 leaf 는 `materialize_document`(`src/app/attach/attach_client/survivors.rs`)가 **같은 plugin surface 를 그대로 둔다** — 새로 만들면 plugin 이 문서를 다시 받는다. 트리에서 빠진 leaf·재연결로 사라진 leaf·mirror 정리는 `documents::destroy`가 manager의 명시 destroy 경로로 소유 plugin 에 통지한다. wrapper의 Rust Drop이나 destroy enqueue 자체는 plugin에서 파괴가 끝났다는 증거가 아니다. 관측이 필요한 resource retirement는 원 instance에 묶인 receipt를 별도로 기다린다. 세션이 든 로컬 markdown id 집합은 `AttachClientSession.markdown_locals` 이고 아래 요청·회신의 인가 대상도 이 집합이다.
- **plugin → host 요청**: markdown plugin 은 `mirror.content.request {surface_id(로컬), agent_origin?}` 를 호출한다(`agent_origin: true` 는 바깥 호출자의 `markdown.reload` 가 건 요청 표시 — 아래 절단 표시 참조. `src/adapters/ipc/handler/remote/markdown_mirror.rs`. plugin 은 토큰 없이 부르고 Agent 에게는 `fs.read` 를 요구한다). host 는 `request_id` 만 즉시 회신하고 `RemoteState.pending_markdown_content_forward` 에 쌓는다 — 원문은 attach 왕복을 기다려야 해서 `mirror.git.query` 와 같은 비동기 accept 다. namespace 가 `markdown.` 이 아닌 것은 그 prefix 가 plugin 으로 forward 되기 때문이다([플러그인 제작 가이드](plugin-development.md) 참고). `App::dispatch_pending_markdown_content_forwards`(`about_to_wait`)가 drain 해 원격 id 로 치환한 뒤 아래 조회 이벤트를 보낸다. 세션을 못 찾거나 송신이 실패하면 그 자리에서 같은 `request_id` 로 `ok:false` 결과를 plugin 에 돌려준다. 보낸 요청은 세션 상태의 `MarkdownRequests`(`crates/tasty-attach-client/src/markdown_requests.rs`)가 회신 마감(`MARKDOWN_CONTENT_REPLY_TIMEOUT`)과 함께 기다린다 — 연결이 살아 있어도 회신 프레임이 사라지거나 서버가 이 이벤트를 모르면(알 수 없는 event 는 조용히 무시한다) 회신이 오지 않기 때문이다. 같은 dispatch 회차가 마감이 지난 요청을 `App::expire_markdown_content_requests`(`src/app/attach/attach_client/markdown_deadline.rs`)로 끝낸다: 만료한 요청마다(자동·에이전트 요청 포함) 같은 `request_id` 의 `ok:false` 를 plugin 에 보내고, 사용자 대기를 건 요청이면 그 대기도 내린다. plugin 은 그 id 를 기다리는 중일 때만 받아들이고, 끊김 화면을 보이는 중이 아니면 실패 상태를 그린다. 실패가 plugin 송신 큐에 들어가지 못하면(큐가 가득 참, `HostEventDelivery::Refused`) 같은 연결이 유지되는 동안은 요청 기록을 만료로 표시한 채 남겨 다음 회차에 같은 실패를 다시 보내고, 그동안 온 원격 회신은 늦은 회신으로 버린다. 그 사이 연결이 바뀌면 남은 만료 요청도 아래 재연결 실패(사유 `mirror workspace disconnected`) 한 번으로 끝나고, 그 송신은 다른 host → plugin 이벤트처럼 큐가 차 있으면 버려질 수 있다. 전용 타이머는 없다. 정상 루프의 다음 깨우기(1 초 `Tick::Busy` 포함)에 처리하므로 폴링 해상도는 약 1 초다. 같은 회차에 만료 처리보다 먼저 적용된 회신은 마감이 지났어도 받아들인다. journal 이 관측을 멈춘 동안에는 dispatch 도 돌지 않으므로, 그동안 지난 원문 요청의 마감은 관측이 재개된 뒤 첫 회차에 검사한다. 그 회차에 먼저 적용된 회신이 답한 요청은 위처럼 받아들이고, 그 뒤에도 남은 요청만 실패로 끝낸다 — 그 요청의 실패는 늦어질 뿐 빠지거나 두 번 나가지 않는다. 연결이 없는 세션의 요청은 끊김 경로가 이미 취소했으므로 실패를 다시 보내지 않고 버린다. 재연결(재동기화 포함)은 옛 연결로 보낸 요청과 접수했지만 아직 보내지 않은 요청(`discard_connection_requests` 가 큐에서 버린 요청)을 같은 `request_id` 의 실패로 끝낸 뒤 아래 변경 신호를 보낸다(`end_replaced_connection_requests`, `src/app/attach/attach_client/markdown_deadline.rs`) — 재동기화는 끊김 취소를 거치지 않고 plugin 은 접수 때 id 를 이미 받았으므로, 그대로 두면 최초 로딩·실패 상태의 문서는 그 요청을 기다리는 동안 변경 신호를 무시한다. 원문을 보이며 새로 고침을 기다리던 문서도 이 실패를 먼저 받아 변경 신호에 원문을 다시 요청한다(stale 표시만 남지 않는다).
- **host → plugin 결과**: 회신 이벤트는 로컬 id 로 치환돼 `mirror.content.result {surface_id, request_id, ok, file, source, truncated, reason}` host event 로 그 로컬 surface 를 소유한 plugin(`PluginManager::remote_surface_owner`)에만 unicast 된다. 게시 전이거나 닫힌 surface 면 보내지 않는다. 마감이 지나 이미 실패로 끝낸 요청의 늦은 회신도 보내지 않는다(`markdown_requests` 에 없는 request_id) — plugin 은 이미 그 요청을 기다리지 않고, 다시 받기는 새로 고침·변경 신호가 새 request_id 로 한다. 연결이 끊겨 Reconnecting 에 들어가면(`enter_reconnecting`) 그 세션의 모든 markdown leaf 에 `request_id: 0` + `ok:false` 를 보낸다 — `0` 은 발급되지 않는 값이라 "연결이 끊겼다" 는 abandon 신호다. plugin 은 대기 중인 요청을 끝내고, 원문을 이미 표시 중인 문서도 **끊김 상태**로 둔다(`MdDoc::apply_remote_result`) — 끊김 상태의 렌더는 로딩·실패·원문보다 앞서 끊김 문구 하나다(`render_document`). 끊김은 다음 성공 회신이 지운다. **재연결**(`reconnect_session`)은 survivor leaf 의 plugin surface 를 그대로 이어 써 원문 요청이 저절로 나가지 않으므로, `Connected` 로 되돌린 직후 세션의 로컬 markdown id 마다 아래 변경 신호(`mirror.content.changed`)를 한 번 보낸다. 근거·대안은 [원격 attach (Remote attach)](../features/remote-attach/index.md).
- **조회 (client→server)**: `{"event":"markdown_content_request", "request_id", "surface_id"}`. `list_dir`/`git_query` 와 같은 형태 — `StreamControl` enum **밖**의 raw JSON `event` 태그를 같은 `StreamTag::Control` 채널에 싣고, 서버는 알 수 없는 event 를 조용히 무시한다(전방/후방 호환). 파싱은 `tasty_ipc::stream_hub::MarkdownContentRequestMsg`, 소비는 `event_handler.rs::apply_markdown_content_request_msg`(gui, holder engine 순회)와 `boot/headless_stream.rs`(headless, 단일 engine).
- **회신 (server→client)**: 성공은 `{"event":"markdown_content_result", request_id, surface_id, ok:true, file, source, truncated}`, 실패는 같은 event 에 `ok:false` + `reason`. **에러 채널은 하나다** — client 가 그 `reason` 을 렌더의 `load_error` 로 옮긴다. **파일 없이 열린 markdown surface 는 에러가 아니다**: 서버에서도 빈 문서가 보이므로 `ok:true` + 빈 `file`/`source` 로 답한다.
- **파일은 서버 host 가 직접 읽는다** (`src/remote/server/content_queries.rs::handle_markdown_content_request`). 원문을 주는 surface 는 소유 plugin 이 그 kind 에 `mirror_content` 를 선언한 것뿐이다. 서버측 markdown plugin 에 되묻지 않는다 — `handle_git_query_request` 가 `tasty-git-core` 를 host 에서 직접 부르는 것과 같은 형태다. 대상 파일은 메인 루프에서 정하고 읽기와 회신은 worker 가 한다(위 "요청한 파일 일의 실행"). 에러 구분 수준도 `list_dir` 와 같다(`permission denied` 대 그 외 io 에러 문자열).
- **예산**: `MARKDOWN_CONTENT_BYTE_BUDGET = 700 KiB` — `LIST_DIR_ENTRIES_BYTE_BUDGET`·`GIT_QUERY_BYTE_BUDGET` 과 같은 근거(프레임 하드 상한 `MAX_FRAME_LEN` 1 MiB 보다 충분히 작게)이자 **같은 재는 대상**: 원문 바이트가 아니라 `serde_json` 문자열이 된 뒤의 바이트다(감싸는 따옴표 포함). 이스케이프는 `"`·`\`·개행에서 2 배, 그 밖의 제어문자에서 6 배(`\u00XX`)까지 부푸므로 원문으로 재면 이스케이프가 많은 문서가 예산을 통과한 뒤 프레임 상한을 넘어 세션이 끊긴다 — 예산이 막으려던 바로 그 사고다. 그래서 실리는 **원문** 길이는 이스케이프가 많을수록 짧다(최악 약 116 KiB). 비용표는 `json_escaped_char_len` 이고 BMP 전수 대조 테스트가 serde_json 과의 어긋남을 잡는다. 자르는 자리는 **UTF-8 문자 경계**(`char` 단위로 걷는다), 잘리면 `truncated: true` 로 알린다. markdown plugin 의 대용량 게이트(1 MiB)와는 다른 층이며, 그 게이트를 건드릴 파일은 직렬화하면 더 커지므로 항상 잘려서 도착한다.
- **인가**: `client_holds_workspace(client_id)` 하나("attach 점유 = 신뢰"). 새 permission 토큰을 만들지 않는다 — 이 채널이 나르는 것은 SSH 로 붙은 사용자가 이미 읽을 수 있는 그 호스트의 파일 원문이다. **인가되는 집합은 engine 전체다** — 그 술어는 **어떤** 워크스페이스든 점유했는가만 보고(`workspace_locks` 전체 스캔), 대상 조회는 `find_surface_by_id`(전 워크스페이스 순회)라 W2 만 점유한 client 도 W1 의 markdown 원문을 받는다. list_dir(wire 에 `dir` 문자열만·워크스페이스 바인딩 필드 없음)·git_query(engine 전역 `TerminalStore` 조회 또는 임의 `worktree_path`)와 같은 갈래이며, anchor 의 holder 를 직접 검증하는 채널(입력·resize·구조 op forward, `workspace_holder(ws) == client`)과는 다르다.
- **절단 표시**: client 는 `truncated: true` 를 **toast**(`attach.toast.mirror_markdown_truncated`, `apply_markdown_content_result_event`) 로 알리고 문서 본문에는 심지 않는다 — `list_dir` 의 `filepicker.remote_listing_truncated` 선례와 같다(본문에 심으면 원문의 일부인지 구분되지 않고, markdown 은 심는 자리가 코드펜스 안일 수 있다). 단 `agent_origin: true` 로 건 요청(에이전트의 `markdown.reload`)의 회신은 toast 없이 로그로만 남긴다 — 송신 때 세션의 `agent_requests`(`src/app/attach/attach_client/agent_origin.rs`)에 request_id 를 넣고 회신 때 꺼내 가른다(회신 마감으로 끝낸 요청은 만료 때 꺼낸다)([내부 팝업 시스템](../design/systems/popup.md)).
- **변경 신호 (server→client)**: `{"event":"markdown_changed", "surface_id"(원격)}`. 발신은 `src/remote/server/content_queries.rs::notify_markdown_changed` 이고 호출처는 `webview.set_url` 핸들러(`src/adapters/ipc/handler/webview.rs`) 하나다 — markdown plugin 의 재렌더(파일 감시·`markdown.reload`·테마 변경·최초 생성)는 전부 그 IPC 로 host 에 오므로 plugin 을 고치지 않고 신호원을 갖는다. 그래서 신호는 실제 파일 변경의 **상위 집합**이다. `mirror_content`·`mirror_viewer` 를 모두 선언하지 않은 kind 는 신호가 없다. 수신자는 `OccupancyRegistry::ready_workspace_holders` — 이 engine 의 워크스페이스를 하나라도 점유하고 descriptor 를 받은 client 전부(중복 없이)이고, 그 surface 를 담은 워크스페이스의 holder 로 좁히지 않는 근거는 [원격 attach (Remote attach)](../features/remote-attach/index.md) 에 있다. 점유가 없거나 notifier 가 없으면 아무것도 안 한다. descriptor 전에 생긴 변경은 신호를 버린다. mirror 문서는 descriptor 를 받은 뒤 위 조회로 원문을 받는다. HTML viewer 의 출처와 세대는 client 가 viewer 지원을 알린 시점에 따라 다른 프레임에 실린다. descriptor 전에 알렸으면 descriptor 가, 뒤에 알렸으면 그 선언에 이어지는 구조 delta 가 그때의 값을 담고, 뒤의 경우 descriptor 의 그 자리는 placeholder 다. GUI client 는 descriptor 를 받은 뒤에 알린다. 그래서 빠지는 변경이 없다(`src/app/attach/attach_activation/tests/first_event_tests.rs`). client 는 reader 체인의 `parse_markdown_changed` → `MirrorEvent::MarkdownChanged` 로 받아 `markdown_mirror_local` 로 로컬 mirror markdown leaf 에 매핑되는 것만 `mirror.content.changed {surface_id(로컬)}` 로 plugin 에 unicast 한다(자기가 mirror 하지 않는 문서의 신호는 버린다). plugin 의 반응은 문서가 무엇을 보여 주는가로 갈린다(`MdDoc::on_remote_changed`): 원문을 보여 주는 중이면 **다시 받지 않는다** — 새로고침 버튼 색만 바꾸고, 원문은 사용자가 누를 때 위 조회로 온다. 원문을 못 보여 주는 중(끊김·실패·로드 전)이고 요청이 진행 중이 아니면 다시 요청한다(재연결 신호가 이 갈래를 쓴다). 요청이 진행 중이면 무시한다. **서버가 헤드리스면 신호가 없다**: `webview.set_url`은 두 빌드에서 URL을 기록하지만 markdown 변경 신호 발신은 GUI 전용이다(조회·회신은 헤드리스에서도 된다). 테스트: `src/remote/server/content_queries.rs`의 `markdown_changed_tests`(수신자 집합·중복 없음·점유 없음·선언 밖 kind). `webview.set_url` 에서 그 함수로 이어지는 호출은 `webview.rs` 의 `set_url_on_markdown_surface_signals_attached_clients` 가 잰다(점유 client 의 스트림에 신호 한 번, 터미널 leaf 에는 없음 — 호출을 빼는 변이에서 실패한다).
- **서버는 헤드리스여도 된다.** 이 채널의 서버측 코드에는 feature 게이트가 하나도 없고(파일 read + control 프레임), 요청 소비도 두 조합에 각각 있다(gui `event_handler.rs`, headless `boot/headless_stream.rs`). 다만 **surface 를 만들 수 있어야** 그 앞이 성립하는데, 한때 헤드리스가 `webview` kind 를 등록하지 않아 `tab.create {type:"markdown"}` 이 `unknown surface kind` 로 죽었다 — 지금은 `boot/headless_plugins.rs` 의 `register_one_surface_kind` 가 세 rendering 을 전부 등록하고, 그 kind 를 지목한 생성 요청이 plugin 기동을 유발한다(`ensure_plugin_for_surface_kind`). 판정과 실측은 [headless-ipc-surface.md](headless-ipc-surface.md) 의 "등록된 kind 조회" 절.
- **테스트**: `tests/attach/attach_markdown_content_loopback.rs` 가 role 직렬화·왕복·없는 파일·점유 없는 client 거절·예산 초과 절단·**다른 워크스페이스만 점유한 client 의 인가**(engine 전체임을 값으로 고정) 여섯을 loopback 프로토콜 레벨로 고정한다. 그 여섯의 **자동 채널은 헤드리스 조합 하나뿐**이다(`check-headless` 의 전체 스위트 — [ci-gates.md](ci-gates.md)), 그래서 위 항목이 헤드리스에서 성립하지 않으면 이 시험들에는 도는 자리가 없다. 절단 테스트는 본문을 따옴표로만 채워(원문 400 KiB → 직렬화 800 KiB) **무엇을 세어 잘랐는지**까지 잰다 — 원문으로 쟀다면 잘리지 않고 통과한다.

## mirror 구조 변경 forward

mirror workspace의 split/new-tab/close/move/convert/restore는 로컬 journal의 구조를 직접 바꾸지 않고 원격 서버로 전달한다. 로컬 mirror 트리는 원격 확정 결과의 projection이다.

- App은 원 EngineId·connection epoch·sender와 local↔remote mapping, origin을 요청 값으로 고정한다. `prepare_journal_forward`와 `src/app/journal/forward.rs`가 durable enqueue 명령을 claim한 뒤 같은 연결·mapping인지 다시 검사한다. 기존 raw 입력이나 구조 전송을 재연결 뒤 새 sender로 자동 재송신하지 않는다.
- 로컬 forward operation의 Succeeded는 그 원 연결 큐에 접수됐다는 뜻이다. 원격 서버의 실행·확정 완료와 같지 않다. 서버가 해당 구조의 writer이며 원격 result/delta가 mirror 변경을 전달한다.
- 서버의 `src/app/journal/commands/inbound.rs`가 holder와 대상 workspace를 검증하고 명령으로 실행한다. result → delta → 새 surface snapshot/tap 순서를 유지해 ID mapping보다 raw 출력이 먼저 오지 않게 한다.
- `ConvertSurface`의 `file` 경로는 서버에서 검사한다. 현재 등록된 종류가 `mirror_content`를 제공하거나 `file`을 필수 `file_path`로 선언한 경우, 경로가 없으면 기존 화면을 유지하고 `path not found`를 돌려준다.
- 생성 op(`NewTab`·`SplitPane`·`SplitSurface`·`ConvertSurface`)는 선택 필드 `inherit_cwd`로 cwd 상속 원본을 싣는다. `tasty_ipc::stream::InheritCwd`가 wire 값을 정한다: 생략·`null`은 기준 없음, `{"surface": N}`은 원격 surface N, `"none"`은 상속 안 함이다. 다른 값은 `Unknown`으로 원래 값을 보존해 읽는다. 역직렬화가 실패하면 서버 hub가 그 프레임을 회신 없이 버려 client가 결과를 기다리게 되므로, 모르는 값은 op를 깨지 않고 서버가 `StructuralResult { ok: false }`로 거절한다.
  - client GUI는 요청을 낸 창의 View(`App::mirror_forward_op`), client IPC는 대상 pane의 completion View(`forwarding::local_op`)로 원본을 고른다. `remote_structural_op`가 원본을 원격 ID로 바꾸고, 매핑이 없으면 move target과 같이 보내지 않고 원 요청을 실패로 끝낸다.
  - 서버 `inbound.rs`의 `check_inherit_cwd`는 원본이 점유 workspace에 있고 anchor(또는 대상 surface)와 같은 pane인지 확인한다. 원본을 명시한 요청은 서버의 `inherit_cwd` 설정으로 막지 않고 서버 View의 선택을 읽지 않는다. 기준 없음이면 서버 View의 선택과 서버 설정을 쓴다(`create_spec.rs`의 `CwdSource`).
  - 서버는 descriptor `stream_capabilities`에 `ipc.stream.inherit-cwd`를 싣는다. handshake 판(`remote_link::PROTO`, 지금 2)은 두 쪽이 같은 값인지만 비교하므로, `inherit_cwd`를 이해하는지는 이 capability로 판단한다. 필드를 모르는 옛 서버는 무시하므로 기준 없음과 같은 결과가 되고 `"none"`만 지켜지지 않는다. client는 capability가 없어도 보내고, `"none"`을 보낼 때 info 로그를 남긴다.
- source와 target을 함께 갖는 move는 둘 다 같은 세션 mapping으로 원격 ID를 해소한다. local↔mirror 또는 다른 mirror workspace 사이 이동은 로컬 번호를 원격 번호처럼 보내지 않는다.
- user/agent origin은 요청과 함께 전달한다. 명시적인 user만 사용자 조작이다. 생략·null·알 수 없는 값은 agent로 처리하므로 이전 client가 출처 없이 닫은 항목은 사용자 복원 기록에 남지 않는다. 원격 user 표지가 로컬 View 포커스를 바꿀 권한을 주지는 않는다. 사용자 요청의 실패는 해당 View 정책에 따른 표시, 에이전트 실패는 로그로 처리한다.
- 원격 RestoreClosedItem은 anchor workspace의 서버 복원 기록만 사용한다. 비어 있다고 로컬 스택으로 fallback하지 않는다. 서버 로컬 복원의 전역 LIFO와 원격 workspace 범위는 구분한다.
- mirror 파일 경로는 원격 경로다. 로컬 존재 검사나 로컬 recent-file 기록으로 바꾸지 않는다. markdown.navigate의 accepted 응답 등 개별 비동기 API의 접수 의미는 실제 원격 실행 성공과 구별한다.
- headless attach client는 지원하지 않는다. 원격 서버로서 명령을 받는 headless와 GUI mirror를 연결해 외부 서버로 보내는 client를 혼동하지 않는다.

wire와 origin 호환의 결정 근거는 이 문서, close cleanup의 실제 완료는 [닫기 순서](../architecture/close-sequence.md)를 따른다. source 경로 정합이 구 client/server·지연·손실의 실행 검증을 대신하지 않는다.

## 서버 로컬(비-holder) 구조 변경 차단

hard 점유의 holder가 원격으로 전달한 구조 명령과, holder가 아닌 로컬 IPC/CLI가 같은 workspace를 바꾸려는 요청을 구별한다. 사용자 영향과 허용 범위는 [원격 attach 정책](../features/remote-attach/index.md#서버피점유측-비-holder-구조-변경-차단)을 따른다.

- 로컬 IPC의 `hard_occupied_structural_guard`는 명시 대상의 workspace를 해소해 점유를 검사한다. 레이아웃 공유가 켜진 점유는 막지 않되(`OccupancyRegistry::blocks_structure`), 공유와 관계없이 막는 method는 위 정책의 [허용하는 경우](../features/remote-attach/index.md#비-holder-구조-변경-허용)를 따른다. terminal.spawn은 pane override까지 반영한 최종 대상에서 검사한다. 대상 해소 실패는 원래 파라미터 검증 오류로 처리하며 현재 포커스로 바꾸지 않는다.
- 설정 `allow_local_layout`이 켜져 있으면 `attach_activation::poll`이 점유를 준비됨으로 바꿀 때 `set_shared_structure`를 함께 켠다. 그 뒤는 레이아웃 공유 버튼이 켠 것과 같은 상태다.
- holder의 forward는 `src/app/journal/commands/inbound.rs`에서 원 stream client·점유·대상 범위를 검사한다. 로컬 비-holder 가드를 공통 execution 함수 안에 무조건 넣어 정당한 holder까지 막지 않는다.
- 새 터미널의 논리 ID가 공개되기 전에 raw 출력이 도착하지 않아야 한다. 구조 observation은 멤버 등록과 pending tap의 physical generation을 기록하고, `src/remote/structure_sync.rs`가 필요한 result/delta 뒤에 새 tap을 연다.
- `RemoteState`가 notifier·대기 reply/tap을 소유한다. `take_structure_changed`는 reply가 남은 workspace를 보류 집합에 유지한다. OccupancyRegistry는 점유 판단 원본이며 socket/worker를 소유하지 않는다. forward reply가 남은 workspace의 tap을 먼저 열거나 같은 surface에 두 번 등록하지 않는다.
- 실제 구독은 `src/remote/subscription.rs`가 원 grant·terminal generation·StreamHub registration을 검사한다. 큐 손실과 stale 구독은 명시적으로 끊거나 버리고, parser/PTY를 대신 종료하지 않는다.

## SSH 터널 (원격 client 공통)

`crates/tasty-remote/src/ssh/mod.rs` — `remote attach` 와 `remote check` 가 공유.

- **시스템 ssh 위임**: 자체 암호화 없이 시스템 `ssh` 를 자식 프로세스로 실행. 사용자 `~/.ssh/config`·agent·known_hosts 재사용. **Windows 는 시스템 OpenSSH 풀경로**(`%WINDIR%\System32\OpenSSH\ssh.exe`) 우선 — git 번들 ssh 는 윈도우 ssh-agent(named pipe)를 못 봐 무암호 인증 실패.
- 검증 장비의 SSH 호스트 키 옵션은 [원격 모듈 문서](../../crates/tasty-remote/README.md)에 정리했다.
- **원격 포트 발견**: 기본 `auto` = subcommand → file-unix → file-windows 순서로 원격 DefaultShell 4종(PowerShell/cmd/git bash/unix) 커버. `tasty-attach` 프로필의 `port_mode` 로 고정하고 `remote_tasty` 로 원격 바이너리 경로(기본 `tasty`)를 정한다.
- **포트 발견 상한(no-hang)**: 포트 발견/셸 감지는 무기한 블록하지 않는다 — ssh `-o ConnectTimeout`(`SSH_CONNECT_TIMEOUT` 10초, 연결 수립) + ssh 자식 1개당 프로세스 레벨 감시(`PORT_DISCOVERY_STEP_TIMEOUT` 20초, kill + wait 로 좀비 없이 회수) + 저수준 발견 호출 1회의 전체 예산(`PORT_DISCOVERY_TOTAL_TIMEOUT` 45초, 체인 단계 수만큼 곱해지는 것을 차단) 3겹. 레코드 조회가 다시 볼 수 있는 실패로 끝나 숫자 발견으로 넘어가면 그 호출은 새 45초 예산으로 시작하므로, 소비자 한 번의 대기는 최악 두 예산의 합이다(미실행·파싱 실패만 넘어가고 타임아웃·연결 실패는 넘어가지 않는다). 상수는 `tasty-net-ssh` 에 있고 `crates/tasty-remote/src/ssh/mod.rs` 가 다시 내보낸다. 프로필 `extra_options` 의 `ConnectTimeout` 이 기본값을 이긴다(ssh(1) first-wins → 기본값을 뒤에 push). 근거 → [원격 접속 프로필 + Passkey (remote_tool)](../features/remote-profiles/index.md), 상세 → [features/remote-attach "연결 시도 상한"](../features/remote-attach/index.md#연결-시도-상한-no-hang).
- **포트 발견용 ssh 자식의 취소**: `tasty-net-ssh` 의 포트 발견이 worker에서 child를 관리한다(`SshCancel` 은 그 크레이트의 타입을 다시 내보낸 것). GUI browser, auto-attach의 AttemptToken, ProfileDetections worker가 `SshCancel::scope()`를 설치한다. App의 `request_cancel()`은 취소 flag만 세우며 worker가 kill/wait와 결과 회수를 담당한다. 취소 요청, child reap, worker join은 별도 관측이다. 취소 이후에는 auto 체인의 나머지 단계를 실행하지 않으며 `Cancelled`는 fallback 대상이 아니다. IPC 소켓이 끊겼다는 사실만으로 모든 작업에 취소가 전달된다고 보장하지 않는다.
- **포트 발견 실패 진단**: 전 단계 실패 시 `tasty-net-ssh` 가 exit code 기반(로케일 무관)으로 분류하고 `PortDiscoveryError`(`crates/tasty-remote/src/ssh/mod.rs`)가 그 분류를 번역해 보이며, SSH 연결 실패 / 원격 인스턴스 미실행 / 원격 인스턴스 종료 확정 / 포트 파싱 실패 + 위 상한 초과 시 타임아웃 + 사용자 취소, 6분류한다 — 원격 raw stderr 는 `Display` 에 노출하지 않고 `tracing::debug!` 로만 남긴다(타임아웃·취소 경로도 동일). auto 체인이 전 단계 실패하면 `tasty-net-ssh` 가 가장 확정적인 분류를 대표로 고른다(취소 > 종료 확정 > 타임아웃 > SSH 연결 실패 > 미실행 > 파싱 실패 순. 취소는 사용자가 끊었다는 확정 사실이라 시간·연결 실패로 보고하면 오도한다). 상세 → [features/remote-attach "원격 포트 발견 실패 진단"](../features/remote-attach/index.md#원격-포트-발견-실패-진단).
- **터널 생명주기**: detach/종료 시 자식 ssh kill(고아 터널 방지)하되 **원격 데몬은 생존**(server-owns-PTY persistence = detach 의 본질). 종료 경로를 거치지 않는 비정상 종료(SIGTERM·SIGKILL 등)에 대비해 `SshTunnel::establish`는 ssh를 `tasty_reaper::spawn_bound_to_host`로 띄운다. Linux는 `PR_SET_PDEATHSIG`(SIGTERM)를 프로세스 수명의 전용 spawner 스레드에서 걸어 터널을 띄운 워커 스레드가 끝나도 유지되고 호스트가 끝나면 함께 끝난다. Windows는 호스트 Job Object(`init_host_reaper`를 부른 호스트만, CLI 제외)에 등록하고, macOS는 결속하지 않는다. OS와 관계없이 정상 종료(메뉴 종료·마지막 창 닫기·debug `system.shutdown` 등 종료 머신을 거치는 경로)에서는 `Remote::begin_shutdown`이 세션과 대기 연결을 비우고 시도를 취소해 터널을 회수한다. 그래서 OS별 보장은 다음과 같다. Linux는 정상 종료와 SIGTERM·SIGKILL·크래시 모두 터널이 끝난다(SIGTERM만 실측). Windows는 Job Object의 `KILL_ON_JOB_CLOSE`로 호스트 프로세스가 어떻게 끝나도 함께 끝나지만, job 생성·등록이 실패하면 정상 종료만 보장한다(코드 대조, 실 기기 미측정). macOS는 정상 종료만 보장하며 SIGTERM·SIGKILL·크래시로 끝나면 터널이 남을 수 있다(실 기기 미측정). 정상 종료 경로는 Linux에서 PDEATHSIG를 끈 빌드로 `system.shutdown` 뒤 터널 0, SIGTERM 뒤 터널 1을 확인했다. 자동 재연결(attach 한정): 지수 백오프(0.5s→30s)로 터널+attach 재수립(`--no-reconnect` 로 끔) — 이 재연결은 `run_attach_on_port` 가 반환하는 `AttachExit::Disconnected` 를 전제로 한다. mirror-dump/workspace-mirror-dump 모드는 처음부터 reader 를 별도 스레드 + `mpsc::channel` 로 분리해 `rx.recv_timeout` 의 `RecvTimeoutError::Disconnected`(끊김) vs `Timeout`(정상 deadline) 을 구분해 이를 반환해왔다. `--raw` 모드(`run_raw_bridge`)도 동일 계약을 만족한다 — server reader 스레드가 `mpsc` 채널에 보내고(`RawEvent::Server`/`ServerRecvErr`), main 은 `rx.recv()`(deadline 없이 블로킹)만 기다린다. server reader 의 `conn.recv()` 가 `Err` 면 `RawEvent::ServerRecvErr` 를 명시적으로 보내 `AttachExit::Disconnected` 로 이어진다.
- **stdin은 스레드 하나가 읽는다.** 프로세스 시작 때
  [`spawn_stdin_reader`](../../crates/tasty-cli/src/local/attach.rs)를 한 번 호출한다.
  읽은 청크는 `StdinSlot`(`Arc<Mutex<Option<mpsc::Sender<RawEvent>>>>`)의 현재 sender로
  보낸다. 재연결 때 `install_sender`로 sender만 교체해 두 리더가 같은 stdin을 읽는
  경합을 피한다.

- **재연결 중 입력이 사라질 수 있는 구간**: 이전 세션이 끝나 슬롯이 `None`이거나 수신 측이 이미 종료된 sender를 가리킬 때는 입력 청크를 보내지 못한다. 리더 스레드는 **그 청크만 버리고 계속 읽는다.**
  슬롯을 바꾸는 함수는 `install_sender`뿐이다. 리더 스레드가 슬롯까지 수정해 새 연결을 덮어쓰지 않도록 한다(ABA 경쟁 방지).
  입력 유실은 재연결 중 세션을 바꾸는 구간에서 발생하며, 리더 스레드가 누적돼 시간이 갈수록 커지는 문제는 아니다.
  슬롯이 비어 있는 동안 stdin EOF나 오류가 발생하면 별도 `AtomicBool`에 기록한다. 다음 세션의 `install_sender`가 sender를 설치할 때 `RawEvent::StdinEof`를 바로 전달해, 이미 닫힌 stdin을 계속 기다리지 않도록 한다.
  현재는 재연결 중 보내지 못한 입력을 버퍼에 보관하지 않는다.
- **loopback 직결 없음**: 이 공용 경로(`--into-gui` 없는 `remote attach`·`tool attach`·`remote check`)는 프로필의 host 가 `127.0.0.1:PORT`·`localhost:PORT`·`[::1]:PORT` 여도 SSH 포트 발견과 터널을 거치므로 SSH 없이 붙지 않는다. loopback 직결은 `tasty_remote::transport::AttachWay`(`remote workspaces`·`remote new-workspace`·IPC `remote.*`와 이를 부르는 `remote attach --into-gui --profile <name>`·GUI 원격 브라우저 워커·저장된 원격 행의 연결)와 머신 통로의 `tasty_remote::browse::resolve_endpoint`(`crates/tasty-machines/src/link.rs`)에만 있다. 같은 머신 다중 인스턴스에서 attach 를 재현할 때는 debug 빌드의 `tasty debug attach` 로 서버 인스턴스의 포트에 직접 붙는다([debug-ipc](debug-ipc.md)).

## 연결 생존 확인 (read timeout + heartbeat)

attach 스트림의 읽기는 blocking I/O 라, 읽기 제한 없이 네트워크가 FIN/RST 없이 **조용히** 끊기면(케이블 단절·NAT 타임아웃 등) 소켓의 read 가 영원히 대기해 어느 쪽도 끊김을 감지하지 못한다. 그래서 양 끝의 링크가 소켓에 읽기 제한을 걸고 Ping 을 보낸다 — 읽기 제한의 기본값은 `crates/tasty-attach-host/src/stream.rs` 의 `DEFAULT_LINK_READ_TIMEOUT`(30초)이고, Ping 간격은 tasty-network 설정 `link.heartbeat_interval`(5초)과 읽기 제한의 6분의 1 중 짧은 값이다(라이브러리 `settings.rs` 의 `effective_heartbeat`). 기본 읽기 제한(30초)에는 Ping 이 여섯 번 들어가고, 그보다 긴 제한에는 5초 간격이라 더 많이 들어간다(60초면 열두 번). 일시적 jitter 나 짧은 경로 정체로 인한 오탐을 막는다.

- **read timeout**: 서버(`tcp_ipc_server/stream_connection.rs::handle_stream_connection` 이 `RemoteAccept::config_for` 로)·GUI client(`crates/tasty-remote/src/transport.rs`의 `PreparedConnection::connect` 가 `remote_link::dial_config` 로)·CLI client(`crates/tasty-ipc/src/client/stream.rs` 의 `StreamConnection::open`·`open_on`, 설정은 `dial_config`) 모두 링크 시간 제한 `remote_link::link_timeouts` 로 무응답 제한을 읽기 제한과 쓰기 제한에 같이 넣고, 라이브러리 채널이 그 값을 소켓에 건다. GUI client·bulk·서버는 연결을 시작할 때의 `[remote_attach] heartbeat_timeout_secs` 를 쓰고, 설정을 읽지 않는 CLI 프로세스는 `DEFAULT_LINK_READ_TIMEOUT` 을 쓴다([설정](#무응답-제한-설정)). **서버는 그것을 attach dispatch 보다 먼저 건다**(handshake 를 받을 때 그 설정(`RemoteAccept::config_for`)에 읽기·쓰기 제한을 함께 넣는다) — 즉 판정은 **연결 단위**이고 점유 유무와 무관하다: 아무 workspace 도 점유하지 않은 단순 upgrade 연결도 제한 시간 동안 침묵하면 닫힌다. 그래서 client 는 점유를 잡았든 안 잡았든 Ping 을 보내야 한다. 라이브러리 채널의 reader·writer·control 은 소켓 핸들 하나를 함께 쓰므로 한 번 건 제한이 양쪽에 적용된다. handshake 응답 대기는 라이브러리 handshake 기한(`link.handshake_timeout`, 10초)이 정하고, 링크가 열린 뒤의 `attached(_workspace)` 디스크립터 대기에는 읽기 제한이 적용된다.
- **`StreamTag::Ping`**: 빈 payload 의 keepalive 프레임(값 `2`, 코덱은 이전부터 예약돼 있었다). 받는 쪽 라이브러리 채널이 읽어 버려 tasty 의 읽기 루프에는 오지 않는다 — 프레임을 받는 것 자체가 읽기 제한을 새로 시작하므로, Ping 이든 실제 Data/Control 이든 도착만 하면 liveness 로 인정된다.
- **Ping 은 라이브러리 채널이 보내고, 송신 방식은 끝마다 다르다**: 서버·GUI client·CLI client 의 attach 채널은 모두 tasty-network 채널이다(라이브러리 `channel.rs` 의 `Outbox`·`heartbeat.rs`). 거는 쪽(GUI·CLI client, 그 아래 bulk)의 기본 정책은 `HeartbeatPolicy::Periodic` 이라 Data 를 쓰는 중에도 Ping 간격마다 Ping 을 보낸다. 받는 쪽(서버)의 기본 정책은 `WhenIdle` 이라 마지막으로 프레임을 쓴 뒤 Ping 간격이 지났을 때만 빈 Ping 을 쓴다(라이브러리 `handshake.rs` 의 `DialConfig::new`·`AcceptConfig::new` 기본값). tasty 는 정책을 바꾸지 않으며, tasty 쪽에는 Ping 을 쓰는 스레드나 루프가 없다.
- **CLI dump 모드(mirror-dump/workspace-mirror-dump)**: 수집 루프는 Ping 을 직접 쓰지 않는다. 같은 링크의 라이브러리 채널이 조용한 동안 Ping 을 보내므로 `--dump-after` 가 읽기 제한보다 길어도 서버가 창 도중에 끊지 않는다. raw 브리지도 같다(stdin 라우팅과 writer 를 나눠 써도 프레임이 섞이지 않는다).
- **양방향이 필요한 이유**: 서버 쪽 채널의 Ping 은 client 의 read timeout 을(idle mirror 뷰), client 의 Ping 은 서버의 read timeout 을(client 가 오래 아무 입력도 안 보내는 세션) 각각 갱신한다 — 한쪽만 보내면 반대 방향의 read loop 가 오탐 disconnect 된다.
- **timeout 만료 → 기존 disconnect 경로 재사용**: read timeout 으로 인한 `WouldBlock`/`TimedOut` io 에러는 서버 `run_stream_read_loop` 의 오류 분기·GUI client reader 의 오류 분기(끝의 사유 `Lost` 를 올린다)·CLI 의 채널 기반 끊김 신호(`run_mirror_dump`/`run_workspace_mirror_dump` 의 `mpsc::RecvTimeoutError::Disconnected`, `run_raw_bridge` 의 `RawEvent::ServerRecvErr` — 위 "SSH 터널" 절 참고)를 그대로 타 EOF 와 동일하게 처리된다 — 별도 sweep 스레드나 새 상태 없이, 아래 "mirror 세션 종료"·[`features/remote-attach`](../features/remote-attach/index.md) 의 "자동 해제" 가 조용한 네트워크 단절까지 커버하게 된다.
- <a id="끊김-원인-로그"></a>**끊김 원인 로그**: 읽기 실패는 `tasty_ipc::stream::ReadFailure`(tasty-net-frame 의 타입을 다시 내보낸 것)로 분류한다. client 와 서버가 같은 함수를 쓴다. 로그 문구는 그 타입의 `describe` 가 만드는 영어 문장이다. `anyhow` 로 감싼 오류는 `source()` 사슬의 첫 `io::Error` 로 분류한다. errno 는 OS마다 달라(같은 read timeout 만료가 macOS 35, Linux 11) `io::ErrorKind` 로 판정한다.

  | `io::ErrorKind` | 분류 | 로그 문구 |
  |---|---|---|
  | `WouldBlock`, `TimedOut` | `HeartbeatTimeout` | `heartbeat timeout: no complete frame arrived within the N s read timeout` |
  | `UnexpectedEof`, `ConnectionReset`, `ConnectionAborted` | `PeerClosed` | `the peer closed the connection` |
  | `InvalidData` | `Protocol` | `protocol error: the bytes do not form a valid frame` |
  | 그 밖 | `Other` | `other receive error` |

  - read timeout 만료는 macOS·Linux 에서 `WouldBlock`(EAGAIN), Windows 에서 `TimedOut` 으로 온다. Windows 쪽은 Rust std 문서 기준이며 실 기기에서 측정하지 않았다. 프레임 일부를 받는 도중의 만료도 같은 kind 라 "아무 프레임도 받지 못함"으로 단정하지 않는다.
  - N 은 상수가 아니라 그 소켓에 실제로 건 값이다. 소수가 없는 가장 큰 단위로 쓴다(`30 s`, `250 ms`). GUI client 는 연결을 시작할 때 넘긴 값, 서버는 연결마다 `StreamContext` 에서 읽은 값을 쓴다.
  - **GUI client**(`spawn_attach_reader_thread`): `attach reader thread: remote workspace <원격 workspace id> 연결 종료를 알린다. 원인 <문구>: <원본 오류>` 를 `warn` 으로 남긴다. 정리나 쓰기 실패로 이쪽이 먼저 끝의 사유를 올린 뒤의 수신 오류는 원격 원인이 아니라 `debug` 로만 남긴다. 손실 뒤 재동기화(`release_for_resync`)처럼 사유를 올리지 않고 Detach 만 보내는 종료도 같다. 쓰기 스레드가 Detach 를 쓰기 **전에** reader 와 공유하는 `detach_sent` 를 세우고(쓰기 뒤에는 서버가 바로 닫을 수 있다), reader 는 뒤따르는 EOF 를 `debug` 로 남기면서 재attach 가 이어지도록 `Lost` 사유는 올린다. 재동기화 사유는 그 직전의 손실 `warn` 과 toast 가 알린다. 쓰기 스레드가 프레임을 쓰지 못하면 `attach write thread: 프레임을 쓰지 못해 연결 종료로 처리한다` 를 `warn` 으로 남긴다. 쓰기 전에 이미 끝의 사유가 올라 있던 연결(로컬 해제가 소켓을 닫은 뒤 정리 경로가 큐에 넣은 Detach 등)의 실패는 예상한 실패라 `debug` 로만 남긴다.
  - **서버 읽기 루프**(`run_stream_read_loop`): `stream client <id> from <peer>: 읽기 루프가 끝났다. 원인 <문구> (<분류>): <원본 오류>` 를 `warn` 으로 남긴다. client 가 보낸 Detach, 메인 루프 소멸, 서버가 연결을 끝내는 프레임(Detach 나 그보다 먼저 가는 `force_detached` Control)을 보내기 시작한 뒤의 오류는 정상 종료라 `debug` 이하다. client 는 그 프레임을 받자마자 닫을 수 있으므로 쓰기 스레드는 그 표지를 프레임을 쓰기 **전에** 세운다. 그 프레임의 쓰기 실패는 따로 `warn` 으로 남는다.
  - **서버 쓰기 스레드**(`spawn_stream_write_thread`): 데이터·Control 프레임을 쓰지 못하면 `stream client <id>: ... 송신 실패로 쓰기를 멈춘다(수신 timeout과 별개인 송신 오류)` 를 `warn` 으로 남긴다. 읽기 쪽 하트비트 timeout 과 문구로 구분된다. Ping 은 이 스레드가 쓰지 않는다. 라이브러리가 Ping 을 쓰지 못하면 `heartbeat write failed` 를 `debug` 로만 남기고 Ping 을 멈춘다(라이브러리 `channel.rs` 의 `write_ping_if`).
  - bulk 채널(`src/app/attach/attach_client/bulk.rs`)은 읽기 실패를 직접 로그하지 않고 업로드 결과의 오류로 돌려준다. 그래서 이 분류를 적용하지 않는다.
- **GUI 연결 정리**: GUI client 에는 heartbeat 스레드가 없다(Ping 은 라이브러리 채널이 보낸다). 세션이 끝나는 자리(원격발 정리든 사용자 close 든 `cleanup_mirror_workspace` 등)는 `ClientTransport::close_locally` 로 끝을 확정하고 소켓을 닫는다. reader·writer 스레드 handle 은 연결의 worker(`ConnectionWorkers`)가 쥐고 회수 스레드가 join 한다.
- **버전 skew 리스크(heartbeat 축은 완화 로직 없음, 의도적)**: read timeout이 걸린 이후부터 이 프로토콜을 도입한 버전이 적용된다. 구버전 프로세스(Ping 미전송)와 신버전 프로세스가 같이 떠 있는 상태(예: 호스트 재시작 없이 CLI/플러그인만 재배포)에서는 idle 상태의 mirror 세션이 제한 시간 뒤 오탐 disconnect 될 수 있다 — 이 프로젝트는 단일 사용자 로컬 앱이라 그런 skew 창이 짧고 드물어 허용 가능하다고 판단했다. 다중 버전 동시운영이 필요해지면 capability 협상을 재검토한다. **단 스트림 프로토콜 버전(`proto`) 자체는 핸드셰이크에서 검증된다** — 위 "점유 레지스트리" 의 handshake 항목 참고. 지금은 정확히 같은 판만 통과하는 엄격 매칭이라, 판(`remote_link::PROTO`)을 올리면 구버전 client 는 조용한 실패가 아니라 명시적 거절(`legacy_protocol`·`unsupported_protocol`)을 받는다.

<a id="클라이언트측-비대칭서버는-점유-유지-클라이언트는-사라짐-원인"></a>

<a id="무응답-제한-설정"></a>

## 무응답 제한 설정

`config.toml` 의 `[remote_attach] heartbeat_timeout_secs` 가 무응답 제한(초)을 정한다. 기본값은 30, 범위는 10~600이다. 하한 10초는 기본 Ping 간격(5초)의 2배다. 파일의 값이 범위를 벗어나면 `normalize` 가 30으로 되돌려 저장한다. Ping 간격은 5초와 이 값의 6분의 1 중 짧은 값이라, 30초보다 짧게 두면 Ping 을 5초보다 자주 보낸다.

- **적용 시점**: 새 연결부터다. 값은 `AppServices::attach_heartbeat`(`SharedHeartbeatTimeout`)에 있다. 부팅은 IPC를 열기 전에, 설정 변경은 GUI·headless 의 반영 경로에서 이 값을 바꾼다. 서버는 `StreamContext` 의 같은 핸들을 연결마다 한 번 읽고, GUI client 는 시도를 시작할 때 읽어 재연결도 그 시점의 값을 쓴다. bulk 는 업로드 때 값을 다시 읽지 않고 부모 링크를 열 때의 설정을 그대로 쓴다. 이미 열린 소켓의 timeout 은 바꾸지 않는다.
- **handshake**: handshake 메시지 대기는 라이브러리 기한 `link.handshake_timeout`(10초)이 정하고 이 설정과 무관하다. 링크가 열린 뒤부터 설정값이 읽기·쓰기 제한으로 적용된다.
- **프로세스별 값**: 양쪽 프로세스가 각자 자기 설정을 쓰고 값을 협상하지 않는다. client 가 60초, 서버가 30초면 client→서버 방향의 정체는 서버가 30초에 끊는다. 설정을 읽지 않는 CLI 프로세스의 쪽은 `DEFAULT_LINK_READ_TIMEOUT`(30초)이다.
- **쓰기 timeout**: 서버·GUI client·CLI client 는 같은 값을 쓰기 제한으로도 건다(`link_timeouts`, 서버는 `RemoteAccept::config_for`).
- **별개인 상한**: 연결 직후 첫 줄 기한과 일반 IPC 의 RPC 응답 쓰기 상한은 heartbeat 와 무관한 20초 상수다([IPC 서버](../architecture/ipc-server.md)). handshake 의 ACK(거절 ACK 포함) 쓰기는 이 상수가 아니라 handshake 기한(10초)의 남은 시간을 쓰기 제한으로 받는다(라이브러리 `handshake.rs` 의 `write_control`). raw bridge 가 서버의 점유 해제를 기다리는 기한은 `DEFAULT_LINK_READ_TIMEOUT` 이다.

## SSH keepalive와 attach heartbeat의 차이

SSH 터널은 `ServerAliveInterval=15`와 `ServerAliveCountMax=3`을 사용한다.
이는 로컬 ssh 자식이 원격 sshd의 응답을 확인하는 장치다. ssh가 종료하면 client의
loopback 연결도 EOF를 받지만, 원격 Tasty의 소켓 생존을 직접 검사하는 것은 아니다.

attach의 무응답 제한(`heartbeat_timeout_secs`, CLI는 `DEFAULT_LINK_READ_TIMEOUT`)은 별개다. SSH가 살아 있어도 Tasty의 데이터가
제한 시간 동안 도착하지 않으면 끊김을 처리한다. SSH 없이 loopback에 직접 연결한 경우에도
적용된다. 두 제한을 더하거나 어느 쪽이 항상 빠르다고 가정하지 않는다.

2026-11-06의 격리 loopback 측정(GUI 인스턴스 두 개, 서버 또는 client에 SIGSTOP)에서 끊김까지
기본값 약 29초, 12초 설정의 새 attach 약 11~12초가 걸렸다. 마지막 프레임은 멈추기 최대 5초 전에
도착하므로 측정값은 설정값보다 짧을 수 있다. 연결 중 12초로 바꾼 뒤 멈춘 기존 연결은 약 29초였다.
이는 attach heartbeat의 기록이며 실제 SSH 인증·keepalive를 측정한 결과는 아니다.

## GUI 자동 재연결 스코프

silent disconnect 정리(`cleanup_mirror_workspace`) 자체는 heartbeat TTL 만료로도 자동 발동한다
(위 "연결 생존 확인"). 저장된 원격 행(`Workspace.remote_row`)에 물린 세션(`saved_row`)이 이렇게 끊기면
mirror workspace 는 즉시 걷히지 않는다 — 세션이 `SessionState::Reconnecting` 으로 전이해
재연결 대기 상태를 유지하고, 아래 backoff 스케줄이 자동으로 재연결을 시도한다.
저장되지 않은 mirror(IPC `remote.attach` 로 연 mirror 등)는 대상이 아니라 즉시 정리된다.

`enter_reconnecting` 은 옛 transport 의 소켓을 그 자리에서 닫는다(`ConnectionWorkers::close_socket`, 작업 스레드 join 은 transport 를 바꿀 때의 drop 이 맡는다). 소켓을 재연결 성공까지 열어 두면 서버는 EOF 를 보지 못해 옛 점유를 heartbeat TTL 까지 쥐고, 서버가 멈췄다 돌아온 직후 도착한 새 attach 를 `already_attached` 로 거절한다. 닫아 두면 서버는 재개하자마자 옛 연결의 끝을 읽어 docs/dev-guide/attach-behavior.md 의 같은 배치 회수 규칙으로 새 attach 를 받는다. 재연결 설치(`install_reconnected_mirror`, 재동기화도 같은 설치를 거친다)는 끝에 `finish_reconnected_view` 로 그 mirror 의 explorer View 를 `reload_mirror` 로 다시 읽게 한다(옛 연결의 목록 요청 소비자는 비워지고 응답이 오지 않는다). 다시 읽기는 `connection/tests.rs` 의 `finishing_a_reconnect_rereads_that_mirrors_explorers` 가 본다. 설치 본문에서 이 함수를 부르는지는 App 시험 하네스가 없어 단위 시험으로 보지 않는다.

- **보이는 행의 첫 연결(`maybe_connect_visible_row`)** — 포커스된 창의 활성 workspace 가
  세션 없는 저장된 원격 행이고 `Remote.active` 에 없으면 연결을 시작한다(`connect_saved_row` →
  `start_first_connect`). 다시 시작한 직후 복원된 활성 행도 같다. 첫 연결이 실패한 행은
  `pending_reactivation` 에 들어가 활성 workspace id 가 직전 프레임과 달라진 프레임(`is_reactivation_edge`,
  직전 값은 `Remote.last_active_ws`)에서만 다시 시도한다(`first_connect_due`). 막힌 행(`App::row_blocked`:
  사용자가 끊은 행 `Remote.user_disconnected`, 저장된 강제 끊김 표지(`remote-force-detached.toml`)가 있는
  대상의 행(점유로 거절된 대상의 `occupied` 목록 포함), 이 실행 동안 보류된 대상(`Remote.held`)의 행 가운데 명시적 연결로 풀리지 않은 행)은 시도하지
  않는다. 이 표지와 그 행의 보류는 명시적 연결(`connect_saved_row` 의 `explicit`)만 지운다. 같은 대상의 다른
  행은 계속 막힌다(아래 "강제 끊기"의 "client 의 재연결 금지").
  - **backoff 재연결과의 레이스 회피**: 행에 이미 세션이 있으면(`Connected`·`Reconnecting`) 이 경로는
    시도하지 않는다. `Disconnected` 세션은 엣지에서만 `connect_saved_row` 로 새 재연결 구간을 시작한다.
- **backoff 재연결 트리거(`maybe_trigger_reconnect`)** — `Reconnecting` 상태인
  세션이 있는 각 행마다 매 프레임 확인한다: ① 사용자가 **지금** 그 행으로 전환해
  돌아왔으면(엣지, `current_ws_id == row` 로 한정) 즉시, ② 아니어도 `Remote.reconnect`
  의 `ReconnectSlot.next_attempt` 시각이 지났으면. 두 조건 모두 `Remote.active` 게이트를
  공유해 중복 attach 를 막는다. 대기 중에 행이 닫혔으면 `forget_row` 로 스케줄을 정리하고 skip 한다.
  - **재연결 시간 창**: `ReconnectSlot.started`(전송 끝이 확정된 시각이 아니라, 관측 단계가 그 끝을 읽고 처리 단계가 재연결로 분류해 `enter_reconnecting` 이 슬롯을 넣은 시각)부터 `[remote_attach] reconnect_timeout_secs`
    (`AppServices::reconnect_window_secs`, 설정 적용 때 `attach_heartbeat::apply` 가 갱신)가 지나면
    `enter_disconnected` 로 행을 `Disconnected` 로 바꾼다. toast 는 띄우지 않고 행의 연결 팝업이 상태를 보인다.
    `sync_reconnect_timers` 는 다음 시도 시각과 창이 끝나는 시각 중 이른 쪽을 `Tick::Reconnect(row)` 로 예약한다.
    창이 0이면 `enter_reconnecting` 이 바로 `enter_disconnected` 를 부른다.
  - **GUI는 기다리지 않고 예약한다.** CLI의 `Backoff::sleep()` 대신 `current()`와
    `advance()`로 다음 시각을 계산하고 프레임마다 확인한다.
  - **성공/실패 처리(`drain_auto_attach_results`)**: 재연결 성공 시 `forget_row_backoff` 가
    `Remote.reconnect` 슬롯을 지운다(다음 disconnect 때 새로 시작). 실패는 `on_reconnect_attempt_failed`
    로 처리한다. 다른 연결의 점유 거절(`FailureOrigin::Occupied`)과 `connect_failure_kind` 가 영구 거절로 읽는
    사유(`workspace_not_found`·`mirror_workspace`)는 행 안내를 남기고 바로 `enter_disconnected` 로 간다. 남의
    점유면 `hold_occupied_row` 가 그 대상의 자동 연결도 막는다. 그 밖(이 행의 직전 연결이 남은 점유 거절,
    네트워크/SSH 등 일시적 실패)은 지수 백오프(0.5s→30s)로 늘리고 ±20% jitter 를 둬 여러 행이 동시에 끊겼을 때 재시도가 한 tick 에
    몰리는 것을 막는다.
    - **`Disconnected` 는 슬롯을 `given_up` 으로 남긴다.** 슬롯을 지우면 `reconnect_due(None, _)`가 첫 시도로
      해석해 다시 시작한다. 사용자가 그 행을 다시 활성화하거나 팝업에서 다시 고르면 `connect_saved_row` 가
      새 슬롯으로 재연결 구간을 시작한다.

- **`detach_orphaned_mirror_sessions` 와의 관계**: 간섭 없음. `apply_attach_client_output`
  (disconnect 감지, 저장된 행이면 `Reconnecting` 전이 / 아니면
  `cleanup_mirror_workspace(sess, from_disconnect=true)`)과
  `detach_orphaned_mirror_sessions`(사용자가 mirror ws 자체를 닫은 고아 세션 정리,
  `from_disconnect=false`)는 서로 다른 세션 식별 기준(전자는 관측 단계가 기록한 전송의 끝, 후자는
  `local_workspace` 를 들고 있는 engine 이 임시·창 있는 쪽·parked 쪽 어디에도 없음)으로 동작하고, 둘 다 단일 스레드 메인루프에서
  순차 실행돼(레이스 없음) 겹치는 세션이 있어도 먼저 처리한 쪽이 세션을 vec 에서 제거해
  뒤쪽은 자연히 skip 한다. 사용자가 mirror ws 를 직접 닫으면 재연결하지 않는다.
  `cleanup_mirror_workspace` 가 `from_disconnect` 값과 관계없이 `forget_row` 로 저장된 행의
  `Remote.pending_reactivation`/`Remote.reconnect` 를 지우기 때문이다. `from_disconnect` 가 `true` 일 때만
  하는 일은 끊김 toast 와, 응답을 받을 수 없는 조회·업로드를 끝내는 것이다.

**서버측 점유 해제(이 문서)와는 독립이다**: 위 backoff 재연결은 순수 **client(GUI mirror)측** 복원력이고, 서버의 `OccupancyRegistry` 해제 타이밍(EOF-or-TTL, 위 "점유 레지스트리" 절)은 전혀 건드리지 않는다 — TTL 만료로 서버가 이미 lock 을 free 로 되돌린 뒤에도 client 는 그저 다시 처음부터 attach 를 재시도할 뿐이고, 재연결 도중 다른 client 가 그 lock 을 먼저 잡으면 `already_attached` 로 거부되고 client 는 재시도를 멈춘다(그 점유자가 양보를 밝혔으면 이어받는다). 서버가 원 client 를 위해 lock 을 더 오래 붙들어주는 "재연결 유예 창구"는 도입하지 않았으므로 서버가 점유를 유지하는 유예 기능과 구분해야 한다.

## 재연결 시 세션 상태 보존

backoff 재연결이 매번 `install_new_mirror` 로 완전 신규 mirror workspace/터미널을
만들면 scrollback 과 local id 가 재연결마다 사라진다. 이를 막기 위해 `reconnect_session`
(`src/app/attach/attach_client/connection.rs`)은 endpoint 해소 뒤 신규 연결과 같은 Remote handshake 경로를
수행하되, 워크스페이스/터미널은 **기존 것을 그대로 재사용**한다:

- **`merge_survivor_mapping`**: 기존 `apply_mirror_structural_delta` 의 survivor-mapping
  로직(옛 remote_id→local_id 매핑과 새 원격 구조를 비교해 양쪽에 다 있는 surface 는
  local id/Terminal 인스턴스를 그대로 재사용)을 공용 함수로 추출해, `install_new_mirror`(빈
  old_map)·`apply_mirror_structural_delta`·`reconnect_session` 세 곳이 공유한다.
  `reconnect_session` 은 재연결 직전의 `remote_to_local` 매핑을 old_map 으로 넘겨 재연결
  전후 살아있는 surface 의 scrollback/local id 를 보존한다.
- **`SharedFrameSender`(`Arc<ConnectionSender>`)**: sender는 원 연결의 bounded queue를 가리킨다. 연결 epoch와 mapping/grant binding을 확인한 요청만 전송하며, 옛 입력을 재연결 뒤 새 sender로 다시 해소하지 않는다. 재연결은 새 transport를 설치하고 살아남은 표시 ID를 재사용할 수 있지만, 이전 연결의 pending 입력·frame 상태를 successor로 넘기지 않는다.
- **`SessionState`(`Connected`/`Reconnecting`/`Disconnected`)**: 기존 `cleanup_mirror_workspace` 는
  disconnect 즉시 mirror workspace/터미널을 통째로 걷어내, 재연결 트리거가
  발동할 시점엔 survivor-mapping 을 적용할 대상 자체가 남아있지 않았다. 이를 막기 위해 저장된 행 세션의 disconnect 는 `cleanup_mirror_workspace`
  를 부르지 않고 `enter_reconnecting`(mirror workspace/터미널을 그대로 둔 채 상태만
  `Reconnecting` 으로 전이, `Remote.active` 에서 제거해 재연결 트리거가 자유롭게
  spawn 하게 함)으로 분기한다. 저장되지 않은 세션은 즉시
  `cleanup_mirror_workspace`. 재연결 시간이 지나면 `Disconnected` 가 된다. 이때도 형상은 남는다. 이미 도착한 점유 거절과 강제 끊김(첫 Control의 거절, 준비된 연결의 통지)은 시도와 함께 버리지 않고 대상을 막는 데 쓴다(`keep_refusals_of_expired_row`). 결과 채널에 남은 연결 결과는 시도를 버리기 전에 거둔다. worker 가 거절을 이미 읽었거나 준비한 연결이 이미 강제로 끊긴 채 결과를 만료 뒤에 보내면 `collect_connection_results` 가 같은 규칙으로 적용한다. 그사이 그 행에 명시적 연결을 시작했거나, 같은 대상의 어느 행이든 새 연결을 설치했거나, 행이 없어졌으면 적용하지 않는다. 설치한 뒤에 만료된 시도의 거절은 적용한다. 답을 읽기 전에 취소된 시도는 받은 거절이 없으므로 대상을 막지 않는다.
- **늦은 결과**: App은 endpoint 결과의 AttemptToken, 원 View/engine 설치 대상, 행과 현재 연결 대상·행 토큰을 확인한다. 닫히거나 변경된 대상의 결과는 `Remote::discard_endpoint_outcome`으로 넘긴다. 원 tunnel은 Remote retirement worker가 보유해 kill/wait하며 App drain에서 blocking Drop하지 않는다. 원 worker와 retirement receipt의 실제 join 관측이 끝나야 회수가 완료된다.
- **취소 뒤 소켓 설정 실패**: 시도 취소는 등록 소켓 양쪽을 닫으므로 그 뒤 같은 소켓의 handshake open 은 실패한다. 기한 설정의 결과는 OS 마다 다르다. macOS 는 양쪽을 닫은 소켓의 옵션 설정을 `EINVAL` 로 거절하고, Linux 는 설정을 받아들여 open 까지 간다. attach handshake·bulk 연결(공용 `arm_socket_timeouts`)·원격 IPC 조회(`probe_method_bound`)는 기한 설정이 실패했을 때 시도가 비활성이면 그 실패를 경고 없이 `connection attempt retired`(`ATTEMPT_RETIRED`) 오류로 끝낸다. attach·bulk 의 open 실패도 시도가 비활성이면 같은 오류로 바꾼다(open 안의 `TCP_NODELAY` 경고는 이 처리 밖이다). 판정은 실패의 원인을 보지 않고 시도의 활성 여부만 읽는다. 활성 시도에서 기한 설정이 실패하면 attach·bulk 는 경고 뒤 진행하고 조회는 원 소켓 오류를 돌려준다(macOS 시험이 `EINVAL` 그대로인지와 취소된 조회의 무경고를 본다). 시험은 `crates/tasty-remote/src/tests/attempt_retired_tests.rs` 와 `src/app/attach/attach_client/bulk/tests.rs` 다. 실제 소켓의 사전 기한 설정 분기는 macOS 시험만 지나고, 다른 OS 는 설정 결과를 넣는 시험으로 그 분기를 잰다.

## mirror 세션 종료 (client → 원격 점유 해제)

client 가 mirror 를 걷어내면 원격에 `Detach` 를 보내 원격 점유(hard workspace lock)를 해제해야 한다. 종료 트리거는 두 가지다.

- **원격발 종료(EOF/force-detach/read timeout)**: 연결의 끝은 전송마다 하나인 `TransportEnd`(`crates/tasty-attach-client/src/transport_end.rs`)에 기록한다. 끝을 본 쪽은 먼저 사유를 올리고(`raise`, `Lost` < `Forced` 이며 큰 쪽이 남는다), 끝을 정하는 쪽 하나가 확정한다(`settle`). 확정은 한 번만 성공하고, 확정 뒤에 오른 사유는 확정된 값을 바꾸지 않는다. 확정에 성공한 쪽만 확정한 뒤 App 을 깨운다. 출구별 확정 주체는 다음과 같다. reader 가 받은 강제 통지(`force_detached`, 사유가 `workspace_gone` 이 아니면 `Forced`, 맞으면 `Lost`)·`Detach`·EOF·read timeout·panic 은 reader 가 사유를 올리고 drop guard(`ReaderExit`)가 확정한다. 쓰기 스레드의 큐 거절·쓰기 실패·Detach 쓰기는 쓰기 쪽을 닫고 reader 가 끝날 때까지 기다린 뒤 확정하고(`drain_reader_then_settle`), 기다림이 안전 상한에 닿으면 `Lost` 로 확정한 뒤 소켓을 닫는다(`settle_by_writer`). 모든 sender 가 사라졌거나 쓰기 스레드가 panic 하면(`WriterExit`) 바로 확정한다. App 이 소유권을 놓는 자리(`ClientTransport::close_locally` — 사용자 끊음·재연결 진입·정리·재연결 설치의 옛 전송, 설치에 실패한 `InstallGuard`)는 `Lost` 로 확정하고 소켓을 바로 닫는다. 버린 전송(Drop)은 Detach 를 큐에 넣고 확정하며 회수 스레드가 worker 를 기다린 뒤 소켓을 닫는다. 송신 중단과 "재연결 중" 표시는 사유만 보고(`is_ending`) 바로 바뀌지만, 끝의 분류는 확정된 끝만 본다. 그래서 큐 거절이나 치명적 ID 실패 뒤의 재연결 진입은 확정까지(보통 서버 EOF 의 수 ms, 서버가 응답하지 않으면 추정 최대 `2 × heartbeat_timeout + 100ms`) 늦어진다. `apply_attach_client_output` 은 출력 회차마다 관측 → 설치 → 이벤트 적용 → 처리 순서로 돈다 —
  - **양쪽 닫기와 이미 막힌 reader**: reader 를 끝내려고 양쪽을 닫는 자리는 두 구현을 쓴다. 원격 attach 채널은 라이브러리 링크 닫기(`LinkCloser::force_close` → 라이브러리 `ChannelControl::shutdown_and_wake`, 라이브러리 자체 wake)를 거친다. client 전송의 반납(`ConnectionWorkers::close_socket`)·버린 전송의 회수 스레드가 대기 상한 뒤에 하는 닫기(`ConnectionWorkers` drop)·쓰기 스레드의 끊김 확정(`settle_by_writer`)·쓰기 스레드 panic(`WriterExit`)과, 서버의 아래 force-detach 절의 writer 양쪽 닫기(`close_after_writer`)가 이 경로다. 본체가 일반 TCP 소켓을 직접 닫는 시도 취소(`shutdown_cancelled_socket`)는 `tasty_utils::socket_wake::shutdown_both_and_wake` 를 쓴다. 두 구현의 동작은 같다. Linux·macOS 는 `shutdown` 이 다른 스레드에서 이미 `recv` 에 막힌 읽기를 바로 돌려보낸다. Windows 는 돌려보내지 않아 그 읽기가 읽기 기한이나 상대의 데이터까지 남으므로, 닫은 뒤 그 소켓의 진행 중 I/O 에 취소(`CancelIoEx`)를 요청한다. 막혀 있던 읽기는 오류로 돌아오고 그 뒤 새 읽기는 EOF 를 본다. 취소는 완료를 기다리지 않아 함수가 돌아온 시점에 reader 가 끝났다는 보장은 없고, 진행 중인 쓰기도 끝낼 수 있다. 쓰기 쪽만 닫는 자리(`drain_reader_then_settle`, 끝내는 프레임을 쓴 서버 writer — drain 상한 뒤의 양쪽 닫기는 라이브러리가 한다 —, 거절 응답 뒤의 drain)와 reader 가 끝난 뒤의 마지막 닫기는 이 함수를 쓰지 않는다. 시험은 `crates/tasty-utils/src/socket_wake.rs`(다른 스레드의 읽기가 닫기로 돌아온다), `crates/tasty-remote/src/tests/close_locally_tests.rs`(reader 를 둔 채 반납·설치 실패·시도 취소·반납 없이 버림), `src/adapters/production/tcp_ipc_server/tests/stream_bytes_tests.rs` 의 양쪽 닫기 두 시험이다. 반납 시험은 반납 호출이 돌아올 때 자기 스레드에서 닫기를 실행했는지(동기 호출, 시험 전용 표지)와 회수 스레드가 닫기 전에(전송을 버리기 전, 또는 시험 전용 hold 로 회수 닫기를 막은 동안) 막힌 reader 가 끝났는지(reader 가 남긴 끝 시각)를 따로 본다. 끝 시각의 상한은 닫기 뒤 5초와 reader 의 첫 recv 직전 시각 + 픽스처 읽기 기한 중 이른 쪽이라 첫 읽기의 기한 만료는 통과하지 못한다. App 의 force-detach 회차 시험(`src/app/attach/auto_attach/tests/force_detach_round_tests.rs`)은 설치 전에 버린 연결을 시도 취소가 회차 안에서 닫는 데 성공했는지(닫기 계수, 양쪽 닫기가 성공했을 때만 오른다)를 본다. 시험은 읽기 직전의 준비 신호(reader 는 recv 직전 계수) 뒤 50ms 를 기다려 읽기가 `recv` 에 들어갈 기회를 준다. 계수와 실제 `recv` 사이에 reader 가 밀려 닫기가 먼저 오면, 원래 `shutdown` 만 하는 회귀에서도 뒤늦은 읽기가 EOF 로 바로 끝나 판정을 통과한다. 그래서 reader 는 자기를 끝낸 recv 오류의 OS 코드를 남기고, Windows 에서는 막혀 있던 읽기를 취소가 깨운 코드(`WSAEINTR` 10004·`ERROR_OPERATION_ABORTED` 995)로 끝난 회차만 판정한다. EOF 로 끝난 회차는 판정하지 않고 최초 회차를 포함해 최대 5회차를 돌며, 모든 회차를 판정할 수 없으면 회귀 검출과 구분한 "판정 불가" 메시지로 실패한다. Windows 에서 `recv` 에 막혀 있는지를 직접 볼 수단이 없어 남는 위험이 있다. 정상 구현도 reader 가 매 회차 준비 계수 뒤에 밀려 닫기 뒤에 읽기를 시작하면 판정 불가로 실패할 수 있다. 반대로 회귀는 판정 불가 회차를 통과로 세지 않으므로 거짓 통과하지 않는다. Linux·macOS 는 두 경우 모두 EOF 라 가르지 못하지만 그 OS 의 `shutdown` 은 막힌 읽기도 돌려보내므로 이 시험이 닫기 함수의 차이를 가르지 않는다. 막힌 읽기에서의 검출은 Windows 에서 자리마다 닫기를 원래 `shutdown` 으로 되돌린 음성 대조로 관측했다. 쓰기 스레드의 끊김 확정과 panic 자리에서 막힌 읽기가 돌아오는지는 재지 않는다.
  - **소켓 핸들 상속(Windows)**: 직접 포트(loopback) attach·bulk 채널의 client 소켓(`remote_link` loopback 끝점이 채널마다 여는 소켓, 채널이 그 핸들 하나를 함께 쓴다), 연결 시도 취소용 복제(`AttemptToken::register_socket`), attach 준비와 원격 요청이 쓰는 JSON-RPC 요청 소켓(`browse::probe_method_bound`)과 그 writer 복제, 서버가 accept 한 연결 소켓과 그 복제는 만든 직후 `tasty_utils::socket_inherit`(`disable_inherit`·`try_clone_uninherited`)로 상속을 끈다. SSH 경로(GUI 연결·재연결, CLI `remote attach`)의 attach·bulk 채널 소켓은 tasty-network(`tasty-net-transport` 의 `SshTransport` 가 연 터널)가 만들고, tasty 도 라이브러리도 상속을 끄는 호출을 두지 않는다. 이것이 막는 것은 끈 뒤에 띄우는 자식의 상속이다. 생성·복제·accept 가 돌아온 뒤 끄기 전까지의 짧은 구간에 다른 스레드가 std `Command` 로 띄운 자식은 여전히 핸들을 물려받을 수 있다(std `Command` 의 핸들 목록 제한 없이는 닫을 수 없다). std 는 `WSA_FLAG_NO_HANDLE_INHERIT` 를 요청하지만 `try_clone` 으로 만든 복제가 상속 가능으로 돌아온 관측이 있고, accept 한 소켓은 std 가 막지 않는다. std `Command` 는 상속 가능한 핸들을 모두 자식에게 넘기므로, 그 순간 std `Command` 로 뜬 자식(플러그인·ssh 등)이 연결을 쥔 채 남을 수 있다. Windows PTY 셸은 ConPTY 로 상속 없이 뜬다. loopback 채널·요청 소켓은 끄지 못하면 그 연결을 연 함수가 실패한다. IPC 서버는 accept 루프에서 슬롯 분기 전에 끈다. 끄지 못한 연결이 슬롯을 받으면 응답 없이 닫고, 포화로 슬롯을 받지 못하면 다른 포화 연결처럼 거절 응답 쓰기를 시도한 뒤 닫는다. 같은 함수로 호스트(GUI·헤드리스)의 IPC listener, plugin 호스트 listener 와 accept 한 plugin 연결·인증 줄을 읽는 복제·송신 복제, native mirror 끝점 listener 와 accept 한 연결, 웹훅 listener, plugin SDK 의 호스트 연결과 writer 복제도 만든 직후 끈다. listener 는 끄지 못해도 그대로 쓰고 기록만 남긴다(그때는 상속을 막지 못한다). plugin 호스트와 native mirror 끝점은 accept 한 연결을 끄지 못하면 그 연결만 닫고 다음 연결을 받는다. 송신·인증 복제와 SDK 의 호스트 연결·writer 복제는 끄지 못하면 연결 준비가 오류로 끝난다. 웹훅 서버(vendor `tiny_http`)가 accept 한 연결과 그 복제, 서버를 내릴 때 accept 를 깨우려고 여는 연결, `reqwest` 가 여는 송신 연결은 호출자가 소켓에 닿지 못해 끄지 않는다. 다른 OS 는 std 가 close-on-exec 로 만들어 바꾸지 않는다. 시험은 Windows 에서만 돈다: `crates/tasty-utils/src/socket_inherit.rs`, `crates/tasty-ipc/src/remote_link/tests.rs`(`the_endpoint_channel_socket_is_not_inheritable`, loopback 끝점), `crates/tasty-remote/src/tests/browse_inherit_tests.rs`, `src/adapters/production/tcp_ipc_server/tests/inherit_tests.rs`, `crates/tasty-host-plugin/src/tests/listener_inherit_tests.rs`, `crates/tasty-host-plugin/src/process/tests/connect_inherit_tests.rs`, `src/host_api/webview/http_endpoint/listener/tests/inherit.rs`, `src/webhook/bind.rs`(`the_webhook_listener_is_not_inheritable`), `crates/tasty-plugin-sdk/src/connection.rs`(`the_host_channel_sockets_are_not_inheritable`). 소켓을 만든 직후(복제는 `try_clone_uninherited` 안) 시험 이음새(`socket_inherit::seam`)가 상속을 일부러 켜므로 std 가 돌려준 값과 상관없이 끄는 호출이 빠진 자리를 잡는다. SSH 터널 준비의 포트 예약 listener 와 준비 확인 소켓도 `tasty-net-ssh` 가 std 로 만들고 끄는 호출을 따로 두지 않는다(std 가 `WSA_FLAG_NO_HANDLE_INHERIT` 를 요청한다). SSH 경로는 Windows 에서 한 번 실제로 쟀다(2026-12-01). 잰 것은 tasty 커밋 a179003654 의 debug 빌드이고, 라이브러리는 커밋 271c7397 사본에 탐침만 넣어 cargo patch 로 썼다. 방법은 관리자 세션에서 모든 핸들의 커널 객체 주소를 읽어(`NtQuerySystemInformation` 의 확장 핸들 목록), tasty 자손 프로세스의 핸들 가운데 tasty.exe 의 `\Device\Afd` 핸들과 같은 객체를 가리키는 것을 센 것이다. 측정 스크립트는 저장소에 두지 않았으므로, 다시 잴 때는 Windows 에서 관리자 권한으로 같은 핸들 목록을 읽고 Sysinternals `handle` 로 tasty.exe 의 `\Device\Afd` 핸들을 골라 같은 방법으로 센다. 두 SSH attach 를 연 뒤 tasty 가 띄운 자손 34개(셸·플러그인·webview·두 번째 터널의 ssh)의 핸들을 보았고, tasty 의 소켓과 같은 커널 객체를 가리키는 핸들은 0개였다. 채널 소켓은 상속 불가로 돌아왔다. 채널 소켓을 만든 직후 상속을 일부러 켠 변이에서는 그 뒤에 뜬 다음 터널의 ssh 가 그 채널 소켓을 쥐었고, 같은 측정이 이를 1개로 잡았다. 같은 변이에서 그 뒤에 연 셸은 물려받지 않았다(ConPTY). 포트 예약 listener 는 ssh 를 띄우기 전에 닫히므로 자식 목록으로는 잴 수 없다. 그래서 만든 직후의 상속 플래그만 읽었고, 꺼져 있었다. 이 결과는 std·`socket2` 가 돌려준 기본값을 잰 것이다. 앞에서 말한 짧은 구간은 이 측정으로 막히지 않는다.
  - **강제 끊기**: 관측 단계(`App::observe_round`, `src/app/attach/attach_client/round_intake.rs`)가 세션마다 확정된 끝을 전송 epoch 당 한 번 `observed_end` 에 기록한다. 끝이 `Forced` 이고 세션이 Connected 이며 서버 닫기가 확인되지 않은(`WorkspaceClose::Closed` 가 아닌) 저장된 원격 행이면 이 자리에서 그 연결 대상에 강제 끊김 표지를 쓴다(`mark_force_detached_target`: 메모리 표지 두 개 `Remote.user_disconnected`·`Remote.force_detached` 를 그 행에 함께 세우고, 연결 대상에 보류 `Remote.held` 와 저장 표지 `remote-force-detached.toml` 을 쓴다. 두 메모리 표지가 함께 있으면 그 행의 거절 사유는 `server_detached` 이고, 사용자가 그 행을 다시 끊으면 `Remote.force_detached` 가 지워져 `user_disconnected` 가 된다. 같은 대상의 다른 행이 막히는 규칙은 아래 "client 의 재연결 금지"). 처리 단계는 그 끝을 `Stop` 으로 분류해 저장된 원격 행은 끊긴 행으로 두고(`stop_saved_row`, 재동기화 상태도 비운다) 에이전트 mirror 는 아래처럼 정리한다. 서버는 이 Control 을 같은 스트림에서 `Detach` 와 소켓 종료보다 먼저 쓰므로 client 는 통지와 연결 끊김을 구분할 수 있다. client 쓰기 스레드가 먼저 끝나도 reader 를 기다리므로 그동안 reader 가 통지를 처리하면 통지가 이긴다. 재동기화의 Detach 를 쓴 뒤에도 같아서, 옛 소켓에 뒤따른 강제 통지는 `Forced` 로 확정된다. 안전 상한(`AttachWriterEnd::reader_wait_cap`, 제품 경로는 읽기 기한과 같은 값)은 상대가 EOF 를 처리하지 않고 계속 보내는 반쯤 끊긴 연결용이다. 상한은 상대가 계속 보내는지를 보지 않으므로, 수신 처리나 reader 실행이 늦어 상한이 먼저 지나면 쓰기 스레드가 `Lost` 로 확정하고 그 뒤의 통지는 사유를 바꾸지 못한다. reader 의 끝 표지(`AttachReaderEnd::finished`)는 `ReaderExit` 가 세우므로 panic 으로 끝나도 서고, 그때도 확정한 뒤 깨운다. 그 깨움 콜백이 unwinding 중에 다시 panic 하면 guard 가 잡아 로그만 남긴다(프로세스가 abort 하지 않는다). reader 의 panic 이 연결 정리(`ConnectionWorkers::drop`)에서 `failed` 로 남는 것도 이 guard 덕이다. 끝 표지가 서야 기다리던 쓰기 스레드가 끝나 모든 join 이 돌아온다. 이미 끝난 worker 부터 join 하는 순서는 그 panic 로그를 먼저 남길 뿐이다. 관측 뒤에 확정된 끝은 다음 회차의 관측이 본다. 관측 뒤 같은 회차에 반납하는 준비된 전송(설치 검사가 버림, 치명적 ID 실패, 낡음 폐기, 연결을 꺼낸 뒤의 설치 실패)의 끝은 표지 근거로 쓰지 않는다.
  - **저장된 원격 행의 세션**: `cleanup_mirror_workspace` 를 부르지 않고 `enter_reconnecting` 으로 전이(위 "재연결 시 세션 상태 보존" 참고) — mirror workspace/터미널을 살려둔 채 `Reconnecting` 상태로 두고 backoff 재연결에 맡긴다.
  - **저장되지 않은 세션(IPC `remote.attach` 등)**: 세션 제거 + `cleanup_mirror_workspace(sess, from_disconnect=true)`. 그 mirror 가 창의 유일한 워크스페이스였으면 정리 뒤 기본 터미널 워크스페이스를 다시 만든다(`MainViewState::recreate_workspace_if_empty`) — 창을 닫지도, 워크스페이스 0 개로 남기지도 않는다(이 문서).
  - 처리 단계는 지금 전송의 관측 기록 가운데 아직 처리하지 않은(`ObservedEnd::routed` 가 false) 끝만 한 번 분류하고, 분류는 이벤트 적용 전의 단계가 Connected 일 때만 한다. 그래서 이미 `Reconnecting` 인 세션(재연결 시도 자체가 실패한 경우)과 처리를 마친 끝은 다시 들어오지 않는다. 관측·설치 단계가 멈추기로 정한 세션(`stop_after_events`)은 이벤트 적용 뒤 `Stop` 으로 처리하되, ID 예약을 기다리는 이벤트가 남아 있으면(`MirrorOutbox::has_pending`) 다음 회차로 미룬다. 그 이벤트에 서버 닫기 회신이 있을 수 있기 때문이다. 이 멈춤은 정한 순간의 전송(epoch)에 묶인다(`DeferredStop`). 처리 단계는 지금 전송의 멈춤만 적용하고 다른 전송의 것은 버린다. 사용자 연결 끊기와 재연결 설치는 그 멈춤을 지운다. 멈춤을 미룬 동안 그 행에 명시적 연결(`connect_saved_row_with_run` 의 `explicit`)이 오면 표지를 지우고 행 단계에 따라 합류하거나 새 시도를 시작하면서, 지금 전송의 멈춤에 연결 의사(`DeferredStop::connect_after`)를 남긴다. 처리 단계는 그 멈춤을 `StopThenConnect` 로 적용한다(`App::stop_saved_row`). 그 행에 아직 유효한 사용자 시도(출처가 `explicit` 또는 `user` 이고, 그 설치 대상이 `mirror_install_target_is_current` 를 통과하는 시도)가 있으면 끊긴 행으로 바꾸지 않고 재동기화 상태만 끝내 진행 표지(`active`)와 재연결 슬롯을 남긴다. 그 시도는 기존 대기·만료·결과 경로가 다룬다. 없으면 지금처럼 끊긴 행으로 둔 뒤, 같은 회차의 `end_sessions` 뒤에 그 행에 남은 시도(자동 시도 포함)를 거두고 새 재연결 구간으로 명시적 시도를 시작한다(`connect_after_stop` → `restart_disconnected_row`). 이 시작은 표지를 다시 지우지 않는다. 그 행에 합류한 run 은 행이 Reconnecting·진행 중인 동안 기다리다 그 연결의 결과로 끝난다. 의사는 그 멈춤의 일부라 멈춤이 끝나거나(적용·사용자 끊기·재연결 설치·다른 전송의 멈춤 버림·세션 제거) 새 멈춤으로 바뀌면 함께 사라진다. 같은 회차에 서버 닫기 성공 회신이 있으면 서버 닫기가 이기고 새 연결은 시작하지 않는다. 멈춤을 적용하기 전에 그 행이 끊긴 행이 되면(`enter_disconnected`: 재연결 시간 만료, 영구 거절, 다시 선 표지로 시도를 거둠, 사용자 끊기) 그 명시적 연결은 이미 결과를 받은 것이라 의사만 버리고 멈춤은 남긴다. 이미 끊긴 행을 사용자가 다시 끊어도(`AlreadyDisconnected`) 의사를 버린다. 결과를 모르는 닫기 안내는 Connected 세션의 끝에만 내고, 낸 자리에서 그 요청에 알렸다고 기록한다(`WorkspaceClose::Unanswered`, op id 는 그대로라 늦게 적용되는 그 op 의 회신도 `Pending` 처럼 반영한다). 재연결 중인 세션의 멈춤은 Connected 검사에서 안내하지 않고 이 기록도 읽지 않는다. 기록을 보고 같은 요청을 다시 알리지 않는 쪽은 같은 전송 epoch 에서 다시 처리되는 Connected 세션(재동기화를 기다리던 세션의 낡음 완료 등)과 그 뒤의 사용자 끊기다. 재연결 설치는 op 번호와 함께 이 기록을 `Idle` 로 되돌려(`adopt_reconnected_transport`) 새 전송의 같은 번호 닫기는 다시 알린다. 멈춤의 나머지 처리는 Connected 세션과 같아, 의사가 없으면 끊긴 행으로 두고 의사가 있으면 위처럼 유효한 사용자 시도를 남기거나 미룬 명시적 연결을 시작한다. 재동기화 연결의 실패(handshake 전 연결 오류, 설치 전 ID 실패)는 처리 단계를 거치지 않고 실패 처리가 스스로 끝낸다. 저장된 원격 행은 `Reconnecting` 으로, 에이전트 mirror 는 정리로 간다. 설치 단계가 재동기화 연결 시도를 낡음으로 버리면(`mirror_install_target_is_current` 가 거짓) 옛 세션의 그 전송 끝 기록에 폐기를 남기고(`ObservedEnd::resync_discarded`), 처리 단계가 이벤트를 적용한 뒤 같은 전이로 끝낸다. 처리 결과가 없던 세션을 저장 행은 `Reconnect`(`reconnect_ended_session` → `end_discarded_resync`), 에이전트 mirror 는 `Cleanup` 으로 보낸다. 같은 묶음의 서버 닫기 성공 회신과 지금 전송에 정한 멈춤이 먼저이고, ID 예약을 기다리는 이벤트가 남으면 다음 회차로 넘긴다. 처리 단계가 보기 전에 다른 시도의 실패가 재동기화를 끝냈거나(`resync_pending` 없음) 새 전송이 설치됐으면 끝내지 않는다. 사용자 끊기와 재연결 설치는 기록을 지운다. 저장된 원격 행은 그 행의 지금 시도를 지킨다. 살아 있는 유효한 다른 시도(`row_has_live_attempt`: 토큰이 살아 있는 endpoint 해석, 실패하거나 거둬지지 않은 연결 대기, 둘 다 설치 대상이 유효)가 있으면 세션만 `Reconnecting` 으로 두고 진행 표지와 슬롯을 갖추며 그 시도는 건드리지 않는다. 설치 단계도 그 경우 버린 시도 몫으로 진행 표지를 지우지 않는다. 시도는 없고 다른 시도의 실패가 정한 슬롯이 있으면 그 슬롯(백오프)을 이어 가고, 둘 다 없으면 `enter_reconnecting` 이다. 같은 묶음이 아니라 유예 판정 뒤에 reader 가 늦게 등록한 회신은 이 완료가 옛 전송을 놓으면 적용되지 않는다.
- **로컬발 종료(사용자 연결 끊기)**: mirror 카드의 **워크스페이스 연결 끊기**가 `Intent::DisconnectMirror`로
  `App::disconnect_mirror_workspace`(`attach_client/workspace_close.rs`)를 부른다. 에이전트용 IPC `remote.disconnect`
  (`app/ipc/app_methods/remote.rs`, CLI `tasty remote disconnect`)도 같은 함수를 부른다. `Connected`와 `Reconnecting`
  모두 같은 경로다. 두 종류 모두 닫기 회신을 기다리던 연결이고 그 요청의 결과 불명을 아직 알리지 않았으면(`take_unknown_close_notice`) 이 자리에서 한 번 알린다. 처리 단계가 연결의 끝(재연결·재동기화)에서 이미 알렸으면 다시 알리지 않는다. 저장되지 않은 mirror는 먼저 `cancel_mirror_attempts`가 그 mirror를 가리키는 endpoint·connection 시도를
  취소하고(run은 `cancelled`), 세션을 vec에서 뺀 뒤 `end_mirror_locally`가 `cleanup_mirror_workspace(.., false)`로
  정리하고 transport를 drop해 socket·worker·소유 터널을 retirement에 넘긴다.
  저장된 원격 행은 `disconnect_saved_row`가 맡는다. 먼저 호출 전 상태 이름(`row_state_name`)을 읽는다. 시도 취소가
  `Remote.active`를 지워 `connecting`이 `not_connected`로 바뀌기 때문이다. 상태가 `disconnected`·`failed`·`not_connected`이고
  취소할 시도가 없으면 `Remote.user_disconnected`에만 넣고 `MirrorDisconnect::AlreadyDisconnected`를 돌려준다.
  토큰 교체·닫기 결과 안내·`Detach`·재연결 표지는 다시 만들지 않는다. 그 밖에는 시도를 취소하고 행 토큰을 바꿔 늦은 결과를
  버리게 한 뒤 `Remote.user_disconnected`에 넣고, 원격에 `Detach`를 보내고 `enter_disconnected`로 형상을 남긴 끊긴 행으로
  둔다(`MirrorDisconnect::Disconnected`). 닫기 대기(`WorkspaceClose`)와 그 전송에 정한 멈춤을 끝낸다. 결과 불명 안내는 저장되지 않은 mirror 와 같은 기준이다(위). 다음 회차가 같은 안내를 다시 내지 않는다. IPC는 이 결과로 `already_disconnected`를 답한다.
  mirror의 **워크스페이스 닫기**는 이 경로가 아니라 아래 "서버 workspace 닫기"다.
- **서버 workspace 닫기**: `build_mirror_forward_op`가 `DomainIntent::CloseWorkspace`를 `StructuralOp::CloseWorkspace`로 바꾼다.
  `apply_domain_intent`는 admission 전에 `workspace_close_refusal`로 연결(`Connected`·활성 epoch)·capability
  (`ipc.stream.workspace-close`, `ClientTransport.workspace_close`)·대기 중 닫기를 확인하고, 거절이면 보내지 않고 안내한다.
  `prepare_journal_forward`가 같은 판정을 다시 하고, 실제 전송 성공 때 세션이 `WorkspaceClose::Pending(op_id)`가 된다.
  준비 단계 판정은 아직 보내지 않은 닫기를 모르므로 `execute_journal_forwards`가 전송 직전에 `send_refusal`로 `Idle`이 아닌
  세션의 닫기 draft를 `Cancelled`로 끝낸다. 전송은 이 루프에서 하나씩 일어나 두 번째 닫기가 기다리던 op id를 덮어쓰지 않는다.
  그 op의 `StructuralSucceeded`만 `Closed`로, `StructuralFailed`는 `Idle`로 바꾼다. 출력 루프의 `session_end`는 `Closed`를
  설치 continuation과 단절 판정보다 먼저 보고 `ServerClosed`로 정리한다. 서버는 성공 회신 뒤 `detach_missing_workspace`로
  `force_detached`(사유 `workspace_gone`)와 EOF를 보내므로 그 EOF가 같은 묶음이든 다음 tick이든 재연결로 가지 않는다(`output/close_order_tests.rs`).
  `Pending`인 채로 Connected 세션의 단절이 처리되면 결과를 모른다는 안내를 띄우고 `Unanswered`로 바꾼 뒤 기존 단절 처리를 따른다. 같은 요청은 다시 알리지 않는다. 안내 조건과 기록의 쓰임은 위 "원격발 종료"의 처리 단계 규칙을 따른다. 재연결 설치는 `Idle`로 초기화한다.
  정리는 연결 끊기와 같은 `end_mirror_locally`이며 저장된 행이면 행도 닫혀 저장 항목이 지워진다.
  - 서버의 `resolve_remote_request`는 op를 `intent.close` + `CloseTarget::Workspace(held)`로 바꾼다. `close.rs::Request::workspace`는
    `Cause::RemoteHolder`이면 holder와 대상 workspace를 확인하고, 그 holder 자신의 hard 점유는 허용하되 다른 client의 hard 점유는
    거절한다. 서버의 마지막 workspace면 replacement workspace를 만든다. 서버 로컬 IPC `workspace.close`의 거절(레이아웃 공유가 꺼진 점유·마지막)은 그대로다.
  - `deliver_result`는 workspace 닫기 회신이 `closed:false`면 실패로 돌려준다. 그 밖의 성공 회신은 기존 순서(결과 → 강제 분리)를 따른다.

  `App::detach_orphaned_mirror_sessions`는 `about_to_wait`에서 세션의 `local_workspace`를
  가진 engine이 있는지 `mirror_workspace_engine_alive`로 확인한다.
  임시 engine, 창에 속한 engine, parked engine을 모두 찾고, 어디에도 없으면 `cleanup_mirror_workspace`로 정리한다.
  창이 없어도 parked engine에 mirror 워크스페이스가 남아 있다면 세션을 유지한다
  ([창 없는 상태의 세션 수명](../features/remote-attach/index.md#창-없는-상태parked에서의-세션-수명)).
  attach 설정 중에는 같은 동기 함수에서 워크스페이스를 만든 뒤 세션을 추가하므로,
  아직 워크스페이스를 만들지 않은 세션이 이 검사에 걸리지는 않는다.
- **`cleanup_mirror_workspace`(공용, `from_disconnect: bool` 파라미터로 위 두 트리거 구분)**: mirror ws·터미널·mirror busy 엔트리·mesh 프레임 캐시 제거(창 있는 engine → parked engine 순으로 찾는다. 고아 판정과 달리 임시 engine은 찾지 않는다. 이미 없으면 skip) → `Detach`를 송신 큐에 넣는다 → `ClientTransport::close_locally`로 전송의 끝을 확정하고 소켓을 바로 닫는다 → 세션에 저장된 원격 행(`saved_row`)이 있으면 `from_disconnect` 값과 관계없이 `forget_row`로 그 행의 진행 중 시도 표지(`Remote.active`)와 대기·재연결 스케줄을 지워, 이미 걷어낸 세션에 대한 재연결 시도를 남기지 않는다 → 세션을 버릴 때 작업 스레드 join과 끝점(SSH 연결) 회수를 회수 스레드에 넘긴다. `true`일 때만 창에 끊김 toast를 띄우고, 응답을 받을 수 없는 원격 그래프 조회·git 조회를 끝낸다. 원격은 `Detach`를 받거나, 전달되지 못했으면 연결이 끝난 것을 보고 read loop break → `Disconnected` → `release_all_for_client`(workspace+surface lock 해제).
- **적용 순회는 정리와 같은 범위다**: `apply_attach_client_output` 은 mirror 이벤트의 적용 대상을 창 있는 engine → parked engine 순으로 찾고(`mirror_output_host`), 찾은 뒤에만 reader 버퍼를 drain 한다 — 창이 없는 parked 구간에 도착한 출력·구조 delta 도 그 engine 에 즉시 적용된다(docs/dev-guide/attach-behavior.md). 고아 판정만 임시 engine 까지 찾으므로 정리·적용보다 범위가 넓다. mirror 워크스페이스가 임시 engine 에만 있으면 세션은 유지되지만 적용 대상은 없고, 그동안 reader 버퍼는 drain 하지 않는다. 새 mirror 는 실제 창에만 만든다(`install_new_mirror`).

## force-detach

서버 권한으로 점유 강제 해제(attach 하지 않음). holder client 에 `Control{force_detached}` + `Detach` push → client 가 mirror 정리·종료, 서버는 lock free. 엔진 함수는 `EngineMut::force_detach` / `force_detach_workspace`(`src/runtime/engine/engine_access.rs`)다. `force_detach` 는 대상이 workspace 점유의 멤버면 workspace 점유 전체를 사유 `force_detach_workspace` 로 풀고, 아니면 surface lock 을 푼다. soft 점유는 건드리지 않는다. 둘 다 `ForcedDetach{holder, workspace_id, notified}` 를 돌려준다.

- **통지와 종료 보장**: `RemoteState::notify_detached` 는 Control 과 `Detach` 를 `StreamHub::end_with` 로 넣는다. `end_with` 는 들어가는 만큼 차례로 넣고 등록을 맵에서 뺀다. 들어간 프레임이 등록의 binding 을 붙들어, 그 뒤 연결 정리(`finish_stream_connection` 의 `unregister`)가 먼저 와도 writer 의 `is_current` 검사가 통지를 버리지 않는다. Control 을 큐에 넣었는지를 `notified` 로 돌려준다(연결이 없거나 점유가 없으면 false). 전달 보장은 아니다. 앞선 프레임이나 Control 자체의 쓰기가 실패하거나 기한에 걸리면 writer 루프가 끝나 남은 통지는 쓰이지 않는다. 하나도 넣지 못하면 binding 이 함께 사라져 writer 는 남은 큐를 버린다. writer 는 큐를 다 쓰고 sender 가 사라진 것을 보면 소켓을 닫는다. 연결을 끝내는 프레임(Control `force_detached`·`Detach`)을 끝까지 쓴 연결은 라이브러리 종료 순서(`ChannelWriter::finish`)를 따른다(`close_after_writer`). 쓰기 쪽을 먼저 닫고 drain 상한까지 읽기 쪽이 끝나기를 기다린 뒤, 넘으면 링크를 양쪽으로 닫는다. 그 밖의 끝(sink 해제, 끝내는 프레임을 포함한 송신 실패)은 양쪽을 닫아 읽기 스레드가 들고 있는 사본도 깨운다(Windows 는 닫은 뒤 진행 중 I/O 취소를 함께 요청한다. 위 "양쪽 닫기와 이미 막힌 reader"). `server_ending` 은 읽기 쪽을 위해 끝내는 프레임을 쓰기 전에 서지만 닫는 방식은 이 표지가 아니라 쓰기 결과로 정한다. 읽기 루프(`run_stream_read_loop`)는 끝내는 프레임 뒤 받는 첫 프레임을 버리고 끝나며 client 의 EOF 에서도 끝난다. Ping 은 라이브러리 reader 가 걸러 읽기 루프에 오지 않으므로, 닫지 않고 Ping 만 보내는 client 의 연결은 위 drain 상한의 양쪽 닫기로 끝나 읽기 스레드와 연결 슬롯이 회수된다. 스트림 링크는 읽기 기한과 같은 쓰기 기한을 쓴다(`RemoteAccept::config_for` 의 `link_timeouts`, 라이브러리 채널이 소켓에 건다). 기한은 소켓 쓰기 호출마다 걸리고 `write_all` 은 부분 쓰기 뒤 다시 쓰므로 프레임 하나의 상한이 아니다. sink 해제는 진행 중인 쓰기를 깨우지 못하며, 연결 정리의 writer join 은 그 쓰기가 끝나거나 기한에 걸릴 때까지 기다린다. 쓰기를 깨우는 별도 장치는 두지 않는다.

- **로컬 사용자 GUI**: 점유 테두리의 강제 끊기 버튼(`EngineAction::DetachSurface` → `release_occupancy` → hard 는 `force_detach`, 없으면 soft 제거)과 사이드바 우클릭 확인 팝업(`EngineAction::DetachWorkspace`). 두 intent 모두 확인 시점의 `granted_seq` 가 같을 때만 푼다 — 그 사이 다시 붙은 다른 점유를 끊지 않는다.
- **IPC·CLI**: `attach.force_detach {surface_id}` · `attach.force_detach_workspace {workspace_id}`(`src/adapters/ipc/handler/remote/attach.rs`)가 GUI 와 같은 엔진 함수를 부른다. GUI로 되는 일은 IPC로도 된다는 [사용자 통제와 데이터 원칙](../principles/control-and-data.md)을 따른다. 응답은 `{force_detached, surface_id|workspace_id, holder, notified}` 이고 점유가 없으면 `force_detached: false` 다. `attach.force_detach` 가 workspace 를 풀었으면 `workspace_id` 도 싣는다. 메서드 분류는 `attach.release` 와 같다(세션 토큰 에이전트·plugin 도 부른다). 헤드리스도 같은 arm 을 쓴다. CLI 는 `tasty remote detach --workspace|--surface|--all` 이다. `--all` 은 CLI 가 `attach.list` 를 읽어 workspace 점유를 먼저 끊고, 목록을 다시 읽어 남은 surface 점유를 끊는다(`crates/tasty-cli/src/local/remote_detach.rs`). 서버 메서드를 GUI 조작 두 단위로만 두려고 전부 끊기를 별도 메서드로 만들지 않았다. 한 대상의 JSON-RPC 오류는 그 항목에 적고 계속하며, 하나라도 실패하면 전체 결과를 출력한 뒤 종료 코드 1 로 끝난다.
- **client 의 재연결 금지**: 강제 끊기 통지를 받은 client 는 재연결하지 않는다(위 "mirror 세션 종료"). 저장된 원격 행의 표지는 `remote-force-detached.toml`(`src/core/remote_force_detached.rs`)에 연결 대상으로 남아 재시작 뒤에도 유지되고, 명시적 연결(원격 팝업이 행을 넘겨받는 연결 포함)이 지운다. 그 행을 이쪽에서 없애면(로컬 닫기의 정리 경로·`remove_unattached_row`) 같은 연결 대상의 다른 저장 행이 없을 때 표지도 지운다. 통지를 받지 못한 채 다시 시작한 client 에는 표지가 없다. 이때는 저장된 직전 연결(`remote-last-links.toml`)을 첫 자동 연결의 `resume` 에 실어, 양보로 끊긴 연결이면 서버의 `force_detached` 거절을 받고 표지를 남긴다. 행 사용 요청·`remote.attach` 합류·행 재활성화·재연결 구간의 자동 재시도(`maybe_trigger_reconnect`, 표지가 있는 행은 시도를 거두고 `enter_disconnected`)·이미 시작한 시도의 결과 소비(`apply_auto_attach_outcome`)와 설치(`poll_pending_mirror_installs`)는 `App::row_blocked` 로 저장된 표지를 직접 읽어, 재시작 뒤 첫 회차 전에도 그 행을 붙이지 않는다. 결과 소비와 설치는 `drop_attempt_for_force_detached_target` 로 판정하며, 명시적 연결(`PendingMirrorInstall::explicit`)과 원격 팝업(`user`)으로 시작한 시도는 버리지 않는다. `explicit` 은 사용자가 그 연결을 직접 요청했다는 출처만 뜻한다. 저장 행 연결 경로(`connect_saved_row`)에 연결 버튼·행 메뉴의 연결(`SavedRowAction::Connect`), `remote.connect`, 그리고 원격 팝업이 형상이 남은 행을 넘기는 연결(`remote_browser`)이 true 로 넘긴다. 원격 팝업이 연 연결을 직접 설치하는 시도(`queue_popup_mirror`)는 `explicit` 이 false 이고 `user` 가 true 다. 버리지 않는 판정은 두 필드 중 하나라도 true 인 시도를 사용자 시도로 본다. 행 다시 열기·행 재활성화·부팅 복원·포커스로 보이게 된 행(`maybe_connect_visible_row` 가 부르는 `visible_row_connect`)은 false 다. 지금 시도할지를 정하는 별도 인자는 두지 않는다. 끊긴 행은 새 재연결 구간을, 세션 없는 행은 첫 연결을 행 단계에 따라 바로 시작하고, `explicit` 이 시점을 바꾸는 곳은 재연결 중인 행에 새 구간을 여는 분기 하나뿐이다. 명시적 연결이 진행 중인 시도에 합류하면 `MirrorAttempts::mark_row_explicit` 가 그 행의 endpoint·연결 대상을 명시적으로 올린다. 다만 직전 연결을 `explicit` 없이 실어 이미 큐에 든 시도에는 합류하지 않고, 버린 뒤 명시적 시도를 새로 시작한다(`discard_automatic_resume`, 위 `sent_resume` 설명). `remote.connect` 의 합류(`answer_saved_row_connect`)도 같은 합류 분기를 지난다. 자동 시도를 막는 판정은 `App::auto_attempt_blocked` 하나다. 명시적·원격 팝업 시도가 아니고 그 행이 막혔으면(`row_blocked`: 사용자가 끊은 행, 저장 표지가 있는 대상의 행, 보류된 대상의 행 가운데 명시적 연결로 풀리지 않은 행) 막는다. 결과 소비·설치 검사·재연결 스케줄러(`maybe_trigger_reconnect` 는 행의 시도 가운데 막히지 않은 것이 있으면 거두지 않는다)·손실 복구(막힌 행은 재동기화로 재attach 하지 않고 멈추며, 손실 통지의 Detach 는 보내지만 `attach.toast.mirror_desynced` 안내는 띄우지 않는다. 처리 단계가 같은 회차에 ID 예약을 기다리는 이벤트를 보면 그 멈춤을 지금 전송의 멈춤으로 미룬다. 미룬 동안 받은 명시적 연결은 그 멈춤을 적용한 뒤 이어진다. 위 "mirror 세션 종료"의 미룬 멈춤 설명)가 모두 이 판정을 쓴다. 보류(`Remote.held`)는 연결 대상마다 이 실행 동안 걸린다. 기동 때 저장 표지의 대상마다(`hold_marked_targets`), 실행 중에는 표지를 쓸 때 건다. 명시적 연결은 그 행만 풀고(`forget_force_detached_row`) 같은 대상의 다른 행과 나중에 편입되거나 늦게 공개된 행은 계속 막는다. 기동 직후 첫 회차 전에 한 행을 명시적으로 연결해도 같다. 새 표지가 서면 풀린 행도 다시 막힌다. 점유 거절로 대상을 막거나, 재연결 시간의 만료와 버린 시도의 늦은 거절로 표지나 보류를 걸면 같은 대상의 다른 행이 진행하던 자동 시도(끝점 해석, 첫 연결, 재연결, 재동기화)와 재연결 예약을 그 자리에서 거둔다(`stop_other_rows_of_target`). 다음 회차까지 두면 이미 큐에 든 시도의 worker 가 attach 요청을 보낼 수 있기 때문이다. 사용자가 요청한 시도와 명시적 연결로 풀린 행은 거두지 않는다. 서버가 이미 받아들인 자동 연결은 설치하지 않고 반납한다. 관측 단계가 강제 끊김을 보고 쓴 표지는 그 자리에서 거두지 않는다. 같은 회차의 설치 단계가 모든 연결 시도를 표지로 검사하기 때문이다. 재연결 시간이 지나 버린 시도의 늦은 거절이, 그 뒤 같은 대상의 다른 행이 시작한 명시적 연결보다 늦게 도착하면 먼저 도착한 것으로 다룬다(`keep_overtaken_refusal`). 명시적으로 연결한 행은 풀린 채로 두고 저장 표지는 다시 쓰지 않는다. 그 대상의 마지막 저장 행을 없애면 보류와 표지가 함께 풀린다(`forget_removed_row_mark`). 표지를 지우는 곳은 명시적 연결의 시작(`connect_saved_row_with_run`: 연결 버튼·행 메뉴의 연결, `remote.connect`, 원격 팝업이 형상이 남은 행을 넘겨받는 연결), 원격 팝업이 형상이 없는 저장 행을 넘겨받는 연결(`take_over_saved_row`), 그 대상의 마지막 행 제거다. 이미 연결된 행에 보낸 `remote.connect` 는 연결을 시작하지 않으므로 표지를 지우지 않는다. 표지가 있는 동안 설치된 명시 시도의 행도 이후의 평범한 끊김과 손실 통지에서 자동으로 다시 붙지 않는다. 표지는 관측 단계에서만 쓰므로 같은 회차의 설치 검사와 처리는 같은 표지를 본다. 관측은 먼저 연결 결과를 거두고(`collect_connections`) 만료된 재연결 구간을 끝낸 뒤 등록된 연결 시도의 스냅샷을 찍는다. 설치 단계는 이 스냅샷만 돈다. 준비된 연결의 전송이 설치 전에 `Forced` 로 확정됐고 그 시도가 지금도 유효하면 설치하지 않는다(`end_force_detached_before_install`). 행과 연결 대상이 있는 시도면 그 대상에 표지를 쓰고, 연결을 취소하고, 그 시도의 run 과 그 행에 합류한 run 을 같은 실패로 바로 끝낸다. 저장 행의 시도면 그 행을 쓰는 요청의 `server_detached` 거절과 같은 문장(`the remote Tasty force-detached this remote workspace; connect it with remote.connect (tasty remote connect --workspace <id>) or from the remote workspace row`)이고, 저장 행이 아닌 시도면 `the remote workspace was force-detached before the connection was installed` 다. 원격 팝업 시도면 기존 연결 실패 토스트에 강제 끊김 사유를 붙인다. 재연결·재동기화 시도였으면 옛 세션은 같은 회차의 처리 단계가 멈춘다. 유효하지 않은 시도는 표지 근거로 쓰지 않고 설치 단계의 낡음 폐기에 맡긴다. 예외가 하나 있다. 같은 묶음에 서버 닫기 성공 회신과 강제 통지가 함께 온 행은 관측이 표지를 쓴 뒤 처리 단계가 서버 닫기로 정리하므로, 같은 대상의 자동 시도가 버려지고 표지가 남을 수 있다. 회차 밖(endpoint 결과 소비)은 저장된 표지만 보므로, 관측 전의 끝은 그 시도가 handshake 를 시작한 뒤 다음 회차의 설치 검사가 버린다. 같은 대상의 다른 행이 강제로 끊긴 뒤 도착한 세션 없는 첫 연결의 결과도 여기서 버려진다. 통지는 `tasty_ipc::stream::force_detach_notice` 가 Control 의 `event` 필드로 판정한다. CLI attach(`local/attach.rs`)도 `force_detached` 를 받으면 재연결 없이 끝난다.
- **연결을 준비하는 동안의 강제 끊기**: 점유는 `attach_activation::begin` 에서 잡히고 descriptor 는 `poll` 에서 나가므로 그 사이 점유는 준비 안 됨(`AttachLock.ready = false`)이다. `force_detach`·`force_detach_workspace` 는 풀기 전에 준비 여부를 읽어 `notify_detached` 에 넘기고, 준비 전이면 첫 Control 이 `attach_error` 여야 하므로 `force_detached` 대신 `attach_error`(사유 `force_detached`, `tasty_ipc::stream::ATTACH_REJECTED_FORCE_DETACHED`. `detach_missing_workspace` 의 정리면 `workspace_not_found`)를 같은 `end_with` 묶음으로 보낸다. 쓰기 스레드의 `frame_ends_connection` 은 사유 `force_detached` 의 거절을 `force_detached` 통지처럼 끝내는 프레임으로 보아, 쓰기 전에 `server_ending` 을 세우고 그 프레임만 쓴 연결도 drain 종료(`ChannelWriter::finish`)로 닫는다. 다른 사유의 거절(`workspace_not_found` 포함)은 일반 attach 거절처럼 끝내는 프레임이 아니다. 뒤따르는 Detach 를 끝까지 쓰면 그 Detach 가 끝내는 프레임이 되어 같은 drain 종료로 닫는다. Detach 가 큐에 들어가지 못했거나(`reject_attach` 는 두 프레임을 따로 넣고, `end_with` 는 Control 만 들어가도 1을 돌려준다) 쓰기에 실패해 끝내는 프레임을 하나도 쓰지 못한 채 writer 가 끝나면 `wrote_ending` 이 거짓이라 양방향으로 닫는다(`close_after_writer`). 사유 `force_detached` 의 거절은 그 Control 만 써도 drain 종료다. GUI 의 `parse_attach_descriptor` 는 와이어 사유 전체가 `force_detached` 일 때만 강제 해제 거절로 읽는다(첫 단어만 같은 사유는 일반 거절). 대기 중이던 활성화는 점유를 잃었으므로(`lease_is_current` 거짓) 더 보내지 않고 끝난다. GUI 는 `parse_attach_descriptor` 가 첫 Control 에서 읽은 거절을 `ForceDetachedRefusal` 오류로 돌려주고, 연결 실패(`ConnectFailure`)가 문구로 평탄화하기 전에 그 오류가 원인 사슬에 있는지를 남긴다(`Remote::connection_refused_as_force_detached`). 관측 단계는 이 값으로만 판정해 준비된 연결의 설치 전 강제 끊김(`forced_ready`)과 같은 묶음으로 끝낸다. 예상 밖 이벤트의 이름처럼 상대가 보낸 문자열이 같은 문구를 담아도 강제 끊김이 아니다. 표지·run 결과·토스트·옛 세션의 멈춤이 같다. CLI `take_on_attached` 는 `cli.attach.force_detached` 로 끝난다. 이전 서버가 이때 첫 Control 로 보내는 `force_detached` 도 client(`parse_attach_descriptor`·`take_on_attached`)가 같은 거절로 읽는다. 서버 쪽은 `src/app/attach/attach_activation/tests/force_detach_tests.rs`, GUI 회차는 `src/app/attach/auto_attach/tests/force_detach_refusal_tests.rs` 가 잰다.
- **내부 정리**: 연결 종료 일괄 해제(`release_all_for_client`)는 통지 없이 lock 만 지운다. 점유한 workspace 가 사라진 경우(`push_structure_changes`, `deliver_result`)는 `EngineMut::detach_missing_workspace` 가 같은 해제를 하고 사유 `workspace_gone`(`tasty_ipc::stream::FORCE_DETACH_WORKSPACE_GONE`)을 보낸다. client 는 이 사유를 연결 끊김처럼 다뤄 저장된 행이 재연결로 원격 workspace 부재를 확인하게 한다.

## 원격 생존 확인 (`remote check`)

`tasty remote check`는 포트 발견과 터널 연결 뒤 서명과 토큰을 확인하고 요청 채널에서 `workspace.overview`를 받아 버전과 워크스페이스 수를 표시한다.

## 원격 자식 에이전트 (`ipc.stream.agent-children`)

attach 로 연결한 mirror 에 `tasty claude spawn`·`tasty codex spawn` 으로 자식을 만들고, 그 자식을 client 의 자식처럼 tell·children·state·kill 로 다룬다. 자식 프로세스는 서버에서 서버의 provider 설치·설정·토큰으로 돈다. 부모·완료 알림 훅·Codex 결과 수신처는 client 의 mirror surface(L)에 묶인다. provider plugin 이 그 위에서 하는 일은 [원격 attach 자식](../plugins/remote-attach-children.md)에 있다.

- 이 기능은 기존 attach holder 연결의 제어 채널만 쓴다. 별도 서버·포트·부모 주소 등록을 만들지 않고, 훅 명령에 부모 Tasty 주소나 비밀을 넣지 않는다. 메시지는 아래 [커스텀 이벤트 확장](#커스텀-이벤트-확장-streamcontrol-밖-raw-json-event-태그)과 같은 raw JSON `event` 다(`crates/tasty-attach-host/src/agent_child.rs`).
- 서버는 workspace attach descriptor 의 `stream_capabilities` 에 `ipc.stream.agent-children` 을 싣는다. client 는 이 이름이 있는 연결에만 보낸다. 없는 구 서버에 대한 `attach.agent_target` 은 `capable: false` 로 답하고, plugin 은 터미널을 만들지 않고 오류로 끝낸다.
- 실행할 수 있는 plugin 과 메서드는 각 plugin 매니페스트의 [`contributes.remote_attach`](plugin-development.md#원격-attach-실행-contributesremote_attach) 선언으로만 정한다. host 에는 provider 이름·메서드 목록·훅 이름이 없다.

### 출처

- client 는 holder 연결마다 `agent_hello` 를 보내고, 서버는 그 연결에 묶인 비공개 128비트 출처 토큰과 공개 출처 번호를 `agent_hello_ack` 로 돌려준다. 재연결 때 같은 토큰을 내면 같은 출처로 이어진다(`resumed`). 공개 `instance_id` 나 연결 ID 로는 출처를 정하지 않는다.
- 서버 child registry 에서 원격 출처 자식의 부모 키는 `attach:o<n>`(공개 순번)이다. 토큰은 registry·응답·훅에 싣지 않는다.
- 서버 프로세스가 다시 시작하면 출처 기록이 없어진다. 그 전에 만든 자식의 결과·통지는 새 출처로 이어지지 않으며 결과불명이다. 출처 번호 카운터는 새 프로세스에서 0으로 돌아가고 첫 연결이 다시 1을 받는다. 그래서 서버는 시작 뒤 child registry를 처음 읽을 때 `attach:o<n>` 부모와 그 자식 관계를 지운다([child terminal](../features/child-terminal/index.md)). 파일에 쓰지 못해도 그 프로세스가 쓰는 값에서는 지운다. 그 자식 surface는 닫지 않고 부모 없는 surface로 남으며, 같은 번호를 받은 새 출처의 call 결과·입력 예외·kill·통지 대상이 되지 않는다. 연결만 끊겼다가 같은 서버 프로세스에 다시 붙으면 쌓인 통지를 이어서 받는다. 서버 상태 전체를 디스크에 남겨 재시작 뒤 복원하지는 않는다.

### 원격 call

1. client plugin 이 `attach.agent_target{workspace|pane|surface_id}` 로 mirror 와 기준 surface(`anchor_surface_id`)를 확인한 뒤 `attach.agent_call{anchor_surface_id, method, target_surface_id?, parent?, role?, nickname?, params}` 를 부른다. `method` 는 호출 plugin 자기 namespace 의 접두사 없는 메서드 이름이고, `target_surface_id` 는 tell·kill 이 다룰 기존 원격 자식의 mirror surface(L)다. 응답은 `{call_id, result, children:[{surface_id, remote_surface_id, index}]}` 다. client host 는 결과를 받을 때까지 응답을 미루며 상한은 35초다(plugin SDK 전용 핸들 상한 40초보다 짧다).
2. client host 는 `agent_call_request{call_id, namespace, method, anchor_surface_id, target_surface_id?, inherit_cwd?, params}` 를 holder 연결로 보낸다. 두 surface 는 서버 쪽 id(R)로 바꿔 싣고, 실행 위치(workspace·pane)는 서버가 `anchor_surface_id` 에서 정한다. 부모·`_tasty_context`·`caller_surface` 는 보내지 않는다. `call_id` 는 출처 안에서 유일하고, 같은 `call_id` 를 다시 보내면 서버는 다시 실행하지 않고 보관한 결과를 돌려준다.
   - `inherit_cwd` 는 구조 op 와 같은 값이다. client `inherit_cwd` 설정이 켜져 있으면 anchor 가 있는 pane 에서 client View 가 선택한 탭의 선택 surface 를 R 로 바꿔 싣고, 꺼져 있으면 `"none"` 이다. 고른 surface 의 R 을 세션 매핑에서 찾지 못하면 보내지 않고 그 call 을 `-32602` 실패로 끝낸다(결과불명이 아니다).
3. 서버 host 는 namespace 를 소유한 plugin 이 켜져 있고 그 메서드가 그 plugin 의 `remote_attach.methods` 에 있는지, workspace 를 이 holder 가 점유하는지 확인한다. 권한 토큰은 보지 않는다. 인자에서 host 소유 이름(`parent`·`surface`·`parent_external`·`workspace`·`pane`·`caller_surface`·`attach_context`·`attach_target_surface`·`inherit_cwd`·`_tasty*`)을 지우고 host 가 정한 값을 넣는다. `inherit_cwd` 원본이 점유 workspace 밖이거나 anchor 와 다른 pane 이거나 모르는 값이면 실행하지 않고 실패로 답한다. spawn 에는 `parent_external = attach:o<n>`·`attach_context`(call 문맥 토큰)·`workspace`·`pane`·확인한 `inherit_cwd` 를, tell·kill 에는 확인한 대상 R 을 `attach_target_surface` 로 넣는다.
4. 서버 host 는 그 호출을 일반 namespace 진입점이 아닌 원격 전용 전달로 plugin 에 넘긴다. plugin 의 host 호출은 일반 plugin host-call 과 같은 판정을 받는다.
5. 서버 plugin 이 `terminal.spawn` 에 `attach_context` 를 실으면 host 는 문맥 토큰이 그 출처·그 plugin·그 workspace 의 진행 중인 call 인지 확인한 뒤에만 `attach:o<n>` 부모로 등록한다. 만든 자식(R)은 그 call 의 결과에 귀속한다. 같은 출처의 call 이 겹쳐도 각 call 은 자기가 만든 자식만 받는다.
6. 서버는 `agent_call_result{call_id, outcome, spawned}` 를 보낸다. client 는 `spawned` 의 R 이 mirror 에 나타나면 L 로 바꿔 client child registry 에 plugin 부모 아래로 등록한 뒤 plugin 에 답한다.
7. plugin 이 L 에 수신처를 묶은 뒤 `attach.agent_commit{call_id}` 를 부르면 client 는 `agent_call_commit{call_id, remote_surface_ids}` 를 보낸다. 서버는 commit 전에는 그 자식의 통지를 보내지 않으므로 첫 완료가 수신처 없이 지나가지 않는다.

결과를 확정할 수 없으면 client host 는 성공이나 실패로 단정하지 않고 `-32010`(결과불명)으로 답한다. 35초 상한, 연결 종료, 서버 재시작이 이 경우다.
- 상한 뒤에도 그 call 은 10분 동안 결과를 기다린다. 결과가 와서 자식이 mirror 에 나타나면 plugin 의 `receive` 메서드에 `kind: late_spawn` 으로 넘기고, plugin 이 `recorded` 로 답하면 host 가 commit 한다. plugin 이 받지 않으면(`rejected`) 그 자식을 원격 kill 로 닫는다.
- mirror 에 나타난 자식을 client child registry 에 등록하지 못하면 성공으로 돌려주지 않는다. 그 자식은 원격 자식으로만 기록해 원격 kill 대상이 되게 하고, plugin 에는 오류로 답한 뒤 `late_spawn` 으로 넘긴다. plugin 은 기다리는 부모가 없으므로 그 자식을 원격 kill 로 닫는다.
- 결과에 자식이 있는데 mirror 에 아직 나타나지 않았다는 것만으로 자식이 닫혔다고 보지 않는다. 그 call 은 나타날 때까지 기다리고, 상한이 지나면 결과불명으로 답한다. 끝내 나타나지 않으면 10분 보관 기한에 기록이 정리된다.

### 통지

서버는 원격 출처 자식의 변화를 `child_notice{key, seq, remote_surface_id, notice}` 로 client 에 보낸다. 같은 `key` 는 같은 통지의 재전송이다. `seq` 는 서버 프로세스 안의 순서이며 client 는 State 통지에만 써서 오래된 상태가 새 상태를 덮지 않게 한다.

| 통지 | 서버가 보내는 조건 | client 가 하는 일 |
|---|---|---|
| State | 항상 | L 의 상태·근거 갱신 |
| Event | `process-exit`, 또는 자식을 만든 plugin 의 `hook_events` 선언에 있는 이벤트 | L 에 같은 이벤트로 훅 발화(`fire_as`) |
| Meta | 자식을 만든 plugin 의 `relay_meta` 선언에 있는 키 | L 의 surface 메타 갱신 |
| Plugin | 자식을 만든 plugin 이 `attach.child_notice` 로 맡긴 결과 | 같은 plugin 의 `receive` 메서드에 `kind: notice` 로 전달 |

- 통지는 자식마다 FIFO outbox 에 쌓이고 한 번에 하나씩 나간다. client 는 `child_notice_ack{key, outcome}` 으로 답하며, 서버는 `recorded`·`duplicate`·`rejected` 를 받은 뒤에만 지운다. `retry_later` 는 짧은 간격 뒤 다시 보낸다. 연결이 끊기면 보낸 통지를 다음 연결에서 다시 보낸다. 새 연결이 아직 descriptor 를 받지 않았으면 outbox 에 두었다가 받은 뒤에 보낸다. 다른 출처는 그 통지를 받거나 확인할 수 없다.
- client 는 key 를 세션마다 기억해 같은 통지를 한 번만 적용한다. key 에는 서버 프로세스 접두사가 붙어 서버가 재시작한 뒤의 key 와 겹치지 않는다.
- `attach.child_notice` 는 plugin 결과를 맡긴 상태를 `pending`·`delivered`·`rejected` 로 답한다. 같은 key 를 다시 부르면 먼저 그 key 의 기록된 상태를 돌려준다.
  - 새 key 는 이 서버 프로세스의 자식 기록(출처·만든 plugin·workspace)으로 쌓는다. 자식 surface 가 닫혀도 기록은 10분(client tombstone 과 같은 기간) 남으므로, 닫힌 직후 확정된 종료·마지막 턴 결과도 맡길 수 있다. holder 가 잠시 끊겨 있어도 `pending` 으로 쌓아 두고 재연결 뒤 보낸다.
  - 기록이 없으면(그 plugin 이 만든 원격 자식이 아님, 서버 재시작, 보존 기간 지남) 다시 보내도 받을 수 없으므로 오류 대신 `rejected` 와 사유를 돌려준다. plugin 에 `remote_attach` 선언이 없어도 `rejected` 다. 형식이 틀린 요청만 JSON-RPC 오류다.
- mirror surface 가 사라지면(원격 자식 종료, mirror 정리) client 는 그 자식의 훅을 10분 동안 tombstone 으로 남겨 늦게 온 통지를 받아 준다. 그 사이 온 Event 는 surface 없이 같은 훅으로 발화한다(`fire_detached`).

### 서버 점유와 공개 호출

- 원격 출처 자식은 서버에서 hard 점유된 workspace 안에 있다. 서버 host 는 자식을 만든 plugin 이 그 출처의 call·훅 처리로 하는 입력만 점유 예외로 받는다. 서버 사용자의 키 입력·`surface.send`·다른 plugin 의 입력은 기존처럼 막힌다.
- 서버의 공개 IPC·CLI·다른 plugin 이 보낸 일반 namespace 요청은 원격 출처 표지(`attach_context`·`attach_target_surface`·`attach:` 로 시작하는 `parent_external`)를 실을 수 없다. 실려 있으면 host 가 plugin 에 넘기기 전에 `-32602` 로 거절한다. 호출자 plugin ID 만으로 원격 출처로 보지 않는다. `tell`·`kill`·`respawn` 같은 일반 메서드가 `attach:` 부모의 자식을 대상으로 하는 경우는 provider plugin 이 거절한다([원격 attach 자식](../plugins/remote-attach-children.md#서버s-plugin)).
- 원격 kill 은 서버에서 `Cause::RemoteHolder` 로 닫는다.

### client 표시

- `terminal.children`·`terminal.state` 는 원격 자식 L 에 `remote: true` 와 `liveness` 를 싣는다. 연결 중이면 `connected`, 연결이 끊겨 재연결을 기다리는 동안은 `unknown` 이다. `unknown` 이면 `state` 를 `unknown`, `evidence` 를 `remote_disconnected`, `confidence` 를 `unobserved` 로 바꿔 마지막 상태를 현재 상태처럼 보이지 않게 한다.
- 세션이 끝나면 그 세션의 진행 중 call 은 결과불명으로 끝나고, mirror 자식은 정리될 때 client child registry 와 훅에서 빠진다.

### CLI 경로 인자

plugin CLI 의 `path_kind` 인자는 보통 CLI 가 자기 디렉터리 기준 절대 경로로 바꾸고 검사한다. 원격 실행을 선언한 메서드(`remote_attach.methods`)에 경로 인자와 숫자 `--workspace` 또는 `--pane` 이 있으면, CLI 는 보내기 전에 `attach.agent_target` 으로 대상이 mirror 인지 묻는다. mirror 면 경로를 바꾸지 않고 그대로 보내 서버가 확인하게 한다. 그 밖의 명령(예: 숫자 이름을 받는 `launch --workspace`)과 로컬 대상은 기존 처리 그대로다. 질문이 실패하면 로컬로 다룬다.

서버 host 는 원격 holder spawn 의 `cwd` 가 절대 경로가 아니면 거절한다. 상대 경로를 서버 프로세스의 작업 위치로 풀지 않기 위해서다. `cwd` 를 생략하면 host 는 plugin 이 넘긴 `inherit_cwd` 로 시작 위치를 정한다. 원본 surface 의 서버 cwd, `"none"` 이면 상속 없음, 없으면 서버 View 선택과 서버 설정이다. plugin 을 거쳐 온 값이라 host 는 원본이 자식을 만들 pane 에 있는지 다시 확인한다.

### 한계

- 서버 재시작 뒤에는 그 전에 만든 원격 자식의 결과를 이어 받지 못한다(위 출처 절). 닫힌 자식의 결과는 닫힌 뒤 10분까지만 맡길 수 있다.
- 결과불명 call 의 늦은 재결합은 plugin 이 그 call 의 부모를 아직 기억할 때만 된다.
- 재연결은 같은 컴퓨터의 두 인스턴스 사이에 둔 TCP 중계를 끊었다 같은 주소로 되살려 확인했다(Linux). 끊긴 동안 `liveness: unknown`, 그동안 서버에 쌓인 통지는 복구 뒤 한 번만 기록됐고 자식 매핑은 그대로였다. SSH 터널 경유와 force-detach 뒤 재연결은 실제 실행으로 확인하지 않았다.
- 구 서버에 대한 거절은 capability 판정과 plugin 단위 시험으로 확인했고, 구 버전 서버 실제 실행으로는 확인하지 않았다.

## mirror 터미널 읽기 (`ipc.stream.terminal-read`)

mirror 터미널은 attach snapshot(보이는 화면·커서·주요 모드)과 그 뒤의 출력으로 화면을 다시 만든다. 보이는 화면은 원본과 같지만 그 출력 보관 버퍼는 원본이 아니다. attach 이전 원문과 scrollback 이 없고, 버퍼 앞에는 합성 snapshot 바이트가 있으며, 손실(`Loss`) 뒤 재동기화로 버린 원문은 `skipped` 에 남지 않는다. 그래서 client 는 mirror 터미널의 `surface.screen_text`·`surface.read_since_mark`·`surface.set_mark` 를 holder 연결로 서버 원본에 보낸다. 시험 `tasty-terminal` 의 `a_mirror_matches_the_visible_screen_but_not_the_output_ring_or_scrollback` 가 이 차이를 고정한다.

- **capability**: 서버는 workspace attach descriptor 의 `stream_capabilities` 에 `ipc.stream.terminal-read` 를 싣는다. 없는 구 서버의 mirror 에서 세 메서드는 로컬 사본으로 답하지 않고 `-32000`·`data.reason: "remote_read_unsupported"` 로 답한다. 연결이 Connected 가 아니면 `remote_disconnected` 다. mirror 가 아닌 surface 와 헤드리스 인스턴스는 기존 로컬 경로 그대로다.
- **wire**: client → 서버 `terminal_read_request{request_id, surface_id(원격), op}`, 서버 → client `terminal_read_result{request_id, outcome}`(`crates/tasty-attach-host/src/terminal_read.rs`). op 는 `screen_text{lines?, show_dim}`·`output{from, max_bytes?, strip_ansi}`·`position` 이다. `from` 은 `cursor{cursor, stream}` 또는 `start` 이며 서버의 공유 마크는 읽지도 바꾸지도 않는다. 결과는 로컬 IPC 응답과 같은 `result` 또는 `code`·`message`·`data(reason)` 다.
- **대상 검사**: 서버(`src/remote/terminal_read.rs`)는 GUI 의 창·parked engine 과 헤드리스 engine 중 그 터미널이 있는 engine 을 먼저 찾고, 요청 연결이 그 터미널의 hard lock holder 일 때만 읽는다. 다른 workspace 를 점유했다는 사실만으로는 읽지 않는다(`not_attached`). 어느 engine 에도 터미널이 없으면 `no_terminal` 이다.
- **추출**: 화면은 `surface.screen_text` 핸들러, 원문은 `surface.read_since_mark` 와 같은 `read_output_response` 를 서버 터미널에 실행한다. 그래서 `dim_omitted_rows`·`scrollback_len`·`alt_screen`·`stream`·`retention_*`·`skipped`·오류 reason 이 원본 값이다.
- **프레임 크기**: 결과 한 프레임의 JSON 은 `MAX_FRAME_LEN`(1 MiB)의 절반 이하로 둔다. 원문은 제어 문자가 JSON 에서 최대 6바이트가 되므로 서버가 한 번에 읽는 원문을 256 KiB 이하로 줄이고, 그래도 넘으면 절반씩 줄여 다시 읽는다. 줄인 만큼은 `next_cursor < retention_end` 로 남으므로 기존처럼 `next_cursor` 로 이어 읽는다. 화면 읽기가 넘으면 줄 수를 몰래 줄이지 않고 `too_large` 로 거절한다.
- **client 대기**(`src/remote/terminal_read/client.rs`): 핸들러는 요청을 넣고 `attach.agent_call` 처럼 응답을 미룬다(상한 10초, 넘으면 `remote_timeout`). 메인 루프의 `about_to_wait` 와 attach 출력 처리가 `pump_terminal_reads` 로 세션 상태를 알리고 요청을 보낸다. 요청은 보낸 연결 세대(`ConnectionEpoch`)를 기록하며 다른 세대로 온 결과는 버린다. 세션이 Connected 가 아니게 되거나 세대가 바뀌면 대기 읽기는 `remote_disconnected` 로 끝난다. 응답의 `surface_id` 는 로컬 mirror id 로 바꾸고 `remote_surface_id`·`remote: true` 를 붙인다.
- **mirror 마크**: client 는 (mirror workspace, 원격 surface) 마다 서버 stream·위치를 보관한다. `set_mark` 는 서버에 `position` 을 묻고, 답을 받은 뒤 로컬 마크(로컬 `parse_since_mark` 용)와 mirror 마크를 함께 바꾼다. 실패하면 둘 다 그대로다. cursor 없는 `read_since_mark` 는 mirror 마크부터, 마크가 없으면 서버 보관 시작부터 읽는다(잃은 앞부분은 `skipped`). 마크의 stream 이 서버와 다르면(서버 터미널 교체) 처음부터 조용히 읽지 않고 `stream_mismatch` 로 답하며 마크를 지우고 set mark 를 다시 하라고 알린다. 호출자가 준 cursor 의 오류는 바꾸지 않고 그대로 전달한다.
- **범위 밖**: `parse_since_mark`·`read_since_scan_mark`·명령 인덱스·output observe 는 mirror 에서 로컬 사본 기준이다. `read_since_scan_mark` 의 연속성 키도 로컬 사본 값이고, 출처 정보(`text_origins`)는 로컬 사본의 분류를 믿을 수 없어 싣지 않는다([적용이 일으킨 출력](../design/policies/render-on-draw.md#적용이-일으킨-출력)). 화면 렌더도 스트림 재구성이다.

## 원격 파일 다운로드 (`ipc.stream.file-download`)

"다운로드 후 실행"([원격 attach](../features/remote-attach/index.md#원격-파일-다운로드-후-실행))이 쓰는 경로 지정 파일 읽기다. 별도 포트나 서비스 없이 holder 연결의 Control 프레임으로 오간다.

- **capability**: 서버는 workspace attach descriptor 의 `stream_capabilities` 에 `ipc.stream.file-download` 를 싣는다. client 는 이 값이 있는 연결에만 요청을 보낸다. 구 서버는 이 event 를 모르고 버린다.
- **wire**(`crates/tasty-attach-host/src/file_download.rs`): client → 서버 `file_download_request{request_id, path(서버 호스트 경로), op}`, 서버 → client `file_download_result{request_id, outcome}`. op 는 `stat` 과 `read{offset, identity}` 다. outcome 은 `stat{name, identity}`·`chunk{offset, data_b64, eof}`·`refused{reason}` 이다. `identity` 는 크기·수정 시각(ns)·생성 시각(ns)·Unix (device, inode)이며 서버 OS·파일시스템이 주지 않는 값은 비운다. (device, inode)가 없는 Windows 서버에서는 생성 시각이 같은 크기·수정 시각의 새 파일을 가려낸다. 생성 시각은 비어 있을 수 있는 필드다. 이 필드를 보내지 않는 서버와는 client 가 받은 빈 값을 그대로 돌려주므로 양쪽 모두 비어 같게 비교된다. 서버는 `identity` 전체를 비교하므로 이 필드를 모르는 client 는 생성 시각을 얻는 파일마다 `changed` 로 거절된다. 이 필드는 capability 와 함께 들어와 그런 client 는 없다. 거절 이유는 `directory`·`not_regular`·`not_found`·`permission_denied`·`changed`·`not_attached`·`io` 다.
- **서버**(`src/remote/file_download.rs`): 요청 사이에 상태를 두지 않는다. 요청 연결이 어느 workspace 든 점유하지 않았으면 `not_attached` 다. `stat` 은 파일을 열지 않고 링크를 따라간 메타데이터만 본다. `read` 는 열기 전 메타데이터를 `identity` 와 대조하고, Unix 에서는 `O_NONBLOCK` 으로 열어 FIFO 로 바뀐 경로에서 멈추지 않으며, 열린 파일의 메타데이터를 다시 대조한다. 한 조각은 최대 256 KiB 이고 base64 로도 프레임 상한(`MAX_FRAME_LEN`, 1 MiB)의 절반 아래다. 덜 읽혔거나 읽는 동안 바뀌면 `changed` 다. GUI(`event_handler.rs`)와 헤드리스(`boot/headless_stream.rs`) 서버가 같은 처리부를 쓴다. 점유 확인 뒤의 메타데이터 조회·열기·읽기는 작업 스레드(동시 최대 8개)에서 하고 결과를 그 연결의 binding 으로 보낸다. 응답 없는 마운트에서 읽기가 멈춰도 메인 루프는 멈추지 않는다. 작업 스레드 자리가 없으면 `io` 로 거절한다.
- **client 대기**(`src/remote/file_download/client.rs`): 다운로드마다 한 번에 요청 하나만 보낸다. 메인 루프와 attach 출력 처리가 `pump_file_downloads` 로 세션 상태를 알리고 요청을 보낸다. 다운로드는 시작할 때의 연결 세대(`ConnectionEpoch`)에 묶이며 다른 세대로 온 결과는 버린다. 확인을 기다리는 동안이나 조각 사이를 포함해 세션이 Connected 가 아니게 되거나 세대가 바뀌면 그 다운로드는 실패하고 받은 부분을 지운다. 마지막 조각을 쓰는 동안이나 다 쓴 결과를 거두기 전에 취소하거나 연결이 끊긴 경우도 실패이며, 다 쓴 파일까지 지운다. 결과 프레임이 버려지면(hub `Dropped` → `Desynced`) 그 세대에서 보낸 요청의 답을 기다리던 다운로드가 실패한다. 확인을 기다리거나 다음 조각을 아직 요청하지 않은 다운로드는 잃을 답이 없어 이 알림으로는 끝나지 않는다. 다만 mirror 의 `Desynced` 처리는 곧바로 재동기화(Detach 뒤 재attach)를 시작해 연결 세대를 바꾸므로, 그 다운로드들도 세대 검사로 실패한다. 창이 없는(parked) mirror 는 Detach 를 창이 돌아올 때까지 미루며 그동안은 이어 간다(`src/app/attach/attach_client/output.rs` 의 `begin_resync`). 늦게 온 옛 답은 기다리던 요청이 아니므로 버린다. 요청 하나에 `REPLY_LIMIT`(10 초) 안에 답이 없으면 시간 초과로 실패한다. 크기가 1 MiB 를 넘으면 확인 전까지 `read` 를 보내지 않는다. 취소는 다음 조각을 요청하지 않는 것으로 끝난다. 폴더 만들기, 조각 쓰기, 지우기는 전담 스레드(`crates/tasty-attach-client/src/file_download/disk.rs`)가 하고, 한 조각을 다 쓴 뒤에 다음 조각을 요청한다.
- **무결성 계약**: 내용 해시(SHA 등)는 주고받지 않는다. 서버는 조각마다 `identity`(크기·수정 시각·생성 시각·Unix (device, inode))를 다시 대조하고, client 는 조각의 `offset` 이 받은 길이와 같은지, 끝 표시(`eof`)가 받은 길이가 `stat` 크기에 닿은 때와 일치하는지, 크기를 넘지 않는지, 빈 조각이 끝이 아닌데 오지 않는지 확인하고 어긋나면 프로토콜 실패로 받은 부분을 지운다. 전송 중 바이트 손상은 SSH 전송의 무결성 보호에 맡긴다. 같은 크기·같은 시각으로 내용만 바뀐 파일은 가려내지 못한다.
- **로컬 실행**: 다 받은 파일은 origin 없는 사용자 `DispatchFile` 로 열고 결과 자리를 새 로컬 workspace(`FileResultPlace::NewLocalWorkspace`)로 정한다. 탭을 여는 `open_surface` 핸들러는 받는 동안 활성 workspace 가 무엇으로 바뀌었든 `NewTab` 대신 새 로컬 workspace 를 만드는 `CreateWorkspace` 를 보낸다(`src/file/dispatch.rs` 의 `cannot_open_here`). 탭으로 열면 로컬 임시 경로가 원격으로 forward 되기 때문이다. 받은 파일 전용 분기는 없다. 로컬 파일을 mirror 에 여는 모든 요청이 같은 판정을 쓴다([파일 핸들러의 열 수 없는 자리](../features/file-handler/index.md#열-수-없는-자리)).

## IPC 표면 (`attach.*`)

`src/adapters/ipc/handler/remote/attach.rs`.

| 메서드 | 경로 | 설명 |
|--------|------|------|
| `attach.acquire` / `attach.release` | `stream.open{target}` 핸드셰이크 | 배타 lock 획득/해제 |
| `attach.into_gui` | JSON-RPC | GUI가 접수하면 `run.result`로 연결 결과를 조회한다. 헤드리스는 `-32017`로 거절한다 |
| `attach.list` | JSON-RPC | 현재 점유 목록 조회(read) |
| `workspace.overview` | JSON-RPC | 워크스페이스·서피스와 각 점유(`ws_holder`·`holder`·`granted_seq`)를 한 번의 상태 읽기로 답한다(read). 지원 선언은 system.info 의 `ipc.workspace-overview` 이고, 모르는 구 서버는 `-32601` 로 답한다. attach 제어와 달리 세션 토큰 에이전트는 `workspace.list` 와 같은 `surface.read` 가 필요하다([API 레퍼런스](../reference/api.md#구조--workspace--pane--tab--surface--split--tree)) |
| `attach.force_detach` / `attach.force_detach_workspace` | JSON-RPC | surface·workspace 점유를 강제로 풀고 holder 에 `force_detached` + `Detach` 를 보낸다(위 force-detach 절). CLI `tasty remote detach` |
| `attach.agent_target` | JSON-RPC | `workspace`(숫자 id)·`pane`·`surface_id` 가 mirror 인지와 서버의 원격 자식 지원(`capable`)을 답한다(read). CLI 도 경로 인자를 다루려고 묻는다 |
| `attach.agent_call` / `attach.agent_commit` | JSON-RPC(plugin 전용) | 원격 call 실행과 수신처를 묶은 뒤의 commit(위 원격 자식 에이전트 절). plugin 은 토큰 없이 부른다 |
| `attach.child_notice` / `attach.child_notices` | JSON-RPC | 서버 plugin 이 원격 자식의 결과를 맡기고(plugin 전용) 남은 통지를 조회한다(read) |

**권한**: attach 보안은 **연결 경계(SSH + 127.0.0.1 loopback + 연결 인증)** 가 맡는다. 일반 JSON-RPC 연결은 첫 줄에서 연결 레코드의 토큰을, `stream.open` 은 handshake v2 에서 토큰과 기기 서명을 확인한다([IPC 서버](../architecture/ipc-server.md#연결과-신뢰-범위)). 그 뒤의 자체 권한 레이어는 없다 — 인증을 통과한 caller 는 위 attach 제어를 호출할 수 있다. 호스트가 터널을 직접 여는 `remote.attach` 와 그 거절 조회 `remote.refusals` 도 같다. 권한 토큰을 요구하지 않으며 세션 토큰을 가진 에이전트도 호출할 수 있다. plugin 호스트 호출의 한계는 [원격 attach (IPC — focus 중립)](../features/remote-attach/index.md#원격-attach-ipc--focus-중립)에 있다. 원격 자식의 call·commit·결과 맡기기는 plugin 만 부를 수 있고 권한 토큰 없이 부른다. 남의 점유를 강제로 푸는 `attach.force_detach*` 도 같은 경계를 쓴다(위 force-detach 절). 근거는 [사용자 통제와 데이터 원칙](../principles/control-and-data.md), 주체 계약은 [actors](../concepts/actors.md).

## 커스텀 이벤트 확장 (`StreamControl` 밖 raw JSON `event` 태그)

일반 Control을 해석한 뒤 처리하는 조회·파일 작업의 요청과 회신은 [메시지 계약](stream-protocol.md#조회와-파일-작업)을 따른다.

## 관련

- 결정 근거(원격 대상·로컬 debug 격리): [원격 접속 프로필 + Passkey (remote_tool)](../features/remote-profiles/index.md)
- 동작·점유 규칙·CLI/IPC 사용법: [`features/remote-attach`](../features/remote-attach/index.md)
- 주체(원격 사용자)·점유 모델 개념: [`concepts/actors`](../concepts/actors.md)
- 원격 디렉토리 나열: [원격 attach (Remote attach)](../features/remote-attach/index.md)
- 원격 git 조회(git-viewer): [원격 attach (Remote attach)](../features/remote-attach/index.md)
- SSH 프로필 관리: [`features/ssh-tool`](../features/remote-profiles/index.md)
- 로컬 self attach 격리: [`dev-guide/debug-ipc`](debug-ipc.md)

## Self-attach 거절 검증

GUI가 mirror를 만드는 세 경로는 `attach_client/dispatch.rs::dispatch_attach`를 공유한다.
source는 셋이다. `User`는 원격 연결 팝업, `Ipc`는 IPC `attach.into_gui`, `Endpoint`는 IPC
`remote.attach`와 저장된 원격 행의 연결이다. 세 경로 모두 connector를 한 번 호출한다. 통합시험은 같은 포트에 연결할 때 `run.result`와 `remote.refusals`로 실제 거절을 확인한다. 터널로 중계할 때는 중계 포트용 연결 레코드를 발급하고 `run.result`로 확인한다.

`tests/attach/attach_silent_disconnect.rs`는 점유가 잡히지 않는 관측과 정상 재attach도 유지한다.
6초 관측 창의 RTT 수열·최악·중앙값·2초 이상 표본 수는 진단이며 정확성 단언에 쓰지 않는다.
접수된 뒤 연결이 실패해야 통과한다. headless에서
GUI 큐가 처리되지 않는 현재 동작은 별도 시험 이름으로 검사하므로, 그 통과를 GUI 거절
검증으로 세지 않는다. release의 공통 분기는 유닛시험 대상이며 debug 로그를 요구하는
통합시험은 debug 조합에만 있다. 근거와 대안은 [준비 부족과 제품 결함을 구분한다](self-verification.md#준비-부족과-제품-결함을-구분한다).

서버 로컬 변경의 구조 통지는 GUI·headless 모두 journal publication이 풀리고 원격 응답이 전달된 뒤 보낸다. 셸 종료로 surface가 삭제된 경우에도 다음 client 입력이나 StreamReady를 기다리지 않는다. 아직 원격 Result가 대기 중인 workspace의 Delta는 기존 pending reply 경계에서 보류하며, 성공한 Result 뒤에 전달한다.

journal이 원격 요청을 실제 해소할 때도 anchor 부재 판정은 모든 현재 engine을 대상으로 한다. 어디에도 anchor가 없고 원 holder의 workspace가 남은 경우에만 공통 `no live surface` 사유와 원 structural op 이름을 반환한다. 다른 engine에서 살아 있는 anchor는 `workspace not found`로 거절한다. MoveSurface의 범위 밖 명시 target은 같은 명시 surface 거절 형식을 사용하며 다른 workspace를 변경하지 않는다.

## CLI 출력 종료

`remote attach`, `tool attach`, debug 전용 `debug attach`의 raw 모드는 같은
출력 처리를 사용한다. stdout 쓰기나 flush가 BrokenPipe로 끝나면 세션을 정상 종료한다.
다른 출력 오류는 호출자에게 반환한다. detach 통지 실패나 reader 스레드 패닉은
진단을 남기며 후속 종료 처리를 계속한다. 종료 직전 입력 송신 실패도 기록한다.

Markdown 조회 대기 표시는 plugin의 `user_initiated` 출처를 함께 확인한다. 문서 안 새로고침 버튼은 표시 대상이며, 최초 mirror 원문 설치·변경 신호에 따른 자동 재조회·외부 `markdown.reload`는 표시 대상으로 삼지 않는다. 기존 `agent_origin`의 잘림 알림 정책과는 별도 필드다. 회신 마감이 지나면 그 요청의 대기 표시도 내린다(위 "markdown content 채널").

## HTML entry 전송

연결별 opt-in metadata·분할 전송의 [HTML 전송 계약](html-transfer.md)을 따른다. 전송 capability는 HTML viewer capability와 별개다. Linux·Windows·macOS GUI client는 viewer capability까지 협상한 연결의 파일 entry를 native로 표시한다. 단 Linux에서 네이티브 Wayland로 실행됐으면(`DISPLAY`가 없거나, 있어도 X 서버 시험 연결에 실패해 Wayland로 내려간 경우) WebView 대신 안내를 그린다([표시 경로 안내](../design/systems/linux-display-backend.md#표시-경로-안내)). 구 peer·미지원 client는 placeholder를 유지한다. 같은 root의 하위 파일과 원격 HTTP(S)는 각각의 capability를 협상한 연결에서만 서버를 거쳐 받으며([HTTP bridge](html-http-bridge.md)), 협상하지 않으면 차단한다. client 파일·네트워크로 대체하지 않는다.

capture·Git·markdown의 custom control event 태그 검사는 client wire 파서의 `control_event`가 공유한다. 태그가 없거나 다르면 해당 파서는 인식하지 않은 것으로 처리하고 다음 파서로 넘긴다.

## 자식 그래프와 workflow 조회

여러 응답을 합친 결과가 노드 또는 미러 별칭 상한에 닿으면, 새 항목이 상한을 넘기는 연결에 `limit`을 표시한다. 앞서 받은 노드와 간선은 유지한다.

`ipc.stream.graph-hop`을 지원하는 연결은 기존 Control 스트림에서 프로세스 ID를 교환한다. 아래 방향의 트리 조회는 요청자가 해당 surface를 점유하고 있는지 확인한다. 위 방향은 그 원격 자식의 출처와 holder를 대조하고 연결을 받은 쪽에서 해당 세션의 mirror 번호로 변환한다. attach 점유 자체는 부모 관계를 만들지 않는다.

중계는 요청자에게 짧은 수명의 경로 식별자를 발급한다. 다음 요청 때 같은 연결 세대와 시작 기준의 점유를 다시 확인한다. 연결이 달라졌거나 예상한 프로세스가 응답하지 않으면 결과를 합치지 않는다. 그래프를 연 쪽이 조각과 mirror 별칭을 합친다. 한 조회의 상한은 8홉과 64개 요청이며 한 프레임은 512KiB 이하이다. 연결되지 않은 노드, 구버전, 거절과 시간 초과는 끊긴 구간으로 반환한다.

원격 workflow 조회(`graph_workflow_request`·`graph_workflow_result`)는 `ipc.stream.graph-hop`과 같은 hello·peer를 쓰지만, descriptor에 `ipc.stream.graph-hop.workflow`를 함께 실은 서버에만 보낸다. 공용 graph-hop 버전은 그대로라 이 capability가 없는 이전 서버와도 자식 그래프 조회는 되고, workflow 조회만 `unsupported`로 보인다. 이전 client가 보내는 옛 이름의 조회는 새 서버가 알아보지 못해 버리므로 그 client에서는 응답 없이 `timeout`으로 보인다. 연결은 끊지 않는다. 원격 workflow 조회는 그 호스트의 workspace를 점유한 holder만 사용할 수 있다. 요청에 적은 workspace의 점유를 접수할 때와 결과를 보낼 때 확인한다. 답은 workspace가 아니라 호스트의 workflow 실행에 관한 것이다. 요청의 `scope`가 읽을 것을 정한다. `rows`는 실행마다 목록의 행 하나(`RunRow`)만, `run`은 행과 실행 하나 및 그 task 실행을 싣는다. `run`에 `run_id`가 없으면 holder가 도는 실행, 그다음 최근에 바뀐 실행을 고른다. 행은 holder가 세고, `rows`는 512KiB, `run`은 그 4분의 1을 넘으면 열린 실행과 최근에 바뀐 실행부터 남기고 뺀 수를 `rows_dropped`에 적는다. `scope`가 없는 이전 client의 요청에는 실행 전부와 그 task 실행을 보낸다. 이전 서버는 `scope`를 무시하고 실행 전부를 보내므로, `rows`가 없는 답을 받은 client는 받은 실행으로 행을 센다. 실행을 실을 때 실행의 입력 값·job의 결과·명령의 인자는 뺀다. 실은 실행의 자리가 2048개를 넘으면 `limit`이다. 답이 한 프레임을 넘으면 task 실행의 `output_tail`(`together` 안의 것도)을 직렬화한 크기가 큰 것부터 비우고, 비운 바이트 수를 `output_dropped`에 더한다. 상태·종료 코드·실패 사유와 다른 실행은 그대로 보낸다. 출력을 모두 비워도 넘으면 답 전체가 `limit`이다. 기록과 task 정의 파일은 메인 루프 밖에서 읽고, 다 읽은 스레드가 `StreamWakeGate`로 스트림 회차를 깨워 답을 보낸다. 헤드리스는 스트림 회차에서만 이 조회를 다시 확인하므로 이 깨움이 없으면 다음 프레임이 올 때까지 답하지 않는다. UI는 입력 대기 세션을 현재 mirror 번호에 대응시킨다.

예산 게이트가 미룬 task의 이유와 몫이 잡힌 상대 요청은 그 task 실행의 `budget_wait`에 실린다.

### 한 인스턴스의 두 역할

`RemoteState.host`는 이 장비가 제공하는 화면의 구독, 전달 이력과 전송 큐를 관리한다.
`RemoteState.client`는 이 장비에 표시하는 미러의 연결과 아직 전달하지 않은 요청을 관리한다.
연결을 시작한 쪽과 작업을 제공하는 쪽은 별개다. 미러의 이전 연결을 정리할 때 같은 번호를 쓰는
로컬 작업의 구독과 구조 변경 기록은 유지한다.

### 역방향 워크스페이스와 터미널 제안 수신

GUI는 인증된 링크의 `holder=acceptor` 제안을 받으면 기기 ID를 Tasty 승인 창에 표시한다.
기본 선택은 거절이다. 이 창의 한 번 허용 응답만 현재 요청에 적용한다. 다른 경로에서 승인
레코드를 바꿔도 링크를 허용하지 않는다. 응답 제한은 60초다. 헤드리스에는 수락 콜백이 없다.

승인 후 순서 채널의 첫 Control 프레임에서 workspace 번호를 대조한다. 수신 미러는 기존
워크스페이스를 활성 상태로 두고 열린다. 자동 수락 목록은 제공하지 않는다.

### 호스트 처리 순서

GUI와 헤드리스 모두 `tasty_attach_host::router::apply`에서 끊어진 연결을 먼저 표시하고,
Surface와 Workspace 점유를 처리한 뒤 입력, 구조 변경, mesh와 콘텐츠 요청을 처리한다.
연결 정리 목록은 파일 작업과 에이전트 처리까지 유지한다. 마지막에 해당 점유를 해제한다.
GUI는 열려 있는 창과 보관된 창에서 대상 엔진을 찾는다. 헤드리스는 단일 엔진을 사용한다.

`HostModel`은 대상 소유 여부와 초기 workspace descriptor를 제공한다. 구조 변경은 활성 연결과
준비된 workspace 점유를 통과해야 데스크톱 저장 대기열에 들어간다. `TerminalHost`는 터미널의
세대 조회와 구독, 입력, 크기 변경을 제공한다. workspace 입력은 해당 surface와 workspace의
준비가 모두 끝나고 점유자가 일치해야 한다. 점유만 된 비터미널에 입력을 전달하지 않는다.

### 역방향 워크스페이스 파일 전송

미러가 순서 채널로 일회용 요청 번호(`reverse_bulk`, 128비트)를 보내면 워크스페이스를
제공한 쪽이 부모 링크 아래에 bulk 채널을 연다. 단독 터미널에는 이 경로가 없다.
미러는 요청 번호와 부모의 인증된 grant에 들어 있는 워크스페이스·연결 번호를 대조한다.
대기 기한은 10초다. 취소하거나 부모 링크가 끝나면 대기를 정리한다.
제공 쪽에서 파일 접근 권한을 검사할 때는 그 기기에서 직접 발급한 점유자 번호를 쓴다.

### 점유한 범위의 팝업과 배너

한 화면을 점유하면 제공한 기기에서 그 화면의 팝업과 배너 표시를 보류한다.
워크스페이스를 독점하면 그 안의 패널과 탭도 포함한다. 구조를 공유하는 동안에는
워크스페이스 도구를 유지한다. 다른 화면이나 창 전체에 속한 모달은 그대로 표시한다.

표시를 생략해도 요청의 소유자와 종료 처리는 유지한다. 플러그인이 배너를 닫으면 종료
결과를 한 번 전달하고 다음 배너로 넘어간다. 점유 전에 팝업이 받은 키의 해제도
원래 팝업에 전달한다. 점유가 끝나면 아직 열려 있는 항목만 다시 표시한다.

### 원격 닫기 대기 중의 표시

사용자가 닫은 대상은 응답을 기다리는 동안 요청한 창에서만 숨긴다. 서버의 실제 구조는
응답과 새 트리로 확인한다. 늦게 추가된 자식이나 세대가 바뀐 화면은 원래 요청의 대상이
아니다. 거절되면 서버가 보존한 화면을 다시 표시하되 사용자가 옮긴 포커스를 되돌리지 않는다.
연결이 끝나면 그 연결의 임시 표시는 사라진다. 응답을 받지 못하면 성공으로 판정하지 않는다.

역방향으로 받은 단독 터미널은 제공 측과의 연결이 끊겨도 마지막 자리를 유지한다.
재시도 시간이 0이거나 시간이 지나면 끊긴 상태로 남는다. 이전 연결로 입력을 보내지
않는다. 같은 기기와 인스턴스가 같은 터미널을 다시 제공하면 사용자가 승인한 뒤 그 자리를
사용한다. 사용자가 명시적으로 연결을 해제하면 미러를 없앤다.

### 원본 창의 읽기 전용 보기

점유 중인 터미널·mesh는 원본 창의 로컬 그리기만 생략한다. 화면 보기를 누르면 현재 점유 번호에 한해 본문을 다시 그린다. 탐색기는 입력과 메뉴를 막고, 원문 전달을 지원하는 문서는 네이티브 브라우저를 숨긴 채 기존 파일 미리보기 한도(앞 64 KiB) 안에서 텍스트를 표시한다. 문서 변경 통지·경로 변경·점유 교체 시 이전 조회 결과를 재사용하지 않는다. 브라우저 스크립트나 문서 링크를 실행하지 않는다. HTML처럼 원문 미리보기를 지원하지 않는 웹 화면은 점유 중에 요약만 표시한다. 점유를 해제하면 원래 화면이 돌아온다. 꺼진 자리의 점유는 프로세스를 실행하지 않는다.
