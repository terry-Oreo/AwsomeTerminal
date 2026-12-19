# MySftp UI design workflow and specification comparison

[简体中文](ui-spec-comparison.md) | **English**

> Historical design reference. OreoTerm uses a separate settings window, a bookmark pop-up and a manually toggled transfer panel. See the [current product guide](../README.en.md).

This six-stage workflow compares the v0.x interface with the Obsidian Cyber v1.0 targets for typography, buttons, windows, inputs, tables and status bars. Use it with the [tokens](design-tokens.json), [component specification](component-spec.en.md) and [English handbook](MySftp-UI-Design-System.en.pdf).

## 1. Design and delivery workflow

| Stage | Objective | Deliverable |
| --- | --- | --- |
| 1 · Audit and information architecture | Review terminal and file views for hierarchy, misalignment and contrast. | [Initial audit](README.en.md) |
| 2 · Visual direction | Establish the theme, lighting and materials. | [Visual direction](README.en.md) |
| 3 · Foundations | Standardize colors, typography, 4 px grid, radii and 1 px outlines. | Tokens and component specification |
| 4 · Components and states | Specify five states for buttons, inputs, tabs, tables and drawers. | This comparison |
| 5 · Mockup review | Check density and dark-mode readability in redacted views. | [Files](mockups/01-file-transfer-modern-tech.jpg) and [terminal](mockups/02-terminal-modern-tech.jpg) |
| 6 · Engineering handoff | Apply the handbook and tokens to theme.rs and app.rs. | PDF handbook and visual review |

## 2. Baseline and target specifications

### 2.1 Typography

| Element | v0.x observation | v1.0 target | GPUI implementation |
| --- | --- | --- | --- |
| Interface | Occasional mixed-script baseline shifts | -apple-system, SF Pro Text, PingFang SC | 13 px on 20 px, regular 400 |
| Data and terminal | Menlo 15 pt with missing Powerline glyphs | JetBrains Mono, MesloLGS NF, SF Mono, Menlo | Monospace and tabular numbers for sizes, permissions, dates and URLs |
| Type scale | Limited distinction between roles | Tabs and body 13 px, data 12 px, headings 11 px, badges 10 px, terminal 14–15 px | Minimum 10 px |
| Contrast | #9DA7B3 on gray looked flat in low light | Primary #E6F1FF above 14:1, secondary #94A3B8 above 7:1, muted #5B6B82 | Update primary, secondary and muted functions in theme.rs |

### 2.2 Buttons and five interaction states

| Variant | v0.x observation | v1.0 treatment | Measurements in px | Use |
| --- | --- | --- | --- | --- |
| Primary | Flat #58A6FF without focus feedback | #3B82F6 with soft blue shadow, #2563EB hover, #1D4ED8 pressed | Height 32, horizontal padding 12, radius 6 | Reconnect, confirm |
| Secondary | Flat #282D37 with weak outline | #1A2538, 1 px #2E405C border, #213048 hover with brighter edge | Height 32, icon 14, gap 5, radius 6 | Disconnect, up, refresh, folder, upload |
| Accent | Bright #3FB950 dominated the dark canvas | #10B981 to #059669 gradient or green at 16% fill and 55% border | Height 32, horizontal padding 12, radius 6 | Edit folder in VS Code |
| Toggle | Weak active state | Transparent or secondary when off. When on, use #22D3EE text, 16% cyan fill and a 1 px 50% cyan outline. | Height 24–26, horizontal padding 10, radius 6 | Transparency, blur, switching views |
| Ghost / danger | Gray square × | Transparent until hovered, then 15% red fill and #EF4444 icon | 22 or 24 square, radius 4 | Delete bookmark, close tab |

1. **Default** uses the variant's semantic colors.
2. **Hover** raises brightness one level (about 6%) and strengthens the outline.
3. **Pressed** darkens the fill by 10% or uses an inset shadow immediately.
4. **Focus** adds a 1 px outer `border_glow` ring in rgba(34,211,238,0.55).
5. **Disabled** uses 0.42 opacity and muted text with no hover feedback.

### 2.3 Window and layout

| Area | v0.x observation | v1.0 target | Constraints |
| --- | --- | --- | --- |
| Window | #16181D with little separation | #0B0F17, native 10 px corners, transparent or blurred terminal | Minimum 960 × 620 px |
| Title bar | Tabs crowded the window controls. Active contrast was low. | #131C2B with a 76 px safe area, 1 px cyan outline and highlighted number | Height 38 px, tab width up to 200 px |
| Toolbar | Crowded controls and no protocol badge | Height 48 px, horizontal padding 12 px, gaps 8 px, embedded S3 or SFTP badge | Flexible address field, minimum 280 px |
| Connection navigation | #1B1E24 with weak grouping | #0F1623, 240 px adjustable from 200 to 320, 1 px #1F2B3E right edge, 6 px status dots | 44 px rows and fixed mount card in the original design |
| File table | Colliding fields and partial selection | Flexible name, right-aligned 110 px size, monospaced 110 px permissions, right-aligned 160 px timestamp. Full-width selection with a 2 px cyan bar. | Header 32 px, rows 34 px |
| Terminal | Weak separators and distracting background | 18% transparency with blur, active 1 px cyan edge, inactive 1 px #1F2B3E | Both split directions and font zoom |
| Transfer drawer | Thin speed line | Expanded 168 px, collapsed 34 px, 2 px cyan tab underline and cyan area sparkline | 1 px #1F2B3E top divider |
| Status bar | Plain-text shortcut hints | 28 px on #131C2B with dark keycaps and green connection dot | Horizontal padding 12 px |

## 3. Engineering handoff checklist

The checks below reflect the status recorded in the Chinese design document.

- [x] Map `color.*` to `crates/app-gpui/src/theme.rs`.
- [x] Apply fixed columns, `min_w_0().overflow_hidden()`, monospaced modification times and full-row selection in app.rs.
- [x] Reuse `theme::kbd_chip("⌘T")` and `theme::ghost_danger_btn(...)` for shortcuts and bookmark deletion.
- [x] Apply `border_glow` (rgba(0x22d3ee8c)) to active panes and focused inputs. Include pressed and disabled toolbar states, on-demand bookmarks, split and transparency controls in Settings (⌘,), a floating transfer panel across views (⌘J) and the 960 × 620 minimum.
- [ ] Check readability on light and dark macOS wallpapers at 18–22% transparency with blur enabled.

The handoff combines W3C design tokens, high-fidelity JPEG mockups and a PDF handbook. The JSON supports workflows in Figma with Tokens Studio, Style Dictionary and Rust/GPUI code generation.
