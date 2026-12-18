#!/usr/bin/env bash
set -euo pipefail
# Inspect the resolved target graph. Host dev tools do not ship in the client.
for target in all aarch64-linux-android; do
    graph=$(cargo tree -p tasty-attach-client --locked --target "$target" --edges normal --prefix none --format '{p} {f}')
    if grep -E '^(tasty-model|tasty-ssh|tasty-ipc|egui|rusqlite) |^tasty-net-(ssh|transport) .*system-ssh' <<<"$graph"; then
        echo "Unexpected desktop dependency in the attach client ($target)" >&2
        exit 1
    fi
done
