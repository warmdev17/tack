pub mod cliphist;
pub mod saved;

use anyhow::Result;

use crate::cli::SourceFilter;
use crate::config::Config;
use crate::model::{HistoryItem, merge_and_order_items};

pub fn load_clipboard_items() -> Result<Vec<HistoryItem>> {
    match cliphist::list_cliphist_images()? {
        Some(items) => Ok(items),
        None => Ok(cliphist::live_wl_paste_image()?.into_iter().collect()),
    }
}

pub fn load_items(config: &Config, source: SourceFilter) -> Result<Vec<HistoryItem>> {
    match source {
        SourceFilter::Saved => saved::scan_saved_dir(&config.save_dir),
        SourceFilter::Clipboard => load_clipboard_items(),
        SourceFilter::All => {
            let saved = saved::scan_saved_dir(&config.save_dir)?;
            let clip = load_clipboard_items()?;
            Ok(merge_and_order_items(
                saved,
                clip,
                config.all_recent_clip_count,
            ))
        }
    }
}
