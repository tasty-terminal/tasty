# 경로 해석 (Path resolution)

한 Tasty 프로세스 안에서 사용자가 준 경로 문자열을 푸는 규칙이다. 판정하는 곳과 쓰는 곳이 서로 다른 기준으로 경로를 풀어 다른 파일을 가리키는 일을 막는다. 경로 해석은 `tasty_utils::path_resolve`(`crates/tasty-utils/src/path_resolve.rs`)가 맡는다. 사람이 입력한 로컬 경로의 보정은 `tasty_utils::path_input`(`crates/tasty-utils/src/path_input.rs`)에 있다. 다른 문서는 이 규칙을 다시 적지 않고 이 문서를 링크한다.

## 계약

같은 Tasty 프로세스와 그 플러그인 프로세스 안에서, 같은 입력 문자열과 같은 해석 종류(`resolve_path`·`resolve_command`)는 언제 불러도 같은 결과(같은 경로 또는 같은 오류)를 낸다. 결과는 파일시스템을 보지 않은 어휘적 경로다. 존재·종류·실제 경로(`canonical`)와 PATH 탐색 결과(`locate_command_in`)는 호출 시점의 파일시스템에 따라 달라지며 이 계약에 들지 않는다.

## 사람이 넣은 경로 입력 (`local_path_input`)

사람이 로컬 경로 칸에 넣은 값 하나에만 해석 전에 `tasty_utils::path_input::local_path_input`을 호출한다. 붙여넣기, 직접 입력 후 Enter, 확인·저장, 미리보기에서 같은 원문에 같은 함수를 쓴다. 편집 중에는 커서와 IME 조합을 유지하도록 매 프레임 원문을 다시 쓰지 않는다. `PathInput.expanded`가 참이면 사용자가 펼친 경로를 확인할 수 있게 `text`를 옆에 보여 주거나 확정할 때 입력값을 `text`로 바꾼다.

이미 확정된 경로는 그대로 해석기에 넘긴다. 해석기 자체는 입력 보정을 하지 않는다. 공용 텍스트 위젯 전체, CLI·IPC 원문, 설정 파일 로드, OS가 준 파일명, 터미널 붙여넣기, 원격 경로, 명령문과 인수에는 적용하지 않는다.

macOS·Linux에서는 공백·따옴표·`%`도 파일명에 쓸 수 있으므로 원문과 `expanded: false`를 돌려준다. Windows에서는 아래 순서로 처리한다.

| 입력 | 결과 |
|---|---|
| NUL 포함 | `Invalid` 오류 |
| 앞뒤 공백 | `trim`으로 유니코드 공백을 벗긴다. 내부 공백은 그대로 둔다 |
| 큰따옴표가 전체를 감싼 한 쌍 | 한 쌍을 벗기고 안쪽 양 끝의 공백도 벗긴다 |
| 큰따옴표가 홀수 개 | `UnclosedQuote` 오류 |
| 그 밖의 큰따옴표(`"a" "b"`, `"a" --login` 등) | `NotOnePath` 오류. 앞부분만 채택하지 않는다 |
| 빈 문자열, 공백만 있는 값, `""` | 빈 `text`를 돌려준다. 기본값 사용이나 오류 처리는 호출처가 정한다 |
| `scheme://…` | 해석기와 같은 URL 판정을 쓴다. `%20`이나 `%NAME%`을 펼치지 않는다 |
| 정의된 `%NAME%` | 왼쪽부터 한 번만 값을 넣고 `expanded`를 참으로 둔다 |
| 이름 꼴이 아니거나 정의되지 않은 변수 | 첫 `%`를 문자로 남기고 그 다음 글자부터 계속한다. `100%`, `%UNDEFINED%\x` 같은 이름을 보존한다 |

