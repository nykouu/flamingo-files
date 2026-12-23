#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Make the three tarballs flamingo-files.spec builds from, in DIR (default: ~/rpmbuild/SOURCES):
#   flamingo-files-VERSION.tar.gz         the source tree at HEAD (git archive)
#   flamingo-files-VERSION-vendor.tar.xz  every crate dependency (cargo vendor), for offline builds
#   flamingo-files-VERSION-vgmtrans.tar.xz  VGMTrans at vgminfo/vgmtrans.pin, for flamingo-vgminfo
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
OUT=${1:-$HOME/rpmbuild/SOURCES}
VERSION=$(sed -n 's/^Version: *//p' "$ROOT/packaging/rpm/flamingo-files.spec")
mkdir -p "$OUT"
cd "$ROOT"
git archive --format=tar.gz --prefix="flamingo-files-$VERSION/" -o "$OUT/flamingo-files-$VERSION.tar.gz" HEAD
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cargo vendor --quiet --locked --versioned-dirs "$tmp/vendor" >/dev/null
tar -C "$tmp" -cJf "$OUT/flamingo-files-$VERSION-vendor.tar.xz" vendor
sh "$ROOT/packaging/vgminfo.sh" source "$tmp/vgmtrans"
tar -C "$tmp" -cJf "$OUT/flamingo-files-$VERSION-vgmtrans.tar.xz" vgmtrans
echo "Wrote $OUT/flamingo-files-$VERSION.tar.gz, $OUT/flamingo-files-$VERSION-vendor.tar.xz and $OUT/flamingo-files-$VERSION-vgmtrans.tar.xz"
