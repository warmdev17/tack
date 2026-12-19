# PROJECT_STATE — `tack`

- **Updated:** 2026-12-19T23:16:00+07:00
- **Branch / Commit:** `main` (native Wayland screen freeze for region capture in `src/freeze.rs`, enabled by default)
- **Objective:** Native-Rust Wayland screenshot capture CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, `rofi` thumbnail picker, built-in/custom capture sound, desktop notifications, and XDG application shortcut.

## Status
- **Done:**
  - Core `tack` binary (`cli`, `config`, `model`, `sources`, `cache`, `clipboard`, `capture`, `actions`, `rofi`, `vim`, `gui`, `freeze`).
  - Built-in synthesized WAV capture sounds (`builtin`, `soft`, `none`) + local sound discovery + GUI `SoundPicker` (`S`) & `tack sound` CLI.
  - Desktop notifications via `notify-send` (`-a tack -t 4000`) with saved/temp PNG thumbnail preview (`notify-preview.png` for clipboard-only shots), configurable `notify = true` + `--no-notify`.
  - Updated `~/.config/swaync/config.json` (removed redundant `screenshot` sound rule and excluded `tack` from `default-sound`) and reloaded SwayNC (`swaync-client --reload-config`).
  - Added XDG application entry & Catppuccin Mocha SVG icon (`assets/dev.tack.app.desktop`, `assets/dev.tack.app.svg`) installed to `~/.local/share/applications/` and `~/.local/share/icons/hicolor/scalable/apps/`.
  - Optimized GUI startup & tab/search responsiveness (~1500 ms -> ~370–415 ms to window map on `niri`, zero tab-switch stall):
    - Removed `GtkApplication::application_id` D-Bus registration delay while preserving Wayland `app_id = dev.tack.app` via `glib::set_prgname`.
    - Replaced `gtk::SearchEntry` with `gtk::Entry` and removed `window.set_icon_name` to eliminate synchronous ~600 ms `Papirus-Dark` icon-theme scanning on startup.
    - Moved source scanning (`scan_saved_dir` + `load_clipboard_items` in parallel) and PNG thumbnail decoding (`ThumbRgba` -> `gdk::MemoryTexture` with anchor priority) completely off the GTK main thread.
    - Replaced two-stage full-list `GridView` splicing with index-slot reuse (`"0".."N-1"`) and lazy scroll/Vim pagination (`INITIAL_PAGE = 40`, `PAGE_STEP = 40`), eliminating the ~400–500 ms widget teardown/rebuild freeze on tab switches (`1`/`2`/`3`) and search typing.
  - Updated `src/gui/theme.rs` for borderless (`border: none; outline: none`) solid Catppuccin Mocha filled controls (`button.mocha-btn*`, `button.source-tab`, `entry.search-input`, `.badge-saved`, `.badge-clip`, `.sound-active-pill`, `.thumb-card`) at `STYLE_PROVIDER_PRIORITY_USER + 1`, with `transition: none; animation: none;` on buttons/tabs/cards so state switches (`1`/`2`/`3`, `Save [s]`) never get stuck mid-fade in dull grey, plus a crisp `box-shadow: inset 0 0 0 1px #89b4fa` focus ring on search input.
  - Enabled `copy_closes_gui = true` by default in `src/config.rs` & `~/.config/tack/config.toml`, and updated `yank_selected_path` in `src/gui/mod.rs` to respect `copy_closes_gui` just like `yank_selected_image`.
  - Added native Wayland screen freeze for region capture (`src/freeze.rs`): captures every `wl_output` via `zwlr_screencopy_manager_v1` into `/dev/shm` `wl_shm` buffers (~28–32 ms), maps a passive `Layer::Overlay` surface (`"tack-freeze"`, empty input region, `KeyboardInteractivity::None`) per output under `slurp`, crops directly from the frozen in-memory buffer (handling XRGB/ARGB/XBGR/ABGR/RGB/BGR/10-bit, `YInvert`, transforms, fractional scaling, and multi-monitor spanning), unfreezes immediately before fast PNG encoding, and falls back gracefully to live `slurp`+`grim` if unsupported. Enabled by default via `Config.freeze_region = true`, opt-out via `--no-freeze`.
  - Updated `~/.cargo/bin/tack` via `cargo install --path .` and pushed to `https://github.com/warmdev17/tack`.
- **In Progress:** None.
- **Next:** Optional interactive desktop check.

## Key Decisions
- **Wayland `app_id` without D-Bus stall:** `glib::set_prgname(Some("dev.tack.app"))` + `application_id = None` avoids ~660 ms D-Bus startup overhead while keeping `niri` window-rules working.
- **No startup icon-theme lookups:** `gtk::Entry` + Nerd Font glyph avoids synchronous `GtkIconTheme` scans over `Papirus-Dark`.
- **CSS priority & instant transitions:** `gtk::STYLE_PROVIDER_PRIORITY_USER + 1` plus `transition: none; animation: none;` overrides `~/.config/gtk-4.0/gtk.css` button transitions/ripples so tab & enable/disable state switches stay crisp.
- **Index-slot reuse + lazy pagination in `GridView`:** Keeping numeric slots `"0"..loaded` in `gio::ListStore` and rebinding visible cards in place eliminates full-grid widget churn during tab switching and live search.
- **Native Wayland freeze (`src/freeze.rs`):** Using `zwlr_screencopy_manager_v1` + passive `Layer::Overlay` (`"tack-freeze"`) + direct in-memory crop avoids external `wayfreeze` dependency, avoids a second `grim` capture after selection, and unfreezes immediately before PNG encoding. Verified visually on `niri` (`slurp` magenta overlay renders on top, cropped buffer is clean).

## Blockers
- None.

## Checks
- `cargo test`: 55 lib unit tests + 3 integration tests passed, 0 failed (1 live test ignored).
- `cargo test live_wayland_freeze -- --ignored --nocapture`: passed (`FreezeSession::start elapsed: 32.46 ms`, live composited center pixel with `slurp #ff00ffff` = `[255, 0, 255]`, clean cropped center pixel = `[30, 30, 46, 255]`, `tack-freeze` removed after unfreeze).
- `cargo clippy --all-targets -- -D warnings`: passed with 0 warnings.
- `cargo install --path .`: replaced `~/.cargo/bin/tack`.
