#!/usr/bin/env bash
# 같은 커밋에서 수동으로 실행한 Build Check가 만든 배포 패키지를 태그 실행이 다시 쓰게 한다. 그런 실행이 없으면 태그 실행이 빌드한다.
# build-check.yml은 stage로 패키지를 아티팩트 폴더에 모으고, release.yml은 fetch로 그 아티팩트를 받아 검증한다.
# 기준: docs/dev-guide/release.md#build-check-패키지-재사용
#
# 사용:
#   release-reuse-packages.sh names    <잡> <버전>          그 잡이 Release에 올리는 파일 이름을 한 줄씩 출력
#   release-reuse-packages.sh artifact <잡>                 그 잡의 아티팩트 이름 출력
#   release-reuse-packages.sh verify   <잡> <버전> <폴더>   폴더의 파일 집합과 체크섬 확인 (통과 0, 실패 1)
#   release-reuse-packages.sh stage    <잡> <dist 폴더>     dist의 패키지를 <dist 폴더>/release-packages로 옮기고 확인, 잠금 표지 기록
#   release-reuse-packages.sh fetch    <잡> <버전> <dist 폴더> [<커밋>]
#
# 잡은 build-macos, build-windows, build-linux-x64 중 하나다. ARM64 잡은 Build Check에 없어 받지 않는다.
# 파일 이름은 release.yml에서 그 잡의 업로드 줄을 읽어 정한다. 이름 목록을 이 스크립트에 따로 두지 않는다.
#
# fetch는 다시 쓸지 여부를 $GITHUB_OUTPUT의 reused=true|false로 알리고 0으로 끝난다(사용법 오류만 2).
# 아티팩트를 찾지 못했거나 검증이 실패하면 dist 폴더에 아무것도 두지 않고 reused=false를 낸다.
# 그 패키지가 번들한 공식 플러그인도 같아야 한다. stage는 빌드에 쓴 해석 잠금(TASTY_OFFICIAL_PLUGINS_LOCK)의 SHA-256을
# 패키지와 같은 아티팩트의 표지 파일(LOCK_MARKER)에 적고, 잠금이 없으면 1로 실패한다. fetch는 그 값을 이 실행의 해석 잠금과
# 대조하고, 다르거나 어느 한쪽이 없으면 reused=false다. 표지 파일은 dist로 옮기지 않으므로 Release에 올라가지 않는다.
# fetch에는 gh, GH_TOKEN, GITHUB_REPOSITORY가 필요하다. macOS의 Bash 3.2에서도 돈다.

set -u -o pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
RELEASE_WORKFLOW="$ROOT/.github/workflows/release.yml"
BUILD_CHECK_WORKFLOW="build-check.yml"
STAGE_SUBDIR="release-packages"
LOCK_MARKER="official-plugins-lock.sha256"
TAB="$(printf '\t')"

usage() {
    sed -n '6,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
    exit 2
}

artifact_name() {
    case "$1" in
        build-macos) echo "packages-macos-arm64" ;;
        build-windows) echo "packages-windows-x64" ;;
        build-linux-x64) echo "packages-linux-x64" ;;
        *)
            echo "release-reuse-packages: unsupported job: $1" >&2
            return 1
            ;;
    esac
}

