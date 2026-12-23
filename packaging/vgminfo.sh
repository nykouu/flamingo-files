#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build flamingo-vgminfo (vgminfo/: VGMTrans's core, for the Info panel's
# Music section) into target/vgminfo/flamingo-vgminfo, which install.sh
# installs as PREFIX/libexec/flamingo-files/flamingo-vgminfo.
#
#   packaging/vgminfo.sh            fetch VGMTrans at vgminfo/vgmtrans.pin (git, network)
#   VGMTRANS_SRC=DIR packaging/vgminfo.sh   use that checkout (with its lib/ submodules)
#   packaging/vgminfo.sh source DIR         write that checkout into DIR (offline builds)
#
# Needs cmake (3.25 or newer), a C++20 compiler and git.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
PIN=$(tr -d ' \n' < "$ROOT/vgminfo/vgmtrans.pin")
if [ "${1:-}" = source ]; then
    DIR=${2:?usage: packaging/vgminfo.sh source DIR}
    rm -rf "$DIR"
    git clone -q https://github.com/vgmtrans/vgmtrans.git "$DIR"
    git -C "$DIR" checkout -q "$PIN"
    git -C "$DIR" submodule -q update --init lib/fmt lib/spdlog lib/zlib lib/libchdr
    rm -rf "$DIR/.git" "$DIR"/lib/*/.git
    exit 0
fi
OUT=$ROOT/target/vgminfo
set -- -S "$ROOT/vgminfo" -B "$OUT/build" -DCMAKE_BUILD_TYPE=Release
command -v ninja > /dev/null && set -- "$@" -G Ninja
[ -n "${VGMTRANS_SRC:-}" ] && set -- "$@" "-DFETCHCONTENT_SOURCE_DIR_VGMTRANS=$(cd "$VGMTRANS_SRC" && pwd)"
cmake "$@"
cmake --build "$OUT/build" --parallel "${VGMINFO_JOBS:-$(nproc 2> /dev/null || echo 2)}"
cp "$OUT/build/flamingo-vgminfo" "$OUT/flamingo-vgminfo"
strip "$OUT/flamingo-vgminfo" 2> /dev/null || true
echo "Built $OUT/flamingo-vgminfo"
