#!/usr/bin/env bash
# 행↔포크 대조: Cargo.lock epaint 출처로 고른 계약 행(epaint_fork.rs)이 포크 커밋의 epaint 소스·빌드
# 입력과 맞는지 본다. 공식 플러그인 잠금은 보지 않는다(잠금 대조는 scripts/release-epaint-check.sh).
# docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절.
#
#   bash scripts/release-fork-check.sh
#
# 먼저 cargo fetch --locked 로 포크 Git 객체를 준비하고, 아래 이름의 ignored 시험을 정확히 하나 돌린다.
# 시험은 `fork-check: ok|mismatch|objects-missing` 한 줄을 낸다.
# 종료 코드: 0 ok이고 통과 줄이 정확히 하나, 1 mismatch(객체를 모두 읽었는데 내용이 다름. 본체 결함: 고친 뒤
# 새 patch 태그), 3 환경 문제(cargo fetch 실패, objects-missing(커밋을 찾지 못했거나 대조 중 객체·git 오류),
# 결과 줄이 없거나 둘 이상, 통과 줄이 하나가 아님:
# 같은 태그로 다시 돌린다).

set -u -o pipefail

REQUIRED_TEST="the_release_fork_matches_the_contract_row"
TEST_PATH="official_plugins_lock::$REQUIRED_TEST"
say() { echo "[release-fork-check] $*" >&2; }

REPO_ROOT="$(git rev-parse --show-toplevel)" || { say "환경: 저장소 루트를 찾지 못했다."; exit 3; }
cd "$REPO_ROOT" || exit 3

out="$(mktemp "${TMPDIR:-/tmp}/release-fork-check.XXXXXX")" || { say "환경: 임시 파일을 만들지 못했다."; exit 3; }
trap 'rm -f "$out"' EXIT

if ! cargo fetch --locked; then
    say "환경: cargo fetch --locked 가 포크 Git 객체를 준비하지 못했다."
    exit 3
fi

rc=0
cargo test -p tasty-doc-guards --locked --no-fail-fast --test it \
    -- --include-ignored --exact "$TEST_PATH" --nocapture 2>&1 | tee "$out" || rc=$?

verdicts="$(grep -E '^fork-check: ' "$out" || true)"
count="$(printf '%s' "$verdicts" | grep -c '' || true)"
passed="$(grep -cxF "test $TEST_PATH ... ok" "$out" || true)"
if [ "$count" != "1" ]; then
    say "환경: 결과 줄(fork-check:)이 ${count}개다(1개여야 한다). cargo test 종료 코드 $rc"
    exit 3
fi
case "$verdicts" in
    "fork-check: ok")
        if [ "$rc" -ne 0 ] || [ "$passed" != "1" ]; then
            say "환경: $REQUIRED_TEST 의 통과 줄이 ${passed}개, cargo test 종료 코드 $rc 다(통과 줄 1개, 0이어야 한다)."
            exit 3
        fi
        say "통과: $REQUIRED_TEST"
        exit 0 ;;
    "fork-check: mismatch")
        say "결함: 계약 행이 포크 커밋과 맞지 않는다. release 에서 고친 뒤 patch를 올린 새 태그로 간다."
        exit 1 ;;
    "fork-check: objects-missing")
        say "환경: 포크 Git 객체를 찾지 못했다. 같은 태그로 다시 돌린다."
        exit 3 ;;
    *)
        say "환경: 알 수 없는 결과 줄: $verdicts"
        exit 3 ;;
esac