변수 이름은 다음 `%`까지의 비어 있지 않은 문자열이며 `=`, `\`, `/`, `:`, `"`를 포함할 수 없다. 호출 시점에 프로세스 환경에서 해당 이름만 읽는다. Tasty는 부팅 뒤 환경을 바꾸지 않으므로 결과가 일정하다. 값이 비거나(`Empty`) 유니코드로 표현되지 않거나(`NotUnicode`) 큰따옴표(`HasQuote`)나 `%`(`HasPercent`)를 포함하면 `PathInputError::Variable`에 이름과 원인만 담는다. 환경 전체나 변수 값은 로그에 남기지 않는다. 확장으로 바깥 공백이나 새로 펼칠 수 있는 변수 표기가 생기면 재처리 때 경로가 달라지므로 `Invalid` 오류를 돌려준다.

대소문자, 작은따옴표, 한글, 구분자, UNC와 장경로 접두는 보존한다. 따옴표 없는 `C:\Program Files\x.exe --login`도 나누지 않는다. Git Bash 안내의 특수 공백은 안내문을 표시하거나 복사할 때 처리한다. 보정은 파일에 접근하지 않는다. 호출처가 `text`를 기존 해석기에 넘겨 상대 기준과 절대화, `~`, PATH 검색을 처리하고 대상의 존재와 종류를 확인한다.

## 실행 폴더

CLI가 전송한 로컬 파일은 호출자 폴더를 기준으로 한다. 기준이 없는 로컬 파일과 새 탐색기의 상대 경로, 작업 실행과 후처리의 상대 cwd는 실행 폴더 기준이다. 원격 파일은 원격에서 해석한다.

