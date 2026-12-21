#!/usr/bin/env bash
# scripts/release-fork-check.sh 의 종료 코드(0 ok, 1 mismatch, 3 환경)를 스텁 cargo로 확인한다.
# 스텁은 `cargo fetch`를 FAKE_FETCH_RC로 끝내고, `cargo test`는 FAKE_TEST_OUT 파일을 내보낸 뒤
# FAKE_TEST_RC로 끝난다. 스텁이 받은 argv는 FAKE_ARGV_LOG에 남긴다.
# 사용: release-fork-check.sh <저장소 루트> <비어 있는 임시 폴더>
set -u -o pipefail
root="$(cd "$1" && pwd -P)"
work="$(cd "$2" && pwd -P)"
script="$root/scripts/release-fork-check.sh"
test_name="official_plugins_lock::the_release_fork_matches_the_contract_row"

stub="$work/stub"
mkdir -p "$stub"
cat > "$stub/cargo" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FAKE_ARGV_LOG"
case "$1" in
    fetch) exit "${FAKE_FETCH_RC:-0}" ;;
    test) cat "$FAKE_TEST_OUT"; exit "${FAKE_TEST_RC:-0}" ;;
esac
exit 99
STUB
chmod +x "$stub/cargo"
export PATH="$stub:$PATH" FAKE_ARGV_LOG="$work/argv.log" FAKE_TEST_OUT="$work/test.out"

failures=0
# case_ <이름> <기대 코드> <fetch rc> <test rc> <시험 출력 줄...>
case_() {
    local name="$1" want="$2" rc
    export FAKE_FETCH_RC="$3" FAKE_TEST_RC="$4"
    shift 4
    rm -f "$FAKE_ARGV_LOG"
    printf '%s\n' "$@" > "$FAKE_TEST_OUT"
    (cd "$root" && bash "$script") > "$work/$name.log" 2>&1
    rc=$?
    if [ "$rc" = "$want" ]; then
        echo "ok   $name ($rc)"
    else
        echo "FAIL $name: 종료 코드 $rc (기대 $want)"
        sed 's/^/     /' "$work/$name.log"
        failures=$((failures + 1))
    fi
}

pass_line="test $test_name ... ok"
fail_line="test $test_name ... FAILED"
case_ ok 0 0 0 "running 1 test" "fork-check: ok" "$pass_line"
if grep -qxF "test -p tasty-doc-guards --locked --no-fail-fast --test it -- --include-ignored --exact $test_name --nocapture" "$FAKE_ARGV_LOG"; then
    echo "ok   argv"
else
    echo "FAIL argv: $(cat "$FAKE_ARGV_LOG")"
    failures=$((failures + 1))
fi
case_ mismatch 1 0 101 "fork-check: mismatch" "$fail_line"
case_ objects-missing 3 0 101 "fork-check: objects-missing" "$fail_line"
case_ fetch-fails 3 101 0 "fork-check: ok" "$pass_line"
if grep -q '^test ' "$FAKE_ARGV_LOG"; then
    echo "FAIL fetch-fails: 받기 실패 뒤에도 시험을 돌렸다"
    failures=$((failures + 1))
fi
case_ no-line 3 0 101 "error: could not compile"
case_ zero-tests 3 0 0 "fork-check: ok" "running 0 tests"
case_ two-passes 3 0 0 "fork-check: ok" "$pass_line" "$pass_line"
case_ two-lines 3 0 0 "fork-check: ok" "fork-check: ok" "$pass_line"
case_ ok-but-rc 3 0 101 "fork-check: ok" "$pass_line"
case_ unknown 3 0 101 "fork-check: maybe" "$fail_line"

if [ "$failures" -ne 0 ]; then
    echo "$failures case(s) failed"
    exit 1
fi
