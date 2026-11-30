# Git Hooks

`.githooks/`에는 커밋, push, merge 전에 실행하는 검사 세 가지가 있다. clone 후 `./scripts/dev-setup.sh`를 실행하면 설치되고 모든 target의 Cargo 의존도 받는다. `git config core.hooksPath .githooks`로 직접 설정할 수도 있다. 셸 스크립트를 커밋하려면 PATH에 `shellcheck`가 필요하다.

CI에서도 실행하는 검사와 로컬 훅에서만 실행하는 검사는 [ci-gates](ci-gates.md)에서 확인한다. 브랜치 규칙과 merge 커밋을 허용하는 경우는 [브랜치 전략](branching.md)에 있다.

## pre-commit

추가된 코드와 셸 자산을 셸·grep 검사로 확인한다. Cargo를 부르는 검사는 두지 않는다. 코드 형식(`cargo fmt --check`), 로컬 전용 문서 참조(`no_todo_file_citation`), 플러그인 버전은 pre-push의 B.19·B.7·B.9가 맡는다(아래 [커밋 시점에서 push 시점으로 옮긴 검사](#커밋-시점에서-push-시점으로-옮긴-검사)).

| ID | 검사 | 범위와 수정 방법 |
|----|------|------------------|
| M.1 | merge 커밋 차단 | 충돌을 해결한 merge 커밋을 [merge 커밋 판정](#merge-커밋-판정)으로 확인한다. 역병합과 승격이 아니면 진행 중인 merge를 취소하고 rebase 후 fast-forward merge한다. |
| A.1 | `mod`와 `use` 선언 순서 | 커밋 대상 Rust 파일의 선언 영역에서 `mod`를 `use`보다 앞에 둔다. |
| A.3 | 셸 스크립트 정적 검사 | `scripts/check-shell-assets.sh`에 커밋 대상 파일을 전달한다. `shellcheck`가 없거나 warning 이상의 문제가 있으면 중단한다. |
| C.6 | `let _ =`의 사유 주석 | 추가된 코드(테스트 코드 포함)에서 값을 무시하는 이유를 같은 줄, 윗줄 또는 `let _ =`가 있는 줄의 다음 줄의 주석으로 설명한다. 윗줄을 찾을 때 빈 줄과 속성 줄(`#[`·`#![`, `#`·`!` 뒤에 공백을 둔 꼴 포함)은 건너뛴다(여러 줄 속성의 안쪽 줄에서는 멈추고, 판정기 사본이 없으면 바로 윗줄만 본다). |
| C.8 | 색상 검사 이전 안내 | 함수는 호출되지만 별도 검사는 하지 않는다. 실제 검사는 Clippy로 이전됐다. [clippy-policy](clippy-policy.md) 참고. |
| C.9 | `egui::Window` 직접 사용 | 추가된 코드에서는 PopupManager/PopupDef를 사용한다. 예외는 [popup-implementation](popup-implementation.md)에 있다. |
| C.11 | `println!`와 `eprintln!` 사용 | 추가된 로그는 `tracing`으로 출력한다. CLI 등 표준 출력이 필요한 파일과 `vendor/` 사본은 제외한다. |
| C.12 | `dbg!` 사용 | 추가된 코드에서 디버그 매크로를 제거한다. |
| W.1 | CHANGELOG 누락 안내 | 사용자 기능 관련 선언이 바뀌었지만 CHANGELOG가 변경되지 않았으면 안내한다. 커밋은 막지 않는다. |
| W.2 | 새 파일에 필요한 검사 안내 | 새 파일의 종류에 따라 테스트 명령을 안내한다. 커밋은 막지 않는다. |
| L.1 | 로컬 확장 훅 | 공용 git 디렉터리(`git rev-parse --git-common-dir`)의 `hooks/pre-commit.local`이 실행 가능하면 실행하고, 0이 아닌 종료 코드면 커밋을 막는다. 실행 가능한 파일이 없으면 아무것도 하지 않는다. 확장은 스테이징을 바꾸면 안 되며, 실행 전후로 인덱스가 달라지면 커밋이 막힌다. 저장소에 두지 않는 컴퓨터별 검사를 붙이는 자리이며 저장소는 그 내용을 정하지 않는다. 모든 연결된 작업 트리가 같은 파일을 쓴다. |

C.6, C.9, C.11, C.12는 staged diff에 추가된 코드만 확인한다. 전체 문서·소스 검사는 `cargo test -p tasty-doc-guards`로 실행한다. 번역 키 정합 검사는 별도이며 [i18n](i18n.md)에 실행 방법이 있다.

### 커밋 시점에서 push 시점으로 옮긴 검사

pre-commit은 Cargo를 부르지 않는다. 예전 pre-commit의 세 검사는 pre-push의 검사가 이어받는다.

| pre-push | 예전 pre-commit 검사 | 달라진 점 |
|---|---|---|
| B.19 | `cargo fmt --check`(staged Rust 파일이 있을 때) | 조건 없이 작업 트리 전체와 workspace 밖 크레이트를 검사한다. |
| B.7 | `no_todo_file_citation` | doc-guards 전체에 이 시험이 들어 있다. |
| B.9 | staged 내용과 `develop` 공통 조상의 플러그인 버전 비교 | 원격의 기존 tip과 push할 tip을 비교한다. 새 ref는 비교할 원격 버전이 없어 0건이고, 같은 범위의 다른 커밋이 올린 증가가 중간 커밋의 누락을 가린다. |

검사가 push 시점으로 늦어지므로 형식·문서 참조·버전 문제는 커밋할 때 드러나지 않는다. 원격 확장에 맡기면 커밋된 트리만 검사하므로 커밋하지 않은 작업 트리 상태는 대상이 아니다. `develop`에 반영된 커밋마다 플러그인 증가가 들어 있다는 보장은 아래 병합 단계의 fixup과 커밋별 검사가 맡는다. 같은 검사를 커밋 전에 돌리려면 `cargo fmt --check`, `cargo test -p tasty-doc-guards --test no_todo_file_citation`, `bash scripts/check-plugin-version-bump.sh --staged --base <기준>`을 직접 실행한다.

플러그인 버전 검사는 파일 경로로 대상을 미리 제한하지 않는다. 공용 라이브러리나 vendor 의존성 변경도 플러그인에 영향을 줄 수 있기 때문이다. 검사 스크립트가 실제 의존 관계를 확인한다.

### lane 작업 트리의 플러그인 버전 증가

`develop`에 반영된 커밋마다 플러그인 내용 변경과 그 patch 증가를 같은 커밋에 담는 정책은 그대로다. 여러 lane이 병렬로 작업해 병합 담당이 차례로 합치는 경우에는 증가를 병합 단계가 붙일 수 있다. 여러 lane이 같은 플러그인의 버전 줄을 각자 올리면 rebase 때마다 `Cargo.toml`·`tasty-plugin.toml`·`Cargo.lock`의 같은 줄에서 충돌하기 때문이다.

lane은 플러그인 버전 줄을 건드리지 않고, 병합 담당이 아래 절차로 커밋마다 증가를 붙인다. 커밋 훅은 플러그인 버전을 검사하지 않으므로 lane 작업 트리에 따로 설정할 것은 없다.

B.9는 커밋마다 검사하지 않는다. 원격의 기존 ref와 push할 끝 커밋을 `--range <원격 커밋> <로컬 커밋>`으로 한 번 비교해, push 범위 전체에서 증가가 빠진 플러그인을 막는다. 같은 범위 안의 다른 커밋이 이미 올렸다면 중간 커밋의 누락은 드러나지 않고, 새 ref는 비교할 원격 버전이 없어 건너뛴다. 따라서 `develop`에 반영된 커밋마다 증가가 들어 있다는 보장은 아래 병합 단계의 커밋별 검사가 맡는다.

병합 담당은 lane 작업 트리에서 lane 브랜치를 기준 위로 rebase하면서 커밋마다 버전을 붙이고, 그 뒤 `develop`에 반영할 커밋을 하나씩 검사한다.

```sh
git rebase --exec 'bash scripts/plugin-bump-fixup.sh' <기준>
for c in $(git rev-list --reverse <기준>..HEAD); do
    bash scripts/check-plugin-version-bump.sh --range "$c^" "$c" || exit 1
done
```

rebase 중 `Cargo.toml`·`tasty-plugin.toml`·`Cargo.lock`의 플러그인 버전 줄이 충돌하면 기준 쪽 값으로 푼다. 기준에는 먼저 반영된 lane의 증가가 들어 있고, 이 커밋에 필요한 증가는 이어서 도는 fixup 스크립트가 다시 붙인다.

exec 에는 fixup 스크립트만 넣는다. 커밋별 시험은 exec 밖에서 실행한다. 이유와 방법은 [자체 검증](self-verification.md#커밋별로-검사할-때)에 있다.

amend 때 도는 pre-commit은 플러그인 버전을 보지 않는다. fixup이 합친 뒤 같은 범위를 다시 검사하고, 이어지는 커밋별 검사가 반영 범위를 확인한다.

`scripts/plugin-bump-fixup.sh`는 HEAD 커밋을 부모와 비교한다. 판정은 `check-plugin-version-bump.sh --range HEAD^ HEAD --violations-out <파일>`을 그대로 쓴다.

- 올려야 할 플러그인마다 `Cargo.toml`과 `tasty-plugin.toml`의 첫 `version` 줄을 같은 값으로 patch +1 한다. 목록 전체를 먼저 확인해, 어느 플러그인이든 두 값이 다르거나 `MAJOR.MINOR.PATCH` 숫자 형식이 아니면 파일을 고치기 전에 멈춘다.
- `cargo metadata --offline`으로 `Cargo.lock`을 갱신한다. 올린 패키지의 version 줄 말고 다른 줄이 바뀌면 멈춘다.
- `git commit --amend --no-edit`로 HEAD 커밋에 합친다. amend도 pre-commit을 거친다. 합친 뒤 같은 범위를 다시 검사한다.
- 파일을 고친 뒤 lock 갱신이나 amend에서 실패하면, 고친 파일을 HEAD 내용으로 되돌리고 끝낸다. 추적 파일은 시작할 때처럼 깨끗하다. 재검사가 실패한 경우만 증가가 이미 HEAD에 합쳐져 있다.
- 이미 올라가 있거나 플러그인 내용 변경이 없으면 아무것도 하지 않는다.
- 커밋하지 않은 추적 파일 변경이 있거나, merge 커밋이거나, 검사기가 판정 불가(2)를 내면 커밋을 바꾸지 않고 멈춘다.

종료 코드는 완료나 할 일 없음 0, 실패 1, 판정 불가 2다. 0이 아니면 rebase가 그 커밋에서 멈춘다. 그 자리에서 다음 중 하나로 처리한다.

- 이어 가기: 출력한 원인을 고친다. 커밋 내용이 원인이면(예: 두 version이 어긋남) 파일을 고쳐 `git commit -a --amend --no-edit`로 그 커밋에 넣는다. 훅 실패처럼 커밋 밖이 원인이면 그것을 고친다. 그다음 `bash scripts/plugin-bump-fixup.sh`를 다시 실행해 0을 확인하고 `git rebase --continue`를 실행한다.
- 그만두기: `git rebase --abort`로 rebase 전 커밋과 트리로 돌아간다.
- `git status --porcelain --untracked-files=no`에 수정이 남아 있다면(되돌리기 실패를 알린 경우) 다시 실행하기 전에 `git restore --source=HEAD --staged --worktree -- .`로 버린다. 남은 수정이 있으면 fixup은 판정 불가(2)로 거절한다.

`tests/plugin_bump_fixup.rs`가 amend 훅 실패와 뒤쪽 플러그인의 version 불일치에서 트리가 깨끗하게 남는지, 이어 가기와 그만두기가 실제로 되는지 rebase 중에 확인한다.

lane의 커밋 하나하나가 각자 patch +1을 받는다. 같은 플러그인을 바꾼 커밋이 여럿이면 그 수만큼 올라간다. lane이 이미 올린 커밋은 그대로 둔다. 그러나 lane이 버전 줄을 직접 바꾸면 rebase 충돌이 다시 생기므로, lane 작업 트리에서는 버전 줄을 건드리지 않는다.

## pre-push

원격 확장이 설치돼 있으면 아래 검사를 확장에 맡긴다([원격 확장 위임](#원격-확장-위임)). 없으면 먼저 push할 커밋의 플러그인 버전을 검사한다. 실패하면 컴파일을 시작하지 않고 중단한다. 통과하면 아래 순서대로 CI의 빠른 스크립트 검사(B.11~B.19), 빌드, 문서, 소스 가드를 검사한다. 검사 중 하나가 실패해도 나머지는 실행하여 오류를 한 번에 확인할 수 있다. 하나라도 실패하면 훅이 종료 코드 1로 끝나 push가 중단된다.

Git은 훅에 `GIT_DIR`, `GIT_COMMON_DIR`, `GIT_INDEX_FILE` 같은 저장소 환경을 전달할 수 있다.
pre-push는 먼저 원 저장소와 로그 위치를 확정하고, 각 검사를 실행하는 서브셸에서
`git rev-parse --local-env-vars`가 열거한 변수만 해제한 뒤 원 저장소를 작업 디렉터리로 고정한다.
B.9의 명시 ref 조회는 같은 저장소를 읽되, Cargo·도구·시험이 만드는 다른 Git 저장소에는
push 저장소의 경로를 전달하지 않는다. 이는 [Git 훅의 저장소 환경 규칙](https://git-scm.com/docs/githooks#_description)을 따른다.
부모 Git 프로세스의 환경은 바뀌지 않으며 사용자 HOME/PATH와 검사 argv·실패 처리도 유지한다.
`githooks_are_pinned`의 일회용 저장소 회귀는 이 경계를 검사한다. fixture의 Cargo 대역 성공은
실제 빌드·문서 검사 통과를 뜻하지 않는다.

| ID | 검사 |
|----|------|
| B.9 | `scripts/check-plugin-version-bump.sh --range <원격 커밋> <로컬 커밋>`으로 원격에 게시된 플러그인 버전과 비교한다. 의존 폐포를 모든 target에 대해 오프라인으로 읽으므로 모든 target의 의존을 받아 둔 상태(`cargo fetch --locked`)를 전제로 한다. 받지 않았으면 판정 불가로 멈춘다. |
| B.11 | `cargo build --locked -p tasty-doc-guards --bin mask-source --bin strip-cfg-test`. B.12~B.17이 쓰는 판정기를 먼저 빌드한다. |
| B.12 | `bash scripts/check-file-size.sh` (파일 SLOC 상한, `complexity-check.yml`과 같은 명령) |
| B.13 | `bash scripts/check-frozen-sum-ratchet.sh` (동결 명부의 SLOC 총합 래칫, `complexity-check.yml`과 같은 명령) |
| B.14 | `bash scripts/check-intent-discipline.sh` (`script-gates.yml`과 같은 명령) |
| B.15 | `bash scripts/check-allow-reason.sh` (`script-gates.yml`과 같은 명령) |
| B.16 | `bash scripts/check-shared-walk-ratchet.sh` (`script-gates.yml`과 같은 명령) |
| B.17 | `bash scripts/check-core-writer-ratchet.sh` (`script-gates.yml`과 같은 명령) |
| B.18 | `bash scripts/check-shell-assets.sh`로 추적 셸 자산 전체를 검사한다. CI와 달리 `install-shellcheck.sh`로 도구를 받지 않으며, 도구가 없으면 종료 코드 2로 실패한다. staged 파일만 보는 A.3와 구분한다. |
| B.19 | `cargo fmt --check`와 `cargo fmt --check --manifest-path crates/tasty-plugin-sdk-wasm/Cargo.toml`. 작업 트리 전체를 본다. 둘 중 하나만 실패해도 실패한다. |
| B.4 | `cargo clippy --workspace --all-targets -- -D warnings`로 워크스페이스의 개발 빌드·테스트 코드 컴파일과 lint를 함께 검사한다. workspace 멤버의 rustc·Clippy lint 경고는 하나라도 실패이며 CI clippy 단계와 같은 기준이다. Cargo 자체 메시지(future-incompat 보고, build script의 `cargo:warning`)는 `-D warnings`가 바꾸지 않아 실패가 아니다. 훅을 실행하는 호스트의 기본 feature·기본 타깃으로 잰다. |
| B.8 | `cargo check --workspace --release --locked` |
| B.6 | `cargo check --no-default-features` |
| B.7 | `cargo test -p tasty-doc-guards`로 문서와 소스만 읽는 가드를 실행한다. `TASTY_PAGE_DIR`가 없으면 `scripts/fetch-design-source.sh`로 `crates/tasty-design-tokens/dtcg/SOURCE` 커밋의 tasty-page를 공용 `.git/design-source/<SOURCE 커밋>`에 받아 넘긴다(네트워크 필요). |
| B.10 | `cargo test -p tasty --lib --locked --no-fail-fast -- source_guards::`로 실제 IPC·플러그인 값과 팝업·무대 등록표를 사용하는 루트 lib 가드를 실행한다. 종료 코드가 0이어도 로그에 `test source_guards::… ... ok` 줄이 없으면 실패한다. |
| R.1 | 원격 확장 위임. 공용 git 디렉터리의 `hooks/pre-push.remote`가 있으면 위 검사를 이 머신에서 돌리지 않고 확장에 맡긴 뒤 결과 줄로 판정한다([원격 확장 위임](#원격-확장-위임)). |

기본 feature의 개발 빌드·테스트 코드 컴파일 검사는 Clippy 한 번으로 수행한다.
같은 타깃에 대한 `cargo check --workspace --all-targets`는 중복 실행하지 않는다.
release와 headless는 컴파일 조건이 달라 각각 검사한다. 문서 가드는
[빌드 프로필](build.md#빌드-프로필-3종)의 패키지별 최적화를 적용하며 전체 항목을 실행한다.
B.4는 두 패키지의 가드 코드를 컴파일한다. B.7은 `tasty-doc-guards`의 문서 검사와
독립 소스 가드를 실행한다. 독립 소스 가드는 제품 파일을 읽는 lib 시험이라 본체를 빌드할
필요가 없다. B.10은 루트 lib의 `source_guards::`를 골라 실제 IPC·플러그인 값과
팝업·무대 등록표를 검사하는 제품 가드를 실행한다.
필터는 부분 일치이고 맞는 시험이 없어도 Cargo는 0으로 끝나므로, B.10은 모듈 경로로 통과한 시험이 있는지 확인한다. 모듈 안의 일부 시험만 사라진 경우는 이 확인으로 찾지 못한다.

B.9는 Git이 전달한 ref별 커밋을 검사한다. 원격 커밋을 로컬에서 찾지 못하면 `git fetch`가 필요하다. 새 ref는 비교할 원격 버전이 없고 삭제할 ref는 올릴 내용이 없으므로 B.9를 생략한다. ref별 검사·생략 수는 로그에 남는다.

훅을 직접 실행하면 Git의 ref 정보가 없어 B.9를 생략했다고 표시한다. B.9는 표의 명령으로 따로 실행할 수 있다. push할 ref가 없으면 빌드도 생략한다.

원격 확장이 없으면 빌드·문서 검사는 현재 작업 트리에서 실행한다. 따라서 다른 커밋을 지정해 push하거나 미커밋 변경이 있는 경우에는 push할 커밋의 빌드를 검증한 것으로 볼 수 없다. 원격 확장이 있으면 push할 커밋 자체를 검사한다.

### 원격 확장 위임

빌드를 다른 머신에서 돌리는 개발 환경을 위한 확장점이다. 저장소는 확장의 내용(어느 머신·어떤 도구로 돌릴지)을 정하지 않는다. 확장이 없는 머신(다른 기여자, CI)에서는 지금처럼 같은 목록을 로컬에서 돈다. 검사 목록은 훅 안의 `BUILD_ITEMS` 하나이고, 로컬 실행과 원격 실행이 같은 훅 파일을 돈다.

- 설치: 공용 git 디렉터리(`git rev-parse --git-common-dir`)의 `hooks/pre-push.remote`에 실행 파일을 둔다. 모든 연결된 작업 트리가 같은 파일을 쓴다. 확장을 꼭 써야 하는 머신은 `git config tasty.prePushRemote required`로 표시해 두면 확장이 없어졌을 때 로컬로 돌지 않고 push를 막는다. 이 설정은 검사를 늘리기만 하고 끄지는 못한다.
- 호출: 훅이 `pre-push.remote <결과 파일> <요청 ID> <원격 이름> <원격 URL> <커밋>...`로 부르고, stdin에 커밋 기준으로 정규화한 ref 줄을 준다. 확장은 커밋마다 그 커밋을 깨끗이 체크아웃한 곳에서 그 커밋의 `.githooks/pre-push`를 돌린다. 그 커밋의 ref 줄이 있으면 그 줄을 stdin으로 준 Git 호출 꼴(B.9 포함), 없으면 직접 실행 꼴이다. 이때 환경 변수 `PRE_PUSH_REQUEST_ID`에 요청 ID를 넘긴다. 훅은 이 값을 결과 줄에 적으며, 이 값만으로 건너뛰는 검사는 없다. 아래 묶음 값과 함께 주면 한 묶음만 돌지만 그 실행은 언제나 실패로 끝난다.
- 결과: 모든 실행의 끝에 훅이 `PRE_PUSH_ITEM`·`PRE_PUSH_RESULT` 줄을 stdout에 찍는다. 각 검사의 출력은 검사별 로그 파일로 가므로 결과 줄과 섞이지 않는다. 확장은 이번 요청 ID가 붙은 줄만 결과 파일에 옮긴다.
- 묶음: 확장은 한 커밋을 한 번에 돌리거나, 컴파일하지 않는 검사(`nocompile`: B.9·B.18·B.19)와 컴파일하는 검사(`compile`: 나머지, B.12~B.17은 B.11이 빌드한 판정기를 읽으므로 여기에 든다)로 나눠 다른 자리에서 돌릴 수 있다. 나눌 때는 맡긴 실행에 `PRE_PUSH_ITEM_GROUP=nocompile` 또는 `compile`을 준다. 훅은 이 값을 `PRE_PUSH_REQUEST_ID`가 있을 때만 받고, 없이 주거나 두 이름 밖이면 검사를 시작하지 않고 막는다. 결과 줄의 `group=`이 실행한 묶음(`all`·`nocompile`·`compile`)이다. 한 묶음만 돈 실행은 검사가 모두 통과해도 결과 줄을 찍은 뒤 0이 아닌 종료 코드로 끝난다. 확장은 종료 코드가 아니라 결과 줄을 옮기고 판정은 맡긴 쪽 훅이 결과 줄로 하므로, 확장이 없는 머신에서 두 값을 주고 push해도 push는 통과하지 않는다. 훅은 `PRE_PUSH_REQUEST_ID`·`PRE_PUSH_ITEM_GROUP`을 자기 입력으로만 쓰고 각 검사에는 넘기지 않는다(검사 안의 시험이 부르는 훅이 그 값을 물려받지 않게). 묶음별 행 구분은 `BUILD_ITEMS` 각 행의 마지막 칸이 정본이다.
- 판정: 커밋마다 결과가 `all` 하나이거나 `nocompile`·`compile` 하나씩이어야 하고, 항목 줄은 모두 결과 줄이 있는 묶음에 속해야 하고, 묶음마다 결과 줄이 이번 요청·이번 push의 커밋·트리·ref 줄·실행 중인 훅과 맞고, 원격 작업 트리가 검사 전후로 커밋과 같았고, 그 묶음 목록의 검사가 순서대로 모두 통과했을 때만 push한다. 확장의 종료 코드가 0이 아니거나(전송 실패, 원격 칸 없음), 결과 파일이 없거나, 커밋 하나라도 어긋나면 전체를 막는다. 정확한 조건은 훅의 R.1 구역(`verify_result_file_lines`·`verify_remote_result`·`verify_group_result`)이 정본이다.
- 막는 설치 상태: 공용 git 디렉터리를 찾지 못함, 확장 파일이 있지만 실행할 수 없음, 확장이 맡긴 실행 안에 다시 확장이 있음(되풀이 위임).
- 훅 판: 위임하기 전에 push할 커밋마다 그 커밋의 `.githooks/pre-push`가 지금 도는 훅 파일과 같은지 본다. `core.hooksPath`가 다른 작업 트리를 가리켜 훅 판이 다르거나, 훅 판이 서로 다른 커밋 여럿을 한 번에 push하면 막힌다. 훅을 바꾼 커밋은 그 훅이 도는 작업 트리에서 push한다.
- 훅 판이 다른 커밋의 push: 도는 훅은 `core.hooksPath`가 가리키는 파일 하나이므로, `main`·release hotfix tip이나 옛 커밋에 붙이는 태그처럼 지금 훅과 판이 다른 커밋은 확장이 있으면 언제나 막힌다. 이런 push는 그 push 동안만 확장을 내려 로컬 실행으로 돌린다. 공용 git 디렉터리의 `hooks/pre-push.remote`를 다른 이름으로 옮기고, `tasty.prePushRemote`가 `required`이면 `git config --unset tasty.prePushRemote`로 지운 뒤 push하고, 끝나면 둘을 되돌린다. 로컬 실행은 지금 작업 트리에서 검사하므로 push할 커밋을 체크아웃한 깨끗한 작업 트리에서 push한다. 이 절차를 대신하는 환경 변수는 없다.
- ref 줄: 주석 태그처럼 커밋이 아닌 객체는 커밋으로 풀어 맡기고, 풀 수 없으면 막는다. 같은 커밋을 가리키는 ref 여럿은 한 번만 맡긴다. 삭제할 ref는 이 머신의 B.9가 생략을 기록한다(빌드 도구를 부르지 않는다). 삭제만 하는 push와 직접 실행은 HEAD를 B.9 없이 맡긴다. push할 ref가 없으면 지금처럼 아무것도 하지 않는다.
- 원격 쪽 B.9는 Git이 넘긴 원격 커밋이 원격 체크아웃에도 있어야 한다. 없으면 B.9가 그 커밋을 찾지 못해 실패하고 push가 막힌다. B.9는 판정기 빌드(B.11)보다 먼저 돌아 판정기가 없는 새 체크아웃에서는 test 전용 범위를 빼지 못해 넓게 비교하고, 모든 target의 의존(`cargo fetch --locked`)을 받아 두지 않은 체크아웃에서는 판정 불가로 멈춘다.
- 이 판정은 설치된 확장과 확장이 쓰는 원격 실행 경로를 신뢰한다는 전제 위에 있다. 확장이 결과 줄을 꾸며 내는 것은 막지 못한다.

`scripts/tests/pre-push-remote.sh`가 일회용 저장소와 실제 Git으로 정상 위임과 거절 경우를 확인한다. 확장 대역은 push할 커밋을 복제해 그 커밋의 훅을 돌린다. 일회용 저장소는 이 저장소처럼 `.gitattributes`로 줄바꿈을 LF로 고정한다. 그래야 `core.autocrlf=true`인 Windows에서도 복제한 훅이 CRLF로 바뀌지 않아, 훅 판 대조와 원격 쪽 실행이 다른 OS와 같다. 실행 비트를 지우지 못하는 OS(Windows)에서는 '실행할 수 없는 확장' 경우를 `skip` 줄로 남기고 건너뛴다. `githooks_are_pinned` 시험이 이 스크립트를 실행한다.

### 실행 시간과 로그

B.11~B.19는 빌드가 필요 없거나 판정기만 빌드하는 검사다. 2026-11-17 20코어 aarch64 Linux에서 판정기가 이미 빌드된 상태로 한 번씩 잰 값은 B.11 0.1초, B.12 4.1초, B.13 1.1초, B.14 1.2초, B.15 8.0초, B.16 0.6초, B.17 1.4초, B.18 6.6초, B.19 5.8초다.

각 검사는 `시작: 플러그인 버전`, `통과: 플러그인 버전 (1초)`처럼 이름과 상태·소요 시간을 표시하고 마지막에 전체 시간을 요약한다. 검사 ID는 진행·요약 문구에 붙이지 않으며 문서와 로그 파일을 연결하는 용도로 사용한다. 최초 빌드나 소스 변경 후에는 분 단위로 걸릴 수 있으며, 캐시가 있으면 짧아진다. 개발 빌드, release 빌드, headless 빌드는 설정이 달라 각각 검사한다.

B.10은 루트 크레이트를 시험 프로필로 따로 컴파일하므로 루트 소스를 바꾼 push에서 다른 검사보다 오래 걸린다. 2026-11-08 20코어 aarch64 Linux에서 `CARGO_BUILD_JOBS=4`로, 다른 빌드가 함께 돌아 load가 44.85~62.82인 상태에서 잰 값이다. `src/lib.rs` 내용을 바꾼 뒤 B.10은 91~187초(3회), 변경이 없으면 13초(1회)였다. 시험 프로필 산출물이 없으면 처음 실행에 빌드만 13분 39초(1회, load 30대)가 더 걸렸다.

로그는 `git rev-parse --git-path hook-logs`가 가리키는 디렉토리 아래 실행별 폴더에 저장한다. `B.4.log`처럼 검사 ID별 전체 출력과 `summary.log`를 확인할 수 있다. 실패하면 마지막 60줄과 전체 로그 경로를 표시한다. 이전 로그는 자동으로 삭제하지 않으며 필요 없으면 해당 실행 폴더를 지워도 된다.

검사 결과는 출력의 마지막 명령이 아니라 검사 명령 자체의 종료 코드로 결정한다. 로그 저장이나 요약 출력이 성공해도 실패한 검사가 통과로 바뀌지 않는다.

## pre-merge-commit

fast-forward가 아닌 merge 커밋 중 역병합과 승격이 아닌 것을 막는다([merge 커밋 판정](#merge-커밋-판정)). 차단되면 `git merge --abort`로 현재 merge를 취소한다. 작업 브랜치에서 `git rebase <대상-브랜치>`를 실행한 뒤 대상 브랜치로 전환해 `git merge --ff-only <작업-브랜치>`로 반영한다.

충돌한 merge는 이 훅 대신 충돌 해결 후 실행하는 `git commit`의 pre-commit M.1에서 같은 판정으로 확인한다. 충돌을 해결할 때는 양쪽 변경이 필요한 이유를 확인하고 내용을 합친다.

### merge 커밋 판정

pre-merge-commit과 M.1은 `scripts/lib/merge-policy.sh`의 `merge_commit_allowed`로 판정한다. 합치는 커밋을 포함하는 장기 브랜치(출처) 가운데 하나라도 아래 다섯 경우에 해당하면 허용한다.

| 현재 브랜치 | 출처 브랜치 |
|---|---|
| `release` | `main` |
| `develop` | `main` |
| `develop` | `release` |
| `release` | `develop` |
| `main` | `release` |

- 현재 브랜치는 `HEAD`가 가리키는 브랜치 이름이다. detached HEAD에서는 거부한다.
- 합치는 커밋은 M.1에서는 `MERGE_HEAD` 파일에서 읽는다. pre-merge-commit이 실행될 때는 Git이 `MERGE_HEAD`를 아직 쓰지 않으므로, `git merge`가 합치는 커밋마다 넘기는 `GITHEAD_<커밋>` 환경 변수에서 읽는다(Git 2.43.0에서 확인).
- 출처는 합치는 커밋을 포함하는(그 커밋이 tip이거나 조상인, `git merge-base --is-ancestor`) `develop`·`release`·`main`이다. 장기 브랜치마다 로컬 브랜치와 `origin/<이름>` 중 있는 것을 모두 보고, 그중 하나라도 커밋을 포함하면 그 브랜치를 출처로 인정한다. 둘 다 공유 장기 브랜치의 기록이므로 로컬 브랜치가 `origin`보다 뒤처져도 `origin` 쪽 커밋을 합칠 수 있다. `origin`에서도 `develop`·`release`·`main` 이름만 보므로 `origin/<작업 브랜치>`는 출처가 되지 않는다. 둘 다 없는 브랜치는 출처 후보에서 빠진다.
- 그래서 `develop`에서 고른 과거 시점을 `release`에 비-fast-forward로 합치거나 `release`의 과거 시점을 `main`에 합칠 수 있다. 해시로 지정해도 결과는 같다. 커밋이 장기 브랜치 둘에 있으면 그중 하나라도 허용 방향이면 허용한다.
- 어느 장기 브랜치에도 없는 커밋(작업 브랜치 tip, 갈라진 원격 사본 등)은 출처가 없어 거부한다.
- 커밋 두 개 이상을 한 번에 합치는 merge, 합치는 커밋을 `MERGE_HEAD`와 `GITHEAD_*` 어디에서도 찾지 못한 경우는 거부한다.
- 판정 파일이 없는 트리에서는 모든 merge 커밋을 막는다.

`scripts/tests/merge-policy.sh`가 판정 표 전체와 일회용 저장소의 실제 merge를 확인한다. 일회용 저장소에는 이 저장소의 pre-commit·pre-merge-commit을 설치하고, pre-commit의 다른 검사가 부르는 검사 스크립트는 항상 성공하는 대역으로 바꾼다. 확인하는 경우는 허용 다섯 방향, 장기 브랜치의 과거 시점, 장기 브랜치 둘에 있는 커밋, 로컬 브랜치 없이 `origin/`만 있는 경우, 로컬 브랜치가 `origin`보다 뒤처진 경우(역병합과 과거 시점 승격), `origin/<작업 브랜치>`에만 있는 커밋, 작업 브랜치 tip(이름과 해시), detached HEAD, 여러 커밋 merge, merge 상태가 아닌 판정, merge가 아닌 커밋의 pre-commit 통과, 충돌을 해결한 merge의 pre-commit 판정이다. `githooks_are_pinned` 시험이 이 스크립트를 실행한다.

## 검사 추가와 검증

pre-commit에 검사를 추가할 때는 `check_*` 함수를 만들고 `CHECKS` 배열에 등록한다. 실패는 `fail` 또는 `FAIL=1`로 기록한다. 안내만 필요한 경우에는 `yellow`로 출력하고 실패 상태를 바꾸지 않는다.

`crates/tasty-doc-guards/tests/githooks_are_pinned.rs`는 훅 파일, 검사 ID, 이 문서의 표, pre-commit 실행 목록이 일치하는지 확인한다. 검사 ID는 훅의 구분선 바로 아래 주석에서 읽는다. 수정 후에는 `cargo test --locked -p tasty-doc-guards --test githooks_are_pinned`를 실행한다.
