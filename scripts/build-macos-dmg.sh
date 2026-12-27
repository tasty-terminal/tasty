#!/bin/bash
# Build a macOS .app bundle and .dmg disk image for Tasty.
#
# Usage:
#   ./scripts/build-macos-dmg.sh           # dist build (full LTO, 배포용)
#   ./scripts/build-macos-dmg.sh --release # release build (thin LTO, 빠른 빌드)
#   ./scripts/build-macos-dmg.sh --debug   # debug build
#
# Output:
#   dist/Tasty.app    — the application bundle
#   dist/Tasty-{version}-macos-arm64.dmg — the disk image (Apple Silicon only)
#   dist/tasty-headless-{version}-macos-arm64.tar.gz — gui feature 없는 헤드리스 빌드 (NO_DMG=1이면 생략)
#
# Requires: curl, tar — 번들 플러그인은 잠금 파일의 산출물을 받는다(빌드하지 않는다).

set -euo pipefail

# 패키지 검사용 임시 폴더와 DMG 마운트 지점. 만든 즉시 등록하면 검사 실패나 중단에도 종료 trap이 지운다.
# 마운트 지점은 먼저 분리한 뒤 빈 폴더만 지운다(읽기 전용 이미지 안을 지우려 하지 않는다).
BUILD_TEMP_DIRS=()
DMG_MOUNT=""
remove_build_temp_dirs() {
    local d
    if [[ -n "$DMG_MOUNT" && -d "$DMG_MOUNT" ]]; then
        hdiutil detach "$DMG_MOUNT" >/dev/null 2>&1 || true
        rmdir "$DMG_MOUNT" 2>/dev/null || true
    fi
    for d in ${BUILD_TEMP_DIRS[@]+"${BUILD_TEMP_DIRS[@]}"}; do
        rm -rf -- "${d:?}" || true
    done
}
trap remove_build_temp_dirs EXIT

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "Error: This script must be run on macOS." >&2
    exit 1
fi

cd "$(dirname "$0")/.."

# 이 배포 스크립트는 Apple Silicon 타깃만 만든다.
TARGET=aarch64-apple-darwin
installed_targets=$(rustup target list --installed 2>/dev/null || true)
if ! grep -qx "$TARGET" <<<"$installed_targets"; then
    echo "Error: rust target '$TARGET' not installed. Run: rustup target add $TARGET" >&2
    exit 1
fi
command -v codesign &>/dev/null || {
    echo "Error: 'codesign' not found (part of Xcode Command Line Tools)." >&2
    exit 1
}

PROFILE="dist"
CARGO_FLAGS="--profile dist"
if [[ "${1:-}" == "--debug" ]]; then
    PROFILE="debug"
    CARGO_FLAGS=""
elif [[ "${1:-}" == "--release" ]]; then
    PROFILE="release"
    CARGO_FLAGS="--release"
fi

VERSION=$(grep -m1 '^version' Cargo.toml | sed 's/.*"\(.*\)".*/\1/')
APP_NAME="Tasty"
BUNDLE_ID="io.github.tasty-terminal.tasty"
DIST_DIR="dist"
APP_DIR="$DIST_DIR/$APP_NAME.app"
DMG_NAME="$APP_NAME-$VERSION-macos-arm64.dmg"

# 빌드 전에 서명 키를 준비해 대응 공개키가 바이너리에 포함되게 한다.
if [[ "$PROFILE" != "debug" ]]; then
    SIGN_KEY_PATH="$(./scripts/ensure-sign-key.sh)"
    export SIGN_KEY_PATH
fi

# 번들 플러그인은 여기서 빌드하지 않는다. 잠금 파일(TASTY_OFFICIAL_PLUGINS_LOCK의 해석 잠금, 없으면
# 개발용 official-plugins.lock.toml)의 bundle = true 산출물을 받아 넣는다.
# 받기가 실패하면 본체를 빌드하기 전에 멈춘다.
# shellcheck source=scripts/lib/bundled-plugins.sh
. "scripts/lib/bundled-plugins.sh"

echo "==> Fetching locked official plugins (macos-arm64)..."
fetch_bundled_plugins macos-arm64

