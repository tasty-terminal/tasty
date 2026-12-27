#!/usr/bin/env bash
# scripts/release-reuse-packages.sh 의 이름 판독, 검증, stage, fetch를 스텁 gh로 확인한다.
# 스텁은 API 응답을 jq 필터가 낸 뒤의 탭 구분 줄(FAKE_DIR의 파일)로 돌려주고, `gh run download`는
# FAKE_DIR/artifact-<실행 id> 폴더를 복사한다. 받은 argv는 FAKE_DIR/argv.log에 남긴다.
# 스텁은 jq 필터를 실행하지 않으므로 필터 글자는 argv 비교로만 고정한다.
# 사용: release-reuse-packages.sh <저장소 루트> <비어 있는 임시 폴더>
set -u -o pipefail
root="$(cd "$1" && pwd -P)"
work="$(cd "$2" && pwd -P)"
script="$root/scripts/release-reuse-packages.sh"
version="9.8.7"
sha="1111111111111111111111111111111111111111"
other_sha="2222222222222222222222222222222222222222"

stub="$work/stub"
mkdir -p "$stub"
cat > "$stub/gh" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FAKE_DIR/argv.log"
if [ "$1" = api ]; then
    case "$2" in
        */actions/workflows/build-check.yml/runs\?*)
            [ -f "$FAKE_DIR/runs.tsv" ] || exit 1
            cat "$FAKE_DIR/runs.tsv"
            ;;
        */actions/runs/*/jobs\?*)
            id="${2#*/actions/runs/}"
            cat "$FAKE_DIR/jobs-${id%%/*}.tsv" || exit 1
            ;;
        */actions/runs/*/artifacts\?*)
            id="${2#*/actions/runs/}"
            cat "$FAKE_DIR/artifacts-${id%%/*}.tsv" || exit 1
            ;;
        *) exit 97 ;;
    esac
    exit 0
fi
if [ "$1" = run ] && [ "$2" = download ]; then
    id="$3"
    dir=""
    while [ "$#" -gt 0 ]; do
        if [ "$1" = --dir ]; then dir="$2"; fi
        shift
    done
    [ -d "$FAKE_DIR/artifact-$id" ] || exit 1
    mkdir -p "$dir"
    cp -R "$FAKE_DIR/artifact-$id/." "$dir/"
    exit 0
fi
exit 98
STUB
chmod +x "$stub/gh"
export PATH="$stub:$PATH" GITHUB_REPOSITORY="owner/repo"
unset GITHUB_OUTPUT
export TASTY_OFFICIAL_PLUGINS_LOCK="$work/official-plugins.lock.toml"
printf 'schema = 1\ntag = "v1.0.0"\n' > "$TASTY_OFFICIAL_PLUGINS_LOCK"
marker="official-plugins-lock.sha256"

failures=0
ok() { printf 'ok   %s\n' "$1"; }
fail() {
    printf 'FAIL %s\n' "$1" >&2
    shift
    [ "$#" -eq 0 ] || printf '    %s\n' "$@" >&2
    failures=$((failures + 1))
}
check() {
    local what="$1"
    shift
    if "$@"; then ok "$what"; else fail "$what"; fi
}

sum_of() {
    if command -v sha256sum > /dev/null 2>&1; then
        sha256sum "$1" | awk '{ print $1 }'
    else
        shasum -a 256 "$1" | awk '{ print $1 }'
    fi
}

# make_packages <잡> <폴더>: 그 잡의 기대 파일과 맞는 체크섬 목록을 만든다.
make_packages() {
    local job="$1" dir="$2" name sums=""
    mkdir -p "$dir"
    while IFS= read -r name; do
        case "$name" in
            SHA256SUMS-*.txt) sums="$name" ;;
            *) printf 'content of %s\n' "$name" > "$dir/$name" ;;
        esac
    done < <(bash "$script" names "$job" "$version")
    : > "$dir/$sums"
    while IFS= read -r name; do
        case "$name" in
            SHA256SUMS-*.txt) ;;
            *) printf '%s  %s\n' "$(sum_of "$dir/$name")" "$name" >> "$dir/$sums" ;;
        esac
    done < <(bash "$script" names "$job" "$version")
}

# make_artifact <잡> <폴더>: 이 실행과 같은 해석 잠금으로 만든 Build Check 아티팩트. 패키지에 잠금 표지를 더한다.
make_artifact() {
    make_packages "$1" "$2"
    sum_of "$TASTY_OFFICIAL_PLUGINS_LOCK" > "$2/$marker"
}

