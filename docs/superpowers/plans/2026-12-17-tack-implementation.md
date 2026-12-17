# `tack` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `tack`, a single-binary native Rust Wayland screenshot capture tool, visual desktop gallery/viewer (GTK4, Catppuccin Mocha, JetBrains Mono, Vim mode), and `rofi` thumbnail-enabled picker over saved screenshots and `cliphist` history.

**Architecture:** One Rust crate (`tack`, edition 2024) separating pure, headless-testable domain modules (`cli`, `config`, `model`, `sources`, `cache`, `clipboard`, `capture`, `rofi`, `actions`, `vim`) from a `gtk4-rs` UI layer (`gui::*`) driven by a `CAPTURE`-phase `EventControllerKey` + bounded async worker pool (`async-channel`) + virtualized `gtk::GridView` (`gio::ListStore` + `gtk::StringObject`).

**Tech Stack:** Rust 1.100 (`edition = "2024"`), `gtk4` 0.11 (`v4_16` against system GTK 4.24.2), `async-channel` 2, `clap` 4, `image` 0.25, `serde`/`serde_json`/`toml`, `chrono`, `dirs`, `trash`, `blake3`, `anyhow`, `lru`, `tempfile` (dev).

**Spec:** `docs/superpowers/specs/2026-12-17-tack-design.md`

See execution tasks 0–12 in conversation plan; tracked live in `PROJECT_STATE.md`.
