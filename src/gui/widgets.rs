use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{glib, pango};

use crate::cli::SourceFilter;
use crate::model::HistoryItem;
use crate::sound::{SoundChoice, SoundSpec};
use crate::vim::VimMode;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ToastKind {
    Ok,
    Warn,
    Err,
}

#[derive(Clone)]
pub struct TopBar {
    pub root: gtk::Box,
    pub tab_all: gtk::Button,
    pub tab_saved: gtk::Button,
    pub tab_clip: gtk::Button,
    pub tab_fav: gtk::Button,
    pub tab_videos: gtk::Button,
    pub search_entry: gtk::Entry,
    pub sound_btn: gtk::Button,
    pub record_btn: gtk::Button,
    pub capture_btn: gtk::Button,
    pub refresh_btn: gtk::Button,
}

impl Default for TopBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TopBar {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        root.add_css_class("topbar");

        let brand = gtk::Label::new(Some("tack"));
        brand.add_css_class("brand-pill");

        let tab_all = gtk::Button::with_label("[1] All");
        tab_all.add_css_class("source-tab");
        tab_all.set_focusable(false);

        let tab_saved = gtk::Button::with_label("[2] Saved");
        tab_saved.add_css_class("source-tab");
        tab_saved.set_focusable(false);

        let tab_clip = gtk::Button::with_label("[3] Clip");
        tab_clip.add_css_class("source-tab");
        tab_clip.set_focusable(false);

        let tab_fav = gtk::Button::with_label("[4] ★");
        tab_fav.add_css_class("source-tab");
        tab_fav.set_focusable(false);

        let tab_videos = gtk::Button::with_label("[5] Videos");
        tab_videos.add_css_class("source-tab");
        tab_videos.set_focusable(false);

        let search_entry = gtk::Entry::new();
        search_entry.add_css_class("search-input");
        search_entry.set_placeholder_text(Some("  / search filename, dims, star..."));
        search_entry.set_hexpand(true);
        search_entry.set_can_focus(false);

        let sound_btn = gtk::Button::with_label("♪ builtin [S]");
        sound_btn.add_css_class("mocha-btn");
        sound_btn.set_focusable(false);

        let record_btn = gtk::Button::with_label("● Rec [R]");
        record_btn.add_css_class("mocha-btn");
        record_btn.set_focusable(false);

        let capture_btn = gtk::Button::with_label("Capture [c]");
        capture_btn.add_css_class("mocha-btn-accent");
        capture_btn.set_focusable(false);

        let refresh_btn = gtk::Button::with_label("Refresh [r]");
        refresh_btn.add_css_class("mocha-btn");
        refresh_btn.set_focusable(false);

        root.append(&brand);
        root.append(&tab_all);
        root.append(&tab_saved);
        root.append(&tab_clip);
        root.append(&tab_fav);
        root.append(&tab_videos);
        root.append(&search_entry);
        root.append(&sound_btn);
        root.append(&record_btn);
        root.append(&capture_btn);
        root.append(&refresh_btn);

