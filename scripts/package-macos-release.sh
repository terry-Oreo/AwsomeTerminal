#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

default_version=$(awk -F'"' '/^\[workspace\.package\]/{in_pkg=1;next} /^\[/{in_pkg=0} in_pkg && /^version = /{print $2; exit}' Cargo.toml)
version=${1:-$default_version}
version=${version#v}
if [ -z "$version" ]; then
    echo "Usage: scripts/package-macos-release.sh [version]" >&2
    exit 2
fi

arch=$(uname -m)
case "$arch" in
    arm64|x86_64) ;;
    *) echo "Unsupported macOS architecture: $arch" >&2; exit 1 ;;
esac

target=${CARGO_TARGET_DIR:-target}
bundle="$target/OreoTerm.app"
dist="$target/release-dist"
dmg_name="OreoTerm-$version-macos-$arch.dmg"
zip_name="OreoTerm-$version-macos-$arch.zip"
dmg_path="$dist/$dmg_name"
zip_path="$dist/$zip_name"

APP_VERSION="$version" sh scripts/build-macos.sh release

rm -rf "$dist"
mkdir -p "$dist"

ditto -c -k --sequesterRsrc --keepParent "$bundle" "$zip_path"

stage=$(mktemp -d "${TMPDIR:-/tmp}/oreoterm-dmg.XXXXXX")
trap 'rm -rf "$stage"' EXIT
ditto "$bundle" "$stage/OreoTerm.app"
ln -s /Applications "$stage/Applications"
# macOS 15 can underestimate the volume size with the bundled rclone binary.
# Measure logical bytes and leave space for filesystem metadata before compression.
stage_kib=$(du -Aks "$stage" | awk '{print $1}')
image_mib=$(( (stage_kib + 1023) / 1024 + 128 ))
hdiutil create -volname "OreoTerm $version" -srcfolder "$stage" -size "${image_mib}m" -ov -format UDZO "$dmg_path"

(
    cd "$dist"
    shasum -a 256 "$dmg_name" "$zip_name" > SHA256SUMS.txt
)

ls -lh "$dist"
