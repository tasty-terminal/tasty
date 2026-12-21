#!/usr/bin/env bash
# 릴리스 검사: 공식 플러그인 잠금의 epaint 트리(epaint_patch_tree)가 Cargo.lock epaint 출처로 고른
# 계약 행의 트리이고, 그 행이 포크 커밋의 epaint 소스와 맞는지 본다. develop 검사는 이 대조를 하지
# 않는다(docs/dev-guide/plugin-packaging.md 의 "계약 호환 가드" 절).
#
#   bash scripts/release-epaint-check.sh
#
# 태그의 create-release(release.yml)가 draft를 만들기 전에, doc-guards.yml이 release·main에서,
# 릴리스 절차(docs/dev-guide/release.md §1·§5)가 손으로 부른다.
# 먼저 cargo fetch --locked 로 포크 Git 객체를 준비한다. 실패하면 그 사유로 끝낸다.
# 아래 이름의 시험이 정확히 한 번 통과해야 성공이다. 이름이 바뀌어 0개가 골라져도 실패한다.
# 통과 0, 실패 1.

set -e -o pipefail

REQUIRED_TEST="the_release_fork_and_lock_match_the_contract_row"
TEST_PATH="official_plugins_lock::$REQUIRED_TEST"

REPO_ROOT="$(git rev-parse --show-toplevel)"
cd "$REPO_ROOT"

out="$(mktemp "${TMPDIR:-/tmp}/release-epaint-check.XXXXXX")"
trap 'rm -f "$out"' EXIT

# 시험은 포크 커밋을 Cargo Git 캐시에서 찾는다. 빈 캐시(태그 러너)에서도 찾도록 객체를 먼저 받는다.
if ! cargo fetch --locked; then
    echo "[release-epaint-check] 실패: cargo fetch --locked 가 포크 Git 객체를 준비하지 못했다." >&2
    exit 1
fi

rc=0
cargo test -p tasty-doc-guards --locked --no-fail-fast --test it \
    -- --include-ignored --exact "$TEST_PATH" 2>&1 | tee "$out" || rc=$?

passed="$(grep -cxF "test $TEST_PATH ... ok" "$out" || true)"
if [ "$rc" -ne 0 ]; then
    echo "[release-epaint-check] 실패: cargo test 종료 코드 $rc" >&2
    exit 1
fi
if [ "$passed" != "1" ]; then
    echo "[release-epaint-check] 실패: $REQUIRED_TEST 의 통과 줄이 ${passed}개다(1개여야 한다)." >&2
    exit 1
fi
echo "[release-epaint-check] 통과: $REQUIRED_TEST"
