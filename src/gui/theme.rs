use gtk4 as gtk;
use gtk::gdk;

pub const CATPPUCCIN_MOCHA_CSS: &str = r#"
/* Catppuccin Mocha Tokens:
 * Crust   #11111b | Mantle   #181825 | Base     #1e1e2e
 * Surface0 #313244 | Surface1 #45475a | Surface2 #585b70
 * Text    #cdd6f4 | Subtext0 #a6adc8 | Overlay0 #6c7086
 * Mauve   #cba6f7 | Green    #a6e3a1 | Blue     #89b4fa
 * Red     #f38ba8 | Yellow   #f9e2af | Peach    #fab387
 */

* {
    font-family: "JetBrainsMono Nerd Font", "JetBrains Mono", monospace;
}

window,
.tack-root {
    background-color: #1e1e2e;
    color: #cdd6f4;
}

window.tack-layer-window {
    background-color: transparent;
}

.tack-shell {
    background-color: #1e1e2e;
    border-radius: 12px;
    border: 1px solid #45475a;
}

.topbar {
    background-color: #181825;
    border-bottom: 1px solid #313244;
    padding: 8px 12px;
}

.brand-pill {
    background-color: #313244;
    color: #cba6f7;
    font-weight: 700;
    font-size: 13px;
    padding: 5px 10px;
    border-radius: 7px;
}

button.source-tab {
    background-color: #262738;
    color: #a6adc8;
    border: none;
    outline: none;
    border-radius: 8px;
    padding: 6px 12px;
    font-size: 12px;
    font-weight: 600;
    box-shadow: none;
    background-image: none;
    transition: none;
    animation: none;
}

button.source-tab:hover {
    background-color: #313244;
    color: #cdd6f4;
}

button.source-tab.active {
    background-color: #cba6f7;
    color: #11111b;
    font-weight: 700;
}

button.source-tab.active:hover {
    background-color: #d7bafa;
    color: #11111b;
}

entry.search-input,
searchentry.search-input {
    background-color: #262738;
    color: #cdd6f4;
    caret-color: #cba6f7;
    border: none;
    outline: none;
    box-shadow: none;
    border-radius: 8px;
    padding: 5px 12px;
    min-height: 28px;
    font-size: 12px;
    transition: none;
}

entry.search-input:focus,
searchentry.search-input:focus {
    background-color: #313244;
    box-shadow: inset 0 0 0 1px #89b4fa;
}

button.mocha-btn {
    background-color: #313244;
    color: #cdd6f4;
    border: none;
    outline: none;
    border-radius: 8px;
    padding: 6px 13px;
    font-size: 12px;
    font-weight: 600;
    box-shadow: none;
    background-image: none;
    transition: none;
    animation: none;
}

button.mocha-btn:hover {
    background-color: #45475a;
}

button.mocha-btn:active {
    background-color: #585b70;
}

button.mocha-btn:disabled {
    background-color: #242536;
    color: #6c7086;
}

button.mocha-btn-accent {
    background-color: #cba6f7;
    color: #11111b;
    border: none;
    outline: none;
    border-radius: 8px;
    padding: 6px 14px;
    font-size: 12px;
    font-weight: 700;
    box-shadow: none;
    background-image: none;
    transition: none;
    animation: none;
}

button.mocha-btn-accent:hover {
    background-color: #d7bafa;
}

button.mocha-btn-accent:active {
    background-color: #b48ef0;
}

button.mocha-btn-accent:disabled {
    background-color: #242536;
    color: #6c7086;
}

button.mocha-btn-green {
    background-color: #a6e3a1;
    color: #11111b;
    border: none;
    outline: none;
    border-radius: 8px;
    padding: 6px 14px;
    font-size: 12px;
    font-weight: 700;
    box-shadow: none;
    background-image: none;
    transition: none;
    animation: none;
}

button.mocha-btn-green:hover {
    background-color: #bcecb8;
}

button.mocha-btn-green:active {
    background-color: #8fd68a;
}

button.mocha-btn-green:disabled {
    background-color: #242536;
    color: #6c7086;
}

