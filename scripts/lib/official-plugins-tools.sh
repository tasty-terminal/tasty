# 공식 플러그인 받기·해석 스크립트가 쓰는 두 도구를 먼저 빌드하고 실행 파일 경로를 정한다.
# fetch-official-plugins.sh·resolve-official-plugins.sh가 source한다. bash 3.2(macOS 기본)에서도 돈다.
# 빌드와 판정을 나누려는 것이다: `cargo run`은 빌드 실패와 판정 실패가 같은 종료라 해석기가 둘을 가를 수 없다.
#   official_plugin_tools <저장소 루트>
#     성공하면 OFFICIAL_PLUGINS_BIN(official-plugins)과 VALIDATE_PLUGIN_DIRS_BIN(validate-plugin-dirs 예제)을 정하고 0,
#     빌드가 실패하거나 실행 파일 경로를 읽지 못하면 1(호출자는 환경 오류 3으로 끝낸다).
#   TASTY_OFFICIAL_PLUGINS_BIN·TASTY_VALIDATE_PLUGIN_DIRS_BIN이 있으면 그 실행 파일을 쓰고 빌드하지 않는다
#   (이미 빌드한 실행 파일을 넘기는 셸 시험과 CI 단계용).
# shellcheck shell=bash

# cargo --message-format=json 출력에서 이름이 $2이고 종류가 $3인 산출물의 실행 파일 경로를 읽는다.
# JSON 문자열의 역슬래시는 Windows 경로 구분자뿐이라 '/'로 바꾼다(Git Bash가 그대로 실행한다).
_official_plugin_tool_path() {
    local json="$1" name="$2" kind="$3"
    printf '%s\n' "$json" \
        | grep '"reason":"compiler-artifact"' \
        | grep "\"kind\":\[\"$kind\"\]" \
        | grep "\"name\":\"$name\"" \
        | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' \
        | sed 's#\\\\#/#g' \
        | tail -n 1
}

official_plugin_tools() {
    local root="$1" json
    OFFICIAL_PLUGINS_BIN="${TASTY_OFFICIAL_PLUGINS_BIN:-}"
    VALIDATE_PLUGIN_DIRS_BIN="${TASTY_VALIDATE_PLUGIN_DIRS_BIN:-}"
    if [[ -z "$OFFICIAL_PLUGINS_BIN" ]]; then
        if ! json=$(cargo build --locked --message-format=json-render-diagnostics \
                --manifest-path "$root/Cargo.toml" -p tasty-doc-guards --bin official-plugins); then
            echo "Error: could not build the official-plugins tool" >&2
            return 1
        fi
        OFFICIAL_PLUGINS_BIN=$(_official_plugin_tool_path "$json" official-plugins bin)
    fi
    if [[ -z "$VALIDATE_PLUGIN_DIRS_BIN" ]]; then
        if ! json=$(cargo build --locked --message-format=json-render-diagnostics \
                --manifest-path "$root/Cargo.toml" -p tasty-plugin-manifest --example validate-plugin-dirs); then
            echo "Error: could not build the validate-plugin-dirs example" >&2
            return 1
        fi
        VALIDATE_PLUGIN_DIRS_BIN=$(_official_plugin_tool_path "$json" validate-plugin-dirs example)
    fi
    if [[ -z "$OFFICIAL_PLUGINS_BIN" || ! -x "$OFFICIAL_PLUGINS_BIN" ]]; then
        echo "Error: no official-plugins executable after the build ('$OFFICIAL_PLUGINS_BIN')" >&2
        return 1
    fi
    if [[ -z "$VALIDATE_PLUGIN_DIRS_BIN" || ! -x "$VALIDATE_PLUGIN_DIRS_BIN" ]]; then
        echo "Error: no validate-plugin-dirs executable after the build ('$VALIDATE_PLUGIN_DIRS_BIN')" >&2
        return 1
    fi
}
