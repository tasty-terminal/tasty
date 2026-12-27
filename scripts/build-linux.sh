#!/usr/bin/env bash
# Build Linux distribution artifacts for Tasty.
#
# Usage:
#   ./scripts/build-linux.sh           # dist build (full LTO, 배포용)
#   ./scripts/build-linux.sh --release # release build (thin LTO, 빠른 빌드)
#   ./scripts/build-linux.sh --debug   # debug build (tar.gz만)
#
# Output:
#   dist/tasty-{version}-linux-{arch}.tar.gz       # arch: x64 | arm64
#   dist/tasty_{version}-1_{deb-arch}.deb          # debug 제외, deb-arch: amd64 | arm64
#   dist/tasty-{version}-1.{rpm-arch}.rpm          # debug 제외, rpm-arch: x86_64 | aarch64
#   dist/Tasty-{version}-{rpm-arch}.AppImage       # debug 제외, 단일 파일(시스템 glibc 2.39+ 필요)
#   dist/tasty-headless-{version}-linux-{arch}.tar.gz  # gui feature 없는 헤드리스 빌드
#
# Requires:
#   curl, tar                          # 번들 플러그인: 잠금 파일의 산출물을 받는다(빌드하지 않는다)
#   cargo install cargo-deb            # .deb 패키지 생성 (debug 빌드에선 생략)
#   cargo install cargo-generate-rpm   # .rpm 패키지 생성 (debug 빌드에선 생략)
#   rpm, cpio, binutils                # .rpm Requires 생성(/usr/lib/rpm/find-requires)과 산출물 검사.
#                                      # debug 외 빌드는 없으면 본체 빌드 전에 멈춘다. Ubuntu: sudo apt install rpm cpio binutils
#   python3 (3.11+, tomllib)           # .rpm 폴더 항목 생성(scripts/lib/rpm_dir_assets.py). debug 외 빌드는 없으면 본체 빌드 전에 멈춘다
#   linuxdeploy (PATH에 위치)          # .AppImage 생성. 다음 한 번만 실행:
#     curl -fsSL -o ~/.local/bin/linuxdeploy \
#       https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$(uname -m).AppImage
#     chmod +x ~/.local/bin/linuxdeploy

set -euo pipefail

# 패키지 검사용 임시 폴더. 만든 즉시 등록하면 압축 해제 실패나 중단에도 종료 trap이 지운다.
BUILD_TEMP_DIRS=()
remove_build_temp_dirs() {
    local d
    for d in ${BUILD_TEMP_DIRS[@]+"${BUILD_TEMP_DIRS[@]}"}; do
        rm -rf -- "${d:?}" || true
    done
}
trap remove_build_temp_dirs EXIT

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "Error: This script must be run on Linux." >&2
    exit 1
fi

cd "$(dirname "$0")/.."

PROFILE="dist"
CARGO_FLAGS="--profile dist"
if [[ "${1:-}" == "--debug" ]]; then
    PROFILE="debug"
    CARGO_FLAGS=""
elif [[ "${1:-}" == "--release" ]]; then
    PROFILE="release"
    CARGO_FLAGS="--release"
fi

ARCH_RAW=$(uname -m)
case "$ARCH_RAW" in
    x86_64)  ARCH=x64 ;;
    aarch64) ARCH=arm64 ;;
    *) echo "Error: Unsupported architecture: $ARCH_RAW" >&2; exit 1 ;;
esac

VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
DIST_DIR="dist"
PKG_DIR="tasty-linux-${ARCH}"
ARCHIVE_NAME="tasty-${VERSION}-linux-${ARCH}.tar.gz"

echo "==> Checking build dependencies..."
MISSING_DEPS=()
for dep in cmake pkg-config; do
    if ! command -v "$dep" &>/dev/null; then
        MISSING_DEPS+=("$dep")
    fi
done
for lib in freetype2 fontconfig; do
    if ! pkg-config --exists "$lib" 2>/dev/null; then
        MISSING_DEPS+=("$lib")
    fi
done

