use std::collections::HashSet;
use std::f64::consts::TAU;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

use crate::config::Config;

static SOUND_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

const AUDIO_EXTS: &[&str] = &["wav", "mp3", "ogg", "oga", "flac", "opus", "m4a"];

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum SoundSpec {
    BuiltinShutter,
    BuiltinSoft,
    None,
    File(PathBuf),
}

impl SoundSpec {
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "" | "none" | "off" | "mute" | "muted" => Self::None,
            "builtin" | "shutter" | "default" => Self::BuiltinShutter,
            "soft" | "pop" => Self::BuiltinSoft,
            _ => Self::File(Config::expand_tilde(trimmed)),
        }
    }

    pub fn to_config_value(&self) -> String {
        match self {
            Self::BuiltinShutter => "builtin".to_string(),
            Self::BuiltinSoft => "soft".to_string(),
            Self::None => "none".to_string(),
            Self::File(path) => compact_tilde(path),
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            Self::BuiltinShutter => "builtin".to_string(),
            Self::BuiltinSoft => "soft".to_string(),
            Self::None => "muted".to_string(),
            Self::File(path) => path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
                .unwrap_or_else(|| path.display().to_string()),
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct SoundChoice {
    pub value: String,
    pub label: String,
    pub subtitle: String,
    pub spec: SoundSpec,
}

pub fn compact_tilde(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rel) = path.strip_prefix(&home)
    {
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

pub fn encode_pcm16_mono_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        buf.extend_from_slice(&sample.to_le_bytes());
    }
    buf
}

fn next_noise(state: &mut u64) -> f64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    ((x >> 11) as f64 / ((1u64 << 53) as f64)) * 2.0 - 1.0
}

fn normalize_to_i16(raw: &[f64], peak_target: f64) -> Vec<i16> {
    let max_abs = raw
        .iter()
        .fold(0.0_f64, |acc, &v| acc.max(v.abs()))
        .max(1e-9);
    let scale = (peak_target * i16::MAX as f64) / max_abs;
    raw.iter()
        .map(|&v| (v * scale).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16)
        .collect()
}

/// Crisp 2-stage mechanical camera shutter (~110 ms, 44100 Hz 16-bit mono PCM).
pub fn synthesize_shutter_wav() -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    const DURATION_MS: usize = 110;
    let total = (SAMPLE_RATE as usize * DURATION_MS) / 1000;
    let mut rng = 0x9E37_79B9_7F4A_7C15_u64;
    let mut raw = Vec::with_capacity(total);
    let mut lp = 0.0_f64;

    for idx in 0..total {
        let t = idx as f64 / SAMPLE_RATE as f64;
        let n = next_noise(&mut rng);
        lp = lp * 0.65 + n * 0.35;

        // Stage 1 (0..28ms): sharp blade opening transient + 420 Hz body thump
        let s1 = if t < 0.032 {
            let env = (-t * 165.0).exp();
            let attack = (t / 0.0012).min(1.0);
            let click = (n - lp * 0.5) * 0.75 + (TAU * 420.0 * t).sin() * 0.45;
            click * env * attack
        } else {
            0.0
        };

        // Stage 2 (50..105ms): crisp closing snap + 1100 Hz mechanical tick
        let s2 = if t >= 0.050 {
            let dt = t - 0.050;
            let env = (-dt * 190.0).exp();
            let attack = (dt / 0.0010).min(1.0);
            let click = (n * 0.55 + lp * 0.35) + (TAU * 1100.0 * dt).sin() * 0.40;
            click * env * attack * 0.85
        } else {
            0.0
        };

        raw.push(s1 + s2);
    }

    let pcm = normalize_to_i16(&raw, 0.75);
    encode_pcm16_mono_wav(&pcm, SAMPLE_RATE)
}

