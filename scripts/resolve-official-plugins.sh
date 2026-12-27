#!/usr/bin/env bash
# 공식 플러그인 해석: 이 체크아웃이 번들할 공식 플러그인 Release를 플러그인 레포의 공개 Release에서 고르고
# 번들 집합만 담은 해석 잠금과 감사 묶음을 만든다. 규칙과 결과 분류의 정본은
# docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절이다.
#
# 사용: scripts/resolve-official-plugins.sh --out <dir> --work <dir>
#           [--target-version <X.Y.Z> | --version-mode actual|auto] [--tasty-tag <tag>]
#   --out: official-plugins.lock.toml(해석 잠금), official-plugins-resolution.tar.gz(감사 묶음:
#     resolution.txt, 해석 잠금 사본, 판정한 후보의 메타·TSV), target-version을 쓴다.
#   --work: 목록·후보 메타·조건 9의 받은 파일을 둘 빈 폴더(후보·플랫폼마다 따로 비운 폴더를 그 아래 만든다).
#   --target-version: 목표 판을 직접 준다. Cargo.toml 판과 다르면 미리보기다.
#   --version-mode: actual(기본)은 Cargo.toml 판, auto는 원격(origin)에 태그 v<Cargo.toml 판>이 이미 있으면
#     그 다음 patch를 미리보기 목표 판으로 쓴다.
#   --tasty-tag: 감사 기록에 적을 Tasty 태그(태그 실행만).
# 표준 출력 끝에 lock_sha256=·target_version=·preview=·selected_tag= 줄을 낸다.
#
# 순서: 플러그인 레포 공개 Release 목록을 끝 페이지까지 받고(gh api), vX.Y.Z 태그 후보마다 자산 명부·태그 커밋·
# 메타·TSV를 받는다 → Tasty 공개 정식 판에서 누적 하한을 구한다 → official-plugins resolve로 조건 1~8을 판정한다 →
# 통과한 후보를 높은 태그부터 조건 9(5플랫폼 실물: fetch-official-plugins.sh와 같은 받기 단계)로 보고 처음 통과한
# 것을 고른다.
# 종료 코드: 0 고름, 1 후보 없음·하한 기록 결함·역순 게시, 2 인자 오류, 3 환경 오류(네트워크·HTTP 오류, 도구 없음·
# 빌드 실패, 디스크, 태그 객체 없음, 모르는 종료 코드). 환경 오류는 RESOLVE_RETRIES(기본 3)번 시도한 뒤 해석 전체를
# 멈추고 하위 후보로 내려가지 않는다. 시도 사이 대기는 RESOLVE_RETRY_DELAY초(기본 5).
# 레포: TASTY_OFFICIAL_PLUGINS_REPO(기본 tasty-terminal/tasty-official-plugins), TASTY_RELEASE_REPO(기본
# tasty-terminal/tasty). 필요한 것: bash(3.2 이상), gh(인증), curl, tar, git, cargo.
# 1은 아래에서 명시적으로만 낸다. 그 밖에 예기치 않게 실패한 명령(폴더·파일 준비, 쓰기 등)은 ERR 덫이 환경
# 오류 3으로 끝낸다.
set -Eeuo pipefail

usage() {
    cat <<'USAGE'
Usage:
  resolve-official-plugins.sh --out <dir> --work <dir>
      [--target-version <X.Y.Z> | --version-mode actual|auto] [--tasty-tag <tag>]
USAGE
    exit "${1:-2}"
}

root="$(cd "$(dirname "$0")/.." && pwd)"
out=""
work=""
target=""
mode="actual"
tasty_tag="-"
plugin_repo="${TASTY_OFFICIAL_PLUGINS_REPO:-tasty-terminal/tasty-official-plugins}"
tasty_repo="${TASTY_RELEASE_REPO:-tasty-terminal/tasty}"
retries="${RESOLVE_RETRIES:-3}"
retry_delay="${RESOLVE_RETRY_DELAY:-5}"
version_re='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
tag_re='^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'