echo "==> Building tasty ($PROFILE) for $TARGET..."
cargo build $CARGO_FLAGS --target "$TARGET"

# $1 = 바이너리 이름 (target/$TARGET/$PROFILE/<name> 아래에서 찾음), $2 = 출력 경로.
stage_binary() {
    local name="$1" out="$2"
    local src="target/$TARGET/$PROFILE/$name"
    if [[ ! -f "$src" ]]; then
        echo "Error: binary missing: $src" >&2
        exit 1
    fi
    cp "$src" "$out"
}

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

echo "==> Assembling $APP_NAME.app..."
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS"
mkdir -p "$APP_DIR/Contents/Resources"

stage_binary tasty "$APP_DIR/Contents/MacOS/tasty"

# plugin 디렉터리를 별도 코드 번들로 해석하지 않도록 Contents/MacOS 대신 Resources에 둔다.
PLUGINS_DIR="$APP_DIR/Contents/Resources/plugins"
stage_bundled_plugins "$PLUGINS_DIR"

cp "assets/icons/icon.icns" "$APP_DIR/Contents/Resources/icon.icns"

# 서명 후 내용을 바꾸면 서명이 깨지므로 notice 파일도 먼저 배치한다.
# shellcheck source=scripts/lib/notice-set.sh
. "scripts/lib/notice-set.sh"
stage_notice "$APP_DIR/Contents/Resources"

cat > "$APP_DIR/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>$APP_NAME</string>
    <key>CFBundleDisplayName</key>
    <string>$APP_NAME</string>
    <key>CFBundleIdentifier</key>
    <string>$BUNDLE_ID</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleURLTypes</key>
    <array><dict>
        <key>CFBundleURLName</key><string>$BUNDLE_ID.install</string>
        <key>CFBundleURLSchemes</key><array><string>tasty</string></array>
    </dict></array>
    <key>CFBundleExecutable</key>
    <string>tasty</string>
    <key>CFBundleIconFile</key>
    <string>icon</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <!-- Remote HTTP views load any host through the loopback endpoint, including *.tasty.localhost aliases
         (docs/dev-guide/macos-http-context.md). Only web view loads are exempt from App Transport Security.
         NSExceptionDomains is omitted on purpose: a listed domain would not receive this exemption. -->
    <key>NSAppTransportSecurity</key>
    <dict>
        <key>NSAllowsArbitraryLoadsInWebContent</key>
        <true/>
    </dict>
    <!-- Terminal commands may access these resources. Localized descriptions require InfoPlist.strings. -->
    <key>NSDownloadsFolderUsageDescription</key>
    <string>Tasty runs the commands you type in its terminal. Grant access so those commands can read and write files in your Downloads folder.</string>
    <key>NSDocumentsFolderUsageDescription</key>
    <string>Tasty runs the commands you type in its terminal. Grant access so those commands can read and write files in your Documents folder.</string>
    <key>NSDesktopFolderUsageDescription</key>
    <string>Tasty runs the commands you type in its terminal. Grant access so those commands can read and write files on your Desktop.</string>
    <key>NSRemovableVolumesUsageDescription</key>
    <string>Tasty runs the commands you type in its terminal. Grant access so those commands can read and write files on removable volumes such as USB drives and SD cards.</string>
    <key>NSNetworkVolumesUsageDescription</key>
    <string>Tasty runs the commands you type in its terminal. Grant access so those commands can read and write files on mounted network volumes.</string>
</dict>
</plist>
PLIST

# 번들을 완성한 뒤 서명한다. 이 작업은 공증을 포함하지 않는다.
# 명시한 TASTY_CODESIGN_IDENTITY가 없으면 아래 조건에 따라 개발 인증서 또는 ad-hoc을 선택한다.
DEV_IDENTITY_NAME="Tasty Dev"
SIGN_IDENTITY="${TASTY_CODESIGN_IDENTITY:-}"
if [[ -z "$SIGN_IDENTITY" ]]; then
    # 로컬 설치(NO_DMG=1)에만 개발 인증서를 자동 선택한다. 배포 DMG에 로컬 인증서를 넣지 않기 위해서다.
    codesign_identities=$(security find-identity -v -p codesigning 2>/dev/null || true)
    if [[ "${NO_DMG:-}" == "1" ]] &&
        grep -q "\"$DEV_IDENTITY_NAME\"" <<<"$codesign_identities"; then
        SIGN_IDENTITY="$DEV_IDENTITY_NAME"
    else
        SIGN_IDENTITY="-"
    fi
