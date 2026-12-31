#!/usr/bin/env bash
# Starts the program on the oldest systems it is meant for, and on some that
# name or pack their libraries differently. It only prints its version: a
# system without a screen shows that every library is found and new enough.
#
# Usage: packaging/linux/check-old-systems.sh PROGRAM   (needs Docker)
set -euo pipefail

program=$(realpath "$1")

try() {
  local image=$1 install=$2
  printf '%s: ' "$image"
  docker run --rm --volume "$program:/program:ro" "$image" \
    sh -c "{ $install; } >/dev/null 2>&1; /program --version"
}

debian="apt-get update && apt-get install -y --no-install-recommends libxkbcommon-x11-0"
fedora="dnf install -y libxkbcommon-x11"
try ubuntu:20.04 "$debian"
try debian:11 "$debian"
try rockylinux:9 "$fedora"
try fedora:latest "$fedora"
