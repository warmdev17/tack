# PROJECT_STATE — `tack`

- **Updated:** 2026-12-17T23:37:31+07:00
- **Branch / Commit:** `main` (updating button/pill solid fill styles in `src/gui/theme.rs`)
- **Objective:** Native-Rust Wayland screenshot capture CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, `rofi` thumbnail picker, built-in/custom capture sound, desktop notifications, and XDG application shortcut.

## Status
- **Done:**
  - Core `tack` binary (`cli`, `config`, `model`, `sources`, `cache`, `clipboard`, `capture`, `actions`, `rofi`, `vim`, `gui`).
  - Built-in synthesized WAV capture sounds (`builtin`, `soft`, `none`) + local sound discovery + GUI `SoundPicker` (`S`) & `tack sound` CLI.
  - Desktop notifications via `notify-send` (`-a tack -t 4000`) with saved/temp PNG thumbnail preview (`notify-preview.png` for clipboard-only shots), configurable `notify = true` + `--no-notify`.
  - Updated `~/.config/swaync/config.json` (removed redundant `screenshot` sound rule and excluded `tack` from `default-sound`) and reloaded SwayNC (`swaync-client --reload-config`).
  - Added XDG application entry & Catppuccin Mocha SVG icon (`assets/dev.tack.app.desktop`, `assets/dev.tack.app.svg`) installed to `~/.local/share/applications/` and `~/.local/share/icons/hicolor/scalable/apps/`.
  - Optimized GUI startup (~1500 ms -> ~370–415 ms to window map on `niri`):
    - Removed `GtkApplication::application_id` D-Bus registration delay while preserving Wayland `app_id = dev.tack.app` via `glib::set_prgname`.
    - Replaced `gtk::SearchEntry` with `gtk::Entry` and removed `window.set_icon_name` to eliminate synchronous ~600 ms `Papirus-Dark` icon-theme scanning on startup.
    - Moved source scanning (`scan_saved_dir` + `load_clipboard_items` in parallel) and PNG thumbnail decoding (`ThumbRgba` -> `gdk::MemoryTexture` with anchor priority) completely off the GTK main thread, plus staged initial `GridView` splice (30 items first, tail after 60 ms).
  - Updated `src/gui/theme.rs` to replace outlined translucent buttons/badges/search input with borderless (`border: none; outline: none`) solid Catppuccin Mocha filled controls (`button.mocha-btn*`, `button.source-tab`, `entry.search-input`, `.badge-saved`, `.badge-clip`, `.sound-active-pill`, `.thumb-card`) and raised CSS provider priority to `STYLE_PROVIDER_PRIORITY_USER + 1` so `~/.config/gtk-4.0/gtk.css` does not override them.
  - Updated `~/.cargo/bin/tack` via `cargo install --path .` and pushed to `https://github.com/warmdev17/tack`.
- **In Progress:** None.
- **Next:** Optional interactive desktop check.

## Key Decisions
- **Wayland `app_id` without D-Bus stall:** `glib::set_prgname(Some("dev.tack.app"))` + `application_id = None` avoids ~660 ms D-Bus startup overhead while keeping `niri` window-rules working.
- **No startup icon-theme lookups:** `gtk::Entry` + Nerd Font glyph avoids synchronous `GtkIconTheme` scans over `Papirus-Dark`.
- **CSS priority above user GTK4 theme:** `gtk::STYLE_PROVIDER_PRIORITY_USER + 1` ensures `tack`'s borderless solid-fill Catppuccin Mocha controls render consistently despite `~/.config/gtk-4.0/gtk.css`.

## Blockers
- None.

## Checks
- `cargo test`: 49 lib unit tests + 3 integration tests passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings`: passed with 0 warnings.
- `cargo install --path .`: replaced `~/.cargo/bin/tack`.
- Live `tack gui` CSS check on `niri`: `win_id=108 rc=0 stderr_len=0` (clean load, 0 CSS warnings).
