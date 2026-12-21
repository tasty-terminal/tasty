# Event Bus 1.0 카탈로그

호스트와 plugin이 주고받는 이벤트의 공개 형식과 호환성 규칙이다. 구독·발행 방법은
[plugins 개념](../concepts/plugins.md)을 참고한다. 이 문서는 구조를 요약하며,
정확한 payload는 `tasty_plugin_protocol::events::payloads`의 Rust 타입을 기준으로 한다.

## Envelope

```jsonc
{
  "key": "surface.focused",
  "payload": { "surface_id": 42, "prev_surface_id": 7 },
  "meta": { "trace_id": "trace-abc", "hop": 0, "origin": { "kind": "host" }, "scope": "surface" }
}
```

| 필드 | 의미 |
|------|------|
| `key` | `<namespace>.<event_name>`. 예약 네임스페이스는 호스트만 publish |
| `payload` | 이벤트별(아래 카탈로그) |
| `meta.trace_id` | chain 전체 공유 opaque id. 호스트가 이벤트를 만들 때 생성. 재발행에서 이어지는 것은 plugin 이 받은 값을 실어 보낼 때다 — 호스트는 이 값을 고치지 않는다 |
| `meta.hop` | host는 0. plugin publish는 미응답 dispatch의 최대 hop+1과 보낸 값 중 큰 값을 사용하며 16 초과는 거절한다. 아래 재발행 규칙 참조 |
| `meta.origin` | `{kind:host}` 또는 `{kind:plugin, plugin_id}` |
| `meta.scope` | `system`(전역) 또는 `surface`(대상 id 는 payload 필드로) |

- **Lifecycle `reason`** (종료 계열 `*.closed` / `plugin.unloaded`): `user`(사용자 직접) / `ipc`(CLI·plugin 자동화) / `crash`(비정상) / `owner_closed`(소유 창이 닫혀 함께 닫힘) / `plugin_stopped`(플러그인 종료로 호스트가 창을 회수). cascade 별도 분류는 없고 부모를 닫은 사유가 자식 reason 에 전파된다(메인 창에 연결된 디스플레이 창 등). 예외로 소유 창이 닫혀 함께 닫히는 플러그인 창의 사유는 원래 사유와 관계없이 `owner_closed` 다.
- **쓰로틀**: `surface.resized`(키별)는 150ms leading+trailing. drag 시작·종료와 창을 닫을 때는 간격을 기다리지 않는다. 이때 같은 engine에서 끌지 않은 surface의 미룬 크기도 함께 바로 나간다. 값이 실제로 바뀌지 않으면 발행하지 않는다. `split.ratio_changed`는 끄는 동안의 미리보기 비율을 발행하지 않고 끌기를 놓아 비율이 커밋될 때 한 번 발행하므로, 간격을 두지 않고 바로 나간다.

### 재발행과 응답

host는 성공적으로 보낸 event.dispatch의 request ID·hop을 응답까지 보관한다.
publish 도착 때 하한을 적용하고 hook 처리 뒤까지 미루지 않는다. trace_id는 plugin이 전달한 값을 유지한다.
응답은 기록을 한 번 소비하며 plugin 정지·재시작은 전부 정리한다.
plugin당 최대 1024 건을 유지하고 넘으면 오래된 기록부터 버린다.

SDK는 on_event 뒤에 응답한다. callback 안 재발행은 이 하한을 적용받지만 먼저 응답하고 나중에 발행하는 루프는 막지 못한다.
처리 중 무관한 publish도 hop이 올라갈 수 있고, 응답하지 않으면 높은 하한이 오래 남아 정상 publish도 거절될 수 있다.
plugin은 event.dispatch에 응답해야 한다. SDK callback·응답 순서와 host pump의 사건 우선 처리를 함께 유지한다.

## 지나간 사건 — 위치로 읽는다

버스는 debug·release에서 같은 메모리 ring을 사용한다.
보존은 EVENT_RING_CAPACITY(1024 건)와 EVENT_RING_BYTES_LIMIT(16MiB 직렬화 길이) 중 먼저 닿는 쪽으로 제한한다.
단 가장 새 사건 하나는 크기와 무관하게 남기므로 16MiB를 절대 메모리 상한으로 보면 안 된다.
JSON Value 메모리와 직렬화 길이도 다르다. 길이는 버스 lock 밖에서 buffer 없이 센다.
이 보존과 plugin subscription fan-out은 별개이며 fan-out은 승인된 사건을 모두 전달한다.

| 응답 | 의미 |
|------|------|
| events·next_offset | 각 사건의 offset과 다음 조회 위치 |
| epoch | 버스 세대. 재시작하면 기록과 offset이 초기화되므로 함께 보존한다 |
| truncated·skipped | 요청 위치보다 앞선 사건이 이미 제거돼 건너뛴 개수 |
| ahead_of_stream·stream_end | 요청 offset이 현재 끝보다 큼. 끝과 같으면 정상 대기 위치 |

