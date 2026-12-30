# 클립보드 (Clipboard)

- **Status**: Implemented
- **주체**: 로컬 사용자 (복사/붙여넣기는 사용자 행동)
- **설계**: [호스트 호출 계약](../../dev-guide/plugin-permissions.md) (뷰어의 plugin 직접-read 모델)
- **코드**: 시스템 클립보드 `arboard`(네이티브 Wayland는 `src/clipboard/terminal.rs`); 텍스트 복사의 공통 경로 = `src/clipboard/copy.rs`; 복사/붙여넣기/선택 = `src/view/main/`
- **화면**: 현재 클립보드 뷰어는 [clipboard-viewer plugin](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/clipboard-viewer/index.md)

## 목적

터미널 텍스트의 **복사/붙여넣기/선택**, OSC 52 클립보드 설정. 복사/붙여넣기는 사용자 행동이라 토스트로 피드백하고, 에이전트(IPC) 경로는 사용자 시각 상태를 건드리지 않는다. OSC 52 쓰기는 토스트를 낸다 — 보이지 않는 클립보드 쓰기를 사용자에게 보이게 하는 목적이다(PTY 출력이라 origin 을 가를 수 없어 에이전트가 셸에 찍게 해도 뜬다 — [toast](../../design/systems/toast.md) 트리거 정책의 알려진 예외).

현재 클립보드 내용만 [clipboard-viewer plugin](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/clipboard-viewer/index.md)이
읽기 전용으로 보여준다. 클립보드를 주기적으로 수집하거나 과거 내용을 저장하지 않는다.

## 내부 동작

### 복사 / 붙여넣기 — KeybindingSettings 경유

`copy`/`paste` 바인딩 목록 중 하나와 매칭되면 동작(다중 바인딩). 기본값(tasty 프리셋)은 OS 와 무관하게 세 조합을 모두 묶는다(`ctrl+c`·`alt+c`·`ctrl+shift+c`, paste 동형). OS 별 조합은 Mac/Windows/Linux 프리셋을 고를 때의 값이다. 바인딩 편집은 [keybindings](../keybindings/index.md). 위치 기반 매핑은 [key-mapping](../../design/policies/key-mapping.md).

