# MySftp UI design system · Obsidian Cyber

[简体中文](README.md) | **English**

> This archive preserves the original MySftp designs. OreoTerm now has a separate settings window, a bookmark pop-up and a manually toggled transfer panel. See the [current product guide](../README.en.md).

These references cover the terminal and SFTP/S3 browser for macOS, built in Rust with GPUI and Metal.

## Design files

- [Component specification](component-spec.en.md) and [UI comparison](ui-spec-comparison.en.md)
- [Bilingual design tokens](design-tokens.json) and [macOS icons](icon/README.en.md)
- [English handbook](MySftp-UI-Design-System.en.pdf) and [Chinese original](MySftp-UI-Design-System.pdf)
- Redacted mockups of the [file browser](mockups/01-file-transfer-modern-tech.jpg) and [terminal](mockups/02-terminal-modern-tech.jpg)

## 1. Visual direction

The design combines a dark obsidian canvas, fine edges and cyan or blue accents. Linear, Warp and Raycast informed the compact engineering layout.

- **Depth** uses five cool levels from `#0B0F17` through `#0F1623`, `#141D2E`, `#1B263B` and `#23324D`. Use low-saturation 1 px dividers in `#1F2B3E`.
- **Accents** use electric cyan `#22D3EE` and neon blue `#3B82F6`. Reserve 8–16% glow for active items, focus rings, transfer graphs and active panes.
- **Materials** use macOS transparency and blur on the terminal and floating panels. Keep text, cursors and explicit ANSI backgrounds fully opaque for readability.
- **Density** comes from tabular numbers, fixed column widths and distinct keycaps.

## 2. Initial audit and design priorities

| Area | Original issue | Design response |
| --- | --- | --- |
| File columns | Names and sizes ran together, for example `2026.zip438.4 MiB`. Selection covered only part of a row. | Flexible names, 110 px right-aligned sizes, 110 px monospaced permissions and 160 px right-aligned dates. Highlight the full row with a 2 px cyan bar. |
| Hierarchy | Toolbars, sidebar and table had similar brightness. Bright green editing controls dominated. | Use five surface levels, fine edges, gradients and restrained translucent outlines. |
| Protocol and status | S3 and SSH entries looked alike, without clear status or address badges. | Add SFTP/S3 badges, host status dots and compact hover cards. |
| Terminal feedback | Missing Powerline glyphs appeared as question marks. Transparency obscured focus and shortcuts. | Improve font fallback, outline the active pane in cyan at 1 px and add dark keycaps. |
| Transfer feedback | The speed graph used a thin line with little depth. | Add a cyan gradient below the live sparkline and a clear empty state. |