button.mocha-btn-danger {
    background-color: #452736;
    color: #f38ba8;
    border: none;
    outline: none;
    border-radius: 8px;
    padding: 6px 13px;
    font-size: 12px;
    font-weight: 600;
    box-shadow: none;
    background-image: none;
    transition: none;
    animation: none;
}

button.mocha-btn-danger:hover {
    background-color: #f38ba8;
    color: #11111b;
}

button.mocha-btn-danger:active {
    background-color: #e27495;
    color: #11111b;
}

button.mocha-btn-danger:disabled {
    background-color: #242536;
    color: #6c7086;
}

.gallery-scroll {
    background-color: #1e1e2e;
}

gridview.tack-grid {
    background-color: #1e1e2e;
    padding: 12px;
}

gridview.tack-grid > child {
    background-color: transparent;
    padding: 4px;
    border-radius: 11px;
    outline: none;
}

gridview.tack-grid > child:hover .thumb-card {
    background-color: #3a3c50;
    border-color: #585b70;
}

gridview.tack-grid > child:selected,
gridview.tack-grid > child:selected:focus {
    background-color: transparent;
}

gridview.tack-grid > child:selected .thumb-card {
    background-color: #313244;
    border: 2px solid #cba6f7;
    box-shadow: 0 0 0 1px rgba(203, 166, 247, 0.35);
}

.thumb-card {
    background-color: #262738;
    border: 2px solid transparent;
    border-radius: 10px;
    padding: 8px;
    transition: none;
}

.thumb-card:hover {
    background-color: #313244;
}

.thumb-frame {
    background-color: #181825;
    border-radius: 7px;
    min-width: 184px;
    min-height: 126px;
}

.thumb-label {
    color: #cdd6f4;
    font-size: 11px;
    font-weight: 600;
}

.thumb-meta {
    color: #a6adc8;
    font-size: 10px;
}

.badge-saved {
    background-color: #243b2c;
    color: #a6e3a1;
    border: none;
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10px;
    font-weight: 700;
}

.badge-clip {
    background-color: #23324a;
    color: #89b4fa;
    border: none;
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10px;
    font-weight: 700;
}

.badge-both {
    background-color: #1f3b3b;
    color: #94e2d5;
    border: none;
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10px;
    font-weight: 700;
}

.badge-video {
    background-color: #3a2a24;
    color: #fab387;
    border: none;
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10px;
    font-weight: 700;
}

button.mocha-btn-rec {
    background-color: #f38ba8;
    color: #11111b;
    border: none;
    outline: none;
    border-radius: 8px;
    padding: 6px 13px;
    font-size: 12px;
    font-weight: 700;
    box-shadow: none;
    background-image: none;
    transition: none;
    animation: none;
}

button.mocha-btn-rec:hover {
    background-color: #f5a3ba;
}

window.tack-rec-window {
    background-color: transparent;
}

.tack-rec-pill {
    background-color: rgba(24, 24, 37, 0.96);
    border: 1px solid #f38ba8;
    border-radius: 10px;
    padding: 6px 10px;
}

.rec-dot {
    color: #f38ba8;
    font-size: 12px;
    font-weight: 700;
}

.rec-dot-dim {
    color: #58313f;
}

.rec-timer {
    color: #cdd6f4;
    font-size: 12px;
    font-weight: 700;
}

.rec-mode {
    background-color: #313244;
    color: #fab387;
    border-radius: 5px;
    padding: 2px 6px;
    font-size: 10px;
    font-weight: 700;
}

button.rec-stop-btn {
    background-color: #f38ba8;
    color: #11111b;
    border: none;
    outline: none;
    border-radius: 6px;
    padding: 3px 9px;
    font-size: 11px;
    font-weight: 700;
    box-shadow: none;
    background-image: none;
    transition: none;
    animation: none;
}

button.rec-stop-btn:hover {
    background-color: #f5a3ba;
}

button.rec-stop-btn:disabled {
    background-color: #45475a;
    color: #a6adc8;
}

