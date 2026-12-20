# 브랜치 전략

이 레포는 `develop`, `release`, `main` 세 브랜치로 개발 중인 커밋, 릴리스 후보, 배포된 버전을 나눈다. 세 브랜치의 이력은 한 줄이다. 모든 커밋은 `develop`에 먼저 들어가고, `release`와 `main`은 `develop`에 이미 있는 커밋으로 fast-forward만 한다. merge 커밋은 만들지 않는다(2026-12-15 결정). 이 문서가 브랜치 규칙의 정본이다. 다른 레포가 이 규칙을 따르는지는 그 레포의 문서에 적는다.

릴리스 단계별 명령은 [릴리스 절차](release.md), 브랜치별로 도는 검사는 [CI 가이드](ci-gates.md), 커밋과 merge를 막는 훅은 [Git 훅](git-hooks.md)에 있다.

## 브랜치

| 브랜치 | 뜻 | 움직이는 방법 |
|---|---|---|
| `develop` | 개발 중인 버전. 통합 브랜치이며 GitHub 기본 브랜치다 | 작업 브랜치가 CI를 통과하면 fast-forward로 반영한다. 기능, 버그 수정, 릴리스 후보의 수정, 버전 커밋이 모두 여기에 먼저 들어간다 |
| `release` | 릴리스 후보 | `develop`에서 고른 커밋으로 fast-forward한다. 직접 커밋하지 않는다 |
| `main` | 배포된 버전. 릴리스 태그(`v*`)는 `main`의 커밋에만 붙인다 | 릴리스할 `release` 커밋으로 fast-forward한다. 직접 커밋하지 않는다 |

그래서 `main`은 늘 `release`의 조상이거나 같은 커밋이고, `release`는 늘 `develop`의 조상이거나 같은 커밋이다.

`develop`이 GitHub 기본 브랜치이므로 새 clone의 기본 checkout, PR의 기본 base, `schedule`·`workflow_dispatch`로 도는 워크플로의 기본 ref는 `develop`이다.

## 작업 브랜치와 develop 반영

