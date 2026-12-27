#!/bin/sh
# Gives every test an empty home in the target folder. See .config/nextest.toml.
set -eu
home="${CARGO_TARGET_DIR:-$PWD/target}/home-of-the-tests"
rm -rf -- "$home"
mkdir -p -- "$home/config" "$home/data" "$home/cache" "$home/state"
{
    echo "HOME=$home"
    echo "XDG_CONFIG_HOME=$home/config"
    echo "XDG_DATA_HOME=$home/data"
    echo "XDG_CACHE_HOME=$home/cache"
    echo "XDG_STATE_HOME=$home/state"
} >> "$NEXTEST_ENV"
