pub mod cliphist;
pub mod saved;
pub mod videos;

use anyhow::Result;

use crate::cache::load_source_bytes;
use crate::cli::SourceFilter;
use crate::config::Config;
use crate::favorites::FavoritesStore;
use crate::model::{
    HistoryItem, filter_items_with_favorites, merge_and_dedup_items, merge_and_order_items,
};

pub fn load_clipboard_items() -> Result<Vec<HistoryItem>> {
    match cliphist::list_cliphist_images()? {
        Some(items) => Ok(items),
        None => Ok(cliphist::live_wl_paste_image()?.into_iter().collect()),
    }
}

pub fn merge_items_for_config(
    saved: Vec<HistoryItem>,
    clip: Vec<HistoryItem>,
    config: &Config,
) -> Vec<HistoryItem> {
    if config.dedup_all {
        merge_and_dedup_items(saved, clip, config.all_recent_clip_count, |item| {
            let bytes = load_source_bytes(item).ok()?;
            Some(*blake3::hash(&bytes).as_bytes())
        })
    } else {
        merge_and_order_items(saved, clip, config.all_recent_clip_count)
    }
}

pub fn load_items(config: &Config, source: SourceFilter) -> Result<Vec<HistoryItem>> {
    match source {
        SourceFilter::Saved => saved::scan_saved_dir(&config.save_dir),
        SourceFilter::Clipboard => load_clipboard_items(),
        SourceFilter::All => {
            let saved = saved::scan_saved_dir(&config.save_dir)?;
            let clip = load_clipboard_items()?;
            Ok(merge_items_for_config(saved, clip, config))
        }
        SourceFilter::Favorites => {
            let saved = saved::scan_saved_dir(&config.save_dir)?;
            let clip = load_clipboard_items()?;
            let mut merged = merge_items_for_config(saved, clip, config);
            let vids = videos::scan_video_dir(&config.record_dir).unwrap_or_default();
            merged.extend(vids);
            let favs = FavoritesStore::load();
            Ok(filter_items_with_favorites(
                &merged,
                SourceFilter::Favorites,
                "",
                favs.ids(),
            ))
        }
        SourceFilter::Videos => videos::scan_video_dir(&config.record_dir),
    }
}