- 작업 브랜치는 `develop`에서 갈라 `develop` 위로 rebase한다. 반영은 `git merge --ff-only <작업-브랜치>`로 한다. 작업 브랜치를 merge 커밋으로 합치지 않는다.
- 반영하기 전에 작업 브랜치의 커밋을 하나로 합친다(squash, 2026-12-20 결정). 무엇이 작업 하나인지와 합친 커밋의 메시지는 [커밋 컨벤션](commit-convention.md#단위--develop의-한-커밋--한-작업)이 정한다. 방법은 아래에 있다.
- `develop`·`release`·`main`에 들어간 커밋은 다시 쓰지 않는다. 작업 브랜치는 이미 push했더라도 `develop`에 반영하기 전에 합치고 rebase할 수 있다.
- 외부 기여 PR의 base는 `develop`이다.
- 플러그인 patch 증가는 `develop`에 반영하는 커밋, 곧 합친 커밋에 들어간다. 여러 작업 브랜치를 병렬로 진행할 때 병합하면서 붙이는 방법은 [작업 브랜치의 플러그인 버전 증가](git-hooks.md#작업-브랜치의-플러그인-버전-증가)에 있다.

커밋하지 않은 변경이 없는 작업 브랜치에서 다음 순서로 합치고 반영한다. 커밋이 이미 하나면 처음 두 명령은 건너뛴다.

```sh
git reset --soft "$(git merge-base develop HEAD)"   # 갈라진 지점 뒤의 커밋을 풀고 변경은 staged로 남긴다
git commit                                         # 작업 전체의 변경을 적은 커밋 하나
git rebase develop
git rev-list --count develop..HEAD                 # 1이어야 한다
```

rebase까지 끝난 이 커밋이 `develop`에 반영할 커밋이다. 이 커밋에서 검사한 뒤 `develop`에서 `git merge --ff-only <작업-브랜치>`를 실행한다. 그사이 `develop`이 움직여 fast-forward가 안 되면 다시 rebase하고 새 커밋에서 검사한다.

## release 승격

1. `release`를 `develop`에서 고른 커밋으로 fast-forward하고(`git merge --ff-only <커밋>`) push한다. `develop`의 끝이 아닌 과거 커밋을 골라도 된다.
2. 그 릴리스 후보에서 실제 실행 검증을 한다. 검증에서 찾은 버그는 `develop`에 고쳐 넣고 `release`를 그 커밋으로 다시 fast-forward한다. `release`에 직접 커밋하지 않는다.
3. 본체 버전, README 배지, CHANGELOG, 릴리스 노트를 담은 버전 커밋을 `develop`에 만들고 `release`를 그 커밋으로 fast-forward한다([릴리스 절차](release.md)).

버전 커밋은 `develop` 끝에 만들므로 릴리스에는 그때까지 `develop`에 들어온 커밋이 모두 들어간다. 후보를 고른 뒤에 `develop`에 들어온 커밋도 포함된다.

## main과 태그

릴리스 노트는 태그 커밋의 본문에서 만들므로 태그는 버전 커밋에 붙인다. 명령은 [릴리스 절차 §5](release.md#5-태그--push)에 있다.

1. `develop`에 만든 버전 커밋을 push하고, `release`를 그 커밋으로 fast-forward해 push한다. 그 SHA를 남기고, 그 SHA의 Build Check 세 잡이 성공할 때까지 기다린다([릴리스 단계](release.md#릴리스-단계)). 실패하면 고침과 새 버전 커밋을 `develop`에 넣고 `release`를 다시 fast-forward해 그 새 SHA로 다시 기다린다.
2. 세 잡이 성공하면 로컬 `main`을 그 SHA로 fast-forward하고(`git merge --ff-only <sha>`) 그 SHA에 태그를 붙인다(`git tag -a vX.Y.Z <sha>`). push 직전에 `main` 끝·태그 대상·`origin/release` 끝이 그 SHA와 같은지 확인하고, `main`과 태그를 한 번에 push한다(`git push --atomic origin main vX.Y.Z`). `--atomic`이라 하나라도 거부되면 둘 다 갱신되지 않는다. 기다리는 사이 `release`가 다른 커밋으로 움직여 끝이 다르면 push하지 않고, 그 새 SHA로 세 잡 확인부터 다시 한다.
3. 태그 push가 릴리스 워크플로(`release.yml`)를 시작한다. `create-release` 잡은 태그 커밋이 `origin/main`의 조상인지 먼저 확인하고, 아니면 실패한다. `main`에 반영하지 않은 커밋에 태그를 붙여도 릴리스되지 않는다.

릴리스가 끝나면 `release`와 `main`은 같은 버전 커밋이고 `develop`은 그 커밋을 이미 담고 있다. 릴리스 뒤에 브랜치를 맞추는 단계는 없다.

## hotfix

배포된 버전의 급한 수정도 같은 길로 낸다. `main`에서 갈라 고치는 별도 경로는 없다.

1. 수정을 `develop`에 반영한다.
2. `develop`에 버전 커밋을 만들고 `release`와 `main`을 그 커밋으로 fast-forward해 태그를 붙인다([release 승격](#release-승격), [main과 태그](#main과-태그)).

그래서 hotfix 릴리스에는 그 수정만이 아니라 버전 커밋까지 `develop`에 들어온 커밋이 모두 들어간다.

## merge 커밋을 만들지 않는다

`develop`·`release`·`main` 어디에도 merge 커밋을 만들지 않는다. 허용하는 예외는 없다. 브랜치를 옮기는 방법은 fast-forward(`git merge --ff-only`) 하나다.

- 작업 브랜치가 `develop`보다 뒤처져 fast-forward가 안 되면 작업 브랜치를 `develop` 위로 rebase한다. 반영하는 순서는 [작업 브랜치와 develop 반영](#작업-브랜치와-develop-반영)에 있다.
- `release`나 `main`이 fast-forward되지 않으면 그 브랜치에 `develop`에 없는 커밋이 있는 것이다. 그 커밋을 merge로 합치지 않는다. 릴리스를 멈추고 그 커밋이 왜 생겼는지부터 확인한다.
- 다른 브랜치의 커밋을 cherry-pick으로 `release`나 `main`에 넣지 않는다. cherry-pick한 커밋은 해시가 달라 다음 fast-forward가 되지 않는다.

`pre-merge-commit`과 pre-commit의 M.1이 merge 커밋을 모두 막는다. 현재 브랜치와 합치는 브랜치가 무엇이든 결과는 같다. fast-forward에는 두 훅이 관여하지 않는다. 훅의 동작과 시험은 [Git 훅](git-hooks.md#pre-merge-commit)에 있다.

## 버전

- 본체 버전은 `develop`의 버전 커밋에서 올린다. `release`와 `main`은 그 커밋으로 fast-forward하므로 세 브랜치의 버전은 따로 맞출 것이 없다. 두 README 배지와 `Cargo.toml`은 같은 커밋에서 바뀌므로 어느 브랜치에서든 `readme_badge_parity`가 통과한다.
- 플러그인 patch 버전은 `develop`에 반영할 때 올린다.

## CI

`develop`·`release`·`main` push와 이 세 브랜치를 base로 한 PR에서 같은 검사가 돈다. 예외로 `test.yml`의 `semver-guards`는 PR에서는 돌지 않고 push와 수동 실행에서만 돈다. `release` push는 패키징 빌드(`build-check.yml`의 Build Check 세 잡)도 시작한다([CI 가이드](ci-gates.md#사람이-실행하는-검사)의 dist 빌드 행, [릴리스 단계](release.md#릴리스-단계)). 같은 커밋을 `develop`에서 `release`, `main`으로 fast-forward하면 그 커밋의 검사가 브랜치마다 한 번씩 다시 돈다. 실행 그룹은 ref마다 나뉘므로 한 브랜치의 push가 다른 브랜치의 실행을 취소하지 않는다. 트리거별 검사 목록은 [CI 가이드](ci-gates.md)에 있다.

## tasty-page와의 관계

- 디자인 정본은 tasty-page `develop`의 `vendor/`다. 앱이 따르는 판은 `crates/tasty-design-tokens/dtcg/SOURCE`에 적힌 tasty-page 커밋이다([디자인 변경 워크플로](design-change-workflow.md)).
- tasty-page의 최신(개발) 페이지는 `develop`, 사이트 게시본은 `main`이다.
