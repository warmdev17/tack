# PROJECT_STATE — `tack`

- **Updated:** 2026-12-17T20:33:00+07:00
- **Branch / Commit:** `main` (uncommitted initial scaffold)
- **Objective:** Build `tack`, a native Rust Wayland screenshot capture CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, and `rofi` thumbnail picker.

## Status
- **Done:** Design spec approved (`grim` + `slurp` default capture, `gtk4-rs`, Catppuccin Mocha, JetBrains Mono, Vim mode, non-dedup `All` ordering with recent clip top-15).
- **In Progress:** Task 0 — Repo init, Cargo scaffold, `cargo check`.
- **Next:** Task 1 (CLI & Config) through Task 12 (Verification & Release build).

## Key Decisions
- **Toolkit:** `gtk4-rs` 0.11 (`v4_16`) against system GTK 4.24.2.
- **Default Capture:** `grim` + `slurp` for `region`/`screen` (synchronous `Esc` cancel, `--clipboard-only`/`--save-only`), `niri msg action screenshot-window` for focused window on `niri`, optional `--backend niri`.
- **`All` Ordering:** Top `all_recent_clip_count` (15) `CLIP` items -> `SAVED` sorted newest-first -> remaining `CLIP` items.
- **Export Paths:** `Y` / `tack rofi --action path` on `clip:<id>` materializes lazily to `~/.cache/tack/exports/clip_<id>.png`.

## Blockers
- None.

## Checks
- Pending initial `cargo check`.