/// Gentle modern UI capture pop (~75 ms, 44100 Hz 16-bit mono PCM).
pub fn synthesize_soft_wav() -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    const DURATION_MS: usize = 75;
    let total = (SAMPLE_RATE as usize * DURATION_MS) / 1000;
    let mut raw = Vec::with_capacity(total);
    let mut phase = 0.0_f64;

    for idx in 0..total {
        let t = idx as f64 / SAMPLE_RATE as f64;
        let progress = (t / 0.075).min(1.0);
        let freq = 980.0 - 360.0 * progress;
        phase += TAU * freq / SAMPLE_RATE as f64;
        let attack = (t / 0.004).min(1.0);
        let decay = (-t * 62.0).exp();
        raw.push(phase.sin() * attack * decay);
    }

    let pcm = normalize_to_i16(&raw, 0.75);
    encode_pcm16_mono_wav(&pcm, SAMPLE_RATE)
}

fn write_atomic_file(target: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed creating sound dir {}", parent.display()))?;
    }
    let seq = SOUND_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = target.with_file_name(format!(".sound.{}.{}.tmp", std::process::id(), seq));
    fs::write(&tmp, bytes)
        .with_context(|| format!("failed writing temp sound file {}", tmp.display()))?;
    fs::rename(&tmp, target).with_context(|| {
        let _ = fs::remove_file(&tmp);
        format!("failed renaming sound file to {}", target.display())
    })?;
    Ok(())
}

pub fn ensure_sound_file(spec: &SoundSpec, cache_root: &Path) -> Result<Option<PathBuf>> {
    match spec {
        SoundSpec::None => Ok(None),
        SoundSpec::BuiltinShutter => {
            let path = cache_root.join("sounds").join("builtin-shutter.wav");
            let ready = fs::metadata(&path).map(|m| m.is_file() && m.len() > 44).unwrap_or(false);
            if !ready {
                write_atomic_file(&path, &synthesize_shutter_wav())?;
            }
            Ok(Some(path))
        }
        SoundSpec::BuiltinSoft => {
            let path = cache_root.join("sounds").join("builtin-soft.wav");
            let ready = fs::metadata(&path).map(|m| m.is_file() && m.len() > 44).unwrap_or(false);
            if !ready {
                write_atomic_file(&path, &synthesize_soft_wav())?;
            }
            Ok(Some(path))
        }
        SoundSpec::File(path) => {
            if path.is_file() {
                Ok(Some(path.clone()))
            } else {
                bail!("sound file not found: {}", path.display())
            }
        }
    }
}

pub fn find_in_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let candidate = dir.join(bin);
        candidate.is_file()
    })
}

pub fn select_player_for_path(path: &Path) -> Option<(&'static str, Vec<&'static str>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let candidates: &[(&str, &[&str])] = match ext.as_str() {
        "wav" => &[
            ("pw-play", &[]),
            ("paplay", &[]),
            ("play", &["-q"]),
            ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
            ("mpv", &["--no-video", "--really-quiet"]),
            ("aplay", &["-q"]),
        ],
        "oga" | "ogg" | "flac" => &[
            ("pw-play", &[]),
            ("paplay", &[]),
            ("play", &["-q"]),
            ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
            ("mpv", &["--no-video", "--really-quiet"]),
        ],
        _ => &[
            ("play", &["-q"]),
            ("pw-play", &[]),
            ("paplay", &[]),
            ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
            ("mpv", &["--no-video", "--really-quiet"]),
        ],
    };

    candidates
        .iter()
        .find(|(bin, _)| find_in_path(bin))
        .map(|(bin, args)| (*bin, args.to_vec()))
}

fn spawn_player(path: &Path) -> Result<Child> {
    let Some((bin, args)) = select_player_for_path(path) else {
        bail!("no supported audio player found in PATH (checked pw-play, paplay, play, ffplay, mpv, aplay)");
    };
    Command::new(bin)
        .args(&args)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("failed spawning audio player `{bin}`"))
}

