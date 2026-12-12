#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Make the two tarballs flamingo-files.spec builds from, in DIR (default: ~/rpmbuild/SOURCES):
#   flamingo-files-VERSION.tar.gz         the source tree at HEAD (git archive)
#   flamingo-files-VERSION-vendor.tar.xz  every crate dependency (cargo vendor), for offline builds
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
echo "Wrote $OUT/flamingo-files-$VERSION.tar.gz and $OUT/flamingo-files-$VERSION-vendor.tar.xz"