- 실행 폴더는 Tasty 프로세스가 시작될 때 OS가 준 현재 작업 폴더다. `boot::run`의 첫 문장(`init_from_process`)에서 한 번 읽어 고정하고, 프로세스가 끝날 때까지 바꾸지 않는다. OS가 준 경로를 바이트 그대로 두고 Tasty가 더 풀지 않는다. macOS·Linux의 `getcwd`는 커널이 준 물리 경로라 심볼릭 링크가 이미 풀려 있다. 그래서 `cd ~/link && tasty`의 실행 폴더는 링크 대상 경로이고, `../x`는 셸의 논리 `$PWD` 기준과 다를 수 있다.
- `~`가 가리키는 OS 홈도 같은 시점에 한 번 읽어 고정한다. 실행 중 `HOME`이 바뀌어도 결과는 같다. 고정한 홈이 상대 경로(`HOME=relhome`)면 홈을 모르는 것과 같이 다룬다.
- Windows는 드라이브별 현재 폴더 표도 같은 시점에 한 번 읽어 고정한다. 드라이브 문자 26개마다 프로세스 환경의 숨은 변수 `=X:`를 읽기만 하고, OS에 `X:`를 풀게 하지 않는다. 풀게 하면 없던 `=X:`가 환경에 생겨 자식 프로세스에 넘어가기 때문이다. 변수가 없으면 그 칸은 `X:\`다. 값의 드라이브 문자가 X와 다르거나 드라이브 절대 경로가 아니면(상대 경로 등) 그 칸도 `X:\`다. 값을 유니코드로 표현할 수 없으면 그 칸은 "모름"이고 루트로 대신하지 않는다. 실행 폴더의 드라이브는 표 대신 실행 폴더를 쓴다. 로그 파일을 연 직후 루트가 아닌 칸을 `drive dirs: …`(info), 모름 칸을 `drive dir unknown: X: (<원인>)`(warn)로 남긴다.
- 시작 폴더를 읽지 못하면(지워진 폴더에서 실행 등) "없음"으로 고정하고 경고 로그를 한 줄 남긴다. 상대 입력(Windows는 드라이브 상대·루트 상대 포함)은 매번 같은 오류(`LaunchDirUnavailable`)가 된다. 어느 드라이브가 현재 드라이브인지도 모르므로 다른 드라이브의 드라이브 상대도 같은 오류다. 홈이나 `/` 같은 다른 폴더로 대신하지 않는다. 절대 입력과 `~`는 영향이 없다.
- 실행 방법에 따라 실행 폴더가 다르다. 터미널에서 실행하면 명령을 친 폴더, Linux GNOME 실행기에서는 실행기의 폴더(관측값 홈), Windows 시작 메뉴 바로 가기는 설치 폴더(`wix/main.wxs`의 `WorkingDirectory`)다.
- GUI 호스트는 로그 파일을 연 직후 고정한 값을 `launch dir: <경로>`(info) 한 줄로 남긴다. 읽지 못했으면 `launch dir unavailable: <원인>`(warn)이다. release 로그 파일은 warn 이상만 남기므로 info 줄은 debug 빌드 로그 파일과 `TASTY_LOG=info` stderr에서 볼 수 있다.
- CLI에서 새 워크스페이스·탭·분할에 넘기는 상대 `--file`, Explorer의 `--path`, HTML의 파일 경로 `--url`은 명령을 친 폴더를 기준으로 한다. CLI는 원문과 호출 폴더(`file_base`)를 보내고 호스트가 로컬 대상에서만 합친다. mirror에는 호출 폴더를 보내지 않는다. URL은 그대로 둔다. 실행 파일을 찾을 때 상대 PATH 항목도 시작 폴더에 고정한다.
- 플러그인 프로세스의 cwd는 설치 폴더다. 플러그인용 `init_from_env`는 `TASTY_LAUNCH_DIR` 환경변수로 실행 폴더를 받고, 변수가 없거나 비었거나 상대 경로면 "없음"으로 고정한다(설치 폴더로 대신하지 않는다). Windows의 드라이브별 현재 폴더는 호스트가 넘기지 않으므로 플러그인에서는 모든 칸이 모름이다. 받은 실행 폴더의 드라이브와 루트 상대는 그 실행 폴더로 풀고, 다른 드라이브의 드라이브 상대는 `DriveDirUnavailable` 오류다. 호스트가 실행 폴더를 전달하고 SDK의 `run`이 플러그인 시작 전에 고정한다. 호스트가 기준을 모르면 상속된 환경변수도 제거한다. 설치 폴더 기준의 자원은 계속 플러그인 cwd를 쓴다.

## 파일·폴더 경로 (`resolve_path`)

| 입력 | 결과 |
|---|---|
| `""` | `Empty` 오류 |
| NUL 포함 | `Invalid` 오류 |
| `scheme://…`(scheme 두 글자 이상, `file://` 포함) | `NotLocalPath` 오류. 원격·URL은 호출자가 먼저 가른다 |
| `~`, `~/x`(Windows는 `~\x`도) | 고정한 홈 기준. `~` 뒤의 구분자는 여럿이어도 모두 벗겨 홈 아래로 붙인다(`~//bin` → `<홈>/bin`). 홈을 모르거나 상대 경로면 `HomeUnavailable` 오류 |
| `~user`, `~x` | 일반 상대 이름(실행 폴더 기준) |
| 절대 경로 | 그대로 |
| 상대 경로(`./x`, `../y/x`, `rel/x`, `a.md`, `.`, `..`) | 실행 폴더 기준 |

