#!/bin/sh
# Packs the built release into dist/cc-manager-<version>-linux-<arch>.tar.gz, laid out like
# /usr (bin, share), with README, CHANGELOG and LICENSE at the top. Run `make` first.
#   packaging/make-release-tarball.sh <version> [arch]
set -eu
version=$1
arch=${2:-$(uname -m)}
root=$(cd "$(dirname "$0")/.." && pwd)
name="cc-manager-$version-linux-$arch"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

make -C "$root" install PREFIX=/usr DESTDIR="$stage/install" >/dev/null
test -x "$stage/install/usr/bin/cc-manager"
mkdir -p "$stage/$name"
cp -a "$stage/install/usr/." "$stage/$name/"
cp "$root/README.md" "$root/CHANGELOG.md" "$root/LICENSE" "$stage/$name/"
mkdir -p "$root/dist"
tar --owner=0 --group=0 -C "$stage" -czf "$root/dist/$name.tar.gz" "$name"
(cd "$root/dist" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "$root/dist/$name.tar.gz"
