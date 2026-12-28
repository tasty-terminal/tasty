# 스크린샷을 클립보드로

단축키를 누른 컴퓨터에서 화면을 캡처하고 PNG 파일을 저장한다. 로컬 워크스페이스와 원격 mirror 워크스페이스 모두 로컬 클립보드에 이미지와 파일 경로를 함께 넣는다. 캡처할 때는 원격 연결 상태를 확인하지 않으며 파일을 보내거나 원격 클립보드를 바꾸지 않는다.

[연속 캡처](../clipboard/index.md#연속-캡처와-대기열-붙여넣기)는 로컬 대기열에만 저장한다. 시스템 클립보드는 그대로 둔다.

## 내부 동작

### 캡처 (OS 네이티브, 인터랙티브)

단축키와 명령 팔레트는 요청한 View를 `AppEvent::Screenshot`에 담는다. `ScreenshotCommand::Copy`와 `StartQueue`는 같은 영역 선택기를 쓴다. `StartFrozenQueue`는 시작 시점의 화면을 미리보기로 연다. 붙여넣기 명령인 `Paste`만 대상 Surface를 지정한다. 화면 읽기, 영역 선택 대기와 PNG 디코딩은 백그라운드에서 실행한다.

- **Windows**에서는 PowerShell의 별도 STA에서 가상 화면 전체를 메모리로 복사한다. 테두리가 없는 WinForms 창을 가상 화면과 같은 위치와 크기로 열어 원본 픽셀을 그대로 표시한다. 주 모니터 왼쪽이나 위쪽에 있는 모니터도 포함한다. 안내 띠 위에서도 드래그할 수 있으며, 띠가 선택 영역과 겹치면 옮기거나 숨긴다. 양쪽 변이 모두 4 논리 픽셀 이상이어야 저장한다. Esc, 창 닫기, 너무 짧은 드래그, 선택 중 디스플레이 배치 변경은 취소로 처리한다.
- **macOS**에서는 화면 기록 권한을 확인한 후 `screencapture -i`로 영역이나 창을 선택한다. 모니터를 지정하지 않는다. 모니터 경계를 넘는 선택과 취소는 macOS가 처리한다.
- **Linux X11**에서는 루트 윈도우를 픽스맵에 복사한다. XRandR로 연결한 모니터 전체에 어두운 선택 창을 띄우고 드래그한 부분만 원래 색으로 그린다. 원본에서 자른 영역을 PNG로 저장하므로 선택선은 찍히지 않는다. 내장 선택기를 쓸 수 없으면 `gnome-screenshot -a`, `scrot -s`, ImageMagick `import` 순서로 시도한다.
- **Linux Wayland**에서는 `slurp`로 고른 영역을 `grim`으로 캡처한다. 두 도구를 함께 사용할 수 없거나 실패하면 `gnome-screenshot -a`를 시도한다. 두 방식 모두 사용할 수 없거나 실패하면 XDG Screenshot 포털에서 영역 선택(`AvailableTargets`에 `4` 포함)을 지원하는지 확인한다. 지원하면 `target=4`와 `interactive=true`를 요청하고 포털이 돌려준 로컬 PNG를 복사한다. 포털이 관리하는 원본은 그대로 둔다. 구형 포털에서는 전체 화면이 자동으로 반복 저장될 수 있어 영역을 지정할 수 없으면 요청하지 않는다.
- 저장 위치: `~/.tasty/screenshots/screenshot-<epoch_ms>.png`.

### 결과 분류

캡처 결과는 파일 존재, 종료 상태, 도구가 내는 취소 메시지를 함께 보고 `CaptureError` 로 분류한다. 취소의 종료 코드는 도구와 버전마다 달라, 도구가 취소를 구별 가능한 신호로 알리지 않는 결과는 사용자 취소로 확정하지 않는다.

| 결과 | 판정 | 다음 후보 |
|---|---|---|
| 성공 | 정상 종료하고 파일을 남겼으며 PNG 서명과 마지막 IEND 청크가 맞다 | — |
| 손상 파일 | 정상 종료했지만 PNG 서명이나 IEND 청크가 없다(잘린 파일·다른 형식) | 파일을 지우고 시도 |
| 도구 없음 | 실행 파일이 없거나 실행 권한이 없다. 선택 UI를 열지 않는다 | 시도 |
| 도구 실패 | 비정상 종료했고 취소 메시지가 없다(백엔드 미지원, 저장 실패 등). 남은 부분 파일은 지운다 | 시도 |
| 사용자 취소 (`Cancelled`) | 비정상 종료와 도구의 취소 메시지가 함께 있다 | 멈춤 |
| 출력 없음 (`NoOutput`) | 파일이 없고 취소 신호도 없다. 취소인지 출력 없는 실패인지 구별할 수 없다 | 멈춤 |

- 모든 후보가 없으면 `Unavailable`, 하나 이상 실행했지만 모두 실패하면 각 후보의 실패 사유를 모은 `Tool` 오류다.
- 저장 디렉터리를 만들지 못하거나 저장된 파일을 다시 읽지 못하면 `Storage` 다. 도구가 지정 경로에 쓰지 못한 경우는 도구 실패로 나타난다.
- 사용자 취소와 출력 없음에서 멈추는 것은 사용자가 이미 닫은 선택 UI 뒤에 다른 도구의 선택 UI를 연달아 열지 않기 위해서다. 두 경우 모두 클립보드를 바꾸지 않는다.

도구별 판정은 다음과 같다.

| 도구 | 사용자 취소 | 출력 없음 | 근거 |
|---|---|---|---|
| `scrot -s` | 종료 코드 1과 `aborting shot` 메시지 | 정상 종료인데 파일 없음 | scrot 1.10 실측: Esc 에 `Key was pressed, aborting shot` 와 종료 코드 1, 저장 경로 오류에 `Saving to file … failed` 와 종료 코드 1, X 디스플레이 없음에 종료 코드 1 |
| `slurp` | 종료 코드 1과 `selection cancelled` 메시지 | 정상 종료인데 선택 영역이 비었음 | Sway에서 Esc로 취소하면 다음 도구를 열지 않는다 |
| `grim` | 없음 | 정상 종료인데 파일 없음 | 비정상 종료는 영역 선택 이후의 도구 실패로 보고 다음 후보를 시도한다 |
| `gnome-screenshot -a` | 없음 | 정상 종료인데 파일 없음 | gnome-screenshot 41.0 실측: Esc 에 종료 코드 0과 파일 없음. 종료 상태로 취소와 실패를 구별할 수 없다 |
| `import` | 없음 | 정상 종료인데 파일 없음 | 설치되지 않은 환경이라 실제 실행은 하지 않았다 |
| `screencapture -i` (macOS) | 없음 | 파일 없음(종료 상태와 무관) | 취소의 종료 코드가 macOS 버전마다 달라 파일이 없으면 출력 없음으로 둔다. 실 기기 측정은 하지 않았다 |
| X11 내장 선택기 | Esc, 창 닫기, 너비 또는 높이가 0인 선택 | 없음 | 선택 전 화면을 보관한 연결을 닫아 키보드와 포인터를 해제한다. |
| XDG Screenshot 포털 | 응답 코드 1 | 없음 | 코드 0이며 로컬 PNG를 받았을 때만 저장한다. |
| PowerShell (Windows) | 선택 창 종료 코드 20 | 없음 | 그 밖의 비정상 종료와 정상 종료 뒤 파일이 없는 경우는 도구 실패다. |

### 화면 기록 권한 (macOS)

macOS 에서 `screencapture` 는 **화면 기록(Screen Recording) 권한**을 요구한다. 권한이 없으면 파일을 전혀 남기지 않으므로, "파일 존재 여부" 판정만으로는 **사용자 취소와 구분되지 않는다** — 사용자에겐 둘 다 "아무 일도 안 일어남"으로 보인다.

그래서 권한 미승인은 캡처 **직전** `CGPreflightScreenCaptureAccess()` 가 false 일 때 `PermissionDenied` 로 따로 분류하고 도구를 실행하지 않는다. 처리는 `toast.screen_recording_permission_required` 안내 토스트와 `warn!` 이다. 권한이 있는데 파일이 없으면 위 "결과 분류" 의 출력 없음이다.

preflight 는 **캡처 직전**에 부른다 — 부팅 시점 값을 캐시해두면 그 사이 사용자가 시스템 설정에서 권한을 바꾼 경우를 잘못 판정한다. 안내 토스트는 아래 "결과 안내" 규칙대로 요청한 View 에 띄운다(다중 윈도우 세션에서 엉뚱한 윈도우에 뜨지 않게).

권한 프롬프트는 자동으로 뜨지 않는다. 사용자가 설정 > 일반 > 권한에서 [모든 권한 요청하기]를 눌렀을 때만 나타난다([macOS 권한](../macos-permissions/index.md)). 그 화면을 한 번도 열지 않았다면 캡처 시점에 권한이 없을 수 있고, 그때는 캡처가 "화면 기록 권한이 필요합니다" 안내로 끝난다. macOS가 아닌 환경에서는 이 검사를 하지 않으며 preflight가 항상 승인됨을 반환한다.

### 클립보드 게시 (경로 텍스트 + 이미지)

캡처 성공 시 캡처 워커가 저장 파일을 읽어 PNG 를 디코딩하고(`clipboard::capture_image::decode_png`), UI 스레드는 `ports::clipboard::publish_text_with_image` 로 저장 경로 텍스트와 이미지를 로컬 클립보드에 함께 올린다.

- `ClipboardSystem::write_text_and_image` 가 한 번의 게시로 두 형식을 올린다. arboard 의 setter 는 부를 때마다 이전 형식을 지우므로 쓰지 않고, Explorer 파일 클립보드와 같은 플랫폼 소유자(`src/clipboard/files.rs::write_text_and_image`)를 쓴다.

| OS | 올리는 형식 |
|---|---|
| Linux (X11·XWayland) | 한 CLIPBOARD 소유자가 `image/png`(저장 파일과 같은 바이트), `UTF8_STRING`, `text/plain;charset=utf-8` 를 함께 제공한다. 한 요청보다 큰 PNG는 INCR로 나눠 내준다. |
| Linux (네이티브 Wayland) | 이벤트 루프가 경로 텍스트와 `image/png`를 함께 제공한다. [데이터 장치](../../design/systems/linux-display-backend.md#네이티브-wayland의-데이터-장치) 참조 |
| Windows | 클립보드를 한 번 열어 `CF_UNICODETEXT`, 등록 형식 `PNG`, `CF_DIB`(32비트 BGRA, 아래 행부터)를 올린다 |
| macOS | 일반 pasteboard 를 비운 뒤 `NSPasteboardTypeString` 과 `NSPasteboardTypePNG` 를 올린다(`tasty-platform::pasteboard`) |

- 결과는 `CaptureCopy` 셋 중 하나다. 경로 텍스트와 이미지를 함께 올리면 `TextAndImage`. 디코딩 실패, 함께 게시 실패, 이미지 미지원 어댑터면 경로 텍스트만 다시 써서 `TextOnly`(이미지 실패 사유 포함). 텍스트도 쓰지 못하면 `Failed`. 일부 형식만 남았을 수 있는 실패를 성공으로 보고하지 않으려고 텍스트를 다시 쓴다.
- 터미널 붙여넣기는 텍스트 형식을 먼저 읽으므로(`ClipboardContext::read_paste`) 저장 경로가 들어가고, 이미지 붙여넣기를 받는 앱은 이미지 형식을 읽는다. 원격(mirror) 터미널의 예외는 아래 "mirror 터미널에 붙여넣기"에 있다. Clipboard Viewer 는 열 때 읽는 snapshot 에 Text 와 Image 를 함께 보인다.
- 클립보드 소유는 다른 앱이 복사하거나 Tasty 가 다른 내용을 쓸 때까지 이어진다. Linux 는 그동안 소유 스레드가 PNG 바이트를 들고 있다.

Windows에서는 소유 창이 다른 앱에서 보낸 `WM_DESTROYCLIPBOARD`를 처리할 수 있도록 이벤트 루프에서 클립보드에 쓴다.

### mirror 터미널에 붙여넣기

사용자가 mirror 터미널에 붙여넣을 때 `replace_local_capture_path`가 로컬 클립보드를 확인한다. 텍스트가 이 컴퓨터의 캡처 폴더 바로 아래 파일 경로이고 이미지를 읽을 수 있으면 일반 이미지 붙여넣기와 같은 방식으로 이미지를 업로드하고 원격 경로를 입력한다. 이미지를 읽을 수 없으면 텍스트를 그대로 입력한다. 그 사이 다른 내용을 복사했다면 현재 클립보드 내용을 쓴다.

대기열의 한 장 또는 전체 붙여넣기도 사용자가 실행할 때만 선택한 터미널로 보낸다. 두 경우 모두 원격 클립보드는 변경하지 않는다.

### 결과 안내 (토스트)

단축키 요청의 결과는 **요청한 View** 에만 Window 스코프 토스트로 알린다(`App::toast_screenshot_origin`). 캡처가 사용자 선택을 기다리는 동안 포커스·탭·윈도우가 바뀌어도 대상은 그대로다. 요청한 View 가 닫혔거나 같은 OS 윈도우가 새 View 로 바뀌었으면 다른 윈도우를 대신 고르지 않고 로그만 남긴다. 토스트는 입력 포커스를 가져가지 않는 기존 오버레이다. 경로·실패 사유는 `t_fmt_fit` / `fit_fragment` 로 가운데를 줄여 200자 상한 안에 넣는다.

| 결과 | 종류 | 키 |
|---|---|---|
| 로컬: 경로와 이미지 게시 | Success | `toast.screenshot_copied` |
| 로컬: 경로만 게시(`TextOnly`) | Warning | `toast.screenshot_path_only`(이미지 실패 사유) |
| 로컬: 저장했지만 클립보드 게시 실패(`Failed`) | Error | `toast.screenshot_copy_failed`(저장 경로) |
| 사용자 취소(`Cancelled`) | Info | `toast.screenshot_cancelled` |
| 파일 없이 끝남(`NoOutput`, 취소일 수 있음) | Info | `toast.screenshot_not_taken` |
| 권한 거절(`PermissionDenied`, macOS) | Warning | `toast.screen_recording_permission_required` |
| 도구 없음(`Unavailable`) · 도구 실패(`Tool`) · 저장 실패(`Storage`) | Error | `toast.screenshot_tool_unavailable` · `toast.screenshot_tool_failed` · `toast.screenshot_save_failed`(사유) |
| 진행 중 캡처가 상한(4개)이라 시작 거절 | Warning | `toast.screenshot_busy` |
| 캡처 스레드를 만들지 못함 | Error | `toast.screenshot_start_failed`(사유) |
| 앱 종료 중이라 시작 거절 | 없음 | — |

CLI `tasty screenshot`과 IPC `ui.screenshot`, `clipboard.set_text`는 별도 요청이며 이 안내를 띄우지 않는다.

`NoOutput` 을 Info 로 알리는 이유: gnome-screenshot 처럼 Esc 취소도 정상 종료·파일 없음으로 끝나는 도구가 있어 실패로 단정할 수 없지만, 아무 안내가 없으면 도구가 조용히 실패한 경우를 사용자가 알 수 없다.

## 인터페이스

- **사용자 트리거**: `screenshot_to_clipboard` 키바인딩(`KeybindingSettings`, 기본 `ctrl+alt+s`, 전 프리셋 동일값). Settings → Keybindings → Clipboard 탭에서 편집.

## Acceptance Criteria

- 로컬 또는 mirror 워크스페이스에서 단건 캡처를 완료하면 로컬 클립보드에 PNG 이미지와 로컬 저장 경로가 함께 올라간다. 원격으로 전송하는 프레임은 없다.
- 같은 조건에서 연속 캡처를 완료하면 선택 순서대로 로컬 대기열에 추가되고 클립보드는 바뀌지 않는다.
- mirror 터미널에 붙여넣으면 그때 이미지를 업로드하고 원격 경로를 입력한다.
- Given 저장 PNG 를 디코딩하지 못하거나 이미지 게시가 실패 When 캡처를 게시 Then 경로 텍스트만 올라가고 결과는 경로만 복사한 부분 성공이다.
- Given 캡처가 사용자에 의해 취소됨(Esc 등) Then 로컬/원격 어느 클립보드도 바뀌지 않는다.
- Given Linux 에서 첫 캡처 도구가 비정상 종료하고 다음 후보가 설치됨 When 캡처 트리거 Then 다음 후보를 실행하고 그 결과를 사용한다. 모든 후보가 실패하면 결과는 취소가 아니라 도구 실패다.
- Given 캡처 도구가 정상 종료했지만 파일을 남기지 않음 When 캡처 트리거 Then 다음 후보를 실행하지 않고 어느 클립보드도 바꾸지 않으며, 결과는 사용자 취소가 아니라 출력 없음으로 분류된다.
- Given 캡처 도구가 잘린 PNG 를 남김 When 캡처 트리거 Then 그 파일을 지우고 다음 후보를 시도한다.
- Given macOS 에서 화면 기록 권한이 미승인 When 캡처 트리거 Then 취소와 구분되는 권한 안내 토스트가 뜬다(클립보드는 바뀌지 않는다).
- Given 로컬 캡처가 경로와 이미지를 함께 게시 When 결과를 처리 Then 요청한 윈도우에 성공 토스트가 한 번 뜬다. 경로만 게시했으면 성공이 아니라 경고 토스트다.
- Given 캡처 도구가 없거나 실패하거나 저장에 실패 When 캡처 트리거 Then 요청한 윈도우에 사유가 담긴 오류 토스트가 뜨고, 확인된 사용자 취소에는 정보 토스트가 뜬다.
- Given 캡처를 기다리는 동안 다른 윈도우로 포커스를 옮김 When 결과가 도착 Then 토스트는 요청한 윈도우에 뜬다. 요청한 윈도우가 닫혔으면 어느 윈도우에도 뜨지 않는다.

## 구현

- 캡처: `crates/tasty-platform/src/screen_capture.rs`(`capture_interactive`, 플랫폼별 `capture_to_path`, `validate_png`, Linux 후보 실행 `linux::run_candidates`).
- 요청 처리와 결과 전달은 `src/app/screenshot/screenshot_capture/commands.rs`와 `src/app/screenshot/screenshot_capture.rs`가 담당한다.
- mirror 터미널의 이미지 붙여넣기는 `src/view/main/pointer/clipboard.rs`에서, 대기열 붙여넣기는 `src/app/screenshot/screenshot_queue/run.rs`와 `src/app/screenshot/screenshot_queue/remote.rs`에서 처리한다.
- 키바인딩: `crates/tasty-settings/src/keybindings.rs`(`screenshot_to_clipboard` 필드 + `default_screenshot_to_clipboard`), `presets.rs`(4 프리셋 공통값), `crud.rs`(`GENERAL_BINDING_FIELDS`/`get_bindings(_mut)`), 매치는 `src/adapters/ui/input/shortcuts/keybinding.rs`(`match_capture_bindings`). Settings UI: `src/view/settings/ui/keybindings_tab.rs`(Clipboard 서브탭).
- 클립보드 게시: `src/ports/clipboard.rs`(`ClipboardImage`, `CaptureCopy`, `publish_text_with_image`), `src/clipboard/capture_image.rs`(`decode_png`), `src/clipboard/files.rs`(`write_text_and_image`)와 `files/x11.rs`·`files/windows.rs`·`files/format.rs`(`dib`, `unicode_text`), `crates/tasty-platform/src/pasteboard.rs`(macOS), `src/adapters/production/arboard_clip.rs`.
