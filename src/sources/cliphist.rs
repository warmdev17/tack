use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::model::{HistoryItem, ItemSource};

const IMAGE_FORMATS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];

/// Parse raw `cliphist list` stdout bytes safely without assuming UTF-8 across the buffer.
pub fn parse_cliphist_list(raw: &[u8]) -> Vec<HistoryItem> {
    let mut items = Vec::new();
    for line in raw.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(tab_pos) = line.iter().position(|&b| b == b'\t') else {
            continue;
        };
        let Ok(id_str) = std::str::from_utf8(&line[..tab_pos]) else {
            continue;
        };
        let Ok(clip_id) = id_str.trim().parse::<u64>() else {
            continue;
        };

        let preview = String::from_utf8_lossy(&line[tab_pos + 1..]);
        let trimmed = preview.trim();
        if !(trimmed.starts_with("[[ binary data") && trimmed.ends_with("]]")) {
            continue;
        }
        let inner = trimmed
            .trim_start_matches("[[ binary data")
            .trim_end_matches("]]")
            .trim();
        let tokens: Vec<&str> = inner.split_whitespace().collect();
        if tokens.len() < 3 {
            continue;
        }

        let size_bytes = parse_human_size_tokens(tokens[0], tokens[1]);
        let fmt_lower = tokens[2].to_ascii_lowercase();
        if !IMAGE_FORMATS.contains(&fmt_lower.as_str()) {
            continue;
        }
        let dimensions = tokens.get(3).and_then(|s| parse_dimensions(s));

        items.push(HistoryItem {
            id: format!("clip:{clip_id}"),
            source: ItemSource::Clipboard {
                cliphist_id: Some(clip_id),
                live_mime: None,
            },
            label: format!("clip #{clip_id}"),
            size_bytes,
            format: Some(fmt_lower),
            dimensions,
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        });
    }
    items
}

fn parse_human_size_tokens(num: &str, unit: &str) -> Option<u64> {
    let val: f64 = num.parse().ok()?;
    let mult: f64 = match unit {
        "B" => 1.0,
        "KiB" | "KB" => 1024.0,
        "MiB" | "MB" => 1024.0 * 1024.0,
        "GiB" | "GB" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((val * mult).round() as u64)
}

fn parse_dimensions(token: &str) -> Option<(u32, u32)> {
    let (w, h) = token.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Returns `Ok(None)` if `cliphist` binary is not installed.
pub fn list_cliphist_images() -> Result<Option<Vec<HistoryItem>>> {
    let output = match Command::new("cliphist").arg("list").output() {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).context("failed spawning `cliphist list`"),
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`cliphist list` failed ({}): {}", output.status, stderr.trim());
    }

    Ok(Some(parse_cliphist_list(&output.stdout)))
}

pub fn decode_cliphist_entry(clip_id: u64) -> Result<Vec<u8>> {
    let mut child = Command::new("cliphist")
        .arg("decode")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed spawning `cliphist decode`")?;

    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{clip_id}\t")
            .context("failed writing clip_id to `cliphist decode`")?;
    }

    let output = child
        .wait_with_output()
        .context("failed waiting for `cliphist decode`")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "`cliphist decode` failed for id {clip_id} ({}): {}",
            output.status,
            stderr.trim()
        );
    }
    if output.stdout.is_empty() {
        bail!("`cliphist decode` returned empty payload for id {clip_id}");
    }
    Ok(output.stdout)
}

pub fn delete_cliphist_entry(clip_id: u64) -> Result<()> {
    let mut child = Command::new("cliphist")
        .arg("delete")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed spawning `cliphist delete`")?;

    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "{clip_id}\t")
            .context("failed writing clip_id to `cliphist delete`")?;
    }

    let output = child
        .wait_with_output()
        .context("failed waiting for `cliphist delete`")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "`cliphist delete` failed for id {clip_id} ({}): {}",
            output.status,
            stderr.trim()
        );
    }
    Ok(())
}

pub fn live_wl_paste_image() -> Result<Option<HistoryItem>> {
    let output = match Command::new("wl-paste").arg("--list-types").output() {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).context("failed spawning `wl-paste --list-types`"),
    };
    if !output.status.success() {
        return Ok(None);
    }
    let types = String::from_utf8_lossy(&output.stdout);
    let preferred = ["image/png", "image/jpeg", "image/webp", "image/bmp"]
        .into_iter()
        .find(|m| types.lines().any(|line| line.trim() == *m));

    let Some(mime) = preferred else {
        return Ok(None);
    };
    let fmt = mime.strip_prefix("image/").unwrap_or("png").to_string();

    Ok(Some(HistoryItem {
        id: "clip:live".to_string(),
        source: ItemSource::Clipboard {
            cliphist_id: None,
            live_mime: Some(mime.to_string()),
        },
        label: "clipboard (live)".to_string(),
        size_bytes: None,
        format: Some(fmt),
        dimensions: None,
        timestamp: None,
        also_in_clipboard: None,
        duration_secs: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cliphist_list_handles_binary_and_invalid_utf8_lines() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"500\t[[ binary data 1 MiB png 1920x1080 ]]\n");
        raw.extend_from_slice(b"499\tplain text item\n");
        raw.extend_from_slice(b"498\t\xff\xfe\x80invalid utf8 payload\n");
        raw.extend_from_slice(b"497\t[[ binary data 471 KiB png 1920x1080 ]]\n");
        raw.extend_from_slice(b"496\t[[ binary data 512 B webp 320x200 ]]\n");
        raw.extend_from_slice(b"495\t[[ binary data 1.5 MiB jpeg 800x600 ]]\n");
        raw.extend_from_slice(b"494\t[[ binary data 10 KiB application/octet-stream ]]\n");

        let parsed = parse_cliphist_list(&raw);
        assert_eq!(parsed.len(), 4);

        assert_eq!(parsed[0].id, "clip:500");
        assert_eq!(parsed[0].dimensions, Some((1920, 1080)));
        assert_eq!(parsed[0].size_bytes, Some(1024 * 1024));
        assert_eq!(parsed[0].format.as_deref(), Some("png"));

        assert_eq!(parsed[1].id, "clip:497");
        assert_eq!(parsed[1].size_bytes, Some(471 * 1024));

        assert_eq!(parsed[2].id, "clip:496");
        assert_eq!(parsed[2].size_bytes, Some(512));
        assert_eq!(parsed[2].format.as_deref(), Some("webp"));

        assert_eq!(parsed[3].id, "clip:495");
        assert_eq!(parsed[3].dimensions, Some((800, 600)));
        assert_eq!(parsed[3].format.as_deref(), Some("jpeg"));
    }
}
