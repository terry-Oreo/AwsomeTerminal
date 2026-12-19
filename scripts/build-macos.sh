#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
profile=${1:-debug}
case "$profile" in
    debug) cargo build --locked -p app-gpui ;;
    release) cargo build --locked --release -p app-gpui ;;
    *) echo 'Usage: scripts/build-macos.sh [debug|release]' >&2; exit 2 ;;
esac
target=${CARGO_TARGET_DIR:-target}
bundle="$target/MySftp.app"
mkdir -p "$bundle/Contents/MacOS"
cp "$target/$profile/app-gpui" "$bundle/Contents/MacOS/MySftp.new"
mv "$bundle/Contents/MacOS/MySftp.new" "$bundle/Contents/MacOS/MySftp"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.mysftp.terminal</string>
<key>CFBundleExecutable</key><string>MySftp</string>
<key>CFBundleName</key><string>MySftp</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$bundle/Contents/Info.plist"
codesign --force --sign - "$bundle"
codesign --verify "$bundle"
echo "$bundle"