        Self {
            root,
            tab_all,
            tab_saved,
            tab_clip,
            tab_fav,
            tab_videos,
            search_entry,
            sound_btn,
            record_btn,
            capture_btn,
            refresh_btn,
        }
    }

    pub fn set_sound_label(&self, raw_sound: &str) {
        let name = SoundSpec::parse(raw_sound).display_name();
        self.sound_btn.set_label(&format!("♪ {name} [S]"));
    }

    pub fn set_recording_state(&self, recording: bool) {
        if recording {
            self.record_btn.set_label("■ Stop [R]");
            self.record_btn.remove_css_class("mocha-btn");
            self.record_btn.add_css_class("mocha-btn-rec");
        } else {
            self.record_btn.set_label("● Rec [R]");
            self.record_btn.remove_css_class("mocha-btn-rec");
            self.record_btn.add_css_class("mocha-btn");
        }
    }

    pub fn update_tabs(
        &self,
        active: SourceFilter,
        all_count: usize,
        saved_count: usize,
        clip_count: usize,
        fav_count: usize,
        video_count: usize,
    ) {
        self.tab_all.set_label(&format!("[1] All ({all_count})"));
        self.tab_saved
            .set_label(&format!("[2] Saved ({saved_count})"));
        self.tab_clip.set_label(&format!("[3] Clip ({clip_count})"));
        self.tab_fav.set_label(&format!("[4] ★ ({fav_count})"));
        self.tab_videos
            .set_label(&format!("[5] Videos ({video_count})"));

        for (btn, filter) in [
            (&self.tab_all, SourceFilter::All),
            (&self.tab_saved, SourceFilter::Saved),
            (&self.tab_clip, SourceFilter::Clipboard),
            (&self.tab_fav, SourceFilter::Favorites),
            (&self.tab_videos, SourceFilter::Videos),
        ] {
            if active == filter {
                btn.add_css_class("active");
            } else {
                btn.remove_css_class("active");
            }
        }
    }
}

#[derive(Clone)]
pub struct ActionBar {
    pub root: gtk::Box,
    title: gtk::Label,
    subtitle: gtk::Label,
    pub play_btn: gtk::Button,
    pub gif_btn: gtk::Button,
    pub copy_btn: gtk::Button,
    pub ocr_btn: gtk::Button,
    pub pin_btn: gtk::Button,
    pub edit_btn: gtk::Button,
    pub path_btn: gtk::Button,
    pub save_btn: gtk::Button,
    pub delete_btn: gtk::Button,
}

impl Default for ActionBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionBar {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        root.add_css_class("action-strip");

        let info = gtk::Box::new(gtk::Orientation::Vertical, 1);
        info.set_hexpand(true);

        let title = gtk::Label::new(Some("No item selected"));
        title.add_css_class("action-title");
        title.set_xalign(0.0);
        title.set_ellipsize(pango::EllipsizeMode::Middle);
        title.set_single_line_mode(true);

        let subtitle = gtk::Label::new(Some(""));
        subtitle.add_css_class("action-sub");
        subtitle.set_xalign(0.0);
        subtitle.set_ellipsize(pango::EllipsizeMode::End);
        subtitle.set_single_line_mode(true);

        info.append(&title);
        info.append(&subtitle);

        let play_btn = gtk::Button::with_label("Play [↵]");
        play_btn.add_css_class("mocha-btn-accent");
        play_btn.set_focusable(false);
        play_btn.set_visible(false);

        let gif_btn = gtk::Button::with_label("GIF [x]");
        gif_btn.add_css_class("mocha-btn-green");
        gif_btn.set_focusable(false);
        gif_btn.set_visible(false);

        let copy_btn = gtk::Button::with_label("Copy [y]");
        copy_btn.add_css_class("mocha-btn-accent");
        copy_btn.set_focusable(false);

        let ocr_btn = gtk::Button::with_label("OCR [o]");
        ocr_btn.add_css_class("mocha-btn");
        ocr_btn.set_focusable(false);

        let pin_btn = gtk::Button::with_label("Pin [p]");
        pin_btn.add_css_class("mocha-btn");
        pin_btn.set_focusable(false);

        let edit_btn = gtk::Button::with_label("Edit [e]");
        edit_btn.add_css_class("mocha-btn");
        edit_btn.set_focusable(false);

        let path_btn = gtk::Button::with_label("Path [Y]");
        path_btn.add_css_class("mocha-btn");
        path_btn.set_focusable(false);

        let save_btn = gtk::Button::with_label("Save [s]");
        save_btn.add_css_class("mocha-btn-green");
        save_btn.set_focusable(false);

        let delete_btn = gtk::Button::with_label("Del [d]");
        delete_btn.add_css_class("mocha-btn-danger");
        delete_btn.set_focusable(false);

        root.append(&info);
        root.append(&play_btn);
        root.append(&gif_btn);
        root.append(&copy_btn);
        root.append(&ocr_btn);
        root.append(&pin_btn);
        root.append(&edit_btn);
        root.append(&path_btn);
        root.append(&save_btn);
        root.append(&delete_btn);

