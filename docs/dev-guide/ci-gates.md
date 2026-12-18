# CI · 훅 게이트 매트릭스 — 어떤 검사가 어디서 도는가

각 검증 명령을 어디서 실행하는지와 실행 결과를 확인하는 방법을 정리한다.
명령의 정책과 임계값은 표에서 연결한 가이드를 따른다.

CI 설정 설명은 작업 트리의 `.github/workflows/`를 기준으로 한다. 자동 트리거의 브랜치는 `develop`·`release`·`main` 셋이다([브랜치 전략](branching.md#ci)).
원격에 반영됐는지와 실제 실행 결과는
[원격 설정 확인](#트리거는-어느-ref-의-것인가--작업-트리와-원격이-갈린다)을 따른다.
선택 이유는 CI와 복잡도 검사에 있다.

DPI 수동 변환 검사는 `src/`와 `crates/`의 파일 수 하한을 각각 대조한다. 한 루트의 파일 증가로 다른 루트 전체의 누락을 가리지 못하며, 두 누락 방향을 합성 입력으로 검증한다.

구조 writer 검사의 터미널 삽입 탐지는 `engine.runtime.terminals.insert`와 좁은 인자로 받은 `terminals.insert`를 모두 센다. 수신자 이름에 따른 텍스트 검사이며 타입을 판별하는 검사는 아니다.

## 자동으로 도는 것

| 검사 | 명령 | 채널 | 트리거 | 등급 |
|---|---|---|---|---|
| 배포 후보 패키징 | macOS DMG · Windows x64 · Linux x64 | `build-check.yml` | release 브랜치 push 전부 및 수동 실행 | 태그 전 후보 검사 |
| 포맷 | `cargo fmt --check` (+ `crates/tasty-plugin-sdk-wasm/` 매니페스트) | `format-check.yml` (ubuntu-latest) | develop·release·main push · PR · 수동 | [실측] |
| SemVer 가드 | `cargo test --locked -p tasty-ipc --no-default-features --no-fail-fast --test api_baseline_0_7 --test cli_naming_count_drift` · `cargo test --locked -p tasty-doc-guards --no-fail-fast --test changelog_unreleased` | `test.yml` 의 `semver-guards` (Linux X64-check — [Linux 러너 배치](#linux-러너-배치)) | develop·release·main push · 수동 | [배선] |
| macOS 컴파일(debug·release) + 단위테스트 | `cargo check --workspace --locked` · `cargo test --workspace --lib --bins --locked --no-fail-fast` · `cargo check --workspace --release --locked`(스텝 `cargo check (release)`) · `cargo check --workspace --release --no-default-features --locked`(스텝 `cargo check (headless, release)`) — 두 release 스텝은 debug_assertions가 꺼진 macOS gui·headless 코드의 컴파일을 보고 `target/release`를 써서 다른 스텝의 `target/debug`와 분리된다, [배선] | `crossplatform-check-macos.yml` 의 `check-macos` (self-hosted macOS) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| Windows lint(gui·headless·release·headless release) + 단위테스트 **+ 지목 통합** | `cargo clippy --workspace --all-targets --locked -- -D warnings` · `cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings`(스텝 `cargo clippy (headless)` — Windows에서만 컴파일되는 headless 코드의 lint, [실측]) · `cargo clippy --workspace --all-targets --release --locked -- -D warnings`(스텝 `cargo clippy (release)` — debug_assertions가 꺼진 Windows gui 코드의 lint, `target/release`를 써서 다른 스텝의 `target/debug`와 분리된다, [실측]) · `cargo clippy --workspace --all-targets --no-default-features --release --locked -- -D warnings`(스텝 `cargo clippy (headless, release)` — debug_assertions가 꺼진 Windows headless 코드의 lint, [배선]) · `cargo test --workspace --exclude tasty-doc-guards --lib --bins --locked --no-fail-fast` · `cargo test -p tasty-shm -p tasty-doc-guards --locked --no-fail-fast` | `crossplatform-check.yml` (self-hosted Windows) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| headless 컴파일 · 갤러리를 제외한 전체 스위트 · lint(debug·release) | `cargo check --workspace --exclude tasty-gallery --no-default-features --locked` · `cargo test --workspace --exclude tasty-gallery --no-default-features --locked --no-fail-fast` · `cargo clippy --workspace --exclude tasty-gallery --all-targets --no-default-features --locked -- -D warnings` · `cargo clippy --workspace --exclude tasty-gallery --all-targets --no-default-features --release --locked -- -D warnings`(스텝 `cargo clippy (headless, release)` — debug_assertions가 꺼진 headless 코드의 lint, `target/release`를 써서 다른 스텝의 `target/debug`와 분리된다, [실측]) | `crossplatform-check.yml` 의 `check-headless` (Linux, `[X64-check]`) | develop·release·main push(문서 제외) · PR · 수동 | [배선] |
| Linux gui lint · 단위테스트 · 갤러리 · 관측용 E2E | `cargo clippy --workspace --all-targets --locked -- -D warnings`(스텝 `cargo clippy (linux, gui)` — 기본 feature, Linux에서만 컴파일되는 gui 코드의 lint) · `xvfb-run … cargo test --workspace --lib --bins --locked --no-fail-fast`(스텝 `cargo test (linux, gui, unit)` — 기본 feature, Xvfb 안에서 실행, 아래 [gui 단위 단계의 Xvfb](#gui-단위-단계의-xvfb)) · [갤러리 패키지 검사](#linux-갤러리-검사) · **관측(비차단)** `xvfb-run … cargo test --workspace --locked --no-fail-fast --test e2e_tests -- multi_window_owner_routing --exact`(스텝 `cargo test (linux, gui, e2e — 관측용)`, `continue-on-error: true` — 헤드리스 조합에서 컴파일하지 않는 이 시험을 돌리되 실패해도 잡을 차단하지 않는다) | `crossplatform-check.yml` 의 `check-linux-gui` (Linux, `[X64-check]`) | develop·release·main push(문서 제외) · PR · 수동 | [배선] |
| **not-debug(release) 컴파일 · gui** | `cargo check --workspace --release --locked` · `cargo clippy -p tasty-cell-renderer --features gpu --all-targets --release --locked -- -D warnings`(셀 렌더러 GPU 경로, [배선]) | `crossplatform-check.yml` 의 `check-release` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| Android 터미널 코어·attach 프로토콜 컴파일 | `cargo check -p tasty-terminal -p tasty-terminal-link -p tasty-attach-protocol --target aarch64-linux-android --locked` (x64 Linux 러너에서 교차 컴파일, NDK 없음, 링크·실행 없음, 세 크레이트만. `tasty-attach-protocol`은 [배선]) | `crossplatform-check.yml` 의 `check-android` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| 문서·순수 소스 가드 | `cargo test -p tasty-doc-guards --locked --no-fail-fast` | `doc-guards.yml` (ubuntu-latest) | develop·release·main push · PR · 수동 — **경로 필터 없음**([가드 검증](guard-verification.md)) | [실측] |
| 파일 SLOC | `bash scripts/check-file-size.sh` | `complexity-check.yml` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| 동결 총합 래칫 | `bash scripts/check-frozen-sum-ratchet.sh` | `complexity-check.yml` (Linux X64-check, 같은 잡) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| Intent 규율 (범위와 한계는 [Intent 규율 검사](#intent-규율-검사)) | `bash scripts/check-intent-discipline.sh` — **`mask-source` 판정기를 먼저 짓는다** | `script-gates.yml` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| 사유 없는 `#[allow]` (**상한 래칫**, 판정기 `mask-source` 선행) | `bash scripts/check-allow-reason.sh` | `script-gates.yml` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| 공용 순회를 안 거치는 직접 `read_dir` (**상한 래칫**, 판정기 `mask-source` 선행) | `bash scripts/check-shared-walk-ratchet.sh` | `script-gates.yml` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동 | [실측] |
| 구조 mutation 지표와 지정 실행 entry (**기준 파일 래칫**, 판정기 `strip-cfg-test`·`mask-source` 선행) | `bash scripts/check-core-writer-ratchet.sh` | `script-gates.yml` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동. 범위와 한계는 [구조 writer 래칫](#구조-writer-래칫) | [배선] |
| 셸 자산 정적 검사 | `bash scripts/check-shell-assets.sh` | `script-gates.yml` (Linux X64-check) | develop·release·main push(문서 제외) · PR · 수동. install-shellcheck.sh로 도구를 준비한다. 추적 셸 자산을 검사하며 staged 훅은 새 파일도 확인한다. warning 이상은 실패, 도구 부재는 rc 2다. | [배선] |
| plugin 버전 bump | `bash scripts/check-plugin-version-bump.sh --range <before> <after>` | `plugin-version-check.yml` (Linux X64-check) | develop·release·main push · PR · 수동. 매니페스트 id가 잠금 파일에 있는 공식 플러그인은 대상에서 뺀다. 문서는 제외하되 `src/`·`lang/`·`assets/` 아래 `.md`를 포함한다. path 의존성 변경도 검사하며 패턴 순서가 중요하다. 잡이 strip-cfg-test를 먼저 빌드하고 `cargo fetch --locked`로 모든 target의 의존을 받는다. staged 검사와 push 범위 검사는 구분한다([릴리스](release.md#플러그인-버전-비교)). `include_*!` 매크로와 크레이트 루트 `build.rs`의 `rerun-if-changed`로 읽는 입력이 비교 위치 밖에 있으면 문서 검사의 `plugin_build_inputs_are_judged`가 실패한다. 그 밖의 읽기와 링크 예외의 한계는 [릴리스](release.md#플러그인-버전-비교)에 있다. | [실측] |
| 공급망 | `cargo deny --workspace check`, `cargo deny --manifest-path crates/tasty-plugin-sdk-wasm/Cargo.toml check` | `supply-chain-check.yml` (Linux X64-check) | `--workspace`가 없으면 루트 패키지의 의존성만 보고 플러그인 전용 의존성을 놓친다. workspace에서 제외된 `tasty-plugin-sdk-wasm`은 자체 `Cargo.lock`을 쓰므로 `--workspace`에 잡히지 않아 `--manifest-path`로 따로 검사한다. 같은 잡의 두 번째 단계이며 작업 트리 준비가 성공했으면 앞 단계가 실패해도 실행한다([러너의 빌드 캐시](#러너의-빌드-캐시)). 루트 `deny.toml`을 함께 쓰므로 루트 그래프에만 있는 ignore 항목은 이 단계에서 `advisory-not-detected` 경고로 나오며 실패로 보지 않는다. develop·release·main push는 `Cargo.lock`·`deny.toml`, `crates/tasty-plugin-sdk-wasm/`의 `Cargo.toml`·`Cargo.lock`, 이 워크플로 파일 변경 시, 세 브랜치 대상 PR은 경로 필터 없이 실행한다. 매주 월 09:00 UTC와 수동 실행도 지원하며, 두 실행은 GitHub 기본 브랜치인 `develop`에서 돈다. 의존성 변경은 push에서, 새 외부 권고는 주기 실행에서 확인한다. 올릴 수 없는 공지의 예외는 `deny.toml` 주석에 공지별 근거와 재검토 조건을 적고, 라이선스는 전역 `allow` 대신 크레이트별 `exceptions`를 먼저 쓴다. | [실측] |

### 로컬에서 이 게이트들을 돌리기 전에 — **판정기부터**

`mask-source`를 쓰는 검사는 실행 전에 해당 바이너리를 빌드하고 내용 지문을 확인한다.
일반 `cargo build`만으로는 이 바이너리가 만들어지지 않는다.

```bash
cargo build -p tasty-doc-guards --bin mask-source
./target/debug/mask-source --check-fresh .
```

구조 writer 래칫은 test 전용 코드를 지우는 `strip-cfg-test`도 함께 사용한다.
`cargo build -p tasty-doc-guards --bin mask-source --bin strip-cfg-test`로 둘을 한 번에 빌드한다.

바이너리가 없거나 소스와 맞지 않으면 먼저 다시 빌드한다. 기본 상한 검사는 이때 rc 2로
측정을 거부한다. 다른 스크립트는 원문을 대신 셀 수 있으므로 오류·폴백 메시지를 읽는다.
원문은 문자열과 주석까지 세므로 그 결과로 상한이나 예외를 늘리지 않는다.
서로 다른 트리를 비교할 때도 양쪽 검사기가 각 트리의 소스와 맞는지 확인한다.

### 등급 — 이 표의 각 행이 무엇까지 말하는가

표의 등급은 현재 실행 상태와 구분한다. 자동으로 갱신되는 상태 표시가 아니다.

| 표시 | 뜻 |
|---|---|
| [배선] | 작업 트리의 워크플로에 해당 명령과 트리거가 설정되어 있음 |
| [실측] | 해당 잡 또는 단계가 과거에 통과한 기록이 있음 |

[실측]의 과거 근거는 2026-09-06 확인한 Test, Format, Complexity, Script Gates,
Plugin Version, Doc Guards와 공급망 검사다. 크로스플랫폼 네 잡은 같은 날 실행
`34062607769`에서 모두 success였다. 나중에 더한 `check-windows-arm64`(2026-11-30 제거)·`check-android` 잡은 2026-11-19~2026-11-22
develop push 30회(44436328087~44977329827)에서 모두 success였다. check-windows의 `cargo clippy (headless)`와
check-headless의 `cargo clippy (headless, release)` 스텝은 44975153363·44977329827에서 success였다.
check-windows의 `cargo clippy (release)` 스텝은 develop push 64회(45614745873~48207670328)에서 모두 success였다.
이 기록은 현재 커밋의 통과를 뜻하지 않는다.
현재 상태는 실행 이력에서 확인하고, 실행하지 못한 검사만 '미측정'으로 보고한다.
실패한 검사를 미측정으로 바꾸어 부르지 않는다.

```bash
gh run list --limit 10
gh run view <run-id> --json jobs
```

#### 실행 결과를 보는 단위

워크플로 결론만으로 전체 검증 결과를 판단하지 않는다. 잡과 단계까지 내려가 확인한다.

| 관측 | 보고할 내용 |
|---|---|
| 워크플로 성공, 검증 잡 skipped | 해당 잡은 실행되지 않았음 |
| 잡 실패, 뒤 검증 단계 skipped | 뒤 단계는 미측정이며 앞 단계 실패와 구분 |
| 검증 단계 실패, 잡 성공 | 실패가 `continue-on-error` 등으로 전체 결과에 반영되지 않았음 |

의도한 skip도 실행한 검사는 아니다. 대체 검증에는 대상 커밋과 결과를 적는다.
취소된 실행을 후속 push가 대신한다면 후속 실행의 실제 완료도 확인한다.
미측정이 이어진 기간을 보고하려면 아래 [미측정 구간의 길이](#미측정-구간의-길이--이-문서가-가진-적-없던-축)를 따른다.

검사 입력 범위도 함께 확인한다. 플러그인 버전의 staged 검사와 push 범위 검사는 대상이
다르므로 최종 통합 트리에서는 `--range <직전 push> HEAD`로 다시 검사한다.
설치한 pre-push의 B.9도 Git이 전달한 원격·로컬 SHA로 이 검사를 수행한다.
버전 선택과 여러 변경의 통합 방법은 [릴리스](release.md)를 따른다.
공식 플러그인이 공유 크레이트의 기준 커밋을 옮기면 [공식 플러그인의 CI](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/ci.md#plugin-version-check)가 이전 커밋과 새 커밋의 의존성과 외부 입력을 비교한다. 이 저장소의 B.9가 대상 0개로 끝나도 그 비교는 별도로 실행한다.

빌드 캐시처럼 로컬 환경에 따라 입력이 달라지는 검사는 검사한 대상 수를 남긴다.
CI에 해당 캐시가 없었다면 그 실행으로 캐시가 있는 환경까지 검증했다고 말할 수 없다.
같은 검사 결과가 머신마다 다를 때는 코드 변경에 원인을 돌리기 전에 입력 범위를 비교한다.
플랫폼별 문제는 해당 OS의 잡이나 문제 조건을 명시적으로 만든 테스트로 확인한다.
예를 들어 Linux 경로만 읽는 테스트로 Windows 경로 구분자 처리를 검증할 수 없다.

#### 사용자 문서에서 자동으로 대조하는 내용

| 내용 | 검사 |
|---|---|
| CLI 명령, CLI 예시 파싱, 릴리스 산출물 파일명, 설치 위치와 패키지 의존성, 훅 이벤트 이름, 설정 절 이름과 컨텍스트 메뉴 항목, 원격 포트 모드 값 | [tasty-page 레포의 checks](https://github.com/tasty-terminal/tasty-page/tree/develop/checks)(본체를 받는 ref는 그 레포 문서) |
| 릴리스 자산 목록(개발 가이드 표와 업로드 대상) | `crates/tasty-doc-guards/tests/release_assets_match_the_guide.rs` |

사용자 가이드는 tasty-page 레포에 있다. 가이드와 본체 소스의 대조는 그 레포의 CI가 실행하며
이 레포의 검사로는 확인하지 않는다. 대조 범위와 한계는 [그 레포의 checks](https://github.com/tasty-terminal/tasty-page/tree/develop/checks)에서 확인한다.

앱 문구(`lang/*.toml`)의 용어 일관성은 `one_concept_one_word_on_the_user_facing_surface.rs`처럼
사용자에게 보이는 문자열을 기준으로 검사할 수 있다.

자동 검사가 어려운 의미 판단과 분류·사유의 등록 여부도 구분한다.
`agent_facing_reads_of_active_state_are_classified.rs`는 관련 코드가 사유와 함께 분류됐는지
확인한다. 이것이 사유의 타당성까지 증명하지는 않는다.
가드가 있다는 사실만으로 보호 범위를 단정하지 말고 실제 조건식과 실패 메시지를 읽는다.

#### 공식 플러그인 잠금 파일

`official-plugins.lock.toml`의 완비·계약 호환·id 집합은 `crates/tasty-doc-guards/tests/official_plugins_lock.rs`가,
읽기 도구 `official-plugins`의 동작은 `official_plugins_bin.rs`가, `sign-bundle.sh --dir`의 계약은
`sign_bundle_dir_contract.rs`가 확인한다. 모두 문서 가드라 `doc-guards.yml`(경로 필터 없음)과 Windows 잡의
`-p tasty-doc-guards` 지목이 실행한다. 이 시험들은 네트워크를 쓰지 않는다. 실제 릴리스를 받아 해시를 대조하고
매니페스트를 읽는 `scripts/fetch-official-plugins.sh`는 아래 번들 플러그인 준비 단계가 실행한다. 계약 호환 가드가 버전 값만 비교한다는 한계는 [플러그인 패키징](plugin-packaging.md#계약-호환-가드)에 있다.

잠금과 계약 행의 사본 트리 대조(계약 (e)축)는 `official_plugins_lock`의 ignored 시험이라 위 일반 실행에서 빠진다. `scripts/release-epaint-check.sh`가 그 시험을 이름으로 골라 정확히 한 번 통과했는지 보고, `release.yml` `create-release`가 draft 생성 전에, `doc-guards.yml`의 `Release check` 스텝이 `release`·`main` push·그 두 가지를 향한 PR·그 두 ref의 수동 실행에서 부른다([플러그인 패키징](plugin-packaging.md#계약-호환-가드)).

#### 번들 플러그인 준비

번들 플러그인이 필요한 통합 시험(`tests/spawn_diag/mod.rs`의 `SUITES_THAT_CALL_BUNDLED_PLUGINS`)을 돌리는 잡은
시험 전에 `bash scripts/stage-dev-plugins.sh --profile debug`로 `target/debug/builtin-plugins/`를 준비한다.
`crossplatform-check.yml`의 `check-headless`와 `check-linux-gui`(관측용 GUI E2E 포함),
`test.yml`의 `test-linux-x64`(수동 실행)다. 공식 플러그인은 잠금 파일의 릴리스 산출물을 받는다. workspace에서 빌드하는 번들 플러그인은 없다.
`check-windows`·`check-macos`는 `--lib --bins`와 지목한 패키지만 돌려 번들이 필요 없으므로 이 단계가 없다.

- 픽스처 대조: `check-headless`는 `cargo test (headless)` 바로 뒤 `check official plugin fixtures` 단계(작업 트리 준비가 성공했으면 앞 단계가 실패해도 돈다)에서 `bash scripts/sync-official-plugin-fixtures.sh --check --shared-cache`를 실행한다. `stage official plugins` 단계가 받은 압축 파일을 전용 폴더로 복사해 다시 검증하고 풀어, 호스트 시험 픽스처가 잠금 산출물과 바이트로 같은지 본다. 다르면 단계가 실패한다. headless 시험 뒤에 두어 픽스처가 어긋난 변경에서도 호스트 시험 결과가 남는다([플러그인 패키징](plugin-packaging.md#호스트-시험-픽스처)).
- 네트워크: 이 단계는 GitHub 릴리스에서 산출물을 받는다. 받기나 SHA-256 대조가 실패하면 단계가 실패하고 잡이 실패한다.
- 캐시: `actions/cache`를 쓰지 않는다. 받은 압축 파일은 `target/official-plugins/<tag>/<platform>/`에 두고 해시가 맞으면 다시 받지 않는다. 러너가 `target`을 남긴 실행에서는 이 파일을 SHA-256 대조 뒤 재사용하고, `target`을 지운 실행에서는 다시 받는다. 받아 푼 `builtin-plugins`는 잡마다 새로 놓는다([러너의 빌드 캐시](#러너의-빌드-캐시)). 산출물은 8개 압축 파일이다.
- 계약 차이: 받은 산출물은 공식 플러그인 레포가 기준으로 삼은 tasty 커밋의 SDK·protocol로 빌드됐다. 이 레포가 그 뒤 계약을 바꿨다면 새 계약에 기대는 통합 시험은 받은 번들로 통과하지 않는다. 그런 시험은 공식 플러그인 레포가 새 계약으로 릴리스하고 잠금 파일을 갱신한 뒤에 켠다. 로컬에서는 `just build-plugins --from-checkout <체크아웃> --with-local-tasty`로 먼저 확인할 수 있다([build.md](build.md#plugin-빌드--스테이징)).

#### 간헐 실패를 조사할 때

시간·프로세스·외부 자원이 관련된 실패는 같은 커밋과 같은 명령으로 한 번 재실행해 비교한다.
두 실행의 성공 여부, 검사 대상 수, 소요시간, 실제 실패 메시지를 함께 남긴다.
재실행 통과는 간헐성이 있다는 증거이며 직전 변경이 원인이 아니라는 증명은 아니다.
다시 실패하면 반복 재시도로 통과를 고르지 말고 재현된 실패를 조사한다.
컴파일·포맷 오류나 정적 검사에서 코드로 원인이 드러나면 바로 수정한다.

실패한 파일을 직접 고치지 않았더라도 호출자·의존성·같은 프로세스의 다른 테스트가 영향을
줄 수 있다. 환경변수, 전역 락, 스레드, fd, 포트 같은 공유 자원도 조사한다.
시간 초과와 러너 부하를 구분하려면 전체 소요시간만 보지 말고 다른 테스트의 시간과 해당
테스트의 제한시간을 비교한다. 이 비교만으로 다른 가능한 원인을 모두 배제하지 않는다.

문서만 담은 push는 크로스플랫폼 잡의 경로 필터에서 제외될 수 있다.
문서와 소스만 읽는 가드는 별도의 `doc-guards.yml`이 실행한다. 순수 소스 가드는 `tasty-doc-guards`의 lib 시험으로, workspace의 GUI 단위 시험과 헤드리스 전체 시험에도 포함된다. 본체에 등록된 값이나 검증기가 필요한 가드는 `tasty`의 lib 시험으로 실행한다. 로컬에만 있는 커밋은 push 전까지
GitHub의 자동 검사를 받지 않는다. 특정 실행을 검증 근거로 들 때는 로그까지 확인한다.

Windows의 workspace 단위 시험은 `tasty-doc-guards`를 제외한다. 뒤의 패키지 전체 시험에서 소스
가드가 들어 있는 lib, bin, 통합 시험과 doctest를 실행한다. `tasty-shm`의 lib 시험은 workspace와
지목 실행의 Windows 의존성 feature 구성이 달라 양쪽에서 실행한다. 빌드 캐시 준비에 성공한
잡은 앞 단위 시험이나 디자인 정본 준비에 실패해도 지목 패키지의 시험 결과를 수집한다.

<a id="그런데-그-둘은-서로-다른-결함이-아니다--판정문이-같은-방향을-가리킨다"></a>
<a id="채널의-상태는-한-run-이-아니라-창으로-적는다--그리고-그-값은-안-낡는다"></a>
<a id="과거값-2026-09-06--2026-09-08--crossplatform-check-최근-25-run"></a>
<a id="방향은-실패문이-이미-답한다--자식이-안-죽는다"></a>
<a id="이-문서는-그것을-안-고친다--이유는-소유가-아니라-검증-채널이다"></a>
<a id="그-값이-커버리지-주장-하나에-붙는다"></a>
<a id="잡별로-갈라-세려면-run-마다"></a>
<a id="다섯째-갈래--그-회차에-워크플로가-아예-안-켜진-것"></a>
<a id="1-경로-필터가-없는-워크플로의-head_sha--main-push-전수"></a>
<a id="doc-guards--format-check--test-셋은-branches-main-만-걸려-있어-매-push-에-켜진다"></a>
<a id="2-그-sha-에서-실제로-켜진-워크플로"></a>
<a id="3-그-push-가-담은-것--앞-push-의-tip-부터-이-tip-까지"></a>
<a id="그-모형이-관측을-재현하는지-먼저-봐라--이것이-이-측정의-양성-대조다"></a>
<a id="안-켜진-횟수-과거값--2026-09-08--main-push-구간-59"></a>
<a id="물음은-필터가-옳은가-가-아니라-그-push-가-담은-것을-보는-채널이-하나라도-있는가"></a>
<a id="pages-만-구조상-가능하다--그리고-그-0-은-우연이-아니다"></a>
<a id="여섯째-갈래--같은-커밋이-두-번-돌아-다른-답을-낸-것-재실행"></a>
<a id="실측-2026-09-08--워크플로-셋--최근-40-실행--run-120"></a>
<a id="재실행은-ㄱ-층을-새로-만든다"></a>
<a id="run_attempt-를-그-판정에-쓰지-마라--안-돈-잡도-2-라고-답한다"></a>
<a id="시도-n-에-실제로-돈-잡--started_at-이-시도-n-1-의-것과-다른-잡"></a>
<a id="판정기를-안-짓는다--칸-ㄱ--되돌아올-조건은-값이다"></a>
<a id="재실행-결과와-실패-원인을-구분한다"></a>
<a id="실패-메시지에서-공통-조건을-확인한다"></a>
<a id="규율-넷째-덮인-필터--안-켜진-것이-안-본-것은-아니다"></a>
<a id="규율-재방송에는-처방을-안-건다--가르는-물음은-앞-스텝이-뒤-스텝의-전제인가"></a>
<a id="남은-자리-여섯을-전부-갈랐다--다섯은-좌변이-아니라-negative-control-이다"></a>
<a id="여섯째는-왜-지금-처방을-안-넣는가"></a>

### 실행 이력을 해석하는 기준

현재 커밋의 성공 여부와 반복되는 실패는 따로 확인한다. 이력을 비교할 때는 기간, 대상 커밋,
명령, 검사 수, 실제 실패 메시지를 기록한다. 다른 OS에서도 실패했다는 사실만으로 공통 코드가
원인이라고 단정하지 않는다. 같은 시간 제한에 걸린 실패도 자식 상태와 이벤트 기록을 대조한다.

워크플로가 시작되지 않은 경우, 잡이나 단계가 생략된 경우, 검사가 실패한 경우를 구분한다.
`continue-on-error`는 자기 단계의 실패를 허용할 뿐 앞 단계 실패 뒤 실행을 보장하지 않는다.
`if: !cancelled()`는 앞 단계 실패 뒤에도 실행하지만 취소된 실행까지 이어 가지는 않는다.

#### 뒤 단계 실행 조건을 바꿀 때

앞 단계가 뒤 검사의 필수 준비인지 먼저 확인한다. checkout이나 clippy 설치가 실패했다면
준비 없이 검사를 실행해도 같은 원인으로 실패한다. 줄바꿈 진단처럼 필수 준비가 아닌 단계는
실패해도 뒤 검사를 실행할 가치가 있다. 필요한 준비 단계도 함께 실행되도록 조건을 검토한다.
`SWALLOWABLE_STEPS`와 `PROTECTED_STEPS` 검사는 조건의 유무와 등록 수를 확인하며
GitHub 조건식의 의미나 단계 간 의존성을 증명하지 않는다.

헤드리스 check와 test처럼 같은 빌드 조합을 확인하는 단계에는 이력만 보고 조건을 추가하지
않는다. 새 단계가 앞에 생기면 필수 준비인지 다시 판단한다. macOS의 `fd budget`은 soft 상한이
4096보다 낮으면 실패하지만 테스트 실행 자체의 전제는 아니다. 이 실패로 유닛 검사가 생략되는
사례가 생기면 실행 조건을 재검토한다.

#### 경로 필터와 재실행

경로 필터가 있는 워크플로는 실행 목록만으로 누락을 셀 수 없다. 경로 필터가 없는 develop push
이력을 기준으로 각 push의 변경 경로와 실제 실행 목록을 비교한다. 같은 커밋을 `release`·`main`으로
fast-forward한 push는 같은 변경을 다시 도는 것이므로 develop push와 따로 세지 않는다. 과거 실행을 조사할 때는
`git show <sha>:.github/workflows/<이름>.yml`로 그 시점의 필터를 읽는다. 예측한 실행 목록과
실제 목록이 다르면 필터 문제로 결론 내리기 전에 조사 방법부터 확인한다.

필터가 검사 입력을 모두 포함하면 제외된 변경은 해당 검사를 바꾸지 않는다. 입력 중 일부가
빠지면 필터를 넓혀야 한다. 외부 보안 권고처럼 파일 변경 없이 달라지는 입력은 주기 실행으로
확인한다. 플러그인 버전 검사는 path 의존성과 `src/`·`lang/`·`assets/` 아래 Markdown도
검사하므로 단순히 모든 `.md`를 제외하면 안 된다.

홈페이지·사용자 가이드·디자인 정본의 빌드, 링크·대비 검사, 가이드와 본체의 대조, 배포는
[tasty-page](https://github.com/tasty-terminal/tasty-page) 레포의 워크플로(`pages.yml`·`checks.yml`·`design.yml`)가
실행한다. 범위와 트리거는 [그 레포의 워크플로](https://github.com/tasty-terminal/tasty-page/tree/develop/.github/workflows)와
[사이트 문서](https://github.com/tasty-terminal/tasty-page/blob/develop/docs/dev/site.md)에서 확인한다.

앱의 토큰·아이콘이 디자인 정본과 같은지는 `doc-guards.yml`이 확인한다. 이 워크플로는
`crates/tasty-design-tokens/dtcg/SOURCE`에 기록한 tasty-page 커밋을 받아 `TASTY_PAGE_DIR`로 넘기고,
`design_source_*` 시험이 그 트리와 앱을 비교한다. 경로 필터가 없으므로 SOURCE만 바꾼 push에서도 실행된다.
CI 통과는 앱이 기록한 커밋과 같다는 뜻이며, 디자인 정본인 tasty-page `develop`이 그 뒤에 바뀌었는지는 확인하지 않는다.

재실행 뒤 성공만 보고 앞선 실패를 지우지 않는다. `Re-run failed jobs`를 선택하면 실패한 잡과
그 잡에 의존하는 잡을 다시 실행하고, 그 밖의 잡은 이전 시도의 결과를 사용한다.
시도별 jobs 응답의 `run_attempt`만으로 실제 재실행을 판단하지 말고 `started_at`을 이전 시도와 비교한다.
[GitHub Actions 재실행 규칙](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs)

```bash
gh api "/repos/<owner>/<repo>/actions/runs/<run-id>/attempts/<n>/jobs" \
  --jq '.jobs[] | "\(.name)\t\(.conclusion)\t\(.started_at)"'
```

재실행 이력을 자동 집계하는 별도 도구는 두지 않는다. 최근 40회 실행에서 재실행한 run이
8개를 넘거나 결과가 바뀐 run이 3개를 넘으면 수동 확인 비용을 다시 검토한다.
서로 다른 커밋에서 간헐적으로 실패하는 시험은 이 집계로 확인할 수 없다.

#### Linux 러너 배치

GitHub Actions는 `runs-on`의 라벨을 모두 가진 러너에 잡을 준다. x86_64 Linux 러너 두 대가 `X64-check`를 공유한다. 한 대는 검사 전용이며 사용자 지정 라벨 `X64-check` 하나만 등록한다. 이렇게 하면 `self-hosted, Linux`를 쓰는 이전 릴리스 참조도 검사 전용 러너를 선택할 수 없다. 배포를 처리하는 러너는 기존 기본 라벨을 유지한다([릴리스 러너](release.md#러너)). 각 검사 잡은 배정된 러너의 로컬 `target`을 사용한다.

`crossplatform-check.yml`은 `check-headless`·`check-linux-gui`·`check-windows`를 처음부터 독립적으로 배정할 수 있다.
`check-release`와 `check-android`는 headless 잡이 끝나면 각각 배정할 수 있다. headless가 실패해도 두 잡을 실행하며,
워크플로가 취소되면 실행하지 않는다. 두 Linux 러너 가운데 한 대만 온라인이면 네 Linux 잡을 남은 러너가 처리할 수 있다.
별도 워크플로의 잡도 같은 러너를 사용하므로 실제 배정 순서와 대기 시간은 달라질 수 있다.
GitHub Actions에서 headless 잡을 재실행하면 두 보조 잡도 다시 실행한다.

| 라벨 | 잡 | 역할 |
|---|---|---|
| `[X64-check]` | crossplatform-check `check-headless`·`check-linux-gui`·`check-release`·`check-android`, test `semver-guards`·`test-linux-x64` | Linux x86_64 호스트에서 컴파일·시험한다. `check-android`는 모바일 타깃을 교차 검사한다. `check-release`는 release 프로필을 컴파일하며 패키징은 build-check와 release에서 한다. |
| `[X64-check]` | script-gates `script-gates`, complexity-check `check-file-size`, supply-chain-check `cargo-deny`, plugin-version-check `version-bump` | 소스·셸 자산 및 의존성·버전을 검사한다. |
| `[self-hosted, Linux, X64]` | release `create-release`·`publish-release`, build-check·release `build-linux-x64` | 릴리스 메타데이터를 처리하거나 x86_64 배포 패키지를 만든다. |
| `ubuntu-24.04-arm`(GitHub 호스트 러너) | release `build-linux-arm64` | aarch64 패키지를 만든다. 빌드 도구는 잡마다 준비한다([호스트 러너의 도구](release.md#호스트-러너의-도구)). |

- Linux 러너들은 파일시스템과 빌드 캐시를 각각 관리한다.
- tasty·plugins 러너가 함께 있는 머신은 러너 작업 훅의 잠금으로 동시에 한 잡만 실행한다. GitHub 호스트 러너의 `build-linux-arm64`는 이 잠금을 쓰지 않는다.
- 아래 시간 상한 표의 self-hosted arm64 값은 해당 잡이 예전에 `[self-hosted, Linux]`로 배정되던 때의 실측이다.

#### ARM64 잡은 릴리스에서만

Linux ARM64·Windows ARM64의 빌드·검사 잡은 `release.yml`에만 둔다. push·PR 워크플로와 수동 점검·릴리스 후보 패키징
워크플로(`build-check.yml` 등)에는 ARM64 잡을 두지 않고, x64 러너에서 ARM64 타깃을 지정하는 교차 검사(`--target aarch64-*`)도
두지 않는다. 그래서 ARM64에서만 깨지는 컴파일·패키징 회귀는 태그 release 실행(또는 release의 수동 실행)에서 처음 드러난다.
같은 이유로 태그 실행이 Build Check 패키지를 받아 올리는 것은 x64·macOS 세 잡뿐이고 두 ARM64 잡은 늘 빌드한다
([Build Check 패키지 재사용](release.md#build-check-패키지-재사용)).

- 예외: 모바일 타깃 검사(`check-android`의 `--target aarch64-linux-android`)와 macOS arm64 플랫폼 검사(`check-macos`,
  build-check의 `build-macos`)는 평상시 CI에 남긴다.
- release의 ARM64 잡: `build-linux-arm64`(GitHub 호스트 러너 `ubuntu-24.04-arm`), `build-windows-arm64`(전용 러너 `win-arm64`).
- 평상시 self-hosted Linux 검사는 x86_64 검사 러너가 공유하는 `X64-check` 라벨을 쓴다([Linux 러너 배치](#linux-러너-배치)).

#### 러너 비용

self-hosted 잡들은 러너를 공유하므로 실행 대기와 빌드 시간을 함께 본다.
일반 검사 잡은 러너의 `target/`을 남겨 쓰지만 그날 첫 잡, 디스크 여유가 부족한 잡, 패키징 잡은 처음부터 빌드한다([러너의 빌드 캐시](#러너의-빌드-캐시)).
그래서 잡 시간은 캐시 상태에 따라 갈리고, 로컬 증분 빌드 시간을 러너 비용으로 쓰지 않는다.
`target`을 지워도 `~/.cargo`의 레지스트리와 받은 소스는 남는다.
디스크 여유는 그 실행의 최고 사용량과 비교하고, 로그의 `df`·`du` 값에 측정 시점을 남긴다.

### 배포 후보 검사 범위

release 브랜치의 문서 변경과 역병합도 패키징한다. 직전 태그와 트리가 같아도 서명용 입력과 외부 산출물이 바뀔 수 있고, 마지막 push가 문서 변경이면 앞선 후보 검사가 취소될 수 있다. 따라서 경로만 보고 건너뛰지 않는다. 태그 push는 release.yml이 맡는다.

macOS와 Windows의 평상시 release 검사는 workspace 전체와 headless 조합을 유지한다. workspace 의존성의 feature가 합쳐지면 루트 패키지만 빌드할 때 나는 오류를 놓칠 수 있다. 실제 배포용 패키지와 feature 조합은 release 브랜치의 Build Check에서 패키징 스크립트로 검사한다. Linux·Windows ARM64 패키징은 release.yml에서만 실행한다.

### 잡 시간 상한

모든 잡은 `timeout-minutes`를 둔다. 없으면 멈춘 시험이 GitHub Actions 기본값 360분 동안
러너를 붙잡는다. 상한은 러너를 기다린 시간을 세지 않고 잡이 실행된 시간만 센다.

상한은 성공·실패로 끝난 실행 가운데 가장 긴 시간에 배수를 곱해 5분 단위로 올리고, 10분보다
작으면 10분으로 둔다. 배수는 3이다. 표본이 5회 미만이거나 같은 명령을 같은 러너(또는 같은
호스트의 다른 러너)에서 실행하는 다른 잡의 실측을 대신 쓰는 잡은 5다. 2026-11-22에 잰 실행은 checkout이 `target/`을 지운 뒤 처음부터
빌드했으므로 실측값에 콜드 빌드가 이미 들어 있다. 캐시를 지운 실행도 상한 안에 들어야 하므로, 다시 잴 때는
준비 스텝 로그가 `action=wipe` 또는 `action=none`인 실행만 표본으로 쓴다([러너의 빌드 캐시](#러너의-빌드-캐시)). 배수는 공유 러너의 부하 차이를 흡수한다.

- 실측: `gh run list --workflow=<파일>`로 실행을 고르고 `gh run view <run-id> --json jobs`의
  `startedAt`·`completedAt`으로 잡 시간을 잰다. 단계가 하나도 없는 취소 잡은 러너를 기다리다
  취소된 것이라 제외한다. 취소된 잡은 끝까지 실행되지 않았으므로 최대에 넣지 않는다.
  2026-11-22에 다시 잰 행은 run마다 최신 시도의 잡 결과를 하나씩 세고, 분은 소수 첫째 자리 아래를 버린다.
- 측정 범위(2026-11-22에 다시 잰 행):
  - crossplatform-check는 develop push 완료 run 최근 30회(44436328087~44977329827, 2026-11-19~2026-11-22),
    test는 같은 조건의 30회(44444702379~44977329851)다. crossplatform-check의 30회는 스텝 구성이 run마다 다르다.
    check-headless의 앞 20회에는 지금은 없는 WebView 레이아웃 관측 스텝이 있었고(최대 run 44488326649·44502227024 포함),
    `check official plugin fixtures`는 마지막 10회, `cargo clippy (linux, gui)`는 마지막 7회,
    `cargo clippy (headless, release)`와 check-windows의 `cargo clippy (headless)`는 마지막 2회에만 있다.
    check-windows의 `cargo clippy (release)`는 이 30회 뒤에 더해 표본에 없고, check-windows 행은 아래 2026-12-09 측정으로 다시 쟀다.
    잡 전체 시간을 그대로 쓴다.
  - 2026-12-16 재측정은 12월 10일에 추가한 release 단계가 모두 있는 실행에서 준비 로그가 `action=wipe`인 잡만 골랐다.
    check-macos 4회(49298719827·49328083376·49419559345·49437333757)의 release 검사는 78~80초, headless release 검사는 14~15초였다.
    check-windows 1회(49328083380)의 release lint는 187초, headless release lint는 85초였다. 두 잡 모두 표본이 5개 미만이므로 배수 5를 쓴다.
    build-check는 실행 49437343498의 처음부터 빌드한 세 잡을 썼다(macOS 1157초, Windows 2150초, Linux 1197초).
  - 이전 build-check 표본은 Windows 러너 배치 뒤의 수동 실행 2회(42752143294·42784461025, 2026-11-10)다.
    두 run 모두 같은 호스트의 두 Windows 빌드가 겹쳐 돌았다(42784461025에서 build-windows 28.7분은
    build-windows-arm64 36.3분 안에 들어간다).
  - release는 태그 실행 5회(36279099619~42742216381, v0.11.0~v0.14.0)다.
  - 이때의 build-check·release 패키징 수치는 그 뒤 바뀐 패키징 스크립트 이전 값이다. 표본 run 이후
    `scripts/build-windows.ps1`·`scripts/build-linux.sh`가 잠금 파일의 공식 플러그인 산출물 받기, PDB 동봉,
    RPM Requires 생성 방식 등으로 바뀌었다.
- 이전 측정 범위(2026-12-09 check-windows): `cargo clippy (release)`를 더한 뒤의 develop push 완료 run 64회
  (45614745873~48207670328, 2026-11-25~2026-12-09) 가운데 준비 스텝 로그가 `action=wipe`인 15회(성공 14, 실패 1)다.
  최대는 31.4분(46105621503)이고, 그 15회의 `cargo clippy (release)` 스텝은 2.5~3.3분이었다. 표본에서 뺀 `action=keep`
  49회는 잡 최대 20.8분(47085695909), 같은 스텝 0.0~2.7분이었다(2.7분은 `target/release`를 처음 만든 45614745873).
- 측정 범위(옛 값을 유지한 행): supply-chain-check는 2026-09-17~2026-10-08의 전체 실행, 나머지는
  2026-10-07~2026-10-08의 최근 30회다. 이 행들은 2026-11-22에 develop push 최근 10회로 다시 계산해도
  상한이 바뀌지 않아 표를 그대로 두었다.
- 대리:
  - release build-windows는 현재 배치에서 build-windows-arm64와 같은 호스트에서 겹쳐 돈다. 태그 실행 5회는 두 Windows
    빌드가 `tasty-win-runner` 한 러너에서 차례로 돈 옛 배치의 값(최대 25.9분)이라 쓰지 않는다. 태그 release의 현재
    배치에서 두 Windows 빌드가 겹칠 때의 시간은 미측정이고, 두 빌드가 겹쳐 돈 build-check의 실측(42752143294·
    42784461025 가운데 최대 29.9분)을 대리로 쓴다. 이 대리값에는 release의 자산 업로드와 측정 뒤 바뀐 패키징
    비용이 들어 있지 않다. 현재 배치에서 첫 태그 실행이 끝나면 자기 실측으로 바꾼다.
  - release build-windows-arm64는 현재 배치(전용 러너 `win-arm64`)의 태그 실행이 없어 같은 스크립트를 같은
    러너에서 실행하던 build-check build-windows-arm64(2026-11-30 제거)의 실측을 쓴다. 전용 러너로 옮기기 전 x64 러너에서 잰
    자기 실측(3회, 최대 25.8분)은 다른 배치의 값이라 쓰지 않는다. 이 대리값에는 release의 자산 업로드와
    측정 뒤 바뀐 패키징 비용이 들어 있지 않다. 현재 배치에서 첫 태그 실행이 끝나면 자기 실측으로 바꾼다.
  - test-linux-x64는 수동 실행 전용이고 수동 실행 기록이 없다. 이 행은 같은 명령을 실행하는 잡이라는 대리 조건의
    예외다. 같은 x64 러너에서 headless workspace 시험과 gui 단위 시험을 함께 실행한 check-headless의 잡 전체 시간을
    쓰며, 기본 feature 전체 시험을 실행하는 이 잡과 명령이 다르다. 대리값 36.9분을 잰 run 44488326649의
    분할 전 check-headless는 `cargo clippy (headless)`와 WebView 레이아웃 관측 스텝을 포함했다.
    처음 수동 실행되면 자기 실측으로 바꾼다.
- 2026-11-30 X64 고정 전 공유 라벨이던 잡([Linux 러너 배치](#linux-러너-배치))은 두 러너 가운데 긴 쪽을 실측 최대로 쓰고, 표가 잡마다 한
  행이므로 그 칸에 러너별 값을 함께 적는다(예: `36.9 (x64) / 35.0 (arm64)`). 한 러너에서만 돈 잡은 그 러너를 적는다.
  check-file-size·script-gates·cargo-deny·version-bump는 표의 기존 x64 값과 측정 범위를 유지한 행이다.
  2026-11-22 develop push 최근 10회에서는 두 러너 모두 표본이 있었고(x64/arm64 최대 32/24초, 38/36초, 30/34초,
  25/20초), 그 값으로 계산한 상한도 지금 값과 같다.

- Linux의 `check-headless`와 `check-linux-gui`는 분할 뒤 잡별 실행을 재기 전까지 통합 잡의 115분 상한을 사용한다.
  이전 30회 통합 잡의 최대는 x64 36.9분, arm64 35.0분이었다.

- release.yml의 macOS dist 상한은 기존 값을 유지한다. 아래 build-check의 macOS 실측은 배포 전 패키징 검사 시간이다.
- release `create-release`의 실측 최대 0.2분은 릴리스 검사 스텝(`scripts/release-epaint-check.sh`)을 넣기 전 값이다. 그 스텝의 러너 실측이 아직 없어, 빈 target 폴더로 같은 스크립트를 빌드 머신에서 돌린 시간 8초(2026-12-10, 1회)를 대리로 더한다. 더한 값 0.34분 × 3도 10분 아래라 상한은 그대로다. 첫 태그 실행이 끝나면 자기 실측으로 바꾼다.
- release의 `build-macos`·`build-windows`·`build-linux-x64`가 Build Check 패키지를 받아 올리는 경로([Build Check 패키지 재사용](release.md#build-check-패키지-재사용))의 잡 시간은 미측정이다. 받지 못하면 빌드하므로 상한은 빌드 경로의 값을 그대로 둔다. build-check 세 잡의 실측은 아티팩트 올리기 스텝을 넣기 전 값이다.
- release의 Linux ARM64 패키징 잡(`build-linux-arm64`, GitHub 호스트 러너 `ubuntu-24.04-arm`)은 그 러너의 release 실행이 아직 없어, 같은 스크립트·설치 스텝을 같은 러너 라벨에서 실행한 build-check 수동 실행 1회(46363813746, 2026-11-30, 시험 브랜치, 33.3분, 설치 스텝 포함)를 대리로 쓴다. 대리값에는 release의 자산 업로드가 들어 있지 않다. 첫 태그 실행이 끝나면 자기 실측으로 바꾼다.

| 워크플로 | 잡 | 성공 | 실패 | 실측 최대(분) | 배수 | timeout-minutes |
|---|---|---|---|---|---|---|
| build-check.yml | build-macos | 1 | 0 | 19.2 | 5 | 100 |
| build-check.yml | build-windows | 1 | 0 | 35.8 | 5 | 180 |
| build-check.yml | build-linux-x64 | 1 | 0 | 19.9 | 5 | 100 |
| complexity-check.yml | check-file-size | 24 | 0 | 0.3 | 3 | 10 |
| crossplatform-check-macos.yml | check-macos | 4 | 0 | 17.3 | 5 | 90 |
| crossplatform-check.yml | check-windows | 1 | 0 | 33.9 | 5 | 170 |
| crossplatform-check.yml | check-headless | 0 | 0 | 미측정(분할 뒤 실행) | 미측정 | 115 |
| crossplatform-check.yml | check-linux-gui | 0 | 0 | 미측정(분할 뒤 실행) | 미측정 | 115 |
| crossplatform-check.yml | check-release | 30 | 0 | 2.9 (x64) | 3 | 10 |
| crossplatform-check.yml | check-android | 30 | 0 | 1.7 (arm64) / 1.2 (x64) | 3 | 10 |
| doc-guards.yml | doc-guards | 29 | 0 | 1.8 | 3 | 10 |
| format-check.yml | fmt | 30 | 0 | 0.4 | 3 | 10 |
| plugin-version-check.yml | version-bump | 25 | 0 | 0.4 | 3 | 10 |
| release.yml | create-release | 5 | 0 | 0.2 (arm64) | 3 | 10 |
| release.yml | build-macos | 0 | 0 | 미측정(전용 러너에서 GH 잡 실행 0회) | 미측정(전용 러너에서 GH 잡 실행 0회) | 180 |
| release.yml | build-windows | 0 | 0 | 29.9 (build-check 대리) | 5 | 150 |
| release.yml | build-windows-arm64 | 0 | 0 | 36.3 (build-check 대리) | 5 | 185 |
| release.yml | build-linux-x64 | 5 | 0 | 18.1 | 3 | 55 |
| release.yml | build-linux-arm64 | 0 | 0 | 33.3 (build-check 대리) | 5 | 170 |
| release.yml | publish-release | 5 | 0 | 0.2 (arm64) | 3 | 10 |
| script-gates.yml | script-gates | 22 | 0 | 1.0 | 3 | 10 |
| supply-chain-check.yml | cargo-deny | 2 | 73 | 0.4 | 3 | 10 |
| test.yml | semver-guards | 29 | 1 | 5.6 (x64) / 4.8 (arm64) | 3 | 20 |
| test.yml | test-linux-x64 | 0 | 0 | 36.9 (check-headless x64 대리) | 5 | 185 |

잡을 추가하거나 단계를 늘려 실행 시간이 크게 바뀌면 같은 방법으로 다시 재고 표와 워크플로를
함께 고친다. 상한에 걸린 실행이 멈춤이 아니라 정상 실행이었다면 그 잡을 다시 잰다.
대리 실측을 쓰는 잡은 처음 실행된 뒤 자기 실측으로 바꾼다.
`crates/tasty-doc-guards/tests/ci_job_timeouts_match_the_guide.rs`가 모든 잡에 정수
`timeout-minutes`가 있는지와 이 표의 값이 워크플로와 같은지를 양방향으로 대조한다.
실측값과 배수의 계산은 검사하지 않는다.

### 연속 push와 실행 취소

워크플로마다 `concurrency` 그룹을 ref 단위로 두고 같은 ref의 새 실행이 들어오면 이전 실행을
취소한다. crossplatform-check만 다르다. `cancel-in-progress`가
`${{ github.event_name == 'pull_request' }}`라서 PR에서는 이전 실행을 취소하고, develop·release·main push와
수동 실행에서는 실행 중인 run을 끝까지 둔다.

- 이유: Windows·headless 잡은 18~37분 걸리고 develop push 간격은 그보다 짧은 경우가 많다.
  모두 취소하면 끝까지 가는 run이 거의 남지 않는다.
- 대기(GitHub Actions 문서 기준): 그룹마다 실행 중 run 하나와 대기 run 하나를 둔다. 새 push가 오면
  대기 run이 새 run으로 바뀌므로 대기열은 쌓이지 않는다. 그래서 끝난 run의 다음 실행은 그때의
  최신 커밋을 잰다. 결과는 최신 push보다 한두 커밋 늦을 수 있고, 그 사이 커밋은 따로 재지 않는다.
- 비용: develop push가 이어지는 동안 Windows·Linux 러너가 계속 이 그룹의 run을 실행한다.
  그룹은 ref마다 나뉘므로 같은 커밋을 `release`·`main`으로 fast-forward하면 그 커밋의 run이
  브랜치마다 한 번씩 더 돈다([브랜치 전략](branching.md#ci)).
- macOS 잡은 이 그룹에 없다. `crossplatform-check-macos.yml`이 같은 트리거로 따로 실행하고
  `cancel-in-progress: true`로 이전 run을 취소한다. macOS 러너가 offline이면 잡이 러너를 기다리며
  run이 끝나지 않는다. 같은 그룹에 두면 그 run이 그룹의 실행 자리를 차지해 이후 run이 모두
  대기하다 교체된다. 분리하면 Windows·Linux 잡은 macOS 러너 상태와 관계없이 끝까지 가고, macOS
  대기 run은 새 push가 취소하므로 쌓이지 않는다. 대신 macOS 잡도 실행 도중 다음 push에
  취소될 수 있다.
- build-check는 잡이 길지만 release push와 수동 실행에서만 돈다. release에 새 push가 오면 앞선 후보의 패키징은
  더 볼 필요가 없으므로 취소한다.
- 다른 워크플로는 잡이 몇 분 안에 끝나 실행 도중 취소되는 일이 드물어 그대로 취소한다.
  잡이 push 간격만큼 길어지면 같은 방식을 검토한다.

결과를 읽을 때 대기 중에 교체된 run은 실행되지 않은 것이다. 실행 중 취소와 구분하려면
[잡과 단계의 결과를 확인한다](#잡과-단계의-결과를-확인한다)를 따른다.

<a id="미측정-구간의-길이--이-문서가-가진-적-없던-축"></a>

### 성공 확인 사이의 간격

검사별 실행 여부와 성공 확인 사이의 간격을 구분한다. 마지막 성공 이후 실패한 검사가
실행됐다면 그 전체 기간을 미측정이라고 부르지 않는다. 단계별 시작·종료·생략 상태로
어떤 검사가 실행되지 않았는지 확인한다. 소요시간만으로 생략된 검사 목록을 추측하지 않는다.

```bash
gh run list --workflow=crossplatform-check.yml --limit 20 \
  --json databaseId,headSha,createdAt
gh run view <run-id> --json jobs
```

검사하는 OS·feature·플래그가 다른 실행으로 빈 기간을 채웠다고 보고하지 않는다.
뒤 커밋의 성공은 중간 커밋 각각의 성공을 소급해 증명하지 않는다.

### push 범위 안쪽의 커밋 — 어느 채널도 안 보고, **안 보기로 했다**

검증을 요구하는 커밋은 push 끝점과 작업을 병합한 끝점이다.
push 범위의 모든 중간 커밋을 다시 빌드하도록 요구하지 않는다.

| 검사 | 대상 |
|---|---|
| pre-commit | staged 트리(추가된 코드와 셸 자산) |
| pre-push B.9 | Git이 전달한 원격 tip과 로컬 tip의 차이 |
| pre-push B.4, B.6~B.8, B.10~B.19 | 훅이 실행되는 작업 트리. 원격 확장이 있으면 push할 커밋을 깨끗이 체크아웃한 트리([원격 확장 위임](git-hooks.md#원격-확장-위임)) |
| CI | push된 tip. 플러그인 버전 검사는 `before`와 tip의 차이 |

검사 결과에는 커밋과 미커밋 변경 유무를 함께 적는다.
이미 뒤 커밋에서 고친 중간 실패만을 없애려고 공유 이력을 다시 쓰지 않는다.
push하기 전 브랜치에서 리뷰·검사로 나온 고침은 원인 커밋에 합친다. 원인이 끝 커밋이면 `git commit --amend`, 중간 커밋이면 `git commit --fixup <원인 커밋>` 뒤 `git rebase -i --autosquash <기점>`으로 접는다. 고침 커밋을 위에 쌓지 않는다.
이미 push한 커밋은 다시 쓰지 않고 새 fix 커밋으로 고친다.
원인을 좁힐 때는 검증된 끝점을 비교하고, `git bisect`에서는 검증되지 않은 중간 커밋을
필요에 따라 skip한다. 중간 커밋이 항상 빌드된다고 가정하지 않는다.

<a id="러너는-작업-트리를-재사용한다--채널의-성질이지-그-잡의-상태가-아니다"></a>
<a id="10-self-hosted-linux-x64----2-self-hosted-linux----2-self-hosted-linux-arm64"></a>
<a id="3-self-hosted-windows-------3-self-hosted-macos"></a>
<a id="작업-트리가-커밋과-다른데-git-이-같다-고-말하는-상태"></a>
<a id="되돌리는-절차--함정이-둘이다"></a>
<a id="재현은-증상이-아니라-값이-맞아야-재현이다"></a>

### self-hosted 러너의 작업 트리

self-hosted 러너는 작업 디렉터리를 재사용한다. 잡 시작 때의 정리(checkout의 `git clean -ffdx` 또는
[러너의 빌드 캐시](#러너의-빌드-캐시)의 준비 스텝)는 미추적 파일을 지우지만, 줄바꿈 정책이 바뀌었다고 모든 추적 파일을 다시 쓰지는 않는다. 따라서
`.gitattributes`가 LF를 요구하고 `git status`가 깨끗해도 기존 CRLF 파일이 남을 수 있다.

```bash
git ls-files --eol
```

Windows 잡의 정규화 단계는 CRLF 파일을 먼저 지운 뒤 `git checkout --force -- .`로 다시
꺼내고 before/after를 기록한다. after가 0이 아니면 실패한다. 삭제 없이 checkout만 하거나
`checkout-index`로 파일만 갱신하면 내용 또는 인덱스의 stat 정보가 남을 수 있다.
이 절차는 CI의 정리된 체크아웃을 위한 것이며 미커밋 작업이 있는 개발 트리에 적용하지 않는다.

재현할 때도 인덱스가 CRLF 크기를 기록한 상태를 만들어야 한다. 파일에 CRLF만 넣으면
stat 차이로 Git이 다시 쓰므로 원래 문제와 다른 조건이 된다.

### 잡 임시 폴더

Linux 시험 잡(`test.yml`의 `semver-guards`·`test-linux-x64`, `crossplatform-check.yml`의 `check-headless`·
`check-linux-gui`)은 `Setup PATH` 단계에서 `TMPDIR`을 러너의 잡 임시 폴더(`RUNNER_TEMP`)로 정한다. self-hosted
러너는 머신을 이어 쓰므로, 강제 종료된 시험이나 `xvfb-run`(`mktemp -d -t`로 `TMPDIR`을 따른다)이 남긴 임시 항목이
공용 `/tmp`에 쌓이지 않고 러너가 잡마다 비우는 폴더에 남게 한다. `runner` 문맥은 잡 수준 `env`에서 쓸 수 없어
`GITHUB_ENV`로 이후 단계에 넘긴다. 시험은 `TMPDIR` 아래에 유닉스 소켓을 만들므로(경로 한도 108바이트) 러너를 옮기거나
작업 폴더를 바꾸면 `RUNNER_TEMP` 경로 길이를 확인한다.

### 러너의 빌드 캐시

self-hosted 러너에서 도는 일반 검사 잡은 이전 실행의 `target/`을 남겨 다시 쓴다. 해당 잡은
`actions/checkout`을 `clean: false`로 부르고 바로 다음 `prepare the working tree (build cache)`
스텝(id `prepare`)에서 `bash scripts/ci-prepare-workspace.sh`를 실행한다.

- 하는 일: 루트 `target`만 빼고 `git reset --hard`와 `git clean -ffdx`를 되살린다. `crates/` 아래에 무시
  파일만 남은 폴더도 여기서 지워진다. `target`을 남기면 그 안에서 Cargo가 관리하지 않는 상태(번들 폴더,
  스테이징 잠금과 임시 폴더, 시험 하네스의 번들 스냅숏, 픽스처 대조 폴더)를 지워 처음부터 빌드한 실행과
  같게 만든다. 받기 캐시 `target/official-plugins`는 해시 대조 뒤에만 쓰므로 남긴다. 프로필 폴더나
  교차 타깃 프로필 폴더가 심볼릭 링크면 링크 대상은 건드리지 않고 링크만 지운다.
- Windows: `check-windows`는 `pwsh` 스텝에서 `git` 옆의 Git Bash로 같은 스크립트를 부른다. `shell: bash`는 잡의
  PATH에서 bash를 찾으므로 WSL bash가 잡힐 수 있다.
- `target`을 지우는 때: 그 작업 트리에서 그날(러너 머신의 지역 날짜) 처음 도는 잡, 표지가 없을 때,
  빌드 캐시가 놓인 볼륨(`target`, 없으면 작업 트리)의 여유가 임계값 이하일 때다. 임계값은 150GB(10^9 바이트, `df -h`로는 약 140G)이고 러너 환경변수
  `TASTY_CI_CACHE_MIN_FREE_GB`로 머신마다 바꾼다. 삭제는 표지부터 지운 뒤 한다. 표지는 `target/.ci-cache-day`이고 정확한 판정은
  스크립트의 `decide` 함수와 `tests/ci_prepare_workspace_gate.rs`가 정본이다. 삭제가 실패하면 스텝이
  실패한다. `target` 본체 삭제가 실패했으면 표지는 이미 지워져 다음 잡이 다시 지운다. `target`이 작업
  트리와 다른 장치에 있거나 그 아래에 마운트 지점이 있으면 재귀 삭제가 다른 볼륨의 파일까지 지우므로, 표지와
  파일을 건드리기 전에 스텝을 실패시킨다. 마운트 지점은 `mount` 출력에서 읽고 형식은 OS별로 다르게 본다.
  Linux·Git Bash는 `<장치> on <경로> type <종류> (<옵션>)`이므로 ` type ` 앞까지를, macOS는 type 필드가 없는
  `<장치> on <경로> (<옵션>)`이므로 ` (` 앞까지를 경로로 읽는다. `target`이 심볼릭 링크면 작업 트리 밖을
  지울 수 있으므로 손대지 않고 스텝을 실패시키고, 링크인 표지는 표지로 인정하지 않는다. 종료 코드는
  스크립트 머리말에 있다.
- 잡이 없는 날에는 지우지 않는다. 다음 날 첫 잡이 지운다.
- 준비 실패 뒤: 앞 실패 뒤에도 돌 수 있는(`if`에 상태 함수 `success`·`failure`·`always`·`cancelled`가 대소문자와
  이름 뒤 공백에 상관없이 하나라도 들어간) 판정 스텝은 `steps.prepare.outcome == 'success'`를 최상위 `&&` 항으로
  조건에 둔다. `script-gates`의 판정기를 쓰는 스텝은
  판정기 빌드 스텝(id `judge`)의 성공도 같은 방식으로 조건에 둔다.
  - 준비 결과와 상관없이 도는 진단 스텝은 `crossplatform-check`에 네 개다. `check-windows`의
    `desktop session`, `check-headless`와 `check-linux-gui`의 `disk`가 하나씩, `check-linux-gui`의
    `xvfb`가 있다. 네 단계 모두 취소되지 않은 실행에서 동작하며 단계 실패를 허용한다.
  - 관측용 gui e2e 스텝(`cargo test (linux, gui, e2e — 관측용)`)은 `continue-on-error: true`지만 준비 성공을 조건으로 둔다.
- 배선 가드: `crates/tasty-doc-guards/tests/ci_build_cache_prepare_is_wired.rs`가 워크플로 글자로 확인한다.
  워크플로를 고치다 생기는 실수(조건 하나 빠뜨림, 준비 스텝 순서·조건 변경, 표기 변경)를 막는 것이 목적이다. 받는 표기를 좁게
  고정하고 그 밖은 실패로 보낸다. 일부러 꾸민 우회 표기를 모두 막는 것은 목적이 아니다.
  정리를 끈 checkout 바로 뒤의 준비 스텝, 준비 스텝의 꼴, 위 조건, 패키징 워크플로의 정리 유지를 본다.
  SemVer 잡에서는 checkout·준비·PATH 뒤에 두 검사가 순서대로 실행되는지와 CHANGELOG 단계의 실행 조건도 확인한다.
  정리를 끈 checkout에도 `if`·`continue-on-error`가 없어야 한다. 그 checkout만 건너뛰면 이전 작업 트리의 소스로 뒤 스텝이 돈다.
  준비 스텝은 키가 `name`·`id`·`shell`·`run`뿐이다(`if`·`continue-on-error` 없음). 꼴은 잡의 OS(`runs-on` 라벨)로 고른다.
  Linux(`X64-check` 포함)·macOS 잡은 `shell: bash`와 `run: bash scripts/ci-prepare-workspace.sh` 한 줄이다. Windows 잡은 `shell: pwsh`와
  Git Bash를 찾아 부르고 종료 코드를 넘기는 지금 블록이고, 블록 안의 `#` 줄까지 같아야 한다.
  그 밖의 표기는 파일:행과 함께 `지원하지 않는 표기`로 실패한다.
  - 구조: 최상위 줄은 모두 키다. 스텝은 6칸 `- `, 스텝 키는 8칸이다. 최상위·잡 키·스텝 키·checkout의 with 키에서 같은 키를 두 번 쓰지 않는다.
  - 판정에 쓰는 값(`uses`·`id`·`if`·`continue-on-error`·`with.clean`): 한 줄이다. 따옴표 없는 값, 작은따옴표 값,
    이스케이프 없는 큰따옴표 값만 받는다. 블록 스칼라, 여러 줄 값, 값 뒤 주석은 받지 않는다. `if`·`continue-on-error` 표기는
    모든 스텝에서 본다. `actions/checkout`은 소문자로만 쓴다.
  - `runs-on`: 모든 잡에서 본다. 한 줄 값, 흐름 목록 `[a, b]`, 블록 목록(`- a`)을 받고, 각 라벨은 위 값과 같은 꼴이다.
    식(`${{ }}`)과 매핑은 받지 않는다.
  - 조건 식: 준비 뒤의 상태 함수가 든 판정 스텝과 `script-gates`의 판정기 사용 스텝에서는 최상위 `&&` 항으로 나눠 본다.
    이 식에 대괄호(문자열 리터럴 안 포함)나 `&&`·`||`가 든 문자열 리터럴이 있으면 항을 믿을 수 없으므로 받지 않는다.
  - `continue-on-error: true` 예외: 준비 뒤 판정 스텝의 준비 조건 검사에서만 빠진다. 그래서 관측용 e2e의 준비 조건은
    고정하지 않는다. `script-gates`의 판정기 사용 스텝 검사는 `continue-on-error`와 상관없이 준비·판정기 성공 조건을 모두 요구한다.
- 로그 줄: 준비 스텝은 `[ci-cache] action=<wipe|keep|none> reason=<…>` 한 줄에 표지 값, 삭제 전후 여유(GB, 버림.
  삭제 뒤 값을 읽지 못하면 `unknown`), 임계값(GB), OS를 남긴다. `action=keep reason=cached`가 캐시를 쓴 실행이다. `action=none reason=target-absent`는
  `target`이 없던 실행이다. `clean: false`여도 checkout은 원격 URL이 다르거나 기존 저장소를 준비하지 못하면
  작업 폴더를 통째로 지우고(로그 `Deleting the contents of …`) 다시 받는다. 그때도 `Removing target/` 줄 없이
  `target-absent`로 시작한다.
- 처음부터 빌드하는 잡: `build-check.yml`(release push·수동 패키징)은 checkout에 `clean: true`를 적어 둔다. `release.yml`은
  기본값(`clean: true`)으로 패키징 전에 `target`을 지운다.

  태그 push의 `build-macos`·`build-windows`·`build-linux-x64`는
  같은 커밋의 Build Check 실행이 남긴 패키지가 있으면 빌드하지 않고 그 패키지를 올린다. 그 패키지도 처음부터 빌드한 것이다
  ([Build Check 패키지 재사용](release.md#build-check-패키지-재사용)). 패키징 스크립트가 이전 실행의 산출물을
  고를 수 있어서다(`scripts/build-linux.sh`의 `ls -t target/debian/…`, `scripts/build-windows.ps1`의 DLL 수집).
  Windows x64 패키징 두 잡은 `windows-package/`에 체크아웃한다. 빌드는 러너 임시 폴더의 새 Git worktree에서
  실행해 패키징 checkout의 Cargo 설정을 적용한다. 각 실행 시도는 별도 경로를 쓰고 자기 worktree를 정리한다.
  패키징 checkout이 비워져도 일반 검사의 루트
  `target/`과 일일 표지는 남는다. 다음 일반 검사의 준비 단계가 `windows-package/`를 다른 미추적 파일과 함께
  정리한다. 같은 작업 폴더를 공유하는 다른 패키징·릴리스 잡 뒤에는 일반 검사가 `no-marker`로 지우거나
  `target-absent`로 시작할 수 있다.
- 대상 밖: `doc-guards.yml`·`format-check.yml`은 GitHub 호스팅 러너라 작업 폴더가 남지 않는다.
- 동시 실행: 러너 하나는 한 번에 잡 하나만 돌고 작업 트리는 러너마다 따로다. 준비 스텝은 자기 작업 트리만
  다룬다. 같은 Windows 호스트의 두 러너도 작업 트리가 다르다.

### 트리거는 어느 ref 의 것인가 — 작업 트리와 원격이 갈린다

문서에서 설명한 설정과 GitHub가 실제 읽은 설정이 같은지 확인한다.
이벤트가 사용하는 원격 ref의 워크플로 파일 전체를 조회해 트리거와 명령을 함께 비교한다.
push 이벤트는 push한 브랜치(`develop`·`release`·`main`)의 파일을 읽는다. `schedule`과 수동 실행의
기본 ref는 GitHub 기본 브랜치인 `develop`이다. 갱신하지 않은 원격 추적 브랜치만으로 현재 원격 상태를
단정하지 않는다. 아래 `<브랜치>`는 이벤트가 쓴 브랜치다(보통 `develop`).

```bash
git fetch origin <브랜치>
git show origin/<브랜치>:.github/workflows/<이름>.yml
git diff origin/<브랜치> -- .github/workflows/<이름>.yml
gh run list --workflow=<이름>.yml --limit 20
```

새 워크플로는 처음 포함된 push에서도 실행될 수 있다. 다음 push까지 기다려야 한다고
가정하지 말고 실행 이력을 조회한다. 로컬·원격 차이는 push 때 바뀌므로 고정값으로
여러 문서에 복제하지 않는다. 오프라인 문서 검사에 네트워크 조회를 추가하거나 사람이
갱신해야 하는 원격 스냅샷을 두지는 않는다.

### 잡과 단계의 결과를 확인한다

실행됐다는 주장에는 해당 잡과 단계의 결과가 필요하다.
`gh run view <run-id> --json jobs`로 확인하고 실패 원인은 `--log-failed`로 읽는다.
수동 실행 명령이 있다는 것과 실제로 실행해 본 것은 다르다.
실행한 적이 없다면 소요시간과 러너의 디스플레이 등 실행 조건도 확인되지 않은 상태다.
조건에 따라 생략된 잡은 이름이 목록에 있어도 실행 횟수에 포함하지 않는다.

지속되는 실패를 방치하면 새 실패를 구분하기 어려워진다. 앞 단계 실패로 뒤 단계가
생략됐다면 두 결과를 따로 보고한다. 구체적인 분류는 위 '실행 결과를 보는 단위'를 따른다.
검사가 주장한 사실을 실제로 확인하는지는 워크플로 설정만으로 알 수 없다.
검사 자체의 변이 검증은 [문서 작성 규칙](../documentation-model.md#6-작성-규칙-요약)을 따른다.

### 규약 — 채널 주장은 **작업 트리 기준**으로 쓰고, ③층은 여기서만 말한다

#### CI 설명을 작성하고 결과를 확인하는 기준

문서의 CI 설명은 작업 트리의 `.github/workflows/`에 선언된 내용을 기준으로 한다.
실제로 실행됐다는 주장을 하려면 원격 ref와 실행 시각 또는 조회 명령도 남긴다.
다음 항목을 구분한다.

1. 명령이 해당 테스트 타깃과 빌드 조합을 실행하는가.
2. 변경 경로와 이벤트가 워크플로 트리거에 포함되는가.
3. 그 설정이 GitHub가 읽는 원격 ref에 반영됐는가.
4. 해당 잡과 테스트 단계가 실행됐으며 결과를 확인했는가.

다른 문서에서 로컬·원격의 차이를 설명할 때는 이 절을 가리킨다.
원격 실행 사실을 별도로 기록한다면 그 문장에도 관측 시점이나 조회 방법을 적는다.

<a id="반대-방향--배선돼-있는데-아무-문서도-안-적은-채널"></a>
<a id="안-돈다-를-쓰기-전에-두-가지를-갈라라"></a>
<a id="소스-스캔-가드는-지금-어디서-도는가-인구조사"></a>
<a id="모수필터-뒤까지-포함한-순수-스캔-가드-전체"></a>
<a id="첫-행필터-없는-채널을-가진-것"></a>
<a id="순수-소스-스캔-가드-세기--통합-타깃-중-레포-파일을-읽고-프로세스는-안-띄우는-것"></a>

### 자동 검사 설명의 범위

모든 자동 잡을 이 표에 복제하도록 강제하지 않는다. release의 배포 잡은 산출물
배포 절차이며 [릴리스](release.md)에서 설명한다.

컴파일, 실행, 실패 차단은 별개다. clippy `--all-targets`는 통합 타깃을 컴파일하지만
시험을 실행하지 않는다. 헤드리스 전체 스위트는 통합 타깃을 실행하고, 기본 feature의
`--lib --bins`는 통합 타깃을 실행하지 않는다. 타입 검사·deny lint·로컬 훅도 각자의 범위에서
규칙을 검사하므로 워크플로가 없다는 이유만으로 검증 수단이 없다고 쓰지 않는다.
파일 SLOC 검사의 종료코드는 0(통과), 1(위반), 2(측정 실패)다. 검사 도구 오류나 빈 결과를
위반 없음으로 취급해서는 안 된다.

### 소스 스캔 가드의 실행 경로

런타임에 저장소 파일을 읽는 가드는 컴파일만으로 검사 결과를 얻을 수 없다.
`filtered_guards_are_not_totally_blind.rs`는 워크플로의 경로 필터와 가드 입력을 대조한다.
입력이 전부 제외되면 실패하고, 일부만 제외되는 가드는 `PARTIALLY_FILTERED`에서
사유와 함께 관리한다. 문서를 읽으며 제품 크레이트를 링크하는 예외는 `DEP_BEARING`에
등록하며 새 누락과 불필요해진 등록을 양쪽으로 확인한다.

`cli_method_table_parity`는 문서와 CLI 코드를 함께 읽는 부분 제외 사례다. 현재는 제품의
`METHOD_TABLE`·`DEBUG_METHODS`를 사용하므로 단순 파일 이동으로 의존성 없는 문서 가드가
되지 않는다. 입력이 모두 필터 밖으로 바뀌면 분리하거나 텍스트 판독으로 옮길지 재검토한다.
`changelog_unreleased`는 문서 가드 전체 실행에 포함되며 `semver-guards`도
`-p tasty-doc-guards --test changelog_unreleased`로 실행한다.

필터 없는 실행 경로가 유지되는지는 `filter_free_channel_still_exists.rs`가 별도로 검사한다.
특정 디렉터리에 있다는 이유로 면제하지 않고, 워크플로에서 타깃·패키지·전체 실행을 읽는다.
태그 전용 push와 수동 전용 잡을 매 브랜치 push 검사로 세지 않는다. 공용 판독 결과는 다음으로
확인한다. 실행 전 `resolve_judge`와 `--check-fresh`의 최신성 검사를 따른다.

```bash
cargo build -p tasty-doc-guards --bin workflow-channels
./target/debug/workflow-channels .
```

공용 바이너리와 라이브러리의 결과 일치는 사본 간 차이를 검사할 뿐 둘의 정확성까지
증명하지 않는다. 파서 회귀와 실제 검사 범위는 별도 합성 입력·변이로 확인한다.
문자열로 `Command::new` 등을 찾는 스캔 분류는 해당 문자열을 예시로 가진 가드를 제외할 수
있으므로 그 결과를 저장소의 정확한 가드 총수로 쓰지 않는다.

헤드리스 테스트 스텝은 `--skip`을 쓰지 않는다. 창이 필요한 시험은 `#[cfg(feature = "gui")]`로
그 조합에서 컴파일하지 않는다([유닛 테스트 격리 — 사용자 환경을 읽지 않는다](unit-test-isolation.md)).
`headless_skip_names_are_exact.rs`는 워크플로의 헤드리스 스텝에서 skip이 0건인지 확인하고,
합성 스텝으로 판독기가 skip을 여전히 읽는지도 확인한다. skip이 다시 생기면 각 이름이
테스트 하나와만 일치하는지도 검사한다. 상세 계수 방식과 한계는 그 가드의 모듈 설명을 따른다.

## 테스트는 **어디 있느냐**로 채널이 갈린다

위 표에서 가장 자주 오해되는 줄이다. 자동 잡이 돌리는 테스트 명령은 **조합마다 다르다** —
기본 조합은 단위 타깃이나 통합 타깃을 지목한다. 헤드리스 조합은 갤러리를 제외한
워크스페이스의 전체 스위트를 실행하고, [갤러리](#linux-갤러리-검사)는 별도 단계에서 실행한다. 그래서 **같은 주제의 두 가드라도 파일이 어디 있느냐에 따라,
그리고 같은 파일이라도 조합에 따라 채널이 갈린다.**

| 테스트가 어디 있나 | 자동 **실행** | 자동 **컴파일** | 실례 |
|---|---|---|---|
| lib 유닛 테스트 (`src/`·`crates/*/src/` 안의 `#[cfg(test)] mod tests`) | **있다** — 두 조합 모두가 유닛 타깃을 포함한다. 기본 조합은 `crossplatform-check`·`crossplatform-check-macos` 의 **세 잡 모두**가 `--lib --bins` 로 돌린다(`check-macos` · `check-windows` · `check-linux-gui` 의 `cargo test (linux, gui, unit)` 스텝), 헤드리스 조합은 `check-headless` 의 전체 스위트가 담는다. 한때 조합 격자에 빈 칸(Linux + gui + debug)이 있었고 지금은 그 gui 스텝이 채운다 — 아래 절 | 있다 | `ui_font_size_tokens_are_integers_at_every_zoom` |
| 통합 테스트 (`tests/*.rs`) | **루트에는 헤드리스 조합만 있다** — `check-headless` 가 갤러리를 제외한 전체 스위트를 돌린다(gui feature 로 묶여 이 조합에서 컴파일하지 않는 `multi_window_owner_routing` 은 `check-linux-gui`의 관측용 gui/Xvfb 스텝이 돌리지만 `continue-on-error` 라 **차단하지 않는다**). **루트 기본 조합에는 없다** — 그 조합의 세 잡은 `--lib --bins` 이고(크레이트의 별도 단계는 Windows의 `-p tasty-shm -p tasty-doc-guards`와 [Linux 갤러리 검사](#linux-갤러리-검사)에 있다) `test.yml` 의 전체 스위트는 `workflow_dispatch` 전용 그리고 `check-headless` 는 `paths-ignore: docs/** · **/*.md` 뒤에 있어 **문서만 바뀐 push 에서는 이 칸이 통째로 비는 것**에 유의한다 | **있다** — clippy `--all-targets` 가 타깃으로 잡는다(Windows gui·Windows headless·Windows release·Linux headless·Linux gui·Linux headless release workspace clippy 스텝. gui feature로 묶인 통합 타깃은 Windows gui·Windows release·Linux gui 스텝이 컴파일한다. Windows release·Linux headless release는 `#![cfg(debug_assertions)]` 통합 타깃을 선택하지만 그 본문은 제외된다) | `tests/i18n_key_parity.rs` |
| 문서 가드 통합 테스트 (`crates/tasty-doc-guards/tests/*.rs`) | **있다 — 두 조합과 무관하게** `doc-guards.yml` 이 `-p tasty-doc-guards` 로 돌리고, **Windows 잡도 같은 지목으로 돌린다**(그쪽은 OS 축을 연다). 이 잡에는 경로 필터가 없어 문서만 바뀐 push에서도 실행한다([가드 검증](guard-verification.md)). `check-headless` 의 전체 스위트에서도 함께 돈다 | 있다 | `crates/tasty-doc-guards/tests/no_checkbox_in_docs.rs` |
| SemVer 가드 3종 | **있다** — `semver-guards`가 두 패키지에서 `--test`로 이름을 지목한다 (develop·release·main push · 수동) | 있다 | `tasty-ipc`의 `api_baseline_0_7` · `cli_naming_count_drift`, `tasty-doc-guards`의 `changelog_unreleased` |
| 포맷 | **있다** — `format-check.yml` (develop·release·main push · PR) + pre-push B.19 | — | `cargo fmt --check` |

구조 저널 관련 시험도 위 표의 줄을 그대로 따른다. `tasty-core`·`tasty-event-store` 크레이트 안의 유닛 시험과
본 바이너리의 `src/runtime/`·layout importer 유닛 시험은 lib 유닛 줄이라 기본 조합의 세 잡과 헤드리스 전체 스위트에서 돈다.
실제 프로세스를 강제 종료하는 `crates/tasty-event-store/tests/crash.rs`와 잠금 상속을 확인하는
`crates/tasty-event-store/tests/lock_inheritance.rs`는 통합 테스트라 자동 잡 중에서는 `check-headless` 잡에서만 돈다.
뒤의 것은 `#![cfg(unix)]`라 Windows에서는 시험이 비어 있다.

<a id="처방을-낼-때는-그-처방을-재는-채널의-이름을-함께-적는다"></a>
<a id="새-파일을-만들었으면-그-파일이-사는-패키지-밖도-돌려라"></a>
<a id="같은-파일이라도-컴파일-채널과-실행-채널이-다르다--결론에-둘을-갈라-적는다"></a>
<a id="macos-유닛-테스트의-비용은-이-잡의-시간이-아니다"></a>
<a id="회차-하나의-잡별-시간--최댓값이-임계경로다"></a>
<a id="한-잡-안의-스텝별-시간"></a>
<a id="macos-잡의-fd-예산--여유가-남아-있는지-단정한다"></a>
<a id="측정값-2026-09-06--run-33994212447--commit-5d00e2641"></a>
<a id="다시-재는-법"></a>
<a id="러너-쪽-상한--잡-로그에서"></a>
<a id="우리-쪽-최고-fd--테스트-바이너리를-직접-띄우고-proc-를-표본한다"></a>
<a id="그-경로를-백그라운드로-띄우고-도는-동안-ls-procpidfd--wc--l-의-최댓값을-잡는다"></a>
<a id="안-쟀다--macos-쪽-최고-fd-그리고-재려면-무엇이-필요한가"></a>
<a id="조합-격자의-빈-칸--linux--gui--debug-지금은-채워져-있다"></a>
<a id="크로스-빌드-없이-재는-길--windows-잡의-로그에-물어본다"></a>
<a id="tmpguitxt위에서-만든-gui-게이트-본체-유닛와-차집합"></a>
<a id="헤드리스-커버리지-는-두-가지를-섞어-부른다"></a>
<a id="헤드리스-고유--자기-바이너리를-띄우는-타깃-공용-하네스가-대신-띄우는-경우가-있어"></a>
<a id="cargo_bin_exe-만-보면-놓친다testscommonmodrs-가-spawn_diag-로-띄운다"></a>
<a id="그-잡이-실제로-무엇을-돌렸나--잡-로그가-정본이다"></a>
<a id="조합에서-사라지는-이유는-대개-파일-위치다-실측"></a>
<a id="조건부-allow-도-조합별로-린트-채널을-지운다"></a>
<a id="사람이-돌리는-것-자동-채널-없음"></a>

### 플랫폼과 빌드 조합을 함께 확인한다

Windows 경로 구분자 문제를 Linux 실행만으로 확인했다고 보고하지 않는다.
`source_text::repo_relative`의 실제 구분자 처리는 Windows 실행에서 확인하고,
`crates/tasty-doc-guards/src/source_guards/repo_relative_paths.rs`는 공용 정규화 사용 여부를 소스로 검사한다.
두 검사는 다른 사실을 확인한다. `str::lines()`는 후행 CR을 제거하지만 `split('\n')`은
그렇지 않으므로 여러 줄 문자열 비교도 플랫폼별로 확인한다.

문서 가드의 Windows 컴파일은 clippy `--all-targets`, 실행은 Windows 잡의
`cargo test -p tasty-shm -p tasty-doc-guards`가 담당한다. 로컬 크로스 체크는 다음과 같다.
타깃 표준 라이브러리나 C 툴체인이 없어 멈춘 결과를 제품 소스 오류로 보고하지 않는다.

```bash
cargo check -p tasty-doc-guards --all-targets --target x86_64-pc-windows-msvc
```

파일을 추가하거나 옮기면 해당 패키지 밖의 가드도 찾는다.
크레이트의 src/tests 변경은 해당 크레이트와 루트 `tasty --lib` 검사를,
루트 src/tests 변경은 루트 lib와 `tasty-doc-guards` 검사를 확인한다.
`.githooks/pre-commit` W.2의 새 파일 안내와 아래 변경 영향 조사 절을 따른다.

### macOS 유닛 검사 비용과 fd 한도

잡의 실행 시간과 워크플로 완료 지연은 다르다. 병렬 잡은 시작 시각·대기·의존 관계를 포함해
완료 시각을 비교한다. macOS 잡이 가장 늦지 않더라도 러너 점유 비용은 남는다.
같은 ref의 연속 push는 취소 설정([연속 push와 실행 취소](#연속-push와-실행-취소))을 적용받지만 다른 ref의 실행은 공유 러너에 대기할 수 있다.
새 실행을 만들기 전에 기존 jobs와 steps 로그로 시간을 확인한다.

`fd budget`은 soft 상한이 4096 미만이면 실패하며 상한을 변경하지는 않는다.
실제 PTY와 자식 셸을 띄우는 시험(저널·PTY 하네스)의 fd 수요는 별도로 확인해야 한다. 공유 픽스처 `test_state()`는 PTY를 열지 않는다([유닛 테스트 격리](unit-test-isolation.md) §8).
2026-09-06 run 33994212447에서 macOS soft 상한은 10240이었다.

Linux 루트 lib 시험(`cargo test -p tasty --lib`, 기본 feature, 기본 병렬도 16)의 최고 fd는
2026-11-22 측정 머신(x86_64 Ubuntu, 커밋 7af61292d2, soft 8192)에서 다음과 같았다.
무부하는 50ms 표본 20회에서 151~314, 5ms 표본 3회에서 224~840이었다.
CPU를 모두 쓰는 바쁜 루프 16개를 함께 돌리면 50ms 표본 20회에서 1258~1618, 5ms 표본 11회에서 1376~1629였다.
soft 8192에서 돌린 54회 모두 통과했고 `os error 24`는 없었다. 같은 부하에서 soft를 1024로 낮추면 3회 모두 EMFILE로 실패했다.
부하 최고 시점의 fd는 매번 pipe·socket·`/dev/null` 세 종류가 대부분이었고 그 비율은 대략 4:2:1이었다
(예: 1506개 중 pipe 854·socket 431·`/dev/null` 214, 나머지 7개는 파일·eventpoll·eventfd).
스레드 이름은 부하 3회에서만 집계했다. 최고 시점 스레드 243·232·223개 중 221·211·198개가
`intent::headless` 시험의 이름을 물려받은 스레드였다.

해석은 다음과 같다. 이 시험 두 개(`src/intent/headless.rs`의 `repeated_hook_fires_leave_the_host_event_queue_bounded`, `without_a_drain_the_host_event_queue_grows_with_every_fire`)는 셸 명령 훅을 반복해 발화시키며, 확인하는 것은 발화이고 셸 실행이 아니다. 정확한 조건은 시험 본문에 있다. 측정 커밋 7af61292d2에서는 발화마다 셸 실행을 시도했다. 그 커밋의 셸 명령 훅(`hook_runtime::trigger`의 인라인 셸과
셸 명령 핸들러)은 실행마다 이름 없는 스레드에서 `Command::output()`을 불렀다. IPC 시퀀스 핸들러는 이 경로를 타지 않는다.
지금은 셸 명령 훅이 동시 32개로 제한된 공유 실행기에서 stdio를 null로 두고 실행하고, 실행기가 포화면 발화해도 실행하지 않는다([훅](../features/hooks/index.md#셸-명령-실행-상한)). 위 수치는 그 전 경로의 측정이다.
최고 시점 구성은 `output()`의 spawn 준비 단계 fd(stdout·stderr pipe 4개, exec 통지 socket 2개, stdin `/dev/null` 1개)와 부합한다.
부하에서 최고 표본이 커진 것은 그 준비 단계에 머무는 spawn이 많이 겹쳤기 때문으로 보이지만, spawn별 fd 수명은 재지 않았다.
같은 날 Linux CI 잡(`tasty-gx10-arm64`·`tasty-server-x64` 러너) 안의 루트 시험 프로세스는 soft·hard 모두 524288이었다.
Linux 잡에는 macOS의 `fd budget` 같은 점검 단계가 없다.

이 값들은 표본의 최고값이라 하한으로 읽는다. 서로 다른 OS의 측정이라 macOS의 실제 여유를 증명하지 않는다.
CI가 실행하는 headless·gui 워크스페이스 시험 전체의 최고 fd도 아니다.
병렬도를 바꿔 잰 값이 없으므로 병렬도를 줄이면 fd가 줄어든다고 가정하지 않는다.

한도 검사 실패 시 하한부터 낮추지 않는다. 해당 러너에서 실제 최고 fd와 수명을 측정한다.
Linux는 직접 실행한 테스트 PID의 `/proc/<pid>/fd`, macOS는 `lsof -p <pid>` 등을 이용하되
표본이 짧게 열린 fd를 놓칠 수 있음을 기록한다. OS·커밋·병렬도·측정 시점을 함께 남긴다.

### OS·feature·profile별 실행 범위

| 조합 | debug | release |
|---|---|---|
| macOS + gui | check-macos: 컴파일·유닛 | check-macos의 `cargo check (release)` 단계: 컴파일 |
| macOS + headless | — | check-macos의 `cargo check (headless, release)` 단계: 컴파일 |
| Windows + gui | check-windows: 컴파일·lint(`-D warnings`)·유닛·지목 통합 | check-windows의 release lint 단계(`-D warnings`) |
| Windows + headless | check-windows의 headless lint 단계(`-D warnings`) | check-windows의 headless release lint 단계(`-D warnings`) |
| Linux + headless | check-headless: 컴파일·lint(`-D warnings`)·전체 스위트, workspace 선택에서 `tasty-gallery` 제외 | check-headless의 release lint 단계(`-D warnings`, 갤러리 제외) |
| Linux + gui | check-linux-gui의 gui lint 단계(`-D warnings`)·gui 유닛 단계(셀 렌더러 GPU 시험 포함)·관측용 E2E 및 [갤러리 패키지 검사](#linux-갤러리-검사) | check-release: 컴파일·셀 렌더러 GPU lint(`-D warnings`) 및 check-linux-gui의 갤러리 패키지 lint |

잡 성공만으로 표의 모든 단계를 실행했다고 판단하지 않는다. 단계별 conclusion을 읽는다.
GUI feature 또는 OS 전용 모듈 안의 테스트는 다른 조합에서 컴파일 대상에서 사라질 수 있다.
파일 자체에 cfg가 없어도 부모 모듈의 cfg, `#[path]`, cfg_attr, 매크로가 영향을 준다.
파일 이동이나 생성 시에도 노출 조합을 확인한다. 가드 자신이 cfg로 제외되면 런타임 스캔도
실행되지 않는다.

조합을 비교할 때 `cargo test ... -- --list`의 패키지·타깃·전체 테스트 이름을 보존한다.
다른 모듈의 동명 테스트를 합치지 않는다. 크로스 빌드 산출물의 문자열은 실행 증거가 아니며,
ASCII 중심 `strings`는 한글 이름을 놓친다. 로그에서 ignored와 실제 실행도 구분한다.

헤드리스 제품을 띄우는 E2E는 run_headless와 그 아래 IPC·PTY 경로를 검사한다.
단지 통합 타깃이라 헤드리스 잡에 포함된 순수 파싱·소스 가드는 feature와 무관할 수 있다.
전자는 GUI 실행으로 대체할 수 없고, 후자는 실제 입력과 구현이 같으면 다른 잡에서도 검사할 수 있다.

### 조건부 lint 허용

`cfg_attr(..., allow(...))`는 해당 조합의 lint를 끈다. 상위 모듈의 같은 allow가 남아 있으면
자식의 중복 allow만 지워도 lint가 다시 켜지지 않는다. 단, lint 우선순위는 적용 위치와
`forbid` 여부도 따르므로 모든 allow가 모든 deny를 이긴다고 일반화하지 않는다.
플랫폼·feature·release에 필요한 허용을 일괄 삭제하지 않는다. 알려진 위반을 넣어 해당
조합에서 잡히는지 확인한 뒤 각 허용의 이유를 판단한다.

## 사람이 실행하는 검사

결과는 [검사 결과를 읽는다](self-verification.md#검사-결과를-읽는다)의 방법으로 읽는다. 파이프 뒤의 종료 코드와 필드 위치로 읽은 수는 판정 근거가 아니다.

| 검사 | 명령 | 실행 시점 |
|---|---|---|
| 기본 feature 전체 스위트 | `cargo test --workspace --locked` | 병합 후 최종 트리. test.yml의 전체 실행 잡은 수동 전용 |
| Linux 기본 feature clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` (`check-linux-gui` 의 `cargo clippy (linux, gui)` 스텝과 같은 명령) | 해당 작업의 최종 검증. 패키지만 지정한 결과로 대신하지 않음 |
| headless clippy | `cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings` (`check-windows`와 같은 선택 범위, Linux CI는 `--exclude tasty-gallery` 추가) | headless 경로나 `cfg(not(feature = "gui"))` 코드를 바꿨을 때. 그 코드는 위 기본 feature clippy 에 보이지 않는다. `-D warnings` 라 workspace 멤버의 rustc·Clippy lint 경고는 하나라도 실패다. Cargo 자체 메시지(future-incompat 보고, build script 의 `cargo:warning`)는 실패로 바뀌지 않는다. `let_underscore_must_use` 도 같다 — 사유를 주석으로만 남기면 lint 가 발동할 수 있고, 충족된 문장 단위 `expect` 는 그 진단을 억제한다([error-handling](error-handling.md)의 「`clippy::let_underscore_must_use` 는 무엇을 세는가」) |
| headless release clippy | `cargo clippy --workspace --all-targets --no-default-features --release --locked -- -D warnings` (Linux CI는 `--exclude tasty-gallery` 추가) | debug 핸들러만 쓰는 정의나 `cfg(debug_assertions)` 경계를 바꿨을 때. 그 정의의 미사용 진단은 debug 조합의 clippy 에 보이지 않는다([headless 빌드 경계](headless-build-boundaries.md)). 판정 기준은 위 headless clippy 행과 같다 |
| dist 빌드 | `bash scripts/build-macos-dmg.sh` · `./scripts/build-windows.ps1` · `bash scripts/build-linux.sh` | build-check.yml: release 브랜치 push(머리 커밋과 관계없이)와 수동 실행. 태그 push는 부르지 않는다. develop push·PR에서는 돌지 않는다([릴리스 단계](release.md#릴리스-단계)). 세 잡은 만든 패키지를 아티팩트로 7일 동안 남기고 같은 커밋의 태그 실행이 받아 올린다([Build Check 패키지 재사용](release.md#build-check-패키지-재사용)) |

### 크레이트를 지목한 clippy 는 push 와 다른 feature 집합을 잰다

위 표의 "기본 조합 clippy" 행은 워크스페이스 **전체**를 말한다. lane 이 시간을 아끼려고
`cargo clippy -p <크레이트>` 로 좁히면 다른 물음에 답하게 된다 — cargo 는 `--workspace` 일
때 워크스페이스 전체의 feature 를 통합하고, `-p` 일 때는 그 크레이트의 의존 폐포 안에서만
통합한다. **그 차이가 판정을 가르면 패키지 검사에서는 통과한 함수가 push 검사에서 실패할 수 있다.**

- **기제.** 인지복잡도 lint(`cognitive_complexity = "deny"`, 문턱은 [complexity-gate](complexity-gate.md))는
  매크로 전개 뒤를 센다. `tracing` 의 `log` feature 가 켜지면 `tracing::info!`·`warn!` 한
  자리가 log 통합 분기까지 전개돼 훨씬 크게 세어진다. 그래서 워크스페이스의 어느 의존이
  `tracing/log` 를 켜면 같은 함수가 `-p` 에서는 문턱 아래, `--workspace` 에서는 문턱 위가 된다.
  `cargo clippy -p <크레이트> --features tracing/log` 로 그 갈래를 재현할 수 있다.
- **지금은 켜는 의존이 없다.** egui-winit 을 smithay-clipboard 없이 빌드한 뒤로
  `cargo tree --workspace -e features -i tracing` 에 `tracing feature "log"` 가 나오지 않는다.
  Linux 의 기본 조합과 `--no-default-features` 조합 모두 같다(2026-11-12 측정). 의존을 더하거나
  feature 를 바꾸면 이 사슬이 다시 생길 수 있으므로 판정 전에 아래 첫 명령으로 확인한다.

패키지만 지정한 통과 결과로 워크스페이스 검사를 대신하지 않는다. 비교 명령은 다음과 같다:

```bash
cargo tree --workspace -e features -i tracing \
  | grep -A1 'tracing feature "log"'        # 이 갈림이 지금 있는가 — 비면 없다
cargo clippy -p <크레이트> --all-targets --features tracing/log \
  -- -D clippy::correctness                 # 싼 쪽 — 이 한 갈래만 닫는다
cargo clippy --workspace --all-targets \
  -- -D warnings                            # push(B.4)와 같은 범위
```

가운데 명령은 그 크레이트가 `tracing` 을 의존으로 가질 때만 받아들여지고, `tracing/log` 라는
**알려진 한 갈래**만 맞춘다 — feature 통합이 만드는 다른 차이까지 맞추는 것은 마지막 명령
하나다. 첫 명령이 비게 되면(워크스페이스에서 `tracing/log` 를 켜는 의존이 사라지면) 이 갈래의
차이는 없어진다.

<a id="남은-것은-둘이고-둘-다-디스플레이를-요구한다-2026-09-05-실측"></a>
<a id="이-칸은-세-층이고-셋째에는-단일-값이-없다"></a>
<a id="도착-카나리아--키-자극을-재는-회차는-이-셋을-먼저-읽는다"></a>
<a id="누적이-5-에서-멎는-이유--누적이-아니었다-화살표가-반대다"></a>
<a id="그-기제를-값으로-닫는-형태--한-분기를-죽이고-넷이-같은-칸을-가리키는지-본다"></a>
<a id="alt-조합은-못-잰다-가-아니었다--셋업-조합이-낡았던-것이다"></a>
<a id="그래서-33-건을-다시-갈랐다--조합이-낡은-것--조합은-멀쩡한데-죽은-것"></a>
<a id="스텝은-앞-스텝이-죽으면-안-돈다--배선돼-있는데-채널이-없는-회차"></a>
<a id="그-진단은-세-회차-내리-0-회-였다-과거값--그리고-네-번째에-답이-나왔다"></a>
<a id="세-층-중-하나만-워크플로-파서에-기댄다--그-파서는-이제-고정돼-있다"></a>
<a id="자동-채널이-없는-것이-결함이-아닌-갈래"></a>
<a id="판정기가-없던-축--시험이-자기-비용에서-퇴행하는-것"></a>
<a id="지금-값--그리고-그-값이-무엇을-지탱하지-않는가"></a>
<a id="세-형태를-변이로-판정했다--둘은-기각-하나가-섰다"></a>
<a id="채택한-형태--두-번-부르고-둘째가-도출을-안-하는지-묻는다"></a>
<a id="그-3-자리에-하나씩-붙여-봤다--두-자리는-이미-덮여-있었고-안-덮인-것은-다른-것이었다"></a>
<a id="순서가-아니라-효과를-재려면-조건을-만들어야-한다--만들었다"></a>
<a id="채택한-형태의-경계--그리고-앞-회차의-이-자리가-틀렸다"></a>
<a id="script-gatesyml--배선한-날의-상태"></a>

### Linux 갤러리 검사

`check-linux-gui` 잡에서 `tasty-gallery`를 지목한다. [갤러리의 의존성](headless-build-boundaries.md#linux-ci의-패키지-경계) 때문에 Linux 헤드리스 workspace의 check·test·Clippy 두 조합은 이 패키지를 제외한다.

| 단계 | 명령 |
|---|---|
| 컴파일 | `cargo check -p tasty-gallery --no-default-features --locked` |
| 전체 시험 | `cargo test -p tasty-gallery --no-default-features --locked --no-fail-fast` |
| debug lint | `cargo clippy -p tasty-gallery --all-targets --no-default-features --locked -- -D warnings` |
| release lint | `cargo clippy -p tasty-gallery --all-targets --no-default-features --release --locked -- -D warnings` |

전체 시험은 lib·bin·통합 타깃과 lib doctest를 대상으로 한다. 실패하면 잡도 실패하며, 한 타깃이 실패해도 나머지 시험을 실행한다. 네 갤러리 단계는 체크아웃과 작업 트리 준비가 성공한 뒤 앞선 검사 결과에 관계없이 실행한다. GUI workspace의 기본 feature Clippy와 lib·bin 단위 시험도 갤러리를 포함한다.

### gui 단위 단계의 Xvfb

`check-linux-gui`의 `run cargo GUI checks (Linux)` 단계는 `env -u WAYLAND_DISPLAY xvfb-run -a
-e "$RUNNER_TEMP/xvfb-gui-unit.log" --server-args="-screen 0 1920x1080x24 -noreset"` 안에서
`cargo test --workspace --lib --bins --locked --no-fail-fast`를 실행한다. Cargo가 첫 단위 시험
실행을 알리면 같은 캐시에서 workspace Clippy를 시작한다. 그 알림 전에 단위 명령이 끝나면
종료를 확인한 뒤 Clippy를 실행한다. 한 단계가 두 프로세스 그룹을 소유한다. Linux 조정기가
부모를 잃은 하위 프로세스를 상속받아 회수하며, 다른 그룹이나 세션으로 나온 자식은 직접
상속받은 것이 확인된 경우에만 pidfd로 종료한다. 상속받은 자식이 스스로 종료하면 검사 중에도
회수한다.
뒤의 `cargo clippy (linux, gui)`와 `cargo test (linux, gui, unit)` 단계에 각 명령의
원본 출력과 종료 상태를 따로 표시한다. 이 두 결과 단계의 Jobs API 시간은 로그를 표시한 구간이다.
명령 소요는 `run cargo GUI checks (Linux)` 로그에서 `[ci-gui] start=<명령>`부터
`[ci-gui] end=<명령> rc=<코드>`까지의 `monotonic` 차로 읽는다. `clippy_ready=unit_execution`의
시각부터 단위 명령 종료까지와 Clippy 구간의 교집합이 시험 실행과 Clippy의 중첩이다.
`clippy_ready=unit_exit`이면 중첩은 0이다. 조정기는 회수를 마친 뒤 이 시각을 출력한다.
gui 조합의 단위 시험 중
`src/x11_test_loop.rs`의 `x11_event_loop()`로 winit `EventLoop`를 X11로 만드는 시험이 디스플레이를 쓴다.
`app::auto_attach`(`test_rig`를 쓰는 `row_use`·`row_connect`·`reconnect_window` 시험),
`app::attach_client`의 `pending_failure_tests`, `app::journal::commands`의 `font_notice`,
`app::shutdown_machine`의 `capture_file_tests`·`settings_export_tests`·`plugin_file_shutdown_tests`다.
`capture_file_tests`를 뺀 나머지는 같은 시험 바이너리를 자식 프로세스로 다시 실행하고 자식에서만 연결한다.
디스플레이가 없으면 `XOpenDisplayFailed`로 실패한다. 러너에 `xvfb-run`이
없으면 단위 명령이 실패한다. Clippy와 단위 시험은 각각 차단 검사다.

- `-noreset`: 이 단계에서 시험 자식의 `XOpenDisplayFailed`가 간헐적으로 관측됐고 원인은 확정되지 않았다.
  자식 시험이 연결을 열고 닫아 클라이언트 수가 0이 되면 Xvfb는 기본값으로 서버를 리셋한다. 이 리셋을
  원인 후보에서 지우려고 서버를 실행 내내 한 번만 초기화한다.
- `-e`: Xvfb 출력(xauth 오류 포함)을 파일에 남긴다. 바로 뒤의 `xvfb (diagnostic)` 단계
  (`continue-on-error: true`)가 `xvfb-run`·`xvfb` 판과 그 파일 전체를 출력하고, 파일이 없거나 비면
  "Xvfb 로그 없음"을 출력한다.
- 연결에 실패하면 `x11_event_loop()`가 재시도하지 않고 `DISPLAY`·`XAUTHORITY`와 인증 파일 상태(쿠키 제외),
  디스플레이 소켓·lock과 lock pid의 생존, 열린 fd 수, `RLIMIT_NOFILE`, 실패 시각을 panic 메시지에 싣는다.
  winit은 실패한 연결을 프로세스 전역에 보관하므로 같은 프로세스에서는 다시 연결할 수 없다. 서버 쪽 사정
  (리셋·클라이언트 상한)은 이 메시지와 위 Xvfb 로그를 함께 읽어 가른다.
- 같은 잡의 e2e 관측 단계의 `xvfb-run`에는 `-noreset`·`-e`를 넣지 않는다. 이 단계는
  `continue-on-error: true`라 잡을 막지 않고, 그 단계에서 `XOpenDisplayFailed`를 관측한 기록이 없다.
  근거 없이 서버 인자를 바꾸면 관측하는 조건이 달라진다.

`#[ignore]` 시험은 디스플레이가 있어도 이 단계에서 실행되지 않는다. 디스플레이가 생겨 동작이 달라지는
다른 시험이 있는지는 로컬 전체 실행으로 비교한다.

```bash
env -u DISPLAY -u WAYLAND_DISPLAY xvfb-run -a -e xvfb-gui-unit.log \
  --server-args="-screen 0 1920x1080x24 -noreset" \
  cargo test --workspace --lib --bins --locked --no-fail-fast > gui-unit.log 2>&1; echo rc=$?
grep -E '^test result:' gui-unit.log | grep -vc ' ok\.'
```

<a id="단위-시험의-node"></a>

### 단위 시험의 node

`host_api::webview::same_document`의 `href_script_reports_only_fragment_moves_within_one_document`는 WebView 판정 스크립트를 node로 실제 실행한다. Linux의 `gui` 조합에서 컴파일하며 node가 없으면 실패한다. `crossplatform-check.yml`의 `check-linux-gui`와 `test.yml`의 `test-linux-x64`는 시험 전에 `actions/setup-node`로 node를 준비한다. 다른 잡에 Linux GUI 단위 시험을 추가하면 같은 단계를 넣는다.

`post_message_native_script_rechecks_document_before_parsing_json`은 WebView 메시지를 전달할 때 문서가 바뀌면 메시지를 버리는지 node로 확인한다. Windows와 macOS의 GUI 단위 시험도 이 스크립트를 실행하므로 두 잡 모두 시험 전에 Node.js 22를 준비한다.

`check-headless`도 `actions/setup-node`를 실행한다. `typed_int64_outputs_survive_javascript_through_ipc_and_cli` 통합 시험에서 실제 JavaScript JSON 왕복을 사용한다. 로컬 Linux에서 기본 기능으로 `cargo test --lib`를 실행할 때도 node가 PATH에 있어야 한다.

### GUI 테스트를 실행하고 해석하는 조건

`multi_window_owner_routing`은 `gui` feature 조합에서만 컴파일된다. 헤드리스에서
`window.create`와 `window.list`를 지원하지 않기 때문이다. 그래서 헤드리스 전체 실행에는
이 시험이 들어가지 않고 이름 제외도 필요 없다. `check-linux-gui`의 관측용 GUI/Xvfb 단계가 실행하지만
`continue-on-error: true`이므로 실패가 잡을 차단하지 않는다. 차단 검사로 승격할 때는
러너의 Xvfb 가용성과 연속 성공 기록을 확인한다.

`gui_tests` 에 자동 채널이 없다. push와 PR에서는 실행하지 않는다.
수동 Test 워크플로의 test-linux-x64는 일반 시험 뒤 `bash scripts/ci-gui-tests.sh`를 실행한다.
이 스크립트는 별도 Xvfb와 임시 TASTY_HOME에서 `gui_tests`를 `--ignored --test-threads=1`로 실행한다.
검사에 실패하거나 실제로 실행한 시험이 없으면 잡이 실패한다. push에서는 이 잡을 실행하지 않는다.

이 스위트의 통과 수에는 환경과 실행 방식에 무관한 단일 값이 없다. 한 인스턴스를 공유하는지,
시험을 프로세스별로 나눴는지, 입력 포커스·팝업·선행 시험 상태를 함께 기록한다.
공유 하네스는 현재 부팅 전 SpawnOnceLatch와 락 poison 복구를 사용한다.
이 사실이 모든 공유 상태 오염이나 키 입력 실패를 해결했다는 뜻은 아니다.

#### 입력 확인과 정리

키 입력을 평가할 때는 `test_notification_panel_{toggle,close_escape,speed}` 세 시험을
먼저 실행한다. 종료코드 0만 보지 말고 정확히 `3 passed`인지 확인한다. 이름 필터가 어긋나
0개를 실행하면 검사한 것이 없다. 세 시험이 실패하면 나머지 키 입력 결과를 제품 단축키의
성공·실패 증거로 쓰지 않고, 입력 도착과 단축키 허용 상태부터 조사한다.

Linux의 WM 없는 Xvfb에서는 직접 창 포커스를 설정해야 한다. enigo는 현재 OS 포커스에
입력하므로 창 존재만으로 입력 도착을 보장할 수 없다. `popups.has_focused()` 등
포커스 노드와 `keyboard_overlay_open`의 조건도 확인한다. 입력은 도착했지만 포커스된 팝업이 그 키를 쓰거나 덮인 범위의
단축키를 걸러 단축키가 돌지 않을 수 있다([입력 계층의 키 입력 경로](../architecture/input-layer.md#키-입력-경로)).
각 조건을 참/거짓으로 기록해 미보고와 false를 구분한다. 시험이 남긴 데이터뿐 아니라
팝업·포커스 상태도 정리하고, 정리용 단축키가 그 상태에 막히지 않는지 확인한다.

시험의 키 조합과 기대 동작은 현재 preset에 맞춘다. 조합이 존재해도 다른 동작에 연결됐으면
유효한 시험이 아니다. 셋업에서 실패한 여러 시험을 독립된 제품 결함으로 세지 않는다.
관측 필드도 실제 입력 경로를 읽어 선택한다. 예를 들어 settings_open_requested는
클릭 경로의 일시 상태이며 키보드의 OpenSettings 이벤트를 직접 증명하지 않는다.

프로세스를 나누면 인스턴스·번들 복사·디스크 비용도 늘어난다. 다른 전량 검사와 겹쳐
부하 실험을 하지 않는다. 공유 상태 문제를 조사할 때는 같은 입력과 환경에서 변경 전후 및
원복을 비교하고, 원하는 시험이 실제로 실행됐는지와 제품 바이너리의 최신성을 기록한다.

GUI 관련 문서 검사는 실행·ignore 플래그·결과 설명을 별도로 대조한다. 워크플로 파서의
회귀는 패키지 전체 시험이 확인하므로 문서 검사 한 타깃의 통과를 파서 전체 검증으로 쓰지 않는다.
시각 품질·IME·DPI처럼 사람이 화면을 읽어 판단하는 절차는
[AI 검증 가이드](../ai-verification/index.md)를 따른다. 준비와 캡처를 자동화하는 것과
화면의 의미를 판정하는 것은 별개다.

### 검사 자체의 비용 회귀

테스트가 통과해도 같은 도출이나 파일 읽기를 반복해 느려질 수 있다.
시간만 보면 러너 부하에 흔들리므로 알려진 캐시·정리 작업은 실행 횟수를 관측한다.
`tests/i18n_key_parity.rs`는 같은 도출을 두 번 호출해 둘째 호출의 새 도출이 0인지 먼저 확인하고,
전체 도출에도 상한을 둔다. 상한을 입력 줄 수에 비례시켜 반복 작업을 허용하지 않는다.
이는 알려진 캐시만 보호하며 모든 테스트의 성능을 검사하는 일반 게이트가 아니다.

이름으로 I/O 함수를 추측하거나 함수 본문만 스캔하면 호출 위치에서 생긴 반복을 놓칠 수 있다.
필요하면 strace로 경로별 파일 열기를 측정하되 라이브러리 로드·자식 프로세스의 파일 열기를
제품 파일 읽기와 구분한다. Linux 측정 결과를 다른 OS의 비용으로 일반화하지 않는다.

공유 인스턴스 재사용과 첫 부팅 실패 뒤 재시도 차단도 별개의 검사다.
`spawn_latch_precedes_the_spawn.rs`는 래치가 spawn보다 앞에 있는지를 확인한다.
`shared_instance_harness`의 실패 주입은 없는 TASTY_E2E_BIN을 사용한 별도 자식 시험에서
spawn 시도 1회와 나머지 호출의 래치 진단을 확인한다. 정상 부팅에서 재사용됐다는 사실만으로
실패 후 재시도도 차단된다고 말할 수 없다. GUI 하네스의 같은 실패 조건은 자동 실행되지 않는다.

웹훅 정리 빈도처럼 구현에 기존 관측점이 있으면 그것을 사용한다. 변이는 원하는 검사가
실패시켰는지 확인한다. 컴파일 오류나 unused lint가 먼저 실패한 결과는 회귀 검출 증거가 아니다.

### 셸 규칙 검사의 범위

사유 없는 allow와 직접 순회 검사는 상한을 넘으면 실패한다. 줄면 통과하며 상한을 고치지 않아도
된다. 상한을 낮출 때는 실제 개선인지 검사 범위 누락인지 먼저 확인한다. 도구 오류를 빈 결과로
취급하지 않으며 예외 경로가 사라진 경우도 실패시킨다. 상한과 현재 검사 범위는
각 스크립트를 따른다. 과거 조사 건수를 별도 정답으로 복제하지 않는다.

### Intent 규율 검사

`check-intent-discipline.sh`는 popup·preset·surface·tab·pane·workspace의 등록된 변경 메서드를
직접 부르는 곳을 찾는다. 대상 메서드와 허용 표지 규칙은 [action-dispatch](../design/flows/action-dispatch.md#intent-discipline-강제)에 있다.
호출 탐지는 `scripts/lib/intent_discipline_scan.py`가 `mask-source`로 주석·문자열을 가린 사본에서 한다.
정규식이 공백과 줄바꿈을 허용해 rustfmt가 `state` / `.popups` / `.open_request(`로 나눈 체인과
`.delete(` 다음 줄의 `PresetKind`도 잡는다. `intent-exempt` 표지는 원문에서 읽는다.
여러 줄 호출은 수신자 체인의 첫 줄부터 메서드 줄까지와 그 위·아래 한 줄에서 표지를 인정한다.
`[결과사용]`·`[부재 …]` 태그 대조는 셸 부분이 맡는다.

종료코드는 0(위반 0), 1(표지 없는 직접 호출 또는 사유 태그와 코드 불일치), 2(판정기·python 부재, 면제 경로·검사 디렉터리 없음, 탐지 실패)다.
변이 검증으로 다음을 확인했다.

- 표지 없는 한 줄 호출과 여러 줄 체인 호출은 실패하고 메서드 줄을 출력한다.
- 여러 줄 호출에 체인 첫 줄 위, 메서드 줄 위, 메서드 줄, 그 아래 줄 중 한 곳에 표지를 달면 통과한다. 체인 첫 줄보다 두 줄 위의 표지는 인정하지 않는다.
- 한 줄 호출은 같은 줄, 바로 위 줄, 바로 아래 줄의 표지를 인정한다. 두 줄 위의 표지는 인정하지 않는다.
- `#[cfg(test)] mod` 본문, 주석·문자열 안의 같은 체인은 세지 않는다.

한계는 다음과 같다.

- 수신자 타입을 해석하지 않는다. 같은 이름의 다른 타입 메서드는 면제 경로 목록으로 관리한다.
- test 판정은 `*_tests.rs` 파일과 `#[cfg(test)]` 바로 다음의 `mod` 본문만 본다. 다른 cfg 형태나 외부 test 파일 선언은 해석하지 않는다.
- 가변 참조를 다른 이름에 담은 뒤 부르는 경우, 트레이트·매크로를 거치는 경우, 등록되지 않은 메서드는 잡지 못한다.
- `[결과사용]` 대조는 표지 줄이나 다음 줄 하나만 읽는다. 여러 줄 호출에서는 결과를 버리는 문장을 알아보지 못할 수 있다.
- 표지의 사유가 타당한지는 태그 외에는 검증하지 않는다.

### 구조 writer 래칫

`check-core-writer-ratchet.sh`는 호스트의 구조 mutation 텍스트 지표와 지정 실행 entry의 호출 위치를 검사한다.
기준은 `scripts/core-writer-baseline.txt`의 (지표, 파일, 함수)별 개수다. `field`, `terminal`, `subop`,
`appstate`는 src의 기존 이름 기반 지표이며, 수신자 타입을 해석하지 않아 preset draft·불변 계획의
동명 필드도 포함한다. baseline은 이런 값 조립과 실제 실행을 개별 source로 대조한 위치 명부다.
App/journal 디렉터리 전체를 면제하지 않는다.

`boundary`는 src와 crates/tasty-core/src의 `evolve`, `evolve_streams`, `projection::apply`,
`projection::bootstrap::initialize`, mirror push/replace/remove와 display-order 적용 호출을 검사한다.
`scripts/lib/core_writer_scan.py`의 `(파일, 함수, 호출명)`별 허용 횟수는 replay·순수 후보 모델 결정·
publication·원격 표시 projection을 구별한다. 같은 파일의 다른 함수 또는 같은 함수의 추가 호출은
허용되지 않는다. 이 지표의 허용 밖 호출은 0이어야 하며 `--write-baseline`으로 수락할 수 없다.
committed replay의 허용 위치는 `src/runtime/journal.rs`의 `apply_all` 하나다. 손상 범위를 한정하는
복원(`load_recoverable`)도 정상 batch와, 건너뛴 batch의 위치 이동(구조 이벤트를 비운 같은 batch)을
이 함수로 적용하며 별도 evolve 위치를 두지 않는다.

기존 네 지표는 합계 증가나 새로운 위치에서 실패한다. `--write-baseline`은 각 합계가 늘지 않았을
때만 위치 명부를 갱신한다. 이동·삭제 근거 없이 현재 측정값을 기준으로 받아들이면 안 된다.
구조 domain의 private 필드와 읽기 참조는 Rust 타입 경계가 강제한다. 이 텍스트 guard는 그 경계를
대신 증명하거나 모든 canonical mutation을 검출하는 분석기가 아니다.

입력은 test 전용 범위를 비운 뒤 문자열·주석을 마스킹한 사본이다. 명시 test 파일 경로도 제외한다.
함수 본문으로 식별한 호출/대입만 센다. source와 사본 수가 다르거나 명시 경로가 없으면 판정하지 않는다.
`python3 -B -m unittest discover -s scripts/lib -p 'test_*scan.py'`는 View의 직접 mutation,
허용 파일의 다른 함수, 허용 함수의 초과 호출, mirror 허용과 local projection의 분리,
App preset 저장의 함수·메서드 한정 예외를 합성 반례로 확인한다.

한계는 다음과 같다.

- 타입, 별칭, trait dispatch, 매크로 확장을 해석하지 않는다. 지정 이름 밖 API나 함수 인식기가
  본문으로 식별하지 못한 표현은 검사 범위 밖이다.
- canonical crate는 지정 entry 호출만 검사한다. 모든 필드 대입을 감사했다는 뜻이 아니다.
- 기존 이름 지표는 같은 개수의 추가·삭제가 상쇄될 수 있다. 합계 감소만으로 제품 경계 개선을 단정하지 않는다.
- private compiler 경계, 실제 publication barrier 및 resource receipt의 동작은 별도 compile/source/실행 검증 대상이다.

병렬 lane을 합칠 때는 기준 파일을 텍스트로 병합하지 않는다. 기준 파일이 병합에서 충돌하거나,
이 검사 도입 전에 갈라진 lane이 함수 이름을 바꿔 "기준에 없는 함수"로 실패하면 병합된 트리에서
writer가 옮겨졌을 뿐인지 확인한 뒤 `--write-baseline`으로 기준을 다시 만든다. 합계가 늘었으면 이 명령이 거절한다.
다만 `--write-baseline`은 지표 합계만 비교하므로 writer 하나를 지우고 다른 곳에 새 writer 하나를 만든 변경도 받아들인다.
이동인지 새 writer인지는 사람이 검토해야 한다.
새 지표를 추가할 때는 기준 파일 머리글의 `# metrics:` 목록에 없는 지표만 처음 한 번 현재 값으로 기록된다.

<a id="무엇을-돌릴지-고를-때--무엇을-고쳤나-가-아니라-고친-것을-무엇이-보나"></a>
<a id="동결-중에-잴-수-있는-것--낡은-바이너리가-현재-트리를-판정한다"></a>

### 변경을 검사하는 타깃을 찾는다

검증 단위는 패키지·타깃·이름 필터다. 해당 크레이트의 검사만으로 다른 패키지의 가드까지
실행했다고 보고하지 않는다. 작업 주제가 아니라 변경 파일 전체를 입력으로 사용한다.

```bash
git diff --name-only <base>..HEAD
scripts/what-sees-this-change.sh [<base>]
```

`<base>`를 생략하면 로컬 `develop`, 없으면 `origin/develop`을 쓴다. 고른 ref가 없거나 HEAD와
공통 조상이 없으면(공통 이력이 없는 clone, 공통 조상까지 받지 않은 shallow clone) 종료 코드 2로
멈춘다. HEAD로 대신 비교하지 않으므로 그때는 `<base>`를 직접 준다.

파일 이름, 디렉터리, 확장자·shebang으로 전체를 훑는 검사, 문서에 추가한 인용 검사를 각각
확인한다. 첫 둘의 문자열 검색만으로 뒤 둘을 찾을 수 없다. 주석에 이름만 언급한 곳과 실제
파일을 읽는 곳도 구분한다. 발견한 파일을 모두 수정하는 것이 아니라 실행할 검사를 고르는 절차다.

이 스크립트는 위반 판정기가 아닌 후보 탐색 도구다. 변경 파일·리터럴 언급·대응 타깃 수와
주석 근사를 출력한다. 일반 순회 가드, 문서 인용 검사, 공용 하네스 의존성을 모두 찾지는 못한다.
정확한 코드/주석 구분에는 mask-source를 쓰고 나머지 검사는 직접 확인한다.

### 기존 검사 바이너리를 재사용할 수 있는 조건

빌드를 잠시 실행할 수 없어도 저장소 파일을 런타임에 읽는 가드는 기존 바이너리로 확인할 수 있다.
단, 가드 자신과 의존 코드, 빌드 설정, 컴파일에 포함한 입력이 그대로여야 한다.
`include_str!`로 포함한 옛 문서를 읽는 바이너리는 현재 문서를 검사하지 않는다.

Cargo가 기록한 `.d`는 컴파일 입력을 확인하는 자료다. 런타임에 읽는 검사 대상 전체나
호출 그래프가 아니며 변경한 의존 라이브러리·빌드 설정도 따로 확인해야 한다.
상대 경로를 정규화하고 실제 실행할 해시의 산출물을 선택한다. 최신성을 확인할 수 없으면
그 결과를 현재 검사 통과로 보고하지 않는다.

실행 출력과 종료코드는 먼저 온전히 저장하고 필요한 부분을 나중에 읽는다.
`<바이너리> | head`는 SIGPIPE로 검사 자체를 중단할 수 있다.

### 갈래가 여럿일 때 게이트를 어떻게 보고하는가 — **rc 가 이미 답하는 경우가 있다**

상한 검사의 rc 0은 `값 <= 상한`만 뜻한다. 실제 값은 검사 출력에서 읽어 함께 남긴다.
이 성질은 검사 이름으로 추측하지 말고 스크립트의 조건식과 종료 분기에서 확인한다.
여유가 있거나 상한을 바꿨다면 실제 값과 비교 기준도 함께 남긴다.
값을 출력하지 않는 검사는 측정 불가를 0으로 기록하지 않는다.

#### 여러 작업을 합친 뒤 검사한다

저장소 전체 개수를 고정하는 검사는 최종 병합 트리에서 다시 실행한다.
두 작업이 각각 검사 대상과 상한을 1씩 늘리면 Git은 같은 상한 줄을 한 번만 반영할 수 있다.
각 작업의 통과 결과로 병합 뒤 통과를 대신하지 않는다.
늘 때만 실패하는 상한은 줄어든 작업이 상한 줄을 고치지 않으므로 그 줄의 충돌이 적다. 그러나
두 작업이 각자 여유 안에서 늘린 합은 병합 트리에서 상한을 넘을 수 있다. 소스 검사의 개수 기록
방식은 [검사 대상 관리](guard-population.md#늘어나는-수는-상한으로-둔다)에 있다.

발견한 검사 수와 실행한 검사 수를 남기고, 기대한 검사를 하나도 실행하지 않았으면 통과로
보고하지 않는다. 보조 검사기가 없거나 오래되면 먼저 다시 빌드한다.
이 상태에서 상한이나 예외를 늘려 실패를 없애지 않는다. 최종 검사는 push 전에 끝낸다.

이전 트리와의 차이가 필요하면 `scripts/gate-delta.sh <base-rev> [게이트...]`를 쓴다.
이 도구는 base를 임시 워크트리로 꺼내 양쪽에서 검사를 실행하고 값을 뺀다.
결과에는 rc, 실제 값, base 대비 증감, 측정한 tip과 미커밋 변경 유무를 적는다.
`git ls-files`를 사용하는 검사는 미추적 파일을 세지 않으므로 그 상태도 확인한다.

변경 줄의 문자열 개수를 정확한 증감으로 쓰지 않는다. 사유 주석만 지우거나 추가해도
위반 수는 바뀌며, 파일을 검사 범위 안팎으로 옮겨도 값이 바뀐다. 문자열·주석을
검사가 제외하는 경우에는 diff가 오히려 더 많이 셀 수 있다.
여러 작업의 증감을 합산해 병합 결과를 예상하려면 대상과 검사 조건이 같고 변경 영향이
독립적이어야 한다. 같은 파일이나 집합을 함께 바꿨다면 단순 합산은 맞지 않을 수 있다.
이 도구는 두 끝점만 비교하므로 중간에 추가했다가 제거한 변경까지 설명하지는 않는다.

양쪽 트리는 같은 방식으로 측정해야 한다. `gate-delta.sh`는 검사 거부 여부와 원문
폴백 여부를 확인한다. 검사기 소스가 다르거나 한쪽만 폴백하면 측정 불가로 처리한다.
검사기를 환경변수로 지정해도 `resolve_judge`의 내용 지문 검증을 거친다.
검사기가 각 트리에 맞는다는 확인이 다른 모든 오류까지 배제하는 것은 아니다.

기본 상한 검사는 `[<이름>] 판정 불가 —`와 rc 2로 거부한다. 도구는 이 접두사를
사용하므로 일반 설명에 나온 '판정 불가'라는 말만으로 거부했다고 판단하지 않는다.
값은 `… : <수>건 (상한 <수>)` 형식만 읽는다. 다른 출력 형식이나 검사기 주입을 지원하지
않는 스크립트는 이 도구로 측정할 수 없다.

실패하면 양쪽 출력의 마지막 30줄과 잘림 여부를 남긴다. base 워크트리를 만들지 못하면
Git 오류를 출력하고 rc 2로 끝난다. `gate-delta.sh`는 독립 검사가 아닌 측정 도구이므로
`scripts/check-*.sh` 자동 검색에 포함하지 않는다.

<a id="사유-열의-진위는-어디까지-기계가-보는가"></a>

### 예외 사유에서 검사할 수 있는 내용

사유가 적혀 있다는 것과 타당하다는 것은 다르다. 파일·명령·수치처럼 확인 가능한 부분을
사유에 포함하고 실제로 대조한다. Intent 예외의 `[결과사용]`은 호출 결과를 버리지 않는지,
`[부재 <파일> <정규식>]`은 아직 없다고 한 구현이 생겼는지를 확인한다.
모르는 태그를 조용히 무시하지 않는다.

allow 검사에는 cfg_attr 안의 allow와 한글 `이유:` 표지도 포함한다. 여러 줄 사유를 마지막
한 줄만 읽어 근거 없음으로 판정하지 않는다. 함수 역할이나 호출 관계에 관한 사유는
문자열 검사만으로 증명하지 못하므로 직접 읽는다. 한 OS에서 효과가 없다는 이유만으로
다른 OS 조건의 허용을 지우지 않는다.

## 로컬 훅이 앞당겨 주는 것

훅은 **옵트인**이다(`git config core.hooksPath .githooks` 1회) — 설치하지 않아도
커밋·push 는 된다. 그래서 훅은 "게이트" 가 아니라 CI 게이트의 **빠른 피드백**으로
읽는다. 상세는 [git-hooks](git-hooks.md).

| 훅 | 검사 | CI 에도 있는가 |
|---|---|---|
| pre-commit | mod/use 선언 순서 · `egui::Window` 직접 사용 · `println!`/`dbg!` | ❌ 훅에만 있다 |
| pre-commit | 주석 없는 `let _ =` (C.6) | 부분 — 전수판 `crates/tasty-doc-guards/tests/let_underscore_documented.rs` 는 판정기 사본이 있을 때 사유 주석으로 인정하는 위치가 훅을 포함한다(사본 없이 정규식으로 판정한 파일·줄에서는 여러 줄 문자열 안 `//`를 훅만 사유로 받을 수 있다). 탐지 대상은 서로 다르다 — 훅은 staged diff 의 추가 줄을 테스트 코드까지, 전수판은 저장소 전체의 제품 코드를 본다. 그 전수판을 `doc-guards.yml`(경로 필터 없음) · `check-windows` · `check-headless` 가 자동 실행한다. 자동 잡의 clippy는 `let_underscore_must_use`(warn)로 `Result` 등 must-use 값이나 `#[must_use]` 함수·메서드의 호출 결과를 버리는 `let _ =`를 알릴 수 있다([발동 기준](error-handling.md#의도적-무시)). 주석의 사유는 검사하지 않아 사유를 주석으로만 남기면 lint가 발동할 수 있고, 충족된 문장 단위 `expect`는 그 진단을 억제한다. 자동 잡은 `-D warnings`로 돌므로 lint가 발동하고 유효한 `expect`·`allow`로 억제되지 않은 제품 `let _ =` 문장은 clippy 스텝을 실패시킨다([error-handling](error-handling.md)) |
| pre-push | 플러그인 버전 `--range <원격 tip> <로컬 tip>`(B.9) | ✅ plugin-version-check.yml과 같은 스크립트다. Git이 전달한 두 tip을 사용하며 비교 범위를 알 수 없으면 실패한다. 커밋 훅에는 플러그인 버전 검사가 없다([커밋 시점에서 push 시점으로 옮긴 검사](git-hooks.md#커밋-시점에서-push-시점으로-옮긴-검사)). |
| pre-push | `cargo clippy --workspace --all-targets -- -D warnings` | 부분 — 훅은 실행하는 호스트의 기본 feature·기본 타깃으로 잰다. Linux 호스트에서 타깃·Cargo 설정이 같으면 `check-linux-gui` 의 `cargo clippy (linux, gui)` 스텝과 같은 조합이고 차이는 `--locked` 뿐이다. Windows 잡과는 OS·타깃에 따라 컴파일되는 코드가 다르다. 둘 다 `--workspace` 라 feature 를 워크스페이스 전체로 통합하지만, `tracing/log` 같은 갈래를 켜는 의존이 생기면 Windows 잡이 그 갈래를 보는지는 그 타깃의 의존 그래프에 달린다. 지금은 켜는 의존이 없다([크레이트를 지목한 clippy](#크레이트를-지목한-clippy-는-push-와-다른-feature-집합을-잰다)) |
| pre-push | `cargo check --no-default-features` | 부분 — `check-headless` 의 `cargo check (headless)` 는 `cargo check --workspace --exclude tasty-gallery --no-default-features --locked` 다. 훅(B.6)은 루트에서 `--workspace` 없이 돌고 루트 `Cargo.toml` 에 `default-members` 가 없어 루트 패키지 `tasty` 와 그 의존만 컴파일하며 `--locked` 가 없다. 두 명령 모두 루트의 기본 `gui`를 끈다. CI는 갤러리를 제외한 나머지 workspace 멤버를 함께 선택하고, 훅은 루트의 일반·빌드 의존성만 선택한다. CI는 갤러리 lib·bin을 [별도 단계](#linux-갤러리-검사)에서 컴파일한다 |
| pre-push | `cargo test -p tasty-doc-guards` | ✅ `doc-guards.yml` — **같은 크레이트를 부른다**. 훅은 push 하는 머신(원격 확장이 있으면 확장이 고른 빌드 머신)에서만 돌아 worker 머신엔 이 채널이 없다. 로컬 티켓 인용 시험(`no_todo_file_citation`)도 이 크레이트에 있다 |
| pre-push | `cargo check --workspace --release --locked` | ✅ crossplatform-check.yml의 check-release와 같은 명령이다. debug 검사와 별도로 실행하며 bin 하나로 좁히지 않는다. |
| pre-push | 파일 SLOC·동결 총합 래칫(B.12·B.13) | ✅ `complexity-check.yml`과 같은 스크립트다. 판정기는 B.11이 먼저 빌드한다. |
| pre-push | Intent 규율·allow 사유·공용 순회·구조 writer 래칫·셸 자산(B.14~B.18) | ✅ `script-gates.yml`과 같은 스크립트다. 셸 자산은 추적 파일 전체를 보며, CI와 달리 shellcheck를 받지 않아 도구가 없으면 실패한다. |
| pre-push | 작업 트리 전체 `cargo fmt --check`(B.19, workspace 제외 크레이트 포함) | ✅ `format-check.yml`과 같은 두 명령이다. 커밋 훅에는 형식 검사가 없다. |
| pre-push | `cargo test -p tasty --lib --locked --no-fail-fast -- source_guards::`(B.10) | ✅ `crossplatform-check.yml`·`crossplatform-check-macos.yml`의 `cargo test --workspace --lib --bins`가 이 모듈을 포함한다. 훅은 Linux·Windows·macOS 중 push하는 머신(원격 확장이 있으면 확장이 고른 빌드 머신)에서만 돌고 소스 가드만 실행한다. |

pre-push의 기본 feature 개발 빌드·테스트 코드 컴파일 검사는 위 Clippy 명령에 통합한다.
동일한 타깃의 일반 `cargo check`를 다시 실행하지 않으며, release와 headless 검사는 유지한다.

<a id="창의-양-끝원하는-두-커밋-훅의-면제-경로를-그대로-적용한다"></a>
<a id="훅이-어느-os-에서-도는가--위-표에-없는-축"></a>

훅은 설치된 개발 머신에서 실행된다(pre-push는 원격 확장이 있으면 확장이 고른 머신에서 돈다). Linux의 `--all-targets`는 lib·bin·test 등 타깃 종류를
넓힐 뿐 Windows 코드를 검사하는 옵션이 아니다. 소스 문자열 검사도 체크아웃의 CRLF에
영향받을 수 있다. 따라서 훅과 CI의 명령이 같아도 플랫폼까지 같은 검증은 아니다.

필요하면 Windows GNU 크로스 체크로 로컬 피드백을 앞당긴다.

```bash
cargo check --workspace --all-targets --target x86_64-pc-windows-gnu --locked
```

타깃 툴체인과 C 의존성 준비가 필요하며 host 기준 build.rs 분기는 Windows 실행으로 확인한다.
실제 Windows CI는 리소스·링커까지 확인하므로 크로스 체크가 이를 대신하지 않는다.
개발 머신의 cold/warm 빌드 시간을 다른 러너의 비용으로 쓰지 않는다.

훅 전용 검사에는 mod/use 순서, egui::Window 직접 사용, println!/dbg! 제한이 있다.
미설치 환경에서는 실행되지 않는다. let _ = 사유는 별도의 전수 문서 가드도 검사한다.

## 이 문서와 레포가 어긋나지 않게 하는 것

문서의 자동 실행 주장은 실제 워크플로의 트리거·명령·빌드 조합과 대조한다.

`crates/tasty-doc-guards/tests/ci_channel_claims_match_workflows.rs` 가 그 형태를 막는다(이 가드 자신도 통합
테스트라 `doc-guards.yml` · `check-windows` · `check-headless` 세 잡이 돌린다 — 위 규칙이 자기에게도 그대로
적용된다). 문서를 문서로 검사하지 않고 **워크플로에서 자동 트리거를 가진 잡을 읽는다.**
네 축이 있다.

- **명령을 인용한 형태** — **기본 조합**의 자동 잡이 전체 스위트를 돌리는지 보고,
  돌리지 않으면 그것을 강제 장치로 서술한 자리를 전부 짚는다. 문서가 인용하는
  `cargo test --workspace` 는 기본 조합의 명령이라, 헤드리스 잡이 전체 스위트를 돌리는
  것과 섞어 보면 이 축이 통째로 잠잠해진다.
- **명령을 적지 않는 형태** — 자동 잡이 선택한 통합 타깃을 워크플로에서 읽어, 실행되지
  않는 `tests/*.rs`를 집행 장치로 부르는 서술을 짚는다. 개별 타깃, 패키지 선택과
  workspace 제외가 범위에 영향을 준다. 선택을 좁히지 않은 workspace 호출이 있으면 이 목록 검사를 생략한다.
- **반대 방향** — 자동 잡이 lib 유닛 테스트를 돌리는 동안, `src/` 안의 유닛 테스트를 두고
  부재를 적은 서술을 짚는다(사실보다 약하다). 이 전제도 상수가 아니라 워크플로에서 읽는다.
- **조합** — 통합 테스트를 지목하면서 자동 채널의 부재를 적었는데 그 테스트가 실제로는
  도는 자리를 짚는다. 판정 단위는 **그 테스트가 자동으로 도는 조합의 수**다: 0 이면 부재
  서술이 참, 1 이면 어느 조합인지 함께 적어야 참, 2 면 어떻게 적어도 거짓이다. 조합별로
  빌드되는지(`required-features`), 그 호출이 통합 타깃을 만드는지, `--skip` 이 그 타깃을
  통째로 걷어내는지를 함께 본다.

부재를 함께 적은 문장(`수동 전용` 등)은 정당한 서술로 통과시키므로 등록 절차가 없다.
조합이 하나뿐인 채널은 그 조합을 함께 적어야 통과한다(`check-headless 잡에서만` 등).
목록을 가드 안에 복사해 두지 않고 워크플로에서 런타임에 읽으므로, 전체 스위트가 자동
채널에 올라가거나 `--test` 열거·`--skip` 이 바뀌는 날 이 가드는 스스로 따라간다 — 그때
문서를 손으로 다시 훑지 않아도 된다.

## 파생 문서는 채널을 다시 쓰지 않는다

다른 문서에 같은 CI 실행 설명을 복제하면 설정 변경 때 함께 갱신해야 한다.

그래서 규칙은 **다시 서술하지 말고 여기를 링크한다** 이다. 서술이 꼭 필요하면 그 문장이
**실행/컴파일**과 **축 단위 실효성** 둘 다에서 이 문서와 같은 말을 하는지 확인한다.

## 관련

- [git-hooks](git-hooks.md) — 훅 각 검사의 내용과 설치
- [clippy-policy](clippy-policy.md) · [complexity-gate](complexity-gate.md) — lint 정책
- [release 러너](release.md#러너) — self-hosted 러너 구성

## 셸 검사와 커밋 범위

셸 자산은 `check-shell-assets.sh`로 ShellCheck warning 이상을 검사하며 위반을 남기지 않는다.
파일 확장자와 shebang을 함께 사용해 source 라이브러리와 확장자 없는 훅도 포함한다.
pre-commit은 staged 경로를, CI는 추적 파일 전체를 검사한다.
검사기가 없으면 rc 2이며 `install-shellcheck.sh`와 `dev-setup.sh`로 준비한다.
info/style는 검사 범위 밖이다. 버전을 올릴 때는 새 진단을 먼저 확인한다.
커밋별 검증 범위는 위 'push 범위 안쪽의 커밋'을 따른다.

`python3 scripts/lib/test_core_writer_scan.py`는 선택 map/remap과 실제 구조 쓰기를 구별하는 변이 시험이다. Navigation 파일의 `engine.workspaces.clear()`와 App adapter의 `remove_tab`/`take_tab` 호출을 검출한다. 타입을 해석하지 않는 scanner의 한계는 그대로이며 파일 전체 제외를 추가하지 않는다.

활성 상태 읽기 명부는 구 active/focused 식별자와 함께 App의 `presentation()` 및 `.navigation` 접근도 수집한다. 응답 보고·명시 ID 내부의 CWD 상속·사용자 continuation·저장/원격 snapshot을 구분하며, 문자열 집계만으로 대상 선택의 적법성을 판단하지는 않는다.

### Terminal viewport 소유 경계

`terminal_viewport_ownership`은 TerminalState·Terminal·Scrollback·Pty·PtyState·
CommandContext의 struct 본문에서 사용자 offset과 viewport 타입을 금지하고 MainViewState의
원본을 확인한다. 재도입 fixture 변이도 검사한다. 이름과 타입 토큰을 읽는 검사이므로
별칭·간접 참조를 통한 소유까지 증명하지는 않는다. parser 내용 cut의 일관성과 출력·trim·
resize 보정은 tasty-terminal의 viewport 행동 시험으로 확인한다.
