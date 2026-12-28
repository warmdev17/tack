use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::cli::SourceFilter;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ItemSource {
    Saved {
        path: PathBuf,
        #[serde(skip_serializing)]
        mtime: SystemTime,
    },
    Clipboard {
        cliphist_id: Option<u64>,
        live_mime: Option<String>,
    },
    Video {
        path: PathBuf,
        #[serde(skip_serializing)]
        mtime: SystemTime,
    },
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Saved,
    Clipboard,
    Video,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryItem {
    pub id: String,
    pub source: ItemSource,
    pub label: String,
    pub size_bytes: Option<u64>,
    pub format: Option<String>,
    pub dimensions: Option<(u32, u32)>,
    pub timestamp: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub also_in_clipboard: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u64>,
}

impl HistoryItem {
    pub fn source_kind(&self) -> SourceKind {
        match &self.source {
            ItemSource::Saved { .. } => SourceKind::Saved,
            ItemSource::Clipboard { .. } => SourceKind::Clipboard,
            ItemSource::Video { .. } => SourceKind::Video,
        }
    }

    pub fn source_badge(&self) -> &'static str {
        if self.is_saved_and_clipped() {
            return "SAVED · CLIP";
        }
        match self.source_kind() {
            SourceKind::Saved => "SAVED",
            SourceKind::Clipboard => "CLIP",
            SourceKind::Video => {
                if self
                    .format
                    .as_deref()
                    .is_some_and(|f| f.eq_ignore_ascii_case("gif"))
                {
                    "GIF"
                } else {
                    "VIDEO"
                }
            }
        }
    }

    pub fn is_saved(&self) -> bool {
        matches!(self.source, ItemSource::Saved { .. })
    }

    pub fn is_saved_and_clipped(&self) -> bool {
        self.is_saved() && self.also_in_clipboard.is_some()
    }

    pub fn is_clipboard(&self) -> bool {
        matches!(self.source, ItemSource::Clipboard { .. })
    }

    pub fn is_video(&self) -> bool {
        matches!(self.source, ItemSource::Video { .. })
    }

    pub fn is_gif_video(&self) -> bool {
        self.is_video()
            && self
                .format
                .as_deref()
                .is_some_and(|f| f.eq_ignore_ascii_case("gif"))
    }

    pub fn saved_path(&self) -> Option<&Path> {
        match &self.source {
            ItemSource::Saved { path, .. } => Some(path.as_path()),
            ItemSource::Clipboard { .. } | ItemSource::Video { .. } => None,
        }
    }

    pub fn video_path(&self) -> Option<&Path> {
        match &self.source {
            ItemSource::Video { path, .. } => Some(path.as_path()),
            ItemSource::Saved { .. } | ItemSource::Clipboard { .. } => None,
        }
    }

    pub fn file_path(&self) -> Option<&Path> {
        match &self.source {
            ItemSource::Saved { path, .. } | ItemSource::Video { path, .. } => Some(path.as_path()),
            ItemSource::Clipboard { .. } => None,
        }
    }

    pub fn cliphist_id(&self) -> Option<u64> {
        match &self.source {
            ItemSource::Clipboard { cliphist_id, .. } => *cliphist_id,
            ItemSource::Saved { .. } | ItemSource::Video { .. } => None,
        }
    }

    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(secs) = self.duration_secs {
            parts.push(crate::record::format_elapsed(secs));
        }
        if let Some((w, h)) = self.dimensions {
            parts.push(format!("{w}x{h}"));
        } else if let Some(fmt) = &self.format {
            parts.push(fmt.to_ascii_uppercase());
        }
        if let Some(bytes) = self.size_bytes {
            parts.push(human_size(bytes));
        }
        parts.push(self.source_badge().to_string());
        parts.join(" · ")
    }

    pub fn mtime_nanos(&self) -> u128 {
        match &self.source {
            ItemSource::Saved { mtime, .. } | ItemSource::Video { mtime, .. } => mtime
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            ItemSource::Clipboard { .. } => 0,
        }
    }
}

pub fn human_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{} KiB", (bytes + 512) / 1024)
    } else {
        format!("{bytes} B")
    }
}

