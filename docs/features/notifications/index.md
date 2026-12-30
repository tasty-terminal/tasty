# 알림 (Notifications)

## 전용 알림 영역의 기준과 현재 범위

[피드백 원칙](../../principles/feedback-and-recovery.md)에 따른 전용 알림 영역은 LNB 하단 Tools 등 버튼 블록 바로 위의 작은 공간에 둔다. 워크스페이스 행의 attention 배지와 별개이며, 간단한 정보를 표시하고 사용자가 직접 누르면 팝업에서 상세 내용을 확인한다.

오류·경고·정보마다 확인하지 않은 알림 개수를 표시한다. 오류는 빨간색, 경고는 노란색, 정보는 파란색이며 정보 색은 LNB의 완료된 surface 개수 표시와 같다. 색을 공유해도 완료 surface 수와 미확인 알림 수를 합치지 않는다.

LNB 요약 영역은 세 레벨의 미확인 개수를 표시한다. 사용자가 요약을 클릭하면 현재 윈도우의 상세 팝업을 연다. 사이드바로 열면 패널이 포커스를 받는다. 단축키로 열면 기존 포커스를 유지하며, 패널을 클릭한 뒤에는 Esc로 닫을 수 있다. 요약은 사이드바나 상·하 바에 놓인다. 요약을 누르면 팝업은 요약에서 작업 영역 쪽으로 열린다. 그 기준 좌표는 `src/adapters/ui/notices/notification.rs`의 `summary_popup_pos`가 정한다. 단축키와 명령 팔레트는 요약이 어디 있든, 보이든 말든 팝업을 연다. 요약은 단축키를 누르기 쉽게 화면에 둔 버튼일 뿐이고, 숨긴 바나 요약을 꺼내 보이지 않는다. 단축키로 연 팝업의 기준 좌표는 `shortcut_popup_pos`가 팝업이 처음 보이는 패스의 배치로 정한다. 그다음 매 프레임 `follow_notifications`가 위치와 크기를 보정해 팝업을 타이틀바 아래 room 안에 둔다. 크기 토큰(`notifications-popup-width`·`height`)은 테두리를 포함한 바깥 크기다. 정확한 규칙은 이 세 함수와 그 시험(`src/adapters/ui/notices/tests/notification_tests.rs`)이 정본이다. 팝업이 열린 동안 요약은 open 모양이다. 알림 도착은 포커스를 옮기지 않으며, 팝업을 열거나 닫는 것만으로 읽음 처리하지 않는다. workspace attention 표시는 별도로 유지한다.