- 구분자가 없는 이름(`a.md`)도 실행 폴더 기준이다. PATH에서 찾지 않는다.
- 결과에서 `.`만 지우고 `..`는 남긴다. `link/../x`를 어휘적으로 접으면 OS가 심볼릭 링크를 따라 푼 결과와 달라지기 때문이다. 판정과 사용이 같은 문자열을 OS에 넘기면 OS가 `..`와 링크를 같은 방식으로 푼다.
- 심볼릭 링크를 푼 실제 경로가 필요한 곳(보안 경계 검사, 같은 파일 판정)은 결과를 `canonical`에 넘긴다. 없는 경로는 오류다.
- 표시·중복 제거용으로 `..`까지 접을 때는 `tasty_utils::path::lexically_normalize`를 쓴다.
- 기준을 명시하는 판(`resolve_path_against`)은 플러그인 설치 폴더 기준 entry, 문서 폴더 기준 링크처럼 일부러 다른 기준을 쓰는 곳을 위한 것이다. 규칙은 같고 기준만 다르다. Windows에서는 기준이 실행 폴더의 모든 역할, 곧 일반 상대의 기준, 루트 상대의 루트, 자기 드라이브의 현재 폴더를 대신한다. 다른 드라이브의 드라이브 상대는 그 드라이브가 실행 폴더의 드라이브면 실행 폴더, 아니면 고정 표를 쓴다. 이때 실행 폴더가 없으면 어느 드라이브가 실행 드라이브인지 모르므로 `LaunchDirUnavailable` 오류다. 기준이 상대 경로면 먼저 실행 폴더 기준으로 푼다.

### OS에 그대로 넘기는 문자열 (`resolve_os_path`)

`--port-file`의 상대 경로는 서버와 CLI 각각의 실행 폴더 기준으로 절대화한다. `~`는 홈으로 펼치지 않는다. Windows에서는 `/c/run/tasty.port`를 `C:\run\tasty.port`로 읽고 쓴다. 서버는 같은 경로로 잠금과 게시 위치를 정한다. 숫자 파일이 링크면 링크 대상을 갱신하고 연결 레코드는 입력한 링크 이름 옆에 둔다.

### 실제 위치 (`real_location`, `same_location`)

같은 값 계약 밖의 파일시스템 단계다. 같은 파일 판정(두 잠금이 같은 파일인가)에 쓴다. 입력은 위 함수로 푼 절대 경로이며 상대 경로는 `InvalidInput` 오류다.

- `real_location(path)`는 경로를 앞에서부터 한 성분씩 푼다. 있는 성분이 링크면 그 자리에서 따른다(링크 뒤의 `..`는 링크를 푼 폴더의 부모다). 있는 성분은 실제 이름(`canonical`, 대소문자·Windows 짧은 이름 포함)으로 바꾼다. 없는 성분은 이름 그대로 붙인다. 없는 성분 뒤의 `..`는 그 이름을 지우고, 그다음 성분부터는 다시 있는지 보고 링크를 따른다. 그래서 `out/missing/../link/x`의 `link`도 풀린다. 이는 부모 폴더를 만든 뒤 POSIX 계열 OS가 그 경로를 푸는 방식과 같다. Windows는 일반 표기 경로의 `..`를 링크를 보기 전에 어휘적으로 접으므로, 링크 뒤에 `..`가 오는 경로에서는 OS가 여는 위치와 다를 수 있다. 링크는 40번까지 따르고 넘으면 오류다.
- `same_location(a, b)`는 두 경로를 푼 위치가 같은지 본다. 없는 파일도 위치로 비교한다.
- 이름 비교는 Windows와 macOS에서 대소문자를 구분하지 않고(기본 볼륨 기준, 볼륨마다 묻지 않으므로 대소문자를 구분하게 둔 볼륨·폴더에서는 같다 쪽으로 넓게 나온다), 그 밖의 OS는 구분한다. 아직 없는 이름도 이 규칙으로 비교한다.

### 바로가기 대상 (`shortcut_target`)

Windows Shell 바로가기는 같은 값 계약 밖의 파일시스템 단계에서 읽는다. 경로 해석기는 `.lnk`를 자동으로 따라가지 않는다. 파일이나 폴더의 **대상 경로**가 필요한 호출처만 사용자가 입력을 확정할 때(Enter·확인·설정 저장) 요청한다. 사람이 넣은 로컬 경로는 `local_path_input`으로 보정하고 호출처의 기준으로 절대화해서 넘긴다. 탐색기에서 링크 자체를 선택할 때와 파일을 저장·삭제·덮어쓸 경로에는 적용하지 않는다.

