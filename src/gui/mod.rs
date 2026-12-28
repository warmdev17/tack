pub mod gallery;
pub mod layer_shell;
pub mod pin;
pub mod preview;
pub mod rec_hud;
pub mod theme;
pub mod widgets;
pub mod worker;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::time::Duration;

use anyhow::Result;
use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::actions::{self, ResolvedTarget};
use crate::cache::CacheManager;
use crate::capture::{self, CaptureOutcome};
use crate::cli::{
    BackendChoice, CaptureArgs, CaptureMode, RecordFormat, RecordMode, RecordStartArgs,
    SourceFilter,
};
use crate::config::Config;
use crate::daemon::{self, DaemonCommand};
use crate::favorites::FavoritesStore;
use crate::gui::gallery::GalleryView;
use crate::gui::preview::PreviewView;
use crate::gui::widgets::{
    ActionBar, SoundOverlay, StatusLine, ToastKind, TopBar, build_help_overlay,
};
use crate::gui::worker::{ThumbWorker, WorkResult};
use crate::model::{HistoryItem, filter_items_with_favorites};
use crate::ocr;
use crate::record::{self, RecordStartOutcome};
use crate::sound::{self, PreviewPlayer, SoundChoice, SoundSpec};
use crate::sources::{
    load_clipboard_items, merge_items_for_config, saved::scan_saved_dir, videos::scan_video_dir,
};
use crate::vim::{GridContext, KeyInput, LogicalKey, VimAction, VimMode, VimState};

struct AppController {
    app: gtk::Application,
    daemon_mode: bool,
    shutting_down: Cell<bool>,
    config: RefCell<Config>,
    cache: CacheManager,
    worker: Rc<ThumbWorker>,
    window: gtk::ApplicationWindow,
    stack: gtk::Stack,
    top_bar: TopBar,
    gallery: GalleryView,
    preview: PreviewView,
    action_bar: ActionBar,
    status_line: StatusLine,
    help_overlay: gtk::Box,
    sound_overlay: SoundOverlay,
    sound_choices: RefCell<Vec<SoundChoice>>,
    preview_player: RefCell<PreviewPlayer>,
    vim: RefCell<VimState>,
    active_source: Cell<SourceFilter>,
    search_query: RefCell<String>,
    saved_items: RefCell<Vec<HistoryItem>>,
    clip_items: RefCell<Vec<HistoryItem>>,
    video_items: RefCell<Vec<HistoryItem>>,
    all_items: RefCell<Vec<HistoryItem>>,
    filtered_items: RefCell<Vec<HistoryItem>>,
    favorites: RefCell<FavoritesStore>,
    favorite_ids: Rc<RefCell<BTreeSet<String>>>,
    marked_ids: Rc<RefCell<HashSet<String>>>,
    rec_hud: RefCell<Option<gtk::ApplicationWindow>>,
}

impl AppController {
    fn grid_context(&self) -> GridContext {
        GridContext {
            count: self.gallery.len(),
            selected: self.gallery.selected_index(),
            columns: self.gallery.visible_columns(),
            page_rows: self.gallery.visible_rows(),
            has_active_filter: !self.search_query.borrow().is_empty(),
            has_marks: !self.marked_ids.borrow().is_empty(),
        }
    }

    fn quit_or_hide(&self) {
        self.preview_player.borrow_mut().stop();
        if self.daemon_mode && !self.shutting_down.get() {
            self.help_overlay.set_visible(false);
            self.sound_overlay.root.set_visible(false);
            self.top_bar.search_entry.set_can_focus(false);
            self.marked_ids.borrow_mut().clear();
            self.status_line.set_marks_count(0);
            self.vim.borrow_mut().set_mode(VimMode::Normal);
            self.status_line.set_mode(VimMode::Normal);
            self.stack.set_visible_child_name("gallery");
            self.window.set_visible(false);
        } else {
            self.window.close();
        }
    }

    fn reload_sources(&self, select_id: Option<&str>) {
        self.worker.bump_generation();
        let cfg = self.config.borrow().clone();
        let save_dir = cfg.save_dir.clone();
        let record_dir = cfg.record_dir.clone();
        let (saved, clip, videos) = std::thread::scope(|scope| {
            let s = scope.spawn(|| scan_saved_dir(&save_dir).unwrap_or_default());
            let c = scope.spawn(|| load_clipboard_items().unwrap_or_default());
            let v = scope.spawn(|| scan_video_dir(&record_dir).unwrap_or_default());
            (
                s.join().unwrap_or_default(),
                c.join().unwrap_or_default(),
                v.join().unwrap_or_default(),
            )
        });
        let mut combined = merge_items_for_config(saved.clone(), clip.clone(), &cfg);
        combined.extend(videos.clone());

        *self.saved_items.borrow_mut() = saved;
        *self.clip_items.borrow_mut() = clip;
        *self.video_items.borrow_mut() = videos;
        *self.all_items.borrow_mut() = combined;
        self.top_bar
            .set_recording_state(record::load_active_recording().is_some());

        self.apply_filter_and_source(select_id);
    }

