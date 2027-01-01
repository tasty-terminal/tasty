# 설치

Tasty는 GitHub Releases 에서 OS·아키텍처·설치 형태별 산출물로 배포된다. 자동 설치 스크립트나 패키지 매니저 통합은 제공하지 않는다 — 모든 설치는 [릴리스 페이지](https://github.com/tasty-terminal/tasty/releases)에서 직접 받는다.

## 산출물 매트릭스

Linux 산출물은 형식과 아키텍처(x86_64·aarch64)에 관계없이 glibc 2.39 이상이 필요하다([Linux](#linux)).

| OS | 아키텍처 | 산출물 | 비고 |
|----|---------|--------|------|
| Linux | x86_64 | `tasty-{ver}-linux-x64.tar.gz` | 동적 링크 · glibc/freetype/fontconfig/GTK 등 시스템 라이브러리 필요 |
| Linux | x86_64 | `tasty_{ver}-1_amd64.deb` | Ubuntu 24.04+ / Linux Mint 22+ / Debian 13+ |
| Linux | x86_64 | `tasty-{ver}-1.x86_64.rpm` | Fedora 40+ / openSUSE Leap 16.0+ / Tumbleweed |
| Linux | x86_64 | `Tasty-{ver}-x86_64.AppImage` | 라이브러리 일부를 묶은 단일 파일. glibc는 시스템 것을 쓴다 |
| Linux | aarch64 | `tasty-{ver}-linux-arm64.tar.gz` / `_arm64.deb` / `.aarch64.rpm` / `-aarch64.AppImage` | ARM64. 형식별 조건은 x86_64와 같다 |
| macOS | arm64 | `Tasty-{ver}-macos-arm64.dmg` | App Bundle 드래그 설치 (Apple Silicon 전용) |
| Windows | x86_64 | `tasty-{ver}-windows-x64.zip` | 바이너리만 압축 |
| Windows | x86_64 | `tasty-{ver}-windows-x64.msi` | 시작 메뉴/제거 등록 인스톨러 |
| Linux | x86_64 · aarch64 | `tasty-headless-{ver}-linux-{x64,arm64}.tar.gz` | 헤드리스 빌드(`gui` feature 없음) · 번들 plugin 포함 |
| macOS | arm64 | `tasty-headless-{ver}-macos-arm64.tar.gz` | 헤드리스 빌드 |
| Windows | x86_64 | `tasty-headless-{ver}-windows-x64.zip` | 헤드리스 빌드 |
| Windows | ARM64 | `tasty-{ver}-windows-arm64.zip` / `.msi` / `tasty-headless-{ver}-windows-arm64.zip` | 지원 대상([플랫폼 원칙](principles/platform-and-compatibility.md)). 0.12.2 보다 새 릴리스부터 포함한다. Windows ARM 기기에서 설치·실행은 미측정([릴리스](dev-guide/release.md#windows-arm64)). 0.12.2 이하의 x64 산출물을 Windows ARM 기기에서 실행하는 것도 확인하지 않았다 |

## 첫 실행과 플러그인 설치

설정 파일이 없는 GUI 환경에서는 [첫 실행 설정](features/settings/index.md#첫-실행-설정)이 열린다. 배포 패키지에 동봉된 플러그인 중 설치할 항목을 선택한다. 모두 해제하면 운영체제 인증 없이 다음 단계로 넘어간다. 나중에 도구 › 설정 마법사…에서 마법사를 다시 열 수 있다.

배포 빌드는 부팅할 때 사용자 폴더의 플러그인을 자동으로 설치하거나 교체하지 않는다. 설치·업데이트·제거에는 운영체제 승인이 필요하다. 이전 설치에 승인 기록이 없거나 파일이 바뀌면 플러그인 창의 **확인 필요**에서 출처와 파일을 검토하거나 원본으로 재설치한다. 헤드리스에서의 설치와 복구는 [설치 승인과 실행 전 대조](features/plugin-system/index.md#설치-승인과-실행-전-대조)를 참고한다.

## Linux

```bash
# .deb (Ubuntu 24.04+ / Linux Mint 22+ / Debian 13+)
sudo apt install ./tasty_{ver}-1_amd64.deb      # 또는 dpkg -i + apt-get install -f

# .rpm (Fedora 40+)
sudo dnf install ./tasty-{ver}-1.x86_64.rpm

# .rpm (openSUSE Leap 16.0+ / Tumbleweed)
sudo zypper install ./tasty-{ver}-1.x86_64.rpm

# .AppImage (설치 없이 실행)
chmod +x Tasty-{ver}-x86_64.AppImage && ./Tasty-{ver}-x86_64.AppImage
# FUSE 미지원 환경: ./Tasty-*.AppImage --appimage-extract-and-run

# .tar.gz (수동)
tar -xzf tasty-{ver}-linux-x64.tar.gz && ./tasty-linux-x64/tasty
```

- `.deb`/`.rpm`: `tasty` 가 PATH 등록 + 데스크톱 메뉴 아이콘 등록. 의존성은 패키지 메타데이터(`libfreetype6`/`libfontconfig1`/`libgtk-3`/`libwebkit2gtk-4.1` 등)로 자동 분석. 링크하지 않고 실행 중에 여는 `libxkbcommon-x11`은 자동 분석에 나오지 않아 필수 의존성으로 따로 선언한다. GPU 가속(Vulkan)은 `libvulkan1`/`vulkan-loader` 를 Recommends 로만 요구 — 없어도 설치·실행은 되고 소프트웨어 렌더러로 fallback 한다. 데스크톱 항목은 `StartupNotify=true` 라 실행기가 활성화 토큰을 넘긴다.
- `.AppImage`: 실행에 쓰는 라이브러리 일부를 번들하고 glibc는 시스템 것을 쓴다. 실행 중에 여는 `libxkbcommon-x11`도 담는다. 데스크톱 메뉴 등록은 수동(`appimaged` 또는 `.desktop` 을 `~/.local/share/applications/`).
- `.tar.gz`: PATH·메뉴 등록 사용자 직접. 편한 등록을 원하면 `.deb`/`.rpm`/`.AppImage` 권장. 필요 `.so` 가
  없으면 실행 전 `tasty` wrapper 가 감지해 안내 후 종료한다(`tasty.bin` 이 실제 바이너리). 터미널 없이 실행했으면
  같은 안내를 `zenity`·`kdialog`·`notify-send` 가운데 있는 것으로 화면에도 띄운다. wrapper 가 보는 것은 링크된
  라이브러리다. 실행 중에 여는 라이브러리(`libxkbcommon-x11` 등)가 없으면 Tasty 가 창을 만들기 전에 확인해 이름과
  설치 명령을 안내한다([Linux 디스플레이 백엔드](design/systems/linux-display-backend.md#실행-중에-여는-라이브러리)).
  wrapper 는 자기 링크를 끝까지 풀어 원래 폴더의 `tasty.bin` 을 실행하므로, `~/.local/bin/tasty` 처럼 PATH 폴더에
  wrapper 를 가리키는 심볼릭 링크를 두고 실행해도 된다.
- **최소 glibc**: 모든 Linux 산출물(deb·rpm·AppImage·tar.gz, x86_64·aarch64)은 빌드 환경(Ubuntu 24.04)의 glibc 2.39 이상이 필요하다.
  표에 없는 배포판에도 같은 조건이 적용되고, deb·rpm은 배포판 저장소가 필요한 라이브러리를 제공해야 설치된다.
  RHEL 10은 glibc 2.39라 조건을 충족하지만 기본 저장소에 rpm이 요구하는 WebKitGTK가 없다.
  Ubuntu 22.04, Debian 12, RHEL 9, openSUSE Leap 15.6은 glibc가 낮아 패키지 설치 중 glibc 의존성 오류가 나거나
  실행할 때 `GLIBC_2.39 not found`가 난다. glibc 버전은 `ldd --version` 출력 첫 줄로 확인한다.
  구배포판 지원을 위한 별도 빌드는 제공하지 않는다 — 필요하면 소스 빌드([dev-guide/build](dev-guide/build.md)).
- **최소 WebKitGTK**: HTML·Markdown 뷰어가 WebKitGTK 2.40 API를 사용한다(`Cargo.toml`의 `webkit2gtk` feature `v2_40`). 빌드 기준인 Ubuntu 24.04의 `libwebkit2gtk-4.1`은 이를 만족한다(2026-09-29 Ubuntu 24.04 arm64에서 2.50.4 확인).

## macOS

`.dmg` 더블클릭 → `Tasty.app` 을 `Applications` 로 드래그. 첫 실행 시 Gatekeeper 경고가 나오면 시스템 설정 > 개인정보 보호 및 보안에서 허용(코드 사인 미인증 빌드 한정).

터미널에서 바로 우회하려면:

```bash
xattr -dr com.apple.quarantine /Applications/Tasty.app
```

Tasty는 이 속성을 스스로 지우지 않는다. 기본 제공 플러그인은 설치를 승인하면 앱 번들에서 `~/.tasty/plugins`로 복사되며 복사본이 번들 파일의 속성을 그대로 가질 수 있다. 기본 제공 플러그인이 실행되지 않으면 플러그인 로그(`tasty plugin logs <id>`)를 확인하고, 필요하면 사용자가 직접 앱과 복사본의 속성을 지운다(`xattr -dr com.apple.quarantine ~/.tasty/plugins`).

## Windows

```powershell
# .msi (권장) — 더블클릭 → 설치 마법사. 시작 메뉴 바로가기 + 프로그램 추가/제거 등록
# .zip (수동)
Expand-Archive tasty-{ver}-windows-x64.zip -DestinationPath tasty; .\tasty\tasty.exe
```

### SmartScreen 경고 우회

Authenticode 서명이 없어 첫 실행 시 "Windows의 PC 보호" 경고가 뜬다. **추가 정보 → 그래도 실행**을 선택하면 실행된다.

### 제거 (.msi)

"설정 > 앱 > 설치된 앱" 또는 제어판 > 프로그램 제거에서 tasty 를 제거한다. 설정 앱 목록의 **제거** 는 Windows 기본 동작대로 체크박스 화면 없이 진행 표시만 띄우고(기본 UI 제거, `msiexec /qb /x`) 사용자 데이터(`~/.tasty/`)를 남긴다. 제어판 **제거** 버튼이 어느 화면을 여는지는 확인하지 않았다. 어느 경로든 체크박스를 켜지 않으면 데이터는 남는다.

설정과 기록까지 지우려면 설정 앱 목록의 **수정** 을 누르거나 `.msi` 파일을 다시 실행한 뒤 **Remove** 를 고른다. 이 제거 화면에 설정과 기록을 함께 지우는 체크박스가 있고 기본은 꺼짐이다. 체크박스 아래 설명 문단이 지우는 범위와 시점, 남는 것을 영어로 알려 준다.

- `Program Files\tasty\` 의 바이너리·플러그인 일체, 시작 메뉴 바로가기, PATH 항목은 항상 정리된다.
- **체크박스를 끈 채 제거하면 사용자 데이터(`~/.tasty/`)가 남는다.** 나중에 다시 설치하면 설정과 기록을 그대로 쓴다.
- 데이터를 남기면 `~/.tasty/plugins/`의 설치본과 `plugin-approvals/`의 승인 기록, `plugins.toml`의 제거 기록도 유지된다. Windows에서는 사용 중이라 옮겨 둔 이전 실행 파일도 다음 번들 업데이트 검사에서 정리할 때까지 `plugin-displaced/`에 남는다. 앱을 다시 설치해도 기존 플러그인은 자동으로 교체되지 않는다. 동봉된 버전으로 업데이트하려면 `tasty plugin upgrade-builtins`를 실행한다. 동일하거나 더 낮은 버전으로 교체하려면 대상 버전을 확인한 뒤 `--force`를 사용한다.
- **체크박스를 켜고 제거할 때만 `~/.tasty/` 를 지운다.** 지우는 시점은 제거가 성공한 뒤다. 제거가 실패하거나 취소되면 데이터는 남는다.
- 파일이 사용 중이라 일부를 지우지 못해도 제거는 성공하고, 폴더가 남았다는 메시지 상자가 뜬다. 실행 중인 Tasty 가 있으면 데이터베이스와 플러그인 사본 등이 남을 수 있으니 Tasty 를 닫고 다시 지운다.
- **체크박스 화면이 없는 제거는 데이터를 지우지 않는다.** 설정 앱 목록의 **제거** 는 진행 표시만 띄우는 기본 UI 제거(`msiexec /qb /x {제품 코드}`)이고, `msiexec /x {제품 코드} /qn` 과 `winget uninstall --silent` 는 화면 없는 제거다. 어느 쪽도 체크박스를 거치지 않으며 프로퍼티로도 삭제를 켤 수 없다.
- **업그레이드와 복구는 `~/.tasty/` 를 건드리지 않는다.**

삭제 범위는 제거를 실행한 Windows 사용자의 `%USERPROFILE%\.tasty` 하나다. `TASTY_HOME` 으로 옮긴 데이터, 다른 Windows 사용자의 데이터, `~/.claude/settings.json` 과 `~/.codex/config.toml` 의 Tasty 훅은 지우지 않는다.

이 동작은 이 체크박스가 들어간 버전을 설치한 뒤부터 적용된다. 제거는 설치된 제품의 MSI 가 수행하므로, 그 전 버전을 업그레이드 없이 바로 제거하면 예전처럼 `~/.tasty/` 가 삭제된다. 먼저 새 버전으로 업그레이드하면 데이터가 보존된다. 그 뒤에도 체크박스는 설정 앱의 **수정** → **Remove**, `.msi` 재실행의 **Remove**, 전체 UI 제거(`msiexec /x {제품 코드}`)에서만 나온다. 설정 앱의 **제거**(`msiexec /qb /x`)와 `/qn` 에는 체크박스가 없고 데이터를 남긴다.

복구와 변경도 앱 목록의 **수정** 이나 `.msi` 재실행으로 한다. 앱 목록에는 Windows Installer 가 등록한 기본 항목이 그대로 보인다.

> `.zip` 은 설치 개념이 없으므로 압축 해제한 폴더를 지우면 끝. 첫 실행 설정에서 사용자 Path 등록에 동의했다면 그 항목도 직접 지운다. `~/.tasty/` 사용자 데이터는 수동 삭제해야 한다.

빌드 측면은 [dev-guide/build](dev-guide/build.md) "Windows MSI".

## GPU 요구사항

Tasty는 GPU 가속 렌더링(wgpu, Vulkan/DX12/Metal)을 쓴다. 하드웨어 GPU 어댑터가 없으면(GPU 미탑재 서버·VM·컨테이너 등) 소프트웨어 렌더러로 한 번 더 시도하고, 그마저 없으면 창 없이 실행을 계속하며 30초마다 다시 시도한다(이유는 로그에 남는다). 쓸 수 있는 셸이 없어 셸 설정 화면이 필요하면 안내를 로그에 남기고 종료한다. 이름에 `headless` 가 없는 산출물은 모두 GUI 빌드다 — `--headless` 플래그는 받지만 GUI 빌드에서는 효과가 없어 경고 한 줄을 남기고 평소처럼 GUI 로 실행된다. 헤드리스 여부는 플래그가 아니라 빌드가 정하므로, GPU 없이 IPC/CLI 만 쓰려면 `tasty-headless-*` 압축 파일을 받는다. 압축 파일이 없는 환경(예: Intel Mac)은 소스에서 `cargo build --no-default-features` 로 빌드한다([dev-guide/build](dev-guide/build.md), 산출물 상세는 [release](dev-guide/release.md#헤드리스-산출물)).

## 검증

```bash
tasty --version       # 버전
tasty list info       # GUI 인스턴스가 떠 있을 때 시스템 정보 IPC
```

## 설치 위치

| OS | 바이너리 | 사용자 데이터 |
|----|---------|--------------|
| Linux | `/usr/bin/tasty`(.deb/.rpm) 또는 추출 위치 | `~/.tasty/` |
| macOS | `/Applications/Tasty.app/Contents/MacOS/tasty` | `~/.tasty/` |
| Windows | `C:\Program Files\tasty\bin\tasty.exe`(.msi, perMachine) | `~/.tasty/` |

`~/.tasty/` 에 `tasty.port`(IPC 포트)·`config.toml`·세션 등 사용자 데이터가 들어간다(전체 지도: [design/systems/storage](design/systems/storage.md), OS별 경로: [reference/environments](reference/environments.md)).

## macOS 키체인 접근

[Tasty Hub](features/settings/index.md#tasty-hub)에 로그인하면 로그인 정보와 저장 칸의 키를 macOS 로그인 키체인에 둔다. Tasty를 새 버전으로 바꾼 뒤 이 항목을 읽을 때 macOS가 접근을 허용할지 묻는다. **항상 허용**을 누르면 그 버전에서는 다시 묻지 않는다. **허용**을 누르면 읽을 때마다 묻고, 거부하면 저장 칸을 열 수 없으며 다음에 읽을 때 다시 묻는다.

## 패키지 빌드 (메인테이너)

[dev-guide/build](dev-guide/build.md) · [dev-guide/build › dist 빌드 명령](dev-guide/build.md#dist-빌드-명령-카탈로그) · [dev-guide/release › 러너](dev-guide/release.md#러너).

## Tasty Hub 설치 링크

브라우저에서 Tasty로 열면 설치할 항목의 이름과 제작자, 종류, 버전, 저장 경로가 표시된다. 표시된 정보를 확인하고 설치를 누른다. 이미 파일이 있으면 덮어쓰기를 선택해야 한다. 확인 중 파일이 바뀌면 링크를 다시 연다. 취소하면 파일을 저장하지 않는다.

- 테마는 `themes/<slug>.toml`에 저장한다. 설정에서 직접 선택한다. [설정 창에서 목록을 보고 설치](features/themes/index.md#tasty-hub에서-받기)할 때 쓰는 업데이트 기록에는 추가하지 않는다.
- 언어팩은 기존 언어를 보완하면 `lang/<code>.toml`, 새 언어이면 `lang/<code>/pack.toml`에 저장한다. 재시작 후 언어를 선택한다.
- 스크립트는 `scripts/<slug>.lua`에 저장하고 스크립트 관리자에 등록한다. 경고가 없어도 실행하기 전에 코드를 확인한다. 자동 실행 조건이 걸린 파일은 조건을 해제해야 교체할 수 있다.

Windows MSI와 macOS 앱 번들은 링크 처리기를 포함한다. Linux deb와 rpm은 데스크톱 항목을 설치한다. AppImage는 데스크톱 통합 도구로 등록하거나 사용자 applications 디렉터리에 실행 파일의 절대 경로 뒤에 `%u`를 붙인 `Exec`과 `MimeType=x-scheme-handler/tasty;`를 지정한 데스크톱 항목을 등록한다. 브라우저에서 외부 앱을 물으면 Tasty를 선택한다.

### 링크 계약

Windows에서 셸이 install 뒤에 빈 경로를 나타내는 슬래시 하나를 덧붙여도 같은 설치 링크로 처리한다. macOS는 앱을 시작할 때와 실행 중일 때 모두 앱 델리게이트에서 링크를 받는다.

`tasty://install?v=1&kind=theme&slug=night&version=1.0.0`은 형식 예시다. 네 키는 각각 한 번만 허용한다. 종류는 `theme`, `language-pack`, `script`이고 버전은 빌드 메타데이터를 뺀 SemVer다. 링크에 주소나 파일 경로를 추가할 수 없다.

배포 빌드의 Tasty는 공식 주소 https://hub.tasty.zilhak.org 로만 요청을 보내며 이 주소를 바꿀 수 없다. 설치 링크와 테마 목록의 요청에는 로그인 정보를 넣지 않는다. 설정의 [Tasty Hub](features/settings/index.md#tasty-hub)에서 로그인하면 저장 칸, 로그인 갱신, 로그아웃의 요청에만 로그인 정보를 넣는다. 디버그 빌드는 환경 변수 `TASTY_HUB_ADDRESS`에 쓸 수 있는 주소가 있으면 그 주소로 보낸다. 링크를 열면 승인 전에 내용을 메모리로 받아 확인한다. 철회된 버전이나 SHA-256이 버전 정보와 응답의 `Repr-Digest` 중 하나라도 일치하지 않는 파일은 거부한다.
