# Atlas menu bar — Design System (`DESIGN.md`)

**Visual Direction:** *Atlas Topo — Swiss Cartographic Precision* — Crafted for a `440×580px` macOS menu-bar popover backed by calibrated native `NSGlassEffectView` vibrancy (`radius: 22.0` CSS inner geometry, `opaque: false`, `interactive: true`) with solid `prefers-reduced-transparency` fallbacks. Crisp `1px` hairline structure, single primary accent (**Cartographic Cobalt** `#2563EB` Light / `#5EA0FF` ink Dark), semantic-only state colors, monochrome Lucide icons, `SF Pro` + `SF Mono` (`tabular-nums`), and instant `System / Light / Dark` parity shared with the native Rust Disk Map (`src/ui.rs`).

## 1. Architecture & File Map

`src/styles.css` is a strict `@import` entrypoint bundling six focused layers in order:

| File | Responsibility |
| --- | --- |
| `src/styles/tokens.css` | Semantic Atlas Topo Light/Dark + `prefers-reduced-transparency` tokens (`data-theme="system" \| "light" \| "dark"`), 3-step body scale (`>= 12px` floor), single Cobalt accent, harmonious cartographic series, semantic icon wells. **Only file permitted to contain color literals.** |
| `src/styles/base.css` | Transparent `html, body` canvas, resets, themed browser chrome (`::selection`, `caret-color`, scrollbars, `:focus-visible`), `440×580px` `.popover-shell`, toolbar with explicit `Disk Map` button, keyframes, `prefers-reduced-motion`. |
| `src/styles/components.css` | Hairline `.inset-group` panels, monochrome `.icon-well`, 4-tab sliding `.segmented-control` (`--segment-count`), Cobalt primary CTAs, Hold-to-Confirm `.hold-btn` + `.hold-progress`, Topographic Storage Strip (`.topo-strip`), stacking `.toast-stack`, skeletons, empty states, floating `#confirm-bar`. |
| `src/styles/views.css` | Overview (Disk Hero with animated byte readout + interactive APFS bar, Topographic Storage Strip, Largest Culprits), Clean/Items (zero badge soup, risk dot + hairline bar + inline extension metadata), Tools (3-segment sub-nav for Apps / Dev / Snapshots), Settings (monochrome wells, centered footer). |
| `src/styles/dev.css` | Developer Tools sub-tab inside `Tools` (project roots, artifact lists, monospace preview boxes). |
| `src/styles/uninstaller.css` | Smart App Uninstaller inside `Tools` (`28×28px` rounded `.app-icon-slot`, 2-phase shimmer pill, inset leftover rows). |

## 2. Token System & Palette Parity

- **Light Mode:** Window glaze `rgba(248, 250, 252, 0.78)` (`#F8FAFC` solid), Surface `rgba(255, 255, 255, 0.80)` (`#FFFFFF`), Well `#EEF2F6`, Ink `#0F172A`, Secondary `#475569`, Hairline `rgba(15, 23, 42, 0.11)`, Accent **Cobalt** `#2563EB` (`#1D4ED8` text), Purgeable/Warn **Amber** `#D97706`, Safe **Emerald** `#059669`, Danger **Crimson** `#DC2626`.
- **Dark Mode:** Window glaze `rgba(16, 21, 30, 0.82)` (`#10151E` solid), Surface `rgba(24, 31, 44, 0.78)` (`#181F2C`), Well `rgba(255, 255, 255, 0.045)`, Ink `#F1F5F9`, Secondary `#94A3B8`, Hairline `rgba(241, 245, 249, 0.11)`, Accent **Cobalt** `#2563EB` fill / `#7CB3FF` text, Purgeable/Warn **Amber** `#F59E0B`, Safe **Emerald** `#34D399`, Danger **Coral** `#EF4444`.
- **Rust Disk Map Parity:** `src/ui.rs`, `src/map.rs`, `src/file_ui.rs`, and `src/main.rs` mirror these exact Light/Dark hex values so the popover and treemap window share one unified visual language.
- **Typography Floor:** Locked 3-step body scale (`--text-meta: 12px`, `--text-body: 13px`, `--text-heading: 15px`), plus `--text-brand: 14px` and `--text-hero: 36px` (`-0.03em` tracking, `tabular-nums`). Zero `< 12px` UI text.
- **Hit Targets:** All interactive icon buttons satisfy WCAG 2.2 SC 2.5.8 (`min-width: 24px; min-height: 24px`).

## 3. Navigation & Core Interaction Patterns

- **4-Tab IA (`⌘1–⌘4`):** `Overview` (`resumo`) · `Clean` (`itens`) · `Tools` (`tools` → `Apps` / `Dev` / `Snapshots`) · `Settings` (`ajustes`).
- **Explicit Header Action:** `#open-map` displays a labeled **`Disk Map`** button (`⌘M`) beside the circular `28×28px` Rescan button.
- **Signature Move — Topographic Storage Strip:** Interactive proportional horizontal treemap preview directly in `Overview`; hover/focus reveals share & size, click filters `Clean` by category, header link jumps straight to the full Rust Disk Map.
- **Hold-to-Confirm Destructive Safety:** Reversible Trash moves execute on normal click (with stacking toast feedback). Irreversible actions (APFS snapshots, permanent deletes) require a `1.2s` press-and-hold (pointer or Space/Enter) with a live progress sweep, preserving safety even under `prefers-reduced-motion: reduce`.
- **Microinteractions (`src/microinteractions.ts`):** `animateByteValue` ease-out counter, SVG `ProgressRing` during scan, stacking toasts (max 3), and strict `prefers-reduced-motion` suppression.