    fn reload_sources_async(self: &Rc<Self>, select_id: Option<String>, show_loading: bool) {
        self.worker.bump_generation();
        if show_loading && self.gallery.is_empty() {
            self.status_line
                .show_toast("Loading history...", ToastKind::Ok);
        }
        let cfg = self.config.borrow().clone();
        let save_dir = cfg.save_dir.clone();
        let record_dir = cfg.record_dir.clone();

        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let (saved, clip, videos) = std::thread::scope(|scope| {
                let s = scope.spawn(|| scan_saved_dir(&save_dir).unwrap_or_default());
                let c = scope.spawn(|| load_clipboard_items().unwrap_or_default());
                let v = scope.spawn(|| scan_video_dir(&record_dir).unwrap_or_default());
                (
                    s.join().unwrap_or_default(),
                    c.join().unwrap_or_default(),
                    v.join().unwrap_or_default(),
                )
            });
            let mut combined = merge_items_for_config(saved.clone(), clip.clone(), &cfg);
            combined.extend(videos.clone());
            let _ = tx.send_blocking((saved, clip, videos, combined));
        });

        let this = Rc::clone(self);
        glib::MainContext::default().spawn_local(async move {
            let Ok((saved, clip, videos, combined)) = rx.recv().await else {
                return;
            };
            *this.saved_items.borrow_mut() = saved;
            *this.clip_items.borrow_mut() = clip;
            *this.video_items.borrow_mut() = videos;
            *this.all_items.borrow_mut() = combined;
            this.top_bar
                .set_recording_state(record::load_active_recording().is_some());
            this.apply_filter_and_source(select_id.as_deref());
            if show_loading {
                this.status_line.clear_toast();
            }
        });
    }

    fn update_tab_counts(&self) {
        let active_source = self.active_source.get();
        let all_count = self
            .all_items
            .borrow()
            .iter()
            .filter(|i| !i.is_video())
            .count();
        let saved_count = self.saved_items.borrow().len();
        let clip_count = self.clip_items.borrow().len();
        let video_count = self.video_items.borrow().len();
        let fav_count = {
            let favs = self.favorite_ids.borrow();
            self.all_items
                .borrow()
                .iter()
                .filter(|item| favs.contains(&item.id))
                .count()
        };
        self.top_bar.update_tabs(
            active_source,
            all_count,
            saved_count,
            clip_count,
            fav_count,
            video_count,
        );
    }

    fn apply_filter_and_source(&self, preserve_id: Option<&str>) {
        let active_source = self.active_source.get();
        let query = self.search_query.borrow().clone();

        self.update_tab_counts();
        self.status_line.set_filter(&query);
        self.status_line
            .set_marks_count(self.marked_ids.borrow().len());

        let fallback_id = preserve_id
            .map(str::to_string)
            .or_else(|| self.gallery.selected_item().map(|i| i.id));

        let visible = {
            let favs = self.favorite_ids.borrow();
            filter_items_with_favorites(&self.all_items.borrow(), active_source, &query, &favs)
        };
        *self.filtered_items.borrow_mut() = visible.clone();
        self.gallery.set_items(visible, fallback_id.as_deref());
        self.sync_selection_ui();
    }

    fn sync_selection_ui(&self) {
        let item = self.gallery.selected_item();
        let total = self.gallery.len();
        let idx = self.gallery.selected_index();
        self.action_bar.set_item(item.as_ref());
        self.status_line
            .set_cursor_info(idx, total, item.as_ref());
    }

    fn open_preview(&self, idx: usize) {
        let len = self.gallery.len();
        if len == 0 {
            return;
        }
        let clamped = idx.min(len - 1);
        self.gallery.select_index(clamped);
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        if let Some(path) = item.video_path() {
            let cfg = self.config.borrow().clone();
            match actions::open_video_player(path, &cfg) {
                Ok(()) => {
                    if self.daemon_mode {
                        self.quit_or_hide();
                    } else {
                        self.status_line
                            .show_toast(&format!("Playing {}", item.label), ToastKind::Ok);
                    }
                }
                Err(err) => {
                    self.status_line
                        .show_toast(&format!("Play failed: {err}"), ToastKind::Err);
                }
            }
            return;
        }
        self.vim.borrow_mut().set_mode(VimMode::Preview);
        self.status_line.set_mode(VimMode::Preview);
        self.preview.show_loading(&item);
        self.stack.set_visible_child_name("preview");
        self.worker.enqueue_full_image(item);
        self.sync_selection_ui();
    }

    fn close_preview(&self) {
        self.vim.borrow_mut().set_mode(VimMode::Normal);
        self.status_line.set_mode(VimMode::Normal);
        self.stack.set_visible_child_name("gallery");
        self.gallery.grid.grab_focus();
    }

    fn step_preview(&self, delta: i32) {
        let len = self.gallery.len();
        if len == 0 {
            return;
        }
        let current = self.gallery.selected_index() as isize;
        let next = (current + delta as isize).clamp(0, len as isize - 1) as usize;
        self.open_preview(next);
    }

    fn yank_selected_image(self: &Rc<Self>) {
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        match actions::copy_item(&item) {
            Ok(_) => {
                if self.config.borrow().copy_closes_gui {
                    self.quit_or_hide();
                    return;
                }
                self.status_line
                    .show_toast("Copied to clipboard (top)", ToastKind::Ok);
                let this = Rc::clone(self);
                glib::timeout_add_local_once(Duration::from_millis(200), move || {
                    let prev_id = this.gallery.selected_item().map(|i| i.id);
                    this.reload_sources_async(prev_id, false);
                });
            }
            Err(err) => {
                self.status_line
                    .show_toast(&format!("Copy failed: {err}"), ToastKind::Err);
            }
        }
    }

    fn yank_selected_path(&self) {
        let marked = self.collect_marked_items();
        if !marked.is_empty() {
            match actions::copy_multiple_paths(&marked, &self.cache) {
                Ok(n) => {
                    if self.config.borrow().copy_closes_gui {
                        self.quit_or_hide();
                        return;
                    }
                    self.status_line
                        .show_toast(&format!("Copied {n} paths to clipboard"), ToastKind::Ok);
                }
                Err(err) => {
                    self.status_line
                        .show_toast(&format!("Copy paths failed: {err}"), ToastKind::Err);
                }
            }
            return;
        }
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        match actions::copy_item_path(&item, &self.cache) {
            Ok(path) => {
                if self.config.borrow().copy_closes_gui {
                    self.quit_or_hide();
                    return;
                }
                self.status_line
                    .show_toast(&format!("Copied path: {}", path.display()), ToastKind::Ok);
            }
            Err(err) => {
                self.status_line
                    .show_toast(&format!("Copy path failed: {err}"), ToastKind::Err);
            }
        }
    }

    fn collect_marked_items(&self) -> Vec<HistoryItem> {
        let marks = self.marked_ids.borrow();
        if marks.is_empty() {
            return Vec::new();
        }
        self.all_items
            .borrow()
            .iter()
            .filter(|item| marks.contains(&item.id))
            .cloned()
            .collect()
    }

    fn ocr_selected(self: &Rc<Self>) {
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        if item.is_video() {
            self.status_line
                .show_toast("OCR is only available for images", ToastKind::Warn);
            return;
        }
        let lang = self.config.borrow().ocr_lang.clone();
        self.status_line
            .show_toast(&format!("Running OCR ({lang})..."), ToastKind::Ok);

        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = actions::ocr_item(&item, &lang, true);
            let _ = tx.send_blocking(res);
        });

        let this = Rc::clone(self);
        glib::MainContext::default().spawn_local(async move {
            match rx.recv().await {
                Ok(Ok(text)) => {
                    let snippet = ocr::ocr_preview_snippet(&text, 64);
                    let _ = std::process::Command::new("notify-send")
                        .args(["-a", "tack", "-t", "3500", "OCR copied", &snippet])
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    if this.config.borrow().copy_closes_gui {
                        this.quit_or_hide();
                    } else {
                        this.status_line
                            .show_toast(&format!("OCR copied: {snippet}"), ToastKind::Ok);
                    }
                }
                Ok(Err(err)) => {
                    this.status_line
                        .show_toast(&format!("OCR failed: {err}"), ToastKind::Err);
                }
                Err(err) => {
                    this.status_line
                        .show_toast(&format!("OCR error: {err}"), ToastKind::Err);
                }
            }
        });
    }

    fn pin_selected(self: &Rc<Self>) {
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        if item.is_video() {
            self.status_line
                .show_toast("Pin is only available for images", ToastKind::Warn);
            return;
        }
        let label = item.label.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = actions::load_item_bytes(&item);
            let _ = tx.send_blocking(res);
        });

        let this = Rc::clone(self);
        glib::MainContext::default().spawn_local(async move {
            match rx.recv().await {
                Ok(Ok(bytes)) => {
                    if let Err(err) = pin::open_pin_window(&this.app, bytes, &label) {
                        this.status_line
                            .show_toast(&format!("Pin failed: {err}"), ToastKind::Err);
                    } else {
                        this.quit_or_hide();
                    }
                }
                Ok(Err(err)) => {
                    this.status_line
                        .show_toast(&format!("Pin load failed: {err}"), ToastKind::Err);
                }
                Err(err) => {
                    this.status_line
                        .show_toast(&format!("Pin error: {err}"), ToastKind::Err);
                }
            }
        });
    }

    fn edit_external(self: &Rc<Self>) {
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        if item.is_video() {
            self.status_line
                .show_toast("Annotation editor is only available for images", ToastKind::Warn);
            return;
        }
        let cfg = self.config.borrow().clone();
        let cache = self.cache.clone();
        self.window.set_visible(false);

        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = actions::edit_in_external_editor(&item, &cfg, &cache);
            let _ = tx.send_blocking(res);
        });

        let this = Rc::clone(self);
        glib::MainContext::default().spawn_local(async move {
            let res = rx.recv().await;
            this.window.set_visible(true);
            this.window.present();
            match res {
                Ok(Ok(Some(dest))) => {
                    let select_id = dest
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| format!("file:{n}"));
                    this.reload_sources_async(select_id, false);
                    this.status_line
                        .show_toast(&format!("Saved edit: {}", dest.display()), ToastKind::Ok);
                }
                Ok(Ok(None)) => {
                    this.status_line
                        .show_toast("Editor closed without saving", ToastKind::Warn);
                }
                Ok(Err(err)) => {
                    this.status_line
                        .show_toast(&format!("Editor failed: {err}"), ToastKind::Err);
                }
                Err(err) => {
                    this.status_line
                        .show_toast(&format!("Editor error: {err}"), ToastKind::Err);
                }
            }
        });
    }

    fn toggle_favorite(&self) {
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        match self.favorites.borrow_mut().toggle(&item.id) {
            Ok(is_fav) => {
                if is_fav {
                    self.favorite_ids.borrow_mut().insert(item.id.clone());
                    self.status_line
                        .show_toast(&format!("★ Starred {}", item.label), ToastKind::Ok);
                } else {
                    self.favorite_ids.borrow_mut().remove(&item.id);
                    self.status_line
                        .show_toast(&format!("Unstarred {}", item.label), ToastKind::Warn);
                }
                if self.active_source.get() == SourceFilter::Favorites {
                    self.apply_filter_and_source(None);
                } else {
                    self.update_tab_counts();
                    self.gallery.refresh_card_indicators(Some(&item.id));
                }
            }
            Err(err) => {
                self.status_line
                    .show_toast(&format!("Favorite failed: {err}"), ToastKind::Err);
            }
        }
    }

    fn toggle_mark(&self, advance: bool) {
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        let now_marked = {
            let mut marks = self.marked_ids.borrow_mut();
            if marks.remove(&item.id) {
                false
            } else {
                marks.insert(item.id.clone());
                true
            }
        };
        self.status_line
            .set_marks_count(self.marked_ids.borrow().len());
        self.gallery.refresh_card_indicators(Some(&item.id));
        if now_marked {
            self.status_line
                .show_toast(&format!("Marked {}", item.label), ToastKind::Ok);
        }
        if advance {
            let next =
                (self.gallery.selected_index() + 1).min(self.gallery.len().saturating_sub(1));
            self.gallery.select_index(next);
        }
    }

    fn clear_marks(&self) {
        self.marked_ids.borrow_mut().clear();
        self.status_line.set_marks_count(0);
        self.gallery.refresh_card_indicators(None);
        self.status_line.show_toast("Cleared marks", ToastKind::Warn);
    }

    fn save_selected_clip(&self) {
        let marked: Vec<HistoryItem> = self
            .collect_marked_items()
            .into_iter()
            .filter(HistoryItem::is_clipboard)
            .collect();
        if !marked.is_empty() {
            let cfg = self.config.borrow();
            let mut saved_count = 0usize;
            for item in &marked {
                if actions::save_clip_item(item, &cfg, None).is_ok() {
                    saved_count += 1;
                }
            }
            drop(cfg);
            self.marked_ids.borrow_mut().clear();
            self.status_line.set_marks_count(0);
            self.reload_sources(None);
            self.status_line
                .show_toast(&format!("Saved {saved_count} marked clips"), ToastKind::Ok);
            return;
        }
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        if item.is_saved() {
            self.status_line
                .show_toast("Already saved on disk", ToastKind::Warn);
            return;
        }
        let save_res = {
            let cfg = self.config.borrow();
            actions::save_clip_item(&item, &cfg, None)
        };
        match save_res {
            Ok(path) => {
                let id = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| format!("file:{n}"));
                self.reload_sources(id.as_deref());
                self.status_line
                    .show_toast(&format!("Saved: {}", path.display()), ToastKind::Ok);
            }
            Err(err) => {
                self.status_line
                    .show_toast(&format!("Save failed: {err}"), ToastKind::Err);
            }
        }
    }

    fn request_delete(&self) {
        let marked_count = self.marked_ids.borrow().len();
        if marked_count > 0 {
            self.status_line.set_mode(VimMode::ConfirmDelete);
            self.status_line.set_persistent_prompt(
                &format!("Delete {marked_count} marked items? [y/Enter] confirm · [n/Esc] cancel"),
                ToastKind::Warn,
            );
            return;
        }
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        self.status_line.set_mode(VimMode::ConfirmDelete);
        self.status_line.set_persistent_prompt(
            &format!("Delete `{}`? [y/Enter] confirm · [n/Esc] cancel", item.label),
            ToastKind::Warn,
        );
    }

    fn confirm_delete(&self) {
        let mode_after = self.vim.borrow().mode;
        self.status_line.set_mode(mode_after);
        let marked = self.collect_marked_items();
        if !marked.is_empty() {
            let mut deleted = 0usize;
            {
                let cfg = self.config.borrow();
                for item in &marked {
                    if actions::delete_item(item, &cfg, false).is_ok() {
                        self.gallery.invalidate_texture(&item.id);
                        let _ = self.favorites.borrow_mut().remove(&item.id);
                        self.favorite_ids.borrow_mut().remove(&item.id);
                        deleted += 1;
                    }
                }
            }
            self.marked_ids.borrow_mut().clear();
            self.status_line.set_marks_count(0);
            self.reload_sources(None);
            self.sync_selection_ui();
            self.status_line
                .show_toast(&format!("Deleted {deleted} marked items"), ToastKind::Ok);
            return;
        }
        let Some(item) = self.gallery.selected_item() else {
            self.status_line.clear_toast();
            return;
        };
        let old_idx = self.gallery.selected_index();
        let del_res = {
            let cfg = self.config.borrow();
            actions::delete_item(&item, &cfg, false)
        };
        match del_res {
            Ok(()) => {
                self.gallery.invalidate_texture(&item.id);
                let _ = self.favorites.borrow_mut().remove(&item.id);
                self.favorite_ids.borrow_mut().remove(&item.id);
                self.reload_sources(None);
                let new_len = self.gallery.len();
                if new_len > 0 {
                    let target = old_idx.min(new_len - 1);
                    self.gallery.select_index(target);
                    if mode_after == VimMode::Preview {
                        self.open_preview(target);
                    }
                } else if mode_after == VimMode::Preview {
                    self.close_preview();
                }
                self.sync_selection_ui();
                self.status_line
                    .show_toast(&format!("Deleted {}", item.label), ToastKind::Ok);
            }
            Err(err) => {
                self.status_line
                    .show_toast(&format!("Delete failed: {err}"), ToastKind::Err);
            }
        }
    }

    fn cancel_delete(&self) {
        let mode_after = self.vim.borrow().mode;
        self.status_line.set_mode(mode_after);
        self.status_line.show_toast("Delete cancelled", ToastKind::Warn);
    }

    fn enter_search(&self) {
        self.vim.borrow_mut().set_mode(VimMode::Search);
        self.status_line.set_mode(VimMode::Search);
        self.top_bar.search_entry.set_can_focus(true);
        self.top_bar.search_entry.grab_focus();
    }

    fn exit_search(&self, clear: bool) {
        self.vim.borrow_mut().set_mode(VimMode::Normal);
        self.status_line.set_mode(VimMode::Normal);
        if clear {
            *self.search_query.borrow_mut() = String::new();
            self.top_bar.search_entry.set_text("");
            self.apply_filter_and_source(None);
        }
        self.top_bar.search_entry.set_can_focus(false);
        self.gallery.grid.grab_focus();
    }

    fn switch_source(&self, source: SourceFilter) {
        if self.active_source.get() != source {
            self.active_source.set(source);
            self.apply_filter_and_source(None);
        }
    }

    fn export_selected_gif(self: &Rc<Self>) {
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        if !item.is_video() {
            self.status_line
                .show_toast("Select a video in [5] Videos to export GIF", ToastKind::Warn);
            return;
        }
        if item.is_gif_video() {
            self.status_line
                .show_toast("Already a GIF file", ToastKind::Warn);
            return;
        }
        let cfg = self.config.borrow().clone();
        self.status_line
            .show_toast("Converting to GIF...", ToastKind::Ok);

        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let res = actions::export_video_to_gif(&item, &cfg);
            let _ = tx.send_blocking(res);
        });

        let this = Rc::clone(self);
        glib::MainContext::default().spawn_local(async move {
            match rx.recv().await {
                Ok(Ok(gif_path)) => {
                    let select_id = gif_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| format!("video:{n}"));
                    this.active_source.set(SourceFilter::Videos);
                    this.reload_sources_async(select_id, false);
                    this.status_line
                        .show_toast(&format!("GIF saved: {}", gif_path.display()), ToastKind::Ok);
                }
                Ok(Err(err)) => {
                    this.status_line
                        .show_toast(&format!("GIF export failed: {err}"), ToastKind::Err);
                }
                Err(err) => {
                    this.status_line
                        .show_toast(&format!("GIF error: {err}"), ToastKind::Err);
                }
            }
        });
    }

    fn toggle_record_from_gui(self: &Rc<Self>) {
        if record::load_active_recording().is_some() {
            let cfg = self.config.borrow().clone();
            self.status_line
                .show_toast("Stopping recording...", ToastKind::Ok);
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let res = record::stop_recording(&cfg, true, true);
                let _ = tx.send_blocking(res);
            });
            let this = Rc::clone(self);
            glib::MainContext::default().spawn_local(async move {
                match rx.recv().await {
                    Ok(Ok(Some(done))) => {
                        let select_id = done
                            .output_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| format!("video:{n}"));
                        this.active_source.set(SourceFilter::Videos);
                        this.top_bar.set_recording_state(false);
                        this.reload_sources_async(select_id, false);
                        this.status_line.show_toast(
                            &format!("Saved {}", done.output_path.display()),
                            ToastKind::Ok,
                        );
                    }
                    Ok(Ok(None)) => {
                        this.top_bar.set_recording_state(false);
                    }
                    Ok(Err(err)) => {
                        this.status_line
                            .show_toast(&format!("Stop failed: {err}"), ToastKind::Err);
                    }
                    Err(err) => {
                        this.status_line
                            .show_toast(&format!("Stop error: {err}"), ToastKind::Err);
                    }
                }
            });
            return;
        }

        self.window.set_visible(false);
        let this = Rc::clone(self);
        glib::timeout_add_local_once(Duration::from_millis(140), move || {
            let cfg = this.config.borrow().clone();
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let args = RecordStartArgs::default();
                let res =
                    record::start_recording(&cfg, RecordMode::Region, RecordFormat::Mp4, &args);
                let _ = tx.send_blocking(res);
            });

            let this_done = Rc::clone(&this);
            glib::MainContext::default().spawn_local(async move {
                match rx.recv().await {
                    Ok(Ok(RecordStartOutcome::Started(_))) => {
                        this_done.top_bar.set_recording_state(true);
                        if !this_done.daemon_mode {
                            this_done.window.close();
                        }
                    }
                    Ok(Ok(RecordStartOutcome::Stopped(done))) => {
                        this_done.top_bar.set_recording_state(false);
                        this_done.window.set_visible(true);
                        this_done.window.present();
                        let select_id = done
                            .output_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| format!("video:{n}"));
                        this_done.active_source.set(SourceFilter::Videos);
                        this_done.reload_sources_async(select_id, false);
                    }
                    Ok(Ok(RecordStartOutcome::Cancelled)) => {
                        this_done.window.set_visible(true);
                        this_done.window.present();
                        this_done
                            .status_line
                            .show_toast("Recording cancelled", ToastKind::Warn);
                    }
                    Ok(Err(err)) => {
                        this_done.window.set_visible(true);
                        this_done.window.present();
                        this_done
                            .status_line
                            .show_toast(&format!("Record failed: {err}"), ToastKind::Err);
                    }
                    Err(err) => {
                        this_done.window.set_visible(true);
                        this_done.window.present();
                        this_done
                            .status_line
                            .show_toast(&format!("Record error: {err}"), ToastKind::Err);
                    }
                }
            });
        });
    }

    fn cycle_source(&self, delta: i32) {
        let next = match (self.active_source.get(), delta >= 0) {
            (SourceFilter::All, true) => SourceFilter::Saved,
            (SourceFilter::Saved, true) => SourceFilter::Clipboard,
            (SourceFilter::Clipboard, true) => SourceFilter::Favorites,
            (SourceFilter::Favorites, true) => SourceFilter::Videos,
            (SourceFilter::Videos, true) => SourceFilter::All,
            (SourceFilter::All, false) => SourceFilter::Videos,
            (SourceFilter::Saved, false) => SourceFilter::All,
            (SourceFilter::Clipboard, false) => SourceFilter::Saved,
            (SourceFilter::Favorites, false) => SourceFilter::Clipboard,
            (SourceFilter::Videos, false) => SourceFilter::Favorites,
        };
        self.switch_source(next);
    }

    fn capture_region_from_gui(self: &Rc<Self>) {
        self.window.set_visible(false);
        let this = Rc::clone(self);
        glib::timeout_add_local_once(Duration::from_millis(140), move || {
            let cfg = this.config.borrow().clone();
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let args = CaptureArgs {
                    mode: CaptureMode::Region,
                    clipboard_only: false,
                    save_only: false,
                    output: None,
                    all_outputs: false,
                    no_pointer: false,
                    open_gui: false,
                    backend: Some(BackendChoice::Auto),
                    sound: None,
                    no_sound: false,
                    no_notify: false,
                    no_freeze: false,
                    delay: 0,
                };
                let res = capture::run_capture(&cfg, &args);
                let _ = tx.send_blocking(res);
            });

            let this_done = Rc::clone(&this);
            glib::MainContext::default().spawn_local(async move {
                let res = rx.recv().await;
                this_done.window.set_visible(true);
                this_done.window.present();
                match res {
                    Ok(Ok(CaptureOutcome::Captured(cap))) => {
                        let select_id = cap.saved_path.as_ref().and_then(|p| {
                            p.file_name()
                                .and_then(|n| n.to_str())
                                .map(|n| format!("file:{n}"))
                        });
                        this_done.reload_sources_async(select_id, false);
                        this_done
                            .status_line
                            .show_toast("Captured screenshot", ToastKind::Ok);
                    }
                    Ok(Ok(CaptureOutcome::Cancelled)) => {
                        this_done
                            .status_line
                            .show_toast("Capture cancelled", ToastKind::Warn);
                    }
                    Ok(Err(err)) => {
                        this_done
                            .status_line
                            .show_toast(&format!("Capture failed: {err}"), ToastKind::Err);
                    }
                    Err(err) => {
                        this_done
                            .status_line
                            .show_toast(&format!("Capture error: {err}"), ToastKind::Err);
                    }
                }
            });
        });
    }

    fn toggle_help(&self) {
        let mode = self.vim.borrow().mode;
        let visible = mode == VimMode::Help;
        self.help_overlay.set_visible(visible);
        self.status_line.set_mode(mode);
    }

    fn open_sound_picker(&self) {
        let current = self.config.borrow().sound.clone();
        let choices = sound::discover_sounds(&current, &sound::default_sound_dirs());
        self.sound_overlay.populate(&choices, &current);
        *self.sound_choices.borrow_mut() = choices;
        self.sound_overlay.root.set_visible(true);
        self.status_line.set_mode(VimMode::SoundPicker);
    }

    fn close_sound_picker(&self) {
        self.preview_player.borrow_mut().stop();
        self.sound_overlay.root.set_visible(false);
        let mode = self.vim.borrow().mode;
        self.status_line.set_mode(mode);
    }

    fn move_sound_selection(&self, delta: i32) {
        let total = self.sound_choices.borrow().len();
        self.sound_overlay.move_selection(delta, total);
    }

    fn preview_selected_sound(&self) {
        let idx = self.sound_overlay.selected_index();
        let Some(choice) = self.sound_choices.borrow().get(idx).cloned() else {
            return;
        };
        if choice.spec == SoundSpec::None {
            self.preview_player.borrow_mut().stop();
            self.status_line
                .show_toast("Sound is muted", ToastKind::Warn);
            return;
        }
        match self
            .preview_player
            .borrow_mut()
            .play(&choice.spec, &Config::cache_root())
        {
            Ok(()) => self
                .status_line
                .show_toast(&format!("Playing: {}", choice.label), ToastKind::Ok),
            Err(err) => self
                .status_line
                .show_toast(&format!("Audio preview failed: {err}"), ToastKind::Err),
        }
    }

    fn apply_sound_value(&self, raw_value: String, label: &str) {
        self.preview_player.borrow_mut().stop();
        let spec = SoundSpec::parse(&raw_value);
        let stored = spec.to_config_value();
        let save_res = {
            let mut cfg = self.config.borrow_mut();
            cfg.sound = stored.clone();
            cfg.save()
        };
        match save_res {
            Ok(()) => {
                self.top_bar.set_sound_label(&stored);
                self.sound_overlay.root.set_visible(false);
                let mode = self.vim.borrow().mode;
                self.status_line.set_mode(mode);
                self.status_line
                    .show_toast(&format!("Sound set: {label}"), ToastKind::Ok);
                if spec != SoundSpec::None {
                    let _ = sound::play_sound_detached(&spec, &Config::cache_root());
                }
            }
            Err(err) => {
                self.status_line
                    .show_toast(&format!("Failed saving sound: {err}"), ToastKind::Err);
            }
        }
    }

    fn confirm_selected_sound(&self) {
        let idx = self.sound_overlay.selected_index();
        let Some(choice) = self.sound_choices.borrow().get(idx).cloned() else {
            self.close_sound_picker();
            return;
        };
        self.apply_sound_value(choice.value, &choice.label);
    }

    fn browse_sound_file(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Audio files (*.wav, *.mp3, *.ogg, *.oga, *.flac, *.opus)"));
        for pat in [
            "*.wav", "*.WAV", "*.mp3", "*.MP3", "*.ogg", "*.OGG", "*.oga", "*.OGA", "*.flac",
            "*.opus", "*.m4a",
        ] {
            filter.add_pattern(pat);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);

        let mut builder = gtk::FileDialog::builder()
            .title("Choose Capture Sound")
            .modal(true)
            .filters(&filters);
        if let Some(music_dir) = dirs::audio_dir()
            && music_dir.is_dir()
        {
            builder = builder.initial_folder(&gio::File::for_path(music_dir));
        }
        let dialog = builder.build();

        let is_layer = layer_shell::is_layer_window(&self.window);
        if is_layer {
            self.window.set_visible(false);
        }
        let parent = if is_layer {
            gtk::ApplicationWindow::NONE
        } else {
            Some(&self.window)
        };

        let this = Rc::clone(self);
        dialog.open(parent, gio::Cancellable::NONE, move |res| {
            if is_layer {
                this.window.set_visible(true);
                this.window.present();
            }
            let Ok(file) = res else {
                return;
            };
            let Some(path) = file.path() else {
                return;
            };
            let spec = SoundSpec::File(path.clone());
            let label = spec.display_name();
            let value = spec.to_config_value();
            let back_mode = if this.stack.visible_child_name().as_deref() == Some("preview") {
                VimMode::Preview
            } else {
                VimMode::Normal
            };
            this.vim.borrow_mut().set_mode(back_mode);
            this.apply_sound_value(value, &label);
        });
    }

    fn dispatch_vim_action(self: &Rc<Self>, action: VimAction) {
        match action {
            VimAction::None => {}
            VimAction::Select(idx) => self.gallery.select_index(idx),
            VimAction::YankImage => self.yank_selected_image(),
            VimAction::YankPath => self.yank_selected_path(),
            VimAction::OcrSelected => self.ocr_selected(),
            VimAction::PinSelected => self.pin_selected(),
            VimAction::EditExternal => self.edit_external(),
            VimAction::ToggleFavorite => self.toggle_favorite(),
            VimAction::ToggleMark => self.toggle_mark(false),
            VimAction::ToggleMarkAndNext => self.toggle_mark(true),
            VimAction::ClearMarks => self.clear_marks(),
            VimAction::OpenPreview => self.open_preview(self.gallery.selected_index()),
            VimAction::ClosePreview => self.close_preview(),
            VimAction::PreviewStep(delta) => self.step_preview(delta),
            VimAction::ZoomIn => self.preview.zoom_in(),
            VimAction::ZoomOut => self.preview.zoom_out(),
            VimAction::ZoomReset100 => self.preview.zoom_100(),
            VimAction::ZoomFit => self.preview.zoom_fit(),
            VimAction::EnterSearch => self.enter_search(),
            VimAction::ConfirmSearch => self.exit_search(false),
            VimAction::CancelSearch => self.exit_search(true),
            VimAction::ClearFilter => self.exit_search(true),
            VimAction::SwitchSource(src) => self.switch_source(src),
            VimAction::CycleSource(delta) => self.cycle_source(delta),
            VimAction::SaveSelected => self.save_selected_clip(),
            VimAction::RequestDelete => self.request_delete(),
            VimAction::ConfirmDeleteAction => self.confirm_delete(),
            VimAction::CancelDeleteAction => self.cancel_delete(),
            VimAction::Refresh => {
                self.reload_sources_async(None, false);
                self.status_line.show_toast("Refreshed", ToastKind::Ok);
            }
            VimAction::CaptureRegion => self.capture_region_from_gui(),
            VimAction::RecordRegion => self.toggle_record_from_gui(),
            VimAction::ExportGif => self.export_selected_gif(),
            VimAction::ToggleHelp => self.toggle_help(),
            VimAction::OpenSoundPicker => self.open_sound_picker(),
            VimAction::CloseSoundPicker => self.close_sound_picker(),
            VimAction::SoundMove(delta) => self.move_sound_selection(delta),
            VimAction::SoundPreview => self.preview_selected_sound(),
            VimAction::SoundConfirm => self.confirm_selected_sound(),
            VimAction::SoundBrowseFile => self.browse_sound_file(),
            VimAction::Quit => self.quit_or_hide(),
        }
    }
}

