#!/usr/bin/env bash
# Keep the ignored, focus-sensitive GUI suite on its own X server.
set -euo pipefail
home=$(mktemp -d)
trap 'rm -rf -- "$home"' EXIT
env -u DISPLAY -u WAYLAND_DISPLAY TASTY_HOME="$home" XMODIFIERS=@im=none GTK_IM_MODULE=xim \
  xvfb-run -a --server-args="-screen 0 1366x768x24 -noreset" \
  sh -c 'export TASTY_E2E_DISPLAY="$DISPLAY"; cargo test --locked -p tasty --test gui_tests -- --ignored --test-threads=1' \
  | tee "$home/results.log"
grep -Eq '^test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored;' "$home/results.log"
