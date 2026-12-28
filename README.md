# tack

A fast, native-Rust Wayland screenshot tool and visual history gallery built with **GTK4**, **Catppuccin Mocha**, **JetBrains Mono**, and first-class **Vim keybindings**.

## Features

- **Native Wayland screen freeze** (`src/freeze.rs`): captures all outputs into `/dev/shm` via `zwlr_screencopy_manager_v1` in ~28–32 ms before `slurp` opens, crops directly from the frozen framebuffer, and unfreezes immediately before fast lossless PNG encoding.
- **Pinned `rofi`-style overlay** (`gtk4-layer-shell`): stays centered on `Layer::Overlay` across every workspace outside WM window management, with `--window` opt-out.
- **Instant-toggle background daemon** (`tack daemon`): listens on `$XDG_RUNTIME_DIR/tack.sock` so repeated `tack gui` calls toggle visibility in milliseconds instead of cold-starting GTK4.
- **Smart deduplication (`SAVED · CLIP`)**: lazily hashes size-compatible recent pairs with `blake3` so `[1] All` doesn't duplicate freshly saved screenshots.
- **OCR (`tesseract`)**: extract text from any region (`tack capture ocr`) or gallery item (`o`) straight into the clipboard (`eng+vie` default, falls back to `eng`).
- **Sticky Pin overlay (Snipaste-style)**: pin any image or captured region (`tack capture pin`, `tack pin <target>`, or `p` in GUI) across all workspaces with drag-to-move, scroll-to-zoom, `Shift+scroll` opacity, `y`/`Ctrl-c` copy, and middle/right/double-click/`Esc`/`q` close.
- **External annotation (`swappy`)**: press `e` to edit the selected image in `swappy`; saving automatically copies and reloads it into the gallery.
- **Multi-select marks & persistent favorites**: mark items with `m`/`v`/`M` for batch delete/save/copy-path, and star favorites with `*`/`f` under `[4] ★`.
- **Capture delay & clickable notifications**: `--delay <secs>` timer before freezing, plus detached `notify-send` actions (**Open in tack**, **Edit in swappy**, **Pin on screen**).
- **Capture sound & `rofi` export**: built-in synthesized shutter WAVs (`builtin`, `soft`, `none`), local audio picker (`S`), and `tack list --format rofi` / `tack rofi`.
- **Screen & region recording** (`wf-recorder` + `ffmpeg`): record full screen or selected region (even-dimension normalized) to MP4 H.264 (prefers AMD/Intel VAAPI with `--no-dmabuf` and `libx264` fallback) or directly to GIF, with optional `--audio none|system|mic|both`. Automatically copies `text/uri-list` file URI to clipboard on stop, shows a floating `tack-rec` HUD (excluded from capture via `niri` `block-out-from "screen-capture"`) plus Waybar JSON module support, and manages clips under `[5] Videos` with `ffmpeg` thumbnails, `mpv` playback, and one-key GIF export (`x`).

## Install

### From source (Cargo)

System dependencies: `gtk4`, `gtk4-layer-shell`, `grim`, `slurp`, `wl-clipboard`, `cliphist` (optional), `tesseract` (optional OCR), `swappy` (optional annotation), `libnotify` (optional notifications), `rofi` (optional picker), `wf-recorder` & `ffmpeg` & `mpv` (optional screen/region recording, GIF export, and playback).

```bash
cargo install --path .
```

### Arch Linux

See [`packaging/arch/PKGBUILD`](packaging/arch/PKGBUILD).

## Usage

```bash
# Instant-toggle pinned gallery overlay (uses daemon if running)
tack gui
tack gui --window              # regular managed floating window
tack daemon                    # run persistent background daemon
tack daemon toggle|show|hide|status|quit

# Capture
tack capture region            # frozen region select (save + copy)
tack capture region --clipboard-only --no-pointer --delay 3
tack capture screen
tack capture window
tack capture ocr               # frozen region -> tesseract -> clipboard + stdout
tack capture pin               # frozen region -> floating sticky overlay

# Record (region/screen/GIF — running again toggles stop)
tack record region
tack record region --audio system --fps 60
tack record screen --audio both
tack record gif
tack record stop
tack record status --waybar
tack record to-gif <video:...|path> [--fps 15] [--width 960]

# Utilities
tack ocr <file:...|clip:...|path> [--lang eng+vie] [--no-copy]
tack pin <file:...|clip:...|path>
tack list --format rofi|tsv|json
tack rofi --action copy|path|gui
tack sound status|list|set|pick|test|off
tack cache status|prune|clear
```