pub fn run_gui(
    config: Config,
    initial_source: SourceFilter,
    initial_select: Option<String>,
    force_window: bool,
) -> Result<()> {
    // Set Wayland app_id via prgname instead of GtkApplication::application_id to avoid
    // ~660ms D-Bus registration delay while keeping `app_id == "dev.tack.app"` in niri.
    glib::set_prgname(Some("dev.tack.app"));
    glib::set_application_name("tack");

    let app = gtk::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let config_cell = RefCell::new(Some((config, initial_source, initial_select, force_window)));
    app.connect_activate(move |app| {
        let Some((config, initial_source, initial_select, force_window)) =
            config_cell.borrow_mut().take()
        else {
            return;
        };
        build_window(
            app,
            config,
            initial_source,
            initial_select,
            force_window,
            false,
            None,
        );
    });

    // Pass empty argv so GTK does not try to parse clap's CLI flags
    app.run_with_args(&[] as &[&str]);
    Ok(())
}

/// Run the persistent background daemon serving instant `< 20 ms` overlay toggles and pins
/// over `$XDG_RUNTIME_DIR/tack.sock`.
pub fn run_daemon(config: Config) -> Result<()> {
    let listener = daemon::bind_listener()?;
    let (cmd_tx, cmd_rx) = async_channel::unbounded::<DaemonCommand>();

    std::thread::spawn(move || {
        for stream_res in listener.incoming() {
            let Ok(stream) = stream_res else {
                continue;
            };
            let Ok((cmd, stream)) = daemon::read_command(stream) else {
                continue;
            };
            let is_quit = cmd == DaemonCommand::Quit;
            daemon::write_ack(stream);
            if cmd != DaemonCommand::Ping {
                let _ = cmd_tx.send_blocking(cmd);
            }
            if is_quit {
                break;
            }
        }
    });

    glib::set_prgname(Some("dev.tack.app"));
    glib::set_application_name("tack");

    let app = gtk::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let config_cell = RefCell::new(Some(config));
    let rx_cell = RefCell::new(Some(cmd_rx));
    app.connect_activate(move |app| {
        let Some(config) = config_cell.borrow_mut().take() else {
            return;
        };
        let cmd_rx = rx_cell.borrow_mut().take();
        build_window(app, config, SourceFilter::All, None, false, true, cmd_rx);
    });

    app.run_with_args(&[] as &[&str]);
    daemon::remove_socket();
    Ok(())
}

