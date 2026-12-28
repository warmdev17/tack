use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

pub fn detect_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.starts_with(b"BM") {
        "image/bmp"
    } else {
        "image/png"
    }
}

/// Spawn a command (such as `wl-copy`), write `payload` to stdin, close stdin,
/// and wait for the parent process without holding stdout/stderr pipes open so
/// forked background daemons never hang the parent.
pub fn spawn_and_pipe_detached(program: &str, args: &[&str], payload: &[u8]) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("failed spawning `{program}`"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload)
            .with_context(|| format!("failed writing payload to `{program}`"))?;
    }

    let status = child
        .wait()
        .with_context(|| format!("failed waiting on `{program}`"))?;
    if !status.success() {
        bail!("`{program}` exited with status {status}");
    }
    Ok(())
}

pub fn copy_image_bytes(bytes: &[u8]) -> Result<&'static str> {
    let mime = detect_image_mime(bytes);
    spawn_and_pipe_detached("wl-copy", &["--type", mime], bytes)?;
    Ok(mime)
}

pub fn copy_text(text: &str) -> Result<()> {
    spawn_and_pipe_detached(
        "wl-copy",
        &["--type", "text/plain;charset=utf-8"],
        text.as_bytes(),
    )
}

/// Format an absolute filesystem path as a RFC 3986 `file://` URI with percent-encoding.
pub fn path_to_file_uri(path: &Path) -> String {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let raw = abs.to_string_lossy();
    let mut out = String::with_capacity(7 + raw.len());
    out.push_str("file://");
    for &b in raw.as_bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0x0f));
        }
    }
    out
}

fn hex_upper(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + (n - 10)) as char,
        _ => '0',
    }
}

pub fn copy_file_uri(path: &Path) -> Result<()> {
    copy_file_uris(&[path.to_path_buf()])
}

pub fn copy_file_uris(paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut payload = String::new();
    for p in paths {
        payload.push_str(&path_to_file_uri(p));
        payload.push_str("\r\n");
    }
    spawn_and_pipe_detached("wl-copy", &["--type", "text/uri-list"], payload.as_bytes())
}

pub fn read_wl_paste_image(mime: &str) -> Result<Vec<u8>> {
    let output = Command::new("wl-paste")
        .args(["--type", mime])
        .output()
        .context("failed running `wl-paste`")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`wl-paste --type {mime}` failed: {}", stderr.trim());
    }
    if output.stdout.is_empty() {
        bail!("`wl-paste --type {mime}` returned empty data");
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn detect_image_mime_recognizes_common_formats() {
        assert_eq!(detect_image_mime(b"\x89PNG\r\n\x1a\nxxxx"), "image/png");
        assert_eq!(detect_image_mime(&[0xff, 0xd8, 0xff, 0xe0]), "image/jpeg");
        assert_eq!(detect_image_mime(b"RIFF1234WEBPdata"), "image/webp");
        assert_eq!(detect_image_mime(b"GIF89a..."), "image/gif");
        assert_eq!(detect_image_mime(b"BM1234"), "image/bmp");
        assert_eq!(detect_image_mime(b"unknown"), "image/png");
    }

    #[test]
    fn path_to_file_uri_encodes_spaces_and_utf8() {
        let ascii = path_to_file_uri(Path::new("/home/user/Videos/clip-1_a.mp4"));
        assert_eq!(ascii, "file:///home/user/Videos/clip-1_a.mp4");

        let spaces = path_to_file_uri(Path::new("/home/user/My Videos/2026-12-28 09-30.mp4"));
        assert_eq!(spaces, "file:///home/user/My%20Videos/2026-12-28%2009-30.mp4");

        let utf8 = path_to_file_uri(Path::new("/tmp/ảnh quay.mp4"));
        assert_eq!(utf8, "file:///tmp/%E1%BA%A3nh%20quay.mp4");
    }

    #[test]
    fn spawn_and_pipe_detached_does_not_hang_on_background_fork() {
        let start = Instant::now();
        spawn_and_pipe_detached("sh", &["-c", "cat >/dev/null; (sleep 5 &)"], b"hello")
            .unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "detached spawn hung waiting for background child"
        );
    }
}
