# MySftp UI 设计体系（现代科技风 · Obsidian Cyber）

**简体中文** | [English](README.en.md)

> 此文保留 MySftp 时期的设计方案。现行 OreoTerm 使用独立设置窗口、按需打开的书签弹窗和手动开关的传输浮窗。当前交互以[项目说明](../README.md)为准。

[组件规范](component-spec.md) · [设计对照表](ui-spec-comparison.md) · [图标](icon/README.md) · [中文手册](MySftp-UI-Design-System.pdf) · [English PDF](MySftp-UI-Design-System.en.pdf)

本目录沉淀了 **MySftp**（基于 Rust + GPUI/Metal 的 macOS 终端与 SFTP/S3 文件传输工具）的现代科技风 UI 设计规范与视觉效果图。

## 目录结构

```text
ui-design/
├── README.md                              # 设计总览、现状诊断与视觉方向
├── component-spec.md                      # 现代科技风 UI 组件规范（含 GPUI Token 映射）
├── ui-spec-comparison.md                  # 行业标准 6 阶段 UI 流程与全要素规范对照表
├── design-tokens.json                     # W3C DTCG 标准 Design Tokens（可导入 Figma / 驱动代码）
├── MySftp-UI-Design-System.pdf            # 完整图文版 UI 规范对照手册（含色卡、组件实景、窗口蓝图与效果图）
└── mockups/
    ├── 01-file-transfer-modern-tech.jpg   # 效果图 1：文件传输主界面（已脱敏）
    └── 02-terminal-modern-tech.jpg        # 效果图 2：终端工作区界面（已脱敏）
```

## 1. 视觉风格定位：现代科技风（Obsidian Cyber）

结合 MySftp 的底层特性（**GPUI/Metal 硬件加速渲染、原生 macOS 透明/磨砂、高频开发者工作流**），整体视觉锚定在 **“深空曜石黑 + 极细光学描边 + 赛博电光青/霓虹蓝语义高亮”** 的现代科技风（对标 Linear / Warp / Raycast 的高密度工程美学）：

- **色彩层次（Surface Depth）**：摒弃单一灰黑平铺，以 5 级冷调深空色阶（`#0B0F17` → `#0F1623` → `#141D2E` → `#1B263B` → `#23324D`）建立清晰的空间景深，配合 `1px` 低饱和光学分割线（`#1F2B3E`）勾勒精密仪器感。
- **科技感强调色（Luminous Accents）**：主交互色采用 **电光青（Electric Cyan `#22D3EE`）** 与 **霓虹蓝（Neon Blue `#3B82F6`）**，在激活态、焦点环、传输波形与分屏激活边框处使用克制的低透明度光晕（`8%–16%` Glow），避免过度霓虹造成视觉疲劳。
- **材质通透感（Frosted Glass & Vibrancy）**：终端画布与浮动弹层支持原生 macOS 透明/磨砂，文字、光标与 ANSI 显式背景保持 100% 不透明，确保高对比度可读性。
- **工程级信息密度（Precision Layout）**：数据表格严格采用等宽数字（Tabular Numerals）与固定列宽对齐，快捷键统一使用微拟物键帽（Keycap）样式。

## 2. 基于现状截图的 UI 诊断与升级重点

对比当前版本两张截图，本轮 UI 设计重点解决以下 5 个核心体验问题：

| 维度 | 当前截图痛点 | 现代科技风升级方案 |
| --- | --- | --- |
| **文件表格列对齐** | 文件传输截图中 `名称`/`大小`/`权限`/`修改时间` 未严格按列对齐，出现 `2026.zip438.4 MiB`、`dist 5--` 粘连，且选中态背景条未铺满整行。 | 建立严格 Flex/Fixed 列网格（`名称` 自适应、`大小` `110px` 右对齐、`权限` `110px` 等宽、`修改时间` `160px` 右对齐），选中行全宽高亮 + 左侧 `2px` 电光青指示条。 |
| **层级与视觉焦点** | 顶栏、工具栏、侧边栏与主表区明度过于接近，按钮风格偏平淡，绿色 `按需编辑文件夹` CTA 与暗色底对比偏生硬。 | 拉开 5 级冷色调背景层次，加入 `1px` 光学边线；主操作与 CTA 采用渐变/半透明描边发光质感，视觉重心更聚焦。 |
| **状态与协议识别** | 侧边栏 `[S3]` 与 `~/.ssh/config` 节点层级区分弱，缺少连接状态指示；地址栏无协议徽标。 | 为地址栏增加 `SFTP`/`S3` 科技徽标；侧边栏主机项引入连接状态脉冲点与紧凑卡片悬停态。 |
| **终端字符与分屏反馈** | 终端截图提示符存在 Powerline 图标缺失（`?` 占位符），透明状态下激活分屏边框与状态栏快捷键缺少层级感。 | 优化字体回退与提示符渲染建议；激活分屏采用 `1px` 电光青微光边框；底部状态栏快捷键升级为暗色微光键帽（Keycap）。 |
| **传输波形与空状态** | 底部传输速率折线图仅有单调细线，抽屉区层次感偏弱。 | 升级为电光青渐变填充实时波形（Sparkline Area），增强数据监控的科技感。 |
