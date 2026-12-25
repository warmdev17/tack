pub mod gallery;
pub mod layer_shell;
pub mod preview;
pub mod theme;
pub mod widgets;
pub mod worker;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use anyhow::Result;
use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::actions;
use crate::cache::CacheManager;
use crate::capture::{self, CaptureOutcome};
use crate::cli::{BackendChoice, CaptureArgs, CaptureMode, SourceFilter};
use crate::config::Config;
use crate::gui::gallery::GalleryView;
use crate::gui::preview::PreviewView;
use crate::gui::widgets::{
    ActionBar, SoundOverlay, StatusLine, ToastKind, TopBar, build_help_overlay,
};
use crate::gui::worker::{ThumbWorker, WorkResult};
use crate::model::{HistoryItem, filter_items, merge_and_order_items};
use crate::sound::{self, PreviewPlayer, SoundChoice, SoundSpec};
use crate::sources::{load_clipboard_items, saved::scan_saved_dir};
use crate::vim::{GridContext, KeyInput, LogicalKey, VimAction, VimMode, VimState};

struct AppController {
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
    all_items: RefCell<Vec<HistoryItem>>,
    filtered_items: RefCell<Vec<HistoryItem>>,
}

impl AppController {
    fn reload_sources(&self, select_id: Option<&str>) {
        self.worker.bump_generation();
        let (save_dir, recent_clip_count) = {
            let cfg = self.config.borrow();
            (cfg.save_dir.clone(), cfg.all_recent_clip_count)
        };
        let (saved, clip) = std::thread::scope(|scope| {
            let s = scope.spawn(|| scan_saved_dir(&save_dir).unwrap_or_default());
            let c = scope.spawn(|| load_clipboard_items().unwrap_or_default());
            (
                s.join().unwrap_or_default(),
                c.join().unwrap_or_default(),
            )
        });
        let merged = merge_and_order_items(saved.clone(), clip.clone(), recent_clip_count);

        *self.saved_items.borrow_mut() = saved;
        *self.clip_items.borrow_mut() = clip;
        *self.all_items.borrow_mut() = merged;

        self.apply_filter_and_source(select_id);
    }

