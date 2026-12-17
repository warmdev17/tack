# PROJECT_STATE — `tack`

- **Updated:** 2026-12-17T22:14:00+07:00
- **Branch / Commit:** `main` @ `f258e9a` (plus this `PROJECT_STATE.md` update)
- **Objective:** Native-Rust Wayland screenshot capture CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, `rofi` thumbnail picker, and built-in/custom capture sound selection integrated with `niri`.

## Status
- **Done:**
  - Core `tack` binary (CLI, `grim`/`slurp`/`niri` capture, `cliphist` + saved gallery, lazy thumbnail cache, `rofi` picker, Vim mode GTK4 GUI).
  - Built-in synthesized WAV capture sounds (`builtin` camera shutter, `soft` pop, `none` muted) + local sound discovery (`~/Music/notfication`, `~/Music/sound`, `$XDG_DATA_HOME/tack/sounds`, `/usr/share/sounds/freedesktop/stereo`) + `PreviewPlayer` (`src/sound.rs`).
  - Config persistence (`Config::save` with `sound` field), CLI `tack sound [status|list|set|pick|test|off]` & `tack capture --sound|--no-sound`.
  - Vim `SoundPicker` mode (`S` key -> `j/k/p/Space/f/Enter/Esc`) + GTK4 `SoundOverlay` + `FileDialog` audio file browser (`src/vim.rs`, `src/gui/`).
  - Installed updated binary to `/home/warmdev/.cargo/bin/tack`.
  - Created `/home/warmdev/.config/tack/config.toml` pointing `sound = "~/Music/notfication/screenshot.wav"`.
  - Updated `/home/warmdev/.config/niri/config.kdl` with `dev.tack.app` floating window-rule and `tack` capture/GUI/rofi keybinds.
- **In Progress:** None.
- **Next:** Optional interactive check on live desktop session (`Print`, `Super+Shift+G`, `Super+Shift+V`, `S` in GUI).

## Key Decisions
- **Default sound on this machine:** Kept `~/Music/notfication/screenshot.wav` in `~/.config/tack/config.toml` (discovered from `~/.config/swaync/scripts/screenshot.sh`), while code default remains `"builtin"` when unconfigured.
- **Built-in sound synthesis:** Pure-Rust 44.1 kHz 16-bit mono PCM WAV generation cached atomically to `~/.cache/tack/sounds/` (zero extra audio crate dependencies).
- **`niri` integration:** Preserved bradar's existing screenshot key combos, routed them to `tack capture ...`, and added `Super+Shift+G` (`tack gui`) and `Super+Shift+V` (`tack rofi`).

## Blockers
- None.

## Checks
- `cargo test` (`f258e9a`): 46 lib unit tests + 3 integration tests passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings` (`f258e9a`): passed with 0 warnings.
- `cargo install --path /home/warmdev/Workspace/tack` (`f258e9a`): installed `/home/warmdev/.cargo/bin/tack`.
- `niri validate`: passed (`INFO niri: config is valid`) on `/home/warmdev/.config/niri/config.kdl`.
- `tack sound status` & `tack sound list`: verified active `~/Music/notfication/screenshot.wav` and discovered presets/local audio files.
- **Unrun interactively:** Live `tack gui` (`S` modal), `tack rofi`, `tack capture`, and actual speaker audio playback (`pw-play` / `play`) were not triggered interactively in this turn.
