# 닫기와 실행 자원 회수

로컬 구조 닫기는 확정된 구조 변경, 원 실행 자원의 회수, 명령 완료를 구분한다. View가 사라졌다는 사실이나 논리 트리에서 surface가 빠졌다는 사실만으로 PTY·plugin 자원 회수가 끝난 것은 아니다. 저장과 게시 규칙은 [이벤트 저장소 (`tasty-event-store`)](event-store.md)에 있다.

## 명령에서 완료까지

1. GUI producer는 사용자 입력 시 대상 ID와 origin을 고정한다. keyed IPC는 원 method/params의 digest와 재시도 key를 먼저 admission에 넘긴다. key hit는 저장된 결과를 반환하고, miss의 `NeedsResolution`에서만 존재 여부·기본 대상을 해소한다. 원격 요청도 원 연결·origin binding을 유지한다. 수락한 대상은 나중의 포커스로 바꾸지 않는다.
2. worker는 닫을 대상과 cleanup 의무를 journal에 확정한다. App의 publication은 원 descriptor의 kind·activation, engine incarnation과 runtime epoch를 검사하고, 제거할 surface box와 Terminal/Pty를 `ResourceRetirement`에 넘긴다.
3. 논리 projection의 batch 적용과 ACK 뒤, cleanup effect의 원 attempt를 claim하여 실행한다. `ResourceRetirement`는 숫자 ID로 후속 자원을 다시 찾아 파괴하지 않고 이미 보유한 원 owner를 처리한다.
4. PTY retirement receipt와 원 plugin process·surface instance에 묶인 ACK/retirement receipt를 관측한다. metadata 정리와 회수 결과를 확정하고 명령의 모든 member 결과를 집계한다. 필요한 batch publication까지 완료한 뒤 응답을 공개한다.

## 관측 일시정지 범위

App은 journal 사실을 게시하는 동안 관측을 멈춘다. 이 동안 IPC·창 입력을 보류하고 plugin pump를 돌리지 않는다. 닫기에서는 다음 구간만 멈춘다(이 문서).

- 커밋 전(대상·cleanup 의무 확정과 batch 게시).
- 정리 항목의 claim 단계와 결과 확정 단계.
- 결과 확정 이후 응답까지.

3·4단계 사이의 receipt 대기에서는 관측을 멈추지 않는다. 닫히는 surface는 이미 구조와 View에서 빠졌으므로, 이때의 조회와 입력은 닫기가 반영된 구조를 본다. 닫힘 이벤트와 닫기 응답은 결과 확정 뒤에 나간다. receipt 대기로 넘어가는 즉시 plugin 회수 게시를 적용한다. 그래서 claim 이후에 처리되는 enable은 파괴 중인 surface를 새 프로세스에 다시 게시하지 않는다.

닫기는 접수한 뒤 대상을 해석하기까지 시간이 걸린다. 그 사이에 plugin 프로세스가 새로 떠도 접수된 닫기가 회수할 수 있는 surface는 다시 게시하지 않는다. App은 IPC 명령마다 처리 직전에, 그리고 journal 턴마다 이 목록을 plugin host에 넘긴다. 아직 해석하지 않은 닫기는 현재 구조로 해석해 대상을 구한다. 닫기가 그 surface를 회수하지 않고 끝나면(실패·취소) 목록에서 빠질 때 다시 게시한다. Tasty가 닫기보다 enable을 먼저 처리했다면 그 시점의 surface는 살아 있으므로 새 프로세스에 게시한다. 이후의 닫기는 새 프로세스에 파괴 요청을 보내고 그 응답으로 확정하므로, 닫힌 surface의 인스턴스는 새 프로세스에 남지 않는다. 서로 다른 IPC 연결로 보낸 요청은 보낸 순서대로 처리된다는 보장이 없고, Tasty는 그 순서를 맞추지 않는다(이 문서의 다른 연결 절).

앱 종료는 receipt 대기도 기다린다. 닫기가 한 번 응답하고 결과(시한이 지나면 `Uncertain`)를 기록한 뒤 종료가 진행된다([종료 시퀀스](shutdown-sequence.md)).

생산 경로는 `src/app/journal/commands/close.rs`, `src/runtime/journaling/resource_retirement.rs`, `src/app/journal/resource_cleanup.rs`다. GUI의 cache·선택 보정과 toast는 이 실행 원본을 대신하지 않는다.

## 같은 자원을 다루는 다른 명령