while [[ $# -gt 0 ]]; do
    case "$1" in
        --out) [[ $# -ge 2 ]] || usage 2; out="$2"; shift 2 ;;
        --work) [[ $# -ge 2 ]] || usage 2; work="$2"; shift 2 ;;
        --target-version) [[ $# -ge 2 ]] || usage 2; target="$2"; shift 2 ;;
        --version-mode) [[ $# -ge 2 ]] || usage 2; mode="$2"; shift 2 ;;
        --tasty-tag) [[ $# -ge 2 ]] || usage 2; tasty_tag="$2"; shift 2 ;;
        -h|--help) usage 0 ;;
        *) echo "Error: unknown argument: $1" >&2; usage 2 ;;
    esac
done
if [[ -z "$out" || -z "$work" ]]; then
    echo "Error: --out and --work are required" >&2
    usage 2
fi
case "$mode" in actual|auto) ;; *) echo "Error: --version-mode must be actual or auto" >&2; usage 2 ;; esac
if [[ -n "$target" && ! "$target" =~ $version_re ]]; then
    echo "Error: --target-version must be MAJOR.MINOR.PATCH: $target" >&2
    usage 2
fi

env_fail() {
    echo "Error (environment): $*" >&2
    echo "resolution failed: environment error; rerun the same tag or job" >&2
    exit 3
}
trap 'env_fail "command failed: $BASH_COMMAND"' ERR

for t in gh curl tar git; do
    command -v "$t" >/dev/null 2>&1 || env_fail "$t not found in PATH"
done
if [[ -z "${TASTY_OFFICIAL_PLUGINS_BIN:-}" || -z "${TASTY_VALIDATE_PLUGIN_DIRS_BIN:-}" ]]; then
    command -v cargo >/dev/null 2>&1 || env_fail "cargo not found in PATH"
fi
# shellcheck source=scripts/lib/official-plugins-tools.sh
. "$root/scripts/lib/official-plugins-tools.sh"
official_plugin_tools "$root" || env_fail "could not build the official plugin tools"
# 조건 9가 부르는 받기 스크립트도 같은 실행 파일을 쓴다.
export TASTY_OFFICIAL_PLUGINS_BIN="$OFFICIAL_PLUGINS_BIN"
export TASTY_VALIDATE_PLUGIN_DIRS_BIN="$VALIDATE_PLUGIN_DIRS_BIN"

mkdir -p "$out" "$work" || env_fail "cannot create $out or $work"
out="$(cd "$out" && pwd)"
work="$(cd "$work" && pwd)"

# retry <명령...>: 환경 오류로 다룰 명령을 정해진 횟수만큼 시도한다. 마지막 종료 코드를 돌려준다.
retry() {
    local n=1 rc=0
    while :; do
        rc=0
        "$@" || rc=$?
        [[ "$rc" -ne 0 ]] || return 0
        [[ "$n" -lt "$retries" ]] || return "$rc"
        echo "==> retry $n/$retries after rc=$rc: $1 ${2:-}" >&2
        sleep "$retry_delay"
        n=$((n + 1))
    done
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

cargo_version=$(awk -f "$root/scripts/lib/toml-scan.awk" "$root/Cargo.toml" | awk -F'\t' '
    $1 == "H" { in_pkg = ($2 == "[package]") }
    in_pkg && $1 == "K" && $3 == "version" && $4 == "basic" && v == "" { v = $5 }
    END { print v }')
[[ "$cargo_version" =~ $version_re ]] || env_fail "cannot read [package].version from $root/Cargo.toml"
tasty_commit=$(git -C "$root" rev-parse 'HEAD^{commit}') || env_fail "cannot read HEAD"

# 목표 판과 미리보기 여부.
preview=false
if [[ -n "$target" ]]; then
    [[ "$target" == "$cargo_version" ]] || preview=true
elif [[ "$mode" == auto ]]; then
    remote_tag=""
    remote_tag=$(retry git -C "$root" ls-remote --tags origin "refs/tags/v$cargo_version") \
        || env_fail "git ls-remote origin failed"
    if [[ -n "$remote_tag" ]]; then
        IFS=. read -r major minor patch <<<"$cargo_version"
        target="$major.$minor.$((patch + 1))"
        preview=true
    else
        target="$cargo_version"
    fi
else
    target="$cargo_version"
fi
echo "==> target Tasty version $target (preview=$preview, Cargo.toml $cargo_version, commit $tasty_commit)"

# list_releases <레포> <출력>: 공개 Release 목록을 끝 페이지까지 받는다. 줄: R\t태그\tdraft\tprerelease,
# A\t태그\t자산\tdigest. 페이지 수를 표준 출력에 낸다.
list_releases() {
    local repo="$1" dest="$2" page=1 count jq
    # shellcheck disable=SC2016
    jq='.[] | .tag_name as $t | ("R\t" + $t + "\t" + (.draft|tostring) + "\t" + (.prerelease|tostring)),
        (.assets[] | "A\t" + $t + "\t" + .name + "\t" + (.digest // ""))'
    : > "$dest" || env_fail "cannot write $dest"
    while :; do
        retry gh api "repos/$repo/releases?per_page=100&page=$page" --jq "$jq" > "$dest.page" \
            || env_fail "could not list releases of $repo (page $page)"
        cat "$dest.page" >> "$dest" || env_fail "cannot append page $page to $dest"
        # 빈 페이지(0)와 읽기 실패를 가른다: awk는 일치가 없어도 0으로 끝난다.
        count=$(awk -F'\t' '$1 == "R" { n++ } END { print n + 0 }' "$dest.page") \
            || env_fail "cannot read page $page of $repo"
        rm -f "$dest.page" || env_fail "cannot remove $dest.page"
        if [[ "$count" -lt 100 ]]; then
            echo "$page"
            return 0
        fi
        page=$((page + 1))
    done
}

lists="$work/lists"
candidates="$work/candidates"
rm -rf "${work:?}/lists" "${work:?}/candidates" "${work:?}/resolved" "${work:?}/condition9" "${work:?}/floor" "${work:?}/bundle"
mkdir -p "$lists" "$candidates" "$work/floor" || env_fail "cannot write $work"

plugin_pages=$(list_releases "$plugin_repo" "$lists/plugins.txt")
# release_rows <목록> <출력>: R 줄의 태그·draft·prerelease. 일치가 없으면 빈 파일이고, 읽기·쓰기 실패는 환경 오류다.
release_rows() {
    awk -F'\t' 'BEGIN { OFS = "\t" } $1 == "R" { print $2, $3, $4 }' "$1" > "$2" \
        || env_fail "cannot write $2"
}
release_rows "$lists/plugins.txt" "$lists/plugins-releases.tsv"
echo "==> $plugin_repo: $(wc -l < "$lists/plugins-releases.tsv" | tr -d ' ') release(s) on $plugin_pages page(s)"

# 후보마다 자산 명부·태그 커밋·메타·TSV를 받는다.
download() {
    local url="$1" dest="$2"
    rm -f "$dest.part"
    curl -fL --retry 3 --silent --show-error -o "$dest.part" "$url" && mv "$dest.part" "$dest"
}
while IFS=$'\t' read -r tag draft _prerelease; do
    [[ "$draft" == false && "$tag" =~ $tag_re ]] || continue
    dir="$candidates/$tag"
    mkdir -p "$dir"
    awk -F'\t' -v t="$tag" '$1 == "A" && $2 == t { print $3 "\t" $4 }' "$lists/plugins.txt" > "$dir/assets.tsv"
    retry gh api "repos/$plugin_repo/commits/$tag" --jq .sha > "$dir/tag-commit" \
        || env_fail "could not read the commit of $plugin_repo $tag"
    for name in release-meta.toml plugins-macos-arm64.tsv plugins-windows-x64.tsv plugins-windows-arm64.tsv \
            plugins-linux-x64.tsv plugins-linux-arm64.tsv; do
        awk -F'\t' -v n="$name" '$1 == n { found = 1 } END { exit !found }' "$dir/assets.tsv" || continue
        retry download "https://github.com/$plugin_repo/releases/download/$tag/$name" "$dir/$name" \
            || env_fail "could not download $name of $plugin_repo $tag"
    done
done < "$lists/plugins-releases.tsv"

# 누적 하한(Tasty 공개 정식 판).
tasty_pages=$(list_releases "$tasty_repo" "$lists/tasty.txt")
release_rows "$lists/tasty.txt" "$lists/tasty-releases.tsv"
rc=0
"$OFFICIAL_PLUGINS_BIN" floor-sources --tasty-releases "$lists/tasty-releases.tsv" --target "$target" \
    > "$work/floor/sources.txt" || rc=$?
case "$rc" in
    0) ;;
    1) echo "resolution failed: cannot compute the floor" >&2; exit 1 ;;
    *) env_fail "floor-sources exited $rc" ;;
esac
while IFS=$'\t' read -r kind tag; do
    case "$kind" in
        legacy)
            git -C "$root" rev-parse -q --verify "refs/tags/$tag^{commit}" >/dev/null \
                || env_fail "tag $tag is not in this clone (fetch tags with full history)"
            # 잠금 파일이 그 커밋 트리에 없는 것(옛 태그)과 객체를 읽지 못한 것을 가른다. ls-tree는 경로가
            # 없으면 빈 출력으로 0을 내고, 트리 객체를 읽지 못하면 0이 아니다.
            entry=$(git -C "$root" ls-tree "refs/tags/$tag^{commit}" -- official-plugins.lock.toml) \
                || env_fail "cannot read the tree of $tag"
            if [[ -n "$entry" ]]; then
                git -C "$root" show "refs/tags/$tag^{commit}:official-plugins.lock.toml" > "$work/floor/$tag.lock.toml" \
                    || env_fail "cannot read the lock at $tag"
            fi
            ;;
        resolution)
            retry download "https://github.com/$tasty_repo/releases/download/$tag/official-plugins-resolution.tar.gz" \
                "$work/floor/$tag.tar.gz" || env_fail "could not download the resolution record of $tasty_repo $tag"
            # 받은 묶음을 읽지 못하거나(목록 실패) resolution.txt가 없으면 본체 기록 결함이라 아래 floor가
            # 1로 거부한다. 목록에 있는데 풀어 쓰지 못하면 환경 오류다.
            mkdir -p "$work/floor/$tag.x" || env_fail "cannot write $work/floor"
            listing=""
            if listing=$(tar -tzf "$work/floor/$tag.tar.gz" 2>/dev/null) \
                    && grep -qxF resolution.txt <<<"$listing"; then
                tar -xzf "$work/floor/$tag.tar.gz" -C "$work/floor/$tag.x" resolution.txt \
                    || env_fail "cannot extract the resolution record of $tag"
                mv "$work/floor/$tag.x/resolution.txt" "$work/floor/$tag.resolution.txt" \
                    || env_fail "cannot write $work/floor"
            fi
            ;;
        *) env_fail "unknown floor source line: $kind" ;;
    esac
done < "$work/floor/sources.txt"
rc=0
"$OFFICIAL_PLUGINS_BIN" floor --tasty-releases "$lists/tasty-releases.tsv" --target "$target" \
    --sources "$work/floor" --out "$work/floor/floor.tsv" > "$work/floor/floor.txt" || rc=$?
case "$rc" in
    0) ;;
    1) echo "resolution failed: the floor record is defective" >&2; exit 1 ;;
    *) env_fail "floor exited $rc" ;;