[피드백 원칙](../../principles/feedback-and-recovery.md#알림에-남길-문제)에 따라 호스트가 스스로 남기는 오류·경고는 사용자가 직접 조치할 수 있는 문제로 한정한다. 조치할 수 없는 내부 문제는 로그에만 남긴다. 현재 `src/system_notice.rs`로 알림을 남기는 기존 경로는 이 기준으로 다시 분류하지 않았다. 로그는 release에서 `~/.tasty/debug.log`(warn 이상)에 남지만 host를 시작할 때마다 비우며, crash report 파일에는 담기지 않는다([크래시 진단](../../dev-guide/crash-diagnostics.md)).

- **Status**: Implemented
- **주체**: 로컬 사용자 (에이전트도 `notification.create` 로 발행 가능)
- **설계**: [국제화 (i18n)](../../dev-guide/i18n.md) (제목은 표시 전용 · `notification.create` 기본 제목은 UI 문구)
- **코드**: `NotificationStore` (notification 모델); IPC `notification.{list,create,counts,read}`
- **화면**: LNB 알림 요약 · 알림 패널 popup/fullscreen (Window 스코프) · workspace attention 배지

## 목적

터미널이 보낸 OSC 알림 시퀀스와 시스템 이벤트를 모아 **인앱 알림 패널·소리·surface 하이라이트·사이드바 배지**로 노출한다.

## 내부 동작

### OSC 시퀀스 감지

termwiz Parser 의 OSC 액션을 인터셉트해 알림 이벤트 생성 — OSC 9(iTerm2/ConEmu), OSC 99(Kitty), OSC 777(rxvt), BEL. (OSC 7=cwd 변경, OSC 0/2=타이틀 변경은 알림이 아닌 별도 처리.)

**벨(BEL) 토글**: BEL 알림(제목은 `notification.bell_title` 번역값)은 전역 `notification.enabled` 위에 벨 전용 `general.bell_notification`(기본 off, 설정 화면의 알림 탭 "벨 알림 표시")을 한 겹 더 얹어 게이트한다. 기본 설정에서 벨은 알림이 아니다. off 면 벨 알림 항목 자체를 만들지 않고, 사용자가 등록한 `bell` 훅은 그대로 실행한다(훅=명시적 자동화). `cascade_terminal_bell_ring` 참조.

### 제목은 표시 전용 — 식별은 별도 필드로

호스트가 스스로 만드는 알림 제목은 전부 `t()` 번역값이라 `general.language` 에 따라 달라진다 — 벨은 `notification.bell_title`, `notification.create` 가 `title` 없이 호출되면(`tasty notify "본문"`) `notification.default_title`, telemetry 이상 탐지·cap 알림은 `telemetry_notice.*`. 따라서 제목 문자열은 **기계적 식별자가 아니다**. 알림의 출처를 구분해야 하는 소비자는 식별 필드를 본다 — 훅은 `HookEvent::Bell`(셸 env `TASTY_HOOK_EVENT=bell`, payload 에 제목 없음 — [hooks](../hooks/index.md)), plugin 은 `notification.created` 이벤트의 `source`. 제목 비교(`title == "Bell"`)로 분기하는 코드는 언어를 바꾸는 순간 깨지므로 두지 않는다. cap 승인 요청의 제목·본문도 번역값이고, 승인 레코드(`approval.get`·`approval.list` 등)에서 출처와 대상은 `metadata` 의 `source`(`telemetry.cap`)·`cap_id`·`metric` 으로 가린다. telemetry 알림 본문의 `key=value` 필드는 언어와 관계없이 같다. 근거·대안: [국제화 (i18n)](../../dev-guide/i18n.md).

### NotificationStore

저장할 창과 알림의 출처는 독립적이다. `notification.list`의 `source_kind`는 `surface`, `workspace`, `plugin`, `host`, `none` 중 하나다. `workspace_id`, `surface_id`, `plugin_id`는 해당 출처의 ID가 없으면 JSON null이다. 대상 없이 하나뿐인 작업 공간에 전달한 IPC 알림은 `none`이다. 플러그인·호스트·출처 없는 항목은 전체 집계와 읽음 처리에 포함하며 작업 공간별 필터에서 제외한다.

목록의 출처 줄은 화면이면 작업 공간 이름과 화면 번호, 작업 공간이면 이름만 보여 준다. 두 경우에만 이동 버튼이 있고, 대상이 닫히면 닫힘 표시와 함께 버튼을 비활성화한다. 플러그인 알림에는 플러그인 ID, 앱 자체의 알림에는 Tasty, 위치와 발행 주체가 없는 알림에는 출처 없음을 표시한다. 긴 플러그인 ID는 앞부분을 줄인다. 출처에 마우스를 올리거나 행을 펼치면 전체 값을 볼 수 있다. 미확인 행의 읽음 버튼은 이동 버튼 유무와 관계없이 같은 열에 놓인다.

`VecDeque`에 최대 100개를 보관하고 초과하면 가장 오래된 항목을 `pop_front`로 제거한다.
개별 알림으로 저장한 항목은 이후에도 병합 대상에서 제외한다. 일반 알림은 출처와 레벨이 같고 설정 간격(기본 500ms) 안에 이어지면 기존 항목에 합친다.
새 내용이 읽은 항목에 합쳐지면 그 항목은 다시 미확인 상태가 된다. 다른 레벨은 합치지 않는다.
Tasty 자체가 남기는 호스트 알림(저장소 초기화 실패, headless PTY 회수 등)은 서로 다른 사건이므로 간격 안에 이어져도 합치지 않고 각각 남긴다. [승인 요청](../human-handoff/index.md) 알림도 등급과 관계없이 요청마다 하나씩 남긴다.
개별 또는 전체 읽음 처리를 지원한다.

surface에서 온 새 알림은 해당 surface의 `AttentionStore`에도 주의 표시를 요청한다. 알림 기록과 주의
표시는 서로 다른 저장소이며, 사이드바 배지는 읽지 않은 알림 수가 아니라 주의 표시가 있는
surface 수(`needs_input_count`·`completion_count`)를 보여준다. 자세한 규칙은 [surface-highlight](../surface-highlight/index.md)를 따른다.

### 플러그인 알림

호스트는 플러그인의 기동·연결 실패, 자동 비활성화, 예약 id 거부와, 플러그인을 실행하는 시점의 설정 맞춤([실행 시점 맞춤](../../dev-guide/plugin-development.md#실행-시점-맞춤))이 값을 바꾼 것·관계 규칙 어긋남을 알림으로 남긴다. 제목은 플러그인 id 를 싣고, 설정 경고는 기동 한 번에 종류마다 한 건인 `warning` 이다. 이 알림은 개별 항목으로 저장하며 작업 공간이 없는 엔진에도 남긴다. GUI에서는 포커스 창이 없으면 첫 창이 저장한다. 출처는 플러그인 ID다. 한 기동에서 두 설정 경고가 함께 생기면 값을 바꾼 경고가 목록에서 관계 규칙 경고 위에 온다. 값을 바꾼 경고의 전 값·새 값은 알림 패널에만 보이고, `notification.list` 응답과 `notification.created` 이벤트의 `body` 는 빈 문자열이다(플러그인 설정 읽기가 자기 것만 허용하는 것과 같은 범위).

### task 질문 알림

사용자 몫으로 질문이 열리면 정보 알림을 한 번 남긴다. agent가 맡은 질문은 사용자에게 넘어올 때만 알리고 본문에 넘어온 이유를 더한다. 본문은 task 이름과 질문의 앞 200자, 답하는 명령이다. agent 세션이 자기 화면에서 묻는 질문은 내용을 알 수 없어 세션을 열어 답하라고 적는다. 질문이 닫히면 그 알림은 읽음이 된다.

알림은 묻는 agent 세션이 열려 있으면 그 surface 에, 아니면 task 의 workspace 에 속한다. 둘 다 없으면 호스트 출처로 남는다. 서로 다른 질문은 합치지 않는다. GUI `notification.created` 의 `source` 는 `task-question` 이다. 알리는 시점과 재시작 뒤의 동작은 [agent-runner — 입력 대기](../../dev-guide/agent-runner.md#입력-대기)를 따른다.

### 작업 스레드의 시스템 알림

사용자 입력에서 시작하지 않은 작업(웹훅 리스너 시작, 자동 훅·웹훅 실행 실패, [Lua 자동실행](../lua-hooks/index.md#실행-결과-전달)의 실패·차단·억제, 마스터의 네트워크에서 [답하지 않게 되거나 다시 답하는 노드](../network-nodes/index.md#닿지-않는-노드) 등)은 `src/system_notice.rs`의 대기열에 알림을 남긴다. GUI는 메인 루프의 `about_to_wait`에서, headless는 루프 회차마다 시스템 출처 알림으로 저장한다. surface를 지정한 알림(surface 훅)은 그 surface가 속한 workspace와 surface가 받는다. 나머지와 surface가 이미 사라진 알림은 표시할 엔진을 고른 뒤 호스트 출처로 남긴다. GUI는 받을 창이 생길 때까지만 대기한다. 작업 공간이 하나도 없어도 시스템 알림과 복원 경고, 이상 탐지·사용량 상한 경고를 엔진에 저장한다.

- 서로 다른 사건은 저장소의 500ms 합치기를 거치지 않는다. 대기열의 알림은 `NotificationMerge::Separate`로 `add_separate`에 넣으므로 같은 workspace·surface·레벨로 이어져도 제목·본문·미확인 수가 각각 남는다. 터미널 OSC·벨, `notification.create` 등 나머지 알림은 `Coalesce`로 기존 합치기를 따른다.
- 같은 source·레벨·제목·본문의 알림은 10초(`REPEAT_WINDOW`) 안에 한 번만 남긴다. 이 억제는 내용이 같은 반복에만 적용되어 반복 실패가 목록을 덮지 않게 한다. 노드의 닿음 알림은 닿지 않은 기간이 다르면 내용이 같아도 각각 남긴다.
- 대기열 상한은 32건이며 넘으면 가장 오래된 항목을 버리고 경고 로그를 남긴다.
- GUI `notification.created`의 `source`는 사건을 만든 기능 이름이다. `notification.list`의 `source_kind`는 이동과 집계에 사용하는 출처 종류다.

### IPC 목록의 범위·ID·순서·상한

`notification.list`는 모든 main/parked engine의 알림을 합쳐 반환한다. headless는
하나의 engine에 같은 규칙을 적용한다. UI 패널과 저장소는 여전히 창별이고, 각
저장소의 FIFO 보존 상한 100개와 읽음 상태는 공유하지 않는다.

ID는 인스턴스의 공유 IdGenerator에서 발급하는 u64이며 재시작 동안 보존되는 ID가
아니다. 목록은 ID 내림차순, 즉 **신규 생성 순서의 역순**으로 전체 최대 50개다.
각 항목은 `level: error|warning|info`를 포함한다. 창 순회 순서나 포커스는 결과를 바꾸지 않는다. coalescing은 기존 ID와 생성 순서를
유지하므로 최근 내용 갱신이 항목을 앞으로 옮기지는 않는다. 기존 한 engine의 순서와
고정 50개 응답 계약을 유지하며 새로운 limit/필터 인자를 도입하지 않는다.

이는 [목록 합산 원칙](../../design/policies/focus.md)의
적용이며, GUI 패널을 전역 패널로 바꾸는 결정이 아니다.

<a id="시스템-알림--사운드"></a>

### 알림 소리

`notification.sound`가 true이면 새 알림에 소리를 한 번 재생한다. macOS는 `NSBeep`,
Windows는 `MessageBeep`, Linux는 `paplay` → `aplay` → `\a` 순서로 시도한다.
Linux에서 `paplay`는 시스템의 `bell.oga`를 재생하고 `aplay`는 앱이 생성한 짧은 벨 소리를 재생한다.
headless는 소리를 내지 않는다. 기존 항목에 합쳐진 알림은 소리를 재생하지 않는다.
벨 알림(`general.bell_notification`)은 켜져 있어도 소리를 내지 않는다(`NotificationPush.sound = false`).
터미널 BEL의 소리는 알림과 별개다. `general.bell_sound`(기본 켬, 설정 화면 터미널 탭 "벨 소리")가 켜져 있고,
BEL을 받은 창이 OS 포커스를 가졌고, 그 창에서 키 입력을 받는 터미널이 BEL을 낸 surface일 때만 위 재생기로 한 번 낸다
(`cascade_terminal_bell_ring`의 `bell_sound_due`). 알림 켜기·알림 소리 설정과 무관하다.
현재 OS 알림 센터로 보내는 기능은 없다.

**원격 attach 대상의 알림 소리**: 점유한 workspace 에 속한 새 알림의 소리는 터미널 효과를 맡겠다고 선언한 GUI client 가 그 대상을 점유했을 때 client 에서 난다. 서버는 그 알림을 저장할 때 소리를 내지 않고 그 client 에 한 번 넘기며, client 는 자기 `notification.sound` 로 재생한다. 알림 저장·attention·`NotificationCreated`·훅은 서버에 그대로 남는다. CLI attach 와 이전 버전 client 가 점유한 대상은 서버가 소리를 낸다.

- 속한 알림은 그 workspace 의 터미널에서 생겼거나 요청이 그 workspace·surface 를 지정한 알림이다. 대상이 없거나 사라져 표시 위치로만 놓인 알림(이상 탐지·cost cap 알림, 대상 없는 승인 요청·권한 상승·cap 승인 요청, 대상 surface 가 없는 시스템 사건, 복원·저장 알림, 대상 없이 하나뿐인 workspace 로 간 `notification.create`)은 점유와 관계없이 client 에 넘기지 않는다. GUI 서버는 그 소리를 서버 설정대로 내고, headless 서버는 어디서도 내지 않는다.
- 소리는 새 항목을 만든 알림만 낸다. 같은 작업 공간에 표시해도 호스트 알림과 작업 공간 알림은 합치지 않는다. 같은 출처의 반복을 합치면 소리도 한 번만 낸다.

- GUI 서버에 붙은 mirror 는 같은 터미널 바이트로 만든 자기 알림을 기록만 하고 소리는 서버 알림에서 받는다. 그래서 터미널 유래 알림의 소리는 서버가 그 알림을 만드는지(서버의 알림 설정)도 따른다. headless 서버는 터미널 바이트에서 알림을 만들지 않으므로, 거기에 붙은 mirror 는 자기 터미널 유래 알림으로 소리를 낸다.
- 합쳐진 항목, 재연결·초기 상태 복원, 연결 큐가 가득 차 넘기지 못한 소리, 출력 손실 뒤 재동기화 전의 소리는 어느 쪽에서도 재생하지 않는다.
- 정확한 조건은 [attach 동작](../../dev-guide/attach-behavior.md#raw-출력-효과의-처리자)의 정본 표에 있다.
- 점유되지 않은 서버 workspace 의 알림은 위 서버 설정대로 동작한다.

### 시각 표시

- **surface 하이라이트**: 알림 발생 surface 에 파란 테두리, 포커스 시 자동 해제 — 또는 그
  surface 발 알림을 읽음 처리(개별/모두 읽음)했을 때 그 surface 에 남은 안읽음 알림이 없으면
  해제(같은 surface 의 다른 알림이 아직 안읽음이면 유지). 단 그 surface 가 **하드 점유
  (attach)** 중이면 해제되지 않는다 — 점유 중 attention 의 해제 주체는 홀더다
  ([Surface Highlight (주의 환기)](../surface-highlight/index.md)). **알림 자체의
  읽음 처리는 점유와 무관하게 그대로 동작한다** — 게이트가 걸리는 것은 attention 해제
  하나뿐이다. 상세 [`surface-highlight`](../surface-highlight/index.md).
- **사이드바 배지**: attention surface 가 있는 워크스페이스 행 우측에 개수 pill
  배지(`tasty_ui_widgets::workspace_attention_badges`, 99 초과 시 "99+"). 입력 필요(warning)와 완료(primary)를
  따로 세며 둘 다 있으면 입력 필요가 앞, 완료가 끝이다. 모두 방문하거나 읽음 처리하면 소멸.
- **LNB 알림 요약**: 도구/플러그인/설정 바로 위의 별도 버튼이다. 현재 창의 미확인 알림을 오류(빨강), 경고(노랑), 정보(완료 attention과 같은 파랑) 순서로 글리프와 숫자를 함께 표시한다. 0은 숨기고 99 초과는 `99+`로 표시한다. full은 제목·배지 아래에 가장 최근 생성된 미확인 항목의 제목·시간을 한 줄로 보여주며, 미확인이 없으면 미리보기 줄을 비운 채 같은 높이를 지킨다(위젯 길이는 보이는 내용과 관계없이 같다). 클릭하면 기존 알림 팝업을 토글하며 알림 도착만으로 팝업이나 사용자 포커스를 바꾸지 않는다. 워크스페이스 행의 attention 배지와 별도로 집계한다.
- **알림 패널** (Popup, Window 스코프): 최신순 목록, 출처·제목·본문·경과시간. 열거나 닫는 것만으로 읽음 처리하지 않는다. "Mark all read"는 현재 창의 알림 ID 집합에만 적용하고 다른 창의 알림은 보존한다. 레벨 글리프·미확인 점·개별 읽음 버튼을 제공한다. 본문은 popup에서 2줄, fullscreen에서 3줄로 접으며 넘칠 때만 더 보기 링크를 표시한다. 행 또는 더 보기를 눌러 펼치면 해당 항목만 읽음 처리하고 전문을 선택할 수 있다. Jump는 출처가 surface나 workspace인 항목에서만 보인다. 출처가 닫혀도 기록은 유지하며 닫힘 표시와 비활성 Jump를 보여준다. 출처 workspace가 사라졌으면 이름은 `notification_panel.unknown_workspace` 번역값이다. 목록을 스크롤한 상태에서 새 항목이 도착하거나 같은 ID에 병합된 내용으로 위쪽 행 높이가 바뀌어도 보던 항목과 오프셋을 유지한다. Popup 이라 터미널 입력을 차단하지 않고 워크스페이스 전환과 무관하게 보임([popup](../../design/systems/popup.md)).

### 알림 레벨과 미확인 집계

알림의 `level`은 로그 레벨이나 `AttentionKind`와 별도다. `error`는 크리티컬한 실패,
`warning`은 문제가 있지만 크리티컬하지 않은 실패, `info`는 기능이 의도적으로 전달하는 정보다.
생성 시 생략한 레벨은 `info`이며 잘못된 값은 오류로 반환한다. 기존 OSC·벨·승인 요청은
정보 알림이고 telemetry anomaly/cap은 경고다. 임의 터미널 출력을 분석해 실패를 추정하지 않는다.

`notification.counts`는 모든 main/parked engine의 전체 보관 항목에서 미확인 수를 합산해
`{error, warning, info, total}`을 반환한다. 목록의 50개 응답 상한과 무관하다.
선택적 `workspace_id`는 출처 필터이며 닫힌 워크스페이스의 보관 항목에도 적용한다.
이 수는 완료·입력대기 surface 수를 합산하거나 대체하지 않는다.

`notification.read`는 `notification_id` 하나 또는 `all:true` 중 하나를 반드시 받는다.
선택적 `workspace_id`로 출처 범위를 좁힌다. `all:true`에 필터가 없으면 인스턴스의 모든
engine이 대상이다. 응답은 `{read:true, changed:N}`이며 이미 읽은 항목은 변경 수에 넣지 않는다.
ID가 해당 범위에 없으면 오류다. `idempotency_key`를 붙인 읽음은 GUI와 headless 모두
첫 응답을 보관한다. GUI에서는 engine 핸들러 전에 실행하므로 App 층의
`Kept { since: 2 }`를 선언하고 공통 저장소의 begin/finish를 사용한다. 같은 키·같은 인자의 재시도는 `idempotent_replay:true`로 원래 응답을
돌려주며 그 사이 도착한 알림을 읽지 않는다. 같은 키에 다른 인자를 보내면 `-32063`이다.
읽음은 기존 surface attention 해제 규칙을 따르며 hard 점유
surface는 해제하지 않는다. 사용자 포커스·팝업 열림 상태는 바꾸지 않는다. headless도 같은 계약이다.

`notification.created` 이벤트에도 `level`을 전달한다. 새 CLI의 error/warning 생성은
`notification.levels` capability를 확인해 구 서버가 레벨을 무시하는 경우 전송 전에 거절한다.
기존 info 생성 호출은 이 추가 capability를 요구하지 않는다.

## 인터페이스

- **사용자**: LNB 요약 클릭 또는 설정 가능한 단축키로 알림 패널 토글, 행 펼치기/개별 읽음/Jump/Mark all read. 기존 fullscreen 전환을 지원한다.
- **AI Agent / CLI**: `notification.list` / `notification.create`(workspace_id/surface_id 라우팅, 포커스 비의존). `notification.create` 의 `title` 은 선택 — 생략하면 호스트가 `notification.default_title` 번역값을 채운다(`tasty notify <body> [--title ..]`). 기본 제목은 프로토콜 토큰이 아니라 UI 문구이므로 언어에 따라 달라진다.

```sh
tasty notify "Job stopped" --level error --workspace 12
tasty notify "Retry scheduled" --level warning --surface 42
tasty notification counts
tasty notification counts --workspace 12
tasty notification read 7
tasty notification read --all --workspace 12
```

`notify`는 명시적 `--surface` 또는 `--workspace`를 받는다. workspace를 지정하면
환경의 surface ID를 자동으로 더하지 않는다. 둘 다 지정하면 소속을 검증한다.
둘 다 생략하면 기존 `TASTY_SURFACE_ID` 기본값을 유지한다.

## 비-목표

- **busy indicator**(실행 중 표시)·**도구 메뉴**·**토스트** 는 별도 — 각각 [busy-indicator](../../design/policies/busy-indicator.md)·[tools-menu](../tools-menu/index.md)·[toast](../../design/systems/toast.md).

## 관련

- [design/systems/popup](../../design/systems/popup.md) · [design/systems/toast](../../design/systems/toast.md) · [settings](../settings/index.md)

목록의 warning 글리프는 `notification_item_warning_glyph()` → `accent_warning_glyph()`를 팝업과 전체화면에서 공유한다. 읽음·미읽음은 같은 색이며, Latte에서는 기존 yellow보다 어두운 전경으로 휴지·hover의 3:1 목표를 유지한다. 배지와 error·info 역할은 별개다.
