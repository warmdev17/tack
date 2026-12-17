# PROJECT_STATE — `tack`

- **Updated:** 2026-12-17T20:45:00+07:00
- **Branch / Commit:** `main` @ `7d539d7`
- **Objective:** Native-Rust Wayland screenshot capture CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, and `rofi` thumbnail picker.

## Status
- **Done:**
  - Design spec ([2026-12-17-tack-design.md](docs/superpowers/specs/2026-12-17-tack-design.md)) and implementation plan ([2026-12-17-tack-implementation.md](docs/superpowers/plans/2026-12-17-tack-implementation.md)).
  - CLI + TOML config (`src/cli.rs`, `src/config.rs`).
  - Domain model & sources (`src/model.rs`, `src/sources/`): metadata-only `~/Pictures/Screenshots` scan, byte-safe `cliphist list`/`decode`/`delete` (with `<id>\t\n` stdin format), `wl-paste` fallback, top-15 `CLIP` -> `SAVED` -> older `CLIP` merge.
  - Lazy thumbnail/export cache & detached `wl-copy` (`src/cache.rs`, `src/clipboard.rs`).
  - Capture backends (`src/capture.rs`), actions (`src/actions.rs`), `rofi` formatter/picker (`src/rofi.rs`).
  - Pure-Rust Vim FSM (`src/vim.rs`) and GTK4 Catppuccin Mocha GUI (`src/gui/`).
  - CLI entrypoint & integration tests (`src/main.rs`, `tests/cli_integration.rs`).
  - Optimized release binary built at `target/release/tack`.
- **In Progress:** None.
- **Next:** Optional `cargo install --path .` if user wants `tack` on `$PATH` + interactive GUI/rofi/capture check on desktop session.

## Key Decisions
- **Toolkit:** `gtk4` 0.11.5 (`v4_16`) against system GTK 4.24.2.
- **Default Capture:** `grim` + `slurp` for `region`/`screen`, `niri msg action screenshot-window` for focused window on `niri`, optional `--backend niri`.
- **`cliphist` stdin contract:** `cliphist decode`/`delete` require `<id>\t\n` on stdin (plain `<id>\n` fails `strconv.Atoi` in host `cliphist`).

## Blockers
- None.

## Checks
- `cargo test` (`7d539d7`): 37 unit tests + 2 integration tests passed, 0 failed.
- `cargo clippy --all-targets -- -D warnings` (`7d539d7`): passed with 0 warnings.
- `cargo build --release` (`7d539d7`): succeeded.
- Live non-destructive smoke tests (`target/release/tack` @ `7d539d7`):
  - `tack list --limit 5 --format tsv`: passed.
  - `tack list --source saved --limit 5 --format json`: passed.
  - `tack list --limit 5 --format rofi`: passed, generated cached PNG thumbnails under `~/.cache/tack/thumbs/`.
  - `tack list --limit 20 --format rofi`: cold 0.255s, warm 0.085s (20 lines); `tack cache status`: 20 thumbnails, 780 KiB.
- **Unrun interactively:** Live `tack gui` window, `tack rofi` interactive menu, and `tack capture` (`slurp` / `niri` screenshot) were not invoked interactively in this headless turn.
