#!/usr/bin/env bash
# 초안에서 멈춘 Release를 이어서 배포할 때 빠진 잡을 고르고, 공개 전에 자산을 확인한다.
# release.yml이 부른다. 기준: docs/dev-guide/release.md#초안에서-멈춘-릴리스-이어서-배포하기
#
# 사용:
#   release-resume.sh names  <버전>   release.yml의 빌드 잡이 올리는 파일을 "잡<TAB>이름"으로 출력
#   release-resume.sh plan   <태그>   초안에 파일이 모두 있는 잡을 $GITHUB_OUTPUT의 skip_jobs=,잡,잡, 으로 알린다
#   release-resume.sh verify <태그>   초안의 파일 집합이 업로드 목록과 같고 체크섬 목록과 해시가 맞는지 확인
#
# plan과 verify는 이미 공개된 Release를 거부한다. 파일 이름은 이 스크립트 옆 release.yml의 업로드 줄에서 읽는다.
# plan과 verify에는 gh, GH_TOKEN, GITHUB_REPOSITORY가 필요하다. 실패는 1, 사용법 오류는 2로 끝난다.

set -u -o pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
RELEASE_WORKFLOW="$ROOT/.github/workflows/release.yml"
TAB="$(printf '\t')"

usage() {
    sed -n '5,8p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

die() {
    echo "::error::release-resume: $*" >&2
    exit 1
}

expected_assets() {
    local version="$1" names
    names="$(awk -v ver="$version" '
        { sub(/\r$/, "") }
        /^  [A-Za-z0-9_-]+:$/ { cur = substr($0, 3, length($0) - 3); next }
        /gh release upload / {
            n = split($0, parts, /[ \t]+/)
            t = parts[n]
            gsub(/"/, "", t)
            sub(/^dist\//, "", t)
            gsub(/\$\{VERSION\}/, ver, t)
            printf "%s\t%s\n", cur, t
        }' "$RELEASE_WORKFLOW")" || return 1
    [ -n "$names" ] || return 1
    if grep -qvE "^build-[a-z0-9-]+${TAB}[A-Za-z0-9._-]+\$" <<< "$names"; then
        return 1
    fi
    printf '%s\n' "$names"
}

# 초안의 자산을 "이름<TAB>상태<TAB>digest"로 ASSETS에 담는다. 태그의 Release가 초안 하나가 아니면 끝낸다.
ASSETS=""
load_draft() {
    local tag="$1" rows
    rows="$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" \
        --jq ".[] | select(.tag_name == \"$tag\") | [.id, .draft] | @tsv")" || die "could not list releases"
    [ -n "$rows" ] || die "no release for $tag"
    [ "$(printf '%s\n' "$rows" | wc -l)" -eq 1 ] || die "more than one release for $tag"
    [ "${rows#*"$TAB"}" = true ] || die "$tag is already published"
    ASSETS="$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases/${rows%%"$TAB"*}/assets?per_page=100" \
        --jq '.[] | [.name, .state, .digest // ""] | @tsv')" || die "could not list the assets of $tag"
}

uploaded() {
    awk -F '\t' -v n="$1" '$1 == n && $2 == "uploaded" { found = 1 } END { exit !found }' <<< "$ASSETS"
}

# <태그>를 확인해 VERSION과 EXPECTED를 채운다.
prepare() {
    local tag_re='^v[0-9]+\.[0-9]+\.[0-9]+$'
    [[ "$1" =~ $tag_re ]] || die "tag is not vMAJOR.MINOR.PATCH: '$1'"
    VERSION="${1#v}"
    EXPECTED="$(expected_assets "$VERSION")" || die "could not read the upload list from release.yml"
    load_draft "$1"
}

cmd_plan() {
    local job name skip="," missing
    prepare "$1"
    while IFS= read -r job; do
        missing=""
        while IFS= read -r name; do
            uploaded "$name" || missing="$missing $name"
        done < <(printf '%s\n' "$EXPECTED" | awk -F '\t' -v j="$job" '$1 == j { print $2 }')
        if [ -z "$missing" ]; then
            echo "$job: all files are on the draft"
            skip="$skip$job,"
        else
            echo "$job: build, missing$missing"
        fi
    done < <(printf '%s\n' "$EXPECTED" | cut -f1 | LC_ALL=C sort -u)
    echo "skip_jobs=$skip" >> "${GITHUB_OUTPUT:-/dev/stdout}"
}

cmd_verify() {
    local want got job sums body line name digest listed files
    local line_re='^([0-9a-f]{64})  ([A-Za-z0-9._-]+)$'
    prepare "$1"
    want="$(printf '%s\n' "$EXPECTED" | cut -f2 | LC_ALL=C sort)"
    got="$(printf '%s\n' "$ASSETS" | awk -F '\t' '$2 == "uploaded" { print $1 }' | LC_ALL=C sort)"
    if [ "$want" != "$got" ]; then
        diff <(printf '%s\n' "$want") <(printf '%s\n' "$got") >&2
        die "the files on $1 differ from the upload list (< expected, > on the draft)"
    fi
    while IFS= read -r job; do
        files="$(printf '%s\n' "$EXPECTED" | awk -F '\t' -v j="$job" '$1 == j { print $2 }' | LC_ALL=C sort)"
        sums="$(printf '%s\n' "$files" | grep '^SHA256SUMS-.*\.txt$')"
        [ -n "$sums" ] && [ "$(printf '%s\n' "$sums" | wc -l)" -eq 1 ] || die "$job does not upload exactly one checksum list"
        body="$(gh release download "$1" --repo "$GITHUB_REPOSITORY" --pattern "$sums" --output -)" \
            || die "could not download $sums"
        listed=""
        # Windows 빌드 스크립트가 쓴 목록은 CRLF로 끝난다.
        while IFS= read -r line; do
            line="${line%$'\r'}"
            [ -n "$line" ] || continue
            [[ "$line" =~ $line_re ]] || die "malformed line in $sums: $line"
            name="${BASH_REMATCH[2]}"
            digest="$(printf '%s\n' "$ASSETS" | awk -F '\t' -v n="$name" '$1 == n { print $3 }')"
            [ "$digest" = "sha256:${BASH_REMATCH[1]}" ] || die "$name does not match its SHA-256 in $sums"
            listed="$listed$name"$'\n'
        done <<< "$body"
        [ "$(printf '%s' "$listed" | LC_ALL=C sort)" = "$(printf '%s\n' "$files" | grep -vxF "$sums")" ] \
            || die "$sums does not list exactly the other files of $job"
        echo "$job: $(printf '%s\n' "$files" | wc -l | tr -d ' ') files match"
    done < <(printf '%s\n' "$EXPECTED" | cut -f1 | LC_ALL=C sort -u)
}

[ "$#" -eq 2 ] || usage
case "$1" in
    names) expected_assets "$2" || die "could not read the upload list from release.yml" ;;
    plan) cmd_plan "$2" ;;
    verify) cmd_verify "$2" ;;
    *) usage ;;
esac