        Self {
            root,
            title,
            subtitle,
            play_btn,
            gif_btn,
            copy_btn,
            ocr_btn,
            pin_btn,
            edit_btn,
            path_btn,
            save_btn,
            delete_btn,
        }
    }

    pub fn set_item(&self, item: Option<&HistoryItem>) {
        match item {
            Some(item) => {
                self.title.set_text(&item.label);
                let sub = match item.file_path() {
                    Some(p) => format!("{} · {}", item.summary_line(), p.display()),
                    None => item.summary_line(),
                };
                self.subtitle.set_text(&sub);

                if item.is_video() {
                    self.play_btn.set_visible(true);
                    self.gif_btn.set_visible(true);
                    self.ocr_btn.set_visible(false);
                    self.pin_btn.set_visible(false);
                    self.edit_btn.set_visible(false);
                    self.save_btn.set_visible(false);
                    self.copy_btn.set_label("Copy URI [y]");
                    self.copy_btn.set_sensitive(true);
                    self.play_btn.set_sensitive(true);
                    self.gif_btn.set_sensitive(!item.is_gif_video());
                    self.path_btn.set_sensitive(true);
                    self.delete_btn.set_sensitive(true);
                } else {
                    self.play_btn.set_visible(false);
                    self.gif_btn.set_visible(false);
                    self.ocr_btn.set_visible(true);
                    self.pin_btn.set_visible(true);
                    self.edit_btn.set_visible(true);
                    self.save_btn.set_visible(true);
                    self.copy_btn.set_label("Copy [y]");
                    self.copy_btn.set_sensitive(true);
                    self.ocr_btn.set_sensitive(true);
                    self.pin_btn.set_sensitive(true);
                    self.edit_btn.set_sensitive(true);
                    self.path_btn.set_sensitive(true);
                    self.save_btn.set_sensitive(item.is_clipboard());
                    self.delete_btn
                        .set_sensitive(item.is_saved() || item.cliphist_id().is_some());
                }
            }
            None => {
                self.title.set_text("No item selected");
                self.subtitle
                    .set_text("Press [c] to capture, [R] to record, or [r] to refresh");
                self.play_btn.set_visible(false);
                self.gif_btn.set_visible(false);
                self.ocr_btn.set_visible(true);
                self.pin_btn.set_visible(true);
                self.edit_btn.set_visible(true);
                self.save_btn.set_visible(true);
                self.copy_btn.set_label("Copy [y]");
                self.copy_btn.set_sensitive(false);
                self.ocr_btn.set_sensitive(false);
                self.pin_btn.set_sensitive(false);
                self.edit_btn.set_sensitive(false);
                self.path_btn.set_sensitive(false);
                self.save_btn.set_sensitive(false);
                self.delete_btn.set_sensitive(false);
            }
        }
    }
}

#[derive(Clone)]
pub struct StatusLine {
    pub root: gtk::Box,
    mode_label: gtk::Label,
    marks_label: gtk::Label,
    filter_label: gtk::Label,
    toast_label: gtk::Label,
    right_label: gtk::Label,
    toast_seq: Rc<Cell<u64>>,
}

impl Default for StatusLine {
    fn default() -> Self {
        Self::new()
    }
}

impl StatusLine {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        root.add_css_class("statusline");

        let mode_label = gtk::Label::new(Some("NORMAL"));
        mode_label.add_css_class("mode-pill");
        mode_label.add_css_class("mode-normal");

        let marks_label = gtk::Label::new(None);
        marks_label.add_css_class("badge-mark");
        marks_label.set_visible(false);

        let filter_label = gtk::Label::new(None);
        filter_label.add_css_class("status-info");

        let toast_label = gtk::Label::new(None);
        toast_label.set_hexpand(true);
        toast_label.set_xalign(0.0);
        toast_label.set_ellipsize(pango::EllipsizeMode::End);
        toast_label.set_single_line_mode(true);