/// Merge saved and clipboard items without eager hash deduplication:
/// up to `recent_clip_count` newest clipboard entries first, then all saved
/// entries sorted newest-first, then the remaining older clipboard entries.
pub fn merge_and_order_items(
    mut saved: Vec<HistoryItem>,
    clipboard: Vec<HistoryItem>,
    recent_clip_count: usize,
) -> Vec<HistoryItem> {
    saved.sort_by(|a, b| {
        b.mtime_nanos()
            .cmp(&a.mtime_nanos())
            .then_with(|| b.label.cmp(&a.label))
    });

    let split = recent_clip_count.min(clipboard.len());
    let mut out = Vec::with_capacity(saved.len() + clipboard.len());
    out.extend(clipboard[..split].iter().cloned());
    out.extend(saved);
    out.extend(clipboard[split..].iter().cloned());
    out
}

pub fn sizes_could_match(exact_saved: u64, approx_clip: u64) -> bool {
    if approx_clip < 1024 {
        exact_saved == approx_clip
    } else if approx_clip < 1024 * 1024 {
        exact_saved.abs_diff(approx_clip) <= 1024
    } else {
        exact_saved.abs_diff(approx_clip) <= 65_536
    }
}

/// Merge saved and clipboard items, deduplicating recent duplicates by lazy content hash.
/// Up to the newest 30 saved items are compared against up to the newest 25 clipboard items
/// when their byte sizes could match. Matched clips merge into the saved item (`SAVED · CLIP`)
/// and keep the clip's top position when within `recent_clip_count`.
pub fn merge_and_dedup_items<F>(
    mut saved: Vec<HistoryItem>,
    clipboard: Vec<HistoryItem>,
    recent_clip_count: usize,
    mut hash_item: F,
) -> Vec<HistoryItem>
where
    F: FnMut(&HistoryItem) -> Option<[u8; 32]>,
{
    saved.sort_by(|a, b| {
        b.mtime_nanos()
            .cmp(&a.mtime_nanos())
            .then_with(|| b.label.cmp(&a.label))
    });

    let saved_window = saved.len().min(30);
    let clip_window = clipboard.len().min(25);
    let mut saved_hashes: HashMap<usize, Option<[u8; 32]>> = HashMap::new();
    let mut matched_saved: HashSet<usize> = HashSet::new();
    let mut clip_matched_saved: HashMap<usize, usize> = HashMap::new();

    for (c_idx, clip) in clipboard.iter().enumerate().take(clip_window) {
        let Some(c_size) = clip.size_bytes else {
            continue;
        };
        let mut clip_hash: Option<Option<[u8; 32]>> = None;
        for (s_idx, sav) in saved.iter().enumerate().take(saved_window) {
            if matched_saved.contains(&s_idx) {
                continue;
            }
            let Some(s_size) = sav.size_bytes else {
                continue;
            };
            if !sizes_could_match(s_size, c_size) {
                continue;
            }
            let c_h = *clip_hash.get_or_insert_with(|| hash_item(clip));
            let Some(c_digest) = c_h else {
                break;
            };
            let s_h = *saved_hashes
                .entry(s_idx)
                .or_insert_with(|| hash_item(sav));
            if s_h == Some(c_digest) {
                matched_saved.insert(s_idx);
                clip_matched_saved.insert(c_idx, s_idx);
                break;
            }
        }
    }

    for (&c_idx, &s_idx) in &clip_matched_saved {
        if let Some(clip_id) = clipboard[c_idx].cliphist_id() {
            saved[s_idx].also_in_clipboard = Some(clip_id);
        }
    }

    let split = recent_clip_count.min(clipboard.len());
    let mut emitted_saved: HashSet<usize> = HashSet::new();
    let mut out = Vec::with_capacity(saved.len() + clipboard.len());

    for (c_idx, clip) in clipboard[..split].iter().enumerate() {
        if let Some(&s_idx) = clip_matched_saved.get(&c_idx) {
            out.push(saved[s_idx].clone());
            emitted_saved.insert(s_idx);
        } else {
            out.push(clip.clone());
        }
    }

    for (s_idx, sav) in saved.into_iter().enumerate() {
        if !emitted_saved.contains(&s_idx) {
            out.push(sav);
        }
    }

    for (c_idx, clip) in clipboard[split..].iter().enumerate() {
        let abs_idx = split + c_idx;
        if !clip_matched_saved.contains_key(&abs_idx) {
            out.push(clip.clone());
        }
    }

    out
}

