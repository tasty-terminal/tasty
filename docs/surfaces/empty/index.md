# Empty (`empty`)

- **Status**: Implemented
- **kind**: `empty` — host 내장
- **렌더 경로**: host-egui
- **주체**: 로컬 사용자 · AI Agent · 원격 접속 사용자(mirror)
- **설계**: [이벤트 저장소 (`tasty-event-store`)](../../architecture/event-store.md) · [이벤트 저장소 (`tasty-event-store`)](../../architecture/event-store.md) — 복원 자리와 지연 활성화
- **코드**: 등록 `register_empty`(`src/runtime/surfaces/surface_registry/builtins.rs`), 모델 `EmptySurface`(`crates/tasty-model/src/surface/empty_surface.rs`), 복원 자리 `JournalPlaceholder`(`src/runtime/surfaces/surface_restorer.rs`), 화면 `draw_empty`(`src/adapters/ui/surface/empty.rs`)와 본체·갤러리가 함께 쓰는 그리기 `empty_surface`(`crates/tasty-ui-widgets/src/chrome/empty_surface.rs`)
- **화면**: [아래 절](#화면)

## 목적·지원 범위

콘텐츠가 아직 정해지지 않은 surface 자리다. 사용자가 다른 kind로 바꿀 수 있는 빈 칸을 제공한다. 같은 `empty` kind 이름을 쓰는 상태가 넷 있으며 역할이 다르다.

| 상태 | 객체 | 트리의 `type` | 뜻 |
|---|---|---|---|
| 명시적 꺼짐 | `EmptySurface`(`powered_off` 있음) | `Empty` | 직접 켤 때까지 실행 자원을 만들지 않는다 |
| 빈 자리 | `EmptySurface`(`deferred`와 `powered_off` 없음) | `Empty` | 정상 상태. 사용자가 다른 kind로 변환하기 전까지 빈 칸으로 남는다 |
| plugin 대기 자리 | `EmptySurface`(`deferred` 있음) | `Pending` | attach mirror에서 원격 markdown 문서를 보여 줄 plugin kind가 아직 등록되지 않은 자리 |
| 복원 자리 | `JournalPlaceholder` | `Pending` | 앱을 다시 시작했을 때 아직 활성화하지 않은 surface. 목표 kind(`terminal`·`markdown` 등)를 따로 기록한다 |

`EmptySurface`의 `deferred`는 plugin 복원 정보(kind·snapshot)만 담는다. 앱 재시작 때 터미널을 지연 생성하는 일은 복원 자리가 맡는다.

## 상태 소유자

- 구조 트리의 leaf는 다른 kind와 같이 `SurfaceDescriptor`와 실행 객체 칸을 든 `SurfaceLeaf`다([작업 영역](../../features/work-area/index.md#도메인-트리)).
- 실행 객체(`EmptySurface`·`JournalPlaceholder`)는 그 leaf의 객체 칸에 있다.
- `EmptySurface`는 생성 때 받은 시작 cwd(`cwd`)를 보관한다. 다른 kind로 변환할 때 그 cwd를 후보로 쓴다([cwd 정책](../../design/policies/cwd.md#surface-cwd-invariant)).
- `EmptySurface`는 plugin 때문에 빈 자리가 됐을 때 그 사유(`reason`)를 가질 수 있다. 사유는 종류(`EmptyCause`: plugin 꺼짐·제거·연결 끊김)와 그 plugin의 id·표시 이름이며, 문구는 담지 않는다. 사유는 `deferred`와 별개 칸이라 둘이 함께 있을 수 있다. 다른 kind로 바꾸면 실행 객체가 새로 만들어지므로 사유는 남지 않는다. 지금 사유를 채우는 경로는 debug 빌드의 재현 메서드(`debug.surface.set_empty_reason`, [debug IPC](../../dev-guide/debug-ipc.md))뿐이다.
- 복원 자리는 목표 kind, 저장된 자료 참조(`data`·`creation_seed`), 직전 activation, 연속 실패 횟수(`attempts`), 마지막 실패 이유(`failure`), 자동 복구 차단 여부(`recovery_blocked`)를 가진다.

## 생성·갱신·종료

- **빈 자리**: `tasty new tab --pane <P> --type empty` 또는 `tasty split ... --type empty`로 만든다. 필수 params는 없다. attach client는 mirror 워크스페이스에서 대응하는 로컬 객체가 없는 leaf를 빈 자리로 채운다(`install_mirror_fallbacks`, `src/app/attach/attach_client/resources.rs`).
- **plugin 대기 자리**: attach client가 원격 문서 leaf(원문 mirror나 viewer)를 받았는데 descriptor가 알린 `kind`가 로컬에 아직 등록되지 않았을 때 만든다(`DocumentMirror::materialize`, `src/app/attach/attach_client/documents.rs`). kind가 등록된 뒤 화면에 보이면, 그 kind가 처음 받은 role의 능력을 선언했을 때만 그 kind의 `restore`로 바뀐다(`reify_displayed_mirror_resources`). 이 자리는 로컬 journal에 들어가지 않는다.
- **복원 자리**: journal 복원 때 `initialize_instances`가 실행 객체가 없는 모든 surface에 하나씩 만든다. 활성화는 별도 확정 작업이다.
  - 부팅 단계(`poll_restore_bootstrap`)는 복원한 View에서 선택된 터미널과 kind가 이미 등록된 non-terminal surface를 활성화한다. 선택되지 않은 터미널과 아직 등록되지 않은 kind는 자리로 남는다. 부팅은 복원 자리가 기다리는 plugin kind의 등록을 기한 안에서 기다린다(`boot_required_plugin_kinds`). [업데이트 검토를 기다리느라 아직 띄우지 않은 플러그인](../../features/plugin-system/index.md#시작할-때-번들-업데이트)의 kind는 기다리지 않는다.
  - 부팅 뒤 창은 활성 워크스페이스에서 각 pane의 선택된 탭에 보이는 surface ID를 수집한다. journal은 넘겨받은 ID 순서로 복원을 시도하며 한 번의 갱신에서 창마다 하나씩 시작한다(`src/app/journal/window_inputs.rs`).
  - 보이지 않는 터미널은 `tasty wake --surface <ID>`(IPC `surface.wake`)로 입력 없이 PTY만 띄울 수 있다. CLI 도움말에 따르면 입력을 보내는 명령은 대상을 자동으로 활성화한다.
  - 활성화에 실패하면 `attempts`가 1 늘고 이유가 `failure`에 남는다. 연속 5회(`MAX_ACTIVATION_ATTEMPTS`) 실패하면 자동 재시도를 멈추고 자리를 유지한다.
  - 이전 생성 작업의 결과가 확정되지 않은 surface는 `recovery_blocked`로 표시하고 자동 활성화 대상에서 뺀다.
- 닫기는 다른 surface와 같다. 빈 자리와 복원 자리는 정리할 실행 자원이 없다.

## 저장·복원

- 빈 자리의 저장 자료는 빈 JSON 객체다. 복원하면 cwd 없이 새 빈 자리가 된다. 꺼진 자리는 원래 kind와 복원 자료를 `power_v1`에 저장하고, 복원해도 꺼진 자리로 남는다.
- 빈 자리가 된 사유는 저장하지 않는다. 재시작하면 빈 자리와 대기 자리 모두 사유 없이 복원된다.
- 복원 자리는 저장 대상이 아니라 목표 kind의 저장 자료를 가리킨다. 활성화 전에 다시 저장해도 원래 kind의 자료 참조를 유지한다([이벤트 저장소](../../architecture/event-store.md)).

## IPC·CLI

- `tasty list tree`: 빈 자리는 `type:"Empty"`로 보고한다. plugin 대기 자리는 `type:"Pending"`, `kind:<목표 kind>`, `ready:false`, `pending_reason:"plugin_not_loaded"`로, 복원 자리는 `type:"Pending"`, `kind:<목표 kind>`, `pty_ready:false`, `restore_error:<실패 이유 또는 null>`로 보고한다.
- `tasty list surfaces`(IPC `surface.list`): 복원 자리는 탭이 분할됐는지와 관계없이 `type:"Pending"`, `kind:<목표 kind>`, `pty_ready:false`, `restore_error:<실패 이유 또는 null>`로 보고한다(`list tree`와 같은 필드). plugin 대기 자리도 같은 모양으로 `type:"Pending"`, `kind:<목표 kind>`, `pty_ready:false`, `restore_error:null`이고, `list tree`와 같은 `pending_reason:"plugin_not_loaded"`가 붙는다. 빈 자리는 `type:"Empty"`로 보고한다.
- 빈 자리가 된 사유가 있으면 `list tree`와 `list surfaces` 모두 빈 자리(`Empty`)와 plugin 대기 자리(`Pending`) 어느 형태에든 같은 두 필드를 더 싣는다: `empty_reason`(`plugin_disabled`·`plugin_removed`·`plugin_disconnected`)과 `empty_reason_plugin_id`(그 plugin의 id). 사유가 없으면 두 키를 싣지 않는다. plugin 표시 이름은 싣지 않는다.
- `tasty list tabs`(IPC `tab.list`): 탭의 `type`은 plugin 대기 자리와 복원 자리 모두 `Pending`, 빈 자리는 `Empty`다. `kind`·`pending_reason` 같은 상세 필드는 싣지 않는다.
- `tasty wake --surface <ID>`: 터미널 복원 자리만 받는다. 이미 PTY가 있으면 `{"woke":false,"pty_ready":true}`를 돌려준다. 터미널 복원 자리가 아니면 `Surface <ID> not found`로 거절한다.

## headless·원격 제약

- 헤드리스에도 등록된다. 헤드리스도 다시 시작하면 저장된 구성을 복원하므로 터미널 복원 자리가 생긴다. 첫 workspace 의 선택된 탭만 바로 열리고 나머지는 `tasty wake --surface <ID>` 나 attach 에서 열린다([layout-persistence](../../features/layout-persistence/index.md)).
- attach mirror의 빈 자리와 plugin 대기 자리는 위 생성 절을 따른다. 점유 규칙은 [remote-attach](../../features/remote-attach/index.md)에 있다.

## 검증 기준

- Given 실행 중인 Tasty When `tasty new tab --pane <P> --type empty` Then `tasty list tree`에 `type:"Empty"` leaf가 생긴다.
- Given 비활성 탭에 터미널이 있는 상태로 저장한 레이아웃 When 앱을 다시 시작한다 Then 그 터미널은 `tasty list tree`에서 `type:"Pending"`, `kind:"terminal"`로 보이고, 그 탭을 화면에 보이거나 `tasty wake --surface <ID>`를 보내면 PTY가 생긴다.
- Given markdown surface 하나만 있는 탭과 분할된 탭의 markdown surface 가 복원 자리로 남은 상태 When `tasty list surfaces` Then 두 항목 모두 `type:"Pending"`, `kind:"markdown"`, `pty_ready:false`, `restore_error:null` 이다.
- Given attach mirror에서 로컬 markdown kind가 없어 원격 markdown leaf가 plugin 대기 자리로 남은 상태 When `tasty list surfaces` Then 탭이 분할됐는지와 관계없이 그 항목은 `type:"Pending"`, `kind:"markdown"`, `pty_ready:false`, `restore_error:null`, `pending_reason:"plugin_not_loaded"`다.
- Given 활성화가 계속 실패하는 복원 자리 When 자동 활성화가 5회 실패한다 Then 자동 재시도를 멈추고 `restore_error`에 마지막 이유가 남는다.

## 화면

- **시각 소스**: tasty-page 갤러리 Layouts › Surface focus states의 `empty-surface-reason`(`ui_kits/terminal/empty_surface.jsx`의 `EmptySurface`). Tasty 갤러리의 같은 id 표본이 같은 이름의 view 12개를 그린다.

### 트리거

`empty` surface를 만들거나 attach mirror에서 빈 자리·plugin 대기 자리가 생길 때 표시한다.

### UI 요소 인벤토리

- **배경** — 포커스 바탕 쌍(`surface-bed-focused`·`-unfocused`)으로 칸 전체를 칠한다. 값은 [포커스 표현](../../design/policies/focus.md#surface-포커스-표현)의 판정을 따른다.
- **변환 버튼** — Button secondary md(높이 `button-height`)에 라벨 `convert_popup.title`. 누르면 이 surface를 대상으로 [surface 변환](../../features/convert-surface/index.md) popup을 연다. 사유가 있든 없든 같은 버튼이다. 꺼진 자리에서는 같은 버튼의 라벨이 `empty_surface.power_on`이고 누르면 그 자리를 켠다.
- **사유 문장** — 빈 자리가 된 사유가 있을 때만 버튼 위에 있다. 사유 종류마다 한 문장(`empty_surface.reason_plugin_disabled`·`reason_plugin_removed`·`reason_plugin_disconnected`)이고 `{}`에 plugin 표시 이름이 들어간다. 그릴 때 현재 언어로 번역한다. 정보만 보이며 다른 버튼은 없다. 꺼진 자리에서는 이 위치에 `empty_surface.powered_off` 문장(`{}`는 원래 kind)을 보인다.

### 배치

- 사유가 없으면 영역도 툴팁도 없이 버튼 하나가 칸 가운데에 있다.
- 사유가 있으면 문장, 간격 `empty-surface-reason-gap`(12), 버튼을 한 덩어리로 세로 가운데에 놓고, 사방에 `empty-surface-padding`(16)을 비운다.
- 문장은 body 크기, `line-height-ui`, 잉크 `empty-surface-reason-fg`(두 바탕 모두 같은 잉크), 가운데 정렬이고 줄 길이를 고르게 바꾼다. 줄 폭은 `empty-surface-reason-max-width`(300)와 칸 폭에서 양쪽 여백을 뺀 폭 중 좁은 쪽이다. 한 낱말이 줄보다 길 때만 낱말 안에서 끊는다(긴 plugin 이름).
- 버튼 위에 들어가는 줄 수만 보인다. 줄 수는 화면 픽셀에 맞춰 그리는 줄 높이로 센다. 다 들어가지 않으면 들어가는 마지막 줄이 …로 끝난다. 문장 전체는 글자의 툴팁이다. 한 줄도 들어가지 않으면 글자 없이 문장 전체가 버튼의 툴팁이다.

### 상태별 시각

- 빈 자리와 plugin 대기 자리는 같은 화면을 쓰고, 둘 다 사유가 있으면 사유 문장을 보인다.
- 사유는 다른 kind로 바꾸면 사라진다. 지금 사유를 채우는 경로는 debug 재현 메서드뿐이다([상태 소유자](#상태-소유자)).
- 복원 자리는 `EmptySurface`가 아니므로 변환 버튼을 그리지 않는다. 활성화 전 칸의 표시는 이 문서에서 정하지 않으며 실제 실행으로 확인하지 않았다.

### 시각 소스

값은 모두 Theme 토큰에서 읽는다(`surface-bed-*`, `button-height`, `empty-surface-*`, `font-size-body`, `line-height-ui`). 작업 영역 타일 배치는 [작업 영역 화면](../../features/work-area/index.md#화면)을 따른다.

## 같은 자리에서 끄고 켜기

로컬 터미널·탐색기·Markdown 문서의 화면 종류 메뉴에서 끄기를 선택한다. 터미널은 실행 중인 프로그램도 종료된다. 꺼진 자리 중앙이나 같은 메뉴에서 켜기를 선택한다. 전용 기본 단축키는 없다. 다른 종류로 전환하거나 자리를 닫으면 이 자리의 켜기 버튼도 사라진다.

`tasty surface power --surface 513 off`와 `tasty surface power --surface 513 on`은 로컬 IPC `surface.power`를 호출한다. 필수 인자는 `surface_id`와 `state`(`off` 또는 `on`)다. 성공하면 `{"ok":true,"surface_id":513}`을 반환한다. 꺼진 자리에는 목록·트리의 `type:"Empty"`에 `powered_off:true`와 `original_kind`가 추가된다. 내부 복원 자료는 노출하지 않는다. 미러·점유 중인 자리·지원하지 않는 종류·잘못된 상태 전이는 거절한다. 점유나 탭 선택으로 자동 실행하지 않는다.

끄기 준비에 실패하면 기존 화면이 남고, 파일이 없거나 프로세스 시작에 실패하면 꺼진 자리가 남는다. 앱에서는 토스트로 실패를 알린다. 이미 물리적 교체가 진행된 실패는 저널의 복구 경로에서 처리한다.
