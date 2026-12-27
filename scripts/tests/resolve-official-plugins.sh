#!/usr/bin/env bash
# scripts/resolve-official-plugins.sh 를 합성 체크아웃·합성 Release로 돌려 고르기, 감사 묶음, 결과 분류(후보 결함은
# 다음 후보, 환경 오류는 해석 전체 실패), 목록 페이지, 하한, 미리보기 판을 확인한다.
# official-plugins 도구는 이미 빌드한 실행 파일(TASTY_OFFICIAL_PLUGINS_BIN)을 쓰고, gh·curl·검증 예제는 스텁이다.
# 계약 행 값은 호출자가 FAKE_EPAINT_VERSION·FAKE_EPAINT_SOURCE·FAKE_EPAINT_TREE로 준다.
# 사용: resolve-official-plugins.sh <저장소 루트> <비어 있는 임시 폴더>
set -u -o pipefail
real="$(cd "$1" && pwd -P)"
work="$(cd "$2" && pwd -P)"
: "${TASTY_OFFICIAL_PLUGINS_BIN:?}" "${FAKE_EPAINT_VERSION:?}" "${FAKE_EPAINT_SOURCE:?}" "${FAKE_EPAINT_TREE:?}"
local_vars="$(git rev-parse --local-env-vars)"
while IFS= read -r name; do
    [ -z "$name" ] || unset "$name"
done <<< "$local_vars"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
PLUGINS_REPO=fake/plugins
TASTY_REPO=fake/tasty
COMMIT=8c2180e0ac63e24756e1e498ad1bf8043bb6385e
platforms="macos-arm64 windows-x64 windows-arm64 linux-x64 linux-arm64"
gh_dir="$work/gh"
server="$work/server"
stub="$work/stub"
mkdir -p "$gh_dir" "$server" "$stub/badcargo"

# --- 합성 체크아웃(BUILTINS a·b·s, 판 0.18.0) ---
root="$work/root"
mkdir -p "$root/scripts/lib" "$root/crates/tasty-plugin-manifest/src" "$root/crates/tasty-plugin-protocol" \
    "$root/crates/tasty-host-plugin/src"
cp "$real/scripts/resolve-official-plugins.sh" "$real/scripts/fetch-official-plugins.sh" "$root/scripts/"
cp "$real/scripts/lib/official-plugins-tools.sh" "$real/scripts/lib/toml-scan.awk" "$root/scripts/lib/"
printf '[package]\nname = "tasty"\nversion = "0.18.0"\n' > "$root/Cargo.toml"
printf 'pub const HOST_API_VERSION: &str = "1";\npub const MANIFEST_VERSION: u32 = 1;\n' \
    > "$root/crates/tasty-plugin-manifest/src/types.rs"
printf '[package]\nname = "tasty-plugin-protocol"\nversion = "0.2.16"\n' > "$root/crates/tasty-plugin-protocol/Cargo.toml"
printf 'version = 4\n\n[[package]]\nname = "epaint"\nversion = "%s"\nsource = "%s"\n' \
    "$FAKE_EPAINT_VERSION" "$FAKE_EPAINT_SOURCE" > "$root/Cargo.lock"
{
    printf 'pub(crate) const BUILTINS: &[BuiltinSpec] = &[\n'
    for id in com.tasty.a com.tasty.b com.tasty.s; do printf '    BuiltinSpec {\n        id: "%s",\n    },\n' "$id"; done
    printf '];\n'
} > "$root/crates/tasty-host-plugin/src/builtin.rs"
cat > "$root/official-plugins.lock.toml" <<'EOF'
schema = 1

[release]
repository = "fake/plugins"
tag = "v0.1.0"
commit = "8c2180e0ac63e24756e1e498ad1bf8043bb6385e"
tasty_rev = "8c2180e0ac63e24756e1e498ad1bf8043bb6385e"
host_api_version = "1"
protocol_version = "0.2.16"
manifest_version = 1
epaint_version = "0.31.1"
epaint_patch_tree = "8c2180e0ac63e24756e1e498ad1bf8043bb6385e"

[[plugin]]
id = "com.tasty.a"
version = "0.1.5"
bundle = true

