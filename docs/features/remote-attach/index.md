# 원격 attach (Remote attach)

일반 연결·조회·생성 명령은 저장된 `tasty-attach` 프로필 이름을 `--profile`로 받는다. `remote.attach`와 `remote.workspaces` IPC는 `profile`이 필수이고 `ssh` 키가 있으면 연결 전에 `-32602`로 거절한다. `attach.into_gui`와 `--target-port`·`--record`는 debug 빌드에서만 사용한다.

- **Status**: Implemented
- **주체**: 원격 접속 사용자(점유 후 조작) · AI Agent(원격 mirror 를 정당한 행동으로 attach) · 로컬 사용자(GUI force-detach) · AI Agent(IPC·CLI force-detach)
- **설계**: [원격 접속 프로필 + Passkey (remote_tool)](../remote-profiles/index.md) (attach 는 원격 대상 · 로컬 self-attach 는 debug 격리). 보안 위임 근거는 [에이전트 메모리 시스템](../../design/systems/memory.md) (loopback trust boundary). mirror 탭 제목 폴백의 i18n 은 [국제화 (i18n)](../../dev-guide/i18n.md)
- **코드**: `src/core/attach.rs` 및 `crates/tasty-attach-host/src/attach.rs`(`OccupancyRegistry`), `src/remote/server.rs`, `src/app/attach/auto_attach.rs`, `src/adapters/ipc/handler/remote/attach.rs`, `src/app/requests_in/ipc/app_methods/remote.rs`(`remote.workspaces`/`remote.attach`), `crates/tasty-remote/src/browse.rs`(브라우징 코어), CLI `crates/tasty-cli/src/commands/remote.rs`(clap 선언) · `crates/tasty-cli/src/local/{attach,remote_check,remote_workspaces}.rs`(실행)
- **화면**: [아래 절](#화면)

## 원격 플러그인 편집

양쪽 Tasty와 원격 플러그인이 지원하면 mesh 화면의 복사·잘라내기·텍스트 붙여넣기 단축키는 클라이언트의 클립보드를 사용한다. 복사 결과는 요청한 창의 같은 화면에만 표시한다. 복사한 글자는 한 번에 8 MiB까지 전달하고 조각이 빠졌거나 연결이 바뀌면 클립보드를 덮어쓰지 않는다. 입력기 후보창은 받은 프레임의 커서를 따라간다. Linux X11에서는 원격 입력칸의 글자를 조합하다 다른 탭으로 옮기면 조합을 취소하고 후보창을 닫는다.

붙여넣기는 글자와 입력 정보를 함께 인코딩한 크기가 8 MiB까지 가능하다. 1 MiB를 넘는 입력은 양쪽이 [입력 분할](../../dev-guide/attach-behavior.md#mesh-mirror-채널)을 지원할 때만 보낸다. 서버가 지원하지 않거나 전송 한도를 넘으면 그 입력을 건너뛰고 연결을 유지한다.

## 목적

다른 호스트(또는 동일 머신의 다른 인스턴스)의 surface/workspace 를 **점유(occupy)** 해 mirror 로 보고 조작하는 기능. 다른 호스트와의 암호화와 접속 허용은 **SSH 에 위임**한다 — "그 호스트에 SSH 로 들어올 수 있는 사람 = attach 자격"(tmux 모델). 서버는 loopback 에서만 listen 한다. 그 위의 attach 스트림은 tasty 의 프로토콜이며, 연결마다 [연결 레코드](#연결-레코드)의 토큰과 기기 서명을 확인한다. 레코드는 서버를 실행한 사용자만 읽을 수 있어 SSH 로 그 사용자로 들어온 쪽이 토큰을 얻는다. 원격 접속 사용자가 tasty 화면을 mirror 로 보고 조작하는 경로이며(SSH 셸·터널로 CLI·IPC 를 쓰는 것은 에이전트와 같은 조건이다), [actors](../../concepts/actors.md) 의 **점유 모델**이 실제로 구현되는 지점이다.

## 내부 동작 (headless-valid)

### 점유 (Occupation)

attach 의 본질은 **강한(hard) 배타 점유**다 — [Attach 메커니즘](../../dev-guide/attach-behavior.md) 2계층 점유 중 강한 점유 계층의 사례다(약한 점유는 [child-terminal](../child-terminal/index.md)). 개념 정의는 [actors 점유 모델](../../concepts/actors.md#점유-occupation-모델), 여기선 동작:

- **배타 lock**: 한 surface 는 한 client 만 점유한다(`OccupancyRegistry`). 점유는 `stream.open{target}` 핸드셰이크의 `attach.acquire` 로 잡고, 동시 attach 는 holder 정보를 담아 `already_attached` 로 거부. workspace 점유의 holder 가 양보를 밝혔으면 거부하지 않고 자리를 넘긴다(아래).
- <a id="양보-우선"></a>**양보 우선**: client 는 설정 `[remote_attach] yield_first`(설정 창 General › Remote attach, 기본 꺼짐)가 켜져 있으면 workspace attach handshake 에 양보 의사를 싣는다. 값은 다음 연결부터 적용한다. 이 설정은 데스크톱 Tasty의 원격 행(mirror) 연결에 적용되며, CLI의 직접 연결(`tasty remote attach --workspace`)은 양보를 선언하지 않아 다른 요청을 거절하며 자리를 지킨다.
  - **판단은 지금 점유한 쪽의 선언만 본다.** 새로 요청한 쪽의 설정과 요청이 자동인지 수동인지는 보지 않는다. 선언하지 않은 holder(옛 판 포함)는 새 요청을 거절해 자리를 지킨다.
  - 서버는 handshake 와 대상 검사(없는 workspace, mirror, soft 표시, 멤버 surface 의 다른 점유)를 모두 통과한 요청에만 자리를 넘긴다. 목록 조회와 실패한 요청은 점유를 풀지 않는다. 넘길 때는 옛 점유를 풀고 새 점유를 한 번에 잡으며, 옛 holder 에게 사유 `yielded` 의 `force_detached` 를 보낸다. 옛 연결이 늦게 보낸 입력·구조 변경·종료는 새 점유에 닿지 않는다.
  - 넘긴 쪽은 [강제 끊기](#강제-끊기)를 받은 쪽과 같이 멈추고, 명시적 연결로만 다시 붙는다. 통지를 받지 못해 연결 장애로 알고 자동으로 다시 붙으려 하면 서버가 직전 연결 번호로 알아보고 사유 `force_detached` 로 거절한다. 그래서 두 기기가 모두 양보해도 자리는 한 번만 넘어간다. 직전 연결의 번호와 서버의 `instance_id` 는 연결 대상마다 `remote-last-links.toml` 에 저장하므로, 통지를 받지 못한 채 앱을 다시 시작해도 첫 자동 연결이 같은 거절을 받고 멈춘다. 서버는 넘긴 번호를 재시작할 때까지 기억한다. 넘긴 번호가 아무리 많아도 실제로 넘긴 쪽만 거절하고, 일반 장애로 끊긴 다른 연결은 평소처럼 자동으로 다시 붙는다.
  - 자리를 넘긴 뒤 새 요청의 준비가 실패하면 옛 점유로 되돌리지 않는다. workspace 는 점유 없는 상태가 된다.
  - surface 단위 점유, soft 표시, [역점유 요청](#이미-연결한-상대에게-역점유-요청하기)으로 이쪽이 제공한 연결에는 적용하지 않는다.
- **점유 중 격리**: 점유된 surface 의 서버 로컬 입력(GUI 키 / `surface.send`)은 차단되고, **점유 client 입력만** PTY 에 도달한다. 로컬 사용자·AI Agent 는 그 대상에 대해 **readonly** — 내용은 보이되 조작은 막힌다. readonly 는 PTY/TUI 조작(키 입력·마우스 트래킹 보고·휠 스크롤·Ctrl+click 링크 열기)만 차단하는 것이고, **드래그로 텍스트를 선택해 클립보드로 복사하는 tasty 자체 기능은 예외적으로 계속 동작**한다 — PTY 에 아무것도 보내지 않는 순수 로컬 UI 동작이기 때문이다(좌표·복사 텍스트는 실제 렌더되는 mirror 기준). 근거: [Attach 메커니즘](../../dev-guide/attach-behavior.md).
- **점유 중 attention 해제 권한**: 강하게 점유된 surface의 attention은 점유한 클라이언트(holder)만 지울 수 있다. 서버의 로컬 포커스나 알림 패널의 읽음·모두 읽음 처리는 attention을 지우지 못한다. 클라이언트는 `ClientAttentionClear`를 보내며 서버는 holder가 맞는지 확인한 뒤 적용한다.

  서버 알림 패널의 읽음 상태는 이 제한과 별개로 바뀐다. 약한 점유(soft)에는 이 제한이 없으며, 강한 점유가 풀리면 서버 로컬 포커스가 다시 attention을 해제할 수 있어 남은 배지도 정리된다([Surface Highlight (주의 환기)](../surface-highlight/index.md)).

  텍스트 선택과 복사는 점유 중에도 허용한다. 이 동작은 로컬 화면과 클립보드에만 영향을 준다. 반면 attention은 클라이언트에도 전달되는 공유 상태이므로 holder의 확인 없이 지우지 않는다.

- **자동 해제**: client 연결 종료(EOF) 또는 attach heartbeat TTL 만료(FIN/RST 없는 silent disconnect 감지) 시 lock 이 free 로 환원. 점유는 **휘발성** — 서버 재시작 시 전부 free(영속 안 함).
- **실패하는 attach 는 점유를 잡지 않는다**: handshake v2 의 판(`proto`)·토큰·서명·자기 자신 검사를 통과하지 못하면 attach 를 dispatch 하기 **전에** 거절 ACK(사유 포함)로 끊는다 — 성립할 수 없는 세션이 점유만 가져가 정상 attach 를 `already_attached` 로 막는 것을 방지한다. 검증 없이 잡으면, 소켓을 닫지 않는 구버전/hung peer 에서는 EOF 도 안 와 heartbeat 제한 시간까지 그 workspace 가 붙잡힌다. 근거: [Attach 메커니즘](../../dev-guide/attach-behavior.md).
- **mirror 를 다시 mirror 로 붙이지 않는다**: 대상 workspace 나 surface 가 그 인스턴스의 mirror(다른 Tasty 에서 붙여 온 원격 행)면 서버가 점유를 잡기 전에 `workspace attach rejected: mirror_workspace` 로 거절한다(`attach_activation::begin`, GUI·헤드리스 공통). 원격 workspace 목록(`remote.workspaces`, `tasty remote workspaces`)은 각 항목의 `mirror` 로 이를 알려 준다. 원격 연결 팝업은 그 행을 비활성으로 두고 `mirror` 표지와 안내 문구를 보이며, CLI 목록은 그 행 아래에 같은 안내를 한 줄 덧붙인다. 연결 실패 toast 와 자동 재연결도 이 사유를 같은 안내로 보이고, 재연결은 이 사유를 받으면 바로 멈춘다. 체인이 생기면 중간 인스턴스가 끊길 때마다 바깥 mirror 가 연쇄로 흔들리고 점유가 엇갈린다.
- **자기 인스턴스와의 attach**는 handshake가 점유를 얻기 전에 거절한다. 포트 번호나 별도의 `system.info` 요청으로 미리 판정하지 않는다. `attach.into_gui`는 큐에 넣고 발급한 `run`으로 `run.result`를 조회한다. `remote.attach`는 시도 번호를 반환한다. `new_workspace:true`이면 요청 채널의 handshake가 자기 자신을 거절하므로 생성이 실행되지 않는다.
  - **거절 조회**: 엔드포인트를 해석한 뒤에 정해지는 거절 — 저장된 원격 행의 연결 거절과 기존 워크스페이스에 보낸 `remote.attach` 의 거절 — 은 IPC `remote.refusals`(CLI `tasty remote refusals`)로 조회한다. `remote.attach` 응답에 시도 번호 `attempt` 가 있으면 항목의 `attempt` 와 같다. 같은 프로필·원격 workspace 의 저장 행에 합류한 응답(아래 "같은 연결 대상의 `remote.attach`")에는 `attempt` 가 없고 `run` 만 있으므로, 그 요청의 결과는 `run` 으로 확인한다. loopback 프로필로 자기 포트에 건 `remote.attach` 도 접수 뒤 handshake 가 거절하므로 같은 목록에 남는다. 항목은 `attempt` · `row_workspace`(저장된 원격 행의 로컬 workspace, 수동 요청은 `null`) · `remote_workspace` · `port`(직접 포트는 건 포트 — 자기 IPC 포트이거나, 다른 로컬 포트로 이 인스턴스에 닿아 handshake 가 판정한 그 포트. SSH 는 비교할 로컬 포트가 없어 `0`) · `via_ssh`(SSH 경로로 건 연결을 handshake 가 판정했는지) · `reconnect` 이고, 인스턴스가 끝날 때까지 최근 32건을 오래된 것부터 돌려준다. **범위는 자기 포트 거절뿐이다** — 엔드포인트 해석 실패·mirror 실패·성공은 기록하지 않으므로 목록에 없다고 연결에 성공한 것은 아니다. 요청 하나의 최종 결과는 [연결 결과 조회](#연결-결과-조회)의 `run` 으로 확인한다. GUI 팝업의 거절도 이 목록에 없다.
  - <a id="연결-결과-조회"></a>**연결 결과 조회**: `attach.into_gui` 의 `{queued:true}` 와 기존 워크스페이스 `remote.attach` 의 `{attaching:true}` 응답은 `run` 을 싣는다. `run.result {run}` 은 그 시도의 최종 결과를 준다. 공유 run 저장소는 [file-handler](../file-handler/index.md#접수-뒤-최종-결과)와 같다.
    - `succeeded`: mirror 설치 완료. `workspace_id` 에 로컬 mirror 워크스페이스 ID.
    - `failed`: 엔드포인트 해석 실패, 연결 실패, 핸드셰이크 거절(예: `already_attached`), 자기 인스턴스 거절, 연결 대기열 거절(동시 연결 대기 8건 상한 등, "the mirror connection could not be queued: <사유>"), mirror 설치 실패. `result` 에 사유 한 줄.
    - `cancelled`: 같은 대상의 새 시도로 대체("replaced by a newer attach to the same target"), 시작한 창이나 engine 이 사라짐, 행이 닫히거나 사용자가 연결을 끊음, 결과 없이 시도가 사라짐. `result` 에 사유.
    - 같은 대상: 저장된 행의 연결·재연결은 같은 engine·행, 수동 요청은 `attach.into_gui` 의 `port`·`workspace`, 기존 workspace `remote.attach` 의 `profile`·`remote_workspace` 가 같은 것이다. 수동 요청은 엔드포인트를 해석 중이든 연결 중이든 끝나지 않은 이전 요청을 취소하고 새 요청이 결과를 받는다. 두 메서드는 서로 대체하지 않는다.
    - 처음 기록한 결과만 남으므로 대체된 시도의 늦은 결과가 새 시도의 run 을 바꾸지 않는다. `new_workspace:true` 는 생성 결과를 지연 회신하므로 run 을 싣지 않는다. 저장된 행의 자동 연결·재연결은 run 을 만들지 않고 행의 상태 표시를 따른다.
    - GUI 원격 연결 팝업에서 **연결** 이 접수된 뒤 연결·설치에 실패하면 시작한 창에 실패 토스트를 띄운다. 그 창이 닫혔거나 View 가 바뀌었으면 띄우지 않는다([토스트 정책](../../design/systems/toast.md)).
  - **저장된 원격 행의 연결 실패 안내**: [저장된 원격 행](#저장된-원격-행과-mirror-내용)의 첫 연결이 실패하거나, 재연결이 다시 시도해도 같은 결과가 나올 이유(`remote_workspace_missing`·`occupied`·`mirror_workspace`·SSH 너머의 `self_instance`·`incompatible`)로 끝나면 안내를 남긴다. 재연결의 이 실패는 행을 바로 **연결 끊김** 상태로 둔다. 이유는 자기 자신(`self_instance`), 저장된 attach 프로필 없음(`profile_missing`), 연결 지점 준비 실패(`unresolved`), 원격 workspace 없음(`remote_workspace_missing`), 다른 client가 점유 중(`occupied`), 대상이 mirror(`mirror_workspace`), 상대 Tasty와 호환되지 않음(`incompatible`), 원격 워크스페이스 추가 팝업에서 고른 행에서 목록을 연 뒤 프로필의 연결 대상이 다른 Tasty로 바뀜(`target_changed`)이다. 행은 자동으로 다시 연결하지 않고 사용자가 그 행을 다시 활성화할 때 한 번 다시 시도한다. 다른 client 의 점유로 거절된 행은 예외라 명시적 연결로만 다시 시도한다([점유로 거절된 대상](#점유로-거절된-대상)). 그 행을 쓰는 IPC 요청도 한 번 다시 시도한다(아래 "저장된 원격 행을 쓰는 요청"). 원격 workspace 가 없다고 확인된 행(`remote_workspace_missing`)은 예외라 사용자의 다시 활성화도 IPC 요청도 연결을 시도하지 않는다(아래 "다른 곳에서 닫힌 행"). 같은 대상으로 연결에 성공하거나 행이 닫히면 안내가 사라진다. 재연결 중의 엔드포인트 해석 실패는 이유에 따라 다르다. 행의 attach 프로필이 없어진 경우(`profile_missing`)는 안내를 남기고 재연결을 이어 간다. 상대가 레코드 없이 숫자 포트만 게시한 경우(`incompatible`)와 SSH 포트 발견과 터널이 다른 대상에 닿은 경우(대상 불일치, `unresolved`)는 다시 시도해도 같으므로 안내를 남기고 행을 바로 연결 끊김으로 둔다. 연결 지점 준비 실패처럼 일시적일 수 있는 실패는 안내 없이 재연결을 이어 간다.
    - 사이드바의 그 행에 경고 표지(alertTriangle, `attach-refusal-glyph` = accent-warning)가 활성 여부와 관계없이 붙고, 툴팁은 대상과 이유다. 이름 뒤 순서는 move 글리프 · 경고 표지 · 배지 묶음이며 배지가 가장 오른쪽이고 항목 사이는 `space-sm`이다.
    - 안내는 배너를 띄우지 않는다. 행의 연결 팝업이 같은 이유를 문장으로 보인다. 토스트는 띄우지 않고 포커스도 옮기지 않는다.
    - 지금 남은 안내는 `remote.refusals` 응답의 `notices`(`workspace_id` · `kind` · `target`, 워크스페이스 ID 순)로 조회한다.
- <a id="강제-끊기"></a>**force-detach**: 서버 쪽에서 점유를 강제로 끊는다. 로컬 사용자는 GUI로, 에이전트는 IPC·CLI로 끊는다([사용자 통제와 데이터](../../principles/control-and-data.md)). 두 경로는 같은 엔진 함수(`EngineMut::force_detach`·`force_detach_workspace`)를 쓴다. surface 를 지정했어도 그 surface 가 workspace 점유의 멤버면 GUI 테두리 버튼과 IPC 모두 그 workspace 점유 전체를 같은 사유(`force_detach_workspace`)로 푼다. soft 점유는 GUI 테두리 버튼만 지운다.
  끊으면 holder client 에 종료를 통지하고 대상은 **일반 surface/workspace 로 복귀**.
  - IPC: `attach.force_detach {surface_id}` · `attach.force_detach_workspace {workspace_id}`. 응답은 `{force_detached, surface_id|workspace_id, holder, notified}` 이고 점유가 없으면 `force_detached: false` 다. `attach.force_detach` 가 workspace 점유를 풀었으면 `workspace_id` 도 싣는다. `notified: true` 는 통지 프레임을 그 holder 연결의 송신 큐에 넣었다는 뜻이다. 통지는 점유가 준비된 뒤(첫 Control 을 큐에 넣은 뒤)면 `force_detached` Control 이고, 준비 전이면 사유 `force_detached` 의 `attach_error` 다(아래 "연결을 준비하는 동안의 강제 끊기"). 전달 보장은 아니다. 큐에 넣은 통지는 뒤이은 연결 정리가 버리지 않지만, 앞선 프레임이나 통지 자체의 쓰기가 실패하거나 쓰기 기한에 걸리면 통지는 쓰이지 않고 holder 는 일반 끊김으로 본다. `notified: false` 는 세 경우다: 점유가 없었다(`force_detached: false`, 닫을 연결도 없다), 점유는 풀었지만 holder 연결이 이미 없었다, 큐가 차서 통지를 넣지 못했다. 큐가 찬 연결은 서버가 남은 큐를 버리고 닫는다. 다만 writer 가 이미 쓰고 있던 프레임은 그 쓰기가 끝나거나 쓰기 기한에 걸린 뒤에야 닫는다. 통지를 받지 못한 holder 는 연결 끊김처럼 다시 붙을 수 있다. 점유 해제는 되돌리지 않으므로 오류가 아니라 이 필드로 알린다. 서버는 끝내는 프레임(통지·`Detach`)을 끝까지 쓴 연결만 쓰기 쪽을 닫고, 그 밖의 끝(큐 포화·쓰기 실패)은 양쪽을 닫는다. 쓰기 쪽만 닫은 연결은 그 뒤 client 가 보내는 첫 프레임이나 client 의 EOF 에서 읽기를 끝낸다. 쓰기 기한은 읽기 기한과 같은 값이며 소켓 쓰기 호출마다 걸린다. 부분 쓰기가 이어지면 다시 시작하므로 프레임 하나나 연결 정리 전체의 상한은 아니다. 기한을 걸지 못하면 경고만 남기고 기한 없이 쓴다. 헤드리스(release 포함)에서도 같다.
  - CLI: `tasty remote detach --workspace <id> | --surface <id> | --all`. `--all` 은 `attach.list` 를 읽어 점유된 workspace 를 모두 끊은 뒤 남은 surface 점유를 끊고, 호출마다 받은 응답을 `{"workspaces": [...], "surfaces": [...]}` 로 출력한다. 목록을 읽은 뒤 대상이 사라지는 등 한 대상의 호출이 실패하면 그 항목에 대상 ID 와 `error`(`code`·`message`)를 적고 나머지를 계속 끊는다. 하나라도 실패하면 전체 결과를 출력한 뒤 종료 코드 1 로 끝난다. 연결이 끊기면 뒤 대상은 부르지 않는다. 처음 목록을 읽지 못하면 아무것도 끊지 않고 그 오류로 끝난다. workspace 를 끊은 뒤 surface 목록을 다시 읽지 못하면 그 오류를 `list_error` 에 적어 지금까지의 결과와 함께 출력하고 종료 코드 1 로 끝난다.
  - client 판정 순서: 연결의 끝은 사유(연결 끊김 또는 강제 끊김)를 올린 뒤 한 쪽이 한 번 확정하고, 화면 처리는 확정된 끝만 본다. 확정된 사유는 그 뒤에 바뀌지 않는다. client 쓰기 스레드의 송신 실패(로컬 송신 큐 거절 포함)나 Detach 쓰기가 reader 의 통지 처리보다 먼저 일어나면, 쓰기 스레드는 쓰기 쪽을 닫고 reader 가 끝날 때까지 기다린 뒤 끝을 확정한다. 서버는 그 EOF 로 연결을 정리해 소켓을 닫고, reader 는 수신 버퍼에 남은 프레임을 다 읽은 뒤 끝난다. reader 가 아래 안전 상한 전에 끝나면 서버가 닫기 전에 보낸 통지가 연결 끊김보다 먼저 반영된다. 서버가 아무것도 보내지 않으면 reader 는 소켓의 읽기 기한(heartbeat timeout)에서 끝난다. 상대가 이쪽 EOF 를 처리하지 않고 Ping·데이터를 계속 보내면 reader 가 끝나지 않으므로, 기다림에는 읽기 기한과 같은 안전 상한을 두고 그 뒤에는 통지 여부와 상관없이 연결 끊김으로 확정한다. 상한은 상대가 계속 보내는지를 보지 않으므로 수신 처리나 reader 실행이 늦어 상한이 먼저 지나도 끊김이 먼저 확정될 수 있고, 그 뒤에 온 통지는 반영되지 않는다. reader 가 panic 으로 끝나도 끝 표지가 서고 끝이 확정돼 쓰기 스레드는 상한을 기다리지 않는다. 그래서 송신 큐 거절이나 치명적 ID 실패 뒤 재연결 중 진입은 확정까지 늦어진다. 보통은 서버 EOF 를 받는 수 ms 이고, 서버가 응답하지 않을 때의 상한은 설정된 기한에서 나온 추정으로 약 `2 × heartbeat timeout + 100ms` 다. "재연결 중" 표시와 송신 중단은 바로 바뀐다.
  - 통지 판정: Control 을 JSON 으로 읽어 `event` 가 `force_detached` 일 때만 통지로 본다. 다른 Control 의 값에 같은 문자열이 있어도(예: 파일 이름) 통지가 아니다.
  - 혼합 버전(사유 `workspace_gone`): 서버와 client 를 함께 갱신해야 한다. 사유 `workspace_gone` 을 도입하기 전 서버는 점유한 workspace 가 사라진 정리에도 사유 `force_detach_workspace` 를 보내므로, 새 client 는 그 정리를 최종 강제 끊기로 보고 저장 행을 다시 붙이지 않는다. 스트림 프로토콜 버전으로 구분하지 않는다.
  - 강제 끊기 통지(`force_detached`)를 받은 client 는 재연결하지 않는다. 저장된 원격 행은 사용자가 끊은 행처럼 **연결 끊김** 상태로 남고, 팝업·메뉴의 연결이나 `tasty remote connect` 같은 명시적 연결로만 다시 붙는다. 이 표지는 행의 연결 대상(attach 프로필 이름과 원격 workspace id)으로 `remote-force-detached.toml` 에 저장되므로 client 를 다시 시작해도 그 행은 자동으로 붙지 않는다. 사용자가 직접 다시 attach 하면(연결 버튼·메뉴·`tasty remote connect`·원격 팝업의 연결 등 명시적 연결) 표지를 지우고, 그 뒤의 끊김은 평소 자동 재연결 규칙을 따른다. 자동 연결(행을 다시 열기, 행 재활성화, 부팅 복원, 포커스로 보이게 된 행, 그 행을 쓰는 요청, 같은 대상의 `remote.attach`, 재연결 구간의 자동 재시도)은 바로 시도하더라도 사용자가 직접 요청한 연결이 아니다. 이 연결들은 저장된 표지를 직접 읽어 재시작 직후에도 그 행을 붙이지 않고 표지도 지우지 않는다. 같은 연결 대상의 다른 행이 재연결 구간에 있었으면 그 행도 시도를 거두고 연결 끊김으로 멈춘다. 그 행이 이미 시작한 자동 시도(세션 없는 첫 연결 포함)의 결과가 표지가 저장된 뒤 도착해도 연결을 시작하거나 설치하지 않고 버린다. 명시적 연결과 원격 팝업으로 시작한 시도는 사용자가 고른 연결이라 그대로 붙는다. 진행 중인 자동 시도에 명시적 연결이 합류하면 그 시도도 사용자가 고른 연결이 되어, 재연결 구간의 자동 재시도 판정이 거두지 않고 결과도 버리지 않는다. 이렇게 남은 시도가 표지가 저장된 뒤에 붙어도 표지와 사용자가 끊은 행 표시는 지워지지 않는다. 표지를 지우는 것은 연결을 시작하는 명시적 연결과 그 대상의 마지막 행을 닫는 것이다. 이미 연결된 행에 보낸 `tasty remote connect` 는 연결을 시작하지 않으므로 표지를 지우지 않는다. 그래서 표지 아래에서 붙은 행이 다음에 평범하게 끊기거나 서버가 프레임 손실을 알려도 자동으로 다시 붙지 않고, 다시 명시적으로 연결해야 붙는다. 프레임 손실 때도 다시 받는 중이라는 안내 토스트(`attach.toast.mirror_desynced`)는 띄우지 않는다. 그 행은 연결 끊김 표시로 남는다. 같은 연결 대상의 다른 행은 표지가 선 순간부터(재시작 뒤에는 기동 때부터) 이 실행 동안 계속 막힌다. 한 행을 명시적으로 연결하면 그 행만 풀리고, 같은 대상의 다른 행과 나중에 추가되거나 늦게 보이게 된 행은 막힌 채로 남는다. 새로 강제로 끊기면 풀린 행도 다시 막힌다. 강제 끊김은 출력 회차의 시작(관측)에서 표지로 기록되고, 같은 회차의 설치 판정과 끊김 처리는 모두 이 기록을 본다. 회차가 관측한 뒤에 처리된 강제 끊김은 다음 회차에 기록되므로, 그 회차에 설치된 시도는 강제 끊김보다 먼저 붙은 연결과 같다. 회차 밖에서 도착한 endpoint 결과는 저장된 표지만 보므로, 아직 기록되지 않은 끊김 뒤에는 그 시도가 서버 handshake 를 시작할 수 있고 다음 회차의 설치 판정이 버린다. 준비된 연결이 설치되기 전에 강제로 끊겼고 그 끊김이 출력 회차의 관측 때 이미 확정돼 있으면 그 연결은 설치하지 않는다. 그 연결을 기다리던 `tasty remote connect`·`remote.attach` 의 run 과 그 행에 합류한 run 은 바로 실패로 끝난다. 저장 행의 연결이면 결과 문장은 그 행을 쓰는 요청의 `server_detached` 거절과 같은 `the remote Tasty force-detached this remote workspace; connect it with remote.connect (tasty remote connect --workspace <id>) or from the remote workspace row` 이고, 저장 행이 아닌 연결이면 `the remote workspace was force-detached before the connection was installed` 다. 그 연결이 원격 팝업에서 연 것이면 새 행은 만들지 않고 연결 실패 토스트(`attach.toast.mirror_connect_failed`)에 강제 끊김 사유(`cli.attach.force_detached`)를 붙여 띄운다. 관측 뒤에 확정된 끊김은 이 판정에 들지 않는다. 그 연결은 같은 회차에 평소 설치 판정을 그대로 받아, 설치되거나 버려지거나 실패로 끝나거나 다음 회차로 미뤄진다. 평소 설치 판정이 미룬 시도는 유효한 동안 남고, 강제 끊김이 확정되고 그 연결의 준비 결과가 거둬진 뒤의 관측에서 위의 설치 전 실패로 끝난다. 시도가 그 전에 취소되거나 버려지거나 실패로 끝나지 않으면, 준비 결과가 아직 거둬지지 않은 회차는 다시 미룬다. 실제로 설치된 경우에만 run 이 성공으로 끝나고, 다음 회차에 그 행이 강제 끊김으로 멈추며 표지를 남긴다. 저장 행이 없는 수동 요청은 표지를 남기지 않는다. 연결 끊김으로 멈추기로 정한 행이 같은 회차에 아직 적용하지 못한 원격 변경(ID 예약을 기다리는 변경) 때문에 멈춤을 다음 회차로 미룬 사이에 사용자가 그 행을 명시적으로 연결하면(`tasty remote connect`, 원격 팝업의 연결 넘기기 등), 멈춤을 적용해 옛 연결을 정리한 뒤 그 연결이 이어진다. 이미 그 연결이 진행 중이면 그대로 두고, 아니면 새 재연결 구간으로 바로 시작한다. 그 행을 기다리던 run 은 이 연결의 결과로 끝난다. 같은 회차에 서버 닫기 성공 회신이 오면 서버 닫기로 정리되고 연결은 시작하지 않는다. 멈춤 전에 그 연결이 재연결 시간을 다 쓰거나 사용자가 다시 끊으면 새 연결을 시작하지 않는다. 재동기화 중에 강제로 끊긴 행(옛 연결의 통지든 새 연결이든)도 표지를 남기고 연결 끊김으로 멈춘다. 예외가 하나 있다. 같은 묶음에 서버 닫기 성공 회신과 강제 끊김 통지가 함께 온 행(이전 서버의 드문 경우)은 표지가 먼저 기록된 뒤 서버 닫기로 정리되므로, 같은 대상의 자동 시도가 버려지고 표지가 남을 수 있다. 같은 대상의 다른 행이 남아 있으면 그 행을 명시적으로 연결해야 풀린다. 그 행을 이쪽에서 닫으면 표지도 함께 지운다. 그 행을 쓰는 요청과 같은 대상의 `remote.attach` 는 사용자가 끊은 행(`user_disconnected`)과 다른 사유 `server_detached` 로 거절된다. 원격이 끊은 행과 그 표지로 막힌 같은 대상의 다른 행이 모두 이 사유다. 연결 팝업도 이 두 행을 사용자가 끊은 행과 다른 문구로 보인다(아래 "저장된 원격 행의 표시"). 저장 행이 강제로 끊겨도 연결 끊김 토스트(`attach.toast.mirror_disconnected`)는 띄우지 않고 행 표지와 연결 팝업이 사유를 보인다. 저장되지 않은 mirror 는 지금처럼 그 끊김 토스트를 띄운다. 다른 토스트는 이 규칙 밖이다. 예를 들어 서버 닫기 회신을 기다리던 저장 행이 강제로 끊기면 닫기 결과를 모른다는 토스트(`attach.toast.workspace_close_unknown`)는 그대로 뜬다. `force-detached by server`(`cli.attach.force_detached`) 문구는 CLI attach 의 출력과, 위에서 말한 원격 팝업 연결이 설치 전에 강제로 끊겼을 때 연결 실패 토스트의 사유로만 나온다. 저장 행이나 이미 붙은 mirror 가 강제로 끊길 때는 GUI 에 나오지 않는다(`row_disconnect_app_tests.rs` 의 `a_force_detached_saved_row_skips_the_toast_cleanup_path`. 시험 장치에 창 화면이 없어 토스트를 직접 보지 않는다. 행의 engine 을 park 해 저장 행은 세션·형상이 남고, 같은 engine 의 저장되지 않은 mirror 는 끊김 토스트를 싣는 정리 경로가 세션과 workspace 를 지우는지로 잰다. 토스트를 쌓는 창 쪽 분기는 재지 않는다). 점유한 workspace 가 서버에서 사라져 보내는 정리 통지(사유 `workspace_gone`)는 결정이 아니라 예외다(아래 "역반영 대신 강제 detach").
  - 연결을 준비하는 동안의 강제 끊기: 서버는 점유를 잡은 뒤 터미널이 준비되어야 첫 Control(`attached_workspace`·`attached`)을 보낸다. 그 사이에 점유를 강제로 끊으면 `force_detached` 대신 사유 `force_detached` 를 실은 `attach_error` 와 `Detach` 를 보낸다(`notified` 의 뜻은 같다). 서버는 이 거절을 `force_detached` 통지처럼 연결을 끝내는 프레임으로 쓴다. 그 사이에 점유한 workspace 를 잃어 서버가 점유를 정리하면(`detach_missing_workspace`) 사유는 `workspace_not_found` 다. 준비 회차가 점유는 그대로인데 workspace 가 없다는 것을 먼저 발견해도 같은 사유로 거절한다. workspace 는 있지만 구성원이 바뀌었으면 `target_changed` 다. GUI·CLI client 는 사유 `force_detached` 의 거절을 연결된 뒤의 강제 끊기와 같이 다룬다. GUI 는 다시 시도하지 않고, 저장 행의 시도면 그 연결 대상에 강제 끊김 표지를 남긴다. 그 시도의 run 과 그 행에 합류한 run 은 저장 행이면 `server_detached` 문장으로, 행이 없는 연결이면 설치 전 강제 끊김 문장으로 끝난다. 토스트는 사용자가 그 창에서 연 연결, 곧 원격 연결 팝업에서 시작한 시도와 연결된 원격에서 새로 만든 workspace 를 열며 붙는 시도이고, 시작한 창과 그 화면이 그대로일 때만 띄운다(저장 행의 연결 버튼은 띄우지 않는다). GUI 는 이 거절을 오류 문구가 아니라 첫 Control 에서 읽은 거절로만 알아본다. CLI 는 `cli.attach.force_detached` 문구로 끝난다. 이 사유를 모르는 이전 client 는 일반 거절로 다룬다(GUI 첫 연결은 연결 실패 안내, 재연결은 백오프로 다시 시도). 이전 서버는 이때 첫 Control 로 `force_detached` 를 보내는데, client 는 이것도 같은 거절로 읽는다.
  GUI 진입점은 **둘**이다 — 점유된 surface 우상단의 강제 끊기 버튼(그 워크스페이스가 활성일 때만 그려진다)과, 사이드바 워크스페이스 행 우클릭의 **강제 끊기** 항목. 메뉴 항목은 로컬 workspace 행에만 있고 점유가 없으면 꺼진 채 남는다. 저장된 원격 행과 에이전트 mirror 는 다른 client 가 점유할 수 없어(위 "mirror 를 다시 mirror 로 붙이지 않는다") 항목이 없다. 구성은 `force_detach_items`(`src/view/main/redraw.rs`)가 정한다.
  뒤엣것은 점유 중일 때만 나타나고(사이드바의 점유 표시와 같은 조건 `workspace_holder(ws.id).is_some()`), 즉시 끊지 않고 화면 중앙의 확인 팝업을 한 번 거친다 — 원격 세션을 끊는 비가역 행동이고 우클릭은 오조작이 쉬운 자리이기 때문이다.
  그 팝업은 window scope 라 **대상 워크스페이스로 전환하지 않아도** 보인다.
  확인 팝업 본문은 대상 이름과 결과만 적고 점유자를 식별자로 적지 않는다 — 서버는 transport 를 모르고 숫자 client id 만 들고 있다.
  surface 단위 lock(`--surface`)은 사이드바에 표시되지 않으므로 이 경로로 풀 수 없다(그 워크스페이스로 전환해 surface 버튼을 쓴다).

### 조작 접수와 응답 대기

사용자가 이미 attach된 작업영역에서 새 탭·surface 분할·pane 분할을 요청하면 다음
프레임에 일반 탭·분할 자리를 먼저 표시한다. 아직 확정되지 않은 자리는 창의 임시
레이아웃이며 서버 구조나 저장 기록, PTY·플러그인 자원을 만들지 않는다. 스피너만 디자인의
200ms 지연 뒤 나타난다. 대상 탭과 사이드바 행에도 같은 대기 상태가 표시된다.

스피너는 탭의 종류 아이콘 칸, 사이드바 카드의 점 칸, surface의
오른쪽 아래 받침에만 그린다. 탭 제목·워크스페이스 이름·상태 표지는 바꾸지 않는다. 전환
키캡이 보이는 동안에는 키캡이 스피너 위에 놓인다. 사이드바 카드의 받침은 사이드바 배경 위에
그 행의 현재 채움(활성·hover)을 겹친 색이다. 비활성 카드의 hover 채움도 받침에 들어가고 스피너와 키캡은
그 위에 그린다. 스피너 자체에는 툴팁이 없다. 로딩 중인 탭·사이드바 카드에 포인터를
올리면 이름 아래 muted 둘째 줄로 `loading.remote_attach`("Attaching…")를 보인다.

대기 중인 새 영역은 입력을 받지 않는다. 키·붙여넣기·마우스·IME 입력을 이전 터미널로
보내거나 나중에 재생하지 않는다. 기존 영역은 계속 사용할 수 있다. 새 영역을 닫기·이름
변경·이동·추가 분할하는 명령은 제공하지 않으며, 확정된 같은 pane에 새 탭을 연속으로
추가할 수 있다. 실패하면 해당 임시 영역만 사라진다. 요청 후 다른 탭·pane·workspace로
이동했으면 늦은 성공이 선택을 되돌리지 않는다. 에이전트 요청은 선행 배치와 선택 이동을
만들지 않는다.

닫기·탭 이동·복원·변환, 사용자 조회, 지원되는 크기·일반 입력 확인이 지연되면 우측 상단에
작은 응답 대기 표시가 나온다. 미해결 건수와 가장 오래된 요청의 경과 시간을 보여 주며,
클릭·키보드 포커스를 가져가지 않는다. 표시 위의 클릭·끌기·휠은 아래 터미널로 가고, 포인터를
올리면 표시 아래 툴팁에 요청 종류별 상세 줄이 나온다. 툴팁은 공유 Tooltip이며, 버블은 포인터를 받지 않아 아래 위젯이 hover·클릭을 받는다.
창 오른쪽 위 안내 열에 복원 안내가 있으면 표시는 그 아래 `notice-column-gap` 간격에 놓인다. 안내가 작업 영역 아래 끝까지 차면 표시는 안내 위로 올라오지 않고 작업 영역 경계에서 잘린다. 기본 표시 지연은 디자인 토큰 200ms이고, 초는
내림한다. 구조 요청은 성공 응답만으로 끝나지 않고 해당 구조가 실제 적용될 때 끝난다.
서로 합쳐진 결과의 생성 대상을 구별할 수 없으면 확정 구조를 먼저 보여 주고 임의의 새
surface로 선택을 옮기지 않는다.

일반 입력 확인은 원격 Tasty 메인 루프가 앞선 입력을 처리 경계로 전달했음을 뜻한다.
셸의 입력 소비·명령 완료·화면 출력 확인은 아니다. 따라서 조용한 셸이나 오래 실행하는
명령 자체는 대기 표시의 근거가 아니다. 구 서버가 입력 확인 기능을 알리지 않으면 기존
attach 입력을 유지하며 지원하지 않는 ACK를 기다리지 않는다. 내부 원격 홈 조회도
사용자 대기로 세지 않는다. 단절은 기존 재연결 안내로 처리하며 지연만으로 재전송하지 않는다.

원격 프로그램이 OSC 52로 클립보드 쓰기를 보내면 client는 같은 응답 대기 표시에 복사 대기를 지연 없이
보여 준다. 다른 대기와 섞이면 표시는 응답 대기 문구를 쓰고 건수와 가장 오래된 시간에 복사도 들어가며,
복사는 상세 줄 한 줄로 나온다. 탭·LNB 로딩 표시에는 넣지 않는다. 쓰기가 끝나면 기존 성공·실패 토스트로 결과를 한 번 알린다.
짧은 쓰기는 표시가 보이기 전에 끝날 수 있다. 접수·실패·토스트 범위의 정확한 조건은
[attach 동작](../../dev-guide/attach-behavior.md#raw-출력-효과의-처리자)의 정본 표에 있다.

native WebView는 대기 표시를 위해 숨기거나 크기를 줄이지 않는다. 네이티브 콘텐츠 위의
별도 overlay 층이 없는 경우 생성 중 표지는 탭과 LNB에서 유지한다.

### surface 단위 vs workspace 단위

- **surface attach**: 단일 터미널 surface 를 mirror. 한 연결 = 한 터미널.
- **workspace attach**: 분할 방향과 비율을 포함한 전체 트리를 mirror로 구성한다.
  멤버 터미널도 모두 surface lock에 등록하므로 하나라도 다른 client가 점유 중이면
  workspace attach를 거절한다. kind별 콘텐츠 지원은 아래와 같다.

| kind | mirror 동작 | 제한 |
|---|---|---|
| terminal | 화면 스냅샷과 이후 출력 전달 | 입력은 점유 client만 보낸다 |
| egui-mesh(번들 image와 커스텀 plugin의 egui-mesh kind) | mesh 프레임 전달 | 입력은 구독한 점유 client만 보낸다. 서버의 plugin과 client의 mesh 형식 판이 같아야 보인다(아래 mesh 문단) |
| markdown | 원문을 받아 client의 markdown plugin이 자체 테마·설정으로 렌더 | 원격 상대경로 이미지·링크는 client에 파일이 없어 깨질 수 있다. 주소창에 원격 경로를 넣으면 같은 surface가 그 원격 파일로 바뀌며, 원격에 파일이 없으면 원격이 거절하고 주소창에 실패가 보인다. 최근 목록은 로컬 문서에만 있다 |
| explorer | 원격 폴더의 목록·즐겨찾기를 읽고 지원하는 파일을 원격으로 연다 | 즐겨찾기 변경은 서버의 지원과 워크스페이스 점유가 필요하다 |
| html | Linux X11·Windows·macOS GUI에서 파일 entry를, Linux X11·Windows·macOS 26 이상 GUI에서 원격 HTTP(S)를 native WebView로 표시 | 양쪽 협상과 client HTML plugin이 필요하다. 파일은 같은 root GET, HTTP(S)는 원격 호스트에서 요청한다. native Wayland·macOS 11–25 client는 HTTP(S)를 알리지 않으며 client network fallback은 없다. macOS는 원격 loopback 주소를 별칭으로 열어 페이지의 `location.host`가 다르다 |
| 나머지 | placeholder | 콘텐츠 mirror 미지원 |

HTTP(S) 서버 전송은 GUI·headless 공통이다. Linux client는 실제 Xlib 창과 X11 GDK backend 준비를 확인한 뒤, Windows client는 GUI 창에서 HTTP·HTTPS·Reload를 선언한다. 전송 지원만으로 native viewer를 켜지 않는다. 요청은 원격 호스트의 서비스 상태를 바꿀 수 있으며 client의 HTML 설정·문서별 동의·기존 수신 한도는 그대로 적용한다.

HTML에는 별도로 협상하는 [파일 전송 기반](../../dev-guide/html-transfer.md)이 있다.
GUI·headless 서버의 최신 요청 source를 조회하고, 크기 확인 뒤 bounded chunk로 원문을
받을 수 있다. 전송 capability만으로 viewer를 켜지 않으며 별도 entry viewer 협상 뒤 HTML role을 보낸다. 구 peer는 placeholder를 유지한다. 크기 질문·스크립트·Reload·연결 수명은 [HTML surface](../../surfaces/html/index.md#원격-전송-기반)를 따른다.

**mesh**는 GUI·headless 서버 모두에서 프레임을 전달한다. GUI 서버에서는 로컬 redraw가
만든 프레임을 중계하며 별도의 렌더 치수를 결정하지 않는다.
[mesh mirror 채널](../../dev-guide/attach-behavior.md#mesh-mirror-채널)을 참고한다.
서버는 plugin이 만든 프레임의 mesh 형식 판을 바꾸지 않는다. 자기 판의 큰 프레임에서는 클립 바깥
삼각형을 걸러 바이트를 줄일 수 있지만(`tasty_plugin_protocol::mesh_clip::compact_paint`), 판이 다른
프레임은 손대지 않고 그대로 전달한다. client는 로컬 plugin의 프레임과 같은 디코더로 읽는다. 디코더는 자기 [mesh 형식 판](../../dev-guide/egui-mesh-channel.md)과
다른 프레임을 받지 않으므로, 서버의 plugin과 client의 판이 다르면 그 mirror pane은 내용 없이 빈 채로
남는다. 화면에 오류 표시는 없고 client 로그에 `egui-mesh prepare: decode failed` 경고만 남는다.
이 판은 egui 0.37로 옮긴 버전에서 1에서 2로 올랐다. 그 버전부터의 Tasty와 그 전의 Tasty를 서버와
client로 섞으면 어느 쪽이 서버든 egui-mesh surface가 보이지 않는다. 터미널·markdown·explorer·html
mirror는 이 형식을 쓰지 않아 그대로 동작한다.

**explorer**는 활성 탭의 root만 처음 전달하고, 이후 필요한 경로를 client가 조회한다.
`ExplorerViewStore`가 surface별 요청과 캐시를 관리한다. 파일 피커와 같은 인가 규칙을
사용한다. 새 폴더·새 파일·이름 변경·휴지통·같은 연결 안의 붙여넣기·끌기는 server 가
원격 쓰기 capability 를 알린 연결에서만 server 에 요청해 실행한다. 받지 않는 server 의 쓰기 행과 시스템에서
열기·파일 관리자에서 보기·새 탭은 메뉴에서 이유와 함께 끄고, 즐겨찾기 변경은 해당 기능을 지원하는 서버에 요청한다([탐색기의 원격 파일 변경](../../surfaces/explorer/index.md#mirrorattach-explorer-의-파일-변경)).
파일 더블클릭은 client가 파일 이름만으로 식별하고, `open_surface` 핸들러 중 client에서 콘텐츠를
mirror하는 kind만 원격 새 탭으로 forward한다. 1순위 핸들러가 그런 kind가 아니면 원격에 열 수 있는
핸들러만 담은 핸들러 picker를 띄운다. 사용자 origin이라 client가 새 탭을
선택한다. 원격(서버)은 자기 선택을 유지한다. 원격에 그 kind가 없어 실패하면 아래 실패 회신 규칙대로 toast가 뜬다. 그 밖의 형식은
아래 "다운로드 후 실행" 대화상자로 묻는다([파일 핸들러](../file-handler/index.md)).
mirror 터미널의 파일 경로 링크를 수식키로 클릭해도 같은 판정을 거친다. 링크 우클릭의 "연결 동작"은 자동 실행 없이 원격에 열 수 있는 핸들러만 담은 picker를 열고, 그런 핸들러가 없으면 같은 안내로 끝난다. 파일 선택 창의 원격 경로는 이 경로를 쓰지 않는다.
headless 서버도 같다. attach 요청이 오면 서버가 plugin을 시작해 markdown kind를 등록하고,
그 뒤의 더블클릭은 서버에 markdown 탭을 만들어 client가 원문을 받는다. 등록이 끝나기 전에 도착한
요청은 원격에 kind가 없는 경우와 같이 아래 실패 회신 규칙을 따른다.

**markdown**은 핸드셰이크에서 원격 경로와 탭 제목을 받고 필요한 때 원문을 요청한다.
대상은 kind 이름이 아니라 소유 plugin이 `mirror_content`를 선언한 kind다(지금은 번들 markdown).
client는 서버가 알린 kind와 같은 이름의 kind가 같은 능력을 선언했을 때 그 kind로 만든다.
client에 그 kind가 아직 등록되지 않았으면 placeholder를 유지하다 등록 후 채운다.
전송 형태로 700 KiB를 넘으면 잘린 원문과 잘림 표시를 보낸다. JSON 이스케이프가 필요한
따옴표·개행도 이 크기에 포함된다. 서버에서 큰 파일 열기 확인을 기다리는 중이어도 이 채널은
상한 내에서 읽는다. 그 확인은 렌더링 여부에 관한 것이며 파일 읽기 권한 검사는 아니다.
연결이 끊기면 끊김 화면을 표시하고, 재연결 후 원문을 표시할 수 없는 문서는 다시 요청한다.
이미 원문을 표시 중인 문서는 원격 변경 신호를 받아도 자동으로 다시 읽지 않는다.

미지원 kind는 기술적 제한이며 보안을 위해 제외한 것은 아니다. 콘텐츠 접근의 신뢰 경계는
[SSH와 loopback](../../design/systems/memory.md)이다. 자세한 범위는
[attach IPC](../../dev-guide/attach-behavior.md#ipc-표면-attach)와
[호스트 호출 계약](../../dev-guide/plugin-permissions.md)을 따른다.

### 화면 동기화

attach 성립 직후 서버가 현재 화면을 **1회 스냅샷**으로 push 하고, 이후 변화는 delta 로 흐른다. client 는 PTY 없는 mirror 터미널에 바이트를 전달해 같은 grid 를 재구성한다. 프로토콜·mux 상세는 → [dev-guide/attach-behavior](../../dev-guide/attach-behavior.md).

workspace mirror 의 **탭 제목**은 스냅샷 pane JSON 의 tab `name`(원격 `Pane::to_attach_json` 이 `Tab::display_name()` 으로 항상 채운다)을 그대로 쓴다. `name` 이 빠진 비정상 스냅샷이거나 트리가 비어 placeholder tab/pane 을 합성할 때만 로컬 번역값 `attach.tab_title_fallback` 을 제목으로 쓴다 — 방어 폴백이지만 사용자 표면이라 하드코딩하지 않는다([국제화 (i18n)](../../dev-guide/i18n.md)).

**그리드 크기는 client 가 구동(client-driven)** — mirror 의 cols×rows 는 그것을 띄운 **로컬 pane 크기**를 따르고, 원격 PTY 를 그 크기로 reflow 시킨다(docs/features/remote-attach/index.md). "remote authoritative" 는 메커니즘으로만 남는다: 원격 PTY 가 실제 크기의 실제 상태의 기준이라 콘텐츠 래핑(reflow)을 담당하고, 그 확정 크기를 client 에 되돌린다. client가 크기를 요청하고 원격이 확정된 크기를 회신한다. 구현:

- mirror 는 detached 터미널(PTY 없음)이라 로컬 레이아웃 리사이즈 스윕(`MainViewState::resize_all`)이 detached 터미널을 로컬에 직접 적용하지 않고, 목표 grid 를 forward 큐에 넣는다. 화면에 보이는 mirror 만 넣는다. 다른 탭·workspace 에 숨은 mirror 는 목표만 기록했다가 보이게 될 때 한 번 요청한다([그릴 때 적용](../../design/policies/render-on-draw.md#적용-사례-숨은-터미널의-창-크기)). `about_to_wait` 에서 **`StreamControl::ClientResize`**(client→server) 로 원격에 요청한다.
- 서버가 그 surface 의 **실제 원격 PTY 를 요청 크기로 resize**(reflow)한다(holder 만 구동 가능 — 배타 점유라 구동자는 항상 유일). 서버가 **GUI 인스턴스**(창 보유)면 그 host 창의 레이아웃 sweep(`MainViewState::resize_all`)이 **hard-점유 surface 를 skip**(`is_hard_occupied`)해 자기 창 grid 로 되돌리지 않는다 — skip 이 없으면 host 창이 client-driven grid 를 덮어써 mirror 가 host 창 크기에 고정된다(레터박스). headless 서버는 창이 없어 무해하지만 GUI-hosted 서버엔 필수. detach 뒤에는 서버 창에서 그 터미널이 보일 때 서버 레이아웃 크기로 돌아간다. 서버 창에서 숨은 workspace 였다면 보이게 될 때까지 client 크기를 유지한다.
- 원격 grid 가 실제로 바뀌면 서버가 기존 **`Control` 프레임(`StreamControl::Resize`, server→client)** 으로 확정 cols/rows 를 통지하고, client 가 그 echo 로만 mirror 를 리사이즈한다. → 로컬을 낙관적으로 먼저 바꾸지 않아(원격 reflow 전 잘못된 grid 재생 방지) desync 가 없다.
- 서버는 모든 크기 요청에 응답한다. 이미 같은 크기면 현재 크기의 `Resize` 를, 점유자가 아니거나 대상이 terminal 이 아니면 `ResizeRejected` 를 보낸다. client 는 응답을 5 초 기다리고, 응답이 없거나 거절되면 같은 요청을 한 번 다시 보낸다. 다만 마감 때 그 mirror 가 숨어 있거나 요청 크기가 지금 레이아웃 목표와 다르면 다시 보내지도 실패로 보지도 않고, 보이게 될 때 그때 목표로 새로 요청한다. 그래도 실패하면 그 mirror 워크스페이스 위에 크기 동기화 실패 배너를 띄운다. 배너는 실패한 탭 이름을 보이고(같은 이름이 여럿이면 한 번만 보이고 ` ×k` 로 수를 붙인다), **다시 시도**(여럿이면 **모두 다시 시도**)는 같은 요청을 한 번 더 보내며, × 는 배너만 닫는다. 늦게라도 그 크기가 확정되면 배너는 저절로 사라진다. 응답을 보장하지 않는 구버전 서버에 연결하면 기다리지 않는다. 상세는 [크기 요청의 응답과 재시도](../../dev-guide/attach-behavior.md#크기-요청의-응답과-재시도).
- 재attach 에서 살아남은 terminal mirror 는 새 연결이 알린 서버 grid 크기로 맞춘 뒤 새 snapshot 을 받는다. 그래서 끊긴 연결과 함께 echo 를 잃어 mirror 와 원격 grid 가 달라졌어도, 다음 리사이즈 스윕이 로컬 pane 크기와 비교해 다시 요청하고 두 grid 가 pane 크기로 수렴한다. 구조 변경 통지(delta)는 mirror 크기를 바꾸지 않는다.
- 렌더러는 mirror 의 실제 grid 크기로 셀을 pane 좌상단에 배치한다. mirror 가 pane 크기로 reflow 되므로 pane 을 채운다(별도의 고정 80×24 영역에 그리지 않는다). 초기 attach 순간(원격 기본 80×24 → 첫 forward reflow)에는 약 1 RTT 의 짧은 깜빡임이 있을 수 있다.

`StreamControl` 은 `event` 태그 기반 확장 enum 이라, 새 이벤트도 새 `StreamTag` 없이 variant 로 추가된다. 구버전 서버는 `ClientResize` 를 무시하므로(전방호환) 기존 remote-authoritative 동작으로 graceful degrade 한다. 같은 이유로 구버전 client 는 `Attention` 프레임을 파싱하지 못해 조용히 무시하고, 구버전 서버는 그 프레임을 애초에 보내지 않는다 — 어느 쪽도 세션을 깨지 않고 attention 표시만 빠진다. **다만 그 무시가 공짜일 때만 안전하다** — 놓쳐도 잃을 것이 없는 이벤트에만 성립하는 성질이고, 아래 `Loss` 가 그 예외라 무시가 곧 "손실 없음" 으로 읽히지 않도록 StreamHub 누적 통지는 **client 의 명시 선언으로 게이트**한다(터미널 구독 넘침은 아래처럼 선언과 무관하게 통지를 시도하고 연결을 끝낸다).

Control의 server→client 상태 메시지는 `Resize`(그리드), `Activity`(busy/idle),
`Attention`(주의 표시), `Cwd`(현재 폴더), `Foreground`(전경 프로세스 이름)다. 같은 상태를 다시 적용해도 결과는 같지만,
유실된 메시지가 다음 tick에 자동 재전송된다는 뜻은 아니다. Activity·Attention·Cwd·Foreground는
전송 전에 변화분 캐시를 갱신하므로 전송이 실패해도 값이 같으면 다시 보내지 않는다.
client ack도 없다.

mirror에서 attention을 새로 만들지 않고, 사용자 확인에 따른 해제는 `ClientAttentionClear`로
소유 인스턴스에 전달한다. 상세는 [주의 환기 전파](../../dev-guide/attach-behavior.md#주의-환기attention-전파)를 따른다.

client→server 요청 채널은 `ClientResize`(geometry 구동), `ClientAttentionClear`(주의 환기 해제 edge), `StructuralOp`(구조 변경 forward), `MeshContext`/`MeshInput`/`MeshFullResendRequest`(mesh mirror), 그리고 원격 디렉토리 조회([네이티브 파일 선택기](../native-file-picker/index.md)) · git 조회 · markdown 원문 조회다.
이들은 **점유한 연결 자체가 권한**(docs/dev-guide/attach-behavior.md 하드 점유)이라는 같은 원칙을 쓰되 검증 지점이 두 갈래다 — 앞의 네 종류는 요청에 실린 **anchor 의 holder 인지**를 직접 확인하고(`workspace_holder(ws) == client`), 캡처·디렉토리·git·markdown 원문 조회 네 종류는 그 client 가 점유한 워크스페이스를 가진 engine(`client_holds_workspace`)을 찾아 그 engine 안에서 처리한다 — 인가되는 집합이 그 engine 전체라는 뜻이다.
네이티브 bulk 파일 전송([수신측 저장 정책](#원격-파일-전송-수신측-저장-정책))은 전용 채널이라 그 자신은 holder 가 아니고, **부모 attach 연결**의 점유를 근거로 쓴다. bulk 채널의 `ext`는 결속 workspace와 부모의 연결 번호(`{"bulk_workspace": id, "parent_client": id}`)를 대고, 서버는 수락 때 이 둘을 부모 링크의 grant(workspace attach의 workspace와 연결 번호)와 대조하고 부모가 아직 등록된 attach 연결인지 본다. 점유는 engine 루프의 상태라 수락 때는 보지 않고, 전송 시작 때 부모가 그 workspace의 holder인 점유만 잡아 두며 commit 시점의 finalize 가 그 점유가 그대로인지 다시 확인한다. 같은 workspace를 다른 연결이 점유한 것은 근거가 되지 않는다.

서버는 `ipc.stream.input-receipt`를 알리고, 서버 파일 경로 하나를 붙여넣는 `ReceiptedPaste` 요청에 접수 결과(`InputReceipt`)를 요청마다 회신한다. 이 기능을 쓰는 연결은 먼저 `InputReceiptOptIn`으로 사용을 밝힌다. 서버는 밝힌 연결에만 터미널 구독마다 대상 토큰(`InputTarget`)을 알리고, 밝히지 않은 연결의 요청은 `unsupported`로 거절한다. 밝히지 않은 연결과 구 client는 새 메시지를 받지 않는다. 서버는 접수 순간의 bracketed paste 모드로 경로를 감싼다. 회신이나 토큰을 송신 큐에 넣지 못하면 서버가 그 연결을 끝낸다. 구 서버는 capability를 알리지 않는다. client는 원격 스크린샷 대기열의 경로 붙여넣기(`src/app/screenshot/screenshot_queue/remote.rs`)에 이 요청을 쓴다. 상세는 [접수 회신 붙여넣기](../../dev-guide/attach-behavior.md#접수-회신-붙여넣기).

### 모드

- **mirror-dump**(`--dump-after <ms>`): N ms 출력을 수집해 grid 를 재구성하고 텍스트를 stdout 으로 출력 후 종료. GUI 없이 attach 파이프라인을 검증하는 경로.
- **raw 브리지**(`--raw`): stdin↔stdout passthrough(detach 키 `Ctrl+\`). attach가 끝나면 SGR을 초기화하고 마우스 추적(1000/1002/1003)·SGR 마우스(1006)·포커스 보고(1004)·bracketed paste(2004)·애플리케이션 커서 키(1)를 끄고 커서를 표시한다. 첫 화면이 원본의 입력 모드를 호출 터미널에도 켜기 때문이다. 출력 오류나 재동기화 뒤 다시 붙지 못해 끝나도 한 번 쓰고, 재동기화 사이에는 쓰지 않는다(새 첫 화면이 곧 이어진다). SSH 재연결(끊김 뒤 다시 붙기)마다 끊길 때 한 번 쓰고, 새 첫 화면이 모드를 다시 켠다. 호출 터미널에 아무것도 쓰지 않은 채 끝나면(첫 연결 실패) 쓰지 않는다. 대체 화면은 바꾸지 않으므로, 원본이 대체 화면일 때 떼면 호출 터미널이 대체 화면에 남을 수 있다. 반환과 패닉 unwind에서는 쓰기를 시도하지만, 신호·abort·강제 종료로 끝나면 쓰지 않는다. **surface 단위만** — workspace 모드는 다중 터미널이라 불가.
- **단발 입력**(`--send <str>`): attach 직후 1회 입력(escape 디코딩). workspace 모드는 `--send-to <remote_surface_id>` 로 대상 지정.
- **SSH 경로의 출력**: `--profile` 로 붙을 때 터널은 라이브러리(tasty-network)가 연결과 함께 열고, CLI 는 터널을 열었다는 줄을 따로 찍지 않는다. 연결하지 못하면 그 이유를 stderr 에 쓴다.

### GUI mirror

debug 빌드에서 `tasty remote attach --into-gui --target-port <원격포트> --workspace <원격ws>` → 이 명령을 받은 **로컬 GUI 인스턴스**가 client 가 되어 원격 워크스페이스를 mirror 로 재구성한다(`attach.into_gui`). 터널을 호스트에 맡기려면 `--target-port` 대신 `--profile` 을 준다(`remote.attach`, 아래 [원격 attach (IPC — focus 중립)](#원격-attach-ipc--focus-중립)).
직접 포트(`--target-port`)로 붙으려면 그 포트에서 듣는 Tasty 의 연결 레코드 토큰이 필요하다([연결 레코드](#연결-레코드)). `--record <파일>`(`--into-gui`·`--target-port` 와 함께만, 호출한 폴더 기준 경로. CLI 는 링크를 따라가지 않고 그 경로를 그대로 보내므로 링크인 레코드는 레코드 읽기의 링크 거절에 걸린다)로 레코드 파일을 주거나, 생략하면 연결할 때 현재 사용자의 알려진 Tasty 홈(지금 데이터 폴더, `~/.tasty`, `~/.tasty-debug`)의 레코드 가운데 그 포트의 것을 쓴다. 도움말(`cli.help._root.remote.attach.arg.record.help`): "`--target-port`용 원격 tasty 서버의 연결 레코드 파일. 생략하면 현재 사용자의 알려진 Tasty 홈 디렉토리에서 레코드를 찾습니다". IPC `attach.into_gui` 는 같은 파일 경로를 선택 인자 `record`(빈 문자열이 아닌 경로)로 받고, 생략하면 같은 홈에서 찾는다. 이 인자를 모르는 옛 GUI 는 인자를 버리고 포트로만 접수하므로, GUI 는 capability `ipc.attach-record` 로 지원을 알리고(`attach.into_gui` 를 -32017 로 거절하는 헤드리스는 이 이름을 선언하지 않는다) CLI 는 `--record` 를 실은 요청을 보내기 전에 그 이름을 묻는다. 없으면 요청을 보내지 않고 다른 capability 미지원과 같은 구조화된 거절(`unsupported_capability`, `sent:false`)로 끝난다. 다른 사용자나 다른 머신의 Tasty 는 그 머신에서 `tasty port --record` 로 얻은 레코드를 파일로 두고 `--record` 로 준다. 주거나 찾은 레코드는 그 `port` 가 `--target-port` 와 같을 때만 쓴다. 그래서 원격 포트를 다른 로컬 번호로 포워딩했으면 레코드 파일을 줘도 거절된다. 원격과 같은 번호로 포워딩해야 한다.
mirror Workspace 는 일반 워크스페이스로 사이드바에 노출되되 **이름과 subtitle 사이 별도 줄의 `>_→` glyph 와 Tag `info` "REMOTE"**로 로컬과 구분(`Workspace.mirror`).
status dot 은 실행상태(running/idle) 전용이며 mirror 색을 싣지 않는다 — 원격 origin 은 별도 시각 축(디자인 `workspace-mirror-fg`, notif=우상단 / attached=둘레 ring 과 채널 분리).
mirror 콘텐츠(grid) 갱신은 원격 출력이 올 때 즉시, 3초 tick 은 backstop.
실행상태(status dot 의 초록/회색)는 별도 채널로, 원격이 1Hz 로 자신의 busy 상태를 계산해 attach 스트림으로 forward 하고(mirror 터미널은 로컬 PTY 가 없어 스스로 계산할 방법이 없다 — 이 forward 가 유일한 소스) client 가 그 값을 반영한다.
메커니즘 상세는 [dev-guide/attach-behavior "활동(busy) 상태 전파"](../../dev-guide/attach-behavior.md#활동busy-상태-전파).

<a id="원격-위치-표시"></a>

#### 원격 위치 표시

사이드바를 보지 않아도 지금 보는 위치가 원격임을 알 수 있도록 다음 자리에 호스트를 보인다. 원격 호스트를 보이는 다른 자리도 같은 글자를 쓴다. 모양은 [디자인 정본](../../dev-guide/design-change-workflow.md)을 따른다.

| 위치 | 언제 | 문서 |
|---|---|---|
| 상태바 좌측 맨 앞 | focus surface 가 mirror workspace 에 있을 때 | [상태바](../workspace-status-bar/index.md) |
| 핸들러 picker 머리 경로 줄 앞 | mirror 경로에 연 원격 picker(원격에 열 수 있는 후보만) | [핸들러 picker](../file-handler/index.md) |
| 다운로드 후 실행 대화상자 경로 줄 앞 | mirror 경로에 원격에 열 핸들러가 없을 때 | [다운로드 후 실행](#원격-파일-다운로드-후-실행) |
| 링크 런 아래 툴팁 | mirror 의 파일 경로 링크에 수식키 hover. 터미널 경계 안에서 재연결 상태어를 유지하고 파일 핸들러 선택창이 열리면 숨긴다 | [터미널 링크](../terminal-link/index.md) |

- **호스트 글자**: 연결할 때 고른 `tasty-attach` 프로필 이름이다. 원격 연결 팝업, `remote attach --into-gui --profile`(IPC `remote.attach`의 `profile`), 저장된 원격 행의 attach 프로필이 프로필 이름을 세션에 넘긴다. 연결 시점 값이며 재연결해도 바꾸지 않는다. 연결 뒤 프로필 이름을 바꾸거나 지워도 이미 붙은 mirror 의 표시는 그대로다.
- **프로필 이름이 없는 attach**: debug 빌드의 `--target-port`(`attach.into_gui`)로 붙은 mirror 는 호스트 글자가 빈 값이다. 상태바·핸들러 picker·다운로드 후 실행 대화상자의 표지와 File Picker 의 host 배지는 호스트 자리에 `attach.mirror_pill_label`(Remote) 낱말을 font-label 로 쓴다. 링크 툴팁은 늘 앞에 붙는 머리 낱말 Remote(UI 글꼴, proportional) 뒤에 글리프만 그리고 호스트 글자와 그 앞 간격을 그리지 않는다. 낱말을 두 번 쓰지 않는다. 이 연결의 loopback 엔드포인트 `127.0.0.1:<로컬 포트>`(`remote_label`)는 표시에 쓰지 않는다. 글자는 `ClientSessionState::host_text` 한 곳에서 정한다.
- **재연결 중**: 연결이 끊겨 다시 붙는 동안 상태바와 핸들러 picker 의 원격 표지는 원격 색을 빼고 상태어 `status_bar.remote_reconnecting` 을 붙인다. 끊긴 연결을 활성처럼 보이지 않게 한다. picker 의 형태는 [핸들러 picker](../file-handler/index.md)에 있다.
- File Picker 의 host 배지와 탐색기 원격 작업의 호스트 표시(`HostMark`, 쓰기 거절·대기·결과 모름 문구의 `{host}`)도 같은 글자를 쓴다. 빈 호스트이면 `HostMark` 는 글리프 뒤 이름 자리에 같은 낱말을 font-label 로 쓰고, 호스트 자리를 가진 탐색기 문구는 자리표시 없는 `_no_host` 문구(`explorer.remote.write_needs_update_no_host`·`waiting_no_host`·`renaming_no_host`·`lost_title_no_host`)를 고른다. 대기열 머리 `explorer.remote.queue_title` 은 키가 그대로이고 `{}` 자리에 표지가 들어간다.

**주의 환기(attention)도 같은 방향의 별도 채널이다** — 원격이 자기 surface 의 attention(작업 완료 / 응답 필요)을 같은 1Hz tick 에 `StreamControl::Attention{surface_id, kind}` 로 forward 하고 client 가 자기 `AttentionStore` 에 반영한다.
attention 의 관리 주체는 **surface 를 소유한 인스턴스**다: producer(완료 IPC/CLI, Claude 플러그인 훅, OSC 133 명령 완료, toast)가 전부 PTY 가 있는 쪽에서 돌고, 특히 `needs_input` 은 서버 훅에서만 나와 미러가 스스로 만들 수 없다.
반영된 값은 로컬 attention 과 **같은 store** 에 들어가므로 미러 워크스페이스에서도 사이드바 개수 배지·surface 테두리·탭 제목 색이 그대로 동작한다.
미러는 자기 판단으로 attention 을 만들지 않는다 — 미러 터미널도 서버 바이트를 파싱해 OSC 133 D·Bell 등을 발생시키지만 `raise_attention` 이 mirror surface 를 걸러내므로, 이 push 가 미러 attention 의 **유일한 소스**다(알림 패널 아이템·토스트는 억제 대상이 아니라 그대로 뜬다).
반대로 **해제는 미러에서 서버로 되돌아간다** — 미러 사용자가 그 surface 를 확인(실-포커스 또는 미러 로컬 알림 읽음)해 레코드가 실제로 지워지면 `StreamControl::ClientAttentionClear` 1 회가 서버로 가고 서버 레코드도 제거된다.
미러 사용자의 행동은 서버의 해제 경로를 발동시킬 수 없어, 이 전달이 없으면 서버 배지에 해제 주체가 아예 없다.
메커니즘 상세는 [dev-guide/attach-behavior "주의 환기(attention) 전파"](../../dev-guide/attach-behavior.md#주의-환기attention-전파), 기능 문서는 [features/surface-highlight](../surface-highlight/index.md#원격-attach-mirror-로의-전파-serverclient).

**client 가 처리하는 터미널 효과**: GUI client 는 연결 직후 터미널 효과를 맡겠다고 선언한다. 그 뒤 그 연결로 넘어간 출력의 OSC 52 쓰기·읽기는 client 클립보드와 client 설정으로 처리하고 서버 클립보드는 쓰지도 읽지도 않는다. client 가 점유한 대상 workspace 에 속한 새 알림의 소리도 client 에서 난다(표시 위치로만 놓인 알림은 제외). CLI attach 는 선언하지 않으므로 서버가 처리한다. 알림 기록·attention·훅은 서버에 남는다. 요약은 [클립보드](../clipboard/index.md#osc-52)와 [알림 소리](../notifications/index.md#알림-소리)에, 정확한 조건은 [dev-guide/attach-behavior "raw 출력 효과의 처리자"](../../dev-guide/attach-behavior.md#raw-출력-효과의-처리자)의 정본 표에 있다.

**surface 의 현재 폴더(cwd)도 같은 방향의 채널이다** — 원격이 점유 surface 의 cwd 를 같은 1Hz tick 에 `StreamControl::Cwd{surface_id, cwd}` 로 보낸다.
mirror 터미널은 로컬 셸이 없어 원격 셸이 OSC 7 을 쏠 때만 cwd 를 알 수 있었는데, 원격은 셸 프로세스를 직접 조회할 수 있어 어떤 셸이든 값이 온다.
그 값은 **원격 경로**로 표시되어 로컬 파일시스템 연산(새 로컬 워크스페이스의 시작 폴더, 로컬 git 브랜치 조회, preset 저장)에는 쓰이지 않고, 원격에서 실행되거나 원격을 조회하는 소비자(예: mirror 에서 연 파일 피커의 시작 폴더)만 쓴다.
규칙과 근거는 [surface-cwd invariant §3-2](../../design/policies/cwd.md#3-2-원격-출처-cwd-는-로컬-실행-경로로-새지-않는다), 메커니즘은 [dev-guide/attach-behavior "surface cwd 전파"](../../dev-guide/attach-behavior.md#surface-cwd-전파).

**전경 프로세스 이름도 같은 방향의 채널이다** — 원격이 점유 surface 의 전경 프로세스 이름을 같은 1Hz tick 에 `StreamControl::Foreground{surface_id, name}` 로 보낸다. 이름을 모르게 되면 `null` 을 보내 client 가 지운다.
mirror 는 이 이름으로 로컬 surface 와 같게 동작한다: 앱별 Shift+Enter 규칙, 상태바 프로그램 이름, 마우스 캡처 제외·배너 제외 목록과 배너 더보기 메뉴, 프로그램이 바뀔 때 캡처 배너 닫기, 원격 자식이 셸로 돌아온 판정, 클릭 커서 이동(1Hz 값이라 전환 직후 지연이 있다), `surface.foreground_process`(원격 PID 는 `null`). 규칙과 목록은 client 의 설정으로 판정한다.
첫 값을 받기 전이나 이 메시지를 보내지 않는 구버전 서버에서는 이름 미상으로 동작해 지금과 같다. 메커니즘은 [dev-guide/attach-behavior "전경 이름 전파"](../../dev-guide/attach-behavior.md#전경-이름-전파).

**서버가 프레임을 버리면 `Loss`로 알린다.** PTY 출력 일부를 놓친 client는 그 상태로
계속 그리면 잘못된 화면을 보여줄 수 있다. 그래서 서버는 `StreamControl::Loss{frames}` 로 손실을 알린다. 보내는 경로는 둘이다.
서버 송신 큐에서 쌓인 손실은 직전 통지 뒤 누적해 버린 프레임 수를 싣고, **받겠다고 선언한 연결에만** 간다(`ClientLossNotify` — GUI mirror · GUI bulk 전송 · CLI
`tasty remote attach`·`tasty tool attach` 가 선언한다) — 선언 안 한 peer 의 바이트 열은 무변경이고, 이 통지를 못 읽는
client 에게 "무시" 는 "손실 없음" 과 구별되지 않기 때문이다. 터미널 출력 구독이 넘친 경우는 다르다. 서버는 선언과
무관하게 `Loss{frames:1}`(고정 1) 삽입을 시도하고 그 연결의 등록을 해제해 연결이 끝난다 — 통지가 송신 스레드를 통과하면
client 는 선언과 무관하게 받는다. Loss 를 읽는 client 는 다시 붙고, 통지가 건너뛰어졌거나 Loss 를 읽지 못하는 client 는
연결 끊김(EOF)만 본다. 통지를 받은 client 는 **다시
attach 해 화면을 새로 받는다** — 서버가 터미널 snapshot 을 만드는 자리가 attach 하나뿐이라서다.
GUI mirror 는 "원격 화면 일부를 놓쳤다" 경고 toast 를 띄운 뒤 스스로 다시 붙고(수동 attach 도
같다), 그 사이 mirror 터미널의 출력 위치 표지(stream)가 바뀌어 공백을 건너 읽는 에이전트는
불일치 오류를 받는다. CLI 는 stderr 로 알리고 다시 붙으며, bulk 전송은 결과를 모르므로 중단으로
끝난다. 서버 전체의 손실 누계와 지금 쌓인 양은 `tasty list pressure` 의 `stream_push` 로
읽는다([telemetry](../telemetry/index.md)). 종류별 계약·순서·한도는
[dev-guide/attach-behavior "통지를 받은 client 가 하는 일"](../../dev-guide/attach-behavior.md#통지를-받은-client-가-하는-일-재동기화-계약),
근거는 [Attach 메커니즘](../../dev-guide/attach-behavior.md)에 정리되어 있다.


### mirror 워크스페이스 내 구조 변경

mirror 워크스페이스는 "통째로 원격" 인 원격 워크스페이스의 뷰다 — 입력(키스트로크)은 이미 원격 PTY 로 forward 된다. 그 안에서의 **구조 변경**(surface/pane split · 새 탭 · 닫기 · 탭 순서 변경 · 닫은 항목 복원)을 로컬에서 실행하면 로컬 셸 PTY 가 mirror 에 섞여 "workspace 전체가 remote" 불변식을 깬다. 따라서 mirror 워크스페이스 구조 변경은 **로컬에서 실행하지 않고**, 대신 **원격 인스턴스에서 실행되도록 forward** 한다.

- **판별·로컬 차단**: App의 journal 요청 해소가 명시 대상의 mirror 여부를 확인한다. `src/app/journal/commands/forwarding.rs`가 지원 op를 고정하고 로컬 구조·PTY를 변경하지 않는다. 지원하지 않는 교체 이동·respawn·adopt는 원 요청에 오류를 반환한다.
- **forward 요청**: 로컬 anchor와 원격 anchor, connection registration, origin, cwd 상속 원본(`inherit_cwd`)을 원 요청에 고정한다. journal에 forward 의무를 확정한 뒤 App의 `src/app/journal/forward.rs`가 원 연결로 전달한다. 로컬 View의 선택 후속 처리는 원 View identity·선택 세대를 확인한 뒤에만 실행한다.
- **원격 실행**: 서버의 `src/app/journal/commands/inbound.rs`는 holder와 명시 대상을 검증하고 공통 journal 명령·효과 경계로 실행한다. 확정 결과를 `StructuralResult`로 보내고 해당 workspace의 `StructuralDelta`, 새 surface의 출력 tap 순서로 공개한다.
- **새 surface 의 cwd 는 client 의 선택을 따른다**: 서버 View 의 선택과 client View 의 선택은 독립이다. 새 탭·pane 분할·surface 분할·convert 요청은 client 가 고른 상속 원본을 `inherit_cwd` 에 싣는다. 새 탭·pane 분할이면 입력 때 정한 원본 surface(키·메뉴를 받은 surface, 생성 대기 초안이면 초안 뒤 탭에서 골라져 있던 surface)이고, 원본을 정하지 않은 요청만 anchor pane 에서 client View 가 선택한 탭의 선택 surface 다. 입력 뒤 그 원본이 닫혔으면 다른 surface 로 바꾸지 않고 "상속 안 함"을 싣는다. surface 분할·convert 면 대상 surface 다. client `inherit_cwd` 설정이 꺼져 있으면 "상속 안 함"(`"none"`)을 싣는다. 서버는 로컬 상속과 같은 규칙으로 그 원본의 서버 쪽 위치(터미널은 자기 PTY cwd, explorer 는 root, 파일을 연 surface 는 그 파일의 폴더)에서 만들고, 원격 요청은 서버 View 의 선택을 바꾸지 않는다. 요청에 원본이 없으면 서버 View 의 선택과 서버 설정을 쓴다(fallback). 원본이 점유 workspace·같은 pane 밖이거나 모르는 값이면 서버가 거절하고, client 가 고른 surface 의 원격 ID 를 세션 매핑에서 찾지 못하면 client 가 보내지 않고 실패로 끝낸다. 값 형태와 단계는 [surface cwd §3-1](../../design/policies/cwd.md#3-1-mirror원격-attach-forward-경로도-같은-불변식-대상)에 있다.
  - 이 값을 모르는 옛 서버는 필드를 무시해 서버 선택으로 만든다. `"none"` 도 지켜지지 않아 서버 설정이 켜져 있으면 상속한다. 이 값을 이해하는 서버는 attach descriptor 에 `ipc.stream.inherit-cwd` 를 싣고, 없는 서버에 `"none"` 을 보낼 때 client 는 info 로그를 남긴다.

- **점유 상속 (필수 불변식)**: forward 로 원격에 **새로 생긴 터미널은 그 workspace 의 hard 점유를 상속**한다("workspace 전체가 remote" 유지 — docs/dev-guide/attach-behavior.md 은 점유가 surface 생성 방식과 무관함을 못박는다).
  점유는 attach 시점 멤버 스냅샷으로 끝나는 게 아니라, 구조 변경으로 늘어난 멤버까지 확장돼야 한다.
  서버의 구조 관측(`src/runtime/journaling/structure_observation.rs`)이 그 workspace 에서 준비된 새 터미널을 `OccupancyRegistry::add_workspace_member` 로 `surface_locks`(→`is_hard_occupied`: 서버 입력차단·resize sweep skip·readonly) + `surface_to_workspace`(→`feed_attached_workspace_input`/`apply_attached_workspace_resize` 의 holder 검증)에 같은 holder 로 등록한다.
  이 등록이 빠지면 새 surface 가 비점유로 남아 (1) host 창 sweep 이 자기 grid 로 되돌리는 레터박스 (2) 점유 미표시 (3) client 입력·resize 거부가 발생한다.
  - 생성도 점유 차단 대상이다. `tasty claude/codex spawn`은 `terminal.spawn` →
    구조 journal(`src/app/journal/commands/child.rs`)로 탭을 만든다. 로컬 호출로 생성한 직후
    원격 점유를 상속하면 호출자 자신이 새 자식에게 입력하지 못하므로 생성부터 거절한다.
    `pty.attach_surface`도 같은 후처리를 쓰며, 아래 비-holder 구조 변경 차단으로 hard 점유
    workspace의 pane에 입양하는 요청을 거절한다([Attach 메커니즘](../../dev-guide/attach-behavior.md)).
  - hard-occupied workspace 에 새로 생긴 surface 는(차단을 통과한, 즉 holder 본인의 forward 경로로 생긴 surface 는) 위와 동일하게 `OccupancyRegistry::add_workspace_member` + `tap_surface_for_stream` 이 실행돼야 한다 — 실행되지 않으면 PTY/화면버퍼는 정상인데 attach client 로의 스트리밍만 시작되지 않아 그 tab 이 검정 화면으로만 보인다(스트림 tap 이 아예 안 걸린 상태).
    journal publication이 새 멤버의 원 generation을 pending tap으로 기록하고 `src/remote/structure_sync.rs`가 Result/Delta 이후 전송 성공 분기에서 구독을 연다. notifier와 pending reply/tap은 `RemoteState`가 소유한다.
- **실패 회신**: 원격이 op 를 실패 처리(대표적으로 **원격에 등록되지 않은 plugin surface kind** — 원격의 kind 레지스트리가 그 호스트에서 생성 가능한 kind 의 authority)하면 `ok:false`+`reason` 을 회신하고, client 가 실패 toast(`attach.toast.mirror_structural_forward_failed`)를 띄운다.
  단 에이전트가 건 op — IPC 구조 요청(split · tab.create/close/move · pane.close · surface.close · `surface.file.open`)과 에이전트 origin intent(`markdown.navigate`(주소창 이동·외부 요청) · `file_handler.dispatch`의 새 탭(mirror origin 을 준 요청. 이 IPC 는 URL 을 `-32602` 로 거절하고, origin 없는 로컬 파일은 [새 로컬 workspace](../file-handler/index.md#열-수-없는-자리)로 가서 원격에 가지 않는다)) — 의 실패는 toast 없이 warn 로그로만 남는다([내부 팝업 시스템](../../design/systems/popup.md)). markdown 주소창 이동의 원격 실패는 toast 대신 plugin 이 `run.result` 로 읽어 실패 종류별 문장으로 주소창에 표시하고, 30초 안에 결과가 없으면 대기 행을 보인다([Markdown surface](../../surfaces/markdown/index.md)).
  사용자가 만진 plugin popup 에서 온 `file_handler.dispatch`·`markdown.navigate`(markdown 파일열기 팝업의 새 탭 열기·제자리 변환)는 사용자 origin 이라 그 실패는 toast 가 된다([파일 핸들러 (File handler)](../file-handler/index.md)). mirror 터미널의 URL 링크를 우클릭 메뉴의 "열기 방법 선택…"으로 여는 것도 사용자 picker 경로라 사용자 origin 이다.
  요청/응답이라 실패 시 로컬·원격 어느 쪽도 구조가 바뀌지 않는다.
  - **`reason` 은 원격에서 실패를 낸 자리의 문구 그대로다** — split · 새 탭 · convert 모두 같다(예: convert 대상 kind 가 원격에 없으면 `surface kind <kind> is not registered`). client 는 그것을 고치지 않고 toast 끝 괄호 안에 싣는다. wire 에 `reason` 이 없으면 client 는 괄호 없는 기본 문구만 띄운다.
- **역반영 (성공 시)**: 성공한 forward 로 원격에 생긴/사라진 surface 를 mirror 트리에 반영한다. 원격이 실행 후 워크스페이스 **전체 트리+surfaces** 를 `StreamControl::StructuralDelta` 로 push(`StructuralResult` 성공 회신 **직후**)하고, client 가 이를 받아 mirror 트리를 증분 재구성한다. survivor(이미 mirror 로 존재하는 원격 surface)는 **기존 mirror 터미널을 그대로 유지**(scrollback 보존)하고, 새 원격 surface 만 새 mirror 로 추가, 사라진 surface 는 제거한다. 최소 증분(surface 별 diff) 대신 full-tree 재동기화를 쓰는 이유: client 는 surface 매핑만 보유한다는 불변식을 지키면서 split·새 탭·닫기(cascade)·탭 순서 변경을 균일하게 반영하기 위함. pane 상위 배치(direction/ratio)도 핸드셰이크와 동일한 트리 필드로 정확히 승계된다.
- **focus 는 원격이 아니라 client 가 보존한다**: 위 역반영 트리가 담는 focus(어느 pane/탭이 focused 인지)는 원격 값 그대로다 — 순수 pane/탭 전환은 forward 되지 않으므로 원격의 focus 는 사실상 워크스페이스 생성 시점에 고정돼 있다. 매 역반영마다 이 고정값으로 로컬을 통째로 교체하면 사용자가 mirror 안에서 실제로 보고 있던 pane/탭이 매번 첫 pane/첫 탭으로 튀는 문제가 있었다. client 는 교체 직전 로컬 focus 위치를 remote surface id 기준으로 기억해뒀다가 교체 직후 그 위치로 되돌린다.
  - **단, "무관한 delta 로부터 옛 focus 를 지키는 것"과 "이번 조작 자체의 결과로 focus 가 움직여야 하는 것"은 다른 문제다.** 사용자가 mirror 안에서 직접 새 탭/split 을 만들면 옛 focus 복원만으로는 새로 생긴 리소스로 focus 가 전혀 안 옮겨가고, focus 중인 surface 자체를 닫으면 복원 대상이 사라져 원격의 고정값(대개 워크스페이스 첫 pane/첫 탭/첫 surface)으로 튀어 버린다.
    그래서 client 는 이 op 이 **실제 사용자 GUI 조작**(단축키/버튼/컨텍스트 메뉴 — IPC/CLI/에이전트 호출은 제외)이었는지를 forward 시점부터 태그(`user_triggered`)해두고, 성공 회신에 상관지어(op_id) 뒤따르는 delta 적용에서: 새 탭/split 이면 새로 생긴 surface 로 focus 를 옮기고, close 로 옛 focus 복원이 실패했으면 닫히기 **전** 캡처해둔 인접 후보(같은 tab 의 형제 surface, 또는 같은 pane 의 인접 탭)로 fallback 한다.
    IPC/CLI 로 같은 조작을 했을 때는 이 태그가 항상 꺼져 있어 focus 가 그대로 안 움직인다(회귀 없음 — "포커스 독립성" 유지).
  - 메커니즘 상세는 [dev-guide/attach-behavior "focus 보존"](../../dev-guide/attach-behavior.md#mirror-구조-변경-forward).
- **서버 쪽에서 바뀐 구조도 역반영한다**: 원격 셸이 끝나(`exit`) 원격에서 탭/pane 이 닫히면, forward 가 없었어도 원격이 같은 `StructuralDelta` 를 push 해 mirror 에서도 곧바로 사라진다. 원격에서 로컬 경로로 워크스페이스에 편입된 surface 도 같은 메시지로 mirror 에 나타난다(그 surface 의 화면 스냅샷보다 트리가 먼저 간다). holder 가 이미 받은 트리와 내용이 같으면 다시 보내지 않는다. 새 메시지는 없다 — 역반영 메시지를 forward 성공 말고도 보낼 뿐이다([Attach 메커니즘](../../dev-guide/attach-behavior.md)). 그 셸이 워크스페이스의 마지막 surface 였으면 아래 강제 detach 와 같다.
- **역반영 대신 강제 detach (workspace 자체가 cascade 로 사라지는 경우)**: workspace 의 **마지막 surface** 를 forward `CloseSurface` 로 닫으면, 원격이 트리 일부가 아니라 **workspace 자체**를 통째로 없앤다 — 이 경우 되돌릴 delta 자체가 없다.
  `src/app/journal/commands/inbound.rs`의 `deliver_result`가 실행 후 원 workspace의 부재를 확인하면 `detach_missing_workspace`로 holder를 분리하고 점유를 정리한다. 구조 통지(`push_structure_changes`)가 사라진 workspace를 만났을 때도 같다.
  통지는 `force_detached` 에 사유 `workspace_gone`(`tasty_ipc::stream::FORCE_DETACH_WORKSPACE_GONE`)을 싣는다. client 는 이를 연결 끊김처럼 처리한다. 에이전트 mirror 는 정리되고, 저장된 원격 행은 재연결을 한 번 시도해 원격 workspace 가 없다는 것(`remote_workspace_missing`)을 확인한다.
  메커니즘 상세는 [dev-guide/attach-behavior "점유 레지스트리"](../../dev-guide/attach-behavior.md#점유-레지스트리-occupancyregistry).
- **닫은 항목 복원(`Ctrl+Shift+T`)도 forward 대상이다 ([Attach 메커니즘](../../dev-guide/attach-behavior.md))**: mirror 를 보는 중에 누르면 **원격에서** 닫혔던 탭이 되살아나 mirror 에 나타나고, 그 안의 입력은 원격 PTY 로 간다. 복원은 새 PTY spawn 이고 스냅샷의 스크롤백은 서버 디스크에 있으므로 서버만 실행할 수 있다. **원격에 복원할 것이 없어도 로컬 항목을 대신 되살리지 않는다** — 안내 toast 만 뜨고 로컬 스택은 그대로 남아, 로컬 워크스페이스로 돌아가 같은 키를 누르면 그때 복원된다. 즉 **스택이 둘이고 보고 있는 워크스페이스가 어느 쪽을 쓸지 정한다.**
  - **원격에서 누른 복원은 그 워크스페이스 것만 꺼낸다**: 서버의 복원 스택은 워크스페이스로 스코프돼, mirror 사용자의 복원이 서버 앞에 앉은 사용자가 방금 닫은 다른 워크스페이스의 탭을 가져가지 않는다. 반대 방향은 스코프를 걸지 않는다 — 서버 로컬 복원은 지금까지처럼 전역 LIFO 다. forward 된 close 가 서버 자신의 트리에서 탭을 없애므로, 그 기계 앞의 사용자에게도 undo 가 남아야 하기 때문이다.
  - **mirror 안에서 손으로 닫은 것은 되돌려진다**: 원격 사용자의 손으로 닫힌 탭/pane/surface 는 서버의 복원 스택에 남는다.
  - **에이전트가 닫은 것은 어느 쪽 복원 스택에도 안 남는다**: 클라이언트의 에이전트가 CLI/IPC 로 mirror 를 닫으면 그 close 도 원격으로 forward 되지만, forward 가 "에이전트의 요청" 이라는 표시를 싣고 서버는 그것을 복원 스택에 넣지 않는다. 그렇지 않으면 서버 앞 사용자의 복원 단축키가 에이전트가 닫은 것을 되살린다 — 사용자의 닫은 항목 히스토리는 사용자가 닫은 것만 담는다([포커스 정책](../../design/policies/focus.md)). 표시가 없거나 값을 모르는 forward 는 에이전트 요청으로 읽어 복원 스택에 넣지 않는다([Attach 메커니즘](../../dev-guide/attach-behavior.md)).
  - **복원된 탭의 옛 스크롤백은 mirror 에 전량 오지 않는다**: 서버 쪽 터미널은 스크롤백까지 되살아나지만, mirror 는 기존 규약대로 보이는 화면 1 회 스냅샷 + 이후 변경분만 받는다. 원격 윈도우에서 보면 스크롤백이 그대로 있다.
- **mirror 워크스페이스 자체를 닫는 것**은 로컬 mirror 뷰를 걷어내는 정당한 로컬 동작이라 차단·forward 대상이 아니다.
- **`terminal.spawn` 은 forward 대상이 아니라 거부 대상이다 ([Attach 메커니즘](../../dev-guide/attach-behavior.md))**: 위 forward 는 fire-and-forget 이라 응답이 원격에서 생긴 리소스의 id 를 담지 않는다.
  `tasty claude/codex/terminal spawn` 이 타는 `terminal.spawn` 은 그 id 를 **동기로** 받아 child registry 등록·soft 점유·후속 command 주입까지 이어가야 하므로 이 응답 모델 위에 얹힐 수 없다.
  막지 않으면 로컬은 에러를 돌려주는데 forward 큐는 IPC 응답과 무관하게 드레인되어 **호출자가 관리하지 못하는 원격 탭**이 생긴다.
  그래서 mirror 워크스페이스를 대상으로 한 `terminal.spawn` 은 tab/surface 를 하나도 만들지 않고 `invalid_params` 로 즉시 거부하며, 메시지에 mirror 사유와 대안(다른 워크스페이스 사용 / 원격 인스턴스에서 직접 spawn)을 담는다.
  나머지 구조 변경은 아래 "현재 범위"대로 mirror 에서도 forward 된다 — 이 거부는 `terminal.spawn` 한 method 에만 적용된다.
  `tasty claude spawn`·`tasty codex spawn` 의 mirror 대상은 이 forward 가 아니라 아래 [원격 자식 에이전트](#원격-자식-에이전트) 경로로 서버에서 실행된다.
- **탭·페인 교체 이동은 forward 하지 않고 로컬에서 차단한다**: 탭 헤더 메뉴의 `탭 이동`/`페인 이동`으로 고른 교체 이동(`ReplaceTabWithTab`/`ReplacePaneWithPane`)은 source 나 target 중 하나라도 mirror 워크스페이스면 App의 mirror 구조 요청 해소가 로컬 실행을 거부하고, 대응 `StructuralOp` 가 없어 원격으로 보내지 않는다. 사용자에게는 차단 toast(`attach.toast.mirror_structural_blocked`)만 뜬다([surface-move](../surface-move/index.md)).
- **터미널 재시작·PTY 입양은 forward 하지 않고 로컬에서 거부한다**: mirror surface 대상 `surface.respawn_terminal`·`terminal.respawn`과 mirror pane 대상 `pty.attach_surface`은 거부한다. 둘 다 로컬 PTY 를 mirror 트리에 넣는 동작이라 원격 트리와 어긋나고, 대응 `StructuralOp` 가 없어 원격으로 보내지 않는다. IPC 응답은 mirror 사유를 담은 오류이며 트리·PTY registry 는 바뀌지 않는다.
- **탭·페인 preset 적용은 forward 하지 않고 로컬에서 거부한다**: tab preset 의 대상 pane(생략하면 활성 workspace)이나 pane preset 의 대상 workspace(생략하면 활성 workspace)가 mirror 면 `preset.apply` 와 preset 팝업의 적용은 탭·pane 을 만들기 전에 거부한다(`src/app/journal/commands/assembly.rs`). terminal leaf 면 로컬 셸을 mirror 트리에 넣게 되고, preset 은 대응 `StructuralOp` 가 없어 원격으로 보낼 수 없다. IPC 응답은 mirror 사유를 담은 오류이고, 사용자가 적용했으면 차단 toast(`attach.toast.mirror_structural_blocked`)가 뜬다. workspace preset 은 새 로컬 workspace 를 만들므로 거부하지 않는다.

**현재 범위**: surface split / pane split / 새 탭 / surface·tab·pane 닫기 / workspace 전체 닫기(사이드바 메뉴·단축키, 아래 "mirror 닫기와 연결 끊기") / 탭 순서 변경(`MoveTab` — 탭 헤더 메뉴의 교체 이동 `탭 이동`과 다르다. 아래 "옮길 탭의 지정") / 닫은 항목 복원 / surface convert(kind 변환, `markdown.navigate`/`surface.file.open`/host convert 팝업이 모두 이 경로를 탄다 — 변환 결과의 cwd 는 op 의 `cwd` 필드로 전달되고, 비어 있으면 원격이 대상 surface 의 실제 PTY 에서 직접 resolve 한다.
[surface-cwd invariant §3-1](../../design/policies/cwd.md#3-1-mirror원격-attach-forward-경로도-같은-불변식-대상)) / surface 이동(move-surface)이 forward 대상이며, 성공 시 원격 실행 결과가 mirror 트리에 역반영된다.
move-surface 는 **source/target 이 같은 mirror workspace 안에 있을 때만** forward 된다 — 로컬(비-mirror) workspace 와의 경계를 넘는 이동은 로컬 전용 surface_id 를 원격에 그대로 보내는 꼴이 되어(원격 트리의 무관한 surface 와 id 가 우연히 겹칠 위험) 여전히 로컬 차단 toast(`mirror_structural_blocked`)를 유지한다. 같은 workspace 안의 이동도 client 는 source 와 target 을 **둘 다** 같은 mirror 세션의 매핑으로 원격 ID 로 바꿔 보내고, target 의 원격 ID 를 모르면 보내지 않는다. 서버는 target 도 점유된 같은 workspace 안의 살아 있는 surface 인지 다시 확인하고, 아니면 `no live surface N (named by 'structural_op.move_surface')` 로 거절해 다른 workspace 의 surface 를 덮어쓰지 않는다([attach 동작](../../dev-guide/attach-behavior.md)).

**옮길 탭의 지정**: `MoveTab`은 옮길 탭을 그 탭에 속한 surface(`tab_surface_id`)로 지정한다. 서버의 탭 순서가 client 화면과 달라졌어도 서버는 그 surface가 있는 탭을 옮긴다. 그 탭이 서버에서 이미 닫혔으면 `no live surface N (named by 'structural_op.move_tab')`로 거절하고 다른 탭을 옮기지 않는다. 도착 자리(`to_index`)는 순번이다. client는 순번(`from_index`)도 함께 보낸다. `tab_surface_id`를 모르는 옛 서버와, 이 필드를 싣지 않는 옛 client의 요청을 받은 서버는 순번으로 탭을 고른다.

### mirror 닫기와 연결 끊기

에이전트 mirror(CLI·IPC로 만든 mirror) 카드의 우클릭 메뉴는 마지막 묶음에 **워크스페이스 연결 끊기**(메뉴 id 8)와 **워크스페이스 닫기**(id 6)를 함께 둔다. 로컬 카드에는 닫기만 있다. 저장된 원격 행은 아래 "저장된 원격 행의 메뉴와 닫기"의 묶음을 쓴다. 두 항목은 메뉴를 연 workspace ID로 대상을 다시 찾으며, 그 사이 대상이 사라졌으면 아무것도 하지 않는다. 서버 쪽 **강제 끊기**(id 7, 이 인스턴스의 workspace를 점유한 다른 client를 내보낸다)와 다르다.

- **워크스페이스 닫기(서버 닫기)**: 사이드바 메뉴뿐 아니라 `close_workspace` 단축키와, 마지막 surface·pane에서 workspace 닫기로 넘어가는 `close_surface`·`close_pane`·`close_active` 단축키(더블 탭 포함)도 같은 서버 닫기다. 로컬 workspace의 "마지막 것을 닫으면 workspace가 닫힌다"와 같은 규칙을 따른다. 생성 대기 초안이 선택돼 있으면 `close_pane`·`close_active`는 workspace 닫기로 넘어가지 않고 아무것도 하지 않는다([attach 동작](../../dev-guide/attach-behavior.md)). 서버를 유지하려면 연결 끊기를 쓴다. 저장된 원격 행에서는 `close_workspace` 단축키가 서버 닫기가 아니라 로컬 닫기다(아래 "저장된 원격 행의 메뉴와 닫기"). 이 목록 가운데 그 행을 비우는 서피스 닫기 경로(`close_surface`·`close_pane`·`close_active`)는 보내기 전에 아래 "원격 닫기 확인"을 먼저 연다. 행 메뉴의 서버 닫기는 Close remote workspace…(같은 확인)다. `DomainIntent::CloseWorkspace`가 mirror를 가리키면 `StructuralOp::CloseWorkspace{anchor_surface_id}`로 forward한다. 서버는 그 연결이 점유한 workspace를 `intent.close`의 workspace 대상으로 닫고 PTY를 끝낸다. 사용자 요청이면 서버의 닫은 항목 기록에 남는다.
  - 보내기 전에 연결을 확인한다. 연결이 없거나 재연결 중이면 `attach.toast.workspace_close_reconnecting`, 서버 descriptor에 `ipc.stream.workspace-close`가 없으면 `attach.toast.workspace_close_unsupported`, 같은 mirror의 닫기가 회신을 기다리면 `attach.toast.workspace_close_pending`을 띄우고 보내지 않는다.
  - 같은 mirror의 닫기 두 개가 첫 전송 전에 함께 준비돼도(키 반복·메뉴와 단축키) `execute_journal_forwards`가 전송 직전에 `workspace_close::send_refusal`로 다시 보고 두 번째를 보내지 않고 취소한다. 기다리던 op id가 덮어써지지 않아 첫 성공 회신이 mirror를 정리한다.
  - client는 그 op의 성공 회신을 받은 뒤에만 mirror·세션을 정리한다. 성공 안내는 `attach.toast.workspace_closed_on_server`다. 서버 거절은 기존 구조 변경 실패 안내로 끝나며 mirror를 남긴다. 회신 전에 연결이 끝나면 `attach.toast.workspace_close_unknown`을 띄우고 기존 단절 처리(저장된 행이면 재연결, 아니면 정리)를 따른다.
  - 서버의 마지막 workspace를 닫으면 서버는 빈 창 대신 새 터미널 workspace를 만든다. 서버 로컬 사용자의 마지막 workspace 닫기(창 닫기)와 구분한다.
  - 저장된 원격 행을 서버에서 닫으면 행도 닫혀 저장 항목이 지워진다.
  - 저장된 원격 행의 서피스 닫기도 서버가 그 요청으로 workspace까지 닫았다고 회신하면(`StructuralResult.workspace_closed`, [attach 동작](../../dev-guide/attach-behavior.md)) 같은 정리와 성공 안내를 한다. client는 그 연결로 실제로 보낸 서피스 닫기의 op id만 이 표지와 맞춘다. 표지 없는 성공(부분 닫기, 옛 서버), 거절, 다른 요청이나 옛 연결의 같은 번호 회신은 행을 남긴다. 확인을 거친 마지막 서피스 닫기는 명시 닫기처럼 회신을 기다리며, 회신 전에 연결이 끝나면 `attach.toast.workspace_close_unknown`을 띄운다. 그동안 같은 mirror의 두 번째 마지막 닫기와 명시 닫기는 보내지 않는다. 서버의 `ipc.stream.workspace-close` 유무와 상관없이 서피스 닫기는 보낸다.
  - 저장 행이 아닌 에이전트 mirror의 서피스 닫기는 이 표지로 정리하지 않는다.
- **워크스페이스 연결 끊기**: `Intent::DisconnectMirror{workspace_id}`를 App이 처리한다. 에이전트는 IPC `remote.disconnect`(CLI `tasty remote disconnect --workspace <mirror id>`)로 같은 정리를 부른다. 그 mirror의 재연결 endpoint·connection 시도를 취소하고 사용자 종료 정리(`cleanup_mirror_workspace(.., false)`)로 mirror·문서 surface·heartbeat를 정리한 뒤 transport를 놓아 socket·worker·소유 터널을 회수한다. 서버 workspace와 프로세스는 남고 서버 점유는 `Detach`(전달하지 못하면 EOF/TTL)로 풀린다. 다른 mirror 세션은 유지한다.
  - 재연결 중에도 끊을 수 있다. 늦게 도착한 재연결 결과는 세션·epoch가 없어 설치되지 않는다.
  - 저장된 원격 행은 남는다. 행을 **연결 끊김** 상태로 두고(`enter_disconnected`), 사용자가 끊은 행은 다시 활성화해도 자동으로 연결하지 않는다(`Remote.user_disconnected`, 아래 "사용자 대기 갈래"). 원격 연결 팝업에서 같은 행을 다시 고르면 연결한다. 네트워크 단절의 자동 재연결은 그대로다.
  - 이미 끊긴 저장된 원격 행은 GUI 메뉴의 연결 끊기 항목이 꺼져 있어 IPC만 다시 받는다. 그때는 끊음 표지만 남기고 토큰 교체·닫기 결과 안내·`Detach`·재연결 표지를 다시 만들지 않는다(아래 `remote.disconnect`).
  - 마지막 workspace였으면 창을 닫지 않고 기본 터미널 workspace를 만든다. 사용자의 닫은 항목 기록에는 넣지 않는다.

### 저장된 원격 행의 메뉴와 닫기

저장된 원격 행의 우클릭 메뉴는 일반 workspace 메뉴 끝에 연결 묶음과 닫기 묶음을 둔다(`src/view/main/menus/saved_row_menu.rs`). 카테고리가 꺼져 있어도 열린다. 켜짐 규칙과 문구 키는 갤러리 표본과 같은 `tasty_ui_widgets::remote_row_menu`가 정한다. 할 수 없는 항목은 숨기지 않고 끈다.

| 항목 | 켜지는 상태 | 동작 |
|---|---|---|
| Connect · Reconnect(id 9) | 연결 끊김, 연결 전. 다른 곳에서 닫힌 행은 끈다 | 사용자 요청으로 연결한다(`Intent::SavedRow{Connect}`). 이번 실행에서 형상이 있었던 행은 Reconnect 문구다 |
| Disconnect(id 8) | 연결됨, 연결 중, 재연결 중 | 위 "워크스페이스 연결 끊기"와 같다. 시도 중이면 그 시도를 취소한다 |
| Close locally(id 10) | 항상 | 행을 이 Tasty에서 없앤다(`Intent::SavedRow{CloseLocally}`). 붙어 있으면 `Detach`만 보내고, 원격 workspace와 프로세스는 남는다. 연결 중인 시도도 취소한다 |
| Close remote workspace…(id 11) | 연결됨 | 확인 대화를 연 뒤 위 서버 닫기를 보낸다. 성공하면 행도 사라진다 |

- 행의 상태는 App이 engine마다 싣는 `remote.row_states`를 읽는다(`EngineRead::remote_row_state`). 세션 단계가 `Connected`여도 손실 뒤 재동기화(Resync)로 소켓을 놓은 동안은 재연결 중으로 본다.
- `close_workspace` 단축키를 저장된 원격 행에서 누르면 로컬에서 닫기와 같다(`state::layout::workspace::close_workspace_at`).
- **원격 닫기 확인**(`src/adapters/ui/popup/kinds/confirm_close_remote.rs`): Window 범위, scrim 가운데, 폭 `info-modal-width`(440)다. 경고 글리프와 제목(행 이름), 본문(프로필), Cancel(기본 포커스)과 위험 버튼을 그린다. Esc·Cancel 은 닫기만 하고 아무것도 보내지 않으며, 바깥 클릭으로는 닫히지 않는다. 콘텐츠는 갤러리와 같은 `tasty_ui_widgets::close_remote_confirm`이다.
- 사용자가 보낸 구조 요청이 저장된 원격 행을 비우면(workspace 닫기, 또는 지우는 surface가 그 workspace의 전부인 탭·pane·surface 닫기) dispatch가 요청을 보내지 않고 같은 확인을 연다(`workspace_close::saved_row_close`). 마지막 탭·pane 닫기에서 열리면 본문 앞에 `remote.row.close_remote.last` 한 줄을 더한다. 확인하면 담아 둔 요청을 이 팝업 출처(`UserSource::Menu("confirm_close_remote")`)로 다시 보내고, dispatch는 그 출처를 다시 묻지 않는다. 에이전트 요청(IPC `workspace.close` 등)은 묻지 않고 서버로 보낸다.
- 명령 팔레트·단축키의 서피스 닫기는 mirror 구조 요청(`Intent::ForwardMirror`의 `CloseSurface`)을 App에 바로 넘긴다. 그 surface가 저장된 원격 행의 마지막이면 dispatch가 원격에 보내기 전에 같은 확인을 열고(`workspace_close::forwarded_saved_row_close`), 확인하기 전에는 원격에 아무것도 보내지 않는다. 확인하면 같은 요청을 같은 로컬 포커스 후보와 함께 다시 보낸다. 이 경로의 탭·pane 닫기는 그 부모의 마지막이면 서버가 적용하지 않으므로 묻지 않는다.
- 다른 곳(다른 client, 원격 Tasty)에서 원격 workspace가 닫히면 행은 남고 안내로 이유를 보인다. 메뉴의 Connect·Reconnect는 비활성이고, 연결 팝업의 버튼은 켜진 Close locally다(아래 "연결 팝업").

### 서버(피점유)측 비-holder 구조 변경 차단

위 절이 다루는 것은 **client(점유 holder)측** 구조 변경이 원격(서버)에서 실행되도록 forward 되는 경로다. 반대 방향 — **서버 자신이 hard-occupied 상태인 자기 workspace 에 대해, 점유 holder 가 아닌 제3자(서버 로컬 IPC/CLI/agent)가 직접** 구조 변경 IPC(`split`/`workspace.close`/`tab.create`/`terminal.spawn`/`pane.close`/`tab.close`/`tab.move`/`surface.close`/`markdown.navigate`/`surface.file.open`/`preset.apply`/`pty.attach_surface`)를 호출하면 그 점유의 레이아웃 공유가 꺼져 있는 동안 거절한다. 공유는 기본으로 꺼져 있고, 켜면 아래 [허용하는 경우](#비-holder-구조-변경-허용)의 범위에서 받는다. [Attach 메커니즘](../../dev-guide/attach-behavior.md) 이 정의하는 hard 점유의 배타성은 입력(`apply_send_to_surface`)·resize(`AppServices::resize_terminals`)에는 공유와 관계없이, 구조 변경에는 공유가 꺼진 동안 적용된다.

- **차단 대상**: 위 IPC 12종을 **일반 IPC/CLI 진입점**(서버 로컬 호출)으로 직접 호출하고, 대상 pane/tab/surface(`terminal.spawn` 은 `pane` 오버라이드까지 반영해 확정된 **최종 pane**) 가 레이아웃 공유가 꺼진 hard-occupied workspace 에 속한 경우. holder 가 아직 준비 전이거나 연결이 끊긴 점유도 공유가 꺼진 것으로 본다. 공유를 켜도 계속 막는 method 는 [허용하는 경우](#비-holder-구조-변경-허용)에 있다. workspace 점유에 속하지 않고 단독으로 hard 점유된 surface 를 닫는 요청은 공유할 대상이 없어 항상 거절한다(`OccupancyRegistry::blocks_surface_structure`).
  요청은 `invalid_params` 에러(안내 문구: "점유 중이라 불가능, 다른 workspace 사용")로 거부되고 트리는 전혀 바뀌지 않는다.
  `terminal.spawn`(`tasty claude/codex spawn` 이 호출) 은 [Attach 메커니즘](../../dev-guide/attach-behavior.md) 으로 이 목록에 추가됐다 — spawn 자체는 성공 응답을 주면서 그 결과물(새 surface)이 즉시 같은 hard lock 을 상속받아, spawn 을 호출한 쪽조차 자기 결과물에 입력을 못 넣게 되는 부작용을 막기 위함.
  다만 `terminal.spawn` 의 판정만 다른 11종과 **집행 지점이 다르다** — 나머지는 라우터 가드(`hard_occupied_structural_guard`)가 method 파라미터로 대상을 찾지만, `terminal.spawn` 의 실제 대상은 `pane` 오버라이드까지 반영해 확정된 pane 이라 그것을 아는 핸들러 안(`spawn_target_guard`)에서 건다([Attach 메커니즘](../../dev-guide/attach-behavior.md)).
  덕분에 `--workspace <비점유 ws>` + `--pane <hard-occupied ws 의 pane>` 조합으로 이 가드를 우회하던 구멍도 함께 닫혔다.
  `markdown.navigate`/`surface.file.open` 은 convert 진입점이 kind 별로 흩어져 있어 이 두 method 만 커버한다(완전하지 않음 — host 범용 convert 팝업은 `state.dispatch_intent` 를 직접 호출해 이 IPC 라우팅 자체를 안 타고, 향후 새 kind 가 자기 전용 convert 진입 method 를 추가하면 이 목록에 없는 한 가드가 적용되지 않는다).
- **차단 대상이 아닌 경우(중요)**: 점유 holder 본인이 mirror 안에서 실제로 만든 구조 변경이 위 forward 경로로 서버에 도달해 실행되는 것은 **정상 동작이며 이 차단의 대상이 아니다** — "attach 연결 자체가 그 workspace 에 대한 구조 변경 권한을 증명한다"는 forward 모델(위 절)을 그대로 유지한다. `terminal.spawn` 은 forward 대상(위 "현재 범위")에 포함되지 않으므로 이 예외와 무관 — 가드 추가가 holder 의 정당한 forward 요청을 막는 회귀는 없다.
  `preset.apply` 는 탭 preset 이면 `target_pane_id`, pane preset 이면 `target_workspace_id` 의 workspace 로 판정하고, 대상을 생략하면 적용 코드와 같게 그 창의 활성 workspace 를 대상으로 본다. workspace preset 은 새 workspace 를 만들므로 차단하지 않는다.
  `pty.attach_surface` 는 `pane_id` 의 workspace 로 판정한다. 거부되면 PTY 는 headless registry 에 그대로 남는다.
  `terminal.kill` 은 child 를 닫기 전에 `surface.close` 와 같은 surface 단위 점유 검사로 거부한다. 레이아웃 공유가 켜진 점유의 child 면 `surface.close` 처럼 받는다. 점유를 먼저 강제 해제하지 않으므로 holder 는 분리되지 않고 child 관계도 남는다([child-terminal](../child-terminal/index.md)).
- **차단 근거**: 공유를 켜지 않은 점유에서는 [포커스 정책](../../design/policies/focus.md)(에이전트 행동의 부수효과가 사용자 상태에 닿지 않아야 함) — 서버 로컬에서 만든/닫은/옮긴 탭이 점유 client 화면에 통지 없이 편입/소멸/재배치되면, 원격 사용자가 보고 있는 화면에 자신이 하지 않은 변화가 일어나는 셈이라 이 원칙을 위반한다.
- <a id="비-holder-구조-변경-허용"></a>**허용하는 경우**: 원본 장비에서 그 점유의 레이아웃 공유를 켜면(점유 표시의 버튼, `tasty remote control`) 이 차단을 풀어 로컬 사용자와 에이전트가 pane·tab·surface 를 만들고 나누고 옮기고 닫을 수 있다. 결과는 구조 변경으로 holder 에게 간다. 설정 `[remote_attach] allow_local_layout`(기본 꺼짐)을 켜면 새 점유마다 공유가 켜진 채 시작한다.
  - 값은 다음 점유부터 적용한다. 이미 있는 점유는 버튼이나 명령으로 바꾼다. 허용된 점유도 공유를 멈출 수 있고, 멈춤은 그 점유에만 남는다.
  - `terminal.spawn`·`pty.attach_surface`·`surface.file.open`·`markdown.navigate` 와 터미널 입력은 허용하지 않는다. markdown 은 `split` 의 `type`·`file` 로 파일과 함께 연다.
  - 에이전트가 만든 탭과 분할은 원본과 holder 의 포커스를 옮기지 않는다.
- **메커니즘**: [dev-guide/attach-behavior "서버 로컬(비-holder) 구조 변경 차단"](../../dev-guide/attach-behavior.md#서버-로컬비-holder-구조-변경-차단).

### 저장된 원격 행의 연결과 재연결

저장된 원격 행은 사용자가 그 행을 화면에 띄울 때 연결한다(`src/app/attach/auto_attach.rs::maybe_connect_visible_row`). 행이 가리키는 attach 프로필을 해석해 SSH 터널을 열고 같은 행에 mirror 를 설치하며, 행의 이름·카테고리·위치는 그대로 둔다. 자동 연결은 mirror 를 채우기만 하고 포커스와 활성 workspace 를 옮기지 않는다([포커스 독립성](../../design/policies/focus.md#cliipc-포커스-독립-원칙)). 다시 시작한 직후의 행은 형상 없이 기다리다가 선택되면 연결한다.

- **첫 연결 실패**: 이유를 행 안내로 남기고(위 "저장된 원격 행의 연결 실패 안내") 사용자가 그 행으로 다시 옮기거나 다시 연결을 고를 때까지 자동으로 시도하지 않는다(`Remote.pending_reactivation`). 같은 실패가 될 수 있는 SSH 접속을 되풀이하지 않기 위해서다. 예외로 그 행을 쓰는 IPC 요청은 한 번 다시 시도한다(`connect_saved_row` 가 `pending_reactivation` 을 지운다). 에이전트가 그 행을 쓰려 할 때 연결하기 위해서다. 첫 연결이 `remote_workspace_missing` 으로 끝난 행은 다른 곳에서 닫힌 행이라 IPC 요청도 시도하지 않고 거절한다.
- **연결이 끊기면 mirror 는 살아 있는 채로 재연결한다**: heartbeat TTL 만료·EOF 같은 원격발 disconnect 로 저장된 행의 세션이 끊기면 mirror workspace/터미널을 걷어내지 않고 `Reconnecting` 상태로 두고(`src/app/attach/attach_client/connection.rs::enter_reconnecting`), 지수 백오프(0.5s→30s, ±20% jitter)로 다시 연결한다(`src/app/attach/auto_attach.rs::maybe_trigger_reconnect`).
  - Reconnecting 에 들어갈 때 옛 연결의 소켓을 바로 닫는다(`ConnectionWorkers::close_socket`). 열어 두면 응답이 멈췄던 서버가 돌아온 직후 옛 연결을 살아 있는 점유자로 보고 새 attach 를 `already_attached` 로 거절한다.
  - 재연결에 성공하면 살아 있던 surface 는 scrollback/local id 를 그대로 유지한 채(survivor mapping, `merge_survivor_mapping`) 연결만 새로 맺는다. 사용자가 그 행으로 돌아오면(엣지) 백오프 대기 없이 바로 한 번 더 시도한다.
  - 다른 client 가 그 원격 workspace 를 점유 중이면 재연결을 멈추고 `occupied` 안내를 남긴 채 행을 바로 **연결 끊김** 상태로 둔다(아래 "점유로 거절된 대상"). `remote_workspace_missing`·`mirror_workspace` 도 바로 멈춘다.
- <a id="점유로-거절된-대상"></a>**점유로 거절된 대상**: attach 가 다른 client 의 점유로 거절되면 그 연결 대상(attach 프로필과 원격 workspace id)의 자동 연결을 막는다. 첫 연결과 재연결, 양보 설정의 값에 관계없이 같다.
  - 행 다시 고르기, 창 포커스 복귀, 예약된 재시도, 그 행을 쓰는 요청, 상대의 점유 해제, 앱 재시작으로는 다시 붙지 않는다. 같은 대상의 다른 행도 막히고, 그 행이 진행하던 자동 연결과 예약된 재연결도 바로 끝난다. 사용자가 요청한 연결은 이어진다. 다른 대상은 영향을 받지 않는다. 표지는 강제 끊김과 같은 `remote-force-detached.toml` 의 `occupied` 목록에 저장한다.
  - 명시적 연결(연결 버튼·메뉴·원격 연결 팝업·`tasty remote connect`)이 표지를 지운다. 그 연결도 거절되면 다시 막는다.
  - 거절은 첫 Control 의 사유 필드로만 알아본다. 오류 문구에 `already_attached` 가 들어 있어도 점유 거절로 보지 않는다.
  - 점유자가 자기 직전 연결이면 막지 않고 백오프로 다시 시도한다. 서버가 옛 연결을 아직 정리하지 못한 경우다. 점유자 번호와 서버의 `instance_id` 가 모두 직전 연결과 같을 때만 자기 연결로 본다. 서버가 재시작한 뒤 다른 client 가 같은 번호를 받을 수 있기 때문이다. 이 앱의 다른 행이 점유자면 안내만 남기고 막지 않는다.
  - 시간 초과·전송 오류·서버 재시작은 평소 재연결 규칙을 따른다.
- **재연결 시간 창**: 전송의 끝이 확정된 뒤 앱이 다음 회차에 그 끝을 관측해 재연결로 분류한 때(`enter_reconnecting` 이 넣는 `ReconnectSlot.started`)부터 설정 `[remote_attach] reconnect_timeout_secs`(설정 창 General › Remote attach 의 `Keep reconnecting for`, 기본 300초, 0~3600초, 범위를 벗어난 파일 값은 300으로 되돌린다)이 지나도 연결하지 못하면 재연결을 멈추고 행을 **연결 끊김** 상태로 바꾼다. toast 는 띄우지 않고 연결 팝업이 알린다. 0이면 앱이 그 끝을 재연결로 분류하는 즉시 연결 끊김이 된다. 연결 끊김 행은 사용자가 다시 활성화하면 연결한다. 시간 창은 재연결 예약과 함께 연결 결과를 받기 전(`drain_auto_attach_results`)과 준비된 연결을 설치하기 전(`poll_pending_mirror_installs`)에도 확인한다(`end_expired_reconnect_windows`). 시간 창이 끝난 뒤 준비된 연결은 설치하지 않고 행을 연결 끊김으로 둔다.
- **상태**: 행의 세션 상태는 `Connected` · `Reconnecting` · `Disconnected` 셋이다(`tasty_remote::client_session::SessionState`).
- **보이면 연결, 사용자가 끊은 행은 명시적 연결로만**: 화면에 띄운 행은 바로 연결한다(`first_connect_due`). 사용자가 끊은 행은 다시 활성화해도 연결하지 않고, 팝업·메뉴·원격 연결 팝업의 연결처럼 명시적으로 연결하면 그 표지를 지운다. 서버가 강제로 끊은 행(사유가 `workspace_gone` 이 아닌 `force_detached`)도 재연결 구간 없이 같은 표지를 받는다(관측 단계 `src/app/attach/attach_client/round_intake.rs` 가 표지를 쓰고 처리 단계의 `stop_saved_row` 가 멈춘다).

### 저장된 원격 행의 표시

연결되지 않은 저장된 원격 행은 toast 대신 연결 팝업과 표지로 상태를 보인다. 재연결 시작·성공·포기는 toast 를 띄우지 않는다. 팝업 내용과 표지는 갤러리 "Saved remote workspace" 절과 같은 공용 위젯이다.

- **연결 팝업**(`src/adapters/ui/popup/kinds/remote_row.rs`, 내용은 `tasty_ui_widgets::remote_row_popup`): 행이 연결되지 않은 동안 그 workspace 범위로 workspace 영역 가운데에 뜨고, 연결되면 닫힌다. 포커스를 가져가지 않고 바깥 클릭으로 닫히지 않는다. 폭은 360(배율 적용, workspace 영역보다 넓으면 줄인다)이다.
  - 이번 실행에서 형상이 있었던 행은 마지막 화면 위에 scrim 을 깔고 띄운다(같은 `remote_row` 팝업을 범위를 덮는 모양으로 연다). scrim 이 포인터를 받아 아래 터미널은 hover·클릭을 받지 않고, scrim 이 덮일 때 그 행에서 연 파일 핸들러 picker 와 링크 툴팁을 닫는다. picker 는 연 요청의 출처 workspace 를 기록한다. 사용자 조작은 그때의 활성 workspace, 출처 surface 를 준 요청(IPC `file_handler.dispatch` 의 `origin_surface_id` 등)은 그 surface 의 workspace 다. 연결돼 있던 저장 행이 끊기면 사용자가 다른 workspace 에 있어도 그 행에서 연 picker 를 그때 닫는다. picker 는 열 때 그 행의 연결 여부를 함께 기록하므로, 한 번도 그려지기 전에 끊겨도 첫 동기화에서 닫힌다. 이미 끊긴 행에서 연 picker 와 로컬 workspace 에서 연 picker 는 남는다. 형상이 없던 행은 빈 workspace 에 scrim 없이 띄운다(`remote_row` 의 선언 모양). 연 동안 행이 끊겨 모양이 바뀌면 팝업을 닫고 다른 모양으로 다시 연다.
  - 제목과 본문은 상태에 따라 연결 중, 연결 전, 연결 실패(이유), 재연결 중, 재연결 포기, 사용자가 끊음, 원격이 끊음, 보류, 다른 곳에서 닫힘(`remote.row.popup.closed_title`) 중 하나다. 갈래는 `popup_kind` 가 정한다.
  - 원격이 끊음은 이번 실행에서 원격 Tasty 가 그 행을 강제로 끊은 경우다. 제목은 사용자가 끊음과 같은 Disconnected 이고 본문은 `remote.row.popup.server_body` 다. 보류는 그 행이 끊긴 것이 아니라 같은 원격 workspace 의 강제 끊김 표지로 막힌 경우다. 본문은 `remote.row.popup.held_body` 이고 제목은 마지막 화면 위면 Disconnected, 빈 workspace 면 Not connected 다. 원격이 끊은 행이나 보류된 행을 사용자가 직접 끊으면 사용자가 끊음 문구로 보인다. 첫 연결 중이거나 아직 붙지 않은 행(빈 workspace)을 사용자가 끊어도 같다. 빈 workspace 모양 그대로 제목 Disconnected, 본문 `remote.row.popup.user_body_stay`, 연결 버튼이 보이고, 사이드바 상태어는 disconnected 다(IPC `remote_state` 는 `not_connected`).
  - 원격이 끊은 행이라는 기억은 실행 중에만 있고 저장하지 않는다. 다시 시작하면 저장된 강제 끊김 표지만 남아, 그 대상의 행은 모두 보류(Not connected, `held_body`, Connect)로 보인다. 막힘과 자동 연결 여부는 이 갈래와 상관없이 위 강제 끊기 규칙을 따른다.
  - 필드는 attach 프로필과 원격 workspace 다. 원격 workspace 는 번호로 보인다. 원격 이름은 저장하지 않는다.
  - 버튼은 Connect·Reconnect 이고 `Intent::SavedRow{Connect}` 를 팝업 출처로 보낸다. 시도 중이면 spinner 와 Connecting·Reconnecting 문구로 끈다. 다른 곳에서 닫힌 행은 형상 유무와 관계없이 그 자리에 켜진 Close locally(`remote.row.menu.close_local`, 행 메뉴와 같은 문구)를 그리고, 누르면 그 행 ID로 `Intent::SavedRow{CloseLocally}` 를 보낸다(`remote_row_popup_action`). 행 메뉴의 Close locally와 같아 확인 없이 행을 이 Tasty에서 없애며, 연결이나 원격 닫기를 시작하지 않는다.
- **사이드바 카드**: 카드의 원격 줄은 상태어(`remote.row.state.*` 등)를 붙이고 연결되지 않은 동안 원격 색을 뺀다. 연결되지 않은 행은 바쁨 수를 세지 않고, 시도 중이면 시도를 시작한 시각부터 로딩 표시를 그린다. 연결 실패 안내는 카드 툴팁에 프로필 → 원격 workspace 와 이유로 보인다.
- **상태바**: 연결 끊김 행은 재연결 중처럼 원격 색을 빼고 `status_bar.remote_disconnected` 상태어를 붙인다.
- **거절 안내**: 배너는 없다. 팝업과 카드가 같은 이유를 보인다.
- **다른 곳에서 닫힌 행**: 이번 실행에서 원격 workspace 가 없다고 확인된 행이다. 연결돼 있던 동안 다른 곳에서 닫혀 재연결이 `remote_workspace_missing` 으로 끝난 행과, 첫 연결이 같은 이유로 끝난 행이 모두 해당하며 형상 유무와 상관없다. 다시 활성화해도 자동으로 연결하지 않고, 팝업은 다른 곳에서 닫힘 갈래로 버튼을 Close locally 로 바꾸고 메뉴의 Connect·Reconnect 는 끈다(`row_closed_elsewhere`). 그 행을 쓰는 요청은 연결을 시도하지 않고 바로 `remote_workspace_missing` 으로 거절한다. 이 표지는 메모리에만 있고 저장하지 않는다. 다시 시작하면 그 행은 아직 붙지 않은 행이고 Connect 가 켜진다.

### 저장된 원격 행을 쓰는 요청

IPC·CLI·plugin 요청이 연결되지 않은 저장된 원격 행을 쓰려 하면 그 행을 연결하고, 연결될 때까지 요청을 기다리게 한 뒤 이어서 실행한다(`src/app/attach/auto_attach/row_use.rs`). 게이트(권한·rate limit)를 지난 뒤에 판정하므로 거절될 요청이 연결을 일으키지 않는다. 연결된 행의 요청은 그대로 실행한다.

- **연결을 일으키는 메서드**: `terminal.spawn`·`attach.agent_target`(workspace·pane·surface), 입력(`surface.send`·`send_key`·`send_combo`·`send_to`·`send_wait_idle`, `terminal.tell`), 원본 읽기(`surface.screen_text`·`read_since_mark`·`set_mark`), 구조 변경(`split`·`tab.create`·`tab.move`·`tab.close`·`pane.close`·`surface.close`·`surface.close_self`·`terminal.kill`·`surface.file.open`·`markdown.navigate`), `mirror.git.query`, `file_handler.dispatch`. 대상은 요청의 workspace·pane·tab·surface 인자로 찾는다. 재시작 뒤 아직 붙지 않은 행에는 pane·tab·surface 가 없으므로 workspace 인자를 받는 메서드만 닿는다.
- **연결하지 않는 메서드**: 조회(`workspace.list`·`tree`·`surface.list`·`terminal.state` 등)와 원격 목록 조회(`remote.workspaces`·`remote.refusals`), 로컬 메타·훅·알림, 행 정보 변경(`workspace.update`·`workspace.move`), `remote.disconnect`, 이미 연결을 기다리는 `attach.agent_call`, 위 목록에 없는 메서드. 목록을 조회해도 행은 연결되지 않는다. 연결은 그 행을 쓰는 요청, 화면에 보이게 된 행, 아래 명시적 연결 요청만 일으킨다.
- **화면에 보이면 연결**: 아직 붙지 않은 행은 화면에 보이게 되면 요청 없이 바로 연결을 시작한다(재시작 뒤 복원된 활성 행, 창 포커스 전환, 이웃 행 선택). 위 "보이면 연결" 항목과 같다.
- **연결 대기**: 그 행을 쓰는 요청은 연결을 시작하고 아래 상한까지 기다린 뒤, 연결되면 같은 요청을 실행한 결과로, 연결하지 못하거나 거절되면 이유를 담은 오류로 답한다.
- **대기 상한**: 35초(`ROW_WAIT_LIMIT`, `attach.agent_call` 의 응답 상한과 같다). 연결을 기다리는 요청은 64개까지 둔다.
- **오류**: 연결하지 못하면 `-32000` 과 `data: {reason, workspace_id}` 로 답한다. plugin host-call 은 같은 코드와 메시지를 받는다(`data` 없음). `reason` 은 다음 중 하나다.
  - `window_parked`: 그 행을 가진 창이 닫혀 있다(parked engine). 연결하지 않고 바로 답한다. 창을 여는 것은 포커스를 바꾸는 동작이라 요청으로 하지 않는다.
  - `user_disconnected`: 사용자가 이 실행 중 그 행의 연결을 끊었다. 그 행을 쓰는 요청은 다시 붙이지 않는다. 아래 `remote.connect` 로 명시적으로 연결한 뒤 쓴다.
  - `occupied`: 다른 client 의 점유로 거절돼 그 연결 대상이 막혔다([점유로 거절된 대상](#점유로-거절된-대상), 재시작 뒤 저장된 표지 포함). 다시 붙이는 방법은 `user_disconnected` 와 같다.
  - `server_detached`: 원격 Tasty 가 그 행이나 같은 연결 대상의 다른 행을 강제로 끊어 그 행이 막혔다(위 강제 끊기 절, 재시작 뒤 저장된 표지 포함). 사용자가 그 행을 다시 끊으면 `user_disconnected` 로 바뀐다. 다시 붙이는 방법은 `user_disconnected` 와 같다.
  - `remote_workspace_missing`(바로 답함): 이번 실행에서 원격 workspace 가 없다고 확인된 행이다(위 "다른 곳에서 닫힌 행"). 첫 연결 실패 뒤 다른 이유의 행은 요청이 한 번 더 연결을 시도하지만 이 행은 시도하지 않는다. `remote.attach` 도 같다.
  - `connect_timeout`: 상한 안에 연결되지 않았다.
  - 연결 실패 안내와 같은 이름: `self_instance`·`profile_missing`·`unresolved`·`remote_workspace_missing`·`mirror_workspace`·`incompatible`·`target_changed`.
  - `busy`: 연결을 기다리는 요청이 상한만큼 있다.
- 연결 뒤 대상 surface 가 원격에서 사라졌으면 다시 실행한 요청이 "없는 대상" 오류로 끝난다. 연결한 뒤에는 지금의 mirror 규칙을 따른다(예: mirror 를 대상으로 한 `terminal.spawn` 은 거절하고 원격 자식은 `attach.agent_target` → `attach.agent_call` 경로다).
- **같은 연결 대상의 `remote.attach`**: 프로필과 원격 workspace id 가 저장된 원격 행과 같으면 새 mirror 를 만들지 않고 그 행을 연결한다. 응답은 `{attaching, remote_workspace, workspace_id, saved_row: true, run}` 이다. 이미 연결된 행이면 `attaching: false` 와 성공으로 끝난 `run` 을, 이미 연결 중인 행에 합류해도 `run` 을 주며, 그 시도가 끝나면 같은 결과(연결되면 성공, 연결 끊김·첫 연결 실패면 그 이유로 실패)를 남긴다. 재연결 중인 행에 합류하면 재연결 구간이 끝날 때까지 기다린다. 손실 뒤 재동기화(Resync) 중인 행에 오면 그 재동기화에 합류해, 다시 살아나면 성공으로, 재동기화가 실패해 재연결 끝에 연결하지 못하면 그 이유로 실패로 끝난다. 위의 `window_parked`·`user_disconnected`·`server_detached` 는 같은 오류로 답한다. 연결해도 그 행은 저장된 원격 행으로 남는다.
- **명시적 연결 요청 `remote.connect`**: `{workspace_id}`(저장된 원격 행의 로컬 id, CLI `tasty remote connect --workspace <id>`)로 그 행을 연결한다. 사용자나 원격 Tasty 가 끊은 행도 그 표지를 지우고 붙으며, 그 뒤 그 행을 쓰는 요청은 다시 보통 행처럼 처리된다. 이미 연결된 행이면 연결을 시작하지 않으므로 표지를 지우지 않는다. 연결이 설치되기 전에 서버가 강제로 끊으면 `run` 은 실패로 끝난다. 응답은 `{attaching, workspace_id, run}` 이고 `remote.attach` 의 저장 행 합류와 같이 이미 연결된 행이면 `attaching: false` 와 성공으로 끝난 `run`, 연결 중인 행이면 그 시도에 합류한 `run`, 아니면 새 시도의 `run` 을 준다. 재연결 중인 행은 사용자의 연결 버튼처럼 새 재연결 구간을 시작한다. 다만 진행 중인 시도가 있으면 그 시도에 합류하고 재연결 구간은 새로 열지 않는다. 그 시도가 직전 연결을 자동 요청으로 잇는 연결을 이미 보내는 단계면 합류하지 않고 새 명시적 시도로 바꾼다. 이때 재연결 중인 행은 새 재연결 구간을 시작하고 `run` 은 새 시도의 결과를 받는다. 합류한 시도는 명시적 연결로 올라가지만, 지금 구간이 끝나면 다른 시도처럼 거둬진다. 그 행에 연결 끊김으로 멈추기로 정한 일이 미뤄져 있으면(위 강제 끊기 절) 멈춤 뒤에도 이 연결이 이어지고 `run` 은 그 결과로 끝난다. 바로 거절하는 경우는 `-32000` 과 `data.reason` 이 `not_a_saved_row`(저장된 원격 행이 아님: 로컬 workspace·에이전트 mirror·없는 id), `remote_workspace_missing`, `window_parked` 일 때다. 이 메서드 자체는 위 "연결을 일으키는 메서드" 목록에 들지 않아 `user_disconnected`·`server_detached` 로 막히지 않는다. 포커스는 옮기지 않는다.
- **`remote.disconnect`**: 저장된 원격 행이면 아직 붙지 않은 행도 성공으로 답한다. 응답은 `{disconnected, already_disconnected, workspace_id, remote_workspace, previous_state}` 이다. `disconnected` 는 이번 호출이 연결이나 진행 중인 시도를 끊었는지를 뜻하고 끝 상태를 뜻하지 않는다. `previous_state` 는 호출 전 `remote_state` 이름이다. 호출 전 상태가 `connected`·`reconnecting`·`connecting` 이거나 취소할 시도가 있으면 연결과 시도를 끊고 `disconnected: true, already_disconnected: false` 로 답한다. 상태는 시도를 취소하기 전에 읽는다. 호출 전 상태가 `disconnected`·`failed`·`not_connected` 이고 취소할 시도가 없으면 `disconnected: false, already_disconnected: true` 로 답하고 끊음 표지만 남긴다. 다른 곳에서 원격 workspace 가 닫힌 행도 이 경우다. 아직 붙지 않은(`not_connected`) 행도 표지가 걸려 자동으로 연결하지 않는다. 행은 남는다. 다시 붙이려면 `remote.connect` 를 쓴다. 같은 대상의 `remote.attach` 는 `user_disconnected` 로 거절된다.
- **`workspace.list`**: 저장된 원격 행에 `remote_state` 를 싣는다. 값은 `connected` · `connecting`(첫 연결 중) · `reconnecting` · `disconnected` · `failed`(첫 연결이 실패해 다시 열기를 기다림) · `not_connected` 이고, 저장된 행이 아니면 `null` 이다. 조회는 연결을 일으키지 않는다.

IPC `remote.attach` 등 에이전트가 붙인 저장되지 않은 mirror 는 재연결 대상이 아니라 끊기면 바로 정리된다. 상세: [`dev-guide/attach-behavior` "GUI 자동 재연결 스코프"](../../dev-guide/attach-behavior.md#gui-자동-재연결-스코프) / ["재연결 시 세션 상태 보존"](../../dev-guide/attach-behavior.md#재연결-시-세션-상태-보존).

### 연결 레코드

IPC 서버는 숫자 포트 파일 옆에 연결 레코드를 함께 게시한다. 경로는 포트 파일 경로 + `.record-v2`(기본 `~/.tasty/tasty.port.record-v2`, `--port-file P`면 `P.record-v2`)이고 내용은 tasty-network `tasty-net-identity`의 JSON 한 줄 `{"port", "token", "instance_id"}`이다. 토큰과 인스턴스 ID는 인스턴스를 시작할 때마다 새로 만든다. 숫자 포트 파일과 일반 `tasty port` 출력은 숫자만 담는다. 로컬 일반 요청도 연결마다 첫 줄에 레코드의 토큰을 보낸다.

- 포트 파일의 실제 경로가 데이터 폴더의 `device_key`와 같으면 게시를 거절한다. 다른 폴더의 같은 이름은 허용한다.
- 게시 순서: notify 정리 → (숫자 포트 파일의 게시 잠금 아래서) 이전 레코드를 같은 폴더의 숨은 이름으로 옮겨 둠 → 레코드 → 숫자 포트 파일. 새 숫자는 새 레코드보다 먼저 보이지 않는다. 잠금은 게시하는 쪽끼리만 차례를 세우고 읽는 쪽은 막지 않으므로 읽는 쪽에는 두 틈이 보인다. 이전 레코드를 옮겨 둔 뒤 새 레코드를 쓰기 전까지는 레코드 없이 이전 숫자만 보여, 그때 찾은 dialer는 숫자만 게시한 판으로 볼 수 있다. 새 레코드를 쓴 뒤 숫자를 바꾸기 전까지는 새 레코드와 이전 숫자가 함께 보인다. 숫자 포트 파일을 쓰지 못한 시작은 같은 잠금 안에서 먼저 쓴 레코드를 지우고 옮겨 둔 이전 레코드를 되돌린 뒤 실패한다(이름만 바꿔 되돌리므로 이전 인스턴스가 아직 살아 있으면 그 종료 정리가 지운다. 옮겨 둔 사이에 이전 인스턴스의 종료 정리가 이미 끝났으면 되돌린 레코드는 남는다. 잠금 안이라 그사이 다른 인스턴스가 게시한 레코드를 덮지 않는다). 레코드를 쓰지 못하면 숫자 게시를 중단하고 이전 레코드를 복원한다. 원격 기기 키가 없어도 로컬 연결 인증은 유지한다. 이전 레코드를 옮기지 못하거나, 숫자 포트 파일의 링크 대상이 그 레코드 파일이거나 레코드가 숫자 포트 파일을 가리키는 링크이면(두 대상이 같은 위치인지는 [경로 해석](../../concepts/path-resolution.md)의 `same_location`으로 본다) 숫자를 쓰지 않고 시작이 실패한다. 레코드를 다루지 않는 숫자 전용 게시(`publish_port_file_to`·`write_port_file_to`)는 이 검사를 하지 않는다. 숫자 포트 파일을 쓰지 못한 시작의 되돌림(새 레코드 지우기·이전 레코드 되돌리기)이 실패하면 경고 로그만 남기고 쓰기 오류로 끝나므로, 그때는 새 레코드나 숨은 이름의 이전 레코드가 남을 수 있다. 그 밖의 경로로 끝난 시작은 자기 포트 파일 이름 옆의 레코드를 없애거나 숫자 포트 파일과 같은 인스턴스로 맞춘다. 레코드는 지정한 포트 파일 이름 옆에 놓이므로, 서로 다른 이름이 링크로 같은 숫자 파일에 닿으면 다른 이름 옆의 이전 레코드는 그대로 남는다. 게시·권한·잠금은 `ConnectionRecord::publish`가 맡아 Unix에서 레코드 파일 0600, 기본(Tasty 관리) 경로의 부모 폴더 0700을 건다. 사용자 지정 `--port-file` 경로에서는 부모 폴더 권한을 바꾸지 않는다. 데이터 폴더 안을 지정한 경우는 기기 키 준비가 그 폴더를 이미 0700으로 두므로 기본 경로처럼 레코드를 쓴다. 그 폴더가 현재 사용자 소유이고 그룹·기타 비트가 없으며 소유자 rwx가 모두 있을 때만 레코드를 쓰고, 그 밖의 권한에서는 시작을 거절한다. 잠금 파일 `<레코드>.lock`은 정리 뒤에도 남는다.
- 정리: 서버 Drop이 숫자 포트 파일보다 먼저 `RecordPublication::retire`로 자기 게시분만 지운다. 새 인스턴스가 바꾼 레코드는 그대로 둔다.
- `tasty port --record`(도움말 `cli.help._root.port.arg.record.help`: "포트 번호만 출력하는 대신 연결 레코드 출력(포트, 토큰, 인스턴스 ID가 담긴 JSON 한 줄)")는 레코드를 권한 계약대로 읽어(Unix: 링크를 따르지 않고 열어 일반 파일·현재 사용자 소유·그룹·기타 비트 없음, Windows: 재분석 지점을 따르지 않고 열어 재분석 지점·일반 파일 아님을 거절하고, 소유자가 현재 사용자 SID이며 DACL이 보호되어 있고 상속되지 않은 그 SID의 FullControl 항목 하나뿐인지 본다. tasty-network가 레코드를 이 형태로 게시한다) 한 줄로 출력한다. 그 포트의 인스턴스가 끝났으면 `tasty port`와 같이 종료 코드 3이다. 실패 문구는 포트 파일과 같은 키(`cli.port_file.no_instance`·`cli.port_file.invalid_contents`)다.
- dialer(`tasty_remote::ssh::discover_remote_endpoint`)는 레코드를 먼저 찾는다: subcommand `tasty port --record`, 관례 파일 `~/<.tasty|.tasty-debug>/tasty.port.record-v2`. 원격 명령이 돌았지만 레코드가 없거나 읽히지 않으면(레코드를 게시하지 않는 옛 판) 같은 모드로 숫자 발견을 한 번 더 한다. 연결 실패·시간 초과·취소·끝난 인스턴스는 다시 보지 않는다. 프로필의 명시 `port_file`은 레코드 경로로 읽고 숫자만 있으면 숫자 포트만 낸 판으로 본다(다른 경로로 넘어가지 않는다).
- **판이 맞지 않는 상대(비호환)**: 상대가 레코드 없이 숫자 포트만 게시했거나(레코드를 게시하지 않는 옛 판), handshake 에서 옛 판 응답이나 판 거절(`legacy_protocol`·`unsupported_protocol`)을 받으면 연결하지 않고 다시 걸지도 않는다. GUI 의 저장된 원격 행은 연결 실패 갈래로 보이고(재연결 중이었으면 바로 연결 끊김) 이유는 `incompatible`, 문구는 `remote.row.reason.incompatible`("{} 프로필이 가리키는 Tasty가 이 Tasty와 호환되지 않아 연결하지 않았습니다.")다. CLI 가 직접 handshake 하는 `tasty remote attach`(`--into-gui` 없는 SSH·프로필 attach)는 `cli.attach.incompatible`("원격 Tasty가 현재 Tasty와 호환되지 않아 attach하지 않았습니다") 한 줄을 `Error:` 접두 없이 stderr 에 쓰고 종료 코드 1 로 끝난다. `--target-port` 없이 `--into-gui --profile` 로 기존 workspace 에 붙이면 GUI 가 터널을 열어 연결하므로, CLI 는 접수 응답과 실패한 연결 결과를 stdout 에 JSON 두 줄로 쓰고 종료 코드 1 로 끝난다. `--target-port` 를 함께 주면 그 포트로 직접 붙는 `attach.into_gui` 가 되어 CLI 는 접수 응답만 쓰고 뒤의 handshake 결과를 기다리지 않는다(결과는 응답의 `run` 으로 조회한다). 반대로 옛 판이 이 판에 붙으면 이 판은 `legacy_protocol` 로 거절하고, 옛 판은 그 거절 문구를 보인다. handshake 가 비교하는 것은 릴리스 번호가 아니라 스트림 프로토콜 판(`proto`)이다. 두 Tasty 의 이 판이 같아야 attach 할 수 있다.
- dialer는 레코드의 포트와 토큰, 이 기기의 키(데이터 폴더의 `device_key`)로 handshake v2(proto 2)를 건다. 토큰은 레코드 파일과 `tasty port --record`의 stdout에만 있고 로그·오류·진단에는 없다(토큰의 `Debug`·`Display`는 가린 값, 발견 진단은 stdout을 싣지 않음).

### 원격 요청 채널

handshake v2로 연 원격 요청 채널(`purpose = request`, tasty-network `RequestClient`)은 attach 링크 없이 혼자 열 수 있는 요청-응답 채널이다. 원격 기기와 데스크톱 모두 이 채널로 워크스페이스 목록과 상태를 읽고 워크스페이스를 만든다(`tasty_remote::browse`·`tasty_remote::create`).

- 받기와 광고: IPC 서버는 연결 레코드의 토큰과 기기 서명을 통과한 요청 채널을 받는다(`TastyDomain::accept_request`). handshake challenge는 capability `net.request`(`remote_link::NET_REQUEST_CAPABILITY`)를 싣는다. 거는 쪽은 상대 caps에서 이 이름을 보고 요청 채널을 연다.
- 요청 채널은 `workspace.overview`와 `workspace.create`, 그리고 노드 사이의 요청 `network.configure`·`network.apply`·`network.release`·`network.relay`·`network.pull`([네트워크 노드](../network-nodes/index.md))를 받는다. 나머지는 `-32601`이다. 노드 사이의 요청은 IPC 명령 큐에 넣지 않고 연결 스레드가 답한다. `network.relay`로 넘겨받은 `system.info`만 큐에 넣는다. 목록과 점유 정보는 같은 시점의 값이다. 이전 응답에 없는 `version`, `description`, `pane_count`도 읽을 수 있다. 생성 인자는 선택 문자열 `name`·`cwd`와 `inherit_cwd`("none" 또는 surface 번호 객체)만 허용한다. 여기에 선택 문자열 `idempotency_key`를 더할 수 있다(아래 "만들기의 멱등 키"). 다른 인자는 큐에 넣기 전에 `-32602`로 거절한다. 응답 하나는 한 프레임(1 MiB)에 들어야 하며 초과하면 `net.response_too_large`로 답한다.
- `workspace.overview` 요청은 연결 스레드가 새로 만들어 IPC 명령 큐로 주 스레드에 보낸다. 원격이 보내는 것은 메서드 이름과 `params`뿐이라 세션 토큰 같은 봉투 필드를 실을 수 없고(만들기의 멱등 키만 예외다), 호출자는 포워딩 포트의 일반 JSON-RPC와 같은 `Local`이다. 신뢰 경계는 attach와 같은 SSH와 handshake이며 별도 권한 검사는 없다. 주 스레드는 로컬 요청과 같은 경로로 답하므로 GUI에서는 모든 창과 창 없는(parked) 세션을 읽는다. 창이 OS 이벤트를 기다리는 동안에는 App이 돌아올 때까지 그 요청이 기다린다.
- 만들기의 멱등 키: 서버는 `workspace.create`의 `params.idempotency_key`를 떼어 요청의 멱등 키로 쓴다. 같은 기기가 같은 키와 같은 인자로 다시 요청하면 새로 만들지 않고 처음 만들기의 답을 준다. 처음 만들기가 진행 중이면 그 답을 기다린다. 키는 보낸 기기별로 나뉜다. 문자열이 아니거나 비었거나 너무 긴 키는 `-32602`다. 데스크톱의 거는 쪽(`tasty_remote::create::send_create`)은 만들 때마다 새 키를 싣고, 5초(`PROBE_TIMEOUT`) 안에 답이 없으면 같은 채널에서 같은 키로 한 번 더 물어 25초(`CREATE_REASK_TIMEOUT`)까지 기다린다. 둘의 합은 서버의 기본 응답 기한과 같다. 키를 모르는 판의 서버는 키가 든 요청을 실행하지 않고 거절하므로 키 없이 한 번 다시 보내며, 이때는 다시 묻지 않는다. 채널이 끊겼거나 이 시간도 넘긴 뒤 사용자가 다시 만들면 새 키라서 workspace가 하나 더 생길 수 있다.
- 응답 기한: 요청마다 이 연결의 무응답 끊김 시간(설정 `heartbeat_timeout_secs`, 기본 30초, 10~600초)을 응답 기한으로 싣는다. 기한 안에 실행되지 않았으면 `-32067`, 실행을 시작했지만 답이 없으면 `-32061`이다. 거는 쪽의 호출 시간 제한이 더 짧으면(예: Android 앱 10초) 거는 쪽이 포기한 뒤에도 서버는 이 기한까지 그 요청을 기다린다. 명령 큐가 차 있으면 `-32065`, 서버가 종료 중이면 `-32000`이다.
- 자원과 수명: 채널 하나는 연결 스레드 하나와 라이브러리 heartbeat 스레드 하나, IPC 연결 자리(동시 연결 상한 256을 다른 연결과 함께 쓴다) 하나를 쓴다. 요청은 채널마다 순서대로 하나씩 처리한다. 채널은 거는 쪽이 닫거나, 무응답 끊김 시간 동안 아무 프레임(Ping 포함)도 오지 않거나, 서버 프로세스가 끝날 때 닫히고 그때 연결 자리를 돌려준다. 그 밖의 절대 수명 상한은 없다. 서버 쪽에서 채널이 닫히면 거는 쪽의 다음 호출은 채널 종료(`Closed`) 또는 쓰기 오류(`Io`)로 끝난다.
- 옛 판: 요청 채널을 받지 않는 서버는 handshake를 `domain` 사유로 거절하고 `ext`의 코드로 `request_unsupported`(`tasty_attach_protocol::REQUEST_UNSUPPORTED`)를 싣는다. 거는 쪽은 이 코드로 "원격 Tasty가 요청 채널을 받지 않음"을 판정한다.
- 검증: 처리기는 `src/adapters/production/tcp_ipc_server/tests/request_channel_tests.rs`, 수락·광고·종료는 같은 폴더의 `handshake_tests.rs`, 연결 자리 반환은 `first_request_tests.rs`, 실행 중 서버와의 비교는 `tests/attach_same_combo/attach_request_channel_loopback.rs`가 본다.

### 원격 포트 발견 실패 진단

포트 발견(`crates/tasty-remote/src/ssh/mod.rs` 의 `discover_remote_record`·`connect_attach`, 실제 발견은 tasty-net-ssh. auto fallback 체인 subcommand→file-unix→file-windows)이 전 단계 실패하면 `PortDiscoveryError` 로 원인을 6분류한다 — **원격 stderr 문자열 매칭에 의존하지 않는다**(원격 로케일에 따라 문자열이 달라져 신뢰 불가, 실측: 한국어 "그런 파일이나 디렉터리가 없습니다" / 영어 "No such file or directory"). 대신 ssh(1) exit code 로 로케일 독립적으로 판정한다:

- **SSH 연결 자체 실패**(exit 255, 시그널 종료, 로컬 ssh spawn 실패) — 네트워크/인증 문제.
- **원격 인스턴스 미실행**(그 외 비정상 종료 — 원격 명령까지는 도달했다는 확정 신호) — 관례 위치에 포트 파일이 없거나 `tasty port` 가 실패. 이 저장소가 다루는 attach 실패의 대다수를 차지하는 케이스.
- **원격 인스턴스 종료 확정**(subcommand 단계의 `tasty port` 가 종료 코드 3으로 끝남) — 원격 tasty 가 포트 파일 옆 `tasty.instance` 로 그 포트를 쓴 인스턴스가 끝났다고 판별했다(아래 "남은 포트 파일"). 추정이 아니라 원격의 판별이라 auto 체인은 여기서 멈춘다. 파일 모드로 넘어가면 같은 남은 파일을 판별 없이 읽어 죽은 포트를 돌려주기 때문이다. 셸 감지(`tool remote-profile detect`)는 이 응답을 subcommand 모드가 동작하는 것으로 본다. 이 판별이 없는 옛 원격 tasty 는 종료 코드 1로 끝나 위 "원격 인스턴스 미실행" 추정과 fallback 이 그대로 적용된다.
- **포트 파싱 실패**(exit 0, stdout 을 포트 숫자로 못 읽음) — 연결·명령은 성공했지만 출력이 이례적(원격 tasty 버전 불일치 등).
- **취소**(사용자가 조회를 끊음 — `SshCancel`) — 확정 사실이라 대표 에러 선택에서 최우선.
- **타임아웃**(상한 안에 아무 답도 오지 않음) — 무응답 호스트(패킷이 조용히 버려지는 IP·방화벽 DROP·꺼진 머신), 보이지 않는 프롬프트 대기, 또는 체인 전체 예산 소진. 아래 "연결 시도 상한" 참고. `SshConnectionFailed` 로 접지 않고 따로 두는 이유는 ① 사용자가 취할 조치가 다르고(도달성/회선 점검 vs 인증·호스트키 점검), ② 타임아웃 kill 도 시그널 종료라 접으면 원격발 시그널 종료와 뭉개지기 때문이다.

각 분류는 `lang/{en,ko,ja,zh-Hans}.toml` `[ssh.port_discovery]` 의 번역된 문구로만 노출된다 — 원격 raw stderr·내부 명령(`cat`/`type`)·포트 파일 경로는 에러의 `Display` 에 담기지 않고 생성 시점에 `tracing::debug!` 로만 로그된다(`PortDiscoveryError::detail()`).
Auto 체인이 전 단계 실패하면 가장 확정적인 분류(취소 > 인스턴스 종료 확정 > 타임아웃 > SSH 연결 실패 > 인스턴스 미실행 > 파싱 실패 순)를 대표 에러로 고른다 — 한 단계가 무응답이면 다른 단계의 "연결 실패" 는 앞 단계에서 시간을 써서 남은 시간이 부족해진 결과일 수 있어 대표로 삼으면 오도한다 — 마지막 단계 에러만 남기면 정보량이 가장 적은 사유가 노출되던 문제를 막는다.
이 분류는 tasty_remote::ssh 의 `discover_remote_record`·`connect_attach`·`discover_remote_endpoint` 와 이를 쓰는 `tasty_remote::transport::AttachWay` 를 공유 소비하는 모든 경로(GUI 원격 워크스페이스 추가 팝업, `tasty remote check`/`remote workspaces`/`tool attach`, IPC `remote.workspaces`/`remote.attach`, 자동 재연결)에 동일하게 적용된다.

### 연결 시도 상한 (no-hang)

포트 발견은 **무기한 블록하지 않는다.** 상한이 없으면 무응답 호스트에서 연결 수립이 OS 기본 SYN 재시도(리눅스 `tcp_syn_retries=6` ≈ 127초)에 맡겨지고, auto 체인은 그 대기를 3배로 곱한다. 상수는 `tasty-net-ssh` 에 있고 `crates/tasty-remote/src/ssh/mod.rs` 가 다시 내보내며(소비자가 진행 표시/문구를 같은 값에 맞출 수 있게), 세 겹이 각각 다른 구간을 덮는다. TCP 연결만 제한하면 인증·명령·프롬프트 대기가 남고, 단계별 상한만 두면 auto 체인의 전체 대기가 늘어나므로 연결·단계·전체 예산을 각각 둔다.

| 상수 | 값 | 덮는 구간 |
|------|-----|-----------|
| `SSH_CONNECT_TIMEOUT` | 10초 | ssh(1) `-o ConnectTimeout` — 연결 수립(TCP + 배너). ssh 가 홉마다 적용하므로 ProxyJump 다단도 홉별로 이 상한을 받는다. |
| `PORT_DISCOVERY_STEP_TIMEOUT` | 20초 | ssh 자식 프로세스 1개의 프로세스 레벨 상한. `ConnectTimeout` 이 못 보는 구간(인증 핸드셰이크, 원격 명령 실행, `BatchMode=no` 로 뜬 프롬프트 대기)까지. 넘기면 kill + wait 로 좀비 없이 거둔다. |
| `PORT_DISCOVERY_TOTAL_TIMEOUT` | 45초 | tasty-net-ssh 의 `discover_remote_port` / `detect_port_mode` **호출 1회 전체**. 각 단계는 `min(단계 상한, 남은 예산)` 만 받고 예산이 소진되면 남은 단계는 ssh 를 띄우지 않고 즉시 타임아웃 — auto 체인(3단계)이나 명시 `port_file`(`cat`→`type` 2회)에서 총 대기가 단계 수만큼 곱해지는 것을 막는다. |

무응답 호스트 실측: auto 체인 ~30초(3 × 연결 상한), 최악 45초. 45초는 저수준 발견 **한 번**의 예산이다. 레코드 조회가 다시 볼 수 있는 실패(원격 인스턴스 미실행·포트 파싱 실패)로 끝나 숫자 발견으로 넘어가면 그 숫자 발견은 새 45초 예산으로 시작하므로, 소비자 한 번의 대기는 최악 두 예산의 합이다(타임아웃·연결 실패는 넘어가지 않는다). 이 예산은 **포트 발견/감지 경로를 공유하는 모든 소비자**에 같은 값으로 적용된다 — GUI 원격 워크스페이스 추가 팝업, 도구 메뉴 > Remote connections 재감지, `tasty remote workspaces`/`remote check`/`tool attach`/`tool remote-profile detect`, IPC `remote.workspaces`/`remote.attach`/`remote.profile.detect`, 그리고 저장된 원격 행의 연결·재연결 워커.

**사용자 지정을 기본값보다 우선한다**: 프로필 `extra_options` 에 `ConnectTimeout=<초>` 를 직접 넣으면 그 값이 적용된다(ssh(1) 은 같은 키의 **먼저 나온 값**을 쓰고, tasty 는 기본값을 `extra_options` 뒤에 붙인다). 느린 회선/다단 ProxyJump 에서 상향하는 수단이다. 전체 예산(45초)은 프로필로 조정하지 않는다.

### 무응답 끊김 시간

상대의 프레임을 일정 시간 받지 못하면 연결을 끊는다. 시간은 `config.toml` 의 `[remote_attach] heartbeat_timeout_secs` 로 정한다. 기본값은 30초, 범위는 10~600초이며 범위를 벗어난 파일 값은 30으로 되돌린다. 인터넷 경유처럼 짧은 정체가 있는 회선은 값을 늘린다.

- 새 연결부터 적용한다. 재시작은 필요 없고 이미 열린 연결은 그대로다. 파일을 직접 고치면 다음 시작 때 읽는다.
- 서버와 GUI client 가 각자 자기 설정을 쓰고 협상하지 않는다. 끊는 쪽은 프레임을 받지 못하는 프로세스이고 그 프로세스의 값을 쓴다. 설정을 읽지 않는 CLI attach 쪽은 30초다.
- 설정 창의 General › Remote attach 서브탭(`src/view/settings/ui/tabs/remote_attach.rs`)에서 `Disconnect after` 로 바꿀 수 있다. 같은 서브탭의 `Keep reconnecting for` 는 [재연결 시간 창](#저장된-원격-행의-연결과-재연결)이다. 범위를 벗어난 입력은 확정할 때 경계값으로 맞춘다. 디자인↔본체 매핑은 [design-gallery-mapping](../../design/systems/design-gallery-mapping.md) 의 Remote attach 절.

세부 계약은 [Attach 메커니즘](../../dev-guide/attach-behavior.md#무응답-제한-설정)에 있다.

### 남은 포트 파일

인스턴스가 비정상 종료하면 `tasty.port` 와 `tasty.instance` 가 남는다. `tasty port` 는 포트 파일과 같은 폴더의 `tasty.instance` 를 읽어, 그 기록이 같은 포트를 적었는데 기록한 PID 가 없거나 시작 시각이 다른 프로세스(PID 재사용)면 포트를 출력하지 않는다. stderr 에 포트 파일이 남은 것이라고 알리고 종료 코드 3(`tasty_remote::ssh::PORT_COMMAND_EXITED_INSTANCE_CODE`)으로 끝난다. 판별은 두 번째 실행이 쓰는 것과 같은 `tasty_ipc::instance_file` 이다.

- 인스턴스 파일이 없거나(옛 버전, headless 실행, 다른 폴더를 가리키는 `--port-file`), 읽지 못하거나, 다른 포트를 적었거나, 아직 포트를 적지 않았으면 판별하지 않고 지금처럼 포트를 출력한다.
- 원격의 `file-unix`·`file-windows` 모드와 프로필의 명시 `port_file` 은 `tasty port`(`--record` 포함)를 거치지 않아 이 판별이 없다. 그 경우는 아래 "원격 포트의 리스너 없음" 이 알린다.
- 일반 CLI 요청은 남은 포트 파일이어도 연결을 시도한다. 다만 `tasty.instance` 가 부팅 중(살아 있는 프로세스, 포트 없음)이라고 말하면 기록을 쓴 때부터 최대 10초까지 IPC 서버를 기다린 뒤 포트 파일을 읽는다. 연결이 실패한 뒤에만 같은 판별을 해, 끝난 인스턴스의 포트 파일이면 "Is tasty running?" 대신 포트 파일이 남은 것이라고 알린다.

### 원격 포트의 리스너 없음

`ssh -L` 은 로컬 리스너를 먼저 열기 때문에 원격 포트에 받을 프로세스가 없어도 터널 수립은 성공한다. 이 경우 터널을 지난 첫 요청에서 ssh 가 `channel N: open failed: connect failed: …` 를 stderr 에 쓰고 로컬 연결을 닫는다. 터널은 ssh stderr 를 사용자 stderr 로 그대로 넘기면서 이 줄을 표시하고, 요청이 응답 없이 끊긴 연결(EOF·재설정·중단)로 실패했고 이 줄이 나왔으면 "원격 포트에 리스너가 없다(원격 tasty 가 실행 중이 아니거나 포트 파일이 오래됐다)" 로 알린다(`ssh.tunnel.listener_absent`, `remote check` 는 `cli.remote_check.listener_absent`).

- 판정에 쓰는 `open failed: connect failed` 는 ssh 클라이언트가 거절 사유 코드를 바꾼 고정 문자열이라 원격 OS·로케일과 무관하다. 그 뒤의 사유 문구는 원격 OS 가 만들어 보지 않는다. 판정은 실패한 뒤에만 하며 줄을 최대 0.5초 기다린다. 성공 경로의 지연은 없다.
- 리스너는 있지만 응답이 IPC 가 아니면(다른 서비스) 이 줄이 없어 기존 IPC 실패 안내가 나온다.
- 적용 경로: `tasty remote check`·`remote workspaces`·`remote new-workspace`, GUI 를 거치지 않는 `tasty remote attach`·`tasty tool attach`, IPC `remote.attach` 의 새 workspace 생성(`--into-gui --new-workspace`)과 기존 workspace 연결(`--into-gui --workspace`), 저장된 원격 행의 연결·재연결, GUI 원격 브라우저 팝업의 목록 단계.
- GUI는 목록을 조회한 상대의 인스턴스 ID를 기억한다. 생성과 attach 때 프로필을 다시 읽더라도 handshake 상대가 달라지면 작업을 중단한다. 생성 요청의 응답이 없을 때 자동으로 다시 만들지 않는다.
- 새 workspace 는 이어지는 `workspace.create` 실패도 분류한다. 엔드포인트가 준비된 뒤의 첫 attach 연결은 연결 작업자(`queue_connection`)가 맡는다. SSH attach 의 리스너 없음 판정은 라이브러리 handshake 오류(`HandshakeError::RemoteListenerAbsent`, `tasty_remote::ssh::listener_absent_port`)에서 읽으며, 연결 실패를 문자열로 바꾸기 전에 분류한다. 이 작업자는 IPC `remote.attach` 두 경로, 저장 행 연결·재연결, 원격 브라우저 팝업의 연결이 모두 지나며, 터널이 없는 연결(`--target-port`, loopback)은 분류하지 않는다.
- 터널이 준비 전에 끝나면(인증 거절 등) ssh 가 마지막에 쓴 stderr 를 넘기는 스레드를 최대 0.5초 기다린 뒤 오류를 돌려줘, 원인 줄이 오류보다 먼저 나온다. 파이프를 물려받은 다른 프로세스(ProxyCommand 등)가 남아 그동안 닫히지 않으면 기다리지 않고 돌려준다.

### 원격 생존 확인

`tasty remote check --profile <name>` — 원격 인스턴스가 *지금 살아있는지* 단발 판정. 포트 발견만으론 stale 포트 파일을 오판할 수 있어, 터널 수립 후 인증된 요청 채널로 `workspace.overview` 1회 응답까지 받아야 alive(exit 0)다. 응답의 버전과 워크스페이스 수를 출력한다. 실패(거부/EOF/타임아웃)는 dead(exit≠0). 원격 `tasty port` 가 남은 포트 파일을 판별하면 터널을 열기 전에 실패하고, 터널을 연 뒤 리스너가 없으면 위 "원격 포트의 리스너 없음" 안내로 실패한다. 세 단계 모두 상한이 있어 무응답 호스트에서도 단발 판정이 성립한다 — ① 포트 발견은 위 "연결 시도 상한", ② 터널 ready-probe 5초, ③ 요청 채널 5초(`tasty_remote::browse::PROBE_TIMEOUT`).

### 원격 워크스페이스 브라우징 (Browse)

원격 목록 조회는 인증한 채널에서 `workspace.overview`를 한 번 호출한다. 워크스페이스 ID와 이름, 설명, pane 수, 작업 수, 점유자와 그 양보 여부(`ws_yields`)를 한 응답에서 읽는다. 구판 응답이 설명과 pane 수를 보내지 않으면 빈 설명과 0을 사용한다.

이 능력은 **CLI(`remote workspaces`)와 IPC method(`remote.workspaces`) 양면**으로 노출된다(에이전트 기능 기준 — 에이전트가 CLI 없이 소켓만으로도 브라우징 가능). 둘 다 동일한 코어(`tasty_remote::browse`)를 공유하며, 블로킹 SSH I/O 는 호스트 IPC 경로에서 **워커 스레드**로 돌려 이벤트루프를 막지 않는다. RA02 원격 추가 팝업의 우측 목록이 이 출력을 데이터 소스로 소비한다. IPC `remote.workspaces`가 실패하면 -32050으로 답하고, 문구는 `remote browse failed: <바깥 문맥>: <원격의 원인>` 처럼 원인 체인까지 담는다(`remote.attach` 생성 실패와 같은 형식).

### 원격 요청의 세션 토큰

로컬 세션 토큰(`TASTY_SESSION_TOKEN`)은 발급한 인스턴스에서만 유효하다. 원격 요청은 연결 레코드의 토큰과 기기 서명으로 인증한다. 요청 채널에는 메서드 이름과 인자만 보내며 발급받은 로컬 세션 토큰을 전달하지 않는다.

### 원격 attach (IPC — focus 중립)

현재 워크스페이스를 제공하려면 사이드바 빈 곳을 오른쪽 클릭하고 원격 워크스페이스 추가를 연다.
프로필을 선택한 뒤 **현재 워크스페이스 제공**을 켜고 화면에 표시된 이름을 확인한 다음
**제공 요청**을 누른다. 이 항목은 기본적으로 꺼져 있고 로컬 워크스페이스에서만 보인다.

로컬 워크스페이스를 상대 GUI에서 열려면 제공 장비에서 다음 명령을 실행한다.

```sh
tasty remote attach --into-gui --reverse --profile office --workspace 42
```

터미널 하나만 제공하려면 **현재 워크스페이스 제공**을 켜고 **터미널 #번호만 제공**을 선택한다.
CLI에서는 `--workspace` 대신 터미널의 Surface 번호를 위치 인자로 지정한다.

```sh
tasty remote attach 513 --into-gui --reverse --profile office
```

로컬 전용 IPC `remote.offer_surface`는 `profile`과 `surface_id`를 받는다.
제공 장비에서는 그 터미널만 점유하고, 수신 장비에서는 터미널 한 개가 들어 있는 미러로 표시한다.
원본 워크스페이스의 다른 탭과 분할은 공유하지 않는다.

첫 명령의 42는 제공 장비의 워크스페이스 번호다. 로컬 전용 IPC `remote.offer_workspace`는
`profile`과 `workspace_id`를 받는다. 승인 요청은 상대 Tasty 안에 나타난다.
거절하거나 60초가 지나면 점유하지 않는다. 한 번 허용하면 기존 화면을 유지하면서 원격 행이 추가된다.
`run.result`의 성공은 상대가 제안을 승인했다는 뜻이다. 프로필이 이 인스턴스 자신을 가리키면 요청은 접수되고 run이
`cannot offer to this instance`로 실패한다. 실제 점유 상태는 제공 장비의 `attach.list`에서 확인한다.
다른 미러와 저장된 원격 행은 제안할 수 없다. 네트워크가 끊기면 제공 장비가 재연결 설정 시간 안에 다시 제안한다.
수락할 때는 매번 승인이 필요하다. 같은 기기·인스턴스와 워크스페이스가 돌아오면 미러 자리를 재사용한다.
직접 연결을 해제하거나 `--no-reconnect`로 시작한 경우에는 다시 제안하지 않는다.

IPC method `remote.attach` { `remote_workspace`, `profile` }(CLI `tasty remote attach --into-gui --workspace <id> --profile <name>`) — 권한 토큰 없이 세션 토큰 호출자도 부른다. 선택한 원격 워크스페이스를 **로컬 mirror 로 attach**(호스트가 워커 스레드에서 SSH 터널을 세우고 mirror 를 재구성).
**focus 중립**이 핵심: 이 IPC/에이전트 경로는 mirror workspace 를 *조용히 생성만* 하고 focus 를 그 ws 로 옮기지 않는다(`active_workspace` 불변).
새 mirror 로의 focus 이동은 **사용자 입력 경로 전용 별도 단계**(RA02 팝업에서 사용자가 확정할 때)이며, release IPC 에는 focus 변경 API 가 없다([포커스 정책](../../design/policies/focus.md)).
회신은 즉시 `{attaching:true}`(`attempt`·`run` 포함)다. 같은 프로필·원격 workspace 의 저장된 원격 행이 있으면 그 행에 합류해 `attempt` 없이 `run` 만 싣고, 이미 연결된 행이면 `attaching:false` 다. 연결 결과는 [`run.result`](#연결-결과-조회)로 읽고, mirror 는 비동기로 나타나므로 `tasty list workspaces`(세션 토큰이면 `surface.read` 필요)로 확인한다: mirror 워크스페이스는 행에 `[mirror]` 가 붙고(`remote-ws (id:7) [mirror] (1 panes)`), `workspace.list` IPC 응답에는 `mirror: true` 로 실린다. 저장된 원격 행이면 `remote_row`(`profile`·`remote_workspace`)가 함께 실리고, 아니면 `null` 이다.

호출자가 알아야 할 동작:

- **받는 창**: 마지막으로 포커스된 창이다. 호출자는 창을 고를 수 없다. 포커스가 앱 밖으로 나가도 이 창은 그대로다. 받을 창이 하나도 없으면(macOS 백그라운드 최소화 등으로 engine 이 모두 parked 일 때) `-32602`(`no engine is available to receive a mirror`)로 응답한다. `attach.into_gui` 는 같은 상태에서 첫 parked engine 에 접수해 `{queued:true}` 로 응답한 뒤 run 이 `mirror creation has no originating View` 로 실패한다. mirror 가 생기지 않는 것은 같고 실패를 받는 자리만 다르다.
- **앞선 시도 교체**: 같은 대상(`profile`·`remote_workspace`)의 수동 요청이 아직 끝나지 않았으면 새 요청이 앞선 요청을 취소하고, 앞선 요청의 run 은 `cancelled` 로 끝난다. 연결을 마친 mirror 는 건드리지 않는다. GUI 원격 추가 팝업의 연결은 이 수동 요청 표지가 없어 교체 대상이 아니다. 이미 점유된 원격 workspace 에 요청하면 점유자가 [양보](#양보-우선)를 밝히지 않은 한 run 이 실패한다.
- **실패**: 기존 workspace 는 접수 응답 뒤에 실패하므로 `run.result` 의 `state: failed` 와 `result` 로 받는다(닫힌 포트, 없는 프로필, 없는 원격 workspace, SSH 인증 실패). `new_workspace:true` 는 생성까지의 실패를 오류 응답 `-32050` 으로 받는다. 생성 성공을 응답한 뒤의 attach 실패(대상 바뀜·비호환·점유 등)는 run 이 없어 호출자에게 전달되지 않고 호스트 로그에만 남는다(SSH 너머 자기 자신은 `remote.refusals` 에도 남는다). 어느 쪽이든 mirror 행과 터널이 남지 않는다.
- **SSH**: ssh 는 호출자가 아니라 호스트 프로세스에서 호스트의 환경·agent 로 실행되고 stdin 은 닫혀 있다. 호출자에게 프롬프트가 전달되는 경로는 없다.
- **정리**: 에이전트가 붙인 mirror 는 저장된 행이 아니라서 끊기면 재연결 없이 바로 정리된다. 원격 workspace 를 남기고 mirror 만 떼려면 `tasty remote disconnect --workspace <mirror id>`(IPC `remote.disconnect`)를 쓴다. 대상은 원격 id 가 아니라 이쪽 mirror workspace id 이고, 응답의 `remote_workspace` 로 나중에 `remote attach --into-gui --workspace <원격 id>` 를 다시 부른다. mirror 워크스페이스를 `close workspace` 로 닫을 수는 없다. 마지막 surface 를 닫으면(`tasty close surface`, `surface.write` 필요) 원격 workspace 가 함께 닫히고 mirror 도 사라진다.
- **plugin 호스트 호출**: 메서드 표는 plugin 을 막지 않지만 App 층 처리는 외부 IPC 전용이다. plugin 이 호스트 호출로 `remote.attach`·`remote.refusals`·`remote.workspaces`·`remote.disconnect` 를 부르면 권한 거절 없이 `-32017` 을 받는다. `attach.into_gui` 만 호스트 호출을 처리한다. plugin 프로세스가 외부 IPC 로 부르면 토큰 없이 접속하므로 Local 로 처리된다.

### 원격 워크스페이스 추가 팝업 (GUI picker — 사용자 경로)

위 브라우징/attach 능력을 **로컬 사용자가 직접 조작**하는 GUI 표면.
사이드바에서 **카테고리 헤더 우클릭(카테고리 on) / 새 워크스페이스(+) 버튼 우클릭 · 빈 배경 우클릭(그룹·플랫 모드 공통) → "원격 워크스페이스 추가"** 로 연다(`remote_attach` headless 팝업, 680×460 2-pane).
워크스페이스 카드 우클릭에는 없다(카테고리 ON/OFF 에 따라 노출 위치가 갈리도록 재배치 — [사이드바 화면](../sidebar/index.md#화면) 참고).
좌측은 `tasty-attach` 프로필 목록(remote_tool 이 편집하는 같은 스토어를 **소비만** 함), 우측은 선택 프로필의 원격 워크스페이스를 **4상태**(initial / connecting / error+retry / loaded[+empty])로 표시한다.
조회 시도와 확인한 상대 인스턴스는 `tasty_remote::browser`의 세션이 소유한다. SSH 터널은 요청마다 새로 열고 응답을 받으면 놓는다. 팝업은 요청 ID와 표시 값만 보관하고, App이 원 engine·View를 확인한 결과를 전달받는다.
이미 타 client 가 점유한 원격 ws 는 Tag `attached` 의 `in use` 표시 + 선택 불가다. 점유자가 [양보](#양보-우선)를 밝힌 행은 `in use` 표시를 유지한 채 마우스와 키보드로 고를 수 있고, 표시의 툴팁이 연결하면 상대가 끊긴다고 알린다. mirror 행은 언제나 고를 수 없다. inactive 프로필은 Tag `warning` 이다. 두 칩은 자체 채움이 있어 선택 행에서도 바뀌지 않는다. 선택 행의 상태 점은 `status-dot-*-active` 색이다.

**Connect 확정 = 사용자 동작 → focus 이동**: 원격 workspace를 골라 Connect하면 팝업은 `BrowserRequest::Connect`를 사용자 의도로 전달한다. App은 원 browse의 engine·window·View identity를 확인하고, 그 대상의 mirror 설치 요청에 사용자 활성화 의도를 고정한다. 조회 터널은 연결에 넘기지 않으며, SSH 대상은 연결 작업자가 같은 프로필로 attach 경로(SSH 전송)를 새로 연다. 그사이 프로필 대상이 바뀌면 고른 번호가 다른 Tasty 의 workspace 를 가리킬 수 있으므로, 목록을 받은 요청 채널의 handshake 상대 인스턴스 ID 와 attach handshake 상대의 인스턴스 ID 를 대조해 다르면 attach 결과를 읽기 전에 연결을 놓고 실패(`transport::TargetChanged`)로 끝낸다. 이 실패는 거절 사유 `target_changed`(`transport::REJECTED_TARGET_CHANGED`)를 싣는다. 팝업 연결에서는 run 결과와 연결 실패 토스트의 상세에 프로필 이름을 넣은 안내(`remote.row.reason.target_changed`, 목록을 다시 열어 고르라는 문장)가 보이고, 팝업이 같은 대상의 형상 없는 저장 행을 넘겨받아 붙인 연결이면 그 행에도 같은 이유(`target_changed`)의 안내가 남는다. IPC `remote.attach` 의 `new_workspace:true` 도 생성 때 본 상대와 같은 대조를 한다. 그 경로는 run 과 사용자 활성화 의도 없이 시작하고 거절이 생성 성공을 응답한 뒤라 run·토스트·행이 없어, 다른 생성 뒤 attach 실패와 같이 호스트 로그에만 남는다. 팝업에서 고른 대상의 저장 행에 mirror 형상이 남아 있으면 그 행의 재연결 경로로 붙이고, 이때 이 선택이 새로 시작하는 연결 시도도 같은 대조를 한다. 다르면 행은 같은 이유(`target_changed`)의 안내와 함께 **연결 끊김** 으로 남고 자동으로 다시 시도하지 않는다. 이미 진행 중인 시도에 합류하면 그 시도를 그대로 쓴다. 목록 없이 시작하는 저장된 원격 행의 연결(행 선택, 연결 버튼, `remote.connect`)과 자동 재연결은 대조하지 않고 지금 프로필을 따른다. loopback 대상은 그 포트에 바로 붙는다. 설치가 완료되고 원 View와 선택 generation이 여전히 유효할 때 새 mirror를 선택하며, IPC `remote.attach`의 선택 중립 경로와 구분한다. 자기 인스턴스 연결은 handshake 가 거절한다.

**같은 연결 대상의 저장된 원격 행**: 고른 프로필과 원격 workspace 가 저장된 원격 행과 같으면 새 행을 만들지 않는다. 형상이 남은 행은 그 행의 재연결로 붙인다. 형상이 없는 행은 팝업 연결이 그 행을 넘겨받는다(`take_over_saved_row`). 진행 중인 자동 첫 연결을 취소하고 행 토큰을 바꿔 늦은 결과를 낡은 것으로 만든 뒤, 팝업 연결을 그 행의 진행 중 시도로 둔다. 연결이 끝날 때까지 행은 연결 중(`connecting`)이고, 그 행에 보류한 요청과 합류한 `remote.attach` run 은 팝업 연결의 결과로 끝난다. 설치 대기열에 들기 전에 실패하면 첫 연결 실패로 끝난다.

**조회 중(connecting) 사용자 조작 + 정리 계약**: Remote의 `poll_browsers`가 조회 시작 뒤 **20초**(`BROWSE_DEADLINE`) 경과를 관측하면 원 attempt에 취소를 요청하고 timeout 실패 값으로 전환한다. App과 팝업은 원 View·요청 ID가 일치하는 결과만 error 상태(+ Retry)로 표시한다. UI의 경과 표시도 같은 기한 상수를 사용하지만 취소와 worker 수명의 소유자는 Remote다.
그 전에 사용자가 직접 중단할 수 있다. 조회 중 footer의 "중단"은 팝업을 닫지 않고 원 요청을 취소해 initial로 돌아간다. 헤더 × / Esc, 다른 프로필 선택도 해당 요청의 취소를 보낸다.
Remote는 원 attempt의 SSH 취소와 터널 회수를 요청하고 worker의 실제 종료·join을 관측한다. 취소 요청을 자식 프로세스 회수 완료로 간주하지 않는다. 늦은 결과는 원 attempt/session 검사로 폐기하고, 함께 도착한 터널도 Remote의 회수 경로로 넘긴다([터널 수명](../../dev-guide/attach-behavior.md)).

**"+ 새 워크스페이스" 행 — 원격에 만들어서 붙는 경로**: loaded 목록의 **첫 행**은 원격에 이미 있는 워크스페이스가 아니라 `+ 새 워크스페이스` 다. 이 행을 고르고 확정하면 새 요청 채널을 열어 상대가 조회한 인스턴스와 같은지 확인한 뒤 원격에 `workspace.create` 를 보내고(답이 늦으면 [같은 멱등 키로 다시 묻는다](#원격-요청-채널)), 그 응답의 ws id 를 **기존 Connect 와 똑같은 attach 지점**으로 넘긴다. 이름/cwd 를 묻는 UI 는 없다 — 원격의 기본값(`type`=terminal, 기본 이름)을 쓴다. 클라이언트는 원격 파일시스템 경로를 모르므로 cwd 를 지어내지 않는다(명시 지정은 IPC/CLI 쪽 몫). cwd 상속 원본은 client 가 `workspace.create` 의 `inherit_cwd` 인자로 정한다.

- 팝업을 연 창의 포커스 surface 가 **같은 원격**의 mirror 터미널이면 그 원격 surface id 를 싣는다(`{"surface": N}`). 같은 원격인지는 그 mirror 세션을 연결한 attach 프로필 이름이 팝업의 프로필과 같은지로 정한다. mirror 세션에는 서버 `instance_id` 가 없기 때문이다.
- client `inherit_cwd` 설정이 꺼져 있으면 `"none"` 을 싣는다.
- 같은 원격인지 판정할 수 없으면(포커스가 로컬 surface, 프로필 없이 붙은 mirror, 다른 프로필) 싣지 않는다. 그때 원격은 자기 포커스 surface 와 자기 설정으로 정한다(fallback).

- **버튼이 아니라 목록 행**이다. 이웃 ws 행과 같은 select-then-confirm 을 따르고 확정은 footer 가 한다 — 그때 primary 라벨이 `Connect` → `Create & connect` 로 바뀐다. 목록 안의 행인데 혼자만 클릭 즉시 실행되면 그 자체가 상호작용 불일치이고, 원격을 **변경하는** 동작 직전의 되돌릴 수 있는 순간도 사라진다.
- **구분은 세 채널 동시** — `plus` 글리프 · accent 라벨 · 행 아래 1px 구분선. 색 하나로만 구분하지 않는다. 글리프는 ws 행의 status-dot 과 **같은 폭 슬롯** 안에서 center 되어, 이름 열의 좌측 정렬선이 아래 행들과 픽셀 동일하다.
- **키보드**: 목록이 뜬 뒤 ↑/↓ 가 새 행을 1번으로 삼아 행을 옮기고, 고를 수 없는 행(양보하지 않는 점유, mirror)은 건너뛴다. 양 끝에서는 반대쪽 끝으로 돈다(convert·preset 목록 popup 과 같은 관례). 선택이 없을 때 ↓ 는 첫 행, ↑ 는 마지막 행을 고르고, 옮긴 행이 보이도록 스크롤한다. Enter 는 footer 확정과 같다. 생성 중에는 키도 받지 않는다. 목록 안 탐색 키라 `KeybindingSettings` 대상이 아니다.
- **원격 ws 가 0개여도 이 행은 나온다.** loaded 렌더 경로가 하나라서, 목록이 비면 caps 헤더 + 이 행 하나 + muted 한 줄로 degrade 한다(전용 center-state 는 없다). 그때는 이 행이 **미리 선택**돼 있어 pane 이 뜬 순간부터 확정 버튼이 살아 있다 — 빈 원격이 막다른 길이 아니다.
- **생성 왕복 중 / 실패는 행 안에서** 표현한다. 팝업의 `start_create`는 생성 중이거나 준비되지 않았으면 요청을 추가하지 않고, 준비된 요청 ID로 `BrowserRequest::Create`를 큐에 넣는다. App은 원 engine·window·View identity를 확인한 뒤 Remote에 실행을 맡긴다. 진행 중 attempt는 팝업이 아니라 `tasty_remote::browser`의 세션이 소유하며, 생성 워커에는 프로필, 조회한 인스턴스 ID, 원 attempt token을 넘긴다. Remote도 진행 중 attempt가 있으면 새 생성을 오류로 거절한다.
  생성 대기는 Remote의 `poll_browsers`가 35초(`CREATE_DEADLINE`) 경과 시 취소하고 실패 값으로 돌린다. 연결에 쓸 5초와 요청 채널에서 답을 기다리는 시간(위 "만들기의 멱등 키")을 더한 값이며, 포트 발견과 터널에 5초를 넘게 쓰면 답을 기다리는 시간이 그만큼 준다. 취소는 답을 기다리는 채널도 닫는다. 취소 요청을 worker 종료·회수 완료로 간주하지 않는다.
  생성 중에는 행의 글리프가 스피너로, 라벨이 "워크스페이스 만드는 중…"으로 바뀌고 확정 버튼은 비활성이다. 아래 목록은 이름을 `text-muted`로 읽을 수 있게 두고 선택만 막는다. App이 원 View를 확인하고 팝업이 같은 요청 ID인지 확인한 결과만 표시한다. 실패하면 행 하단에 원격 메시지와 "다시 시도"가 붙고, 응답에 유효한 워크스페이스 ID가 없으면 `remote_attach.create_failed_generic`로 안내한다. **팝업은 열린 채 기존 목록을 유지한다.**
  실행·시간 제한은 [`browser.rs`](../../../crates/tasty-remote/src/browser.rs)와 [`browse.rs`](../../../crates/tasty-remote/src/browse.rs), 원 View 전달은 [`remote_browser.rs`](../../../src/app/remote/remote_browser.rs), 요청·표시 값은 [`remote_attach.rs`](../../../src/adapters/ui/popup/kinds/remote_attach.rs)가 담당한다.

**알려진 제약 (이 경로 한정)**:

- **생성은 성공했는데 attach 가 실패하면 원격에 워크스페이스가 남는다.** 정리 수단은 원격의 `workspace.close` IPC, 또는 mirror 안에서 마지막 surface 를 닫아 원격 ws 를 purge 시키는 기존 경로다(아래 "역반영 대신 강제 detach").
- **레이아웃을 저장하는 원격에서는 그 워크스페이스가 재시작 후에도 남는다.** 원격이 만든 것은 mirror 가 아닌 일반 워크스페이스라 원격의 구조 journal 에 저장된다(비영속 제외 대상은 로컬 mirror 뿐 — 아래 절). 즉 이 기능은 **원격의 영속 상태를 늘린다**: 무심코 여러 번 확정하면 원격에 워크스페이스가 계속 쌓인다.
- `inherit_cwd` 인자를 모르는 옛 원격은 그 인자를 무시하고 자기 포커스로 상속한다. `"none"` 도 지켜지지 않는다.
- self(loopback) attach 거절은 그대로 적용된다 — 새 ws 를 만들었더라도 대상 포트가 자기 자신이면 attach 되지 않는다(생성만 되고 끝). debug 와 release 모두 같은 사전 검사를 거친다.

### 원격 자식 에이전트

mirror 를 `--workspace`(숫자 id)나 `--pane` 으로 지정한 `tasty claude spawn`·`tasty codex spawn` 은 자식을 서버에서 서버의 provider 설치·설정·로그인으로 실행한다. client 에서는 그 자식의 mirror surface 가 부모 아래 자식으로 등록되어 `tell`·`children`·`state`·`kill` 을 로컬 자식처럼 쓴다.

- 서버 훅이 보고한 완료는 기존 attach holder 연결로 client 에 돌아와 부모의 완료 로그·Codex 대화에 기록된다. 훅에는 부모 주소나 비밀이 없고, 별도 서버·포트를 열지 않는다.
- 서버의 다른 사용자·도구는 점유 중인 그 자식에 입력하거나 그 자식을 닫을 수 없다. 원격 출처 표지를 꾸민 일반 요청은 host 가 거절한다.
- 연결이 끊긴 동안 자식의 상태는 `unknown` 으로 보이고, 같은 서버 프로세스에 다시 붙으면 쌓인 완료가 한 번 기록된다. 결과를 확정할 수 없는 지시는 성공이나 실패로 단정하지 않고 결과불명으로 답한다. 서버 프로세스가 다시 시작하면 그 전 자식의 결과는 이어지지 않는다.
- `--cwd`·`--profile-file` 은 서버 기준 절대 경로만 받는다. 이 기능이 없는 구 서버의 mirror 에는 자식을 만들지 않고 오류로 끝난다.
- `--cwd` 를 생략하면 자식은 대상 pane 에서 client View 가 선택한 탭의 선택 surface 의 서버 쪽 cwd 에서 시작한다. client `inherit_cwd` 설정이 꺼져 있으면 상속하지 않는다. 새 탭과 같은 규칙이다.

전달·출처·통지 계약은 [Attach 메커니즘](../../dev-guide/attach-behavior.md#원격-자식-에이전트-ipcstreamagent-children), provider 별 동작은 [원격 attach 자식](../../plugins/remote-attach-children.md)에 있다.

### 저장된 원격 행과 mirror 내용

원격 attach의 mirror 내용(pane·tab·surface 형상)은 연결 세션의 projection이며 로컬 journal 구조에 포함되지 않는다. journal snapshot과 호환 export의 로컬 canonical 모델은 mirror를 일반 workspace로 저장하거나 복원하지 않는다.

사용자가 원격 연결 팝업에서 프로필을 골라 붙인 workspace는 **저장된 원격 행**이 된다. 행 하나는 journal의 `remote_rows` 항목(이벤트 `remote_row.set`·`remote_row.removed`)으로 저장되며, 값은 이름·부제·설명·카테고리·자리와 연결 대상(attach 프로필 이름, 원격 workspace id)이다. 자리는 사이드바에서 바로 앞에 있는 로컬 workspace(`after`, 없으면 맨 앞)와 저장 행 가운데의 순번(`rank`)이다. 다른 저장 행이나 에이전트 mirror가 생기거나 없어져도 자리는 그대로고, 앞 로컬 workspace가 없어지면(닫기, 마지막 pane을 다른 workspace로 옮긴 교체 이동) 그 앞에 남은 가장 가까운 로컬 workspace 뒤로 바뀐다. 저장 행 하나를 지우면 남은 행의 순번을 화면 순서대로 빈칸 없이 다시 매겨, 뒤에 더한 행이 다시 시작한 뒤에도 뒤에 돌아온다. 이름·설명·카테고리를 바꾸거나 행을 옮기면 같은 항목을 고쳐 저장하고, 행이 닫히면 항목을 지운다. 원격에서 온 이름과 카테고리는 저장된 행의 값을 덮지 않는다. 없는 카테고리를 가리키거나 그 카테고리를 지우면 기본 카테고리로 저장한다. 다시 시작하면 저장된 행이 형상 없는 mirror 행으로 같은 위치에 돌아오고, 마지막으로 선택한 workspace가 그 행이었다면 그 행이 다시 선택된다. 원격 행은 로컬 구조 비교(`DIGEST_EXCLUDED`)에서 뺀다.

IPC `remote.attach`·`attach.into_gui`처럼 에이전트가 붙인 mirror는 저장하지 않는다. 팝업의 선택 프로필·목록·요청 식별자는 View의 비영속 상태다.

### 창 없는 상태(parked)에서의 세션 수명

attach 세션의 수명은 **창(window)이 아니라 engine 에 매인다.** 마지막 창을 닫거나(macOS 는 최소화도) 창은 사라지지만 engine 은 `App.engines` 에 parked 관계로 그대로 살아 있고([multi-window](../../architecture/multi-window.md), [App·Engine·View 상태 소유권](../../dev-guide/app-state-ownership.md) — parked engine 은 레이아웃 슬롯 점유를 유지한다), mirror 워크스페이스와 그 mirror 터미널도 그 engine 안에 남는다. 따라서:

- **parking 만으로는 세션이 끊기지 않는다.** 고아 판정(`detach_orphaned_mirror_sessions`)이 묻는 것은 "창이 있는가"가 아니라 **"그 mirror 워크스페이스를 들고 있는 engine 이 살아 있는가"** 다 — 임시 engine, 창 있는 engine, parked engine 을 모두 본다(`mirror_workspace_engine_alive`). 창 유무로 판정하면 사용자가 창을 최소화했을 뿐인데 원격에 `Detach` 가 나가 점유가 조용히 풀린다.
- **설치를 기다리던 첫 연결은 시작한 창이 park 되면 버린다.** 연결 준비가 끝나 설치를 기다리던 첫 연결(재연결이 아닌 시도)은 시작한 창과 View 가 그대로일 때만 설치한다. 재연결과 Resync 연결의 설치 대기는 창 대신 그 mirror 워크스페이스가 남아 있고 세션 연결 세대가 그대로인지로 판단하므로 park 만으로 버리지 않는다. 창이 없는 동안에는 설치를 미루고 창이 다시 생기면 이어서 설치한다. 재연결 시간 만료나 연결 오류 같은 다른 종료 조건은 park 중에도 그대로 적용된다. 첫 연결을 버릴 때 저장된 원격 행의 진행 중 시도 표지(`Remote.active`)는 행 연결 토큰이 그 시도의 것일 때만 지운다. 그사이 행을 닫거나 끊거나 원격 추가 팝업이 넘겨받았으면 그쪽이 표지를 정리하거나 새 시도가 가진다. 그 행은 다시 보이게 되거나 사용자가 다시 고를 때 연결할 행으로 남아, 창을 다시 열어도 연결 중으로 멈추지 않는다. 그 행을 기다리던 요청은 `window_parked` 로, 합류한 `remote.attach` run 은 같은 이유로 실패로 끝난다.
- **사용자가 mirror 워크스페이스를 직접 닫으면** 어느 engine 에도 그 워크스페이스가 없으므로 고아로 판정되어 기존대로 정리된다 — `Detach` 통지 → 원격 점유 해제 + 저장된 원격 행의 진행 중 시도 표지(`Remote.active`) 해제 + 터널 kill. 두 상황(창이 없어졌을 뿐 vs 워크스페이스가 없어짐)은 이 판정으로 구분된다.
- **정리는 parked engine 에도 동일하게 적용된다.** mirror 워크스페이스 행뿐 아니라 mirror 터미널·mirror busy 엔트리·mesh 프레임 캐시를 함께 걷어내고 `active_workspace` 인덱스를 클램프한다.
  걷어낸 뒤 그 engine 에 워크스페이스가 하나도 없으면(사용자가 로컬 워크스페이스를 다 닫고 mirror 만 남겼던 경우) 기본 터미널 워크스페이스를 다시 만들어 활성으로 삼는다 — 원격이 끊겼다고 사용자 창을 닫지 않고, 워크스페이스 0 개인 창이 다음 redraw 에서 죽지도 않는다(`MainViewState::recreate_workspace_if_empty`, 에이전트가 마지막 surface 를 닫은 경우와 같은 복구 — [Attach 메커니즘](../../dev-guide/attach-behavior.md)).
  정리와 이벤트 적용은 창 있는 engine → parked engine 순으로 같은 범위를 찾는다. 정리가 parked engine 을 빠뜨리면, 그 engine 이 나중에 창에 다시 실릴 때 아무 데도 연결되지 않은 mirror 워크스페이스가 되살아난다. 고아 판정은 임시 engine 까지 찾아 범위가 더 넓다. mirror 워크스페이스가 임시 engine 에만 있으면 세션은 유지되지만 정리와 적용은 그 engine 을 찾지 못한다.
- parked engine 에는 창이 없으므로 정리 시 toast 를 쌓지 않는다(토스트 수명이 wall-clock 기준이라 창 복원 시점엔 이미 만료된다).
- **도착하는 mirror 이벤트도 parked engine 에 즉시 적용된다**([Attach 메커니즘](../../dev-guide/attach-behavior.md)).
  `apply_attach_client_output` 은 적용 대상을 **창 있는 engine → parked engine** 순으로 찾고(`mirror_output_host`), 대상을 찾은 **뒤에야** reader 버퍼를 drain 한다.
  창이 없는 동안 도착한 `Data`/`Resize`/`StructuralDelta`/`Activity`/`Attention`/`Cwd`/`Mesh` 는 그 engine 의 mirror 터미널·매핑·트리에 도착 순서대로 반영되므로, 창 복원 시 mirror 는 이미 최신이고 `remote_to_local` 매핑도 desync 되지 않는다 — 로컬 PTY 출력이 parked engine 에서도 파싱되는 것과 같은 대칭이다.
  어느 engine 에도 워크스페이스가 없으면(고아) drain 하지 않고 두며, 같은 프레임의 고아 정리가 세션째 걷어낸다.
- parked engine 에 적용될 때는 창 표면이 필요한 부수효과만 생략한다 — toast 는 로그로 대체(위와 같은 이유), repaint 요청은 없음(복원 시 새 창이 그 engine 을 그대로 그린다). 상태 변경(터미널 grid·트리·매핑)은 창 유무와 무관하게 항상 적용된다.

## 인터페이스

- **AI Agent / 원격 (CLI)**:
  - `tasty tool attach <name> [SURFACE] [--workspace <id>] [옵션…]` — **tasty-attach 프로필**로 attach(profile-우선 편의 표면). `--list` = tasty-attach 목록만.
  - `tasty remote attach [SURFACE] --profile <name> [옵션…]` — 원격 surface attach. `--profile` 은 **tasty-attach kind**(docs/features/remote-profiles/index.md; ref/inline resolve).
  - `tasty remote attach --workspace <id> --profile <name> …` — 원격 workspace attach.
  - debug 빌드 전용 `tasty remote attach --into-gui --target-port <p> --workspace <ws>` — 호출자가 포워딩한 포트로 실행 GUI 에 mirror(IPC `attach.into_gui`). `--profile`과 함께 쓸 수 없다.
  - `tasty remote attach --into-gui --workspace <ws> --profile <name>` — GUI 가 터널을 직접 열어 mirror(IPC `remote.attach`, focus 중립). 접수 응답을 JSON 한 줄로 출력한 뒤 연결 결과(`run.result`)를 최대 90초 기다려 둘째 줄로 출력한다. 최종 상태가 `succeeded` 가 아니거나 상한 안에 끝나지 않으면 종료 코드 1 이다. 상한을 넘겨도 연결은 계속되며 첫 줄의 `run` 을 `tasty file-handler result --run <run>` 으로 다시 읽는다.
  - `tasty remote attach --into-gui --new-workspace [--name <n>] [--cwd <원격경로>] --profile <name>` — 원격에 워크스페이스를 만들고 mirror(IPC `remote.attach` 의 `new_workspace`). 생성 결과 한 줄을 출력하고 끝난다. run 이 없으므로 mirror 연결 결과는 `tasty list workspaces`(세션 토큰이면 `surface.read` 필요)로 확인한다.
  - `tasty remote check --profile <name>` — 원격 생존 확인(`--profile` = tasty-attach).
  - `tasty remote workspaces --profile <name> [--json]` — 원격 워크스페이스 목록 조회(browse). 호스트가 `127.0.0.1:<port>`인 프로필이면 loopback 직결(터널 없이 로컬 e2e).
  - `tasty remote new-workspace --profile <name> [--name <n>] [--cwd <원격경로>] [--json]` — 원격에 워크스페이스 생성(원격 mutate). 출력 id 를 `remote attach --workspace <id>` 에 넘기면 "만들고 그 자리에서 attach" 가 CLI 만으로 완성된다. `--cwd` 는 **원격 파일시스템** 기준이며 원격이 존재를 검증한다. 원격 active 는 불변(Agent origin).
  - `tasty remote refusals` — 이 인스턴스를 대상으로 해서 거절한 최근 attach 시도와, 연결하지 못한 저장된 원격 행의 안내(IPC `remote.refusals`). 읽기 전용.
  - `tasty remote disconnect --workspace <mirror id>` — 원격 workspace 와 그 프로세스는 남기고 이쪽 mirror 만 뗀다(IPC `remote.disconnect`, mirror 카드의 **워크스페이스 연결 끊기**와 같은 정리). 성공하면 `{disconnected, already_disconnected, workspace_id, remote_workspace}` JSON 을 출력하고(저장된 원격 행이면 `previous_state` 도) 종료 코드는 0 이다. 이미 끊긴 저장된 원격 행이면 `disconnected:false, already_disconnected:true` 이고 stderr 에 이미 끊겨 있어 바뀐 것이 없다는 안내(`cli.remote_disconnect.already_disconnected`)를 쓴다. 없는 id 는 `-32602` 와 `data.reason: "workspace_not_found"`, 저장된 원격 행도 attach 세션이 있는 mirror 도 아닌 workspace 는 `-32602` 와 `data.reason: "not_a_mirror"` 이고 종료 코드는 1 이다. 저장된 원격 행은 `tasty remote connect` 로 다시 연결한다.
  - `tasty remote connect --workspace <local id>` — 저장된 원격 행을 명시적으로 연결한다(IPC `remote.connect`). 사용자가 끊은 행도 다시 붙는다. 접수 응답 한 줄을 출력한 뒤 `run.result` 로 최종 결과를 기다려 두 번째 줄로 출력하고, 최종 상태가 `succeeded` 가 아니거나 90초 안에 끝나지 않으면 종료 코드 1 이다. 바로 거절되면(`not_a_saved_row`·`remote_workspace_missing`·`window_parked`) 오류로 끝난다.
  - `tasty remote detach --workspace <id> | --surface <id> | --all` — 이 인스턴스를 점유한 원격 client 를 강제로 끊는다(IPC `attach.force_detach_workspace`·`attach.force_detach`, GUI 강제 끊기와 같은 경로). `--all` 은 `attach.list` 의 점유를 모두 끊고 호출마다의 응답을 `{"workspaces": [...], "surfaces": [...]}` 로 출력한다. 통지를 받아 처리한 client 는 재연결하지 않는다(위 force-detach). `notified: true` 는 통지를 그 연결의 송신 큐에 넣었다는 뜻이고 전달 보장은 아니다.
- **IPC (`attach.*`)**: `acquire`/`release`(stream 핸드셰이크), `into_gui`, `list`(점유 목록 조회), 원격 자식 에이전트용 `agent_target`·`agent_call`·`agent_commit`·`child_notice`·`child_notices`, 점유를 강제로 푸는 `force_detach`·`force_detach_workspace`(위 force-detach). 표 상세 → [dev-guide/attach-behavior](../../dev-guide/attach-behavior.md#ipc-표면-attach).
- **IPC (`remote.*` — 원격 브라우징/생성/attach, IPC·CLI 양면 — [API 규약](../../dev-guide/api-conventions.md#ipc-메서드를-cli로-제공하는-기준))**: `remote.workspaces` { `profile` } → 원격 ws 목록(browse, 워커 스레드+지연 회신). `remote.attach` { `remote_workspace` | `new_workspace`, `profile`, `name?`, `cwd?` } → 원격 ws 를 로컬 mirror 로 attach(**focus 중립**: mirror 생성만, focus 이동 없음). `new_workspace:true` 면 원격에 워크스페이스를 먼저 만들고 그것을 attach 한다 — `remote_workspace` 와 상호배타이며, 이때만 **생성 완료까지 기다렸다 지연 회신**해 새 `remote_workspace` id 를 돌려준다(기존 ws attach 는 즉시 회신한다). 새 시도를 만든 응답은 시도 번호 `attempt` 를 싣고, 기존 ws attach 는 최종 결과를 조회할 `run` 도 싣는다(위 연결 결과 조회). 기존 ws attach 는 보통 `attaching:true` 이고, 같은 대상의 저장된 원격 행에 합류하면 `attempt` 가 없으며 그 행이 이미 연결돼 있으면 `attaching:false` 다. 자기 자신이 대상이면: loopback·SSH 경로 모두 `new_workspace:true` 는 생성 전에 `-32050` 오류로 끝나고, 기존 ws attach 는 `{attaching:true}` 응답 뒤 비동기 거절이 `remote.refusals` 에 남는다(SSH 경로면 `via_ssh: true`, 위 self-attach 절). `remote.refusals` {} → 자기 포트라서 연결하지 않은 최근 시도 목록(위 self-attach 절). `remote.disconnect` { `workspace_id` } → 그 mirror 의 연결만 끊는다(위 "mirror 닫기와 연결 끊기"). 저장되지 않은 mirror 의 두 번째 호출은 같은 끝 상태에서 `-32602`(`data.reason: "workspace_not_found"`)로 답하고, 저장된 원격 행은 몇 번 불러도 성공이며 이미 끊겼으면 `already_disconnected: true` 로 알린다(위 "저장된 원격 행을 쓰는 요청"). `remote.connect` { `workspace_id` } → 저장된 원격 행을 명시적으로 연결한다(위 같은 절). `remote.attach`·`remote.refusals`·`remote.disconnect`·`remote.connect` 는 권한 토큰을 요구하지 않는다([호스트 호출 계약](../../dev-guide/plugin-permissions.md#토큰-없이도-열려-있는-메서드)). CLI 와 코어 공유 — 조회는 `tasty_remote::browse`, 생성은 `tasty_remote::create`.
- **로컬 self attach**(별도 CLI 프로세스가 포트 파일로 로컬 인스턴스를 mirror): 사용자 mirror 조작 재현 성격이라 release 에 없음 — `tasty debug attach`(debug 빌드 전용, [`dev-guide/debug-ipc`](../../dev-guide/debug-ipc.md)). 같은 머신의 다른 인스턴스에 loopback 주소(`127.0.0.1:PORT`·`localhost:PORT`·`[::1]:PORT`)로 붙는 GUI 원격 연결 팝업·IPC `remote.attach`·저장된 원격 행의 연결은 release 에도 있다(아래 비-목표 절).
- **프로필**: `--profile`/`tool attach` 이 참조하는 tasty-attach 프로필(및 그것이 `ssh_ref` 로 참조하는 ssh 프로필)은 [remote-profiles](../remote-profiles/index.md) 이 관리.

## 원격 파일 다운로드 후 실행

원격(mirror)에서 열 핸들러가 없는 원격 파일 **하나**를 client 로 받아 client 의 로컬 핸들러 설정대로 여는 기능이다. 동기화가 아니다. 받은 파일을 고쳐도 원격 파일은 바뀌지 않는다. 기본 동작이 아니며 사용자가 명시적으로 고를 때만 실행한다.

- **대상**: 일반 파일 하나다. 폴더와 폴더를 가리키는 링크는 서버가 거절하고(`directory`), FIFO·장치·소켓도 거절한다(`not_regular`). 파일을 가리키는 링크는 링크 대상의 내용을 링크 이름으로 받는다.
- **크기 확인**: 1 MiB(1,048,576 바이트)까지는 묻지 않고 받는다. 1 바이트라도 넘으면 조각을 요청하기 전에 한 번 확인을 기다리고, 확인하면 다시 묻지 않고 끝까지 받는다.
- **받는 위치**: Tasty 데이터 홈 아래 `download-run/<실행별 폴더>/<원래 파일 이름>` 이다. 서버가 준 이름의 경로 구성 요소는 지운다. 사용자가 고르는 저장 위치·다운로드 목록·폴더 열기는 없다. 24 시간이 지난 실행별 폴더는 다음 다운로드를 시작할 때 지운다.
- **실행**: 다 받으면 그 파일을 사용자 요청으로 로컬 dispatch 한다. 이후는 로컬 핸들러 설정을 그대로 따르며 원격 전용 분기가 없다. 그 핸들러가 탭을 열면 늘 새 로컬 workspace(자동 이름, cwd 는 실행별 폴더)를 만들어 거기서 연다. 요청한 자리가 mirror 라서 그렇고, 받는 동안 로컬 workspace 로 옮겨도 그 workspace 에 열지 않는다. 받은 파일만의 규칙이 아니라 로컬 파일을 mirror 에 열 때의 일반 규칙이다([파일 핸들러의 열 수 없는 자리](../file-handler/index.md#열-수-없는-자리)). 이 workspace 는 일반 workspace 이며 사용자가 닫는다. 받은 파일은 실행별 폴더 정리로 지워질 수 있다. 그 파일을 가리키던 탭은 재시작 뒤에도 복원되며 해당 kind 의 파일 읽기 실패 처리를 따른다(markdown 은 읽기 오류 상태로 연다).
- **취소·실패**: 확인 단계나 전송 중 취소, 연결 끊김·다른 연결로 교체, 전송 중 원격 파일 변경·교체(`changed`), 로컬 쓰기 실패에서는 받은 부분과 실행별 폴더를 지우고 핸들러를 실행하지 않는다.
- **옛 서버**: attach descriptor 에 `ipc.stream.file-download` 가 없는 서버에는 요청을 보내지 않고 시작 단계에서 실패한다.
- **진입점**: mirror 탐색기 더블클릭, mirror 터미널 경로 링크의 수식키 클릭과 우클릭 "연결 동작", 파일 열기 도구의 원격 선택, mirror origin 을 준 `file_handler.dispatch` 에서 원격에 열 수 있는 핸들러가 하나도 없으면 "다운로드 후 실행" 대화상자(`download_run`)를 띄운다. 사용자 요청만 대상이고, 에이전트 요청은 팝업 없이 warn 로그로 끝난다. 제목·원격 경로(줄 맨 앞에 [원격 위치 표시](#원격-위치-표시)의 호스트 표지, picker 와 같은 공용 위젯)·설명·"파일 하나만" 안내와 Cancel / Download and run 이 있고, 제목과 설명은 열 수 없는 까닭에 따라 둘 중 하나를 쓴다. client 에 그 형식의 원격 콘텐츠를 mirror 하는 kind 의 핸들러가 없으면(plugin 이 없거나 꺼졌거나, 핸들러가 `System`·`Ipc` 뿐) "이 컴퓨터에 핸들러가 없다"고 알리고 그 형식을 여는 plugin 이 client 에 설치되어 켜져 있어야 한다고 적는다(`download_run.dialog.title`·`description`). 식별된 형식의 핸들러 가운데 연결의 viewer 협상만 빠진 것(`remote_http_serve` kind)이 있으면 "이 연결에서 그 핸들러를 쓸 수 없다"고 알린다(`title_viewer`·`description_viewer`). 식별 없이 전체 핸들러를 보는 "연결 동작"은 늘 앞의 까닭을 쓴다. 이 판정은 client 의 핸들러와 등록된 kind 만 본다. 원격 호스트에 그 kind 가 없는 경우는 forward 뒤의 실패 회신 toast 로 알린다. Esc·바깥 클릭은 Cancel 과 같다. 연결이 이 기능을 알리지 않은 옛 서버면 Download and run 을 비활성으로 두고 그 이유를 항상 보이게 적는다(대화상자를 열 때마다 연결 상태를 다시 읽는다). 새 탭 picker 의 html 판정 토스트(`explorer.state.remote_open_unsupported`)는 그대로다. debug 빌드의 `debug.remote_download.*`(CLI `tasty debug remote-download start|confirm|cancel`)는 같은 다운로드를 대화상자 없이 시작·확인·취소한다([debug IPC](../../dev-guide/debug-ipc.md)).
- **큰 파일 확인**: 1 MiB 를 넘으면 `download_run_large` 팝업이 파일 이름과 크기(0.1 단위 올림, 1024 MiB 미만은 MiB, 이상은 GiB)를 보이고 Cancel / Download and run 을 묻는다. Esc·바깥 클릭은 Cancel 과 같아 아무것도 받지 않는다.
- **진행**: 조각을 받는 동안 `download_run_progress` 팝업이 업로드 진행 팝업과 같은 형상(파일 이름·진행 막대·받은 크기/전체·속도)에 "Downloading to open locally" 제목과 Stop download 버튼을 보인다. 팝업은 포커스 없이 열린다. 눌러 포커스를 준 뒤 Esc 를 누르면 닫히고, 바깥 클릭은 포커스만 푼다. 닫기는 다운로드를 멈추지 않는다. 닫을 때 받던 다운로드만 받는 동안에는 다시 열지 않고, 닫은 뒤 다른 다운로드가 받기 시작하면 그 다운로드의 surface 범위로 다시 연다. 앞 다운로드가 끝나는 때와 새 다운로드가 시작하는 때 사이에 간격이 없어도 같다. 다운로드를 멈추는 것은 Stop download 하나이며 받은 부분을 지우고 핸들러를 실행하지 않는다. 모든 다운로드가 끝나면 팝업도 닫힌다.
- **실패 안내**: 사용자가 멈춘 경우를 빼고 실패하면 전송 실패 팝업(`transfer_error`)을 "Download failed" 제목으로 띄운다. 사유 칸은 원인마다 번역한 문장(`download_run.reason.*`, 옛 서버는 `download_run.dialog.unsupported_server`)을 UI 서체로 쓰고 Dismiss 만 둔다.
- **무결성**: 내용 해시는 주고받지 않는다. 서버가 조각마다 첫 응답의 식별 정보(크기·수정 시각·생성 시각·Unix (device, inode))와 지금 파일을 대조하고, client 가 조각의 위치·크기·끝 표시를 처음 받은 크기와 대조한다. 전송 중 손상은 SSH 전송의 무결성 보호에 맡긴다. 같은 크기·같은 시각으로 내용만 바뀐 파일은 알아보지 못한다.
- 전송 계약은 [Attach 메커니즘](../../dev-guide/attach-behavior.md#원격-파일-다운로드-ipcstreamfile-download)에 있다.

## 원격 파일 전송 수신측 저장 정책

원격 attach 채널 위 native bulk 파일 전송(docs/features/remote-attach/index.md)의 **수신측**은 저장 폴더와 폴더 최대 용량을 설정한다("원격이 경로를 소유"). 설정은 `Settings.remote_transfer` — `dir`(저장 폴더, 빈 값이면 기본 `~/.tasty/transfers/`) + `max_mb`(폴더 최대 용량, MiB, 기본 500).

- **IPC/CLI (focus 독립, 전역 설정)**: `settings.get_remote_transfer` / `settings.set_remote_transfer {dir?, max_mb?}` (local-only) · `tasty settings {get-remote-transfer, set-remote-transfer --dir --max-mb}`.
- **GUI 설정**: Settings › General › Remote transfer 서브탭(`src/view/settings/ui/tabs/remote_transfer.rs`) — 저장 폴더(Browse 포함)와 최대 용량(MiB). 디자인↔본체 매핑은 [design-gallery-mapping](../../design/systems/design-gallery-mapping.md) 의 Remote transfer 절.
- **용량 사전 거부**: 전송 시작(`BulkBegin.total_size`) 시점에 `현재 폴더 사용량 + total_size` 가 상한을 넘으면 청크 수신 전에 거부하고 `BulkResult{ok:false, reason:"capacity exceeded"}` 를 회신한다(경계 `== max` 는 허용, `> max` 거부). 폴더 사용량은 1-depth 파일 크기 단순 합산.

## mirror 터미널 이미지 붙여넣기 → 원격 경로 삽입

mirror(attach) 터미널에 클립보드 **이미지**를 붙여넣으면, 로컬 PNG 경로 대신 그 이미지를 bulk 파일 전송 채널(docs/features/remote-attach/index.md)로 원격에 업로드하고 **원격 파일시스템 경로**를 터미널 입력에 삽입한다(원격이 읽을 수 있는 경로). 로컬(비-mirror) 터미널의 이미지 붙여넣기는 기존대로 로컬 temp PNG 경로를 삽입한다(회귀 없음). 텍스트 붙여넣기는 mirror 여부와 무관하게 불변.

- **호스트 generic**: surface kind/claude 특화가 아니라 모든 mirror 터미널에 적용된다(claude CLI 가 그 경로 포맷을 인식하는지는 런타임 외부 동작 — 범위 밖).
- **판정**: 붙여넣기 시점에 focused surface 가 mirror workspace(`Workspace.mirror`) 소속인지로 mirror/로컬을 가른다(판정을 트리거 시점에 끝내 업로드 완료 전 포커스 변경에 흔들리지 않게).
- **비동기**: 업로드(블로킹)는 백그라운드 스레드에서 수행하고(메인 루프 무블록), 완료 시 원격 경로를 그 mirror surface 입력에 삽입한다 — mirror surface 입력은 forwarder 로 원격 PTY stdin 에 투명 전달되므로 별도 삽입 API 가 없다. 진행/완료/실패 피드백은 전송 진행 · 실패 팝업이 담당한다(아래).

## 전송 진행 · 실패 팝업

bulk 파일 전송과 mirror 터미널 이미지 붙여넣기 업로드에 대한 사용자 피드백 UI 2종(scrim 중앙 headless PopupDef). 현재 트리거 소스는 mirror 터미널 이미지 붙여넣기 하나다(일반 파일 전송 UI 는 후속).

- **진행 팝업(`transfer_progress`)**: download glyph + "Receiving file" + mono pct → 파일명(mono 말줄임) → **determinate 4px progress bar**(recessed track `bg-app` + accent fill `accent-primary`, **0ms 무애니** — 바이트 수신 시에만 fill 폭 이동, 수신 바이트에 비례하는 표시) → `transferred / total` + rate → ghost Cancel. `close_on_outside_click=false`(전송 중 실수 dismiss 방지), 모든 파일 완료 시 self-close. 다중 파일은 행 반복. Cancel 은 그 surface 의 진행 관망만 중단(동기 워커라 실제 전송 abort 불가 — 백그라운드 전송은 완료됨). 범위는 업로드를 시작한 surface 이고 surface 마다 하나씩 열린다. 같은 surface 의 새 업로드는 그 팝업에 행을 더하고, 다른 surface 의 업로드는 그 surface 에 자기 팝업을 연다. 행이 끝나거나 Cancel 을 누르면 그 surface 의 팝업만 바뀌고 다른 surface 의 팝업은 그대로다. 그 surface 가 닫히면 팝업도 닫힌다.
- **실패 팝업(`transfer_error`)**: danger glyph + "Transfer failed" + `<파일명> could not be transferred.` + mono reason well(command-well: `bg-app`+separator, danger 텍스트). 기본 dismiss(Esc/scrim). danger-fill 버튼 금지. **원격 거부**(수신측 용량 상한 초과 등 `BulkResult{ok:false}`)면 재시도 무의미 → **Dismiss 단독**; **전송 중 실패**(전송/프로토콜 에러)면 → **Dismiss + Retry**(원본 바이트를 기존 업로드 큐에 재투입). 거부 vs 전송에러 판정은 `upload_file_over_bulk` 의 `Err` 접두(`BULK_REJECT_PREFIX`)로 한다. 범위는 업로드를 시작한 surface 다. 결과가 오기 전에 그 surface 가 닫혔어도 연결과 그 업로드가 속한 mirror workspace 가 살아 있으면 실패를 그 workspace 범위로 알린다. 연결이 끊겼거나 workspace 도 없으면 팝업 없이 경고 로그만 남긴다(성공 결과는 원래 surface 가 그대로일 때만 경로를 입력한다). Retry 는 붙여넣은 그 surface 의 터미널에 경로를 입력하는 일이라 다른 surface 로 보내지 않는다. 그 surface 에 결속할 수 없으면 Retry 를 숨기지 않고 비활성으로 그리며, 누를 수 없을 때도 실패 항목과 재시도 데이터는 그대로 남는다. 실패 팝업은 범위마다 따로 열린다. 같은 범위의 실패가 이어지면 그 팝업에서 차례를 기다린다. Dismiss·Retry는 그 범위의 팝업만 닫고, 닫기 훅이 같은 범위에서 대기 중인 다음 실패를 그 실패를 알린 요청의 출처로 다시 연다.
- **배율**: 두 팝업의 폭과 헤더·본문·푸터·사유 well 여백은 UI 배율을 곱한다. 줄 높이는 글자 크기에서 계산하므로 배율을 바꿔도 카드 높이가 내용과 맞는다.
- **진행률 전달**: `upload_file_over_bulk` 에 `on_progress(sent, total)` 콜백을 추가해 청크 전송마다 통지 → 이미지 업로드 워커가 `transfer_progress` 채널 + `AppEvent::TransferProgressTick` 로 메인에 흘림 → `drain_transfer_progress` 가 해당 행을 갱신. 완료(Ok/Err)는 기존 `ImageUploadReady` 경로가 행 제거 + 성공 삽입/실패 승격을 처리한다.

## 비-목표 (Out of scope)

- **자체 암호화와 외부 접속 허용** — SSH 에 위임한다. attach 연결의 토큰과 기기 서명([연결 레코드](#연결-레코드))은 loopback 포트에 닿은 연결을 확인하는 것이고 SSH 를 대신하지 않는다. 인증을 통과한 연결에 별도 권한 등급은 없다.
- **단발 화면 읽기** — attach 세션을 열 필요 없음. 정식 경로는 `tasty read screen` / `tasty read since-mark`(별도 기능).
- **self attach(자기 인스턴스)의 release 노출** — release 는 자기 인스턴스 포트를 대상으로 한 attach 를 거절하고, 로컬 self-mirror CLI(`tasty debug attach`)는 debug 빌드에만 둔다. 같은 머신의 **다른** 인스턴스에 `127.0.0.1:PORT`·`localhost:PORT`·`[::1]:PORT` 로 붙는 것은 비-목표가 아니다 — GUI 원격 연결 팝업·IPC `remote.attach`·자동 attach 는 release 에서도 SSH 없이 직결한다(CLI `remote attach`·`tool attach`·`remote check` 에는 loopback 분기가 없다). 같은 OS 사용자의 다른 인스턴스는 이미 같은 권한으로 실행되고 같은 사용자 프로세스의 접근은 Tasty 가 막지 못한다. loopback TCP 도 연결한 OS 사용자를 인증하지 않아 공유 머신의 격리 수단이 아니다. 따라서 이 직결은 SSH 로 정한 신뢰 경계를 넓히지 않는다([원격 접속 프로필 + Passkey (remote_tool)](../remote-profiles/index.md) · [에이전트 메모리 시스템](../../design/systems/memory.md)).
- **프로토콜 프레임/터널 연결/재연결 백오프 등 메커니즘** — [dev-guide/attach-behavior](../../dev-guide/attach-behavior.md).
- **SSH 프로필 CRUD** — [ssh-tool](../remote-profiles/index.md).

## Acceptance Criteria

- Given 동일 머신 두 인스턴스 When 한쪽이 다른 쪽 surface 를 attach Then mirror grid 가 원본과 일치한다(`--dump-after` 로 검증).
- Given mirror workspace 의 explorer When 사용자가 `.md` 파일을 더블클릭 Then 원격에 그 파일의 markdown 탭이 생겨 client 에서 선택되고(원격 선택은 유지된다), client 는 원격 원문을 그린다. client 파일시스템과 로컬 최근 목록은 쓰이지 않는다(`file::dispatch::remote` 테스트).
- Given mirror workspace 의 explorer When 원격에 열 수 있는 `open_surface` 핸들러가 없는 파일을 더블클릭 Then 로컬 picker·System·Ipc 핸들러 없이 "다운로드 후 실행" 대화상자가 뜨고, Download and run 을 누르기 전에는 아무것도 받지 않는다(`file::dispatch::remote` 테스트).
- Given mirror workspace 이고 client 에 그 파일 형식의 plugin 핸들러가 없음 When 그 파일을 연다 Then 대화상자가 client 쪽 까닭의 제목과 설명을 쓰고, html 핸들러가 있는데 연결이 viewer 를 협상하지 않았으면 연결 쪽 까닭의 것을 쓴다(`file::dispatch::remote` 테스트).
- Given mirror origin 을 준 plugin 중계 `file_handler.dispatch`(사용자 입력을 증명하지 못한 요청) When 원격에 열 수 있는 핸들러가 없는 파일을 이름으로 연다 Then 토스트 없이 같은 대화상자가 에이전트 출처로 뜨고, 외부 IPC 요청이면 팝업 없이 warn 로그로 끝난다(`file::dispatch::remote` 테스트).
- Given mirror 워크스페이스의 surface When 원격에 등록되지 않은 kind 로 convert 가 forward 돼 원격에서 실패 Then 회신 사유는 원격이 낸 `surface kind <kind> is not registered` 그대로이고, 대상 surface 가 있는데 "not found" 로 오지 않는다.
- Given surface 가 이미 점유됨 When 다른 client 가 attach 시도 Then holder 정보를 담아 거부된다.
- Given 양보를 밝힌 client 가 workspace 를 점유 When 다른 client 가 유효한 attach 를 요청한다 Then 옛 client 는 사유 `yielded` 로 끊기고 새 client 가 그 요청으로 점유한다. 양보를 밝히지 않은 점유는 거절로 지킨다. 없는 workspace 의 요청과 목록 조회는 점유를 풀지 않는다(`tests/attach_same_combo/attach_structure_sync_loopback.rs` 의 `a_yielding_holder_hands_the_workspace_to_the_next_client`).
- Given 두 client 가 모두 양보 When 끊긴 쪽이 통지를 놓치고 자동으로 다시 붙는다 Then 새 점유자가 있든 떠났든 거절된다(같은 파일의 `a_client_that_missed_the_yield_notice_cannot_take_the_workspace_back`).
- Given 한 workspace 를 넘기고 통지를 놓친 client 와, 같은 서버의 다른 workspace 에서 일반 장애로 끊긴 client When 서버가 기억하는 양보가 65,536건을 넘은 뒤 둘 다 자동으로 다시 붙는다 Then 넘긴 쪽만 거절되고 다른 쪽은 붙는다(`src/app/attach/attach_activation/tests/takeover_tests.rs` 의 `only_yielded_links_stay_refused_however_many_the_server_remembers`).
- Given 저장된 원격 행의 attach 가 다른 client 의 점유로 거절됨 When 행을 다시 고르거나 포커스가 돌아오거나 앱을 다시 시작한다 Then 붙지 않고, 명시적 연결만 붙는다(`src/app/attach/auto_attach/tests/occupied_block_tests.rs`).
- Given `allow_local_layout` 이 켜진 서버의 점유된 workspace When 로컬 IPC 가 분할·탭 생성·닫기를 요청한다 Then 승인 없이 되고 결과가 holder 에게 가며 터미널 입력은 거절된다. 공유를 멈추면 그 점유에서만 막힌다(`tests/attach_same_combo/attach_structure_sync_loopback.rs` 의 `an_allowed_server_lets_local_agents_change_a_held_layout`). markdown 분할은 파일과 함께 가서 holder 가 본문을 읽는다(`tests/attach/attach_markdown_content_loopback.rs`).
- Given 점유된 surface When 서버측 GUI 키/`surface.send` Then 입력이 차단되고 client 입력만 도달한다.
- Given 점유 상태 When 로컬 사용자가 점유 테두리의 강제 끊기 버튼을 누르거나 사이드바 확인 팝업에서 확인 Then holder 가 종료되고 대상이 일반 surface 로 복귀한다.
- Given release·헤드리스 빌드에서 첫 Control(`attached_workspace`)까지 보낸 점유된 workspace 이고 holder 연결의 송신 큐에 통지와 `Detach` 를 넣을 두 자리가 있음 When 에이전트가 `tasty remote detach --workspace <id>`(IPC `attach.force_detach_workspace`)를 실행 Then 응답이 `force_detached: true`·holder·`notified: true` 를 담고 `attach.list` 에서 그 점유가 사라진다. 앞선 프레임과 그 두 프레임의 쓰기가 성공하면 holder 에 `force_detached` 와 `Detach` 가 간 뒤 서버가 연결을 닫는다. 자리가 하나뿐이면 통지만 들어가 `notified: true` 이고 `Detach` 없이 연결이 닫힌다. 첫 Control 을 보내기 전(연결 준비 중)이면 같은 응답에 통지만 `force_detached` 대신 사유 `force_detached` 의 `attach_error` 다.
- Given workspace 점유의 멤버 surface When 에이전트가 `tasty remote detach --surface <id>`(IPC `attach.force_detach`) Then GUI 테두리 버튼처럼 그 workspace 점유 전체가 풀리고 응답에 `workspace_id` 가 실린다(`src/core/attach.rs` 및 `crates/tasty-attach-host/src/attach.rs` 의 `force_detach_on_a_workspace_member_releases_the_whole_workspace`).
- Given holder 의 송신 큐가 가득 차고 writer 가 쓰는 중인 프레임이 없음 When 강제 끊기 Then 응답이 `notified: false` 이고 서버가 남은 큐를 버리고 양쪽을 닫아 holder 는 EOF 를 보고, 이미 막혀 있던 서버 읽기도 돌아온다(Windows 포함). Given 자리가 하나만 남음 When 강제 끊기 Then 응답이 `notified: true` 이고, 앞선 프레임과 통지의 쓰기가 성공하면 연결 정리가 writer 보다 먼저 와도 통지가 소켓에 쓰인 뒤 EOF 가 온다. Given 끝내는 Control 의 쓰기가 실패 Then 서버는 양쪽을 닫는다. 실제 writer 와 소켓으로 재는 `src/adapters/production/tcp_ipc_server/tests/stream_bytes_tests.rs` 의 `a_force_detach_that_could_not_queue_the_notice_closes_the_socket_at_once`·`a_queued_force_detach_notice_reaches_the_socket_even_after_the_sink_is_released`·`a_force_detach_with_room_writes_the_notice_and_the_detach_before_eof`·`a_failed_ending_frame_write_closes_both_sides` 가 확인한다. 양쪽을 닫는 두 시험은 writer 를 돌리기 전에 서버 읽기를 시작해 두고(준비 신호 뒤 50ms 를 기다린다) 그 읽기가 돌아오는지 본다. writer 가 쓰는 중에 막힌 프레임과의 경쟁, 쓰기 기한에서 실제로 끝나는지는 재지 않는다.
- Given 점유가 여럿 When `tasty remote detach --all` Then 모든 workspace·surface 점유가 풀리고 `attach.list` 가 빈 목록을 돌려준다.
- Given `--all` 이 목록을 읽은 뒤 한 대상이 사라짐 When 그 대상의 호출이 실패 Then 그 항목에 오류가 적히고 나머지 대상은 끊기며 전체 결과를 출력한 뒤 종료 코드 1 로 끝난다.
- Given `--all` 이 workspace 를 끊음 When surface 목록을 다시 읽지 못함 Then 끊은 workspace 결과와 `list_error` 를 출력하고 종료 코드 1 로 끝난다. `crates/tasty-cli/src/local/remote_detach.rs` 의 `a_failed_second_list_keeps_the_workspaces_already_detached` 가 응답을 바꿔 끼운 연결로 확인한다.
- Given 저장된 원격 행이 원격 workspace 를 점유 When 서버가 강제로 끊고 client 가 그 통지를 받아 처리한다 Then client 는 재연결 구간에 들어가지 않고 행이 연결 끊김으로 남으며, 그 행을 다시 열어도 붙지 않는다. 명시적 연결로만 다시 붙는다. client 를 다시 시작해도 그 행은 자동으로 붙지 않고, 명시적 연결이 저장된 표지를 지우면 평소 자동 재연결 규칙으로 돌아온다. 실제 `App` 으로 재는 `src/app/attach/auto_attach/tests/row_disconnect_app_tests.rs` 의 `a_force_detached_saved_row_stays_disconnected_until_an_explicit_connect`·`a_force_detached_row_stays_stopped_after_a_restart_until_an_explicit_connect` 가 확인한다. 이 두 시험은 전송을 거치지 않고 강제 끊김 표지를 직접 세우며, 재시작은 실행 중 표지가 없는 App 과 저장된 목록으로 재현한다(프로세스 재시작은 아니다). 전송 쪽은 `crates/tasty-remote/src/tests/transport_tests.rs` 의 `a_write_failure_waits_for_the_reader_to_see_a_force_detach_notice`(송신 실패보다 늦게 읽힌 통지도 끊김보다 먼저 보인다)가 잰다.
- Given 같은 연결 대상의 행 A 가 자동 시도 중 When 행 B 가 강제로 끊겨 표지가 저장된 뒤 A 의 endpoint 결과나 준비된 연결이 처리된다 Then A 는 연결을 시작하거나 설치하지 않고 연결 끊김으로 남는다. 명시적 연결로 시작한 시도는 버리지 않는다. `src/app/attach/auto_attach/tests/force_detach_result_tests.rs` 가 실제 `App` 으로 잰다. 시험 장치에 View 가 없어 설치를 끝까지 마치는지는 어느 시험도 재지 않는다. 버리지 않은 시도는 설치 검사를 지나 행이 멈추지 않고 시도가 남는 것까지만 본다.
  - 재연결의 출처는 실제 진입점으로 시작한 시도로 잰다. 진입점이 띄운 endpoint worker 의 결과를 같은 시도 토큰의 준비된 엔드포인트로 바꿔 결과 소비(`drain_auto_attach_results`)에 넣는다(시험 장치에는 프로필이 없어 worker 는 실패를 보고한다). 다시 연 행의 재연결(`a_reconnect_started_by_reopening_the_row_is_automatic_and_dropped`)은 결과 소비에서 버려져 연결을 큐에 넣지 않는다. 명시적 연결의 재연결(`a_reconnect_started_by_an_explicit_connect_is_kept`)은 명시적 출처로 연결이 큐에 들고 설치 검사도 버리지 않는다. 연결 버튼 경로(`an_explicit_connect_joining_an_automatic_reconnect_keeps_it`)나 `remote.connect`(`a_remote_connect_joining_an_automatic_reconnect_keeps_it`)가 endpoint 단계의 자동 시도에 합류한 경우도 같은 경로로 유지된다. 연결 대기 단계에 합류한 경우는 `an_explicit_connect_joining_at_the_connection_stage_keeps_it` 이 대기 연결의 출처와 설치 검사를 잰다. 재시도 판정이 명시적 시도를 거두지 않는 것은 `the_scheduler_keeps_an_explicit_reconnect_after_the_target_was_force_detached` 가 잰다. 이 시험은 endpoint 결과 소비를 거치지 않고 연결을 직접 큐에 넣는다.
  - 첫 연결은 시험 장치에서 시도 등록까지 가지 못한다(`mirror_install_target` 에 View 가 필요하다). 그래서 `a_first_connect_for_a_shown_row_is_requested_as_automatic` 은 진입점(`visible_row_connect`)이 넘기는 출처만 재고, `a_first_connect_result_is_dropped_unless_the_connect_was_explicit` 은 그 출처로 만든 첫 연결 대상을 두 경로가 부르는 판정(`drop_attempt_for_force_detached_target`)에 직접 넣어 버림·진행 중 표지 해제·`connecting` 이 아닌 행 상태를 잰다. 등록된 첫 연결 시도의 값과 그 결과 소비는 재지 않는다.
  - 같은 회차의 경계와 옛 표지는 세 시험이 잰다. `an_install_in_the_round_that_ends_the_other_row_by_force_detach_is_dropped` 는 회차 시작 전에 전송 끝이 강제 끊김으로 확정된 B 세션과 설치를 기다리는 A 를 한 출력 회차로 처리해, 관측이 표지를 쓰고 A 가 설치되지 않는지 본다. `a_force_detach_flagged_after_the_round_observation_ends_the_other_row_next_round` 는 관측(`observe_round`) 뒤에 B 를 확정하고 나머지 단계(`finish_round`)를 돌려, 그 회차에 A 가 버려지지 않고 B 는 다음 회차에 표지가 저장되는지 본다. `an_old_force_detach_of_another_row_does_not_drop_a_later_automatic_reconnect` 는 처리를 마친 B 의 옛 끝이 표지를 지운 뒤의 자동 재연결을 막지 않는지 본다.
  - 회차의 관측·설치·처리는 `src/app/attach/auto_attach/tests/force_detach_round_tests.rs` 가 실제 `App` 으로 잰다. 설치 전 강제 끊김은 이미 준비된 연결(`a_ready_forced_connection_ends_before_install_and_drops_the_other_attempt`)과 결과 채널에 남은 연결(`a_forced_connection_still_in_the_result_channel_ends_before_install`. A 의 결과 깨움을 먼저 내리고, B 는 handshake 를 풀어 결과 깨움을 본 다음 통지를 보내고 통지 뒤 깨움을 기다려 결과를 거두지 않은 채 회차를 돌린다. 깨움 출처의 구분은 각 소켓이 읽기 제한(30초)과 I/O 실패에 닿지 않는 동안만 성립한다) 모두 설치하지 않고 run·합류 run 을 실패로 끝내며 같은 대상의 자동 시도를 버리는지 본다. 낡은 시도는 표지 근거가 아니고(`a_stale_forced_connection_writes_no_mark`), 관측 뒤 같은 회차에 버리거나 낡음으로 폐기한 연결은 표지를 남기지 않고 소켓을 바로 닫는다(`a_connection_dropped_after_the_observation_writes_no_mark_and_closes_at_once`·`a_connection_discarded_as_stale_after_the_observation_writes_no_mark`). 재연결 구간의 행은 실제 재연결 진입의 슬롯을 거쳐 멈추고(`a_reconnecting_row_of_a_force_detached_target_gives_up_its_real_slot`), 표지 아래 연결된 행의 손실은 재attach 하지 않는다(`a_loss_on_an_explicitly_installed_row_under_the_mark_stops`). 재동기화와 만나는 경우는 Detach 뒤의 통지(`a_force_detach_after_the_resync_detach_stops_the_row`), 설치 전 강제로 끊긴 재동기화 연결(`a_resync_connection_forced_before_install_stops_the_row`), handshake 전에 실패한 재동기화 연결(`a_failed_resync_connection_reconnects_the_saved_row`)로 잰다. 확정 전의 끝은 끝으로 보지 않는다(`a_raised_but_unsettled_end_waits_for_the_settle`). 판정 하나와 보류는 `the_one_predicate_blocks_only_automatic_attempts_of_blocked_rows`·`the_hold_covers_every_row_of_the_target_but_the_released_one` 이 잰다. 설치 단계가 관측의 연결 목록만 쓰는 것은 관측 뒤에 결과가 도착하고 강제 끊김이 확정된 연결로 잰다(`the_install_stage_takes_only_the_connections_of_the_observation`). `src/app/attach/auto_attach/tests/force_detach_event_tests.rs` 는 실제 이벤트 루프와 park 한 창의 이벤트 적용을 쓴다. 연결 결과의 깨움마다 그 `AttachClientData` 이벤트가 한 번 전달된 것을 확인하고 비운 뒤, reader 의 깨움만으로 `AttachClientData` 처리 자리에서 회차가 열리는지(`the_reader_wake_opens_the_round_through_the_event_loop`. 단계 사이에 시험 스레드가 읽기 제한(30초)을 넘게 밀리면 A·B reader 의 `Lost` 깨움이 결과 깨움과 섞일 수 있어, 깨움 출처의 구분은 그 시간 안에서만 성립한다), 같은 회차의 닫기 회신과 강제 끊김(`a_close_reply_with_a_force_detach_ends_b_while_a_is_dropped_and_the_mark_stays`), G1·D4 가 정한 멈춤이 ID 예약을 기다리는 구조 변경 때문에 한 회차 미뤄졌다가 다음 회차에 끊긴 행이 되는지(`a_g1_stop_waits_for_the_id_reservation_across_two_real_rounds`·`a_d4_stop_waits_for_the_id_reservation_across_two_real_rounds`), 멈춘 손실 행의 명시 재연결 실패가 백오프를 늘려 다음 시도를 예약하는지(`an_explicit_reconnect_after_a_stopped_loss_fails_as_an_ordinary_reconnect`)를 본다. 시험 장치에 View 가 없어 막히지 않은 쪽의 설치 성공과 세션 교체, 창 쪽의 손실 복구 안내 분기와 그 host 에 넘기는 막힘 여부는 재지 않는다. reader 가 깨우기 전에 끝을 확정하는 순서는 전송 시험이 잰다. 미룬 멈춤 동안의 명시적 연결은 `src/app/attach/auto_attach/tests/explicit_after_stop_tests.rs` 가 실제 `App` 으로 잰다. 시험 장치는 창 id 만 있어 출력 이벤트가 적용되지 않고 남으므로 그 이벤트로 멈춤을 미룬다. 막힌 재동기화·G1·D4·막히지 않은 재동기화 연결의 G1 미룸 각각에서 명시적 연결 뒤 멈춤을 적용하면 새 시도나 진행 중 시도가 남고 run 이 진행 중인지, 명시적 연결이 없으면 지금처럼 멈추는지, 서버 닫기 회신이 이기는지, 멈춤 전 만료·사용자 끊기·로컬 닫기·전송 교체 뒤에는 의사를 쓰지 않는지, 기다리던 자동 연결을 멈춤 회차 안에서 거두는지 본다. 재연결 설치가 멈춤을 지우는 것은 성공 설치가 부르는 `adopt_reconnected_transport` 로 잰다. 그 뒤 두 회차 동안 멈춤이 다시 적용되지 않고 명시적 시도·진행 표지·같은 재연결 슬롯·넘겨받은 전송이 남는지, 새 전송에 정한 의사 없는 멈춤이 끊긴 행으로 가는지 본다. 멈춤 적용 전후의 재연결 슬롯은 시작 시각으로 같은 슬롯인지 확인한다. 성공 설치의 나머지(Connected 전이, 진행 표지와 시도 정리)와 그 뒤의 연결 유지는 재지 않는다. 설치가 창의 MainView 에서 mirror 를 바꾸는데 시험 장치에는 MainView 가 없어 App 경로의 성공 설치를 끝까지 돌릴 수 없기 때문이다. `remote.connect` 는 저장 행 요청 처리기로 부르며 IPC 디스패치의 게이트는 재지 않는다.
  - 전송의 확정 주체와 깨움 순서는 `crates/tasty-remote/src/tests/transport_exit_tests.rs` 가 시험 이음새로 순서를 만들어 잰다. 반납·설치 실패·시도 취소가 소켓을 바로 닫고 reader 까지 끝내, 회수 스레드가 대기 상한을 다 기다리지 않는 것은 `crates/tasty-remote/src/tests/close_locally_tests.rs` 가 모든 OS 에서 잰다. 이 시험과 위 서버 시험은 준비 신호 뒤 50ms 를 기다려 읽기가 `recv` 에 들어갈 기회를 줄 뿐, 매 회차 막힌 읽기로 재는 것은 아니다. 막힌 읽기에서의 검출은 Windows 에서 닫기를 원래 `shutdown` 으로 되돌린 음성 대조로 관측했다.
- Given 저장된 원격 행 When 터널·연결만 끊긴다(EOF·heartbeat TTL) Then 지금처럼 재연결한다.
- Given workspace 가 점유된 상태 When 로컬 사용자가 사이드바에서 그 행을 우클릭 Then **강제 끊기** 항목이 켜진 채 보인다.
- Given 점유한 client 가 없는 로컬 workspace When 로컬 사용자가 사이드바에서 그 행을 우클릭 Then **강제 끊기** 항목이 꺼진 채 보인다.
- Given 저장된 원격 행이나 에이전트 mirror When 로컬 사용자가 사이드바에서 그 행을 우클릭 Then **강제 끊기** 항목이 없다.
- Given 연결된 에이전트 mirror 카드와 로컬 카드 When 각각 우클릭 Then mirror 에는 **워크스페이스 연결 끊기** 와 **워크스페이스 닫기** 가 함께 있고 로컬 카드에는 연결 끊기가 없다.
- Given 저장된 원격 행 When 우클릭 Then 끝에 Connect 또는 Reconnect · Disconnect 와 Close locally · Close remote workspace… 가 있고, 연결 상태에서 할 수 없는 항목은 꺼져 보인다.
- Given 연결된 저장 행 When **Close locally** Then 행이 사라지고 원격 workspace 는 원격에 그대로 있다. 끊긴 행에서도 된다.
- Given 연결된 저장 행 When **Close remote workspace…** 또는 마지막 탭 닫기 Then 확인 대화가 열리고, 확인해야 원격 workspace 가 닫히며 행도 사라진다. 마지막 탭에서 열린 확인에는 마지막 탭 안내 줄이 있다.
- Given 연결된 mirror R When **워크스페이스 닫기** Then 서버 목록에서 R 만 사라지고 R 의 프로세스가 끝나며, 성공 회신 뒤 client 의 R mirror 와 세션이 정리된다. 다른 서버 workspace 와 로컬 workspace 는 유지된다.
- Given 서버가 닫기를 거절하거나 capability 가 없는 구 서버 When **워크스페이스 닫기** Then mirror 는 남고 실패·미지원 안내가 뜬다. 회신 전에 연결이 끝나면 결과를 모른다고 안내하며 성공으로 표시하지 않는다.
- Given 연결된 mirror R When **워크스페이스 연결 끊기** Then client 의 R mirror 만 사라지고 서버의 R 과 프로세스는 같은 ID 로 남으며 서버 점유가 풀린다. 저장된 원격 행이면 행은 연결 끊김으로 남는다. 다시 attach 하면 같은 workspace 와 출력에 접근한다.
- Given mirror 로 붙은 원격 workspace R When 에이전트가 `tasty remote disconnect --workspace <mirror id>` Then 이쪽 mirror 는 사라지고 원격 R 과 그 프로세스는 남으며, `remote attach --into-gui --workspace <R>` 로 다시 붙으면 같은 화면이 보인다.
- Given 사용자가 끊어 `disconnected` 인 저장된 원격 행 When `tasty remote disconnect --workspace <행 id>` 를 다시 실행 Then 종료 코드 0 으로 `disconnected:false, already_disconnected:true, previous_state:"disconnected"` 를 출력하고 stderr 에 이미 끊겨 있다는 안내를 쓰며, 세션·시도·표지와 토스트에 변화가 없다.
  - 응답 필드, `Detach` 를 다시 보내지 않음, 행 토큰·세션 단계·끊음 표지가 그대로임은 앱 층 시험 `src/app/attach/auto_attach/tests/row_disconnect_app_tests.rs` 가 잰다. 그 장치에는 토스트를 받을 창이 없어 토스트는 재지 않는다.
  - 토스트가 다시 뜨지 않는 근거는 코드 구조다. 닫기 결과 안내는 `Detach` 전송과 같은 갈래에 있고, 이미 끊긴 행은 그 앞에서 돌아간다(`disconnect_saved_row`).
  - stdout JSON·stderr 안내·종료 코드는 실제 바이너리를 가짜 호스트에 붙이는 `tests/it/cli_remote_disconnect_notice.rs` 가 잰다. 저장 행을 실제 인스턴스로 만든 실행은 하지 않았다(저장 행은 GUI 원격 연결 팝업에서만 생긴다).
- Given 일반 workspace 나 없는 id When `tasty remote disconnect` Then 종료 코드 1 이고 stderr 의 `data:` 줄에 각각 `not_a_mirror`·`workspace_not_found` 가 있다. 두 이유의 판정은 앱 층 시험이 잰다. CLI 의 stderr 오류·`data:` 줄·종료 코드 1 은 위 CLI 시험이 `not_a_mirror` 응답으로 잰다.
- Given 그 항목을 누른 상태 When 확인 팝업이 떠 있다 Then 점유는 아직 유지되고, 취소·Escape·바깥 클릭 어느 쪽으로 닫아도 점유가 그대로 남는다.
- Given 확인 팝업이 떠 있는 동안 원격이 스스로 끊었다 When 다음 프레임 Then 팝업은 즉시 닫힌다(대상 없는 확인을 남기지 않는다).
- Given client 연결 종료(EOF) Then 점유 lock 이 자동 free 된다.
- Given client 가 FIN/RST 없이 조용히 끊김(silent disconnect) When attach heartbeat TTL 이 만료 Then 점유 lock 이 EOF 와 동일하게 자동 free 되고, 같은 surface/workspace 로 새 client 의 재attach 가 성공한다.
- Given workspace attach When 멤버 터미널 하나가 이미 다른 client 점유 Then workspace attach 가 거부된다.
- Given stale 포트 파일만 있는 죽은 인스턴스 When `tasty remote check` Then dead(exit≠0)로 판정한다.
- Given 원격에 `tasty.port` 와 `tasty.instance` 가 남았고 그 PID 가 없거나 다른 프로세스다 When 원격에서 `tasty port` Then 포트를 출력하지 않고 종료 코드 3으로 끝나며 포트 파일이 남은 것이라고 알린다(`crates/tasty-cli/src/port_file.rs`, `crates/tasty-ipc/src/instance_file.rs` 시험. 실측: 격리 홈 debug GUI 를 `kill -9` 한 뒤 rc 3). 인스턴스가 실행 중이면 지금처럼 포트를 출력하고 0으로 끝난다(실측).
- Given 같은 상태 When auto 모드 포트 발견 Then 파일 모드와 숫자 발견으로 넘어가지 않고 원격 인스턴스 종료 확정으로 실패한다(`crates/tasty-remote/src/ssh/mod.rs` 의 `an_exited_remote_instance_stops_before_the_port_lookup`).
- Given 원격이 연결 레코드를 게시한다 When 포트 발견 Then 레코드로 찾고 숫자 발견을 하지 않는다. Given 레코드를 게시하지 않는 옛 판 When 포트 발견 Then 숫자 포트로 찾는다. 명시 `port_file`은 레코드 경로 하나로 읽는다(`crates/tasty-remote/src/ssh/mod.rs` 의 ssh 대역 시험).
- Given IPC 서버가 뜬다 When 끝난다 Then 포트 파일 옆 `.record-v2` 레코드가 게시되고 종료 때 지워지며, 그 사이 새 인스턴스가 바꾼 레코드는 남는다(`src/adapters/production/tcp_ipc_server/tests/record_tests.rs`).
- Given 원격 포트 파일이 가리키는 포트에 리스너가 없다 When `tasty remote check`·`remote workspaces`·`remote new-workspace`·`tool attach` Then 오류가 원격 tasty 미실행 또는 오래된 포트 파일을 원인으로 적고 "터널을 연결했지만" 문장을 쓰지 않는다. 원격 포트에 다른 서비스가 리스닝 중이면 기존 IPC 실패 안내가 나온다(실측: Linux 측정 머신의 빈 포트와 sshd 포트).
- Given 같은 원격 When GUI 에서 `tasty remote attach --into-gui --workspace <id>`·`--into-gui --new-workspace` 또는 저장된 원격 행을 연결한다 Then 실패 결과가 같은 리스너 없음 안내다(`src/app/requests_in/ipc/app_methods/remote.rs`·`src/app/attach/auto_attach.rs` 시험, 실측: 저장 행이 없는 두 IPC 경로). 채널 연결 실패 줄 없이 끊긴 경우는 원래 오류를 남긴다.
- Given 같은 원격 When 원격 연결 팝업이 그 프로필의 workspace 목록을 받는다 Then 팝업 문구에 리스너 없음 안내와 끊긴 원인이 함께 나온다. 채널 연결 실패 줄 없이 끊긴 경우는 원래 문구다(`crates/tasty-remote/src/browser.rs` 시험).
- Given 부모 Tasty의 `TASTY_SESSION_TOKEN`을 상속한 GUI·CLI When 다른 인스턴스로 원격 브라우징·생성·생존 확인 요청을 보낸다 Then 요청에 세션 토큰이 없고, 원격은 `session_token unknown` 없이 응답한다.
- Given workspace attach 대상에 egui-mesh surface(번들 image 또는 커스텀 plugin 의 egui-mesh kind) 가 있음 When client 가 GUI mirror 로 attach Then 그 surface 의 실제 렌더 콘텐츠가 mirror pane 에 표시된다(placeholder 아님). markdown은 아래의 원문 전달 채널을 사용한다.
  - image — 미검증.
  - 시각적 렌더 확인(실제 GUI attach client 로 mirror pane 화면 비교) — 미검증.
- Given workspace attach 대상에 markdown surface 가 있음 When client 가 attach Then 그 surface 는 placeholder 가 아니라 전용 role 로 도착하고 원격 파일 경로와 탭 제목이 함께 실린다(`tests/attach/attach_markdown_content_loopback.rs`).
- Given mirror 의 markdown surface When client 가 원문을 요청 Then 서버가 실제 디스크의 원문을 그대로 회신하고, 읽을 수 없는 파일은 연결이 끊기거나 무응답이 되는 대신 사유와 함께 실패로 답한다(`tests/attach/attach_markdown_content_loopback.rs`).
  - client GUI 가 그 원문을 실제로 렌더하는 것 — 실측(GUI 두 인스턴스 loopback attach): client plugin 이 원격 원문으로 HTML 을 만들어 올리고(`markdown surface N: loaded … bytes of HTML`), 화면에 원격 문서의 제목·본문이 그려진다.
- Given 연결은 살아 있는데 원격이 원문 요청에 답하지 않음 When 회신 마감(`MARKDOWN_CONTENT_REPLY_TIMEOUT`)이 지남 Then client 가 그 요청을 같은 request_id 의 실패로 끝내 그 id 를 기다리던 plugin 화면이 실패 상태가 되고(끊김 화면을 보이는 중이면 끊김 화면이 앞선다) 사용자 대기를 건 요청이면 대기 표시가 사라지며, 실패로 끝낸 뒤 온 회신은 버린다(`src/app/attach/attach_client/tests/markdown_deadline_tests.rs`, `src/app/attach/attach_client/forward/tests/markdown_deadline_tests.rs`, `src/app/attach/attach_client/output/tests.rs`).
- Given client 에 번들 markdown plugin 이 등록돼 있음 When mirror 트리에 markdown role leaf 가 있음 Then 그 leaf 는 빈 surface 가 아니라 markdown kind 로컬 surface 로 만들어지고 원격 파일 경로가 plugin 에 전달된다 — 구조 delta 로 트리가 다시 와도 같은 surface 를 재사용한다(`src/app/attach/attach_client/survivors/tests.rs` 단위 테스트).
- Given `markdown` kind 를 다른 plugin 이 차지함 When 같은 트리 Then 그 leaf 는 빈 surface 로 남는다(`src/app/attach/attach_client/survivors/tests.rs` 단위 테스트).
- Given client 의 번들 markdown plugin 이 attach 시점에 안 떠 있음(부팅 때 꺼져 있던 plugin) When plugin 을 켠 뒤 그 mirror 워크스페이스를 연다 Then 빈 surface 로 남지 않고 plugin 이 뜬 뒤 원격 문서로 채워진다 — kind 대기 자리가 kind 등록 뒤 mirror 문서로 실제화되는 것(`src/app/attach/attach_client/survivors/tests.rs` 단위 테스트)과 plugin 이 그 복원 data 를 로컬 snapshot 과 구별하는 것(`tasty-official-plugins/crates/tasty-plugin-markdown/src/tests.rs`)을 고정한다. 실측(GUI 두 인스턴스 loopback attach): 켜기 전 surface 목록 `Pending` → 켜고 연 뒤 `Remote`, 원문이 그려지고 탭 제목은 원격 파일 이름이다.
- Given 서버와 client 에 같은 이름의 kind 를 등록한 제3자 plugin 이 그 kind 에 `mirror_content` 를 선언함 When mirror 트리에 그 kind 의 leaf 가 있음 Then client 는 같은 kind 로 로컬 surface 를 만들고 서버는 그 surface 의 원문을 회신한다. 선언하지 않은 kind 의 leaf 는 빈 surface 로 남고 원문을 회신하지 않는다.
- Given mirror markdown 문서 When plugin 이 그 문서를 연다 Then 원격 경로가 이 머신에 실재해도 파일을 읽지 않고, 상대경로를 풀 디렉토리를 두지 않으며, layout 에 남길 snapshot 도 내지 않는다 — 원문은 요청해 받은 것만 그린다(`tasty-official-plugins/crates/tasty-plugin-markdown/src/tests.rs`).
- Given mirror markdown 문서 When 새로고침 버튼을 누르거나 `markdown.reload` 를 부른다 Then 원격 원문을 다시 요청하고, 늦게 온 옛 회신은 버린다(`tasty-official-plugins/crates/tasty-plugin-markdown/src/tests.rs`). 실측(GUI 두 인스턴스): 버튼 클릭과 `markdown.reload` 모두 원문을 다시 받아 stale 표시를 끈 문서로 다시 그린다.
- Given mirror markdown 문서(원문을 기다리는 중이든 이미 표시 중이든) When 저장된 원격 행 세션의 attach 연결이 끊겨 재연결 대기에 들어감 Then 문서는 로딩 상태로 멈추지도 옛 원문을 최신처럼 남기지도 않고 "원격 연결이 끊어졌다" 는 끊김 화면으로 바뀐다 — 요청 송신 자체가 실패해도 같은 실패 결과가 간다. plugin 이 abandon 을 받으면 원문을 받은 뒤에도 끊김 상태가 되는 것(`tasty-official-plugins/crates/tasty-plugin-markdown/src/tests.rs`)과 끊김 상태가 원문보다 앞서 그려지는 것(`tasty-official-plugins/crates/tasty-plugin-markdown/src/render.rs` 단위 테스트)을 고정한다. 실측(GUI 두 인스턴스, 서버 종료): 원문을 표시 중이던 문서가 끊김 문구 화면으로 다시 그려졌다. 저장되지 않은 mirror 는 mirror 워크스페이스째 정리되고 끊김 toast 가 뜬다(실측).
- Given 끊김 화면을 보이는 survivor mirror markdown 문서 When 같은 서버에 재연결 Then 사용자가 누르지 않아도 원문을 다시 받아 그린다 — 끊긴 동안 바뀐 원문이면 바뀐 원문이 온다. client 가 재연결 직후 survivor 문서마다 변경 신호를 한 번 보내고, plugin 은 그 신호로 원문을 보여 주던 문서는 stale 표시만, 원문을 못 보여 주던 문서(끊김·실패)는 재요청한다(`tasty-official-plugins/crates/tasty-plugin-markdown/src/tests.rs`). 실측(GUI 두 인스턴스, 서버를 SIGSTOP 해 heartbeat 만료로 끊고 SIGCONT 로 재연결): 같은 로컬 surface 가 끊김 화면에서 원문으로 돌아왔고, 재연결 신호 송신을 빼는 변이에서는 끊김 화면에 머물렀다. 서버를 재시작하면 원격 surface id 가 바뀌어 survivor 가 아니라 새 leaf 로 만들어지고 새로 원문을 받는다(실측).
- Given mirror markdown 문서가 원문을 받아 표시 중 When 원격(GUI 서버)에서 그 문서가 다시 그려짐(파일 수정·테마 변경 등) Then client 는 원문을 자동으로 다시 받지 않고 새로고침 버튼 색만 바뀌며, 버튼을 누르면 그때 최신 원문이 온다 — 서버가 신호를 워크스페이스를 점유하고 descriptor 를 받은 client 전부에 한 번씩 보내는 것과 점유가 없으면 아무것도 안 보내는 것(`src/remote/server/content_queries.rs` 단위 테스트), client 가 자기 mirror 문서의 신호만 plugin 에 넘기는 것(`src/app/attach/attach_client/output/tests.rs` 단위 테스트), plugin 이 신호로는 stale 표시만 켜는 것(`tasty-official-plugins/crates/tasty-plugin-markdown/src/tests.rs`)을 각각 고정한다.
  `webview.set_url` 수신이 그 신호 송신으로 이어지는 것은 `src/adapters/ipc/handler/webview.rs` 단위 테스트가 고정한다(신호 호출을 빼는 변이에서 실패).
  실측(GUI 두 인스턴스): 서버에서 원문 파일을 고치자 client 문서는 원문을 다시 받지 않고, 새로고침 버튼의 stale 표시만 바뀐 HTML 로 다시 그려졌다(HTML 크기 차이가 툴팁 문구 차이와 같다).
  서버가 헤드리스면 이 신호는 없다(원격 문서가 다시 그려지는 경로가 host 에 닿지 않는다).
- Given 전송 형태로 예산(700 KiB)을 넘는 문서 When client 가 원문을 요청 Then 세션이 끊기지 않고 잘린 원문이 "잘렸다" 표시와 함께 도착하며, 그 판정은 원문 바이트가 아니라 이스케이프된 길이로 이뤄진다(`tests/attach/attach_markdown_content_loopback.rs`).
- Given attach 점유가 없는 client When 원문을 요청 Then 파일을 한 바이트도 읽히지 않고 거절된다(`tests/attach/attach_markdown_content_loopback.rs`).
- Given 워크스페이스 둘 중 **한쪽만** 점유한 client When 다른 워크스페이스의 markdown 원문을 요청 Then 인가되어 원문이 도착한다 — 점유는 인스턴스 단위 신뢰이지 워크스페이스별 권한이 아니다(`tests/attach/attach_markdown_content_loopback.rs`).
- Given 원격 자식을 지원하는 서버의 mirror 와 같은 부모 When Claude·Codex 자식을 동시에 spawn Then 각 응답은 자기가 만든 자식만 싣는다(`src/remote/agent_children/state.rs` 의 `overlapping_calls_of_one_origin_keep_their_own_children`). 실측(Linux 두 인스턴스 loopback): 두 자식이 각각 서버 surface 로 생기고 client 부모 아래 등록됐다.
- Given 원격 자식 When 서버에서 Stop 훅이 보고 Then client 부모의 완료 로그에 한 줄 기록되고 서버에는 완료 로그가 생기지 않는다. 실측(Linux 두 인스턴스, fixture 훅과 실제 Claude haiku 자식). Codex 대화가 부모면 Claude·Codex 자식의 턴 결과가 그 대화로 돌아온다(실측).
- Given holder 연결이 끊김 When `terminal.children`·`terminal.state` Then 원격 자식은 `liveness: unknown`, `state: unknown` 이고, 같은 서버에 재연결하면 그동안 쌓인 통지가 중복 없이 한 번 적용된다. 실측(Linux, 두 인스턴스 사이 TCP 중계를 끊었다 같은 주소로 복구). 통지 재전송과 중복 제거는 `src/remote/agent_children/outbox.rs` 의 `a_disconnect_makes_in_flight_notices_due_again_for_the_next_connection` 과 `client.rs` 의 `keys_are_seen_once` 가 고정한다.
- Given 서버의 공개 IPC·CLI·다른 plugin When 일반 namespace 요청에 `attach_context`·`attach_target_surface`·`attach:` 부모를 싣는다 Then host 가 plugin 에 넘기기 전에 `-32602` 로 거절한다(`crates/tasty-host-plugin/src/manager/tests/tests_request_origin.rs` 의 `a_general_namespace_request_cannot_carry_remote_attach_markers`, 실측).
- Given 닫힌 원격 자식 When 서버 plugin 이 닫힌 뒤 10분 안에 그 자식의 결과를 맡긴다 Then 쌓여 client 확인으로 끝나고, 기록이 없으면(서버 재시작·기간 경과) `rejected` 다(`state.rs` 의 `a_closed_child_still_takes_its_last_results_within_the_retention`·`a_child_record_gone_by_expiry_or_restart_rejects_new_results`).
- Given 자식이 mirror 에 나타났지만 부모 아래 등록하지 못함 When call 이 끝남 Then 성공으로 답하지 않고 plugin 의 late_spawn 으로 넘겨 그 자식을 닫게 한다(`client.rs` 의 `a_child_that_could_not_be_registered_goes_to_the_late_path`).
- Given 원격 실행을 선언하지 않은 plugin 명령 When 숫자 `--workspace` 와 상대 경로 인자 Then CLI 는 mirror 여부를 묻지 않고 로컬 기준 절대 경로로 바꾼다(`crates/tasty-cli/src/dynamic/tests.rs` 의 `a_method_without_remote_execution_keeps_local_paths_even_for_a_numeric_workspace`).
- Given mesh mirror pane 이 표시 중 When client 가 그 pane 을 클릭/타이핑 Then 원격 plugin 프로세스의 상태가 실제로 바뀌고 그 결과가 mirror 에 반영된다.
- Given mesh mirror pane 에 텍스처 delta 체인 단절(예: 재연결) When client 가 감지 Then `MeshFullResendRequest` 로 전체 텍스처 상태를 재수신해 정상 렌더를 회복한다.

> 프로토콜과 터미널 화면 동기화는 headless로 검증할 수 있다 — 같은 머신에 인스턴스를 띄우고 debug 빌드의 `tasty debug attach --workspace <id> --dump-after <ms>` 로 그 인스턴스의 포트에 SSH 없이 직접 붙어 grid 일치를 확인한다. 포트는 `TASTY_HOME` 이 가리키는 데이터 루트의 포트 파일에서 읽으므로 서버 인스턴스의 `TASTY_HOME` 으로 실행한다. workspace id 는 `tasty remote workspaces --profile <loopback-profile>` 로 찾는다.
>
> `tasty remote attach`·`tool attach`·`remote check` 에는 loopback 분기가 없다. 호스트가 `127.0.0.1:<port>`인 프로필을 줘도 SSH 로 원격 포트를 찾으려다 "SSH connection failed" 로 끝난다. `127.0.0.1:PORT`·`localhost:PORT`·`[::1]:PORT` 직결은 browse(`remote workspaces`·`remote new-workspace`), IPC `remote.*`, GUI 원격 연결 팝업, 저장된 원격 행의 연결에만 있다.

## 구현

- 점유 레지스트리: `src/core/attach.rs` 및 `crates/tasty-attach-host/src/attach.rs` `OccupancyRegistry`(hard: `surface_locks` / `workspace_locks` / `surface_to_workspace`, acquire/release/force_detach/release_all_for_client · soft: 별도 엔트리 + acquire_soft/release_soft, docs/dev-guide/attach-behavior.md). 휘발성.
- 런타임/스냅샷: `src/remote/server.rs`(서버측 수신, transport 무관 loopback), `src/remote/readonly.rs`(서버측 readonly mirror), `src/app/attach/attach_poll.rs`(3초 tick).
- 저장된 원격 행의 연결·재연결: `src/app/attach/auto_attach.rs`(행을 띄우면 SSH 터널 + GUI mirror, 재연결 시간 창).
- IPC: `src/adapters/ipc/handler/remote/attach.rs`(`attach.*`). 원격 브라우징/attach IPC는 `src/app/requests_in/ipc/app_methods/remote.rs`와 `src/app/attach/auto_attach.rs`를 거친다. `src/app/attach/attach_client.rs`는 원 engine/attempt에 연결된 결과를 Remote projection에 설치한다. IPC 경로는 사용자 선택을 옮기지 않는다.
- GUI picker: `src/adapters/ui/popup/kinds/remote_attach.rs`가 `BrowserRequest`를 보내고 `src/app/remote/remote_browser.rs`가 원 browse owner를 확인해 연결한다. Connect는 원 engine/View의 mirror 설치 target에 사용자 활성화 의도를 고정한다.
  새 원격 workspace 생성도 같은 browser 요청/결과 경계를 사용한다.
  갤러리 specimen 진입점·치수 상수: `crates/tasty-gallery/src/catalog/components/remote_views/remote_attach.rs`(loaded / 새 행 5상태 / 우측 pane 상태).
  자식 `remote_attach/new_row.rs`는 새 행 5상태, `panes.rs`는 좌우 pane 조립, `rows.rs`는 프로필·workspace 행과 공용 dot 슬롯을 담당한다.
- mirror 비영속: 로컬 journal 모델과 Remote projection을 분리하며, 호환 export는 `src/runtime/journaling/journal_payload/legacy_export.rs`에서 로컬 모델만 읽는다.
- mirror 이미지 붙여넣기 → 원격 업로드: `src/view/main/pointer/clipboard.rs`(이미지 분기에서 `Workspace.mirror` 판정 → 원 target을 담은 `EngineAction::ImageUpload`를 보내고 App이 해당 `RemoteState.pending_image_uploads`에 PNG 요청을 보관, 비-mirror 는 기존 로컬 PNG 경로 유지), `src/app/attach/image_upload.rs`(`poll_image_uploads`: 큐 drain → 백그라운드 `upload_file_over_bulk` → 결과 채널 → `dispatch_paste`(원격 경로 삽입) 또는 전송 실패 팝업 승격). 업로드 API 는 `src/app/attach/attach_client/bulk.rs::upload_file_over_bulk`(bulk 클라 송신, 동기 블로킹).
- 전송 진행/실패 팝업: 호스트 팝업 `src/adapters/ui/popup/kinds/transfer.rs`(`TRANSFER_PROGRESS_POPUP_ID`/`TRANSFER_ERROR_POPUP_ID`, `TransferProgress`/`TransferRow`/`TransferError` + draw/sizer), PopupDef 등록 `defs.rs`(둘 다 headless scrim; progress `close_on_outside_click=false`), scrim/bg 매칭 `popup.rs`·`popup/draw.rs`, 진행 행은 surface 범위 인스턴스 데이터(`PopupPayload::TransferProgress`), 실패 큐는 범위별 인스턴스 데이터(`PopupPayload::TransferError`), 실패 닫기 훅 `PopupDef.on_close`(`transfer.rs`의 `on_close_transfer_error`).
  진행률 전달: `upload_file_over_bulk` 의 `on_progress(sent,total)` 콜백(bulk 송신 경로 침범 최소) → 이미지 업로드 워커가 `transfer_progress` 채널 + `AppEvent::TransferProgressTick`(`event.rs`/`event_handler.rs`) → `image_upload.rs`(`begin/drain/finish_transfer_progress_row`, `push_transfer_error`, `format_rate`; 실패 분류는 `BULK_REJECT_PREFIX` 접두로 거부 vs 전송에러).
  갤러리 specimen `crates/tasty-gallery/src/catalog/components/remote_views/transfer.rs`(progress/error 2종).
  i18n `[transfer.progress]`/`[transfer.error]`.
- 브라우징 코어(CLI/IPC 공유)는 `crates/tasty-remote/src/browse.rs`의 `browse`와 `list_on`이다.
- mesh mirror(egui-mesh surface): 프로토콜/분류/서버 구독·forward/클라이언트 렌더·입력 전체 상세는 [dev-guide/egui-mesh-channel "attach mesh mirror 소비 경로"](../../dev-guide/egui-mesh-channel.md#attach-mesh-mirror-소비-경로).
- CLI: `crates/tasty-cli/src/commands/remote.rs`(clap 선언), `crates/tasty-cli/src/dispatch.rs`(갈래 판정), `local/attach.rs`(`run_attach_*` 세션 머신), `local/remote_check.rs`, `local/remote_workspaces.rs`(`browse` 호출과 출력), `crates/tasty-remote/src/ssh/mod.rs`(프로필 → 연결 대상, 포트 발견의 tasty 관례, `PortDiscoveryError` 번역. SSH 연결·원인 분류·auto 체인 대표 에러 선택은 tasty-network 의 `tasty-net-ssh`).

## 화면

화면정의서 — **원격 attach 화면 (GUI mirror)**.

- **시각 소스**: mirror 는 기존 워크스페이스 렌더러를 쓰며, 로딩·대기 표시는 `gallery/layouts-loading-prelayout.jsx`의 공용 LoadingOverlay·PendingIndicator를 따른다. 시각 요소는 사이드바/작업영역 문서로 위임(연결 개념).
- 응답 대기 툴팁은 요청 종류마다 해당 종류의 가장 오래된 접수부터 흐른 시간을 한 줄씩 보여 준다. 내부 요청·객체 ID는 표시하지 않는다. 칩 본문은 전체 요청 수와 전체에서 가장 오래된 시간을 유지한다.

원격 attach 는 대부분 headless/CLI 동작이고, GUI 로 보이는 것은 **mirror 워크스페이스**, **요청의 선행 배치·응답 대기 표시**, **점유된 대상의 readonly 표시**다. 둘 다 별도 화면을 만들지 않고 기존 화면의 상태로 표현한다.

### 트리거

`tasty remote attach --into-gui …` 또는 저장된 원격 행 활성화 → 로컬 GUI 에 mirror 워크스페이스가 **추가**된다(포커스/active 강제 전환 없음 — 부모 기획).

### UI 요소 인벤토리

- **mirror 워크스페이스** — 사이드바에 일반 워크스페이스처럼 노출되되 **이름과 subtitle 사이 별도 줄의 `>_→` glyph 와 Tag `info` "REMOTE"**로 로컬과 구분한다(`Workspace.mirror`). status dot 은 실행상태 전용이라 mirror 색을 싣지 않는다. 사이드바 표현 → [`features/sidebar/`](../sidebar/index.md).
- **mirror 콘텐츠** — 원격 트리(Pane/Tab/Surface)를 그대로 재구성해 [작업 영역](../work-area/index.md#화면) 렌더러가 그린다. 별도 위젯 없음.
- **점유된 대상의 readonly 표시** — 서버측에서 다른 client 가 점유한 surface 는 내용은 보이되 조작이 차단된 readonly 로 렌더(작업영역의 deferred/readonly 상태와 동일 경로).

### 상태별 시각

- **mirror 활성** — 이름·subtitle 사이 Tag `info` REMOTE. 원격 출력이 오면 즉시 갱신(3초 tick 은 backstop). status dot 은 별개로 실행상태(running/idle)만 표시.
- **점유 중(서버측)** — 그 surface 는 readonly. force-detach 되면 일반 surface 로 복귀.
- **강제 끊기 확인 팝업** — 사이드바 워크스페이스 행 우클릭의 강제 끊기가 여는 380px destructive confirm(헤더 close 글리프 danger + 대상 이름이 든 본문 + 취소/강제 끊기(danger)). headless · window scope · 중앙 정렬이라 대상 워크스페이스가 비활성이어도 보인다. 갤러리 specimen 은 점유 테두리와 같은 카드에 있다(`crates/tasty-gallery/src/catalog/components/chrome/occupancy_borders.rs`).
- **세션 끊김** — 자동 재연결(지수 백오프) 동안의 표시도 mirror 워크스페이스 상태로 흡수. 상태바 원격 항목은 원격 색을 빼고 재연결 상태어를 붙인다([원격 위치 표시](#원격-위치-표시)).

### 시각 소스

`gallery/layouts-loading-prelayout.jsx`는 생성 선행 배치와 응답 대기 표시의 시각 소스다. dot/워크스페이스 항목은 사이드바 시각 소스, mirror 타일은 작업영역 시각 소스를 따른다. 점유/mirror 는 *상태*일 뿐 새 레이아웃이 아니다.

확정 구조 변경은 영향받은 workspace에만 변경 통지를 예약한다. 이동은 이전과 이후 소속을 모두 포함하고 삭제는 이전 소속으로 판단한다. 같은 holder에 같은 트리를 보냈으면 중복 전송을 생략하며, 점유 해제·연결 종료 시 해당 전송 캐시를 제거한다. Result→Delta→tap 순서는 유지한다.

## 이미 연결한 상대에게 역점유 요청하기

기존 워크스페이스를 점유한 쪽만 요청을 받는다. 연결을 준비하는 중이라 워크스페이스 정보를 아직 받지 않은 쪽에는 보낼 수 없고 요청이 오류로 끝난다. 서버에서 IPC `attach.list`의 holder 번호를 사용한다. 역점유 요청은 원본 측이 직접 제공을 시작하기 전까지 권한을 바꾸지 않는다. 원본에서 승인하고 요청한 쪽에서 수신을 확인하면 기존 미러와 별개로 열린다.

- `tasty remote request-offer --client 1`은 번호 목록을 요청한다. 상대가 승인하면 `run.result`의 workspaces와 terminals에 원본 ID만 온다. 미러는 제외한다.
- `--workspace 513` 또는 `--surface 513`으로 대상 하나를 지정한다. 후자는 터미널에 사용한다. 응답 offering은 제공 요청을 시작했다는 뜻이다. 실제 제어권은 attach.list로 확인한다.
- `--cancel 7`은 대기 중인 요청 7을 철회한다. 이미 수락된 연결은 별도로 해제한다. 한 연결에 한 건만 대기한다. 기본 승인 제한은 60초다.
- 로컬 전용 IPC `remote.request_offer`는 client와 선택 인자 workspace_id, surface_id, cancel 중 최대 하나를 받는다. 목록 및 제공 요청은 run을, 철회는 cancelled를 돌려준다. 기존 채널에서 request_offer와 offer_reply를 주고받는다. 전송이 끊기거나 응답이 없으면 성공으로 간주하지 않는다.

### SSH 프로필의 자동 승인

기본값은 매번 수동 승인이다. 연결을 연 쪽에서 요청 창의 프로필·사용자와 호스트·SHA256 지문을 확인하고 종료 전까지 허용을 직접 선택한다. 이 선택은 해당 컴퓨터 전체를 신뢰하며 그 상대의 목록과 모든 로컬 워크스페이스·터미널 요청에 적용된다. Tasty를 종료하면 등록이 사라진다. `tasty remote offer-trust`로 목록을 보고 `--remove 프로필명`으로 해제한다. 로컬 IPC `remote.offer_trust`의 선택 인자 remove도 같다. IPC로 등록하지 않는다.

자동 승인은 사용자와 호스트가 명시되고 SSH 프로필이 단일 Ed25519 호스트 키를 고정한 경우에만 제공한다. extra_options에 StrictHostKeyChecking=yes, 단일 호스트 키 파일의 절대 경로를 지정한 UserKnownHostsFile, GlobalKnownHostsFile=none, KnownHostsCommand=none, VerifyHostKeyDNS=no, ControlPath=none, UpdateHostKeys=no, HostKeyAlgorithms=ssh-ed25519가 명시된 경우다. 키 파일을 읽을 때와 연결할 때 같은 내용을 쓴다. 조직의 별도 검증 설정이 필요하면 기존 설정과 수동 승인을 유지한다. 지문·접속 대상·프로필 중 하나라도 달라지면 자동 승인하지 않는다. SSH 자체의 접속 거부는 그대로 유지한다.

## 원격 탐색기에서 새 워크스페이스로 열기

서버가 `ipc.stream.file-workspace`를 알리고 기존 인증 끝점을 재사용할 수 있을 때만 요청한다. 기존 점유 연결의 `structural_op`에서 `kind: "new_workspace"`, 원격 탐색기의 `anchor_surface_id`, `surface_kind`, `params.file`을 보낸다. 서버는 점유·기준 화면의 소속·파일 핸들러·파일 경로를 검사한 뒤 기존 생성 저널로 작업 공간을 만든다. 서버의 선택을 유지한다.

성공한 `structural_result`는 `op_id`, `created_workspace_id`, `created_surface_id`를 싣는다. 요청한 클라이언트는 같은 연결에서 기다리던 연산 번호를 한 번만 소비한다. 기존 인증 끝점으로 별도 연결을 열어 새 미러를 추가한다. 에이전트 요청은 선택을 바꾸지 않는다. 생성 성공 뒤 별도 연결에 실패해도 생성 요청을 재전송하지 않는다. 서버의 작업 공간은 남으므로 원격 목록에서 연결할 수 있다.


### 원격 탐색기 즐겨찾기

서버는 `ipc.stream.explorer-favorites`로 지원을 알린다. 현재 워크스페이스를 점유한 연결만 `explorer_favorites` 요청의 list, add, remove를 사용할 수 있다. 응답 `explorer_favorites_result`에 서버의 최신 목록 또는 거절 이유를 보낸다. 클라이언트는 연결 시, 변경 요청 후, 연결 중 30초마다 목록을 받는다. 이전 서버는 모르는 제어 프레임을 무시하므로 지원 선언이 없으면 요청을 보내지 않는다. 로컬 경로 목록으로 대체하지 않는다.