fi
if [[ "$SIGN_IDENTITY" == "-" ]]; then
    echo "==> Ad-hoc signing $APP_NAME.app..."
    if [[ "${NO_DMG:-}" == "1" ]]; then
        echo "    (TCC 승인을 재빌드 후에도 유지하려면 ./scripts/macos-codesign-identity.sh 참고)"
    fi
else
    echo "==> Signing $APP_NAME.app with identity '$SIGN_IDENTITY'..."
fi
codesign --force --sign "$SIGN_IDENTITY" "$APP_DIR"

echo "==> Verifying $APP_NAME.app..."
"$APP_DIR/Contents/MacOS/tasty" --version >/dev/null || {
    echo "Error: binary failed to invoke --version" >&2
    exit 1
}
ARCH_LINE=$(file "$APP_DIR/Contents/MacOS/tasty")
[[ "$ARCH_LINE" == *"Mach-O"*"arm64"* ]] || {
    echo "Error: not an arm64 Mach-O binary: $ARCH_LINE" >&2
    exit 1
}
# linker의 자동 서명과 구별하려고 bundle 봉인·Identifier·linker-signed 여부를 함께 확인한다.
if [[ ! -d "$APP_DIR/Contents/_CodeSignature" ]]; then
    echo "Error: $APP_NAME.app has no _CodeSignature (codesign did not run)" >&2
    exit 1
fi
CODESIGN_INFO=$(codesign -dv "$APP_DIR" 2>&1 || true)
if ! grep -Fxq "Identifier=$BUNDLE_ID" <<<"$CODESIGN_INFO"; then
    echo "Error: signing identifier is not $BUNDLE_ID:" >&2
    grep "^Identifier=" <<<"$CODESIGN_INFO" >&2 || true
    exit 1
fi
if grep -q "linker-signed" <<<"$CODESIGN_INFO"; then
    echo "Error: $APP_NAME.app carries only the linker's automatic signature" >&2
    exit 1
fi
if ! codesign --verify --deep --strict "$APP_DIR"; then
    echo "Error: $APP_NAME.app failed codesign --verify" >&2
    exit 1
fi
verify_notice_tree "$APP_DIR/Contents/Resources" "$APP_NAME.app" || exit 1
verify_bundled_plugin_tree "$PLUGINS_DIR" "$APP_NAME.app" || exit 1
PLIST_VER=$(plutil -extract CFBundleVersion raw "$APP_DIR/Contents/Info.plist")
[[ "$PLIST_VER" == "$VERSION" ]] || {
    echo "Error: Info.plist version $PLIST_VER != Cargo.toml $VERSION" >&2
    exit 1
}

# NO_DMG=1이면 완성된 app까지만 만들고 복사·설치는 호출자에게 맡긴다.
if [[ "${NO_DMG:-}" == "1" ]]; then
    echo "==> NO_DMG set — skipping DMG packaging."
    echo "  App:  $APP_DIR"
    exit 0
fi

echo "==> Creating $DMG_NAME..."
rm -f "$DIST_DIR/$DMG_NAME"

DMG_STAGE="$DIST_DIR/dmg-stage"
rm -rf "$DMG_STAGE"
mkdir -p "$DMG_STAGE"
cp -R "$APP_DIR" "$DMG_STAGE/"
ln -s /Applications "$DMG_STAGE/Applications"
verify_notice_tree "$DMG_STAGE/$APP_NAME.app/Contents/Resources" "$DMG_STAGE" || exit 1

hdiutil create -volname "$APP_NAME" \
    -srcfolder "$DMG_STAGE" \
    -ov -format UDZO \
    "$DIST_DIR/$DMG_NAME"

rm -rf "$DMG_STAGE"

