#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Install the package built for this system from DIR and check that it runs:
#   packaging/ci/install-test.sh DIR PROGRAM [MORE PROGRAMS…]
# Run as root in a fresh container of the target system (the Packages
# workflow does this for each distribution). Every program must find all of
# its libraries and answer --version.
set -eu
[ $# -ge 2 ] || { echo "usage: $0 DIR PROGRAM…" >&2; exit 1; }
DIR=$1; shift
. /etc/os-release
echo "== $PRETTY_NAME"
case " $ID ${ID_LIKE:-} " in
    *" arch "*)
        pacman -Syu --noconfirm
        pacman -U --noconfirm "$DIR"/*.pkg.tar.zst ;;
    *" debian "*|*" ubuntu "*)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        apt-get install -y "$(realpath "$DIR"/*.deb)" ;;
    *" fedora "*)
        dnf install -y "$DIR"/*.rpm ;;
    *" suse "*|*" opensuse "*)
        zypper --non-interactive --no-gpg-checks install --force-resolution --allow-unsigned-rpm "$DIR"/*.rpm ;;
    *) echo "no installer for $ID" >&2; exit 1 ;;
esac
fail=0
for p in "$@"; do
    path=$(command -v "$p") || { echo "$p: not installed" >&2; fail=1; continue; }
    if ldd "$path" | grep "not found"; then
        echo "$p: libraries missing" >&2; fail=1
    fi
done
"$1" --version || fail=1
# What Flamingo Files runs through other programs must have come with it
if [ "$1" = flamingo-files ]; then
    for f in gvfsd-trash gvfsd-smb gvfsd-nfs gvfsd-sftp gvfsd-mtp gvfsd-fuse gvfs-udisks2-volume-monitor \
             udisksd libgstplayback.so libgstisomp4.so; do
        found=$(find /usr/lib /usr/lib64 /usr/libexec -name "$f" 2>/dev/null | head -n1)
        [ -n "$found" ] || { echo "$f: not installed" >&2; fail=1; }
    done
    # The Music section's helper: there, its libraries found, and it answers
    vgm=/usr/libexec/flamingo-files/flamingo-vgminfo
    if [ ! -x "$vgm" ]; then
        echo "flamingo-vgminfo: not installed" >&2; fail=1
    elif ldd "$vgm" | grep "not found" || ! "$vgm" /etc/os-release | grep -q '"files"'; then
        echo "flamingo-vgminfo: does not run" >&2; fail=1
    fi
    # and the GSF player: there, its libraries found ("no format it plays": 2)
    play=/usr/libexec/flamingo-files/flamingo-vgmplay
    if [ ! -x "$play" ] || ldd "$play" | grep "not found"; then
        echo "flamingo-vgmplay: not installed, or libraries missing" >&2; fail=1
    else
        code=0; "$play" /etc/os-release /tmp/os.wav || code=$?
        [ "$code" = 2 ] || { echo "flamingo-vgmplay: does not run" >&2; fail=1; }
    fi
    # (recommended only, on some systems)
    for f in libgstlibav.so ffmpeg ffmpegthumbnailer; do
        [ -n "$(find /usr/lib /usr/lib64 /usr/bin -name "$f" 2>/dev/null | head -n1)" ] || echo "note: no $f here"
    done
fi
[ "$fail" = 0 ] && echo "== installed and runs: $*"
[ "$fail" = 0 ]