pub fn filter_items(items: &[HistoryItem], source: SourceFilter, query: &str) -> Vec<HistoryItem> {
    let empty = BTreeSet::new();
    filter_items_with_favorites(items, source, query, &empty)
}

pub fn filter_items_with_favorites(
    items: &[HistoryItem],
    source: SourceFilter,
    query: &str,
    favorites: &BTreeSet<String>,
) -> Vec<HistoryItem> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();

    items
        .iter()
        .filter(|item| match source {
            SourceFilter::All => !item.is_video(),
            SourceFilter::Saved => item.is_saved(),
            SourceFilter::Clipboard => item.is_clipboard(),
            SourceFilter::Favorites => favorites.contains(&item.id),
            SourceFilter::Videos => item.is_video(),
        })
        .filter(|item| {
            if tokens.is_empty() {
                return true;
            }
            let dims = item
                .dimensions
                .map(|(w, h)| format!("{w}x{h}"))
                .unwrap_or_default();
            let fmt = item.format.as_deref().unwrap_or("");
            let star_tok = if favorites.contains(&item.id) {
                "star fav favorite"
            } else {
                ""
            };
            let haystack = format!(
                "{} {} {} {} {} {}",
                item.label,
                item.id,
                item.source_badge(),
                fmt,
                dims,
                star_tok
            )
            .to_ascii_lowercase();
            tokens.iter().all(|tok| haystack.contains(tok))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn make_clip(id: u64, dims: (u32, u32)) -> HistoryItem {
        HistoryItem {
            id: format!("clip:{id}"),
            source: ItemSource::Clipboard {
                cliphist_id: Some(id),
                live_mime: None,
            },
            label: format!("clip #{id}"),
            size_bytes: Some(500 * 1024),
            format: Some("png".to_string()),
            dimensions: Some(dims),
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        }
    }

    fn make_saved(name: &str, secs: u64) -> HistoryItem {
        HistoryItem {
            id: format!("file:{name}"),
            source: ItemSource::Saved {
                path: PathBuf::from(format!("/tmp/{name}")),
                mtime: UNIX_EPOCH + Duration::from_secs(secs),
            },
            label: name.to_string(),
            size_bytes: Some(200 * 1024),
            format: Some("png".to_string()),
            dimensions: None,
            timestamp: Some(secs as i64),
            also_in_clipboard: None,
            duration_secs: None,
        }
    }

    fn make_video(name: &str, ext: &str, secs: u64) -> HistoryItem {
        HistoryItem {
            id: format!("video:{name}"),
            source: ItemSource::Video {
                path: PathBuf::from(format!("/tmp/{name}")),
                mtime: UNIX_EPOCH + Duration::from_secs(secs),
            },
            label: name.to_string(),
            size_bytes: Some(2 * 1024 * 1024),
            format: Some(ext.to_string()),
            dimensions: None,
            timestamp: Some(secs as i64),
            also_in_clipboard: None,
            duration_secs: None,
        }
    }

    #[test]
    fn merge_places_recent_clips_then_saved_newest_first_then_older_clips() {
        let clips: Vec<_> = (0..30).map(|i| make_clip(1000 - i, (1920, 1080))).collect();
        let saved: Vec<_> = (0..20)
            .map(|i| make_saved(&format!("shot-{i:02}.png"), 100 + i))
            .collect();

        let merged = merge_and_order_items(saved, clips, 15);
        assert_eq!(merged.len(), 50);

        // First 15 are top 15 clipboard items
        for (idx, item) in merged[..15].iter().enumerate() {
            assert_eq!(item.id, format!("clip:{}", 1000 - idx as u64));
        }
        // Next 20 are saved sorted newest-first (shot-19 down to shot-00)
        assert_eq!(merged[15].id, "file:shot-19.png");
        assert_eq!(merged[34].id, "file:shot-00.png");
        // Final 15 are remaining clipboard items
        assert_eq!(merged[35].id, "clip:985");
        assert_eq!(merged[49].id, "clip:971");
    }

    #[test]
    fn merge_handles_fewer_clips_than_limit_and_empty_sources() {
        let clips = vec![make_clip(10, (800, 600))];
        let saved = vec![make_saved("a.png", 50)];
        let merged = merge_and_order_items(saved, clips, 15);
        assert_eq!(
            merged.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            vec!["clip:10", "file:a.png"]
        );

        assert!(merge_and_order_items(vec![], vec![], 15).is_empty());
    }

    #[test]
    fn filter_items_supports_source_and_multi_token_query() {
        let items = vec![
            make_clip(42, (1920, 1080)),
            make_saved("Screenshot-2026.png", 200),
            make_clip(43, (800, 600)),
        ];

        assert_eq!(filter_items(&items, SourceFilter::Saved, "").len(), 1);
        assert_eq!(filter_items(&items, SourceFilter::Clipboard, "").len(), 2);

        let res = filter_items(&items, SourceFilter::All, "clip 1920");
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].id, "clip:42");
    }

    #[test]
    fn human_size_formats_units() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(471 * 1024), "471 KiB");
        assert_eq!(human_size(2 * 1024 * 1024), "2.0 MiB");
    }

    #[test]
    fn sizes_could_match_handles_tiers() {
        assert!(sizes_could_match(512, 512));
        assert!(!sizes_could_match(512, 513));
        assert!(sizes_could_match(100_000, 100_800));
        assert!(!sizes_could_match(100_000, 102_000));
        assert!(sizes_could_match(2_000_000, 2_050_000));
        assert!(!sizes_could_match(2_000_000, 2_200_000));
    }

    #[test]
    fn merge_and_dedup_promotes_saved_and_sets_both_badge() {
        let mut s_same = make_saved("shot-dup.png", 200);
        s_same.size_bytes = Some(100_000);
        let mut s_other = make_saved("shot-other.png", 100);
        s_other.size_bytes = Some(50_000);

        let mut c_same = make_clip(900, (1920, 1080));
        c_same.size_bytes = Some(100_200);
        let mut c_unique = make_clip(899, (800, 600));
        c_unique.size_bytes = Some(10_000);

        let merged = merge_and_dedup_items(
            vec![s_other, s_same],
            vec![c_same, c_unique],
            15,
            |item| match item.id.as_str() {
                "file:shot-dup.png" | "clip:900" => Some([7u8; 32]),
                "file:shot-other.png" => Some([1u8; 32]),
                _ => Some([2u8; 32]),
            },
        );

        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].id, "file:shot-dup.png");
        assert_eq!(merged[0].also_in_clipboard, Some(900));
        assert_eq!(merged[0].source_badge(), "SAVED · CLIP");
        assert_eq!(merged[1].id, "clip:899");
        assert_eq!(merged[2].id, "file:shot-other.png");
    }

    #[test]
    fn filter_items_with_favorites_matches_starred_ids() {
        let items = vec![make_clip(1, (100, 100)), make_saved("fav.png", 50)];
        let mut favs = BTreeSet::new();
        favs.insert("file:fav.png".to_string());

        let only_fav = filter_items_with_favorites(&items, SourceFilter::Favorites, "", &favs);
        assert_eq!(only_fav.len(), 1);
        assert_eq!(only_fav[0].id, "file:fav.png");

        let by_star_query =
            filter_items_with_favorites(&items, SourceFilter::All, "star", &favs);
        assert_eq!(by_star_query.len(), 1);
        assert_eq!(by_star_query[0].id, "file:fav.png");
    }

    #[test]
    fn filter_items_separates_videos_from_all_and_badges_gif() {
        let items = vec![
            make_saved("shot.png", 10),
            make_clip(5, (800, 600)),
            make_video("rec.mp4", "mp4", 20),
            make_video("demo.gif", "gif", 30),
        ];

        assert_eq!(filter_items(&items, SourceFilter::All, "").len(), 2);
        let vids = filter_items(&items, SourceFilter::Videos, "");
        assert_eq!(vids.len(), 2);
        assert_eq!(vids[0].source_badge(), "VIDEO");
        assert_eq!(vids[1].source_badge(), "GIF");

        let mut favs = BTreeSet::new();
        favs.insert("video:rec.mp4".to_string());
        let fav_items = filter_items_with_favorites(&items, SourceFilter::Favorites, "", &favs);
        assert_eq!(fav_items.len(), 1);
        assert_eq!(fav_items[0].id, "video:rec.mp4");
    }
}
