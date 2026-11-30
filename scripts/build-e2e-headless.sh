#!/usr/bin/env bash
# 별도 target에 헤드리스 앱과 번들을 준비한 뒤 E2E에 사용할 바이너리 경로를 출력한다.
# 호스트는 실행 파일 옆 builtin-plugins/를 읽으므로(crates/tasty-host-plugin/src/builtin.rs의 bundle_root_from_exe_dir)
# 같은 CARGO_TARGET_DIR을 넘겨 실행 파일 옆에 번들을 스테이징한다.
# 실패하면 stdout에 경로를 내지 않는다. 호출자는 TASTY_E2E_BIN을 설정하지 않고 기본 하네스를 사용할 수 있다.
# 사용: BIN=$(scripts/build-e2e-headless.sh) && export TASTY_E2E_BIN=$BIN
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
HL_DIR="$ROOT/target-e2e-headless"     # .gitignore 에 등재돼 있다
suffix=""
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) suffix=.exe ;; esac
BIN="$HL_DIR/debug/tasty$suffix"
cd "$ROOT"

# shellcheck source=scripts/lib/run-lock.sh
. "$ROOT/scripts/lib/run-lock.sh"
mkdir -p "$HL_DIR"
scratch=""
lock="$HL_DIR/e2e-headless.lock"
cleanup() {
  run_lock_defer_signals "$?"
  # shellcheck disable=SC2154 # run_lock_defer_signals가 원래 종료 상태를 저장한다.
  local rc=$run_lock_status
  trap - EXIT
  if [ -n "$scratch" ] && ! rm -rf -- "$scratch"; then
    echo "임시 디렉터리를 지우지 못했다: $scratch" >&2
    if [ "$rc" -eq 0 ]; then rc=1; fi
  fi
  if ! run_lock_release; then
    echo "잠금을 지우지 못했다: $lock" >&2
    if [ "$rc" -eq 0 ]; then rc=1; fi
  fi
  if [ "$rc" -eq 0 ]; then
    # 정리 중 기록한 신호까지 확인한 뒤 경로를 내보낸다.
    trap '' INT TERM
    if [ -z "$run_lock_exit" ]; then printf '%s\n' "$BIN" || rc=$?; fi
  fi
  run_lock_finish "$rc"
}
trap cleanup EXIT
trap 'run_lock_signal 130' INT
trap 'run_lock_signal 143' TERM
run_lock_acquire "$lock" || { echo "헤드리스 빌드 잠금을 잡지 못했다: $lock" >&2; exit 1; }

CARGO_TARGET_DIR="$HL_DIR" CARGO_BUILD_DEP_INFO_BASEDIR=. \
  cargo build --locked -p tasty --bin tasty --no-default-features >&2 || {
  rc=$?
  echo "헤드리스 빌드 실패(rc=$rc) — TASTY_E2E_BIN 을 넘기지 마라." >&2
  exit "$rc"
}

# 번들 플러그인이 필요한 스위트를 위해 같은 target 옆에 공식 플러그인을 준비한다.
# stdout은 바이너리 경로 하나만 내야 하므로 준비 출력은 stderr로 보낸다.
CARGO_TARGET_DIR="$HL_DIR" bash "$ROOT/scripts/stage-dev-plugins.sh" --profile debug >&2 || {
  rc=$?
  echo "번들 플러그인 준비 실패(rc=$rc) — TASTY_E2E_BIN 을 넘기지 마라." >&2
  exit "$rc"
}

if [ ! -x "$BIN" ]; then
  echo "빌드는 성공했는데 $BIN 이 없다 — 경로 규약이 바뀌었는지 확인해라." >&2
  exit 1
fi

scratch=$(mktemp -d "$HL_DIR/.e2e-inputs.XXXXXX")
checker="$scratch/check-inputs$suffix"
"${RUSTC:-rustc}" --edition 2024 "$ROOT/scripts/e2e-build-inputs.rs" -o "$checker" >&2
"$checker" "$BIN" "$HL_DIR/debug/tasty.d" "$scratch/inputs" >&2
