#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Build the video game music helpers (vgminfo/) into target/vgminfo:
#   flamingo-vgminfo  VGMTrans's core: the Info panel's Music section
#   flamingo-vgmplay  mGBA and psflib: GSF music in Quick Look
# install.sh installs them as PREFIX/libexec/flamingo-files/….
#
#   packaging/vgminfo.sh                  fetch VGMTrans, mGBA and psflib at
#                                         vgminfo/*.pin (git, network)
#   VGM_SOURCES=DIR packaging/vgminfo.sh  use DIR/vgmtrans, DIR/mgba, DIR/psflib
#   packaging/vgminfo.sh source DIR       write those into DIR, a new folder
#                                         (offline builds)
#
# Needs cmake (3.25 or newer), a C++20 compiler and git.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
pin() { tr -d ' \n' < "$ROOT/vgminfo/$1.pin"; }
if [ "${1:-}" = source ]; then
    DIR=${2:?usage: packaging/vgminfo.sh source DIR}
    [ ! -e "$DIR" ] || { echo "vgminfo.sh: $DIR is already there" >&2; exit 1; }
    mkdir -p "$DIR"
    get() { # get NAME URL [SUBMODULES…]
        name=$1 url=$2
        shift 2
        git clone -q "$url" "${DIR:?}/${name:?}"
        git -C "$DIR/$name" checkout -q "$(pin "$name")"
        [ $# = 0 ] || git -C "$DIR/$name" submodule -q update --init "$@"
        # (a source tarball: no git history in it)
        find "${DIR:?}/${name:?}" -name .git -prune -exec rm -rf {} +
    }
    get vgmtrans https://github.com/vgmtrans/vgmtrans.git lib/fmt lib/spdlog lib/zlib lib/libchdr
    get mgba https://github.com/mgba-emu/mgba.git
    get psflib https://github.com/kode54/psflib.git
    exit 0
fi
OUT=$ROOT/target/vgminfo
set -- -S "$ROOT/vgminfo" -B "$OUT/build" -DCMAKE_BUILD_TYPE=Release
command -v ninja > /dev/null && set -- "$@" -G Ninja
if [ -n "${VGM_SOURCES:-}" ]; then
    src=$(cd "$VGM_SOURCES" && pwd)
    set -- "$@" "-DFETCHCONTENT_SOURCE_DIR_VGMTRANS=$src/vgmtrans" "-DFETCHCONTENT_SOURCE_DIR_MGBA=$src/mgba" \
        "-DFETCHCONTENT_SOURCE_DIR_PSFLIB=$src/psflib"
fi
cmake "$@"
cmake --build "$OUT/build" --parallel "${VGMINFO_JOBS:-$(nproc 2> /dev/null || echo 2)}"
for p in flamingo-vgminfo flamingo-vgmplay; do
    cp "$OUT/build/$p" "$OUT/$p"
    strip "$OUT/$p" 2> /dev/null || true
    echo "Built $OUT/$p"
done
