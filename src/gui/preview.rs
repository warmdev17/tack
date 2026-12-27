use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gdk, glib};

use crate::model::HistoryItem;

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ZoomMode {
    Fit,
    Scale(f64),
}

#[derive(Clone)]
pub struct PreviewView {
    pub root: gtk::Box,
    title_label: gtk::Label,
    meta_label: gtk::Label,
    zoom_label: gtk::Label,
    pub back_btn: gtk::Button,
    pub copy_btn: gtk::Button,
    pub ocr_btn: gtk::Button,
    pub pin_btn: gtk::Button,
    pub edit_btn: gtk::Button,
    pub save_btn: gtk::Button,
    pub delete_btn: gtk::Button,
    scroll: gtk::ScrolledWindow,
    picture: gtk::Picture,
    active_item_id: Rc<RefCell<Option<String>>>,
    intrinsic_size: Rc<Cell<Option<(u32, u32)>>>,
    zoom_mode: Rc<Cell<ZoomMode>>,
}

impl Default for PreviewView {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewView {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        header.add_css_class("preview-header");

        let back_btn = gtk::Button::with_label("← Gallery [Esc]");
        back_btn.add_css_class("mocha-btn");
        back_btn.set_focusable(false);

        let title_box = gtk::Box::new(gtk::Orientation::Vertical, 1);
        title_box.set_hexpand(true);
        let title_label = gtk::Label::new(None);
        title_label.add_css_class("action-title");
        title_label.set_xalign(0.0);
        let meta_label = gtk::Label::new(None);
        meta_label.add_css_class("action-sub");
        meta_label.set_xalign(0.0);
        title_box.append(&title_label);
        title_box.append(&meta_label);

        let zoom_label = gtk::Label::new(Some("FIT"));
        zoom_label.add_css_class("zoom-pill");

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

        let save_btn = gtk::Button::with_label("Save [s]");
        save_btn.add_css_class("mocha-btn-green");
        save_btn.set_focusable(false);

        let delete_btn = gtk::Button::with_label("Delete [d]");
        delete_btn.add_css_class("mocha-btn-danger");
        delete_btn.set_focusable(false);

        header.append(&back_btn);
        header.append(&title_box);
        header.append(&zoom_label);
        header.append(&copy_btn);
        header.append(&ocr_btn);
        header.append(&pin_btn);
        header.append(&edit_btn);
        header.append(&save_btn);
        header.append(&delete_btn);

        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        picture.set_hexpand(true);
        picture.set_vexpand(true);

        let scroll = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .child(&picture)
            .build();
        scroll.add_css_class("preview-canvas");

        root.append(&header);
        root.append(&scroll);

        let view = Self {
            root,
            title_label,
            meta_label,
            zoom_label,
            back_btn,
            copy_btn,
            ocr_btn,
            pin_btn,
            edit_btn,
            save_btn,
            delete_btn,
            scroll,
            picture,
            active_item_id: Rc::new(RefCell::new(None)),
            intrinsic_size: Rc::new(Cell::new(None)),
            zoom_mode: Rc::new(Cell::new(ZoomMode::Fit)),
        };

        view.attach_pointer_controls();
        view
    }

    fn attach_pointer_controls(&self) {
        let scroll_ctrl =
            gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let this = self.clone();
        scroll_ctrl.connect_scroll(move |_ctrl, _dx, dy| {
            if dy < 0.0 {
                this.zoom_in();
            } else if dy > 0.0 {
                this.zoom_out();
            }
            glib::Propagation::Stop
        });
        self.scroll.add_controller(scroll_ctrl);

        let drag = gtk::GestureDrag::new();
        let start_adj = Rc::new(Cell::new((0.0f64, 0.0f64)));
        let scroll_begin = self.scroll.clone();
        let start_begin = Rc::clone(&start_adj);
        drag.connect_drag_begin(move |_g, _x, _y| {
            let h = scroll_begin.hadjustment().value();
            let v = scroll_begin.vadjustment().value();
            start_begin.set((h, v));
        });

        let scroll_upd = self.scroll.clone();
        drag.connect_drag_update(move |_g, dx, dy| {
            let (sh, sv) = start_adj.get();
            scroll_upd.hadjustment().set_value(sh - dx);
            scroll_upd.vadjustment().set_value(sv - dy);
        });
        self.scroll.add_controller(drag);
    }

