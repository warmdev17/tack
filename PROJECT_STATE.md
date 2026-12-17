# PROJECT_STATE — `tack`

- **Updated:** 2026-12-17T23:08:00+07:00
- **Branch / Commit:** `main` (pending commit of notifications + desktop entry)
- **Objective:** Native-Rust Wayland screenshot capture CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, `rofi` thumbnail picker, built-in/custom capture sound, desktop notifications, and XDG application shortcut.

## Status
- **Done:**
  - Core `tack` binary (`cli`, `config`, `model`, `sources`, `cache`, `clipboard`, `capture`, `actions`, `rofi`, `vim`, `gui`).
  - Built-in synthesized WAV capture sounds (`builtin`, `soft`, `none`) + local sound discovery + GUI `SoundPicker` (`S`) & `tack sound` CLI.
  - Desktop notifications via `notify-send` (`-a tack -t 4000`) with saved/temp PNG thumbnail preview (`notify-preview.png` for clipboard-only shots), configurable `notify = true` + `--no-notify`.
  - Updated `/home/warmdev/.config/swaync/config.json` (removed redundant `screenshot` sound rule and excluded `tack` from `default-sound`) and reloaded SwayNC (`swaync-client --reload-config`).
  - Added XDG application entry & Catppuccin Mocha SVG icon (`assets/dev.tack.app.desktop`, `assets/dev.tack.app.svg`) installed to `~/.local/share/applications/` and `~/.local/share/icons/hicolor/scalable/apps/`.
  - Updated `/home/warmdev/.cargo/bin/tack` via `cargo install --path /home/warmdev/Workspace/tack`.
  - Updated `/home/warmdev/.config/niri/config.kdl` (`dev.tack.app` window-rule + capture/GUI/rofi keybinds).
- **In Progress:** None.
- **Next:** Optional interactive desktop session check (`Print`, `Super+Shift+G`, `Super+Shift+V`, `Alt+Space` -> `tack`).

## Key Decisions
- **Notifications:** `grim` captures emit `notify-send -a tack` directly with thumbnail icon; `niri` window captures still rely on `niri`'s built-in notification (`sent_native_notification = true`) so they don't double-notify.
- **SwayNC rules:** Removed SwayNC's `screenshot` script rule and excluded `app-name = tack` from `default-sound` so `tack` owns capture sound cleanly without double-playing `noti.wav` or `screenshot.wav`.

## Blockers
- None.

## Checks
- `cargo test`: 47 lib unit tests + 3 integration tests passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings`: passed with 0 warnings.
- `cargo install --path /home/warmdev/Workspace/tack`: replaced `/home/warmdev/.cargo/bin/tack`.
- `python3 -m json.tool ~/.config/swaync/config.json` & `swaync-client --reload-config`: exited 0.
- `desktop-file-validate ~/.local/share/applications/dev.tack.app.desktop` & `update-desktop-database ~/.local/share/applications`: passed.
- **Unrun interactively:** Live SwayNC popup banner rendering, speaker audio, and `rofi -show drun` selection were not triggered interactively in this turn.
