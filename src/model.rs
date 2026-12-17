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
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Saved,
    Clipboard,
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
}

impl HistoryItem {
    pub fn source_kind(&self) -> SourceKind {
        match &self.source {
            ItemSource::Saved { .. } => SourceKind::Saved,
            ItemSource::Clipboard { .. } => SourceKind::Clipboard,
        }
    }

    pub fn source_badge(&self) -> &'static str {
        match self.source_kind() {
            SourceKind::Saved => "SAVED",
            SourceKind::Clipboard => "CLIP",
        }
    }

    pub fn is_saved(&self) -> bool {
        matches!(self.source, ItemSource::Saved { .. })
    }

    pub fn is_clipboard(&self) -> bool {
        matches!(self.source, ItemSource::Clipboard { .. })
    }

    pub fn saved_path(&self) -> Option<&Path> {
        match &self.source {
            ItemSource::Saved { path, .. } => Some(path.as_path()),
            ItemSource::Clipboard { .. } => None,
        }
    }

    pub fn cliphist_id(&self) -> Option<u64> {
        match &self.source {
            ItemSource::Clipboard { cliphist_id, .. } => *cliphist_id,
            ItemSource::Saved { .. } => None,
        }
    }

    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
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
            ItemSource::Saved { mtime, .. } => mtime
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

pub fn filter_items(items: &[HistoryItem], source: SourceFilter, query: &str) -> Vec<HistoryItem> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();

    items
        .iter()
        .filter(|item| match source {
            SourceFilter::All => true,
            SourceFilter::Saved => item.is_saved(),
            SourceFilter::Clipboard => item.is_clipboard(),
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
            let haystack = format!(
                "{} {} {} {} {}",
                item.label,
                item.id,
                item.source_badge(),
                fmt,
                dims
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
}