echo "==> Verifying DMG..."
[[ -f "$DIST_DIR/$DMG_NAME" ]] || {
    echo "Error: DMG missing: $DIST_DIR/$DMG_NAME" >&2
    exit 1
}
# 입력 디렉터리뿐 아니라 완성 DMG를 읽기 전용으로 열어 notice 파일을 대조한다.
DMG_MOUNT=$(mktemp -d)
hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$DMG_MOUNT" "$DIST_DIR/$DMG_NAME" >/dev/null
dmg_notice_rc=0
verify_notice_tree "$DMG_MOUNT/$APP_NAME.app/Contents/Resources" "$DMG_NAME" || dmg_notice_rc=$?
if [[ "$dmg_notice_rc" -eq 0 ]]; then
    verify_bundled_plugin_tree "$DMG_MOUNT/$APP_NAME.app/Contents/Resources/plugins" "$DMG_NAME" || dmg_notice_rc=$?
fi
hdiutil detach "$DMG_MOUNT" >/dev/null || echo "Warning: could not detach $DMG_MOUNT" >&2
rmdir "$DMG_MOUNT" 2>/dev/null || true
[[ "$dmg_notice_rc" -eq 0 ]] || exit 1

# 헤드리스는 gui feature를 끈 빌드라 별도 target 디렉터리를 쓴다. 같은 target을 쓰면
# 위 앱 번들에 넣은 바이너리 경로를 헤드리스 바이너리로 덮는다.
# plugin은 헤드리스 호스트도 실행하므로 앱 번들에 넣은 것과 같은 받아 서명한 번들을 복사한다.
# .app이 아니므로 plugin은 실행 파일 옆 plugins/에 둔다.
HEADLESS_TARGET_DIR="target/headless"
HEADLESS_PKG_DIR="tasty-headless-macos-arm64"
HEADLESS_ARCHIVE_NAME="tasty-headless-$VERSION-macos-arm64.tar.gz"
HEADLESS_STAGE="$DIST_DIR/$HEADLESS_PKG_DIR"
echo "==> Building headless tasty ($PROFILE, --no-default-features) for $TARGET..."
CARGO_TARGET_DIR="$HEADLESS_TARGET_DIR" cargo build $CARGO_FLAGS --target "$TARGET" --no-default-features

echo "==> Assembling headless archive..."
rm -rf "${HEADLESS_STAGE:?}"
mkdir -p "$HEADLESS_STAGE/plugins"
cp "$HEADLESS_TARGET_DIR/$TARGET/$PROFILE/tasty" "$HEADLESS_STAGE/tasty"
stage_bundled_plugins "$HEADLESS_STAGE/plugins"
stage_notice "$HEADLESS_STAGE"
codesign --force --sign "$SIGN_IDENTITY" "$HEADLESS_STAGE/tasty"

echo "==> Verifying headless binary..."
"$HEADLESS_STAGE/tasty" --version >/dev/null || {
    echo "Error: headless binary failed to invoke --version" >&2
    exit 1
}
HEADLESS_ARCH_LINE=$(file "$HEADLESS_STAGE/tasty")
[[ "$HEADLESS_ARCH_LINE" == *"Mach-O"*"arm64"* ]] || {
    echo "Error: headless binary is not an arm64 Mach-O binary: $HEADLESS_ARCH_LINE" >&2
    exit 1
}
if ! codesign --verify --strict "$HEADLESS_STAGE/tasty"; then
    echo "Error: headless binary failed codesign --verify" >&2
    exit 1
fi
# 두 빌드의 feature가 다르므로 GUI 바이너리와 같은 파일이면 헤드리스 빌드가 적용되지 않은 것이다.
if cmp -s "$HEADLESS_TARGET_DIR/$TARGET/$PROFILE/tasty" "target/$TARGET/$PROFILE/tasty"; then
    echo "Error: $HEADLESS_ARCHIVE_NAME would hold the GUI binary" >&2
    exit 1
fi
verify_notice_tree "$HEADLESS_STAGE" "$HEADLESS_PKG_DIR" || exit 1

