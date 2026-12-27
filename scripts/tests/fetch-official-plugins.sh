#!/usr/bin/env bash
# scripts/fetch-official-plugins.sh 의 종료 코드 계약(0 통과, 1 받은 릴리스의 결함, 2 인자 오류, 3 환경 오류)과
# 미리보기 판·번들 대조·서명 파일·대상 플랫폼 기준 실행 비트를 합성 릴리스로 확인한다.
# official-plugins 도구는 이미 빌드한 실행 파일을 TASTY_OFFICIAL_PLUGINS_BIN으로 받고, validate-plugin-dirs와
# curl은 스텁으로 둔다(curl은 URL의 파일 이름으로 합성 서버 폴더에서 복사한다).
# 사용: TASTY_OFFICIAL_PLUGINS_BIN=<실행 파일> fetch-official-plugins.sh <저장소 루트> <비어 있는 임시 폴더>
set -u -o pipefail
root="$(cd "$1" && pwd -P)"
work="$(cd "$2" && pwd -P)"
fetch="$root/scripts/fetch-official-plugins.sh"
: "${TASTY_OFFICIAL_PLUGINS_BIN:?}"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

platforms="macos-arm64 windows-x64 windows-arm64 linux-x64 linux-arm64"
server="$work/server"
stub="$work/stub"
mkdir -p "$server" "$stub"

# 스텁 curl: -o <파일>과 마지막 인자 URL. FAKE_CURL_FAIL이 있으면 22로 끝난다.
cat > "$stub/curl" <<'EOF'
#!/usr/bin/env bash
out="" url=""
while [ $# -gt 0 ]; do
    case "$1" in
        -o) out="$2"; shift 2 ;;
        -*) shift ;;
        *) url="$1"; shift ;;
    esac
done
[ -z "${FAKE_CURL_FAIL:-}" ] || { echo "curl: (22) The requested URL returned error: 503" >&2; exit 22; }
cp "$FAKE_SERVER/${url##*/}" "$out"
EOF
# 스텁 validate-plugin-dirs: 인자를 기록하고 FAKE_VALIDATE_RC로 끝난다.
cat > "$stub/validate" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" > "$FAKE_VALIDATE_LOG"
exit "${FAKE_VALIDATE_RC:-0}"
EOF
# 스텁 cargo: 빌드 실패.
mkdir -p "$stub/badcargo"
cat > "$stub/badcargo/cargo" <<'EOF'
#!/usr/bin/env bash
echo "error: could not compile" >&2
exit 101
EOF
chmod +x "$stub/curl" "$stub/validate" "$stub/badcargo/cargo"
export FAKE_SERVER="$server" FAKE_VALIDATE_LOG="$work/validate.log"
export TASTY_VALIDATE_PLUGIN_DIRS_BIN="$stub/validate"
export PATH="$stub:$PATH"

# make_archive <id> <platform> <exec 0|1> [매니페스트 추가 줄] [추가 파일 이름]
make_archive() {
    local id="$1" platform="$2" exec="$3" extra="${4:-}" more="${5:-}" stage="$work/stage" exe
    rm -rf "$stage"
    mkdir -p "$stage/$id/lang"
    printf 'manifest_version = 1\nid = "%s"\nversion = "0.2.0"\n%s' "$id" "$extra" > "$stage/$id/tasty-plugin.toml"
    exe="tasty-plugin-${id#com.tasty.}"
    case "$platform" in windows-*) exe="$exe.exe" ;; esac
    printf '#!/bin/sh\n' > "$stage/$id/$exe"
    if [ "$exec" = 1 ]; then chmod 755 "$stage/$id/$exe"; else chmod 644 "$stage/$id/$exe"; fi
    [ -z "$more" ] || printf 'x' > "$stage/$id/lang/$more"
    tar -czf "$server/$id-0.2.0-$platform.tar.gz" -C "$stage" "$id"
}