# 경우마다 새 FAKE_DIR과 dist를 쓴다.
case_no=0
new_case() {
    case_no=$((case_no + 1))
    export FAKE_DIR="$work/case-$case_no/fake"
    dist="$work/case-$case_no/dist"
    out="$work/case-$case_no/out"
    mkdir -p "$FAKE_DIR"
    : > "$FAKE_DIR/argv.log"
}
# run_fetch <잡>: 출력은 $out, 종료 코드는 $rc.
run_fetch() {
    rc=0
    bash "$script" fetch "$1" "$version" "$dist" "$sha" > "$out" 2>&1 || rc=$?
}
# 다시 쓰지 않은 실행은 0으로 끝나고 reused=false를 내며 dist와 받기 폴더에 파일을 남기지 않는다.
expect_fallback() {
    local what="$1" needle="$2" left
    left="$(find "$(dirname "$dist")" -mindepth 1 -not -path "$FAKE_DIR*" -not -name out)"
    left="$(head -5 <<< "$left")"
    if [ "$rc" -eq 0 ] && grep -q -x 'reused=false' "$out" && grep -q -F -- "$needle" "$out" && [ -z "$left" ]; then
        ok "$what"
    else
        fail "$what" "rc=$rc left=[$left]" "$(cat "$out")"
    fi
}
expect_reused() {
    local what="$1" job="$2" run="$3" want got left
    want="$(bash "$script" names "$job" "$version")"
    got="$(find "$dist" -mindepth 1 -maxdepth 1 2> /dev/null | sed 's|.*/||' | LC_ALL=C sort)"
    left="$(find "$(dirname "$dist")" -maxdepth 1 -name '*.reuse.*')"
    if [ "$rc" -eq 0 ] && grep -q -x 'reused=true' "$out" && [ "$want" = "$got" ] && [ -z "$left" ] \
        && grep -q -E "^run download $run --repo owner/repo --name $(bash "$script" artifact "$job") --dir .*\.reuse\.[A-Za-z0-9]+/files\$" "$FAKE_DIR/argv.log" \
        && bash "$script" verify "$job" "$version" "$dist" > /dev/null; then
        ok "$what"
    else
        fail "$what" "rc=$rc got=[$got]" "$(cat "$out")" "$(cat "$FAKE_DIR/argv.log")"
    fi
}
tsv() { printf '%s\t%s\t%s\n' "$@"; }

# ── 이름 판독 ────────────────────────────────────────────────────────────────
count() { bash "$script" names "$1" "$version" | grep -c .; }
check 'macOS 잡은 파일 3개' [ "$(count build-macos)" -eq 3 ]
check 'Windows x64 잡은 파일 4개' [ "$(count build-windows)" -eq 4 ]
check 'Linux x64 잡은 파일 6개' [ "$(count build-linux-x64)" -eq 6 ]
check '이름에 버전이 들어간다' grep -q -x "tasty-$version-linux-x64.tar.gz" <(bash "$script" names build-linux-x64 "$version")
check '체크섬 목록 이름' grep -q -x 'SHA256SUMS-windows.txt' <(bash "$script" names build-windows "$version")
refuses() { ! bash "$script" "$@" > /dev/null 2>&1; }
check 'ARM64 잡은 받지 않는다' refuses names build-windows-arm64 "$version"
check '버전 형식이 아니면 받지 않는다' refuses names build-macos 'v1.2'
check '아티팩트 이름은 잡마다 다르다' [ "$(for j in build-macos build-windows build-linux-x64; do bash "$script" artifact "$j"; done | sort -u | grep -c .)" -eq 3 ]

# ── stage ───────────────────────────────────────────────────────────────────
new_case
export GITHUB_OUTPUT="$work/case-$case_no/github-output"
# stage는 Cargo.toml의 버전을 쓰므로 그 버전으로 파일을 만든다.
version_saved="$version"
version="$(grep -m1 '^version' "$root/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')"
make_packages build-linux-x64 "$dist"
mkdir -p "$dist/tasty-staging"
echo other > "$dist/unrelated.txt"
rc=0
bash "$script" stage build-linux-x64 "$dist" > "$out" 2>&1 || rc=$?
if [ "$rc" -eq 0 ] && [ "$(find "$dist/release-packages" -mindepth 1 | grep -c .)" -eq 7 ] \
    && [ "$(cat "$dist/release-packages/$marker")" = "$(sum_of "$TASTY_OFFICIAL_PLUGINS_LOCK")" ] \
    && [ -f "$dist/unrelated.txt" ] && [ -d "$dist/tasty-staging" ] \
    && grep -q -x 'artifact=packages-linux-x64' "$GITHUB_OUTPUT"; then
    ok 'stage는 올릴 파일만 release-packages로 옮기고 잠금의 SHA-256을 표지에 적는다'
