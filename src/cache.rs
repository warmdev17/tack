use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use image::ImageFormat;
use image::imageops::FilterType;

use crate::clipboard::{detect_image_mime, read_wl_paste_image};
use crate::config::Config;
use crate::model::{HistoryItem, ItemSource};
use crate::sources::cliphist::decode_cliphist_entry;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheStats {
    pub thumb_files: usize,
    pub export_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneReport {
    pub removed_files: usize,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct CacheManager {
    pub root: PathBuf,
    pub thumb_size: u32,
    pub max_bytes: u64,
}

impl CacheManager {
    pub fn new(root: PathBuf, thumb_size: u32, cache_max_mb: u64) -> Self {
        Self {
            root,
            thumb_size: thumb_size.max(32),
            max_bytes: cache_max_mb.saturating_mul(1024 * 1024),
        }
    }

    pub fn from_config(config: &Config) -> Self {
        Self::new(Config::cache_root(), config.thumb_size, config.cache_max_mb)
    }

    pub fn thumbs_dir(&self) -> PathBuf {
        self.root.join("thumbs")
    }

    pub fn exports_dir(&self) -> PathBuf {
        self.root.join("exports")
    }

    pub fn thumb_path_for(&self, item: &HistoryItem) -> PathBuf {
        let filename = match &item.source {
            ItemSource::Saved { path, mtime } => {
                let nanos = mtime
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let size = item.size_bytes.unwrap_or(0);
                let mut hasher = blake3::Hasher::new();
                hasher.update(path.to_string_lossy().as_bytes());
                hasher.update(&nanos.to_le_bytes());
                hasher.update(&size.to_le_bytes());
                hasher.update(&self.thumb_size.to_le_bytes());
                let hex = hasher.finalize().to_hex();
                format!("file_{}.png", &hex[..24])
            }
            ItemSource::Clipboard {
                cliphist_id: Some(id),
                ..
            } => format!("clip_{id}.png"),
            ItemSource::Clipboard {
                cliphist_id: None, ..
            } => "clip_live.png".to_string(),
            ItemSource::Video { path, mtime } => {
                let nanos = mtime
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let size = item.size_bytes.unwrap_or(0);
                let mut hasher = blake3::Hasher::new();
                hasher.update(b"video:");
                hasher.update(path.to_string_lossy().as_bytes());
                hasher.update(&nanos.to_le_bytes());
                hasher.update(&size.to_le_bytes());
                hasher.update(&self.thumb_size.to_le_bytes());
                let hex = hasher.finalize().to_hex();
                format!("video_{}.png", &hex[..24])
            }
        };
        self.thumbs_dir().join(filename)
    }

    pub fn get_cached_thumb(&self, item: &HistoryItem) -> Option<PathBuf> {
        if item.id == "clip:live" {
            return None;
        }
        let path = self.thumb_path_for(item);
        let meta = fs::metadata(&path).ok()?;
        if meta.is_file() && meta.len() > 0 {
            Some(path)
        } else {
            None
        }
    }

    pub fn ensure_thumb_with_loader<F>(
        &self,
        item: &HistoryItem,
        load_bytes: F,
    ) -> Result<PathBuf>
    where
        F: FnOnce() -> Result<Vec<u8>>,
    {
        if let Some(existing) = self.get_cached_thumb(item) {
            return Ok(existing);
        }

        let png_bytes = if let ItemSource::Video { path, .. } = &item.source
            && !item.is_gif_video()
        {
            crate::record::extract_video_thumb_png(path, self.thumb_size)?
        } else {
            let raw = load_bytes()?;
            let img = image::load_from_memory(&raw)
                .with_context(|| format!("failed decoding image for thumbnail {}", item.id))?;
            let thumb = img.resize(self.thumb_size, self.thumb_size, FilterType::Triangle);

            let mut buf = Vec::new();
            thumb
                .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
                .context("failed encoding PNG thumbnail")?;
            buf
        };

        let target = self.thumb_path_for(item);
        write_atomic(&target, &png_bytes)?;
        Ok(target)
    }

    pub fn ensure_thumb(&self, item: &HistoryItem) -> Result<PathBuf> {
        self.ensure_thumb_with_loader(item, || load_source_bytes(item))
    }

    pub fn load_or_generate_thumb_rgba_with_loader<F>(
        &self,
        item: &HistoryItem,
        load_bytes: F,
    ) -> Result<ThumbRgba>
    where
        F: FnOnce() -> Result<Vec<u8>>,
    {
        if let Some(existing) = self.get_cached_thumb(item)
            && let Ok(bytes) = fs::read(&existing)
            && let Ok(img) = image::load_from_memory(&bytes)
        {
            let rgba_img = img.to_rgba8();
            let (width, height) = rgba_img.dimensions();
            return Ok(ThumbRgba {
                width,
                height,
                rgba: rgba_img.into_raw(),
            });
        }

        if let ItemSource::Video { path, .. } = &item.source
            && !item.is_gif_video()
        {
            let png_bytes = crate::record::extract_video_thumb_png(path, self.thumb_size)?;
            let target = self.thumb_path_for(item);
            let _ = write_atomic(&target, &png_bytes);
            let img = image::load_from_memory(&png_bytes)
                .with_context(|| format!("failed decoding video thumbnail {}", item.id))?;
            let rgba_img = img.to_rgba8();
            let (width, height) = rgba_img.dimensions();
            return Ok(ThumbRgba {
                width,
                height,
                rgba: rgba_img.into_raw(),
            });
        }

        let raw = load_bytes()?;
        let img = image::load_from_memory(&raw)
            .with_context(|| format!("failed decoding image for thumbnail {}", item.id))?;
        let thumb = img.resize(self.thumb_size, self.thumb_size, FilterType::Triangle);

        let mut png_bytes = Vec::new();
        thumb
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .context("failed encoding PNG thumbnail")?;

        let target = self.thumb_path_for(item);
        let _ = write_atomic(&target, &png_bytes);

        let rgba_img = thumb.to_rgba8();
        let (width, height) = rgba_img.dimensions();
        Ok(ThumbRgba {
            width,
            height,
            rgba: rgba_img.into_raw(),
        })
    }

    pub fn load_or_generate_thumb_rgba(&self, item: &HistoryItem) -> Result<ThumbRgba> {
        self.load_or_generate_thumb_rgba_with_loader(item, || load_source_bytes(item))
    }

    pub fn materialize_export_with_loader<F>(
        &self,
        item: &HistoryItem,
        load_bytes: F,
    ) -> Result<PathBuf>
    where
        F: FnOnce() -> Result<Vec<u8>>,
    {
        if let Some(path) = item.file_path() {
            return Ok(path.to_path_buf());
        }

        let ext = item
            .format
            .as_deref()
            .filter(|f| !f.is_empty())
            .unwrap_or("png");
        let name = match item.cliphist_id() {
            Some(id) => format!("clip_{id}.{ext}"),
            None => format!("clip_live.{ext}"),
        };
        let target = self.exports_dir().join(name);
        if item.cliphist_id().is_some()
            && let Ok(meta) = fs::metadata(&target)
            && meta.is_file()
            && meta.len() > 0
        {
            return Ok(target);
        }

        let bytes = load_bytes()?;
        let final_target = if item.format.is_none() {
            let mime = detect_image_mime(&bytes);
            let detected_ext = mime.strip_prefix("image/").unwrap_or("png");
            match item.cliphist_id() {
                Some(id) => self.exports_dir().join(format!("clip_{id}.{detected_ext}")),
                None => self.exports_dir().join(format!("clip_live.{detected_ext}")),
            }
        } else {
            target
        };

        write_atomic(&final_target, &bytes)?;
        Ok(final_target)
    }

    pub fn materialize_export(&self, item: &HistoryItem) -> Result<PathBuf> {
        self.materialize_export_with_loader(item, || load_source_bytes(item))
    }

    pub fn stats(&self) -> Result<CacheStats> {
        let (thumbs, thumb_bytes) = dir_entries_stats(&self.thumbs_dir())?;
        let (exports, export_bytes) = dir_entries_stats(&self.exports_dir())?;
        Ok(CacheStats {
            thumb_files: thumbs.len(),
            export_files: exports.len(),
            total_bytes: thumb_bytes + export_bytes,
        })
    }

    pub fn prune(&self) -> Result<PruneReport> {
        let (mut all_files, mut total_bytes) = dir_entries_stats(&self.thumbs_dir())?;
        let (export_files, export_bytes) = dir_entries_stats(&self.exports_dir())?;
        all_files.extend(export_files);
        total_bytes += export_bytes;

        if total_bytes <= self.max_bytes {
            return Ok(PruneReport {
                removed_files: 0,
                freed_bytes: 0,
            });
        }

        // Oldest modified first
        all_files.sort_by_key(|entry| entry.mtime);

        let mut removed_files = 0;
        let mut freed_bytes = 0;
        for entry in all_files {
            if total_bytes <= self.max_bytes {
                break;
            }
            if fs::remove_file(&entry.path).is_ok() {
                total_bytes = total_bytes.saturating_sub(entry.len);
                removed_files += 1;
                freed_bytes += entry.len;
            }
        }

        Ok(PruneReport {
            removed_files,
            freed_bytes,
        })
    }

    pub fn clear(&self) -> Result<PruneReport> {
        let mut removed_files = 0;
        let mut freed_bytes = 0;
        for dir in [self.thumbs_dir(), self.exports_dir()] {
            let (files, _) = dir_entries_stats(&dir)?;
            for entry in files {
                if fs::remove_file(&entry.path).is_ok() {
                    removed_files += 1;
                    freed_bytes += entry.len;
                }
            }
        }
        Ok(PruneReport {
            removed_files,
            freed_bytes,
        })
    }
}

pub fn load_source_bytes(item: &HistoryItem) -> Result<Vec<u8>> {
    match &item.source {
        ItemSource::Saved { path, .. } | ItemSource::Video { path, .. } => {
            fs::read(path).with_context(|| format!("failed reading file {}", path.display()))
        }
        ItemSource::Clipboard {
            cliphist_id: Some(id),
            ..
        } => decode_cliphist_entry(*id),
        ItemSource::Clipboard {
            cliphist_id: None,
            live_mime,
        } => read_wl_paste_image(live_mime.as_deref().unwrap_or("image/png")),
    }
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed creating cache dir {}", parent.display()))?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("item.png");
    let tmp = target.with_file_name(format!(".{file_name}.{pid}.{seq}.tmp"));
    fs::write(&tmp, bytes)
        .with_context(|| format!("failed writing temp cache file {}", tmp.display()))?;
    fs::rename(&tmp, target).with_context(|| {
        let _ = fs::remove_file(&tmp);
        format!("failed renaming cache file to {}", target.display())
    })?;
    Ok(())
}

struct DirFileEntry {
    path: PathBuf,
    len: u64,
    mtime: SystemTime,
}

fn dir_entries_stats(dir: &Path) -> Result<(Vec<DirFileEntry>, u64)> {
    if !dir.exists() {
        return Ok((Vec::new(), 0));
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    for res in fs::read_dir(dir)? {
        let Ok(entry) = res else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".tmp") {
            continue;
        }
        let len = meta.len();
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        total += len;
        entries.push(DirFileEntry { path, len, mtime });
    }
    Ok((entries, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, GenericImageView, RgbaImage};
    use std::sync::atomic::AtomicUsize;
    use std::thread;
    use std::time::Duration;
    use tempfile::tempdir;

    fn make_png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgba8(RgbaImage::new(w, h));
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        buf
    }

    fn saved_item(path: PathBuf, secs: u64, size: u64) -> HistoryItem {
        HistoryItem {
            id: format!("file:{}", path.file_name().unwrap().to_string_lossy()),
            source: ItemSource::Saved {
                path,
                mtime: UNIX_EPOCH + Duration::from_secs(secs),
            },
            label: "shot.png".to_string(),
            size_bytes: Some(size),
            format: Some("png".to_string()),
            dimensions: None,
            timestamp: Some(secs as i64),
            also_in_clipboard: None,
            duration_secs: None,
        }
    }

    fn clip_item(id: u64) -> HistoryItem {
        HistoryItem {
            id: format!("clip:{id}"),
            source: ItemSource::Clipboard {
                cliphist_id: Some(id),
                live_mime: None,
            },
            label: format!("clip #{id}"),
            size_bytes: Some(100),
            format: Some("png".to_string()),
            dimensions: Some((640, 480)),
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        }
    }

    #[test]
    fn ensure_thumb_resizes_atomically_and_hits_cache_on_repeat() {
        let dir = tempdir().unwrap();
        let cache = CacheManager::new(dir.path().to_path_buf(), 320, 200);
        let item = clip_item(42);
        let png = make_png_bytes(640, 480);

        let calls = AtomicUsize::new(0);
        let thumb_path = cache
            .ensure_thumb_with_loader(&item, || {
                calls.fetch_add(1, Ordering::Relaxed);
                Ok(png.clone())
            })
            .unwrap();

        assert!(thumb_path.exists());
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let decoded = image::open(&thumb_path).unwrap();
        assert_eq!(decoded.dimensions(), (320, 240));

        // Repeat call hits cache without invoking loader
        let thumb_path_2 = cache
            .ensure_thumb_with_loader(&item, || {
                calls.fetch_add(1, Ordering::Relaxed);
                Ok(Vec::new())
            })
            .unwrap();
        assert_eq!(thumb_path, thumb_path_2);
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        // No .tmp files left behind
        for entry in fs::read_dir(cache.thumbs_dir()).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(!name.ends_with(".tmp"), "leftover tmp file: {name}");
        }
    }

    #[test]
    fn load_or_generate_thumb_rgba_caches_and_returns_valid_rgba() {
        let dir = tempdir().unwrap();
        let cache = CacheManager::new(dir.path().to_path_buf(), 320, 200);
        let item = clip_item(99);
        let png = make_png_bytes(640, 360);

        let calls = AtomicUsize::new(0);
        let first = cache
            .load_or_generate_thumb_rgba_with_loader(&item, || {
                calls.fetch_add(1, Ordering::Relaxed);
                Ok(png.clone())
            })
            .unwrap();
        assert_eq!((first.width, first.height), (320, 180));
        assert_eq!(first.rgba.len(), (320 * 180 * 4) as usize);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(cache.thumb_path_for(&item).is_file());

        let second = cache
            .load_or_generate_thumb_rgba_with_loader(&item, || {
                calls.fetch_add(1, Ordering::Relaxed);
                Ok(Vec::new())
            })
            .unwrap();
        assert_eq!(second, first);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn saved_thumb_key_changes_when_mtime_or_size_changes() {
        let dir = tempdir().unwrap();
        let cache = CacheManager::new(dir.path().to_path_buf(), 320, 200);
        let path = PathBuf::from("/tmp/a.png");

        let p1 = cache.thumb_path_for(&saved_item(path.clone(), 100, 500));
        let p2 = cache.thumb_path_for(&saved_item(path.clone(), 101, 500));
        let p3 = cache.thumb_path_for(&saved_item(path, 100, 501));

        assert_ne!(p1, p2);
        assert_ne!(p1, p3);
    }

    #[test]
    fn materialize_export_writes_clip_and_returns_saved_directly() {
        let dir = tempdir().unwrap();
        let cache = CacheManager::new(dir.path().to_path_buf(), 320, 200);

        let clip = clip_item(77);
        let png = make_png_bytes(10, 10);
        let exported = cache
            .materialize_export_with_loader(&clip, || Ok(png.clone()))
            .unwrap();
        assert_eq!(exported, cache.exports_dir().join("clip_77.png"));
        assert_eq!(fs::read(&exported).unwrap(), png);

        let saved_path = dir.path().join("orig.png");
        fs::write(&saved_path, b"raw").unwrap();
        let saved = saved_item(saved_path.clone(), 10, 3);
        let out = cache
            .materialize_export_with_loader(&saved, || panic!("should not call loader"))
            .unwrap();
        assert_eq!(out, saved_path);
    }

    #[test]
    fn prune_evicts_oldest_files_and_clear_removes_all() {
        let dir = tempdir().unwrap();
        let cache = CacheManager {
            root: dir.path().to_path_buf(),
            thumb_size: 320,
            max_bytes: 150,
        };
        fs::create_dir_all(cache.thumbs_dir()).unwrap();
        fs::create_dir_all(cache.exports_dir()).unwrap();

        let old_file = cache.thumbs_dir().join("old.png");
        fs::write(&old_file, vec![1u8; 100]).unwrap();
        thread::sleep(Duration::from_millis(20));
        let new_file = cache.exports_dir().join("new.png");
        fs::write(&new_file, vec![2u8; 100]).unwrap();

        let stats = cache.stats().unwrap();
        assert_eq!(stats.thumb_files, 1);
        assert_eq!(stats.export_files, 1);
        assert_eq!(stats.total_bytes, 200);

        let pruned = cache.prune().unwrap();
        assert_eq!(pruned.removed_files, 1);
        assert!(!old_file.exists());
        assert!(new_file.exists());

        let cleared = cache.clear().unwrap();
        assert_eq!(cleared.removed_files, 1);
        assert_eq!(cache.stats().unwrap().total_bytes, 0);
    }
}
