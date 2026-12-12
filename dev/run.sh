#!/bin/sh
# Flamingo Files, this copy: builds it (the quick debug build: only what
# changed is rebuilt) and opens it in its own window, beside a Flamingo Files that is
# installed or already open.
#
#   dev/run.sh [FOLDER]
#
# Started from the "Flamingo Files (Dev)" launcher, a failed build says so in
# a notification, with the log in $XDG_RUNTIME_DIR/flamingo-files-build.log.
set -u
cd "$(dirname "$(readlink -f "$0")")/.." || exit 1
PATH="$HOME/.cargo/bin:$PATH"
log="${XDG_RUNTIME_DIR:-/tmp}/flamingo-files-build.log"
if [ -t 1 ]; then
    cargo build -p flamingo-files || exit 1
elif ! cargo build -p flamingo-files > "$log" 2>&1; then
    command -v notify-send > /dev/null &&
        notify-send -a "Flamingo Files" -i dialog-error "Flamingo Files did not build" "$(grep -m1 -A3 '^error' "$log")"
    exit 1
fi
# (TUCK_ACTIONS: Flamingo Files’ test hook. Set, the app is its own instance instead
# of handing the window to an installed Flamingo Files, and skips its update check.)
TUCK_ACTIONS=sleep exec target/debug/flamingo-files "$@"
