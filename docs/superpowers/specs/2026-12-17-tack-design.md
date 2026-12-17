# `tack` — Design Document

## 1. Intent & Why
`tack` is a native-Rust Wayland screenshot and visual history manager designed for tiling Wayland compositors (starting with `niri`, with fallback for wlroots compositors like Hyprland/Sway). It unifies three daily workflows into a single fast binary:
1. Capturing screenshots from the shell/CLI (keybinds and scripts).
2. Visually browsing saved screenshots and clipboard image history in a desktop image-viewer GUI styled with Catppuccin Mocha, JetBrains Mono, and first-class Vim mode, with one-keystroke re-copying back to the top of the clipboard.
3. Exporting screenshot history for external fuzzy selectors (especially `rofi` with thumbnail icons) so users can pick and re-copy past screenshots without opening the full GUI.

## 2. Goals, Non-Goals, Anti-Goals
### Goals
- **Shell/CLI capture**: capture region, active window, or focused screen from shell/keybinds; save to disk and/or copy to Wayland clipboard via `wl-copy`.
- **Desktop image-viewer GUI**: thumbnail gallery + full-resolution preview (fit/zoom/pan + next/prev), combining saved screenshots (`~/Pictures/Screenshots` by default) and clipboard image history (`cliphist`, with live `wl-paste` fallback).
- **Quick re-copy to top of clipboard**: button and keyboard shortcut (`y` / `Ctrl-c`) copies the selected image via `wl-copy` so it persists after `tack` closes and moves to the top of `cliphist`.
- **Visual identity**: Catppuccin Mocha color palette + `JetBrainsMono Nerd Font` (fallback `JetBrains Mono`, monospace).
- **First-class Vim mode**: modal keyboard navigation (`NORMAL`, `PREVIEW`, `SEARCH`, `CONFIRM`, `HELP`) with Neovim-style bottom statusline, plus full mouse parity.
- **External selector (`rofi`) export**: machine-readable and `rofi -dmenu -show-icons` export using cached thumbnails, plus a ready-to-bind `tack rofi` command.
- **Real-world performance**: instant open and smooth scrolling on real environments (~895 saved PNGs in `~/Pictures/Screenshots` + 285 MB `~/.cache/cliphist/db`).

### Non-Goals (v1)
- Built-in image editor or annotation canvas (crop, arrows, blur, drawing).
- Video / GIF screen recording.
- Custom resident clipboard daemon replacing `cliphist`.
- X11 support.
- OCR or cloud upload/sharing.

### Anti-Goals
- Startup freeze or high memory usage from eagerly decoding saved PNGs or the 285 MB `cliphist` DB.
- Clipboard content disappearing when the user copies an image and immediately closes `tack`.
- GTK widget focus stealing or swallowing Vim keys in `NORMAL` mode.
- Unstyled default GTK chrome leaking through Catppuccin Mocha.
- Requiring brittle custom shell glue to get thumbnail previews in `rofi`.

## 3. Environment & Constraints
- Target host: Arch Linux, Wayland (`niri 26.04`), `rustc 1.100.1`, `gtk4 4.24.2`, `rofi 2.1.2`, `cliphist`, `wl-copy`/`wl-paste`, `grim`, `slurp`, `JetBrainsMono Nerd Font`.
- User's `niri` config defines `screenshot-path "~/Pictures/Screenshots/Screenshot-%Y-%m-%d-%H-%M-%S.png"`.
- Single native Rust binary `tack` (no separate daemon required).
- Wayland clipboard persistence: all image copies route through `wl-copy --type <mime>` so `wl-copy`'s background fork retains the clipboard offer after `tack` exits and pushes it to the top of `cliphist`.

## 4. Approaches Considered & Chosen
1. **Rust + `gtk4-rs` (Chosen)**: links system GTK4 (`4.24.2`), uses CSS Catppuccin Mocha theming, Pango/HarfBuzz font rendering (`JetBrainsMono Nerd Font`), virtualized `gtk::GridView` (`gio::ListStore`), drag-and-drop to other Wayland apps, fast build/startup. Trade-off: GTK/GObject boilerplate and `CAPTURE`-phase `EventControllerKey` handling for Vim mode.
2. **Rust + `iced`**: pure Rust Elm architecture (`wgpu`/Vulkan), clean Vim state machine. Trade-off: no built-in virtualized grid or outbound drag-and-drop, heavier first compile, manual texture eviction.
3. **Rust + `egui` (`eframe`)**: fastest to prototype Vim key handling. Trade-off: immediate-mode dev-tool feel rather than desktop image viewer, weaker Wayland fractional scaling and font shaping.

## 5. Product & Technical Design

### 5.1 CLI Interface
- `tack` / `tack gui [--source all|saved|clipboard] [--select <ID>]` — launch GUI gallery.
- `tack capture [region|screen|window] [--clipboard-only | --save-only] [--output <PATH>] [--all-outputs] [--no-pointer] [--open-gui] [--backend auto|grim|niri]`
  - Default (`auto` -> `grim` + `slurp`):
    - `region`: `slurp` (with Catppuccin Mocha colors; `Esc` cancels cleanly with exit code 1) -> `grim -g <geom>` -> save and/or `wl-copy`.
    - `screen`: focused output (`niri msg -j focused-output` / `hyprctl` / `swaymsg`, or all outputs with `--all-outputs`) -> `grim` -> save and/or `wl-copy`.
    - `window`: on `niri` uses `niri msg action screenshot-window` (unless `--backend grim` or `--save-only`); on Hyprland/Sway uses IPC geometry + `grim -g`; fallback `slurp`.
  - `--backend niri`: invokes `niri msg action screenshot*` directly.
  - Prints saved path (if saved) to stdout; `--open-gui` opens GUI focused on the newly captured item.
