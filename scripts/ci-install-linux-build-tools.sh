#!/usr/bin/env bash
# GitHub 호스트 aarch64 Linux 러너(ubuntu-24.04-arm)에 scripts/build-linux.sh가 전제하는 도구를 설치한다.
# self-hosted Linux 러너는 같은 도구를 러너 홈에 미리 둔다. cargo-deb·cargo-generate-rpm은 그 러너 홈과 같은 버전을 쓴다.
# linuxdeploy는 그 러너의 continuous 빌드를 더 받을 수 없어 받을 수 있는 태그 고정본을 SHA-256과 함께 쓴다.
# rustup은 이미지에 있으면 그것을 버전 확인 없이 쓰고, 없을 때만 고정 rustup-init(SHA-256 대조)을 설치한다.
# 툴체인은 어느 쪽이든 rust-toolchain.toml의 것이다. apt 패키지는 버전을 고정하지 않는다(이미지 저장소의 최신).
# GitHub Actions 잡 안에서만 실행한다(GITHUB_ENV에 값을 남긴다).

set -euo pipefail

[[ -n "${GITHUB_ENV:-}" ]] || {
    echo "Error: run this inside a GitHub Actions job (GITHUB_ENV is not set)" >&2
    exit 2
}
[[ "$(uname -s)" == Linux && "$(uname -m)" == aarch64 ]] || {
    echo "Error: this script supports aarch64 Linux only (got $(uname -s) $(uname -m))" >&2
    exit 2
}

cd "$(dirname "$0")/.."

# build-linux.sh와 gui 빌드가 쓰는 개발 패키지, rpm Requires 생성·산출물 검사 도구.
# libxkbcommon-x11-0은 build-linux.sh가 AppImage에 넣는 실행 중 로드 라이브러리다.
APT_PACKAGES=(
    cmake pkg-config file
    libfreetype-dev libfontconfig1-dev
    libgtk-3-dev libwebkit2gtk-4.1-dev libjavascriptcoregtk-4.1-dev libsoup-3.0-dev
    libxdo-dev zlib1g-dev libdbus-1-dev libsqlite3-dev libwayland-dev libxkbcommon-dev
    libxkbcommon-x11-0
    rpm cpio binutils python3
)
RUSTUP_VERSION=1.29.0
RUSTUP_INIT_SHA256=9732d6c5e2a098d3521fca8145d826ae0aaa067ef2385ead08e6feac88fa5792
CARGO_DEB_VERSION=3.7.0
CARGO_GENERATE_RPM_VERSION=0.20.0
LINUXDEPLOY_TAG=1-alpha-20251107-1
LINUXDEPLOY_SHA256=620095110d693282b8ebeb244a95b5e911cf8f65f76c88b4b47d16ae6346fcff

TMP="$(mktemp -d)"
trap 'rm -rf "${TMP:?}"' EXIT

# 받은 파일을 고정 SHA-256과 대조한다. 다르면 설치하지 않는다.
verify_sha256() {
    local file=$1 want=$2 got
    got=$(sha256sum "$file" | cut -d' ' -f1)
    [[ "$got" == "$want" ]] || {
        echo "Error: sha256 mismatch for $file (want $want, got $got)" >&2
        return 1
    }
}

echo "==> apt packages"
sudo apt-get update
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${APT_PACKAGES[@]}"

export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"

echo "==> Rust toolchain (rust-toolchain.toml)"
if ! command -v rustup &>/dev/null; then
    curl -fsSL -o "$TMP/rustup-init" \
        "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/aarch64-unknown-linux-gnu/rustup-init"
    verify_sha256 "$TMP/rustup-init" "$RUSTUP_INIT_SHA256"
    chmod +x "$TMP/rustup-init"
    "$TMP/rustup-init" -y --no-modify-path --profile minimal --default-toolchain none
fi
rustup --version
# 인자가 없으면 현재 폴더의 rust-toolchain.toml에 적힌 툴체인과 구성 요소를 설치한다.
rustup toolchain install
rustc --version

echo "==> cargo-deb $CARGO_DEB_VERSION, cargo-generate-rpm $CARGO_GENERATE_RPM_VERSION"
cargo install --locked "cargo-deb@$CARGO_DEB_VERSION" "cargo-generate-rpm@$CARGO_GENERATE_RPM_VERSION"

echo "==> linuxdeploy $LINUXDEPLOY_TAG"
curl -fsSL -o "$TMP/linuxdeploy" \
    "https://github.com/linuxdeploy/linuxdeploy/releases/download/$LINUXDEPLOY_TAG/linuxdeploy-aarch64.AppImage"
verify_sha256 "$TMP/linuxdeploy" "$LINUXDEPLOY_SHA256"
mkdir -p "$HOME/.local/bin"
install -m 0755 "$TMP/linuxdeploy" "$HOME/.local/bin/linuxdeploy"
# 호스트 러너에서 FUSE 마운트에 기대지 않고 AppImage를 풀어서 실행한다. linuxdeploy가 부르는 플러그인도 같은 값을 받는다.
echo "APPIMAGE_EXTRACT_AND_RUN=1" >>"$GITHUB_ENV"

echo "==> installed"
command -v cargo-deb cargo-generate-rpm linuxdeploy
cargo-deb --version
cargo-generate-rpm --version
# 조기 종료하는 head에 직접 연결하면 pipefail에서 SIGPIPE로 실패할 수 있어 출력을 먼저 받는다.
LINUXDEPLOY_VERSION_OUT=$(APPIMAGE_EXTRACT_AND_RUN=1 linuxdeploy --version 2>&1)
head -1 <<<"$LINUXDEPLOY_VERSION_OUT"
ls -l /usr/lib/rpm/find-requires
python3 -I -c 'import sys, tomllib; print(sys.version.split()[0])'
