#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build Flamingo-Files-VERSION-ARCH.AppImage with quick-sharun (pkgforge-dev's
# Anylinux-AppImages). It bundles every library Flamingo Files uses, glibc and its
# dynamic loader included, so the AppImage doesn't depend on the host's C
# library and runs on old and new distributions alike.
#
#   packaging/appimage/build.sh [OUTDIR]
#
# Run it as root in an Arch Linux container with the build dependencies
# installed (see the appimage job in .github/workflows/packages.yml): it installs Flamingo Files into /usr
# first, because quick-sharun collects files from the system.
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
OUT=${1:-$ROOT/target/appimage}
ARCH=$(uname -m)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -n1)
WORK="$ROOT/target/appimage-work"
# A pinned revision; quick-sharun pins the tools it downloads by checksum.
QS_REV=1a5594c7f47ec5cb46ce70f6e11b5c5781f17f5f

(cd "$ROOT" && cargo build --release --locked -p flamingo-files)
sh "$ROOT/packaging/vgminfo.sh"
"$ROOT/install.sh" --no-build --prefix /usr

rm -rf "$WORK"
mkdir -p "$WORK" "$OUT"
cd "$WORK"
TOOLS="https://raw.githubusercontent.com/pkgforge-dev/Anylinux-AppImages/$QS_REV/useful-tools"
wget -q -O quick-sharun "$TOOLS/quick-sharun.sh"
wget -q -O get-debloated-pkgs "$TOOLS/get-debloated-pkgs.sh"
chmod +x quick-sharun get-debloated-pkgs
# Slimmed-down Mesa (no 165 MB LLVM), ICU and GTK from the same project:
# keeps the AppImage near the old size while still bundling GPU drivers.
./get-debloated-pkgs --add-common --prefer-nano

export ICON=/usr/share/icons/hicolor/256x256/apps/io.github.nykouu.FlamingoFiles.png
export DESKTOP=/usr/share/applications/io.github.nykouu.FlamingoFiles.desktop
export OUTPATH="$OUT"
export OUTNAME="Flamingo-Files-$VERSION-$ARCH.AppImage"
# (with flamingo-vgminfo beside it: crates/tuck-core/src/vgm.rs looks there)
./quick-sharun /usr/bin/flamingo-files /usr/libexec/flamingo-files/flamingo-vgminfo /usr/libexec/flamingo-files/flamingo-vgmplay
./quick-sharun --make-appimage
# Starts it under a virtual display and fails the build if it crashes.
./quick-sharun --test "$OUT/$OUTNAME"
echo "Built $OUT/$OUTNAME"