fn build_window(
    app: &gtk::Application,
    config: Config,
    initial_source: SourceFilter,
    initial_select: Option<String>,
    force_window: bool,
    daemon_mode: bool,
    daemon_rx: Option<async_channel::Receiver<DaemonCommand>>,
) {
    theme::install_css();

    let cache = CacheManager::from_config(&config);
    let (result_tx, result_rx) = async_channel::unbounded::<WorkResult>();
    let worker = Rc::new(ThumbWorker::new(cache.clone(), result_tx));

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("tack — Wayland Screenshot Gallery")
        .default_width(1180)
        .default_height(760)
        .build();
    window.add_css_class("tack-root");

    let is_overlay =
        config.overlay_mode && !force_window && layer_shell::init_overlay(&window, "tack");
    if is_overlay {
        window.set_decorated(false);
        window.add_css_class("tack-layer-window");
    }

    let top_bar = TopBar::new();
    top_bar.set_sound_label(&config.sound);
    let action_bar = ActionBar::new();
    let status_line = StatusLine::new();
    let preview = PreviewView::new();
    let help_overlay = build_help_overlay();
    let sound_overlay = SoundOverlay::new();

    let favorites_store = FavoritesStore::load();
    let favorite_ids = Rc::new(RefCell::new(favorites_store.ids().clone()));
    let marked_ids = Rc::new(RefCell::new(HashSet::new()));

    let controller_slot: Rc<RefCell<Option<Rc<AppController>>>> = Rc::new(RefCell::new(None));

    let on_sel_slot = Rc::clone(&controller_slot);
    let on_selection_changed: Rc<dyn Fn(Option<usize>)> = Rc::new(move |_| {
        if let Some(ctrl) = on_sel_slot.borrow().as_ref() {
            ctrl.sync_selection_ui();
        }
    });

    let on_act_slot = Rc::clone(&controller_slot);
    let on_activate: Rc<dyn Fn(usize)> = Rc::new(move |idx| {
        if let Some(ctrl) = on_act_slot.borrow().as_ref() {
            ctrl.open_preview(idx);
        }
    });

    let gallery = GalleryView::new(
        cache.clone(),
        Rc::clone(&worker),
        Rc::clone(&marked_ids),
        Rc::clone(&favorite_ids),
        on_selection_changed,
        on_activate,
    );

    let gallery_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    gallery_page.append(&top_bar.root);
    gallery_page.append(&gallery.container);
    gallery_page.append(&action_bar.root);

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.set_transition_duration(110);
    stack.add_named(&gallery_page, Some("gallery"));
    stack.add_named(&preview.root, Some("preview"));
    stack.set_visible_child_name("gallery");

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&help_overlay);
    overlay.add_overlay(&sound_overlay.root);

    let main_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    if is_overlay {
        main_box.add_css_class("tack-shell");
        main_box.set_overflow(gtk::Overflow::Hidden);
    }
    main_box.append(&overlay);
    main_box.append(&status_line.root);
    window.set_child(Some(&main_box));

    let ctrl = Rc::new(AppController {
        app: app.clone(),
        daemon_mode,
        shutting_down: Cell::new(false),
        config: RefCell::new(config),
        cache,
        worker,
        window: window.clone(),
        stack,
        top_bar: top_bar.clone(),
        gallery: gallery.clone(),
        preview: preview.clone(),
        action_bar: action_bar.clone(),
        status_line: status_line.clone(),
        help_overlay,
        sound_overlay: sound_overlay.clone(),
        sound_choices: RefCell::new(Vec::new()),
        preview_player: RefCell::new(PreviewPlayer::default()),
        vim: RefCell::new(VimState::new()),
        active_source: Cell::new(initial_source),
        search_query: RefCell::new(String::new()),
        saved_items: RefCell::new(Vec::new()),
        clip_items: RefCell::new(Vec::new()),
        video_items: RefCell::new(Vec::new()),
        all_items: RefCell::new(Vec::new()),
        filtered_items: RefCell::new(Vec::new()),
        favorites: RefCell::new(favorites_store),
        favorite_ids,
        marked_ids,
        rec_hud: RefCell::new(None),
    });
    *controller_slot.borrow_mut() = Some(Rc::clone(&ctrl));

    // Wire clickable UI buttons so mouse has full parity with Vim mode
    {
        let c = Rc::clone(&ctrl);
        top_bar
            .tab_all
            .connect_clicked(move |_| c.switch_source(SourceFilter::All));
        let c = Rc::clone(&ctrl);
        top_bar
            .tab_saved
            .connect_clicked(move |_| c.switch_source(SourceFilter::Saved));
        let c = Rc::clone(&ctrl);
        top_bar
            .tab_clip
            .connect_clicked(move |_| c.switch_source(SourceFilter::Clipboard));
        let c = Rc::clone(&ctrl);
        top_bar
            .tab_fav
            .connect_clicked(move |_| c.switch_source(SourceFilter::Favorites));
        let c = Rc::clone(&ctrl);
        top_bar
            .tab_videos
            .connect_clicked(move |_| c.switch_source(SourceFilter::Videos));
        let c = Rc::clone(&ctrl);
        top_bar.sound_btn.connect_clicked(move |_| {
            let ctx = c.grid_context();
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Char('S'),
                    ctrl: false,
                    shift: true,
                },
                ctx,
            );
            c.dispatch_vim_action(act);
        });
        let c = Rc::clone(&ctrl);
        top_bar
            .record_btn
            .connect_clicked(move |_| c.toggle_record_from_gui());
        let c = Rc::clone(&ctrl);
        top_bar
            .capture_btn
            .connect_clicked(move |_| c.capture_region_from_gui());
        let c = Rc::clone(&ctrl);
        top_bar.refresh_btn.connect_clicked(move |_| {
            c.reload_sources_async(None, false);
            c.status_line.show_toast("Refreshed", ToastKind::Ok);
        });

        // Clicking search entry activates SEARCH mode cleanly
        let search_click = gtk::GestureClick::new();
        let c = Rc::clone(&ctrl);
        search_click.connect_pressed(move |_, _, _, _| {
            c.enter_search();
        });
        top_bar.search_entry.add_controller(search_click);

        let c = Rc::clone(&ctrl);
        top_bar.search_entry.connect_changed(move |entry| {
            let text = entry.text().to_string();
            *c.search_query.borrow_mut() = text;
            c.apply_filter_and_source(None);
        });

        let c = Rc::clone(&ctrl);
        action_bar
            .play_btn
            .connect_clicked(move |_| c.open_preview(c.gallery.selected_index()));
        let c = Rc::clone(&ctrl);
        action_bar
            .gif_btn
            .connect_clicked(move |_| c.export_selected_gif());
        let c = Rc::clone(&ctrl);
        action_bar
            .copy_btn
            .connect_clicked(move |_| c.yank_selected_image());
        let c = Rc::clone(&ctrl);
        action_bar
            .ocr_btn
            .connect_clicked(move |_| c.ocr_selected());
        let c = Rc::clone(&ctrl);
        action_bar
            .pin_btn
            .connect_clicked(move |_| c.pin_selected());
        let c = Rc::clone(&ctrl);
        action_bar
            .edit_btn
            .connect_clicked(move |_| c.edit_external());
        let c = Rc::clone(&ctrl);
        action_bar
            .path_btn
            .connect_clicked(move |_| c.yank_selected_path());
        let c = Rc::clone(&ctrl);
        action_bar
            .save_btn
            .connect_clicked(move |_| c.save_selected_clip());
        let c = Rc::clone(&ctrl);
        action_bar.delete_btn.connect_clicked(move |_| {
            if c.vim.borrow().mode == VimMode::Normal {
                let ctx = c.grid_context();
                c.vim.borrow_mut().handle_key(
                    KeyInput {
                        key: LogicalKey::Char('d'),
                        ctrl: false,
                        shift: false,
                    },
                    ctx,
                );
                c.request_delete();
            }
        });

        let c = Rc::clone(&ctrl);
        preview.back_btn.connect_clicked(move |_| c.close_preview());
        let c = Rc::clone(&ctrl);
        preview
            .copy_btn
            .connect_clicked(move |_| c.yank_selected_image());
        let c = Rc::clone(&ctrl);
        preview
            .ocr_btn
            .connect_clicked(move |_| c.ocr_selected());
        let c = Rc::clone(&ctrl);
        preview
            .pin_btn
            .connect_clicked(move |_| c.pin_selected());
        let c = Rc::clone(&ctrl);
        preview
            .edit_btn
            .connect_clicked(move |_| c.edit_external());
        let c = Rc::clone(&ctrl);
        preview
            .save_btn
            .connect_clicked(move |_| c.save_selected_clip());
        let c = Rc::clone(&ctrl);
        preview.delete_btn.connect_clicked(move |_| {
            let ctx = c.grid_context();
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Char('d'),
                    ctrl: false,
                    shift: false,
                },
                ctx,
            );
            c.dispatch_vim_action(act);
        });

        let c = Rc::clone(&ctrl);
        sound_overlay
            .preview_btn
            .connect_clicked(move |_| c.preview_selected_sound());
        let c = Rc::clone(&ctrl);
        sound_overlay
            .browse_btn
            .connect_clicked(move |_| c.browse_sound_file());
        let c = Rc::clone(&ctrl);
        sound_overlay.apply_btn.connect_clicked(move |_| {
            let ctx = c.grid_context();
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Enter,
                    ctrl: false,
                    shift: false,
                },
                ctx,
            );
            c.dispatch_vim_action(act);
        });
        let c = Rc::clone(&ctrl);
        sound_overlay.close_btn.connect_clicked(move |_| {
            let ctx = c.grid_context();
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Escape,
                    ctrl: false,
                    shift: false,
                },
                ctx,
            );
            c.dispatch_vim_action(act);
        });
        let c = Rc::clone(&ctrl);
        sound_overlay
            .list_box
            .connect_row_activated(move |_lb, row| {
                let idx = row.index().max(0) as usize;
                let choice = c.sound_choices.borrow().get(idx).cloned();
                if let Some(choice) = choice {
                    let back_mode = if c.stack.visible_child_name().as_deref() == Some("preview") {
                        VimMode::Preview
                    } else {
                        VimMode::Normal
                    };
                    c.vim.borrow_mut().set_mode(back_mode);
                    c.apply_sound_value(choice.value, &choice.label);
                }
            });
    }

    // Window-level CAPTURE-phase key controller for first-class Vim mode
    {
        let key_ctrl = gtk::EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk::PropagationPhase::Capture);
        let c = Rc::clone(&ctrl);
        key_ctrl.connect_key_pressed(move |_controller, keyval, _keycode, mods| {
            let Some(input) = translate_gdk_key(keyval, mods) else {
                return glib::Propagation::Proceed;
            };

            let current_mode = c.vim.borrow().mode;
            if current_mode == VimMode::Search
                && !matches!(input.key, LogicalKey::Enter | LogicalKey::Escape)
            {
                return glib::Propagation::Proceed;
            }

            let grid_ctx = c.grid_context();

            let action = c.vim.borrow_mut().handle_key(input, grid_ctx);
            c.dispatch_vim_action(action);

            if current_mode == VimMode::Search || action != VimAction::None || c.vim.borrow().pending_key.is_some() {
                glib::Propagation::Stop
            } else {
                // Swallow unknown normal-mode keys too so GridView typeahead doesn't steal focus
                if matches!(
                    current_mode,
                    VimMode::Normal
                        | VimMode::Preview
                        | VimMode::ConfirmDelete
                        | VimMode::Help
                        | VimMode::SoundPicker
                ) {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        });
        window.add_controller(key_ctrl);
    }

    // Async worker result consumer on GTK main loop
    {
        let c = Rc::clone(&ctrl);
        glib::MainContext::default().spawn_local(async move {
            while let Ok(msg) = result_rx.recv().await {
                match msg {
                    WorkResult::ThumbPixels {
                        generation,
                        item_id,
                        width,
                        height,
                        rgba,
                    } => {
                        if generation == c.worker.current_generation() {
                            c.gallery.on_thumb_pixels(&item_id, width, height, rgba);
                        }
                    }
                    WorkResult::FullImageReady { item_id, bytes, .. } => {
                        if c.preview.active_item_id().as_deref() == Some(item_id.as_str()) {
                            c.preview.set_image_bytes(&item_id, &bytes);
                        }
                    }
                    WorkResult::Error { item_id, message, .. } => {
                        if c.preview.active_item_id().as_deref() == Some(item_id.as_str()) {
                            c.status_line
                                .show_toast(&format!("Load error: {message}"), ToastKind::Err);
                        }
                    }
                }
            }
        });
    }

    if daemon_mode {
        // Keep the daemon process alive across window hides.
        let hold_guard = Box::leak(Box::new(app.hold()));
        let _ = hold_guard;

        let c_close = Rc::clone(&ctrl);
        window.connect_close_request(move |_| {
            if c_close.shutting_down.get() {
                glib::Propagation::Proceed
            } else {
                c_close.quit_or_hide();
                glib::Propagation::Stop
            }
        });

        if let Some(rx) = daemon_rx {
            let c = Rc::clone(&ctrl);
            glib::MainContext::default().spawn_local(async move {
                while let Ok(cmd) = rx.recv().await {
                    match cmd {
                        DaemonCommand::Toggle { source, select } => {
                            if c.window.is_visible() {
                                c.quit_or_hide();
                            } else {
                                c.active_source.set(source);
                                c.top_bar
                                    .set_recording_state(record::load_active_recording().is_some());
                                c.window.set_visible(true);
                                c.window.present();
                                c.gallery.grid.grab_focus();
                                c.reload_sources_async(select, false);
                            }
                        }
                        DaemonCommand::Show { source, select } => {
                            c.active_source.set(source);
                            c.top_bar
                                .set_recording_state(record::load_active_recording().is_some());
                            c.window.set_visible(true);
                            c.window.present();
                            c.gallery.grid.grab_focus();
                            c.reload_sources_async(select, false);
                        }
                        DaemonCommand::Hide => {
                            c.quit_or_hide();
                        }
                        DaemonCommand::RecHudShow => {
                            let cfg = c.config.borrow().clone();
                            c.top_bar.set_recording_state(true);
                            rec_hud::open_or_show_rec_hud(&c.app, &cfg, &c.rec_hud);
                        }
                        DaemonCommand::RecHudHide => {
                            c.top_bar.set_recording_state(false);
                            rec_hud::hide_rec_hud(&c.rec_hud);
                        }
                        DaemonCommand::Pin { target } => {
                            let cfg = c.config.borrow().clone();
                            let (tx, rx_pin) = async_channel::bounded(1);
                            std::thread::spawn(move || {
                                let res = actions::resolve_item_or_path(&cfg, &target).and_then(
                                    |resolved| match resolved {
                                        ResolvedTarget::Item(item) => {
                                            Ok((actions::load_item_bytes(&item)?, item.label))
                                        }
                                        ResolvedTarget::DirectFile(p) => {
                                            let name = p
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("pin")
                                                .to_string();
                                            Ok((std::fs::read(&p)?, name))
                                        }
                                    },
                                );
                                let _ = tx.send_blocking(res);
                            });
                            let c_pin = Rc::clone(&c);
                            glib::MainContext::default().spawn_local(async move {
                                if let Ok(Ok((bytes, label))) = rx_pin.recv().await {
                                    let _ = pin::open_pin_window(&c_pin.app, bytes, &label);
                                }
                            });
                        }
                        DaemonCommand::Ping => {}
                        DaemonCommand::Quit => {
                            c.shutting_down.set(true);
                            daemon::remove_socket();
                            c.window.close();
                            c.app.quit();
                            break;
                        }
                    }
                }
            });
        }

        // Pre-warm history silently in the background so the first toggle is instant.
        ctrl.reload_sources_async(initial_select, false);
    } else {
        window.present();
        gallery.grid.grab_focus();
        ctrl.reload_sources_async(initial_select, true);
    }
}

fn translate_gdk_key(keyval: gdk::Key, mods: gdk::ModifierType) -> Option<KeyInput> {
    let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);

    let key = match keyval {
        gdk::Key::Return | gdk::Key::KP_Enter => LogicalKey::Enter,
        gdk::Key::space => LogicalKey::Space,
        gdk::Key::Escape => LogicalKey::Escape,
        gdk::Key::Tab => LogicalKey::Tab,
        gdk::Key::ISO_Left_Tab => LogicalKey::BackTab,
        gdk::Key::Up => LogicalKey::Up,
        gdk::Key::Down => LogicalKey::Down,
        gdk::Key::Left => LogicalKey::Left,
        gdk::Key::Right => LogicalKey::Right,
        gdk::Key::Delete => LogicalKey::Delete,
        gdk::Key::plus | gdk::Key::KP_Add => LogicalKey::Plus,
        gdk::Key::minus | gdk::Key::KP_Subtract => LogicalKey::Minus,
        _ => {
            let ch = keyval.to_unicode()?;
            if ch.is_control() {
                return None;
            }
            LogicalKey::Char(ch)
        }
    };

    Some(KeyInput { key, ctrl, shift })
}
