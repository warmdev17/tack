use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::actions::{self, ResolvedTarget};
use crate::cache::CacheManager;
use crate::cli::{BackendChoice, CaptureArgs, CaptureMode, NotifyDispatchArgs, SourceFilter};
use crate::clipboard;
use crate::config::Config;
use crate::daemon::{self, DaemonCommand};
use crate::ocr;
use crate::sound::{self, SoundSpec};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ResolvedBackend {
    Grim,
    Niri,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureResult {
    pub saved_path: Option<PathBuf>,
    pub copied_to_clipboard: bool,
    pub sent_native_notification: bool,
    pub ocr_text: Option<String>,
    pub pin_target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureOutcome {
    Captured(CaptureResult),
    Cancelled,
}

pub fn slurp_args() -> Vec<&'static str> {
    vec![
        "-d",
        "-b",
        "#11111b80",
        "-c",
        "#cba6f7ff",
        "-s",
        "#cba6f722",
        "-w",
        "2",
        "-F",
        "JetBrainsMono Nerd Font",
    ]
}

pub fn resolve_backend(choice: BackendChoice) -> ResolvedBackend {
    match choice {
        BackendChoice::Auto | BackendChoice::Grim => ResolvedBackend::Grim,
        BackendChoice::Niri => ResolvedBackend::Niri,
    }
}

pub fn is_niri_session() -> bool {
    std::env::var_os("NIRI_SOCKET").is_some()
        || std::env::var("XDG_CURRENT_DESKTOP")
            .map(|v| v.to_ascii_lowercase().contains("niri"))
            .unwrap_or(false)
}

pub fn parse_niri_focused_output(json_str: &str) -> Option<String> {
    let val: Value = serde_json::from_str(json_str).ok()?;
    val.get("name")?.as_str().map(str::to_string)
}

pub fn parse_hyprland_window_geometry(json_str: &str) -> Option<String> {
    let val: Value = serde_json::from_str(json_str).ok()?;
    let at = val.get("at")?.as_array()?;
    let size = val.get("size")?.as_array()?;
    if at.len() < 2 || size.len() < 2 {
        return None;
    }
    let x = at[0].as_i64()?;
    let y = at[1].as_i64()?;
    let w = size[0].as_i64()?;
    let h = size[1].as_i64()?;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(format!("{x},{y} {w}x{h}"))
}

pub fn parse_sway_focused_window_geometry(json_str: &str) -> Option<String> {
    let val: Value = serde_json::from_str(json_str).ok()?;
    find_focused_rect(&val)
}

fn find_focused_rect(node: &Value) -> Option<String> {
    if node.get("focused").and_then(Value::as_bool) == Some(true)
        && let Some(rect) = node.get("rect")
    {
        let x = rect.get("x").and_then(Value::as_i64)?;
        let y = rect.get("y").and_then(Value::as_i64)?;
        let w = rect.get("width").and_then(Value::as_i64)?;
        let h = rect.get("height").and_then(Value::as_i64)?;
        if w > 0 && h > 0 {
            return Some(format!("{x},{y} {w}x{h}"));
        }
    }
    for key in ["nodes", "floating_nodes"] {
        if let Some(arr) = node.get(key).and_then(Value::as_array) {
            for child in arr {
                if let Some(found) = find_focused_rect(child) {
                    return Some(found);
                }
            }
        }
    }
    None
}

pub fn detect_focused_output() -> Option<String> {
    if let Ok(out) = Command::new("niri")
        .args(["msg", "-j", "focused-output"])
        .output()
        && out.status.success()
        && let Some(name) = parse_niri_focused_output(&String::from_utf8_lossy(&out.stdout))
    {
        return Some(name);
    }

    if let Ok(out) = Command::new("hyprctl").args(["monitors", "-j"]).output()
        && out.status.success()
        && let Ok(Value::Array(monitors)) = serde_json::from_slice::<Value>(&out.stdout)
        && let Some(name) = monitors
            .iter()
            .find(|m| m.get("focused").and_then(Value::as_bool) == Some(true))
            .and_then(|m| m.get("name"))
            .and_then(Value::as_str)
    {
        return Some(name.to_string());
    }

    if let Ok(out) = Command::new("swaymsg")
        .args(["-t", "get_outputs"])
        .output()
        && out.status.success()
        && let Ok(Value::Array(outputs)) = serde_json::from_slice::<Value>(&out.stdout)
        && let Some(name) = outputs
            .iter()
            .find(|o| o.get("focused").and_then(Value::as_bool) == Some(true))
            .and_then(|o| o.get("name"))
            .and_then(Value::as_str)
    {
        return Some(name.to_string());
    }

    None
}

fn detect_focused_window_geometry() -> Option<String> {
    if let Ok(out) = Command::new("hyprctl")
        .args(["activewindow", "-j"])
        .output()
        && out.status.success()
        && let Some(geom) = parse_hyprland_window_geometry(&String::from_utf8_lossy(&out.stdout))
    {
        return Some(geom);
    }
    if let Ok(out) = Command::new("swaymsg").args(["-t", "get_tree"]).output()
        && out.status.success()
        && let Some(geom) = parse_sway_focused_window_geometry(&String::from_utf8_lossy(&out.stdout))
    {
        return Some(geom);
    }
    None
}

pub fn run_slurp() -> Result<Option<String>> {
    let output = Command::new("slurp")
        .args(slurp_args())
        .output()
        .context("failed spawning `slurp`")?;
    if !output.status.success() {
        return Ok(None);
    }
    let geom = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if geom.is_empty() {
        return Ok(None);
    }
    Ok(Some(geom))
}

fn run_grim_png(geometry: Option<&str>, output_name: Option<&str>, include_pointer: bool) -> Result<Vec<u8>> {
    let mut cmd = Command::new("grim");
    if include_pointer {
        cmd.arg("-c");
    }
    if let Some(geom) = geometry {
        cmd.args(["-g", geom]);
    }
    if let Some(out) = output_name {
        cmd.args(["-o", out]);
    }
    cmd.args(["-t", "png", "-"]);

    let output = cmd.output().context("failed spawning `grim`")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`grim` failed ({}): {}", output.status, stderr.trim());
    }
    if output.stdout.is_empty() {
        bail!("`grim` returned empty PNG data");
    }
    Ok(output.stdout)
}

