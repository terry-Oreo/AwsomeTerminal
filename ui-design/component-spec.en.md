# MySftp UI component specification

[简体中文](component-spec.md) | **English**

> Historical design reference. OreoTerm uses a separate settings window, a bookmark pop-up and a manually toggled transfer panel. The [current product guide](../README.en.md) takes precedence over earlier mockups.

This specification maps colors, spacing, radii and states to the Rust GPUI/Metal implementation in `crates/app-gpui`.

## 1. Design tokens

### 1.1 Color palette

Keep existing function names when applying these values in `crates/app-gpui/src/theme.rs`. Extend the palette where necessary.

| Token | Hex or RGBA | GPUI | Use |
| --- | --- | --- | --- |
| `bg_base` | `#0B0F17` | `rgb(0x0b0f17)` | Main obsidian canvas |
| `bg_sidebar` | `#0F1623` | `rgb(0x0f1623)` | Bookmark and SSH navigation |
| `bg_surface` | `#131C2B` | `rgb(0x131c2b)` | Title bar, toolbar, drawer and table headers |
| `bg_elevated` | `#1A2538` | `rgb(0x1a2538)` | Floating buttons, cards and inputs |
| `bg_hover` | `#213048` | `rgb(0x213048)` | Hovered rows and buttons |
| `bg_selected` | `rgba(34, 211, 238, 0.14)` | `rgba(0x22d3ee24)` | Selected table and navigation rows |
| `border` | `#1F2B3E` | `rgb(0x1f2b3e)` | Global 1 px dividers and outlines |
| `border_strong` | `#2E405C` | `rgb(0x2e405c)` | Hovered cards and fields, secondary outlines |
| `border_glow` | `rgba(34, 211, 238, 0.55)` | `rgba(0x22d3ee8c)` | Focused fields, active panes and highlighted toggles |
| `text_primary` | `#E6F1FF` | `rgb(0xe6f1ff)` | Primary text, filenames and titles |
| `text_secondary` | `#94A3B8` | `rgb(0x94a3b8)` | Paths, sizes, dates and labels |
| `text_muted` | `#5B6B82` | `rgb(0x5b6b82)` | Placeholders, disabled text and missing permissions |
| `accent_cyan` | `#22D3EE` | `rgb(0x22d3ee)` | Active controls, sliders, sparklines and cursors |
| `accent_blue` | `#3B82F6` | `rgb(0x3b82f6)` | Primary buttons and folder icons |
| `accent_green` | `#10B981` | `rgb(0x10b981)` | Connected, on-demand editing and success |
| `accent_amber` | `#F59E0B` | `rgb(0xf59e0b)` | Warnings, permission changes and throttling |
| `accent_red` | `#EF4444` | `rgb(0xef4444)` | Disconnect, deletion, failure and host key alerts |
| `badge_dir` | `#38BDF8` | `rgb(0x38bdf8)` | Directory badges |
| `badge_link` | `#A78BFA` | `rgb(0xa78bfa)` | Symlink badges |
| `modal_backdrop` | `rgba(5, 8, 15, 0.72)` | `rgba(0x05080fb8)` | Modal overlay |

### 1.2 Typography

- UI stack — `-apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", sans-serif`
- Code and data — `"JetBrains Mono", "MesloLGS NF", "SF Mono", "Menlo", monospace`. Offer a Nerd Font to prevent missing Powerline glyphs.

| Role | Size / line height | Weight | Use |
| --- | --- | --- | --- |
| `Title / Tab` | `13px / 18px` | Medium (500) | Tabs and dialog titles |
| `Body / Table` | `13px / 20px` | Regular (400) | Filenames, hosts and form inputs |
| `Data / Mono` | `12px / 18px` | Regular (400) | Sizes, permissions, modification times and URLs |
| `Section / Header` | `11px / 16px` | Semibold (600) | Table headings, SSH groups and status bar |
| `Micro / Badge` | `10px / 14px` | Bold (700) | DIR, FILE, S3 and shortcut keycaps |
| `Terminal` | `14–15px / 1.45` | Regular (400) | Terminal PTY canvas with ⌘+ and ⌘− zoom |

### 1.3 Spacing and radii

Use a 4 px grid with steps of 4, 8, 12, 16, 20 and 24 px.

| Radius | Size | Use |
| --- | --- | --- |
| `radius_xs` | 4 px | Badges and keycaps |
| `radius_sm` | 6 px | Buttons, inputs, tabs, selected rows and toggles |
| `radius_md` | 8 px | Navigation cards, menus and mount cards |
| `radius_lg` | 10 px | Dialogs and the main macOS window |

## 2. Core components

### 2.1 Title bar and tabs

The original design uses a 38 px bar on `bg_surface`, a 1 px bottom border and 76 px for macOS window controls. Transparent terminals inherit the window blur.

- Tabs are 26 px high with 10 px horizontal padding, 6 px corners and a 200 px maximum width. Truncate with an ellipsis.
- Use `bg_elevated`, a 1 px rgba(34,211,238,0.35) outline and a 2 px marker or cyan number for the active tab. Inactive tabs are transparent until hovered, then use `bg_hover`.
- Place 24 × 24 px add and close buttons after the tabs.
- The original right-hand group combined two split buttons, a divider, transparency toggle and slider, a 34 px monospaced percentage, blur toggle and cyan File Transfer button (⌘⇧F). Keep the return action in the same position. OreoTerm moves split and appearance controls to Settings.

### 2.2 Connection and action toolbar