[[plugin]]
id = "com.tasty.s"
version = "9.0.0"
bundle = false
EOF
git -C "$root" init -q
git -C "$root" config user.name fixture
git -C "$root" config user.email fixture@example.invalid
git -C "$root" config commit.gpgsign false
git -C "$root" add -A && git -C "$root" commit -q -m v0.17.0 && git -C "$root" tag v0.17.0
git -C "$root" rm -q official-plugins.lock.toml && git -C "$root" commit -q -m v0.18.0 && git -C "$root" tag v0.18.0
git init -q --bare "$work/origin.git"
git -C "$root" remote add origin "$work/origin.git"

# --- 스텁 ---
cat > "$stub/gh" <<'EOF'
#!/usr/bin/env bash
[ "$1" = api ] || { echo "stub gh: only api" >&2; exit 2; }
# 디스크 실패 주입: 래퍼가 나중에 쓸 자리에 파일·폴더를 미리 둔다.
[ -z "${FAKE_GH_PLANT_FILE:-}" ] || : > "$FAKE_GH_PLANT_FILE"
[ -z "${FAKE_GH_PLANT_DIR:-}" ] || mkdir -p "$FAKE_GH_PLANT_DIR"
key=$(printf '%s' "$2" | tr -c 'A-Za-z0-9.-' '_')
[ ! -e "$FAKE_GH/$key.fail" ] || { echo "HTTP 503: Service Unavailable" >&2; exit 1; }
[ -f "$FAKE_GH/$key" ] || { echo "HTTP 404: Not Found ($2)" >&2; exit 1; }
cat "$FAKE_GH/$key"
EOF
cat > "$stub/curl" <<'EOF'
#!/usr/bin/env bash
out="" url=""
while [ $# -gt 0 ]; do
    case "$1" in -o) out="$2"; shift 2 ;; -*) shift ;; *) url="$1"; shift ;; esac
done
case "$url" in *"${FAKE_CURL_FAIL_MATCH:-@none@}"*) echo "curl: (22) 503" >&2; exit 22 ;; esac
path="${url#https://github.com/}"
owner_name="${path%%/releases/download/*}"
rest="${path#*/releases/download/}"
src="$FAKE_SERVER/$owner_name/$rest"
[ -f "$src" ] || { echo "curl: (22) 404 $url" >&2; exit 22; }
cp "$src" "$out"
EOF
# 검증 예제 스텁: 인자를 남기고, 매니페스트에 9.9.9가 있으면 거부(1), FAKE_VALIDATE_RC가 있으면 그 값.
cat > "$stub/validate" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FAKE_VALIDATE_LOG"
[ -z "${FAKE_VALIDATE_RC:-}" ] || exit "$FAKE_VALIDATE_RC"
for d in "$@"; do
    [ -f "$d/tasty-plugin.toml" ] || continue
    if grep -q '9\.9\.9' "$d/tasty-plugin.toml"; then
        printf 'invalid\t%s\trequires Tasty 9.9.9 or newer\n' "$d" >&2
        exit 1
    fi
done
EOF
printf '#!/usr/bin/env bash\necho "error: could not compile" >&2\nexit 101\n' > "$stub/badcargo/cargo"
chmod +x "$stub/gh" "$stub/curl" "$stub/validate" "$stub/badcargo/cargo"
export FAKE_GH="$gh_dir" FAKE_SERVER="$server" FAKE_VALIDATE_LOG="$work/validate.log"
export TASTY_VALIDATE_PLUGIN_DIRS_BIN="$stub/validate"
export TASTY_OFFICIAL_PLUGINS_REPO="$PLUGINS_REPO" TASTY_RELEASE_REPO="$TASTY_REPO"
export RESOLVE_RETRY_DELAY=0 RESOLVE_RETRIES=2
export PATH="$stub:$PATH"

gh_key() { printf '%s' "$1" | tr -c 'A-Za-z0-9.-' '_'; }
gh_put() { cat > "$gh_dir/$(gh_key "$1")"; }

