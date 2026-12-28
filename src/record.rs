use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::capture;
use crate::cli::{AudioMode, RecordFormat, RecordMode, RecordStartArgs};
use crate::clipboard;
use crate::config::Config;
use crate::daemon::{self, DaemonCommand};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveRecording {
    pub pid: u32,
    pub output_path: PathBuf,
    pub temp_mp4_path: Option<PathBuf>,
    pub mode: RecordMode,
    pub format: RecordFormat,
    pub audio: AudioMode,
    pub geometry: Option<String>,
    pub started_at_unix: i64,
    #[serde(default)]
    pub audio_module_ids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordStopResult {
    pub output_path: PathBuf,
    pub format: RecordFormat,
    pub mode: RecordMode,
    pub elapsed_secs: u64,
    pub copied_uri: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordStartOutcome {
    Started(ActiveRecording),
    Stopped(RecordStopResult),
    Cancelled,
}

pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    std::env::temp_dir()
}

pub fn state_file_path() -> PathBuf {
    runtime_dir().join("tack-recording.json")
}

pub fn recorder_log_path() -> PathBuf {
    runtime_dir().join("tack-wf-recorder.log")
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Normalize a `slurp` geometry string (`"x,y WxH"`) so width and height are even (`>= 2`),
/// which H.264 / `yuv420p` / `nv12` encoders require.
pub fn normalize_even_geometry(geom: &str) -> Result<String> {
    let trimmed = geom.trim();
    let (pos, size) = trimmed
        .split_once(' ')
        .with_context(|| format!("invalid region geometry `{trimmed}`"))?;
    let (x_s, y_s) = pos
        .trim()
        .split_once(',')
        .with_context(|| format!("invalid region position `{pos}`"))?;
    let (w_s, h_s) = size
        .trim()
        .split_once('x')
        .with_context(|| format!("invalid region size `{size}`"))?;

    let x: i32 = x_s.parse().context("invalid region x")?;
    let y: i32 = y_s.parse().context("invalid region y")?;
    let w_raw: i32 = w_s.parse().context("invalid region width")?;
    let h_raw: i32 = h_s.parse().context("invalid region height")?;
    if w_raw <= 0 || h_raw <= 0 {
        bail!("region dimensions must be positive: {w_raw}x{h_raw}");
    }
    let w = (w_raw & !1).max(2);
    let h = (h_raw & !1).max(2);
    Ok(format!("{x},{y} {w}x{h}"))
}

pub fn format_elapsed(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn mode_badge_label(mode: RecordMode, format: RecordFormat, audio: AudioMode) -> String {
    let base = if format == RecordFormat::Gif {
        "GIF"
    } else {
        match mode {
            RecordMode::Region => "REGION",
            RecordMode::Screen => "SCREEN",
        }
    };
    if audio == AudioMode::None {
        base.to_string()
    } else {
        format!("{base} ♪")
    }
}

pub fn format_waybar_json(active: Option<&ActiveRecording>, now_unix: i64) -> String {
    match active {
        Some(rec) => {
            let elapsed = now_unix.saturating_sub(rec.started_at_unix).max(0) as u64;
            let time = format_elapsed(elapsed);
            let mode = mode_badge_label(rec.mode, rec.format, rec.audio);
            let text = format!("● REC {time}");
            let tooltip = format!(
                "Recording {mode} → {}\nLeft-click: stop",
                rec.output_path.display()
            );
            json!({
                "text": text,
                "tooltip": tooltip,
                "class": "recording",
                "alt": "recording",
            })
            .to_string()
        }
        None => json!({
            "text": "",
            "tooltip": "Idle — click to record",
            "class": "idle",
            "alt": "idle",
        })
        .to_string(),
    }
}

/// Parse output names from `wf-recorder -L` lines such as:
/// `1. Name: eDP-1 Description: AU Optronics - 0x2E8D - eDP-1`
pub fn parse_wf_recorder_outputs(stdout: &str) -> Vec<String> {
    let mut outputs = Vec::new();
    for line in stdout.lines() {
        let Some(after_name) = line.split("Name:").nth(1) else {
            continue;
        };
        if let Some(name) = after_name.split_whitespace().next()
            && !name.is_empty()
        {
            outputs.push(name.to_string());
        }
    }
    outputs
}

fn list_wf_recorder_outputs() -> Vec<String> {
    let Ok(out) = Command::new("wf-recorder").arg("-L").output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_wf_recorder_outputs(&String::from_utf8_lossy(&out.stdout))
}

pub fn is_recorder_pid_alive(pid: u32) -> bool {
    let comm_path = format!("/proc/{pid}/comm");
    let Ok(comm) = fs::read_to_string(comm_path) else {
        return false;
    };
    comm.trim().contains("wf-recorder")
}

fn unload_audio_modules(ids: &[u32]) {
    for &id in ids.iter().rev() {
        let _ = Command::new("pactl")
            .args(["unload-module", &id.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn save_active_recording(rec: &ActiveRecording) -> Result<()> {
    let path = state_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(".tack-recording.{}.tmp", std::process::id()));
    let json_text = serde_json::to_string_pretty(rec)?;
    fs::write(&tmp, json_text)?;
    fs::rename(&tmp, &path).with_context(|| {
        let _ = fs::remove_file(&tmp);
        format!("failed writing recording state to {}", path.display())
    })?;
    Ok(())
}

pub fn load_active_recording() -> Option<ActiveRecording> {
    let path = state_file_path();
    let raw = fs::read_to_string(&path).ok()?;
    let rec: ActiveRecording = serde_json::from_str(&raw).ok()?;
    if is_recorder_pid_alive(rec.pid) {
        Some(rec)
    } else {
        unload_audio_modules(&rec.audio_module_ids);
        let _ = fs::remove_file(&path);
        None
    }
}

fn pactl_get_default(kind: &str) -> Result<String> {
    let out = Command::new("pactl")
        .arg(kind)
        .output()
        .with_context(|| format!("failed running `pactl {kind}`"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("`pactl {kind}` failed: {}", stderr.trim());
    }
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if name.is_empty() {
        bail!("`pactl {kind}` returned an empty device name");
    }
    Ok(name)
}

fn pactl_load_module(args: &[String]) -> Result<u32> {
    let mut cmd = Command::new("pactl");
    cmd.arg("load-module").args(args);
    let out = cmd
        .output()
        .with_context(|| format!("failed running `pactl load-module {:?}`", args))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("`pactl load-module` failed: {}", stderr.trim());
    }
    let id: u32 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .context("unexpected module ID from `pactl load-module`")?;
    Ok(id)
}

fn resolve_audio_device(mode: AudioMode) -> Result<(Option<String>, Vec<u32>)> {
    match mode {
        AudioMode::None => Ok((None, Vec::new())),
        AudioMode::System => {
            let sink = pactl_get_default("get-default-sink")?;
            Ok((Some(format!("{sink}.monitor")), Vec::new()))
        }
        AudioMode::Mic => {
            let src = pactl_get_default("get-default-source")?;
            Ok((Some(src), Vec::new()))
        }
        AudioMode::Both => {
            let sink = pactl_get_default("get-default-sink")?;
            let mic = pactl_get_default("get-default-source")?;
            let mut loaded = Vec::new();

            let null_sink = pactl_load_module(&[
                "module-null-sink".to_string(),
                "sink_name=tack_rec_mix".to_string(),
                "sink_properties=device.description=tack_rec_mix".to_string(),
            ])?;
            loaded.push(null_sink);

            let loopback_sys = pactl_load_module(&[
                "module-loopback".to_string(),
                format!("source={sink}.monitor"),
                "sink=tack_rec_mix".to_string(),
                "latency_msec=20".to_string(),
            ]);
            match loopback_sys {
                Ok(id) => loaded.push(id),
                Err(err) => {
                    unload_audio_modules(&loaded);
                    return Err(err);
                }
            }

            let loopback_mic = pactl_load_module(&[
                "module-loopback".to_string(),
                format!("source={mic}"),
                "sink=tack_rec_mix".to_string(),
                "latency_msec=20".to_string(),
            ]);
            match loopback_mic {
                Ok(id) => loaded.push(id),
                Err(err) => {
                    unload_audio_modules(&loaded);
                    return Err(err);
                }
            }

            Ok((Some("tack_rec_mix.monitor".to_string()), loaded))
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum EncoderAttempt {
    Vaapi,
    VaapiNoDmabuf,
    Libx264,
}

fn spawn_wf_recorder_attempt(
    attempt: EncoderAttempt,
    target_mp4: &Path,
    output_name: Option<&str>,
    geometry: Option<&str>,
    fps: u32,
    audio_device: Option<&str>,
) -> Result<Child> {
    let log_file = File::create(recorder_log_path())
        .with_context(|| format!("failed creating log {}", recorder_log_path().display()))?;

    let mut cmd = Command::new("wf-recorder");
    cmd.arg("-y");
    if fps > 0 {
        cmd.arg("-r").arg(fps.to_string());
    }
    cmd.arg("-f").arg(target_mp4);

    if let Some(out) = output_name {
        cmd.arg("-o").arg(out);
    }
    if let Some(geom) = geometry {
        cmd.arg("-g").arg(geom);
    }
    if let Some(dev) = audio_device {
        cmd.arg(format!("--audio={dev}"));
    }

    match attempt {
        EncoderAttempt::Vaapi => {
            cmd.args([
                "-c",
                "h264_vaapi",
                "-d",
                "/dev/dri/renderD128",
                "-b",
                "0",
                "-p",
                "qp=24",
                "-F",
                "scale_vaapi=format=nv12",
            ]);
        }
        EncoderAttempt::VaapiNoDmabuf => {
            cmd.args([
                "--no-dmabuf",
                "-c",
                "h264_vaapi",
                "-d",
                "/dev/dri/renderD128",
                "-b",
                "0",
                "-p",
                "qp=24",
                "-F",
                "scale_vaapi=format=nv12",
            ]);
        }
        EncoderAttempt::Libx264 => {
            cmd.args([
                "-c",
                "libx264",
                "-x",
                "yuv420p",
                "-p",
                "preset=ultrafast",
                "-p",
                "crf=23",
            ]);
        }
    }

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log_file))
        .spawn()
        .context("failed spawning `wf-recorder`")
}

fn spawn_wf_recorder_with_fallback(
    codec_pref: &str,
    target_mp4: &Path,
    output_name: Option<&str>,
    geometry: Option<&str>,
    fps: u32,
    audio_device: Option<&str>,
) -> Result<Child> {
    let has_render_node = Path::new("/dev/dri/renderD128").exists();
    let pref = codec_pref.trim().to_ascii_lowercase();

    let attempts: Vec<EncoderAttempt> = match pref.as_str() {
        "libx264" | "software" | "sw" => vec![EncoderAttempt::Libx264],
        "vaapi" => vec![EncoderAttempt::Vaapi, EncoderAttempt::VaapiNoDmabuf],
        _ if has_render_node => vec![
            EncoderAttempt::Vaapi,
            EncoderAttempt::VaapiNoDmabuf,
            EncoderAttempt::Libx264,
        ],
        _ => vec![EncoderAttempt::Libx264],
    };

    let mut last_err = String::new();
    for attempt in attempts {
        let mut child = match spawn_wf_recorder_attempt(
            attempt,
            target_mp4,
            output_name,
            geometry,
            fps,
            audio_device,
        ) {
            Ok(c) => c,
            Err(err) => {
                last_err = err.to_string();
                continue;
            }
        };

        let wait_ms = if attempt == EncoderAttempt::Libx264 {
            350
        } else {
            400
        };
        std::thread::sleep(Duration::from_millis(wait_ms));

        match child.try_wait() {
            Ok(None) => return Ok(child),
            Ok(Some(status)) => {
                let log_tail = fs::read_to_string(recorder_log_path()).unwrap_or_default();
                let tail_line = log_tail
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                last_err = format!(
                    "wf-recorder ({attempt:?}) exited early with {status}: {tail_line}"
                );
            }
            Err(err) => {
                last_err = format!("failed checking wf-recorder status: {err}");
            }
        }
    }

    bail!("failed starting `wf-recorder`: {last_err}")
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

pub fn is_waybar_running() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = fs::read_to_string(entry.path().join("comm"))
            && comm.trim() == "waybar"
        {
            return true;
        }
    }
    false
}

/// Decide whether the floating `tack-rec` overlay pill should be shown.
/// In `"auto"` mode, only show the pill when `waybar` is not running so there is
/// always a single recording timer and `niri` avoids the extra `block-out-from` render pass.
pub fn should_show_floating_hud(pref: &str) -> bool {
    match pref.trim().to_ascii_lowercase().as_str() {
        "always" | "true" | "on" => true,
        "never" | "false" | "off" => false,
        _ => !is_waybar_running(),
    }
}

fn notify_waybar_rec_update() {
    if let Ok(mut child) = Command::new("pkill")
        .args(["-RTMIN+8", "-x", "waybar"])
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

fn trigger_hud_show(pref: &str) {
    if !should_show_floating_hud(pref) {
        return;
    }
    if !daemon::try_send(&DaemonCommand::RecHudShow) {
        spawn_detached_tack(&["record".to_string(), "hud".to_string()]);
    }
}

fn trigger_hud_hide() {
    let _ = daemon::try_send(&DaemonCommand::RecHudHide);
}

fn send_video_notification(output_path: &Path, elapsed_secs: u64, copied_uri: bool) {
    let filename = output_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("recording");
    let is_gif = output_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    let summary = if is_gif {
        format!("GIF saved ({})", format_elapsed(elapsed_secs))
    } else {
        format!("Recording saved ({})", format_elapsed(elapsed_secs))
    };
    let body = if copied_uri {
        format!("{filename}\nFile URI copied to clipboard")
    } else {
        filename.to_string()
    };

    let target = format!("video:{filename}");
    let args = vec![
        "notify-dispatch".to_string(),
        "--video".to_string(),
        "--summary".to_string(),
        summary,
        "--body".to_string(),
        body,
        "--target".to_string(),
        target,
    ];
    spawn_detached_tack(&args);
}

fn parse_config_audio(raw: &str) -> AudioMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "system" | "desktop" | "sink" => AudioMode::System,
        "mic" | "microphone" | "source" => AudioMode::Mic,
        "both" | "all" | "mix" => AudioMode::Both,
        _ => AudioMode::None,
    }
}

pub fn start_recording(
    config: &Config,
    mode: RecordMode,
    format: RecordFormat,
    args: &RecordStartArgs,
) -> Result<RecordStartOutcome> {
    if load_active_recording().is_some() {
        let stopped = stop_recording(config, !args.no_copy, !args.no_notify)?;
        if let Some(res) = stopped {
            return Ok(RecordStartOutcome::Stopped(res));
        }
    }

    if args.delay > 0 {
        std::thread::sleep(Duration::from_secs(args.delay));
    }

    let geometry = if mode == RecordMode::Region {
        let Some(raw_geom) = capture::run_slurp()? else {
            return Ok(RecordStartOutcome::Cancelled);
        };
        Some(normalize_even_geometry(&raw_geom)?)
    } else {
        None
    };

    let available_outputs = list_wf_recorder_outputs();
    let output_name = match mode {
        RecordMode::Screen => capture::detect_focused_output()
            .or_else(|| available_outputs.first().cloned()),
        RecordMode::Region => {
            if available_outputs.len() > 1 {
                capture::detect_focused_output()
                    .or_else(|| available_outputs.first().cloned())
            } else {
                None
            }
        }
    };

    let ext = match format {
        RecordFormat::Mp4 => "mp4",
        RecordFormat::Gif => "gif",
    };
    let output_path = args
        .output
        .clone()
        .unwrap_or_else(|| config.next_record_path(ext));
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed creating record dir {}", parent.display()))?;
    }

    let temp_mp4_path = if format == RecordFormat::Gif {
        let exports = Config::cache_root().join("exports");
        fs::create_dir_all(&exports)?;
        Some(exports.join(format!(
            "rec-gif-{}-{}.mp4",
            std::process::id(),
            now_unix_secs()
        )))
    } else {
        None
    };
    let target_mp4 = temp_mp4_path.as_deref().unwrap_or(output_path.as_path());

    let audio = args
        .audio
        .unwrap_or_else(|| parse_config_audio(&config.record_audio));
    let (audio_device, audio_module_ids) = resolve_audio_device(audio)?;

    let fps = args.fps.unwrap_or(config.record_fps);
    let child = match spawn_wf_recorder_with_fallback(
        &config.record_codec,
        target_mp4,
        output_name.as_deref(),
        geometry.as_deref(),
        fps,
        audio_device.as_deref(),
    ) {
        Ok(c) => c,
        Err(err) => {
            unload_audio_modules(&audio_module_ids);
            if let Some(ref tmp) = temp_mp4_path {
                let _ = fs::remove_file(tmp);
            }
            return Err(err);
        }
    };

    let rec = ActiveRecording {
        pid: child.id(),
        output_path,
        temp_mp4_path,
        mode,
        format,
        audio,
        geometry,
        started_at_unix: now_unix_secs(),
        audio_module_ids,
    };
    save_active_recording(&rec)?;
    // Detach child handle so `wf-recorder` keeps running after `tack record` exits.
    drop(child);

    trigger_hud_show(&config.record_hud);
    notify_waybar_rec_update();
    Ok(RecordStartOutcome::Started(rec))
}

fn send_signal(pid: u32, sig: &str) {
    let _ = Command::new("kill")
        .args([sig, &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub fn stop_recording(
    config: &Config,
    copy_to_clipboard: bool,
    send_notify: bool,
) -> Result<Option<RecordStopResult>> {
    let Some(rec) = load_active_recording() else {
        trigger_hud_hide();
        return Ok(None);
    };

    let elapsed_secs = now_unix_secs().saturating_sub(rec.started_at_unix).max(0) as u64;

    send_signal(rec.pid, "-INT");
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline && is_recorder_pid_alive(rec.pid) {
        std::thread::sleep(Duration::from_millis(50));
    }
    if is_recorder_pid_alive(rec.pid) {
        send_signal(rec.pid, "-TERM");
        let term_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < term_deadline && is_recorder_pid_alive(rec.pid) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    unload_audio_modules(&rec.audio_module_ids);
    let _ = fs::remove_file(state_file_path());
    trigger_hud_hide();
    notify_waybar_rec_update();

    if rec.format == RecordFormat::Gif
        && let Some(ref tmp_mp4) = rec.temp_mp4_path
    {
        let res = convert_video_to_gif(tmp_mp4, &rec.output_path, config.gif_fps, config.gif_max_width);
        let _ = fs::remove_file(tmp_mp4);
        res?;
    }

    let copied_uri = if copy_to_clipboard && config.record_copy_to_clipboard && rec.output_path.is_file() {
        clipboard::copy_file_uri(&rec.output_path).is_ok()
    } else {
        false
    };

    if send_notify && config.notify && rec.output_path.is_file() {
        send_video_notification(&rec.output_path, elapsed_secs, copied_uri);
    }

    Ok(Some(RecordStopResult {
        output_path: rec.output_path,
        format: rec.format,
        mode: rec.mode,
        elapsed_secs,
        copied_uri,
    }))
}

pub fn convert_video_to_gif(
    input: &Path,
    output: &Path,
    fps: u32,
    max_width: u32,
) -> Result<PathBuf> {
    if !input.is_file() {
        bail!("input video not found: {}", input.display());
    }
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    let fps = fps.max(1);
    let max_width = max_width.max(64);
    let filter = format!(
        "fps={fps},scale='min({max_width},iw)':-1:flags=lanczos,split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=3"
    );

    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-vf", &filter])
        .arg(output)
        .output()
        .context("failed spawning `ffmpeg` for GIF conversion")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("`ffmpeg` GIF conversion failed: {}", stderr.trim());
    }
    Ok(output.to_path_buf())
}

pub fn extract_video_thumb_png(video_path: &Path, thumb_size: u32) -> Result<Vec<u8>> {
    let size = thumb_size.max(64);
    let filter = format!("scale={size}:-1:force_original_aspect_ratio=decrease");

    let run = |seek: bool| -> Result<Vec<u8>> {
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error"]);
        if seek {
            cmd.args(["-ss", "0.5"]);
        }
        cmd.arg("-i")
            .arg(video_path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &filter,
                "-f",
                "image2pipe",
                "-vcodec",
                "png",
                "-",
            ]);
        let out = cmd
            .output()
            .context("failed spawning `ffmpeg` for video thumbnail")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            bail!("ffmpeg thumbnail failed: {}", stderr.trim());
        }
        Ok(out.stdout)
    };

    if let Ok(bytes) = run(true)
        && !bytes.is_empty()
    {
        return Ok(bytes);
    }
    let bytes = run(false)?;
    if bytes.is_empty() {
        bail!("ffmpeg returned empty thumbnail for {}", video_path.display());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_even_geometry_rounds_odd_dimensions_down() {
        assert_eq!(
            normalize_even_geometry("10,20 333x445").unwrap(),
            "10,20 332x444"
        );
        assert_eq!(
            normalize_even_geometry("0,0 1x1").unwrap(),
            "0,0 2x2"
        );
        assert!(normalize_even_geometry("bad").is_err());
        assert!(normalize_even_geometry("0,0 0x10").is_err());
    }

    #[test]
    fn format_elapsed_formats_mm_ss_and_hh_mm_ss() {
        assert_eq!(format_elapsed(0), "00:00");
        assert_eq!(format_elapsed(72), "01:12");
        assert_eq!(format_elapsed(3661), "01:01:01");
    }

    #[test]
    fn format_waybar_json_emits_valid_idle_and_recording_payloads() {
        let idle: serde_json::Value = serde_json::from_str(&format_waybar_json(None, 100)).unwrap();
        assert_eq!(idle["class"], "idle");
        assert_eq!(idle["text"], "");

        let active = ActiveRecording {
            pid: 42,
            output_path: PathBuf::from("/home/user/Videos/clip.mp4"),
            temp_mp4_path: None,
            mode: RecordMode::Region,
            format: RecordFormat::Mp4,
            audio: AudioMode::System,
            geometry: Some("0,0 800x600".to_string()),
            started_at_unix: 100,
            audio_module_ids: vec![],
        };
        let rec: serde_json::Value =
            serde_json::from_str(&format_waybar_json(Some(&active), 112)).unwrap();
        assert_eq!(rec["class"], "recording");
        assert_eq!(rec["text"], "● REC 00:12");
        assert!(rec["tooltip"].as_str().unwrap().contains("REGION ♪"));
    }

    #[test]
    fn parse_wf_recorder_outputs_extracts_names() {
        let raw = "\
1. Name: eDP-1 Description: AU Optronics - 0x2E8D - eDP-1
2. Name: DP-1 Description: Dell Inc. - U2723QE
";
        assert_eq!(parse_wf_recorder_outputs(raw), vec!["eDP-1", "DP-1"]);
    }

    #[test]
    fn should_show_floating_hud_honors_explicit_overrides() {
        assert!(should_show_floating_hud("always"));
        assert!(should_show_floating_hud("true"));
        assert!(should_show_floating_hud("ON"));
        assert!(!should_show_floating_hud("never"));
        assert!(!should_show_floating_hud("false"));
        assert!(!should_show_floating_hud("off"));
    }
}
