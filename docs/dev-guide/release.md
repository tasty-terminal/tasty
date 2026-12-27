# 릴리스 절차

## 원칙과 현재 동작

[플랫폼 원칙](../principles/platform-and-compatibility.md)은 Windows ARM을 1급 지원·릴리스 대상으로 포함한다. 릴리스 워크플로는 Windows x64와 ARM64 산출물을 함께 만들어 올리도록 구성돼 있으며, 빌드 방법과 확인 범위는 아래 [Windows ARM64](#windows-arm64)에 있다. 두 아키텍처의 자산은 GitHub Release에 올라간다. Windows ARM 기기의 설치·실행은 미측정이다. 0.12.2 이하 릴리스에는 Windows ARM64 자산이 없다.

릴리스는 `main`에 붙인 **Git 태그 push** 로 트리거된다(`.github/workflows/release.yml`). `develop`·`release`·`main`의 뜻과 승격·hotfix 순서는 [브랜치 전략](branching.md)이 정본이다. 버전 형식은 `MAJOR.MINOR.PATCH`. 버전 정책은 아래 "버전 정책" 절이고, 나머지는 절차다.

## 버전 정책

버전 형식은 `MAJOR.MINOR.PATCH`.

### 본체 (`Cargo.toml` 루트)

- **패치 버전**: 사용자가 빌드를 요청했을 때, 마지막 빌드 이후 새 커밋이 있고 사용자가 막지 않았다면 AI가 자동으로 +1 한다. 올리는 커밋(버전 커밋)은 `develop`에 만들고, `release`와 `main`은 그 커밋으로 fast-forward한다. hotfix도 같다. 브랜치 규칙은 [브랜치 전략](branching.md)에 있다.
- **README 버전 배지 동기화 (필수)**: 본체 patch를 올리면 `README.md`와 `README.ko.md`의 `badge/version-X.Y.Z-blue`도 같은 값으로 바꿔 같은 커밋에 넣는다. 두 값의 일치를 자동으로 확인하는 검사는 없으므로 커밋 전에 직접 확인한다.
- **마이너 / 메이저**: 사용자가 직접 지정한다. 임의로 올리지 않는다.
- **자체 검증용 빌드** (`cargo build` / `cargo test`): 버전을 올리지 않는다.

### Plugin (`crates/tasty-plugin-*/Cargo.toml`)

현재 이 저장소에서 버전을 올리는 매니페스트 플러그인은 없다. 공식 플러그인의 소스나 Tasty 의존 커밋을 바꿀 때는 [공식 플러그인 버전 검사](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/ci.md#plugin-version-check)를 따른다. 본체의 릴리스는 공개된 플러그인 Release 가운데 계약 값이 맞는 가장 새 것을 골라 번들한다([공식 플러그인 해석](plugin-packaging.md#공식-플러그인-해석)). 아래 규칙은 본체 저장소에 매니페스트 플러그인을 추가할 때 적용한다.

매니페스트가 있는 번들 플러그인의 제품 내용이 달라지면 패치 버전을 올린다.
매니페스트 id가 `official-plugins.lock.toml`에 있는 공식 플러그인은 공식 플러그인 레포가 버전을 관리하므로 대상이 아니다.
해당 디렉터리뿐 아니라 normal/build 의존성의 변경도 포함한다.
저장소 안 path 의존성은 workspace 밖에 있어도 검사한다.

- Rust는 rustfmt 정규화 후 비교하고 테스트 전용 내용은 제외한다.
- 버전 선언 자체는 내용 변경 증거에서 제외한다. 파일 수나 커밋 type으로 면제하지 않는다.
- 주석만 바뀐 경우에도 보수적으로 버전 증가를 요구할 수 있다. 사유를 확인하고 처리한다.
- Cargo.toml, 매니페스트, Cargo.lock을 함께 갱신해 같은 커밋에 넣는다.
- 여러 플러그인이 영향을 받으면 각각 적용한다. minor/major는 사용자가 정한다.
- 여러 작업 브랜치를 병렬로 진행할 때는 작업 브랜치에서 버전 줄을 건드리지 않는다. 병합할 때 `scripts/plugin-bump-fixup.sh`로 합친 커밋에 붙인다. 절차는 [Git 훅](git-hooks.md) "작업 브랜치의 플러그인 버전 증가"에 있다.
- 서명 파일은 빌드 산출물이며 커밋하지 않는다.
- 나누어 push할 때는(배포 여부와 관계없이 develop push 포함) 이미 원격에 발행된 버전과 현재 내용을 다시 비교한다. 커밋 시점의 staged 검사를 직접 돌렸더라도 최종 배포 버전 검사를 대신하지 않는다.

내용 비교, 보조 도구 준비, 비교할 원격 커밋을 읽지 못했을 때의 처리는 아래 "플러그인 버전 비교"를 따른다.
설치된 플러그인을 실행 중인 앱에 반영하는 절차는 [플러그인 개발](plugin-development.md)의 §9.1을 따른다.

## 버전 자동 bump 규칙 (요약)

위 "버전 정책"의 운영 형태:

- **본체** (`Cargo.toml` 루트): `develop`의 버전 커밋에서 올린다. `release`와 `main`은 그 커밋으로 fast-forward한다.([브랜치 전략](branching.md#버전)) 사용자가 *빌드를 요청* 했고, 마지막 빌드 이후 새 커밋이 있으며, 사용자가 막지 않았으면 **patch +1**. AI 자체 검증 빌드(`cargo build`/`test`)는 올리지 않는다.
- **Plugin** (`crates/tasty-plugin-*/Cargo.toml`, 매니페스트 id가 잠금 파일에 있는 공식 플러그인 제외): 위 "버전 정책"의 Plugin 절이 정한 조건이면 **patch +1 을 같은 커밋에** 포함. 여러 plugin 변경 시 각각 독립 적용. 본체 규칙과 독립. 여러 작업 브랜치를 병렬로 진행할 때는 작업 브랜치에서 버전 줄을 건드리지 않고, 병합할 때 `scripts/plugin-bump-fixup.sh`로 합친 커밋에 붙인다. `develop`에 반영된 커밋이 증가를 함께 담는다는 점은 같다([git-hooks](git-hooks.md#작업-브랜치의-플러그인-버전-증가)).
- **Plugin 매니페스트 lockstep** (`crates/tasty-plugin-*/tasty-plugin.toml`): 위 patch +1 과 함께 매니페스트 `version` 을 **동일 값**으로 맞춰 같은 커밋에 포함(`.sig` 는 `.gitignore` 된 빌드 산출물이라 커밋하지 않는다). Cargo.toml 만 올리면 `plugin.list`·업그레이드 판정이 노출·비교하는 매니페스트 version 이 어긋난다(version drift). `crates/tasty-doc-guards/tests/it/plugin_manifest_version_parity.rs` 가 정합을 강제한다(채널은 [ci-gates](ci-gates.md)). 자동 잡은 push 된 커밋만 보므로 커밋 전에는 직접 돌린다.
- **minor / major**: 사용자가 직접 지정. AI 가 임의로 올리지 않는다.

본체 patch bump 절차: `Cargo.toml` patch +1 → `cargo build`(Cargo.lock 갱신) → `README.md`·`README.ko.md` 의 Version 배지(`badge/version-X.Y.Z-blue`)를 같은 값으로 갱신 → `Cargo.toml` + `Cargo.lock` + 두 README 를 **함께** 커밋(`chore: bump version to X.Y.Z`) → 아래 릴리스 절차로 이어감. 배지 갱신은 릴리스뿐 아니라 이 자동 patch +1 커밋에도 적용된다.

버전만 올리는 요청에서도 위 네 파일의 정합을 확인하고 함께 커밋한다. 버전 변경 자체는 태그 생성이나 릴리스 배포를 뜻하지 않는다. 태그·push는 배포 요청 범위에서 진행한다.

## 릴리스 단계

커밋은 모두 `develop`에 만들고 `release`와 `main`은 fast-forward로만 옮긴다. merge 커밋은 만들지 않는다([브랜치 전략](branching.md)). 시작 전에 `release`를 `develop`에서 고른 커밋으로 fast-forward하고 push한다. 이 push는 CI를 시작하지 않는다([release 승격](branching.md#release-승격)).

```bash
git fetch origin
git switch release
git merge --ff-only origin/release
git merge --ff-only <develop에서 고른 커밋>
git push origin release
```

fast-forward가 거부되면 `release`에 `develop`에 없는 커밋이 있는 것이다. merge로 합치지 않고, 릴리스를 멈추고 그 커밋이 왜 생겼는지부터 확인한다.

릴리스 후보의 실제 실행 검증은 이 `release`에서 한다. 검증 중 찾은 버그는 `develop`에 고쳐 넣고, `release`를 그 커밋으로 다시 fast-forward해 push한다. `release`에 직접 커밋하지 않는다. 이 검증에 쓰는 플러그인은 릴리스가 고를 Release가 아니라 [개발용 잠금](plugin-packaging.md#공식-플러그인-잠금-파일)의 것이다. 잠금의 번들 플러그인이 후보의 본체 버전보다 높은 Tasty를 요구하면 그 후보의 release 빌드는 플러그인을 받아들이지 않으므로, 플러그인이 걸린 검증은 경고만 남기고 받아들이는 debug 빌드로 한다([최소 Tasty 버전](../features/plugin-system/index.md#최소-tasty-버전)).

§1~§4의 버전 커밋은 `develop`에서 만든다. 버전 커밋은 `develop` 끝에 올라가므로 릴리스에는 그때까지 `develop`에 들어온 커밋이 모두 들어간다.

검사 워크플로와 release·dist 프로필 빌드는 버전 태그를 push할 때 처음 돈다(2026-12-27 결정, [CI 가이드](ci-gates.md#자동으로-도는-것)). 태그 전에 통과해야 하는 CI는 없다. 그래서 다음을 전제로 진행한다.

- 배포 패키징의 결함은 태그 실행의 `release.yml`에서 처음 드러난다. 소스에 결함이 있으면 고침과 patch 버전을 올린 새 버전 커밋을 `develop`에 만들어 새 태그로 낸다. 러너 장애나 빌드 환경 문제면 같은 태그를 [이어서 배포한다](#초안에서-멈춘-릴리스-이어서-배포하기).
- 검사 워크플로는 `release.yml`과 나란히 돌 뿐 배포를 막지 않는다. 태그 실행 뒤에 결과를 확인하고, 실패하면 원인을 `develop`에 고쳐 넣는다. 배포된 판에 영향이 있으면 patch 릴리스를 낸다.
- Windows·macOS 코드, release에서만 컴파일되는 코드, 전체 시험은 로컬 훅이 보지 않는다. 이런 변경이 많은 릴리스는 태그 전에 수동 실행으로 확인할 수 있다.

수동 실행은 선택 사항이다.

```bash
gh workflow run crossplatform-check.yml --ref release
gh workflow run crossplatform-check-macos.yml --ref release
gh workflow run build-check.yml --ref release   # 세 플랫폼의 dist 패키징
gh run list --workflow=build-check.yml --commit <sha>
gh run view <run-id> --json jobs                # 잡마다 conclusion을 본다
```

- Build Check(`build-macos`·`build-windows`·`build-linux-x64`)는 버전 커밋을 `release`에 push한 뒤, 태그를 붙이기 전에 실행하는 것이 좋다. 태그를 붙일 커밋에서 성공한 잡의 패키지는 태그 실행이 받아 올리므로 다시 빌드하지 않는다([Build Check 패키지 재사용](#build-check-패키지-재사용)). ARM64 패키징은 여기에 없고 태그 release에서만 돈다([ARM64 잡은 릴리스에서만](ci-gates.md#arm64-잡은-릴리스에서만)).
- 번들할 공식 플러그인은 `resolve-plugins` 잡이 한 번 골라 세 빌드 잡에 넘긴다([공식 플러그인 해석](plugin-packaging.md#공식-플러그인-해석)). 최소 Tasty 버전은 그 커밋의 `Cargo.toml` 버전으로 판정하므로, 버전을 올리기 전 후보에서 실행하면 새 버전을 요구하는 플러그인 Release를 건너뛰고 옛 Release를 고를 수 있다. 버전 커밋에서 실행한다.
- Build Check 뒤 태그 전에 더 새 플러그인 Release가 공개되면 태그 실행은 그것을 고르고, 플러그인이 다른 Build Check 패키지를 쓰지 않고 다시 빌드한다.

### 계약 값을 올리는 릴리스

protocol 버전, epaint 버전·포크 rev, `HOST_API_VERSION`의 메이저, `MANIFEST_VERSION`을 올리는 릴리스는 그 변경을 §1~§4의 버전 커밋에 넣지 않는다. 공식 플러그인 Release는 push된 tasty 커밋에서 빌드되고, 태그 실행은 계약 값이 맞는 플러그인 Release가 공개돼 있어야 draft를 만들기 때문이다. 태그를 붙이기 전에 아래 순서를 끝낸다([플러그인 패키징 — 계약 값을 올릴 때](plugin-packaging.md#계약-값을-올릴-때)).

1. 계약 값 변경을 별도 커밋으로 `develop`에 넣고 push한다. protocol 버전을 올리면 `crates/tasty-plugin-protocol/CHANGELOG.md`의 새 버전 정리(§1-4)도 이 커밋에 넣는다.
2. 공식 플러그인 레포가 그 커밋으로 핀을 옮겨 Release를 낸다.
3. 위 절차대로 `release` 후보를 고르고 §1부터 진행한다. 태그 실행이 2번의 Release를 고른다.

개발용 잠금 파일의 갱신은 릴리스 조건이 아니다. 계약 값을 올린 사람이 2번 뒤에 `develop`의 보통 커밋으로 한다([잠금 파일 갱신](plugin-packaging.md#잠금-파일-갱신)). 그때까지 개발 번들과 수동으로 실행한 CI에 생기는 일은 [계약 값을 올릴 때](plugin-packaging.md#계약-값을-올릴-때)에 있다.

### 1. 버전 + CHANGELOG

1. `Cargo.toml`(루트) `version` 갱신, `cargo build` 로 `Cargo.lock` 갱신.
2. `CHANGELOG.md` 의 `## [Unreleased]` 를 새 버전 헤더로 promote 하고, 빈 `[Unreleased]` 를 다시 추가한다 (`crates/tasty-doc-guards/tests/it/changelog_unreleased.rs`가 헤더 존재를 확인).
   ```markdown
   ## [Unreleased]

   ## [X.Y.Z] - YYYY-MM-DD
   ### Fixed
   - `fix(...)`: ...
   ```

   **이전 버전 보관** — 새 버전의 major 또는 minor가 직전 버전과 다를 때만 다음 작업을 같은 버전 갱신 커밋에 포함한다. patch 릴리스에서는 옮기지 않는다.

   - 직전 minor의 모든 patch 절을 항목 순서 그대로 해당 버전 파일(예시  `docs/changelog/0.14.md`)에 옮긴다. 새 파일 맨 위에 제목, [최신 변경 기록](../../CHANGELOG.md)과 [과거 버전 목록](../changelog/index.md)으로 돌아가는 링크를 넣는다. 본문 링크의 `](docs/`는 `](../`로 바꾼다.
   - 루트에는 빈 `[Unreleased]`, 새 버전과 과거 버전 목차를 남긴다. 두 목차의 맨 앞에 새 보관 파일을 연결한다. 옮긴 버전을 가리키는 문서와 코드 주석도 갱신한다.
   - 변경과 새 파일을 모두 stage한 뒤 `git diff --cached --check`와 `cargo test --locked -p tasty-doc-guards`를 실행한다. 검사가 `git ls-files`로 새 파일을 읽는다.

3. `README.md`·`README.ko.md` 의 Version 배지(`img.shields.io/badge/version-X.Y.Z-blue`, `CHANGELOG.md` 로 링크)를 `Cargo.toml` 과 같은 값으로 갱신한다. shields.io static badge 라 URL 에 값이 박혀 있어 어디서도 파생되지 않는다 — 이 단계가 빠지면 배지와 `Cargo.toml`의 버전이 달라진다. 배지 변경은 §3 의 bump 커밋에 함께 넣는다. 일치를 자동으로 확인하는 검사는 없으므로 두 README의 값을 직접 확인한다.
4. schema 변경이 있었다면 `crates/tasty-plugin-protocol/CHANGELOG.md` 도 동일 처리. protocol 버전을 올렸다면 이 처리는 [계약 값을 올리는 릴리스](#계약-값을-올리는-릴리스)의 별도 커밋에서 이미 끝나 있다. break/deprecation 분류는 [api-conventions](api-conventions.md) "안정성 정책".
5. (선택) 이 릴리스가 번들할 공식 플러그인을 버전 커밋에서 미리 본다. 태그 실행의 `create-release`가 같은 두 명령으로 다시 정하므로 이 결과를 커밋하지 않는다. `gh` 인증과 네트워크, 태그까지 받은 clone이 필요하다.
   ```bash
   bash scripts/release-fork-check.sh
   bash scripts/resolve-official-plugins.sh --out <출력 폴더> --work <빈 작업 폴더>
   ```
   출력의 `selected_tag`가 고른 플러그인 Release다. 후보 없음(종료 1)이면 태그를 붙이기 전에 [계약 값을 올리는 릴리스](#계약-값을-올리는-릴리스)의 2번을 끝낸다. 종료 코드의 뜻은 [공식 플러그인 해석](plugin-packaging.md#공식-플러그인-해석)에 있다.

### 2. Plugin 매니페스트 서명

릴리스 단계에서 따로 서명하지 않는다. CI 정식 release의 번들 plugin은 크레이트가 아니라 `create-release`가 고른 공식 플러그인 Release의 산출물이고, 각 러너가 받은 폴더를 선택한 로컬 키로 `--dir` 서명한다([배포 패키지의 번들 플러그인](plugin-packaging.md#배포-패키지의-번들-플러그인)). 키가 없으면 생성하고 기존 개인키는 재사용한다. 로컬 release·dist 빌드도 스테이징한 사본에 서명한다([재서명 (로컬)](plugin-packaging.md#재서명-로컬)). 개발 빌드는 서명이 없어도 탐색할 수 있다. 매니페스트 서명 불일치는 거절한다.

`*.toml.sig`는 `.gitignore`로 제외된 빌드 산출물이라 커밋되지 않는다. 매니페스트 version bump 시 커밋되는 건 `tasty-plugin.toml` 자체뿐이다. 알고리즘·키 보관은 [plugin-packaging](plugin-packaging.md).

공식 압축 파일은 해석 잠금의 SHA-256과 대조한다. 중복 항목을 포함한 잘못된 목록은 풀기 전에 거절한다.

### 3. 사이트 갱신

공개 사이트(`https://tasty.zilhak.org/`)와 사용자 가이드는 [tasty-page](https://github.com/tasty-terminal/tasty-page) 레포에 있다.
그 레포의 `develop`은 개발 중 갱신하는 최신 페이지이고 `main`이 사이트 게시본이다. 사이트는 사용자가 받을 수 있는
버전을 설명하므로 기능 설명이나 버전이 바뀌는 변경은 Tasty 릴리스와 함께 게시본으로 승격한다. 공개된 Tasty 버전의
기능 설명이나 버전이 바뀌지 않는 변경(문구, 메타데이터 등)은 릴리스와 무관하게 바로 게시한다([8. 사이트 게시](#8-사이트-게시)).
태그를 만들기 전에 tasty-page `develop`을 준비한다.

1. **기획서 반영:** 홈페이지 기획서가 tasty-page `develop`의 랜딩, 디자인 소개, 사용자 가이드에 반영됐는지 확인하고 명령어·설정 키·메뉴 이름을 이번 버전과 대조한다.
2. **검사:** tasty-page `develop`의 최신 커밋에서 그 레포의 CI가 통과했는지 확인한다. 이 검사는 사용자 가이드를 Tasty `develop`과 대조한다. Tasty `release`에만 있는 변경(버전 커밋, 릴리스 버그 수정)과의 대조는 태그 전에 여기서 하지 않는다. 그 대조는 [8. 사이트 게시](#8-사이트-게시)의 1번에서 tasty-page `develop`을 그 레포의 `release`로 승격할 때 그 레포의 `release` 검사가 Tasty `release`와 비교해 잡는다. 사용자 가이드와 본체의 대조는 그 레포의 `checks.yml`이 하며, 워크플로 이름과 브랜치마다 본체를 받는 ref는 [tasty-page 사이트 개발 문서](https://github.com/tasty-terminal/tasty-page/blob/develop/docs/dev/site.md)를 따른다.

기획서를 읽을 수 없거나 tasty-page `develop`의 CI가 실패하면 태그를 만들지 않고 사용자에게 알린다. 태그 뒤 승격에서 tasty-page `release` 검사가 실패하면 게시를 멈추고, 원인이 Tasty `release`의 변경이면 tasty-page를 고친 뒤 다시 승격한다.

### 4. 커밋 — body 로 릴리스 노트를 만든다

`develop` 브랜치에서 `Cargo.toml` + `Cargo.lock` + 두 README + §1에서 고친 CHANGELOG 파일을 함께 커밋한다. **커밋 body에 변경 내용을 영어 평문으로 적는다** — 워크플로가 `scripts/release-notes.sh` 로 태그 커밋의 body를 GitHub Release 노트로 만든다.
스크립트는 `git interpret-trailers` 가 찾은 끝의 트레일러 블록에서 트레일러 줄(`Co-Authored-By` 등)을 빼고, 남은 본문의 `<`·`>`·`&` 를 HTML 엔터티로 바꾼다. CRLF 줄 끝도 줄 끝으로 읽는다. 흔한 본문(문단, 목록, 인용, 제목, 표, 코드 스팬, 코드 펜스, 들여쓴 코드 블록)은 코드 표기 밖만 바꾸고 코드는 GitHub에서처럼 적은 그대로 보인다. 코드 표기는 GitHub처럼 목록·인용 안에서도 찾고, 코드 스팬은 블록(문단, 목록 항목, 제목, 표 칸) 하나 안에서만 짝짓는다. 흔한 본문 안에서도 GitHub와 블록·스팬 해석이 어긋날 수 있는 블록은 그 블록 전체를 코드 안까지 엔터티로 바꾼다. 짝 없는 백틱이 있는 블록, 둘째 줄 이후에 `<div>`·`<!--` 같은 HTML 블록 시작 꼴 줄이 있는 블록, 참조 정의로 시작하는 문단(뒤의 밑줄 모양 줄·들여쓴 줄 포함), 칸 수가 다른 표, 링크 목적지·제목 안이나 자동 링크(`www.`, `://`) 끝에 백틱이 있는 블록이 그렇다. 본문에 드문 표지가 하나라도 있으면 블록을 읽지 않고 본문 전체를 코드 안까지 엔터티로 바꾼다. 이때는 Markdown 이스케이프도 읽지 않고 `<`·`>`·`&` 밖의 글자(백슬래시 포함)를 적은 그대로 둔다. 그래서 코드 안의 `\<s>` 는 `\&lt;s&gt;` 로 보이고, 코드 밖에 `\<s>` 처럼 이스케이프를 적으면 `&lt;s>` 로 보인다. 드문 표지는 각주 정의 꼴 `[^이름]:` 이 있는 줄, 탭, CRLF를 LF로 바꾼 뒤에도 남는 CR, 수직 탭(VT)·폼 피드(FF), 4개 이상 이어진 백틱이나 물결표, 표 구분 행 꼴 줄이 있는 블록(빈 줄 사이, 코드 펜스 안의 줄은 빼고. 들여쓰거나 목록·인용 안에 있는 펜스 꼴 줄이 있으면 펜스 안 줄도 센다) 안의 백슬래시, 한 줄에서 목록·인용 표지를 10개 이상 여는 줄이다. 본문에 적은 HTML 블록도 블록으로 두지 않고 글자로 보이게 바꾼다. 엔터티로 바꾼 코드에는 엔터티 철자가 보인다. 두 방식 모두 `<s>` 같은 자리표시를 평문으로 적어도 GitHub가 HTML 태그로 읽지 않게 하려는 것이다.
본문의 `&` 도 적은 글자 그대로 보이므로 `&amp;` 같은 HTML 엔터티를 쓰지 않는다. 쓰면 엔터티 철자가 그대로 보인다. 예외는 위에서 코드 안까지 엔터티로 바꾸는 블록과 본문이다. 그 코드 안에서는 `&`·`<`·`>` 가 `&amp;`·`&lt;`·`&gt;` 철자로 보인다.
body의 끝 문단이 `Word: text` 꼴의 줄로만 되어 있으면 Git이 트레일러로 보아 노트에서 빠진다.
트레일러 블록은 Git처럼 끝의 `#` 줄과 빈 줄을 건너뛴 마지막 문단이고, `Key:` 줄 바로 뒤의 들여쓴 줄과 공백만 있는 줄(빈 줄 포함)만 그 트레일러의 이어 줄로 함께 빠진다. 블록은 끝의 공백만 있는 줄까지 이어지고, 그 사이에 주석(`#`) 줄 같은 다른 줄이 오면 이어 줄이 끝난다. 빠지는 줄은 기본 설정 Git 2.43의 `git interpret-trailers --parse --no-divider` 가 내는 트레일러와 같다(`---` 줄을 메시지 끝으로 보지 않는다). 공백 줄과 이어 줄은 Git처럼 스페이스·탭·CR만 공백으로 보고 판정한다. `(cherry picked from commit …)` 줄은 Git이 트레일러로 내지 않으므로 남는다. 블록은 Git 2.43처럼 CR을 줄 끝으로 보지 않고 찾으므로, CRLF로 끝난 가위 줄과 `Conflicts:` 줄은 그 줄로 보지 않는다. 판정은 릴리스 러너의 기본 Git 설정을 가정한다(`trailer.separators` 같은 설정은 보지 않는다).
기준 Git은 2.43이다. 노트를 만드는 `release.yml` 의 create-release 잡은 self-hosted Linux 러너(Git 2.43)에서 돈다. 스크립트는 트레일러가 있는지만 Git에 묻고, 어느 줄을 뺄지는 위 규칙으로 직접 정한다. Git 2.55(Windows CI 러너)는 CRLF로 끝난 가위 줄을 가위 줄로 보지만, 스크립트는 2.43 규칙으로 뺄 줄을 고른다. 트레일러가 있는지는 러너의 Git이 답한다. 그래서 CRLF로 끝난 가위 줄 뒤에만 트레일러가 있는 본문은 2.55에서 트레일러가 없다고 나와 줄이 빠지지 않는다. 안전(코드 밖에 raw HTML이 남지 않는 것)은 Git 버전과 상관없다. 다만 2.55에서는 위 본문의 트레일러가 남고, 남은 줄에 드문 표지(예: 트레일러 값의 탭)가 있으면 본문 전체가 엔터티로 바뀌어 코드 안 표시도 2.43과 달라진다. 본문은 바이트 그대로 읽는다. Windows Git Bash의 awk가 CR을 떼지 않게 `BINMODE=3` 을 준다.
만들어질 노트는 버전 커밋에서 `bash scripts/release-notes.sh HEAD` 로 미리 본다. 동작은 `scripts/tests/release-notes.sh`(doc-guards `release_notes_script`가 실행)가 확인한다.

```
chore: bump version to X.Y.Z

Add the new feature and describe its user-visible behavior.

Fix the reported issue and describe the corrected behavior.
```

이전 태그 이후 커밋: `git log v<이전>..HEAD --oneline`.

### 5. 태그 + push

릴리스 노트는 태그 커밋의 본문에서 만들므로 태그는 버전 커밋에 붙인다. `release.yml`은 태그 커밋이 `origin/main`의 조상이 아니면 실패한다.

버전 커밋을 push하기 전에 `release`와 `main`이 그 커밋으로 fast-forward되는지 확인한다. 세 브랜치의 이력이 한 줄이면 늘 성공한다. 실패하면 `release`나 `main`에 `develop`에 없는 커밋이 있는 것이다. merge로 합치지 않고, 릴리스를 멈추고 그 커밋이 왜 생겼는지부터 확인한다.

```bash
git switch develop   # 끝이 §4의 버전 커밋
git fetch origin
git merge-base --is-ancestor origin/main origin/release \
  && git merge-base --is-ancestor origin/release develop && echo ff-ok   # ff-ok가 없으면 멈춘다
```

버전 커밋을 `develop`에 push하고, `release`를 그 커밋으로 fast-forward해 push한다. 그 SHA를 변수에 남긴다. 태그 전에 기다릴 CI는 없다. 패키징을 미리 확인하려면 여기서 Build Check를 수동으로 실행하고 세 잡이 끝나기를 기다린다([릴리스 단계](#릴리스-단계)).

```bash
git push origin develop
git switch release
git merge --ff-only origin/release
git merge --ff-only develop
git push origin release
SHA=$(git rev-parse release)
```

수동 Build Check나 다른 확인에서 결함을 찾으면 태그를 만들지 않는다. 이미 push한 버전 커밋은 고쳐 쓰지 않는다. 고침을 `develop`에 커밋하고, 그 위에 [§4](#4-커밋--body-로-릴리스-노트를-만든다)의 버전 커밋(노트 본문을 담은 커밋, 파일 변경이 없으면 `git commit --allow-empty`)을 다시 만들어 `develop`에 push하고, `release`를 그 커밋으로 fast-forward해 push한다. `SHA`도 새 커밋으로 바꾼다.

`main`의 fast-forward와 태그는 `release`의 현재 끝이 아니라 남겨 둔 `$SHA`로 한다. push 직전에 `main` 끝·태그 대상·`origin/release` 끝이 모두 `$SHA`와 같은지 확인한다. 하나라도 다르면(그사이 `release`가 다른 커밋으로 움직였으면) `main`과 태그를 push하지 않는다. 새 끝이 버전 커밋이 아니면 위처럼 `develop`에 버전 커밋을 다시 만들어 `release`를 그 커밋으로 fast-forward한다. 로컬에 만든 `main` 이동과 태그는 새 SHA로 다시 만든다.

```bash
git fetch origin
git switch main
git merge --ff-only origin/main
git merge --ff-only "$SHA"
git tag -a vX.Y.Z -m vX.Y.Z "$SHA"   # 'v' 접두사 + Cargo.toml 버전과 정확히 일치 (불일치 시 워크플로 fail)
for ref in main 'vX.Y.Z^{commit}' origin/release; do
  [ "$(git rev-parse "$ref")" = "$SHA" ] || echo "다름: $ref"
done                                  # 출력이 없어야 push한다
git push --atomic origin main vX.Y.Z
```

`--atomic`이라 둘 중 하나라도 거부되면 아무것도 갱신되지 않으므로, 원격에 태그만 있거나 `main`만 앞선 상태가 생기지 않는다. 이 push에는 버전 태그가 있으므로 pre-push가 release 프로필 컴파일(B.8)도 검사한다. 태그 push는 Build Check를 부르지 않는다.

태그 push는 `release.yml`과 검사 워크플로를 함께 시작해 같은 self-hosted 러너를 나눠 쓴다. 검사 잡이 러너를 먼저 잡으면 릴리스 빌드가 그만큼 늦게 시작한다. 그 지연은 미측정이다. ARM64 빌드 잡은 검사 워크플로에 없어([ARM64 잡은 릴리스에서만](ci-gates.md#arm64-잡은-릴리스에서만)) Windows arm64 전용 러너 `tasty-win-arm64`와 Linux ARM64 호스트 러너는 겹치지 않는다. 브랜치 push는 CI를 시작하지 않으므로 릴리스 중에 `develop`에 push해도 러너를 차지하지 않는다. 릴리스가 끝났는지는 `gh run list --workflow=release.yml --limit 1`의 상태나 `gh run watch <run-id>`로, 검사 결과는 `gh run list --commit "$SHA"`로 확인한다.

태그 실행이 `create-release`에서 실패하면 브랜치와 태그는 이미 원격에 있다. 태그를 옮기지 않는다. `Create draft release` 스텝은 초안을 만든 뒤 `official-plugins-resolution.tar.gz`를 올리므로, 이 스텝에서 실패하면 해석 기록이 없는 초안이 남을 수 있다. 그 앞 스텝에서 실패했으면 초안은 만들어지지 않았다. 다시 돌리기 전에 그 태그의 초안이 있는지 먼저 확인한다.

```bash
gh release view vX.Y.Z --json isDraft   # {"isDraft":true}면 초안이 남았고, release not found면 없다
```

다른 오류(네트워크, 인증)로 실패한 조회는 초안이 없다는 뜻이 아니므로 다시 조회한다. 할 일은 멈춘 스텝과 종료 코드로 가른다.

| 멈춘 곳 | 원인 | 할 일 |
|---|---|---|
| 해석 스텝, 종료 1과 "후보 없음" | 이 커밋의 계약 값에 맞는 플러그인 Release가 없다 | 맞는 플러그인 Release가 공개된 뒤 같은 실행을 `gh run rerun <run-id> --failed`로 다시 돌린다. 새 태그는 필요 없다 |
| 해석 스텝, 종료 1과 하한 기록 결함·역순 게시 | 직전 Tasty Release의 해석 기록이 잘못됐거나, 더 높은 판이 이미 공개돼 있다 | 출력의 사유를 바로잡기 전에는 다시 돌려도 같다. 더 높은 판이 공개돼 있으면 그보다 높은 새 버전으로 낸다 |
| 해석 스텝이나 포크 대조 스텝, 종료 3 | 네트워크, GitHub, 디스크, 도구 빌드 같은 환경 오류 | 같은 실행을 다시 돌린다 |
| 포크 대조 스텝, 종료 1(`fork-check: mismatch`) | 본체의 계약 행이 포크 epaint 소스와 다르다 | `develop`에서 고치고 patch 버전을 올린 새 버전 커밋을 만들어 새 태그로 이 절을 다시 한다 |
| `Create draft release` 스텝, 초안이 남음 | 초안을 만든 뒤 해석 기록을 올리다 실패했다 | 태그 실행을 다시 돌리지 않는다. 같은 태그의 초안이 둘이 될 수 있다. `resume_tag` 수동 실행으로 [이어서 배포한다](#초안에서-멈춘-릴리스-이어서-배포하기). 초안에 해석 기록도 빌드 파일도 없으면 그 실행이 플러그인을 새로 고르고 기록을 올린다 |
| `Create draft release` 스텝, 초안이 없음 | 초안을 만들기 전에 실패했다(네트워크, GitHub, 권한) | 같은 실행을 `gh run rerun <run-id> --failed`로 다시 돌린다 |
| `Keep the resolved plugin lock for the build jobs` 스텝(아티팩트 `official-plugins-lock` 올리기), 업로드 오류 | 아티팩트 업로드의 일시 오류(네트워크, GitHub) | 초안이 아직 없으므로 같은 실행을 `gh run rerun <run-id> --failed`로 다시 돌린다. 새 태그는 필요 없다. 다시 돌리면 플러그인을 새로 고르고, 아티팩트는 `overwrite: true`로 덮어쓴다 |
| 위에 없는 `Create draft release` 앞의 스텝, 고쳐야 하는 원인 | 태그 커밋이 `main`에 없음, 버전 불일치 | 원인을 고치고 새 태그로 낸다 |
| 위에 없는 `Create draft release` 앞의 스텝, 일시 오류 | 네트워크, GitHub 같은 일시 오류 | 같은 실행을 `gh run rerun <run-id> --failed`로 다시 돌린다. 새 태그는 필요 없다 |

[8. 사이트 게시](#8-사이트-게시)는 배포가 성공한 뒤에만 한다.

실행이 성공하면 `release`와 `main`은 같은 버전 커밋이고 `develop`은 그 커밋을 이미 담고 있다. 릴리스 뒤에 브랜치를 맞추는 단계는 없다.

hotfix에 별도 경로는 없다. 수정을 `develop`에 반영하고 `develop`에 patch를 올린 버전 커밋을 만들어 위와 같은 순서로 `release`와 `main`을 fast-forward하고 태그를 붙인다([hotfix](branching.md#hotfix)). 그래서 hotfix 릴리스에는 버전 커밋까지 `develop`에 들어온 커밋이 모두 들어간다.

### 6. 워크플로 (release.yml)

1. **create-release** — 태그 커밋이 `origin/main`의 조상인지 확인 → 버전 검증 → 행↔포크 대조(`scripts/release-fork-check.sh`) → 번들할 공식 플러그인 고르기(`scripts/resolve-official-plugins.sh`, [공식 플러그인 해석](plugin-packaging.md#공식-플러그인-해석)) → 고른 잠금을 아티팩트 `official-plugins-lock`으로 올리기 → 릴리스 노트 생성([§4](#4-커밋--body-로-릴리스-노트를-만든다)의 `scripts/release-notes.sh`) → draft release 생성(body = 릴리스 노트)과 `official-plugins-resolution.tar.gz` 올리기. `main`에 반영하지 않은 커밋의 태그이거나, 포크 대조가 실패하거나, 고를 플러그인 Release가 없으면 여기서 멈추고 draft를 만들지 않는다. 고른 태그가 개발용 잠금의 태그와 다르면 알림(`::notice::`)을 남긴다. 태그를 주지 않은 수동 실행에서는 이 잡 대신 `resolve-preview`가 대조와 고르기만 하고 같은 이름의 아티팩트를 올린다.
2. **build-macos / build-windows / build-windows-arm64 / build-linux-x64 / build-linux-arm64** — 모두 먼저 아티팩트 `official-plugins-lock`을 받아 `TASTY_OFFICIAL_PLUGINS_LOCK`에 그 경로를 둔다. 그래서 다섯 잡이 같은 플러그인을 번들한다. `build-macos`·`build-windows`·`build-linux-x64`는 이어서 같은 커밋의 Build Check 실행이 남긴 패키지를 찾고, 있으면 검증한 뒤 빌드 없이 Release에 올린다(아래 [Build Check 패키지 재사용](#build-check-패키지-재사용)). 없거나 검증에 실패하면, 그리고 두 ARM64 잡은 늘 다음 순서로 빌드한다. 각 빌드 스크립트가 로컬 키를 준비해(Linux·macOS 는 `ensure-sign-key.sh`, Windows 는 `build-windows.ps1` 이 직접) 해석 잠금의 공식 플러그인 받기(GitHub Releases, SHA-256 대조) → 빌드(`--profile dist`) → 매니페스트 서명 → GUI 패키징 → 헤드리스 압축 파일(아래 "헤드리스 산출물") → 아티팩트 업로드. GitHub Secret 관여 없음(배경은 [plugin-packaging](plugin-packaging.md) "영구 release 키를 두지 않는 이유"). 어느 경로든 올리기 전에 Release가 초안인지 확인한다.
3. **publish-release** — 자산의 집합과 체크섬을 확인한 뒤 draft를 해제해 공개한다. 파일을 올리지 않는다. 사이트 게시는 [8. 사이트 게시](#8-사이트-게시)에서 한다.

#### Build Check 패키지 재사용

태그를 붙이기 전에 같은 커밋에서 Build Check를 수동으로 실행했으면([릴리스 단계](#릴리스-단계)), 태그 실행은 그 실행이 만든 패키지를 다시 쓴다(2026-12-15 결정). 실행하지 않았으면 `No Build Check run` 알림을 남기고 직접 빌드한다. 스크립트는 커밋 SHA로 실행을 찾고 실행 이벤트는 가리지 않으므로 수동 실행의 패키지도 쓴다. 같은 커밋을 두 번 빌드하지 않기 위해서다. 판단은 잡마다 따로 한다. 한 플랫폼은 받아 올리고 다른 플랫폼은 빌드할 수 있다.

- 남기는 쪽: `build-check.yml`의 세 잡은 빌드 뒤 `scripts/release-reuse-packages.sh stage <잡> dist`를 부른다. 이 스크립트는 `release.yml`에서 같은 이름 잡의 업로드 줄을 읽어 그 파일들만 `dist/release-packages/`로 옮기고, 파일 집합과 체크섬을 확인한다. 이어서 빌드에 쓴 해석 잠금(`TASTY_OFFICIAL_PLUGINS_LOCK`)의 SHA-256을 같은 폴더의 표지 파일 `official-plugins-lock.sha256`에 적는다. 빌드가 그 이름의 파일을 만들지 않았거나 해석 잠금이 없으면 Build Check 잡이 실패한다. 옮긴 폴더는 아티팩트 `packages-macos-arm64`·`packages-windows-x64`·`packages-linux-x64`로 올라가고 7일 뒤 만료된다.
- 받는 쪽: `release.yml`의 `build-macos`·`build-windows`·`build-linux-x64`는 태그 push에서 빌드 앞에 `scripts/release-reuse-packages.sh fetch <잡> <버전> dist`를 부른다. 스크립트는 다음을 차례로 본다.
  1. `GET /repos/{owner}/{repo}/actions/workflows/build-check.yml/runs?head_sha=<태그 커밋>`으로 그 커밋의 Build Check 실행을 최신부터 읽는다.
  2. 실행마다 `GET /repos/{owner}/{repo}/actions/runs/<id>/jobs?filter=latest`에서 자기와 이름이 같은 잡의 `conclusion`이 `success`인지 본다. 실행 전체의 결론은 보지 않는다. 다른 플랫폼 잡이 실패한 실행이어도 자기 플랫폼 잡이 성공했으면 쓴다. 잡이 실패·취소됐거나 아직 끝나지 않은 실행은 건너뛴다.
  3. `GET /repos/{owner}/{repo}/actions/runs/<id>/artifacts?name=<아티팩트 이름>`에서 만료되지 않은(`expired: false`) 아티팩트가 있는지 본다.
  4. 조건에 맞는 첫 실행의 패키지 아티팩트를 `gh run download <id> --name <아티팩트 이름>`으로 `dist` 옆 임시 폴더에 받는다.
  5. 받은 폴더의 표지 파일 `official-plugins-lock.sha256`의 값이 이 태그 실행의 해석 잠금(`TASTY_OFFICIAL_PLUGINS_LOCK`)의 SHA-256과 같은지 본다. 다르거나 표지 파일이 없거나 형식이 다르면 같은 플러그인을 번들했다고 볼 수 없으므로 쓰지 않는다(경고 `Build Check bundled a different official plugin release`). 표지가 패키지와 한 아티팩트에 있어서, Build Check를 다시 돌려 그 실행의 아티팩트 `official-plugins-lock`이 바뀌어도 앞서 만든 패키지의 표지는 바뀌지 않는다.
  6. 표지 파일을 지운 뒤, 남은 파일 이름 집합이 이 잡이 이 버전으로 올릴 이름과 정확히 같은지, 체크섬 파일이 나머지 파일을 빠짐없이 담는지, 각 파일의 SHA-256이 체크섬 파일의 값과 같은지 확인한다.
- 여섯 단계를 모두 지나면 패키지 파일만 `dist/`로 옮기고 스텝 출력 `reused=true`를 낸다. 빌드 스텝은 건너뛰고, 업로드 스텝은 빌드했을 때와 같은 줄로 같은 이름의 파일을 올린다. 그래서 두 경로의 자산 이름은 같다.
- 어느 단계에서든 조건에 맞지 않으면 `reused=false`를 내고 잡은 기존 순서대로 빌드한다. 대조(5번)나 검증(6번)에 실패한 파일은 `dist/`에 들어가지 않으므로 Release에 올라가지 않는다. 검증에 실패하면 잡 로그와 실행 요약에 `failed verification`과 사유를 담은 경고가 남는다. 조건에 맞는 실행이 없을 때는 `No Build Check run`으로 시작하는 알림이 남는다. 재사용 스텝 자체가 실패해도 잡은 빌드로 넘어간다.
- 어느 경로였는지는 태그 실행의 잡 로그에서 `Reuse Build Check packages` 스텝의 `reused=` 줄과 빌드 스텝이 건너뛰어졌는지로 확인한다.
- `resume_tag` 를 주지 않은 `release.yml`의 수동 실행(`workflow_dispatch`)은 재사용을 시도하지 않고 늘 빌드한다. [이어서 배포할 때](#초안에서-멈춘-릴리스-이어서-배포하기)는 태그 커밋의 Build Check 패키지를 같은 방법으로 찾는다. 두 ARM64 잡은 Build Check에 없으므로 늘 빌드한다.
- 권한: 다른 실행의 잡·아티팩트를 읽는 데는 `GITHUB_TOKEN`의 `actions: read`가 필요하다. `release.yml`은 워크플로 단위로 `actions: write`를 이미 갖고 있어 더한 권한은 없다.
- 스크립트의 동작은 `scripts/tests/release-reuse-packages.sh`가 스텁 `gh`로 확인하고, `crates/tasty-doc-guards/tests/it/release_reuse_packages_script.rs`가 그 시험을 실행한다. 실제 아티팩트 올리기·받기는 이 시험이 보지 않는다.

#### 초안에서 멈춘 릴리스 이어서 배포하기

`create-release` 는 성공했는데 빌드 잡이 러너 장애나 빌드 환경 문제로 실패하면 Release 는 초안으로 남는다. `create-release` 가 `Create draft release` 스텝에서 실패해도 초안이 남을 수 있다([§5](#5-태그--push)의 표). 태그의 소스에 결함이 없으면 버전을 올리지 않고 같은 태그를 이어서 배포한다(2026-12-25 결정). 소스에 결함이 있으면 patch 버전을 올려 새 태그로 낸다. 빌드 잡의 일시적인 장애면 `gh run rerun <run-id> --failed` 로 충분하다. 이 재실행은 태그에 담긴 워크플로를 쓰므로, 워크플로나 빌드 환경을 고쳐야 하면 아래 방법을 쓴다.

1. 고친 워크플로를 `develop` 에 push 한다. 태그와 `main` 은 옮기지 않는다.
2. 그 태그의 다른 release.yml 실행이 끝났는지 확인하고 수동 실행을 시작한다.
   ```bash
   gh workflow run release.yml --ref develop -f resume_tag=vX.Y.Z
   ```

- 같은 태그의 실행은 태그 push 든 `resume_tag` 수동 실행이든 한 번에 하나만 돈다(`release.yml` 의 `concurrency`). 나중 실행은 앞 실행이 끝날 때까지 기다리고, 진행 중인 실행은 취소되지 않는다. GitHub 는 그룹마다 대기 실행을 하나만 두므로, 같은 태그로 세 번째 실행을 넣으면 먼저 기다리던 실행이 취소된다. 태그 없는 수동 실행은 서로 기다리지 않는다.
- `create-release` 는 새 초안을 만들지 않는다. `scripts/release-resume.sh plan` 이 그 태그의 초안을 읽어 올릴 파일이 모두 있는 잡을 건너뛰게 하고, 태그 커밋이 `main` 에 있는지와 버전, 행↔포크 대조를 태그의 소스에서 다시 확인한다. 이미 공개된 Release 는 거부한다.
- 플러그인은 초안에 있는 해석 기록의 것을 다시 쓴다. `scripts/release-resume.sh lock` 이 초안의 `official-plugins-resolution.tar.gz` 에서 해석 잠금을 꺼내고 그 SHA-256 을 기록과 대조한다. 그래서 그사이 더 새 플러그인 Release 가 나와도 이미 올라간 패키지와 같은 플러그인을 번들한다. 초안에 이 기록도 빌드 파일도 없으면 새로 고르고 기록을 올린다. 기록 없이 빌드 파일만 있으면 어느 플러그인으로 빌드했는지 알 수 없어 거부한다. 해석 기록을 내지 않던 0.18.0 이하의 태그는 이 방법으로 이어서 배포할 수 없다.
- 파일이 하나라도 빠진 잡은 태그 커밋을 checkout 해 태그의 빌드 스크립트로 전부 다시 만들고 올린다. 잡의 스텝과 환경 변수는 수동 실행한 ref 의 `release.yml` 것을 쓴다. 그래서 고칠 것이 빌드 스크립트 안에 있으면 이 방법으로 반영되지 않는다.
- `publish-release` 는 태그 실행과 같은 확인을 거쳐 공개한다. `scripts/release-resume.sh verify` 가 초안의 파일 집합이 다섯 잡의 업로드 줄에 `official-plugins-resolution.tar.gz` 를 더한 것과 정확히 같은지, 체크섬 파일의 값이 GitHub 가 계산한 각 자산의 SHA-256 과 같은지 본다. 다르면 공개하지 않는다.
- 빌드 잡의 업로드 스텝은 올리기 전에 Release 가 초안인지 확인한다. 초안이 아니거나 조회에 실패하면 아무것도 올리지 않고 잡이 실패하므로, 공개한 뒤 빌드 잡을 다시 돌려도 공개된 자산은 바뀌지 않는다. `gh run rerun` 은 그 실행이 처음 시작할 때 쓴 워크플로를 그대로 쓴다. 태그 실행이면 태그에 담긴 `release.yml`, `resume_tag` 수동 실행이면 그때 `--ref` 로 준 커밋의 `release.yml` 이다. 그 워크플로에 초안 확인이 없으면(확인을 넣기 전의 태그 실행, 확인을 넣기 전에 시작한 수동 실행) 다시 돌린 빌드 잡은 공개된 자산을 덮어쓴다. 그런 실행은 공개한 뒤 빌드 잡을 다시 돌리지 않는다.
- 스크립트의 동작은 `scripts/tests/release-resume.sh` 가 스텁 `gh` 로 확인하고, `crates/tasty-doc-guards/tests/it/release_resume_script.rs` 가 그 시험과 워크플로 배선을 확인한다. 배선에는 다섯 빌드 잡의 초안 확인이 업로드보다 앞에 있는지도 들어간다.

### 7. 검증

GitHub Releases 에서 노트를 확인하고, 자산이 아래 [릴리스 자산](#릴리스-자산) 표의 24개와 정확히 같은지 확인한다. 빠진 파일과 표에 없는 파일 모두 결함이다.

> **사용자 업그레이드**: publish 되면 사용자는 GitHub Releases 에서 새 아티팩트를 직접 내려받아 SHA256SUMS 로 검증한 뒤 수동 설치한다.

### 8. 사이트 게시

publish-release가 끝나 GitHub Release가 공개된 뒤 tasty-page의 최신 페이지(`develop`)를 게시본(`main`)으로
승격한다. tasty-page도 `develop`·`release`·`main`을 쓰며 `main` push가 사이트 배포를 시작한다.

1. tasty-page `develop`에서 고른 시점을 그 레포의 `release`에 merge하고 그 레포의 검사를 통과시킨다.
2. `release`를 `main`에 merge 커밋으로 합치고 태그를 붙인다.
3. `git push --atomic origin main <태그>`로 `main`과 태그를 함께 push한다. 이 `main` push가 배포다.

1번의 tasty-page `release` 검사는 Tasty `release`와 대조한다. Tasty 릴리스가 끝나면 Tasty의 `release`와 `main`은 같은 버전 커밋이므로(hotfix 릴리스도 같다) 승격 전에 Tasty 쪽에서 따로 맞출 것이 없다.

태그 이름, 검사와 배포 워크플로의 이름, 브랜치마다 대조하는 Tasty ref는 [tasty-page 사이트 개발 문서](https://github.com/tasty-terminal/tasty-page/blob/develop/docs/dev/site.md)를 따른다.

공개된 Tasty 버전의 기능 설명이나 버전이 바뀌지 않는 사이트 변경(문구, 메타데이터 등)은 릴리스와 무관하게 바로
게시한다. 이런 게시용 수정은 tasty-page `main`에 커밋해 배포한 뒤 그 레포의 `release`와 `develop`에 역병합한다.
기능 설명이나 버전이 바뀌는 변경은 `develop`에 넣고 릴리스와 함께 승격한다.

## 릴리스 자산

GitHub Release 에 올리는 파일은 아래 표가 전부다. 사용자가 받아서 설치·실행하는 배포물과 그 체크섬, 그리고 번들한 공식 플러그인의 해석 기록 하나를 올린다. `{ver}` 는 `Cargo.toml` 버전이다.

| 자산 | 업로드 잡 | 종류 |
|---|---|---|
| `Tasty-{ver}-macos-arm64.dmg` | `build-macos` | GUI 설치 |
| `tasty-headless-{ver}-macos-arm64.tar.gz` | `build-macos` | 헤드리스 |
| `SHA256SUMS-macos.txt` | `build-macos` | 체크섬 |
| `tasty-{ver}-windows-x64.zip` | `build-windows` | GUI 압축 |
| `tasty-{ver}-windows-x64.msi` | `build-windows` | GUI 설치 |
| `tasty-headless-{ver}-windows-x64.zip` | `build-windows` | 헤드리스 |
| `SHA256SUMS-windows.txt` | `build-windows` | 체크섬 |
| `tasty-{ver}-windows-arm64.zip` | `build-windows-arm64` | GUI 압축 |
| `tasty-{ver}-windows-arm64.msi` | `build-windows-arm64` | GUI 설치 |
| `tasty-headless-{ver}-windows-arm64.zip` | `build-windows-arm64` | 헤드리스 |
| `SHA256SUMS-windows-arm64.txt` | `build-windows-arm64` | 체크섬 |
| `tasty-{ver}-linux-x64.tar.gz` | `build-linux-x64` | GUI 압축 |
| `tasty-headless-{ver}-linux-x64.tar.gz` | `build-linux-x64` | 헤드리스 |
| `tasty_{ver}-1_amd64.deb` | `build-linux-x64` | GUI 설치 |
| `tasty-{ver}-1.x86_64.rpm` | `build-linux-x64` | GUI 설치 |
| `Tasty-{ver}-x86_64.AppImage` | `build-linux-x64` | GUI 실행 |
| `SHA256SUMS-linux-x64.txt` | `build-linux-x64` | 체크섬 |
| `tasty-{ver}-linux-arm64.tar.gz` | `build-linux-arm64` | GUI 압축 |
| `tasty-headless-{ver}-linux-arm64.tar.gz` | `build-linux-arm64` | 헤드리스 |
| `tasty_{ver}-1_arm64.deb` | `build-linux-arm64` | GUI 설치 |
| `tasty-{ver}-1.aarch64.rpm` | `build-linux-arm64` | GUI 설치 |
| `Tasty-{ver}-aarch64.AppImage` | `build-linux-arm64` | GUI 실행 |
| `SHA256SUMS-linux-arm64.txt` | `build-linux-arm64` | 체크섬 |
| `official-plugins-resolution.tar.gz` | `create-release` | 공식 플러그인 해석 기록 |

- 체크섬 파일은 같은 잡이 올리는 배포물의 SHA-256 을 담는다. Windows 는 x64 의 기존 이름 `SHA256SUMS-windows.txt` 를 유지하고 ARM64 는 `SHA256SUMS-windows-arm64.txt` 를 따로 올린다. 두 파일을 합쳐 모든 Windows 배포물을 검증한다.
- `official-plugins-resolution.tar.gz` 는 설치 파일이 아니다. 다음 Tasty 릴리스가 플러그인 판의 하한을 계산할 때와 초안에서 이어서 배포할 때 읽는다([공식 플러그인 해석](plugin-packaging.md#공식-플러그인-해석)). 공개한 뒤 지우면 다음 릴리스가 멈춘다. 0.18.0 이하 릴리스에는 없다.
- 고지 파일(`LICENSE`, `THIRD_PARTY_LICENSES.md`, `LICENSES/`)은 자산으로 따로 올리지 않는다. 라이선스가 요구하는 고지 전달은 모든 배포물 안에 넣는 것으로 충족하고([배포물의 고지 파일](#배포물의-고지-파일)), 저장소에서도 공개돼 있다.
- 문서·설정 예시 같은 부속 파일도 올리지 않는다. 사용자에게 필요한 내용은 사용자 가이드나 배포물 안에 둔다.
- 심볼 파일도 자산으로 따로 올리지 않는다. Windows ZIP·헤드리스 ZIP·MSI 는 `tasty.exe` 옆에 짝이 맞는 `tasty.pdb` 를, `plugins\<id>\` 의 plugin exe 옆에 그 exe와 짝인 PDB 를 담고, macOS·Linux 실행 파일은 함수 이름 표를 안에 담는다([배포본의 심볼](crash-diagnostics.md#배포본의-심볼)).
- 자산을 추가·삭제하려면 이 표, `.github/workflows/release.yml` 의 업로드 줄, 해당 빌드 스크립트를 같은 커밋에서 고치고, 설치 파일이면 사용자 가이드의 설치 파일 표도 고친다. `create-release` 가 올리는 자산의 이름은 `scripts/release-resume.sh` 의 `RESOLUTION_ASSET` 과도 같아야 한다.
- `build-macos`·`build-windows`·`build-linux-x64` 의 자산은 태그 실행이 직접 빌드한 파일이거나 같은 커밋의 Build Check 실행이 빌드한 파일이다([Build Check 패키지 재사용](#build-check-패키지-재사용)). 어느 쪽이든 이름은 `release.yml` 의 업로드 줄이 정한다. Build Check 가 아티팩트에 담는 파일과 태그 실행이 받아서 확인하는 파일 이름도 그 업로드 줄에서 읽으므로, 업로드 줄은 `"dist/<이름>"` 꼴에 버전 자리 `${VERSION}` 만 쓴다.

Windows 빌드 스크립트는 태그 없는 `workflow_dispatch`에서도 cleanup 전에 PE·고지·체크섬·산출물 명부를 확인한다. 실제 Release 자산 업로드는 태그를 발행하는 릴리스 단계에서 별도로 확인한다.

## 러너

릴리스 빌드는 GitHub Actions **self-hosted runner** 에서 동작한다. Linux aarch64 빌드(`build-linux-arm64`)만 GitHub 호스트 러너 `ubuntu-24.04-arm` 에서 돈다([호스트 러너의 도구](#호스트-러너의-도구)). 워크플로는 `.github/workflows/release.yml`, 빌드 스크립트는 `scripts/build-{linux,macos-dmg,windows}.{sh,ps1}`.

### 러너 인벤토리

| 역할 | 러너 | 라벨 |
|---|---|---|
| Linux x86_64 릴리스 및 검사 | self-hosted | `self-hosted, Linux, X64, X64-check` |
| Linux x86_64 검사 전용 | self-hosted | `X64-check` |
| Linux aarch64 릴리스 패키징 | GitHub 호스트 | `ubuntu-24.04-arm` |

`release.yml`의 x86_64 릴리스 잡과 `build-check.yml`의 x86_64 패키징(수동)은 `[self-hosted, Linux, X64]`를 요구한다. 두 x86_64 러너의 검사 잡 배치는 [Linux 러너 배치](ci-gates.md#linux-러너-배치)에 있다.

macOS/Windows 러너도 동일 패턴(라벨만 `[self-hosted, macOS]` / `[self-hosted, Windows]`).

Windows 호스트(x64)에는 러너가 둘 있다.

| 항목 | 일반 Windows 러너 | Windows arm64 전용 러너 |
|------|--------|---------|
| Runner 이름 | `tasty-win-runner` | `tasty-win-arm64` |
| 라벨 | `self-hosted, X64, Windows` | `win-arm64` 하나(기본 라벨 없이 등록) |
| 맡는 잡 | `runs-on: [self-hosted, Windows]` 잡(x64 빌드, `check-windows`) | `runs-on: [win-arm64]` 잡 하나: release 의 `build-windows-arm64` |
| 실행 방식 | 서비스 | 서비스가 아니라 로그온 시 실행되는 예약 작업 |

전용 러너는 같은 호스트에서 같은 계정·Rust·MSVC·WiX 환경을 쓰고 ARM64 산출물을 교차 빌드한다([Windows ARM64](#windows-arm64)). 라벨이 `win-arm64` 하나라 일반 `[self-hosted, Windows]` 잡은 이 러너로 오지 않고, arm64 잡도 일반 러너로 가지 않는다. 그래서 두 Windows 릴리스 빌드는 서로 다른 러너에서 병렬로 돌 수 있다. 태그 실행 49424515717(v0.16.1)에서 두 빌드가 18분 동안 겹쳐 돌았고, 잡 시간은 build-windows 39.5분, build-windows-arm64 51.0분이었다. 잡 시간 상한은 [잡 시간 상한](ci-gates.md#잡-시간-상한)에 있다.

예약 작업은 호스트에 로그온한 동안만 러너를 띄운다. 로그온하지 않았거나 예약 작업이 멈추면 이 러너는 offline 이고, `build-windows-arm64` 잡은 다른 러너로 넘어가지 않고 러너가 돌아올 때까지 Queued 상태로 머문다. `timeout-minutes` 는 이 대기 시간을 세지 않고, 24시간 넘게 러너를 기다린 잡은 GitHub 가 취소한다. release 실행에서 `build-windows-arm64` 가 취소되면 `publish-release` 는 `needs` 에 이 잡을 두고 `if` 에 `always()` 가 없어 건너뛰므로, 릴리스는 일부 자산만 올라간 draft 로 남고 공개되지 않는다. 복구는 [트러블슈팅](#트러블슈팅)에 있다.

같은 Windows 러너를 `.github/workflows/crossplatform-check.yml` 이, macOS 러너를 `.github/workflows/crossplatform-check-macos.yml` 이 재사용한다 — dist 빌드 없이 컴파일 정합성만 확인하는 가벼운 가드다. **언제 도는가**: 버전 태그(`v*`) push 와 수동 dispatch. 브랜치 push 와 PR 에서는 돌지 않는다([CI 가이드](ci-gates.md#자동으로-도는-것)). **무엇을 도는가**: 잡은 다섯(`check-windows` · `check-headless` · `check-linux-gui` · `check-release` · `check-android`)이고, macOS 잡 `check-macos` 는 같은 트리거의 `.github/workflows/crossplatform-check-macos.yml` 에 따로 있다. 잡별 명령은 [ci-gates](ci-gates.md) 의 표가 정본이다. `check-windows` 와 `check-macos` 는 러너의 네이티브 host 타깃(`x86_64-pc-windows-msvc` / `aarch64-apple-darwin`)으로 돌아 `--target` 을 지정하지 않는다. `check-macos` 는 debug 컴파일·단위 시험 뒤에 gui·headless release 컴파일(`cargo check --release`)도 본다. 배포 패키징이 빌드하는 두 조합이다. Windows ARM64 검사는 이 워크플로에 없다([ARM64 잡은 릴리스에서만](ci-gates.md#arm64-잡은-릴리스에서만)). `check-android` 는 x64 Linux 러너에서 `--target aarch64-linux-android` 로 터미널 코어(`tasty-terminal` · `tasty-terminal-link`)와 attach 크레이트(`tasty-attach-protocol` · `tasty-attach-client` · `tasty-attach-host`)를 교차 check 하고, `scripts/check-attach-host-deps.sh`·`scripts/check-attach-client-deps.sh` 로 두 크레이트의 의존을 검사한다. 같은 ref 의 앞선 실행을 취소하는 조건은 두 워크플로가 다르다([연속 push와 실행 취소](ci-gates.md#연속-push와-실행-취소)). (무거운 dist 빌드 검증은 `build-check.yml` 이 수동 실행에서 한다. [릴리스 단계](#릴리스-단계).)

### 1회 도구 설치 (러너 추가 / 새 도구 의존성 시)

각 OS 빌드 스크립트가 시작 시 도구를 검사하고 미설치면 명시적 에러로 안내한다.

```bash
# Linux self-hosted 러너(x64)
sudo apt install cmake pkg-config libfreetype6-dev libfontconfig1-dev libxkbcommon-x11-0 rpm cpio binutils python3
cargo install cargo-deb cargo-generate-rpm
mkdir -p ~/.local/bin
curl -fsSL -o ~/.local/bin/linuxdeploy \
  https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$(uname -m).AppImage
chmod +x ~/.local/bin/linuxdeploy
which cargo-deb cargo-generate-rpm linuxdeploy   # 검증
ls -l /usr/lib/rpm/find-requires                 # rpm Requires 생성기(rpm 패키지)
```

rpm 의 자동 Requires 는 `scripts/build-linux.sh` 가 `cargo generate-rpm --auto-req find-requires` 로 만든다. 이 모드는 대체 경로가 없어서 Linux 빌드 잡이 도는 두 곳(x64 러너 `tasty-server-x64`, ARM64 잡의 호스트 러너. 호스트 러너는 [호스트 러너의 도구](#호스트-러너의-도구)의 설치 스크립트가 apt로 설치한다) 모두에 `rpm` 패키지(`/usr/lib/rpm/find-requires`, `rpm2cpio`)와 `cpio`·`binutils`, rpm 폴더 항목 생성에 쓰는 Python 3.11 이상(`tomllib`, Ubuntu 24.04 기본 3.12)이 있어야 한다. 없으면 build-linux.sh 가 본체 빌드 전에 멈춘다. 둘 다 Ubuntu 24.04 의 rpm 4.18.2 를 쓴다. 빌드 스크립트의 Requires 대조가 따르는 elfdeps 규칙도 이 버전 기준이다([빌드](build.md#linux)).

```powershell
# Windows
cargo install cargo-wix; winget install WiXToolset.WiXToolset
# Windows ARM64 교차 빌드: Visual Studio 구성 요소 "MSVC ARM64 빌드 도구"
# (Microsoft.VisualStudio.Component.VC.Tools.ARM64)와 "C++ Clang Compiler for Windows"
# (Microsoft.VisualStudio.Component.VC.Llvm.Clang)를 Visual Studio Installer에서 추가한다.
# Rust 타깃 aarch64-pc-windows-msvc는 build-windows.ps1이 없으면 rustup으로 추가한다.
```

```bash
# macOS
xcode-select --install; brew install create-dmg
```

WiX winget 은 `WIX` env 만 등록(`%WIX%\bin` PATH 추가 안 함) — `build-windows.ps1` 이 자동 prepend. 단 러너 서비스가 새 env 를 못 보면 1회 재시작.

### 호스트 러너의 도구

release 의 `build-linux-arm64` 는 GitHub 호스트 러너 `ubuntu-24.04-arm` 에서 돈다. 이 러너는 잡마다 새로 만들어져 위의 1회 설치를 둘 곳이 없으므로, 빌드 전에 `scripts/ci-install-linux-build-tools.sh` 를 실행한다. 스크립트는 apt 개발 패키지와 rpm 검사 도구, `rust-toolchain.toml` 의 툴체인, `cargo-deb`·`cargo-generate-rpm`, `linuxdeploy` 를 설치한다. 설치 목록·버전·SHA-256 은 스크립트 머리의 상수가 정본이다.

- 버전: `cargo-deb`·`cargo-generate-rpm` 은 이전 self-hosted ARM64 러너 홈과 같은 버전이다. rustup 은 러너 이미지에 있으면 그것을 쓰고, 없을 때만 그 러너와 같은 버전을 SHA-256 을 대조해 설치한다. 툴체인은 어느 쪽이든 `rust-toolchain.toml` 의 것이다. `linuxdeploy` 는 그 러너가 쓰던 continuous 빌드를 더 받을 수 없어, 받을 수 있는 태그 고정본을 SHA-256 과 함께 쓴다.
- AppImage: 호스트 러너의 FUSE 에 기대지 않도록 `APPIMAGE_EXTRACT_AND_RUN=1` 로 linuxdeploy 를 풀어서 실행한다.
- 서명 키: 러너 홈이 잡마다 새로 만들어지므로 `ensure-sign-key.sh` 가 매 실행 새 dev 키를 만든다. 산출물은 그 키로 서명하고 공개키를 임베드한다([plugin-packaging](plugin-packaging.md) "영구 release 키를 두지 않는 이유"). 그래서 Linux ARM64 는 릴리스마다 서명 키가 달라, 이전 판으로 되돌리면 그보다 새 판의 플러그인을 다시 승인해야 할 수 있다.
- 메모리: 이 러너의 메모리는 16GB 다. aarch64 Linux 의 전체 LTO 는 최대 18.2GiB 를 써서 0.18.0 태그 실행의 이 잡이 메모리 부족으로 두 번 꺼졌다. 그래서 이 잡만 `CARGO_PROFILE_DIST_LTO=thin`·`CARGO_PROFILE_DIST_CODEGEN_UNITS=1` 로 빌드한다(2026-12-25 결정). 0.18.0 의 GUI 실행 파일을 다른 aarch64 Linux 에서 재면 최대 메모리는 6.2GiB 이고, 크기는 전체 LTO 의 110MB 에서 121MB 로 는다. 코드 단위를 기본값으로 두면 4.9GiB·145MB 다. 실행 속도 차이는 미측정이다. 로컬에서 `build-linux.sh` 를 돌리면 aarch64 도 전체 LTO 를 쓴다.
- `build-linux.sh` 에 도구 의존성을 더하면 이 스크립트에도 더한다. 빠지면 호스트 러너 잡만 실패한다.

### Windows GUI 설치 형식

`scripts/build-windows.ps1`은 GUI ZIP에 `tasty-zip.layout`을 넣고 WiX는 MSI의 실행 파일 옆에 `tasty-msi.layout`을 설치한다. 빌드에서 압축과 MSI를 풀어 각 표식의 내용을 대조한다. 이 파일은 CLI 경로 등록에 쓰는 설치 형식 정보다. 두 표식이 있으면 MSI를 우선한다. 표식이 없는 이전 배포본과 형식을 확인할 수 없는 폴더는 자동으로 ZIP으로 분류하지 않는다.

첫 실행용 Windows 어댑터는 ZIP에서 동의를 받은 경우에만 HKCU의 `Environment` 아래 `Path` 끝에 폴더를 추가한다. 기존 문자열의 변수 참조와 REG_SZ·REG_EXPAND_SZ 형식을 보존하며 새 값은 REG_EXPAND_SZ로 만든다. 쓴 뒤 WM_SETTINGCHANGE를 보낸다. 이미 열린 프로세스의 PATH에는 반영되지 않을 수 있다. MSI의 PATH 처리는 설치 프로그램이 담당한다.

### Windows ARM64

Windows ARM64 산출물은 x64 Windows 호스트에 두 번째로 등록한 전용 러너 `tasty-win-arm64`(라벨 `win-arm64`)에서 `build-windows.ps1 -Arch arm64`로 교차 빌드한다. ARM64 Windows 기기를 러너로 두지 않는 이유는 저장소 밖 인프라를 늘리지 않고 같은 MSVC·WiX 환경에서 두 아키텍처를 만들 수 있기 때문이다. 러너를 따로 등록한 이유는 x64 빌드와 동시에 돌리기 위해서다([러너 인벤토리](#러너-인벤토리)). 이 러너도 x64 호스트에 있어 ARM64 실행 파일을 실행할 수 없다. 그래서 아래처럼 실행 검사를 대신한다.

- 두 Windows 잡 모두 `--target`(`x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc`)을 명시한다. 러너 호스트 아키텍처와 관계없이 파일 이름의 아키텍처와 실제 바이너리가 일치한다. 산출물은 `target\<triple>\<프로필>\`에 생기고 cargo-wix에도 같은 `--target`을 넘긴다.
- 사전 조건: Rust 타깃(없으면 스크립트가 `rustup target add`로 추가), MSVC ARM64 빌드 도구와 clang-cl(`aws-lc-sys`의 AArch64 어셈블리에 필요하다. 스크립트가 `vswhere`로 둘 다 확인하고 없으면 중단), ARM64 MSI를 만드는 WiX 3.14 이상(스크립트가 `candle.exe` 버전을 확인). `wix/main.wxs`는 ARM64에서 64비트 Program Files와 Windows Installer 5.0(`InstallerVersion` 500)을 쓴다. x64 MSI의 `InstallerVersion` 450과 UpgradeCode는 그대로다.
- 산출물 검사는 빌드 스크립트 안에서 dist를 지우기 전에 실행하고 결과를 잡 로그에 남긴다. 태그 없는 `workflow_dispatch` 실행도 같은 로그로 확인한다.
  - ZIP·헤드리스 ZIP·MSI를 풀어 모든 `.exe`(본체와 번들 plugin)의 PE 헤더 Machine 값이 x64는 0x8664, ARM64는 0xAA64인지 확인한다. 실행 파일 수가 본체와 번들 plugin 수보다 적어도 실패한다.
  - 스테이징 폴더, 풀어 낸 ZIP·헤드리스 ZIP, MSI(같은 아키텍처는 관리 설치, 다른 아키텍처는 `dark.exe` 추출 트리)에서 `Test-PdbPair`가 `tasty.exe` 옆의 `tasty.pdb`와 exe가 기록한 GUID·Age의 짝을 확인한다. PDB가 없거나 짝이 다르면 실패한다. `Test-PluginPdbPairs`는 번들 plugin마다 exe가 기록한 PDB가 그 옆에 있고 GUID·Age가 짝인지 확인한다. 패키지 조립 전 받은 plugin 폴더와, `Test-BundledPluginTree`가 대조하는 풀어 낸 ZIP·헤드리스 ZIP·MSI 트리에서 돈다. 압축 전 스테이징 폴더에는 본체 `Test-PdbPair`만 있다([배포본의 심볼](crash-diagnostics.md#배포본의-심볼)).
  - `tasty.exe --version` 실행과 MSI 관리 설치(`msiexec /a`)는 호스트와 같은 아키텍처일 때만 한다. x64 러너의 ARM64 빌드는 실행 검사를 건너뛴다는 줄을 남기고 PE 검사로 아키텍처를 확인한다. MSI 안의 파일은 WiX `dark.exe -x`로 꺼내 `main.wxs`와 빌드 때 만든 플러그인 fragment의 File Id·Source 짝으로 원래 경로에 놓은 뒤 고지 세트 대조, PE 검사, pdb 짝 검사, 번들 plugin 대조를 한다.
  - 체크섬 파일을 다시 읽어 그 아키텍처의 배포물 전부를 담는지와 각 해시가 맞는지 확인하고, 산출물 명부(이름과 크기)를 출력한다. staging 디렉터리는 `dist\tasty-windows-<arch>`처럼 아키텍처별이라 같은 dist에서 두 아키텍처를 만들어도 서로 덮지 않는다.
- 검사 워크플로와 수동 Build Check에는 Windows ARM64 검사가 없다. ARM64 타깃의 컴파일·링크·패키징은 release 의 `build-windows-arm64` 에서만 확인한다([ARM64 잡은 릴리스에서만](ci-gates.md#arm64-잡은-릴리스에서만)).
- 확인 범위: Windows x64 개발 환경에서 두 아키텍처의 GUI ZIP·MSI·헤드리스 ZIP 생성, 본체·번들 plugin의 PE, 고지 세트와 체크섬을 확인했다. 같은 dist에 양쪽 배포물과 두 체크섬 명부가 함께 유지되는 것도 확인했다. 두 아키텍처의 패키징·산출물 검사는 CI의 태그 없는 실행에서도 확인했으며, ARM64 교차 컴파일·링크와 cargo-wix의 MSI 생성·`dark.exe` 추출을 포함한다.
- 미측정: Windows ARM 기기에서 설치·실행·제거는 확인하지 않았다. MSI 파일 추출·내용 검사는 실기기의 설치와 custom action 실행 검증을 대신하지 않는다. 제거 체크박스를 켠 삭제는 x64 Windows 11에서 시험 계정으로 확인했고, 제거 절차는 [build](build.md)의 Windows MSI 절에 있다. 검증 환경이 없다는 이유로 ARM64 산출물을 제외하지 않는다.
- 실제 릴리스 뒤에는 받은 산출물의 PE 머신 타입을 `dumpbin /headers` 등으로 다시 확인한다. ARM64 Windows 기기를 쓸 수 있으면 설치·실행·제거를 확인하고, 없으면 미측정으로 기록한다.

### CI PATH 매핑

`release.yml` Linux 잡:

```yaml
- name: Setup PATH
  run: |
    echo "$HOME/.cargo/bin" >> "$GITHUB_PATH"   # cargo, cargo-deb, cargo-generate-rpm
    echo "$HOME/.local/bin" >> "$GITHUB_PATH"   # linuxdeploy
```

cargo install 도구는 PATH 변경 불필요. 별도 다운로드 도구는 `~/.local/bin` + 동일 설정.

### 운영 명령

```bash
# 러너 머신에서 실행한다. RUNNER_SERVICE는 그 머신에 등록한 러너의 systemd 서비스 이름이다.
RUNNER_SERVICE=...
systemctl status "$RUNNER_SERVICE"
sudo systemctl restart "$RUNNER_SERVICE"   # stop·start도 같은 꼴
sudo journalctl -u "$RUNNER_SERVICE" -f
```

GitHub 측 등록 상태는 `gh`가 인증된 작업 환경에서 조회한다.

```bash
gh api repos/tasty-terminal/tasty/actions/runners        # GitHub 측 등록 상태
gh api repos/tasty-terminal/tasty/actions/runners --jq '.runners[] | select(.name=="tasty-win-arm64") | {status, busy}'   # Windows arm64 전용 러너
```

Windows arm64 전용 러너는 서비스가 아니다. offline 이면 Windows 호스트에 로그온한 세션에서 예약 작업을 실행한다.

```powershell
$RunnerTask = '...'   # 러너를 띄우는 예약 작업 이름
schtasks /Run /TN $RunnerTask
```

```bash
# 등록 해제 (머신 정리): stop+disable 후
cd ~/actions-runner && ./config.sh remove --token <REMOVAL_TOKEN>   # token: Settings→Runners→Remove
```

### 트러블슈팅

| 증상 | 해결 |
|------|------|
| `cargo-deb`/`cargo-generate-rpm`/`linuxdeploy` not found | 1회 설치 누락 + `release.yml` Setup PATH 점검 |
| `rpm packaging tools missing` 또는 `find-requires ... failed` | 러너에 `rpm cpio binutils` 설치(위 1회 도구 설치). Requires 생성은 대체 경로가 없다 |
| `rpm requires do not match` | 출력의 `unexpected`·`missing` 줄과 `<- /경로` 를 본다. 새 실행 스크립트·전이 의존·수동 Requires 형식(`이름 = "*"` 또는 `"capability" = "*"` 만 지원)을 확인한다 |
| `cmake`/`freetype`/`fontconfig` 빠짐 | `build-linux.sh` 안내대로 `apt install` |
| `could not fetch the locked official plugins`, `fetch-official-plugins.sh failed` | 받기 단계의 앞 줄에서 원인(`missing`·`sha256 mismatch`·curl 오류)을 본다. 해시가 다르면 잠금을 만든 뒤 플러그인 Release의 파일이 바뀐 것이다. CI에서는 실행을 다시 돌리기 전에 그 플러그인 Release가 왜 바뀌었는지 확인한다. 로컬 빌드는 [잠금 파일 갱신](plugin-packaging.md#잠금-파일-갱신)으로 개발용 잠금을 다시 만든다. 러너에서 GitHub Releases에 접근할 수 있는지 확인한다 |
| `no official plugin release is eligible` (후보 없음) | 이 커밋의 계약 값에 맞는 공개 플러그인 Release가 없다. 출력의 `candidate`·`condition9` 줄에서 후보마다 떨어진 조건을 본다. 할 일은 [§5](#5-태그--push)의 표에 있다 |
| 러너 offline | `systemctl status` → `restart` |
| Windows arm64 잡(release 의 `build-windows-arm64`)이 Queued 에 머묾, 또는 24시간 뒤 취소됨 | 전용 러너 `tasty-win-arm64` 가 offline 이다. `timeout-minutes` 는 러너를 기다린 시간을 세지 않아 러너가 돌아올 때까지 Queued 로 머물고, 24시간이 지나면 GitHub 가 잡을 취소한다. 호스트가 로그온 상태인지 확인하고 러너를 띄우는 예약 작업을 실행한다([운영 명령](#운영-명령)). 잡이 이미 취소됐으면 `gh run rerun <run-id> --failed` 로 다시 실행한다. release 실행이면 `publish-release` 도 건너뛴 상태라 함께 확인한다 |
| release upload 실패 | `GH_TOKEN` 권한/tag 이름 확인 (`--clobber` 재업로드) |
| 업로드 스텝이 `is not a draft; refusing to overwrite its assets`로 실패 | 이미 공개된 Release에 빌드 잡을 다시 돌린 것이면 다시 돌리지 않는다. 자산을 바꿔야 하면 patch 버전을 올려 새 태그로 낸다. Release 조회가 실패해도 같은 메시지가 나오므로 로그에 `gh` 오류가 있으면 `GH_TOKEN` 권한과 tag 이름을 확인한다 |
| Windows `candle could not be found` | WiX 3.x 미설치/`WIX` env 누락 → `winget install` 후 서비스 재시작 |
| Windows ARM64 `MSVC ARM64 build tools not found` | Visual Studio Installer 에서 `Microsoft.VisualStudio.Component.VC.Tools.ARM64` 추가 |
| Windows ARM64 `clang-cl not found` 또는 `aws-lc-sys` 링크 `LNK1181` | Visual Studio Installer 에서 `Microsoft.VisualStudio.Component.VC.Llvm.Clang` 추가 |
| Windows ARM64 `cannot build ARM64 MSI packages` | WiX 3.14 이상으로 갱신 |
| AppImage `fuse: failed to exec fusermount` | 타깃 환경 FUSE 미지원 → `--appimage-extract-and-run` |

## API 안정성 가드

외부 API의 추가·제거는 명시한 호환성 분류와 `(BREAK)` 표기 규칙을 따른다 (메서드 baseline 등 `cargo test --workspace` 강제). 분류는 [api-conventions](api-conventions.md).

## 관련

- [commit-convention.md](commit-convention.md) — bump 커밋 형식
- [build.md](build.md) — `--profile dist` 배포 빌드·패키징 스크립트

## 헤드리스 산출물

릴리스는 GUI 산출물과 함께 `gui` feature를 끈 헤드리스 빌드를 OS별 압축 파일로 올린다.
선택 근거와 대안은 이 문서에 있다.

| OS | 파일 | 만드는 스크립트 |
|---|---|---|
| Linux x64·arm64 | `tasty-headless-<버전>-linux-{x64,arm64}.tar.gz` | `scripts/build-linux.sh` |
| macOS Apple Silicon | `tasty-headless-<버전>-macos-arm64.tar.gz` | `scripts/build-macos-dmg.sh` (`NO_DMG=1`이면 만들지 않는다) |
| Windows x64·ARM64 | `tasty-headless-<버전>-windows-{x64,arm64}.zip` | `scripts/build-windows.ps1 -Arch {x64,arm64}` |

- 각 스크립트가 GUI 패키징을 마친 뒤 `CARGO_TARGET_DIR=target/headless`로 같은 프로필의 `cargo build --no-default-features`를 실행한다. GUI 패키지가 읽는 `target/<프로필>/tasty`를 덮지 않도록 target 디렉터리를 나눈다.
- 압축 파일 안에는 실행 파일 `tasty`(Windows `tasty.exe`와 짝인 `tasty.pdb`), GUI 산출물과 같은 서명된 번들 plugin(`plugins/`, Windows는 plugin exe와 짝인 PDB 포함), 고지 파일이 들어간다. Linux는 GUI `.tar.gz`와 같은 launcher 스크립트가 `tasty.bin`을 실행한다. macOS 헤드리스 바이너리는 앱 번들과 같은 identity로 단독 서명하고 공증하지 않는다.
- 검증: 압축 파일에서 `tasty --version` 실행, `plugins/`와 고지 파일 포함, GUI 바이너리와 같은 파일이 아님을 확인한다. `plugins/`는 받아 서명한 폴더와 파일 집합·내용이 같아야 한다. macOS는 `codesign --verify`와 arm64 Mach-O도 확인한다. macOS tar.gz는 `COPYFILE_DISABLE=1`, `--no-mac-metadata`, `--no-xattrs`로 AppleDouble(`._*`) 항목과 확장 속성 pax 헤더(`LIBARCHIVE.xattr.*`)를 싣지 않는다. 압축 뒤 목록에 `._` 항목과 xattr 헤더가 없는지, 고지 경로가 있는지 확인하고, 풀어 낸 트리에서 `--version`·`codesign --verify`·고지 바이트를 다시 확인한다. Windows는 PE 머신 타입도 확인하며, 호스트에서 실행할 수 없는 아키텍처는 `--version` 대신 이 검사로 확인한다([Windows ARM64](#windows-arm64)).
- 체크섬은 OS별 `SHA256SUMS-*.txt`에 GUI 산출물과 함께 들어간다.
- 설치 형식(`.deb`·`.rpm`·`.AppImage`·`.dmg`·`.msi`)에는 헤드리스를 넣지 않는다.

## 배포 범위와 번들 서명

Tasty 본체는 새 버전을 확인·다운로드·설치하지 않는다.
배포 패키지와 릴리스 페이지를 통해 갱신한다.

서명 키는 `SIGN_KEY_PATH`, 기존 `~/.tasty-keys/release.pem`, 로컬 dev 키 순서로 선택한다.
dev 키는 없을 때 생성하며 기존 개인키는 재사용한다. 공개키는 그 키에서 다시 도출해
빌드에 포함한다. 따라서 '매 빌드 새 키'나 '유출 영향이 빌드 한 번뿐'이라고 설명하지 않는다.
서명 전에 공개키를 준비하고 그 뒤 앱을 빌드해야 번들과 앱의 신뢰 키가 맞는다.
GitHub Secret을 필수로 요구하지 않으며 `.sig`와 로컬 키 산출물은 커밋하지 않는다.

## 플러그인 버전 비교

`check-plugin-version-bump.sh`는 매니페스트를 가진 번들 플러그인의 실제 내용 변경을 검사한다.
매니페스트 최상위 `id`가 `official-plugins.lock.toml`의 `[[plugin]]` id인 크레이트는 공식 플러그인 레포가 버전을 관리하므로 대상에서 빼고, 뺀 디렉터리를 한 줄로 알린다.
두 파일은 비교 대상 트리(staged면 index, range면 뒤 끝 커밋)에서 읽는다. 잠금 파일이 없으면 아무것도 빼지 않는다. 잠금 파일은 생성 도구가 쓰는 꼴만 받는다: 표는 `[release]`·`[[plugin]]`·`[[plugin.artifact]]`의 맨 이름이고, `[[plugin.artifact]]` 앞에는 `[[plugin]]`이 있으며, `[[plugin]]`마다 맨 키 `id`가 기본 문자열로 하나 있다. 이 밖의 표 머리, 읽을 수 없는 키, id 수가 하나가 아닌 표는 판정 불가(종료 2)다. 매니페스트는 첫 표 머리 앞의 최상위만 읽고, 최상위 `id`는 맨 키·따옴표 키와 기본·리터럴 문자열을 받는다. 최상위를 확신할 수 없게 읽으면(이스케이프가 든 키, id 수가 하나가 아님 등) 판정 불가(종료 2)다.
`tasty-test-support`에 두는 공식 플러그인 호스트 시험 픽스처는 어떤 플러그인의 빌드 입력도 아니라 변경 목록에서 뺀다.
대상은 해당 디렉터리와 normal/build 의존성이다. dev 의존성은 제외한다.
Cargo가 보고하는 저장소 안 path 의존성은 workspace 밖에 있어도 포함한다.
폐포는 `cargo tree -e normal,build --target all --offline`으로 구하므로 다른 OS 전용 의존도 포함한다.
오프라인으로 읽으므로 다른 target의 크레이트를 받지 않은 환경에서는 판정 불가로 끝난다. 그때는 `cargo fetch --locked`를 먼저 실행한다.
`vendor` 같은 디렉터리 이름을 따로 목록으로 관리하지 않는다.

- 인라인 `cfg(test)`와 테스트 선언으로만 도달하는 파일은 제품 비교에서 제외한다.
- test를 요구하는 `cfg_attr`은 조건부 속성 줄만 제외한다. 항목 본문까지 지우지 않는다.
- `not(test)`나 test 밖에서도 참인 `any(test, ...)`는 테스트 전용으로 보지 않는다.
- Rust 내용은 rustfmt로 정규화하고, 실패하면 원문을 비교한다.
- Cargo.toml과 매니페스트의 비교 대상 버전 선언은 증거에서 제외한다.
- 주석·일부 선언 재배치는 산출물이 같아도 버전 증가를 요구할 수 있다.

보조 도구가 없거나 오래되면 테스트 전용 범위를 제외하지 못해 더 넓게 비교하고 안내를 남긴다.
다시 빌드한 뒤 재검사한다. 신선도는 파일 시각이 아닌 소스 내용 지문으로 확인한다.
보조 도구를 수정했다면 파일 SLOC·플러그인 버전 검사를 소비자로 함께 확인한다.

`--staged [--base <rev>]`는 base 커밋(기본 HEAD)과 index 전체를 비교한다.
base 뒤에 이미 커밋된 플러그인 변경도 판정에 들어간다. 커밋 훅은 이 모드를 부르지 않는다. 커밋 전에 직접 확인할 때는 `develop`과의 공통 조상을 base로 넘긴다.
`--base`의 rev를 찾지 못하면 판정 불가다. 비교 기준이 없어 건너뛰는 경우는 HEAD가 아직 없는 첫 커밋뿐이다.
종료 코드는 위반 1, 판정 불가 2, 그 밖에는 0이다. 0일 때 마지막 줄로 두 경우를 구별한다.
`--violations-out <파일>`을 주면 버전을 올려야 하는 플러그인 디렉터리를 그 파일에 한 줄에 하나씩 쓴다. 병합 단계의 `scripts/plugin-bump-fixup.sh`가 이 목록을 읽는다. 매니페스트 version을 읽지 못한 위반은 목록에 넣지 않는다.
판정 대상이 1건 이상이면 `통과 — 판정 대상 N 건`이고, 버전을 확인할 플러그인 내용 변경이 없으면 `판정 대상 없음 — 판정 대상 0 건`이다.
대상이 없는 커밋은 정상이라 0으로 끝나지만 아무것도 검사하지 않았으므로 통과로 표기하지 않는다. 훅과 CI는 종료 코드만 읽는다.

여러 작업을 나누어 push하면 이전 작업이 이미 발행한 버전보다 새 버전을 사용해야 한다.
staged 검사의 비교 기준과 실제 push 직전 원격 끝점은 다를 수 있다.
pre-push는 Git이 전달한 원격·로컬 SHA를 비교한다. 원격 객체가 없으면 fetch 후 다시 검사한다.
새 ref 생성과 삭제처럼 비교할 이전 버전이 없는 경우는 건너뛴 이유와 개수를 따로 보고한다.

CI(`plugin-version-check.yml`)는 버전 태그 push와 수동 실행에서 이전 릴리스 태그와 검사하는 커밋을 비교한다.
이전 릴리스 태그는 그 커밋의 부모에서 닿는, `v` 뒤에 숫자가 오는 가장 가까운 버전 태그(`v[0-9]*`)다. 방금 붙인 태그 자신은 기준이 되지 않는다.
비교 범위가 릴리스 하나 전체라서, 범위 안의 어느 커밋이든 버전을 올렸으면 통과한다. push마다의 누락은 B.9가 본다.

본체 B.9에서는 루트 `lang/*.toml`을 비교하지 않는다. 공식 플러그인 저장소에서는 Tasty 기준 커밋을 변경할 때 [크레이트 밖 입력](../architecture/index.md#번들-plugin)으로 비교한다. `tasty-i18n`이 이 파일을 `include_str!`로 품지만
이 레포에는 제품용 매니페스트 플러그인이 없어 `tasty-i18n`이 어느 플러그인의 의존 폐포에도 들지 않는다.
이 레포에 번들 플러그인이 다시 생겨 `tasty-i18n`이 그 폐포에 들어오면 이 전제가 깨진다.
의존 경로는 `cargo tree -e normal,build -i tasty-i18n -p <플러그인>`으로 확인한다.
그때는 번역표가 링크되는지 다시 재고, 링크되면 루트 `lang/`을 검사 대상에 넣는다.

이 비교 위치 밖에 플러그인 빌드 입력이 생기면 `plugin_build_inputs_are_judged` 시험이 실패한다.
시험은 `crates/*`·`vendor/*`의 test 밖 소스에서 `include_str!`·`include_bytes!`·`include!`의 경로와
크레이트 루트 `build.rs`의 `rerun-if-changed` 경로를 모은다.
각 경로는 읽는 크레이트 안의 비교 위치(`src/`·`lang/`·`assets/`·`build.rs`·`Cargo.toml`·`tasty-plugin.toml`)이거나
시험의 예외 표에 근거와 함께 있어야 한다. 근거는 두 가지다.
하나는 바이너리 비교로 링크에서 빠진다고 잰 것이다. 이 근거는 사용처를 감시하지 않으므로
다시 측정할 조건은 사람이 확인한다. 지금 표에는 이 근거의 예외가 없다.
다른 하나는 읽는 크레이트가 플러그인 폐포 밖이라는 것이다. 이 예외는 그 크레이트가 매니페스트 플러그인의
normal·build 폐포(모든 target)에 들어오면 실패한다. 폐포는 Cargo.lock과 각 매니페스트로 구한다.
루트 `lang/`(`tasty-i18n`)과 `tasty-ui-widgets`의 `LOGO_SVG`(`assets/icons/tasty-icon.svg`)도 이 근거의 예외다.
`build.rs`가 `rerun-if-changed` 없이 직접 읽는 파일과 크레이트 루트가 아닌 빌드 스크립트(매니페스트의 `build = "..."`)도 모으지 않는다.

Cargo.toml과 매니페스트 버전은 함께 맞추고 Cargo.lock도 갱신해 같은 커밋에 넣는다.
현재 설치본 반영 방법은 [플러그인 개발](plugin-development.md)에 있다.
같은 버전에서 내용이 달라 재동기화될 수 있다는 사실이 배포 버전 관리 의무를 없애지는 않는다.

남는 제한은 루트의 patch 선언이나 Cargo.lock만으로 바뀐 외부 의존 그래프,
그리고 Windows 셸의 경로 표기다. 현재 검사가 모든 의존 변화와 모든 셸을 보장한다고 쓰지 않는다.

## 배포물의 고지 파일

고지 세트는 `LICENSE`, `THIRD_PARTY_LICENSES.md`, `LICENSES/`의 모든 파일이다.
릴리스 때 생성하지 않고 저장소 파일을 복사한다. Rust 의존 목록 생성기만으로는 별도로
벤더링한 폰트·JS·CSS 자산을 찾을 수 없기 때문이다.
파일의 출처와 산출물별 위치는 [제3자 고지](../../THIRD_PARTY_LICENSES.md)가 관리한다.

macOS는 앱의 Resources에 codesign 전에 넣는다. DMG에서 앱을 설치한 뒤에도 남아야 한다.
ZIP은 실행 파일 옆, MSI는 설치 디렉터리에 두며 LICENSES 하위 경로를 유지한다.
MSI 동의 화면의 RTF는 전체 고지 세트를 대신하지 않는다.
셸과 PowerShell 스테이징은 숨김 항목까지 디렉터리를 읽고 `LICENSES/` 에 폴더·링크·점으로 시작하는 항목이 있으면 실패한다. 정적 WiX 목록은 빌드 전에 실제 파일과 비교한다.

확인은 패킹 전 트리와 최종 산출물을 구분한다. DMG는 읽기 전용 마운트,
ZIP은 압축 해제, MSI는 관리 설치 등으로 파일을 꺼내 저장소 사본과 바이트를 비교한다.
스크립트에 확인 코드가 있다는 것과 해당 플랫폼에서 실행해 통과했다는 것은 따로 보고한다.
다른 플랫폼에서도 스테이징은 구현하되 실제로 열어 보지 않았다면 미확인이라고 쓴다.

이 고지 세트가 모든 정적 링크 Rust 의존성의 고지를 완성하는 것은 아니다.
라이선스 허용 정책 검사와 배포물 고지 생성은 서로 다른 일이다.
새 자산에는 고지 파일·인벤토리·필요한 WiX 항목을 함께 갱신한다.