else
    fail 'stage는 올릴 파일만 release-packages로 옮기고 잠금의 SHA-256을 표지에 적는다' "rc=$rc" "$(cat "$out")"
fi
new_case
make_packages build-macos "$dist"
rm "$dist/tasty-headless-$version-macos-arm64.tar.gz"
rc=0
bash "$script" stage build-macos "$dist" > "$out" 2>&1 || rc=$?
if [ "$rc" -eq 1 ] && grep -q 'did not produce' "$out" && [ ! -e "$dist/release-packages" ]; then
    ok 'stage는 빠진 파일이 있으면 실패한다'
else
    fail 'stage는 빠진 파일이 있으면 실패한다' "rc=$rc" "$(cat "$out")"
fi
new_case
make_packages build-windows "$dist"
echo tampered >> "$dist/tasty-$version-windows-x64.msi"
rc=0
bash "$script" stage build-windows "$dist" > "$out" 2>&1 || rc=$?
if [ "$rc" -eq 1 ] && grep -q 'does not match its SHA-256' "$out"; then
    ok 'stage는 체크섬이 다르면 실패한다'
else
    fail 'stage는 체크섬이 다르면 실패한다' "rc=$rc" "$(cat "$out")"
fi
# expect_stage_needs_lock <이름> <TASTY_OFFICIAL_PLUGINS_LOCK 값>: 옮기기 전에 1로 실패한다.
expect_stage_needs_lock() {
    new_case
    make_packages build-macos "$dist"
    rc=0
    TASTY_OFFICIAL_PLUGINS_LOCK="$2" bash "$script" stage build-macos "$dist" > "$out" 2>&1 || rc=$?
    if [ "$rc" -eq 1 ] && grep -q 'TASTY_OFFICIAL_PLUGINS_LOCK names no resolved lock' "$out" && [ ! -e "$dist/release-packages" ]; then
        ok "$1"
    else
        fail "$1" "rc=$rc" "$(cat "$out")"
    fi
}
expect_stage_needs_lock 'stage는 해석 잠금 환경변수가 없으면 실패한다' ''
expect_stage_needs_lock 'stage는 해석 잠금 파일이 없으면 실패한다' "$work/no-such-lock.toml"
version="$version_saved"
unset GITHUB_OUTPUT