    fn reload_sources_async(self: &Rc<Self>, select_id: Option<String>, show_loading: bool) {
        self.worker.bump_generation();
        if show_loading && self.gallery.is_empty() {
            self.status_line
                .show_toast("Loading history...", ToastKind::Ok);
        }
        let (save_dir, recent_clip_count) = {
            let cfg = self.config.borrow();
            (cfg.save_dir.clone(), cfg.all_recent_clip_count)
        };

        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let (saved, clip) = std::thread::scope(|scope| {
                let s = scope.spawn(|| scan_saved_dir(&save_dir).unwrap_or_default());
                let c = scope.spawn(|| load_clipboard_items().unwrap_or_default());
                (
                    s.join().unwrap_or_default(),
                    c.join().unwrap_or_default(),
                )
            });
            let merged = merge_and_order_items(saved.clone(), clip.clone(), recent_clip_count);
            let _ = tx.send_blocking((saved, clip, merged));
        });

        let this = Rc::clone(self);
        glib::MainContext::default().spawn_local(async move {
            let Ok((saved, clip, merged)) = rx.recv().await else {
                return;
            };
            *this.saved_items.borrow_mut() = saved;
            *this.clip_items.borrow_mut() = clip;
            *this.all_items.borrow_mut() = merged;
            this.apply_filter_and_source(select_id.as_deref());
            if show_loading {
                this.status_line.clear_toast();
            }
        });
    }

    fn apply_filter_and_source(&self, preserve_id: Option<&str>) {
        let active_source = self.active_source.get();
        let query = self.search_query.borrow().clone();
        let saved_count = self.saved_items.borrow().len();
        let clip_count = self.clip_items.borrow().len();

        self.top_bar
            .update_tabs(active_source, saved_count, clip_count);
        self.status_line.set_filter(&query);

        let fallback_id = preserve_id
            .map(str::to_string)
            .or_else(|| self.gallery.selected_item().map(|i| i.id));

        let visible = filter_items(&self.all_items.borrow(), active_source, &query);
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
                    self.window.close();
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
        let Some(item) = self.gallery.selected_item() else {
            return;
        };
        match actions::copy_item_path(&item, &self.cache) {
            Ok(path) => {
                if self.config.borrow().copy_closes_gui {
                    self.window.close();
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

    fn save_selected_clip(&self) {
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

    fn cycle_source(&self, delta: i32) {
        let next = match (self.active_source.get(), delta >= 0) {
            (SourceFilter::All, true) => SourceFilter::Saved,
            (SourceFilter::Saved, true) => SourceFilter::Clipboard,
            (SourceFilter::Clipboard, true) => SourceFilter::All,
            (SourceFilter::All, false) => SourceFilter::Clipboard,
            (SourceFilter::Saved, false) => SourceFilter::All,
            (SourceFilter::Clipboard, false) => SourceFilter::Saved,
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
            VimAction::ToggleHelp => self.toggle_help(),
            VimAction::OpenSoundPicker => self.open_sound_picker(),
            VimAction::CloseSoundPicker => self.close_sound_picker(),
            VimAction::SoundMove(delta) => self.move_sound_selection(delta),
            VimAction::SoundPreview => self.preview_selected_sound(),
            VimAction::SoundConfirm => self.confirm_selected_sound(),
            VimAction::SoundBrowseFile => self.browse_sound_file(),
            VimAction::Quit => self.window.close(),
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
        build_window(app, config, initial_source, initial_select, force_window);
    });

    // Pass empty argv so GTK does not try to parse clap's CLI flags
    app.run_with_args(&[] as &[&str]);
    Ok(())
}

fn build_window(
    app: &gtk::Application,
    config: Config,
    initial_source: SourceFilter,
    initial_select: Option<String>,
    force_window: bool,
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
        all_items: RefCell::new(Vec::new()),
        filtered_items: RefCell::new(Vec::new()),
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
        top_bar.sound_btn.connect_clicked(move |_| {
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Char('S'),
                    ctrl: false,
                    shift: true,
                },
                GridContext {
                    count: c.gallery.len(),
                    selected: c.gallery.selected_index(),
                    columns: c.gallery.visible_columns(),
                    page_rows: c.gallery.visible_rows(),
                    has_active_filter: !c.search_query.borrow().is_empty(),
                },
            );
            c.dispatch_vim_action(act);
        });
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
            .copy_btn
            .connect_clicked(move |_| c.yank_selected_image());
        let c = Rc::clone(&ctrl);
        action_bar
            .path_btn
            .connect_clicked(move |_| c.yank_selected_path());
        let c = Rc::clone(&ctrl);
        action_bar
            .save_btn
            .connect_clicked(move |_| c.save_selected_clip());
        let c = Rc::clone(&ctrl);
        action_bar
            .preview_btn
            .connect_clicked(move |_| c.open_preview(c.gallery.selected_index()));
        let c = Rc::clone(&ctrl);
        action_bar.delete_btn.connect_clicked(move |_| {
            if c.vim.borrow().mode == VimMode::Normal {
                c.vim
                    .borrow_mut()
                    .handle_key(KeyInput { key: LogicalKey::Char('d'), ctrl: false, shift: false }, GridContext {
                        count: c.gallery.len(),
                        selected: c.gallery.selected_index(),
                        columns: c.gallery.visible_columns(),
                        page_rows: c.gallery.visible_rows(),
                        has_active_filter: !c.search_query.borrow().is_empty(),
                    });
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
            .save_btn
            .connect_clicked(move |_| c.save_selected_clip());
        let c = Rc::clone(&ctrl);
        preview.delete_btn.connect_clicked(move |_| {
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Char('d'),
                    ctrl: false,
                    shift: false,
                },
                GridContext {
                    count: c.gallery.len(),
                    selected: c.gallery.selected_index(),
                    columns: c.gallery.visible_columns(),
                    page_rows: c.gallery.visible_rows(),
                    has_active_filter: !c.search_query.borrow().is_empty(),
                },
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
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Enter,
                    ctrl: false,
                    shift: false,
                },
                GridContext {
                    count: c.gallery.len(),
                    selected: c.gallery.selected_index(),
                    columns: c.gallery.visible_columns(),
                    page_rows: c.gallery.visible_rows(),
                    has_active_filter: !c.search_query.borrow().is_empty(),
                },
            );
            c.dispatch_vim_action(act);
        });
        let c = Rc::clone(&ctrl);
        sound_overlay.close_btn.connect_clicked(move |_| {
            let act = c.vim.borrow_mut().handle_key(
                KeyInput {
                    key: LogicalKey::Escape,
                    ctrl: false,
                    shift: false,
                },
                GridContext {
                    count: c.gallery.len(),
                    selected: c.gallery.selected_index(),
                    columns: c.gallery.visible_columns(),
                    page_rows: c.gallery.visible_rows(),
                    has_active_filter: !c.search_query.borrow().is_empty(),
                },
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

            let grid_ctx = GridContext {
                count: c.gallery.len(),
                selected: c.gallery.selected_index(),
                columns: c.gallery.visible_columns(),
                page_rows: c.gallery.visible_rows(),
                has_active_filter: !c.search_query.borrow().is_empty(),
            };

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

    window.present();
    gallery.grid.grab_focus();
    ctrl.reload_sources_async(initial_select, true);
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