fn persist_and_copy(
    bytes: &[u8],
    dest_path: Option<&Path>,
    copy_to_clipboard: bool,
) -> Result<CaptureResult> {
    let saved_path = if let Some(path) = dest_path {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed creating output dir {}", parent.display()))?;
        }
        fs::write(path, bytes)
            .with_context(|| format!("failed writing screenshot to {}", path.display()))?;
        Some(path.to_path_buf())
    } else {
        None
    };

    if copy_to_clipboard {
        clipboard::copy_image_bytes(bytes)?;
    }

    Ok(CaptureResult {
        saved_path,
        copied_to_clipboard: copy_to_clipboard,
        sent_native_notification: false,
        ocr_text: None,
        pin_target: None,
    })
}

fn run_niri_action(
    action: &str,
    write_to_disk: Option<bool>,
    path: Option<&Path>,
    show_pointer: bool,
) -> Result<CaptureOutcome> {
    let mut cmd = Command::new("niri");
    cmd.args(["msg", "action", action]);
    cmd.args(["-p", if show_pointer { "true" } else { "false" }]);
    if let Some(write) = write_to_disk {
        cmd.args(["-d", if write { "true" } else { "false" }]);
    }
    let saved_path = if let Some(p) = path {
        let abs = if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir()?.join(p)
        };
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)?;
        }
        cmd.arg("--path").arg(&abs);
        Some(abs)
    } else {
        None
    };

    let output = cmd
        .output()
        .with_context(|| format!("failed running `niri msg action {action}`"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "`niri msg action {action}` failed ({}): {}",
            output.status,
            stderr.trim()
        );
    }

    Ok(CaptureOutcome::Captured(CaptureResult {
        saved_path: if write_to_disk == Some(false) {
            None
        } else {
            saved_path
        },
        copied_to_clipboard: true,
        sent_native_notification: true,
        ocr_text: None,
        pin_target: None,
    }))
}

pub fn effective_capture_sound(config: &Config, args: &CaptureArgs) -> SoundSpec {
    if args.no_sound {
        SoundSpec::None
    } else {
        SoundSpec::parse(args.sound.as_deref().unwrap_or(&config.sound))
    }
}

