use std::ffi::{CString, c_char, c_int, c_void};

use gtk4 as gtk;
use gtk::prelude::ObjectType;

#[repr(C)]
#[allow(dead_code)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Layer {
    Background = 0,
    Bottom = 1,
    Top = 2,
    Overlay = 3,
}

#[repr(C)]
#[allow(dead_code)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Edge {
    Left = 0,
    Right = 1,
    Top = 2,
    Bottom = 3,
}

#[repr(C)]
#[allow(dead_code)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum KeyboardMode {
    None = 0,
    Exclusive = 1,
    OnDemand = 2,
}

#[link(name = "gtk4-layer-shell")]
unsafe extern "C" {
    fn gtk_layer_is_supported() -> c_int;
    fn gtk_layer_init_for_window(window: *mut c_void);
    fn gtk_layer_is_layer_window(window: *mut c_void) -> c_int;
    fn gtk_layer_set_namespace(window: *mut c_void, name_space: *const c_char);
    fn gtk_layer_set_layer(window: *mut c_void, layer: c_int);
    fn gtk_layer_set_anchor(window: *mut c_void, edge: c_int, anchor_to_edge: c_int);
    fn gtk_layer_set_margin(window: *mut c_void, edge: c_int, margin_size: c_int);
    fn gtk_layer_set_exclusive_zone(window: *mut c_void, exclusive_zone: c_int);
    fn gtk_layer_set_keyboard_mode(window: *mut c_void, mode: c_int);
    fn gtk_layer_set_respect_close(window: *mut c_void, respect_close: c_int);
}

pub fn is_supported() -> bool {
    unsafe { gtk_layer_is_supported() != 0 }
}

pub fn is_layer_window(window: &gtk::ApplicationWindow) -> bool {
    unsafe { gtk_layer_is_layer_window(window.as_ptr().cast::<c_void>()) != 0 }
}

/// Initialize `window` as a centered, pinned `Layer::Overlay` surface outside WM
/// window management (matching `rofi`'s behavior on Wayland compositors).
/// Must be called before `window.present()` and after GTK display initialization.
pub fn init_overlay(window: &gtk::ApplicationWindow, namespace: &str) -> bool {
    if !is_supported() {
        return false;
    }
    let ns = CString::new(namespace).unwrap_or_else(|_| CString::new("tack").unwrap());
    let ptr = window.as_ptr().cast::<c_void>();
    unsafe {
        gtk_layer_init_for_window(ptr);
        gtk_layer_set_namespace(ptr, ns.as_ptr());
        gtk_layer_set_layer(ptr, Layer::Overlay as c_int);
        gtk_layer_set_exclusive_zone(ptr, -1);
        gtk_layer_set_keyboard_mode(ptr, KeyboardMode::Exclusive as c_int);
        gtk_layer_set_respect_close(ptr, 1);
    }
    true
}

/// Initialize `window` as a draggable, pinned floating image overlay (`tack-pin`)
/// anchored to Top+Left so drag offsets map directly to layer margins.
pub fn init_pin(
    window: &gtk::ApplicationWindow,
    namespace: &str,
    margin_x: i32,
    margin_y: i32,
) -> bool {
    if !is_supported() {
        return false;
    }
    let ns = CString::new(namespace).unwrap_or_else(|_| CString::new("tack-pin").unwrap());
    let ptr = window.as_ptr().cast::<c_void>();
    unsafe {
        gtk_layer_init_for_window(ptr);
        gtk_layer_set_namespace(ptr, ns.as_ptr());
        gtk_layer_set_layer(ptr, Layer::Overlay as c_int);
        gtk_layer_set_anchor(ptr, Edge::Left as c_int, 1);
        gtk_layer_set_anchor(ptr, Edge::Top as c_int, 1);
        gtk_layer_set_margin(ptr, Edge::Left as c_int, margin_x.max(0));
        gtk_layer_set_margin(ptr, Edge::Top as c_int, margin_y.max(0));
        gtk_layer_set_exclusive_zone(ptr, -1);
        gtk_layer_set_keyboard_mode(ptr, KeyboardMode::OnDemand as c_int);
        gtk_layer_set_respect_close(ptr, 1);
    }
    true
}

pub fn set_pin_position(window: &gtk::ApplicationWindow, x: i32, y: i32) {
    if !is_layer_window(window) {
        return;
    }
    let ptr = window.as_ptr().cast::<c_void>();
    unsafe {
        gtk_layer_set_margin(ptr, Edge::Left as c_int, x.max(0));
        gtk_layer_set_margin(ptr, Edge::Top as c_int, y.max(0));
    }
}

/// Initialize `window` as a compact, non-focus-stealing top-right REC indicator pill (`tack-rec`).
/// Pair with niri's `layer-rule { match namespace="^tack-rec$"; block-out-from "screen-capture"; }`.
pub fn init_rec_hud(window: &gtk::ApplicationWindow, namespace: &str) -> bool {
    if !is_supported() {
        return false;
    }
    let ns = CString::new(namespace).unwrap_or_else(|_| CString::new("tack-rec").unwrap());
    let ptr = window.as_ptr().cast::<c_void>();
    unsafe {
        gtk_layer_init_for_window(ptr);
        gtk_layer_set_namespace(ptr, ns.as_ptr());
        gtk_layer_set_layer(ptr, Layer::Overlay as c_int);
        gtk_layer_set_anchor(ptr, Edge::Top as c_int, 1);
        gtk_layer_set_anchor(ptr, Edge::Right as c_int, 1);
        gtk_layer_set_margin(ptr, Edge::Top as c_int, 16);
        gtk_layer_set_margin(ptr, Edge::Right as c_int, 16);
        gtk_layer_set_exclusive_zone(ptr, -1);
        gtk_layer_set_keyboard_mode(ptr, KeyboardMode::None as c_int);
        gtk_layer_set_respect_close(ptr, 1);
    }
    true
}