`tasty_utils::shortcut_target::is_shortcut_name`은 파일 접근 없이 확장자만 본다. Windows에서는 대소문자를 가리지 않고 `.lnk`인 일반 파일을 읽는다. 심볼릭 링크·정션은 따라가지 않는다. 바로가기의 대상이 심볼릭 링크나 정션이면 그 경로를 그대로 돌려준다. 실행 인수·작업 폴더·아이콘은 읽지 않으며 링크를 실행하거나 갱신하지 않는다. 대상이 용도에 맞는 파일·폴더·실행 파일인지는 호출처가 판단한다.

상대 경로는 바로가기가 있는 폴더를 기준으로 확인한다. 기록된 절대 경로에 대상이 없고 상대 경로도 저장돼 있으면 상대 경로로 다시 확인한다. 그래도 찾지 못하면 원래 경로를 담은 `TargetMissing`을 돌려준다. 절대 경로 없이 상대 경로만 기록된 링크도 현재 링크 위치를 기준으로 확인하고, 대상을 찾지 못하면 `NoPathTarget`을 돌려준다.

| 결과 | 뜻 |
|---|---|
| `NotShortcut` | 바로가기가 아닌 이름, 폴더, 심볼릭 링크, 정션. macOS·Linux에서는 파일을 보지 않고 항상 이 값을 돌려준다 |
| `Target(path)` | 연속된 바로가기를 모두 읽고 확인한 최종 경로 |
| `NotAbsolute` · `LinkMissing` | 입력이 상대 경로이거나 링크 파일이 없다 |
| `TargetMissing(path)` | 기록된 대상이 없다. 중간 링크가 사라진 경우도 포함한다 |
| `Denied` | 권한·공유 위반 |
| `Io(kind)` | 그 밖의 파일 오류와 링크 내용과 무관한 Windows Shell 호출 실패 |
| `Corrupt` | 파일 내용이 Shell 링크 형식이 아니거나 Shell이 링크 내용을 읽을 수 없다 |
| `NoPathTarget` | 파일시스템 경로를 얻을 수 없는 대상(가상 대상·MSI 광고 바로가기 등) |
| `TooLong` | 링크 경로가 UTF-16 260단위 이상이거나 대상 경로가 잘릴 수 있다 |
| `Loop` · `TooManyLinks` | 같은 링크로 돌아왔거나 8개를 넘겨야 한다. 중간 경로를 성공으로 돌려주지 않는다 |
| `Busy` · `WorkerLost` | 동시 요청 한도(4개)를 넘었거나 스레드 시작 실패·패닉으로 결과를 받지 못했다 |

동기 함수 `shortcut_target`은 worker에서만 쓴다. [메인 루프](../dev-guide/main-loop-waits.md)에서는 `read_shortcut_target`을 호출하고 즉시 한 번, 완료 통지를 받으면 다시 `ShortcutRead::poll`로 확인한다. 요청을 버려도 진행 중인 읽기를 기다리지 않는다. 편집·취소 뒤의 결과는 호출처가 요청 세대와 원문을 비교해 버린다.

## 실행 명령 (`resolve_command`, `locate_command_in`)

셸처럼 프로그램을 띄우려고 찾는 값에만 적용한다.

