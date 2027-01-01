#!/usr/bin/env bash
# Prints the first part of a release's notes: what is new, what to download,
# what an unsigned app looks like, and which acton-ai is inside. GitHub adds
# the list of changes below it.
#
# What is new comes from packaging/notes/VERSION.md, when there is one.
#
# Usage: packaging/release-notes.sh VERSION
set -euo pipefail

version=$1
root=$(cd "$(dirname "$0")/.." && pwd)
name=acton-ai-desktop-$version
home=https://github.com/Govcraft

# The engine is used from a commit of its repository.
engine=$(sed -n 's/^acton-ai = {.*rev = "\([0-9a-f]\{40\}\)".*/\1/p' "$root/Cargo.toml")
engine_version=$(sed -n 's/^acton-ai = {.* version = "\([^"]*\)".*/\1/p' "$root/Cargo.toml")
[ -n "$engine" ] && [ -n "$engine_version" ]

if [[ $version == *-* ]]; then
  cat <<NOTES
**This is a release candidate**, for trying out before the release.

NOTES
fi
if [ -f "$root/packaging/notes/$version.md" ]; then
  cat "$root/packaging/notes/$version.md"
  printf '\n'
fi
cat <<NOTES
## Download

| Your computer | Download |
| --- | --- |
| Mac with Apple silicon (M1 and newer) | \`$name-macos-apple-silicon.dmg\` |
| Mac with an Intel processor | \`$name-macos-intel.dmg\` |
| Windows 10 or 11 | \`$name-windows-x86_64-setup.exe\`, or the \`.zip\` to run it without installing |
| Debian, Ubuntu and their relatives | \`$name-linux-x86_64.deb\` |
| Any other Linux | \`$name-linux-x86_64.AppImage\`, or the \`.tar.gz\` |
| Linux on arm64 | the same files with \`aarch64\` |

The app is not signed yet, so macOS and Windows warn you the first time you open it. [Install]($home/acton-ai-desktop/blob/v$version/docs/install.md) says how to go on, step by step. \`checksums-sha256.txt\` holds the checksum of every file.

On Windows the model runs commands in the bash of [Git for Windows](https://git-scm.com/downloads/win), so install that too.

The engine inside is acton-ai $engine_version at [${engine:0:8}]($home/acton-ai/commit/$engine). Name it when you report a fault.
NOTES
