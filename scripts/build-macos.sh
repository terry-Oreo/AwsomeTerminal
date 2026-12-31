#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
profile=${1:-debug}
target=${CARGO_TARGET_DIR:-target}
output="$target/$profile"
case "$profile" in
    debug) cargo build --locked -p app-gpui ;;
    release)
        # The release architecture must not depend on which Mac built it.
        triple=aarch64-apple-darwin
        cargo build --locked --release --target "$triple" -p app-gpui
        output="$target/$triple/release"
        test "$(lipo -archs "$output/app-gpui")" = arm64
        ;;
    *) echo 'Usage: scripts/build-macos.sh [debug|release]' >&2; exit 2 ;;
esac
version=${APP_VERSION:-$(awk -F'"' '/^\[workspace\.package\]/{in_pkg=1;next} /^\[/{in_pkg=0} in_pkg && /^version = /{print $2; exit}' Cargo.toml)}
version=${version#v}
if [ -z "$version" ]; then
    echo "Failed to determine app version" >&2
    exit 1
fi
bundle="$target/OreoTerm.app"
rm -rf "$target/MySftp.app"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cp "$output/app-gpui" "$bundle/Contents/MacOS/OreoTerm.new"
mv "$bundle/Contents/MacOS/OreoTerm.new" "$bundle/Contents/MacOS/OreoTerm"
if [ ! -f "ui-design/icon/AppIcon.icns" ]; then
    echo "Missing required app icon: ui-design/icon/AppIcon.icns" >&2
    exit 1
fi
cp "ui-design/icon/AppIcon.icns" "$bundle/Contents/Resources/AppIcon.icns"
cat > "$bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.oreoterm.app</string>
<key>CFBundleExecutable</key><string>OreoTerm</string>
<key>CFBundleName</key><string>OreoTerm</string>
<key>CFBundleDisplayName</key><string>OreoTerm</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
# Optional verified release directory. Do not download tools at build time.
if [ -n "${OREOTERM_RCLONE_DIST:-}" ]; then
    mkdir -p "$bundle/Contents/Helpers"
    cp "$OREOTERM_RCLONE_DIST/rclone" "$bundle/Contents/Helpers/rclone"
    cp "$OREOTERM_RCLONE_DIST/README.txt" "$bundle/Contents/Resources/rclone-README.txt"
    codesign --force --sign - "$bundle/Contents/Helpers/rclone"
else
    rm -f "$bundle/Contents/Helpers/rclone" "$bundle/Contents/Resources/rclone-README.txt"
fi
codesign --force --sign - "$bundle"
codesign --verify "$bundle"
echo "$bundle"