        let right_label = gtk::Label::new(Some("0/0 · ? help"));
        right_label.add_css_class("status-info");

        root.append(&mode_label);
        root.append(&marks_label);
        root.append(&filter_label);
        root.append(&toast_label);
        root.append(&right_label);

        Self {
            root,
            mode_label,
            marks_label,
            filter_label,
            toast_label,
            right_label,
            toast_seq: Rc::new(Cell::new(0)),
        }
    }

    pub fn set_marks_count(&self, count: usize) {
        if count > 0 {
            self.marks_label.set_text(&format!("{count} marked"));
            self.marks_label.set_visible(true);
        } else {
            self.marks_label.set_visible(false);
        }
    }

    pub fn set_mode(&self, mode: VimMode) {
        self.mode_label.set_text(mode.badge());
        for cls in [
            "mode-normal",
            "mode-preview",
            "mode-search",
            "mode-confirm",
            "mode-help",
            "mode-sound",
        ] {
            self.mode_label.remove_css_class(cls);
        }
        let active_cls = match mode {
            VimMode::Normal => "mode-normal",
            VimMode::Preview => "mode-preview",
            VimMode::Search => "mode-search",
            VimMode::ConfirmDelete => "mode-confirm",
            VimMode::Help => "mode-help",
            VimMode::SoundPicker => "mode-sound",
        };
        self.mode_label.add_css_class(active_cls);
    }

    pub fn set_filter(&self, query: &str) {
        if query.trim().is_empty() {
            self.filter_label.set_text("");
        } else {
            self.filter_label.set_text(&format!("filter: /{query}"));
        }
    }

    pub fn set_cursor_info(&self, idx: usize, total: usize, item: Option<&HistoryItem>) {
        let pos = if total == 0 {
            "0/0".to_string()
        } else {
            format!("{}/{}", idx + 1, total)
        };
        match item {
            Some(item) => {
                self.right_label
                    .set_text(&format!("{pos} · {} · ? help", item.summary_line()));
            }
            None => {
                self.right_label.set_text(&format!("{pos} · ? help"));
            }
        }
    }

    pub fn set_persistent_prompt(&self, text: &str, kind: ToastKind) {
        self.toast_seq.set(self.toast_seq.get().wrapping_add(1));
        self.apply_toast_style(kind);
        self.toast_label.set_text(text);
    }

    pub fn show_toast(&self, text: &str, kind: ToastKind) {
        let seq = self.toast_seq.get().wrapping_add(1);
        self.toast_seq.set(seq);
        self.apply_toast_style(kind);
        self.toast_label.set_text(text);

        let toast_label = self.toast_label.clone();
        let toast_seq = Rc::clone(&self.toast_seq);
        glib::timeout_add_local_once(Duration::from_millis(2600), move || {
            if toast_seq.get() == seq {
                toast_label.set_text("");
            }
        });
    }

    pub fn clear_toast(&self) {
        self.toast_seq.set(self.toast_seq.get().wrapping_add(1));
        self.toast_label.set_text("");
    }

    fn apply_toast_style(&self, kind: ToastKind) {
        for cls in ["toast-ok", "toast-warn", "toast-err"] {
            self.toast_label.remove_css_class(cls);
        }
        let cls = match kind {
            ToastKind::Ok => "toast-ok",
            ToastKind::Warn => "toast-warn",
            ToastKind::Err => "toast-err",
        };
        self.toast_label.add_css_class(cls);
    }
}

