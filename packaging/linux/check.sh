#!/usr/bin/env bash
# Starts a packaged Linux app on a screen of its own and uses it as a person
# would: it asks the built-in model to write a file and to run a command,
# allows both, runs a command that only the terminal of that person finds, and
# runs one of its own.
#
# Usage: packaging/linux/check.sh PICTURE COMMAND...
#
#   PICTURE  where to put a picture of the window, a .png file
#   COMMAND  what starts the app
#
# The file shows that the sandbox works from this package, since each tool
# call runs in a second copy of the program. The commands list the names in
# their environment, and none of them may come from the package. A person's
# own command gets all that the app has, a tool's only a part of it.
#
# Needs xvfb, openbox, xdotool, imagemagick and a Vulkan driver, such as the
# one in mesa-vulkan-drivers.
set -euo pipefail

picture=$1
shift

work=$(mktemp -d)
mkdir "$work/home" "$work/folder"
export HOME=$work/home XDG_RUNTIME_DIR=$work/run
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME WAYLAND_DISPLAY
mkdir -m700 "$XDG_RUNTIME_DIR"

# A command that only a person's own terminal finds. The app is not started
# from one, and has to ask their shell where it is.
mkdir "$work/home/tools"
printf '#!/bin/sh\necho found\n' >"$work/home/tools/only-in-my-terminal"
chmod +x "$work/home/tools/only-in-my-terminal"
echo 'export PATH="$HOME/tools:$PATH"' >"$work/home/.profile"
export SHELL=/bin/bash

export DISPLAY=:97
Xvfb "$DISPLAY" -screen 0 1280x860x24 >"$work/xvfb.log" 2>&1 &
started=("$!")
finish() {
  # The app first, and it gets the time to close in order.
  local at
  for ((at = ${#started[@]} - 1; at >= 0; at--)); do
    kill "${started[at]}" 2>/dev/null || true
    wait "${started[at]}" 2>/dev/null || true
  done
  rm -rf "$work"
}
trap finish EXIT

wait_for() {
  local what=$1 try
  shift
  for ((try = 0; try < 120; try++)); do
    if "$@" >/dev/null 2>&1; then return 0; fi
    sleep 0.5
  done
  echo "error: $what did not come" >&2
  import -window root "$picture" || true
  cat "$work/app.log" >&2 || true
  exit 1
}

wait_for "the screen" xdotool getdisplaygeometry
openbox >"$work/openbox.log" 2>&1 &
started+=("$!")

"$@" --scripted --workspace "$work/folder" </dev/null >"$work/app.log" 2>&1 &
started+=("$!")
wait_for "the window" xdotool search --onlyvisible --class acton-ai-desktop
window=$(xdotool search --onlyvisible --class acton-ai-desktop | tail -1)
xdotool windowactivate --sync "$window"
sleep 3

# F6 by the number of the key. Asked for it by name, xdotool presses Alt with it
# on Ubuntu 26.04.
F6=72

# Sends a message, and says yes to the question it raises until the file it
# is about is there. F6 goes to the question and Return presses its first
# button. Before the question is there, neither does anything.
ask() {
  local file=$work/folder/$2 try
  xdotool type --delay 40 "$1"
  xdotool key Return
  for ((try = 0; try < 30; try++)); do
    sleep 2
    xdotool key "$F6"
    sleep 1
    xdotool key Return
    sleep 1
    if [ -s "$file" ]; then break; fi
  done
  wait_for "$2, which a tool writes," test -s "$file"
  sleep 3
}
ask "write proof.txt" proof.txt
ask "run env > names.txt" names.txt
ask "run only-in-my-terminal > found.txt" found.txt
xdotool type --delay 40 '!env > own.txt'
xdotool key Return
wait_for "the file your own command writes" test -s "$work/folder/own.txt"
sleep 3
import -window root "$picture"

if grep -hE '^(APPDIR|APPIMAGE|ARGV0|OWD|LD_LIBRARY_PATH|LD_PRELOAD)=' "$work"/folder/{names,own}.txt; then
  echo "error: the package's own environment reached a command" >&2
  exit 1
fi
echo "the window opened, a tool wrote a file and a command ran"