# --- 합성 플러그인 Release ---
# release <tag> <repository> <tree> <a 판> <min 줄>
release() {
    local tag="$1" repo="$2" tree="$3" av="$4" min="$5" dir p id v f sha stage exe
    dir="$server/$PLUGINS_REPO/$tag"
    mkdir -p "$dir"
    {
        printf 'schema = 1\n\n[release]\nrepository = "%s"\ntag = "%s"\ncommit = "%s"\n' "$repo" "$tag" "$COMMIT"
        printf 'tasty_rev = "%s"\nhost_api_version = "1"\nprotocol_version = "0.2.16"\nmanifest_version = 1\n' "$COMMIT"
        printf 'epaint_version = "%s"\nepaint_patch_tree = "%s"\n' "$FAKE_EPAINT_VERSION" "$tree"
        printf '\n[[plugin]]\nid = "com.tasty.a"\nversion = "%s"\nbundle = true\n' "$av"
        printf '\n[[plugin]]\nid = "com.tasty.b"\nversion = "0.3.0"\nbundle = true\n'
        printf '\n[[plugin]]\nid = "com.tasty.s"\nversion = "0.1.0"\nbundle = false\n'
        printf '\n[[plugin]]\nid = "com.tasty.x"\nversion = "0.4.0"\nbundle = true\n'
    } > "$dir/release-meta.toml"
    : > "$work/assets-$tag"
    for p in $platforms; do
        printf 'id\tversion\tplatform\tfile\tsha256\n' > "$dir/plugins-$p.tsv"
        for id in com.tasty.a com.tasty.b com.tasty.s com.tasty.x; do
            case "$id" in com.tasty.a) v="$av" ;; com.tasty.b) v=0.3.0 ;; com.tasty.s) v=0.1.0 ;; *) v=0.4.0 ;; esac
            f="$id-$v-$p.tar.gz"
            case "$id" in
                com.tasty.a|com.tasty.b)
                    stage="$work/stage"
                    rm -rf "$stage"; mkdir -p "$stage/$id"
                    printf 'manifest_version = 1\nid = "%s"\nversion = "%s"\n%s' "$id" "$v" "$min" > "$stage/$id/tasty-plugin.toml"
                    exe="tasty-plugin-${id#com.tasty.}"
                    case "$p" in windows-*) exe="$exe.exe" ;; esac
                    printf '#!/bin/sh\n' > "$stage/$id/$exe"
                    case "$p" in windows-*) chmod 644 "$stage/$id/$exe" ;; *) chmod 755 "$stage/$id/$exe" ;; esac
                    tar -czf "$dir/$f" -C "$stage" "$id"
                    sha=$(sha256 "$dir/$f")
                    ;;
                *) sha=$(printf '%064d' 7) ;;
            esac
            printf '%s\t%s\t%s\t%s\t%s\n' "$id" "$v" "$p" "$f" "$sha" >> "$dir/plugins-$p.tsv"
            printf 'A\t%s\t%s\tsha256:%s\n' "$tag" "$f" "$sha" >> "$work/assets-$tag"
        done
        printf 'A\t%s\tplugins-%s.tsv\tsha256:%s\n' "$tag" "$p" "$(sha256 "$dir/plugins-$p.tsv")" >> "$work/assets-$tag"
    done
    printf 'A\t%s\trelease-meta.toml\tsha256:%s\n' "$tag" "$(sha256 "$dir/release-meta.toml")" >> "$work/assets-$tag"
    printf '%s\n' "$COMMIT" | gh_put "repos/$PLUGINS_REPO/commits/$tag"
}
release v0.1.7 "$PLUGINS_REPO" "$FAKE_EPAINT_TREE" 0.2.1 'min_tasty_version = "9.9.9"
'
release v0.1.6 "$PLUGINS_REPO" "$FAKE_EPAINT_TREE" 0.2.0 ''
release v0.1.5 "$PLUGINS_REPO" 37251c43b1d13d12fb6d4c81f3589ace67a0ac12 0.2.0 ''
release v0.1.4 old/plugins "$FAKE_EPAINT_TREE" 0.2.0 ''
# 첫 페이지는 후보가 아닌 100개(태그 형식이 아님), 둘째 페이지에 후보와 draft.
{
    for i in $(seq 1 100); do printf 'R\tnightly-%s\tfalse\ttrue\n' "$i"; done
} | gh_put "repos/$PLUGINS_REPO/releases?per_page=100&page=1"
# plugin_page2 <tag...>: 둘째 페이지에 draft v0.1.8과 주어진 후보를 둔다.
plugin_page2() {
    local t
    {
        printf 'R\tv0.1.8\ttrue\tfalse\n'
        for t in "$@"; do
            printf 'R\t%s\tfalse\ttrue\n' "$t"
            cat "$work/assets-$t"
        done
    } | gh_put "repos/$PLUGINS_REPO/releases?per_page=100&page=2"
}
plugin_page2 v0.1.7 v0.1.6 v0.1.5 v0.1.4
tasty_list() { gh_put "repos/$TASTY_REPO/releases?per_page=100&page=1"; }
printf 'R\tv0.17.0\tfalse\tfalse\nR\tv0.18.0\tfalse\tfalse\nR\tv0.16.9\tfalse\ttrue\n' | tasty_list