# release.yml에서 <잡>의 업로드 줄 마지막 인자를 읽어 파일 이름으로 바꾼다.
# 이름을 펼칠 수 없는 대상(glob, 다른 셸 변수)이 있거나 체크섬 파일이 정확히 하나가 아니면 실패한다.
expected_names() {
    local job="$1" version="$2" names name sums=0 count=0
    local version_re='^[0-9]+\.[0-9]+\.[0-9]+$' name_re='^[A-Za-z0-9._-]+$'
    artifact_name "$job" > /dev/null || return 1
    if ! [[ "$version" =~ $version_re ]]; then
        echo "release-reuse-packages: version is not MAJOR.MINOR.PATCH: '$version'" >&2
        return 1
    fi
    names="$(awk -v job="$job" -v ver="$version" '
        { sub(/\r$/, "") }
        /^  [A-Za-z0-9_-]+:$/ { cur = substr($0, 3, length($0) - 3); next }
        cur == job && /gh release upload / {
            n = split($0, parts, /[ \t]+/)
            t = parts[n]
            gsub(/"/, "", t)
            sub(/^dist\//, "", t)
            gsub(/\$\{VERSION\}/, ver, t)
            print t
        }' "$RELEASE_WORKFLOW")" || return 1
    while IFS= read -r name; do
        [ -n "$name" ] || continue
        if ! [[ "$name" =~ $name_re ]]; then
            echo "release-reuse-packages: cannot expand upload target of $job: $name" >&2
            return 1
        fi
        case "$name" in SHA256SUMS-*.txt) sums=$((sums + 1)) ;; esac
        count=$((count + 1))
    done <<< "$names"
    if [ "$sums" -ne 1 ] || [ "$count" -lt 2 ]; then
        echo "release-reuse-packages: $job has $count upload targets and $sums checksum lists in release.yml" >&2
        return 1
    fi
    printf '%s\n' "$names" | LC_ALL=C sort
}

sha256_of() {
    if command -v sha256sum > /dev/null 2>&1; then
        sha256sum "$1" | awk '{ print $1 }'
    else
        shasum -a 256 "$1" | awk '{ print $1 }'
    fi
}

# 폴더가 정확히 기대한 파일만 담고, 체크섬 목록이 나머지 파일 전부를 담으며, 각 해시가 맞는지 본다.
# 실패 사유는 VERIFY_REASON에 남긴다.
VERIFY_REASON=""
verify_dir() {
    local job="$1" version="$2" dir="$3" expected actual sums_name="" name line listed="" want_listed got
    local line_re='^([0-9a-f]{64})  ([A-Za-z0-9._-]+)$'
    VERIFY_REASON=""
    expected="$(expected_names "$job" "$version")" || {
        VERIFY_REASON="could not read the expected file names from release.yml"
        return 1
    }
    [ -d "$dir" ] || {
        VERIFY_REASON="not a directory: $dir"
        return 1
    }
    # shellcheck disable=SC2012  # 이름은 아래에서 기대 목록과 통째로 비교한다. 기대 목록은 안전한 글자만 담는다.
    actual="$(ls -A "$dir" | LC_ALL=C sort)"
    if [ "$actual" != "$expected" ]; then
        VERIFY_REASON="file set differs; expected [$(echo "$expected" | tr '\n' ' ')] got [$(echo "$actual" | tr '\n' ' ')]"
        return 1
    fi
    while IFS= read -r name; do
        if [ ! -f "$dir/$name" ] || [ -L "$dir/$name" ]; then
            VERIFY_REASON="not a regular file: $name"
            return 1
        fi
        case "$name" in SHA256SUMS-*.txt) sums_name="$name" ;; esac
    done <<< "$expected"
    want_listed="$(printf '%s\n' "$expected" | grep -v -x -F "$sums_name")"

    # Windows 빌드 스크립트가 쓴 목록은 CRLF로 끝난다.
    while IFS= read -r line || [ -n "$line" ]; do
        line="${line%$'\r'}"
        [ -n "$line" ] || continue
        if ! [[ "$line" =~ $line_re ]]; then
            VERIFY_REASON="malformed line in $sums_name: $line"
            return 1
        fi
        listed="${listed}${BASH_REMATCH[2]}"$'\n'
        # 목록에만 있는 이름은 아래 집합 비교가 잡는다. 여기서는 폴더에 있는 파일만 해시한다.
        if [ -f "$dir/${BASH_REMATCH[2]}" ]; then
            got="$(sha256_of "$dir/${BASH_REMATCH[2]}")"
            if [ "$got" != "${BASH_REMATCH[1]}" ]; then
                VERIFY_REASON="${BASH_REMATCH[2]} does not match its SHA-256 in $sums_name"
                return 1
            fi
        fi
    done < "$dir/$sums_name"
    listed="$(printf '%s' "$listed" | LC_ALL=C sort)"
    if [ "$listed" != "$want_listed" ]; then
        VERIFY_REASON="$sums_name lists [$(echo "$listed" | tr '\n' ' ')] expected [$(echo "$want_listed" | tr '\n' ' ')]"
        return 1
    fi
    return 0
}

# 표지 파일이 <잠금>의 SHA-256 한 줄만 담는지 본다.
marker_matches() {
    local marker="$1" lock="$2" want sha_re='^[0-9a-f]{64}$'
    [ -f "$marker" ] && [ ! -L "$marker" ] || return 1
    want="$(sha256_of "$lock")" || return 1
    [[ "$want" =~ $sha_re ]] && [ "$(cat "$marker")" = "$want" ]
}

