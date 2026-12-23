#!/bin/sh
# Packs dist/cc-manager-<version>-windows-wsl-x86_64.zip: the Linux program, built
# statically so that it runs in every WSL distribution, with the launcher and the
# install script for Windows.
#   cargo build --release --locked --target x86_64-unknown-linux-musl
#   packaging/make-windows-zip.sh <version> [path/to/cc-manager]
set -eu
version=$1
root=$(cd "$(dirname "$0")/.." && pwd)
binary=${2:-$root/target/x86_64-unknown-linux-musl/release/cc-manager}
name="cc-manager-$version-windows-wsl-x86_64"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

test -x "$binary"
mkdir -p "$stage/$name" "$root/dist"
cp "$binary" "$stage/$name/cc-manager"
cp "$root/data/windows/cc-manager.cmd" "$root/data/windows/install.ps1" "$root/data/windows/README.txt" "$stage/$name/"
cp "$root/LICENSE" "$stage/$name/LICENSE.txt"
cp "$root/data/config.example.toml" "$stage/$name/"
rm -f "$root/dist/$name.zip"
(cd "$stage" && zip -qr "$root/dist/$name.zip" "$name")
(cd "$root/dist" && sha256sum "$name.zip" > "$name.zip.sha256")
echo "$root/dist/$name.zip"
