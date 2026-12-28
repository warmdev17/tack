use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use serde::Serialize;

use tack::actions::{self, ResolvedTarget};
use tack::cache::CacheManager;
use tack::capture;
use tack::cli::{
    CacheAction, CaptureMode, Cli, Command, DaemonAction, GuiArgs, ListFormat, RecordAction,
    RecordFormat, RecordMode, RecordStartArgs, RofiAction, SoundAction, SourceFilter,
};
use tack::config::Config;
use tack::daemon::{self, DaemonCommand};
use tack::gui;
use tack::model::{HistoryItem, human_size};
use tack::record::{self, RecordStartOutcome};
use tack::rofi;
use tack::sound::{self, SoundSpec};
use tack::sources;

#[derive(Serialize)]
struct JsonListEntry<'a> {
    #[serde(flatten)]
    item: &'a HistoryItem,
    badge: &'a str,
    summary: String,
    thumb_path: Option<String>,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("tack error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let mut config = Config::load()?;

    match cli.command.unwrap_or_else(|| Command::Gui(GuiArgs::default())) {
        Command::Gui(args) => {
            if !args.window {
                let cmd = if args.select.is_some() {
                    DaemonCommand::Show {
                        source: args.source,
                        select: args.select.clone(),
                    }
                } else {
                    DaemonCommand::Toggle {
                        source: args.source,
                        select: None,
                    }
                };
                if daemon::try_send(&cmd) {
                    return Ok(ExitCode::SUCCESS);
                }
            }
            gui::run_gui(config, args.source, args.select, args.window)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Daemon(args) => match args.action.unwrap_or(DaemonAction::Run) {
            DaemonAction::Run => {
                gui::run_daemon(config)?;
                Ok(ExitCode::SUCCESS)
            }
            DaemonAction::Toggle => {
                if daemon::try_send(&DaemonCommand::Toggle {
                    source: SourceFilter::All,
                    select: None,
                }) {
                    Ok(ExitCode::SUCCESS)
                } else {
                    eprintln!("tack daemon is not running");
                    Ok(ExitCode::from(1))
                }
            }
            DaemonAction::Show => {
                if daemon::try_send(&DaemonCommand::Show {
                    source: SourceFilter::All,
                    select: None,
                }) {
                    Ok(ExitCode::SUCCESS)
                } else {
                    eprintln!("tack daemon is not running");
                    Ok(ExitCode::from(1))
                }
            }
            DaemonAction::Hide => {
                let _ = daemon::try_send(&DaemonCommand::Hide);
                Ok(ExitCode::SUCCESS)
            }
            DaemonAction::Quit => {
                if daemon::try_send(&DaemonCommand::Quit) {
                    println!("tack daemon stopped");
                    Ok(ExitCode::SUCCESS)
                } else {
                    println!("tack daemon is not running");
                    Ok(ExitCode::from(1))
                }
            }
            DaemonAction::Status => {
                if daemon::is_running() {
                    println!("running ({})", daemon::socket_path().display());
                    Ok(ExitCode::SUCCESS)
                } else {
                    println!("stopped");
                    Ok(ExitCode::from(1))
                }
            }
        },
        Command::Ocr(args) => {
            let lang = args.lang.as_deref().unwrap_or(&config.ocr_lang);
            let text = match actions::resolve_item_or_path(&config, &args.target)? {
                ResolvedTarget::Item(item) => actions::ocr_item(&item, lang, !args.no_copy)?,
                ResolvedTarget::DirectFile(path) => {
                    let bytes = std::fs::read(&path)?;
                    let t = tack::ocr::ocr_image_bytes(&bytes, lang)?;
                    if !args.no_copy {
                        tack::clipboard::copy_text(&t)?;
                    }
                    t
                }
            };
            println!("{text}");
            Ok(ExitCode::SUCCESS)
        }
        Command::Pin { target } => {
            if daemon::try_send(&DaemonCommand::Pin {
                target: target.clone(),
            }) {
                return Ok(ExitCode::SUCCESS);
            }
            let (bytes, label) = match actions::resolve_item_or_path(&config, &target)? {
                ResolvedTarget::Item(item) => (actions::load_item_bytes(&item)?, item.label),
                ResolvedTarget::DirectFile(path) => {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("pin")
                        .to_string();
                    (std::fs::read(&path)?, name)
                }
            };
            gui::pin::run_standalone_pin(bytes, label)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::NotifyDispatch(args) => {
            capture::run_notify_dispatch(&args, &config)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Record(args) => handle_record_command(&config, args.action),
        Command::Capture(args) => match capture::run_capture(&config, &args)? {
            capture::CaptureOutcome::Cancelled => Ok(ExitCode::from(1)),
            capture::CaptureOutcome::Captured(res) => {
                if args.mode == CaptureMode::Ocr
                    && let Some(ref text) = res.ocr_text
                {
                    println!("{text}");
                    return Ok(ExitCode::SUCCESS);
                }
                if let Some(ref path) = res.saved_path {
                    println!("{}", path.display());
                }
                if let Some(ref pin_target) = res.pin_target {
                    capture::trigger_pin_target(pin_target);
                }
                if args.open_gui {
                    let select_id = res.saved_path.as_ref().and_then(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| format!("file:{n}"))
                    });
                    if !daemon::try_send(&DaemonCommand::Show {
                        source: SourceFilter::All,
                        select: select_id.clone(),
                    }) {
                        gui::run_gui(config, SourceFilter::All, select_id, false)?;
                    }
                }
                Ok(ExitCode::SUCCESS)
            }
        },
        Command::List(args) => {
            let mut items = sources::load_items(&config, args.source)?;
            let limit = args.limit.or(match args.format {
                ListFormat::Rofi => Some(config.rofi_default_limit),
                _ => None,
            });
            if let Some(n) = limit {
                items.truncate(n);
            }

            let cache = CacheManager::from_config(&config);
            let need_thumbs = args.thumbs || args.format == ListFormat::Rofi;
            let thumbs = if need_thumbs {
                rofi::ensure_thumbs_parallel(&items, &cache)
            } else {
                items
                    .iter()
                    .map(|item| cache.get_cached_thumb(item))
                    .collect()
            };

            let stdout = io::stdout();
            let mut out = BufWriter::new(stdout.lock());

            match args.format {
                ListFormat::Rofi => {
                    for (idx, item) in items.iter().enumerate() {
                        let thumb = thumbs.get(idx).and_then(|p| p.as_deref());
                        writeln!(out, "{}", rofi::format_rofi_line(item, thumb))?;
                    }
                }
                ListFormat::Tsv => {
                    for (idx, item) in items.iter().enumerate() {
                        let thumb = thumbs.get(idx).and_then(|p| p.as_deref());
                        writeln!(out, "{}", rofi::format_tsv_line(item, thumb))?;
                    }
                }
                ListFormat::Json => {
                    let entries: Vec<JsonListEntry<'_>> = items
                        .iter()
                        .enumerate()
                        .map(|(idx, item)| JsonListEntry {
                            item,
                            badge: item.source_badge(),
                            summary: item.summary_line(),
                            thumb_path: thumbs
                                .get(idx)
                                .and_then(|p| p.as_ref())
                                .map(|p| p.to_string_lossy().into_owned()),
                        })
                        .collect();
                    serde_json::to_writer_pretty(&mut out, &entries)?;
                    writeln!(out)?;
                }
            }
            out.flush()?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Rofi(args) => {
            let mut items = sources::load_items(&config, args.source)?;
            let limit = args.limit.unwrap_or(config.rofi_default_limit);
            items.truncate(limit);
            if items.is_empty() {
                eprintln!("tack: no screenshots or clipboard images found");
                return Ok(ExitCode::from(1));
            }
            let cache = CacheManager::from_config(&config);
            let thumbs = rofi::ensure_thumbs_parallel(&items, &cache);
            let Some(chosen_idx) = rofi::run_rofi_picker(&items, &thumbs, &args.rofi_args)?
            else {
                return Ok(ExitCode::from(1));
            };
            let item = &items[chosen_idx];
            match args.action {
                RofiAction::Copy => {
                    let msg = actions::copy_item(item)?;
                    println!("{msg}");
                }
                RofiAction::Path => {
                    let path = cache.materialize_export(item)?;
                    println!("{}", path.display());
                }
                RofiAction::Gui => {
                    if !daemon::try_send(&DaemonCommand::Show {
                        source: args.source,
                        select: Some(item.id.clone()),
                    }) {
                        gui::run_gui(config, args.source, Some(item.id.clone()), false)?;
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Copy { target } => {
            let msg = actions::copy_target(&config, &target)?;
            println!("{msg}");
            Ok(ExitCode::SUCCESS)
        }
        Command::Save { id, output } => {
            let item = match actions::resolve_item_or_path(&config, &id)? {
                ResolvedTarget::Item(item) => item,
                ResolvedTarget::DirectFile(p) => {
                    println!("{}", p.display());
                    return Ok(ExitCode::SUCCESS);
                }
            };
            let saved = actions::save_clip_item(&item, &config, output)?;
            println!("{}", saved.display());
            Ok(ExitCode::SUCCESS)
        }
        Command::Delete { id, permanent } => {
            let ResolvedTarget::Item(item) = actions::resolve_item_or_path(&config, &id)? else {
                anyhow::bail!("delete requires a tracked item ID (file:... or clip:...)");
            };
            actions::delete_item(&item, &config, permanent)?;
            println!("Deleted {}", item.id);
            Ok(ExitCode::SUCCESS)
        }
        Command::Cache(args) => {
            let cache = CacheManager::from_config(&config);
            match args.action {
                CacheAction::Status => {
                    let stats = cache.stats()?;
                    println!(
                        "Cache root: {}\nThumbnails: {}\nExports: {}\nTotal size: {}",
                        cache.root.display(),
                        stats.thumb_files,
                        stats.export_files,
                        human_size(stats.total_bytes)
                    );
                }
                CacheAction::Prune => {
                    let report = cache.prune()?;
                    println!(
                        "Pruned {} file(s), freed {}",
                        report.removed_files,
                        human_size(report.freed_bytes)
                    );
                }
                CacheAction::Clear => {
                    let report = cache.clear()?;
                    println!(
                        "Cleared {} file(s), freed {}",
                        report.removed_files,
                        human_size(report.freed_bytes)
                    );
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Sound(args) => handle_sound_command(&mut config, args.action.unwrap_or(SoundAction::Status)),
    }
}

fn handle_sound_command(config: &mut Config, action: SoundAction) -> Result<ExitCode> {
    let cache_root = Config::cache_root();
    match action {
        SoundAction::Status => {
            let spec = SoundSpec::parse(&config.sound);
            let detail = match &spec {
                SoundSpec::BuiltinShutter => "built-in mechanical camera shutter".to_string(),
                SoundSpec::BuiltinSoft => "built-in soft pop".to_string(),
                SoundSpec::None => "muted".to_string(),
                SoundSpec::File(p) => {
                    if p.is_file() {
                        p.display().to_string()
                    } else {
                        format!("{} (missing, falls back to builtin)", p.display())
                    }
                }
            };
            println!("Sound: {} ({detail})", config.sound);
            Ok(ExitCode::SUCCESS)
        }
        SoundAction::List => {
            let current = SoundSpec::parse(&config.sound);
            let dirs = sound::default_sound_dirs();
            let choices = sound::discover_sounds(&config.sound, &dirs);
            for choice in choices {
                let marker = if choice.spec == current { "*" } else { " " };
                println!("{marker} {}\t{}\t{}", choice.value, choice.label, choice.subtitle);
            }
            Ok(ExitCode::SUCCESS)
        }
        SoundAction::Set { value } => {
            let spec = SoundSpec::parse(&value);
            if let SoundSpec::File(ref path) = spec
                && !path.is_file()
            {
                anyhow::bail!("sound file not found: {}", path.display());
            }
            config.sound = spec.to_config_value();
            config.save()?;
            println!("Sound set to: {}", config.sound);
            if spec != SoundSpec::None {
                let _ = sound::play_sound_detached(&spec, &cache_root);
            }
            Ok(ExitCode::SUCCESS)
        }
        SoundAction::Pick => {
            let dirs = sound::default_sound_dirs();
            let choices = sound::discover_sounds(&config.sound, &dirs);
            let Some(chosen) = sound::run_rofi_sound_picker(&choices, &config.sound)? else {
                return Ok(ExitCode::from(1));
            };
            config.sound = chosen.value.clone();
            config.save()?;
            println!("Sound set to: {} ({})", chosen.label, config.sound);
            if chosen.spec != SoundSpec::None {
                let _ = sound::play_sound_detached(&chosen.spec, &cache_root);
            }
            Ok(ExitCode::SUCCESS)
        }
        SoundAction::Test { value } => {
            let spec = SoundSpec::parse(value.as_deref().unwrap_or(&config.sound));
            sound::play_sound_blocking(&spec, &cache_root)?;
            Ok(ExitCode::SUCCESS)
        }
        SoundAction::Off => {
            config.sound = "none".to_string();
            config.save()?;
            println!("Sound muted (none)");
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn handle_record_command(config: &Config, action: Option<RecordAction>) -> Result<ExitCode> {
    let run_start = |mode: RecordMode, format: RecordFormat, start: RecordStartArgs| -> Result<ExitCode> {
        match record::start_recording(config, mode, format, &start)? {
            RecordStartOutcome::Started(rec) => {
                println!("{}", rec.output_path.display());
                Ok(ExitCode::SUCCESS)
            }
            RecordStartOutcome::Stopped(done) => {
                println!("{}", done.output_path.display());
                Ok(ExitCode::SUCCESS)
            }
            RecordStartOutcome::Cancelled => Ok(ExitCode::from(1)),
        }
    };

    match action.unwrap_or_else(|| RecordAction::Region(RecordStartArgs::default())) {
        RecordAction::Region(start) => run_start(RecordMode::Region, RecordFormat::Mp4, start),
        RecordAction::Screen(start) => run_start(RecordMode::Screen, RecordFormat::Mp4, start),
        RecordAction::Gif(start) => run_start(RecordMode::Region, RecordFormat::Gif, start),
        RecordAction::Toggle(toggle) => run_start(toggle.mode, toggle.format, toggle.start),
        RecordAction::Stop(stop) => {
            match record::stop_recording(config, !stop.no_copy, !stop.no_notify)? {
                Some(done) => {
                    println!("{}", done.output_path.display());
                    Ok(ExitCode::SUCCESS)
                }
                None => {
                    eprintln!("tack: no active recording");
                    Ok(ExitCode::from(1))
                }
            }
        }
        RecordAction::Status(status) => {
            let active = record::load_active_recording();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            if status.waybar {
                println!("{}", record::format_waybar_json(active.as_ref(), now));
                return Ok(ExitCode::SUCCESS);
            }
            if let Some(rec) = active {
                let elapsed = now.saturating_sub(rec.started_at_unix).max(0) as u64;
                let mode = record::mode_badge_label(rec.mode, rec.format, rec.audio);
                println!(
                    "recording {mode} {} {}",
                    record::format_elapsed(elapsed),
                    rec.output_path.display()
                );
                Ok(ExitCode::SUCCESS)
            } else {
                println!("idle");
                Ok(ExitCode::from(1))
            }
        }
        RecordAction::ToGif(args) => {
            let resolved = actions::resolve_item_or_path(config, &args.target)?;
            let input_path = match resolved {
                ResolvedTarget::Item(item) => item
                    .file_path()
                    .map(std::path::Path::to_path_buf)
                    .ok_or_else(|| anyhow::anyhow!("target `{}` is not a video file", args.target))?,
                ResolvedTarget::DirectFile(p) => p,
            };
            let output_path = args.output.unwrap_or_else(|| {
                let stem = input_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("recording");
                let parent = input_path.parent().unwrap_or(&config.record_dir);
                parent.join(format!("{stem}.gif"))
            });
            let fps = args.fps.unwrap_or(config.gif_fps);
            let width = args.width.unwrap_or(config.gif_max_width);
            let out = record::convert_video_to_gif(&input_path, &output_path, fps, width)?;
            if !args.no_copy && config.record_copy_to_clipboard {
                let _ = tack::clipboard::copy_file_uri(&out);
            }
            println!("{}", out.display());
            Ok(ExitCode::SUCCESS)
        }
        RecordAction::Hud => {
            gui::rec_hud::run_standalone_rec_hud(config.clone())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}
