#!/usr/bin/env bash
# scripts/release-resume.sh 의 이름 판독, plan, verify를 스텁 gh로 확인한다.
# 스텁은 API 응답을 jq 필터가 낸 뒤의 탭 구분 줄로 돌려준다. jq 필터 자체는 실행하지 않는다.
# 사용: release-resume.sh <저장소 루트> <비어 있는 임시 폴더>
set -u -o pipefail
root="$(cd "$1" && pwd -P)"
work="$(cd "$2" && pwd -P)"
script="$root/scripts/release-resume.sh"
version="9.8.7"

mkdir -p "$work/stub" "$work/fake"
cat > "$work/stub/gh" <<'STUB'
#!/usr/bin/env bash
if [ "$1" = api ]; then
    case "$3" in
        repos/owner/repo/releases\?*) cat "$FAKE_DIR/releases.tsv" ;;
        repos/owner/repo/releases/77/assets\?*) cat "$FAKE_DIR/assets.tsv" ;;
        *) exit 97 ;;
    esac
    exit
fi
if [ "$1 $2 $3" = "release download v9.8.7" ]; then
    while [ "$#" -gt 0 ]; do
        if [ "$1" = --pattern ]; then cat "$FAKE_DIR/$2"; exit; fi
        shift
    done
fi
exit 98
STUB
chmod +x "$work/stub/gh"
export PATH="$work/stub:$PATH" GITHUB_REPOSITORY="owner/repo" FAKE_DIR="$work/fake"
export GITHUB_OUTPUT="$work/output"

failures=0
ok() { printf 'ok   %s\n' "$1"; }
fail() {
    printf 'FAIL %s\n' "$1" >&2
    sed 's/^/    /' "$work/out" >&2
    failures=$((failures + 1))
}
run() {
    rc=0
    : > "$GITHUB_OUTPUT"
    bash "$script" "$@" > "$work/out" 2>&1 || rc=$?
}
# expect <이름> <종료 코드> <출력에 있어야 할 글자>
expect() {
    if [ "$rc" -eq "$2" ] && grep -qF -- "$3" "$work/out" "$GITHUB_OUTPUT"; then ok "$1"; else fail "$1 (rc=$rc)"; fi
}

hash_of() { printf '%064d' "$(printf '%s' "$1" | cksum | cut -d' ' -f1)"; }
# 모든 파일이 올라간 초안을 만든다.
full_draft() {
    local job name sums
    printf '77\ttrue\n' > "$FAKE_DIR/releases.tsv"
    : > "$FAKE_DIR/assets.tsv"
    rm -f "$FAKE_DIR"/SHA256SUMS-*.txt
    while IFS=$'\t' read -r job name; do
        printf '%s\tuploaded\tsha256:%s\n' "$name" "$(hash_of "$name")" >> "$FAKE_DIR/assets.tsv"
        sums="$(grep "^$job"$'\t'SHA256SUMS "$work/names" | cut -f2)"
        [ "$name" = "$sums" ] || printf '%s  %s\r\n' "$(hash_of "$name")" "$name" >> "$FAKE_DIR/$sums"
    done < "$work/names"
}
drop() { grep -v "$1" "$FAKE_DIR/assets.tsv" > "$work/t"; mv "$work/t" "$FAKE_DIR/assets.tsv"; }

bash "$script" names "$version" > "$work/names" || exit 1
cp "$work/names" "$work/out"
if [ "$(cut -f1 "$work/names" | sort -u | tr '\n' ' ')" = "build-linux-arm64 build-linux-x64 build-macos build-windows build-windows-arm64 " ] \
    && [ "$(wc -l < "$work/names")" -eq 23 ]; then ok "five jobs upload 23 files"; else fail "five jobs upload 23 files"; fi

full_draft
run plan "v$version"
expect "a full draft skips every job" 0 "skip_jobs=,build-linux-arm64,build-linux-x64,build-macos,build-windows,build-windows-arm64,"
run verify "v$version"
expect "a full draft verifies" 0 "build-windows-arm64: 4 files match"

drop 'arm64.deb\|aarch64\|linux-arm64'
run plan "v$version"
expect "only the job without files is built" 0 "skip_jobs=,build-linux-x64,build-macos,build-windows,build-windows-arm64,"
run verify "v$version"
expect "a missing platform is not published" 1 "differ from the upload list"

full_draft
drop 'windows-x64.msi'
run plan "v$version"
expect "a job with one missing file is built" 0 "skip_jobs=,build-linux-arm64,build-linux-x64,build-macos,build-windows-arm64,"

full_draft
sed "s/\(windows-x64.msi.\)uploaded/\1starter/" "$FAKE_DIR/assets.tsv" > "$work/t" && mv "$work/t" "$FAKE_DIR/assets.tsv"
run plan "v$version"
expect "an unfinished upload counts as missing" 0 "build-windows: build, missing tasty-9.8.7-windows-x64.msi"

full_draft
printf 'extra.zip\tuploaded\tsha256:0\n' >> "$FAKE_DIR/assets.tsv"
run verify "v$version"
expect "an extra file is not published" 1 "> extra.zip"

full_draft
sed "s/^\(Tasty-9.8.7-macos-arm64.dmg.*\)sha256:.*/\1sha256:bad/" "$FAKE_DIR/assets.tsv" > "$work/t" && mv "$work/t" "$FAKE_DIR/assets.tsv"
run verify "v$version"
expect "a wrong hash is not published" 1 "Tasty-9.8.7-macos-arm64.dmg does not match"

full_draft
sed '/headless/d' "$FAKE_DIR/SHA256SUMS-macos.txt" > "$work/t" && mv "$work/t" "$FAKE_DIR/SHA256SUMS-macos.txt"
run verify "v$version"
expect "a file missing from the checksum list is not published" 1 "does not list exactly"

full_draft
printf '77\tfalse\n' > "$FAKE_DIR/releases.tsv"
run plan "v$version"
expect "a published release is refused by plan" 1 "already published"
run verify "v$version"
expect "a published release is refused by verify" 1 "already published"
: > "$FAKE_DIR/releases.tsv"
run plan "v$version"
expect "a tag without a release is refused" 1 "no release for"
rm "$FAKE_DIR/releases.tsv"
run plan "v$version"
expect "a failed API call is not read as an empty draft" 1 "could not list releases"
run plan "$version"
expect "a tag without v is refused" 1 "tag is not"
run plan
expect "a missing argument is a usage error" 2 "release-resume.sh plan"

[ "$failures" -eq 0 ]
