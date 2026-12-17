use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use serde_json::Value;
use tempfile::tempdir;

fn write_test_png(path: &Path, w: u32, h: u32) {
    let img = DynamicImage::ImageRgba8(RgbaImage::new(w, h));
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .unwrap();
    fs::write(path, buf).unwrap();
}

fn tack_bin() -> &'static str {
    env!("CARGO_BIN_EXE_tack")
}

#[test]
fn help_commands_exit_zero() {
    for args in [
        vec!["--help"],
        vec!["capture", "--help"],
        vec!["list", "--help"],
        vec!["rofi", "--help"],
    ] {
        let out = Command::new(tack_bin()).args(&args).output().unwrap();
        assert!(
            out.status.success(),
            "help failed for {:?}: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn list_json_and_rofi_and_cache_commands_work_in_isolated_xdg_env() {
    let root = tempdir().unwrap();
    let cfg_home = root.path().join("config");
    let cache_home = root.path().join("cache");
    let shots_dir = root.path().join("shots");
    fs::create_dir_all(cfg_home.join("tack")).unwrap();
    fs::create_dir_all(&shots_dir).unwrap();

    fs::write(
        cfg_home.join("tack/config.toml"),
        format!("save_dir = \"{}\"\n", shots_dir.display()),
    )
    .unwrap();

    let older = shots_dir.join("older.png");
    let newer = shots_dir.join("newer.png");
    write_test_png(&older, 320, 240);
    thread::sleep(Duration::from_millis(20));
    write_test_png(&newer, 640, 480);

    // 1. `tack list --source saved --format json`
    let json_out = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["list", "--source", "saved", "--format", "json"])
        .output()
        .unwrap();
    assert!(
        json_out.status.success(),
        "list json failed: {}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&json_out.stdout).unwrap();
    let arr = parsed.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["id"], "file:newer.png");
    assert_eq!(arr[1]["id"], "file:older.png");

    // 2. `tack list --source saved --format rofi --limit 1` generates 1 thumb
    let rofi_out = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["list", "--source", "saved", "--format", "rofi", "--limit", "1"])
        .output()
        .unwrap();
    assert!(rofi_out.status.success());
    let rofi_str = String::from_utf8(rofi_out.stdout).unwrap();
    assert!(rofi_str.contains("[SAVED] newer.png"));
    assert!(rofi_str.contains("\0icon\x1f"));
    assert!(rofi_str.contains("\x1finfo\x1ffile:newer.png"));

    // 3. `tack cache status` reports 1 thumbnail
    let status_out = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["cache", "status"])
        .output()
        .unwrap();
    assert!(status_out.status.success());
    let status_str = String::from_utf8_lossy(&status_out.stdout);
    assert!(status_str.contains("Thumbnails: 1"), "got: {status_str}");

    // 4. `tack cache clear` empties it
    let clear_out = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["cache", "clear"])
        .output()
        .unwrap();
    assert!(clear_out.status.success());

    let status_after = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["cache", "status"])
        .output()
        .unwrap();
    let after_str = String::from_utf8_lossy(&status_after.stdout);
    assert!(after_str.contains("Thumbnails: 0"), "got: {after_str}");
}

#[test]
fn sound_cli_commands_and_capture_help_work_in_isolated_xdg_env() {
    let root = tempdir().unwrap();
    let cfg_home = root.path().join("config");
    let cache_home = root.path().join("cache");
    fs::create_dir_all(&cfg_home).unwrap();
    fs::create_dir_all(&cache_home).unwrap();

    // `tack capture --help` exposes --sound and --no-sound
    let cap_help = Command::new(tack_bin())
        .args(["capture", "--help"])
        .output()
        .unwrap();
    assert!(cap_help.status.success());
    let cap_help_str = String::from_utf8_lossy(&cap_help.stdout);
    assert!(cap_help_str.contains("--sound"));
    assert!(cap_help_str.contains("--no-sound"));
    assert!(cap_help_str.contains("--no-notify"));

    // Default sound status
    let status_out = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["sound", "status"])
        .output()
        .unwrap();
    assert!(status_out.status.success());
    assert!(String::from_utf8_lossy(&status_out.stdout).contains("builtin"));

    // `tack sound list` includes builtin, soft, and none
    let list_out = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["sound", "list"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_str = String::from_utf8_lossy(&list_out.stdout);
    assert!(list_str.contains("builtin"));
    assert!(list_str.contains("soft"));
    assert!(list_str.contains("none"));

    // `tack sound off` persists `sound = "none"`
    let off_out = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["sound", "off"])
        .output()
        .unwrap();
    assert!(off_out.status.success());
    let saved_cfg = fs::read_to_string(cfg_home.join("tack/config.toml")).unwrap();
    assert!(saved_cfg.contains("sound = \"none\""));

    // `tack sound set` rejects nonexistent file
    let bad_set = Command::new(tack_bin())
        .env("XDG_CONFIG_HOME", &cfg_home)
        .env("XDG_CACHE_HOME", &cache_home)
        .args(["sound", "set", "/tmp/definitely-does-not-exist-tack.wav"])
        .output()
        .unwrap();
    assert!(!bad_set.status.success());
}