Only the file view uses this 48 px toolbar, with 12 px horizontal padding, 8 px gaps and a 1 px bottom border. The URI field grows from 280 px, is 32 px high and has 6 px corners, `bg_base` fill and a 1 px border that becomes `border_glow` on focus. Use monospaced text and blue SFTP, cyan S3 or purple SSH badges.

| Variant | Treatment |
| --- | --- |
| Primary · Reconnect | #3B82F6 fill, #2563EB hover, #FFFFFF text and a subtle outer glow |
| Secondary · Disconnect, Up, Refresh, Folder, Upload | `bg_elevated`, 1 px `border_strong`, brighter outline and `bg_hover` on hover. Separate the 14 px icon from text by 5 px. |
| Accent · Edit Folder | rgba(16,185,129,0.16) fill, 1 px rgba(16,185,129,0.55) border and #34D399 text. An alternative uses #10B981 to #059669 with high-contrast text. |
| Ghost / danger · Remove bookmark | Transparent by default. Hover uses rgba(239,68,68,0.15) and `accent_red`. |

### 2.3 Connection navigation

The historical sidebar is 240 px wide, adjustable from 200 to 320 px, on `bg_sidebar` with a 1 px right border.

- Use a 36 px header with a 12 px semibold title and 22 px .duck and Save controls.
- Bookmark cards use 8 × 10 px padding and 8 px corners. The first line shows the protocol badge, title and a close button on hover. Truncate host, port and region in 11 px secondary monospace on line two. Active cards have a 2 px cyan left bar on `bg_selected`.
- SSH Config uses an 11 px muted uppercase monospaced heading and 1 px top divider. Each 44 px entry has a 6 px dot, green when connected and muted when idle, with alias and IP or HostName on separate lines.
- The lower mount card uses glass, a 1 px top divider, 12 px padding and a green status dot beside the count. When empty, explain how to right-click a folder and choose Open in Local Editor.

### 2.4 Breadcrumbs and filtering

Use a 40 px row between `bg_base` and `bg_surface` with a 1 px bottom border. Make the root and each segment clickable, mute slash separators, emphasize the current folder in bold primary text and round hovered segments on `bg_hover`. The 220 × 28 px filter has 6 px corners, a 13 px search icon, live matching and a clear button.

### 2.5 File table

Keep filenames and sizes separated. Give the 32 px header a `bg_surface` fill, 1 px bottom divider and 11 px secondary labels. Highlight the sorted column and ▲ or ▼ in cyan.

| Column | Width | Alignment and content |
| --- | --- | --- |
| Name | Flexible, minimum 240 px | Left. Reserve 28 px for the icon and 8 px for spacing. Truncate the name. |
| Size | 110 px | Right, tabular numbers. Center or right-align a dash for folders. |
| Permissions | 110 px | Left, monospace such as `drwxr-xr-x`. Use a muted dash for missing S3 permissions. |
| Modified | 160 px | Right, tabular numbers in YYYY-MM-DD HH:mm format. |

Rows are 34 px high with 12 px horizontal padding. Omit dividers or use rgba(255,255,255,0.03). Hover fills the row with `bg_hover`. Selection fills the row with `bg_selected` and adds a 2 px cyan bar at the left.

| Badge | Text and base color | Fill alpha | Border alpha |
| --- | --- | --- | --- |
| DIR | #38BDF8 | 14% | 35% |
| FILE | #94A3B8 | 12% | 25% |
| LINK | #A78BFA | 14% | 35% |

### 2.6 Transfer drawer and sparkline

The original drawer is 150–180 px expanded or 34 px collapsed, with a 1 px top divider. Underline the active Transfers or Mounts tab in cyan at 2 px. On the right, show monospaced throughput, a 140 × 20 px sparkline with a 1.5 px #22D3EE line and a cyan fill fading from 18% to transparent, then Collapse. Rows include cyan upload or blue download arrows, name, a rounded 4 px cyan-to-blue progress track, speed, time remaining, pause and cancel. The current app uses a floating panel.

### 2.7 Terminal workspace

- The design allows 0–100% transparency, initially 18–22%, with native NSVisualEffectView blur.
- Use a 1 px divider between inactive panes. Outline the active pane, or its top and left edges, in 1 px rgba(34,211,238,0.55).
- The 4 px slider uses #1F2B3E for the empty range, a #22D3EE to #3B82F6 fill and a white 12 px thumb with a 2 px cyan ring.
- Use a cyan #22D3EE or green #10B981 block cursor. Show a hollow 1 px outline when unfocused.

### 2.8 Status bar

Use a 28 px bar on `bg_surface`, with a 1 px top border and 12 px horizontal padding.

- Terminal shortcuts ⌘T, ⌘W, ⌘D, ⌘F, ⌘U and ⌘⇧F use `bg_elevated` keycaps with a 1 px strong border, 4 px corners, 1 × 5 px padding and secondary labels. Place font and encoding details and a green PTY indicator on the right.
- The file view shows the path and count on the left, for example /demo-bucket (15 items), and the green status dot and endpoint on the right.

## 3. GPUI and Metal implementation

1. Apply hover and selection immediately. Reserve VSync updates for progress, sparklines and connection indicators.
2. In `app.rs`, combine fixed `div().w(px(...))` columns with `div().flex_1().min_w_0().overflow_hidden()` to keep long names inside their column.
3. Map the palette in section 1.1 to `theme.rs`. The original proposal estimated this would cover about 70% of the visual migration.