## Vim Keybindings (GUI)

| Key | Mode | Action |
|---|---|---|
| `h` / `j` / `k` / `l` | Normal | Move cursor in grid |
| `gg` / `G` / `Ctrl-d` / `Ctrl-u` | Normal | Top / bottom / half-page |
| `Enter` / `Space` | Normal | Open full-res Preview |
| `y` / `Ctrl-c` | Normal / Preview | Copy image to top of clipboard |
| `Y` | Normal / Preview | Copy image path (or all marked paths) |
| `o` | Normal / Preview | OCR extract text to clipboard |
| `p` | Normal / Preview | Pin image as floating sticky overlay |
| `e` | Normal / Preview | Annotate externally with `swappy` |
| `*` / `f` | Normal / Preview (`*` only) | Toggle favorite star |
| `m` / `v` / `M` | Normal | Mark / mark + advance / clear marks |
| `s` | Normal / Preview | Save clipboard item(s) to disk |
| `d` / `Delete` | Normal / Preview | Delete item(s) with confirmation |
| `1` / `2` / `3` / `4` / `5` | Normal | All / Saved / Clip / Starred / Videos |
| `Tab` / `Shift-Tab` | Normal | Cycle source tabs |
| `/` | Normal | Live search filter |
| `c` / `R` | Normal | Capture new frozen region / Record or Stop region |
| `x` | Normal | Export selected video to GIF |
| `S` | Normal / Preview | Open capture sound picker |
| `r` | Normal | Refresh history |
| `+` / `-` / `0` / `f` | Preview | Zoom in / out / 100% / Fit |
| `?` | Normal / Preview | Toggle help overlay |
| `Esc` / `q` | Normal | Clear marks → filter → hide/quit |

## Niri Configuration Example

```kdl
spawn-at-startup "tack" "daemon"

layer-rule {
    match namespace="^tack$"
    geometry-corner-radius 12
    shadow { on; }
}
layer-rule {
    match namespace="^tack-pin$"
    geometry-corner-radius 10
    shadow { on; }
}
layer-rule {
    match namespace="^tack-rec$"
    block-out-from "screen-capture"
    geometry-corner-radius 10
    shadow { on; }
}

binds {
    Print repeat=false { spawn "tack" "capture" "screen" "--clipboard-only" "--no-pointer"; }
    Shift+Print repeat=false { spawn "tack" "capture" "region" "--clipboard-only" "--no-pointer"; }
    Super+Shift+G repeat=false { spawn "tack" "gui"; }
    Super+Shift+O repeat=false { spawn "tack" "capture" "ocr" "--no-pointer"; }
    Super+Shift+P repeat=false { spawn "tack" "capture" "pin" "--clipboard-only" "--no-pointer"; }
    Super+Shift+R repeat=false { spawn "tack" "record" "region"; }
    Super+Ctrl+R repeat=false { spawn "tack" "record" "screen"; }
    Super+Alt+R repeat=false { spawn "tack" "record" "gif"; }
    Super+Ctrl+Shift+R repeat=false { spawn "tack" "record" "region" "--audio" "system"; }
}
```

## Configuration (`~/.config/tack/config.toml`)

All fields are optional and default to sensible values:

```toml
save_dir = "~/Pictures/Screenshots"
filename_format = "Screenshot-%Y-%m-%d-%H-%M-%S.png"
capture_backend = "auto"   # auto | grim | niri
all_recent_clip_count = 15
thumb_size = 320
cache_max_mb = 200
rofi_default_limit = 50
copy_closes_gui = true
delete_to_trash = true
sound = "builtin"          # builtin | soft | none | /path/to/audio
notify = true
freeze_region = true
overlay_mode = true
dedup_all = true
ocr_lang = "eng+vie"
editor_cmd = "swappy"
record_dir = "~/Videos"
record_filename_format = "Recording-%Y-%m-%d-%H-%M-%S.mp4"
record_fps = 0             # 0 = damage-driven VFR (recommended), or fixed FPS (e.g. 60)
record_hud = "auto"        # auto (pill only if Waybar isn't running) | always | never
record_audio = "none"      # none | system | mic | both
record_codec = "auto"      # auto | vaapi | libx264
record_copy_to_clipboard = true
video_player = "mpv"
gif_fps = 15
gif_max_width = 960
```
