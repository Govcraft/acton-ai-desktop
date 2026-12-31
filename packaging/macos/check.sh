#!/usr/bin/env bash
# Installs the app from a .dmg as a person would, starts it from there and
# asks its built-in model to write a file, which it allows.
#
# Usage: packaging/macos/check.sh IMAGE PICTURE
#
#   IMAGE    the .dmg
#   PICTURE  where to put a picture of the screen, a .png file
#
# The file shows that the sandbox works from the bundle, since each tool call
# runs in a second copy of the program. For a machine that is thrown away
# afterwards: it puts the app into /Applications and types on the keyboard.
set -euo pipefail

image=$1
picture=$2
app="/Applications/Acton AI.app"
work=$(mktemp -d)

mount=$work/mount
hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$image" >/dev/null
[ "$(readlink "$mount/Applications")" = /Applications ]
ditto "$mount/Acton AI.app" "$app"
hdiutil detach "$mount" >/dev/null

codesign --verify --strict "$app"
"$app/Contents/MacOS/acton-ai-desktop" --version
echo "Libraries that are not part of macOS (none is right):"
if otool -L "$app/Contents/MacOS/acton-ai-desktop" | tail -n +2 |
  grep -vE '^\s*(/usr/lib/|/System/Library/)'; then
  exit 1
fi

folder=$work/folder
mkdir "$folder"
# As the Finder starts it: with the environment of the desktop, not ours.
open -n "$app" --args --scripted --workspace "$folder"

finish() {
  screencapture -x "$picture" || true
  pkill -TERM -x acton-ai-desktop || true
}
trap finish EXIT
sleep 15
pgrep -x acton-ai-desktop

keys() { osascript -e "tell application \"System Events\" to $1"; }
osascript -e 'tell application "Acton AI" to activate'
sleep 2
keys 'keystroke "write proof.txt"'
keys 'key code 36' # Return
# F6 goes to the question and Return presses its first button. Before the
# question is there, neither does anything.
for _ in $(seq 30); do
  sleep 2
  keys 'key code 97' # F6
  sleep 1
  keys 'key code 36'
  sleep 1
  if [ -s "$folder/proof.txt" ]; then
    sleep 3
    echo "the window opened and a tool wrote a file"
    exit 0
  fi
done
echo "error: no tool wrote the file" >&2
exit 1
