use std::cell::Cell;
use std::rc::Rc;

use anyhow::{Context, Result};
use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::clipboard;
use crate::gui::{layer_shell, theme};

fn decode_texture(bytes: &[u8]) -> Result<gdk::Texture> {
    let gbytes = glib::Bytes::from(bytes);
    if let Ok(tex) = gdk::Texture::from_bytes(&gbytes) {
        return Ok(tex);
    }
    let img = image::load_from_memory(bytes)
        .context("failed decoding pinned image bytes")?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let raw = glib::Bytes::from_owned(img.into_raw());
    let mem = gdk::MemoryTexture::new(
        w as i32,
        h as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &raw,
        (w as usize) * 4,
    );
    Ok(mem.upcast())
}

fn initial_fit_size(iw: u32, ih: u32) -> (i32, i32) {
    let w = iw.max(1) as f64;
    let h = ih.max(1) as f64;
    let scale = (640.0 / w).min(480.0 / h).min(1.0);
    let fw = (w * scale).round().max(120.0) as i32;
    let fh = (h * scale).round().max(80.0) as i32;
    (fw, fh)
}

fn initial_centered_origin(fw: i32, fh: i32) -> (i32, i32) {
    if let Some(display) = gdk::Display::default()
        && let Some(mon_obj) = display.monitors().item(0)
        && let Ok(mon) = mon_obj.downcast::<gdk::Monitor>()
    {
        let geo = mon.geometry();
        let x = ((geo.width() - fw) / 2).max(24);
        let y = ((geo.height() - fh) / 2).max(24);
        return (x, y);
    }
    (320, 180)
}

