# IME 시뮬레이션 검증

`surface.ime_*` IPC로 한글·CJK 입력을 재현한다. 사용자 입력기의 조합 과정을 재현하는 기능이므로 debug 빌드의 local caller에게만 허용한다([호스트 호출 계약](../dev-guide/plugin-permissions.md)).

상태는 창 단위다. 핸들러는 `src/adapters/ipc/handler/debugging/ime.rs`, 접근 규칙은 `crates/tasty-ipc/src/method_meta.rs::PREFIX_RULES`에 있다. 기본 debug 포트는 `~/.tasty-debug/tasty.port`, 격리 인스턴스는 `$TASTY_HOME/tasty.port`를 사용한다.

메서드: `surface.ime_enable` · `surface.ime_preedit {text}` · `surface.ime_commit {text}` · `surface.ime_status` · `surface.ime_disable`.

```python
# call() = ipc-usage.md 의 헬퍼 (read_line 사용)
call("surface.ime_enable")
call("surface.ime_preedit", {"text": "ㅎ"}); time.sleep(0.1)   # 조합 단계
call("surface.ime_preedit", {"text": "한"}); time.sleep(0.1)
call("surface.ime_commit",  {"text": "한"})                    # 확정 → PTY 전송
call("surface.ime_status")   # {"active": true, "preedit_text": null, "has_preedit": false}
call("surface.ime_disable")
```

## 검증 시나리오

1. **Preedit 렌더링 위치** — 터미널에 텍스트 입력 후 `ime_enable`+`ime_preedit "한"` → [스크린샷](screenshot-methods.md)으로 preedit 오버레이가 커서 위치에 파란 배경으로 셀 그리드 정렬되는지.
2. **연속 커밋 후 위치 이동** — `preedit "한"`→`commit "한"`→`preedit "글"` → preedit 이 오른쪽으로 이동하는지. (셸 에코 처리 전 다음 preedit 시작 시 커서 미갱신 — `sleep 0.1`.)
3. **IME 활성 중 ASCII** — ASCII 는 `surface.send` 로(KeyboardInput 통과), 한글은 IME 경로 → `tasty read since-mark --strip-ansi` 로 결과 확인.
4. **분할 패널** — `tasty split --level surface --surface this --direction horizontal` 후 아래 surface 에서 preedit 위치 검증.

## 검증 체크리스트

1. `ime_enable` → `ime_status` 가 `active: true`
2. `ime_preedit "한"` → `preedit_text: "한"`, `ime_preedit ""` → 클리어
3. `ime_commit "한"` → PTY 전송(`read since-mark`)
4. `ime_disable` → `active: false` + preedit 클리어
5. 연속 preedit→commit 시 텍스트 누적
6. 스크린샷에서 preedit 오버레이 위치·파란 배경 정렬

<a id="리팩터-후-flushclear-회귀-확인-handle_keyboard_input-상환-시"></a>

### 키 입력 처리 변경 후 flush/clear 확인

1. 한글 조합 중(예: "한" 입력 중) **split/close 등 팝업 없는 단축키** → 조합 문자가 PTY 로 확정 전송(flush). 유실·중복 없음.
2. 한글 조합 중 **command palette·notifications(intent 팝업)** → 현재 동작상 **flush**(dispatch 지연으로 체크 시 미포커스). 변경 후에도 같은지 확인한다.
3. search_bar가 열린 상태에서 바깥을 클릭하고, `ui.state`의 `gate_host_popup_focused=false`와 `keyboard_shortcuts_gated=false`로 비포커스 전제를 확인한다. 조합 중 `find` 재입력 → 조합 문자 **폐기**(clear), PTY 미전송. 팝업 열림 값만으로 실제 프레임·포커스 처리를 확인했다고 보지 않는다.
4. 조합 중 **Ctrl+letter**(예: 'ㅊ' 조합 중 Ctrl+C) → physical 폴백으로 control char(0x03) 전송, 조합문자 아님.
5. 좌우 터미널 페인에서 한쪽에 조합을 시작하고 단축키로 반대쪽에 포커스를 옮긴다. 원래 페인에 조합 문자가 한 번만 전달되고, 뒤늦게 도착한 같은 조합의 Commit은 어느 페인에도 추가 입력을 만들지 않아야 한다.
6. 단축키 처리 뒤 `ime_status.has_preedit` 가 처리 후 `false`.