# ── fetch: 다시 쓰는 경우 ───────────────────────────────────────────────────
new_case
tsv 501 "$sha" > "$FAKE_DIR/runs.tsv"
tsv build-macos success 1 > "$FAKE_DIR/jobs-501.tsv"
tsv build-linux-x64 success 2 >> "$FAKE_DIR/jobs-501.tsv"
tsv packages-linux-x64 false 9 > "$FAKE_DIR/artifacts-501.tsv"
make_artifact build-linux-x64 "$FAKE_DIR/artifact-501"
export GITHUB_OUTPUT="$work/case-$case_no/github-output"
run_fetch build-linux-x64
expect_reused '아티팩트가 있고 맞으면 다시 쓴다' build-linux-x64 501
check '잠금 표지는 dist로 옮기지 않는다' [ ! -e "$dist/$marker" ]
check '받기는 패키지 아티팩트 한 번뿐이다' [ "$(grep -c '^run download' "$FAKE_DIR/argv.log")" -eq 1 ]
check '다시 쓴 결과를 GITHUB_OUTPUT에 남긴다' grep -q -x 'reused=true' "$GITHUB_OUTPUT"
unset GITHUB_OUTPUT
want_calls="api repos/owner/repo/actions/workflows/build-check.yml/runs?head_sha=$sha&per_page=100 --jq .workflow_runs[] | [.id, .head_sha] | @tsv
api repos/owner/repo/actions/runs/501/jobs?filter=latest&per_page=100 --jq .jobs[] | [.name, (.conclusion // \"none\"), .id] | @tsv
api repos/owner/repo/actions/runs/501/artifacts?name=packages-linux-x64&per_page=100 --jq .artifacts[] | [.name, .expired, .id] | @tsv"
if [ "$(grep '^api ' "$FAKE_DIR/argv.log")" = "$want_calls" ]; then
    ok 'API 호출과 필터가 정해진 글자다'
else
    fail 'API 호출과 필터가 정해진 글자다' "$(cat "$FAKE_DIR/argv.log")"
fi

new_case
tsv 501 "$sha" > "$FAKE_DIR/runs.tsv"
tsv build-windows success 1 > "$FAKE_DIR/jobs-501.tsv"
tsv packages-windows-x64 false 9 > "$FAKE_DIR/artifacts-501.tsv"
make_artifact build-windows "$FAKE_DIR/artifact-501"
sed 's/$/\r/' "$FAKE_DIR/artifact-501/SHA256SUMS-windows.txt" > "$FAKE_DIR/crlf"
mv "$FAKE_DIR/crlf" "$FAKE_DIR/artifact-501/SHA256SUMS-windows.txt"
run_fetch build-windows
expect_reused 'CRLF로 끝난 체크섬 목록도 읽는다' build-windows 501

# 최신 실행의 잡이 실패·취소됐으면 그 실행을 건너뛰고 잡이 성공한 앞선 실행을 쓴다.
new_case
{
    tsv 703 "$sha"
    tsv 702 "$sha"
    tsv 701 "$other_sha"
    tsv 700 "$sha"
} > "$FAKE_DIR/runs.tsv"
{
    tsv build-macos failure 1
    tsv build-linux-x64 success 2
} > "$FAKE_DIR/jobs-703.tsv"
tsv build-macos cancelled 1 > "$FAKE_DIR/jobs-702.tsv"
tsv build-macos success 1 > "$FAKE_DIR/jobs-701.tsv"
tsv build-macos success 1 > "$FAKE_DIR/jobs-700.tsv"
for id in 703 702 701 700; do
    tsv packages-macos-arm64 false 9 > "$FAKE_DIR/artifacts-$id.tsv"
    make_artifact build-macos "$FAKE_DIR/artifact-$id"
done
run_fetch build-macos
expect_reused '잡이 실패·취소된 실행과 다른 커밋의 실행은 건너뛴다' build-macos 700

# ── fetch: 빌드로 돌아가는 경우 ─────────────────────────────────────────────
new_case
: > "$FAKE_DIR/runs.tsv"
run_fetch build-macos
expect_fallback '실행이 없으면 빌드한다' '::notice::No Build Check run'
no_download() { ! grep -q '^run download' "$FAKE_DIR/argv.log"; }
check '실행이 없으면 받기를 부르지 않는다' no_download

new_case
run_fetch build-macos
expect_fallback '실행 목록을 받지 못하면 빌드한다' '::warning::could not list Build Check runs'

new_case
tsv 501 "$sha" > "$FAKE_DIR/runs.tsv"
tsv build-macos none 1 > "$FAKE_DIR/jobs-501.tsv"
tsv packages-macos-arm64 false 9 > "$FAKE_DIR/artifacts-501.tsv"
make_artifact build-macos "$FAKE_DIR/artifact-501"
run_fetch build-macos
expect_fallback '잡이 아직 끝나지 않았으면 빌드한다' '::notice::No Build Check run'

new_case
tsv 501 "$sha" > "$FAKE_DIR/runs.tsv"
tsv build-macos success 1 > "$FAKE_DIR/jobs-501.tsv"
tsv packages-macos-arm64 true 9 > "$FAKE_DIR/artifacts-501.tsv"
make_artifact build-macos "$FAKE_DIR/artifact-501"
run_fetch build-macos
expect_fallback '아티팩트가 만료됐으면 빌드한다' 'no unexpired artifact packages-macos-arm64'

new_case
tsv 501 "$sha" > "$FAKE_DIR/runs.tsv"
tsv build-macos success 1 > "$FAKE_DIR/jobs-501.tsv"
: > "$FAKE_DIR/artifacts-501.tsv"
run_fetch build-macos
expect_fallback '아티팩트가 없으면 빌드한다' '::notice::No Build Check run'

# 아래 경우는 모두 아티팩트를 받은 뒤 검증에서 떨어진다.
# broken <이름> <기대 사유> <잡>: 호출 전에 $FAKE_DIR/artifact-501을 망가뜨려 둔다.
prepare_broken() {
    new_case
    tsv 501 "$sha" > "$FAKE_DIR/runs.tsv"
    tsv "$1" success 1 > "$FAKE_DIR/jobs-501.tsv"
    tsv "$(bash "$script" artifact "$1")" false 9 > "$FAKE_DIR/artifacts-501.tsv"
    make_artifact "$1" "$FAKE_DIR/artifact-501"
}
expect_rejected() {
    run_fetch "$2"
    if grep -q -F '::warning::' "$out" && grep -q -F 'failed verification' "$out" && grep -q -F 'instead of publishing it' "$out"; then
        expect_fallback "$1" "$3"
    else
        fail "$1" "검증 실패 경고가 없다" "$(cat "$out")"
    fi
}

prepare_broken build-linux-x64
echo tampered >> "$FAKE_DIR/artifact-501/tasty_${version}-1_amd64.deb"
expect_rejected '체크섬이 다르면 올리지 않고 빌드한다' build-linux-x64 "tasty_${version}-1_amd64.deb does not match its SHA-256"

prepare_broken build-linux-x64
echo extra > "$FAKE_DIR/artifact-501/extra.bin"
expect_rejected '기대하지 않은 파일이 있으면 빌드한다' build-linux-x64 'file set differs'

prepare_broken build-linux-x64
rm "$FAKE_DIR/artifact-501/Tasty-${version}-x86_64.AppImage"
expect_rejected '파일이 빠졌으면 빌드한다' build-linux-x64 'file set differs'

prepare_broken build-windows
grep -v '\.msi$' "$FAKE_DIR/artifact-501/SHA256SUMS-windows.txt" > "$FAKE_DIR/short"
mv "$FAKE_DIR/short" "$FAKE_DIR/artifact-501/SHA256SUMS-windows.txt"
expect_rejected '체크섬 목록에 빠진 파일이 있으면 빌드한다' build-windows 'SHA256SUMS-windows.txt lists'

prepare_broken build-macos
echo 'not a checksum line' >> "$FAKE_DIR/artifact-501/SHA256SUMS-macos.txt"
expect_rejected '체크섬 목록의 줄 형식이 다르면 빌드한다' build-macos 'malformed line in SHA256SUMS-macos.txt'

# 다른 버전의 패키지(이름이 다르다)는 체크섬이 맞아도 쓰지 않는다.
prepare_broken build-macos
rm -rf "$FAKE_DIR/artifact-501"
version_saved="$version"
version="9.8.6"
make_artifact build-macos "$FAKE_DIR/artifact-501"
version="$version_saved"
expect_rejected '다른 버전의 패키지는 쓰지 않는다' build-macos 'file set differs'

prepare_broken build-macos
rm -rf "$FAKE_DIR/artifact-501"
run_fetch build-macos
expect_fallback '받기가 실패하면 빌드한다' '::warning::could not download artifact'

# 번들한 공식 플러그인이 다르거나 확인할 수 없으면 받은 패키지를 버리고 빌드한다.
other_release='::warning::Build Check bundled a different official plugin release'
prepare_broken build-macos
printf 'schema = 1\ntag = "v1.0.1"\n' > "$FAKE_DIR/other.lock.toml"
sum_of "$FAKE_DIR/other.lock.toml" > "$FAKE_DIR/artifact-501/$marker"
run_fetch build-macos
expect_fallback '다른 플러그인 Release를 번들한 패키지는 쓰지 않는다' "$other_release"

prepare_broken build-macos
rm "$FAKE_DIR/artifact-501/$marker"
run_fetch build-macos
expect_fallback '잠금 표지가 없는 아티팩트는 쓰지 않는다' "$other_release"

prepare_broken build-macos
echo extra >> "$FAKE_DIR/artifact-501/$marker"
run_fetch build-macos
expect_fallback '잠금 표지의 형식이 다르면 빌드한다' "$other_release"

prepare_broken build-macos
TASTY_OFFICIAL_PLUGINS_LOCK="" run_fetch build-macos
expect_fallback '이 실행의 해석 잠금이 없으면 빌드한다' '::warning::TASTY_OFFICIAL_PLUGINS_LOCK names no resolved lock'

if [ "$failures" -ne 0 ]; then
    echo "$failures failure(s)" >&2
    exit 1
fi
echo "all passed"