pub fn build_help_overlay() -> gtk::Box {
    let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
    backdrop.add_css_class("help-backdrop");
    backdrop.set_hexpand(true);
    backdrop.set_vexpand(true);
    backdrop.set_halign(gtk::Align::Fill);
    backdrop.set_valign(gtk::Align::Fill);
    backdrop.set_visible(false);

    let center = gtk::Box::new(gtk::Orientation::Vertical, 10);
    center.add_css_class("help-card");
    center.set_halign(gtk::Align::Center);
    center.set_valign(gtk::Align::Center);
    center.set_hexpand(true);
    center.set_vexpand(true);
    center.set_margin_top(40);
    center.set_margin_bottom(40);

    let title = gtk::Label::new(Some("tack — Vim Keybindings"));
    title.add_css_class("help-title");
    title.set_xalign(0.0);
    center.append(&title);

    let cols = gtk::Box::new(gtk::Orientation::Horizontal, 28);

    let left = gtk::Box::new(gtk::Orientation::Vertical, 4);
    add_help_section(&left, "NORMAL (Gallery)");
    add_help_rows(
        &left,
        &[
            ("h / j / k / l", "Move grid cursor (or arrows)"),
            ("gg / G", "Jump to top / bottom"),
            ("Ctrl-d / Ctrl-u", "Half-page down / up"),
            ("Enter / Space", "Preview image / Play video"),
            ("y / Ctrl-c", "Copy image or video URI"),
            ("Y", "Copy path(s) (marked batch)"),
            ("x", "Export video to GIF"),
            ("o", "OCR extract text to clipboard"),
            ("p", "Pin floating sticky overlay"),
            ("e", "Annotate externally (swappy)"),
            ("* / f", "Toggle favorite star"),
            ("m / v / M", "Mark / mark+next / clear marks"),
            ("s", "Save clipboard image(s) to disk"),
            ("d / Delete", "Delete item(s) (with confirm)"),
        ],
    );

    let right = gtk::Box::new(gtk::Orientation::Vertical, 4);
    add_help_section(&right, "TABS & TOOLS");
    add_help_rows(
        &right,
        &[
            ("1 / 2 / 3 / 4 / 5", "All / Saved / Clip / ★ / Videos"),
            ("Tab / S-Tab", "Cycle source tabs"),
            ("/", "Live search filter"),
            ("c / R", "Capture shot / Record region"),
            ("S", "Choose capture sound"),
            ("r", "Refresh saved & clipboard"),
            ("Esc / q", "Clear marks/filter / hide"),
        ],
    );
    add_help_section(&right, "PREVIEW");
    add_help_rows(
        &right,
        &[
            ("h / l", "Previous / Next image"),
            ("+ / - / 0 / f", "Zoom in / out / 100% / Fit"),
            ("o / p / e / *", "OCR / Pin / Edit / Star"),
            ("Esc / Enter", "Return to Gallery"),
        ],
    );

    cols.append(&left);
    cols.append(&right);
    center.append(&cols);

    let footer = gtk::Label::new(Some("Press ? or Esc to close"));
    footer.add_css_class("status-muted");
    footer.set_xalign(0.0);
    center.append(&footer);

    backdrop.append(&center);
    backdrop
}

fn add_help_section(parent: &gtk::Box, heading: &str) {
    let lbl = gtk::Label::new(Some(heading));
    lbl.add_css_class("help-section");
    lbl.set_xalign(0.0);
    parent.append(&lbl);
}

fn add_help_rows(parent: &gtk::Box, rows: &[(&str, &str)]) {
    for (k, desc) in rows {
        let lbl = gtk::Label::new(Some(&format!("{k:<16} {desc}")));
        lbl.add_css_class("help-row");
        lbl.set_xalign(0.0);
        parent.append(&lbl);
    }
}

#[derive(Clone)]
pub struct SoundOverlay {
    pub root: gtk::Box,
    pub list_box: gtk::ListBox,
    pub preview_btn: gtk::Button,
    pub browse_btn: gtk::Button,
    pub apply_btn: gtk::Button,
    pub close_btn: gtk::Button,
}

impl Default for SoundOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundOverlay {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("help-backdrop");
        root.set_hexpand(true);
        root.set_vexpand(true);
        root.set_halign(gtk::Align::Fill);
        root.set_valign(gtk::Align::Fill);
        root.set_visible(false);

