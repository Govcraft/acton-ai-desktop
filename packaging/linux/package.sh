#!/usr/bin/env bash
# Packs the Linux app: a .tar.gz, a .deb and an AppImage.
#
# Usage: packaging/linux/package.sh BINARY VERSION NOTICES OUT_DIR
#
#   VERSION  as the tag has it, without the v: 0.1.0 or 0.1.0-rc.1
#   NOTICES  the licenses of the crates in the app, from cargo-about
#
# Run it on the system the binary was built on: the .deb names the packages
# the app needs in the versions of that system. Needs dpkg-dev, file, curl
# and squashfs-tools.
set -euo pipefail

binary=$(realpath "$1")
version=$2
notices=$(realpath "$3")
mkdir -p "$4"
out=$(realpath "$4")
root=$(cd "$(dirname "$0")/../.." && pwd)
here=$root/packaging/linux

name=acton-ai-desktop
arch=$(uname -m)
# The AppImage runtime, pinned: a release of
# https://github.com/AppImage/type2-runtime and what each file hashes to.
runtime_release=20251108
case $arch in
  x86_64)
    deb_arch=amd64
    runtime_sha=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64)
    deb_arch=arm64
    runtime_sha=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  *) echo "no package for $arch" >&2; exit 1 ;;
esac
file_name=$name-$version-linux-$arch

# Whoever reports a fault goes by what the app says of itself.
if [ "$("$binary" --version)" != "$name $version" ]; then
  echo "error: this is not $version: $("$binary" --version)" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# What every format holds, below a prefix such as /usr or ~/.local.
install_to() {
  local prefix=$1 size
  install -Dm755 "$binary" "$prefix/bin/$name"
  install -Dm644 "$here/$name.desktop" "$prefix/share/applications/$name.desktop"
  for size in 16 32 48 64 128 256 512; do
    install -Dm644 "$root/packaging/icons/icon-$size.png" \
      "$prefix/share/icons/hicolor/${size}x$size/apps/$name.png"
  done
  install -Dm644 "$root/packaging/icons/icon.svg" \
    "$prefix/share/icons/hicolor/scalable/apps/$name.svg"
  install -Dm644 "$root/README.md" "$prefix/share/doc/$name/README.md"
  install -Dm644 "$root/LICENSE" "$prefix/share/doc/$name/LICENSE"
  install -Dm644 "$root/assets/fonts/OFL.txt" "$prefix/share/doc/$name/IBM-Plex-OFL.txt"
  install -Dm644 "$notices" "$prefix/share/doc/$name/THIRD-PARTY-LICENSES.txt"
}

# The archive. One folder to unpack, or unpack it over a prefix.
install_to "$work/tar/$file_name"
tar -C "$work/tar" --owner=0 --group=0 --numeric-owner \
  -czf "$out/$file_name.tar.gz" "$file_name"

# The Debian package.
deb=$work/deb
install_to "$deb/usr"
mv "$deb/usr/share/doc/$name/LICENSE" "$deb/usr/share/doc/$name/copyright"
# dpkg-shlibdeps reads which libraries the program is linked to. It wants a
# debian/control beside it, and nothing in it matters here.
mkdir -p "$work/shlibs/debian"
printf 'Source: %s\n\nPackage: %s\nArchitecture: any\n' "$name" "$name" \
  >"$work/shlibs/debian/control"
linked=$(cd "$work/shlibs" && dpkg-shlibdeps -O "$deb/usr/bin/$name" |
  sed -n 's/^shlibs:Depends=//p')
[ -n "$linked" ]
mkdir -p "$deb/DEBIAN"
# A candidate sorts before its release: 0.1.0~rc.1 is older than 0.1.0.
#
# The app opens these by name while it runs, so dpkg-shlibdeps can't see
# them. libvulkan1 finds the graphics driver, and mesa-vulkan-drivers has some.
cat >"$deb/DEBIAN/control" <<CONTROL
Package: $name
Version: ${version/-/\~}
Architecture: $deb_arch
Maintainer: Roland Rodriguez <roland@govcraft.ai>
Section: devel
Priority: optional
Homepage: https://github.com/Govcraft/acton-ai-desktop
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: $linked, libegl1, libvulkan1, libwayland-client0, libwayland-egl1
Recommends: fonts-dejavu-core | fonts-noto-core, mesa-vulkan-drivers | vulkan-icd, xdg-desktop-portal, xdg-utils
Description: chat with a model that works in a folder of yours
 A desktop app for acton-ai, the Rust agent harness. It runs models on this
 machine or at a service, lets them use tools after asking you, and gives a
 receipt under each answer.
CONTROL
dpkg-deb --root-owner-group -Zxz --build "$deb" "$out/$file_name.deb" >/dev/null

# The AppImage: the runtime, with a squashfs image of the folder behind it.
app=$work/AppDir
install_to "$app/usr"
install -m755 "$here/AppRun" "$app/AppRun"
cp "$here/$name.desktop" "$app/$name.desktop"
cp "$root/packaging/icons/icon-256.png" "$app/$name.png"
ln -s "$name.png" "$app/.DirIcon"
curl -fsSL --retry 5 -o "$work/runtime" \
  "https://github.com/AppImage/type2-runtime/releases/download/$runtime_release/runtime-$arch"
echo "$runtime_sha  $work/runtime" | sha256sum --check --quiet
mksquashfs "$app" "$work/image" -root-owned -noappend -comp zstd -quiet -no-progress
cat "$work/runtime" "$work/image" >"$out/$file_name.AppImage"
chmod +x "$out/$file_name.AppImage"

ls -l "$out/$file_name".*