cargo_version() {
    grep -m1 '^version' "$ROOT/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/'
}

cmd_stage() {
    local job="$1" dist="$2" version expected name out lock="${TASTY_OFFICIAL_PLUGINS_LOCK:-}"
    if [ -z "$lock" ] || [ ! -f "$lock" ]; then
        echo "release-reuse-packages: TASTY_OFFICIAL_PLUGINS_LOCK names no resolved lock: '$lock'" >&2
        exit 1
    fi
    version="$(cargo_version)"
    expected="$(expected_names "$job" "$version")" || exit 1
    out="$dist/$STAGE_SUBDIR"
    while IFS= read -r name; do
        if [ ! -f "$dist/$name" ]; then
            echo "release-reuse-packages: the build did not produce $dist/$name, which release.yml uploads for $job" >&2
            exit 1
        fi
    done <<< "$expected"
    rm -rf "$out"
    mkdir -p "$out" || exit 1
    while IFS= read -r name; do
        mv "$dist/$name" "$out/$name" || exit 1
    done <<< "$expected"
    if ! verify_dir "$job" "$version" "$out"; then
        echo "release-reuse-packages: staged packages failed verification: $VERIFY_REASON" >&2
        exit 1
    fi
    # 표지는 Release 파일이 아니므로 파일 집합을 확인한 뒤에 더한다.
    sha256_of "$lock" > "$out/$LOCK_MARKER" || exit 1
    if ! marker_matches "$out/$LOCK_MARKER" "$lock"; then
        echo "release-reuse-packages: could not record the SHA-256 of $lock in $out/$LOCK_MARKER" >&2
        exit 1
    fi
    echo "Staged for artifact $(artifact_name "$job"):"
    while IFS= read -r name; do echo "  $name"; done <<< "$expected"
    echo "  $LOCK_MARKER ($(cat "$out/$LOCK_MARKER"))"
    if [ -n "${GITHUB_OUTPUT:-}" ]; then
        echo "artifact=$(artifact_name "$job")" >> "$GITHUB_OUTPUT"
    fi
}

report_reused() {
    if [ -n "${GITHUB_OUTPUT:-}" ]; then
        echo "reused=$1" >> "$GITHUB_OUTPUT"
    fi
    echo "reused=$1"
}

# 재사용하지 않고 끝낸다. 검증 실패처럼 눈에 띄어야 하는 사유는 warning으로 남긴다.
fall_back() {
    echo "::$1::$2"
    report_reused false
    exit 0
}

