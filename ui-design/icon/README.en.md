# OreoTerm macOS icon · Border Collie × Terminal

[简体中文](README.md) | **English**

The icon set follows the macOS Big Sur and Sequoia design language. The assets are ready to use in `OreoTerm.app`.

## Files

- `AppIcon-1024x1024.png` is the transparent 1024 × 1024 master. The dark rounded tile extends to its edge, with transparent space around the tile and ears.
- `AppIcon.icns` contains native macOS representations at 16, 32, 64, 128, 256, 512 and 1024 pixels square.

## Bundle integration

The macOS build script copies the icon to Resources for Finder and the Dock.

```sh
mkdir -p "$bundle/Contents/Resources"
cp ui-design/icon/AppIcon.icns "$bundle/Contents/Resources/AppIcon.icns"
```

The Info.plist dictionary includes the following entry.

```xml
<key>CFBundleIconFile</key><string>AppIcon</string>
```
