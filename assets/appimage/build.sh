#!/bin/sh
# Builds the AppImage: `sh assets/appimage/build.sh [folder]`, `dist` without
# one. It needs appimagetool, on the PATH or as $APPIMAGETOOL. With
# `--version` it only prints the version of the programs.
set -eu
cd "$(dirname "$0")/../.."

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
if [ "${1:-}" = --version ]; then
    echo "$version"
    exit
fi
out=${1:-dist}
arch=$(uname -m)

cargo build --release --locked -p cw-app -p cw-cli
target=$(cargo metadata --format-version 1 --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')

# A fresh folder each time, so that nothing old gets in.
mkdir -p "$out"
dir=$(mktemp -d)/Circuitwright.AppDir
install -Dm755 "$target/release/circuitwright" "$dir/usr/bin/circuitwright"
install -Dm755 "$target/release/circuitwright-cli" "$dir/usr/bin/circuitwright-cli"
strip "$dir/usr/bin/circuitwright" "$dir/usr/bin/circuitwright-cli"
install -m755 assets/appimage/AppRun "$dir/AppRun"
install -m644 assets/desktop/circuitwright.desktop assets/desktop/circuitwright.svg "$dir/"
install -Dm644 LICENSE "$dir/usr/share/doc/circuitwright/LICENSE"
ln -s circuitwright.svg "$dir/.DirIcon"

ARCH=$arch "${APPIMAGETOOL:-appimagetool}" "$dir" "$out/Circuitwright-$version-$arch.AppImage"
