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

### Added

- 플러그인 매니페스트에 외부 명령 이름과 공식 HTTPS 설치 안내 주소를 함께 적는 선택 항목 [`contributes.external_command`](docs/dev-guide/plugin-development.md#외부-명령-설치-안내-contributesexternal_command)를 추가했다.

### Fixed

- Windows에서 최소화한 메인 창을 복원하면 연결된 디스플레이 창이 메인 창을 가리던 문제를 고쳤다.

## [0.18.2] - 2027-01-02

### Security

- Linux에서 일부 D-Bus 메시지를 받으면 연결이 끊기거나 메모리 사용량이 급증할 수 있어 `zbus`를 6.12.0으로 올렸다. D-Bus 서비스가 교착 상태에 빠질 수 있는 문제도 함께 수정됐다. [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html), [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html), [RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752.html)

## [0.18.1] - 2027-01-01

### Added

- **도구 → 네트워크…**에서 [네트워크 윈도우](docs/features/network-nodes/index.md#네트워크-윈도우)를 열 수 있다. 마스터에서 구성을 시작하고 노드별 연결 경로와 응답 상태, CPU·메모리 사용량과 예산을 확인한다.

- [마스터에 직접 제출한 workflow](docs/features/agent-collaboration/index.md)에서 다른 머신에 맡긴 task의 질문도 마스터의 `task-questions`와 Workflows 팝업에 나온다. 마스터에서 답하거나 답할 세션을 지정할 수 있다.
- [Workflows 팝업](docs/features/agent-collaboration/screens/workflow-list-popup.md#열린-질문)에서 열린 질문을 고르면 해당 task의 상세가 열린다. 이 호스트에서 사용자의 답을 기다리는 질문에는 팝업이나 [그래프 탭](docs/surfaces/workflow-graph/screens/graph.md#답을-기다리는-task)에서 바로 답할 수 있다.
- [첫 실행 마법사](docs/features/settings/index.md#첫-실행-설정)에서 **공식 플러그인 모두 설치**를 누르면 동봉되거나 이미 설치된 항목을 제외한 공식 플러그인을 GitHub 최신 릴리스에서 한꺼번에 받는다. GitHub 연결 실패, 시간 초과, 서버 오류를 구분해 알리고, 받을 항목이 없으면 Hub 목록을 보거나 다음 단계로 넘어갈 수 있다.
- 로컬 workflow를 제출할 때 [질문에 답할 에이전트 세션](docs/features/agent-collaboration/index.md)을 지정할 수 있다. 세션이 없거나 답이 늦으면 사용자에게 알린다. 담당 에이전트는 `task-handoff`로 이유와 함께 바로 넘길 수 있다.
- 도구 메뉴의 [포트…](docs/features/listening-ports/index.md)를 열면 즐겨찾기가 먼저 보인다. 서버를 켜기 전에 번호로 등록하고 열림과 닫힘을 확인할 수 있다. Tasty에서 동작 중인 포트와 전체 포트는 각각 별도 탭에서 본다.
- [터미널 링크](docs/features/terminal-link/index.md#스킴별-링크-핸들러)를 스킴, 워크스페이스, 카테고리에 따라 기본 앱이나 지정한 프로그램으로 열거나 주소만 복사할 수 있다. 링크를 누를 때마다 앱을 고를 수도 있다.
- 플러그인이 등록한 계정 관리 페이지를 한 창에서 여는 [계정 창](docs/features/plugin-system/index.md#계정-창)이 생겼다. 도구 모음의 계정 항목이나 명령 `open_accounts`(기본 단축키 없음)로 연다. 도구 모음을 고친 적이 있으면 설정 › 외관 › 도구 모음에서 항목을 더한다.
- 플러그인 매니페스트의 [`[[contributes.account_pages]]`](docs/dev-guide/plugin-development.md#계정-페이지)로 계정 창에 페이지를 등록할 수 있다. 호스트 API는 1.2가 되었다. Tab은 목록, 페이지, 닫기 버튼 순서로 옮긴다. 이전 SDK로 빌드한 플러그인의 페이지에서는 Tab이 페이지 안에서만 돈다.
- 플러그인 창의 [Tasty Hub 탭](docs/features/plugin-system/index.md#tasty-hub의-공식-플러그인)에서 공식 플러그인을 찾아 설치·업데이트·제거한다. 설치됨 탭의 `Check for updates`로 새 버전을 확인하고, [첫 실행 마법사](docs/features/settings/index.md#첫-실행-설정)의 플러그인 단계에서도 여럿을 골라 한 번의 승인으로 설치한다.
- 원격 워크스페이스를 여러 기기에서 번갈아 쓸 수 있다. 설정 › 일반 › Remote attach의 [양보 우선](docs/features/remote-attach/index.md#양보-우선)을 켠 기기는 다른 기기가 같은 워크스페이스에 연결하면 자리를 넘기고, 직접 연결할 때까지 다시 붙지 않는다. 원격 연결 팝업에서 양보하는 기기가 쓰는 워크스페이스도 고를 수 있다. 기본은 꺼짐이다.
- 원본 기기의 설정 [로컬 레이아웃 조작 허용](docs/features/remote-attach/index.md#서버피점유측-비-holder-구조-변경-차단)을 켜면 연결마다 승인하지 않아도 로컬 사용자와 에이전트가 pane·tab·surface를 만들고 나누고 닫을 수 있다. 기본은 꺼짐이다.
- `tasty list tree --all`에 열려 있는 [플러그인 창](docs/features/layout-persistence/index.md#전체-레이아웃-조회)도 나온다.
- 플러그인이 터미널에서 실행한 자기 명령의 처리 도중 그 사용자에게 예/아니오·선택지·자유 입력을 [물을 수 있다](docs/dev-guide/plugin-development.md#cli-사용자에게-묻기). 기본 답 대기 시간은 30초다. 스크립트·에이전트 호출에는 묻지 않는다.
- 설정 › 일반 › [Tasty Hub](docs/features/settings/index.md#tasty-hub)에서 로그인해 저장 칸 세 개에 설정을 저장하고 다른 기기에서 가져올 수 있다. Hub 암호를 켜면 저장 칸을 모두 암호화하고, 암호를 잊으면 복구 키로 새 암호를 정한다. 로그인 정보와 저장 칸의 키는 OS 키 저장소에 두며 macOS는 새 버전마다 [키체인 접근](docs/installation.md#macos-키체인-접근)을 묻는다.
- 마스터가 소속은 있지만 [지금 닿지 않는 노드](docs/features/network-nodes/index.md#닿지-않는-노드)를 알린다. `tasty tool network show`의 노드마다 `reach`(닿는지, 마지막으로 성공한 시각, 처음 실패한 시각과 까닭)가 붙고, 노드가 답하지 않게 될 때와 다시 답할 때 알림이 한 번씩 나온다.
- markdown 문서를 우클릭해 [새 윈도우로 열기](docs/surfaces/markdown/index.md#문서-우클릭)(명령 `open_in_new_window`)를 고르면 같은 문서가 새 윈도우에서 열린다. 파일로 연 로컬 문서에서만 동작한다.
- 취소한 workflow 자리에 [취소한 까닭](docs/design/systems/workflow.md#같은-머신-연결) `cancel_cause`(`requested`·`stopped`)가 남는다. `agent.workflow_get`이 보이고, `agent.workflow_cancel`은 맡긴 머신이 실행을 멈출 때 쓰는 `cause: "stopped"`를 받는다.
- `tasty agent workflow-cancel <실행 id>`가 자리를 적지 않으면 [실행 전체를 취소한다](docs/design/systems/workflow.md#취소). `agent.workflow_cancel`의 `slot`도 생략할 수 있다.
- 단축키로 메인 윈도우 사이를 [오갈 수 있다](docs/architecture/multi-window.md#윈도우-전환). `Ctrl+Alt+]`와 `Ctrl+Alt+[`는 만든 순서대로 돌고, 탭 우클릭 메뉴의 "윈도우 번호"에서 1~9를 지정한 윈도우는 `Ctrl+Alt`와 그 숫자로 고른다. 키는 설정 › 단축키 › General에서 바꾸거나 지운다. 윈도우 번호는 앱을 다시 시작하면 미지정으로 돌아간다.
- `tasty pty send-key --id <PTY ID> <키>`(IPC `pty.send_key`)로 화면 없는 PTY에 [키를 이름으로 보낼 수 있다](docs/features/headless-pty/index.md#인터페이스). 키 이름은 `tasty send key`와 같다.
- task 가 답을 기다리기 시작하면 [알림](docs/features/notifications/index.md#task-질문-알림)이 하나 나오고 답하면 읽음이 된다. `tasty agent task-questions`(IPC `agent.task_questions`)는 지금 답을 기다리는 질문만 답할 명령과 함께 보여 주고, 전역 훅 조건 [`task-question`](docs/features/hooks/index.md#global-hook-조건)으로 질문마다 명령을 실행할 수 있다.

### Changed

- [네트워크 구성 적용](docs/features/network-nodes/index.md#닿지-않은-구성-적용)이 닿지 않은 노드가 다시 답하면 마스터가 허브 아래 노드까지 지금 필요한 구성만 자동으로 적용한다. `graph.json`의 `unreached`에 닿지 않은 적용을 남기고, 허브는 `network.pull` 응답의 `status.unapplied`에 하위의 소속을 싣는다.
- `workflow-submit`·`workflow-run`([IPC `agent.workflow_submit`](docs/reference/api.md#에이전트-협업-agent))으로 제출한 실행을 맡은 호스트의 러너가 꺼져 있으면 응답의 `warnings`에 실행이 늦어질 수 있다는 안내와 시작 명령이 나온다. 제출은 전과 같이 접수된다.
- (BREAK) 같은 폴더에 대소문자만 다른 파일·폴더 이름이 있으면 모든 OS에서 [플러그인 설치·업데이트](docs/features/plugin-system/index.md#설치-승인과-실행-전-대조)와 현재 파일 승인을 거절한다. 폴더에서 설치할 때(GUI **Add** 탭, CLI `tasty plugin install`, IPC `plugin.install`)는 오류에 두 경로를 표시한다. Tasty Hub나 GitHub 릴리스에서 받은 패키지의 이름 검사에서 충돌이 발견되면 화면에는 일반적인 실패 사유만 표시하고 두 경로는 로그에 남긴다. Linux에서 이미 승인된 해당 플러그인은 파일 변경으로 **확인 필요**에 표시되며 Tasty로 제거하거나 재설치할 수 없다. 기존 설치 폴더의 이름 충돌을 해소한 뒤 플러그인을 제거하거나 이름을 고친 패키지로 재설치한다.
- [첫 실행 마법사](docs/features/settings/index.md#첫-실행-설정)의 플러그인 단계는 **Tasty Hub 플러그인 보기**를 눌러야 Hub에 접속한다.
- 도구 › [설정 마법사…](docs/features/settings/index.md#첫-실행-설정)를 선택하면 첫 실행과 같은 고정 크기 전용 창이 열린다.
- 설정 파일 없이 처음 켜면 메인 창 없이 [설정 마법사](docs/features/settings/index.md#첫-실행-설정)의 전용 창만 뜬다. 마치면 그 창이 닫히고 메인 창이 열린다. 전에는 메인 창 안에 마법사가 보였다. Windows에서 마법사가 떠 있을 때 Tasty를 다시 실행하면 그 창이 앞으로 온다.
- 설정 창에서 항목 하나의 설명은 라벨 옆 [도움말 아이콘](docs/features/settings/index.md#설명-자리)에 마우스를 올려 읽는다. 전에는 항목 아래에 늘 보이는 글이었다. 웹훅 외부 수신과 OSC 52 읽기 허용은 경고 아이콘이다. 메뉴 전체에 공통인 설명은 항목들 앞에 정보 아이콘과 함께 보이고, 오류·범위·측정값·예시는 전처럼 그 자리에 보인다.
- 다른 기기가 사용 중이어서 연결이 거절된 원격 워크스페이스는 [직접 연결할 때까지](docs/features/remote-attach/index.md#점유로-거절된-대상) 다시 붙지 않는다. 전에는 행을 다시 고르거나 앱을 다시 시작하면 자동으로 다시 시도했다.
- Windows와 Linux X11에서 원하는 모니터에 마우스를 옮겨 직접 드래그해 캡처한다. [연속 캡처](docs/features/clipboard/index.md#연속-캡처와-대기열-붙여넣기)도 단건과 같은 영역 선택기를 쓴다. 한 화면을 여러 번 잘라 쓰려면 ‘고정 화면에서 연속 캡처 시작’을 선택한다.
- (BREAK) `pty.write`·`pty.read`·`pty.wait`·`pty.kill` 응답과 `pty.list` 항목이 PTY ID를 [`pty_id`](docs/features/headless-pty/index.md#인터페이스)로 싣는다. 전에는 `id`였고 `pty.spawn`만 `pty_id`였다. 이 응답이나 `tasty pty` 출력의 `id`를 읽는 스크립트와 플러그인은 필드 이름을 바꿔야 한다. 요청 인자 `id`와 `--id`는 그대로다.
- 모든 `tasty` 명령의 `--help`가 [출력 형식](docs/dev-guide/cli-structure.md#출력-절)과 ID가 든 필드를 알려 준다. `-h`는 전과 같이 짧다. `tasty debug` 아래 명령과 플러그인이 추가한 명령은 빠진다.
- (BREAK) `tasty agent workflow-retry <실행 id> <자리 id>`와 `task-retry`가 고른 자리와 함께 [그 뒤의 자리를 모두 다시 돌린다](docs/design/systems/workflow.md#실패와-재시도). 전에는 고른 자리만 다시 돌렸다. 성공한 자리도 고를 수 있고, `--output <앞 자리 id>=<JSON>`으로 앞 자리의 출력 대신 읽을 값을 넣을 수 있다. 뒤 자리가 돌고 있으면 거절하므로 먼저 `workflow-cancel`로 취소한다.
- (BREAK) `session.issue`(`tasty session issue`)가 64자를 넘는 [`agent_id`](docs/dev-guide/plugin-permissions.md#agent-caller--session-token--temp-grants)를 `-32602`로 거절한다. 더 긴 이름을 쓰던 호출은 이름을 줄여야 한다. 콜론이 든 이름은 그대로 받고, 이미 발급한 세션은 바뀌지 않는다.
- macOS의 [기본 단축키](docs/features/keybindings/index.md#ui-토글--종료--변환)에 종료(Cmd+Q)가 들어갔다. 설정 파일에 `quit`이 이미 있으면(빈 값 포함) 그 값을 그대로 쓴다.
- 우클릭 메뉴가 열린 채 다른 곳을 우클릭하면 [그 한 번으로](docs/dev-guide/context-menu.md#linux-구현-gtk-3-x11-only) 열려 있던 메뉴가 닫히고 새 자리의 메뉴가 열린다. 전에는 메뉴만 닫혔다. macOS·Windows의 OS 메뉴는 바뀌지 않는다.
- 단축키나 메뉴로 연 새 탐색기 탭과 탐색기로 바꾼 surface도 [마지막에 고른 보기 방식](docs/surfaces/explorer/index.md)으로 열린다.
- 마우스 제어 배너의 [⋯ 메뉴](docs/design/systems/banner.md#더보기-컨텍스트-메뉴--mouse-capture-배너-전용)가 열려 있으면 Tab·Shift+Tab·↑↓가 메뉴의 행만 고르고, Enter·Space가 고른 행을 실행한다. 메뉴를 마우스로 열었을 때도 된다. 전에는 Tab이 메뉴 밖으로 나갔다.
- Tab이 팝업이나 스크롤 영역의 빈 배경에 서지 않는다. 화면에 표시가 없던 정지가 없어지고 다음 컨트롤로 바로 간다.
- 설정을 [가져올 때](docs/features/settings/index.md#가져오기--내보내기) 파일의 섹션에 없어서 기본값으로 돌아가는 값의 수와, 다른 동작이 같은 키를 써서 기본 단축키를 받지 못하는 동작의 수를 미리보기와 결과에 보인다. `settings.import_document`의 [응답](docs/reference/api.md)에는 `changes`·`reset`·`default_taken`이 생겼다. 언어 코드가 없는 언어 섹션을 가져오면 지금 언어를 바꾸지 않는다.
- Tasty가 꺼지는 중이라 실행하지 않은 IPC 요청의 오류(`-32000`, `host is shutting down`)에 [`data.outcome: "not_run"`](docs/architecture/shutdown-sequence.md)이 붙는다. 코드와 문구는 그대로다.
- workflow의 [`reduce` task](docs/dev-guide/agent-runner.md#reduce-task)가 custom 전략의 셸을 실행하는 중에 Tasty가 꺼지거나 러너가 멈추면, 그 회차는 다시 켜도 자동으로 다시 실행되지 않고 결과 불명(`unknown`)으로 끝난다. 전에는 셸을 처음부터 다시 실행했다. 셸의 효과를 확인한 뒤 `tasty agent task-retry`나 `task-cancel`로 정한다.
- [workflow 목록](docs/features/agent-collaboration/screens/workflow-list-popup.md)에서 취소한 실행이 건너뜀이 아니라 취소로 보이고, 상태 필터에 취소가 생겼다. workflow 화면의 선택 목록도 같은 기호를 쓴다.
- workflow 목록의 행이 좁으면 이름은 120px을 지키고 오른쪽 요약이 [정해진 순서로](docs/features/agent-collaboration/screens/workflow-list-popup.md#목록-행) 빠진다. 요약에 마우스를 올리면 전체 문구가 나온다. 모든 행에 붙던 `run` 태그는 없앴다.
- 작업의 `run` 명령이 도는 동안 Tasty가 꺼졌다 켜져도 [같은 회차가 종료 코드와 출력의 끝부분, 표지 줄을 받는다](docs/dev-guide/agent-runner.md#run-의-감독-프로세스). 전에는 결과를 잃어 `unknown`이 되거나, 네트워크에 맡긴 명령이면 한 번 더 실행됐다. 명령마다 `tasty` 프로세스가 하나 더 보인다. 그 프로세스까지 강제로 끝나거나 컴퓨터가 꺼지면 결과를 받지 못한다. 이전 버전에서 시작해 업데이트할 때까지 돌던 명령의 결과도 받지 못한다.
- 앱을 시작할 때 [번들 업데이트](docs/features/plugin-system/index.md#시작할-때-번들-업데이트) 대상인 플러그인은 검토가 끝난 뒤에 뜬다. 업데이트하면 새 버전으로, **나중에**를 누르거나 닫거나 120초 안에 확인하지 않거나 시스템 승인을 거절하면 있던 설치본으로 뜬다. 시스템 승인을 받은 뒤 설치에 실패한 플러그인은 확인 필요가 되어 다시 승인받아야 실행된다. 전에는 옛 버전이 먼저 뜬 뒤 재시작했다. 나머지 플러그인은 전과 같이 바로 뜬다.
- GPU가 없는 환경에서 GUI 빌드가 종료하지 않고 [창 없이 실행을 계속한다](docs/installation.md#gpu-요구사항). GPU 오류로 닫힌 주인 없는 플러그인 창의 `window.closed` 사유는 `crash`다.
- 활성 탭 표시가 밑줄일 때 탭과 페인의 [이동 대기 점선](docs/features/surface-move/index.md#이동-대기-표시)이 활성 탭의 표시줄 아래에서 시작한다. 전에는 점선이 표시줄을 가로질렀다.
- `port-favorites.toml` 항목의 `addr`를 생략할 수 있다. 생략하면 [번호만 지정한 즐겨찾기](docs/features/listening-ports/index.md#즐겨찾기-favorites)가 되어 어느 로컬 주소든 그 포트가 LISTEN이면 열림으로 본다. 기존 파일은 그대로 읽힌다.
- 플러그인이 CLI 하위 명령 이름으로 `help`를 선언하면 [그 하위 명령은 등록하지 않고 경고를 낸다](docs/dev-guide/plugin-development.md#cli--ipc-namespace). `help`는 호스트가 예약한 이름이다. 나머지 하위 명령은 그대로 쓸 수 있다.

### Removed

- 설정 › 일반에서 설정 마법사 다시 실행 버튼을 없앴다. 마법사는 도구 메뉴에서 다시 연다.

### Fixed

- [다른 머신에 맡긴 task](docs/features/network-nodes/index.md#남은-한계)를 취소해도 전체 취소를 지원하지 않는 0.18.0 머신에서 명령이 계속 돌며 예산을 차지하던 문제를 고쳤다.
- macOS에서 메인 윈도우를 클릭해 앞으로 가져오면 연결된 [디스플레이 윈도우](docs/features/layout-persistence/index.md)가 바로 아래로 따라온다. 메인 윈도우를 복원하거나 다시 열면 포커스가 메인 윈도우에 남는다.
- Windows에서 [전처리·후처리·풀 스크립트](docs/dev-guide/agent-runner.md)가 시작하자마자 띄운 프로세스도 취소하거나 시간이 초과되면 함께 끝난다. 프로세스 묶음(job)을 만들거나 자식을 묶음에 넣거나 깨우지 못하면 명령을 실행하지 않고 시작 실패로 보고한다.
- Windows에서 터미널 세션이 플러그인 실행 파일을 사용 중이면 [번들 업데이트나 플러그인 창에서의 제거](docs/features/plugin-system/index.md#설치-승인과-실행-전-대조)가 액세스 거부로 실패하던 문제를 고쳤다. 열려 있던 세션은 계속 동작한다.
- 터미널에서 `(https://example.org/a(b))`처럼 괄호로 감싼 주소만 선택해 복사하면 바깥 괄호를 빼고 주소 안의 괄호는 유지한다.
- 원격 워크스페이스에서도 스크린샷을 내 컴퓨터의 클립보드에 이미지와 경로로 복사한다. 연속 캡처는 로컬 대기열에 보관한다. 원격 터미널에 붙여넣을 때만 이미지를 전송한다. [스크린샷을 클립보드로](docs/features/remote-screenshot-clipboard/index.md)

- 다른 머신이 새 작업을 받을지 정하는 동안, 그 머신에 이미 맡긴 실행의 상태 조회와 취소가 `not sent`로 실패하던 문제를 고쳤다. 제출은 [채널을 따로 쓴다](docs/features/network-nodes/index.md#통신-길).
- 여러 자리를 한 머신에 맡긴 workflow에서 한 자리가 실패하면 그 머신의 실행이 [밖의 결과를 기다리며](docs/design/systems/workflow.md#같은-머신-연결) 끝나지 않던 문제를 고쳤다. 맡긴 task가 사라진 실행도 마스터가 닫는다.
- macOS에서 메모리가 가장 부족할 때 [메모리 압박 보류](docs/dev-guide/agent-runner.md#장비-예산)가 풀려 예산을 정한 장비가 새 작업을 시작하던 문제를 고쳤다. 이제 macOS 커널의 메모리 압박 수준으로 판정한다.
- Tasty를 다시 켠 직후 복원된 터미널에서 실행된 `tasty` 명령이 이전 포트로 연결하다 실패해 에이전트 세션이 복원되지 않던 문제를 고쳤다. 명령은 Tasty가 요청을 받을 수 있을 때까지 [최대 10초 기다린다](docs/features/remote-attach/index.md#남은-포트-파일).
- 원격 워크스페이스에서 탭 순서를 바꿀 때, 서버에서 앞의 탭이 먼저 닫혔으면 [고른 탭이 아닌 다른 탭이 옮겨지던](docs/features/remote-attach/index.md) 문제를 고쳤다. 서버와 클라이언트가 모두 새 버전이어야 한다.
- 원격 Tasty가 느려 workspace 만들기의 답이 늦을 때 실패로 알리고, 다시 만들면 하나 더 생기던 문제를 고쳤다. 이제 [처음 요청의 결과를 다시 물어](docs/features/remote-attach/index.md#원격-요청-채널) 30초까지 기다린다.
- 원격 워크스페이스 조회를 시작하지 못했을 때 영어 내부 오류 대신 표시 언어의 안내를 보인다.
- `window.open`으로 연 플러그인 창을 만들지 못하면 플러그인이 `window.closed`(사유 `crash`)를 받는다.
- `tasty plugin disable`을 하면 [도구 메뉴](docs/features/tools-menu/index.md)와 명령 팔레트에서 그 플러그인의 항목이 바로 사라진다.
- 부팅 오류 화면에서 트레이의 종료를 골라도 실패 종료 코드(1)로 끝난다. macOS의 "이미 사용 중인 홈" 화면에서도 앱 메뉴와 Cmd+Q로 끝낼 수 있다.
- 설정 `[memory]`의 `entry_max_mb`와 `regular_quota_mb_total`이 0처럼 너무 작으면 [하한으로 올리고 경고한다](docs/design/systems/memory.md). 전에는 작업의 결과를 저장하지 못했다.
- [첫 실행 설정](docs/features/settings/index.md#첫-실행-설정)의 저장이 실패하면 그 값이 다음 저장에 섞이지 않는다.
- 설정·플러그인·프리셋 창을 열거나, 테마 파일이 없어진 뒤 새 창을 열 때 다른 창의 테마가 이전 색으로 돌아가던 문제를 고쳤다.
- 웹 화면에서 우클릭 메뉴가 첫 번째 우클릭에 뜨지 않던 문제를 고쳤다.
- 열린 팝업 위를 우클릭했을 때 아래 탐색기나 플러그인 화면의 메뉴가 뜨던 문제를 고쳤다.
- 마우스 제어 배너의 메뉴가 창 크기를 바꿔도 ⋯ 버튼을 따라간다. 메뉴가 열려 있는 버튼은 툴팁을 띄우지 않는다.
- 메뉴 항목이 화면 읽기 프로그램에 이름을 알린다.
- 설정 › 단축키 › 서브 이벤트에서 보낼 키 칸과 × 버튼이 옆 컨트롤보다 아래로 내려가던 문제를 고쳤다. 탐색기 도구 줄의 주소창도 같은 까닭으로 내려가 있어 함께 맞췄다. 알 수 없는 키의 안내는 줄 아래에 나오고 그 키를 함께 보여 준다.
- 설정 › 단축키 › [서브 이벤트](docs/features/keybindings/index.md#sub-events-서브탭)에서 줄에 들어갈 폭이 없으면 보낼 키 칸이 오른쪽으로 넘치거나 라벨이 컨트롤 위로 올라가던 문제를 고쳤다. 이제 보낼 키 칸이 다음 줄로 간다.
- 플러그인 팝업이 픽셀 사이에 놓여 글자가 흐려지던 문제를 고쳤다. markdown 대용량 확인 팝업처럼 좁은 영역 가운데에 뜨는 팝업에서 보였다.
- Linux에서 창 하나가 [화면을 받지 못하는 상태](docs/dev-guide/gpu-rendering.md#시간-초과가-난-표면의-획득은-다른-스레드에서-한다-linux)로 남으면 다른 창의 입력과 그리기, 원격으로 연결한 화면이 2초마다 1초씩 멈추던 문제를 고쳤다. 처음 한 번은 1초 멈출 수 있다.
- 터미널 검색 막대를 연 채 화면 내용이 바뀌면 찾은 위치와 개수를 다시 맞춘다. 전에는 이전 화면의 위치로 이동했다.
- macOS·Linux의 bash 탭이 사용자의 로캘을 `en_US.UTF-8`로 덮고 `PATH` 맨 앞에 `/usr/local/bin:/usr/bin:/bin`을 넣던 문제를 고쳤다. `en_US.UTF-8`이 없는 Linux에서 셸을 열 때마다 나오던 `setlocale` 경고도 사라진다. 이제 [로캘이 UTF-8이 아닐 때만 `LANG`을 정하고](docs/surfaces/terminal/index.md#bash-의-로캘과-path) `PATH` 앞에 그 경로를 넣지 않는다.
- macOS에서 Finder·Dock으로 띄운 Tasty의 bash 탭이 `/usr/local/bin`과 Homebrew처럼 `/etc/paths`·`/etc/paths.d`에 적힌 폴더의 도구를 찾지 못하던 문제를 고쳤다. 이제 [로그인 셸이 더하는 `PATH` 항목](docs/surfaces/terminal/index.md#bash-의-로캘과-path)을 넣는다.
- 서브 이벤트의 [키 보내기](docs/features/keybindings/index.md#sub-events-서브탭)가 디스플레이 윈도우의 Markdown·HTML 화면에 닿지 않던 문제를 고쳤다. 예를 들어 메인 윈도우에서 누른 조합으로 옆 윈도우의 문서를 넘길 수 있다.
- 레이아웃 복원을 끈 채 [손상된 슬롯](docs/features/layout-persistence/index.md#손상된-journal-기록의-적재)을 피해 새 슬롯으로 시작하면, 아직 가져오지 않은 이전 형식 레이아웃 파일(`layouts/NN.json`)이 나중에 복원을 켜도 열리지 않던 문제를 고쳤다. 손상된 슬롯이 있는 동안 그런 파일을 가져오면 레이아웃 저장소가 멈추던 문제도 고쳤다.
- 실패한 workflow 자리를 다시 실행할 때 7일이 지난 task 실행 기록이 함께 정리되면 그 자리가 끝나지 않고 남던 문제를 고쳤다. 이제 까닭을 적고 [자리를 실패로 끝낸다](docs/design/systems/workflow.md#실패와-재시도).
- 가져오기나 내보내기 전에 저장하지 않은 변경을 묻는 창이 설정 창보다 커져 버튼이 보이지 않던 문제를 고쳤다.
- 복사·붙여넣기·잘라내기를 따르게 한 플러그인 명령이 하나라도 있으면 단축키를 설정 파일로 내보내지 못하던 문제를 고쳤다.
- 원격 attach로 연 터미널에서 Codex 같은 프로그램을 끝내면 셸 프롬프트에 `1;2c` 같은 글자가 입력되던 문제를 고쳤다. 터미널 조회에 서버와 attach한 쪽이 둘 다 답하던 것을 서버만 답하게 했다.
- 줄마다 따로 출력되어 여러 줄로 나뉜 링크(예: Codex 로그인 주소)에 링크 열기 수식키를 누르고 마우스를 올리면 한 줄만 강조되던 문제를 고쳤다. [같은 링크가 이어진 줄](docs/features/terminal-link/index.md#소프트-wrap멀티라인-링크)을 모두 강조한다.
- 기존 agent 세션에 [지시를 보내기 전이나 보내는 순간](docs/dev-guide/agent-runner.md#호스트-응답-지연) Tasty를 끄면 그 작업이 실패로 끝나던 문제를 고쳤다. 다시 켜고 러너를 시작하면 지시를 보낸다.
- `tasty send text --wait-idle`(IPC `surface.send_wait_idle`)이 원격 attach가 점유한 터미널에 글자를 쓰던 문제를 고쳤다. 이제 다른 입력처럼 거절한다.
- 원격 Tasty에 workflow 실행이 많으면 [workflow 목록](docs/features/agent-collaboration/screens/workflow-list-popup.md)에서 그 호스트의 실행이 하나도 보이지 않던 문제를 고쳤다. 양쪽이 모두 새 버전이어야 한다. 읽지 못한 원격 호스트의 이름과 이유, 다 싣지 못해 뺀 오래된 실행의 수도 목록 위에 보인다. 오늘 바뀌지 않은 실행의 시각에는 날짜가 붙고, 마스터가 자기에게 맡긴 task의 이름 없는 실행은 목록에 나오지 않는다.
- `terminal.broadcast`가 child의 셸을 차례로 띄우는 동안 탭 선택 등으로 먼저 셸이 뜬 child를 빠뜨리던 문제를 고쳤다.
- workflow의 [`reduce` task](docs/dev-guide/agent-runner.md#reduce-task)가 custom 전략의 셸을 실행하는 동안 러너의 다른 task가 진행하지 못하던 문제를 고쳤다.
- 화면이 멈춘 동안 플러그인이 창이 필요한 호출(`popup.show`, `window.open`, `banner.open` 등)이나 `window.undeclare`를 보내 두면, 그 뒤에 온 CLI와 외부 IPC 요청이 화면이 풀릴 때까지 답을 받지 못하던 문제를 고쳤다. 이제 외부 요청이 그 플러그인 호출보다 먼저 답을 받을 수 있어 [둘 사이의 접수 순서](docs/architecture/ipc-server.md)는 보장하지 않는다.
- 한 머신에 함께 맡긴 task 가운데 하나를 취소한 뒤 마스터가 꺼진 동안 결과를 쥔 허브가 네트워크를 떠나면, 마스터를 다시 켰을 때 취소한 task와 끝난 task까지 모두 다시 돌던 문제를 고쳤다. 이제 [실행을 멈추느라 취소한 때만](docs/design/systems/workflow.md#같은-머신-연결) 다시 돌린다. 마스터와 맡은 머신이 모두 새 버전이어야 한다.
- 입력을 표준 입력으로 받지 않는 [`run` 명령](docs/dev-guide/agent-runner.md#실행할-때)이 Tasty의 표준 입력을 물려받아 끝나지 않을 수 있던 문제를 고쳤다. 이제 빈 입력을 받는다.
- 단축키 도움말 패널을 창 오른쪽 아래 끝에 붙이고 크기 조절 그립을 끌면 패널 대신 창 크기가 바뀌던 문제를 고쳤다(Windows·Linux). [겹친 자리에서는 그립이 이긴다](docs/features/window-chrome/index.md#리사이즈-엣지-위젯-우선순위-단일-모델).
- [튜토리얼](docs/features/tutorial/index.md) 주제 목록에서 Tab이 첫 주제 행에 걸려 아래의 처음부터·이어하기 버튼에 닿지 않던 문제를 고쳤다. 주제 행은 Tab으로 서지 않고 위아래 키로 고른다. 처음부터 버튼에 포커스를 두고 Enter를 누르면 저장된 위치가 아니라 처음부터 시작한다.
- GPU를 준비하지 못하거나 실행 중 GPU 오류(메모리 부족 포함)가 나면 Tasty가 끝나던 문제를 고쳤다. 터미널·IPC·workflow는 계속 돌고, 창은 모두 닫혔다가 메인 창과 디스플레이 창이 [다시 열린다](docs/dev-guide/gpu-rendering.md#gpu-오류와-창-다시-열기). 모달과 플러그인 창은 다시 열리지 않는다.
- 맡은 작업이 끝난 직후 그 머신이 네트워크에서 나가거나 제외되면, 마스터가 결과를 받지 못해 끝난 작업을 다시 돌릴 수 있던 문제를 고쳤다. 나간 머신이 [통지 기간 동안](docs/features/network-nodes/index.md#소속-해제) 끝난 결과를 올린다. 이미 취소를 받아 멈춘 작업도 1분을 기다리지 않고 멈춘 것으로 확인된다. 마스터와 나간 머신, 그 사이의 허브가 모두 새 버전이어야 한다.
- 포트 조회가 실패하면 [포트](docs/features/listening-ports/index.md#스캔-상태-머신)가 "포트 없음" 대신 조회 실패를 보인다. Linux에서 IPv4·IPv6 소켓 표 가운데 하나만 읽지 못해도 실패로 본다.
- workflow 상세가 출력이 잘렸을 때 [버린 양](docs/surfaces/workflow-graph/screens/graph.md#ui-요소-인벤토리)을 알린다. 출력을 통째로 비운 task도 출력이 없던 것처럼 보이지 않는다.

## [0.18.0] - 2026-12-25

### Added

- 튜토리얼 심화단계에 [네트워크로 여러 컴퓨터에 일 나누기](docs/features/tutorial/index.md#네트워크-주제)를 추가했다. 네트워크를 이미 구성한 경우, 아직 구성하지 않은 경우, 컴퓨터가 한 대뿐인 경우 가운데 고르면 그에 맞춰 안내한다. 구성과 맡긴 일의 결과는 실제 상태를 읽어 확인한다. 이때 한 구성과 연습 워크스페이스는 튜토리얼이 끝나도 남는다.
- [task 정의](docs/design/systems/workflow.md#정의-형식)를 따로 저장하고 여러 workflow 정의에서 id로 가리킬 수 있다. `tasty agent task-def-save`·`task-def-list`·`task-def-get`·`task-def-delete`로 다루고, 정의의 자리에 `"task": "<task id>"`를 적는다. 같은 id로 다시 저장하면 다음 실행부터 새 내용을 쓴다. 저장한 정의나 실행 기록이 쓰는 task는 지울 수 없다. `tasty agent task-create --task <id>`는 저장한 task 하나를 실행한다.
- `tasty agent workflow-cancel`·`workflow-retry <실행 id> <자리 id>`로 workflow 실행의 자리 하나를 취소하거나 [다시 실행한다](docs/design/systems/workflow.md#실패와-재시도).
- `tasty agent task-create`에 `--local`(이 머신에서 실행)과 `--label <라벨>`(돌릴 머신이 가져야 하는 라벨)을 추가했다.
- 여러 자리의 결과를 합치는 `reduce` task는 자리의 `"records": {"records_of": ["a", "b"]}` 연결로 합칠 자리를 정한다. 한 task를 여러 workflow에서 다른 자리와 이어 쓸 수 있다.
- `tasty tool network decline-new on`으로 그 머신이 네트워크의 [새 작업을 한동안 받지 않게](docs/features/network-nodes/index.md#임시-거부) 할 수 있다. 이미 맡은 작업은 끝까지 돌고 네트워크에도 그대로 속한다. `off`로 끄며, Tasty를 다시 시작하면 꺼져 있다.
- 네트워크로 넘긴 workflow의 [상태와 결과](docs/reference/api.md#넘긴-제출의-조회와-로컬-실행)를 제출한 머신에서 `tasty tool network handed-over [<순번>]`으로 볼 수 있다. 마스터의 답은 주기 통신에 실려 오므로 조금 뒤에 다시 실행한다.
- 아직 위로 보내지 않은 제출을 `tasty tool network pending run-local <순번>`으로 [그 머신에서 실행](docs/features/network-nodes/index.md#로컬-실행과-기록-넣기)할 수 있다. 끝난 실행은 `tasty tool network record-add <실행 id>`로 마스터의 실행 기록에 넣으며, `workflow-get`이 돌았던 머신을 보인다. 네트워크 밖에서 제출할 때의 경고도 이 명령을 안내한다.
- 네트워크에서 나간 머신(스스로 나감, 마스터 거부, 해제, 제외)에 맡겼던 작업은 [멈춘 것을 확인한 뒤](docs/features/network-nodes/index.md#멈춤의-전달) 새 회차로 다시 시작한다. 앞 회차는 `run_stopped`로 남고, 그 머신에 닿지 못해 확인하지 못했으면 `run_unconfirmed`(까닭 `stop_unconfirmed`)로 남는다.
- [네트워크 노드](docs/features/network-nodes/index.md)의 첫 부분을 추가했다. 머신마다 역할(`master`·`hub`·`leaf`)과 라벨을 `tasty tool network role`·`labels`로 정하고, 마스터에서 `tasty tool network configure`를 실행하면 머신 목록의 머신에 구성 요청을 보내 그래프를 저장한다. `tasty tool network show`가 그 그래프를 보인다. 허브는 받은 구성 요청을 자기 머신 목록의 머신에 다시 보내므로 허브 아래의 머신도 그래프에 들어온다. `tasty tool network exclude add|remove|list`로 구성에서 뺄 기기를 정하고, `configure --max-response`로 구성 응답의 크기 제한(64 KiB~1 MiB)을 준다. 구성이 성공하면 "연결됨" 노드마다 소속 정보가 저장되고(`tasty tool network membership`), 구성에서 빠지거나 제외된 노드는 해제를 받는다. 한 머신은 한 네트워크에만 속해, 다른 마스터의 구성에는 "다른 네트워크 소속"으로 답한다. `configure --under <기기 ID>`는 그 노드 아래만 다시 구성하고, `labels refresh [<기기 ID>]`는 마스터가 노드에 라벨을 다시 묻는다. 허브 아래의 노드로 가는 요청은 허브가 한 칸씩 넘긴다. 마스터와 허브는 흐름상 하위를 `[network] poll_interval_ms`(기본 1초)마다 당긴다. 노드의 "위로 올릴 목록"은 꺼져도 남고 한 칸씩 올라가 마스터가 한 번만 처리하며, `tasty tool network pending`이 목록과 실어 보낸 기록을 보인다. 주기 통신 스레드는 마스터이거나 네트워크에 속한 동안, 그리고 네트워크에서 나간 뒤 맡은 작업을 멈추고 이탈을 알리는 동안에만 돈다. 머신 목록을 읽지 못한 허브와 답하지 못한 노드의 아래는 해제하지 않고 앞 구성의 값을 둔다. `tasty tool network reject add|remove|list`로 편입을 거부할 마스터를 정하고, `tasty tool network membership leave`로 스스로 네트워크에서 나간다. 노드가 거부하거나 나가거나 소속을 잃은 것, 하위 연결에 다른 기기가 나타난 것은 구성 명령 없이 주기 통신으로 마스터에 닿아 그래프가 다시 계산된다. 닿지 못한 해제는 적어 두었다가 30초마다 다시 보낸다. 실행 중인 Tasty나 `tasty tool remote-profile`로 접속 프로필을 저장하면 마스터와 네트워크에 속한 허브는 그 프로필의 연결을 한 번 열어 다른 기기가 나타났는지 확인한다. `local`이 아닌 workflow의 `run`·`agent` 작업은 네트워크에 연결된 머신 가운데 하나에서 돌며, 허브를 거쳐야만 닿는 머신도 후보다. 라벨은 각 머신이 자기 설정에 적은 것을 보고, 받을 수 있는 머신이 여럿이면 설정 `[network] placement_weight`의 가중치 식이나 추첨으로 고른다. 마스터는 자기 자신을 머신 목록에 한 번 올린다. 자기 자신에게 작업을 맡기지 않으려면 `tasty tool machine remove this-machine`으로 뺀다.
- [네트워크에 맡긴 작업](docs/dev-guide/agent-runner.md)은 마스터나 허브, 맡은 머신이 어떻게 꺼졌다 켜져도 이어진다. 꺼진 머신에서 돌던 `run` 명령은 끝난 뒤 한 번 더 실행될 수 있다. [네트워크에서 나간 뒤 끄면](docs/architecture/shutdown-sequence.md#네트워크-작업) 이어받지 않고 새 회차로 다시 시작한다. 맡은 머신에서 실행 결과를 확인할 수 없게 되면 그 회차를 `run_unconfirmed`로 남기고 새 회차를 연다. 이때 앞 회차의 명령이 이미 돌았거나 아직 돌고 있을 수 있다. 마스터의 풀 요소를 쥔 작업은 새 회차를 열지 않고 결과 불명(`unknown`)으로 끝난다. 실패한 명령의 stdout·stderr [끝부분](docs/reference/api.md#task-실행의-보기)은 마스터의 실행 기록에도 남는다. 성공한 명령의 것은 맡은 머신에만 남는다.
- `tasty agent task-get`과 `workflow-get`이 다른 머신에 맡긴 작업의 [머신 이름과 기기 ID](docs/reference/api.md#에이전트-협업-agent)를 보인다(IPC 응답의 `placed_on`).
- [자원 풀](docs/features/agent-collaboration/index.md#자원-풀)을 추가했다. 풀마다 요소의 고정 목록이나 요소를 만들고·읽고·준비하고·지우는 스크립트를 등록하면, Tasty가 빈 요소를 골라 작업의 입력 필드나 터미널 하나에 잇고 작업이 끝나거나 터미널이 닫히면 돌려받는다. 작업은 `pool_element` 타입 입력으로 요소를 받는다. 뒤 작업이 그 요소를 입력으로 받게 정의하면(`from_task` … `read: "element"`), 앞 작업이 성공으로 끝날 때 요소가 풀로 돌아가지 않고 뒤 작업으로 넘어간다. 네트워크에 맡길 때도 두 작업은 항상 [같은 머신에서](docs/design/systems/workflow.md#같은-머신-연결) 돈다. 터미널은 `tasty agent pool-acquire`·`pool-release`로 받고 돌려주며(`pool-acquire`는 요소를 받지 못하면 0이 아닌 종료 코드로 끝난다), `workflow-run --input-element`로 받아 둔 요소를 작업에 넘긴다. 정의는 `pool-def-save`·`pool-def-list`·`pool-def-delete`로, 상태와 문제 표시는 `pool-list`·`pool-clear-fault`로 다룬다.
- `agent.budget_list`가 새 agent 세션 하나의 종류별 사용량 값을 [`sessions`](docs/dev-guide/agent-runner.md#장비-예산)로 싣는다.
- [이름 붙인 한도](docs/features/agent-collaboration/index.md#장비-예산과-이름-붙인-한도)를 추가했다. `tasty agent budget-set --limit <이름>=<양>`(설정 `[agent.budget_limits]`)으로 머신마다 한도를 정하고, 작업이 `metadata.resources.limits`에 쓰는 양을 적으면 쓰는 양의 합이 한도를 넘지 않게 실행한다. 작업의 `metadata.on_unavailable`은 풀 요소나 예산·한도를 바로 받지 못할 때 기다릴지 실패할지를 정한다. 작업은 풀 요소·한도·예산을 모두 받을 수 있을 때 한꺼번에 차지하고, 기다리는 동안에는 새로 받은 요소나 예약을 쥐지 않는다.
- 설정을 [문서 파일로 내보내고 다른 기기에서 가져올 수 있다](docs/reference/api.md). 명령은 `tasty settings export`·`import`·`import-recovery`이고, 가져오기가 중간에 끊기면 다음에 시작할 때 이전 설정으로 되돌린다.
- 설정 창의 General › Import / Export에서 [설정 파일](docs/features/settings/index.md#가져오기--내보내기)을 내보내고 가져온다. 넣을 섹션을 고르고, 가져오기 전에 섹션마다 무엇이 바뀌는지 본다.
- 데스크톱 앱을 시작할 때 [기본 제공 플러그인의 업데이트와 새 플러그인](docs/features/plugin-system/index.md#시작할-때-번들-업데이트)을 함께 확인하고 설치를 미룰 수 있다.
- Workflow가 여는 [새 agent 세션](docs/dev-guide/agent-runner.md#새-세션-옵션)에 provider 옵션을 지정하거나 앞 단계의 결과로 선택할 수 있다.
- 원격 워크스페이스의 workflow 그래프도 [예산을 기다리는 작업](docs/surfaces/workflow-graph/screens/graph.md#예산을-기다리는-task)과 그 이유를 보인다. 원격 쪽 Tasty도 이 버전 이상이어야 한다.
- 창이 그리는 surface의 크기가 바뀌면 `surface.resized` 이벤트를 발행한다. 시점과 간격은 [이벤트 카탈로그](docs/reference/event-catalog.md#surface-scopesurface)에 있다.
- surface에 프로세스를 띄우면 pid와 실행한 명령을 담은 [`process.started`](docs/reference/event-catalog.md#process-scope-표시) 이벤트를 발행한다. 셸에 친 내용은 담지 않는다.
- 확장 플러그인의 상태가 바뀌면 `extension.activated`·`extension.pending`·`extension.conflict`를, 도구 메뉴의 항목을 실행하면 `tool.invoked`를 발행한다. 조건과 값은 [이벤트 카탈로그](docs/reference/event-catalog.md#plugin--extension--tool-scopesystem)에 있다.
- 터미널이나 플러그인 surface에서 IME 조합을 시작하고 끝내면 `ime.composition_start`·`ime.composition_end`를 발행한다. 확정한 문자는 비밀번호일 수 있어 [싣지 않으므로](docs/reference/event-catalog.md#ime--theme--language--notification--hook--system) 확정과 취소를 구별할 수 없다.
- 로컬 workspace에서 분할 비율이 바뀌면 `split.ratio_changed` 이벤트를 발행한다. divider 끌기를 놓을 때 한 번 나가며, 원격 workspace를 연 mirror에서는 나가지 않는다. payload는 분할 트리를 가진 workspace 또는 탭의 ID와 트리 안의 경로다. 자세한 조건은 [이벤트 카탈로그](docs/reference/event-catalog.md#tab--pane--split-scopesystem)에 있다.
- agent 작업이 앞 작업의 세션을 이어받을 때(`"kind": "from_input"`)도 [`close_when_done`](docs/dev-guide/agent-runner.md#agent-task)을 적어, 작업이 끝나면 그 세션을 닫을 수 있다. 사용자가 연 세션은 닫지 않는다.
- 자리가 여럿인 workflow에도 [바로 받을 수 있을 때만 도는 작업](docs/design/systems/workflow.md#실패와-재시도)(`workflow_admission: "try"`)을 둘 수 있다. 제출하자마자 열리는 자리가 그것 하나여야 한다.
- 자리에 `same_machine_as`를 적으면 앞 자리와 [같은 머신에서](docs/design/systems/workflow.md#같은-머신-연결) 돈다. 풀 요소나 agent 세션을 넘겨받는 자리는 적지 않아도 넘긴 자리와 묶인다. 묶인 자리들은 머신 하나에 함께 맡겨지고, `workflow-cancel`은 그 가운데 하나만 멈춘다. 다시 실행하면 함께 맡긴 자리가 모두 다시 돈다.

### Changed

- [출력 observer](docs/features/terminal-output/index.md#스트리밍-옵저버)의 `dropped`는 이제 처리가 밀려 파싱하지 않고 버린 줄의 수다. 밀린 줄이 옵저버마다 8 MiB를 넘을 때부터 버린다. 전에는 파싱한 항목 256개가 밀리면 버렸다. `total_in`·`total_out`·`dropped`는 출력보다 조금 늦게 반영된다.
- `pty.spawn`에 없는 폴더를 `cwd`로 주면 홈에서 띄우지 않고 [`cwd does not exist`로 실패한다](docs/features/headless-pty/index.md#인터페이스).
- 자기 인스턴스를 상대로 한 `remote.offer_*` 요청은 바로 거절되지 않고 접수된 뒤 실행이 `cannot offer to this instance`로 실패한다.
- 등록한 뒤 바뀌었거나 읽을 수 없는 스크립트의 자동실행 경고는 실행 차례가 됐을 때 뜬다. 그 사이 같은 이벤트가 다시 오면 다른 자동실행처럼 한 번 건너뛴다.
- (BREAK) workflow 정의를 저장하거나 실행하면 안에 적힌 task를 데이터 폴더의 `tasks`에 따로 저장하고 정의에는 task id를 적는다. 전에 저장한 정의는 실행되지 않으므로 `workflow-def-save`로 다시 저장한다. `workflow-submit`·`workflow-run`의 `--task`는 없앴다. task 하나만 실행하려면 `task-def-save`로 저장하고 `task-create --task <id>`를 쓴다.
- (BREAK) workflow 실행과 task 실행의 기록을 나누고 workspace 밖에 [저장한다](docs/design/systems/workflow.md#v2-실행-모델). workspace를 지워도 실행은 남아 끝까지 돌고 `workflow-list`에 나온다. 이 버전 전에 만든 task와 workflow 실행은 읽지 않는다. 필요한 workflow는 다시 제출한다.
- (BREAK) `tasty agent task-create`는 job 하나와 자리 하나인 workflow 실행을 만든다. 답은 실행 id(`run_id`)이고, `task-get`·`task-await`·`task-cancel`·`task-retry`가 받는 task 실행 id는 자리가 시작한 뒤 `task_run`에 있다. `--depends-on`·`--on-failure`·`--reserved-for-fallback`은 없앴다. 순서와 실패 처리는 workflow 정의에 적는다.
- (BREAK) `tasty agent task-graph`·`task-graph-submit`·`task-delete`·`task-purge`와 IPC `agent.task_graph`·`task_graph_submit`·`task_graph_validate`·`task_delete`·`task_purge`를 없앴다. 그래프는 `workflow-submit`으로 제출하고 `workflow-get`으로 보며, 끝난 실행은 `workflow-delete`로 지운다. 끝난 지 7일 된 기록은 저절로 지워진다.
- (BREAK) workflow의 id는 실행 id 그대로다. 앞에 붙던 `w:`를 스크립트에서 지운다. `metadata.workflow`나 의존 관계로 묶던 workflow는 목록에 나오지 않는다. 실행의 task는 `<실행 id>.<id>` 대신 실행 id와 자리 id로 가리킨다. `agent.workflow_list`·`workflow_get`·`workflow_report`의 [응답 모양](docs/reference/api.md#에이전트-협업-agent)이 바뀌고, `task-list`와 `workflow-list`는 `--workspace`를 받지 않는다.
- (BREAK) task 정의에서 앞 task의 결과를 `${task.<id>.output}`으로 넣던 표기와 `Reduce`의 `inputs`를 없앴다. 값은 자리의 [`bindings`](docs/design/systems/workflow.md#입력과-출력의-연결)로 잇는다.
- 명령을 [시작하는 중](docs/dev-guide/agent-runner.md#호스트-재시작-후-정리--핸들-영속)에 Tasty가 꺼진 작업은 다시 켜도 자동으로 다시 돌지 않고 결과 불명(`unknown`)으로 끝난다. 명령이 이미 돌았을 수 있기 때문이다. 효과를 확인한 뒤 `tasty agent task-retry`나 `task-cancel`로 정한다. 네트워크에 맡긴 작업이면 마스터가 새 회차를 연다.
- 저장소(`memory.db`)를 열지 못해 임시 저장소로 켜진 Tasty는 찾는 workflow 실행이 없을 때 없다고 하지 않고 [알 수 없다는 오류](docs/reference/api.md#workflow-명령의-거절)(`-32603`)로 답하며, 네트워크에서 작업을 맡지 않는다.
- workflow 목록과 그래프는 완료 수를 task 대신 job으로 센다. 종류 태그 `keyed`·`connected`와 그래프의 순환 배너는 없앴다. 원격 workflow도 job 틀과 함께 보인다.
- (BREAK) task 러너는 호스트에 하나다. `tasty agent task-run`(IPC `agent.task_run`)은 `--workspace`를 받지 않고, workspace를 지우거나 창을 닫아도 러너가 멈추지 않는다. 러너는 지금처럼 시작한 뒤 `task-run --action start`로 켠다. `task-get`·`task-await`·`task-cancel`·`task-retry`·`task-set-result`·`task-answer`·`workflow-delete`는 id만 받는다. 스크립트에서 이 명령들의 `--workspace`를 지운다.
- (BREAK) `local`을 적지 않은 workflow는 [네트워크 workflow](docs/features/agent-collaboration/index.md#workflow와-task)다. 네트워크의 마스터가 아닌 머신에 제출하면 거기서 돌지 않고 마스터로 넘어가며, 네트워크에 속하지 않은 머신에서는 경고와 함께 남아 저절로 돌지 않는다. 제출한 머신에서 돌리려면 정의에 `"local": true`를 적거나 `tasty agent task-create --local`을 쓴다. `workflow-submit`·`workflow-run`·`task-create`가 넘긴 제출의 [답](docs/reference/api.md#넘긴-제출의-답)에는 `run_id`가 없다.
- (BREAK) 머신 한 대로 쓰던 workflow를 `local` 없이 계속 쓰려면 그 머신의 [역할을 `master`로](docs/design/systems/workflow.md#머신-한-대로-쓸-때의-권장-설정) 정한다: `tasty tool network role master`.
- (BREAK) task의 `placement`를 없앴다. 적은 정의는 모르는 항목으로 거절된다. `"placement": "network"`는 지우고, `"placement": "local"`은 `"local": true`로 바꾸고 workflow에도 `"local": true`를 적는다. 머신 목록에서 직접 골라 맡기던 방식도 없어져, 다른 머신에 맡기려면 [네트워크](docs/features/network-nodes/index.md)를 구성한다.
- (BREAK) [머신 목록](docs/features/machines/index.md)의 라벨과 `tasty tool machine add --label`을 없앴고, `machine list`·`status`의 출력에 `labels`가 없다. 저장돼 있던 라벨은 읽지 않는다. 각 머신에서 `tasty tool network labels set`으로 라벨을 다시 적는다.
- (BREAK) 모든 task는 호스트마다 하나 있는 [workflow workspace](docs/dev-guide/agent-runner.md#workflow-workspace)에서 돈다. `tasty agent task-create`·`workflow-submit`·`workflow-run`은 `--workspace`를 받지 않고, IPC 요청의 `workspace_id`와 정의의 명령 안에 적은 `workspace_id`는 거절한다. 스크립트와 정의에서 그 인자와 필드를 지워야 한다. 다른 머신이 맡긴 작업도 `remote-tasks` workspace가 아니라 맡은 머신의 workflow workspace에서 돈다.
- (BREAK) barrier는 workspace가 아니라 호스트에 속한다. 이름은 호스트 전체에서 하나이고, `tasty agent barrier-create`·`barrier-signal`·`barrier-state`·`barrier-await`·`barrier-list`·`barrier-delete`는 `--workspace`를 받지 않는다. IPC `agent.barrier_*` 요청의 `workspace_id`는 거절하고, 응답과 `agent.barrier_closed` 이벤트에서 `workspace_id`가 빠진다. 스크립트에서 그 인자를 지워야 한다. 이 버전 전에 만든 barrier는 옮기지 않으므로 다시 만들어야 한다. workspace가 닫혀도 barrier를 기다리는 작업은 이어진다.
- workflow workspace는 닫거나 다른 창으로 옮길 수 없고, `tasty list workspaces`와 `tasty list tree`에 `[workflow]`로 표시된다. 데스크톱 앱에서는 메인 창에 나오지 않으며 도구 메뉴의 "Display windows…" 목록에서 열어 본다. 그 창을 닫아도 안의 터미널과 작업은 계속 돈다. 저절로 만들어지는 그 workspace의 첫 터미널과, 다시 시작해 복원하는 그 workspace의 터미널에는 `general.startup_command`를 보내지 않는다.
- workflow 목록 팝업은 이 머신의 workflow를 모두 보이고 "이 워크스페이스만" 토글이 없다. 지운 workspace에서 돌던 workflow도 나온다.
- (BREAK) headless 빌드도 다시 시작하면 [저장된 구성의 모든 workspace를 같은 ID로 복원한다](docs/features/layout-persistence/index.md#슬롯-배정). 전에는 매번 빈 workspace 하나로 시작했다. 그 workspace의 task와 맡은 실행도 데스크톱 앱과 같은 규칙으로 이어지고 runner는 꺼진 채 시작한다. 설정을 바꾸지 않은 headless는 다음 시작부터 이전 workspace가 돌아온다. 전처럼 빈 상태로 시작하려면 설정 파일에 `general.restore_layout = false`를 둔다. `system.info`의 `layout_slot`은 headless에서 `null` 대신 잡은 슬롯 번호를 답하고, 복원 설정이 무시된다는 시작 경고는 없앴다.
- 워크스페이스 우클릭 메뉴의 ["카테고리로 이동"](docs/features/workspace-category/index.md)이 하위 메뉴로 펼쳐진다. 카테고리가 늘어도 메뉴가 길어지지 않으며, 옮길 다른 카테고리가 없으면 비활성으로 보인다. GTK 메뉴를 열 수 없는 Linux 환경에서 Tasty가 [직접 그리는 메뉴](docs/dev-guide/context-menu.md#하위-메뉴의-펼침)도 같은 하위 메뉴를 펼친다.
- (BREAK) 플러그인 [설치 승인](docs/features/plugin-system/index.md#설치-승인과-실행-전-대조)이 관리자만 쓸 수 있는 OS 저장소에 플러그인별 승인 값을 남긴다. 데이터 폴더의 승인 기록만으로는 실행되지 않는다. 이전 버전에서 설치한 플러그인은 모두 확인 필요로 표시되며, 플러그인 창에서 현재 파일을 승인하거나 다시 설치해야 실행된다. Linux GUI의 인증은 `pkexec`를 쓴다.
- (BREAK) 플러그인 매니페스트의 [서명 판정](docs/features/plugin-system/index.md)은 Tasty에 내장된 키만 본다. 플러그인 추가 화면의 "키 신뢰 후 그래도 추가"와 `known-plugins.toml`을 없앴다. 내장 키로 확인되지 않는 플러그인은 미인증이며, 미인증 선택을 저장하지 않으므로 설치할 때마다 경고를 보고 `Add anyway` 또는 `--allow-unverified`를 골라야 한다. 남아 있는 `known-plugins.toml`은 읽지 않는다.
- [첫 실행 설정](docs/features/settings/index.md#첫-실행-설정)의 외관 단계에서 테마를 고르면 완료하기 전에 마법사가 바로 그 테마로 바뀐다. 다른 창과 저장된 설정은 완료할 때 바뀐다.
- [첫 실행 설정](docs/features/settings/index.md#첫-실행-설정)에서 플러그인을 설치할 때 OS 인증이 끝나면 "시스템 확인 대기 중…" 대신 "설치 중…"을 보인다.
- 플러그인 창의 ["플러그인 추가" 탭](docs/features/plugin-system/index.md)에서 취소 버튼은 취소할 것이 있을 때만 보인다. 취소하면 키보드 포커스가 경로 입력으로 간다.
- 플러그인 창 헤더의 닫기(X)가 다른 아이콘 버튼과 같은 색과 포커스 표시를 쓰고 UI 배율을 따른다. Tab 키는 화면 순서대로 검색 입력 다음에 X로 간다.
- 플러그인 창 헤더의 닫기(X)는 [OS 제목 줄에 닫기 버튼이 없거나, 있는지 확인되지 않는 환경](docs/features/window-chrome/index.md#플러그인-창의-닫기-버튼)에서만 보인다.
- 설정 › Appearance › Display의 [UI 배율](docs/features/settings/index.md#draft--save-모델)은 Save를 누르지 않아도 고르는 즉시 적용·저장된다. Cancel로 되돌아가지 않는다.
- 플러그인 창의 [확인 필요 탭](docs/features/plugin-system/index.md)에서 미승인 플러그인의 설명이 "이 플러그인은 승인되지 않았습니다."로 짧아졌다. 실행되지 않는다는 안내와 설치 승인 도입 전에 설치한 플러그인에 관한 설명은 뺐다.
- [포트 스캐너](docs/features/listening-ports/index.md)와 원격 도구의 셸 감지가 다른 화면과 같은 모양과 색의 로딩 표시를 쓰고, [동작 줄이기](docs/features/accessibility/index.md) 설정을 따른다.
- 승인 요청 [알림](docs/features/notifications/index.md)은 짧은 간격으로 이어져도 합치지 않고 요청마다 하나씩 남긴다.
- 플러그인이 `keyboard: none`으로 선언한 [팝업](docs/design/systems/popup.md#plugin-popup-의-실행-중-선언과-열기)은 열거나 눌러도 키보드 포커스를 받지 않는다. 누름·스크롤과 바깥 클릭 닫기는 그대로다. Esc로 닫아야 하거나 키를 받는 팝업은 `keys`나 `text`로 선언한다.
- `keyboard: none`으로 선언한 플러그인 팝업은 같은 선언의 호스트 팝업처럼 다른 팝업 아래에 그린다. 눌러도 앞으로 오지 않는다. 범위를 덮지 않고(`covers_scope: false`) 바깥 클릭으로 닫히지 않는 팝업은 겹친 WebView를 숨기지 않고 테두리까지 함께 보인다.
- Tasty가 직접 그리는 [우클릭 메뉴](docs/dev-guide/context-menu.md#tasty가-직접-그리는-메뉴)에서도 Tab과 Shift+Tab으로 항목을 옮길 수 있다.
- [도구 메뉴](docs/features/tools-menu/index.md)에서 고른 항목이 마우스를 따라가고, 양 끝에서 반대쪽 끝으로 이어진다.
- [도구 메뉴](docs/features/tools-menu/index.md)의 "새 디스플레이 윈도우"와 "디스플레이 윈도우…"가 "디스플레이 윈도우" 항목의 하위 메뉴로 들어갔다. 명령 팔레트와 단축키는 그대로다.
- Tasty가 직접 그리는 [우클릭 메뉴](docs/dev-guide/context-menu.md#tasty가-직접-그리는-메뉴)에 아이콘이 있는 항목이 하나라도 있으면 모든 항목의 글자가 같은 자리에서 시작한다.
- 창을 닫으면 그 창에서 먼저 일어난 이벤트 대부분이 `window.closed`와 Lua `window.delete.post`보다 먼저 나간다. 예외는 [이벤트 카탈로그](docs/reference/event-catalog.md#workspace--window-scopesystem)에 있다.
- (BREAK) 화면을 egui로 그리는 [플러그인](docs/dev-guide/egui-mesh-channel.md)은 이 버전의 SDK로 다시 빌드해야 한다. 이전 SDK로 빌드한 플러그인은 egui로 그린 화면·팝업·배너가 표시되지 않는다. 터미널과 WebView를 쓰는 화면은 그대로다.
- (BREAK) [원격 attach](docs/features/remote-attach/index.md#surface-단위-vs-workspace-단위)에서 egui로 그리는 화면(번들 Image 등)은 서버와 클라이언트가 모두 이 버전 이상이어야 보인다. 한쪽이 이전 버전이면 그 화면은 오류 표시 없이 빈 채로 남는다. 터미널과 다른 종류의 화면은 그대로 보인다.
- UI 글자를 그리는 엔진이 바뀌어 글자 가장자리의 농도가 조금 다르고, 배치도 조금 달라졌다. 일부 13pt 글자는 줄 높이가 0.59px 높아져 긴 목록의 아래쪽 행이 그만큼씩 밀린다. 가운데나 오른쪽으로 맞춘 여러 줄 글은 둘째 줄부터 가로 위치가 조금 다르다. 메뉴·팝업처럼 떠 있는 화면은 자리를 정수 픽셀로 맞춰, 명령 팔레트의 행처럼 1px 옮겨진 곳이 있다.
- 화면 오른쪽 끝에 닿는 긴 툴팁은 정한 폭으로 줄바꿈하고 화면 안쪽으로 왼쪽으로 옮겨진다. 전에는 가리킨 자리에 두고 남은 폭으로 줄바꿈했다.
- 앱 안의 입력칸에서 IME 조합을 취소하면 조합 중이던 글자가 지워진다. 전에는 글자가 남았다.
- 앱 안의 입력칸에서 더블 클릭이나 트리플 클릭한 채 끌면 단어나 줄 단위로 선택한다. 두 클릭의 자리가 멀면 더블 클릭으로 보지 않는다.
- 앱 안의 입력칸에서 더블 클릭과 Ctrl+방향키(macOS는 Option+방향키)가 한글 등 ASCII가 아닌 글자도 단어 단위로 다룬다. 전에는 ASCII 글자·숫자·밑줄만 단어로 봐서, 한글을 더블 클릭하면 앞뒤 단어와 빈칸까지 선택됐다.
- 앱 화면의 중국어·일본어 글에서 줄이 `，`·`？`·`）` 같은 전각 문장부호로 시작하지 않는다. 일부 화면에서 줄바꿈 자리가 바뀐다.
- [튜토리얼](docs/features/tutorial/index.md) 목록 팝업이 360×360에서 510×510으로 커져 더 많은 주제가 스크롤 없이 보인다.

### Fixed

- [설정 창](docs/features/settings/index.md)을 연 채 화면 배율이 줄면 아래 버튼 줄이 전의 큰 높이로 남던 문제를 고쳤다.
- macOS의 일본어·중국어 화면에서 [튜토리얼](docs/features/tutorial/index.md) 말풍선 제목의 윗부분이 잘리던 문제를 고쳤다.
- [튜토리얼](docs/features/tutorial/index.md) 목록에서 진행 중인 주제의 처음부터와 이어하기 버튼이 붙어 있던 것을 떼고, 이어하기를 오른쪽 끝에 둔다.
- 상대 머신의 디스크가 느리고 터미널이 많으면, [원격 workspace 만들기](docs/features/remote-attach/index.md)가 상대에는 workspace를 만들고도 답을 받지 못해 실패로 끝나는 일을 줄였다.
- 헤드리스 Tasty의 workspace를 다른 머신에서 열었을 때 그 머신의 [workflow 실행과 러너 상태](docs/dev-guide/attach-behavior.md#자식-그래프와-workflow-조회)가 5초 뒤 시간 초과로 보이지 않던 문제를 고쳤다.
- Windows에서 셸이 끝난 뒤에도 탭이나 분할 화면이 10초 넘게 남던 문제를 고쳤다.
- 다시 시작한 뒤 아직 셸이 뜨지 않은 터미널에 입력을 잇따라 보내면 가끔 [뒤에 보낸 입력이 먼저 들어가던](docs/architecture/index.md) 문제를 고쳤다. `tasty send text`와 플러그인이 보낸 입력, 키보드와 붙여넣기가 모두 온 순서대로 들어간다.
- 느린 디스크나 응답 없는 네트워크 마운트, 응답 없는 다른 프로그램 때문에 창과 다른 명령이 함께 멈추던 자리를 고쳤다. 터미널을 닫거나 끌 때의 기록 저장, 출력 observer, `pty.spawn`, 스크린샷 저장, 원격 프로필·passkey·hook 설정 읽기, 설정 창의 테마·단축키 가져오기·플러그인 폴더 확인, hub 설치, 탐색기의 경로 확인, OSC 52 클립보드 읽기(X11), 알림음과 Lua 자동실행이 그렇다([메인 루프에서 기다리지 않기](docs/dev-guide/main-loop-waits.md)).
- 데스크톱 앱에서 workflow의 [agent task](docs/dev-guide/agent-runner.md#agent-task)가 새 세션을 열지 못하고 `target not found`로 실패하던 것을 고쳤다. 플러그인이 workspace를 숫자 id로 지정한 요청도 그 workspace가 있는 창으로 간다.
- workflow 그래프에서 긴 실행 이름이 러너 상태와 겹치지 않게 줄이고, 상세 패널의 긴 task 실행 id와 job 이름은 패널 안에서 줄을 바꾼다.
- `tasty agent task-reduce`의 custom 전략이 셸 명령을 실행하는 동안 창과 다른 명령이 멈추던 것을 고쳤다. 끝나지 않는 명령을 적어도 Tasty는 계속 응답한다.
- `reduce` [task 정의](docs/dev-guide/agent-runner.md#task-실행-요청)를 저장할 수 있다. 합칠 레코드를 입력으로 받으며, `inputs`와 `input_schema`는 적을 수 없다.
- Tasty를 시작한 직후 화면이 멈추면, 플러그인이 [창을 선언](docs/dev-guide/plugin-development.md)하거나 입력 기본값을 등록하는 요청 뒤에 온 외부 요청이 화면이 풀릴 때까지 답을 받지 못하던 문제를 고쳤다. 복원한 터미널에 보낸 첫 입력도 여기에 걸렸다.
- Windows에서 task의 실행이 끝난 직후 다른 러너가 그 결과를 확인하면, 결과를 거두는 중인데도 결과 불명으로 끝낼 수 있던 문제를 고쳤다.
- 활성 탭이 아닌 탭에 포인터를 올려 [닫기 버튼](docs/features/workspace-tabs/index.md)을 눌러도 탭이 닫히지 않던 문제를 고쳤다. Explorer 안의 탭도 같다.
- workspace나 탭을 클릭하거나 우클릭하거나 끄는 순간 그 앞의 workspace나 탭이 닫히면 옆 항목에 실행될 수 있던 문제를 고쳤다. 우클릭은 옆 항목의 [메뉴](docs/dev-guide/context-menu.md#여는-시점과-소유자)를 열었고, 탭의 닫기 버튼은 옆 탭을 닫았다. 이제 누른 항목이 먼저 닫히면 옆 항목에는 아무 일도 하지 않는다.
- Windows와 macOS에서 [우클릭 메뉴](docs/dev-guide/context-menu.md#여는-시점과-소유자)가 열려 있는 동안, Windows에서 Explorer의 파일을 다른 앱으로 끄는 동안 에이전트의 요청과 터미널 출력이 멈추던 문제를 고쳤다. 메뉴가 열린 동안 대상이 닫혔으면 고른 항목은 실행하지 않는다.
- 창을 새로 열 때 그래픽 드라이버가 바쁘면 다른 창까지 몇 초씩 멈추던 문제를 줄였다. 열린 창이 있으면 [그래픽 장치](docs/architecture/multi-window.md#윈도우-간-gpu통신)를 새로 만들지 않고 나눠 쓴다.
- 외부 링크나 파일을 여는 동안 브라우저가 늦게 끝나면 창과 IPC가 함께 멈추던 문제를 고쳤다. [열기에 실패했다는 안내](docs/features/terminal-link/index.md#열기-실패)는 열기가 끝난 뒤에 뜬다.
- 원격에서 접속한 창이 요청한 폴더·Git·markdown 조회와 파일 저장이 느린 디스크에서 늦어지면 요청받은 쪽의 Tasty가 멈추던 문제를 고쳤다. [요청이 한꺼번에 너무 많이 쌓이면](docs/dev-guide/attach-behavior.md#요청한-파일-일의-실행) 기다리지 않고 거절한다.
- 원격 파일을 받아 여는 동안 [받는 쪽](docs/features/remote-attach/index.md#원격-파일-다운로드-후-실행)의 느린 디스크 때문에 창이 멈추던 문제를 고쳤다.
- 러너를 다시 시작할 때 앞 회차가 저장한 실행 결과로 지금 회차를 끝낼 수 있던 문제를 고쳤다.
- Linux와 macOS에서 후처리를 취소하거나 후처리가 시간을 초과하면, 후처리의 프로세스 그룹에 남은 프로세스(스스로 다른 세션이나 그룹으로 옮긴 것은 제외)가 모두 끝나기 전에 [점유](docs/dev-guide/agent-runner.md#dispatch-게이트-자원-풀--장비-예산)를 돌려줄 수 있던 문제를 고쳤다. 후처리의 시작 시각을 읽지 못했을 때와 Windows에서는 전과 같이 직접 띄운 프로세스의 종료만 확인한다.
- 본 작업이 끝난 직후 러너를 다시 시작하면 [후처리](docs/dev-guide/agent-runner.md#호스트-재시작-후-정리--핸들-영속)가 남은 task가 끝나지 않던 문제를 고쳤다. 이제 후처리를 이어 실행한다.
- 이벤트가 밀려 플러그인 창을 열지 못할 때 플러그인이 답을 받지 못하고, 이것이 되풀이되면 새 창 요청이 모두 거절되던 문제를 고쳤다. 이제 [`-32065`](docs/architecture/boot-sequence.md)로 답한다.
- 러너를 시작할 때 저장소를 한 번 읽지 못하면 실행 중인 task를 실패나 결과 불명으로 끝내고 점유를 돌려주거나, 남은 task를 다음 시작까지 잊던 문제를 고쳤다. 이제 읽을 수 있을 때까지 [점유를 남기고 다시 확인한다](docs/dev-guide/agent-runner.md#호스트-재시작-후-정리--핸들-영속). 재시작 뒤 복원한 외부 보고 대기의 시간 초과를 저장소가 잠시 받지 못해 기록하지 못하면 task가 계속 실행 중으로 남던 문제도 고쳤다.
- 이벤트가 밀려 파일을 열지 못할 때 [파일 처리](docs/features/file-handler/index.md) 실행이 끝나지 않던 문제를 고쳤다. 이제 실패로 끝난다.
- 터미널로 보내는 입력이 debug 빌드 로그에, 엔진이 없는 창이 받은 키 입력이 경고 로그에 그대로 남던 문제를 고쳤다.
- Linux에서 [WebView](docs/design/systems/webview.md) 위의 안내나 단축키 도움말을 닫은 뒤 그 자리가 검게 남는 경우가 있던 것을 고쳤다. 잘라 냈던 페이지 그림이 다시 드러나면 페이지 전체를 다시 그린다.
- 일부 Linux X11 환경(창 관리자가 없거나 openbox)에서 포인터가 웹 페이지 위에 있으면 터미널에 포커스가 있어도 Ctrl·Alt·Shift를 누르는 동안 [단축키 도움말](docs/design/systems/webview.md#키보드--별도-계약)이 뜨지 않고, 키를 뗀 뒤에 뜨던 문제를 고쳤다.
- Linux에서 `aplay`로 [터미널 벨과 알림음](docs/features/notifications/index.md#알림-소리)을 재생할 때 “Front Center”라는 음성이 나오던 문제를 고쳤다.
- 탭을 닫는 등 Tasty가 잠깐 입력을 미루는 동안 마우스를 움직이면 입력이 너무 많이 들어왔다는 알림이 뜨고 키 입력과 클릭이 버려질 수 있던 문제를 고쳤다.
- 자식 그래프와 워크플로 목록 등 [팝업](docs/design/systems/popup.md)의 테두리에 포인터를 올리거나 끌 때 크기 조절 커서가 보이지 않던 문제를 고쳤다. 제목 줄의 이동 커서와 버튼의 손 모양 커서도 다시 보인다.
- 포트 스캐너처럼 내용이 테두리까지 닿는 팝업에서, 누르면 행 버튼이나 스크롤바가 반응하는 자리에는 크기 조절 커서를 표시하지 않는다.
- 팝업의 크기를 조절하거나 옮기다가 포인터가 옆 터미널 위로 나가면 텍스트 커서로 바뀌던 문제를 고쳤다.
- 마우스 버튼을 누른 채 팝업의 크기를 조절하거나 옮기는 중에 설정 창 등이 열리면, 그 창을 닫은 뒤 버튼을 누르지 않아도 팝업이 포인터를 따라 움직이던 문제를 고쳤다. 분할선이나 터미널 본문을 누른 채 열었을 때 창을 닫은 뒤 다음 클릭까지 링크 표시와 창 가장자리의 크기 조절 커서가 보이지 않던 문제도 고쳤다.
- 마우스를 쓰는 터미널 앱이나 [플러그인 surface](docs/dev-guide/egui-mesh-channel.md)를 누른 채 종료 확인이나 설정 창을 열면, 그 창을 닫은 뒤에도 앱이 계속 누르고 있는 것으로 알던 문제를 고쳤다.
- 두 마우스 버튼을 거의 동시에 눌렀다 하나를 뗀 순간 다른 창이 열리면, 이미 끝난 클릭이 빠질 수 있던 문제를 고쳤다.
- 포인터가 창을 잠깐 벗어났다가 바로 돌아오면 터미널 위에서도 화살표 커서가 남을 수 있던 문제를 고쳤다.
- [파일 탐색기](docs/surfaces/explorer/index.md#미리보기-패널)의 미리보기 폭을 끄는 중에 다른 탭이 탐색기를 가린 뒤 앱을 종료하면, 바꾼 폭이 저장되지 않던 문제를 고쳤다.
- Linux Wayland에서 다른 데스크톱의 환경 변수를 물려받은 채 실행하면, 제목 줄에 닫기 버튼이 없는데도 [플러그인 창](docs/features/window-chrome/index.md#플러그인-창의-닫기-버튼)의 닫기 버튼이 보이지 않던 문제를 고쳤다.
- 접힌 플러그인 팝업의 [보기 버튼](docs/design/systems/popup.md)보다 좁거나 낮은 surface에서, 버튼이 그려지지 않는 옆 영역을 눌러도 그 팝업을 누른 것으로 처리하던 문제를 고쳤다.
- 마우스 왼쪽 버튼을 누른 채 창을 떠나 뗀 뒤 다른 버튼을 눌렀다 떼면, 왼쪽 버튼을 계속 누르고 있는 것으로 보던 문제를 고쳤다. [첫 실행 설정](docs/features/settings/index.md#첫-실행-설정)이 테마 제거가 끝난 뒤에도 완료되지 않거나, 입력란 아래 오류 줄의 자리가 바뀌지 않을 수 있었다.
- Linux에서 [파일 탐색기](docs/surfaces/explorer/index.md)의 파일을 창 밖으로 끌어 낸 뒤 터미널 위로 돌아오면 텍스트 커서 대신 화살표가 보이던 문제를 고쳤다.
- Esc를 누른 채 창을 벗어나거나 설정 창 등을 연 뒤 Esc를 떼면, 돌아온 창이 Esc가 아직 눌려 있는 것으로 알던 문제를 고쳤다.
- Linux에서 [우클릭 메뉴](docs/dev-guide/context-menu.md)를 30초 시간 제한에 맞닿아 닫으면 앱이 비정상 종료할 수 있던 문제를 고쳤다.
- 워크스페이스 행과 알림 배지의 숫자가 배지 가운데보다 위로 치우쳐 보이던 문제를 고쳤다.
- 플러그인 창의 확인 필요 탭과 사이드바·바의 플러그인 항목 배지를 다른 배지와 같은 크기와 글꼴로 맞췄다. 이제 UI 배율도 따르고 숫자가 가운데에 놓인다.
- 원격 workflow 조회가 한 번 시간을 넘겨도 [workflow 그래프](docs/surfaces/workflow-graph/screens/graph.md#상태별-시각)와 목록이 사라지지 않고 마지막 내용을 유지한다.
- 다른 워크스페이스로 전환해 가려진 [workflow 목록 팝업](docs/features/agent-collaboration/screens/workflow-list-popup.md#갱신과-비용)이 0.5초마다 창을 다시 그리던 문제를 고쳤다.
- [예산을 기다리는 작업](docs/surfaces/workflow-graph/screens/graph.md#예산을-기다리는-task)에 이유가 여럿이면 workflow 그래프의 호버와 상세가 모두 보인다. 전에는 첫 이유만 보였다.
- 메인 창과 그 창이 주인인 [플러그인 창](docs/dev-guide/plugin-development.md#플러그인-창)만 있을 때 메인 창을 닫으면 종료 확인 없이 모든 창이 닫히던 문제를 고쳤다. 이제 닫기 동작 설정을 따르고, `window.close`는 마지막 창을 닫을 때처럼 거절한다.
- [플러그인 창](docs/dev-guide/plugin-development.md#플러그인-창)이 첫 surface를 준비하는 동안 주인 창이 닫히거나 해서 취소되면 플러그인에 닫힘을 알리지 않던 문제를 고쳤다. `window.open`이 돌려준 창 ID로 `window.closed`를 한 번 보낸다.
- macOS에서 앱을 최소화했다가 돌아오면 [플러그인 창](docs/dev-guide/plugin-development.md#플러그인-창)이 메인 창 대신 되살아나거나, 플러그인이 다시 연 창이 나타나지 않던 문제를 고쳤다. 최소화할 때 플러그인 창은 닫히고 플러그인에 닫힘을 알린다. 그 창 안에 연 터미널도 함께 끝난다.
- [원격 워크스페이스](docs/features/remote-attach/index.md)에 연결하는 순간 원격 쪽의 Markdown·HTML 문서가 다시 그려지거나 역점유 요청이 오면 연결이 실패할 수 있던 문제를 고쳤다.
- 경로 형식이 다른 원격 폴더(예: Linux에서 연 Windows 폴더)의 [탐색기](docs/surfaces/explorer/index.md)에서 `..` 행을 키보드로 열면 잘못된 폴더로 가던 문제를 고쳤다.
- CLI나 플러그인이 닫은 탭·pane·워크스페이스의 `tab.closed`·`pane.closed`·`workspace.closed` 이벤트와 Lua 훅이 `reason`을 `user`로 알리던 문제를 고쳤다. [이벤트 카탈로그](docs/reference/event-catalog.md)대로 `ipc`를 싣는다.
- `terminal.kill`과 `--cwd`를 준 respawn도 `--child` 번호가 틀리면 [올바른 번호](docs/features/child-terminal/index.md)를 안내한다.
- `tasty tool remote-profile list`가 `http` [프로필](docs/features/remote-profiles/index.md)을 미등록 타입으로 표시하던 문제를 고쳤다. GUI와 같은 기준으로 판정한다.
- `process.exited` 이벤트가 `exit_code`를, `hook.fired` 이벤트가 관측 값 `payload`를 싣는다. `output-match` 훅에 맞은 출력 줄은 이벤트에 싣지 않는다. 필드는 [이벤트 카탈로그](docs/reference/event-catalog.md)에 있다.
- Windows에서 원격 [탐색기](docs/surfaces/explorer/file-operations.md)의 꺼진 실행 취소·다시 실행 행이 이유를 행 이름으로 보인다.
- 설정의 휠 스크롤 거리와 토스트 표시 시간에서 입력 칸과 단위가 붙어 보이던 문제를 고쳤다.
- 원격 [파일 선택 창](docs/features/native-file-picker/index.md)의 호스트 배지 아이콘 크기와 간격을 디자인 토큰에 맞췄다.
- [파일 핸들러 선택기](docs/features/file-handler/index.md)의 그룹 라벨 자간을 디자인에 맞췄다.
- 저장된 워크플로 실행이나 작업의 기록을 해석하지 못했을 때, 조회가 실행이나 작업이 없거나 인자가 잘못됐다는 오류(`-32602`)로 답하던 문제를 고쳤다. 이제 내부 오류(`-32603`)로 답한다.
- 다른 머신에 맡긴 [워크플로 작업](docs/design/systems/workflow.md#v2-실행-모델)이 접수 응답을 잃었을 때 다른 머신에서 한 번 더 실행될 수 있던 문제를 고쳤다. 이제 처음 맡긴 머신에 다시 닿아 그 실행을 이어받는다.
- 다른 머신에 맡긴 작업이 그 머신의 일시적인 거절(명령 큐 포화 등)이나 저장 실패(디스크 가득 참 등) 때문에 실패하던 문제를 고쳤다. 이제 다시 시도하며, 저장하지 못한 것을 그 머신에서 확인하면 다른 머신에도 맡긴다. 실행했을 수 있는데 확인할 수 없는 작업은 실패가 아니라 결과 불명(`unknown`)으로 끝나며, 대체 작업이나 재시도를 시작하지 않는다.
- 다른 머신에 맡긴 작업을 러너가 꺼져 있거나 그 머신과 연결이 끊긴 동안 취소하면 그 머신의 실행이 계속되던 문제를 고쳤다. 연결될 때까지 취소를 다시 시도한다. 그 머신이 프로세스까지 끝냈거나 실행이 없다고 답할 때까지 재시도를 시작하지 않는다.
- 작업을 취소하자마자 재시도하면, 취소한 프로세스나 다른 머신에 맡긴 실행이 계속되고 재시도한 작업도 시작되지 않던 문제를 고쳤다. 명령·전처리·후처리와 맡긴 실행은 앞의 것이 [끝난 것을 확인한 뒤](docs/dev-guide/agent-runner.md#dispatch-게이트-자원-풀--장비-예산)에 시작한다.
- [전처리](docs/dev-guide/agent-runner.md#전처리-cli-preprocess)가 도는 작업을 취소하거나 그동안 Tasty를 다시 시작하면, 전처리가 끝난 것을 확인하지 않고 그 작업을 정리하던 문제를 고쳤다. 다시 시작한 뒤에는 남은 전처리가 끝난 것을 확인하고, 그 작업은 실패가 아니라 결과 불명(`unknown`)으로 끝난다.
- 전처리가 끝나는 순간에 작업을 취소하면 본 작업이 시작될 수 있던 문제와, 전처리가 시간을 초과했는데도 본 작업을 시작할 수 있던 문제를 고쳤다.
- `agent.workflow_list`를 `request_key`로 조회할 때 해석하지 못한 실행 기록을 알리지 않고 빼던 문제를 고쳤다. 이제 [`unreadable`](docs/reference/api.md#에이전트-협업-agent)에 싣는다. 작업을 맡긴 머신에 이런 기록이 있으면 실행이 없다고 보지 않고 다시 맡기지 않는다.
- 자리가 없다는 답을 받고 기다리던 [맡긴 작업](docs/design/systems/workflow.md#v2-실행-모델)이 Tasty를 다시 시작한 뒤 자리가 났어도 앞의 거절을 한 번 더 받던 문제를 고쳤다.
- 다른 머신에 맡긴 작업이 실행되는 동안 그 머신의 Tasty가 다시 시작하거나 그 머신에서 결과를 알 수 없게 되면, 맡긴 쪽에 계속 실행 중으로 보이던 문제를 고쳤다. 이제 결과 불명(`unknown`)으로 끝나고 점유를 돌려준다.
- 저장 실패로 실행 중인 작업의 프로세스를 기록하지 못하면 다시 기록하지 않던 문제를 고쳤다. 이제 저장될 때까지 다시 시도해, 그 뒤에 Tasty를 다시 시작해도 그 프로세스를 찾는다.
- WebView 위에 뜬 [복원 안내](docs/features/layout-persistence/index.md#오른쪽-위-비포커스-안내)의 테두리를 페이지가 덮지 않는다. 창 폭이 바뀌어 안내가 길어지는 순간에 늘어난 아랫부분이 페이지에 가려지던 문제도 고쳤다.
- WebView 위에 복원 안내, 단축키 도움말, 접힌 플러그인 [팝업](docs/design/systems/popup.md#passive-팝업)이 처음 나타날 때, 팝업을 그리기 전 프레임부터 그 자리가 창의 바탕색으로 비던 문제를 고쳤다. macOS에서는 팝업을 그린 프레임이 화면에 나오기 직전에 더 짧게 비는 일이 남아 있다.
- 설정 창에서 테마를 바꾸고 색을 고친 뒤 저장하지 않고 [설정 마법사](docs/features/settings/index.md#첫-실행-설정)를 완료하면 고친 색이 사라지거나 다른 테마에 남던 문제를 고쳤다.
- 설정 창과 마법사에서 [Tasty Hub 테마](docs/features/themes/index.md#tasty-hub에서-받기)를 제거하는 동안 그 테마를 고르면 제거가 끝난 뒤 선택된 테마가 없어지던 문제를 고쳤다. 이제 제거를 시작할 때의 선택으로 돌아간다.
- 설정 창에서 Tasty Hub 테마를 제거하는 중에 설정 마법사를 열면, 제거가 끝난 뒤에도 [지운 테마](docs/features/themes/index.md#tasty-hub에서-받기)의 카드가 마법사에 남고 그 테마로 완료할 수 있던 문제를 고쳤다.
- 설정 창에서 연 마법사에서 쓰고 있는 [Tasty Hub 테마](docs/features/themes/index.md#tasty-hub에서-받기)를 업데이트하고 마법사를 취소하면, 이어서 설정을 저장해도 옛 기본색이 남던 문제를 고쳤다.
- [설정 창](docs/features/settings/index.md)이 한 프레임을 다시 그리는 순간에 저장이나 취소를 누르면 창이 닫히지 않던 문제를 고쳤다. 취소는 창이 남은 채 플러그인 단축키와 핸들러 편집만 사라졌다.
- 제거가 끝나기 전에 [그 테마](docs/features/themes/index.md#tasty-hub에서-받기)를 고른 채 설정을 저장하거나 첫 실행 마법사나 다시 연 마법사를 완료하면 없는 테마가 저장될 수 있던 문제를 고쳤다. 제거 중에 설정 창을 닫았다 다시 열어도 같다. 기다리는 동안 설정 창에 입력하면 저장하지 않고 창이 남으며, 저장을 다시 누르면 저장한다.
- 설정 창의 [장비 예산](docs/features/settings/index.md#장비-예산--misc--resource-budget) 칸에 글자를 치다가 다른 창으로 옮겨 가면 치던 글자가 사라지던 문제를 고쳤다.
- 설정 창에서 연 마법사에서 [저장된 테마](docs/features/themes/index.md#tasty-hub에서-받기)를 제거할 수 있던 문제를 고쳤다. 이어서 설정을 취소하면 저장된 테마의 파일이 없었다.
- 테마 파일을 밖에서 고친 뒤 테마를 다시 고르지 않고 [설정 마법사](docs/features/settings/index.md#첫-실행-설정)를 완료하면 마법사가 보인 색과 다른 색이 저장되던 문제를 고쳤다.
- [Tasty Hub 테마](docs/features/themes/index.md#tasty-hub에서-받기)를 설치하거나 제거하는 동안 그 테마가 없는 쪽이나 검색 결과의 버튼이 켜진 것처럼 보이지만 눌러도 반응하지 않던 문제를 고쳤다. 이제 끝날 때까지 비활성으로 보인다.
- 테마를 제거하는 동안 [Tasty Hub 목록](docs/features/themes/index.md#tasty-hub에서-받기)을 새로 찾으면 지운 테마가 다시 설치된 것으로 보일 수 있던 문제를 고쳤다.
- 제거 중인 테마를 고른 설정 창에서 설정 마법사를 열고 제거가 끝난 뒤 완료하면, [앞서 고른 테마](docs/features/themes/index.md#tasty-hub에서-받기)에서 고쳐 둔 색이 사라지던 문제를 고쳤다. 제거가 끝날 때 마법사에서 다른 테마를 골라 두었다가 앞서 고른 테마로 돌아가도 같다.
- 설정 창을 모두 닫은 동안 쓰고 있는 [Tasty Hub 테마](docs/features/themes/index.md#tasty-hub에서-받기)의 업데이트가 끝나면, 다음에 연 설정 창이 옛 기본색을 저장하던 문제를 고쳤다.
- [첫 실행 설정](docs/features/settings/index.md#첫-실행-설정)을 완료하면 설정 파일에 고른 테마의 id와 앞 테마의 기본색·밝기가 함께 저장되던 문제를 고쳤다. 저장이 실패한 뒤 처음 테마로 되돌려 다시 완료하면 실패한 시도의 테마가 저장되던 문제도 고쳤다.
- macOS에서 앱을 최소화했다가 돌아오거나 마지막 창을 닫았다가 다시 열면 [원격 도구](docs/features/remote-profiles/screens/remote-tool.md#상태별-시각)의 양식, 원격 연결에서 고른 프로필과 목록, [포트 스캐너](docs/features/listening-ports/index.md)의 검색어와 필터가 사라지던 문제를 고쳤다. 그동안 끝난 원격 조회와 저장의 결과도 받는다. 입력하던 패스키 값은 남기지 않으므로 다시 입력해야 한다. 종류가 `path`인 패스키의 파일 경로는 남는다. 저장된 값을 불러오던 중이었다면 패스키 값은 버리고, 편집하던 `path` 패스키의 파일 경로는 다시 연 뒤에 채운다.
- 열린 창이 없을 때 `tasty new window`로 연 창이 키보드 입력을 받지 않는데도 [`tasty list windows`](docs/reference/api.md)가 포커스라고 답하던 문제를 고쳤다. 이제 에이전트가 연 창은 OS가 그 창에 포커스를 준 뒤에 포커스로 표시한다.
- macOS에서 앱을 켤 때 권한 안내가 떠 있으면 첫 창에서 [앱 최소화 단축키](docs/features/keybindings/index.md)가 듣지 않던 문제를 고쳤다. 명령 팔레트처럼 창을 덮는 다른 팝업이 떠 있을 때도 이제 최소화된다.
- `tasty webhook`과 `tasty remote` 도움말의 틀린 설명을 고쳤다. [저장한 웹훅 포트를 열 수 없으면](docs/features/webhook/index.md#리스너-주소와-포트) Tasty는 시작을 멈추지 않고 리스너 없이 실행하며, 웹훅 실행 실패는 로그뿐 아니라 알림에도 남는다. `remote workspaces`와 `remote new-workspace`는 루프백 프로필이면 SSH 없이 연결하고, `remote check`는 원격이 포트 번호만 게시하면 실패한다. `tasty remote`의 짧은 설명은 워크스페이스 나열·생성과 GUI 미러가 루프백 포트로도 연결된다고 알린다.
- 플러그인 파일을 바꾸는 다른 작업이 없는데도 [플러그인](docs/features/plugin-system/index.md) 설치·제거·실행이 잠금 오류로 가끔 실패하던 문제를 고쳤다. 같은 순간에 다른 프로그램을 시작하면 이미 놓은 잠금이 잠깐 남아 있었다.
- 로그 폴더나 로그 파일을 만들지 못해 [플러그인](docs/features/plugin-system/index.md)이 시작되지 않을 때 오류에 경로가 나오지 않던 문제를 고쳤다. 이제 오류와 알림에 그 경로와 원인이 나온다.
- 화면 출력이 멈춘 동안 플러그인의 목록 조회(`surface.list` 등)가 걸려 있으면 화면이 돌아올 때까지 CLI와 다른 [IPC 요청](docs/architecture/ipc-server.md)이 모두 응답하지 않던 문제를 고쳤다.
- Linux에서 `libxkbcommon-x11`이 없으면 창을 띄우지 못하고 바로 끝나던 문제. deb·rpm은 이 라이브러리를 함께 설치하고 AppImage는 담는다. 그 밖의 설치에서 창을 여는 데 필요한 라이브러리가 없으면 없는 이름과 설치 명령을 안내한다([Linux 디스플레이 백엔드](docs/design/systems/linux-display-backend.md#실행-중에-여는-라이브러리)).
- [도구 메뉴](docs/features/tools-menu/index.md)에서 Tab을 누르면 포커스가 창의 다른 버튼으로 옮겨 가 메뉴가 키를 더 받지 못할 수 있던 문제를 고쳤다.
- [도구 메뉴](docs/features/tools-menu/index.md)가 열린 동안 플러그인 항목이 추가되거나 빠지면 고르지 않은 도구가 골라지고 Enter가 그 도구를 실행하던 문제를 고쳤다.
- Tasty가 직접 그리는 [우클릭 메뉴](docs/dev-guide/context-menu.md#tasty가-직접-그리는-메뉴)가 창 오른쪽·아래 가장자리에서 여백보다 조금 더 가깝게 열리고, 창보다 긴 메뉴가 창 아래 끝에 닿던 문제를 고쳤다.
- 저장 실패 등으로 [구조 변경 적용이 멈춘](docs/features/layout-persistence/index.md#실행-중-halt-안내) 뒤, 대기하던 플러그인 호출이 성공하거나 응답을 받지 못하던 문제를 고쳤다. 이제 CLI와 같은 오류로 답한다.
- 화면 출력이 멈춘 동안 활성 워크스페이스가 닫히면, 사용 한도로 거절한 요청의 감사 기록에 다른 워크스페이스 ID가 남던 문제를 고쳤다.
- 설정의 Appearance에서 [고친 테마 색](docs/features/themes/index.md#적용-흐름)이 앱을 다시 켜면 화면과 설정 파일에서 사라지고, 새 창을 열면 모든 창에서 테마 기본색으로 돌아가던 문제를 고쳤다. 테마를 바꾸면 지금처럼 비운다.
- 설정 저장에 실패했거나 실행 중에 설정 파일을 밖에서 고친 상태에서 종료 확인 창을 열면, 모든 창의 [테마 색](docs/features/themes/index.md#적용-흐름)과 UI 배율이 설정 파일의 값으로 바뀌던 문제를 고쳤다.
- 적용했지만 저장하지 못한 설정의 [토스트](docs/features/settings/index.md)가 다시 시작하면 사라진다고 말하던 문제를 고쳤다. 이제 종료할 때 저장을 다시 시도한다고 말한다.
- 설정 창에서 쓰고 있는 [Tasty Hub 테마](docs/features/themes/index.md#tasty-hub에서-받기)를 업데이트하고 저장하기 전에 새 창을 열면, 모든 창이 새 기본색이나 플러그인 화면의 새 색으로 바뀌고 취소해도 돌아오지 않던 문제를 고쳤다.
- 쓰고 있는 테마의 업데이트에서 플러그인 화면의 색만 달라졌을 때, 저장해도 [`theme.changed`](docs/reference/event-catalog.md) 이벤트가 나가지 않아 열려 있는 문서가 이전 색으로 남던 문제를 고쳤다.
- 설정 창을 연 동안 쓰고 있는 테마의 파일이 없어진 채 에이전트가 새 창을 열면, [저장](docs/features/settings/index.md#draft--save-모델)할 때 설정 창에서 고친 색이 대체된 테마에 섞일 수 있던 문제를 고쳤다.
- 설정 창을 연 동안 다른 곳에서 테마를 바꾸고 그 테마의 파일이 달라진 뒤, 설정 창에서 같은 테마를 골라 [저장](docs/features/settings/index.md#draft--save-모델)하면 파일의 이전 색과 새 색이 섞일 수 있던 문제를 고쳤다.
- [도구 메뉴나 우클릭 메뉴](docs/dev-guide/context-menu.md#tasty가-직접-그리는-메뉴)에서 누른 키를 처리하기 직전에 메뉴가 다른 이유로 닫히면, 그 Tab이나 화살표가 창의 다른 버튼으로 포커스를 옮기던 문제를 고쳤다.
- [메뉴](docs/dev-guide/context-menu.md#tasty가-직접-그리는-메뉴)에서 누른 Enter나 Space가 메뉴 뒤에 있는 새 탭·분할 실패 안내나 [배너](docs/design/systems/banner.md)의 버튼을 누를 수 있던 문제를 고쳤다. Linux와 Windows에서 바로 이어 Win·Super 키를 누르거나, 키를 처리하기 전에 메뉴가 닫히면 일어났다.
- 화면 배치를 다시 계산하는 순간에 Esc를 떼면 [팝업](docs/design/systems/popup.md)을 닫은 Esc가 계속 눌린 것으로 남던 문제를 고쳤다.
- 저장 실패 등으로 [구조 변경 적용이 멈출](docs/features/layout-persistence/index.md#실행-중-halt-안내) 때 원격 워크스페이스의 연결이나 입력 실행, `preset.capture`, `window.tree`를 기다리던 요청과 그 뒤에 플러그인이 보낸 호출이 [오류 응답](docs/architecture/ipc-server.md#원칙과-현재-동작)을 받지 못하거나 늦게 받던 문제를 고쳤다. 헤드리스가 새 요청과 종료 요청에 반응하지 않을 수 있던 문제와, 멈춘 뒤 CPU를 쓰며 같은 오류를 로그에 되풀이하던 문제도 고쳤다.
- 접힌 플러그인 [팝업](docs/design/systems/popup.md)을 닫은 뒤 다른 입력이 없으면 보기 버튼과 그 자리의 WebView 구멍이 화면에 남을 수 있던 문제를 고쳤다.
- 창이 좁아져 길어진 [복원 안내](docs/features/layout-persistence/index.md#오른쪽-위-비포커스-안내)가 창을 다시 넓혀도 길어진 높이로 남던 문제를 고쳤다. 안내가 여러 장이면 카드마다 내용 높이로 돌아온다.
- surface보다 커서 잘린 [보기 버튼](docs/design/systems/popup.md)의 보이지 않는 부분이 그 아래 버튼의 클릭을 가로채던 문제를 고쳤다. 보이는 부분에서 연 툴팁이 보이지 않는 부분으로 포인터를 옮겨도 남거나, 잘린 경계 바로 바깥을 눌러도 팝업이 펼쳐질 수 있던 문제도 고쳤다.
- 오류 줄이 없는 설정 화면에서 마우스 버튼을 누른 채 창을 떠나 뗀 뒤 입력란 아래에 오류 줄이 있는 화면으로 옮겨 가면, 오류 줄이 버튼을 계속 누르고 있는 것으로 보고 늦게 바뀌던 문제를 고쳤다. 오류 줄이 있는 화면에서 버튼을 떼는 순간 화면을 다시 그리면 아래 내용이 먼저 움직이던 문제도 고쳤다.
- [마우스 캡처 배너](docs/design/systems/banner.md)의 더보기 메뉴가 열린 동안 창 크기나 배율이 바뀌거나 다른 배너가 사라지면, ⋯ 버튼이 키보드 포커스를 잃어 Enter나 Space로 메뉴를 닫을 수 없던 문제를 고쳤다.
- [배너](docs/design/systems/banner.md)가 새 배너로 바뀔 때 앞 배너의 닫기 버튼에 있던 키보드 포커스나 마우스 누름이 이어져, Enter·Space나 버튼을 떼는 동작이 새 배너를 닫을 수 있던 문제를 고쳤다.
- [플러그인이 연 새 창](docs/dev-guide/plugin-development.md#플러그인-창)의 첫 탭 이름이 `markdown` 같은 종류 ID로 나오던 문제를 고쳤다. 이제 새 탭의 자동 이름과 같은 규칙으로 이름을 정한다. `tab.create`로 만든 새 탭처럼 매니페스트의 `default_params`를 채우고, `window.open`의 `file`이 상대 경로이면 절대 경로로 바꾸며, 새 창을 만들 때 `cwd`가 없는 폴더이면 요청을 거절한다.
- macOS의 셸 경로 설정, 첫 실행 마법사, 앱을 여는 도중에 나오는 부팅 오류 화면(데이터 폴더 사용 중 안내와 앱 생성 실패 안내는 제외)에서 메뉴의 Quit이나 그 단축키를 처음 누르면 종료 확인 창이 숨은 채 남아 아무 반응이 없고 두 번째에야 끝나던 문제를 고쳤다. 이제 처음부터 [확인 없이 끝난다](docs/architecture/shutdown-sequence.md#시퀀스). 마법사가 설정을 저장하거나 동봉 플러그인을 확인·설치하는 동안에는 종료 요청을 무시한다.
- macOS에서 Tasty를 여는 로딩 화면 중에 메뉴의 Quit이나 그 단축키를 누르면 종료 확인 창이 보이지 않던 문제를 고쳤다. 이제 로딩 창을 닫을 때와 같이 [확인 없이 끝난다](docs/architecture/boot-sequence.md#부팅-가드-bootstrap-불변식).
- 첫 실행 마법사에서 메뉴의 New Window 등으로 새 창을 요청하면 내용이 그려지지 않는 창이 열리던 문제를 고쳤다. 이제 첫 실행 마법사와 셸 경로 설정, 앱을 여는 도중에 나오는 부팅 오류 화면(데이터 폴더 사용 중 안내와 앱 생성 실패 안내는 제외)에서는 [새 창을 만들지 않는다](docs/architecture/boot-sequence.md#부팅-가드-bootstrap-불변식).
- 저장 실패 등으로 [구조 변경 적용이 멈춘](docs/features/layout-persistence/index.md#실행-중-halt-안내) 뒤 메뉴에서 종료하면 누를 수 없는 확인 창이 뜨거나 요청이 사라지고, [트레이](docs/design/policies/system-tray.md)의 종료에는 반응하지 않던 문제를 고쳤다. 첫 요청에 확인 없이 종료한다.
- [구조 변경 적용이 멈춘](docs/features/layout-persistence/index.md#실행-중-halt-안내) 뒤 `window.create`·`view.create`, 플러그인의 창 열기와 다른 플러그인으로 전달한 호출, 멈추기 전에 받은 원격 클라이언트의 구조 변경과 결과를 기다리던 attach가 [답](docs/architecture/ipc-server.md#원칙과-현재-동작)을 받지 못하던 문제를 고쳤다. 전달한 호출은 대상 플러그인이 이미 받았으면 그 플러그인의 답으로 끝난다. 이 Tasty의 구조 변경 적용이 멈춘 뒤에 원격 클라이언트가 새로 보낸 구조 변경·attach, 디렉터리·Git·그래프 조회, HTML 문서 요청은 거절을 받는다. 파일과 스크린샷 업로드는 완료할 때 거절된다. 멈추기 전에 받아 아직 끝나지 않은 원격 HTTP 페이지 요청도 실패로 끝난다. 파일 열기, 원격 연결, 원격에 보낸 구조 변경을 기다리던 실행도 끝난다. 원격이 이미 적용했을 수 있으면 실패가 아니라 결과를 알 수 없는 것으로 남는다.
- [구조 변경 적용이 멈춘](docs/features/layout-persistence/index.md#실행-중-halt-안내) 뒤 원격 클라이언트가 끊겨도 그 클라이언트가 점유한 워크스페이스와 업로드 버퍼가 종료할 때까지 남던 문제를 고쳤다. 자동으로 시도하던 원격 연결도 취소해 원격에 점유를 남기지 않는다.
- 헤드리스에서 [구조 변경 적용이 멈춘](docs/features/layout-persistence/index.md#실행-중-halt-안내) 뒤 끝난 플러그인 설정 변경을 다른 플러그인에 알리던 문제를 고쳤다. 설정은 그대로 적용한다.
- 원격 클라이언트에 구조 변경의 거절을 보내지 못하면 그 클라이언트가 답을 끝없이 기다리던 문제를 고쳤다. 연결을 끊어 기다림을 끝낸다.
- [구조 변경 적용이 멈춘](docs/features/layout-persistence/index.md#실행-중-halt-안내) 뒤 끊긴 플러그인의 surface·팝업·배너가 화면에 남던 문제를 고쳤다. 플러그인 창과 자식 팝업이 열린 팝업은 남는다.
- 플러그인 연결이 끊긴 것을 다음 주기까지 늦게 알아채던 문제를 고쳤다.
- 로그 한 줄이 이따금 stderr나 로그 파일에서 빠지던 문제를 고쳤다.
- 원격 워크스페이스에 연결하는 동안(첫 화면을 받기 전) 원격 Tasty가 점유를 강제로 끊으면 일반 연결 실패로 보이던 문제를 고쳤다. 이제 [연결된 뒤 강제로 끊긴 경우](docs/features/remote-attach/index.md)와 같이 다시 연결하지 않고 강제로 끊겼다고 알린다. 연결하는 쪽 Tasty만 이 버전 이상이면 되고, 이전 버전의 client는 이 거절을 일반 연결 실패로 다룬다. 와이어 사유는 [스트림 프로토콜](docs/dev-guide/stream-protocol.md#연결-시작과-종료)에 있다.

### Removed

- (BREAK) 단축키만 담던 파일(`tasty-keybindings-*.toml`)의 내보내기와 가져오기를 지웠다. 전에 내보낸 단축키 파일은 읽지 않는다. 단축키는 [설정 파일](docs/features/keybindings/index.md#가져오기--내보내기)로 옮긴다. 옛 파일로 옮기려던 컴퓨터에서는 이 버전으로 설정 파일을 다시 내보낸다. 새 파일에는 스크립트 단축키가 들어가지 않고, 행을 골라 적용하는 표도 없다.
- (BREAK) semaphore와 lease를 자원 풀과 이름 붙인 한도로 대체했다. semaphore·lease 명령을 부르거나 task에 `metadata.semaphore`·`metadata.lease`를 적던 workflow와 스크립트가 영향을 받는다. 자원 하나를 골라 쓰는 일에는 [자원 풀](docs/features/agent-collaboration/index.md#자원-풀)의 `pool_element` 입력을, 동시 실행 수를 세는 일에는 [이름 붙인 한도](docs/features/agent-collaboration/index.md#장비-예산과-이름-붙인-한도)(`metadata.resources.limits`)를 쓴다. CLI `tasty agent semaphore-create`·`semaphore-acquire`·`semaphore-release`·`semaphore-set-permits`·`semaphore-list`·`semaphore-delete`·`lease-acquire`·`lease-release`·`lease-list`와 `task-create --concurrency-limit`, 같은 이름의 IPC `agent.semaphore_*`·`agent.lease_*`가 없어졌다. task의 `metadata.semaphore`·`metadata.lease`·`metadata.holder`는 만들거나 제출할 때 이유와 함께 거절한다. 명령의 `${lease.resource}` 치환, 점유의 TTL과 `task-get`의 `holding_warnings`도 없어졌다. 저장소에 남은 semaphore·lease 기록은 읽지 않는다.
- (BREAK) 다른 머신에 맡기는 task의 동시 실행 제한을 맡기는 머신에서 판정하지 않는다. `take`로 받는 풀 요소와 이름 붙인 한도는 맡은 머신의 것을 쓴다. 그 풀이나 한도를 정의하지 않은 머신은 후보에서 빠지고, 정의한 후보가 하나도 없으면 작업이 바로 실패한다.
- (BREAK) Agent 세션 권한 토큰 `ui.tool_item`을 지웠다. 아무 IPC도 열지 않던 토큰이라 세션이 할 수 있는 일은 달라지지 않는다. `session.issue`나 `plugin.grant_agent_permission`에 이 토큰을 넘기면 알 수 없는 토큰으로 거절하므로 목록에서 뺀다.
- (BREAK) Agent 세션 권한 토큰 `process.spawn`·`completion_strategy.define`·`file_handler.define`·`file_handler.extend:<id>`·`file_handler.handle:<id>`·`hook_handler.define`·`hook_handler.handle:<id>`·`ext:<plugin_id>`를 지웠다. 모두 아무 IPC도 열지 않던 토큰이라 세션이 할 수 있는 일은 달라지지 않는다. `ui.tool_item`과 같이 `session.issue`나 `plugin.grant_agent_permission`에 넘기면 알 수 없는 토큰으로 거절하므로 목록에서 뺀다. 저장된 세션에 남은 토큰은 무시한다.

## 과거 버전

- [0.17](docs/changelog/0.17.md)
- [0.16](docs/changelog/0.16.md)
- [0.15](docs/changelog/0.15.md)
- [0.14](docs/changelog/0.14.md)
- [0.13](docs/changelog/0.13.md)
- [0.12](docs/changelog/0.12.md)
- [0.11](docs/changelog/0.11.md)
- [0.10](docs/changelog/0.10.md)
- [0.9](docs/changelog/0.9.md)