esac

# 조건 1~8(오프라인).
rc=0
"$OFFICIAL_PLUGINS_BIN" resolve --releases "$lists/plugins-releases.tsv" --candidates "$candidates" \
    --out "$work/resolved" --root "$root" --repository "$plugin_repo" --floor "$work/floor/floor.tsv" \
    > "$work/offline.txt" || rc=$?
case "$rc" in
    0|1) ;;
    *) env_fail "resolve exited $rc" ;;
esac
cat "$work/offline.txt"

# 조건 9: 통과 후보를 높은 태그부터, 후보·플랫폼마다 빈 폴더에 받아 받기 단계의 검사를 모두 한다.
platforms="macos-arm64 windows-x64 windows-arm64 linux-x64 linux-arm64"
: > "$work/condition9.txt"
selected=""
selected_lock=""
declare -a preview_args=()
[[ "$preview" == false ]] || preview_args=(--preview-tasty-version "$target")
# check_platform: 받기 스크립트의 종료 코드를 그대로 돌려준다. 폴더·로그 준비 실패는 3(환경)이다. 이 함수는
# `|| rc=$?`로 불려 set -e·ERR 덫이 꺼지므로 준비 단계를 명시적으로 본다.
check_platform() {
    local lock="$1" platform="$2" dir="$3"
    { rm -rf "${dir:?}" && mkdir -p "$dir/cache" && : > "$dir.log"; } || {
        echo "Error (environment): cannot prepare $dir" >&2
        return 3
    }
    (
        exec > "$dir.log" 2>&1 || exit 3
        bash "$root/scripts/fetch-official-plugins.sh" --platform "$platform" --lock "$lock" \
            --cache "$dir/cache" --out "$dir/out" ${preview_args[@]+"${preview_args[@]}"}
    )
}
while IFS=$'\t' read -r _kind tag verdict lock_path; do
    [[ "$verdict" == ok ]] || continue
    failed=""
    for platform in $platforms; do
        if [[ -n "$failed" ]]; then
            printf 'condition9\t%s\t%s\tskipped\tafter %s\n' "$tag" "$platform" "$failed" >> "$work/condition9.txt"
            continue
        fi
        dir="$work/condition9/$tag/$platform"
        rc=0
        retry_rc=0
        n=1
        while :; do
            rc=0
            check_platform "$lock_path" "$platform" "$dir" || rc=$?
            case "$rc" in
                0|1) break ;;
            esac
            [[ "$n" -lt "$retries" ]] || { retry_rc="$rc"; break; }
            echo "==> retry $n/$retries: condition 9 $tag $platform rc=$rc" >&2
            sleep "$retry_delay"
            n=$((n + 1))
        done
        if [[ "$retry_rc" -ne 0 ]]; then
            sed 's/^/    /' "$dir.log" >&2
            env_fail "condition 9 for $tag $platform exited $retry_rc"
        fi
        if [[ "$rc" -eq 0 ]]; then
            printf 'condition9\t%s\t%s\tok\n' "$tag" "$platform" >> "$work/condition9.txt"
            echo "==> condition 9: $tag $platform ok"
        else
            reason=$(grep -vE '^==> ' "$dir.log" | tail -n 3 | tr '\t\n' '  ')
            printf 'condition9\t%s\t%s\tineligible\t%s\n' "$tag" "$platform" "$reason" >> "$work/condition9.txt"
            echo "==> condition 9: $tag $platform ineligible: $reason"
            failed="$platform"
        fi
    done
    if [[ -z "$failed" ]]; then
        selected="$tag"
        selected_lock="$lock_path"
        break
    fi