failures=0
run() {
    rm -rf "$work/out" "$work/w" "$FAKE_VALIDATE_LOG"
    rc=0
    bash "$root/scripts/resolve-official-plugins.sh" --out "$work/out" --work "$work/w" "$@" > "$work/log" 2>&1 || rc=$?
}
want_rc() {
    if [ "$rc" = "$2" ]; then
        printf 'ok   %s (rc=%s)\n' "$1" "$rc"
    else
        printf 'FAIL %s (rc=%s, want %s)\n' "$1" "$rc" "$2" >&2
        sed 's/^/    /' "$work/log" >&2
        failures=$((failures + 1))
    fi
}
has() {
    if ! grep -qF -- "$1" "$2"; then
        printf 'FAIL %s: [%s] not in %s\n' "$3" "$1" "$2" >&2
        failures=$((failures + 1))
    fi
}
lacks() {
    if grep -qF -- "$1" "$2"; then
        printf 'FAIL %s: [%s] in %s\n' "$3" "$1" "$2" >&2
        failures=$((failures + 1))
    fi
}

# A. 고르기: 둘째 페이지의 후보, 조건 9에서 떨어진 v0.1.7 다음의 v0.1.6, 감사 묶음.
run
want_rc "selects v0.1.6 after v0.1.7 fails condition 9" 0
has "selected_tag=v0.1.6" "$work/log" "selected"
has "target_version=0.18.0" "$work/log" "actual version"
has "preview=false" "$work/log" "not preview"
lock_sha=$(sha256 "$work/out/official-plugins.lock.toml")
has "lock_sha256=$lock_sha" "$work/log" "lock sha"
has 'id = "com.tasty.b"' "$work/out/official-plugins.lock.toml" "bundled b"
lacks 'com.tasty.x' "$work/out/official-plugins.lock.toml" "x outside BUILTINS"
lacks 'com.tasty.s' "$work/out/official-plugins.lock.toml" "unbundled s"
mkdir -p "$work/audit" && tar -xzf "$work/out/official-plugins-resolution.tar.gz" -C "$work/audit"
r="$work/audit/resolution.txt"
lacks "$work/" "$r" "no runner paths in the record"
for line in "list_pages	2" "target_version	0.18.0" "candidate	v0.1.7	ok" \
        "condition9	v0.1.7	macos-arm64	ineligible" "condition9	v0.1.7	linux-arm64	skipped" \
        "condition9	v0.1.6	linux-arm64	ok" "candidate	v0.1.5	ineligible	8" "candidate	v0.1.4	ineligible	2" \
        "selected	v0.1.6	$COMMIT" "skipped	v0.1.7	ineligible	9	macos-arm64: " "floor_source	legacy	v0.17.0	lock" \
        "prior_floor	com.tasty.a	0.1.5" "floor	com.tasty.a	0.2.0" \
        "floor	com.tasty.b	0.3.0" "builtin	com.tasty.s" "release	v0.1.8	draft=true" "tasty_commit	"; do
    has "$line" "$r" "record line"