        let card = gtk::Box::new(gtk::Orientation::Vertical, 10);
        card.add_css_class("sound-card");
        card.set_halign(gtk::Align::Center);
        card.set_valign(gtk::Align::Center);
        card.set_hexpand(true);
        card.set_vexpand(true);
        card.set_margin_top(40);
        card.set_margin_bottom(40);

        let title = gtk::Label::new(Some("Capture Sound"));
        title.add_css_class("help-title");
        title.set_xalign(0.0);
        card.append(&title);

        let list_box = gtk::ListBox::new();
        list_box.add_css_class("sound-list");
        list_box.set_selection_mode(gtk::SelectionMode::Single);

        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .min_content_height(260)
            .max_content_height(340)
            .child(&list_box)
            .build();
        card.append(&scroll);

        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let preview_btn = gtk::Button::with_label("Preview [p]");
        preview_btn.add_css_class("mocha-btn");
        preview_btn.set_focusable(false);

        let browse_btn = gtk::Button::with_label("Browse File [f]");
        browse_btn.add_css_class("mocha-btn");
        browse_btn.set_focusable(false);

        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);

        let close_btn = gtk::Button::with_label("Cancel [Esc]");
        close_btn.add_css_class("mocha-btn");
        close_btn.set_focusable(false);

        let apply_btn = gtk::Button::with_label("Use Sound [Enter]");
        apply_btn.add_css_class("mocha-btn-accent");
        apply_btn.set_focusable(false);

        buttons.append(&preview_btn);
        buttons.append(&browse_btn);
        buttons.append(&spacer);
        buttons.append(&close_btn);
        buttons.append(&apply_btn);
        card.append(&buttons);

        let hint = gtk::Label::new(Some(
            "[j/k] move · [p/Space] preview · [Enter] select · [f] browse file · [Esc] close",
        ));
        hint.add_css_class("status-muted");
        hint.set_xalign(0.0);
        card.append(&hint);

        root.append(&card);

        Self {
            root,
            list_box,
            preview_btn,
            browse_btn,
            apply_btn,
            close_btn,
        }
    }

    pub fn populate(&self, choices: &[SoundChoice], current: &str) {
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }

        let current_spec = SoundSpec::parse(current);
        let mut active_idx = 0i32;

        for (idx, choice) in choices.iter().enumerate() {
            let is_active = choice.spec == current_spec;
            if is_active {
                active_idx = idx as i32;
            }

            let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let text_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
            text_col.set_hexpand(true);

            let title = gtk::Label::new(Some(&choice.label));
            title.add_css_class("sound-row-title");
            title.set_xalign(0.0);
            title.set_ellipsize(pango::EllipsizeMode::Middle);
            title.set_single_line_mode(true);

            let sub = gtk::Label::new(Some(&choice.subtitle));
            sub.add_css_class("sound-sub");
            sub.set_xalign(0.0);
            sub.set_ellipsize(pango::EllipsizeMode::Middle);
            sub.set_single_line_mode(true);

            text_col.append(&title);
            text_col.append(&sub);
            row_box.append(&text_col);

            if is_active {
                let badge = gtk::Label::new(Some("ACTIVE"));
                badge.add_css_class("sound-active-pill");
                badge.set_valign(gtk::Align::Center);
                row_box.append(&badge);
            }

            let row = gtk::ListBoxRow::new();
            row.set_focusable(false);
            row.set_child(Some(&row_box));
            self.list_box.append(&row);
        }

        if let Some(row) = self.list_box.row_at_index(active_idx) {
            self.list_box.select_row(Some(&row));
        }
    }

    pub fn selected_index(&self) -> usize {
        self.list_box
            .selected_row()
            .map(|r| r.index().max(0) as usize)
            .unwrap_or(0)
    }

    pub fn move_selection(&self, delta: i32, total: usize) {
        if total == 0 {
            return;
        }
        let current = self.selected_index() as isize;
        let next = (current + delta as isize).clamp(0, total as isize - 1) as i32;
        if let Some(row) = self.list_box.row_at_index(next) {
            self.list_box.select_row(Some(&row));
        }
    }
}