done < <(grep '^candidate	' "$work/offline.txt")

# 감사 기록. 고르지 못해도 진단용으로 work에 남긴다.
without_work() {
    local line
    while IFS= read -r line; do
        printf '%s\n' "${line//"$work/"/}"
    done
}
write_record() {
    local dest="$1" lock_sha="$2" t
    {
        printf 'resolution\t1\n'
        printf 'tasty_tag\t%s\n' "$tasty_tag"
        printf 'tasty_commit\t%s\n' "$tasty_commit"
        printf 'target_version\t%s\n' "$target"
        printf 'preview\t%s\n' "$preview"
        printf 'plugin_repository\t%s\n' "$plugin_repo"
        printf 'list_pages\t%s\n' "$plugin_pages"
        printf 'tasty_list_pages\t%s\n' "$tasty_pages"
        awk -F'\t' '{ print "release\t" $1 "\tdraft=" $2 "\tprerelease=" $3 }' "$lists/plugins-releases.tsv"
        # offline.txt: builtin 줄(BUILTINS id)과 후보별 조건 1~8 결과. 이 실행의 작업 폴더 경로는 떼어
        # 러너마다 달라지는 절대 경로를 기록에 남기지 않는다.
        cat "$work/offline.txt" "$work/condition9.txt" | without_work
        cat "$work/floor/floor.txt"
        if [[ -n "$selected" ]]; then
            printf 'selected\t%s\t%s\n' "$selected" "$(tr -d '\n' < "$candidates/$selected/tag-commit")"
            # 고른 판보다 높은 태그를 건너뛴 사유: 조건 1~8에서 떨어졌으면 그 조건과 사유, 조건 9에서
            # 떨어졌으면 9와 그 플랫폼의 사유.
            while IFS=$'\t' read -r _k t verdict rest; do
                [[ "$t" == "$selected" ]] && break
                if [[ "$verdict" == ok ]]; then
                    awk -F'\t' -v t="$t" '$2 == t && $4 == "ineligible" {
                        print "skipped\t" t "\tineligible\t9\t" $3 ": " $5 }' "$work/condition9.txt"
                else
                    printf 'skipped\t%s\t%s\t%s\n' "$t" "$verdict" "$rest"
                fi
            done < <(grep '^candidate	' "$work/offline.txt") | without_work
            awk -F'\t' '{ print "floor\t" $1 "\t" $2 }' "$work/resolved/$selected/floor.tsv"
        fi
        [[ -z "$lock_sha" ]] || printf 'lock_sha256\t%s\n' "$lock_sha"
    } > "$dest"
}