rm -f "$DIST_DIR/$HEADLESS_ARCHIVE_NAME"
# macOS bsdtar는 확장 속성이 있는 파일에 AppleDouble(._*) 항목이나 LIBARCHIVE.xattr pax 헤더를 넣는다.
# 다른 OS에서 풀면 ._ 파일이 남거나 GNU tar가 모르는 키워드로 경고하므로 macOS 메타데이터를 싣지 않는다.
# --no-mac-metadata만으로는 com.apple.provenance 같은 속성이 pax 헤더로 남아 --no-xattrs도 준다.
COPYFILE_DISABLE=1 tar --no-mac-metadata --no-xattrs -czf "$DIST_DIR/$HEADLESS_ARCHIVE_NAME" -C "$DIST_DIR" "$HEADLESS_PKG_DIR"
rm -rf "${HEADLESS_STAGE:?}"

echo "==> Verifying $HEADLESS_ARCHIVE_NAME..."
HEADLESS_LISTING=$(tar -tzf "$DIST_DIR/$HEADLESS_ARCHIVE_NAME")
grep -q "$HEADLESS_PKG_DIR/plugins/" <<<"$HEADLESS_LISTING" || {
    echo "Error: plugins not in $HEADLESS_ARCHIVE_NAME" >&2
    exit 1
}
APPLEDOUBLE=$(grep -E '(^|/)\._' <<<"$HEADLESS_LISTING" || true)
if [[ -n "$APPLEDOUBLE" ]]; then
    echo "Error: $HEADLESS_ARCHIVE_NAME holds AppleDouble entries:" >&2
    head -5 <<<"$APPLEDOUBLE" >&2
    exit 1
fi
XATTR_HEADERS=$(gunzip -c "$DIST_DIR/$HEADLESS_ARCHIVE_NAME" | LC_ALL=C grep -a -c 'LIBARCHIVE\.xattr\.' || true)
if [[ "$XATTR_HEADERS" != "0" ]]; then
    echo "Error: $HEADLESS_ARCHIVE_NAME holds $XATTR_HEADERS LIBARCHIVE.xattr headers" >&2
    exit 1
fi
verify_notice_listing "$HEADLESS_LISTING" "$HEADLESS_PKG_DIR/" "$HEADLESS_ARCHIVE_NAME" || exit 1
verify_bundled_plugin_listing "$HEADLESS_LISTING" "$HEADLESS_PKG_DIR/plugins/" "$HEADLESS_ARCHIVE_NAME" || exit 1
# 압축 전 검사와 별개로, 받는 사람이 푸는 트리에서 실행·서명·고지 바이트를 다시 확인한다.
VERIFY_TMP=$(mktemp -d)
BUILD_TEMP_DIRS+=("$VERIFY_TMP")
tar -xzf "$DIST_DIR/$HEADLESS_ARCHIVE_NAME" -C "$VERIFY_TMP"
headless_rc=0
"$VERIFY_TMP/$HEADLESS_PKG_DIR/tasty" --version >/dev/null || {
    echo "Error: tasty --version failed (from $HEADLESS_ARCHIVE_NAME)" >&2
    headless_rc=1
}
if [[ "$headless_rc" -eq 0 ]] && ! codesign --verify --strict "$VERIFY_TMP/$HEADLESS_PKG_DIR/tasty"; then
    echo "Error: tasty from $HEADLESS_ARCHIVE_NAME failed codesign --verify" >&2
    headless_rc=1
fi
if [[ "$headless_rc" -eq 0 ]]; then
    verify_notice_tree "$VERIFY_TMP/$HEADLESS_PKG_DIR" "$HEADLESS_ARCHIVE_NAME" || headless_rc=1
fi
if [[ "$headless_rc" -eq 0 ]]; then
    verify_bundled_plugin_tree "$VERIFY_TMP/$HEADLESS_PKG_DIR/plugins" "$HEADLESS_ARCHIVE_NAME" || headless_rc=1
fi
rm -rf "$VERIFY_TMP"
[[ "$headless_rc" -eq 0 ]] || exit 1

SHASUMS_FILE="SHA256SUMS-macos.txt"
(cd "$DIST_DIR" && shasum -a 256 "$DMG_NAME" "$HEADLESS_ARCHIVE_NAME" > "$SHASUMS_FILE")

echo ""
echo "Done!"
echo "  App:  $APP_DIR"
echo "  DMG:  $DIST_DIR/$DMG_NAME"
echo "  Headless: $DIST_DIR/$HEADLESS_ARCHIVE_NAME"
echo "  SHA:  $DIST_DIR/$SHASUMS_FILE"
