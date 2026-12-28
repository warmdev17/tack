use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::cache::{CacheManager, load_source_bytes};
use crate::clipboard;
use crate::config::Config;
use crate::model::{HistoryItem, ItemSource};
use crate::sources::cliphist::delete_cliphist_entry;
use crate::sources::saved::{item_from_saved_path, resolve_saved_id};
use crate::sources::videos::{item_from_video_path, resolve_video_id};

#[derive(Debug, Clone)]
pub enum ResolvedTarget {
    Item(HistoryItem),
    DirectFile(PathBuf),
}

pub fn resolve_item_or_path(config: &Config, target: &str) -> Result<ResolvedTarget> {
    if target.starts_with("file:") {
        let Some(path) = resolve_saved_id(&config.save_dir, target) else {
            bail!(
                "saved screenshot `{target}` not found in {}",
                config.save_dir.display()
            );
        };
        return Ok(ResolvedTarget::Item(item_from_saved_path(&path)?));
    }

    if target.starts_with("video:") {
        let Some(path) = resolve_video_id(&config.record_dir, target) else {
            bail!(
                "recording `{target}` not found in {}",
                config.record_dir.display()
            );
        };
        return Ok(ResolvedTarget::Item(item_from_video_path(&path)?));
    }

    if let Some(raw_id) = target.strip_prefix("clip:") {
        if raw_id == "live" {
            return Ok(ResolvedTarget::Item(HistoryItem {
                id: "clip:live".to_string(),
                source: ItemSource::Clipboard {
                    cliphist_id: None,
                    live_mime: Some("image/png".to_string()),
                },
                label: "clipboard (live)".to_string(),
                size_bytes: None,
                format: Some("png".to_string()),
                dimensions: None,
                timestamp: None,
                also_in_clipboard: None,
                duration_secs: None,
            }));
        }
        let clip_id: u64 = raw_id
            .parse()
            .with_context(|| format!("invalid clipboard id `{target}`"))?;
        return Ok(ResolvedTarget::Item(HistoryItem {
            id: format!("clip:{clip_id}"),
            source: ItemSource::Clipboard {
                cliphist_id: Some(clip_id),
                live_mime: None,
            },
            label: format!("clip #{clip_id}"),
            size_bytes: None,
            format: None,
            dimensions: None,
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        }));
    }

    if let Ok(clip_id) = target.parse::<u64>() {
        return Ok(ResolvedTarget::Item(HistoryItem {
            id: format!("clip:{clip_id}"),
            source: ItemSource::Clipboard {
                cliphist_id: Some(clip_id),
                live_mime: None,
            },
            label: format!("clip #{clip_id}"),
            size_bytes: None,
            format: None,
            dimensions: None,
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        }));
    }

    let path = Config::expand_tilde(target);
    if path.is_file() {
        return Ok(ResolvedTarget::DirectFile(path));
    }

    let in_save_dir = config.save_dir.join(target);
    if in_save_dir.is_file() {
        return Ok(ResolvedTarget::Item(item_from_saved_path(&in_save_dir)?));
    }

    let in_record_dir = config.record_dir.join(target);
    if in_record_dir.is_file() {
        return Ok(ResolvedTarget::Item(item_from_video_path(&in_record_dir)?));
    }

    bail!("target `{target}` is neither a known item ID nor an existing file");
}

pub fn load_item_bytes(item: &HistoryItem) -> Result<Vec<u8>> {
    load_source_bytes(item)
}

pub fn copy_item(item: &HistoryItem) -> Result<String> {
    if let Some(path) = item.video_path() {
        clipboard::copy_file_uri(path)?;
        return Ok(format!("Copied file URI for {}", item.label));
    }
    let bytes = load_item_bytes(item)?;
    let mime = clipboard::copy_image_bytes(&bytes)?;
    Ok(format!("Copied {} ({mime}) to clipboard", item.label))
}

pub fn copy_target(config: &Config, target: &str) -> Result<String> {
    match resolve_item_or_path(config, target)? {
        ResolvedTarget::Item(item) => copy_item(&item),
        ResolvedTarget::DirectFile(path) => {
            let bytes = fs::read(&path)
                .with_context(|| format!("failed reading image {}", path.display()))?;
            let mime = clipboard::copy_image_bytes(&bytes)?;
            Ok(format!("Copied {} ({mime}) to clipboard", path.display()))
        }
    }
}

pub fn copy_item_path(item: &HistoryItem, cache: &CacheManager) -> Result<PathBuf> {
    let path = cache.materialize_export(item)?;
    let text = path.to_string_lossy();
    clipboard::copy_text(&text)?;
    Ok(path)
}

pub fn copy_multiple_paths(items: &[HistoryItem], cache: &CacheManager) -> Result<usize> {
    let mut paths = Vec::with_capacity(items.len());
    for item in items {
        let p = cache.materialize_export(item)?;
        paths.push(p.to_string_lossy().into_owned());
    }
    if paths.is_empty() {
        return Ok(0);
    }
    clipboard::copy_text(&paths.join("\n"))?;
    Ok(paths.len())
}

pub fn ocr_item(item: &HistoryItem, lang: &str, copy: bool) -> Result<String> {
    let bytes = load_item_bytes(item)?;
    let text = crate::ocr::ocr_image_bytes(&bytes, lang)?;
    if copy {
        clipboard::copy_text(&text)?;
    }
    Ok(text)
}