### Linux X11에서 실제 한글 조합 확인

격리한 X11 디스플레이와 D-Bus 세션에서 `ibus-daemon --xim`을 실행한다. 세션 전용 설정에서 두벌식 엔진의 `initial-input-mode`를 `hangul`로 설정하고 `ibus engine hangul`로 활성화한다. 앱과 시험 프로세스에는 같은 `DISPLAY`, `TASTY_E2E_DISPLAY`, `XMODIFIERS=@im=ibus`를 준다.

```sh
cargo test --locked -p tasty --test e2e_tests ibus_hangul_composes_text_in_the_focused_terminal -- --ignored --exact
cargo test --locked -p tasty --lib ibus_hangul_continues_in_the_plugin -- --ignored --test-threads=1
```

시험은 포커스된 터미널에 X11 키 `r`과 `k`를 보내 조합이 시작됐는지 확인하고, 스페이스로 확정한 뒤 터미널 출력에 ‘가’가 한 번 들어왔는지 검사한다. 팝업 시험은 플러그인이 ‘ㄱ’을 조합하는 동안 검색창으로 포커스를 옮긴다. 이어서 `k`와 스페이스를 누르면 플러그인이 ‘가’의 조합과 확정을 받고 검색창은 포커스를 유지한다.

### 네이티브 WebView

Linux WebKitGTK 시험은 HTML 번들과 전용 X11 디스플레이를 사용한다. 한글 시험은 위 IBus 세션에서 `GTK_IM_MODULE=ibus`를 함께 지정한다. 한글 조합 중 단축키로 명령 팔레트를 열고 호스트에서 닫은 뒤, 웹 입력칸을 다시 클릭하지 않고 ‘가 ’가 한 번 입력되는지 확인한다. ibus-hangul의 기본 설정에서는 Esc가 영문 전환 키이므로 이 시험에서는 팔레트를 IPC로 닫는다. dead key 시험은 전용 디스플레이에 미국 국제 배열을 설정한 뒤 실행한다.

```sh
cargo test --locked -p tasty --test e2e_tests webview_composition_survives_a_popup_focus_round_trip -- --ignored
cargo test --locked -p tasty --test e2e_tests the_webview_composes_a_dead_acute_with_the_next_letter -- --ignored
```

Windows는 대화형 데스크톱에서 `windows_webview_input::` 시험을 한 번에 하나씩 실행한다. 한글 시험에는 Microsoft 한국어 IME, dead key 시험에는 미국 국제 배열이 필요하다. 시험은 WebView2 입력칸에 물리 키를 보내고 확정된 글자를 확인한다. 언어 전환 시험은 Win+Space로 배열을 바꿔 커서 이동을 확인한 뒤 원래 배열로 돌아온다.

## 제한