pub fn build_notification_copy(mode: CaptureMode, res: &CaptureResult) -> (String, String) {
    if mode == CaptureMode::Ocr {
        let snippet = res
            .ocr_text
            .as_deref()
            .map(|t| ocr::ocr_preview_snippet(t, 120))
            .unwrap_or_default();
        let body = if snippet.is_empty() {
            "Copied extracted text".to_string()
        } else {
            snippet
        };
        return ("OCR copied".to_string(), body);
    }

    let mode_label = match mode {
        CaptureMode::Region => "region",
        CaptureMode::Screen => "screen",
        CaptureMode::Window => "window",
        CaptureMode::Pin => "pin",
        CaptureMode::Ocr => "ocr",
    };
    let summary = format!("Screenshot: {mode_label}");
    let filename = res
        .saved_path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str());

    let body = match (res.copied_to_clipboard, filename) {
        (true, Some(name)) => format!("Copied to clipboard and saved\n{name}"),
        (true, None) => "Copied to clipboard".to_string(),
        (false, Some(name)) => format!("Saved to {name}"),
        (false, None) => "Screenshot captured".to_string(),
    };
    (summary, body)
}

pub fn write_pin_temp_file(png_bytes: &[u8], cache_root: &Path) -> Result<PathBuf> {
    let thumbs_dir = cache_root.join("thumbs");
    fs::create_dir_all(&thumbs_dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let target = thumbs_dir.join(format!("pin-{}-{ts}.png", std::process::id()));
    fs::write(&target, png_bytes)
        .with_context(|| format!("failed writing pin temp file at {}", target.display()))?;
    Ok(target)
}

pub fn write_notify_preview(png_bytes: &[u8], cache_root: &Path) -> Result<PathBuf> {
    let thumbs_dir = cache_root.join("thumbs");
    fs::create_dir_all(&thumbs_dir)?;
    let target = thumbs_dir.join("notify-preview.png");
    let tmp = thumbs_dir.join(format!(".notify-preview.{}.tmp", std::process::id()));
    fs::write(&tmp, png_bytes)?;
    fs::rename(&tmp, &target).with_context(|| {
        let _ = fs::remove_file(&tmp);
        format!("failed updating notify preview at {}", target.display())
    })?;
    Ok(target)
}

fn spawn_detached_tack(args: &[String]) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("tack"));
    if let Ok(mut child) = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

pub fn trigger_pin_target(target: &str) {
    if !daemon::try_send(&DaemonCommand::Pin {
        target: target.to_string(),
    }) {
        spawn_detached_tack(&["pin".to_string(), target.to_string()]);
    }
}

pub fn send_capture_notification(
    mode: CaptureMode,
    res: &CaptureResult,
    png_bytes: Option<&[u8]>,
    cache_root: &Path,
) {
    let (summary, body) = build_notification_copy(mode, res);
    if mode == CaptureMode::Ocr {
        let mut cmd = Command::new("notify-send");
        cmd.args(["-a", "tack", "-t", "4000", &summary, &body])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = cmd.spawn();
        return;
    }

    let icon_path = res
        .saved_path
        .clone()
        .or_else(|| png_bytes.and_then(|bytes| write_notify_preview(bytes, cache_root).ok()));
    let target = res
        .saved_path
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(|name| format!("file:{name}"))
        .or_else(|| icon_path.as_ref().map(|p| p.to_string_lossy().into_owned()));

    let mut args = vec![
        "notify-dispatch".to_string(),
        "--summary".to_string(),
        summary,
        "--body".to_string(),
        body,
    ];
    if let Some(ref icon) = icon_path {
        args.push("--icon".to_string());
        args.push(icon.to_string_lossy().into_owned());
    }
    if let Some(ref t) = target {
        args.push("--target".to_string());
        args.push(t.clone());
    }
    spawn_detached_tack(&args);
}

