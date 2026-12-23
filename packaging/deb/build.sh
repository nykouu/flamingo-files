#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build the .deb (Debian, Ubuntu) from this checkout with cargo-deb (its
# settings are [package.metadata.deb] in crates/tuck/Cargo.toml):
#   packaging/deb/build.sh deps     install what the build needs (root)
#   packaging/deb/build.sh [DIR]    build into DIR (default: ./out)
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
if [ "${1:-}" = deps ]; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends ca-certificates curl git build-essential pkg-config dpkg-dev cmake ninja-build \
        libgtk-4-dev libadwaita-1-dev libgtksourceview-5-dev libpoppler-glib-dev libarchive-dev libvte-2.91-gtk4-dev \
        libgstreamer1.0-dev
    exit 0
fi
OUT=$(realpath -m "${1:-$ROOT/out}")
if ! command -v cargo >/dev/null; then
    [ -f "$HOME/.cargo/env" ] || curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
    . "$HOME/.cargo/env"
fi
command -v cargo-deb >/dev/null || cargo install --locked cargo-deb
# (flamingo-vgminfo, one of the package's files)
sh packaging/vgminfo.sh
cargo deb --locked -p flamingo-files
dpkg-deb -I target/debian/*.deb
mkdir -p "$OUT"
cp target/debian/*.deb "$OUT"/
ls "$OUT"
