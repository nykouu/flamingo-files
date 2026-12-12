#!/bin/sh
# Flamingo Files, this copy, as another app's file picker: asks it for a
# file the way apps do (xdg-desktop-portal's FileChooser), by calling this
# copy's backend directly: the desktop's own picker is left alone.
#
#   dev/pick.sh [open|save|folder] [FOLDER]           on your screen; prints the answer
#   dev/pick.sh [open|save|folder] FOLDER OUT.png [ACTIONS]   pictured off-screen
#
# The request carries test formats (PNG Images, Images, All Files) and
# options (a check box and a list), so the dropdown and the options menu
# show. ACTIONS are dev/look.sh's (e.g. "select:a.png").
set -u
cd "$(dirname "$(readlink -f "$0")")/.." || exit 1
PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
mode=${1:-open}
folder=$(readlink -f "${2:-$HOME/Pictures}")
name=org.freedesktop.impl.portal.desktop.flamingofiles
# The folder as the bytes apps send (gdbus garbles some b'…' paths)
hex=$(printf '%s' "$folder" | od -An -v -tx1 | tr -s ' \n' '  ' | sed 's/^ *//; s/ *$//; s/ /, 0x/g')
at="[byte 0x$hex, 0x00]"
filters="[('PNG Images', [(uint32 1, 'image/png')]), ('Images', [(uint32 1, 'image/*'), (uint32 0, '*.xcf')]), ('All Files', [(uint32 0, '*')])]"
choices="[('readonly', 'Open Read-Only', @a(ss) [], 'false'), ('encoding', 'Encoding', [('utf8', 'Unicode (UTF-8)'), ('latin1', 'Western (ISO-8859-1)')], 'utf8')]"
case $mode in
    open) method=OpenFile title="Open Image" opts="{'filters': <$filters>, 'current_filter': <('Images', [(uint32 1, 'image/*'), (uint32 0, '*.xcf')])>, 'choices': <$choices>, 'current_folder': <$at>}" ;;
    save) method=SaveFile title="Save Image" opts="{'filters': <$filters>, 'current_name': <'Untitled.png'>, 'current_folder': <$at>}" ;;
    folder) method=OpenFile title="Select a Folder" opts="{'directory': <true>, 'current_folder': <$at>}" ;;
    *) echo "usage: dev/pick.sh [open|save|folder] [FOLDER] [OUT.png [ACTIONS]]"; exit 2 ;;
esac
# The backend, then the request (both on this session's bus).
inner=$(mktemp "${XDG_RUNTIME_DIR:-/tmp}/flamingo-files-pick.XXXXXX")
cat > "$inner" << IN
"$PWD/target/debug/flamingo-files" --portal &
backend=\$!
i=0
until gdbus introspect --session --dest $name --object-path /org/freedesktop/portal/desktop > /dev/null 2>&1 || [ \$i -ge 100 ]; do sleep 0.2; i=\$((i + 1)); done
gdbus call --session --timeout 3600 --dest $name --object-path /org/freedesktop/portal/desktop \
    --method org.freedesktop.impl.portal.FileChooser.$method /org/freedesktop/portal/desktop/request/1_1/dev "dev" "" "$title" "$opts"
kill \$backend 2> /dev/null
IN
if [ $# -ge 3 ]; then
    LOOK_CMD="sh '$inner'" sh dev/look.sh "$3" "${4:-sleep}" "$folder"
    status=$?
else
    cargo build -p flamingo-files 2>&1 | grep -E '^(error|warning: unused)|Finished|could not compile' || true
    TUCK_NO_INDEX=1 sh "$inner"
    status=$?
fi
rm -f "$inner"
exit $status