    pub fn show_loading(&self, item: &HistoryItem) {
        *self.active_item_id.borrow_mut() = Some(item.id.clone());
        self.intrinsic_size.set(item.dimensions);
        self.zoom_mode.set(ZoomMode::Fit);
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.title_label.set_text(&item.label);
        self.meta_label
            .set_text(&format!("{} · Loading...", item.summary_line()));
        self.save_btn.set_sensitive(item.is_clipboard());
        self.apply_zoom();
    }

    pub fn set_image_bytes(&self, item_id: &str, bytes: &[u8]) {
        if self.active_item_id.borrow().as_deref() != Some(item_id) {
            return;
        }
        let gbytes = glib::Bytes::from(bytes);
        let Ok(tex) = gdk::Texture::from_bytes(&gbytes) else {
            self.meta_label.set_text("Failed decoding image");
            return;
        };
        let w = tex.width() as u32;
        let h = tex.height() as u32;
        self.intrinsic_size.set(Some((w, h)));
        self.picture.set_paintable(Some(&tex));
        self.meta_label
            .set_text(&format!("{w}x{h} · {}", crate::model::human_size(bytes.len() as u64)));
        self.apply_zoom();
    }

    pub fn active_item_id(&self) -> Option<String> {
        self.active_item_id.borrow().clone()
    }

    pub fn zoom_in(&self) {
        let next = match self.zoom_mode.get() {
            ZoomMode::Fit => self.effective_fit_scale().unwrap_or(1.0) * 1.25,
            ZoomMode::Scale(s) => s * 1.25,
        };
        self.zoom_mode.set(ZoomMode::Scale(next.clamp(0.1, 8.0)));
        self.apply_zoom();
    }

    pub fn zoom_out(&self) {
        let next = match self.zoom_mode.get() {
            ZoomMode::Fit => self.effective_fit_scale().unwrap_or(1.0) / 1.25,
            ZoomMode::Scale(s) => s / 1.25,
        };
        self.zoom_mode.set(ZoomMode::Scale(next.clamp(0.1, 8.0)));
        self.apply_zoom();
    }

    pub fn zoom_100(&self) {
        self.zoom_mode.set(ZoomMode::Scale(1.0));
        self.apply_zoom();
    }

    pub fn zoom_fit(&self) {
        self.zoom_mode.set(ZoomMode::Fit);
        self.apply_zoom();
    }

    fn effective_fit_scale(&self) -> Option<f64> {
        let (iw, ih) = self.intrinsic_size.get()?;
        let vw = self.scroll.width().max(1) as f64;
        let vh = self.scroll.height().max(1) as f64;
        Some((vw / iw as f64).min(vh / ih as f64).min(1.0))
    }

    fn apply_zoom(&self) {
        match self.zoom_mode.get() {
            ZoomMode::Fit => {
                self.picture.set_content_fit(gtk::ContentFit::Contain);
                self.picture.set_can_shrink(true);
                self.picture.set_size_request(-1, -1);
                self.picture.set_halign(gtk::Align::Fill);
                self.picture.set_valign(gtk::Align::Fill);
                self.zoom_label.set_text("FIT");
            }
            ZoomMode::Scale(scale) => {
                self.picture.set_content_fit(gtk::ContentFit::Fill);
                self.picture.set_can_shrink(false);
                if let Some((w, h)) = self.intrinsic_size.get() {
                    let sw = ((w as f64) * scale).round().max(16.0) as i32;
                    let sh = ((h as f64) * scale).round().max(16.0) as i32;
                    self.picture.set_size_request(sw, sh);
                }
                self.picture.set_halign(gtk::Align::Center);
                self.picture.set_valign(gtk::Align::Center);
                self.zoom_label
                    .set_text(&format!("{}%", (scale * 100.0).round() as i32));
            }
        }
    }
}
