use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Local;
use serde::{Deserialize, Deserializer, Serialize};

use crate::cli::BackendChoice;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(deserialize_with = "deserialize_tilde_path")]
    pub save_dir: PathBuf,
    pub filename_format: String,
    pub capture_backend: BackendChoice,
    pub all_recent_clip_count: usize,
    pub thumb_size: u32,
    pub cache_max_mb: u64,
    pub rofi_default_limit: usize,
    pub copy_closes_gui: bool,
    pub delete_to_trash: bool,
    pub sound: String,
    pub notify: bool,
    pub freeze_region: bool,
    pub overlay_mode: bool,
    pub dedup_all: bool,
    pub ocr_lang: String,
    pub editor_cmd: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            save_dir: default_save_dir(),
            filename_format: "Screenshot-%Y-%m-%d-%H-%M-%S.png".to_string(),
            capture_backend: BackendChoice::Auto,
            all_recent_clip_count: 15,
            thumb_size: 320,
            cache_max_mb: 200,
            rofi_default_limit: 50,
            copy_closes_gui: true,
            delete_to_trash: true,
            sound: "builtin".to_string(),
            notify: true,
            freeze_region: true,
            overlay_mode: true,
            dedup_all: true,
            ocr_lang: "eng+vie".to_string(),
            editor_cmd: "swappy".to_string(),
        }
    }
}

fn default_save_dir() -> PathBuf {
    dirs::picture_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Pictures")
        })
        .join("Screenshots")
}

fn deserialize_tilde_path<'de, D>(deserializer: D) -> std::result::Result<PathBuf, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    Ok(Config::expand_tilde(&raw))
}

impl Config {
    pub fn config_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(".config")
            })
            .join("tack")
            .join("config.toml")
    }

    pub fn cache_root() -> PathBuf {
        dirs::cache_dir()
            .unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(".cache")
            })
            .join("tack")
    }

    pub fn state_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(".local")
                    .join("share")
            })
            .join("tack")
    }

    pub fn load() -> Result<Self> {
        Self::load_from_path(&Self::config_path())
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed reading config at {}", path.display()))?;
        let parsed: Self = toml::from_str(&raw)
            .with_context(|| format!("failed parsing TOML config at {}", path.display()))?;
        Ok(parsed)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to_path(&Self::config_path())
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed creating config dir {}", parent.display()))?;
        }
        let toml_text = toml::to_string_pretty(self).context("failed serializing config TOML")?;
        let tmp = path.with_file_name(format!(".config.{}.tmp", std::process::id()));
        fs::write(&tmp, toml_text)
            .with_context(|| format!("failed writing temp config at {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| {
            let _ = fs::remove_file(&tmp);
            format!("failed saving config to {}", path.display())
        })?;
        Ok(())
    }

    pub fn expand_tilde(input: &str) -> PathBuf {
        if input == "~" {
            return dirs::home_dir().unwrap_or_else(|| PathBuf::from("~"));
        }
        if let Some(rest) = input.strip_prefix("~/")
            && let Some(home) = dirs::home_dir()
        {
            return home.join(rest);
        }
        PathBuf::from(input)
    }

    /// Generate a collision-free capture destination inside `save_dir`.
    pub fn next_capture_path(&self) -> PathBuf {
        self.next_capture_path_with_ext("png")
    }

    pub fn next_capture_path_with_ext(&self, ext: &str) -> PathBuf {
        let now = Local::now();
        let formatted = now.format(&self.filename_format).to_string();
        let mut filename = if ext == "png" {
            formatted
        } else if let Some(stem) = formatted.strip_suffix(".png") {
            format!("{stem}.{ext}")
        } else {
            format!("{formatted}.{ext}")
        };
        let mut candidate = self.save_dir.join(&filename);
        if !candidate.exists() {
            return candidate;
        }
        let stem = Path::new(&filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Screenshot")
            .to_string();
        let suffix = Path::new(&filename)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or(ext)
            .to_string();
        for idx in 1..1000 {
            filename = format!("{stem}-{idx}.{suffix}");
            candidate = self.save_dir.join(&filename);
            if !candidate.exists() {
                return candidate;
            }
        }
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn missing_config_returns_expected_defaults() {
        let dir = tempdir().unwrap();
        let cfg = Config::load_from_path(&dir.path().join("missing.toml")).unwrap();
        assert_eq!(cfg.all_recent_clip_count, 15);
        assert_eq!(cfg.thumb_size, 320);
        assert_eq!(cfg.cache_max_mb, 200);
        assert_eq!(cfg.rofi_default_limit, 50);
        assert!(cfg.delete_to_trash);
        assert!(cfg.copy_closes_gui);
        assert!(cfg.notify);
        assert!(cfg.freeze_region);
        assert!(cfg.overlay_mode);
        assert!(cfg.dedup_all);
        assert_eq!(cfg.ocr_lang, "eng+vie");
        assert_eq!(cfg.editor_cmd, "swappy");
        assert_eq!(cfg.filename_format, "Screenshot-%Y-%m-%d-%H-%M-%S.png");
    }

    #[test]
    fn partial_toml_overrides_only_specified_fields() {
        let dir = tempdir().unwrap();
        let cfg_path = dir.path().join("config.toml");
        fs::write(
            &cfg_path,
            r#"
save_dir = "~/Pictures/CustomShots"
rofi_default_limit = 25
copy_closes_gui = false
"#,
        )
        .unwrap();

        let cfg = Config::load_from_path(&cfg_path).unwrap();
        assert_eq!(cfg.rofi_default_limit, 25);
        assert!(!cfg.copy_closes_gui);
        assert_eq!(cfg.thumb_size, 320);
        assert_eq!(cfg.all_recent_clip_count, 15);
        assert!(cfg.save_dir.ends_with("Pictures/CustomShots"));
        assert!(!cfg.save_dir.to_string_lossy().starts_with('~'));
    }

    #[test]
    fn expand_tilde_resolves_home_prefix() {
        let expanded = Config::expand_tilde("~/Pictures/Screenshots");
        if let Some(home) = dirs::home_dir() {
            assert_eq!(expanded, home.join("Pictures/Screenshots"));
        }
        assert_eq!(
            Config::expand_tilde("/tmp/screenshots"),
            PathBuf::from("/tmp/screenshots")
        );
    }

    #[test]
    fn next_capture_path_avoids_existing_collision() {
        let dir = tempdir().unwrap();
        let cfg = Config {
            save_dir: dir.path().to_path_buf(),
            filename_format: "FixedName.png".to_string(),
            ..Config::default()
        };
        let first = cfg.next_capture_path();
        assert_eq!(first, dir.path().join("FixedName.png"));
        fs::write(&first, b"x").unwrap();
        let second = cfg.next_capture_path();
        assert_eq!(second, dir.path().join("FixedName-1.png"));
    }

    #[test]
    fn save_and_load_roundtrip_preserves_sound_and_defaults() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("tack/config.toml");
        let cfg = Config {
            sound: "soft".to_string(),
            rofi_default_limit: 33,
            ..Config::default()
        };
        cfg.save_to_path(&path).unwrap();

        let loaded = Config::load_from_path(&path).unwrap();
        assert_eq!(loaded.sound, "soft");
        assert_eq!(loaded.rofi_default_limit, 33);
        assert_eq!(loaded.thumb_size, 320);
    }
}
