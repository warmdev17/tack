use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use gtk4 as gtk;
use gtk::prelude::*;
use gtk::{gio, glib};

use crate::config::Config;
use crate::gui::{layer_shell, theme};
use crate::record;

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn build_rec_hud_window(
    app: &gtk::Application,
    config: Config,
    quit_app_on_stop: bool,
) -> gtk::ApplicationWindow {
    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title("tack recording")
        .build();
    win.set_decorated(false);
    win.set_resizable(false);

    let is_layer = layer_shell::init_rec_hud(&win, "tack-rec");
    if is_layer {
        win.add_css_class("tack-rec-window");
    }

    let pill = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    pill.add_css_class("tack-rec-pill");

    let dot = gtk::Label::new(Some("●"));
    dot.add_css_class("rec-dot");

    let timer_label = gtk::Label::new(Some("REC 00:00"));
    timer_label.add_css_class("rec-timer");

    let mode_label = gtk::Label::new(Some("REGION"));
    mode_label.add_css_class("rec-mode");

    let stop_btn = gtk::Button::with_label("■ Stop");
    stop_btn.add_css_class("rec-stop-btn");
    stop_btn.set_focusable(false);

    pill.append(&dot);
    pill.append(&timer_label);
    pill.append(&mode_label);
    pill.append(&stop_btn);
    win.set_child(Some(&pill));

    let stopping = Rc::new(Cell::new(false));
    {
        let stopping = Rc::clone(&stopping);
        let cfg = config.clone();
        let stop_btn_ref = stop_btn.clone();
        let timer_ref = timer_label.clone();
        let win_ref = win.clone();
        let app_ref = app.clone();
        stop_btn.connect_clicked(move |_| {
            if stopping.get() {
                return;
            }
            stopping.set(true);
            stop_btn_ref.set_sensitive(false);
            timer_ref.set_text("SAVING...");

            let cfg_bg = cfg.clone();
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let res = record::stop_recording(&cfg_bg, true, true);
                let _ = tx.send_blocking(res);
            });

            let win_done = win_ref.clone();
            let app_done = app_ref.clone();
            let stop_btn_done = stop_btn_ref.clone();
            let stopping_done = Rc::clone(&stopping);
            glib::MainContext::default().spawn_local(async move {
                let _ = rx.recv().await;
                stopping_done.set(false);
                stop_btn_done.set_sensitive(true);
                if quit_app_on_stop {
                    win_done.close();
                    app_done.quit();
                } else {
                    win_done.set_visible(false);
                }
            });
        });
    }

    let blink = Cell::new(true);
    let win_tick = win.clone();
    let app_tick = app.clone();
    let dot_tick = dot.clone();
    let timer_tick = timer_label.clone();
    let mode_tick = mode_label.clone();
    let stopping_tick = Rc::clone(&stopping);
    glib::timeout_add_local(Duration::from_millis(500), move || {
        if stopping_tick.get() {
            return glib::ControlFlow::Continue;
        }
        if let Some(rec) = record::load_active_recording() {
            let elapsed = now_unix_secs().saturating_sub(rec.started_at_unix).max(0) as u64;
            timer_tick.set_text(&format!("REC {}", record::format_elapsed(elapsed)));
            mode_tick.set_text(&record::mode_badge_label(rec.mode, rec.format, rec.audio));

            let on = !blink.get();
            blink.set(on);
            if on {
                dot_tick.remove_css_class("rec-dot-dim");
            } else {
                dot_tick.add_css_class("rec-dot-dim");
            }
            if !win_tick.is_visible() {
                win_tick.set_visible(true);
                win_tick.present();
            }
            glib::ControlFlow::Continue
        } else if quit_app_on_stop {
            win_tick.close();
            app_tick.quit();
            glib::ControlFlow::Break
        } else {
            win_tick.set_visible(false);
            glib::ControlFlow::Continue
        }
    });

    win
}

/// Show (or create once) the floating REC pill inside the running `tack daemon`.
pub fn open_or_show_rec_hud(
    app: &gtk::Application,
    config: &Config,
    slot: &RefCell<Option<gtk::ApplicationWindow>>,
) {
    if let Some(existing) = slot.borrow().as_ref() {
        existing.set_visible(true);
        existing.present();
        return;
    }
    let win = build_rec_hud_window(app, config.clone(), false);
    win.present();
    *slot.borrow_mut() = Some(win);
}

/// Hide the daemon-hosted REC pill if present.
pub fn hide_rec_hud(slot: &RefCell<Option<gtk::ApplicationWindow>>) {
    if let Some(existing) = slot.borrow().as_ref() {
        existing.set_visible(false);
    }
}

/// Run the standalone floating REC pill when `tack daemon` is not running.
pub fn run_standalone_rec_hud(config: Config) -> Result<()> {
    if record::load_active_recording().is_none() {
        return Ok(());
    }

    glib::set_prgname(Some("dev.tack.rec"));
    glib::set_application_name("tack-rec");

    let app = gtk::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let cfg_cell = RefCell::new(Some(config));
    app.connect_activate(move |app| {
        theme::install_css();
        if let Some(cfg) = cfg_cell.borrow_mut().take() {
            let win = build_rec_hud_window(app, cfg, true);
            win.present();
        }
    });

    app.run_with_args(&[] as &[&str]);
    Ok(())
}
