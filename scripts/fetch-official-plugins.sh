#!/usr/bin/env bash
# 잠금 파일이 가리키는 공식 플러그인 릴리스 산출물을 받아
# SHA-256을 대조하고 <out>/<id>/에 푼다. 푼 매니페스트는 현재 호스트의 파서·검증기로 읽어 본다.
# --all이 없는 배포 패키징 호출은 매니페스트의 min_tasty_version도 이 체크아웃의 본체 버전과 비교하고,
# 매니페스트의 bundle이 잠금 파일과 같은지, 받은 폴더에 서명 파일(.sig, 대소문자 무시)이 없는지도 본다.
# 사용: scripts/fetch-official-plugins.sh --platform <p> --out <dir> [--all] [--lock <path>] [--cache <dir>]
#                                         [--preview-tasty-version <X.Y.Z>]
#   <p>: macos-arm64 | windows-x64 | windows-arm64 | linux-x64 | linux-arm64
#   --all: bundle = false 플러그인까지 받는다(개발 경로용). 없으면 배포 대상만.
#   --lock: 읽을 잠금 파일. 없으면 배포 패키징 호출(--all 없음)은 환경변수 TASTY_OFFICIAL_PLUGINS_LOCK이 가리키는
#     파일(릴리스의 해석 잠금)을, 그 값도 없으면 저장소의 개발용 잠금 official-plugins.lock.toml을 읽는다.
#     --all 호출은 환경변수를 읽지 않는다(해석 잠금에는 번들 집합만 있다).
#   --out: 매번 비우거나 새로 만든다. 이번 계획에 없는 폴더가 남아 있으면 unpack이 실패한다.
#   --preview-tasty-version: 최소 판 판정에 Cargo.toml 대신 이 판을 쓰고 출력에 preview를 찍는다(--all과 함께 쓰지 않는다).
#     공식 플러그인 해석의 미리보기 판이다(docs/dev-guide/plugin-packaging.md 의 "공식 플러그인 해석" 절).
# 받은 파일은 ${CARGO_TARGET_DIR:-target}/official-plugins/<tag>/<platform>/에 둔다. --cache를 주면 그 폴더에 둔다.
# 해시가 맞는 파일은 다시 받지 않고, 맞지 않는 파일은 지우고 다시 받는다.
# 해시 계산과 TOML 읽기는 official-plugins 도구(crates/tasty-doc-guards)가 한다. 두 도구를 먼저 빌드하고
# 만든 실행 파일을 직접 부른다(scripts/lib/official-plugins-tools.sh).
# 종료 코드(해석기가 가른다): 0 통과, 1 받은 릴리스의 결함(해시 불일치, 아카이브·매니페스트 거부, 최소 판 초과,
# 서명 파일), 2 인자 오류, 3 환경 오류(도구 없음·빌드 실패, curl 실패, 읽기·쓰기 실패, 도구의 그 밖의 종료).
# 1과 2는 아래에서 명시적으로만 낸다. 그 밖에 예기치 않게 실패한 명령(임시 파일·폴더 준비, 지우기 등)은
# ERR 덫이 3으로 끝낸다(해석기가 환경 오류를 후보 결함으로 읽어 하위 후보로 내려가지 않게).
# 필요한 것: bash(3.2 이상, macOS 기본 bash 포함), cargo, curl, tar. Windows는 Git Bash에서 실행한다.
set -Eeuo pipefail
trap 'echo "Error (environment): command failed: $BASH_COMMAND" >&2; exit 3' ERR

usage() {
    cat <<'USAGE'
Usage:
  fetch-official-plugins.sh --platform <platform> --out <dir> [--all] [--lock <path>] [--cache <dir>]
      [--preview-tasty-version <X.Y.Z>]
Without --lock and --all, TASTY_OFFICIAL_PLUGINS_LOCK names the lock file when it is set.
USAGE
    exit "${1:-2}"
}