- 구분자가 없으면 이름으로 보고 PATH에서 찾는다(`Search`). 구분자가 있으면 `resolve_path`와 같은 규칙으로 실행 폴더 기준 절대 경로다(`Path`). `/`는 모든 OS의 구분자다. Windows는 `\`와 드라이브 접두(`C:`)도 구분자로 본다. macOS·Linux의 `\`는 파일 이름 문자라 `a\b`는 이름이다.
- `~`, `~/…`, `.`, `..`는 구분자가 없어도 폴더를 뜻하므로 경로다. `~name`은 이름이다.
- `locate_command_in`은 `Path`면 그대로, `Search`면 넘겨받은 PATH를 앞에서부터 보고 첫 실행 파일의 절대 경로를 돌려준다. 디렉터리와 실행 권한 없는 파일(macOS·Linux는 `access(X_OK)`)은 건너뛴다. 없으면 `NotFoundInPath`이며 실행 폴더의 같은 이름 파일로 대신하지 않는다.
- PATH의 상대 항목과 빈 항목은 실행 폴더 기준이다. POSIX `execvp`는 자식의 작업 폴더 기준으로 보지만, 그러면 같은 설정이 터미널마다 다른 파일을 가리키고 터미널이 없는 판정(설정 창, 부팅)과 기준이 갈린다. Windows의 드라이브 상대(`C:tools`)·루트 상대(`\tools`) PATH 항목은 명령 입력과 같은 규칙으로 풀어 그 자리에서 찾는다. 기준이 없거나 그 드라이브 폴더가 모름이면 그 항목만 건너뛴다. `~` 항목은 홈으로 펴지 않고 기준 아래 이름 `~`다. 찾은 결과는 언제나 절대 경로다.
- Windows는 PATH 폴더마다 portable-pty 0.9의 `search_path`와 같은 순서로 본다. 적은 이름 그대로를 먼저 보고, 그다음 `PATHEXT`의 확장자 순서(변수가 없으면 `.EXE`)로 이름의 확장자를 바꿔 본다. 판정이 고른 파일과 spawn이 고를 파일이 같다.
- 판정하는 곳과 실행하는 곳은 PATH 탐색 결과 하나를 함께 쓴다. 찾은 절대 경로를 실행에 넘기면 portable-pty가 PATH를 다시 찾지 않는다. 터미널 셸은 자식이 받을 PATH를 `tasty_utils::process::shell_child_path` 하나로 만들어 판정과 spawn이 같은 PATH로 찾는다([터미널 셸](../surfaces/terminal/index.md#pty-셸)).

### 셸에 적용하는 범위

macOS·Linux에서는 사용자 설정과 대체 셸 후보에 같은 명령 해석 규칙을 적용한다. 로그인 셸, `$SHELL`, 일반 셸 경로 순으로 실행 가능한 파일을 찾고 `nologin`·`false`는 건너뛴다. 설정값을 대신할 셸을 찾지 못해도 PTY는 상대 값을 탭 작업 폴더에서 다시 찾지 않는다.

PTY를 직접 열면서 셸을 생략하면 `$SHELL`을 같은 규칙으로 풀고, 환경변수가 없으면 `/bin/sh`를 쓴다. 이 직접 실행 경로에는 로그인 표지 필터가 없다. Windows에서는 계속 절대 경로로 확인된 Git Bash만 실행한다.

설정의 글꼴 파일과 전송 폴더는 실행 폴더를 기준으로 풀고 `~/`는 홈으로 펼친다. 글꼴 판정과 렌더링이 같은 파일을 읽는다. 스크립트는 승인할 때와 단축키·자동 실행 때 같은 OS 경로를 쓴다.

플러그인 설치 폴더와 데이터 홈, CLI 호출자 경로 환경변수는 각 프로세스의 실행 폴더에서 해석한다. 이 값들은 OS 경로이므로 `~`를 홈으로 바꾸지 않는다.

## Windows

규칙은 `crates/tasty-utils/src/path_resolve/windows.rs`에 있다.

| 입력 | 결과 |
|---|---|
| `C:\a`, `C:/a\b` | 절대 경로. 구분자는 `\`로 통일한다(`C:\a\b`) |
| `\\srv\share\a` | UNC 절대 경로 |
| `\\?\C:\a`, `\\?\UNC\srv\share\a` | verbatim 접두를 벗긴 `C:\a`, `\\srv\share\a` |
| `\\?\Volume{…}\a` 등 드라이브·UNC가 아닌 verbatim | 벗기지 않은 절대 경로. 벗기면 기준 아래 상대 이름이 되기 때문이다 |
| `/c`, `/c/a`(한 글자 드라이브) | MSYS 형식을 `C:\`, `C:\a`로 바꾼다 |
| `\a`, `/ab`, `/usr/bin/bash`(한 글자 첫 성분 제외) | 루트 상대. 기준 폴더의 루트(드라이브 `D:` 또는 `\\srv\share`) 아래(`D:\a`) |
| `C:a`, `C:` | 드라이브 상대. C가 기준 폴더의 드라이브면 기준 폴더, 아니면 고정 표의 C 칸 아래(`<C 폴더>\a`). 드라이브 문자의 대소문자는 가리지 않는다 |
| 그 밖의 상대 경로 | 실행 폴더 기준 |

- 한 글자 첫 성분(`/c`, `/c/a`, `/a`)은 루트 상대의 예외로 드라이브로 본다(`/a` → `A:\`). 실행 드라이브 루트 아래의 한 글자 폴더는 `\x`로 가리킨다. PATH 항목도 같다. 그 밖의 MSYS 경로(`/usr/bin/bash`, `/tmp/x`)는 Git 설치 위치나 MSYS 마운트로 옮기지 않고 다른 루트 상대와 같이 기준 루트 아래로 풀며(`D:\usr\bin\bash`), 그 파일이 없으면 없는 경로다.
- 대소문자는 바꾸지 않는다. verbatim 접두를 벗기므로 260자를 넘는 경로는 일부 API에서 실패할 수 있다.
- 실행 폴더 이름을 유니코드로 표현할 수 없으면(짝 없는 서로게이트) 손실 변환하지 않는다. 일반 상대 입력과 실행 드라이브의 드라이브 상대는 실행 폴더가 없을 때와 같은 `LaunchDirUnavailable` 오류이고, 절대 입력과 이름은 그대로 푼다. 루트 상대는 실행 폴더의 이름이 아니라 접두만 쓰므로 풀리고, 다른 드라이브의 드라이브 상대는 고정 표로 풀린다.
- 기준의 루트는 경로의 첫 성분(`Component::Prefix`)에서 읽는다. 드라이브·verbatim 드라이브는 `D:`, UNC·verbatim UNC는 `\\srv\share`이고, 그 밖의 접두(`\\.\pipe`, `\\?\Volume{…}` 등, 실행 폴더든 명시 기준이든)나 유니코드가 아닌 서버·공유 이름이면 루트 상대는 `LaunchDirUnavailable` 오류다. 드라이브 폴더가 모름이면 `DriveDirUnavailable` 오류다. 경계 조건은 `windows.rs` 모듈 시험과 `tests.rs`의 `windows_platform` 시험이 정본이다.

## 완료 조건

- Given Windows에서 파일이나 폴더를 가리키는 `.LNK`, When 대상을 읽으면, Then 인수·작업 폴더·아이콘을 제외한 경로만 돌려주며 바로가기와 대상은 그대로다.
- Given 대상이 지워진 바로가기와 일반 텍스트를 담은 `.lnk`, When 대상을 읽으면, Then 각각 `TargetMissing`과 `Corrupt`다.
- Given 바로가기 두 개가 서로를 가리킨다, When 어느 쪽에서든 대상을 읽으면, Then `Loop`다.
- Given Windows에서 `ProgramFiles`가 `C:\Program Files`인 환경, When 일반 경로와 큰따옴표나 바깥 공백을 붙인 복사본, `%ProgramFiles%\Git\bin\bash.exe`를 보정하고 해석하면, Then 모두 `C:\Program Files\Git\bin\bash.exe`다.
- Given 보정에 성공한 `text`, When 같은 환경에서 다시 보정하면, Then `text`가 같고 `expanded`는 거짓이다.
- Given Windows에서 `"C:\Program Files\Git\bin\bash.exe" --login`, When 보정하면, Then `NotOnePath` 오류다.
- Given 실행 폴더 `D`, When `resolve_path`에 `./x`, `../y/x`, `rel/x`, `a.md`를 주면, Then `D/x`, `D/../y/x`, `D/rel/x`, `D/a.md`를 돌려준다.
- Given PATH `/opt/x:/usr/bin`에 실행 가능한 `/opt/x/zsh`가 있고 실행 폴더에도 `zsh`가 있다, When `zsh`를 실행 명령으로 해석해 찾으면, Then `/opt/x/zsh`다.
- Given PATH 어디에도 `zsh`가 없다, When 찾으면, Then `NotFoundInPath`이고 실행 폴더의 같은 이름 파일을 돌려주지 않는다.
- Given PATH에 상대 항목 `rel`, When `sh`를 찾으면, Then `D/rel/sh`를 본다.
- Given 같은 입력, When 다른 스레드에서 부르거나 그 사이 대상 파일을 만들고 지우면, Then 절대화 결과는 같다.
- Given 지워진 폴더에서 시작한 Tasty, When 상대 입력을 풀면, Then 패닉 없이 `LaunchDirUnavailable` 오류이고 절대 입력은 그대로 풀린다.
- Given `B/out/into` → `B/home` 링크, When `B/out/missing/../into/x`를 `real_location`으로 풀면, Then `B/home/x`다.
- Given 대소문자를 구분하지 않는 플랫폼, When 아직 없는 `B/Later.port`와 `B/later.PORT`를 `same_location`으로 보면, Then 같다. 대소문자를 구분하는 플랫폼에서는 아니다.
- Given Windows 실행 폴더 `D:\launch`와 C 칸 `C:\work`로 고정한 표, When `C:a`, `D:a`를 풀면, Then `C:\work\a`, `D:\launch\a`다(`drive_relative_inputs_follow_the_launch_dir_and_the_table`).
- Given 고정 표의 F 칸이 모름, When `F:a`를 풀면, Then `DriveDirUnavailable` 오류이고 루트로 대신하지 않는다(`drive_relative_inputs_use_the_fixed_drive_folder`).
- Given Windows 실행 폴더 `D:\launch` 또는 `\\srv\share\launch`, When `\a`를 풀면, Then `D:\a` 또는 `\\srv\share\a`다(`rooted_inputs_follow_the_launch_dir_root`).
- Given 명시 기준 `E:\base`, When `E:x`, `D:x`, `\x`를 기준과 함께 풀면, Then `E:\base\x`, 실행 폴더 기준의 `D:` 결과, `E:\x`다(`explicit_bases_replace_only_their_own_drive`, `rooted_inputs_follow_an_explicit_base_root`).
- Given Windows PATH의 첫 항목이 드라이브 상대 또는 루트 상대이고 그 폴더와 다음 항목 폴더에 같은 실행 파일이 있다, When 찾으면, Then 첫 항목의 파일이다(`a_drive_relative_path_entry_is_searched`, `a_rooted_path_entry_is_searched`).

## clippy 강제 — disallowed-methods

| 직접 호출 | 대체 함수 |
|---|---|
| `std::path::Path::join` | 로컬은 `tasty_utils::local_path::LocalPathExt::join_local`, 원격은 `RemotePath::join` |
| `std::env::current_dir` | `tasty_utils::path_resolve::launch_dir` |
| `std::path::absolute` | `tasty_utils::path_resolve::resolve_native_path` |
| `std::fs::canonicalize` | `tasty_utils::path_resolve::canonical` |
| `std::path::Path::canonicalize` | `tasty_utils::path_resolve::canonical` |
| `std::env::home_dir` | `tasty_utils::path::os_home_dir` |
| `directories::BaseDirs::home_dir` | `tasty_utils::path::os_home_dir` |

시작 시 OS 홈과 작업 폴더를 고정한다. HOME 환경 변수 직접 조회는 메서드 검사로 잡히지 않는다. Windows 파일 핸들을 열 때처럼 verbatim 경로 보존이 필요한 곳은 별도 연산을 사용한다.