if [[ -z "$selected" ]]; then
    write_record "$work/resolution.txt" ""
    echo "resolution failed: no official plugin release is eligible for Tasty $target (후보 없음)" >&2
    grep -E '^(candidate|condition9)	' "$work/resolution.txt" | sed 's/^/  /' >&2
    # 조건 1~8을 통과한 후보가 없고 (e)축에서 떨어진 후보가 있을 때만 포크 안내를 낸다.
    if ! grep -q '^candidate	[^	]*	ok	' "$work/offline.txt" \
            && grep -q '^candidate	[^	]*	ineligible	8	' "$work/offline.txt"; then
        echo "  The epaint fork row of this commit has no matching plugin release: a new official plugin" >&2
        echo "  release built with that fork commit is needed (docs/dev-guide/plugin-packaging.md)." >&2
    fi
    exit 1
fi

cp "$selected_lock" "$out/official-plugins.lock.toml" || env_fail "cannot write $out"
lock_sha=$(sha256_of "$out/official-plugins.lock.toml")
bundle="$work/bundle"
mkdir -p "$bundle/candidates"
cp "$out/official-plugins.lock.toml" "$bundle/official-plugins.lock.toml"
write_record "$bundle/resolution.txt" "$lock_sha"
cp "$bundle/resolution.txt" "$work/resolution.txt"
for dir in "$candidates"/*/; do
    [[ -d "$dir" ]] || continue
    t=$(basename "$dir")
    mkdir -p "$bundle/candidates/$t"
    for f in "$dir"release-meta.toml "$dir"plugins-*.tsv; do
        [[ -f "$f" ]] && cp "$f" "$bundle/candidates/$t/"
    done
done
tar -czf "$out/official-plugins-resolution.tar.gz" -C "$bundle" \
    resolution.txt official-plugins.lock.toml candidates \
    || env_fail "cannot write the resolution record"
printf '%s\n' "$target" > "$out/target-version"
echo "==> selected $selected for Tasty $target"
echo "lock_sha256=$lock_sha"
echo "resolution_sha256=$(sha256_of "$out/official-plugins-resolution.tar.gz")"
echo "target_version=$target"
echo "preview=$preview"
echo "selected_tag=$selected"