pub fn run_notify_dispatch(args: &NotifyDispatchArgs, config: &Config) -> Result<()> {
    let mut cmd = Command::new("notify-send");
    cmd.args(["-a", "tack", "-t", "5000"]);
    if let Some(ref icon) = args.icon {
        cmd.arg("-i").arg(icon);
    }
    if let Some(ref target) = args.target {
        if args.video {
            cmd.args(["-A", "default=Play in mpv", "-A", "gui=Open in tack"]);
            if !target.to_ascii_lowercase().ends_with(".gif") {
                cmd.args(["-A", "gif=Convert to GIF"]);
            }
        } else {
            cmd.args([
                "-A",
                "default=Open in tack",
                "-A",
                "edit=Edit in swappy",
                "-A",
                "pin=Pin on screen",
            ]);
        }
    }
    cmd.args([&args.summary, &args.body])
        .stdin(Stdio::null())
        .stderr(Stdio::null());

    let output = cmd.output().context("failed running `notify-send`")?;
    if !output.status.success() {
        return Ok(());
    }
    let chosen = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let Some(target) = args.target.as_deref() else {
        return Ok(());
    };

    if args.video {
        match chosen.as_str() {
            "default" => {
                if let Ok(resolved) = actions::resolve_item_or_path(config, target) {
                    let path = match resolved {
                        ResolvedTarget::Item(item) => item.file_path().map(Path::to_path_buf),
                        ResolvedTarget::DirectFile(p) => Some(p),
                    };
                    if let Some(p) = path {
                        let _ = actions::open_video_player(&p, config);
                    }
                }
            }
            "gui" => {
                if !daemon::try_send(&DaemonCommand::Show {
                    source: SourceFilter::Videos,
                    select: Some(target.to_string()),
                }) {
                    spawn_detached_tack(&[
                        "gui".to_string(),
                        "--source".to_string(),
                        "videos".to_string(),
                        "--select".to_string(),
                        target.to_string(),
                    ]);
                }
            }
            "gif" => {
                if let Ok(resolved) = actions::resolve_item_or_path(config, target) {
                    let item = match resolved {
                        ResolvedTarget::Item(item) => Some(item),
                        ResolvedTarget::DirectFile(p) => {
                            crate::sources::videos::item_from_video_path(&p).ok()
                        }
                    };
                    if let Some(item) = item
                        && let Ok(gif_path) = actions::export_video_to_gif(&item, config)
                    {
                        let name = gif_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("recording.gif");
                        let _ = Command::new("notify-send")
                            .args(["-a", "tack", "-t", "4000", "GIF ready", name])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn();
                    }
                }
            }
            _ => {}
        }
        return Ok(());
    }

    match chosen.as_str() {
        "default" => {
            if !daemon::try_send(&DaemonCommand::Show {
                source: SourceFilter::All,
                select: Some(target.to_string()),
            }) {
                spawn_detached_tack(&[
                    "gui".to_string(),
                    "--select".to_string(),
                    target.to_string(),
                ]);
            }
        }
        "edit" => {
            let cache = CacheManager::from_config(config);
            if let Ok(resolved) = actions::resolve_item_or_path(config, target) {
                let item = match resolved {
                    ResolvedTarget::Item(item) => item,
                    ResolvedTarget::DirectFile(p) => crate::sources::saved::item_from_saved_path(&p)?,
                };
                let _ = actions::edit_in_external_editor(&item, config, &cache);
            }
        }
        "pin" => {
            trigger_pin_target(target);
        }
        _ => {}
    }
    Ok(())
}

fn capture_region_bytes(
    config: &Config,
    args: &CaptureArgs,
    include_pointer: bool,
) -> Result<Option<Vec<u8>>> {
    if config.freeze_region && !args.no_freeze {
        match crate::freeze::FreezeSession::start(include_pointer) {
            Ok(session) => {
                if let Some(geom) = run_slurp()? {
                    let rect = crate::freeze::parse_slurp_geometry(&geom)?;
                    let bytes = session.crop_to_png_and_unfreeze(rect)?;
                    return Ok(Some(bytes));
                }
                session.unfreeze();
                return Ok(None);
            }
            Err(err) => {
                eprintln!(
                    "tack: screen freeze unavailable ({err:#}), falling back to live region capture"
                );
            }
        }
    }

    if let Some(geom) = run_slurp()? {
        let bytes = run_grim_png(Some(&geom), None, include_pointer)?;
        Ok(Some(bytes))
    } else {
        Ok(None)
    }
}