done
[ "$(tail -n 1 "$r")" = "lock_sha256	$lock_sha" ] || { echo "FAIL record does not end with the lock sha" >&2; failures=$((failures + 1)); }
[ "$(sha256 "$work/audit/official-plugins.lock.toml")" = "$lock_sha" ] || { echo "FAIL the bundled lock differs from lock_sha256" >&2; failures=$((failures + 1)); }
for t in v0.1.7 v0.1.6 v0.1.5 v0.1.4; do
    cmp -s "$work/audit/candidates/$t/release-meta.toml" "$server/$PLUGINS_REPO/$t/release-meta.toml" \
        || { echo "FAIL audit meta of $t" >&2; failures=$((failures + 1)); }
    [ -f "$work/audit/candidates/$t/plugins-windows-arm64.tsv" ] || { echo "FAIL audit tsv of $t" >&2; failures=$((failures + 1)); }
done
[ "$(cat "$work/out/target-version")" = 0.18.0 ] || { echo "FAIL target-version file" >&2; failures=$((failures + 1)); }
# 조건 9는 후보·플랫폼마다 빈 폴더를 따로 쓴다.
[ -d "$work/w/condition9/v0.1.6/windows-x64/out/com.tasty.a" ] || { echo "FAIL per-platform folder" >&2; failures=$((failures + 1)); }

# B. 미리보기: 원격에 v0.18.0이 없으면 실제 판, 있으면 다음 patch.
run --version-mode auto
want_rc "auto without a remote tag uses the actual version" 0
has "preview=false" "$work/log" "auto actual"
git -C "$root" push -q origin v0.18.0
run --version-mode auto
want_rc "auto with a remote tag previews the next patch" 0
has "target_version=0.18.1" "$work/log" "preview target"
has "preview=true" "$work/log" "preview flag"
has "--tasty-version 0.18.1" "$FAKE_VALIDATE_LOG" "preview reaches the validator"
# 목표 판 0.18.1의 하한은 v0.18.0(잠금 없음)까지 본다. 목표 판 0.18.0은 같은 판을 이 태그로 보고 뺐다.
has "floor_source	legacy	v0.18.0	no-lock" "$work/w/resolution.txt" "preview floor sources"

# C·D. 목록·메타 받기의 환경 오류는 해석 전체 실패다.
touch "$gh_dir/$(gh_key "repos/$PLUGINS_REPO/releases?per_page=100&page=2").fail"
run
want_rc "a failing list page is an environment error" 3
rm -f "$gh_dir/$(gh_key "repos/$PLUGINS_REPO/releases?per_page=100&page=2").fail"
touch "$gh_dir/$(gh_key "repos/$PLUGINS_REPO/commits/v0.1.5").fail"
run
want_rc "a failing tag commit lookup is an environment error" 3
rm -f "$gh_dir/$(gh_key "repos/$PLUGINS_REPO/commits/v0.1.5").fail"
FAKE_CURL_FAIL_MATCH="v0.1.4/release-meta.toml" run
want_rc "a failing meta download is an environment error" 3

# E. 조건 9의 환경 오류는 하위 후보로 내려가지 않는다(v0.1.6 linux-x64 산출물 받기 실패).
FAKE_CURL_FAIL_MATCH="com.tasty.a-0.2.0-linux-x64" run
want_rc "an environment error in condition 9 stops the resolution" 3
lacks "selected_tag=" "$work/log" "no selection after env"
FAKE_VALIDATE_RC=7 run
want_rc "an unknown fetch code is an environment error" 3

# E2. 디스크 실패는 환경 오류다. 조건 9 작업 폴더를 만들지 못하면 첫 후보(v0.1.7)에서 멈추고 하위 후보를 보지
#     않는다. 목록 파일을 쓰지 못해도 빈 목록이 아니라 환경 오류다.
FAKE_GH_PLANT_FILE="$work/w/condition9" run
want_rc "an unwritable condition 9 folder stops the resolution" 3
lacks "condition 9: v0.1.6" "$work/log" "no lower candidate after a disk failure"
lacks "ineligible" "$work/w/condition9.txt" "a disk failure is not a candidate defect"
FAKE_GH_PLANT_DIR="$work/w/lists/plugins-releases.tsv" run
want_rc "an unwritable release list is an environment error" 3

