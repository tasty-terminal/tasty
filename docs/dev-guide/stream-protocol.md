# Tasty Stream Protocol(stream/1)

이 문서는 attach의 메시지 계약을 다룬다. stream/1은 이 계약의 이름이다. 연결 식별자와 핸드셰이크 버전은 바뀌지 않는다.
전송 계층은 tasty-network의 [핸드셰이크](https://github.com/tasty-terminal/tasty-network/blob/cf4cf0ba338dee1089d6fd16592c40ca633b6cd1/docs/design/handshake.md), [프레임과 역할](https://github.com/tasty-terminal/tasty-network/blob/cf4cf0ba338dee1089d6fd16592c40ca633b6cd1/docs/design/transport.md), [신뢰 경계](https://github.com/tasty-terminal/tasty-network/blob/cf4cf0ba338dee1089d6fd16592c40ca633b6cd1/docs/design/threat-model.md)를 따른다.
앱의 점유 수명과 UI 처리는 [Attach 메커니즘](attach-behavior.md)에서 설명한다.

## 연결 시작과 종료

workspace 제공자가 ACK 뒤 첫 Control로 `attached_workspace`를 보낸다. 거절한 경우에는 `attach_error`를 보낸다. 제공자는 그 앞에 변경 알림·상태·요청 같은 다른 사건을 보내지 않는다. 그 사이의 변경은 descriptor나 그 뒤의 조회에 담거나 descriptor 뒤에 보낸다. 연결을 건 쪽과 제공자가 같아도 첫 descriptor는 제공자가 보낸다. holder는 해당 연결에서 점유를 얻은 쪽이다. 전송 연결을 여는 것만으로 점유가 생기지 않는다. 개별 surface 연결의 첫 성공 사건은 `attached`다.

점유를 잡은 뒤 첫 Control을 보내기 전에 점유가 강제로 풀리면 제공자는 `force_detached` 대신 사유 `force_detached`를 실은 `attach_error`를 보낸다. 그 사이에 점유한 workspace를 잃어 제공자가 점유를 정리한 경우(`detach_missing_workspace`)의 사유는 `workspace_not_found`다. 준비 회차가 점유는 그대로인데 workspace가 없다는 것을 먼저 발견해도 같은 사유로 거절한다. workspace는 있지만 구성원이 바뀌었으면 `target_changed`다. 제공자는 사유 `force_detached`의 거절을 `force_detached`처럼 연결을 끝내는 프레임으로 쓴다. client는 사유 `force_detached`의 거절을 연결된 뒤 받은 `force_detached`와 같이 다루어 다시 붙지 않는다. 이 사유를 모르는 client는 일반 거절로 다룬다. 이전 제공자는 이때 첫 Control로 `force_detached`를 보낸다. client는 그것도 같은 거절로 읽고, 사유가 `workspace_gone`이면 `workspace_not_found` 거절로 읽는다.

workspace attach를 여는 handshake의 `ext`에는 세 필드를 실을 수 있다(`crates/tasty-attach-protocol/src/attach_options.rs`). 서버는 모르는 `ext` 필드를 무시하고, 형식이 틀린 값은 없는 것으로 읽는다.

- `yield: true`: 다른 client의 유효한 workspace attach가 오면 자리를 내준다. 서버는 이 연결에 사유 `yielded`의 `force_detached`를 보내고 새 요청에 점유를 준다. 없으면 새 요청을 `already_attached`로 거절한다.
- `resume: {client, instance, explicit?}`: 이 client의 직전 연결 번호와 그때 서버의 `instance_id`(32자리 16진수). 서버의 현재 인스턴스와 다르면 쓰지 않는다. 자동 재연결이 양보로 끊긴 번호를 이으면 사유 `force_detached`의 `attach_error`로 거절한다. 그렇게 거절한 연결의 번호를 잇는 자동 재연결도 같이 거절한다. `explicit: true`는 사용자가 직접 요청한 연결이라 이 거절을 하지 않는다.
- `expect_instance`: 대상을 고를 때 본 서버의 `instance_id`(32자리 16진수). 받은 서버의 인스턴스와 다르면 점유를 잡거나 넘기기 전에 사유 `target_changed`의 `attach_error`로 거절한다. 이 필드를 모르는 이전 서버를 위해 client도 링크를 연 뒤 상대의 인스턴스를 대조한다.

`already_attached` 거절의 `holder`는 점유한 연결의 번호다. client는 이 번호와 handshake에서 받은 서버 인스턴스를 함께 비교해 자기 직전 연결인지 정한다.

이 순서는 client가 첫 descriptor를 받은 뒤에 말을 시작한다는 전제에서 성립한다. client는 확장 선언(`agent_hello`, `graph_hop_hello`, HTML viewer 지원을 알리는 `html_capabilities` 등)과 조회를 descriptor 뒤에 보낸다. 먼저 보내면 그 응답이나, 그 선언으로 열린 사건(이전 연결에서 시작한 호출의 `agent_call_result`, 그래프 조회 등)이 descriptor보다 앞설 수 있다.

수신자는 descriptor의 원격 ID를 기준으로 트리와 surface 역할을 연결한다. 초기 mux 스냅샷을 먼저 적용하고 이후 출력을 더한다. 트리 변경은 구조 요청에 대한 결과와 실제 구조 변경을 구분한다. `force_detached`를 받으면 해당 연결의 점유를 종료한다. 기존 연결의 요청 결과를 다음 연결로 옮기지 않는다.

## 호환과 응답

- 필드 정의는 `crates/tasty-attach-protocol/src/descriptor.rs`의 AttachedWorkspaceDescriptor와 `lib.rs`의 StreamControl·StructuralOp, `request.rs`의 AttachRequest를 따른다. stream_capabilities가 없으면 빈 목록, pty_input이 없으면 vt로 읽는다. path_syntax 미지정과 알 수 없는 값은 원격 경로 양식을 단정할 근거가 아니다.
- system.info의 지원 목록과 현재 연결의 descriptor 목록은 서로 다르다. 선택 기능은 그 기능을 협상하는 위치에서 확인한다. 모르는 확장 이벤트를 기존 요청의 성공으로 해석하지 않는다.
- `list_dir_request`, `git_query_request`, `markdown_content_request`는 같은 request_id의 `list_dir_result`, `git_query_result`, `markdown_content_result`로 응답한다. Git의 worktree_path와 diff_path가 없으면 null 키를 유지한다. `markdown_changed`는 요청 응답과 독립된 변경 알림이다.
- client_loss_notify는 손실 통지 수신 선언이다. StreamHub는 선언한 연결에 누적 손실을 loss로 알리고, 수신자는 다시 붙어 스냅샷으로 복구한다. 터미널 구독이 넘치면 선언과 관계없이 연결이 종료될 수 있다. 리사이즈 결과와 입력 수신·처리 확인은 각자 요청의 의미만 보장한다. 점유를 잃은 뒤에는 이전 입력을 새 대상으로 재전송하지 않는다.

## 호스트 적합성

- 서버·GUI·CLI는 `tasty_attach_protocol::decode_control`로 공통 메시지를 읽는다. 공통 형식으로 읽히지 않으면 각 방향의 확장을 시도하고 모르는 사건은 무시한다. `outbound::ServerReply`는 송신 필드를 결정하고 `reply::AttachReply`는 이전 버전에서 빠질 수 있는 필드를 처리한다. 거절 응답의 holder와 목록의 volume은 모르면 null이다.
- `rpc.rs`는 workspace.list, attach.list, workspace.create, system.info의 엔진 정보 형식을 정의한다. system.info의 capabilities는 이름과 버전을 가진 객체 목록이다. descriptor의 stream_capabilities는 연결에서 쓸 수 있는 이름 목록이다. loss는 수신 측 선언을 별도로 요구하며 workspace-close와 HTML 계열은 descriptor에서 확인한다. 새 연결에서는 다시 협상한다.
- 일반 점유에서 holder가 연결을 다시 시도한다. 제공자는 이미 연결한 holder에게 `request_offer`로 역점유를 요청할 수 있고 응답은 `offer_reply`로 받는다([역점유 요청](../features/remote-attach/index.md#이미-연결한-상대에게-역점유-요청하기)). 요청만으로 점유가 바뀌지 않으며 역할을 바꾸더라도 descriptor는 제공자 쪽에서 보낸다. mirror를 다시 점유해 중계하지 않는다.
- 새 호스트는 `tests/attach_common/conformance.rs`에 전송 계층을 통과한 프레임을 제공한다. 첫 응답은 workspace_opening_frame으로, 분할 성공과 뒤따르는 전체 트리는 split_frames로 대조한다. 시간 제한은 호출자가 정한다. 분할 트리 기준 파일은 `crates/tasty-model/src/layout/split.golden.json`이다. 트리 구성과 표시 상태는 모델에 두고 메시지 계층에는 완성된 JSON만 전달한다.

## Control 사건

- `input_checkpoint`
- `input_processed`
- `input_receipt_opt_in`
- `input_target`
- `receipted_paste`
- `input_receipt`
- `resize`
- `resize_redraw`
- `activity`
- `client_resize`
- `resize_rejected`
- `client_attention_clear`
- `structural_op`
- `structural_result`
- `structural_delta`
- `bulk_begin`
- `bulk_commit`
- `bulk_result`
- `mesh_context`
- `mesh_input`
- `mesh_full_resend_request`
- `mesh_edit_support`
- `mesh_edit_outcome`
- `mesh_ime_cursor`
- `attention`
- `notification_sound`
- `request_offer`
- `offer_reply`
- `cwd`
- `foreground`
- `mesh_error`
- `loss`
- `client_loss_notify`
- `client_terminal_effects`
- `list_dir_request`
- `git_query_request`
- `markdown_content_request`

## 서버 응답과 변경 알림

`crates/tasty-attach-protocol/src/reply.rs`의 `AttachReply`가 다음 사건을 구별한다. 거절 사유와 점유자, 조회 실패, 최초 스냅샷의 순서는 `src/remote/server/stream_contract.rs`에서 실제 송신 큐로 확인한다.

- `attach_error`
- `list_dir_result`
- `git_query_result`
- `markdown_content_result`
- `markdown_changed`

## 기능 이름

- `ipc.stream.resize-ack`
- `ipc.stream.resize-redraw`
- `ipc.stream.input-ack`
- `ipc.stream.input-receipt`
- `ipc.stream.workspace-close`
- `ipc.stream.file-workspace`
- `ipc.stream.split-placement`
- `ipc.stream.inherit-cwd`
- `ipc.stream.notification-sound`
- `ipc.stream.explorer-write`
- `ipc.stream.agent-children`
- `ipc.stream.terminal-read`
- `ipc.stream.file-download`
- `ipc.stream.html-transfer-v1`
- `ipc.stream.html-entry-v1`
- `ipc.stream.html-resources-v1`
- `ipc.stream.html-http-v1`
- `ipc.stream.html-http-reload-v1`
- `ipc.stream.html-https-v1`
- `ipc.idempotency-key`
- `ipc.workspace-overview`

다른 파일이 정의하는 이름도 있다. 탐색기 즐겨찾기의 `ipc.stream.explorer-favorites`는 `crates/tasty-attach-protocol/src/favorites.rs`, 프로세스 사이 트리·workflow 조회의 `ipc.stream.graph-hop`과 `ipc.stream.graph-hop.workflow`는 `crates/tasty-attach-host/src/graph_hop.rs`에 있다. `ipc.stream.loss-notify`는 system.info의 지원 목록(`crates/tasty-ipc/src/capability.rs`)에만 있다.

## 조회와 파일 작업

- **`list_dir_request`/`list_dir_result`**(docs/features/remote-attach/index.md) — 원격 디렉토리 나열(file picker). host popup
  wrapper 가 요청을 소유하고 응답을 직접 소비 — 소유자가 host 프로세스 내부라 `sent_at.elapsed()`
  로 매 프레임 soft timeout(8초)을 직접 판정할 수 있다. `dir` 가 비어 있으면 서버는 자기 홈을 읽고
  응답의 `dir` 에 그 경로를 싣는다. client 는 연결·재연결마다 이 형태로 원격 홈을 한 번 묻고
  (`home_probe.rs`), 응답을 explorer 주소창의 `~` 에 쓴다. 이 요청에는 소비자 surface 가 없고 응답의
  목록은 버린다. 응답의 `volume` 은 읽은 폴더가 있는 볼륨의 식별자다(Unix 는 장치 번호, Windows 는
  드라이브·UNC 접두에서 만든 값). 같은 서버에서 읽은 값끼리만 비교할 수 있고, 모르면 싣지 않는다.
- **`git_query_request`/`git_query_result`**(docs/features/remote-attach/index.md) — 원격 저장소 status/log/diff/worktrees 조회
  (git-viewer). 각 커밋은 커미터의 Unix 초 `unix_secs`와 UTC 기준 분 단위 오프셋 `offset_minutes`를
  부호 있는 정수로 보낸다. 구버전 호환용 `time`은 1970년 이전을 0초로 처리한 UTC 문자열이다.
  구버전 서버에는 숫자 필드가 없다. 응답의 **소비자가 host 가 아니라 별도 프로세스인 plugin** 이라는 점이 file picker와
  다르다 — host(`src/app/attach/attach_client/output/apply_event.rs`)는 payload 를 해석하지 않고 그대로 `PluginManager::
  emit_host_event_to_plugin`(Event Bus 의 owner-unicast 경로, 구독 등록 여부 무관 —
  `command.invoked` 와 동일 메커니즘)으로 `mirror.git.query_result` 이벤트를 그 요청을 건 plugin 에
  전달만 한다. 요청 트리거도 plugin→host `mirror.git.query` IPC(비동기 accept — `request_id` 만 즉시
  회신하고 실제 forward 는 `RemoteState.pending_git_query_forward` 를 다음 tick 에 drain)로 plugin
  이 직접 건다. 받을 plugin 은 plugin id 가 아니라 IPC 호출자로 정한다. 송신에 성공하면 세션의
  `git_query_requesters`(`request_id` → plugin)에 적고, 회신이 오면 그 plugin 에만 보낸다. 대기 표시는
  요청의 `consumer` popup 이 요청한 plugin 의 것일 때만 건다. plugin 이 아닌 호출자의 요청에는 받을 곳이
  없어 보내지 않는다. **응답 대기 시간 제한(soft timeout)은 없다.** 파일 피커와 달리 요청을 관리하는
  플러그인이 별도 프로세스로 실행되며, 호스트의 프레임마다 대기 시간을 확인하는 처리가 없다. 세션 자체가
  끊기는 경우는 보내기 전(send-time 실패)이든 보낸 뒤(`cleanup_mirror_workspace` 가
  `request_id=0` sentinel 로 강제 abandon. 그 세션에 요청을 건 plugin 마다 한 번 보낸다)든 즉시 `ok:false` 로 커버된다 — 빠진 건 "연결은 계속
  살아있는데 원격 tasty 프로세스 자체가 응답만 안 주는" 좁은 경우다. docs/features/remote-attach/index.md의
  원격 조회 한계를 참고한다. egui-mesh popup 은 `popup.set_context`
  가 dirty 상태 변경시에만 나가 비동기 push 만으로는 다음 프레임 렌더가 보장되지 않으므로,
  `MainViewState.plugin_mesh_popup_pending_repaint: HashSet<u64>` 로 강제 repaint 를 예약한다
  (`popup_render.rs` 의 dirty OR-체인에 합류).
- **`explorer_op_request`/`explorer_op_answer`/`explorer_op_cancel` → `explorer_op_progress`/`explorer_op_result`**
  (docs/features/remote-attach/index.md) — 원격 explorer 의 파일 작업(새 폴더·새 파일·이름 변경·휴지통·복사·이동·되돌리기·남은
  원본 지우기). 조회와 달리 서버 파일을 바꾸므로 서버가 descriptor 의 `stream_capabilities` 에
  `ipc.stream.explorer-write`(버전 1)를 알리고, client 는 그 목록이 있는 연결에만 보낸다. 구 서버는
  이 event 를 조용히 버려 응답이 오지 않기 때문이다. workspace 전체 닫기 op 도 같은 이유로
  `ipc.stream.workspace-close` 가 있는 연결에만 보낸다(위 "서버 workspace 닫기").
  - **실행**: 서버는 로컬 explorer 와 같은 작업 엔진(`src/app/files/file_jobs/`)을 작업 스레드에서 돌린다
    (`file_jobs::remote::RemoteJobs`). gui·headless 서버 모두 같다. 연결마다 한 번에 하나만 실행하고,
    실행 중에 온 요청은 `busy` 로 거절한다. client 가 결과를 받은 뒤 다음 요청을 보낸다.
  - **요청**: `{"event":"explorer_op_request","op_id","op"}`. `op` 는 `{"kind":"paste","paths","destination","cut"}`·
    `trash{paths}`·`rename{path,name}`·`create{dir,name,folder}`·`undo{steps}`·`remove_leftovers{dest,leftovers}`
    이다(`file_jobs::remote::RemoteOp`). 경로는 서버 경로다.
  - **진행·질문**: 엔진이 진행 표시를 깨울 때마다(최소 100ms 간격, 질문을 띄우고 거둘 때는 바로)
    `{"event":"explorer_op_progress","op_id","progress","ask"}` 를 보낸다. `ask` 가 null 이 아니면 이름
    충돌의 답을 기다리는 중이다. client 는 `{"event":"explorer_op_answer","op_id","choice","apply_all"}`
    (`choice`: `keep_both`·`skip`·`replace`·`cancel_rest`)로 답하고 `explorer_op_cancel` 로 남은 항목을 멈춘다.
  - **결과**: `{"event":"explorer_op_result","op_id","result"}`. `result` 는 항목별 결과
    `{"report":{"report","truncated"}}`, 이름 변경·새 항목의 `{"simple":{"error"}}`, 시작하지 않은
    `{"refused":{"reason"}}`(`not_holder`·`busy`·`invalid`·`unavailable`) 중 하나다. 항목별 결과가 700 KiB 를
    넘으면 되돌리기 단계와 남은 원본을 빼고 목록을 반씩 줄여 `truncated: true` 로 보낸다. client 는 줄인 결과의
    Retry 에 줄인 목록이 아니라 자기가 보냈던 경로와 남은 원본(`Report`의 `resend` 필드)을 그대로 다시 보낸다.
  - **인가**: 디렉토리 조회와 같이 `client_holds_workspace(client_id)` 하나다. 경로를 점유 workspace 안으로
    제한하지 않는다. SSH 로 그 호스트에 셸을 쓸 수 있는 사용자가 이미 할 수 있는 일이다. 서버 사용자의 파일
    권한이 그대로 적용되고 권한 거부는 항목별 실패가 된다.
  - **끊김**: 연결이 끊기면 서버는 그 연결의 작업을 취소한다. 엔진의 취소 규칙대로 지금 항목에서 멈추고 준비
    중 사본은 지운다. 답을 기다리던 작업도 멈춘다. 서버가 내려갈 때는 실행 중인 작업을 취소하고 2초까지 기다린다.
- **조회할 cwd 선택**: 두 API는 경로를 얻는 방식이 다르다.
  `list_dir_request`는 클라이언트가 보낸 `dir` 문자열을 그대로 사용한다.
  `git_query_request`는 `worktree_path`가 없으면 서버가 `surface_id`로 해당 PTY를 찾아
  `TerminalStore::cwd(surface_id)`를 호출한다. Terminal의 OSC-7 캐시를 먼저 보고 같은 항목의 Pty에서 PID를 빌려 `/proc`·`proc_pidinfo`로
  보완하므로, 원격 셸이 OSC 7을 보내지 않아도 OS에서 cwd를 조회할 수 있다.
  클라이언트가 재생한 OSC-7 정보에 의존하지 않는다.

### 파일 핸들러의 원격 생성

`ipc.stream.split-placement`가 있어야 기준 화면보다 앞에 배치하는 분할을 보낸다. 필드 생략은 뒤에 배치한다. `ipc.stream.file-workspace`는 별도 워크스페이스를 만드는 `structural_op`의 `new_workspace` 종류를 허용한다. 연산 번호와 같은 연결에서 받은 `structural_result.created_workspace_id`만 별도 미러 연결에 사용한다. [서버 처리와 선택 규칙](../features/remote-attach/index.md#원격-탐색기에서-새-워크스페이스로-열기).
