use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

fn run_tesseract(bytes: &[u8], lang: &str) -> Result<std::process::Output> {
    let mut child = Command::new("tesseract")
        .args(["stdin", "stdout", "-l", lang, "--psm", "3"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed spawning `tesseract` (is tesseract installed?)")?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(bytes);
    }

    child
        .wait_with_output()
        .context("failed waiting for `tesseract`")
}

/// Extract text from encoded image bytes using `tesseract`, falling back to `eng` if the
/// requested language pack is unavailable.
pub fn ocr_image_bytes(bytes: &[u8], lang: &str) -> Result<String> {
    let requested = if lang.trim().is_empty() {
        "eng"
    } else {
        lang.trim()
    };

    let mut output = run_tesseract(bytes, requested)?;
    if !output.status.success() && requested != "eng" {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("Error opening data file") || stderr.contains("Failed loading language") {
            output = run_tesseract(bytes, "eng")?;
        }
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`tesseract` failed ({}): {}", output.status, stderr.trim());
    }

    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        bail!("no text detected in image");
    }
    Ok(text)
}

/// Collapse whitespace to a single line and truncate cleanly for toasts and notifications.
pub fn ocr_preview_snippet(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let snippet: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() && max_chars > 1 {
        let trimmed: String = snippet.chars().take(max_chars - 1).collect();
        format!("{trimmed}…")
    } else {
        snippet
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, Rgba, RgbaImage, codecs::png::PngEncoder};

    #[test]
    fn ocr_preview_snippet_collapses_whitespace_and_truncates() {
        assert_eq!(
            ocr_preview_snippet("  hello \n\t world   from tack ", 32),
            "hello world from tack"
        );
        assert_eq!(ocr_preview_snippet("abcdefghij", 6), "abcde…");
        assert_eq!(ocr_preview_snippet("short", 10), "short");
    }

    #[test]
    fn ocr_image_bytes_handles_blank_png_gracefully() {
        if Command::new("tesseract").arg("--version").output().is_err() {
            return;
        }
        let img = RgbaImage::from_pixel(64, 32, Rgba([255, 255, 255, 255]));
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(img.as_raw(), 64, 32, image::ColorType::Rgba8.into())
            .unwrap();
        let err = ocr_image_bytes(&png, "eng").unwrap_err();
        assert!(err.to_string().contains("no text detected"));
    }
}