# make_lock <lock> : 서버 폴더의 아카이브 해시로 잠금을 만든다. 없는 플랫폼은 형식만 맞춘 해시다.
make_lock() {
    local lock="$1" meta="$work/meta.toml" p id f sha
    cat > "$meta" <<'EOF'
schema = 1

[release]
repository = "owner/plugins"
tag = "v9.9.9"
commit = "ba234e6e4bc3a7789517ce38cc22a7341f8719e9"
tasty_rev = "e277fce41d9a2db8bf3c14fda8f56dd6415bfcbc"
host_api_version = "1"
protocol_version = "0.2.16"
manifest_version = 1
epaint_version = "0.31.1"
epaint_patch_tree = "37251c43b1d13d12fb6d4c81f3589ace67a0ac12"

[[plugin]]
id = "com.tasty.alpha"
version = "0.2.0"
bundle = true

[[plugin]]
id = "com.tasty.beta"
version = "0.2.0"
bundle = false
EOF
    local -a tsv_args=()
    for p in $platforms; do
        printf 'id\tversion\tplatform\tfile\tsha256\n' > "$work/plugins-$p.tsv"
        for id in com.tasty.alpha com.tasty.beta; do
            f="$id-0.2.0-$p.tar.gz"
            if [ -f "$server/$f" ]; then sha=$(sha256 "$server/$f"); else sha=$(printf '0%.0s' $(seq 64)); fi
            printf '%s\t0.2.0\t%s\t%s\t%s\n' "$id" "$p" "$f" "$sha" >> "$work/plugins-$p.tsv"
        done
        tsv_args+=(--tsv "$work/plugins-$p.tsv")
    done
    "$TASTY_OFFICIAL_PLUGINS_BIN" generate --meta "$meta" "${tsv_args[@]}" --out "$lock" 2>/dev/null
}

failures=0
case_no=0
# expect <이름> <기대 rc> <명령...>: 매번 새 캐시·출력 폴더로 받기를 돌린다.
expect() {
    local what="$1" want="$2" rc=0
    shift 2
    case_no=$((case_no + 1))
    rm -f "$FAKE_VALIDATE_LOG"
    "$@" --cache "$work/cache-$case_no" --out "$work/out-$case_no" > "$work/log" 2>&1 || rc=$?
    if [ "$rc" = "$want" ]; then
        printf 'ok   %s (rc=%s)\n' "$what" "$rc"
    else
        printf 'FAIL %s (rc=%s, want %s)\n' "$what" "$rc" "$want" >&2
        sed 's/^/    /' "$work/log" >&2
        failures=$((failures + 1))
    fi
}
log_has() {
    if ! grep -qF -- "$1" "$2"; then
        printf 'FAIL %s: %s not in %s\n' "$3" "$1" "$2" >&2
        sed 's/^/    /' "$2" >&2
        failures=$((failures + 1))
    fi
}