receipt 대기 중 관측이 재개돼도 같은 자원을 다루는 다른 명령에 대해 다음을 보장한다(이 문서).

| 상황 | 보장 | 근거 |
|---|---|---|
| 같은 surface·workspace id | 회수 중인 id는 다시 쓰이지 않는다 | id 예약은 단조 증가하며 되감지 않는다. 닫은 항목 복원도 새 id를 받는다. metadata 정리는 id가 다시 살아 있으면 거절한다 |
| 같은 plugin disable·재기동 | 먼저 보낸 파괴 요청은 원 세대 회수로 확정된다. 닫기를 접수한 뒤에 처리되는 enable은 그 닫기가 회수할 수 있는 surface를 새 프로세스에 다시 게시하지 않는다. 접수 뒤 해석 전까지는 접수된 닫기 목록이, claim 이후에는 회수 게시 즉시 적용이 막는다. 닫기보다 먼저 처리된 enable의 경우는 아래 행 | 세대 회수 확정, 접수된 닫기의 재게시 보류, 회수 게시 즉시 적용 |
| 다른 연결의 enable이 닫기 접수보다 먼저 처리됨 | 닫힌 surface의 인스턴스가 새 프로세스에 남지 않는다. 새 프로세스가 잠깐 열었다가 파괴 요청으로 닫는다 | enable 시점에 살아 있는 surface를 게시하고, 뒤이은 닫기는 새 세대에 `surface.destroy`를 보내 그 응답으로 확정한다. plugin SDK는 호스트 요청을 한 워커에서 순서대로 처리한다 |
| 엔진 은퇴 | receipt가 남은 엔진은 해제하지 않는다 | 엔진 해제는 정리 항목·보류 회수가 빌 때까지 기다린다 |
| 같은 워크스페이스의 다른 닫기 | 같은 자원을 두 번 회수하지 않는다 | 회수 대상은 이미 구조에서 빠졌다. 뒤 명령의 `Claim`·`Finish`는 여전히 일시정지한다 |
| 사용자 창 입력 | 입력은 닫기가 반영된 구조를 대상으로 바로 처리된다 | 닫힌 surface는 이미 View·구조에 없다. 일시정지 단계의 입력 보류·재검사는 그대로다 |
| 앱 종료 | 종료가 걸린 닫기도 응답을 한 번 보내고, 종료 전에 결과를 기록한다 | 종료는 `Running` 정리를 기다리고 그동안 회수 응답을 직접 처리한다. 상한은 receipt 시한이다 |
| 레이아웃 저장·surface capture·preset capture | 닫히는 surface를 저장하거나 되살리지 않는다 | 닫히는 surface는 구조와 runtime 표에서 빠져 `ResourceRetirement`만 쥐고 있다. 저장·capture는 닫기가 반영된 상태를 읽는다 |
| 원격 attach 갱신·해석 대기 요청 | 클라이언트가 닫기 중간 상태를 받지 않는다 | 구조 변경은 이미 확정·게시됐다. 클라이언트는 닫기가 반영된 구조를 받는다. 닫힘 이벤트는 결과 확정 뒤에 나간다 |

## 실패와 불명 결과

| 관측 | 의미 |
|---|---|
| 요청 접수·Running claim | 실행할 권한과 원 attempt를 고정했다. 회수 완료가 아니다 |
| 실제 child reap 또는 원 plugin receipt 완료 | 해당 물리 자원의 회수 증거다. 별도 metadata·명령 완료 의무가 남을 수 있다 |
| surface 를 만든 원 plugin 프로세스의 회수 완료 | 그 프로세스 안의 surface 인스턴스도 남지 않았다는 증거다. disable·무응답 재시작·교체로 원 프로세스가 회수된 뒤 그 surface 를 닫으면 파괴 요청 없이 성공으로 확정한다. 회수 중이면 회수가 끝날 때 확정한다. 닫기 정리의 짧은 게시 단계로 관측이 멈춘 동안에는 pump가 돌지 않으므로, 정리 폴링이 끝난 회수를 거둬 확정하고 다시 띄우기는 관측이 재개된 뒤로 미룬다. 회수한 세대는 등록된 surface나 mesh bootstrap이 가리키는 동안만 기록에 남고, 다음 회수 때 가리키는 것이 없는 세대를 지운다. 새 프로세스가 뜨면 남은 surface 를 다시 게시하므로([플러그인 개발](../dev-guide/plugin-development.md)의 Surface kind 절) 그 뒤의 닫기는 새 프로세스에 파괴 요청을 보낸다. 다시 게시되지 않은 surface 만 옛 세대의 회수로 확정한다. 먼저 보낸 파괴 요청의 응답을 원 프로세스 회수(disable·교체·무응답 재시작·채널 끊김 뒤 회수) 때문에 더 받을 수 없게 되면, 그 요청도 같은 세대 회수 증거로 확정한다. receipt 대기 중에는 관측이 멈추지 않으므로 닫기를 기다리는 동안 보낸 disable도 바로 처리되고, 그 회수가 시한 안에 닫기를 확정한다. 회수가 닫기 응답 시한 뒤에 일어나면 응답은 `Uncertain`이고 이후 재조정에서 성공으로 확정된다 |
| timeout·연결 유실·원 plugin 응답 부재(회수 기록이 없는 원 프로세스 부재 포함) | 성공 또는 알려진 실패로 단정하지 않는다. operation의 `Uncertain`과 receipt의 불명 관측을 유지한다 |
| 뒤늦게 도착한 정확한 원 receipt | 같은 attempt의 reconciliation 근거다. 새 자원에 cleanup을 다시 실행하는 근거가 아니다 |