pub fn run_capture(config: &Config, args: &CaptureArgs) -> Result<CaptureOutcome> {
    if args.delay > 0 {
        std::thread::sleep(Duration::from_secs(args.delay));
    }

    let backend_choice = args.backend.unwrap_or(config.capture_backend);
    let backend = resolve_backend(backend_choice);
    let include_pointer = !args.no_pointer;
    let should_save = !args.clipboard_only;
    let should_copy = !args.save_only;

    let dest_path = if should_save {
        Some(
            args.output
                .clone()
                .unwrap_or_else(|| config.next_capture_path()),
        )
    } else {
        None
    };

    let mut captured_bytes: Option<Vec<u8>> = None;

    let outcome = match args.mode {
        CaptureMode::Ocr => {
            if let Some(bytes) = capture_region_bytes(config, args, include_pointer)? {
                let text = ocr::ocr_image_bytes(&bytes, &config.ocr_lang)?;
                clipboard::copy_text(&text)?;
                CaptureOutcome::Captured(CaptureResult {
                    saved_path: None,
                    copied_to_clipboard: true,
                    sent_native_notification: false,
                    ocr_text: Some(text),
                    pin_target: None,
                })
            } else {
                CaptureOutcome::Cancelled
            }
        }
        CaptureMode::Pin => {
            if let Some(bytes) = capture_region_bytes(config, args, include_pointer)? {
                let mut res = persist_and_copy(&bytes, dest_path.as_deref(), should_copy)?;
                let pin_path = match res.saved_path.clone() {
                    Some(p) => p,
                    None => write_pin_temp_file(&bytes, &Config::cache_root())?,
                };
                res.pin_target = Some(pin_path.to_string_lossy().into_owned());
                captured_bytes = Some(bytes);
                CaptureOutcome::Captured(res)
            } else {
                CaptureOutcome::Cancelled
            }
        }
        _ => match backend {
            ResolvedBackend::Niri => {
                if args.save_only {
                    bail!("`--save-only` is not supported by `--backend niri` (niri always writes to clipboard); omit `--backend niri` to use grim");
                }
                match args.mode {
                    CaptureMode::Region => {
                        if args.clipboard_only {
                            bail!("`region --clipboard-only` is not supported by `--backend niri`");
                        }
                        run_niri_action("screenshot", None, dest_path.as_deref(), include_pointer)?
                    }
                    CaptureMode::Screen => run_niri_action(
                        "screenshot-screen",
                        Some(should_save),
                        dest_path.as_deref(),
                        include_pointer,
                    )?,
                    CaptureMode::Window => run_niri_action(
                        "screenshot-window",
                        Some(should_save),
                        dest_path.as_deref(),
                        include_pointer,
                    )?,
                    CaptureMode::Ocr | CaptureMode::Pin => unreachable!(),
                }
            }
            ResolvedBackend::Grim => match args.mode {
                CaptureMode::Region => {
                    if let Some(bytes) = capture_region_bytes(config, args, include_pointer)? {
                        let res = persist_and_copy(&bytes, dest_path.as_deref(), should_copy)?;
                        captured_bytes = Some(bytes);
                        CaptureOutcome::Captured(res)
                    } else {
                        CaptureOutcome::Cancelled
                    }
                }
                CaptureMode::Screen => {
                    let focused = if args.all_outputs {
                        None
                    } else {
                        detect_focused_output()
                    };
                    let bytes = run_grim_png(None, focused.as_deref(), include_pointer)?;
                    let res = persist_and_copy(&bytes, dest_path.as_deref(), should_copy)?;
                    captured_bytes = Some(bytes);
                    CaptureOutcome::Captured(res)
                }
                CaptureMode::Window => {
                    if backend_choice == BackendChoice::Auto && !args.save_only && is_niri_session()
                    {
                        run_niri_action(
                            "screenshot-window",
                            Some(should_save),
                            dest_path.as_deref(),
                            include_pointer,
                        )?
                    } else {
                        let geom = if let Some(g) = detect_focused_window_geometry() {
                            Some(g)
                        } else {
                            run_slurp()?
                        };
                        if let Some(geom) = geom {
                            let bytes = run_grim_png(Some(&geom), None, include_pointer)?;
                            let res = persist_and_copy(&bytes, dest_path.as_deref(), should_copy)?;
                            captured_bytes = Some(bytes);
                            CaptureOutcome::Captured(res)
                        } else {
                            CaptureOutcome::Cancelled
                        }
                    }
                }
                CaptureMode::Ocr | CaptureMode::Pin => unreachable!(),
            },
        },
    };

    if let CaptureOutcome::Captured(ref res) = outcome {
        let cache_root = Config::cache_root();
        let sound_spec = effective_capture_sound(config, args);
        let _ = sound::play_sound_detached(&sound_spec, &cache_root);
        if config.notify && !args.no_notify && !res.sent_native_notification {
            send_capture_notification(args.mode, res, captured_bytes.as_deref(), &cache_root);
        }
    }

    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_backend_defaults_auto_to_grim() {
        assert_eq!(resolve_backend(BackendChoice::Auto), ResolvedBackend::Grim);
        assert_eq!(resolve_backend(BackendChoice::Grim), ResolvedBackend::Grim);
        assert_eq!(resolve_backend(BackendChoice::Niri), ResolvedBackend::Niri);
    }

    #[test]
    fn slurp_args_use_catppuccin_mocha_and_jetbrains_font() {
        let args = slurp_args();
        assert!(args.contains(&"-d"));
        assert!(args.contains(&"#11111b80"));
        assert!(args.contains(&"#cba6f7ff"));
        assert!(args.contains(&"JetBrainsMono Nerd Font"));
    }

    #[test]
    fn parse_niri_focused_output_extracts_name() {
        let json = r#"{"name":"DP-1","make":"Dell","model":"U2723QE"}"#;
        assert_eq!(parse_niri_focused_output(json).as_deref(), Some("DP-1"));
    }

    #[test]
    fn parse_hyprland_window_geometry_formats_slurp_string() {
        let json = r#"{"at":[100,200],"size":[800,600]}"#;
        assert_eq!(
            parse_hyprland_window_geometry(json).as_deref(),
            Some("100,200 800x600")
        );
    }

    #[test]
    fn parse_sway_focused_window_geometry_walks_nested_tree() {
        let json = r#"{
            "focused": false,
            "nodes": [
                {
                    "focused": false,
                    "nodes": [
                        { "focused": true, "rect": { "x": 10, "y": 20, "width": 500, "height": 400 } }
                    ]
                }
            ]
        }"#;
        assert_eq!(
            parse_sway_focused_window_geometry(json).as_deref(),
            Some("10,20 500x400")
        );
    }

    #[test]
    fn effective_capture_sound_respects_no_sound_and_override() {
        let cfg = Config {
            sound: "soft".to_string(),
            ..Config::default()
        };
        let base_args = CaptureArgs {
            mode: CaptureMode::Region,
            clipboard_only: false,
            save_only: false,
            output: None,
            all_outputs: false,
            no_pointer: false,
            open_gui: false,
            backend: None,
            sound: None,
            no_sound: false,
            no_notify: false,
            no_freeze: false,
            delay: 0,
        };
        assert_eq!(effective_capture_sound(&cfg, &base_args), SoundSpec::BuiltinSoft);

        let mut muted = base_args.clone();
        muted.no_sound = true;
        assert_eq!(effective_capture_sound(&cfg, &muted), SoundSpec::None);

        let mut overridden = base_args;
        overridden.sound = Some("builtin".to_string());
        assert_eq!(
            effective_capture_sound(&cfg, &overridden),
            SoundSpec::BuiltinShutter
        );
    }

    #[test]
    fn notification_copy_and_preview_writer_handle_all_modes() {
        let saved_and_copied = CaptureResult {
            saved_path: Some(PathBuf::from("/tmp/Screenshot-1.png")),
            copied_to_clipboard: true,
            sent_native_notification: false,
            ocr_text: None,
            pin_target: None,
        };
        let (sum, body) = build_notification_copy(CaptureMode::Region, &saved_and_copied);
        assert_eq!(sum, "Screenshot: region");
        assert_eq!(body, "Copied to clipboard and saved\nScreenshot-1.png");

        let clip_only = CaptureResult {
            saved_path: None,
            copied_to_clipboard: true,
            sent_native_notification: false,
            ocr_text: None,
            pin_target: None,
        };
        let (sum2, body2) = build_notification_copy(CaptureMode::Screen, &clip_only);
        assert_eq!(sum2, "Screenshot: screen");
        assert_eq!(body2, "Copied to clipboard");

        let save_only = CaptureResult {
            saved_path: Some(PathBuf::from("/tmp/shot.png")),
            copied_to_clipboard: false,
            sent_native_notification: false,
            ocr_text: None,
            pin_target: None,
        };
        let (sum3, body3) = build_notification_copy(CaptureMode::Window, &save_only);
        assert_eq!(sum3, "Screenshot: window");
        assert_eq!(body3, "Saved to shot.png");

        let ocr_res = CaptureResult {
            saved_path: None,
            copied_to_clipboard: true,
            sent_native_notification: false,
            ocr_text: Some("Hello\n  world".to_string()),
            pin_target: None,
        };
        let (sum4, body4) = build_notification_copy(CaptureMode::Ocr, &ocr_res);
        assert_eq!(sum4, "OCR copied");
        assert_eq!(body4, "Hello world");

        let dir = tempfile::tempdir().unwrap();
        let preview = write_notify_preview(b"\x89PNG\r\n\x1a\ntest", dir.path()).unwrap();
        assert!(preview.is_file());
    }
}