서버는 consumer별 cursor를 보관하지 않는다. 같은 인자로 반복해도 cursor 부작용은 없지만
새 사건과 eviction 때문에 답은 달라질 수 있다. 사건은 디스크에 저장하지 않는다.
epoch는 정상 시계에서는 버스 생성의 wall-clock nanos, UNIX_EPOCH 이전이면 OS random-seeded hash와 PID·시간 차로 만든다.
영구 고유성을 보장하는 ID는 아니다.

`events.fetch {offset,max,filter,wait_ms}`는 Local 전용이다. token Agent·Plugin은 사용할 수 없고 Plugin은 subscription을 쓴다.
필터는 정확 key 또는 namespace.*이며 조건변수로 최대 60 초 대기한다. 관심 없는 사건으로 깨어나면 남은 시간만 기다린다.
미래 위치도 요청한 대기를 유지하고 next_offset을 임의 변경하지 않는다. 즉시 점검하려면 `wait_ms=0`으로 조회한다.
개별 대기 상한은 동시 요청 thread 수 상한이 아니다.

### CLI follow와 재연결

`tasty events follow`는 offset과 epoch를 함께 관리한다. --epoch로 이전 세대를 지정할 수 있다.
연결마다 첫 요청은 `wait_ms=0`이며 epoch 변경·ahead_of_stream이면 그 답의 사건을 출력하지 않고 0부터 다시 읽는다.
전송 실패 때는 기본적으로 재부착할 --offset·--epoch 인자를 stderr에 쓰고 종료한다.
--reconnect일 때만 1 초마다 discovery 파일을 다시 읽고 연결한다. host가 반환한 오류는 전송 단절과 구별한다.
stdout은 사건 JSON 줄만, 유실·세대·연결 통지는 stderr로 쓴다.

epoch 없이 새 세대의 끝이 이미 옛 offset을 넘었다면 재시작을 구별하지 못한다.
같은 세대에서 손으로 미래 offset을 지정해도 초기화 후 과거 사건이 다시 나올 수 있다.
consumer가 cursor와 중복 처리를 책임진다. feed로 사용자 key·mouse 원문이나 화면 복원을 구현하지 않는다.

<a id="예약-네임스페이스-호스트만-발화"></a>

## 예약 네임스페이스 (호스트만 발행)

```
system, surface, tab, pane, workspace, window, command, ime, split,
notification, hook, tool, plugin, extension, process, clipboard, theme, language, memory,
agent
```

이 외는 plugin 자유 — 관례상 자기 `id`(`com.tasty.claude.*`)를 네임스페이스로.

## 안정성 등급