if [[ ${#MISSING_DEPS[@]} -gt 0 ]]; then
    PKG_MGR=""
    for m in apt-get dnf pacman zypper; do
        if command -v "$m" &>/dev/null; then PKG_MGR="$m"; break; fi
    done
    pkg_name_for() {
        case "$PKG_MGR:$1" in
            *:cmake) echo cmake ;;
            apt-get:pkg-config|zypper:pkg-config) echo pkg-config ;;
            dnf:pkg-config) echo pkgconf-pkg-config ;;
            pacman:pkg-config) echo pkgconf ;;
            apt-get:freetype2) echo libfreetype6-dev ;;
            dnf:freetype2)     echo freetype-devel ;;
            pacman:freetype2)  echo freetype2 ;;
            zypper:freetype2)  echo freetype2-devel ;;
            apt-get:fontconfig) echo libfontconfig1-dev ;;
            dnf:fontconfig)     echo fontconfig-devel ;;
            pacman:fontconfig)  echo fontconfig ;;
            zypper:fontconfig)  echo fontconfig-devel ;;
            *) echo "" ;;
        esac
    }

    PKGS=()
    UNMAPPED=()
    for key in "${MISSING_DEPS[@]}"; do
        name="$(pkg_name_for "$key")"
        if [[ -n "$name" ]]; then PKGS+=("$name"); else UNMAPPED+=("$key"); fi
    done

    echo "Error: Missing build dependencies: ${MISSING_DEPS[*]}" >&2

    SUDO=""
    if [[ "${EUID:-$(id -u)}" -ne 0 ]]; then
        command -v sudo &>/dev/null && SUDO="sudo"
    fi

    INSTALL_ARGS=()
    case "$PKG_MGR" in
        apt-get) INSTALL_ARGS=(apt-get install -y "${PKGS[@]}") ;;
        dnf)     INSTALL_ARGS=(dnf install -y "${PKGS[@]}") ;;
        pacman)  INSTALL_ARGS=(pacman -S --noconfirm "${PKGS[@]}") ;;
        zypper)  INSTALL_ARGS=(zypper install -y "${PKGS[@]}") ;;
    esac
    SHOW="${SUDO:+sudo }${INSTALL_ARGS[*]}"

    if [[ -n "$PKG_MGR" && ${#UNMAPPED[@]} -eq 0 && -t 0 \
          && ( -n "$SUDO" || "${EUID:-$(id -u)}" -eq 0 ) ]]; then
        printf "  Install now? [%s] [y/N] " "$SHOW" >&2
        read -r reply || reply=""
        if [[ "$reply" =~ ^[Yy]([Ee][Ss])?$ ]]; then
            echo "==> $SHOW"
            if [[ -n "$SUDO" ]]; then sudo "${INSTALL_ARGS[@]}"; else "${INSTALL_ARGS[@]}"; fi \
                || { echo "Error: dependency install failed." >&2; exit 1; }
        else
            echo "  Aborted. Run: $SHOW" >&2
            exit 1
        fi
    else
        echo "  Install with your package manager, e.g.: sudo apt install ${PKGS[*]:-${MISSING_DEPS[*]}}" >&2
        [[ ${#UNMAPPED[@]} -gt 0 ]] && echo "  (no package mapping for: ${UNMAPPED[*]})" >&2
        exit 1
    fi
fi

# rpm Requires 생성기. cargo-generate-rpm --auto-req find-requires가 읽는 고정 경로와 같아야 한다.
RPM_FIND_REQUIRES=/usr/lib/rpm/find-requires
# shellcheck source=scripts/lib/rpm-requires.sh
. "scripts/lib/rpm-requires.sh"
# rpm 도구가 없으면 Requires 방식이 빌드 머신마다 달라지지 않도록 오래 걸리는 빌드 전에 멈춘다.
if [[ "$PROFILE" != "debug" ]]; then
    check_rpm_tools "$RPM_FIND_REQUIRES" || exit 1
fi
# rpm이 자기 폴더를 소유하도록 assets에 폴더 항목을 덧붙인다. 생성기의 Python도 본체 빌드 전에 확인한다.
# shellcheck source=scripts/lib/rpm-dirs.sh
. "scripts/lib/rpm-dirs.sh"
RPM_ASSETS_TOML=target/generate-rpm-assets/assets.toml
if [[ "$PROFILE" != "debug" ]]; then
    check_rpm_dir_tools || exit 1
fi

# 빌드 전에 서명 키를 준비해야 대응 공개키가 바이너리에 포함된다.
if [[ "$PROFILE" != "debug" ]]; then
    SIGN_KEY_PATH="$(./scripts/ensure-sign-key.sh)"
    export SIGN_KEY_PATH
fi

# 번들 플러그인은 여기서 빌드하지 않는다. 잠금 파일(TASTY_OFFICIAL_PLUGINS_LOCK의 해석 잠금, 없으면
# 개발용 official-plugins.lock.toml)의 bundle = true 산출물을 받아 넣는다.
# 받기가 실패하면 본체를 빌드하기 전에 멈춘다.
# shellcheck source=scripts/lib/bundled-plugins.sh
. "scripts/lib/bundled-plugins.sh"

echo "==> Fetching locked official plugins (linux-$ARCH)..."
fetch_bundled_plugins "linux-$ARCH"

echo "==> Building tasty ($PROFILE)..."
cargo build $CARGO_FLAGS

# 매니페스트 서명은 이 함수 하나가 맡는다. 서명 주체가 바뀌면 이 함수만 바꾼다.
# 받은 산출물에 .sig가 있으면 sign-bundle.sh가 실패한다(공식 플러그인은 서명 없이 온다).
sign_bundled_plugins() {
    echo "==> Signing plugin manifests with $SIGN_KEY_PATH..."
    ./scripts/sign-bundle.sh --key "$SIGN_KEY_PATH" --dir "$BUNDLED_PLUGINS_DIR"
}

if [[ "$PROFILE" != "debug" ]]; then
    sign_bundled_plugins
fi
normalize_bundled_plugin_modes

# 실행 파일 옆의 plugins/<id>에 배치한다. 번들 탐색 경로와 맞아야 한다.
stage_plugins() {
    stage_bundled_plugins "$1"
}

# 공용 notice 목록을 읽어 Linux와 macOS가 같은 파일을 배포한다.
# shellcheck source=scripts/lib/notice-set.sh
. "scripts/lib/notice-set.sh"

echo "==> Assembling archive..."
rm -rf "${DIST_DIR:?}/${PKG_DIR:?}"
mkdir -p "$DIST_DIR/$PKG_DIR"

# main 진입 전 공유 라이브러리가 없을 때 안내할 launcher를 함께 배포한다.
# $1 = 실제 바이너리 tasty.bin이 있는 디렉터리.
write_launcher() {
cat > "$1/tasty" <<'WRAPPER_EOF'
#!/usr/bin/env bash
# 실행 전에 ldd에서 누락된 공유 라이브러리를 찾는다. ldd가 없거나 검사 실패 시에도 실행을 시도한다.
# 링크하지 않고 실행 중에 여는 라이브러리는 ldd에 나오지 않는다. 그것은 tasty.bin이 창을 만들기 전에 확인한다.
set -euo pipefail
# ~/.local/bin 같은 곳의 링크로 실행해도 원래 설치 폴더의 tasty.bin을 찾도록 링크를 끝까지 푼다.
SELF="${BASH_SOURCE[0]}"
while [[ -L "$SELF" ]]; do
    LINK_DIR="$(cd -P "$(dirname "$SELF")" && pwd)"
    SELF="$(readlink "$SELF")"
    [[ "$SELF" == /* ]] || SELF="$LINK_DIR/$SELF"
done
HERE="$(cd -P "$(dirname "$SELF")" && pwd)"
BIN="$HERE/tasty.bin"

if command -v ldd &>/dev/null; then
    MISSING=$(ldd "$BIN" 2>/dev/null | awk '/not found/ {print $1}' || true)
    if [[ -n "$MISSING" ]]; then
        MESSAGE="Error: tasty is missing required shared libraries:
$(echo "$MISSING" | sed 's/^/  /')

Find the package that provides each library with your distro's tools:"
        if command -v apt-get &>/dev/null; then
            MESSAGE+=$'\n'"  apt-file search <library-name>   (may need: sudo apt install apt-file && sudo apt-file update)"
        elif command -v dnf &>/dev/null; then
            MESSAGE+=$'\n'"  dnf provides '*/<library-name>'"
        elif command -v zypper &>/dev/null; then
            MESSAGE+=$'\n'"  zypper what-provides <library-name>"
        elif command -v pacman &>/dev/null; then
            MESSAGE+=$'\n'"  pacman -F <library-name>"
        fi
        MESSAGE+=$'\n'"See docs/installation.md for the known dependency list."
        echo "$MESSAGE" >&2
        # 데스크톱 항목처럼 터미널 없이 실행하면 stderr가 보이지 않는다. 표시 서버가 있으면 같은 문구를 화면에 띄운다.
        if [[ ! -t 2 && -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]]; then
            if command -v zenity &>/dev/null; then
                zenity --error --no-wrap --title="Tasty" --text="$MESSAGE" || true
            elif command -v kdialog &>/dev/null; then
                kdialog --title "Tasty" --error "$MESSAGE" || true
            elif command -v notify-send &>/dev/null; then
                notify-send "Tasty" "$MESSAGE" || true
            fi
        fi
        exit 1
    fi
fi

exec "$BIN" "$@"
WRAPPER_EOF
chmod +x "$1/tasty"
}

cp "target/$PROFILE/tasty" "$DIST_DIR/$PKG_DIR/tasty.bin"
write_launcher "$DIST_DIR/$PKG_DIR"

stage_plugins "$DIST_DIR/$PKG_DIR/plugins"
stage_notice "$DIST_DIR/$PKG_DIR"

echo "==> Creating $ARCHIVE_NAME..."
rm -f "$DIST_DIR/$ARCHIVE_NAME"
tar -czf "$DIST_DIR/$ARCHIVE_NAME" -C "$DIST_DIR" "$PKG_DIR"

rm -rf "${DIST_DIR:?}/${PKG_DIR:?}"

DEB_FILE=""
RPM_FILE=""
APPIMAGE_FILE=""
if [[ "$PROFILE" != "debug" ]]; then
    if ! command -v cargo-deb &>/dev/null; then
        echo "Error: cargo-deb not found. Install with: cargo install cargo-deb" >&2
        exit 1
    fi
    if ! command -v cargo-generate-rpm &>/dev/null; then
        echo "Error: cargo-generate-rpm not found. Install with: cargo install cargo-generate-rpm" >&2
        exit 1
    fi
    if ! command -v linuxdeploy &>/dev/null; then
        echo "Error: linuxdeploy not found in PATH. See header of this script for install instructions." >&2
        exit 1
    fi

    # deb/rpm assets(Cargo.toml)는 본체를 target/release에서, 번들 플러그인을 $BUNDLED_PLUGINS_DIR 에서 읽는다.
    # 두 도구 모두 --profile을 주면 target/release/ 를 target/<profile>/ 로 바꿔 읽는다.

    echo "==> Building .deb package..."
    # cargo-deb는 debug 정보가 없는 프로필이면 strip --strip-unneeded로 함수 이름 표까지 지운다.
    # 배포 바이너리는 Cargo 프로필이 디버그 정보만 지운 상태 그대로 싣는다.
    cargo deb --no-build --no-strip --profile "$PROFILE"
    deb_candidates=$(ls -t target/debian/tasty_*.deb)
    DEB_SRC=$(head -1 <<<"$deb_candidates")
    cp "$DEB_SRC" "$DIST_DIR/"
    DEB_FILE="$DIST_DIR/$(basename "$DEB_SRC")"

    echo "==> Building .rpm package..."
    # Requires 방식은 여기서 정한다. 인자를 빼면 find-requires가 없는 머신에서 ldd 기반 builtin으로 바뀐다.
    # 폴더 항목은 번들 플러그인 파일에서 정해지므로 스테이징·권한 정리 뒤에 만든다.
    write_rpm_assets_overwrite Cargo.toml "$RPM_ASSETS_TOML" || exit 1
    cargo generate-rpm --profile "$PROFILE" --auto-req find-requires --metadata-overwrite "$RPM_ASSETS_TOML"
    rpm_candidates=$(ls -t target/generate-rpm/tasty-*.rpm)
    RPM_SRC=$(head -1 <<<"$rpm_candidates")
    cp "$RPM_SRC" "$DIST_DIR/"
    RPM_FILE="$DIST_DIR/$(basename "$RPM_SRC")"

    echo "==> Building .AppImage..."
    APPIMAGE_NAME="Tasty-${VERSION}-${ARCH_RAW}.AppImage"
    APPDIR="target/AppDir"
    rm -rf "$APPDIR"
    mkdir -p "$APPDIR/usr/bin"
    stage_plugins "$APPDIR/usr/bin/plugins"
    stage_notice "$APPDIR/usr/share/licenses/tasty"
    # winit은 libxkbcommon-x11을 링크하지 않고 실행 중에 열어 linuxdeploy의 ELF 의존 분석에 나오지 않는다. 직접 넣는다.
    # awk를 일찍 끝내면 pipefail에서 ldconfig가 SIGPIPE로 실패할 수 있어 끝까지 읽는다.
    XKB_X11_LIB=$(PATH="$PATH:/sbin:/usr/sbin" ldconfig -p | awk '$1 == "libxkbcommon-x11.so.0" && !seen++ { print $NF }')
    [[ -n "$XKB_X11_LIB" && -f "$XKB_X11_LIB" ]] || {
        echo "Error: libxkbcommon-x11.so.0 not found on this machine; the AppImage bundles it." >&2
        echo "  Debian/Ubuntu: sudo apt install libxkbcommon-x11-0   Fedora: sudo dnf install libxkbcommon-x11" >&2
        exit 1
    }
    # linuxdeploy는 AppDir의 ELF마다 인자 없는 strip을 실행해 함수 이름 표를 지운다. NO_STRIP으로 끈다.
    NO_STRIP=1 VERSION="$VERSION" OUTPUT="$APPIMAGE_NAME" linuxdeploy \
        --appdir "$APPDIR" \
        --executable "target/$PROFILE/tasty" \
        --library "$XKB_X11_LIB" \
        --desktop-file assets/linux/tasty.desktop \
        --icon-file assets/icons/icon_256.png \
        --icon-filename tasty \
        --output appimage
    mv "$APPIMAGE_NAME" "$DIST_DIR/"
    APPIMAGE_FILE="$DIST_DIR/$APPIMAGE_NAME"
fi

# 헤드리스는 gui feature를 끈 빌드라 별도 target 디렉터리를 쓴다. 같은 target을 쓰면
# 위 패키지가 읽은 target/$PROFILE/tasty를 헤드리스 바이너리로 덮는다.
# plugin은 헤드리스 호스트도 실행하므로 위에서 받아 서명한 번들을 그대로 넣는다.
HEADLESS_TARGET_DIR="target/headless"
HEADLESS_PKG_DIR="tasty-headless-linux-${ARCH}"
HEADLESS_ARCHIVE_NAME="tasty-headless-${VERSION}-linux-${ARCH}.tar.gz"
echo "==> Building headless tasty ($PROFILE, --no-default-features)..."
CARGO_TARGET_DIR="$HEADLESS_TARGET_DIR" cargo build $CARGO_FLAGS --no-default-features

echo "==> Assembling headless archive..."
rm -rf "${DIST_DIR:?}/${HEADLESS_PKG_DIR:?}"
mkdir -p "$DIST_DIR/$HEADLESS_PKG_DIR"
cp "$HEADLESS_TARGET_DIR/$PROFILE/tasty" "$DIST_DIR/$HEADLESS_PKG_DIR/tasty.bin"
write_launcher "$DIST_DIR/$HEADLESS_PKG_DIR"
stage_plugins "$DIST_DIR/$HEADLESS_PKG_DIR/plugins"
stage_notice "$DIST_DIR/$HEADLESS_PKG_DIR"

echo "==> Creating $HEADLESS_ARCHIVE_NAME..."
rm -f "$DIST_DIR/$HEADLESS_ARCHIVE_NAME"
tar -czf "$DIST_DIR/$HEADLESS_ARCHIVE_NAME" -C "$DIST_DIR" "$HEADLESS_PKG_DIR"
rm -rf "${DIST_DIR:?}/${HEADLESS_PKG_DIR:?}"

echo "==> Verifying artifacts..."
# 배포 바이너리에 함수 이름 표(.symtab)가 남고 디버그 정보(.debug_info)는 없는지 확인한다.
# 패키지 도구가 다시 strip하면 crash report의 backtrace에 주소만 남는다. debug 빌드는 디버그 정보를 싣는다.
verify_symbol_table() {
    local file=$1 label=$2 sections
    [[ "$PROFILE" == "debug" ]] && return 0
    command -v readelf &>/dev/null || {
        echo "Error: readelf not found (binutils); cannot check the symbol table of $label" >&2
        return 1
    }
    sections=$(readelf -S -W "$file") || {
        echo "Error: readelf failed on $file ($label)" >&2
        return 1
    }
    grep -q ' \.symtab ' <<<"$sections" || {
        echo "Error: $file in $label has no symbol table; a packaging step stripped it" >&2
        return 1
    }
    if grep -q ' \.debug_info ' <<<"$sections"; then
        echo "Error: $file in $label carries debug info" >&2
        return 1
    fi
}
# 조기 종료하는 grep/head에 producer를 직접 연결하면 pipefail에서 SIGPIPE로 실패할 수 있어 출력을 먼저 받는다.
TAR_LISTING=$(tar -tzf "$DIST_DIR/$ARCHIVE_NAME")
grep -q "$PKG_DIR/tasty" <<<"$TAR_LISTING" || {
    echo "Error: tasty not in $ARCHIVE_NAME" >&2
    exit 1
}
verify_notice_listing "$TAR_LISTING" "$PKG_DIR/" "$ARCHIVE_NAME" || exit 1
verify_bundled_plugin_listing "$TAR_LISTING" "$PKG_DIR/plugins/" "$ARCHIVE_NAME" || exit 1
VERIFY_TMP=$(mktemp -d)
BUILD_TEMP_DIRS+=("$VERIFY_TMP")
tar -xzf "$DIST_DIR/$ARCHIVE_NAME" -C "$VERIFY_TMP"
"$VERIFY_TMP/$PKG_DIR/tasty" --version >/dev/null || {
    rm -rf "$VERIFY_TMP"
    echo "Error: tasty --version failed (from tar.gz)" >&2
    exit 1
}
verify_bundled_plugin_tree "$VERIFY_TMP/$PKG_DIR/plugins" "$ARCHIVE_NAME" || {
    rm -rf "$VERIFY_TMP"
    exit 1
}
verify_symbol_table "$VERIFY_TMP/$PKG_DIR/tasty.bin" "$ARCHIVE_NAME" || {
    rm -rf "$VERIFY_TMP"
    exit 1
}
rm -rf "$VERIFY_TMP"
HEADLESS_LISTING=$(tar -tzf "$DIST_DIR/$HEADLESS_ARCHIVE_NAME")
grep -q "$HEADLESS_PKG_DIR/tasty.bin" <<<"$HEADLESS_LISTING" || {
    echo "Error: tasty.bin not in $HEADLESS_ARCHIVE_NAME" >&2
    exit 1
}
grep -q "$HEADLESS_PKG_DIR/plugins/" <<<"$HEADLESS_LISTING" || {
    echo "Error: plugins not in $HEADLESS_ARCHIVE_NAME" >&2
    exit 1
}
verify_notice_listing "$HEADLESS_LISTING" "$HEADLESS_PKG_DIR/" "$HEADLESS_ARCHIVE_NAME" || exit 1
verify_bundled_plugin_listing "$HEADLESS_LISTING" "$HEADLESS_PKG_DIR/plugins/" "$HEADLESS_ARCHIVE_NAME" || exit 1
VERIFY_TMP=$(mktemp -d)
BUILD_TEMP_DIRS+=("$VERIFY_TMP")
tar -xzf "$DIST_DIR/$HEADLESS_ARCHIVE_NAME" -C "$VERIFY_TMP"
"$VERIFY_TMP/$HEADLESS_PKG_DIR/tasty" --version >/dev/null || {
    rm -rf "$VERIFY_TMP"
    echo "Error: tasty --version failed (from $HEADLESS_ARCHIVE_NAME)" >&2
    exit 1
}
verify_bundled_plugin_tree "$VERIFY_TMP/$HEADLESS_PKG_DIR/plugins" "$HEADLESS_ARCHIVE_NAME" || {
    rm -rf "$VERIFY_TMP"
    exit 1
}
verify_symbol_table "$VERIFY_TMP/$HEADLESS_PKG_DIR/tasty.bin" "$HEADLESS_ARCHIVE_NAME" || {
    rm -rf "$VERIFY_TMP"
    exit 1
}
# 두 빌드의 feature가 다르므로 GUI 바이너리와 같은 파일이면 헤드리스 빌드가 적용되지 않은 것이다.
if cmp -s "$VERIFY_TMP/$HEADLESS_PKG_DIR/tasty.bin" "target/$PROFILE/tasty"; then
    rm -rf "$VERIFY_TMP"
    echo "Error: $HEADLESS_ARCHIVE_NAME holds the GUI binary" >&2
    exit 1
fi
rm -rf "$VERIFY_TMP"
if [[ -n "$DEB_FILE" ]]; then
    dpkg-deb -I "$DEB_FILE" >/dev/null || {
        echo "Error: dpkg-deb -I failed on $DEB_FILE" >&2
        exit 1
    }
    # dpkg-deb -c는 권한·크기가 앞에 붙으므로 경로만 나오는 payload 목록을 읽는다.
    DEB_LISTING=$(dpkg-deb --fsys-tarfile "$DEB_FILE" | tar -t) || {
        echo "Error: cannot list the payload of $DEB_FILE" >&2
        exit 1
    }
    verify_notice_listing "$DEB_LISTING" "usr/share/doc/tasty/" "$DEB_FILE" || exit 1
    verify_bundled_plugin_listing "$DEB_LISTING" "usr/lib/tasty/plugins/" "$DEB_FILE" || exit 1
    VERIFY_TMP=$(mktemp -d)
    BUILD_TEMP_DIRS+=("$VERIFY_TMP")
    dpkg-deb -x "$DEB_FILE" "$VERIFY_TMP" || {
        rm -rf "$VERIFY_TMP"
        echo "Error: cannot extract $DEB_FILE" >&2
        exit 1
    }
    verify_bundled_plugin_tree "$VERIFY_TMP/usr/lib/tasty/plugins" "$DEB_FILE" || exit 1
    verify_symbol_table "$VERIFY_TMP/usr/bin/tasty" "$DEB_FILE" || {
        rm -rf "$VERIFY_TMP"
        exit 1
    }
    rm -rf "$VERIFY_TMP"
fi
if [[ -n "$RPM_FILE" ]]; then
    rpm -qpi "$RPM_FILE" >/dev/null 2>&1 || {
        echo "Error: rpm -qpi failed on $RPM_FILE" >&2
        exit 1
    }
    # 헤더의 파일 목록에서 일반 파일만 고지·플러그인 대조에 넘긴다. 폴더는 소유 검사로 따로 보고,
    # 그 밖의 종류(링크 등)는 rpm_regular_files가 거부한다.
    RPM_ENTRIES=$(rpm_header_entries "$RPM_FILE") || {
        echo "Error: cannot list the file entries of $RPM_FILE" >&2
        exit 1
    }
    RPM_LISTING=$(rpm_regular_files "$RPM_ENTRIES" "$RPM_FILE") || exit 1
    verify_rpm_dir_ownership "$RPM_ENTRIES" "$RPM_FILE" "${RPM_OWNED_ROOTS[@]}" || exit 1
    verify_notice_listing "$RPM_LISTING" "/usr/share/licenses/tasty/" "$RPM_FILE" flat || exit 1
    verify_bundled_plugin_listing "$RPM_LISTING" "/usr/lib/tasty/plugins/" "$RPM_FILE" || exit 1
    VERIFY_TMP=$(mktemp -d)
    BUILD_TEMP_DIRS+=("$VERIFY_TMP")
    RPM_ABS="$(cd "$(dirname "$RPM_FILE")" && pwd)/$(basename "$RPM_FILE")"
    # cargo-generate-rpm 패키지는 rpm2cpio가 payload를 모두 내보낸 뒤에도 1로 끝난다.
    # 그 종료 코드 대신 cpio 결과와 바이너리가 풀렸는지로 판정한다.
    rpm2cpio "$RPM_ABS" >"$VERIFY_TMP/payload.cpio" 2>/dev/null || true
    if ! (cd "$VERIFY_TMP" && cpio -idm --quiet <payload.cpio) || [[ ! -f "$VERIFY_TMP/usr/bin/tasty" ]]; then
        rm -rf "$VERIFY_TMP"
        echo "Error: cannot extract usr/bin/tasty from $RPM_FILE" >&2
        exit 1
    fi
    rm -f "$VERIFY_TMP/payload.cpio"
    verify_symbol_table "$VERIFY_TMP/usr/bin/tasty" "$RPM_FILE" || {
        rm -rf "$VERIFY_TMP"
        exit 1
    }
    verify_bundled_plugin_tree "$VERIFY_TMP/usr/lib/tasty/plugins" "$RPM_FILE" || {
        rm -rf "$VERIFY_TMP"
        exit 1
    }
    # 자동 Requires가 payload ELF의 직접 의존과 정확히 같은지 본다. 전이 의존이 들어오거나 통째로 빠지면 실패한다.
    verify_rpm_requires "$RPM_FILE" "$VERIFY_TMP" Cargo.toml "$RPM_FIND_REQUIRES" || {
        rm -rf "$VERIFY_TMP"
        exit 1
    }
    rm -rf "$VERIFY_TMP"
fi
# 최종 AppImage의 런타임으로 파일을 추출한다. AppRun이나 Tasty GUI는 실행하지 않는다.
if [[ -n "$APPIMAGE_FILE" ]]; then
    [[ -f "$APPIMAGE_FILE" ]] || {
        echo "Error: AppImage missing: $APPIMAGE_FILE" >&2
        exit 1
    }
    appimage_type=$(file "$APPIMAGE_FILE")
    grep -q "ELF" <<<"$appimage_type" || {
        echo "Error: AppImage is not an ELF binary: $APPIMAGE_FILE" >&2
        exit 1
    }
    VERIFY_TMP=$(mktemp -d)
    BUILD_TEMP_DIRS+=("$VERIFY_TMP")
    # 일부 러너에서는 linuxdeploy용 환경 변수가 추출 대신 실행을 요청한다.
    image="$PWD/$APPIMAGE_FILE"
    if ! (cd "$VERIFY_TMP" && unset APPIMAGE_EXTRACT_AND_RUN && "$image" --appimage-extract >/dev/null); then
        echo "Error: cannot extract $APPIMAGE_FILE" >&2
        exit 1
    fi
    payload="$VERIFY_TMP/squashfs-root/usr"
    verify_notice_tree "$payload/share/licenses/tasty" "$APPIMAGE_FILE" || exit 1
    verify_bundled_plugin_tree "$payload/bin/plugins" "$APPIMAGE_FILE" || exit 1
    verify_symbol_table "$payload/bin/tasty" "$APPIMAGE_FILE" || exit 1
    [[ -e "$payload/lib/libxkbcommon-x11.so.0" ]] || {
        echo "Error: libxkbcommon-x11.so.0 is not bundled in $APPIMAGE_FILE" >&2
        exit 1
    }
    rm -rf "$VERIFY_TMP"
fi

SHASUMS_FILE="SHA256SUMS-linux-${ARCH}.txt"
(
    cd "$DIST_DIR"
    {
        sha256sum "$ARCHIVE_NAME"
        sha256sum "$HEADLESS_ARCHIVE_NAME"
        # --debug 에는 deb·rpm·AppImage 가 없다. `[[ ]] &&` 가 블록 마지막에서 거짓이면 set -e 로 스크립트가 끝난다.
        if [[ -n "$DEB_FILE" ]]; then sha256sum "$(basename "$DEB_FILE")"; fi
        if [[ -n "$RPM_FILE" ]]; then sha256sum "$(basename "$RPM_FILE")"; fi
        if [[ -n "$APPIMAGE_FILE" ]]; then sha256sum "$(basename "$APPIMAGE_FILE")"; fi
    } > "$SHASUMS_FILE"
)

echo ""
echo "Done!"
echo "  Archive:  $DIST_DIR/$ARCHIVE_NAME"
echo "  Headless: $DIST_DIR/$HEADLESS_ARCHIVE_NAME"
if [[ -n "$DEB_FILE" ]]; then echo "  Deb:      $DEB_FILE"; fi
if [[ -n "$RPM_FILE" ]]; then echo "  Rpm:      $RPM_FILE"; fi
if [[ -n "$APPIMAGE_FILE" ]]; then echo "  AppImage: $APPIMAGE_FILE"; fi
echo "  SHA:      $DIST_DIR/$SHASUMS_FILE"
