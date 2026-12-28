use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};

#[derive(Parser, Debug, Clone)]
#[command(
    name = "tack",
    version,
    about = "Wayland screenshot capture, Catppuccin Mocha gallery/viewer, and rofi picker"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Command {
    /// Launch the GTK4 Catppuccin Mocha gallery/viewer GUI
    Gui(GuiArgs),
    /// Capture a screenshot from the shell
    Capture(CaptureArgs),
    /// List saved and clipboard image history
    List(ListArgs),
    /// Open rofi picker over image history and run an action on selection
    Rofi(RofiArgs),
    /// Copy an item (by id or file path) to the Wayland clipboard
    Copy {
        /// Item ID (e.g. file:..., clip:123) or image file path
        target: String,
    },
    /// Save a clipboard image item into save_dir
    Save {
        /// Clipboard item ID (e.g. clip:123 or 123)
        id: String,
        /// Optional explicit destination path
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Delete a saved screenshot or cliphist entry
    Delete {
        /// Item ID (file:... or clip:...)
        id: String,
        /// Permanently unlink saved file instead of moving to Trash
        #[arg(long)]
        permanent: bool,
    },
    /// Inspect or clean tack's thumbnail/export cache
    Cache(CacheArgs),
    /// Configure, list, pick, or test the capture sound
    Sound(SoundArgs),
    /// Run or control the instant-toggle background daemon
    Daemon(DaemonArgs),
    /// Extract text from an image (id or file path) using tesseract OCR
    Ocr(OcrArgs),
    /// Pin an image (id or file path) as a floating overlay across all workspaces
    Pin {
        /// Item ID (e.g. file:..., clip:123) or image file path
        target: String,
    },
    /// Record screen or region to MP4 (H.264 VAAPI/libx264) or GIF
    Record(RecordArgs),
    /// Internal detached helper to dispatch clickable desktop notifications
    #[command(hide = true)]
    NotifyDispatch(NotifyDispatchArgs),
}

#[derive(Args, Debug, Clone, Default)]
pub struct GuiArgs {
    #[arg(long, value_enum, default_value_t = SourceFilter::All)]
    pub source: SourceFilter,
    /// Pre-select an item ID (or file path) when opening
    #[arg(long)]
    pub select: Option<String>,
    /// Open as a regular managed window instead of a pinned layer-shell overlay
    #[arg(long)]
    pub window: bool,
}

#[derive(Args, Debug, Clone)]
pub struct CaptureArgs {
    /// What to capture
    #[arg(value_enum, default_value_t = CaptureMode::Region)]
    pub mode: CaptureMode,
    /// Copy to clipboard only without writing a file to disk
    #[arg(long, conflicts_with = "save_only")]
    pub clipboard_only: bool,
    /// Save to disk only without copying to the clipboard
    #[arg(long, conflicts_with = "clipboard_only")]
    pub save_only: bool,
    /// Explicit destination file path
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Capture all outputs (monitors) when mode is screen
    #[arg(long)]
    pub all_outputs: bool,
    /// Hide the mouse pointer in the screenshot
    #[arg(long)]
    pub no_pointer: bool,
    /// Open GUI focused on the newly captured screenshot
    #[arg(long)]
    pub open_gui: bool,
    /// Capture backend override
    #[arg(long, value_enum)]
    pub backend: Option<BackendChoice>,
    /// Override capture sound for this shot (builtin, soft, none, or path)
    #[arg(long, conflicts_with = "no_sound")]
    pub sound: Option<String>,
    /// Disable capture sound for this shot
    #[arg(long, conflicts_with = "sound")]
    pub no_sound: bool,
    /// Disable desktop notification for this shot
    #[arg(long)]
    pub no_notify: bool,
    /// Do not freeze the screen during region selection
    #[arg(long)]
    pub no_freeze: bool,
    /// Wait N seconds before capturing/freezing
    #[arg(long, default_value_t = 0)]
    pub delay: u64,
}

#[derive(Args, Debug, Clone)]
pub struct ListArgs {
    #[arg(long, value_enum, default_value_t = SourceFilter::All)]
    pub source: SourceFilter,
    #[arg(short, long)]
    pub limit: Option<usize>,
    #[arg(long, value_enum, default_value_t = ListFormat::Tsv)]
    pub format: ListFormat,
    /// Ensure cached PNG thumbnails exist (implied by --format rofi)
    #[arg(long)]
    pub thumbs: bool,
}

#[derive(Args, Debug, Clone)]
pub struct RofiArgs {
    #[arg(long, value_enum, default_value_t = SourceFilter::All)]
    pub source: SourceFilter,
    #[arg(short, long)]
    pub limit: Option<usize>,
    #[arg(long, value_enum, default_value_t = RofiAction::Copy)]
    pub action: RofiAction,
    /// Extra arguments forwarded verbatim to rofi after --
    #[arg(last = true)]
    pub rofi_args: Vec<String>,
}

#[derive(Args, Debug, Clone)]
pub struct CacheArgs {
    #[arg(value_enum, default_value_t = CacheAction::Status)]
    pub action: CacheAction,
}

#[derive(Args, Debug, Clone)]
pub struct SoundArgs {
    #[command(subcommand)]
    pub action: Option<SoundAction>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum SoundAction {
    /// Show the currently configured capture sound
    Status,
    /// List built-in presets and discovered local sound files
    List,
    /// Set capture sound (builtin, soft, none, or path to audio file)
    Set { value: String },
    /// Pick capture sound interactively via rofi
    Pick,
    /// Play the current or specified capture sound
    Test { value: Option<String> },
    /// Mute capture sound (shortcut for `set none`)
    Off,
}

#[derive(Args, Debug, Clone)]
pub struct DaemonArgs {
    #[command(subcommand)]
    pub action: Option<DaemonAction>,
}

#[derive(Subcommand, Debug, Clone, Eq, PartialEq)]
pub enum DaemonAction {
    /// Run the daemon process (default)
    Run,
    /// Toggle the pinned gallery overlay (show if hidden, hide if visible)
    Toggle,
    /// Show the pinned gallery overlay
    Show,
    /// Hide the pinned gallery overlay
    Hide,
    /// Stop the running daemon
    Quit,
    /// Check if the daemon is running
    Status,
}

#[derive(Args, Debug, Clone)]
pub struct OcrArgs {
    /// Item ID (e.g. file:..., clip:123) or image file path
    pub target: String,
    /// Tesseract language override (e.g. eng, vie, eng+vie)
    #[arg(long)]
    pub lang: Option<String>,
    /// Print extracted text only without copying to the clipboard
    #[arg(long)]
    pub no_copy: bool,
}

#[derive(Args, Debug, Clone)]
pub struct NotifyDispatchArgs {
    #[arg(long)]
    pub summary: String,
    #[arg(long)]
    pub body: String,
    #[arg(long)]
    pub icon: Option<PathBuf>,
    #[arg(long)]
    pub target: Option<String>,
    #[arg(long)]
    pub ocr_text: Option<String>,
    /// Dispatch video-specific notification actions (play, open in tack, convert to GIF)
    #[arg(long)]
    pub video: bool,
}

#[derive(Args, Debug, Clone)]
pub struct RecordArgs {
    #[command(subcommand)]
    pub action: Option<RecordAction>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum RecordAction {
    /// Record a selected region (toggles off if already recording)
    Region(RecordStartArgs),
    /// Record the focused screen/monitor (toggles off if already recording)
    Screen(RecordStartArgs),
    /// Record a selected region directly to GIF (toggles off if already recording)
    Gif(RecordStartArgs),
    /// Toggle recording on or off
    Toggle(RecordToggleArgs),
    /// Stop the active recording
    Stop(RecordStopArgs),
    /// Show active recording status (plain text or Waybar JSON)
    Status(RecordStatusArgs),
    /// Convert an existing video file or video:<name> ID to GIF
    ToGif(ToGifArgs),
    /// Internal standalone floating REC indicator HUD
    #[command(hide = true)]
    Hud,
}

#[derive(Args, Debug, Clone, Default)]
pub struct RecordStartArgs {
    /// Explicit destination file path
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Audio capture mode override
    #[arg(long, value_enum)]
    pub audio: Option<AudioMode>,
    /// Output framerate override
    #[arg(long)]
    pub fps: Option<u32>,
    /// Wait N seconds before starting selection/recording
    #[arg(long, default_value_t = 0)]
    pub delay: u64,
    /// Disable desktop notification when finished
    #[arg(long)]
    pub no_notify: bool,
    /// Do not copy the finished file URI to clipboard
    #[arg(long)]
    pub no_copy: bool,
}

#[derive(Args, Debug, Clone)]
pub struct RecordToggleArgs {
    /// Recording mode when starting a new recording
    #[arg(value_enum, default_value_t = RecordMode::Region)]
    pub mode: RecordMode,
    /// Output format when starting a new recording
    #[arg(long, value_enum, default_value_t = RecordFormat::Mp4)]
    pub format: RecordFormat,
    #[command(flatten)]
    pub start: RecordStartArgs,
}

#[derive(Args, Debug, Clone, Default)]
pub struct RecordStopArgs {
    /// Do not copy the finished file URI to clipboard
    #[arg(long)]
    pub no_copy: bool,
    /// Disable desktop notification when finished
    #[arg(long)]
    pub no_notify: bool,
}

#[derive(Args, Debug, Clone, Default)]
pub struct RecordStatusArgs {
    /// Output single-line JSON formatted for Waybar custom modules
    #[arg(long)]
    pub waybar: bool,
}

#[derive(Args, Debug, Clone)]
pub struct ToGifArgs {
    /// Video item ID (video:...) or file path
    pub target: String,
    /// Explicit output GIF path
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// GIF framerate override
    #[arg(long)]
    pub fps: Option<u32>,
    /// Maximum GIF width in pixels
    #[arg(long)]
    pub width: Option<u32>,
    /// Do not copy the generated GIF file URI to clipboard
    #[arg(long)]
    pub no_copy: bool,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RecordMode {
    #[default]
    Region,
    Screen,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RecordFormat {
    #[default]
    Mp4,
    Gif,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioMode {
    #[default]
    None,
    System,
    Mic,
    Both,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SourceFilter {
    #[default]
    All,
    Saved,
    Clipboard,
    Favorites,
    Videos,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMode {
    #[default]
    Region,
    Window,
    Screen,
    Ocr,
    Pin,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ListFormat {
    Rofi,
    #[default]
    Tsv,
    Json,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RofiAction {
    #[default]
    Copy,
    Path,
    Gui,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackendChoice {
    #[default]
    Auto,
    Grim,
    Niri,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CacheAction {
    #[default]
    Status,
    Prune,
    Clear,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_invocation_defaults_to_none_subcommand() {
        let cli = Cli::try_parse_from(["tack"]).unwrap();
        assert!(cli.command.is_none());
    }

    #[test]
    fn capture_clipboard_only_conflicts_with_save_only() {
        let res = Cli::try_parse_from(["tack", "capture", "--clipboard-only", "--save-only"]);
        assert!(res.is_err());
    }

    #[test]
    fn list_parses_rofi_format_limit_and_source() {
        let cli = Cli::try_parse_from([
            "tack",
            "list",
            "--format",
            "rofi",
            "--limit",
            "25",
            "--source",
            "clipboard",
        ])
        .unwrap();
        match cli.command.unwrap() {
            Command::List(args) => {
                assert_eq!(args.format, ListFormat::Rofi);
                assert_eq!(args.limit, Some(25));
                assert_eq!(args.source, SourceFilter::Clipboard);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn rofi_parses_action_and_trailing_args() {
        let cli = Cli::try_parse_from([
            "tack",
            "rofi",
            "--action",
            "path",
            "--",
            "-theme",
            "foo.rasi",
        ])
        .unwrap();
        match cli.command.unwrap() {
            Command::Rofi(args) => {
                assert_eq!(args.action, RofiAction::Path);
                assert_eq!(args.rofi_args, vec!["-theme", "foo.rasi"]);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn capture_sound_flags_parse_and_conflict() {
        let cli = Cli::try_parse_from(["tack", "capture", "--sound", "soft"]).unwrap();
        match cli.command.unwrap() {
            Command::Capture(args) => {
                assert_eq!(args.sound.as_deref(), Some("soft"));
                assert!(!args.no_sound);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        assert!(Cli::try_parse_from(["tack", "capture", "--sound", "soft", "--no-sound"]).is_err());

        let no_notify = Cli::try_parse_from(["tack", "capture", "--no-notify"]).unwrap();
        match no_notify.command.unwrap() {
            Command::Capture(args) => assert!(args.no_notify),
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn sound_subcommands_parse() {
        for argv in [
            vec!["tack", "sound"],
            vec!["tack", "sound", "list"],
            vec!["tack", "sound", "set", "soft"],
            vec!["tack", "sound", "pick"],
            vec!["tack", "sound", "test", "builtin"],
            vec!["tack", "sound", "off"],
        ] {
            assert!(Cli::try_parse_from(argv).is_ok());
        }
    }

    #[test]
    fn capture_no_freeze_flag_defaults_false_and_parses() {
        let default_cli = Cli::try_parse_from(["tack", "capture", "region"]).unwrap();
        match default_cli.command.unwrap() {
            Command::Capture(args) => assert!(!args.no_freeze),
            other => panic!("unexpected command: {other:?}"),
        }

        let no_freeze_cli =
            Cli::try_parse_from(["tack", "capture", "region", "--no-freeze"]).unwrap();
        match no_freeze_cli.command.unwrap() {
            Command::Capture(args) => assert!(args.no_freeze),
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn gui_window_flag_defaults_false_and_parses() {
        let default_cli = Cli::try_parse_from(["tack", "gui"]).unwrap();
        match default_cli.command.unwrap() {
            Command::Gui(args) => assert!(!args.window),
            other => panic!("unexpected command: {other:?}"),
        }

        let window_cli = Cli::try_parse_from(["tack", "gui", "--window"]).unwrap();
        match window_cli.command.unwrap() {
            Command::Gui(args) => assert!(args.window),
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn daemon_ocr_pin_delay_and_favorites_parse() {
        for argv in [
            vec!["tack", "daemon"],
            vec!["tack", "daemon", "run"],
            vec!["tack", "daemon", "toggle"],
            vec!["tack", "daemon", "show"],
            vec!["tack", "daemon", "hide"],
            vec!["tack", "daemon", "quit"],
            vec!["tack", "daemon", "status"],
        ] {
            assert!(Cli::try_parse_from(argv).is_ok());
        }

        let ocr = Cli::try_parse_from(["tack", "ocr", "file:a.png", "--lang", "eng", "--no-copy"])
            .unwrap();
        match ocr.command.unwrap() {
            Command::Ocr(args) => {
                assert_eq!(args.target, "file:a.png");
                assert_eq!(args.lang.as_deref(), Some("eng"));
                assert!(args.no_copy);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let pin = Cli::try_parse_from(["tack", "pin", "/tmp/x.png"]).unwrap();
        assert!(matches!(pin.command.unwrap(), Command::Pin { target } if target == "/tmp/x.png"));

        let cap_ocr =
            Cli::try_parse_from(["tack", "capture", "ocr", "--delay", "3"]).unwrap();
        match cap_ocr.command.unwrap() {
            Command::Capture(args) => {
                assert_eq!(args.mode, CaptureMode::Ocr);
                assert_eq!(args.delay, 3);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cap_pin = Cli::try_parse_from(["tack", "capture", "pin"]).unwrap();
        match cap_pin.command.unwrap() {
            Command::Capture(args) => assert_eq!(args.mode, CaptureMode::Pin),
            other => panic!("unexpected command: {other:?}"),
        }

        let fav = Cli::try_parse_from(["tack", "gui", "--source", "favorites"]).unwrap();
        match fav.command.unwrap() {
            Command::Gui(args) => assert_eq!(args.source, SourceFilter::Favorites),
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn record_subcommands_and_videos_source_parse() {
        for argv in [
            vec!["tack", "record"],
            vec!["tack", "record", "region"],
            vec!["tack", "record", "region", "--audio", "system", "--fps", "30"],
            vec!["tack", "record", "screen", "--audio", "both", "--delay", "2"],
            vec!["tack", "record", "gif", "--no-notify", "--no-copy"],
            vec!["tack", "record", "toggle", "screen", "--format", "gif"],
            vec!["tack", "record", "stop", "--no-copy"],
            vec!["tack", "record", "status", "--waybar"],
            vec!["tack", "record", "to-gif", "video:clip.mp4", "--fps", "12", "--width", "640"],
            vec!["tack", "record", "hud"],
        ] {
            assert!(Cli::try_parse_from(argv.clone()).is_ok(), "failed parsing {argv:?}");
        }

        let vid = Cli::try_parse_from(["tack", "list", "--source", "videos"]).unwrap();
        match vid.command.unwrap() {
            Command::List(args) => assert_eq!(args.source, SourceFilter::Videos),
            other => panic!("unexpected command: {other:?}"),
        }
    }
}