- **Stable** — 키·필수 필드는 바꾸지 않고 옵션 필드만 추가하는 것이 기본이다. 깨야 할 때는 아래 [후속 변경 정책](#후속-변경-정책)을 따른다.
- **Experimental** — 개발자 판단에 따라 변경 가능. **경고일 뿐 구독 조건이 아니다** — 구독 조건은 등급과 무관하게 매니페스트 `event_subscribe` 패턴이 요청 패턴을 덮는가 하나다.
- **Internal** — debug 빌드 전용.

다음 키는 payload 타입만 정해져 있고 호스트가 아직 발행하지 않는다. 표에 *(미발행)* 으로 표시하며, 구독해도 오지 않는다: `notification.dismissed`.

## 카탈로그

### Surface (scope=surface)
| 키 | 시점 | payload | 등급 |
|----|------|---------|------|
| `surface.created` | 생성 직후 | `surface_id, kind, tab_id, pane_id, workspace_id, created_by` | Stable |
| `surface.closed` | 종료 직전 | `surface_id, kind, reason` | Stable |
| `surface.focused` | 화면에 낸(제출에 성공한) 프레임에서 host 키 포커스가 surface로 들어옴 | `surface_id, prev_surface_id`(null일 수 있음) | Stable |
| `surface.unfocused` | 화면에 낸 프레임에서 host 키 포커스가 plugin surface를 떠남 | `surface_id, next_surface_id`(null일 수 있음) | Stable |
| `surface.resized` | 창이 그리는 surface의 크기 변경(쓰로틀). 크기는 탭 바를 뺀 surface 영역의 물리 픽셀이다. 처음 그린 크기는 발행하지 않고, 가려진 탭은 다시 그릴 때 크기가 달라졌으면 발행한다 | `surface_id, width_px, height_px` | Stable |
| `surface.title_changed` | 표시 이름 변경 | `surface_id, title` | Stable |
| `surface.file_step_requested` | 이미지·Markdown에서 이전 또는 다음 파일 이동 요청 | `surface_id, kind, forward` | Experimental |
| `surface.webview_created` | 지연 생성 WebView를 처음 만들거나 다시 만들었을 때 소유 플러그인에만 전달 | `surface_id` | Experimental |
| `surface.shown` | 플러그인 WebView가 드러나거나 테마·호스트 단축키 변경 후 처음 표시됨 | `surface_id, kind` | Experimental |
| `surface.refresh_requested` | 사용자가 공통 새로고침 실행 | `surface_id, kind, trigger(shortcut/palette)` | Experimental |
| `surface.zoom_requested` | 사용자가 plugin kind surface 에서 확대·축소·되돌리기 실행 | `surface_id, kind, change(in/out/reset), trigger(shortcut/palette), zoom`(null일 수 있음) | Experimental |

`created_by`: `{kind:user}` 또는 `{kind:agent, source_plugin}`.

`surface.created` 의 `kind` 는 만든 surface 의 kind 다. 작업 묶음(workflow) 그래프 surface 는 `workflow_graph` 다. 같은 payload 를 받는 Lua `surface.create.post` 도 같다.

첫 포커스 값은 [Surface 키 포커스](../dev-guide/plugin-development.md#surface-키-포커스)의 생성·복원 요청에서 받는다. 이 값은 이벤트 구독을 추가하지 않는다.

`surface.focused` 는 선택이 아니라 host 키 포커스를 따른다([포커스 정책](../design/policies/focus.md#surface-포커스-표현)). 키를 가진 팝업이 열려 surface가 키를 잃는 전이는 이 이벤트로 발행하지 않는다(plugin surface면 아래 `surface.unfocused`가 온다). 키를 가진 팝업 아래에서 선택만 바뀌면 발행하지 않는다. 발행 조건은 GPU 제출에 성공한 프레임의 키 포커스 값(프레임 첫머리에 정한 값)이 직전에 낸 프레임의 값과 달라 어느 surface로 들어간 것이다. 그래서 같은 surface로 키가 돌아올 때 다시 발행하는 것은, 팝업이 키를 가진 값(키 포커스 surface 없음)이 제출에 성공한 프레임에 한 번 기록된 뒤 키가 그 surface로 돌아올 때다. 그 값이 기록되지 않았으면 다시 발행하지 않는다. 팝업이 열린 동안 제출이 한 번도 성공하지 않은 경우가 그렇고, 프레임을 시작할 때 A가 키를 가졌고 그리기 중 팝업이 키를 얻은 뒤 다음 프레임 전에 닫혀 키가 A로 돌아온 경우도 그렇다. 그 프레임은 제출에 성공해도 기록되는 값이 A다. 다시 발행할 때 payload의 `prev_surface_id`는 직전에 낸 값(키 포커스 surface 없음)이라 `null`로 실린다. 필드를 빼지 않는다.

`surface.unfocused` 는 `surface.focused` 와 같은 화면에 낸 프레임의 키 포커스 값을 따르고, 그 값이 plugin surface(egui-mesh·webview kind로 그리는 surface)에서 다른 값으로 바뀔 때 떠난 surface 에 한 번 발행한다. plugin surface 인지는 그 surface 를 마지막으로 화면에 낸 프레임에서 정하므로, 그 뒤 같은 id 가 다른 kind 로 바뀌어도 판정은 그대로다. 터미널 등 host 내장 surface 와 attach mesh mirror surface 에는 발행하지 않는다(attach client 가 로컬 plugin kind 로 만든 webview mirror 문서는 받는다). 감지할 때 레이아웃에 없는 surface(닫힘 등으로 사라진 surface)에는 어떤 경로로 사라졌든 발행하지 않는다. 사라짐을 알리는 것은 경로마다 다르다. 로컬에서 닫혀 자원 정리가 끝난 surface 는 `surface.closed` 가 알린다. attach client 의 webview mirror 문서가 원격 쪽 구조 변경으로 사라지면 `surface.closed` 를 내지 않고, 그 문서를 그리는 plugin 에 `surface.destroy` 요청을 보낸다(그 plugin 프로세스가 이미 없으면 보내지 않는다). `next_surface_id` 는 키 포커스가 간 surface 이고, 키를 가진 팝업·무대처럼 surface 가 없는 곳으로 가면 `null` 로 실린다. 다른 surface 로 옮겨 가면 같은 감지에서 이 이벤트가 그 surface 의 `surface.focused` 보다 먼저 온다. 팝업에서 돌아올 때는 위의 `surface.focused`(`prev_surface_id` 가 `null`)만 온다. 키 하나·입력 패스 하나를 팝업이 받는 결속은 키 포커스 값을 바꾸지 않아 발행하지 않는다. 감지는 `src/state/focusing/key_focus_exits.rs`, 시험은 같은 폴더의 `key_focus_exits_tests.rs`. 구독은 `surface.focused` 와 같이 `event_subscribe` 가 덮는 모든 구독자에게 가므로 수신자는 `surface_id` 가 자기 surface 인지 확인한다.

`surface.webview_created`는 네이티브 뷰가 만들어졌음을 알린다. 문서 로드 완료는 보장하지 않는다. 지연 생성을 선언한 화면의 소유 플러그인이 꺼져 있거나 구독하지 않으면 다시 보내지 않는다.

`surface.shown`은 실제로 표시한 WebView를 윈도우별로 비교해 새로 드러난 항목에 보낸다. `theme.changed` 또는 `command.host_shortcut_changed` 뒤에는 계속 보이던 문서에도 다음 표시 시 한 번 보낸다. 구독자는 자기 문서인지 확인하고, 처리할 변경이 있을 때만 다시 렌더링한다. 숨은 동안 쌓인 변경은 한 번에 적용할 수 있다.

`surface.refresh_requested` 는 사용자가 [공통 새로고침](../features/keybindings/index.md#공통-새로고침--refresh)을 실행했을 때 키를 누른 시점의 대상 surface 로 한 번 발행한다. 에이전트·IPC 경로는 만들지 않으므로 항상 사용자 요청이다. `kind` 는 키를 누른 시점의 kind 이고 host 는 전달 직전에 같은 세대·kind 인지 확인해 닫기·변환·재생성된 대상에는 보내지 않는다. scope=surface 라도 소유 plugin 에만 가는 것이 아니라 `event_subscribe` 가 덮는 모든 구독자에게 가므로 수신자는 `surface_id`(필요하면 `kind`)가 자기 문서인지 확인한다. 발행은 요청 접수이며 갱신 성공을 뜻하지 않는다.

`surface.zoom_requested` 는 사용자가 `zoomable` 인 plugin kind 의 surface 에서 확대·축소·되돌리기 단축키나 명령 팔레트를 실행했을 때 그 surface 로 한 번 발행한다. host 는 설정 값을 바꾸지 않는다. 발행·전달 직전 확인·구독자 범위는 위 `surface.refresh_requested` 와 같다. 생성 대기 중인 surface 에 건 요청은 생성된 surface 로 간다. `zoom` 은 WebView kind 일 때 host 가 이벤트를 만든 시점에 해석한 요청 배율(%)이고(plugin 이 `webview.set_zoom` 으로 든 값, 없으면 설정 값·선언 기본값), 그 밖의 kind 는 `null` 이다. 화면에 실제로 걸린 배율과 다를 수 있고, plugin 의 다음 `webview.set_zoom` 이 처리되기 전에 낸 이벤트들은 같은 값을 담을 수 있다. 그래서 plugin 은 이 값을 자기 값이 없을 때의 시작점으로만 쓰고, surface 마다 든 값에 도착한 순서대로 `change` 를 누적한다. 전달은 최선 노력이라 송신 큐가 차거나 연결이 끊기면 버려진다. 배율·단계·유지 기간은 plugin 이 정한다. payload 는 `tasty_plugin_protocol::events::payloads::SurfaceZoomRequested`.

### Tab / Pane / Split (scope=system)
| 키 | payload |
|----|---------|
| `tab.created` | `tab_id, pane_id, workspace_id, kind` |
| `tab.closed` | `tab_id, pane_id, reason` |
| `tab.focused` | `tab_id, pane_id, prev_tab_id?` |
| `tab.moved` | `tab_id, from_pane, to_pane` |
| `tab.renamed` | `tab_id, title` |
| `pane.created` | `pane_id, parent_pane_group?, workspace_id` |
| `pane.closed` | `pane_id, reason` |
| `pane.split` | `original_pane, new_pane, direction` |
| `split.ratio_changed` | `level(pane/surface), owner_id, path, ratio` |

`split.ratio_changed` 는 로컬 workspace 에서 분할 하나의 커밋된 비율이 바뀌었을 때 그 분할마다 한 번 발행한다. `level` 이 `pane` 이면 상위 레이아웃(pane 배치)의 분할이고 `owner_id` 는 그 workspace ID, `surface` 면 하위 레이아웃(탭 안 surface 배치)의 분할이고 `owner_id` 는 그 탭 ID다. `path` 는 분할 트리 루트에서 그 분할까지 거쳐 간 자식을 `"first"`·`"second"` 로 적은 배열이며 트리 조회 결과의 `first`·`second` 키와 같다. 빈 배열은 루트 분할이다. 구조가 바뀌면 같은 `path` 가 다른 분할을 가리킬 수 있으므로 오래 보관하지 않는다. 비율은 divider 끌기를 놓을 때 커밋되므로 이때 한 번 나가고, 끄는 동안 화면에만 그리는 미리보기 비율은 발행하지 않는다. 같은 값으로 다시 커밋하면 발행하지 않는다. 로컬 workspace 에서 분할을 새로 만들거나 닫아 생기고 없어지는 비율은 이 이벤트가 아니라 pane·surface 생성과 닫기 이벤트로 알린다. 원격 workspace 를 연 mirror 에서는 이 이벤트가 나가지 않는다. 받은 트리에는 분할 ID가 없고 중간 트리가 생략될 수 있어, 사라진 분할의 자리에 올라온 다른 분할의 비율을 같은 분할의 변경과 구별할 수 없기 때문이다. 원격에서 받은 트리로 바꿀 때 비율이 달라져도, mirror 에서 분할선을 끌어도 발행하지 않는다.

### Workspace / Window (scope=system)
| 키 | payload |
|----|---------|
| `workspace.created` | `workspace_id, window_id, name` |
| `workspace.closed` | `workspace_id, reason` |
| `workspace.activated` | `workspace_id, prev_workspace_id?` |
| `workspace.renamed` | `workspace_id, name?, subtitle?, description?` |
| `window.created` | `window_id, kind, modality` |
| `window.closed` | `window_id, reason` · 직접 닫음 `user`, 소유 창 닫힘 `owner_closed`, 플러그인 종료 `plugin_stopped`. 첫 surface를 준비하는 동안 취소된 플러그인 창은 `window.created` 없이 이 이벤트만 낸다. 그 창에서 먼저 일어난 이벤트(조합의 시작과 끝, `tool.invoked`, 간격을 기다리던 `surface.resized` 등) 뒤에 나간다. 다른 창의 이벤트는 앞당기지 않지만, 다른 창에서 기다리던 `surface.closed`와 Lua `surface.delete.post`는 이 이벤트보다 먼저 나갈 수 있다. 다른 창에서 옮겨 온 surface처럼 `surface.created`가 아직 나가지 않았으면, 그 surface의 `process.started`와 `process.exited`는 생성을 기다리므로 이 이벤트 뒤에 나갈 수 있다. 또한 새로 만들거나 닫는 surface를 저장 기록에 반영하는 중에 창을 닫으면 이벤트 발행이 잠시 멈춰 있어 이 이벤트가 먼저 나가고, 저장 기록에 문제가 생겨 멈춘 상태에서 닫으면 앞선 이벤트는 나가지 않는다 |
| `window.focused` | `window_id` |
| `window.relayed` | `from_window_id, to_window_id, direction, event, payload` |

`window.kind`/`modality` 는 [hierarchy](../concepts/hierarchy.md) 와 일치.

`workspace.created` 의 `window_id` 는 발행 시점에 그 workspace 가 속한 창의 id 다. 창이 없는 engine(창을 닫아 보관 중인 engine 등)에서 만들었거나 발행 전에 창에서 사라졌으면 `0` 이며, `0` 은 "창 없음"을 뜻한다. 같은 payload 를 받는 Lua `workspace.create.post` 도 같다.

### Process (scope 표시)
| 키 | scope | payload |
|----|-------|---------|
| `process.started` | surface | `surface_id, pid, command` |
| `process.exited` | surface | `surface_id, exit_code?` |

`process.started` 는 surface에 새 프로세스를 띄울 때마다 한 번 낸다(생성·respawn·복원). `command` 는 띄운 프로그램과 인자를 공백으로 이은 값이다(예: `/usr/bin/zsh -li`). 처음에 넣어 준 입력과 셸 안에서 친 명령은 들어가지 않는다. 같은 surface의 `surface.created` 가 함께 나가면 그 뒤에 오고, 그 프로세스의 `process.exited` 보다 먼저 온다. 생성을 알리기 전에 surface가 닫히면 시작과 종료를 내지 않는다. 프로세스가 끝나며 그 surface가 함께 닫힐 때 `process.exited` 와 그 surface의 `surface.closed` 사이의 순서는 보장하지 않는다. `surface.closed` 가 먼저 올 수 있다. 이미 돌던 프로세스를 surface로 옮기는 `pty.attach_surface`, surface가 없는 `pty.spawn`, attach로 보는 원격 surface, 창이 없는 headless 실행은 내지 않는다.

`exit_code` 는 자식 프로세스의 종료 코드다. 관측하지 못했으면 생략한다. Unix 에서 신호로 끝난 프로세스는 `1` 이다(headless PTY 의 종료 코드와 같은 값).

### Plugin / Extension / Tool (scope=system)
| 키 | payload |
|----|---------|
| `plugin.loaded` | `plugin_id, version` |
| `plugin.unloaded` | `plugin_id, reason` |
| `plugin.error` | `plugin_id, error_kind, message` |
| `plugin.enabled` / `plugin.disabled` | `plugin_id` |
| `plugin.installed` / `plugin.removed` | `plugin_id, detail` — 설치는 `detail.version`, 제거는 `detail` 이 `null` |
| `plugin.surface_kind_registered` | `plugin_id, kind, rendering` |
| `plugin.settings_changed` | `changed, removed` — **owner unicast**(broadcast 아님), 받는 plugin 자신의 설정만. Experimental |
| `extension.activated` | `extension_id, target_id` |
| `extension.pending` | `extension_id, target_id, reason` |
| `extension.conflict` | `extension_id, target_id, conflicting_id` |
| `tool.invoked` | `tool_id, source(builtin/plugin)` |

`extension.*` 는 확장 플러그인의 상태가 그 상태로 바뀔 때, 또는 같은 상태에서 대상·사유·상대가 바뀔 때 한 번 낸다. 설치·제거·켜기·끄기마다 다시 계산해도 결과가 같으면 내지 않는다. 시작할 때 처음 계산한 상태는 낸다. 사용자가 확장을 끈 것은 `plugin.disabled` 로 알린다. `reason` 은 `target_missing`, `target_disabled`, `version_mismatch`, `invalid_target_version` 중 하나이고 `plugin.extension.list` 의 `reason.kind` 와 같다. `conflicting_id` 는 같은 대상을 먼저 차지한 확장이다.

`tool.invoked` 는 [도구 메뉴](../features/tools-menu/index.md)에서 사용자가 항목을 실행했고 호스트가 그 요청을 받아들였을 때 한 번 낸다. 그 뒤 팝업이나 창을 여는 단계가 실패해도 이미 나간 이벤트는 취소되지 않는다. 대상이 없거나 이미 열린 파일 피커 때문에 실행하지 못하면 내지 않고, 생성 대기 중인 surface에 걸어 둔 항목은 그 surface에서 요청을 받아들일 때 낸다. `source` 는 `{kind:builtin}` 또는 `{kind:plugin, plugin_id}` 다. 플러그인 도구의 `tool_id` 는 매니페스트에 선언한 도구 ID다. 본체 도구의 ID는 `command_palette`, `new_display`, `display_windows`, `port_scanner`, `remote_tool`, `preset`, `setup`, `tutorial_topics`, `workflow_list`, `child_graph`, `file_picker`, `screenshot_queue` 다. 같은 기능을 단축키나 명령 팔레트로 열면 내지 않는다. 플러그인 명령은 `command.invoked` 로 알린다.

`plugin.settings_changed` 는 설정 파일 쓰기에 성공한 저장으로 `plugin_settings.<plugin_id>` 가 바뀌었을 때 그 plugin 에만 한 번 보낸다. `changed` 는 새로 생기거나 바뀐 키와 새 값, `removed` 는 지운 키다. 구독 선언 없이 오고, 실행 중이 아니거나 송신 큐가 차면 버린다. 종료가 시작된 뒤 확정된 변경은 보내지 않는다. payload 는 `tasty_plugin_protocol::events::payloads::PluginSettingsChanged`, 계약은 [plugin 개발 — 자기 설정 변경 이벤트](../dev-guide/plugin-development.md#자기-설정-변경-이벤트).

<a id="command-option-d--plugin-은-단축키를-보지-않음"></a>

### Command — plugin은 실행할 명령을 받는다
| 키 | 전달 | payload |
|----|------|---------|
| `command.invoked` | **owner unicast**(broadcast 아님) | `plugin_id, command_id, scope, source_surface_id?, trigger(shortcut/menu/ipc)` |
| `command.shortcut_changed` | broadcast | `plugin_id, command_id, shortcut?, prev_shortcut?` |
| `command.host_shortcut_changed` | broadcast | `action_ids` — 설정 저장으로 바인딩이 달라진 host 단축키 동작 ID 목록. webview 페이지에 조합을 넣은 plugin 이 문서를 다시 만든다 |

scope=global command 단축키는 조합키만, scope=surface 는 단일 키도 허용.

`command.invoked` 는 명령을 실행할 때만 보낸다. attach 생성 대기 초안에 걸어 둔 명령은 생성된 surface 에서 실행할 때 보내고, 생성이 실패해 버리면 보내지 않는다. 대상 surface 도 초안도 없는데 `action` 이 `surface` 범위 popup 을 열거나, 팔레트 요청을 처리할 때 그 창이 사라졌거나, 고른 surface·생성된 surface 가 실행 전에 사라졌거나, 팔레트에서 초안을 대상으로 고른 명령이 입력 뒤 popup 을 여는 명령으로 바뀌었으면 실행하지 않으므로 보내지 않는다([단축키 정책](../design/policies/key-mapping.md)).

### Memory (scope=system, Stable)
`memory.changed`: regular entry 의 put/delete/expire/cleanup 이 commit 된 뒤 — `scope, key, kind∈{created,updated,deleted,expired}, version?`. **secret 영역은 발행하지 않음**(owner/key 노출 방지). 1 변경 = 1 envelope. 정리되지 않은 만료 행을 덮어쓴 put 은 `expired`(version 없음) 다음 `created`(version 1)를 같은 commit 순서로 낸다 — 주기 정리가 먼저 지운 경우와 구독자가 보는 순서가 같다. 구독에는 `event_subscribe` 선언(`memory.changed` 또는 `memory.*`)만 필요하고 `memory.read` 같은 호출 권한은 보지 않는다. GUI 와 headless 모두 메인 루프가 회차마다 발행한다.

### Agent (scope=system, Experimental)

협업 기능의 **종결 사실**만 싣는다. 대상 workspace 는 `meta.scope` 가 아니라 payload 의 `workspace_id` 로 온다 — envelope 의 scope 축은 `system`/`surface` 둘뿐이고 `workspace.*` 계열이 이미 같은 방식이다.

| 키 | 시점 | payload | 등급 |
|----|------|---------|------|
| `agent.task_finished` | task 가 종결 상태에 들어간 직후 | `workspace_id, task_id, state`, 선택 `attempt_id, revision, skip, terminal_id` | Experimental |
| `agent.barrier_closed` | barrier 가 요구 수를 채워 닫힌 직후 | `workspace_id, name, count_required` | Experimental |

- `state` 는 `succeeded` · `failed` · `cancelled` · `skipped` 넷 중 하나다. **비종결 전이(`waiting`/`ready`/`running`)는 발행하지 않는다** — 종결에는 모든 진입 경로가 지나는 공통 처리 지점이 있고(`agent.task_await` 가 그것으로 깨어난다) 비종결에는 없다. 종결 쓰기의 응답을 잃어도 후속 확인 읽기나 재시작에서 영속 종결 의무를 확인하면 발행한다. 복구 범위는 [agent-runner §실행 회차와 완료](../dev-guide/agent-runner.md#실행-회차와-완료)에 있다.
- `terminal_id`는 영속 종결 의무의 UUID다. 같은 허브에서 같은 ID는 한 번 발행한다. 전달 뒤 확인 전에 프로세스가 종료되면 재시작 후 같은 ID가 다시 올 수 있어 소비자는 이 필드로 재전달을 구분한다. 다른 회차와 삭제 후 같은 task ID의 재생성은 새 UUID를 받는다. 영속 의무가 없는 내부 직접 통지는 생략할 수 있다. 피드는 휘발성 bounded 큐이며 수신 확인까지 영속 보장하지 않는다.
- `attempt_id` 는 v2 task 의 실행 회차 id(`agent.task_get` 의 `attempt.id`)이고 회차가 없는 task 는 생략한다. `revision` 은 종결을 기록한 뒤 읽은 레코드 revision 으로 `agent.task_get`·`agent.task_await` 의 `revision` 과 같은 값이다. 레코드는 쓸 때마다 revision 이 커지므로, 다시 읽은 레코드의 `revision` 이 사건의 값보다 작지 않으면 이 사건 이후의 레코드다. 이 비교는 같은 레코드의 수명 안에서만 성립한다. task 를 지우고 같은 id 로 다시 제출하면 revision 은 1부터 다시 시작하므로, 그 사이에 삭제·재제출이 있었을 수 있으면 `attempt_id`·`state` 도 함께 대조한다. 읽지 못했으면 생략한다. `skip` 은 건너뛴 이유가 기록된 v2 task 에만 실리며 `agent.task_get` 의 `skip` 과 같은 모양이다(`{"reason": "branch_not_selected"}`, `{"reason": "upstream_unavailable", "source", "source_state"}` 또는 `{"reason": "job_not_started"}`). 경로가 선택되지 않아 끝난 task 와 선행 실패로 건너뛴 task, 시작 조건이 거짓이라 열리지 않은 workflow job 의 task 를 이 필드로 구분한다.
- **실패 사유·task 결과·명령 출력을 안 싣는다.** 사건은 종결 사실과 레코드를 다시 읽을 좌표(`task_id`·`attempt_id`·`revision`)만 알리고, 실패 사유·결과는 레코드가 정본이다. 필요하면 `task_id` 로 `agent.task_get` 을 불러 읽고, `revision` 으로 그 레코드가 이 사건 이후의 것인지 확인한다.
- **`agent.barrier_closed` 에 시간 초과는 안 온다.** barrier 의 `timed_out` 은 전이가 일어나는 순간이 없고 조회할 때 현재 시각으로 판단한다.
- **lease 만료는 사건이 아니다.** 같은 이유다 — 만료는 읽을 때 확인하는 조건이고, 그것을 사건으로 내면 발생 시점이 "누가 언제 조회했나" 에 달린다.
- 등급이 Experimental 이라 minor 에서 키·payload 가 바뀔 수 있다. 구독 조건은 다른 키와 같다 — 매니페스트 `event_subscribe` 가 그 키를 덮으면 받는다.

### IME / Theme / Language / Notification / Hook / System
| 키 | scope | 등급 | payload |
|----|-------|------|---------|
| `ime.composition_start` / `_end` | surface | Experimental | `surface_id` / `surface_id, committed_text` |
| `theme.changed` | system | Stable | `theme_id` |
| `language.changed` | system | Stable | `language_code` |
| `notification.created` | system | Stable | `id, level, title, body, source` |
| `notification.dismissed` | system | **Planned**(예약, 아직 발행하지 않음) | `id` |
| `hook.fired` | surface | Experimental | `hook_id, event_kind, surface_id?, payload` |
| `system.startup_complete` | system | Stable | `{}` |
| `system.shutdown_initiated` | system | Stable | `reason` |
| `debug.*` | system | Internal | (가변, debug 빌드만) |

`ime.composition_*` 는 호스트 창이 터미널이나 플러그인 surface의 입력으로 받은 조합마다 시작과 끝을 한 번씩 낸다. 글자가 바뀌는 중간 과정은 내지 않고, 조합 없이 바로 들어온 확정도 내지 않는다. 호스트의 입력칸(설정·팝업·탐색기 이름 변경 등)과 탐색기 같은 호스트 surface에서 일어난 조합은 내지 않는다. 네이티브 WebView 안의 입력칸에서 일어난 조합은 WebView가 직접 처리해 호스트가 보지 못하므로 내지 않는다.

조합은 확정하거나 취소하거나, 입력기가 꺼지거나, 포커스가 떠나거나, 창을 닫거나(보관하는 경우 포함), 조합 중인 surface가 다른 창으로 옮겨 가거나 다른 종류로 바뀌면 끝난다. 종류가 바뀐 surface는 `surface_id` 가 그대로여도 새 조합을 시작부터 낸다. 같은 창의 다른 surface나 호스트 입력칸으로 포커스가 옮겨 가면 바뀐 화면을 그린 뒤에 끝난다. X11과 Windows에서는 입력기가 조합을 유지한 채 표시만 지울 수 있으며, 그때는 끝이 아니다. 다만 Windows에서 입력기가 커서 위치를 주지 않고 표시를 지우면 끝으로 처리한다. Wayland와 macOS에서는 그런 경우를 취소와 구별할 수 없어 표시가 비면 끝난다. 조합 중 surface를 로컬에서 닫으면 끝을 내지 않고 `surface.closed` 가 끝을 뜻한다. attach로 보는 surface가 원격 쪽 변경이나 연결 끊김으로 사라지면 `surface.closed` 가 오지 않으므로 조합의 끝을 낸다. 저장된 원격 워크스페이스 행을 로컬에서 닫을 때도 그 안의 surface에는 `surface.closed` 가 나가지 않으므로 조합의 끝을 낸다.

`committed_text` 는 늘 빈 문자열이다. `ssh` 처럼 터미널을 raw 모드로 두는 프로그램 안의 비밀번호 입력을 일반 입력과 구별할 수 없어 확정한 문자를 싣지 않는다. 그래서 이 이벤트만으로는 확정과 취소를 구별할 수 없다.

`theme.changed` 는 전역 Theme 의 색 세트나 UI 배율을 정하는 외관 값 — 테마 ID(`appearance.theme`)·기본 색(`appearance.theme_base`)·색 override(`appearance.theme_overrides`)·라이트 여부(`appearance.theme_is_light`)·UI 배율(`appearance.ui_scale`) — 중 하나라도 바뀌거나 화면의 surface 색이 달라진 설정 적용에서 새 전역 Theme 를 설치한 뒤에 한 번 발행한다. 한 번의 설정 적용에서 여러 값이 함께 바뀌어도 한 번이다. 테마 ID 외의 값만 바뀐 경우(같은 ID 의 테마 파일을 고쳐 다시 적용한 경우 포함) `theme_id` 는 직전과 같으므로, 구독자는 `theme_id` 가 달라졌는지로 재적용 여부를 정하지 않는다. payload 에 색·`is_light`·zoom 이 없으므로 구독자는 수신 후 `theme.query` 로 새 테마를 읽는다. `accessibility.reduced_motion` 은 전역 Theme 에 들어가지만 `theme.query` 응답에 없고 색이 아니므로 발행 조건이 아니다. 발행 조건을 이렇게 넓힌 것은 Stable 이벤트의 키·필드를 바꾸지 않는 발행 시점 확장이다.

`hook.fired` 의 `payload` 는 훅 바인딩이 받는 [트리거 payload](../features/hooks/index.md#트리거-payload-이벤트별-key)와 같은 객체다. 등록한 조건이 아니라 실제 관측 값이며 `surface_id` 는 늘 있다. `output-match` 의 `matched_text` 는 뺀다. 이벤트 구독에는 화면 읽기 권한이 필요 없으므로 터미널 출력 원문을 이 이벤트로 보내지 않는다. 전역 훅은 이 이벤트를 내지 않는다.

`hook.fired` 의 `event_kind` 는 훅을 발화시킨 이벤트의 이름이다. 본체가 관측한 이벤트는 인자 없는 이름(`process-exit`·`output-match`·`bell`·`notification`·`idle-timeout`·`command-completed`)이다. 원격 자식 터미널이 전달한 이벤트는 플러그인이 선언한 이름(예: `claude-idle`) 그대로다. 수동 발화(`surface.fire_hook`)는 요청을 해석해 다시 적은 표기라 인자가 남는다(예: `command-completed:01` 은 `command-completed:1`).

> `composition_update`·`process.output_match`·`settings.changed` 는 1.0 제외. `plugin.settings_changed` 는 broadcast 였던 `settings.changed` 와 다른 키로, 설정이 바뀐 plugin 자신에게만 가는 owner unicast 다. 알림 읽음 처리는 표시 상태만 바꾸며 host 이벤트를 발행하지 않는다.

<a id="구독발행-선언-패턴"></a>

## 구독·발행 선언 패턴

매니페스트 `event_subscribe` / `event_publish` 는 plugin 이 구독·발행할 이벤트의 계약 선언이다. 선언이 덮지 않는 구독·발행은 계약 위반으로 거절하고 호스트 로그에 고칠 방법을 남긴다. 선언은 충돌·계약 위반을 미리 잡기 위한 것이며 보안 수단이 아니다([매니페스트의 목적](../principles/plugins.md#매니페스트의-목적)).

| 형식 | 예 | 매칭 |
|------|-----|------|
| 정확 키 | `surface.closed` | 그 키만 |
| 네임스페이스 와일드카드(끝만) | `surface.*` | `surface.` prefix 전부 |
| plugin id 네임스페이스 | `com.tasty.claude.*` | 그 plugin publish 전부(대상 매니페스트 `[[events_emitted]]` 선언 필요) |

거부: `"*"`(전체), `"*.bar"`/`"foo*"`(중간/시작 와일드카드). `event_publish` 는 예약 네임스페이스 키 거부.

## 후속 변경 정책

Stable 키·필수 필드 제거는 기존 소비자를 깨뜨릴 수 있다. 호환성 유지·버전 부여·유예 여부는 [제품 원칙](../principles/platform-and-compatibility.md)에 따라 개발자가 정한다. 릴리스의 깨지는 변경은 CHANGELOG에 (BREAK)로 알린다. Stable·Experimental은 현재 계약의 성격을 알리는 표시이며 특정 major/minor 증가나 영구 호환을 보장하지 않는다.

## 관련

- [concepts/plugins](../concepts/plugins.md) — plugin 통합 축(events 포함)
- [reference/api](api.md) — IPC/CLI 표면