`OperationOutcome`의 Succeeded/Failed/Cancelled/Superseded/Uncertain과 물리 receipt 상태는 같은 enum이 아니다. 원 실행 결과가 불명인데 자동 재실행해 성공으로 덮지 않는다. `resource_cleanup.rs`는 대조가 필요한 owner와 receipt를 계속 보유한다.

## 사용자 기록과 headless

사용자 닫기·IPC/에이전트 닫기·프로세스 종료의 origin은 다르다. 사용자 선택 및 닫은 항목 복원 기록은 해당 origin과 명령의 기록 정책을 따른다. 원격 mirror의 구조 변경은 로컬 구조 writer로 실행하지 않고 서버에 전달하며, 기존 user/agent wire 호환을 유지한다([원격 attach](../features/remote-attach/index.md)).

GUI와 headless 모두 동일한 domain commit·effect·회수 의무를 수행한다. headless에는 로컬 View cache·선택·popup 후처리가 없다. 일반 host-event plugin bus나 headless attach client를 추가로 지원한다는 뜻은 아니다([headless 경계](../dev-guide/headless-build-boundaries.md)).

## Engine과 workspace 수명

workspace가 확정 구조에서 실제로 제거되면 그 TaskScope의 해당 runner에 stop을 요청한다. 같은 engine 안의 순서 변경이나 View 개폐는 stop 사유가 아니다. runner stop, task cancel, OS 자식 kill은 별개의 계약이다.

창을 닫을 때 engine을 보존하는 park와 engine 자체를 은퇴시키는 retiring을 구분한다. retiring owner는 `EngineRegistry.sessions`에 남는다. Preserve는 final View checkpoint를 기다리고, Discard는 필요한 stream retirement를 확정한다. View 생성 실패로 owner만 회수하는 경우에는 정상적으로 열린 기존 journal stream을 삭제하지 않는다.

Releasing 단계는 원 runner의 실제 join과 `EngineRelease`의 물리 자원 receipt를 기다린 뒤 owner와 슬롯을 해제한다. 일반 engine 해제는 timeout으로 완료를 가장하지 않는다. 앱 전체 종료의 대기 상한은 미회수 경고와 함께 별도로 처리한다([종료 시퀀스](shutdown-sequence.md)).

## 확인 범위

위 내용은 현재 소스의 책임과 순서다. PTY reap, plugin ACK 유실, View 소멸, crash 뒤 Recovery, GUI/headless의 응답 시점을 실행으로 확인하는 일은 별도다.

## 사용자 닫기 중 화면과 저장 실패

사용자가 닫으려는 대상이 확정되면 해당 엔진의 화면에서 대상 본문을 제외한다. 현재 선택이 닫히는 경우 살아 있는 이웃으로 옮긴다. 요청이 끝났다는 이유로 과거의 선택을 다시 적용하지 않는다. 실행 자원은 기존 journal 확정과 회수 절차를 따른다.

닫기 명령 자체를 기록한 뒤 선택적인 복원 자료에 SQLite의 저장 공간 부족 오류가 발생하면 복원 자료 없이 닫기를 계속한다. 닫기가 확정된 경우에만 로컬 사용자에게 저장 실패를 알린다. 명령 자체의 쓰기 실패, 세대 불일치, 손상된 자료는 이 처리 대상에서 제외한다. 이 때 거절된 닫기는 확정된 것으로 보고하지 않는다.
