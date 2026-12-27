# PROJECT_STATE — `tack`

- **Updated:** 2026-12-27T23:01:36+07:00
- **Branch / Commit:** `main` (full 9-feature upgrade: daemon toggle, OCR, dedup, sticky pins, swappy edit, marks, favorites, delay timer, clickable notifications, README & Arch PKGBUILD)
- **Objective:** Native-Rust Wayland screenshot capture CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, `rofi` thumbnail picker, built-in/custom capture sound, desktop notifications, and XDG application shortcut.

## Status
- **Done:**
  - Core `tack` binary (`cli`, `config`, `model`, `sources`, `cache`, `clipboard`, `capture`, `actions`, `rofi`, `vim`, `gui`, `freeze`, `daemon`, `ocr`, `favorites`).
  - Built-in synthesized WAV capture sounds (`builtin`, `soft`, `none`) + local sound discovery + GUI `SoundPicker` (`S`) & `tack sound` CLI.
  - Desktop notifications via detached `tack notify-dispatch` + `notify-send -a tack -t 4000` with saved/temp PNG thumbnail preview and clickable actions (**Open in tack**, **Edit in swappy**, **Pin on screen**), configurable `notify = true` + `--no-notify`.
  - Updated `~/.config/swaync/config.json` (removed redundant `screenshot` sound rule and excluded `tack` from `default-sound`) and reloaded SwayNC (`swaync-client --reload-config`).
  - Added XDG application entry & Catppuccin Mocha SVG icon (`assets/dev.tack.app.desktop`, `assets/dev.tack.app.svg`) installed to `~/.local/share/applications/` and `~/.local/share/icons/hicolor/scalable/apps/`.
  - Optimized GUI startup & tab/search responsiveness (~1500 ms -> ~370–415 ms cold; instant-toggle daemon remap ~99 ms polled via `niri msg layers`, zero tab-switch stall).
  - Updated `src/gui/theme.rs` for borderless solid Catppuccin Mocha controls at `STYLE_PROVIDER_PRIORITY_USER + 1` with `transition: none; animation: none;`, plus `.badge-both`, `.badge-star`, `.badge-mark`, `.thumb-marked`, and `.tack-pin-frame`.
  - Enabled `copy_closes_gui = true` by default in `src/config.rs` & `~/.config/tack/config.toml`; both image copy (`y`) and path copy (`Y`) close/hide `tack`.
  - Added native Wayland screen freeze for region capture (`src/freeze.rs`): `zwlr_screencopy_manager_v1` + passive `Layer::Overlay` (`"tack-freeze"`) + direct in-memory crop (~28–32 ms), opt-out via `--no-freeze`.
  - Added `rofi`-style pinned Wayland overlay mode (`src/gui/layer_shell.rs`, `libgtk4-layer-shell.so.0` FFI): `Layer::Overlay`, `KeyboardMode::Exclusive`, rounded `.tack-shell`, opt-out via `tack gui --window`.
  - Added full 9-feature upgrade suite:
    1. **Background daemon & instant toggle** (`src/daemon.rs`, `tack daemon [run|toggle|show|hide|status|quit]`, `$XDG_RUNTIME_DIR/tack.sock`, auto-routing from `tack gui` and `spawn-at-startup "tack" "daemon"` in `niri`).
    2. **OCR (`tesseract`)** (`src/ocr.rs`, `tack capture ocr`, `tack ocr <target>`, `o` / `OCR [o]` in GUI, default `eng+vie` with `eng` fallback).
    3. **Smart dedup in `[1] All`** (`src/model.rs`, `src/sources/mod.rs`, `blake3` hash on size-compatible recent pairs, `SAVED · CLIP` badge, `Config.dedup_all = true`).
    4. **Sticky Pin overlay (Snipaste-style)** (`src/gui/pin.rs`, `tack capture pin`, `tack pin <target>`, `p` / `Pin [p]` in GUI, `Layer::Overlay` `"tack-pin"`, `KeyboardMode::OnDemand`, drag-to-move, scroll zoom, Shift+scroll opacity, right/middle/double-click/`Esc`/`q` close, `y`/`Ctrl-c` copy).
    5. **External annotate (`swappy`)** (`src/actions.rs`, `e` / `Edit [e]` in GUI, `Config.editor_cmd = "swappy"`).
    6. **Multi-select marks & persistent favorites** (`src/favorites.rs`, `m`/`v`/`M` batch delete/save/copy-path, `*`/`f` favorite star persisted in `~/.local/share/tack/favorites.json`, `[4] ★` tab).
    7. **Capture delay timer** (`--delay <secs>` on `tack capture`).
    8. **Clickable notification actions** (detached `tack notify-dispatch` -> Open / Edit in swappy / Pin on screen).
    9. **Docs & packaging** (`README.md`, `packaging/arch/PKGBUILD`), plus `~/.config/niri/config.kdl` (`spawn-at-startup "tack" "daemon"`, `layer-rule` for `^tack-pin$`, keybinds `Super+Shift+O` OCR & `Super+Shift+P` Pin).
  - Installed `/home/warmdev/.cargo/bin/tack` via `cargo install --path .` and started live `tack daemon` under `niri`.
- **In Progress:** None.
- **Next:** Optional interactive desktop check of OCR/Pin hotkeys (`Super+Shift+O`, `Super+Shift+P`) and `Super+Shift+G` daemon toggle.

## Key Decisions
- **Direct `gtk4-layer-shell` FFI (`src/gui/layer_shell.rs`):** Zero extra crates, `libgtk4-layer-shell.so.0` linked first before `libgtk-4.so.1` in `DT_NEEDED`.
- **Daemon hide/show over `tack.sock`:** Pre-warms GTK4 + history silently; `niri msg action spawn -- tack daemon` keeps daemon alive cleanly in the session.
- **Detached `notify-dispatch`:** Avoids blocking `tack capture` on `notify-send -A` (`--wait`).
- **Lazy `blake3` dedup on recent windows:** Only hashes size-compatible candidates among newest 30 saved / 25 clip items so scanning 1,200+ items stays fast.

## Blockers
- None.

## Checks
- `niri validate -c ~/.config/niri/config.kdl`: `config is valid`.
- `cargo test`: 65 lib unit tests + 3 integration tests passed, 0 failed (1 live freeze test ignored).
- `cargo clippy --all-targets -- -D warnings`: passed with 0 warnings.
- `cargo install --path .`: replaced `~/.cargo/bin/tack`.
- Live `niri` daemon/toggle/pin/OCR verification: `SHOW1: 349.5 ms (wm_matches=0, exclusive=True)`, `HIDE: 107.6 ms`, `SHOW2 (remap): 98.8 ms (exclusive=True)`, `PIN: mapped=True (on_demand=True, Namespace="tack-pin")`, `OCR: rc=0`, clean quit + fresh `tack daemon` running (`running (/run/user/1000/tack.sock)`). Note: harmless `at-spi` accessibility bus notice in sandboxed stderr, 0 GTK/layer-shell/CSS warnings.