pub fn play_sound_detached(spec: &SoundSpec, cache_root: &Path) -> Result<()> {
    let resolved = match ensure_sound_file(spec, cache_root) {
        Ok(opt) => opt,
        Err(_) if matches!(spec, SoundSpec::File(_)) => {
            ensure_sound_file(&SoundSpec::BuiltinShutter, cache_root)?
        }
        Err(err) => return Err(err),
    };
    let Some(path) = resolved else {
        return Ok(());
    };
    let _child = spawn_player(&path)?;
    Ok(())
}

pub fn play_sound_blocking(spec: &SoundSpec, cache_root: &Path) -> Result<()> {
    let Some(path) = ensure_sound_file(spec, cache_root)? else {
        return Ok(());
    };
    let mut child = spawn_player(&path)?;
    let status = child.wait().context("failed waiting for audio player")?;
    if !status.success() {
        bail!("audio player exited with status {status}");
    }
    Ok(())
}

#[derive(Default)]
pub struct PreviewPlayer {
    child: Option<Child>,
}

impl PreviewPlayer {
    pub fn play(&mut self, spec: &SoundSpec, cache_root: &Path) -> Result<()> {
        self.stop();
        let Some(path) = ensure_sound_file(spec, cache_root)? else {
            return Ok(());
        };
        self.child = Some(spawn_player(&path)?);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for PreviewPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn default_sound_dirs() -> Vec<PathBuf> {
    let mut dirs_list = Vec::new();
    if let Some(home) = dirs::home_dir() {
        dirs_list.push(home.join("Music").join("notfication"));
        dirs_list.push(home.join("Music").join("sound"));
    }
    if let Some(data) = dirs::data_dir() {
        dirs_list.push(data.join("tack").join("sounds"));
    }
    dirs_list.push(PathBuf::from("/usr/share/sounds/freedesktop/stereo"));
    dirs_list
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| AUDIO_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn discover_sounds(current: &str, search_dirs: &[PathBuf]) -> Vec<SoundChoice> {
    let mut choices = vec![
        SoundChoice {
            value: "builtin".to_string(),
            label: "Built-in: Camera Shutter (default)".to_string(),
            subtitle: "Crisp synthesized mechanical shutter".to_string(),
            spec: SoundSpec::BuiltinShutter,
        },
        SoundChoice {
            value: "soft".to_string(),
            label: "Built-in: Soft Pop".to_string(),
            subtitle: "Gentle synthesized capture tone".to_string(),
            spec: SoundSpec::BuiltinSoft,
        },
        SoundChoice {
            value: "none".to_string(),
            label: "Muted (No sound)".to_string(),
            subtitle: "Disable capture sound".to_string(),
            spec: SoundSpec::None,
        },
    ];

    let mut seen = HashSet::new();
    let mut found_files = Vec::new();

    for dir in search_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || !is_audio_file(&path) {
                continue;
            }
            let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if seen.insert(canon) {
                found_files.push(path);
            }
        }
    }

    if let SoundSpec::File(curr_path) = SoundSpec::parse(current)
        && curr_path.is_file()
    {
        let canon = fs::canonicalize(&curr_path).unwrap_or_else(|_| curr_path.clone());
        if seen.insert(canon) {
            found_files.push(curr_path);
        }
    }

    found_files.sort_by(|a, b| {
        let an = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let bn = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
        an.to_ascii_lowercase()
            .cmp(&bn.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });

    for path in found_files {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("sound")
            .to_string();
        let parent = path
            .parent()
            .map(compact_tilde)
            .unwrap_or_default();
        let value = compact_tilde(&path);
        choices.push(SoundChoice {
            value,
            label: name,
            subtitle: parent,
            spec: SoundSpec::File(path),
        });
    }

    choices
}

pub fn run_rofi_sound_picker(choices: &[SoundChoice], current: &str) -> Result<Option<SoundChoice>> {
    if choices.is_empty() {
        return Ok(None);
    }
    let current_spec = SoundSpec::parse(current);
    let mut input = String::new();
    for choice in choices {
        let marker = if choice.spec == current_spec { "* " } else { "  " };
        input.push_str(&format!("{marker}{}  ({})\n", choice.label, choice.subtitle));
    }

    let mut child = Command::new("rofi")
        .args(["-dmenu", "-i", "-p", "tack sound", "-format", "i"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed spawning `rofi` for sound picker")?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .context("failed writing sound options to `rofi`")?;
    }

    let output = child
        .wait_with_output()
        .context("failed waiting for `rofi`")?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Ok(None);
    }
    let idx: usize = text
        .parse()
        .with_context(|| format!("unexpected rofi index `{text}`"))?;
    Ok(choices.get(idx).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sound_spec_parse_and_display_handles_presets_and_paths() {
        assert_eq!(SoundSpec::parse("builtin"), SoundSpec::BuiltinShutter);
        assert_eq!(SoundSpec::parse("default"), SoundSpec::BuiltinShutter);
        assert_eq!(SoundSpec::parse("soft"), SoundSpec::BuiltinSoft);
        assert_eq!(SoundSpec::parse("none"), SoundSpec::None);
        assert_eq!(SoundSpec::parse("OFF"), SoundSpec::None);
        assert_eq!(SoundSpec::BuiltinShutter.display_name(), "builtin");
        assert_eq!(SoundSpec::BuiltinSoft.display_name(), "soft");
        assert_eq!(SoundSpec::None.display_name(), "muted");

        let custom = SoundSpec::parse("/tmp/camera-click.wav");
        assert_eq!(custom, SoundSpec::File(PathBuf::from("/tmp/camera-click.wav")));
        assert_eq!(custom.display_name(), "camera-click.wav");
    }

    #[test]
    fn synthesized_wavs_have_valid_riff_headers_and_non_silent_pcm() {
        for wav in [synthesize_shutter_wav(), synthesize_soft_wav()] {
            assert!(wav.len() > 44);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..16], b"WAVEfmt ");
            assert_eq!(&wav[36..40], b"data");
            let samples = wav[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes(*c))
                .collect::<Vec<_>>();
            let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(peak > 5000, "expected audible PCM peak, got {peak}");
        }
    }

    #[test]
    fn ensure_sound_file_writes_and_caches_builtin_wav() {
        let dir = tempdir().unwrap();
        let path = ensure_sound_file(&SoundSpec::BuiltinShutter, dir.path())
            .unwrap()
            .unwrap();
        assert!(path.is_file());
        assert_eq!(fs::read(&path).unwrap(), synthesize_shutter_wav());
        assert_eq!(
            ensure_sound_file(&SoundSpec::None, dir.path()).unwrap(),
            None
        );
        assert!(
            ensure_sound_file(&SoundSpec::File(dir.path().join("missing.wav")), dir.path()).is_err()
        );
    }

    #[test]
    fn discover_sounds_includes_presets_and_filters_audio_extensions() {
        let dir = tempdir().unwrap();
        let wav = dir.path().join("click.wav");
        let mp3 = dir.path().join("ping.mp3");
        let txt = dir.path().join("readme.txt");
        fs::write(&wav, b"wav").unwrap();
        fs::write(&mp3, b"mp3").unwrap();
        fs::write(&txt, b"txt").unwrap();

        let list = discover_sounds("builtin", &[dir.path().to_path_buf()]);
        let labels: Vec<&str> = list.iter().map(|c| c.label.as_str()).collect();
        assert!(labels[0].contains("Camera Shutter"));
        assert!(labels[1].contains("Soft Pop"));
        assert!(labels[2].contains("Muted"));
        assert!(labels.contains(&"click.wav"));
        assert!(labels.contains(&"ping.mp3"));
        assert!(!labels.contains(&"readme.txt"));
    }
}
