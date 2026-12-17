use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;
use serde::Serialize;

use tack::actions::{self, ResolvedTarget};
use tack::cache::CacheManager;
use tack::capture::{self, CaptureOutcome};
use tack::cli::{
    CacheAction, Cli, Command, GuiArgs, ListFormat, RofiAction, SourceFilter,
};
use tack::config::Config;
use tack::gui;
use tack::model::{HistoryItem, human_size};
use tack::rofi;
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
    let config = Config::load()?;

    match cli.command.unwrap_or_else(|| Command::Gui(GuiArgs::default())) {
        Command::Gui(args) => {
            gui::run_gui(config, args.source, args.select)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Capture(args) => match capture::run_capture(&config, &args)? {
            CaptureOutcome::Cancelled => Ok(ExitCode::from(1)),
            CaptureOutcome::Captured(res) => {
                if let Some(ref path) = res.saved_path {
                    println!("{}", path.display());
                }
                if args.open_gui {
                    let select_id = res.saved_path.as_ref().and_then(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| format!("file:{n}"))
                    });
                    gui::run_gui(config, SourceFilter::All, select_id)?;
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
                    gui::run_gui(config, args.source, Some(item.id.clone()))?;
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
    }
}