root="$(cd "$(dirname "$0")/.." && pwd)"
platform=""
out=""
all=""
lock=""
cache_dir=""
preview_version=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --platform)
            [[ $# -ge 2 ]] || usage 2
            platform="$2"
            shift 2
            ;;
        --out)
            [[ $# -ge 2 ]] || usage 2
            out="$2"
            shift 2
            ;;
        --lock)
            [[ $# -ge 2 ]] || usage 2
            lock="$2"
            shift 2
            ;;
        --cache)
            [[ $# -ge 2 ]] || usage 2
            cache_dir="$2"
            shift 2
            ;;
        --preview-tasty-version)
            [[ $# -ge 2 ]] || usage 2
            preview_version="$2"
            shift 2
            ;;
        --all)
            all="--all"
            shift
            ;;
        -h|--help)
            usage 0
            ;;
        *)
            echo "Error: unknown argument: $1" >&2
            usage 2
            ;;
    esac
done

if [[ -z "$platform" || -z "$out" ]]; then
    echo "Error: --platform and --out are required" >&2
    usage 2
fi
if [[ -n "$preview_version" ]]; then
    if [[ -n "$all" ]]; then
        echo "Error: --preview-tasty-version applies only without --all" >&2
        usage 2
    fi
    if ! [[ "$preview_version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        echo "Error: --preview-tasty-version must be MAJOR.MINOR.PATCH: $preview_version" >&2
        usage 2
    fi
fi
if [[ -z "$lock" ]]; then
    lock="$root/official-plugins.lock.toml"
    if [[ -z "$all" && -n "${TASTY_OFFICIAL_PLUGINS_LOCK:-}" ]]; then
        lock="$TASTY_OFFICIAL_PLUGINS_LOCK"
        if [[ ! -f "$lock" ]]; then
            echo "Error: TASTY_OFFICIAL_PLUGINS_LOCK names no file: $lock" >&2
            exit 3
        fi
    fi
fi
for tool in cargo curl tar; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "Error: $tool not found in PATH" >&2
        exit 3
    fi
done

# shellcheck source=scripts/lib/official-plugins-tools.sh
. "$root/scripts/lib/official-plugins-tools.sh"
official_plugin_tools "$root" || exit 3

# 도구의 종료 코드를 이 스크립트의 계약으로 옮긴다: 1은 1, 2는 2(허용할 때), 그 밖의 0 아닌 값은 3.
pass_code() {
    local rc="$1" allow_usage="${2:-}"
    case "$rc" in
        1) exit 1 ;;
        2) [[ -n "$allow_usage" ]] && exit 2; exit 3 ;;
        *) exit 3 ;;
    esac
}

tool() {
    "$OFFICIAL_PLUGINS_BIN" "$@"
}

rc=0
tool check --lock "$lock" || rc=$?
[[ "$rc" -eq 0 ]] || pass_code "$rc" usage

# 이유: macOS 의 mktemp 는 틀을 주지 않으면 TMPDIR 에 만들지 못할 때 다른 자리에 조용히 만든다. 틀을 주어
# 어느 OS 에서나 TMPDIR 에 만들고, 만들지 못하면 환경 오류로 끝낸다.
tmp_base="${TMPDIR:-/tmp}"
plan_file="$(mktemp "${tmp_base%/}/tasty-fetch-official-plugins.XXXXXX")"
verify_log="$(mktemp "${tmp_base%/}/tasty-fetch-official-plugins.XXXXXX")"
trap 'rm -f "$plan_file" "$verify_log"' EXIT
tool plan --lock "$lock" --platform "$platform" ${all:+"$all"} > "$plan_file" || rc=$?
[[ "$rc" -eq 0 ]] || pass_code "$rc" usage
if [[ ! -s "$plan_file" ]]; then
    echo "Error: the lock file plans no plugin for $platform" >&2
    exit 1
fi

# 받은 파일 위치: URL의 태그 칸(.../download/<tag>/<file>)으로 나눈다.
first_url="$(cut -f4 "$plan_file" | sed -n '1p')"
tag="$(basename "$(dirname "$first_url")")"
echo "==> official plugins $tag from $lock"
cache="${cache_dir:-${CARGO_TARGET_DIR:-$root/target}/official-plugins/$tag/$platform}"
mkdir -p "$cache" || exit 3

# verify가 이름을 대는 파일(없음 4·해시 불일치 1)만 받는다. 읽기 오류(3)는 환경 오류다.
need=""
tool verify --lock "$lock" --dir "$cache" --platform "$platform" ${all:+"$all"} 2> "$verify_log" || rc=$?
case "$rc" in
    0) ;;
    1|4)
        while IFS= read -r line; do
            case "$line" in
                *"missing: "*|*"sha256 mismatch: "*)
                    name="${line#*: }"
                    name="${name%% *}"
                    need="$need$name"$'\n'
                    ;;
            esac
        done < "$verify_log"
        if [[ -z "$need" ]]; then
            cat "$verify_log" >&2
            echo "Error: verify failed without naming a file" >&2
            exit 3
        fi
        rc=0
        ;;
    *)
        cat "$verify_log" >&2
        exit 3
        ;;