/// Open a Snipaste-style draggable sticky overlay window inside an active `GtkApplication`.
pub fn open_pin_window(app: &gtk::Application, bytes: Vec<u8>, title: &str) -> Result<()> {
    let tex = decode_texture(&bytes)?;
    let (base_w, base_h) = initial_fit_size(tex.width() as u32, tex.height() as u32);
    let (init_x, init_y) = initial_centered_origin(base_w, base_h);

    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title(format!("tack pin — {title}"))
        .default_width(base_w)
        .default_height(base_h)
        .build();
    win.set_decorated(false);
    win.set_resizable(false);

    let is_layer = layer_shell::init_pin(&win, "tack-pin", init_x, init_y);
    if is_layer {
        win.add_css_class("tack-pin-window");
    }

    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.add_css_class("tack-pin-frame");
    frame.set_overflow(gtk::Overflow::Hidden);

    let picture = gtk::Picture::for_paintable(&tex);
    picture.set_content_fit(gtk::ContentFit::Fill);
    picture.set_can_shrink(true);
    picture.set_size_request(base_w, base_h);
    frame.append(&picture);
    win.set_child(Some(&frame));

    let pos_x = Rc::new(Cell::new(init_x));
    let pos_y = Rc::new(Cell::new(init_y));
    let zoom = Rc::new(Cell::new(1.0_f64));
    let opacity = Rc::new(Cell::new(1.0_f64));

    let apply_size = {
        let win = win.clone();
        let picture = picture.clone();
        Rc::new(move |z: f64| {
            let nw = ((base_w as f64) * z).round().max(80.0) as i32;
            let nh = ((base_h as f64) * z).round().max(60.0) as i32;
            picture.set_size_request(nw, nh);
            win.set_default_size(nw, nh);
        })
    };

    // Drag to reposition (add live deltas directly to current margins to prevent oscillation).
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    {
        let win = win.clone();
        let pos_x = Rc::clone(&pos_x);
        let pos_y = Rc::clone(&pos_y);
        drag.connect_drag_update(move |_g, dx, dy| {
            let nx = (pos_x.get() + dx.round() as i32).max(0);
            let ny = (pos_y.get() + dy.round() as i32).max(0);
            pos_x.set(nx);
            pos_y.set(ny);
            layer_shell::set_pin_position(&win, nx, ny);
        });
    }
    frame.add_controller(drag);

    // Scroll to zoom; Shift+scroll to adjust opacity.
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    {
        let win = win.clone();
        let zoom = Rc::clone(&zoom);
        let opacity = Rc::clone(&opacity);
        let apply_size = Rc::clone(&apply_size);
        scroll.connect_scroll(move |ctrl, _dx, dy| {
            let shift = ctrl
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            if shift {
                let delta = if dy < 0.0 { 0.08 } else { -0.08 };
                let next = (opacity.get() + delta).clamp(0.2, 1.0);
                opacity.set(next);
                win.set_opacity(next);
            } else {
                let factor = if dy < 0.0 { 1.12 } else { 1.0 / 1.12 };
                let next = (zoom.get() * factor).clamp(0.2, 3.0);
                zoom.set(next);
                apply_size(next);
            }
            glib::Propagation::Stop
        });
    }
    frame.add_controller(scroll);

    // Middle-click, right-click, or double-left-click closes the pin.
    let click = gtk::GestureClick::new();
    click.set_button(0);
    {
        let win = win.clone();
        click.connect_pressed(move |g, n_press, _x, _y| {
            let btn = g.current_button();
            if btn == 2 || btn == 3 || (btn == 1 && n_press == 2) {
                win.close();
            }
        });
    }
    frame.add_controller(click);

    // Keyboard shortcuts when focused (OnDemand interactivity).
    let key_ctrl = gtk::EventControllerKey::new();
    {
        let win = win.clone();
        let zoom = Rc::clone(&zoom);
        let opacity = Rc::clone(&opacity);
        let apply_size = Rc::clone(&apply_size);
        let raw_bytes = Rc::new(bytes);
        key_ctrl.connect_key_pressed(move |_ctrl, keyval, _code, mods| {
            let ctrl_down = mods.contains(gdk::ModifierType::CONTROL_MASK);
            match keyval {
                gdk::Key::Escape | gdk::Key::q => {
                    win.close();
                    glib::Propagation::Stop
                }
                gdk::Key::y => {
                    let _ = clipboard::copy_image_bytes(&raw_bytes);
                    glib::Propagation::Stop
                }
                gdk::Key::c if ctrl_down => {
                    let _ = clipboard::copy_image_bytes(&raw_bytes);
                    glib::Propagation::Stop
                }
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => {
                    let next = (zoom.get() * 1.12).clamp(0.2, 3.0);
                    zoom.set(next);
                    apply_size(next);
                    glib::Propagation::Stop
                }
                gdk::Key::minus | gdk::Key::KP_Subtract => {
                    let next = (zoom.get() / 1.12).clamp(0.2, 3.0);
                    zoom.set(next);
                    apply_size(next);
                    glib::Propagation::Stop
                }
                gdk::Key::_0 => {
                    zoom.set(1.0);
                    apply_size(1.0);
                    glib::Propagation::Stop
                }
                gdk::Key::bracketleft => {
                    let next = (opacity.get() - 0.1).clamp(0.2, 1.0);
                    opacity.set(next);
                    win.set_opacity(next);
                    glib::Propagation::Stop
                }
                gdk::Key::bracketright => {
                    let next = (opacity.get() + 0.1).clamp(0.2, 1.0);
                    opacity.set(next);
                    win.set_opacity(next);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
    }
    win.add_controller(key_ctrl);

    win.present();
    Ok(())
}

/// Launch a standalone pinned overlay process (used when `tack daemon` is not running).
pub fn run_standalone_pin(bytes: Vec<u8>, title: String) -> Result<()> {
    glib::set_prgname(Some("dev.tack.pin"));
    glib::set_application_name("tack-pin");

    let app = gtk::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let payload = std::cell::RefCell::new(Some((bytes, title)));
    let err_slot = std::rc::Rc::new(std::cell::RefCell::new(None::<anyhow::Error>));
    let err_cb = std::rc::Rc::clone(&err_slot);
    app.connect_activate(move |app| {
        theme::install_css();
        if let Some((bytes, title)) = payload.borrow_mut().take()
            && let Err(err) = open_pin_window(app, bytes, &title)
        {
            *err_cb.borrow_mut() = Some(err);
            app.quit();
        }
    });

    app.run_with_args(&[] as &[&str]);
    if let Some(err) = err_slot.borrow_mut().take() {
        return Err(err);
    }
    Ok(())
}