.badge-star {
    color: #f9e2af;
    font-size: 12px;
    font-weight: 700;
}

.badge-mark {
    background-color: #89b4fa;
    color: #11111b;
    border: none;
    border-radius: 5px;
    padding: 1px 6px;
    font-size: 10px;
    font-weight: 700;
}

.thumb-card.thumb-marked {
    background-color: #263147;
    border: 2px solid #89b4fa;
}

window.tack-pin-window {
    background-color: transparent;
}

.tack-pin-frame {
    background-color: #11111b;
    border-radius: 10px;
    border: 2px solid #cba6f7;
}

.action-strip {
    background-color: #181825;
    border-top: 1px solid #313244;
    padding: 7px 12px;
}

.action-title {
    color: #cdd6f4;
    font-size: 12px;
    font-weight: 700;
}

.action-sub {
    color: #a6adc8;
    font-size: 11px;
}

.preview-header {
    background-color: #181825;
    border-bottom: 1px solid #313244;
    padding: 8px 12px;
}

.preview-canvas {
    background-color: #11111b;
}

.zoom-pill {
    background-color: #313244;
    color: #a6adc8;
    border-radius: 6px;
    padding: 4px 8px;
    font-size: 11px;
    font-weight: 600;
}

.statusline {
    background-color: #11111b;
    border-top: 1px solid #313244;
    padding: 5px 12px;
    font-size: 11px;
}

.mode-pill {
    border-radius: 5px;
    padding: 2px 8px;
    font-weight: 700;
    font-size: 11px;
    color: #11111b;
}

.mode-normal {
    background-color: #cba6f7;
}

.mode-preview {
    background-color: #a6e3a1;
}

.mode-search {
    background-color: #89b4fa;
}

.mode-confirm {
    background-color: #f38ba8;
}

.mode-help {
    background-color: #f9e2af;
}

.mode-sound {
    background-color: #fab387;
}

.toast-ok {
    color: #a6e3a1;
    font-weight: 600;
}

.toast-err {
    color: #f38ba8;
    font-weight: 700;
}

.toast-warn {
    color: #f9e2af;
    font-weight: 700;
}

.status-muted {
    color: #6c7086;
}

.status-info {
    color: #a6adc8;
}

.help-backdrop {
    background-color: rgba(17, 17, 27, 0.72);
}

.help-card {
    background-color: #181825;
    border: 1px solid #cba6f7;
    border-radius: 12px;
    padding: 20px 24px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.55);
}

.help-title {
    color: #cba6f7;
    font-size: 15px;
    font-weight: 700;
}

.help-section {
    color: #89b4fa;
    font-size: 12px;
    font-weight: 700;
    margin-top: 6px;
}

.help-row {
    color: #cdd6f4;
    font-size: 11px;
}

.sound-card {
    background-color: #181825;
    border: 1px solid #fab387;
    border-radius: 12px;
    padding: 18px 20px;
    min-width: 520px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.55);
}

.sound-list {
    background-color: #11111b;
    border: 1px solid #313244;
    border-radius: 8px;
    padding: 4px;
}

.sound-list row {
    border-radius: 6px;
    padding: 6px 10px;
    margin: 2px 0;
}

.sound-list row:selected {
    background-color: rgba(250, 179, 135, 0.2);
    border: 1px solid #fab387;
}

.sound-row-title {
    color: #cdd6f4;
    font-size: 12px;
    font-weight: 600;
}

.sound-sub {
    color: #a6adc8;
    font-size: 10px;
}

.sound-active-pill {
    background-color: #243b2c;
    color: #a6e3a1;
    border: none;
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10px;
    font-weight: 700;
}

.empty-state {
    color: #6c7086;
    font-size: 13px;
}

scrollbar slider {
    background-color: #45475a;
    border-radius: 4px;
    min-width: 6px;
    min-height: 6px;
}

scrollbar slider:hover {
    background-color: #6c7086;
}
"#;

pub fn install_css() {
    if let Some(display) = gdk::Display::default() {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CATPPUCCIN_MOCHA_CSS);
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
    }
}