/// Launch the configured external annotation editor (e.g. `swappy`) with `-f <input> -o <dest>`.
/// Returns `Ok(Some(dest))` if the user saved an annotated image (also copied to clipboard).
pub fn edit_in_external_editor(
    item: &HistoryItem,
    config: &Config,
    cache: &CacheManager,
) -> Result<Option<PathBuf>> {
    let input = cache.materialize_export(item)?;
    let dest = config.next_capture_path();
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed creating save directory {}", parent.display()))?;
    }

    let status = Command::new(&config.editor_cmd)
        .arg("-f")
        .arg(&input)
        .arg("-o")
        .arg(&dest)
        .status()
        .with_context(|| format!("failed spawning external editor `{}`", config.editor_cmd))?;

    if !status.success() {
        return Ok(None);
    }
    if let Ok(meta) = fs::metadata(&dest)
        && meta.is_file()
        && meta.len() > 0
    {
        if let Ok(bytes) = fs::read(&dest) {
            let _ = clipboard::copy_image_bytes(&bytes);
        }
        return Ok(Some(dest));
    }
    Ok(None)
}

pub fn save_clip_item(
    item: &HistoryItem,
    config: &Config,
    output: Option<PathBuf>,
) -> Result<PathBuf> {
    if let Some(existing) = item.saved_path() {
        return Ok(existing.to_path_buf());
    }
    let bytes = load_item_bytes(item)?;
    let mime = clipboard::detect_image_mime(&bytes);
    let ext = mime.strip_prefix("image/").unwrap_or("png");
    let dest = output.unwrap_or_else(|| config.next_capture_path_with_ext(ext));
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed creating save directory {}", parent.display()))?;
    }
    fs::write(&dest, &bytes)
        .with_context(|| format!("failed writing saved image {}", dest.display()))?;
    Ok(dest)
}

pub fn open_video_player(path: &Path, config: &Config) -> Result<()> {
    let player = config.video_player.trim();
    let program = if player.is_empty() { "mpv" } else { player };

    let mut cmd = Command::new(program);
    if program == "mpv" || program.ends_with("/mpv") {
        cmd.arg("--loop-file=inf");
    }
    cmd.arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if let Ok(mut child) = cmd.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        return Ok(());
    }
    let mut fallback = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("failed opening video with `{program}` or `xdg-open`"))?;
    std::thread::spawn(move || {
        let _ = fallback.wait();
    });
    Ok(())
}

pub fn export_video_to_gif(item: &HistoryItem, config: &Config) -> Result<PathBuf> {
    let Some(input) = item.video_path() else {
        bail!("selected item is not a video");
    };
    if item.is_gif_video() {
        return Ok(input.to_path_buf());
    }
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("recording");
    let parent = input.parent().unwrap_or(&config.record_dir);
    let mut output = parent.join(format!("{stem}.gif"));
    if output.exists() {
        for idx in 1..1000 {
            let candidate = parent.join(format!("{stem}-{idx}.gif"));
            if !candidate.exists() {
                output = candidate;
                break;
            }
        }
    }
    crate::record::convert_video_to_gif(input, &output, config.gif_fps, config.gif_max_width)?;
    if config.record_copy_to_clipboard {
        let _ = clipboard::copy_file_uri(&output);
    }
    Ok(output)
}

pub fn delete_item(item: &HistoryItem, config: &Config, permanent: bool) -> Result<()> {
    match &item.source {
        ItemSource::Saved { path, .. } | ItemSource::Video { path, .. } => {
            if config.delete_to_trash && !permanent {
                trash::delete(path)
                    .with_context(|| format!("failed moving {} to trash", path.display()))?;
            } else {
                fs::remove_file(path)
                    .with_context(|| format!("failed deleting {}", path.display()))?;
            }
            Ok(())
        }
        ItemSource::Clipboard {
            cliphist_id: Some(id),
            ..
        } => delete_cliphist_entry(*id),
        ItemSource::Clipboard {
            cliphist_id: None, ..
        } => bail!("cannot delete unstored live clipboard entry"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::tempdir;

    #[test]
    fn resolve_item_or_path_handles_ids_and_files() {
        let dir = tempdir().unwrap();
        let shot = dir.path().join("shot.png");
        fs::write(&shot, b"\x89PNG\r\n\x1a\n").unwrap();

        let cfg = Config {
            save_dir: dir.path().to_path_buf(),
            ..Config::default()
        };

        assert!(matches!(
            resolve_item_or_path(&cfg, "file:shot.png").unwrap(),
            ResolvedTarget::Item(i) if i.id == "file:shot.png"
        ));
        assert!(matches!(
            resolve_item_or_path(&cfg, "clip:123").unwrap(),
            ResolvedTarget::Item(i) if i.id == "clip:123"
        ));
        assert!(matches!(
            resolve_item_or_path(&cfg, shot.to_str().unwrap()).unwrap(),
            ResolvedTarget::DirectFile(p) if p == shot
        ));
        assert!(resolve_item_or_path(&cfg, "file:missing.png").is_err());
    }

    #[test]
    fn save_clip_item_writes_file_and_delete_permanent_removes_it() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("source.png");
        fs::write(&src, b"\x89PNG\r\n\x1a\nhello").unwrap();
        let item = HistoryItem {
            id: "file:source.png".to_string(),
            source: ItemSource::Saved {
                path: src.clone(),
                mtime: UNIX_EPOCH + Duration::from_secs(10),
            },
            label: "source.png".to_string(),
            size_bytes: Some(13),
            format: Some("png".to_string()),
            dimensions: None,
            timestamp: Some(10),
            also_in_clipboard: None,
            duration_secs: None,
        };
        let cfg = Config {
            save_dir: dir.path().join("nested_out"),
            delete_to_trash: true,
            ..Config::default()
        };

        // Saved item returns its existing path from save_clip_item
        assert_eq!(save_clip_item(&item, &cfg, None).unwrap(), src);

        // Permanent delete removes it
        delete_item(&item, &cfg, true).unwrap();
        assert!(!src.exists());
    }
}