- `tack list [--source all|saved|clipboard] [--limit N] [--format rofi|tsv|json] [--thumbs]` — list images newest-first. `--format rofi` defaults to limit 50 and outputs `rofi -dmenu -show-icons` lines with cached PNG thumbnail paths and stable item IDs.
- `tack rofi [--source all|saved|clipboard] [--limit N] [--action copy|path|gui] [--rofi-args ...]` — convenience wrapper piping `tack list --format rofi` into `rofi -dmenu -show-icons` and executing `copy` (default), printing `path`, or opening `gui`.
- `tack copy <id-or-path>` — copy image to Wayland clipboard via `wl-copy`.
- `tack save <id> [--output <PATH>]` — save a clipboard-only image to `save_dir`.
- `tack delete <id> [--permanent]` — delete saved screenshot (to Trash by default) or delete entry from `cliphist`.
- `tack cache [status|prune|clear]` — inspect or clean `~/.cache/tack/`.

### 5.2 Data Sources, Indexing & Lazy Thumbnail Cache
- **Saved (`file:<filename>`)**: non-recursive scan of `save_dir` for `png|jpg|jpeg|webp`, collecting `mtime` and `len` only, sorted newest-first.
- **Clipboard (`clip:<id>` / `clip:live`)**: runs `cliphist list`, parsing raw bytes per line for `[[ binary data <size> <fmt> <WxH> ]]` without decoding image payloads or failing on non-UTF-8 lines; falls back to `wl-paste --list-types` if `cliphist` is missing.
- **`All` ordering**: no heavy startup hash deduplication. Places up to `all_recent_clip_count` (default `15`) newest `CLIP` items first, then all `SAVED` items sorted newest-first by `mtime`, then older `CLIP` items.
- **Cache (`$XDG_CACHE_HOME/tack/`)**:
  - `thumbs/`: PNG max edge `320px`. Key `file_<blake3(path|mtime|size)>.png` or `clip_<id>.png`. Lazy bounded worker pool (`2..=4` threads), atomic `.tmp` -> rename, size-bounded eviction (`cache_max_mb`, default 200 MB), plus bounded in-memory `gdk::Texture` LRU cache.
  - `exports/`: lazy materialization of `clip_<id>.png` when copying path (`Y`) or running `tack rofi --action path`.

### 5.3 GUI & Catppuccin Mocha + JetBrains Mono Styling
- Catppuccin Mocha tokens applied via GTK4 `CssProvider` (`STYLE_PROVIDER_PRIORITY_APPLICATION`):
  - `Crust #11111b`, `Mantle #181825`, `Base #1e1e2e`, `Surface0 #313244`, `Surface1 #45475a`, `Text #cdd6f4`, `Subtext0 #a6adc8`, `Overlay0 #6c7086`, `Mauve #cba6f7`, `Green #a6e3a1`, `Blue #89b4fa`, `Red #f38ba8`.
- Font: `JetBrainsMono Nerd Font`, fallback `"JetBrains Mono", monospace`.
- Views: Top bar (`[1] All`, `[2] Saved`, `[3] Clipboard`, search `/`, `Capture`, `Refresh`), virtualized `gtk::GridView` gallery with action strip & drag-and-drop, full-res `Preview` view with zoom/pan/`h`/`l` step, Neovim-style bottom statusline, and `?` help modal.

### 5.4 Vim Mode
- Window-level `CAPTURE`-phase `gtk::EventControllerKey` driving a pure Rust FSM (`Normal`, `Preview`, `Search`, `ConfirmDelete`, `Help`) with pending-key buffer (`g` -> `gg`).
- `NORMAL`: `h/j/k/l` (+ arrows), `gg`/`G`, `Ctrl-d`/`Ctrl-u`, `y`/`Ctrl-c`, `Y`, `Enter`/`Space`, `/`, `1`/`2`/`3` & `Tab`/`Shift-Tab`, `s`, `d`/`Delete`, `r`, `c`, `?`, `Esc` (clear filter or quit), `q`.
- `PREVIEW`: `h`/`l`, `+`/`=`/`-`/`0`/`f`, `y`/`Ctrl-c`, `Y`, `s`, `d`, `Esc`/`Enter`/`Space`, `q`.
- `SEARCH`: live filtering; `Enter` keeps filter -> `NORMAL`; `Esc` clears filter -> `NORMAL`.

### 5.5 Configuration (`~/.config/tack/config.toml`)
Zero-config defaults work out of the box. Optional overrides: `save_dir`, `filename_format`, `capture_backend`, `all_recent_clip_count`, `thumb_size`, `cache_max_mb`, `rofi_default_limit`, `copy_closes_gui`, `delete_to_trash`.
