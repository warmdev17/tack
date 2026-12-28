use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::model::{HistoryItem, ItemSource};

const ALLOWED_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp"];

pub fn is_supported_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| ALLOWED_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Non-recursively scan `dir` for image files using filesystem metadata only.
pub fn scan_saved_dir(dir: &Path) -> Result<Vec<HistoryItem>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let entries = fs::read_dir(dir)
        .with_context(|| format!("failed reading screenshot directory {}", dir.display()))?;

    let mut items = Vec::new();
    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || !is_supported_image_ext(&path) {
            continue;
        }
        let Some(filename) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        let ts = mtime
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs() as i64);
        let fmt = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase());

        items.push(HistoryItem {
            id: format!("file:{filename}"),
            source: ItemSource::Saved { path, mtime },
            label: filename,
            size_bytes: Some(meta.len()),
            format: fmt,
            dimensions: None,
            timestamp: ts,
            also_in_clipboard: None,
            duration_secs: None,
        });
    }

    items.sort_by(|a, b| {
        b.mtime_nanos()
            .cmp(&a.mtime_nanos())
            .then_with(|| b.label.cmp(&a.label))
    });
    Ok(items)
}

/// Resolve a `file:<filename>` ID safely inside `dir`, rejecting path traversal.
pub fn resolve_saved_id(dir: &Path, id: &str) -> Option<PathBuf> {
    let name = id.strip_prefix("file:")?;
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return None;
    }
    let path = dir.join(name);
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

pub fn item_from_saved_path(path: &Path) -> Result<HistoryItem> {
    let meta = fs::metadata(path)
        .with_context(|| format!("failed reading metadata for {}", path.display()))?;
    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    let ts = mtime
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64);
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("screenshot.png")
        .to_string();
    let fmt = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());

    Ok(HistoryItem {
        id: format!("file:{filename}"),
        source: ItemSource::Saved {
            path: path.to_path_buf(),
            mtime,
        },
        label: filename,
        size_bytes: Some(meta.len()),
        format: fmt,
        dimensions: None,
        timestamp: ts,
        also_in_clipboard: None,
        duration_secs: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;
    use tempfile::tempdir;

    #[test]
    fn scan_saved_dir_filters_extensions_and_sorts_newest_first() {
        let dir = tempdir().unwrap();
        let older = dir.path().join("older.png");
        let newer = dir.path().join("newer.JPG");
        let ignored_txt = dir.path().join("notes.txt");
        let subdir = dir.path().join("nested.png");

        fs::write(&older, b"a").unwrap();
        thread::sleep(Duration::from_millis(20));
        fs::write(&newer, b"bb").unwrap();
        fs::write(&ignored_txt, b"text").unwrap();
        fs::create_dir(&subdir).unwrap();

        let items = scan_saved_dir(dir.path()).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "file:newer.JPG");
        assert_eq!(items[1].id, "file:older.png");
        assert_eq!(items[1].size_bytes, Some(1));
    }

    #[test]
    fn scan_missing_dir_returns_empty_vec() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        assert!(scan_saved_dir(&missing).unwrap().is_empty());
    }

    #[test]
    fn resolve_saved_id_blocks_path_traversal() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("ok.png"), b"ok").unwrap();
        assert_eq!(
            resolve_saved_id(dir.path(), "file:ok.png"),
            Some(dir.path().join("ok.png"))
        );
        assert_eq!(resolve_saved_id(dir.path(), "file:../ok.png"), None);
        assert_eq!(resolve_saved_id(dir.path(), "file:sub/ok.png"), None);
        assert_eq!(resolve_saved_id(dir.path(), "file:."), None);
        assert_eq!(resolve_saved_id(dir.path(), "clip:1"), None);
    }
}