cmd_fetch() {
    local job="$1" version="$2" dist="$3" sha="${4:-}"
    local artifact repo runs run_id head jobs artifacts jname conclusion aname expired rest
    local found_run="" job_ok artifact_ok tmp expected name lock="${TASTY_OFFICIAL_PLUGINS_LOCK:-}"
    artifact="$(artifact_name "$job")" || exit 2
    repo="${GITHUB_REPOSITORY:-}"
    [ -n "$repo" ] || fall_back warning "GITHUB_REPOSITORY is not set; building $job instead of reusing Build Check packages"
    [ -n "$lock" ] && [ -f "$lock" ] \
        || fall_back warning "TASTY_OFFICIAL_PLUGINS_LOCK names no resolved lock; building $job"
    if [ -z "$sha" ]; then
        sha="$(git rev-parse 'HEAD^{commit}')" || fall_back warning "could not resolve the checked-out commit; building $job"
    fi
    expected="$(expected_names "$job" "$version")" \
        || fall_back warning "could not read the expected file names of $job for version '$version'; building"

    runs="$(gh api "repos/$repo/actions/workflows/$BUILD_CHECK_WORKFLOW/runs?head_sha=$sha&per_page=100" \
        --jq '.workflow_runs[] | [.id, .head_sha] | @tsv')" \
        || fall_back warning "could not list Build Check runs for $sha; building $job"

    # 최신 실행부터 본다. 실행 전체의 결론은 보지 않고 이 플랫폼의 잡이 성공했는지만 본다.
    while IFS="$TAB" read -r run_id head; do
        [ -n "$run_id" ] || continue
        [ "$head" = "$sha" ] || continue
        jobs="$(gh api "repos/$repo/actions/runs/$run_id/jobs?filter=latest&per_page=100" \
            --jq '.jobs[] | [.name, (.conclusion // "none"), .id] | @tsv')" || {
            echo "could not list the jobs of Build Check run $run_id; skipping it"
            continue
        }
        job_ok=false
        while IFS="$TAB" read -r jname conclusion rest; do
            if [ "$jname" = "$job" ] && [ "$conclusion" = "success" ]; then job_ok=true; fi
        done <<< "$jobs"
        if [ "$job_ok" != true ]; then
            echo "Build Check run $run_id has no successful $job job; skipping it"
            continue
        fi
        artifacts="$(gh api "repos/$repo/actions/runs/$run_id/artifacts?name=$artifact&per_page=100" \
            --jq '.artifacts[] | [.name, .expired, .id] | @tsv')" || {
            echo "could not list the artifacts of Build Check run $run_id; skipping it"
            continue
        }
        artifact_ok=false
        while IFS="$TAB" read -r aname expired rest; do
            if [ "$aname" = "$artifact" ] && [ "$expired" = "false" ]; then artifact_ok=true; fi
        done <<< "$artifacts"
        if [ "$artifact_ok" != true ]; then
            echo "Build Check run $run_id has no unexpired artifact $artifact; skipping it"
            continue
        fi
        found_run="$run_id"
        break
    done <<< "$runs"

    [ -n "$found_run" ] \
        || fall_back notice "No Build Check run of $sha has a successful $job job with artifact $artifact; building $job"

    # dist 옆에 받아 검증한 뒤에만 dist로 옮긴다. 검증에 실패한 파일은 dist에 들어가지 않는다.
    tmp="$(mktemp -d "${dist%/}.reuse.XXXXXX")" \
        || fall_back warning "could not create a download folder next to $dist; building $job"
    # shellcheck disable=SC2064  # 지금의 tmp 값을 지운다.
    trap "rm -rf '$tmp'" EXIT
    gh run download "$found_run" --repo "$repo" --name "$artifact" --dir "$tmp/files" \
        || fall_back warning "could not download artifact $artifact of Build Check run $found_run; building $job"
    marker_matches "$tmp/files/$LOCK_MARKER" "$lock" \
        || fall_back warning "Build Check bundled a different official plugin release (run $found_run); building $job"
    # 표지를 떼어낸 나머지가 Release에 올릴 파일과 정확히 같아야 한다.
    rm -f "$tmp/files/$LOCK_MARKER" || fall_back warning "could not remove $LOCK_MARKER from the download; building $job"
    verify_dir "$job" "$version" "$tmp/files" \
        || fall_back warning "artifact $artifact of Build Check run $found_run failed verification ($VERIFY_REASON); building $job instead of publishing it"

    mkdir -p "$dist" || fall_back warning "could not create $dist; building $job"
    while IFS= read -r name; do
        mv -f "$tmp/files/$name" "$dist/$name" || {
            # 일부만 옮겨졌을 수 있다. 빌드 경로가 같은 이름을 새로 쓰도록 옮긴 것을 지운다.
            while IFS= read -r name; do rm -f "$dist/$name"; done <<< "$expected"
            fall_back warning "could not move $name into $dist; building $job"
        }
    done <<< "$expected"
    echo "::notice::Reusing the $job packages of Build Check run $found_run ($sha), verified against $(echo "$expected" | grep '^SHA256SUMS-')"
    while IFS= read -r name; do echo "  $name"; done <<< "$expected"
    report_reused true
}

[ "$#" -ge 1 ] || usage
mode="$1"
shift
case "$mode" in
    names)
        [ "$#" -eq 2 ] || usage
        expected_names "$1" "$2"
        ;;
    artifact)
        [ "$#" -eq 1 ] || usage
        artifact_name "$1"
        ;;
    verify)
        [ "$#" -eq 3 ] || usage
        if verify_dir "$1" "$2" "$3"; then
            echo "verified: $3"
        else
            echo "release-reuse-packages: $VERIFY_REASON" >&2
            exit 1
        fi
        ;;
    stage)
        [ "$#" -eq 2 ] || usage
        cmd_stage "$1" "$2"
        ;;
    fetch)
        [ "$#" -eq 3 ] || [ "$#" -eq 4 ] || usage
        cmd_fetch "$@"
        ;;
    *) usage ;;
esac
