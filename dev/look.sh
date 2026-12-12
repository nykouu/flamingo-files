#!/bin/sh
# Flamingo Files, this copy: built, opened off-screen and pictured, without
# touching the desktop or Flamingo Files’ own session.
#
#   dev/look.sh OUT.png [ACTIONS] [FOLDER]
#
# ACTIONS are Flamingo Files’ test steps (crates/tuck/src/debug.rs), e.g.
# "win.view-mode::details;win.split" or "go:/usr/share". OUT.png is the
# window; an open menu, Quick Look or the jobs popover are saved beside it
# (OUT-menu.png, OUT-ql.png, OUT-jobs.png).
#
# The window runs in a screenless pleamar-wm when there is one (its own
# config, so its scene starts at once), else on this session's display.
# Flamingo Files’ session and caches go to a scratch folder; its settings are yours.
set -u
cd "$(dirname "$(readlink -f "$0")")/.." || exit 1
PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
out=$(readlink -f "${1:?usage: dev/look.sh OUT.png [ACTIONS] [FOLDER]}")
actions=${2:-sleep}
folder=${3:-$HOME}
cargo build -p flamingo-files 2>&1 | grep -E '^(error|warning: unused)|Finished|could not compile' || true
[ -x target/debug/flamingo-files ] || { echo "look: no build"; exit 1; }
rm -f "$out"
scratch=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/flamingo-files-look.XXXXXX")
mkdir -p "$scratch/state" "$scratch/cache" "$scratch/pleamar" "$scratch/config"
conf=${XDG_CONFIG_HOME:-$HOME/.config}
for e in "$conf"/* "$conf"/.[!.]*; do
    [ -e "$e" ] || continue
    case "${e##*/}" in flamingo-files | pleamar) ;; *) ln -s "$e" "$scratch/config/${e##*/}" ;; esac
done
[ -d "$conf/flamingo-files" ] && cp -r "$conf/flamingo-files" "$scratch/config/"
# LOOK_CMD runs instead of the window (dev/pick.sh: a file picker)
run="env TUCK_ACTIONS='$actions' TUCK_SCREENSHOT='$out' TUCK_NO_INDEX=1 XDG_CONFIG_HOME='$scratch/config' XDG_STATE_HOME='$scratch/state' XDG_CACHE_HOME='$scratch/cache' ${LOOK_CMD:-$PWD/target/debug/flamingo-files '$folder'}"
if command -v pleamar-wm > /dev/null; then
    echo "$run" > "$scratch/autostart"
    PLEAMAR_CONFIG="$scratch/pleamar" PLEAMAR_WM_AUTOSTART="$scratch/autostart" \
        timeout 90 pleamar-wm headless --seconds 30 > "$scratch/wm.log" 2>&1 &
    wm=$!
    i=0
    while [ $i -lt 60 ] && [ ! -s "$out" ]; do sleep 1; i=$((i + 1)); done
    sleep 1
    kill "$wm" 2> /dev/null
    wait "$wm" 2> /dev/null
else
    sh -c "$run"
fi
if [ -s "$out" ]; then
    ls "${out%.png}"*.png
else
    echo "look: no picture (pleamar-wm's log: $scratch/wm.log)"
    tail -5 "$scratch/wm.log" 2> /dev/null
    exit 1
fi
rm -rf "$scratch"