esac

fetched=0
while IFS=$'\t' read -r id version file url sha; do
    case $'\n'"$need" in
        *$'\n'"$file"$'\n'*) ;;
        *) continue ;;
    esac
    echo "==> Fetching $id $version ($platform)"
    rm -f "$cache/$file" "$cache/$file.part"
    if ! curl -fL --retry 3 --silent --show-error -o "$cache/$file.part" "$url"; then
        rm -f "$cache/$file.part"
        echo "Error: could not download $url" >&2
        exit 3
    fi
    mv "$cache/$file.part" "$cache/$file" || exit 3
    fetched=$((fetched + 1))
    : "$sha"
done < "$plan_file"
planned=$(wc -l < "$plan_file" | tr -d ' ')
echo "==> $platform: planned $planned, fetched $fetched, reused $((planned - fetched)) from $cache"

mkdir -p "$out" || exit 3
# 배포 경로는 매니페스트의 bundle도 잠금 파일과 대조한다.
declare -a unpack_args=(--all)
[[ -n "$all" ]] || unpack_args=(--bundle-check)
tool unpack --lock "$lock" --dir "$cache" --out "$out" --platform "$platform" "${unpack_args[@]}" || rc=$?
[[ "$rc" -eq 0 ]] || pass_code "$rc"

# 현재 호스트의 매니페스트 파서·검증기로 읽는다(api_version·manifest_version·권한 이름 포함).
declare -a staged=()
while IFS=$'\t' read -r id _version _file _rest; do
    staged+=("$out/$id")
done < "$plan_file"
# 배포 패키징(--all 없음)은 이 판이 읽지 못할 플러그인을 받지 않고, 서명 없이 왔는지도 본다(대소문자를 가리지 않는
# official-plugins presigned 판정). 개발 스테이징·픽스처 동기화는 스키마만 본다.
declare -a version_args=()
if [[ -z "$all" ]]; then
    tool presigned --dir "$out" || rc=$?
    [[ "$rc" -eq 0 ]] || pass_code "$rc"
    if [[ -n "$preview_version" ]]; then
        tasty_version="$preview_version"
        echo "==> preview: judging min_tasty_version against Tasty $tasty_version (not Cargo.toml)"
    else
        tasty_version=$(awk -f "$root/scripts/lib/toml-scan.awk" "$root/Cargo.toml" | awk -F'\t' '
            $1 == "H" { in_pkg = ($2 == "[package]") }
            in_pkg && $1 == "K" && $3 == "version" && $4 == "basic" && v == "" { v = $5 }
            END { print v }')
        if [[ -z "$tasty_version" ]]; then
            echo "Error: cannot read [package].version from $root/Cargo.toml" >&2
            exit 3
        fi
    fi
    # 받기 계획은 bundle = true 항목뿐이므로 매니페스트 bundle도 TOML로 읽어 true여야 한다.
    version_args=(--tasty-version "$tasty_version" --require-bundle)
fi
"$VALIDATE_PLUGIN_DIRS_BIN" ${version_args[@]+"${version_args[@]}"} "${staged[@]}" || rc=$?
[[ "$rc" -eq 0 ]] || pass_code "$rc"
echo "==> Staged ${#staged[@]} official plugin(s) into $out"
