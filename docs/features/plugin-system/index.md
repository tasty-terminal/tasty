# 플러그인 관리 (Plugins)

- **Status**: Implemented
- **주체**: 로컬 사용자(플러그인 창) · AI Agent(`tasty plugin` CLI). 원격 접속 사용자는 mirror 로 봄.
- **설계**: 없음
- **코드**: `src/view/plugins.rs`, `src/view/plugins/ui/`, `crates/tasty-cli/src/commands/plugin_cmd.rs`
- **화면**: [아래 절](#화면)

> 이 문서는 *플러그인을 설치·관리* 하는 사용자/에이전트 기능이다. *플러그인을 제작* 하는 법은 [plugin-development](../../dev-guide/plugin-development.md) · [plugin-permissions](../../dev-guide/plugin-permissions.md) · [plugin-development 민감 데이터](../../dev-guide/plugin-development.md#민감-데이터--regular--secret--keyring-선택).

## 목적

플러그인을 설치·활성/비활성·제거하는 기능. [사이드바](../sidebar/index.md) 플러그인 버튼이 여는 **관리 창**(GUI)과 **`tasty plugin` CLI** 두 가지로 제공한다 — tasty-특화 기능이라 [IPC·CLI 제공 기준](../../dev-guide/api-conventions.md#ipc-메서드를-cli로-제공하는-기준)에 따라 IPC/CLI 양면 제공.


GUI에서 플러그인을 끄거나 제거하거나 연결이 끊기면 해당 프로세스의 팝업과 배너를 닫는다. 모든 창과 창이 없는 엔진에서 해당 화면을 사유가 표시된 빈 자리로 바꾼다. 화면 ID, 종류, 마지막 스냅샷과 작업 폴더를 보관한다. 같은 플러그인이 같은 종류를 다시 등록하면 원래 자리에서 복원한다. 사용자가 다른 종류로 바꾼 자리는 복원하지 않는다.

## 내부 동작

### 시작할 때 번들 업데이트

배포용 데스크톱 앱은 시작할 때 플러그인을 띄우기 전에 설치본과 앱에 포함된 번들을 백그라운드에서 비교한다. 업데이트할 플러그인은 검토가 끝날 때까지 띄우지 않고, 나머지는 바로 띄운다. 검토 화면은 첫 윈도우를 준비한 뒤에 연다. 첫 실행 마법사에서 플러그인을 선택한 직후에는 다시 묻지 않는다. 윈도우를 추가로 열거나 헤드리스 서버를 시작해도 검토 화면은 열리지 않는다.

- 설치본보다 버전이 높은 항목은 두 버전을 함께 표시한다. 같은 버전이라도 번들과 파일이 달라 동기화할 항목은 업데이트에 포함한다. 설치할 수 있는 새 플러그인은 별도 목록에 표시한다. 사용자가 제거한 플러그인과 번들보다 높은 버전은 건너뛴다.
- 변경할 항목이 없으면 검토 화면을 열지 않는다. **나중에**를 누르거나 닫으면 설치본을 그대로 둔다. 다음 시작 때 다시 비교한다.
- **업데이트**를 누르면 아래의 일괄 승인 절차를 거친다. 비활성 설정은 유지한다. 설치에 실패하면 해당 항목과 이유를 표시한다.
- 미룬 플러그인은 업데이트에 성공하면 새 버전으로 띄운다. **나중에**를 누르거나 닫았을 때, 120초 안에 확인하지 않았을 때, 시스템 승인을 거절했거나 인증에 실패했을 때는 승인 값이 바뀌지 않으므로 있던 설치본으로 띄운다. 검토하는 동안 플러그인을 켜거나 그 플러그인의 명령을 불러도 띄우지 않으며, 그동안 끈 플러그인은 검토가 끝나도 띄우지 않는다.
- 시스템 승인을 받은 뒤 설치에 실패하면 있던 설치본으로 기동을 시도한다. 그 플러그인의 파일을 쓰지 못한 경우와, 앞 항목의 실패로 묶음이 중단돼 쓰지 못한 경우가 모두 해당한다. 승인 값은 이미 새 묶음을 가리키므로 실행 전 대조가 거절하고, 그 플러그인은 확인 필요가 되어 다시 승인받아야 실행된다([설치 승인과 실행 전 대조](#설치-승인과-실행-전-대조)의 승인한 뒤 실패 규칙).
- 미루는 동안 플러그인 목록에는 실행 중 표시가 없다. 그 플러그인의 되살린 탭은 [복원 자리](../../surfaces/empty/index.md)로 남고, 플러그인이 뜬 뒤 화면에 보일 때 복원한다.

### 설치 승인과 실행 전 대조

배포 빌드에서는 부팅할 때 플러그인을 자동으로 복사하거나 교체하지 않는다. 새로 설치할 때는 파일을 임시 폴더에 준비한다. 매니페스트 서명을 검사하고, 인증되지 않은 패키지는 설치자가 위험을 확인한 경우에만 OS 승인을 요청한다. GUI는 설치·업데이트·제거 요청을 작업 스레드에서 처리한다. 설치와 업데이트가 끝나면 플러그인별로 승인 기록을 저장한다.

- OS 승인은 관리자 소유 저장소에 플러그인별 승인 값을 쓰는 일이다. 승인 값은 플러그인 ID, 버전, OS 대상, 파일별 상대 경로·크기·SHA-256으로 만든 SHA-256이고, 데이터 폴더와 플러그인 ID마다 하나다. 제거의 승인은 그 값을 지운다.
- 저장소는 Linux가 `/var/lib/tasty/plugin-approvals/`, macOS가 `/Library/Application Support/Tasty/plugin-approvals/`이고 root가 소유한 폴더 이름으로 값을 둔다. Windows는 `HKEY_LOCAL_MACHINE\SOFTWARE\Tasty\PluginApprovals` 키의 문자열 값이다.
- 쓰기는 OS에 들어 있는 도구가 한다. Linux GUI는 `pkexec`로, macOS GUI는 `osascript`의 관리자 권한 실행으로, Linux·macOS CLI는 자기 터미널의 `sudo`로 `/bin/sh`를 실행하고, Windows는 GUI와 CLI 모두 UAC로 `cmd.exe`와 `reg.exe`를 실행한다. 인자는 고정된 스크립트와 16진수 값뿐이다. Tasty의 코드는 관리자 권한으로 실행하지 않고, 플러그인 파일도 관리자 권한으로 쓰지 않는다. CLI의 `sudo`는 대화형 터미널이 필요하다.
- 인증 창을 닫거나 인증에 실패하면 승인 값, 파일, 승인 기록을 바꾸지 않는다. Linux에서 인증 에이전트가 없으면 설치하지 않는다. 인증 창이 떠 있는 동안 Tasty가 종료되면 인증 창은 남을 수 있고, 그때 승인하면 승인 값만 바뀌어 해당 플러그인은 확인 필요가 된다.
- 플러그인 창, 설정 창, 첫 실행 마법사에서 누른 추가·재설치·현재 파일 승인·제거와 IPC·CLI의 설치·업데이트·제거는 작업마다 OS 승인을 요청한다. 앞선 인증을 이어 쓰지 않는다. 한 번에 고른 묶음은 한 번만 요청한다.
- 같은 폴더에 대소문자만 다른 이름이 둘 있으면 모든 OS에서 설치·업데이트·현재 파일 승인을 거절한다. 파일과 폴더를 함께 비교하며 빈 폴더도 포함한다.
  - GUI의 **Add** 탭, CLI `tasty plugin install`, IPC `plugin.install`로 폴더에서 설치할 때는 오류에 겹치는 두 상대 경로를 표시한다.
  - Tasty Hub나 GitHub 릴리스에서 받은 패키지의 이름 검사에서 충돌을 발견하면 설치·업데이트를 거절한다. 화면에는 일반적인 실패 사유만 표시하고 두 경로는 로그에 남긴다.
  - 이미 승인된 설치본에 이름 충돌이 있으면 실행 전 대조에서 **파일 변경**으로 판정해 **확인 필요**에 표시한다. 기존 설치 폴더의 충돌은 **확인 필요** 탭의 재설치와 Hub 업데이트도 막는다. 이 경우 Hub 탭에는 플러그인 파일을 저장할 수 없다고 표시한다. OS 승인이 필요한 GUI 제거와 CLI 제거도 거절한다. 설치 폴더에서 겹치는 항목의 이름을 직접 바꾸거나 해당 항목을 지운 뒤 다시 시도한다.
- 설치할 때는 승인 전후에 상대 경로, 크기, SHA-256을 대조하고 설치본을 다시 확인한다. 승인하지 않았거나 파일이 바뀌었으면 기록을 만들지 않는다. 승인한 뒤 파일 확정이나 기록 저장에 실패하면 승인 값은 새 묶음을 가리킨 채 남으므로, 그 플러그인은 확인 필요가 되어 다시 승인받아야 한다.
- 번들 업데이트는 변경 후보를 한 요청에 묶는다. GUI에서는 대상과 제외 사유를 검토한 뒤 시스템 승인으로 넘어간다. Tasty 내부에서 확인 버튼을 눌러야 한다. 창을 닫거나 120초 안에 확인하지 않으면 취소한다. 후보가 모두 제외된 경우 오류가 있는 항목은 CLI 종료 코드에도 반영한다. 승인 전에는 기존 프로세스를 종료하거나 제거 표시를 지우지 않는다. 실행 중에 요청한 업데이트로 버전이 바뀌는 플러그인은 승인 뒤 재시작하므로 관련 화면이 잠시 닫힐 수 있다. 변경이 없는 항목에는 새 기록을 만들지 않는다.
- 제거할 때는 승인 후에 비활성화, 프로세스 종료, 설치 폴더와 승인 기록 삭제를 진행한다. GUI는 프로세스 종료 후 삭제 직전에 승인한 파일 목록과 내용을 다시 대조한다. 그 사이 파일이 바뀌거나 다른 작업이 쓰기 잠금을 보유하면 플러그인은 비활성 상태로 남고 폴더와 승인 기록은 보존된다. 승인 값은 이미 지워졌으므로 그 플러그인은 다시 승인받아야 실행된다. 단순히 끄거나 켤 때는 승인을 요청하지 않는다.
- 승인 기록은 데이터 루트의 `plugin-approvals/`에 플러그인 ID의 SHA-256을 파일명으로 사용해 JSON으로 보관한다. 버전, ID, OS 대상, 설치 또는 업데이트 구분, 승인 시각(UTC Unix 초), 파일별 상대 경로·크기·SHA-256을 담는다. 이 기록은 사용자 권한으로 쓰므로 그것만으로는 승인의 근거가 아니다. 관리자 소유 저장소의 승인 값과 맞아야 승인으로 본다. 설치 폴더 밖의 설정과 로그는 비교하지 않는다.
- 탐색과 프로세스 시작 직전에 승인 기록과 현재 파일을 비교하고, 기록으로 계산한 값을 관리자 소유 저장소의 승인 값과 비교한다. 승인 값이 없으면 미승인, 값이 다르면 파일 변경, 저장소 항목의 소유자나 형식이 맞지 않으면 승인 기록 읽기 실패로 본다. 자동 재시작이나 다시 불러오기를 할 때 검증이 실패하면 해당 설치 폴더를 다시 검사한다. 거절이 확인되면 자동 재시도를 중단하고 `plugin.list`의 `needs_attention`에도 사유를 표시한다. **확인 필요**에서 미승인, 파일 변경, 승인 기록 읽기 실패를 구분한다. **현재 파일 승인**을 선택하면 확인 단계에서 현재 파일로 실행된다는 안내를 읽고 취소하거나 시스템 승인을 요청할 수 있다. 매니페스트 서명이 일치하지 않으면 현재 파일 승인은 제공하지 않는다.
- **재설치**는 동봉 원본이 있으면 그 폴더를 미리 보여준다. 그 밖의 경우 플러그인 폴더를 선택한다. 원래 설치본과 ID가 일치하고 원본 폴더가 별도 위치에 있어야 한다. 설치 확인과 OS 승인 뒤 기존 폴더를 잠시 옮기고 새 파일과 승인 기록을 저장한다. 승인 대기 중 기존 파일이 바뀌면 교체를 중단하고, 기록 저장에 실패하면 옮긴 폴더를 복원한다.

배포용 헤드리스 앱의 `plugin install`, `plugin upgrade-builtins`, `plugin remove`는 같은 데이터 폴더에서 실행 중인 헤드리스 서버와 함께 사용한다. 별도 포트 파일을 지정할 수 없다. 헤드리스 서버에 설치·업데이트·제거를 IPC로 직접 요청하면 오류 코드 `-32017`과 함께 터미널에서 실행할 명령을 알려 준다. Unix에서는 CLI가 자기 터미널에 대상 목록을 표시하고 OS에 새 승인을 요청한다. 지금 설치된 폴더를 다시 검토하려면 해당 폴더 경로로 설치 명령을 실행한다. 미인증 파일은 경고를 읽고 명시적으로 선택해야 한다.

플러그인을 새로 설치하거나 확인 필요 항목을 다시 승인하면 서버가 파일을 재검사한다. 승인 기록에 맞고 활성 상태이면 플러그인을 기동하고 CLI가 새 연결을 기다린다. 비활성 항목은 그대로 둔다. 기동이 실패해도 파일과 승인 기록은 이미 저장되었음을 알린다.

CLI가 직접 파일과 승인 기록을 저장하고 서버에는 `plugin.rescan`으로 플러그인 ID와 작업 단계를 전달한다. 승인 정보는 보내지 않는다. Windows는 실행 파일과 프로세스 작업 폴더를 사용 중일 때 교체나 제거가 실패할 수 있다. CLI는 OS 승인을 받고 파일 쓰기 잠금을 확보한 뒤에만 `retire_for_write`로 기존 프로세스 종료를 요청한다. 서버가 종료를 확인하기 전에는 파일을 바꾸지 않는다. 취소하면 종료 요청도 보내지 않는다. 서버는 자기 폴더에서 기록과 파일을 대조한다. 제거됐거나 승인 기록이 바뀐 기존 프로세스를 종료하며, `--restart-running`을 선택하면 활성 상태로 남은 교체 대상만 다시 실행한다. 재탐색이 실패하면 파일은 이미 저장됐다는 오류가 표시된다.

헤드리스에서 `plugin upgrade-builtins --restart-running`을 실행하면 서버는 재시작을 예약한 ID와 교체 전 기동 세대를 `restarting`에 담아 돌려준다. CLI는 한 묶음에 대해 최대 10초 동안 `plugin.list`에서 새 세대가 실행 중이고 연결됐는지 확인한다. 확인된 항목만 `was_restarted`가 true다. 예약 뒤 연결을 확인하지 못하면 `restart_error`를 기록하고 실패로 종료한다. 이미 저장한 파일은 유지한다. 기존에 승인됐지만 실행 중이 아니었던 항목의 업데이트는 기다리지 않는다.

개발 빌드에서는 OS 승인과 기록 대조를 생략하며 개발 번들을 동기화한다. 매니페스트 서명 판정은 설치 승인이 아니다. 서명 키 신뢰와 미인증 선택은 어느 빌드에서도 저장하지 않는다.

### 설치 후 연동 설정

도구 메뉴에서 플러그인의 연동 설정을 연다. 새로 설치한 플러그인과 번들로 설치된 플러그인에서 같은 메뉴를 사용한다. 설정을 제공하는 버전에만 표시된다. 닫으면 적용하지 않은 변경을 버린다.

Codex의 설정 파일은 훅을 기록할 프로필을 정한다. **codex 명령 덮어쓰기**는 같은 Tasty 데이터 홈을 쓰는 모든 프로필에 적용된다. 새 설치의 기본값은 꺼짐이며 기존 Tasty 래퍼가 있으면 켜짐으로 열린다. 직접 입력한 명령의 복원에 필요하며 Tasty에서 직접 시작한 세션은 별도 도우미를 쓴다. 새 셸부터 적용되며 기존 함수와 별칭이 우선한다. 저장 후 Codex의 `/hooks`에서 훅을 검토한다.

화면 없이 설치할 때는 `tasty codex install --shell-integration on` 또는 `off`로 선택한다. 생략하면 현재 상태를 유지한다. `--config-file` 또는 `--codex-home`으로 훅 대상을 선택한다. IPC의 `codex.install`은 같은 의미의 `shell_integration` 값을 받는다. 저장 응답만으로 실제 셸에서의 활성화나 세션 복원을 판정할 수 없다.

### 창 — 네 탭

- **Installed (list)**: 설치된 플러그인 목록. 각 항목:
  - **이름 줄과 설명**: 상세 이름은 UI 최대 글자 크기·주 글자색·굵기 600(굵은 UI 글꼴 D2Coding Bold)이고, 같은 줄에 버전 Tag(앱 공용 Tag 위젯, mono 작은 글자)와 기본 제공 플러그인이면 기본 Tag `built-in` 이 이어진다. agent 강조색은 built-in 표시에 쓰지 않는다. 설명은 body 크기·보조 글자색·줄 높이 `line-height-ui`(1.4)이며, 상세 열이 넓어도 `measure-lg`(460) 폭에서 줄바꿈한다.
  - **메타 줄**: 상세 이름 줄 아래 `작성자 · id · 홈페이지` 를 ` · ` 로 이은 mono caption·text-muted 한 줄. 작성자가 여럿이면 쉼표로 잇고, 작성자가 없으면 id 가 맨 앞이다. 폭이 모자라면 항목 단위로 다음 줄로 넘어가며, 구분점은 뒤 항목과 함께 넘어가 줄 끝에 점만 남지 않는다. 한 항목이 줄 폭보다 길면 끝을 말줄임한다. 홈페이지가 있으면 마지막 항목이다. scheme 이 `http`·`https`(대소문자 무시)인 주소만 scheme 을 뺀 accent-primary 밑줄 링크로 보이고 누르면 기본 브라우저로 연다. 다른 scheme(`file:`·`javascript:` 등)이나 scheme 없는 값은 다른 항목과 같은 평문으로 보이며 눌러도 열리지 않는다. 본문에 따로 `Homepage:` 줄은 없다. 아바타·이름 줄·메타 줄로 된 정체 블록은 Attention 상세와 같은 위젯(`plugin_detail_identity`)이다.
  - **액션 바**: 상세 아래, 본문 스크롤 밖에 늘 보이는 바. 상세 열 폭 전체를 쓰고 열 아래 끝에 붙으며, 위 1px 구분선이 열 양끝에 닿는다. 왼쪽에 enable/disable Switch 와 현재 상태 라벨(`Enabled`/`Disabled`, 스위치와 한 컨트롤이라 라벨을 눌러도 전환되고 키보드 초점은 한 칸), 오른쪽에 `Configure`(ghost, 톱니 아이콘, 설정 창 Plugins 탭으로 이동)와 `Uninstall`(secondary, 위험 색 글자). 키보드 Tab 순서는 본문 다음 스위치 → Configure → Uninstall 로 화면 순서와 같다.
  - **health error** 인디케이터 (enable 상태인데 오류인 플러그인).
  - **절 배치**: 상세의 절 사이에는 구분선이 없고 `space-lg` 만큼 띄운다. 순서는 `COMMANDS`(명령이 있을 때) → `SURFACE KINDS`(kind 가 있을 때) → `INSTALL PATH` 다. 머리글은 대문자 `font-label` micro·text-muted 이며 본문과 `space-sm` 떨어진다. Surface kinds 는 kind 마다 버전 표시와 같은 공용 Tag(mono 작은 글자)로 보인다.
  - **설치 경로 절**(상세의 마지막 절): 머리글 줄에 대문자 라벨 글꼴 `INSTALL PATH` 와 오른쪽 끝 `Open folder`(secondary sm, 폴더 아이콘, OS 파일 관리자로 연다). 그 아래 설치 경로 한 줄과 `Log: <경로>` 한 줄은 mono caption·text-muted 이고, 공백이 없어도 아무 문자에서 줄바꿈하며 선택할 수 있다. 말줄임·툴팁은 없다. 버튼이 경로 줄에 없으므로 창 최소 폭 720 과 기본 폭 880 에서 긴 경로가 버튼을 밀어내지 않는다.
  - **Commands 절**: 명령마다 한 행. 왼쪽에 명령 제목(라벨 글꼴 term-sm·text-secondary, 길면 말줄임), 오른쪽에 단축키 키캡(할당이 없으면 없음), 행 아래 1px 구분선. 행 높이는 구분선을 포함해 32 이고 아래 여백을 더하지 않는다. 키캡은 매니페스트 조합을 `+` 로 나눠 앞뒤 공백을 빼고, 한 글자 키는 대문자, 나머지는 첫 글자만 대문자로 쓴다(`ctrl + shift + h` → `Ctrl` `Shift` `H`). Windows·Linux 는 이 낱말 키캡을 매니페스트 순서대로 보인다. macOS 는 키바인딩 매핑(`alt` → Command, `option` → Option, `ctrl` → Control)을 거친 뒤 수식키를 Apple 순서 Ctrl · Option · Shift · Command(⌃ ⌥ ⇧ ⌘)로 놓고 키를 맨 뒤에 둔다. 각 수식키는 설정 › 일반의 표시 스타일(`alt_display_style` · `option_display_style` · `shift_display_style`)을 설정 키바인딩 행·수식키 안내와 같이 따른다: `alt` 는 `Alt`/`Cmd`/⌘, `option` 은 `Option`/⌥, `shift` 는 `Shift`/⇧. 기호는 수식키 안내처럼 아이콘 키캡으로 그린다. Ctrl 은 표시 스타일과 글리프가 없어 늘 낱말 `Ctrl` 이다. 표시 스타일은 창을 열 때와 창 안의 플러그인 동작 뒤 목록을 다시 받을 때 읽는다(설정 창과 Plugins 창은 동시에 열리지 않는 modal 이다).
  - **uninstall**: 액션 바의 `Uninstall` 을 누르면 같은 바의 내용이 그 자리에서 확인으로 바뀐다(본문 끝 블록·popup 없음): alertTriangle(16, accent-attention-raised) · `Uninstall {이름}?`(body·text-primary) 아래 안내 한 줄(caption·text-muted) · `Cancel`(ghost) · `Uninstall`(danger). 안내는 기본 제공 플러그인이면 `Built-in — it won't be installed again on the next launch.`, 아니면 `Its files are removed. Settings stay until you delete them.` 다. 확인은 그 plugin id 에 묶이며, 다른 플러그인을 고르면 확인이 취소되어 원래 플러그인으로 돌아와도 평소 바가 보인다. 확인이 열리면 키보드 포커스가 `Cancel` 로 간다. 확인이 열린 동안에는 어느 탭에서든 Esc 가 확인을 취소한다(다른 탭에 가려진 확인도 닫혀, Installed 로 돌아와도 다시 보이지 않는다). 확인이 없을 때 Esc 는 이 창에서 아무 일도 하지 않는다. 짧은 문구는 평소 바와 같은 높이이고, 줄바꿈되는 긴 문구에서는 바가 글 높이만큼 커진다.
- **Attention (확인 필요)**: 등록 거부(서명/신뢰), 예약 id 폴더, 실행 실패(health error) plugin 을 사유·조치와 함께 보여준다. 탭 라벨에 개수를 danger 배지로 표시. 목록은 등록되지 않은 사유(신뢰하지 않은 키 · 서명 무효 · 예약 id, danger)를 먼저, 등록됐지만 실패한 실행 오류(warning)를 마지막에 둔다. 목록 행의 사유 라벨 · 사유 배너 제목 · 액션 바 상태 문구는 사유마다 raised 잉크(`accent-danger-raised` · `accent-warning-raised`)이고, 점 · 선택 띠 · 배너 tint 는 accent 색 그대로다. 목록 행 끝의 severity 점은 액션 바의 점과 같은 `status-dot-size`(8) 지름이다. 상세 맨 위 정체 블록(아바타 · 이름 줄 · `작성자 · id · 홈페이지` 메타 줄)은 Installed 와 같은 위젯이다. 홈페이지는 `http`·`https` 주소일 때만 링크로 싣고, 다른 값은 메타 줄에 넣지 않는다. 그 아래 매니페스트 설명(Installed 와 같은 설명 위젯, 비면 생략)이 사유 배너 앞에 온다. 서명이 유효하지 않은 사유(`SignatureInvalid`)는 매니페스트가 서명한 내용 그대로라는 보장이 없어 설명과 홈페이지를 숨기고, 설명 자리에 `Description hidden — the signature is invalid.`(caption·text-muted, `measure-lg` 폭에서 줄바꿈)를 둔다. 신뢰하지 않은 키(`UnknownKey`)·실행 오류는 매니페스트 설명과 홈페이지를 그대로 보인다. 정체 블록 · 설명 · 사유 배너 · 사유 detail 은 `space-lg` 간격으로 쌓는다. 액션 바도 Installed 와 같은 바 틀(가로 14 · 세로 `space-md` 여백, 위 1px 구분선, 본문 스크롤 밖 열 바닥)이다. 바는 열 폭 전체를 써서 구분선이 열 양끝에 닿는다. 바 안에는 왼쪽에 status-dot 크기의 점과 `Not registered`/`Needs review`(12, 위 raised 잉크), 오른쪽에 사유별 버튼 — 실행 오류는 `Configure`(ghost, 톱니 아이콘), 서명 사유는 `Register anyway`(danger), 예약 id 는 `Remove`(secondary, danger 글자) — 이 있다. 서명 사유의 사유 배너는 Add 탭과 같은 미인증 신뢰 상자(거부 기록의 원인 이름으로 고른 원인 문장과 공통 위험 문단, fingerprint 줄 없음)다. 매니페스트 서명이 맞지 않을 때는 `Register anyway`를 표시하지 않는다. 서명이 없거나 키를 모르는 경우에 이 버튼을 누르면 그 폴더에 `AllowUnverified` 선택을 기록하고 등록한다(`plugin_register_unverified`). 행을 고르는 것만으로는 포커스를 이 버튼에 두지 않는다. 사유별 절 머리글(Signature · Log · Folder)은 상세 절처럼 대문자 `font-label` micro·text-muted 다. 실행 오류 항목은 `Log` 머리글(`plugins.attn_error`) 아래에 그 플러그인의 로그 파일 경로를 예약 id 의 Folder 절과 같은 mono caption · text-muted · 선택 가능 글자로 보인다. 오류 본문은 상세에 싣지 않고 로그에서 확인한다. Signature invalid 항목은 `Signature` 머리글 아래에 고정 설명 `The signature does not match this plugin's files.`과 서명 검증이 실패한 원인(사이드카 파일 없음 · 읽기 오류 · 서명 길이 오류 등) 한 줄을 mono 글자로 보인다.
- **fingerprint 줄**: Attention 서명 절과 Add 신뢰 상자가 같은 줄을 쓴다. colon-hex 값이 16바이트를 넘으면 앞 8바이트와 뒤 8바이트를 ` … `로 이어 한 줄로 보이고, 툴팁과 복사 버튼은 전체 값을 쓴다.
- **Install (add)**: 디렉터리(`tasty-plugin.toml`)에서 설치. 제목 없이 한 화면에서 진행한다.
  - **경로 선택**: `Plugin folder` 머리글 아래 mono 경로 입력, `Find folder…`(폴더 선택 대화상자), `Verify` 버튼과 설명 문단을 둔다. 경로가 비면 `Verify`는 비활성이다. 경로를 고치면 확인한 매니페스트를 버린다. 확인하기 전에는 그 아래에 `Choose a folder and press Verify to read its manifest.` 안내 상자를 두고, 매니페스트를 읽지 못하면(파일 없음·TOML 파싱 실패) 그 자리에 "Can't read tasty-plugin.toml" 오류 상자를, 읽었지만 선언 검사(바이너리 경로·감지기 등)에 실패하면 같은 상자에 "tasty-plugin.toml is not valid" 제목을 둔다. 두 상자 모두 아래 줄에 원문 메시지를 번역하지 않고 보인다. 예외로 [최소 Tasty 버전](#최소-tasty-버전) 거절은 현재 언어 문장으로 보인다.
  - **미리보기**: 경로 선택 바로 아래에 매니페스트 카드(이름·버전, `id · 첫 작성자 +N`(작성자 전체는 툴팁), 설명, surface 종류 Tag, 원본 경로, 홈페이지 링크)와 그 아래 신뢰 판정 상자. 홈페이지 링크는 text-secondary 글자에 밑줄을 늘 긋고, 마우스를 올리면 text-primary, 키보드 포커스면 focus ring 을 두른다. 누르면 기본 브라우저로 연다. 링크는 `http`·`https` 주소만이고, 다른 값은 같은 자리에 밑줄 없는 text-secondary 평문으로 보이며 열리지 않는다. surface 종류가 없으면 caption 크기 `None`을 적는다.
  - **신뢰 판정 상자 다섯 가지**(`PluginTrustKind`): 신뢰한 게시자(success, 그대로 추가) · 미인증 세 가지(모르는 키 · 공개 키 파일 없음 · 서명 없음) · 검증 실패. 미인증 상자는 같은 제목(`Unverified plugin`, 제목 색 `plugin-trust-title-fg`)과 공통 위험 문단(계정 권한으로 파일·네트워크·다른 프로그램에 접근하는 프로그램이다)에 원인 문장만 다르다. 글리프 색은 trusted를 포함해 `plugin_trust_glyph_*` 접근자이며, trusted 본문은 `plugin_trust_body_trusted_fg()`다. 두 trusted 전경은 `accent_success_ink()`를 읽고 채움·테두리는 기존 `accent_success()` tint를 유지한다. 키가 있는 판정(모르는 키·공개 키 파일 없음)에는 fingerprint 줄이 붙는다. 검증에 실패한 경우에는 상자에 실패 사유를 표시한다. Add 탭 판정은 설치·부팅과 같은 `trust_verdict::judge` 라 debug 에서도 서명 없는 폴더는 미인증이다.
  - **액션 바**: Cancel 은 취소할 것이 있을 때만 보인다. 경로 입력의 글자(공백 포함), 확인한 매니페스트, 매니페스트 읽기·검사 오류, 확인 필요 탭에서 시작한 재설치 가운데 하나라도 있으면 보이고, 막 열었거나 취소했거나 추가에 성공한 뒤에는 없다. Cancel 은 이 탭에 남아 그것들을 모두 비우고 키보드 포커스를 경로 입력으로 옮긴다(클릭·Enter·Space·Esc 모두 같다). 버튼이 없어도 바의 자리·높이·위 구분선은 그대로다. 매니페스트를 확인한 뒤에는 오른쪽에 Cancel과 `Add plugin`을 두고 왼쪽은 비운다. 미인증 세 가지는 버튼이 danger `Add anyway`(`InstallUnverified`)이고, 판정을 처음 보일 때 Cancel 이 포커스를 받아 Enter 는 취소다. Esc 도 취소다. 추가를 보낸 뒤 결과가 오기 전에는 두 버튼을 라벨과 폭 그대로 disabled로 두고 버튼 왼쪽에 Spinner 와 `Adding…`(caption `text-muted`)을 보이며 두 번째 요청을 보내지 않는다. 처리 중에는 취소할 것이 없어도(확인 필요 탭의 파일 승인 등) 비활성 Cancel과 진행 표시가 보인다. 실패하면 판정을 남기고 성공하면 입력 화면으로 돌아간다. 이미 설치했거나 검증에 실패했을 때는, 버튼을 disabled로 두고 왼쪽에 그 이유(caption)를 적는다. 이미 설치된 플러그인도 신뢰 상자는 판정대로 그린다.

### 계정 창

플러그인이 등록한 계정 관리 페이지를 한 창에 모은다. 플러그인 관리 창과는 별개의 모달 창이다. 도구 모음의 **계정**(`accounts`) 항목이나 명령 `open_accounts`(기본 단축키 없음, 명령 팔레트에서도 실행)로 연다. 이미 떠 있으면 그 창에 포커스를 주고, 다른 모달이 떠 있으면 열지 않는다.

- 왼쪽 목록에는 활성 플러그인이 `[[contributes.account_pages]]`로 등록한 페이지가 번역한 제목 순서로 나온다. 플러그인이 꺼지면 그 페이지가 목록에서 바로 빠진다.
- 처음에는 이번 실행에서 마지막으로 본 페이지를, 없으면 첫 페이지를 연다. 플러그인이 모두 꺼져 목록이 빈 채로 창을 닫아도 비기 전에 본 페이지를 기억한다. 이 기억은 저장하지 않는다.
- 오른쪽에는 고른 페이지를 플러그인이 그린다. 페이지는 한 번에 하나만 열려 있고, 다른 페이지로 옮기거나 창을 닫으면 앞의 페이지를 닫는다.
- 첫 화면이 오기 전에는 `Loading accounts`를 보인다. 플러그인이 멈췄거나 페이지를 열지 못하면 `Can't show this page`와 `Try again`을 보이고, 누를 때만 다시 연다. 프로세스가 죽은 플러그인은 호스트의 무응답 검사가 다시 띄운 뒤(1분 남짓)에야 `Try again`으로 열린다. 다시 띄우기에 실패하면 간격을 늘려 재시도하고 연속 실패 한도에서 자동으로 비활성화하며, 그때는 행이 목록에 남아도 플러그인을 다시 켜야 페이지가 열린다(간격과 한도는 아래 "CLI" 절).
- 등록한 페이지가 없으면 `No accounts to manage`를 보인다.
- Tab은 목록, 페이지, 머리의 닫기 버튼 순서로 옮기고 처음으로 돈다. Shift+Tab은 반대다. 페이지 안의 순서는 플러그인이 정하고, 마지막(Shift+Tab이면 첫) 컨트롤을 지나면 페이지를 나간다. 머리에 닫기 버튼이 없으면(OS 닫기 버튼을 쓰는 창) 목록과 페이지만 돈다. 이전 SDK로 빌드한 플러그인의 페이지에서는 Tab이 나가지 않으므로 마우스로 옮긴다.
- 목록에서는 위·아래·Home·End가 옮기면서 고르고 끝에서 돌지 않는다.
- 창은 Esc, 머리의 닫기 버튼, OS 닫기 버튼으로 닫는다.
- 계정 정보의 저장과 로그인은 각 플러그인이 맡는다. 호스트는 계정을 저장하지 않는다.

페이지 등록 방법은 [플러그인 제작 가이드](../../dev-guide/plugin-development.md#계정-페이지)에 있다.

### Tasty Hub의 공식 플러그인

플러그인 창의 **Tasty Hub** 탭에서 공식 플러그인을 찾아 설치하고 업데이트하고 제거한다. hub 주소는 공식 주소로 고정되어 있다. 창을 열거나 탭을 고른 것만으로는 접속하지 않고, `Find plugins on Tasty Hub`나 설치됨 탭의 `Check for updates`를 눌러야 접속한다. 시작할 때나 일정 시간마다 새 버전을 확인하지 않는다.

- Tasty가 아는 공식 id 목록에 있고 hub가 인증한 플러그인만 보이고 받는다. 둘 중 하나라도 아닌 것은 파일이 있어도 목록과 새 버전 확인에 나오지 않으며 받지 않는다.
- 목록은 hub의 열 개 단위 쪽으로 나뉘며 검색할 수 있다. 공식 플러그인이 없는 쪽은 건너뛰고 있는 쪽을 보인다. 읽어 보니 한 방향의 남은 쪽이 모두 비었으면 새로 찾거나 검색할 때까지 그 방향의 버튼을 끈다. 접속하지 못하면 이유와 다시 시도 버튼을 보이고, 이미 설치한 플러그인과 다른 탭은 그대로 쓴다.
- 설치와 업데이트는 파일 받기, hub의 해시와 대조, 임시 폴더에 풀기, 버전 확인, [설치 승인](#설치-승인과-실행-전-대조), 파일 교체 순서다. 해시가 다르거나 받은 파일이 누른 플러그인의 것이 아니면 설치하지 않고 OS에도 묻지 않는다. 업데이트는 받은 파일의 버전이 설치된 버전보다 높을 때만 이어 가고, 아니면 묻지 않고 실패로 끝낸다. 받는 동안 설치본이 바뀔 수 있어 OS에 묻기 직전에 설치 폴더의 버전과 다시 비교한다. 푼 폴더가 그 뒤에 바뀌었으면 묻지 않고 실패로 끝낸다. 임시 폴더는 끝나거나 취소하면 뒤에서 지운다.
- 플러그인이 대상으로 하는 Tasty의 major.minor가 실행 중인 것과 다르면 경고하고, 사용자가 계속하면 설치한다. major.minor가 같으면 패치가 모자라도 경고 없이 설치한다. 최소 버전으로 거절하지 않고 설치했다는 것은 승인 기록에 그 버전과 함께 남아, 요구하는 Tasty가 더 높은 플러그인도 다음 실행에서 읽힌다.
- 한 번에 한 플러그인만 바꾼다. 목록과 진행 중인 작업, 확인 결과는 탭을 바꿔도 창을 닫을 때까지 남는다. 답하지 않은 경고와 제거 확인은 탭을 떠나면 닫힌다. 받는 동안이나 OS 인증·설치·제거가 도는 동안 그 플러그인의 행이 가려졌으면(탭 이동, 검색, 쪽 이동, 다른 행 선택) 그 뒤에 생기는 경고, 인증 거절, 실패는 보이지 않고 그 작업을 버린다. 인증은 통과했는데 제거가 실패한 경우의 오류 토스트는 가려졌어도 나온다. 경고가 필요 없으면 그대로 이어 간다.
- 업데이트는 도는 프로세스를 멈추고 폴더를 바꾼 뒤 다시 시작한다. 실패하면 옛 폴더가 제자리에 남는다.
- 새 버전은 hub의 버전이 설치된 버전보다 높을 때만 표시한다. 프리릴리스는 같은 번호의 정식판보다 낮게 본다.

[첫 실행 마법사](../settings/index.md#첫-실행-설정)에서는 같은 목록에서 여럿을 고르거나 **공식 플러그인 모두 설치**를 누른다. 모두 설치는 Hub 트래픽을 줄이기 위해 [마켓플레이스 배포 원칙](../../principles/plugins.md#배포)의 예외로 [공식 플러그인 저장소](https://github.com/tasty-terminal/tasty-official-plugins/releases/latest)의 최신 릴리스에서 직접 받는다. 최신 태그를 한 번 정하고 그 태그의 플랫폼별 TSV에 있는 파일을 받는다. 이 경로에서는 Hub나 TSV의 해시와 대조하지 않는다. 압축 풀기, 폴더와 매니페스트의 id 확인, 버전 경고, 설치 승인은 같다. 동봉 플러그인과 받은 플러그인을 한 번에 승인받고 이 컴퓨터에서 계산한 파일별 SHA-256을 승인 기록에 남긴다.

### CLI (`tasty plugin …`)

`list` / `show <id>` / `install <path>` / `remove <id>` / `enable <id>` / `disable <id>` / `upgrade-builtins` / `logs <id>` / `doctor <id>` 등. CLI install 은 설치한 뒤 비활성 표시가 없으면 바로 켜고 시작한다.

설치(GUI Add 탭·`plugin.install`)는 설치본을 확정하기 전에 신뢰 판정을 한다. 키로 출처를 확인하지 못한 미인증 플러그인은 호출자가 명시적으로 고른 경우에만 설치한다. 판정에서 거부되면 플러그인 폴더·명령·번역을 하나도 쓰지 않고, 실패 응답에 실제 원인(서명 없음·모르는 키·공개 키 파일 없음·공개 키 불일치·검증 오류)을 담는다. 미인증이라 거부한 `plugin.install` 오류(`-32000`)는 `data`에 `{"unverified": "<원인>", "plugin_id": "<id>"}`를 싣는다. 원인 이름은 `unknown-key` · `missing-pubkey` · `unsigned`다. 매니페스트 서명이 맞지 않으면 `--allow-unverified`를 적용하지 않고 거절한다. 복사한 뒤 패키지 목록에 들어가지 않으면 복사한 폴더를 지우고, 그 거부 사유로 실패한다. 같은 ID에 이미 있던 비활성 표시는 그대로 남는다. 그래서 비활성 표시가 있어도 등록되지 않은 설치를 성공으로 알리지 않고, 신뢰 판정에서 거부된 뒤 고친 플러그인을 다시 설치하면 `already installed`로 막히지 않는다. 되돌림 범위는 신뢰 판정·등록 거부까지다. 등록한 뒤 활성화(`enable after install failed`)가 실패하면 설치 폴더는 남고 오류만 돌려준다. 공개 키 파일의 키로 서명이 검증되지 않으면 서명 불일치로 거절한다. GUI 의 추가·미인증 선택과 확인 필요 탭의 등록은 화면이 보인 매니페스트의 SHA-256 을 싣는다. 설치 시점의 매니페스트가 그 값과 다르면(예: Verify 뒤 같은 키로 다시 서명한 경우) 설치하지 않고 다시 확인하라는 오류로 끝난다. 판정한 뒤 복사하는 사이에 원본이 바뀌어도 복사본의 매니페스트를 판정한 값과 대조해 되돌린다. CLI 설치는 미리보기가 없어 명령 시점의 내용을 판정한다.

플러그인을 띄우지 못하거나 연결하지 못하면 알림 목록에 경고가 남고, 실패가 쌓여 자동으로 끄면 오류가 남는다. 사용자가 켜지 않았는데 이어지는 같은 플러그인의 실패는 10 초 창 안에서 한 건으로 묶는다. 사용자가 다시 켜면 새 묶음이 시작되므로, 실패한 enable 마다 그 결과가 알림으로 남는다. 앱 부팅 때 띄우지 못한 플러그인은 10 초·20 초 뒤 자동으로 다시 띄우고, 세 번 연속 실패하면 자동으로 끈다. 사용자가 직접 켤 때의 실패는 다시 시도하지 않고 바로 알린다. 에이전트는 `plugin.enable` 응답의 기동 세대로 `plugin.show`의 `start`를 읽어 그 요청의 연결 성공·실패·취소를 확인하고, `plugin.list`·`plugin.show`의 `auto_disabled`·`last_failure`로 상태를 본다. 계약은 [플러그인 개발](../../dev-guide/plugin-development.md)의 "기동과 연결"에 있다.

- Given 실행 비트가 없는 진입점, When `tasty plugin enable <id>`, Then 명령은 `spawn_failed` 또는 `connect_failed` 원인과 함께 실패로 끝나고 알림 목록에 경고 한 건이 생긴다. 다시 띄우는 재시도는 없다.
- Given 앱 부팅, When 한 플러그인을 띄우거나 연결하지 못하면, Then 10 초 뒤 다시 띄우고 또 실패하면 20 초 뒤 다시 띄우며, 세 번째 실패에서 `auto_disabled`가 true 이고 `last_failure`에 사유와 자동 비활성화 오류가 남는다. 그 사이 연결에 성공하면 연속 실패 기록을 지운다. 기다리는 동안 사용자가 끄거나 지우면 다시 띄우지 않는다.
- Given 기동 중인 플러그인, When 연결 전에 disable 하면, Then 그 기동 세대는 `cancelled`이고 실패 알림은 없다.
- Given 사용자가 다시 켜지 않은 채 10 초 안에 세 번 기동에 실패한 플러그인, When 상태를 보면, Then `auto_disabled`가 true 이고 알림은 경고 한 건과 자동 비활성화 오류 한 건이다.
- Given 무응답으로 재시작했는데 다시 띄우거나 연결하지 못한 플러그인, When 10 초가 지나면, Then 다시 띄우고, 연결하면 열려 있던 surface 내용이 다시 나온다. 연속 세 번 실패하면 `auto_disabled`가 true 이고 자동 비활성화 오류가 남는다. 그 전에 사용자가 끄면 다시 띄우지 않는다. 그 전에 번들 업데이트가 그 plugin 의 파일을 바꾸면 교체가 성공한 뒤 새 버전을 띄우고, 이 기동이 실패해도 자동 재시작의 연속 실패로 세지 않는다. 설치본을 바꾸지 않은 채 교체가 실패하면 원래의 재시도를 이어 가고, 파일을 바꾼 뒤 쓴 파일이 검증을 통과하지 못했거나 config 쓰기가 실패했으면, 또는 쓰기 결과가 불확실하면 띄우지 않는다. 연결을 기다리던 자동 재시작을 `--restart-running` 교체가 멈췄거나, 무응답 재시작의 옛 프로세스를 회수하는 중에 교체가 시작됐다가 설치본을 바꾸지 않은 채 실패하면 (회수가 끝나는 대로) 바로 다시 띄운다.
- Given 실행할 수 없는 진입점을 가진 플러그인, When 10 초 안에 `tasty plugin enable` 을 세 번 하면, Then 앞의 두 번은 각각 경고를 남기고 세 번째는 자동 비활성화 오류 한 건을 남기며 `auto_disabled`가 true 다. 네 번째 enable 은 자동 비활성화를 풀고 다시 시작한다.

미인증 선택은 저장하지 않는다. 같은 플러그인을 다시 설치하면 다시 묻는다. 선택한 뒤에는 목록의 미인증 표시 외에 실행 제한을 두지 않는다. 현재 서명 판정은 매니페스트 한 파일(`tasty-plugin.toml`)이 Tasty에 내장된 키로 서명됐는지만 확인한다. 사용자가 키를 신뢰 목록에 넣는 기능은 없다(2026-12-21 결정). 바이너리·부속 파일의 내용이나 악성 여부를 확인하지 않고 실행 중 동작을 막지도 않는다([플러그인 패키징](../../dev-guide/plugin-packaging.md#서명)). 소스 검토와 검증 빌드 바이너리에 대한 인증은 [플러그인 원칙](../../principles/plugins.md)이 정한 향후 기능이며, 이 판정의 `Trusted`를 그 인증으로 읽지 않는다. 플러그인의 행위 책임은 플러그인과 그것을 고른 사용자에게 있다. 본체는 이 선택을 근거로 외부 권한이나 설정을 스스로 바꾸지 않는다. CLI `tasty plugin install`은 `--allow-unverified`(IPC `allow_unverified: true`)가 없으면 미인증 플러그인을 거부하고, 오류 `data.unverified`로 원인을 알아 현재 언어의 경고와 그 플래그를 쓰는 명령을 표준 오류에 보인다. release 부팅 탐색은 승인 기록과 파일이 일치하는 플러그인만 등록하고, debug 부팅 탐색은 작업 공간의 번들 plugin 이 서명 없이 빌드되기 때문에 서명을 건너뛴다.

#### 예약 id (`com.tasty.`)

`com.tasty.`로 시작하는 id는 공식 플러그인 전용이다. [공식 id 목록](../../dev-guide/plugin-packaging.md#공식-id-목록)에 없는 `com.tasty.*` 플러그인은 debug·release 모두, 서명 판정보다 먼저 거부한다. 이 판정은 id만 본다. 공식 id를 쓴 다른 바이너리는 위 서명 판정이 다룬다.

- 설치(GUI Add 탭·`plugin.install`·확인 필요 탭의 등록)는 공통 매니페스트 검증에서 실패하므로 폴더를 쓰지 않는다. `--allow-unverified`로도 설치되지 않는다. Add 탭은 "tasty-plugin.toml is not valid" 상자 아래 줄에 원문 이유를 보이고 미리보기·추가 버튼을 두지 않는다. `plugin.install` 오류(`-32000`)의 `data`는 `{"reserved_id": "<id>", "plugin_id": "<id>"}`다.
- 플러그인 폴더에 직접 넣은 것은 부팅·재탐색 때 등록하지 않고 경고 로그를 남긴다. 그 폴더가 새로 보일 때 알림 목록에 경고 한 건(제목 `Plugin '<id>' was not registered`, 본문은 접두 사유와 Plugins › Attention 안내)을 남기고, 같은 폴더가 남아 있는 동안 재탐색마다 다시 알리지 않는다. 폴더를 자동으로 지우지 않는다.
- 그 폴더는 확인 필요 탭에 폴더마다 한 행으로 보이고 탭 배지와 사이드바 배지에 함께 센다. 행과 상세는 폴더 이름과 매니페스트 id만 보인다. 공식이 아닌 매니페스트는 자기를 Tasty처럼 적을 수 있어 표시 이름·작성자·설명·홈페이지·버전을 보이지 않는다. 같은 id의 폴더가 둘이면 행도 둘이고 각각 고를 수 있다. 조치는 `Remove`뿐이다. 행을 고른 것만으로 포커스가 `Remove`로 가지 않는다.
- `Remove`를 누르면 바가 그 자리에서 확인으로 바뀌고 포커스가 `Cancel`에 간다. Esc·`Cancel`·다른 행 선택이 취소한다. 확인하면 `Removing…` 상태로 두 버튼이 비활성이 되고, 끝날 때까지 Esc와 행 클릭을 무시한다. 좁으면 버튼 묶음이 아래 줄로 내려가고, 더 좁으면 글리프도 글 위로 올라간다.
- 제거는 파일 작업 줄의 작업자 스레드에서 그 폴더만 지운다. 차례가 오면 경로가 아직 예약 id 목록에 있는지 다시 찾고, 지우기 직전에 부모가 플러그인 루트와 정확히 같은지, 링크가 아닌 디렉터리인지, 매니페스트가 여전히 거부되는 id인지 확인한다. 조건에 맞지 않거나 매니페스트를 읽지 못하면 지우지 않고 실패한다. 매니페스트 파일이 없으면 앞선 제거가 멈춘 잔여로 보고 지운다. `plugins.toml`은 바꾸지 않는다. 같은 id의 다른 폴더가 있을 수 있기 때문이다.
- 성공하면 행이 빠지고 두 배지가 줄며 창에 토스트 `Removed '<폴더>'.`가 뜬다. 폴더를 앱 밖에서 이미 지웠어도 목표 상태이므로 성공으로 처리한다. 실패하면 창에 토스트 `Remove failed: <이유>`가 뜨고 바가 평소로 돌아가며 행은 남아 다시 시도할 수 있다. 링크 폴더는 이 경우로 실패하고 대상을 건드리지 않는다. 행은 링크를 직접 지울 때까지 남는다. 창을 닫은 뒤 끝나면 실패만 메인 창 토스트로 알린다.
- 한계: `remove_dir_all`이 도중에 실패하고 매니페스트가 이미 지워졌다면, 다음 재탐색이 그 폴더를 건너뛰어 행 없이 파일이 남을 수 있다. 재탐색 전에는 행이 남아 다시 시도할 수 있다.
- 등록되지 않은 id라 `plugin.list`에 없다. `tasty plugin remove <id>`·`enable`·`disable`은 폴더를 지우지 않고 실패하며, 예약 id 목록에 있는 id면 오류 문구가 확인 필요 탭의 제거를 안내한다. 같은 id의 폴더가 여럿일 수 있어 id로는 지울 폴더를 정할 수 없다.
- 번들 설치·`upgrade-builtins`는 번들 폴더 매니페스트의 id가 폴더 이름의 공식 id와 다르면 복사 없이 실패로 남긴다. `upgrade-builtins` 보고에서는 `Failed`다.

- Given `id = "com.tasty.fake"` 매니페스트 폴더, When `tasty plugin install <폴더>`(서명 여부·`--allow-unverified` 무관), Then 명령은 실패하고 `data.reserved_id`가 그 id 이며, 플러그인 폴더·`plugins.toml`이 바뀌지 않는다.
- Given 같은 폴더, When GUI Add 탭에서 Verify, Then "tasty-plugin.toml is not valid" 상자에 예약 id 이유가 보이고 추가 버튼이 없다.
- Given 플러그인 폴더에 직접 넣은 `com.tasty.fake`, When 인스턴스를 시작한다, Then `plugin.list`에 없고 경고 로그와 경고 알림 한 건이 남는다.
- Given 폴더 이름이 id와 다르고 같은 id의 다른 폴더가 있는 예약 id 항목, When 그 행에서 `Remove`를 확인한다, Then 그 폴더만 지워지고 다른 폴더는 남으며 탭·사이드바 배지가 하나 줄어든다.
- Given 예약 id 행의 확인 상태, When 그 폴더의 매니페스트가 허용되는 id로 바뀐 뒤 확인한다, Then 폴더는 남고 실패 토스트가 뜨며 바가 평소로 돌아간다.
- Given 예약 id 폴더, When `tasty plugin remove <id>`, Then 명령은 실패하고 오류가 확인 필요 탭을 안내하며 폴더는 남는다. 목록에 없는 id의 오류는 `not installed`다.
- Given 공식 목록에서 빠진 `com.tasty.mesh-demo`의 남은 설치 폴더(매니페스트가 있고 호스트 검증을 통과함. 매니페스트가 없으면 건너뛰고, 검증 실패면 경고 뒤 건너뛴다), When 탐색, Then 예약 id 항목으로 확인 필요 탭에 뜨고 실행되지 않으며 폴더는 남는다(`discovery_reserved_tests.rs`).
- Given 공식 목록의 id(`com.tasty.agent-stream` 포함) 또는 `com.example.x` 같은 다른 접두, When 설치·탐색, Then 예약 ID 검사를 통과하고 일반 설치 절차를 따른다.

`enable <id>` / `disable <id>` 는 발견된 설치 패키지가 있는 ID만 받는다. 미설치 ID는
GUI·headless 모두 실패하며, 설정 파일과 메모리의 활성/비활성 상태를 바꾸거나 성공 이벤트를
발행하지 않는다. 토글 실패 응답은 기존 `-32000`과 `enable failed:` / `disable failed:`
접두어를 유지하고 `plugin '<id>' not installed`를 이유로 돌려준다. 예약 id 목록에 있는 id는 그 이유
대신 확인 필요 탭의 제거를 안내한다. 설치·부팅은 패키지 목록을 채운 뒤 토글을 수행한다.

끄거나(`disable`) 지우면(`remove`) 그 플러그인이 등록한 surface kind 는 재부팅 없이 **철회**된다
([플러그인 제작 가이드](../../dev-guide/plugin-development.md)). 그 kind 로
새 surface 를 만들려는 요청은 "그 kind 를 제공하던 plugin 이 꺼졌거나, 다시 켠 뒤 아직 연결되지 않았다" 는
사유로 거절되고(IPC 오류 문장, 사용자 조작이면 경고 toast), `surface.kinds` · 서피스 변환 팝업 목록에서 빠진다. 이미 열린 surface 는
닫거나 바꾸지 않는다 — 다시 켜면 이어진다. 닫은 탭 복원 · 프리셋 적용처럼 복원하는 경로는 그 자리를
kind 대기 placeholder 로 두었다가 다시 켜면 채운다.

#### 최소 Tasty 버전

매니페스트의 선택 키 `min_tasty_version`은 그 플러그인을 받아들일 가장 낮은 Tasty 버전이다. 키가 없는 매니페스트는 지금처럼 받아들인다. 형식과 비교 규칙의 정본은 `check_min_tasty_version_source`(`crates/tasty-plugin-manifest/src/host_version.rs`)와 그 시험(`min_tasty_version_tests.rs`)이다.

- 실행 중인 Tasty가 요구보다 낮으면 release 빌드는 플러그인을 받아들이지 않는다. [Tasty Hub에서 받은 것](#tasty-hub의-공식-플러그인)은 major.minor로 비교한다. 사유에는 요구 버전과 현재 버전이 함께 있다.
- 이 판정은 서명 판정과 다른 매니페스트 선언 검사보다 먼저 한다. 이 판이 모르는 선언을 쓰는 새 플러그인도 선언 오류가 아니라 "더 새 Tasty가 필요하다"로 알린다.
- 부팅·재탐색은 그 폴더를 등록하지 않고 사유를 영어 로그에만 남긴다. CLI 플러그인 명령 적재의 경고, `plugin doctor`·`plugin install` 오류, Add 탭의 "tasty-plugin.toml is not valid" 상자, `plugin upgrade-builtins`의 실패 항목은 같은 사유를 현재 언어로 보인다. 설치는 폴더를 쓰기 전에 실패한다.
- 개발 빌드의 부팅 동기화와 수동 업데이트는 번들 매니페스트의 UTF-8·TOML 오류나 잘못된 `min_tasty_version`을 폴더 ID와 서명 검사보다 먼저 거른다. 매니페스트가 없는 폴더는 개발 빌드 부팅 때 설치본이 없으면 복사할 수 있지만 탐색에서 등록되지 않는다. 배포 빌드에서는 부팅 때 복사하지 않으며, 업데이트할 때 더 높은 Tasty를 요구하는 항목을 제외한다.
- debug 빌드의 경고는 최소 버전 판정만 통과시킨다. 그 뒤 폴더 id가 다르면 복사하지 않고, 설치본과 번들의 버전 비교는 그대로 적용한다(`--force`가 없으면 설치본이 높을 때 갱신하지 않고, 같은 판이면 내용만 맞춘다. `--force`는 버전을 비교하지 않고 덮는다).
- 그 밖의 선언 오류로 번들 버전을 읽지 못하면 개발 빌드는 부팅 시 기존 설치본을 유지한다. 설치본이 없으면 복사 후 탐색에서 등록 여부를 정한다. 배포 빌드에서 `plugin upgrade-builtins --force`를 사용해도 잘못된 선언이나 매니페스트 서명 불일치를 무시할 수 없고 변경 대상은 OS 승인을 거친다.
- debug 빌드는 버전이 부족해도 요구 버전과 현재 버전을 담은 경고 로그만 남기고 받아들인다. develop의 본체 버전은 마지막 릴리스 값에 머물지만 잠금된 공식 플러그인은 다음 판의 계약을 요구하기 때문이다. 형식 오류는 debug에서도 거절한다.
- 공개된 v0.14.0 이하는 이 키를 모르고 무시한다.

### 설정(configure)

플러그인별 설정은 이 창이 아니라 [설정 창](../settings/index.md) 의 Plugins 탭에서 편집한다.

## 인터페이스

- **사용자(GUI)**: 사이드바 플러그인 버튼 → 관리 창. 탭 전환, 토글/설치/제거.
- **AI Agent(CLI)**: `tasty plugin {list,show,install,remove,enable,disable,upgrade-builtins,logs,doctor}`.
- **연결**:
  - 플러그인 설정 → [`features/settings/`](../settings/index.md) (Plugins 탭)
  - 플러그인 제작/호스트 호출/민감데이터 → [plugin-development](../../dev-guide/plugin-development.md) · [plugin-permissions](../../dev-guide/plugin-permissions.md) · [plugin-development 민감 데이터](../../dev-guide/plugin-development.md#민감-데이터--regular--secret--keyring-선택)

## 비-목표

- 플러그인 *제작*(SDK·매니페스트·호스트 호출 계약·서명) — dev-guide.
- [Tasty Hub 설치 링크](../../installation.md#tasty-hub-설치-링크)는 테마·언어팩·스크립트를 지원한다. 플러그인은 [인증 산출물](../../principles/plugins.md#배포)이 준비될 때까지 링크로 설치할 수 없다.

## Acceptance Criteria

- 사이드바 플러그인 버튼 클릭 시 관리 창이 열린다 (Installed / Attention / Install 탭).
- Installed 에서 enable/disable 토글이 동작하고, 오류 플러그인에 health 인디케이터가 뜬다.
- Given 창 최소 폭 720 또는 기본 폭 880 과 열 폭보다 긴 설치 경로, When 그 플러그인을 고르면, Then `Open folder` 와 설치 경로·로그 경로 전체가 창 안에 보인다.
- Install 탭에서 디렉터리 설치 시 매니페스트 미리보기와 신뢰 검증을 거친다.
- `tasty plugin list`와 `plugin.list`는 GUI와 헤드리스 모두 등록된 항목을 `plugins`에, 확인이 필요한 항목을 `needs_attention`에 담는다. 확인이 필요한 항목은 매니페스트의 `id`·`version`과 거절 사유 `reason`만 포함한다. 승인 기록 없음은 `approval_missing`, 승인 뒤 파일 변경은 `files_changed`, 기록 손상은 `approval_invalid`, 알 수 없는 서명 키는 `unknown_key`, 서명 검증 실패는 `signature_invalid`다.
- `tasty plugin list/install/remove/enable/disable` CLI 가 동일 동작을 수행한다.
- Given 신뢰 판정에서 거부되는 플러그인과 같은 ID의 비활성 표시, When 설치하면, Then 실제 원인이 담긴 오류로 끝나고 플러그인 폴더·`plugins.toml`이 설치 전과 같다.
- Given 서명하지 않은 키의 공개 키 파일, When 설치하면(`--allow-unverified` 무관), Then 공개 키 불일치 오류로 끝난다.
- 미설치 ID의 enable/disable은 GUI·headless 모두 실패하고, 기존 설정 파일은 바이트 단위로 유지되며 없던 설정 파일을 만들지 않는다.
- 설치된 plugin은 disable 후 enable로 다시 실행할 수 있다.
- Given surface kind 를 등록한 plugin 이 켜져 있고 When 그 plugin 을 disable 하거나 remove 하면 Then 그 kind 로 새 surface 를 만드는 요청은 "제공 plugin 이 꺼졌거나 아직 다시 연결되지 않았다" 는 사유로 거절되고 `surface.kinds` 에서 빠지며, 이미 열린 그 kind 의 surface 는 그대로 남는다.
- Given 위처럼 철회된 kind 가 있고 When 그 plugin 을 다시 enable 하면 Then 그 kind 로 다시 만들 수 있다.
- 플러그인 설정은 설정 창 Plugins 탭에 나타난다 (이 창 아님).
- Given 계정 페이지를 등록한 플러그인 둘, When 계정 창을 열고 다른 페이지를 고르면, Then 앞의 페이지가 닫히고 고른 페이지가 그려진다.
- Given 계정 창에 떠 있는 페이지, When 그 플러그인을 disable 하면, Then 목록에서 그 페이지가 사라지고 창은 남는다.
- Given 새 SDK로 빌드한 플러그인의 페이지, When 페이지의 마지막 컨트롤에서 Tab을 누르면, Then 포커스가 머리의 닫기 버튼으로 가고 한 번 더 누르면 목록으로 간다.
- Given 도구만 선언한 플러그인, When 계정 창을 열면, Then 목록에 나오지 않는다.

> GUI 는 스크린샷, 설치/관리 동작은 `tasty plugin` CLI 시나리오로 검증.

## 구현

- 창: `src/view/plugins.rs` (`PluginsView`), `src/view/plugins/ui/list.rs`(Installed) / `add.rs`(Install).
- 계정 창: `src/view/accounts.rs` (`AccountsView`), `src/view/accounts/ui.rs`(목록과 페이지 자리), `src/app/modal/accounts.rs`(페이지 인스턴스 열기·닫기), `src/plugin_bridge/popup_render/page.rs`(페이지 mesh 와 입력).
- CLI: `crates/tasty-cli/src/commands/plugin_cmd.rs` (`PluginCommands`).

## 화면

화면정의서 — **플러그인 관리 창 화면**.

- **트리거 위치**: [사이드바](../sidebar/index.md#화면) 하단 **플러그인 버튼**
- **시각 소스**: tasty-page `vendor/ui_kits/terminal/overlays/plugins_window.jsx`

### 트리거

사이드바 하단 **플러그인 버튼** 클릭 → 플러그인 관리 모달 창이 열린다.

### 레이아웃

```
┌──────────────────────────────────────────┐
│ [Installed]  [Attention]  [Install]       │  탭
├──────────────────────────────────────────┤
│ Installed:                                │
│  ▸ plugin A          [enable ▢]  [⌫]      │  목록 — 토글 / uninstall
│  ▸ plugin B  ⚠health  [enable ▣]          │
│                                            │
│ Install:                                  │
│  경로: …/tasty-plugin.toml                 │
│  매니페스트 미리보기                        │
│  [신뢰 검증] → [ Add ]                      │
└──────────────────────────────────────────┘
```

### UI 요소 인벤토리

- **탭**: Installed / Attention(확인 필요 — 등록 거부·예약 id 폴더·실행 실패 plugin, 개수 danger 배지, 예약 id 행의 Remove) / Install.
- **Installed 항목**:
  - 상세 아래 액션 바의 enable/disable Switch·Configure·Uninstall, health error 인디케이터(오류 플러그인).
  - 설치 경로 절 — `INSTALL PATH` 머리글 줄 오른쪽 `Open folder`, 줄바꿈·선택 가능한 설치 경로와 로그 경로. **uninstall**.
- **Install 폼**:
  - 디렉터리 경로(`tasty-plugin.toml`).
  - 매니페스트 **미리보기**.
  - **신뢰/서명 상태** — Trusted 면 바로 Add, 미인증은 경고를 보고 `Add anyway`.
- **설정(configure)** 은 여기 없음 → [설정 창](../settings/screens/settings.md) Plugins 탭.

### 상태별 시각

- **health error**: enable 상태인데 오류인 플러그인에 빨간 인디케이터/박스.
- **신뢰 상태**: Trusted / 미인증 원인에 따라 Install 버튼·안내 문구가 달라진다.

### 시각 소스

tasty-page `vendor/ui_kits/terminal/overlays/plugins_window.jsx` — 창 치수·탭·목록·설치 폼 배치의 단일 출처. 스크린샷: tasty-page `vendor/screens/plugins_window-installed.png`, `plugins_window-install.png`, `plugins_window-modal.png`.

Find folder…는 같은 플러그인 View의 Tasty 폴더 피커를 연다. 선택/현재 폴더를 확정하면 경로 입력을 채우고 기존 매니페스트·서명 검증을 실행한다. 취소는 입력을 보존하며 피커의 Esc는 제거 확인으로 전달하지 않는다.

미인증 미리보기 위에서 폴더 피커를 열었을 때도 첫 Esc는 피커만 취소하고 입력 경로와 미리보기를 보존한다. 피커가 닫힌 뒤의 Esc는 기존 미인증 취소 동작을 유지한다.
