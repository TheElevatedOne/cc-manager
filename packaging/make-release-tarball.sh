#!/bin/sh
# Packs the built release into dist/cc-manager-<version>-<linux|macos>-<arch>.tar.gz, laid out
# like /usr (bin, share), with README, CHANGELOG and LICENSE at the top. Run `make` first.
#   packaging/make-release-tarball.sh <version> [arch]
set -eu
version=$1
arch=${2:-$(uname -m)}
root=$(cd "$(dirname "$0")/.." && pwd)
case $(uname -s) in
  Darwin) system=macos ;;
  *) system=linux ;;
esac
name="cc-manager-$version-$system-$arch"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

make -C "$root" install PREFIX=/usr DESTDIR="$stage/install" >/dev/null
test -x "$stage/install/usr/bin/cc-manager"
mkdir -p "$stage/$name"
cp -a "$stage/install/usr/." "$stage/$name/"
cp "$root/README.md" "$root/CHANGELOG.md" "$root/LICENSE" "$stage/$name/"
mkdir -p "$root/dist"
# The files belong to root in the archive; GNU tar and the tar of macOS say that differently.
if tar --version 2>/dev/null | grep -q GNU; then
  tar --owner=0 --group=0 -C "$stage" -czf "$root/dist/$name.tar.gz" "$name"
else
  tar --uid 0 --gid 0 -C "$stage" -czf "$root/dist/$name.tar.gz" "$name"
fi
if command -v sha256sum >/dev/null; then
  (cd "$root/dist" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
else
  (cd "$root/dist" && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
fi
echo "$root/dist/$name.tar.gz"
