# Changelog

이 문서는 CLI 명령, IPC 메서드, 매니페스트 스키마, 플러그인 인터페이스와 사용자가 직접 체감하는 동작의 변경을 기록한다. 단축키, 입력·창 처리, OS 권한 요청, 디스크에 저장하는 파일도 포함한다. 내부 리팩터링, 성능 개선, 테스트와 문서 변경은 `git log`에서 확인할 수 있다.

형식: [Keep a Changelog 1.1](https://keepachangelog.com/en/1.1.0/). 버전: [SemVer](https://semver.org/lang/ko/).

각 변경은 다음 카테고리 중 하나에 속한다:

- `Added` — 새 기능, 새 메서드/명령
- `Changed` — 동작 변경 (BREAK는 머리에 `(BREAK)` 표기)
- `Deprecated` — 폐기 예정, 아직 동작은 함
- `Removed` — 제거된 기능
- `Fixed` — 버그 수정
- `Security` — 보안 결함 수정

안정성 정책, 호환성을 깨는 변경의 분류와 폐기 절차는 [API 규칙](docs/dev-guide/api-conventions.md)의 ‘안정성 정책’ 절을 따른다.

새 항목에는 사용자가 체감할 변화를 한두 줄로 적고 자세한 동작은 문서나 커밋에 연결한다. 호환성이 깨지거나 기능을 폐기할 때는 영향받는 사용자와 필요한 조치, 대체 방법을 함께 적는다.

## [Unreleased]

### Changed

- [파일 핸들러별 열기 위치](docs/features/file-handler/index.md#로컬-파일을-열-위치)를 지정해 새 탭·새 워크스페이스나 원하는 방향으로 분할한 화면에 파일을 연다.
- 원격 워크스페이스 조회·생성과 연결 확인은 인증된 요청 채널을 사용한다. 같은 인스턴스로의 attach 거절은 연결 시도 결과에서 확인할 수 있다. [원격 연결](docs/features/remote-attach/index.md)

### Added

- 설정의 Appearance › Theme과 첫 실행 마법사의 외관 단계에서 [Tasty Hub](https://hub.tasty.zilhak.org)의 테마를 찾아 설치·업데이트·제거한다. 버튼을 누르기 전에는 접속하지 않는다. 받은 테마의 출처와 버전은 `themes/hub-installed.json`에 적는다. 자세한 동작은 [테마 문서](docs/features/themes/index.md#tasty-hub에서-받기)에 있다.
- 브라우저에서 [Tasty Hub 설치 링크](docs/installation.md#tasty-hub-설치-링크)를 열면 Tasty에서 테마·언어팩·스크립트의 지정 버전을 확인하고 설치할 수 있다. 기존 파일을 바꾸려면 덮어쓰기를 선택한다.
- 설정의 Appearance › Theme과 첫 실행 마법사의 외관 단계에서 [Tasty Hub](https://hub.tasty.zilhak.org)의 테마를 찾아 설치·업데이트·제거한다. 버튼을 누르기 전에는 접속하지 않는다. `config.toml`의 `[hub] address`를 비우면 이 영역을 숨긴다. 받은 테마의 출처와 버전은 `themes/hub-installed.json`에 적는다. 자세한 동작은 [테마 문서](docs/features/themes/index.md#tasty-hub에서-받기)에 있다.

### Fixed

- 설정에서 다시 연 첫 실행 마법사로 테마를 바꾸면 재시작하지 않아도 색이 바로 바뀐다.
- 원격 연결 창이나 `tasty remote attach --reverse --into-gui --profile 이름`으로 워크스페이스 또는 터미널 하나를 공유할 수 있다. 상대가 Tasty에서 한 번 허용하면 연결된다. 로컬 IPC 메서드는 `remote.offer_workspace`와 `remote.offer_surface`다.
- 전체 설치 패키지의 첫 실행 설정에서 Pi, Oh My Pi(OMP), OpenCode 플러그인을 선택할 수 있다. 각 CLI는 별도로 설치한다. OMP와 OpenCode에는 POSIX 셸이 필요하고 OpenCode에는 Node.js도 필요하다.

### Fixed

- GUI와 헤드리스에서 새로 설치하거나 변경된 플러그인을 다시 승인하면 활성 항목이 연결된다. 비활성 설정은 유지한다.

- 플러그인 제거를 승인한 뒤 프로세스를 종료하는 동안 설치 파일이 바뀌면 삭제를 중단하고 승인 기록을 보존한다.
- 헤드리스 서버에 IPC로 플러그인 설치·업데이트·제거를 요청하면 승인에 필요한 헤드리스 CLI 명령을 오류 메시지에 표시한다.
- 실행 직전 승인 기록이나 서명 검증에서 거절된 플러그인을 반복해서 재시작하던 문제를 고쳤다. 파일 변경 등 거절 사유를 플러그인 창의 **확인 필요** 탭과 `tasty plugin list`에서 확인할 수 있다.

### Fixed

- 첫 실행 설정에서 셸 초기화 파일이나 Windows 사용자 Path에 경로를 추가한 뒤 완료 화면에 ‘미설정’으로 표시되던 문제를 고쳤다.

### Added

- 플러그인이 자기 문서를 [별도 창](docs/dev-guide/plugin-development.md#플러그인-창)으로 열 수 있다. 플러그인을 끄면 그 창도 닫힌다.
- WebView에서 우클릭하면 Tasty에서 복사를 제공한다. 플러그인은 [자기 surface에 명령을 추가](docs/dev-guide/plugin-development.md#surface-문맥-메뉴)할 수 있다.

- `tasty terminal spawn-targets`로 부모 서피스마다 새 자식 터미널을 만들 수 있는 워크스페이스를 지정할 수 있다. IPC 메서드는 `terminal.spawn_targets`다.

- 소유 플러그인이 현재 WebView 문서에 JSON을 보낼 수 있다. 페이지는 다시 로드하지 않고 `tasty:message` 이벤트의 `detail`로 값을 받는다. [전달 조건](docs/design/systems/webview.md#페이지-메시지)

- 플러그인 설정에 정수 범위와 항목 간 조건을 선언하고 입력 중 오류를 표시할 수 있다. 호스트 API를 `1.1`로 올려 이 설정 선언과 기존 `settings_check` 호출 제거를 함께 기록한다. API `1` 플러그인도 계속 사용할 수 있다.

- 도구의 스크린샷 대기열에서 연속 캡처한 이미지를 정렬·삭제·복원하고 로컬 터미널이나 수락 회신을 지원하는 원격 터미널에 한 장씩 또는 모두 붙여넣을 수 있다. 설정에서 세 명령의 단축키와 히스토리 보관 개수를 정할 수 있다.

- 플러그인은 `lazy_webview`로 첫 표시까지 WebView 생성을 미루고 `release_hidden_webview`로 숨은 탭의 뷰를 해제할 수 있다. 생성할 때마다 소유 플러그인에 `surface.webview_created`를 보낸다.

- [파일 핸들러별 열기 위치](docs/features/file-handler/index.md#로컬-파일을-열-위치)를 지정해 새 탭·새 워크스페이스나 원하는 방향으로 분할한 화면에 파일을 연다.

- `tasty surface set-busy --surface 123 --busy true`로 작업 중임을 표시하고 `--busy false`로 해제할 수 있다. 플러그인은 자기 화면과 로컬 터미널에서 `surface.set_busy`를 사용할 수 있다.
- `tasty list tree --all`로 실행 중인 워크스페이스의 윈도우와 저장 슬롯을 함께 조회할 수 있다.

### Fixed

- 화면 일부를 덮는 팝업에 포커스가 있을 때 Tab과 Shift+Tab으로 배경 입력칸이 선택되는 문제를 고쳤다.

- Windows에서 웹 문서를 불러오는 중에 윈도우를 닫아도 빈 문서로 이동하는 동안 하위 요청 차단을 유지한다. 앱 종료나 대기 실패 시의 [제한](docs/surfaces/html/index.md)은 남아 있다.

- Windows에서 사용을 마친 HTTP WebView 프로필을 정리한다. 강제 종료 뒤 남은 프로필은 다음 시작 때 회수한다.
- macOS에서 Metal 화면 버퍼 대기 시간 제한을 설정하고 시간 초과가 세 번 이어지면 화면을 다시 구성한다.

### Changed

- (BREAK) 로컬 IPC에 연결 인증이 필요하다. 앱과 CLI를 함께 갱신한다. 직접 만든 스크립트는 [접속 예제](docs/reference/api.md#접속)처럼 매 연결의 첫 요청에 연결 레코드의 토큰을 넣어야 한다. 이전 클라이언트에는 유예 기간을 두지 않는다.

## [0.16.2] - 2026-12-16

### Added

- `tasty plugin list`와 `plugin.list`에 확인이 필요한 플러그인의 ID·버전·거절 사유를 담은 `needs_attention` 배열을 추가했다.

- 플러그인의 확인 필요 탭에서 승인 기록이 없는 폴더, 승인 뒤 바뀐 파일, 손상된 기록을 구분해 표시한다. 현재 파일을 승인하거나 원본에서 다시 설치할 수 있다.

- 설정 파일이 없는 GUI 첫 실행에 일곱 단계의 설정 마법사를 표시한다. 도구 메뉴와 설정의 일반 탭에서도 열 수 있다. 셸 경로 확인, 명령줄 등록, 동봉 플러그인 선택 설치를 지원한다.

### Changed

- 종료 확인창에서 30초 동안 선택하지 않으면 정상 종료한다. Esc로 취소하면 제한 시간도 취소된다.
- HTML 안내는 페이지 위에 한 장씩 뜬다. 크기, 원격 콘텐츠, 스크립트 안내가 함께 생기면 이 순서로 표시하고 페이지 위치를 유지한다.
- 프리셋에서 플러그인 종류는 같은 중립색으로 표시한다. 등록이 사라진 종류에는 저장된 이름과 등록 상태를 표시한다.
- 알림 목록에 발신 위치와 플러그인 이름을 표시한다. 이동할 수 없는 호스트와 플러그인 자체 알림에서는 이동 버튼을 숨기고, 긴 플러그인 ID는 펼쳐서 전체를 볼 수 있다.
- 배포용 헤드리스 CLI가 플러그인 설치·묶음 업데이트·제거를 직접 승인받고 파일을 저장한다. 로컬 IPC `plugin.rescan`으로 서버의 설치 목록을 갱신한다.

- (BREAK) 배포 빌드에서 플러그인 설치·업데이트·제거에 OS 승인을 요청한다. 부팅할 때 번들을 자동 복사하지 않는다. 기존 설치 폴더는 그대로 두며, 승인 기록이 없으면 실행 전에 **확인 필요**에서 현재 폴더를 승인해야 한다.

- 서명이나 배포 파일 증명이 맞지 않는 플러그인은 추가하거나 다시 등록할 수 없다. 이전에 미인증 설치를 선택했거나 `--allow-unverified`를 지정해도 거절한다. 서명과 증명이 없는 플러그인은 경고를 확인한 뒤 설치할 수 있다.

- (BREAK) `image.open`·`image.list`를 `surface.file.open`·`surface.file.list`로 변경했다. CLI는 `tasty surface open-file --kind image --surface <id> <path>`와 `tasty surface list-files --kind image`를 사용한다.

- (BREAK) 원격 Git 조회와 문서 원문 요청을 `mirror.git.query`와 `mirror.content.request`로 변경했다. 회신은 `mirror.git.query_result`와 `mirror.content.result`, 원문 변경 알림은 `mirror.content.changed`로 전달한다. 플러그인의 IPC 접두어로 `mirror`를 사용할 수 없다.

- (BREAK) 스크립트 상태 조회와 허용 명령을 `tasty surface script-gate`와 `tasty surface script-gate-allow`로 변경했다. IPC는 `surface.script_gate`, `surface.script_gate_allow`를 쓴다. 기존 인자와 응답 형식은 유지한다.

- 프리셋 편집기는 등록된 플러그인의 필드만 표시한다. 플러그인이 꺼져도 저장한 화면 종류와 매개변수는 유지한다.

- 디버그 배너 목록에서 호스트와 플러그인 배너가 모두 인스턴스 ID를 표시한다. `tasty debug banner close-instance`로 대기 중인 항목도 개별적으로 닫을 수 있다.

- Windows GUI 실행 파일 옆에 설치 형식을 나타내는 파일을 동봉한다. ZIP은 `tasty-zip.layout`, MSI는 `tasty-msi.layout`이다.

- 원격에서 문서를 열 때 대상 파일이 없으면 기존 화면을 유지한다. 원문을 제공하거나 `file`을 필수 파일 경로로 선언한 플러그인에 적용한다.

- (BREAK) 사용자 입력이나 명령에 응답하는 플러그인만 배너를 열 수 있다. SDK는 해당 콜백에서 `origin_request_id`를 자동으로 보낸다. IPC로 연 셸과 자동으로 복원한 원격 연결에는 안내 배너가 뜨지 않는다.

- (BREAK) 플러그인 배너를 프로세스 시작 시 `banner.declare`로 등록한다. 기존 매니페스트 선언은 무시한다. 열 때 [대상 종류와 ID](docs/dev-guide/egui-mesh-channel.md#개방-정책--scope-소유권-d1)를 보낸다. 디버그 명령은 `debug banner open`과 `debug banner close-instance`로 옮겼다. 작업 공간과 탭 범위에는 순번 대신 ID를 쓴다.

### Removed

- (BREAK) 호스트의 `open_markdown`과 `convert_to_markdown` 단축키를 제거했다. 기존 사용자 지정 키는 자동으로 옮기지 않는다. 화면 전환 메뉴에서 Markdown을 선택하거나 플러그인이 제공하는 명령에 [단축키](docs/features/keybindings/index.md)를 지정한다.

### Fixed

- 명령 팔레트에서 실행할 수 없는 항목을 흐리게 표시하고 방향키로 건너뛴다. 도구 메뉴에서도 Tab과 방향키로 이동할 수 있다.
- 터미널에서 폭 때문에 두 줄로 접힌 파일 경로를 Ctrl+클릭으로 열 수 있다.
- 원격 연결이 끊긴 뒤 이전 연결이 같은 항목을 잠시 점유하고 있으면 재시도한다. 다른 사용자가 점유한 연결은 그대로 둔다.
- macOS 터미널에서 Command를 누른 채 입력한 글자가 셸에 섞이지 않는다. WebView에서 Tasty 편집 단축키를 비워도 표준 편집 키를 쓸 수 있다.
- 터미널에서 Shift·Alt·Ctrl과 함께 누른 F1~F12를 수식키까지 구분해 보낸다. 앱 단축키가 먼저 처리한 키는 터미널에 보내지 않는다.
- 첫 터미널의 행 수에 제목 표시줄과 상태 표시줄 높이를 반영해 시작 직후 화면이 줄어드는 현상을 고쳤다.
- 숨은 웹뷰의 배율과 색 구성은 탭을 다시 열 때 마지막 값만 반영한다.
- 원격 프로필 양식의 입력칸과 종류 선택 버튼이 오른쪽에서 잘리던 문제를 고쳤다. 원격 파일 선택기에서 세션이 끊기면 재시도 버튼을 비활성화한다.
- 원격으로 연결한 작업 그래프에서 지정한 작업 공간의 그래프를 표시한다.
- 선택 목록의 표시 이름이나 순서가 바뀌어도 같은 항목을 유지한다. 메뉴에서 키를 누른 채 이동할 때 가려진 항목이 바로 실행되지 않는다.
- 플러그인 화면에 키 뗌을 전달하고, 열린 팝업에 바뀐 테마를 바로 표시한다. 테마 파일에서 일부만 지정한 화면 색은 나머지 색을 플러그인 기본값으로 채운다.
- 플러그인의 `clipboard.set_text` 요청이 지원하지 않는 메서드로 거절되던 문제를 고쳤다.

- 검색 막대 양 끝에서 Tab과 Shift+Tab으로 이동해도 포커스가 막대 안에 남는다. 세로 사이드바 버튼과 알림 요약은 Tab 순서에서 빠진다.
- 창 팝업을 위로 끌면 제목 표시줄 아래에서 멈춘다. 창 배너는 상단바 아래 작업 영역에 나타나고 수식키 도움말은 기본으로 왼쪽 아래 모서리에 붙는다.
- 마우스 캡처 배너의 더보기 버튼이 닫기 버튼이 숨을 때도 제자리에 남고, 누를 때마다 메뉴를 열거나 닫는다. 사이드바 연결 거절 표지 위에 포인터를 두면 사유가 뜬다.
- 입력칸의 마우스 오버 테두리, 튜토리얼 말풍선, 단축키 가져오기 변경값 색, 검색 구분선과 탭 줄 오른쪽 여백을 테마에 맞췄다.

- 작업 공간이 없는 창에서도 복원·시스템 알림과 사용량 경고가 알림 목록에 남는다.

- 키 입력을 받는 웹페이지 위에 뜨는 알림을 모서리까지 불투명하게 그린다. [토스트](docs/design/systems/toast.md)

- 로컬 플러그인을 설치할 때 복사 전후에 모든 파일의 경로·크기·내용을 대조한다. [설치 복사 확인](docs/concepts/plugins.md#로컬-설치-복사-확인)

- 플러그인이 여러 화면에 같은 배너를 열 때 각 화면의 배너를 독립적으로 갱신하고 닫는다. [배너](docs/design/systems/banner.md)

- 설정의 숫자 칸을 편집하다가 다른 창으로 전환해도 확정 전 입력이 사라지지 않는다. [설정 창 입력](docs/dev-guide/debug-ipc.md)

- 알림 목록에 플러그인과 호스트 출처를 구분하고 이동할 대상이 없으면 Jump를 숨긴다. `notification.list`는 출처가 없는 ID를 null로 반환한다. [알림](docs/features/notifications/index.md)

- 터미널을 좁혔다가 높이를 줄여도 긴 줄의 뒷부분이 기록에 남는다. 지운 줄은 다시 넓혀도 되살아나지 않는다. [터미널](docs/surfaces/terminal/index.md)

- 화면 배율이 바뀔 때 이전 글꼴 크기로 터미널을 한 번 더 조정하던 문제를 고쳤다. [프레임 흐름](docs/dev-guide/gpu-rendering.md#프레임-흐름)

- 플러그인 입력칸에서 잘라내기 성공 시 복사 대신 잘라내기 알림이 뜬다. [클립보드](docs/features/clipboard/index.md)

- **Linux X11에서 원격 입력칸을 떠나도 입력기 후보창이 남던 문제를 고쳤다.** 조합 중 다른 탭으로 이동하면 이전 입력의 후보창이 닫힌다. [원격 플러그인 편집](docs/features/remote-attach/index.md#원격-플러그인-편집)

- **원격 플러그인 입력칸에 긴 글을 붙여넣을 때 연결이 끊기는 문제를 고쳤다.** 양쪽이 지원하면 큰 입력을 나눠 보내고 한 번에 적용한다. [원격 플러그인 편집](docs/features/remote-attach/index.md#원격-플러그인-편집)

- **macOS와 Windows의 웹페이지에서 실행할 수 없는 편집 키를 돌려준다.** 선택이 없는 복사와 읽기 전용 입력란의 붙여넣기 등이 해당한다. [편집 액션](docs/design/systems/webview.md#편집-액션)

- **웹페이지의 복사 버튼도 공통 알림을 표시한다.** 페이지가 직접 쓴 형식은 그대로 유지한다. [클립보드](docs/features/clipboard/index.md)

- **포트 파일 경로를 서버와 CLI에서 같은 규칙으로 해석한다.** Windows의 `/c/` 형식도 숫자 파일과 연결 레코드가 같은 위치를 가리킨다. [경로 해석](docs/concepts/path-resolution.md)

- **Windows 탐색기에서 드라이브 상대 주소를 현재 폴더 기준으로 연다.** 다른 드라이브는 시작할 때 기록한 폴더를 쓴다. [주소 입력](docs/surfaces/explorer/index.md)

## [0.16.1] - 2026-12-15

### Fixed

- **Codex 새 대화가 "다른 Codex 세션에서 실행 중"이라며 거절되던 문제를 고쳤다.** 예전 버전이 남긴 세션 기록이 있으면 모든 새 대화가 막혔다. 번들하는 공식 플러그인을 v0.1.8로 올렸다.

## [0.16.0] - 2026-12-14

### Added

- 원격 mesh 플러그인이 편집 결과를 지원하면 복사·잘라내기와 텍스트 붙여넣기에 접속한 창의 클립보드를 사용한다.

- 원격 플러그인 화면에서 한글을 입력할 때 IME 후보창 위치가 원격 편집기의 커서를 따라간다. 양쪽 Tasty가 이 기능을 지원해야 한다.

- Linux에서 네이티브 메뉴를 열 수 없을 때도 창 안에서 우클릭 메뉴를 쓸 수 있다.
- Windows에서 스크린샷을 저장하기 전에 영역을 선택할 수 있다. 캡처를 취소하면 클립보드를 그대로 두고 취소 알림을 표시한다.
- 플러그인이 화면을 만들거나 복원할 때 키 포커스 상태를 받을 수 있다.
- 터미널이 프로그램에서 지정한 다섯 가지 밑줄과 밑줄 색, 취소선, 윗줄을 표시한다.
- **agent task 도 등록된 머신에 맡긴다.** `"placement": "network"` 를 agent task 에도 적을 수 있다. 부모 surface 를 적지 않은 새 세션(`"session": {"kind": "new"}`)만 맡길 수 있고, 맡은 머신은 task 가 끝나면 그 세션을 닫는다. 세션은 머신을 넘어 이어 쓸 수 없으므로 필요한 글은 입력 값으로 넘긴다.

- **agent task 가 끝나면 자기가 연 세션을 닫는다.** 새 세션에 `"close_when_done": true` 를 적으면(`"session": {"kind": "new", "close_when_done": true}`) task 가 성공·실패·취소로 끝날 때 그 세션의 터미널을 닫는다. 닫히는 세션을 다른 task 가 이어 쓰거나(`from_task`) 값으로 읽으면(`read: session`) 제출 때 거절한다.

- **agent task 의 새 세션을 부모 터미널 없이 연다.** `"session": {"kind": "new"}` 에서 `parent_surface` 를 생략하면 새 세션의 부모가 surface 가 아니라 그 task 의 실행이 된다(`<provider>.spawn` 에 `parent_external: "run:<실행 id>"`, 실행 밖의 task 는 `task:<task id>`). provider 플러그인의 spawn 이 `parent_external` 을 받는 버전이어야 한다.

- **task 의 본 작업 앞에 스크립트를 실행한다.** run·agent task 에 `"preprocess": {"command": [...], "cwd"?: "...", "timeout_ms": N}` 을 적으면 본 작업을 시작하기 전에 그 명령을 실행한다. 명령은 이 회차의 입력을 표준 입력의 JSON 으로 받는다. 0 이 아닌 코드로 끝나거나 시간을 넘기면 본 작업은 시작하지 않고 task 가 `preprocess: …` 사유로 실패한다. 배치를 맡긴 task 의 전처리는 맡은 머신에서 돈다.

- **파일의 글을 workflow 입력으로 준다.** `tasty agent workflow-submit`·`workflow-run` 의 `--input-file NAME=PATH` 가 명령을 실행하는 순간 그 파일을 읽어 글 전체를 문자열 입력으로 보낸다. 실행은 경로가 아니라 글을 갖기 때문에, 그 입력을 읽는 task 가 다른 머신에서 돌아도 같은 글을 받는다. 파일은 UTF-8 이어야 한다.

- **이 머신 자신을 머신 목록에 올릴 수 있다.** `tasty tool machine add <이름> --this [--label <라벨>]...` 로 올려 두면 `"placement": "network"` task 의 후보에 이 머신도 들어간다. 올려 두지 않으면 지금처럼 다른 머신만 후보다. ([머신 목록](docs/features/machines/index.md))

- **task 의 실행을 등록된 머신에 맡긴다.** workflow 의 task 에 `"placement": "network"` 를 적으면 [머신 목록](docs/features/machines/index.md)에 등록된 머신 가운데 라벨(`labels`)이 맞고 `metadata.resources` 의 요청을 더 받고도 예산 한도 안인 머신을 골라, 남는 비율이 가장 큰 머신에 그 task 를 맡기고 출력만 돌려받는다. 받을 머신이 없으면 기다린다. 적지 않거나 `"local"` 이면 지금처럼 이 머신에서 실행한다. 맡길 수 있는 것은 `run` task 다. ([agent-runner](docs/dev-guide/agent-runner.md))

- **요청을 보낼 수 있는 머신을 이름으로 등록한다.** `tasty tool machine add <이름> --profile <tasty-attach 프로필> [--label <라벨>]...` 이 머신을 Tasty 데이터 폴더의 `machines.json` 에 등록하고, `list` 가 목록을, `remove` 가 삭제를, `status [<이름>]` 이 각 머신에 접속해 예산 한도와 지금 쓰는 양을 JSON 으로 출력한다. 접속은 프로필이 정한 길을 그대로 쓰며 받는 머신에 따로 켤 설정은 없다. ([머신 목록](docs/features/machines/index.md))

- **workflow 에 입력을 선언하고 실행할 때 값을 준다.** workflow 정의의 `inputs` 에 이름과 타입(기본값 포함)을 적고, task 는 binding `{"from_input": "<이름>"}` 으로 읽는다. 값은 `agent.workflow_submit` 의 `inputs` 로 주며 CLI 는 `tasty agent workflow-submit --input NAME=VALUE`(문자열)와 `--input-json NAME=JSON` 을 받는다. 값은 제출 때 타입으로 검증하고 실행 기록과 `workflow_get` 의 `run.inputs` 에 남는다.

- **workflow 정의를 이름과 버전으로 저장해 두고 실행한다.** `tasty agent workflow-def-save <파일>` 이 정의를 Tasty 데이터 폴더의 `workflows/<이름>/<버전>.json` 에 저장하고, `workflow-def-list` 가 목록을, `workflow-def-delete` 가 삭제를 맡는다. `tasty agent workflow-run <이름[@버전]> --workspace W --input …` 은 저장한 정의를 실행하며 버전을 생략하면 가장 최근에 저장한 것을 쓴다. 정의의 `version` 필드를 받는다.

- **workflow 정의에 task 를 이름으로 선언하고 job 에서 참조한다.** 최상위 `tasks` 에 task 의 입력 형식과 명령을 적고, job 그래프의 task 가 `"use": "<이름>"` 으로 참조하면서 `bindings`·`depends_on` 같은 연결만 적는다. 같은 선언을 다른 값에 이어 여러 번 쓸 수 있다. `tasty agent workflow-submit <파일> --task <이름> --input …`(`agent.workflow_submit` 의 `task`)은 선언한 task 하나만 골라 입력을 직접 채워 실행한다.

- **agent task 가 쓴 세션을 값으로 넘긴다.** binding 과 job `result` 의 원본에 `"read": "session"` 을 주면 그 agent task 가 쓴 세션이 `{provider, surface_id}` 값으로 온다. agent task 의 `session` 에 `{"kind": "from_input", "pointer": "<입력 안의 위치>"}` 를 쓰면 입력으로 받은 세션에 지시를 보낸다. 다른 job 의 세션은 결과 문서를 거쳐 `from_job` 으로 받는다. 값은 Tasty 가 그 task 에 연결한 세션 하나다.

### Changed

- CLI로 Explorer나 HTML을 열 때 상대 `--path`와 파일 경로 `--url`을 명령을 실행한 폴더에서 찾는다.

- **(BREAK)** 단축키의 `option` 수식키를 `extra`로 변경했다. 기존 `option+k` 같은 조합은 `extra+k`로 다시 지정한다. macOS에서는 단축키 설정에서 Alt를 Cmd와 Option 중 어느 키로 쓸지 선택할 수 있다. 링크 클릭은 별도로 Cmd를 선택할 수 있다.

- (BREAK) **원격 연결·조회·생성은 저장한 tasty-attach 프로필을 사용한다.** CLI는 `--profile`, IPC는 `profile`로 대상을 지정한다. 직접 포트로 연결하는 `attach.into_gui`는 debug 빌드에서만 사용할 수 있다. 프로필을 추가할 때 기존 이름을 덮어쓰지 않는다.

- **상대 경로의 기준을 실행 폴더로 통일했다.** 새 탐색기와 로컬 파일, 작업 실행과 후처리, 글꼴·스크립트·전송 폴더, macOS·Linux의 대체 셸, 플러그인 설치 폴더와 SDK가 같은 기준을 쓴다. CLI에서 전달한 로컬 파일은 명령을 실행한 폴더를 우선한다.

- **사용자 입력이 확인된 경우에만 파일 선택창을 연다.** 입력 출처가 확인되지 않은 플러그인 요청은 에이전트 요청으로 처리한다. 원격 연결에서 출처 없이 닫은 항목은 사용자 복원 기록에 남지 않는다.

- Windows 첫 실행 셸 설정에서 기본 위치에 설치된 Git Bash의 경로를 보여 준다. 입력란에는 저장한 경로가 그대로 남는다.
- HTML과 Markdown 페이지의 로딩·빈 화면·오류 안내에서 아이콘과 제목 위치를 맞추고 페이지 안쪽의 중복 테두리를 없앴다.
- `tasty surface html-script-allow`와 `html-remote-allow` 도움말에서 HTTP(S) 페이지에 `--url`만 쓰는 방법을 안내한다.
- **(BREAK) workflow 실행의 task id 앞에 실행 id 가 붙는다.** `agent.workflow_submit` 으로 접수한 실행의 task 는 정의가 적은 id 대신 `<실행 id>.<id>`(예: `w-1797230996847-000000.check`)로 저장된다. 정의 안에서는 지금처럼 짧은 id 로 서로 참조한다. 같은 정의를 다시 실행해도 `task id … already exists in this workspace` 로 거절되지 않는다. 제출 응답의 `task_ids`, `workflow_get`, `task_get`·`task_cancel` 등은 저장 id 를 쓴다. `task_graph_submit` 과 `task_create` 의 id 는 그대로다.

- 중국어 간체 탭 메뉴에서 오른쪽 이동을 다른 방향과 같은 형식인 “右移”로 표시한다.

- **(BREAK) 플러그인 설정 선언 검사**: 한 플러그인에서 여러 항목이 같은 `storage_key`를 사용하거나 숫자 항목의 기본값·최솟값·최댓값이 유한하지 않으면 매니페스트를 거절한다.

### Removed

- **(BREAK) workflow job 의 `resources` 제거**: 0.15.2에서 들어온 job 정의의 `resources`(`opened_by`·`closed_by`), 제출 응답과 `workflow_get` 의 job `resources`(예상 `expected`·`paths`), 결과 문서의 `resources` 가 없어졌다. job 종결 전에 세션 상태를 재던 동작도 없어져 job 은 task 가 모두 끝나면 바로 종결한다. 세션은 위 `read: session` 으로 받는다.

- **(BREAK) 여러 머신 workflow 배치 제거**: 0.15.2에서 들어온 원격 배치를 모두 없앴다. runner task `workflow.place`·`workflow.review`·`workflow.integrate`, `tasty agent workflow-submit --conductor`, 별도 도구 `tasty-workflow`(모든 하위 명령과 계획 파일 형식), 요청 채널 메서드 `workflow.node`, 노드 설정 `workflow-node.json`과 중앙 설정 `workflow-pool.json`, `task-get` 응답의 `placement`가 없어졌다. 이 기능은 git 커밋을 받아 작업본을 만들고 결과 커밋을 돌려주는 한 가지 쓰임새에 묶여 있었다. 머신 배치는 기술 스택과 무관한 방식으로 다시 설계한다.

### Fixed

- **Linux 웹 화면에서 붙여넣을 곳이 없으면 페이지가 원래 키를 받는다.** 잘라내기도 선택과 편집 가능한 대상이 모두 있어야 실행한다. 복사·잘라내기 이벤트와 클립보드 변경이 함께 확인되면 해당 화면에 알림을 표시한다.

- **macOS에서 원격 콘텐츠를 차단할 때도 허용된 최상위 웹 문서로 이동할 수 있다.** 새 문서의 이미지와 iframe에는 탐색 허용이 이어지지 않는다.

- **원격 경로 링크의 툴팁에 재연결 상태를 표시한다.** 툴팁을 터미널 안에 배치하고 파일 핸들러를 고르는 동안 숨긴다. 경로 앞부분을 줄일 때 마지막 파일명을 우선 보존한다.

- **이동할 대상이 없는 전환 단축키를 다음 입력 처리자에게 넘긴다.** 없는 탭 번호를 누르거나 탭 하나에서 다음 탭 키를 누르면 터미널이나 웹 화면에서 키를 받을 수 있다. 이름을 바꾸거나 닫을 대상이 없을 때와 변환 창을 열 수 없을 때도 키를 넘긴다.

- Linux에서 HTML 페이지가 로딩 중일 때 원격 콘텐츠나 스크립트를 허용해도 재로딩 안내가 일찍 사라지지 않는다.

- X11에서 IBus의 XIM 서버가 응답하지 않아도 HTML과 Markdown을 열 수 있도록 GTK 입력 모듈을 선택한다.

- X11에서 파일을 끌어오는 동안 포인터를 따라 대상 폴더를 표시한다.
- macOS에서 로컬 HTML로 돌아갈 때 차단된 원격 스타일이 이전 화면에 남는 문제를 고쳤다.
- X11에서 큰 스크린샷과 파일 목록도 클립보드로 전달한다.
- Windows에서 PowerShell 없이도 원격 프로필의 비밀 파일을 현재 사용자만 읽을 수 있게 저장한다.
- Windows 탐색기에서 파일이나 폴더 추가가 거부된 위치는 만들기 명령을 비활성화한다.
- macOS에서 한글 조합 중 Command 단축키가 누락되거나, 앱이 처리한 조합이 다음 입력에 이어지는 문제를 고쳤다.
- Windows와 Linux에서 창 가장자리의 사이드바 버튼이나 상하 바 조작부 위에 크기 조절 커서가 뜨던 문제를 고쳤다.
- 명령 팔레트와 단축키 설정에서 명령 이름 끝에 중국어 전각 콜론이 남던 문제를 고쳤다.

- 단일 터미널을 원격으로 보고 있을 때 서버가 터미널을 다시 시작해도 출력과 붙여넣기가 새 터미널로 이어진다.
- X11·XWayland에서 클립보드 응답을 기다리는 동안 다른 작업을 할 수 있다. 응답 시 포커스가 다른 터미널에 있으면 붙여넣지 않는다.
- 드래그를 끝내거나 더 스크롤할 수 없는 곳에서 휠을 굴릴 때 입력 에코만으로 터미널이 실행 중으로 표시되던 문제를 고쳤다.
- 설정 경고처럼 별도로 표시한 알림의 제목과 본문을 뒤따르는 일반 알림이 덮어쓰지 않는다.
- `--port-file`이 Tasty의 기기 키 파일을 가리키면 게시를 거절해 기존 파일을 보존한다.

## 과거 버전

- [0.15](docs/changelog/0.15.md)
- [0.14](docs/changelog/0.14.md)
- [0.13](docs/changelog/0.13.md)
- [0.12](docs/changelog/0.12.md)
- [0.11](docs/changelog/0.11.md)
- [0.10](docs/changelog/0.10.md)
- [0.9](docs/changelog/0.9.md)
