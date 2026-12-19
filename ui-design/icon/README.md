# OreoTerm macOS 应用图标规范（Border Collie × Terminal）

**简体中文** | [English](README.en.md)

本目录包含严格遵循 **Apple macOS Human Interface Guidelines (Big Sur / Sequoia)** 标准的科技风应用图标成品，可直接用于 `OreoTerm.app` 打包。

## 文件清单

- `AppIcon-1024x1024.png`：1024 × 1024 px 透明底主图标（主体 824 × 824 px 连续曲率超椭圆 Squircle + 100 px 安全留白 + 柔和 Dock 阴影）。
- `AppIcon.icns`：macOS 原生多分辨率图标包，内嵌 `16×16`、`32×32`、`64×64`、`128×128`、`256×256`、`512×512`、`1024×1024` 全尺寸。

## 接入 `scripts/build-macos.sh` 方法

在 `scripts/build-macos.sh` 中增加两处配置即可让 `target/OreoTerm.app` 在 Finder 和 Dock 中显示新图标：

1. 拷贝图标到应用资源目录：
   ```sh
   mkdir -p "$bundle/Contents/Resources"
   cp ui-design/icon/AppIcon.icns "$bundle/Contents/Resources/AppIcon.icns"
   ```
2. 在 `Info.plist` 的 `<dict>` 中添加：
   ```xml
   <key>CFBundleIconFile</key><string>AppIcon</string>
   ```