- OS IME를 거치는 실제 입력 경로는 이 IPC로 확인할 수 없다. macOS에서는 [macOS 키 입력 도우미](../dev-guide/build.md#macos-키-입력-도우미)로 키코드를 보내 확인한다. 2벌식으로 바꾸고 r, k, 스페이스를 보내 PTY에 `가 `가 들어가면 IME를 거친 것이다. 격리 인스턴스를 띄운 직후의 준비 단계(첫 실행 팝업 닫기, 포커스 왕복)는 그 문서의 [격리 인스턴스에서 측정할 때](../dev-guide/build.md#격리-인스턴스에서-측정할-때)에 있다.
- `Ime::Enabled/Preedit/Commit/Disabled`의 본체 처리 함수를 호출한다. OS 실제 IME 엔진은 관여하지 않는다. Enabled는 모드 활성화이며, 조합 대상은 첫 비어 있지 않은 Preedit 때 고정한다. 빈 Preedit로 끝난 조합의 대상은 뒤따르는 Commit 검사에만 남기며, 다음 비어 있지 않은 Preedit는 새 대상으로 고정한다.
- `surface_id` 지정 미지원 — 항상 포커스된 surface.
- 마우스 클릭에 의한 preedit 커밋은 시뮬레이션 불가(별도 경로).
- OS IME 후보창 위치(`set_ime_cursor_area`)는 호출되나 실제 OS IME 는 열리지 않음.
  egui-mesh의 surface·popup의 후보창 위치는 **plugin 이 알려온 값**을 host 가 창 좌표로
  올려 넘긴다([egui-mesh-channel](../dev-guide/egui-mesh-channel.md) "IME candidate 위치") —
  변환식은 `plugin_bridge::mesh_ime_cursor_area` 단위 시험으로 확인하고, 후보창이 실제로
  그 자리에 뜨는지는 OS IME 가 그리는 창이라 tasty 프레임 캡처에 안 잡힐 수 있다. 그때는
  winit 에 넘긴 값을 stderr trace 로 관측한다 —
  `TASTY_LOG=tasty::view::main=trace` 로 띄우면 `ime cursor area: x=… y=… w=… h=…` 가
  찍힌다(dev 빌드의 **파일** 레이어는 `debug` 고정이라 trace 가 안 들어간다 — stderr 를
  받아야 한다). ★ **`xvfb-run` 으로 띄웠으면 그 줄은 stdout 파일에 있다** — xvfb-run 이
  명령을 `2>&1` 로 돌려 stderr 를 합친다. stderr 쪽만 grep 하면 0 건이 나와 경로가 끊긴
  것처럼 보인다(거짓 음성). **무엇으로 판정했는지 보고에 명시한다.**
  이 값은 조합 중이 아니어도 나온다 — plugin egui 의 `PlatformOutput::ime` 는 편집 위젯이
  focus 중이면 늘 채워지므로, IME 엔진 없이 **포커스만 주어도** 경로가 끝까지 흐르는지
  볼 수 있다. WM 없는 Xvfb 에서는 클릭 주입이 egui popup 에 안 닿으니
  `debug inject egui-key --key Tab` 으로 포커스 체인을 돌린다 — 몇 번째 Tab 이 입력란에
  닿는지는 그 popup 의 위젯 순서에 달렸으므로, Tab 하나마다 trace 줄 수의 **증가분**을
  재서 켜지는 자리와 꺼지는 자리를 확인한다. popup을 닫은 뒤에는 trace가 더 나오지 않아야 하며, 이 조건으로 남은 IME 캐시가 없는지 확인한다.
- 이 IPC의 Preedit/Commit 응답과 오버레이 검증은 **터미널 전용**이다. Enabled/Disabled는 본체 IME 상태 전이를 통과한다. egui-mesh 의 IME 는 별도 경로이고, 그 안에서
  다시 둘로 갈린다 — **surface** 는 winit IME 를 `ime.rs` 의 forward 로 plugin 에 넘기고,
  **popup**(markdown 의 파일열기 팝업 경로 입력 필드 등)은 host egui ctx 에 들어온
  `Event::Ime` 를 `collect_mesh_popup_input` 이 긁어 넘긴다. 어느 쪽이든 plugin egui
  `TextEdit` 이 라이브 preedit 을 인라인 렌더한다([egui-mesh-channel](../dev-guide/egui-mesh-channel.md)
  "입력 forward"·"입력 게이트"). 어느 쪽도 이 IPC 로는 주입되지 않는다 —
  `surface.ime_*` 는 focused surface 의 **터미널** 오버레이 상태를 만지고, `debug.inject_key` 는
  키만 주입한다. 인라인 조합 표시는 헤드리스 시뮬레이션 불가 — 실제 OS IME 로 육안 검증한다.
  (markdown 주소창은 [WebView 호스트 계약](../design/systems/webview.md) 로 문서에 내장된
  HTML `<input>` 이 됐다 — IME 는 host native WebView 가 자체 처리하며 이 경로/egui-mesh 어느
  쪽에도 속하지 않는다.)

## macOS 한글 조합과 Command

두벌식으로 가를 조합한 채 Command 단축키를 누른다. Command부터 떼는 경우와 문자 키부터 떼는 경우를 각각 확인한다. 분할이나 탭 전환을 처리하면 원래 터미널에 조합이 한 번만 확정돼야 한다. 이어서 다음 자음을 입력해 앞 글자와 다시 조합되지 않는지 본다. 분할한 다른 터미널을 클릭하면 확정하지 않은 조합을 버린다. 전환 직후 조합 표시가 없고 다음 글자만 새 터미널에 들어가는지 확인한다. 창이 포커스를 잃는 경우도 확인한다. 선택 유무에 따른 복사와 붙여넣기, 방향키, 공백, 한영 전환도 대조한다.

OS 입력기를 거치는 실제 입력이나 [CGEvent 입력](macos-key-injection.md)을 사용한다. debug IPC로 주입한 조합은 AppKit의 marked text와 키 전달을 검증하지 못한다.
