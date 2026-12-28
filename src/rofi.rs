use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};

use crate::cache::CacheManager;
use crate::model::HistoryItem;

fn sanitize_rofi_field(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\0' | '\n' | '\r' | '\x1f' => ' ',
            _ => c,
        })
        .collect()
}

pub fn format_rofi_line(item: &HistoryItem, thumb_path: Option<&Path>) -> String {
    let badge = item.source_badge();
    let label = sanitize_rofi_field(&item.label);
    let summary = sanitize_rofi_field(&item.summary_line());
    let id = sanitize_rofi_field(&item.id);
    let display = format!("[{badge}] {label}  ({summary})");

    match thumb_path {
        Some(thumb) => {
            let icon = sanitize_rofi_field(&thumb.to_string_lossy());
            format!("{display}\0icon\x1f{icon}\x1finfo\x1f{id}")
        }
        None => format!("{display}\0info\x1f{id}"),
    }
}

pub fn format_tsv_line(item: &HistoryItem, thumb_path: Option<&Path>) -> String {
    let thumb = thumb_path
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!(
        "{}\t{}\t{}\t{}\t{}",
        item.id,
        item.source_badge(),
        item.label,
        item.summary_line(),
        thumb
    )
}

pub fn ensure_thumbs_parallel(items: &[HistoryItem], cache: &CacheManager) -> Vec<Option<PathBuf>> {
    if items.is_empty() {
        return Vec::new();
    }
    let results: Arc<Mutex<Vec<Option<PathBuf>>>> =
        Arc::new(Mutex::new(vec![None; items.len()]));
    let next_idx = Arc::new(Mutex::new(0usize));
    let worker_count = items.len().clamp(1, 4);

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            let results = Arc::clone(&results);
            let next_idx = Arc::clone(&next_idx);
            scope.spawn(move || {
                loop {
                    let idx = {
                        let mut guard = next_idx.lock().unwrap();
                        let current = *guard;
                        if current >= items.len() {
                            break;
                        }
                        *guard += 1;
                        current
                    };
                    if let Ok(path) = cache.ensure_thumb(&items[idx]) {
                        let mut out = results.lock().unwrap();
                        out[idx] = Some(path);
                    }
                }
            });
        }
    });

    Arc::try_unwrap(results).unwrap().into_inner().unwrap()
}

pub fn run_rofi_picker(
    items: &[HistoryItem],
    thumbs: &[Option<PathBuf>],
    extra_args: &[String],
) -> Result<Option<usize>> {
    let mut input = String::new();
    for (idx, item) in items.iter().enumerate() {
        let thumb = thumbs.get(idx).and_then(|t| t.as_deref());
        input.push_str(&format_rofi_line(item, thumb));
        input.push('\n');
    }

    let mut cmd = Command::new("rofi");
    cmd.args(["-dmenu", "-show-icons", "-i", "-p", "tack", "-format", "i"])
        .args(extra_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("failed spawning `rofi`")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .context("failed writing entries to `rofi`")?;
    }

    let output = child
        .wait_with_output()
        .context("failed waiting for `rofi`")?;
    if !output.status.success() {
        // Exit code 1 in rofi means user pressed Esc / cancelled
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Ok(None);
    }
    let idx: usize = text
        .parse()
        .with_context(|| format!("unexpected rofi `-format i` output: `{text}`"))?;
    if idx >= items.len() {
        bail!("rofi returned out-of-range index {idx}");
    }
    Ok(Some(idx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ItemSource;

    fn sample_clip() -> HistoryItem {
        HistoryItem {
            id: "clip:42".to_string(),
            source: ItemSource::Clipboard {
                cliphist_id: Some(42),
                live_mime: None,
            },
            label: "clip\n#42".to_string(),
            size_bytes: Some(471 * 1024),
            format: Some("png".to_string()),
            dimensions: Some((1920, 1080)),
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        }
    }

    #[test]
    fn format_rofi_line_emits_icon_and_info_metadata_and_sanitizes_newlines() {
        let item = sample_clip();
        let line = format_rofi_line(&item, Some(Path::new("/tmp/thumb.png")));
        assert!(!line.contains('\n'));
        assert!(line.contains("\0icon\x1f/tmp/thumb.png\x1finfo\x1fclip:42"));
    }

    #[test]
    fn format_tsv_line_has_five_tab_columns() {
        let item = sample_clip();
        let line = format_tsv_line(&item, Some(Path::new("/tmp/thumb.png")));
        let cols: Vec<_> = line.split('\t').collect();
        assert_eq!(cols.len(), 5);
        assert_eq!(cols[0], "clip:42");
        assert_eq!(cols[1], "CLIP");
        assert_eq!(cols[4], "/tmp/thumb.png");
    }
}