host egui 입력칸(메인 창 팝업·모달·HTML 주소 띠·탐색기 주소와 이름 입력, 설정·설정 마법사·Preset·Plugins·종료 확인 창, 셸 경로 설정·부팅 오류·홈 사용 중 화면)에서 `copy`·`cut`·`paste` 바인딩은 egui-winit보다 먼저 판정한다. 편집이 실제로 일어났을 때만 키를 소비하고, 실행할 수 없으면(선택 없음, 빈 클립보드, 읽기 전용·비밀번호 입력칸) 원래 키를 그대로 넘긴다. 원칙과 계약의 정본은 [편집 키 판정](../../design/policies/key-mapping.md#편집-키-판정)이다.

- **소프트 랩 인지 복사**: 셸이 너비에 맞춰 자동 줄바꿈한 라인은 복사 시 한 줄로 합쳐지고, 진짜 hard newline 은 보존.
- **붙여넣기**: bracketed paste(DECSET 2004) 지원. 텍스트 없고 이미지가 있으면 PNG 로 저장 후 경로를 붙여넣기(AI 에이전트가 이미지 참조 가능). 로컬 이미지는 요청마다 별도 임시 디렉터리에 저장해 같은 파일명의 붙여넣기가 서로 덮어쓰지 않는다. 받는 셸이 나중에 읽을 수 있도록 경로를 입력한 파일은 임시 디렉터리 정리 시점까지 유지한다. 아래 "로컬 이미지 붙여넣기 저장" 절의 규칙을 따른다.
- **Paste 후 Ctrl+C 보호(500ms)**: paste 직후 500ms 내 Ctrl+C 는 무시(SIGINT·복사 안 함) — Ctrl+V 옆 키 오타로 입력을 날리는 사고 방지, 무시 시 토스트. 동작하지 않은 키를 넘기는 원칙의 예외로 키를 소비한다([터미널·탐색기 단축키](../../design/policies/key-mapping.md#터미널탐색기-단축키)).
- **동작하지 않은 키는 넘긴다**: 복사·붙여넣기 단축키가 복사하거나 붙여넣지 못했음을 그 자리에서 알면 원래 키를 다음 처리로 넘긴다. 대상이 터미널이면 터미널 입력이 된다. 선택이 없는 Ctrl+C는 토스트 없이, 클립보드 쓰기에 실패한 Ctrl+C는 실패 토스트 뒤 SIGINT가 되고, 빈 클립보드의 Ctrl+V는 0x16이 된다. X11·XWayland와 네이티브 Wayland에서 터미널이 클립보드를 비동기로 읽으면 붙여넣기 키와 뒤따르는 입력을 보류한다. 빈 값·읽기 실패·3초 시간 초과 때 원래 키를 한 번 넘긴 뒤 대기 중인 입력을 순서대로 처리한다. 다른 요청으로 교체되거나 창 포커스·대상 터미널·세대가 달라지면 원래 키는 버린다. 같은 키를 `copy`와 `paste`에 묶었으면 복사만 판정하고, 복사가 아무것도 하지 않아도 붙여넣기로 넘어가지 않는다. 액션별 기준은 [터미널·탐색기 단축키](../../design/policies/key-mapping.md#터미널탐색기-단축키).

### 접근 실패와 피드백

호스트 클립보드는 초기화 실패를 보관하고 읽기를 `Result<Option<T>, ClipboardError>`,
쓰기를 `Result`로 전달한다. 해당 형식이 없는 경우만 `None`이며 접근 실패와 구분한다.
선택·줄바꿈 없는 복사·vi register·링크·경로·서피스 ID 복사는 쓰기 성공 뒤에만 복사
토스트를 표시한다. 실패는 기존 Info(접근 불가·미지원) 또는 Error(전송 실패) 토스트로
알린다. 복사 단축키는 쓰기에 실패하면 실패 토스트를 띄운 뒤 원래 키를 터미널로 넘긴다(Ctrl+C면
SIGINT). 넘긴 키가 터미널에 전송되면 다른 입력 키처럼 마우스 선택이 해제되고, 포커스는 그대로다.
vi 복사는 쓰기에 실패하면 모드와 그 선택을 유지한다.

### 텍스트 복사의 공통 경로

호스트의 텍스트 복사는 모두 `src/clipboard/copy.rs`의 공통 함수를 거친다. 이 함수는 그 창의
`TerminalClipboard`로 쓰고 결과를 그 창의 토스트로 보인다. 쓰기 백엔드는 `TerminalClipboard`가
고른다. 네이티브 Wayland로 뜬 창은 그 창의 Wayland 선택, 그 밖(X11·XWayland·macOS·Windows)은
arboard다. 성공하면 호출한 쪽이 고른 성공 알림(`CopyToast`)을, 실패하면 위의 접근 불가·실패 토스트를
한 장 띄운다. 사용자의 복사·잘라내기·경로 복사는 Success, OSC 52 쓰기는 Info다([토스트 종류](../../design/systems/toast.md#시각--레이아웃)).

- **터미널**: 선택 복사, vi register, 링크·경로·서피스 ID 복사, 복사 단축키.
- **egui 위젯**: 입력칸의 Ctrl+C·Ctrl+X, 선택 가능한 label의 복사, 복사 버튼(`ctx.copy_text`)이
  만드는 egui 복사 출력은 egui-winit이 쓰지 않는다. `GpuState`가 출력에서 꺼내 두고 그 창이
  렌더 뒤에 공통 함수로 넘긴다. 토스트는 창 범위의 `toast.copied`다. 편집 가능한 입력칸에서 잘라내기가
  그 글자를 실제로 지웠을 때만 `toast.cut`("Text cut")이다. egui 출력은 복사와 잘라내기를 구별하지 않으므로
  그 패스의 입력과 출력으로 정한다(조건의 정본은 `src/gfx/gpu/text_selection.rs`의 `hold_copied_text`와 그
  시험). 선택 가능한 label·읽기 전용 입력칸의 잘라내기는 글자를 지우지 않으므로, 판정할 수 없는 경우와 함께
  `toast.copied`다. 메인 창, 설정·설정 마법사·Preset·Plugins·종료 확인
  창, 셸 경로 설정 화면, 부팅 오류 화면, 홈 사용 중 화면(App 생성 실패 화면 포함)이 모두 이렇게
  동작한다. 메인 창 밖의 창과 화면은 각자 `TerminalClipboard`와 토스트 스택을 가진다. 토스트
  수명은 설정의 토스트 표시 시간이고, 설정 snapshot이 없으면 기본 수명(2000ms)이다.
- **플러그인 팝업 입력칸**: egui-mesh 플러그인 팝업이 복사·잘라내기로 낸 텍스트는 플러그인이
  호스트에 알리고 App이 같은 공통 함수로 쓴다. 토스트는 창 범위이고, 회신으로 실행이 확인된 잘라내기는 `toast.cut`,
  그 밖에는 `toast.copied`다. 아래 [플러그인 팝업 입력칸](#플러그인-팝업-입력칸의-붙여넣기복사잘라내기) 절.
- **홈 사용 중 화면**: App 밖의 독립 이벤트 루프라 그 루프가 egui repaint 요청을 받아 토스트
  페이드를 돌리고, 네이티브 Wayland 선택의 큐도 직접 돌린다. 그래서 입력이 없어도 토스트가
  사라지고, 이 화면에서 복사한 글자를 다른 앱에서 붙여넣을 수 있다. 이 화면의 붙여넣기는 Wayland 선택을 읽지
  않는다(egui-winit 그대로라 네이티브 Wayland에서는 다른 앱의 글자를 받지 못한다).
- **복사가 생기지 않는 화면**: 부팅·종료 로딩 화면은 키 입력을 egui에 넘기지 않고 글자를
  painter로 그려 고를 것이 없어 복사가 생기지 않는다. 토스트 스택도 두지 않는다. egui 출력의 복사를
  꺼내 두는 구조는 같아서, 복사가 생겼다면 같은 `GpuState`로 이어서 뜨는 부팅 오류 화면이 그
  글자를 꺼내 쓴다. 이 화면에 고를 수 있는 위젯을 넣으면 다른 화면처럼 토스트 스택을 두고 공통
  함수로 넘긴다.

공통 함수를 거치지 않는 쓰기는 아래뿐이다. `crates/tasty-doc-guards/src/source_guards/clipboard_write_has_one_door.rs`가
쓰기 호출 형태마다 허용한 구현 함수 밖의 호출을 막는다. 형태에는 상위 API(arboard,
`TerminalClipboard`, egui-winit 출력 처리, Core 포트)와 프로토콜 쓰기(Wayland `set_selection`, X11
`set_selection_owner`, macOS pasteboard, Windows `SetClipboardData`), 허용한 구현의 진입
함수(Wayland `copy_selection_text`, 캡처 게시 `write_text_and_image`·`publish_text_with_image`)가
들어 있다. 형태로 넣은 이 세 진입 함수는 지금 부르는 함수에서만 허용하므로 새 호출처가 생기면
걸린다. egui 이미지
복사(`OutputCommand::CopyImage`, `copy_image`)는 egui-winit이 직접 쓰므로 예외 없이 막는다. egui
복사를 egui-winit 클립보드에 넘기는 것(`copy_with_egui_winit`, 꺼내기 함수 밖의
`handle_platform_output`)도 예외 없이 막는다. egui 복사를 창 상태에서 꺼내는 `take_egui_copy`는
공통 함수 `copy_egui_text` 안에서만 허용한다. 화면 배선이 꺼내기만 하고 쓰지 않으면 복사가 토스트
없이 사라지기 때문이다. 같은
파일이라도 허용하지 않은 함수에 새로 쓰면 걸리고, 한 줄에 쓰기가 여럿이면 자리마다 따로 판정한다.
파일 전체를 허용하는 곳은 클립보드가 아닌 같은
이름의 메서드를 쓰는 글꼴 크레이트와 갤러리뿐이다. 줄 단위로 찾으므로 여러 줄로 나눈 호출과
이름을 바꾼 호출, 수신자 이름에 `clipboard`가 없는 Core 포트 쓰기는 찾지 못한다. 허용한 함수 안에
더한 쓰기와 허용한 함수와 이름이 같은 새 함수도 찾지 못한다. 형태로 넣지 않은 하위 함수(X11
`own`, Windows `set`, 파일 클립보드 `Handle::write`)를 새 자리에서 부르는 것도 찾지 못한다.
WebView와 페이지 스크립트는 클립보드 형식을 직접 기록한다. Linux에서는 웹 확장이 포커스된 문서의 범위 선택과 취소되지 않은 copy·cut 이벤트를 확인한다. 잘라내기는 편집 가능한 대상만 인정한다. 같은 WebView에서 GTK 클립보드 소유권 변경과 문서 신호가 250ms 안에 관측되면 해당 surface에 공통 복사·잘라내기 알림을 띄운다. 문서나 포커스가 바뀌면 대기 중인 신호를 버린다.

이 판정은 쓰기 성공의 추정치다. 다른 앱이 동시에 클립보드를 바꾸면 구별할 수 없다. macOS·Windows에서는 페이지 스크립트가 동작할 때 선택 범위와 취소되지 않은 기본 복사·잘라내기 이벤트를 본다. 운영체제의 실제 쓰기 성공까지 보장하지는 않는다.

세 플랫폼 모두 각 프레임의 문서가 시작될 때 Clipboard API의 `write`와 `writeText`가 성공하거나 `execCommand`의 copy·cut이 참을 반환하면 알림을 요청한다. 스크립트 실행 정책은 바꾸지 않는다. 알림 채널은 복사·잘라내기 두 종류만 받아 해당 WebView의 화면에 표시하며 그 내용이나 권한은 전달하지 않는다. 페이지가 같은 신호를 보낼 수 있으므로 알림은 쓰기의 증명으로 쓰지 않는다. 페이지를 떠나면 이전 비동기 완료를 무시하고 새 문서가 확정되면 대기 중인 표시를 비운다.

| 쓰기 | 공통 함수를 거치지 않는 이유 |
|---|---|
| OSC 52 쓰기 | Core 쪽 사건이라 창의 클립보드가 쓰지 않는다. 결과 토스트는 같은 피드백 함수를 쓴다 |
| IPC `clipboard.set_text` | 에이전트 경로는 사용자 시각 상태를 건드리지 않는다. 헤드리스에는 창이 없다 |
| 캡처 경로와 이미지 게시 | 텍스트와 이미지를 한 소유자로 함께 올린다 |
| Explorer 파일 클립보드 | 파일 형식과 텍스트 대체 표현을 함께 올린다 |
| WebView 편집 복사, markdown 코드 복사 버튼 | WebView와 페이지 스크립트가 여러 형식을 직접 쓴다. 문자열로 다시 쓰면 형식을 잃는다 |
| 갤러리 | 별도 개발용 바이너리다 |

붙여넣기 읽기 오류는 한 번 알리고 클립보드 내용을 보내지 않는다. 텍스트 형식이 없을 때만
이미지를 읽으며 빈 텍스트나 빈 클립보드는 아무것도 붙여넣지 않는다. 오류 뒤 bracketed-paste
시작·종료 바이트나 일부 텍스트를 보내지 않는다. 붙여넣기 단축키를 눌렀고 원래 대상이 유지되면 원래 키를 터미널로 넘긴다. mirror 터미널에서 로컬 캡처 경로를 다루는 예외는 [스크린샷을 클립보드로](../remote-screenshot-clipboard/index.md#mirror-터미널에-붙여넣기)에 있다.

X11·XWayland의 터미널 붙여넣기는 별도 스레드에서 텍스트와 이미지를 읽는다. 창마다 한 번에 하나만 읽으며,
읽는 도중 새 요청이 들어오면 가장 최근 요청만 처리한다. 결과가 오기 전에 창이나 터미널의 포커스가 바뀌거나
터미널이 교체되면 결과를 버린다. 실제로 전달된 요청만 입력 활동으로 기록한다.

Linux 호스트가 X11·XWayland로 떴으면 터미널 텍스트와 Explorer 파일 전송은 X11 경로다. 네이티브 Wayland로 떴으면 터미널 텍스트는 아래 data device로 오가고 Explorer 파일은 여전히 X11 경로만 쓴다. Wayland 세션에서 `DISPLAY`의 X 서버에 연결할 수 있으면 Tasty는
X11로 뜨고([백엔드 선택](../../design/systems/linux-display-backend.md)) Wayland 앱과의 왕복은 XWayland가 잇는다. 격리 GNOME 세션에서
GTK 앱·GNOME Files와 양방향으로 확인했고 실제 사용자 세션의 확인을 대신하지는 않는다([측정 한계](../../ai-verification/gnome-session-verification.md#정리와-한계)). 네이티브 Wayland(`DISPLAY`가 없거나
그 X 서버에 연결하지 못함)에서는 터미널 복사·붙여넣기와 egui 입력 위젯이 Tasty의 data device로 외부 앱과
주고받는다. 다른 앱의 선택은 winit 스레드를 막지 않고 읽어 요청한 창이 키보드 포커스를 유지하고 요청 때 포커스였던 surface가 그대로일 때만 넣는다
([데이터 장치](../../design/systems/linux-display-backend.md#네이티브-wayland의-데이터-장치)). 그 장치가 없는 컴포지터에서는
외부 앱과 주고받지 못하고 원인과 해결책을 warning 토스트로 알린다. `DISPLAY`가 없으면(XWayland 없음)
`toast.clipboard_wayland_unsupported`, `DISPLAY`의 X 서버에 연결하지 못해 내려갔으면
`toast.clipboard_wayland_x_failed`다([표시 경로 안내](../../design/systems/linux-display-backend.md#표시-경로-안내)).
장치가 있으면 vi `"*` register(primary selection) 쓰기만 외부 앱에 닿지 않고, 같은 원인 구분으로
`toast.clipboard_primary_wayland_unsupported`·`toast.clipboard_primary_wayland_x_failed`를 보인다.
OSC 52 쓰기·읽기, IPC `clipboard.set_text`, 캡처 게시도 같은 장치를 쓴다. OSC 52 읽기는 다른 앱의 선택을
읽는 동안 기다렸다가 답한다. plugin 자체 클립보드는
별도 경로다. 원격 출처·내부 파일 목록은 [Explorer 파일 작업](../../surfaces/explorer/file-operations.md#os-파일-클립보드)을 따른다.

### 연속 캡처와 대기열 붙여넣기

설정의 단축키 → 클립보드에서 다음 네 명령에 키를 지정한다. 기본 키는 없다. 명령 팔레트에서도 실행할 수 있다.

- 연속 캡처 시작(`screenshot_queue_start`)은 [단건 캡처](../remote-screenshot-clipboard/index.md)와 같은 방식으로 원하는 모니터에서 직접 드래그한다. 선택한 영역의 PNG를 로컬 대기열에 넣은 뒤 다음 선택기를 연다. 매번 현재 화면을 사용한다. Esc나 취소로 끝내도 저장한 항목은 남는다. 장수 알림이 다음 캡처에 나오지 않도록 종료할 때 한 번만 표시한다. 저장 실패, 요청한 창 닫기, 앱 종료 시에는 다음 선택기를 열지 않는다.
- 고정 화면에서 연속 캡처 시작(`screenshot_queue_frozen`)은 시작할 때의 화면을 창에 맞춰 보여 준다. 팝업 바깥을 드래그하면 선택한 부분을 원본 크기로 저장한다. 화면이 바뀌었다면 세션을 끝내고 다시 시작한다. 한 장을 저장할 때마다 선택 순서대로 앱 공용 대기열에 넣고 현재 장수를 알린다. 팝업은 이동할 수 있고, 영역을 고를 때는 숨겨진다. 썸네일을 드래그해 순서를 바꾸고 더블클릭해 원본을 확인한다. Esc나 종료 버튼으로 멈춰도 완료한 항목은 남는다.
- 대기열의 한 장 붙여넣기(`screenshot_queue_paste_one`)는 첫 파일의 사본 경로를 처음 지정한 터미널에 보낸다.
- 전체 붙여넣기(`screenshot_queue_paste_all`)는 앞 경로를 터미널 입력이 수락하면 다음 항목을 보낸다. 처리 중에 같은 명령을 다시 실행해도 중복으로 시작하지 않는다.

고정 화면 미리보기는 macOS에서 화면 기록 권한을 확인하고 주 디스플레이를 사용한다. Windows는 가상 화면 전체를 사용한다. Linux X11은 scrot 또는 ImageMagick import, Wayland는 grim이 필요하다. 화면을 읽을 수 없으면 세션을 시작하지 않는다. 팝업과 선택선은 미리보기 위에만 그린다.

도구 → 스크린샷 대기열에서 위쪽 대기열과 아래쪽 히스토리를 각각 가로로 스크롤한다. 위쪽에서 드래그해 전송 순서를 바꾸거나 히스토리 항목을 원하는 자리에 끌어다 놓아 복원한다. 더블클릭하면 크게 보이고 그림을 클릭하면 목록으로 돌아간다. 항목을 선택해 삭제할 수 있다. 전송 중인 항목은 이동하거나 삭제할 수 없다. 창을 닫아도 다른 창에서 같은 대기열을 계속 사용한다. 앱을 종료하면 대기열과 히스토리가 사라진다.

연속 캡처는 mirror에서도 로컬 대기열에만 저장한다. 일반 붙여넣기와 시스템 클립보드는 그대로 유지한다. 입력이 거절되면 해당 항목과 뒤 항목을 대기열에 보존한다. 전송을 수락한 항목은 [설정의 히스토리 한도](../settings/index.md#숫자-칸)에 따라 보관한다. 원격 미러에서는 서버에 PNG를 올리고 해당 터미널이 경로 입력을 수락한 뒤에만 히스토리로 옮긴다. 수락 확인을 지원하지 않는 서버에는 보내지 않는다. 회신 전에 연결이 끊기거나 30초가 지나면 전송 결과를 알 수 없어 전체 붙여넣기가 멈춘다. 해당 터미널의 입력을 확인한 뒤 필요한 경우 한 장 붙여넣기로 다시 보낸다. [단건 캡처](../remote-screenshot-clipboard/index.md)는 원격 워크스페이스에서도 로컬 클립보드에 이미지와 파일 경로를 복사한다.

### 로컬 이미지 붙여넣기 저장

로컬(비-mirror) 터미널의 이미지 붙여넣기는 PNG 인코딩까지 View 에서 하고, 임시 디렉터리 생성과 파일 쓰기는 App 의 이미지 worker(`src/app/files/image_jobs.rs`)가 한다. GUI 이벤트 루프는 파일 I/O 를 기다리지 않는다. PNG 인코딩은 아직 View 의 호출 스택에서 한다. 네이티브 Wayland 에서 다른 앱의 `image/png` 를 받으면 그 PNG 를 RGBA 로 푸는 디코딩도 winit 스레드의 같은 호출 스택에서 한다. 읽기 상한 64 MiB 는 압축 바이트의 상한이고 디코딩·재인코딩에 드는 CPU 시간의 상한은 아니다.

- **계약**: 붙여넣기 시점의 대상 binding(surface 와 activation·자원 세대), bracketed 여부, 파일 이름, PNG 바이트를 고정한다(`image_jobs::paste::PendingImageSave`). 붙여넣기 뒤 포커스가 바뀌어도 대상은 바뀌지 않는다.
- **상한**: worker 스레드 하나가 접수 순서대로 한 건씩 실행한다. 결과를 회수하지 않은 작업은 최대 8건(`MAX_JOBS`), 메모리에 든 입력 바이트 합은 최대 256 MiB(`MAX_HELD_BYTES`)다. 넘으면 저장하지 않고 요청한 창의 그 터미널 범위에 경고 토스트(`toast.image_paste_busy`)를 띄운다.
- **완료**: App 이 원 대상의 세대와 hard 점유를 다시 확인한 뒤에만 경로를 입력한다. 터미널이 닫혔거나 같은 번호의 새 터미널로 바뀌었거나, 다른 client 가 점유 중이면 입력하지 않는다.
- **큰 이미지**: 대기·실행 중인 작업이 없으면 256 MiB 를 넘는 이미지 한 건도 저장한다. 그 건이 끝날 때까지 다른 요청은 상한에 걸려 거절된다.
- **입력 순서**: 경로는 저장이 끝난 시점에 입력한다. 저장이 끝나기 전에 친 글자는 경로보다 먼저 들어갈 수 있다(mirror 이미지 업로드와 같다). 이미지 붙여넣기 두 건은 접수 순서대로 입력한다. 복원된 터미널에 먼저 보류한 입력이 남아 있으면 경로는 App이 저장 결과를 받은 때를 도착 시점으로 삼아 그 입력 뒤에 서고, 그 뒤에 온 입력은 경로 뒤에 들어간다([입력 순서](../../architecture/index.md)).
- **파일 수명**: 경로를 입력한 파일은 받는 셸이 나중에 읽으므로 남긴다. 입력하지 않은 파일(대상 소멸·교체·점유, engine 소멸, 종료 중 도착한 결과)은 그 자리에서 디렉터리째 지운다.
- **실패**: 디렉터리 생성·쓰기 실패는 경고 로그와 오류 토스트(`toast.image_paste_save_failed`)로 알린다. 요청한 View 가 닫혔으면 안내만 버리고, 저장과 경로 입력은 원 대상 기준으로 그대로 진행한다.
- **종료**: 종료가 시작되면 새 저장을 받지 않고 시작하지 않은 저장은 실행하지 않는다. 종료 기한(5초) 안에 worker 를 회수한다.

### 선택 좌표와 내용 일관성

`SelectionPoint`는 보존 이력의 안정된 행 좌표와 content epoch를 가진다. 선택·word
확장·vi 이동은 표시면의 `TerminalReadView`에서 계산하고 복사는 같은 epoch의 살아
있는 행만 추출한다. 앞쪽 trim으로 삭제된 행이 다른 내용으로 재해석되지 않으며 ED3,
terminal 교체, alternate clear 뒤의 옛 선택은 표시하거나 복사하지 않는다.

IME preedit와 OS 후보창 위치도 같은 epoch·행 좌표를 사용한다. 내용 세대가 바뀌면
기존 조합 anchor와 에코 보정을 폐기한다. IME Commit·단축키 앞 flush·debug Commit은
공통 사용자 전송 경로에서 해당 View를 live로 돌린다. Agent 전송에는 적용하지 않는다.

### 텍스트 선택

마우스 드래그(Normal) / 더블클릭(Word) / 트리플클릭(Line) / vi 복사 모드의 `Ctrl+v`(Block). 선택은 화면↔스크롤백을 넘나들고 전각(CJK) 2셀 폭을 정확히 처리. vi 스타일 키보드 복사 모드(`enter_copy_mode` 액션)는 hjkl 이동·visual 선택·`/`·`?` 검색·`y` 복사를 제공.

#### 복사 모드 진입 결과

`enter_copy_mode`는 단축키와 명령 팔레트에서 실행한다. 요청을 접수하면 결과마다 해당 surface 범위(surface가 없으면 창 범위)의 Info 토스트를 하나 낸다. 진입 이외의 결과는 화면·선택·PTY를 바꾸지 않는다.

| 결과 | 조건 | 토스트 |
|---|---|---|
| 진입 | 포커스된 surface가 terminal이고 대체 화면이 아니다 | `toast.vi_copy_entered` — 이동·선택·복사·종료 키. 복사용 커서는 viewport 맨 위 행의 0열 |
| 이미 활성 | 복사 모드가 이미 켜져 있다 | `toast.vi_copy_already_active` |
| 터미널 없음 | 포커스된 surface가 없거나 terminal이 아니다 | `toast.vi_copy_needs_terminal`. 키를 받는 WebView에서는 카드 영역만 비운다 |
| 대체 화면 | terminal이 alternate screen(DECSET 1049 등)을 쓰고 있다 | `toast.vi_copy_blocked_alt_screen` |

진입 토스트의 키는 복사 모드 키 처리(`crates/tasty-view/src/vi_copy.rs`의 `handle_vi_key`)에 고정된 vi 키이며 `KeybindingSettings`로 바꾸지 않는다. 토스트는 입력을 받지 않으므로 이후 키는 그대로 복사 모드가 처리한다. 대체 화면 판정은 OS 윈도우의 최대화·전체 화면과 무관하다.

모달, 포커스된 팝업, fullscreen stage처럼 단축키 처리보다 먼저 키를 가져가는 입력 격리 상태에서는 요청 자체가 접수되지 않아 토스트도 없다. OS나 IME가 키 이벤트를 앱에 전달하지 않은 경우도 같다.

키를 받는 WebView에는 포커스를 유지하고 [토스트 카드별로 영역을 비운다](../../design/systems/toast.md#native-webview-위의-토스트). 영역을 비울 수 없는 백엔드에서는 카드가 가릴 수 있다.

마우스 선택은 기본적으로 **마우스 트래킹이 꺼진 화면에서만** 동작한다. 앱이 마우스 트래킹(DECSET 1000/1002/1003)을 켜면(vim `:set mouse=a`, htop, Claude Code 등) 마우스 이벤트를 앱에 전달하므로 plain 좌클릭 드래그는 앱으로 보고된다 — 근거: [터미널 (Terminal)](../../surfaces/terminal/index.md).

**트래킹 ON 에서도 `Shift`+좌클릭 드래그로 로컬 텍스트 선택이 가능하다** (xterm/iTerm2 표준 modifier 우회). Shift 여부는 press 시점에 1회만 판정해 release 까지 유지하므로, 드래그 도중 Shift 를 떼도 선택이 깨지지 않는다. `Shift`+더블/트리플클릭은 word/line 선택. 선택 후 복사 단축키로 클립보드에 복사된다. 일반 좌클릭은 계속 앱으로 전달된다 (우클릭 `Shift` 우회는 [터미널 (Terminal)](../../surfaces/terminal/index.md) 의 동일 패턴).

### OSC 52

앱 서비스는 RPC·OSC52 요청 사이에 클립보드 소유자를 유지한다. `clipboard.set_text` 실패는
기존 JSON-RPC `-32000`과 백엔드 사유로만 응답하며 사용자 토스트나 성공 이벤트를 만들지 않는다.

**쓰기(set)**: 터미널 프로그램이 OSC 52 로 시스템 클립보드에 텍스트를 설정할 수 있다(termwiz `SetSelection` → 시스템 클립보드 반영. X11·XWayland 로 뜬 Linux 와 macOS·Windows 는 arboard 소유자, 네이티브 Wayland 로 뜬 Linux 는 이벤트 루프의 data device 소유자다). **쓰기 성공 후에만 성공 토스트를 낸다**(`toast.copied_osc52`, 그 surface 스코프). 네이티브 Wayland 에서 이 성공은 `set_selection` 요청을 보낸 시점이다. 창이 키보드 포커스를 잃은 뒤의 쓰기는 컴포지터가 거절해도 Tasty 는 알 수 없다([Core 쪽 쓰기](../../design/systems/linux-display-backend.md#네이티브-wayland의-데이터-장치)). 실패는 접근 불가·실패 토스트로 알리며 결과 이벤트는 원 터미널 generation에 묶인다 — 보이지 않는 클립보드 쓰기를 사용자에게 보이게 하는 목적이다. 같은 surface 에서 500 ms 안에 반복된 쓰기는 토스트 coalesce 로 한 장에 합쳐진다.

**attach 중인 터미널**: 터미널 효과를 맡겠다고 선언한 GUI attach client 의 연결로 출력이 넘어가는 동안에는 그 출력의 OSC 52 쓰기를 client 가 자기 클립보드에 쓰고 위 성공·실패 토스트를 client 쪽에 낸다. 서버는 자기 클립보드에 쓰지 않고 토스트도 내지 않는다. CLI attach(`tasty attach`, `--raw` 포함)는 선언하지 않으므로 서버가 처리한다. 서버 사용자의 직접 선택 복사·IPC `clipboard.set_text`·스크린샷 게시는 이 구분과 무관하게 서버 클립보드를 쓴다. 쓰기를 받는 동안의 진행 표시와 실패 안내는 [원격 attach](../remote-attach/index.md#조작-접수와-응답-대기)에, 어느 쪽이 처리하는지의 정확한 조건은 [attach 동작](../../dev-guide/attach-behavior.md#raw-출력-효과의-처리자)의 정본 표에 있다.

**읽기(query)**: `OSC 52 ; c ; ? ST` 클립보드 읽기 질의는 설정 토글 `general.allow_clipboard_read`(기본 **off**)로 게이트된다. off 면 **무응답**(1바이트도 내보내지 않음) — 터미널 안의 임의 프로그램(원격/SSH 프로세스 포함)이 로컬 클립보드(비밀번호·토큰)를 조용히 탈취하는 것을 차단한다(xterm/iTerm 계열 정책). on 이면 시스템 클립보드를 base64 로 인코딩해 `OSC 52 ; c ; <base64> BEL` 로 회신. 네이티브 Wayland 에서 다른 앱의 선택은 비차단으로 읽은 뒤 같은 터미널 세대이고 설정이 그대로 켜져 있을 때만 회신한다([데이터 장치](../../design/systems/linux-display-backend.md#네이티브-wayland의-데이터-장치)). 경로: 터미널 크레이트가 `TerminalEventKind::ClipboardQuery` 이벤트만 발생(설정과 클립보드 접근은 호스트가 담당) → host(`drain_terminal_events` → `handle_clipboard_query`)가 게이트·읽기·인코딩 후 질의한 터미널 세대에만 `send_response_for` 로 보낸다. 설정 UI 는 Terminal › TUI 섹션의 토글이고, 위험은 라벨 뒤 경고 도움말이 알린다. 토스트 없음.

같은 조건으로 출력이 client 에 넘어가는 터미널의 읽기 질의에는 서버가 읽지도 답하지도 않는다. client 가 자기 `allow_clipboard_read`(기본 off)와 자기 클립보드로 판정해 원격 프로그램에 답하고, 거절·읽기 실패는 무응답이다. 서버 설정과 서버 클립보드는 쓰지 않는다. 연결이 바뀌거나 손실로 재동기화한 뒤 늦게 끝난 읽기는 답하지 않는다. 조건은 [attach 동작](../../dev-guide/attach-behavior.md#raw-출력-효과의-처리자)의 정본 표에 있다.

### egui-mesh plugin 의 텍스트 선택 복사 (`egui_copy` capability)

`egui_copy` 는 폐기 예정이다. 회신을 약속한 plugin 의 surface 에는 효과가 없다(아래 surface 입력칸 절의 판정이 먼저 받는다). host 가 아니라 plugin 자신의 egui `Context` 로 텍스트를 그리는 kind(`rendering = "egui-mesh"`)는, 회신을 약속하지 않은 plugin 이 매니페스트에서 `egui_copy = true` 를 선언하면 copy 단축키(위 `KeybindingSettings` 바인딩)가 그 surface 에 `Copy` wire 이벤트로 forward된다(`src/adapters/ui/input/shortcuts/copy_paste.rs` → `src/view/main/egui_mesh.rs`). host 자신의 top-level egui `Context` 는 plugin 위젯을 갖고 있지 않으므로 대상이 될 수 없다 — 반드시 포커스된 egui-mesh surface 자신에게 보내야 한다.

plugin 쪽(`tasty-plugin-sdk`)은 이 wire 이벤트를 `egui::Event::Copy` 로 매핑해 자기 `Context::run` 에 흘린다. selectable label/`TextEdit` 등 egui 내장 선택-복사 로직이 텍스트를 만들면 SDK 의 `paint`·`repaint_last` 가 그 값을 `CopyText` 알림으로 host 에 보내고, host 는 plugin id 와 함께 일회성 큐에 담는다([egui-mesh 채널](../../dev-guide/egui-mesh-channel.md)). 네이티브 Wayland 에서는 selection 을 Tasty 프로세스가 소유하므로 plugin 이 직접 쓰지 않는다. App 은 pump 직후 이 큐를 한 번에 꺼낸다. 팝업 결과는 아래 팝업 입력칸 절대로, surface 결과는 아래 surface 입력칸 절대로 쓴다. 메커니즘 자체는 host 코드([`src/view/main/egui_mesh.rs`](../../../src/view/main/egui_mesh.rs) 등)에 남아 있으나, `markdown` 이 webview 로 전환된 뒤([WebView 호스트 계약](../../design/systems/webview.md)) 현재 이를 선언하는 번들 plugin 은 없다 — webview surface 는 native WebView 가 Ctrl+C 를 자체 처리하므로 이 wire 이벤트 자체가 불필요하다.

### egui-mesh plugin 의 붙여넣기 (`egui_paste` capability)

매니페스트에서 `egui_paste = true` 를 선언한 kind 에 포커스가 있고 그 plugin 이 편집 결과 회신을 약속하지 않았으면, paste 단축키(위 `KeybindingSettings` 바인딩)와 팔레트의 붙여넣기는 터미널로 가지 않고 그 surface 에 `Paste` wire 이벤트로 전달된다(`src/adapters/ui/input/shortcuts/copy_paste.rs` `run_paste_on` → `src/view/main/egui_mesh.rs`). 이벤트에는 클립보드 내용이 없다. plugin 이 이 이벤트를 보고 필요한 형식을 **자기 프로세스에서 직접** 읽는다(위 복사와 같은 docs/dev-guide/plugin-permissions.md 근거). 현재 이 capability 를 선언하는 번들 plugin 은 image 이며, image 는 회신을 약속하므로 이 이벤트 대신 편집 요청을 받는다([surface 입력칸](#egui-mesh-surface-입력칸의-붙여넣기복사잘라내기)).

### egui-mesh plugin 의 편집 결과 회신

plugin 이 hello 에 `edit_outcome`을 알리면 호스트는 복사·잘라내기·붙여넣기 요청에 id 를 붙여 보내고, plugin 은 요청마다
실행 여부(`acted`·`not_acted`·`unknown`)와 복사 글자를 한 메시지로 회신한다. 호스트는 그 회신으로 원래 키의 소비·재생을
정하고, 소비한 편집의 복사 글자는 그 창의 복사 문으로 쓴다([편집 키 판정 — 플러그인 입력칸](../../design/policies/key-mapping.md#플러그인-입력칸)).
SDK 는 입력칸 어댑터 `EditField`로 잘라내기·붙여넣기 결과를 정한다([플러그인 개발 — 편집 결과 회신](../../dev-guide/plugin-development.md#편집-결과-회신)).
번들 plugin 중에서는 image 가 알린다. 요청은 플러그인 팝업 입력칸과 egui-mesh surface 입력칸에 보낸다(아래 두 절).

### 플러그인 팝업 입력칸의 붙여넣기·복사·잘라내기

egui-mesh 플러그인 팝업(markdown 파일 열기의 경로 입력칸 등)이 키를 받는 동안의 붙여넣기·복사·잘라내기 키는 [편집 키 판정](../../design/policies/key-mapping.md#편집-키-판정) 원칙을 따른다. 사용자 단축키 설정(`KeybindingSettings` 의 `copy`·`cut`·`paste`)에 바인딩한 키는 동작할 수 있으면 동작하고 Tasty 가 소비한다. 바인딩하지 않았거나 동작하지 못한 키는 원래 키 그대로 egui-winit 에 넘긴다.

- **키를 받는 팝업**: 창의 포커스 노드인 팝업 하나다. 닫혔거나 범위가 숨은 팝업은 받지 않는다. 플러그인 팝업 렌더가 키를 전달할 팝업을 고를 때와 창의 키 처리가 편집 키를 판정할 때 같은 판정(`MainViewState::popup_key_owner`)을 쓴다. 사용자가 연 plugin 팝업은 열릴 때 포커스 노드가 되므로 첫 렌더 전의 키도 그 팝업이 받는다. `keyboard: none` 으로 선언한 팝업은 포커스 노드가 되지 않아 키를 받지 않고, 키는 원래 포커스로 간다. host 팝업이 포커스 노드면 host egui 입력칸의 판정이 적용된다.
- **바인딩한 키**: 판정은 egui-winit 보다 먼저 한 번 한다(`src/view/main/keys/plugin_popup_keys.rs`). 호스트는 팝업 안 입력칸의 선택을 모르므로 미리 소비하지 않는다. 한 키가 여러 바인딩에 겹치면 복사, 잘라내기, 붙여넣기 순으로 하나만 고른다.
  - 붙여넣기인데 그 창의 클립보드에 글자가 없으면 할 수 없음을 알아 원래 키를 넘긴다. 선택 읽기 오류도 경고 로그를 남기고 원래 키를 넘긴다.
  - 네이티브 Wayland 에서 다른 앱의 선택을 읽는 중이면, 회신을 약속한 플러그인의 팝업은 원래 키를 붙잡고 읽기를 기다린다. 글자가 오면 `paste_text` 요청을 보내 회신으로 소비·재생을 정하고, 비었거나 실패하거나 3.5초 안에 끝나지 않으면 원래 키를 넘긴다. 기다리는 동안 그 창의 키는 줄을 서고, 팝업이 닫히거나 키를 잃거나 포인터를 누르거나 창이 포커스를 잃으면 원래 키 없이 끝난다. 약속하지 않은 플러그인의 팝업은 기다리지 않고 원래 키를 넘긴다(egui-winit 기본 붙여넣기 키면 egui-winit 경로가 다시 읽어 붙여넣는다). 정본은 [플러그인 입력칸](../../design/policies/key-mapping.md#플러그인-입력칸)이다.
  - 그 밖에는 원래 키를 App 에 맡긴다. 팝업의 플러그인이 회신을 약속했으면(hello 의 `edit_outcome`) 요청 id 를 붙인 편집 요청(복사·잘라내기, 붙여넣기는 클립보드 글자를 실은 `paste_text`)을 그 팝업에 보내고 원래 키를 붙잡는다. 회신으로 소비·재생을 정한다([플러그인 입력칸](../../design/policies/key-mapping.md#플러그인-입력칸)). 약속하지 않았으면 원래 키를 그대로 넘긴다. 팝업을 여는 번들 플러그인은 지금 모두 약속하지 않으므로 그 팝업에서는 바인딩한 키도 넘긴 키처럼 동작한다.
- **넘긴 키와 바인딩하지 않은 키**: egui-winit 기본 처리로 간다. OS 기본 편집 키(Ctrl·⌘+C·X·V, Windows Shift+Insert·Ctrl+Insert·Shift+Delete 등)는 egui-winit 이 `Cut`·`Copy`·`Paste(클립보드 텍스트)` 로 바꿔 팝업에 간다. 그 밖의 키는 글자 입력 등 원래 효과를 낸다(예: 약속하지 않은 플러그인의 팝업에서 `paste` 에 묶은 Alt+V 는 `v` 를 입력한다). 바인딩에서 Ctrl+V 를 지워도 egui-winit 기본 붙여넣기로 붙여넣어진다. host egui 입력칸, HTML 주소 띠와 같다.
- **전달**: 키를 받는 팝업에만 보낸다([egui-mesh 채널](../../dev-guide/egui-mesh-channel.md)). egui 의 `Paste(text)`(빈 값 제외)·`Copy`·`Cut` 은 `PasteText`·`Copy`·`Cut` 으로, 편집 요청은 `EditRequest` 로 간다. 플러그인 SDK 가 egui `Paste`·`Copy`·`Cut` 으로 바꿔 `TextEdit` 이 처리한다.
- **복사 결과**: 편집 요청의 회신에 실린 복사 글자는 키를 보낸 창의 공통 복사 함수가 쓴다. 요청 없이 보낸 `Copy`·`Cut` 의 결과(`CopyText`)는 App 이 pump 직후 꺼낸다. 그 팝업에 복사·잘라내기를 가장 최근에 보낸 창이 받고, 결과를 보낸 플러그인이 지금 열린 그 팝업의 주인일 때만 그 창의 공통 복사 함수로 쓴다. 보낸 창이 없거나 팝업이 닫혔거나 주인이 다르면 쓰지 않고 debug 로그만 남긴다. 클립보드 쓰기가 성공하면 실행이 확인된 잘라내기는 `toast.cut`, 복사와 결과가 불확실한 편집 및 `CopyText`는 `toast.copied`를 표시한다. 쓰기가 실패하면 실패 알림만 보인다. 팝업은 창에, 일반 입력칸과 원격 미러는 해당 surface에 한 장을 띄운다.
- **대상 팝업이 닫히거나 키를 잃음**: 회신을 기다리는 중에 팝업이 닫히거나 다른 팝업(host 팝업 포함)이 그 창의 키를 받게 되면 보류를 바로 끝낸다. 실행 여부를 모르므로 원래 키는 재생하지 않고 복사 글자도 쓰지 않으며, 그 뒤에 줄 선 입력은 바로 처리한다. 같은 때 도착한 회신은 버린다.
- **네이티브 Wayland 의 늦은 붙여넣기**: egui-winit 기본 붙여넣기 키가 읽기 시작한 다른 앱의 선택은 나중에 도착한다. 요청할 때 키를 받던 plugin 팝업을 대상으로 기록하고, 도착했을 때 다른 팝업이나 host 위젯이 키를 받고 있으면 버린다. 호스트는 팝업 안의 어느 입력칸에 포커스가 있는지 볼 수 없으므로, 기다리는 동안 그 팝업에 포인터 누름·Tab·화살표·Escape 가 전달되면 기다리던 붙여넣기와 읽는 중인 요청을 버린다. 같은 프레임에 클릭한 뒤 붙여넣기 키를 누르면 그 붙여넣기도 버려진다.

### egui-mesh surface 입력칸의 붙여넣기·복사·잘라내기

egui-mesh 플러그인 surface 가 키를 받는 동안의 편집 키도 [편집 키 판정](../../design/policies/key-mapping.md#편집-키-판정) 원칙을 따른다. 판정은 팝업 판정 다음, 호스트 입력칸 판정 앞에서 한 번 한다(`src/view/main/keys/plugin_surface_keys.rs`). 호스트 팝업·모달·무대가 키를 받는 동안은 판정하지 않는다.

- **회신을 약속한 플러그인의 surface**: 팝업과 같다. 빈 클립보드의 붙여넣기는 원래 키를 넘기고(플러그인에 `Key`로 간다), 그 밖에는 요청 id 를 붙인 편집 요청을 그 surface 의 다음 입력에 보내고 원래 키를 붙잡는다. 회신으로 소비·재생을 정한다. 예를 들어 선택이 없는 입력칸에서 Alt+C 에 묶은 복사는 `not_acted`로 끝나 원래 키가 재생되고 `c`가 입력된다. 예외로 `egui_paste` kind 의 surface 는 클립보드에 글자가 없어도 플러그인이 이미지 같은 다른 형식을 붙일 수 있으므로, 내용 없는 형식 붙여넣기 요청(`paste`)을 보내고 원래 키를 붙잡는다. 붙일 형식이 없으면 플러그인이 `not_acted`로 회신해 원래 키가 재생된다. 글자가 있으면 글자 붙여넣기 요청(`paste_text`) 하나만 보낸다. 네이티브 Wayland 에서 다른 앱의 선택을 읽는 중이면 팝업과 같이 원래 키를 붙잡고 기다린다. 글자 없이 끝나면 `egui_paste` kind 의 surface 는 형식 붙여넣기 요청을 보내고, 그 밖의 surface 는 원래 키를 넘긴다.
- **회신을 약속하지 않은 플러그인의 surface**: 판정하지 않는다. 바인딩한 키는 기존 단축키 경로로 가서 `egui_copy` kind 에는 `Copy`, `egui_paste` kind 에는 `Paste` 를 보낸다(위 두 절).
- **원격 mesh**에서 편집 결과를 회신하는 플러그인은 요청한 창으로만 복사한 글자를 보낸다. 붙여넣기는 해당 창에서 읽은 글자를 사용한다. 형식 붙여넣기와 편집 회신 미지원 조합은 원래 키를 넘긴다.
- **명령 팔레트**: 포커스 surface 가 회신을 약속한 플러그인의 로컬 surface 이면 팔레트의 복사·잘라내기·붙여넣기는 그 플러그인에 편집 요청을 보낸다. 빈 클립보드의 붙여넣기는 `egui_paste` kind 의 surface 에는 형식 붙여넣기 요청으로 보내고, 그 밖의 surface 에는 보내지 않고 끝나며 어느 쪽이든 터미널로 가지 않는다. 붙잡을 키가 없으므로 회신의 복사 글자만 쓴다. 네이티브 Wayland 에서 다른 앱의 선택을 읽는 중이면 그 창의 입력을 줄 세우고 읽기를 기다린 뒤 보낸다.
- **복사 결과**: 편집 요청 회신의 복사 글자는 요청을 보낸 창의 공통 복사 함수가 쓴다. 요청 없이 플러그인이 보낸 `CopyText` 는 App 이 pump 직후 꺼내, 결과를 보낸 플러그인이 그 surface 를 직전 렌더에 그렸고 지금도 그 창의 엔진에서 그 surface 의 mesh 를 소유할 때만 그 창의 공통 복사 함수로 쓴다. 그린 창이 없거나, 그린 플러그인이 다르거나, 그 사이에 surface 가 닫혔으면 쓰지 않고 warn 로그만 남긴다. 쓰기 결과는 그 surface 범위의 토스트 한 장이다. 종류는 팝업과 같다(실행이 확인된 잘라내기는 `toast.cut`, 그 밖의 성공은 `toast.copied`, 실패는 실패 토스트).
- **대상 surface 가 키를 잃음**: 회신을 기다리는 중에 그 창의 키를 다른 surface 나 호스트 팝업이 받게 되거나 surface 가 닫히면 보류를 바로 끝낸다. 원래 키는 재생하지 않고 복사 글자도 쓰지 않는다.

### 현재 클립보드 뷰어

지금 시스템 클립보드에 담긴 내용은 [clipboard-viewer plugin](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/clipboard-viewer/index.md) 이 popup 으로 보여준다. host 백엔드 없이 **plugin 프로세스가 `arboard` 로 직접 read** 한다([호스트 호출 계약](../../dev-guide/plugin-permissions.md) — plugin 은 비-샌드박스 OS 프로세스라 host 가 OS 클립보드 접근을 막을 수 없으므로, 단발 read 는 host 를 경유하지 않는다). 히스토리 누적·재복사는 없다.

## 인터페이스

- **사용자**: 복사/붙여넣기/선택(위), 현재 클립보드 내용은 plugin 뷰어 팝업.
- **AI Agent / CLI**: 단발 클립보드 **read** 는 각 에이전트 프로세스의 직접 접근 영역(docs/dev-guide/plugin-permissions.md) — host 가 read IPC 를 노출하지 않는다. **write** 는 `clipboard.set_text` IPC(`Permission::ClipboardWrite`)/CLI `tasty clipboard set-text <text>` 로 host 가 노출한다 — [스크린샷을 클립보드로](../remote-screenshot-clipboard/index.md) 기능도 같은 `ClipboardSystem` 을 쓰되, 이 IPC 를 거치지 않고 경로 텍스트와 이미지를 함께 올린다(`write_text_and_image`).

## 비-목표

- 클립보드 **히스토리** 누적·재복사.
- 현재 클립보드 **뷰어 UI** — 빌트인 [clipboard-viewer plugin](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/clipboard-viewer/index.md) 이 popup 으로 제공.
- IME(한글/CJK) 입력 파이프라인 — 별도 영역.

## 관련

- [clipboard-viewer plugin](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/clipboard-viewer/index.md) · [keybindings](../keybindings/index.md) · [settings](../settings/index.md)
