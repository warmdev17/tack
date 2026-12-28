# PROJECT_STATE — `tack`

- **Updated:** 2026-12-28T09:37:49+07:00
- **Branch / Commit:** `main` (Wayland screen & region recording with VAAPI/libx264, GIF pipeline, floating `tack-rec` HUD, Waybar module, and `[5] Videos` GUI tab)
- **Objective:** Native-Rust Wayland screenshot & screen recording CLI, GTK4 Catppuccin Mocha + JetBrains Mono + Vim-mode visual history gallery/viewer, `rofi` thumbnail picker, built-in/custom capture sound, desktop notifications, and XDG application shortcut.

## Status
- **Done:**
  - Core `tack` binary (`cli`, `config`, `model`, `sources`, `cache`, `clipboard`, `capture`, `actions`, `rofi`, `vim`, `gui`, `freeze`, `daemon`, `ocr`, `favorites`, `record`).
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
  - Added **Wayland screen & region recording**:
    - `src/record.rs`: `wf-recorder` lifecycle (`$XDG_RUNTIME_DIR/tack-recording.json`), even-dimension region normalization, AMD VA-API H.264 DMA-BUF capture (`h264_vaapi`) with `--no-dmabuf` & `libx264` fallback, audio modes (`none` / `system` / `mic` / `both` with automatic `pactl` null-sink + loopback cleanup), palette-optimized `ffmpeg` GIF recording & `to-gif` conversion, `ffmpeg` thumbnail extraction, and Waybar JSON status output.
    - `src/clipboard.rs`: RFC 3986 percent-encoded `file://` URI copy (`text/uri-list`) on recording stop so recordings paste straight into Zalo/Discord.
    - `src/sources/videos.rs`, `src/model.rs`, `src/cache.rs`, `src/actions.rs`, `src/capture.rs`: `ItemSource::Video`, `SourceFilter::Videos` (`[5] Videos`), `mpv` playback (`Enter`/`Play`), GIF export (`x`/`GIF [x]`), Trash/delete, favorites compatibility, and clickable video notifications (**Play in mpv**, **Open in tack**, **Convert to GIF**).
    - `src/gui/rec_hud.rs`, `src/gui/layer_shell.rs`, `src/gui/widgets.rs`, `src/gui/theme.rs`, `src/gui/gallery.rs`, `src/gui/mod.rs`: non-focus-stealing `tack-rec` overlay HUD (excluded from capture via `niri` `block-out-from "screen-capture"`), Vim bindings `5` (`Videos`), `R` (`Record/Stop region`), `x` (`Export GIF`), `● Rec [R]`/`■ Stop [R]` top-bar button, and daemon `RecHudShow`/`RecHudHide` commands.
    - Configured `~/.config/niri/config.kdl` (`layer-rule` for `^tack-rec$` with `block-out-from "screen-capture"`, keybinds `Super+Shift+R`, `Super+Ctrl+R`, `Super+Alt+R`, `Super+Ctrl+Shift+R`), `~/.config/niri/waybar.jsonc` & `~/.config/niri/waybar.css` (`custom/tack-rec`), `README.md`, and `packaging/arch/PKGBUILD`.
  - Installed `/home/warmdev/.cargo/bin/tack` via `cargo install --path .`, restarted live `tack daemon`, and reloaded `waybar` under `niri`.
- **In Progress:** None.
- **Next:** Optional interactive desktop check of region recording (`Super+Shift+R`), region GIF (`Super+Alt+R`), audio (`Super+Ctrl+Shift+R`), and `[5] Videos` playback.

## Key Decisions
- **Direct `gtk4-layer-shell` FFI (`src/gui/layer_shell.rs`):** Zero extra crates, `libgtk4-layer-shell.so.0` linked first before `libgtk-4.so.1` in `DT_NEEDED`.
- **Daemon hide/show over `tack.sock`:** Pre-warms GTK4 + history silently; `niri msg action spawn -- tack daemon` keeps daemon alive cleanly in the session.
- **Detached `notify-dispatch`:** Avoids blocking `tack capture` on `notify-send -A` (`--wait`).
- **Lazy `blake3` dedup on recent windows:** Only hashes size-compatible candidates among newest 30 saved / 25 clip items so scanning 1,200+ items stays fast.
- **Audio `both` via temporary PipeWire/PulseAudio null-sink:** `module-null-sink sink_name=tack_rec_mix` + two `module-loopback` modules, unloaded on stop or stale PID cleanup.
- **VA-API DMA-BUF first with clean fallback:** Prefers `h264_vaapi` (`renderD128`, verified working on AMD Renoir), falls back to `--no-dmabuf` then `libx264`.
- **`SourceFilter::All` excludes videos:** Keeps `[1] All`, `tack list`, and `tack rofi` focused on images while `[5] Videos` and `[4] ★` manage recordings and GIFs.

## Blockers
- None.

## Checks
- `niri validate -c ~/.config/niri/config.kdl`: `config is valid`.
- `python3 -c 'import json; json.load(open("/home/warmdev/.config/niri/waybar.jsonc"))'`: `waybar.jsonc valid`.
- `cargo test`: 75 lib unit tests + 3 integration tests passed, 0 failed (1 live freeze test ignored).
- `cargo clippy --all-targets -- -D warnings`: passed with 0 warnings.
- `cargo install --path .`: replaced `/home/warmdev/.cargo/bin/tack`.
- Live `niri` recording verification:
  - `wf-recorder`: enabled zero-copy DMA-BUF VA-API on `/dev/dri/renderD128` (`h264_vaapi`, `1920x1080`, `60fps`).
  - `tack record status --waybar`: emitted valid JSON with `"class":"recording"` / `"class":"idle"`.
  - `niri msg layers`: confirmed `Namespace: "tack-rec"`, `Keyboard interactivity: none`, `Overlay layer`.
  - `block-out-from "screen-capture"` pixel check: `top_right_pure_black=0/1125 (0.0%)` (omitted cleanly, no black box).
  - `ffprobe` MP4: `codec_name=h264`, `1920x1080`, `pix_fmt=yuvj420p`, `duration=2.816667`, `size=382825`.
  - `wl-paste --type text/uri-list`: `file:///tmp/tack-live-test.mp4`.
  - `tack record to-gif`: `codec_name=gif`, `960x540`, `duration=2.800000`, `size=611333`.
  - `tack list --source videos --thumbs`: listed all 4 existing MP4s in `~/Videos` and generated cached PNG thumbnails via `ffmpeg`.
  - Daemon & Waybar: `tack daemon status` -> `running (/run/user/1000/tack.sock)`, `tack daemon show/hide` clean, `waybar` running (PID `1304620`).