# F. 모든 후보가 떨어지면 후보 없음.
FAKE_VALIDATE_RC=1 run
want_rc "no eligible candidate" 1
has "후보 없음" "$work/log" "no candidate message"
has "candidate	v0.1.5	ineligible	8" "$work/w/resolution.txt" "diagnostic record"
lacks "new official plugin" "$work/log" "no fork hint when candidates passed conditions 1-8"

# G. 조건 1~8을 통과한 후보가 없고 (e)축에서 떨어진 후보가 있으면 포크 안내를 낸다.
plugin_page2 v0.1.5 v0.1.4
run
want_rc "only fork mismatches left" 1
has "new official plugin" "$work/log" "fork hint"
plugin_page2 v0.1.7 v0.1.6 v0.1.5 v0.1.4

# H. 위쪽 공개 정식 판이 있으면 역순 게시라 실패한다.
printf 'R\tv0.17.0\tfalse\tfalse\nR\tv0.18.0\tfalse\tfalse\nR\tv0.19.0\tfalse\tfalse\n' | tasty_list
run
want_rc "an upper public release fails" 1
has "역순 게시 미지원" "$work/log" "reverse order"

# I. 직전 판이 0.18.1 이상이면 그 감사 묶음에서 하한을 읽는다.
printf 'R\tv0.18.0\tfalse\tfalse\nR\tv0.18.1\tfalse\tfalse\n' | tasty_list
mkdir -p "$server/$TASTY_REPO/v0.18.1" "$work/rec"
run --target-version 0.18.2
want_rc "a missing resolution record of the previous release is an environment error" 3
printf 'not a tarball' > "$server/$TASTY_REPO/v0.18.1/official-plugins-resolution.tar.gz"
run --target-version 0.18.2
want_rc "an unreadable resolution record is a defect" 1
printf 'resolution\t1\n' > "$work/rec/resolution.txt"
tar -czf "$server/$TASTY_REPO/v0.18.1/official-plugins-resolution.tar.gz" -C "$work/rec" resolution.txt
run --target-version 0.18.2
want_rc "a resolution record cut after its header is a defect" 1
has "floor 줄이 없다" "$work/log" "header-only record"
printf 'resolution\t1\nfloor\tcom.tasty.a\t0.3.0\n' > "$work/rec/resolution.txt"
tar -czf "$server/$TASTY_REPO/v0.18.1/official-plugins-resolution.tar.gz" -C "$work/rec" resolution.txt
run --target-version 0.18.2
want_rc "the floor of the previous record blocks lower versions" 1
has "floor	com.tasty.a" "$work/w/resolution.txt" "floor from record"
has "ineligible	floor" "$work/w/resolution.txt" "floor verdict"
printf 'resolution\t1\nfloor\tcom.tasty.a\t0.2.0\n' > "$work/rec/resolution.txt"
tar -czf "$server/$TASTY_REPO/v0.18.1/official-plugins-resolution.tar.gz" -C "$work/rec" resolution.txt
run --target-version 0.18.2
want_rc "an equal floor passes" 0
has "selected_tag=v0.1.6" "$work/log" "selected with record floor"
printf 'R\tv0.17.0\tfalse\tfalse\nR\tv0.18.0\tfalse\tfalse\n' | tasty_list

# J·K. 도구 빌드 실패와 인자 오류.
saved_bin="$TASTY_OFFICIAL_PLUGINS_BIN"
saved_path="$PATH"
unset TASTY_OFFICIAL_PLUGINS_BIN
PATH="$stub/badcargo:$PATH"
run
want_rc "tool build failure is an environment error" 3
PATH="$saved_path"
export TASTY_OFFICIAL_PLUGINS_BIN="$saved_bin"
run --frobnicate
want_rc "unknown argument" 2
run --target-version 0.18
want_rc "malformed target" 2

if [ "$failures" -ne 0 ]; then
    echo "$failures check(s) failed" >&2
    exit 1
fi
echo "all resolve cases passed"