lock="$work/lock.toml"
make_archive com.tasty.alpha linux-x64 1
make_archive com.tasty.beta linux-x64 1
make_lock "$lock"
cargo_version=$(awk -f "$root/scripts/lib/toml-scan.awk" "$root/Cargo.toml" | awk -F'\t' '
    $1 == "H" { in_pkg = ($2 == "[package]") }
    in_pkg && $1 == "K" && $3 == "version" && $4 == "basic" && v == "" { v = $5 }
    END { print v }')

expect "bundled fetch passes" 0 bash "$fetch" --lock "$lock" --platform linux-x64
log_has "--tasty-version $cargo_version" "$FAKE_VALIDATE_LOG" "actual version"
log_has "--require-bundle" "$FAKE_VALIDATE_LOG" "validator judges bundle by TOML"
[ ! -d "$work/out-$case_no/com.tasty.beta" ] || { echo "FAIL beta staged without --all" >&2; failures=$((failures + 1)); }

# 잠금 고르기: --lock과 --all이 없는 호출만 TASTY_OFFICIAL_PLUGINS_LOCK을 읽는다.
TASTY_OFFICIAL_PLUGINS_LOCK="$lock" expect "the environment names the default lock" 0 bash "$fetch" --platform linux-x64
log_has "==> official plugins v9.9.9 from $lock" "$work/log" "lock from the environment"
TASTY_OFFICIAL_PLUGINS_LOCK="$work/no-such.toml" expect "--lock wins over the environment" 0 bash "$fetch" --lock "$lock" --platform linux-x64
TASTY_OFFICIAL_PLUGINS_LOCK="$work/no-such.toml" expect "a missing environment lock is an environment error" 3 bash "$fetch" --platform linux-x64
log_has "names no file" "$work/log" "missing environment lock"
# 저장소의 개발용 잠금으로 가면 스텁 서버에 그 파일이 없어 받기에서 3으로 끝난다.
TASTY_OFFICIAL_PLUGINS_LOCK="$lock" expect "--all ignores the environment" 3 bash "$fetch" --platform linux-x64 --all
log_has "from $root/official-plugins.lock.toml" "$work/log" "development lock"

expect "preview version replaces Cargo.toml" 0 bash "$fetch" --lock "$lock" --platform linux-x64 --preview-tasty-version 9.8.7
log_has "--tasty-version 9.8.7" "$FAKE_VALIDATE_LOG" "preview version"
log_has "preview" "$work/log" "preview marker"
expect "preview with --all is an argument error" 2 bash "$fetch" --lock "$lock" --platform linux-x64 --all --preview-tasty-version 9.8.7
expect "malformed preview is an argument error" 2 bash "$fetch" --lock "$lock" --platform linux-x64 --preview-tasty-version 9.8
expect "unknown argument" 2 bash "$fetch" --lock "$lock" --platform linux-x64 --frobnicate

FAKE_CURL_FAIL=1 expect "curl failure is an environment error" 3 bash "$fetch" --lock "$lock" --platform linux-x64
FAKE_VALIDATE_RC=1 expect "manifest refusal is a defect" 1 bash "$fetch" --lock "$lock" --platform linux-x64
FAKE_VALIDATE_RC=3 expect "manifest read error is an environment error" 3 bash "$fetch" --lock "$lock" --platform linux-x64
FAKE_VALIDATE_RC=7 expect "unknown validator code is an environment error" 3 bash "$fetch" --lock "$lock" --platform linux-x64

# 임시 파일을 만들지 못하는 등 명시적으로 다루지 않은 실패는 받은 릴리스의 결함(1)이 아니라 환경 오류다.
TMPDIR="$work/no-such-tmp" expect "temporary file failure is an environment error" 3 bash "$fetch" --lock "$lock" --platform linux-x64

# 캐시 자리에 폴더가 있으면 없음이 아닌 읽기 오류다.
mkdir -p "$work/cache-$((case_no + 1))/com.tasty.alpha-0.2.0-linux-x64.tar.gz"
expect "unreadable cache is an environment error" 3 bash "$fetch" --lock "$lock" --platform linux-x64

# 받은 바이트가 잠금의 해시와 다르면(서버가 바뀐 파일을 줌) 받은 릴리스의 결함이다.
cp "$server/com.tasty.alpha-0.2.0-linux-x64.tar.gz" "$work/alpha.keep"
printf 'tampered' >> "$server/com.tasty.alpha-0.2.0-linux-x64.tar.gz"
expect "hash mismatch after download is a defect" 1 bash "$fetch" --lock "$lock" --platform linux-x64
cp "$work/alpha.keep" "$server/com.tasty.alpha-0.2.0-linux-x64.tar.gz"

# 서명 파일(대소문자 무시)과 매니페스트 bundle 불일치는 배포 경로에서 결함이다.
make_archive com.tasty.alpha linux-x64 1 "" "extra.SIG"
make_lock "$work/lock-sig.toml"
expect "presigned file is a defect" 1 bash "$fetch" --lock "$work/lock-sig.toml" --platform linux-x64
log_has "extra.SIG" "$work/log" "presigned name"
expect "dev staging does not judge signatures" 0 bash "$fetch" --lock "$work/lock-sig.toml" --platform linux-x64 --all
make_archive com.tasty.alpha linux-x64 1 "bundle = false
"
make_lock "$work/lock-bundle.toml"
expect "manifest bundle mismatch is a defect" 1 bash "$fetch" --lock "$work/lock-bundle.toml" --platform linux-x64
log_has "번들 판정 불일치" "$work/log" "bundle mismatch"
make_archive com.tasty.alpha linux-x64 1 "\"bundle\" = false
"
make_lock "$work/lock-quoted.toml"
expect "quoted bundle key mismatch is a defect" 1 bash "$fetch" --lock "$work/lock-quoted.toml" --platform linux-x64
log_has "번들 판정 불일치" "$work/log" "quoted bundle mismatch"

# 개발 스테이징(stage-dev-plugins.sh --platform windows-x64가 부르는 --all 경로)은 Linux에서도
# 실행 비트 없는 Windows 실행 파일을 받는다. Linux 대상의 실행 비트 없는 파일은 거부한다.
make_archive com.tasty.alpha windows-x64 0
make_archive com.tasty.beta windows-x64 0
make_archive com.tasty.alpha linux-x64 0
make_lock "$work/lock-win.toml"
expect "windows exe without exec bit passes on this runner" 0 bash "$fetch" --lock "$work/lock-win.toml" --platform windows-x64 --all
expect "linux exe without exec bit is a defect" 1 bash "$fetch" --lock "$work/lock-win.toml" --platform linux-x64

# 도구를 빌드하지 못하면 환경 오류다. 미리 빌드한 실행 파일을 넘기지 않고 빌드가 실패하는 cargo를 앞에 둔다.
saved_bin="$TASTY_OFFICIAL_PLUGINS_BIN"
saved_path="$PATH"
unset TASTY_OFFICIAL_PLUGINS_BIN
PATH="$stub/badcargo:$PATH"
expect "tool build failure is an environment error" 3 bash "$fetch" --lock "$lock" --platform linux-x64
PATH="$saved_path"
export TASTY_OFFICIAL_PLUGINS_BIN="$saved_bin"

if [ "$failures" -ne 0 ]; then
    echo "$failures case(s) failed" >&2
    exit 1
fi
echo "all fetch cases passed"
