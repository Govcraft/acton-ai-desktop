#!/usr/bin/env bash
# Writes the licenses of everything in the app that others wrote. Every
# package carries the file.
#
# Usage: packaging/notices.sh OUT_FILE
#
# Needs cargo-about and jq, and the crates fetched. It takes some minutes and
# uses no network: it reads the license files that the crates come with.
set -euo pipefail

out=$(realpath "$1")
cd "$(dirname "$0")/.."

list=$(mktemp)
trap 'rm -f "$list"' EXIT
cargo about generate --frozen --config packaging/about.toml \
  packaging/about.hbs --output-file "$list"

# A crate with several license files is named once for each of them.
uniq "$list" >"$out"

# The icons in the window are not a crate, and lie in one.
icons=$(cargo metadata --format-version 1 --frozen |
  jq -er '.packages[] | select(.name == "gpui-kit-assets") | .manifest_path')
{
  printf '\n%s\nThe Lucide icons\n\n' "$(printf '=%.0s' {1..80})"
  cat "$(dirname "$icons")/LICENSE-LUCIDE"
} >>"$out"
