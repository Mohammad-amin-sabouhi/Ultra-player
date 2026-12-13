//! Application CSS.
//!
//! Both themes use one palette: deep forest `#05241F`, emerald `#0B5345`,
//! champagne `#DFB15B` and icy mint `#F4F8F5`. Panels are translucent with a
//! thin border and a soft shadow, which gives the glass look.

pub const DARK: &str = r#"
window {
  background-image: linear-gradient(160deg, #05241f 0%, #041e19 45%, #03170f 100%);
  color: #e9f4ef;
  font-size: 13px;
}
headerbar, .top-bar {
  background-image: linear-gradient(180deg, rgba(11, 83, 69, 0.92), rgba(6, 40, 34, 0.94));
  border-bottom: 1px solid rgba(223, 177, 91, 0.18);
  min-height: 44px;
  box-shadow: 0 1px 0 rgba(0, 0, 0, 0.35);
  color: #f6efdf;
}
headerbar .now-title { color: #f9f3e4; }
headerbar button { color: #eaf4ef; }
.sidebar {
  background-color: rgba(255, 255, 255, 0.04);
  border-right: 1px solid rgba(223, 177, 91, 0.12);
  padding: 8px;
}
.sidebar row {
  border-radius: 10px;
  padding: 8px 10px;
  margin: 2px 0;
  transition: background-color 160ms ease;
}
.sidebar row:hover { background-color: rgba(255, 255, 255, 0.07); }
.sidebar row:selected {
  background-image: none;
  background-color: #0b5345;
  color: #f9f3e4;
  box-shadow: inset 0 0 0 1px rgba(223, 177, 91, 0.35);
}
.song-row {
  padding: 6px 10px;
  margin: 2px 6px;
  border-radius: 10px;
  transition: background-color 160ms ease;
}
.song-row:hover { background-color: rgba(255, 255, 255, 0.06); }
.song-row:selected { background-color: rgba(255, 255, 255, 0.09); }
.song-row.playing {
  background-image: linear-gradient(90deg, rgba(11, 83, 69, 0.95), rgba(11, 83, 69, 0.25));
  box-shadow: inset 0 0 0 1px rgba(223, 177, 91, 0.35);
}
.row-cover { border-radius: 8px; }
.cover-box { border-radius: 8px; background-color: rgba(255, 255, 255, 0.07); }
.cover-art { border-radius: 8px; }
.row-cover-icon { color: rgba(233, 244, 239, 0.55); }
.accent { color: #dfb15b; }
.song-title { font-weight: 600; color: #e9f4ef; }
.song-subtitle { color: rgba(233, 244, 239, 0.62); font-size: 12px; }
.song-duration { color: rgba(233, 244, 239, 0.5); font-size: 12px; }
.song-star { color: #dfb15b; }
.player-bar {
  background-color: rgba(255, 255, 255, 0.05);
  border-top: 1px solid rgba(223, 177, 91, 0.16);
  padding: 8px 12px;
  box-shadow: 0 -10px 30px rgba(0, 0, 0, 0.28);
}
.view-title { font-size: 16px; font-weight: 700; padding: 10px 12px 4px 12px; color: #f3f8f5; }
.view-subtitle { color: rgba(233, 244, 239, 0.55); font-size: 12px; }
.album-cover { background-color: rgba(255, 255, 255, 0.08); border-radius: 10px; }
.empty-state { color: rgba(233, 244, 239, 0.5); padding: 24px; }
scale.seek trough { min-height: 3px; border-radius: 2px; background-image: none; background-color: rgba(255, 255, 255, 0.12); }
scale.seek highlight, scale.seek > trough > highlight { border-color: transparent; border-radius: 2px; background: #dfb15b; }
scale.seek slider { background-image: none; background-color: #f2e4c6; border: none; box-shadow: none; }
.speed-button { min-width: 40px; font-size: 11px; font-weight: 600; padding: 2px 6px; color: rgba(233, 244, 239, 0.78); }
.speed-button:hover { color: #dfb15b; }
progressbar.row-progress { min-height: 2px; margin: 2px 16px 0 16px; }
progressbar.row-progress trough { min-height: 2px; border-radius: 2px; background-color: rgba(255, 255, 255, 0.08); }
progressbar.row-progress progress { min-height: 2px; border-radius: 2px; background-color: #dfb15b; }
scale.volume trough { min-height: 3px; border-radius: 2px; background-image: none; background-color: rgba(255, 255, 255, 0.12); }
scale.volume highlight, scale.volume > trough > highlight { border-color: transparent; border-radius: 2px; background: #1f9c7d; }
scale.volume slider { background-image: none; background-color: #f2e4c6; border: none; box-shadow: none; }
zoomable, listview, list, columnview, gridview, viewport, stack {
  background: transparent;
}
entry, searchentry {
  background-color: rgba(255, 255, 255, 0.08);
  color: #e9f4ef;
  border-radius: 8px;
}
button.flat { background: none; border: none; box-shadow: none; padding: 5px; border-radius: 8px; }
button.flat:hover { background-color: rgba(255, 255, 255, 0.1); }
.player-bar button { color: #e9f4ef; }
.player-bar button image { color: #e9f4ef; }
.player-bar button:hover { color: #dfb15b; }
button.toggle:checked {
  color: #05241f;
  background-color: rgba(223, 177, 91, 0.95);
  border-radius: 8px;
}
.player-bar button.toggle:checked { color: #05241f; }
.toast {
  background-color: rgba(11, 83, 69, 0.9);
  color: #f9f3e4;
  border: 1px solid rgba(223, 177, 91, 0.35);
  border-radius: 999px;
  padding: 8px 18px;
  font-size: 12px;
  box-shadow: 0 12px 30px rgba(0, 0, 0, 0.4);
}
.popover, popover { background-color: #073a31; color: #e9f4ef; }
popover row { border-radius: 6px; padding: 4px 6px; }
list { background: transparent; }
scrolledwindow { background: transparent; }
"#;

pub const LIGHT: &str = r#"
window {
  background-image: linear-gradient(160deg, #f4f8f5 0%, #eef5f0 55%, #e6f1ea 100%);
  color: #10322b;
  font-size: 13px;
}
headerbar, .top-bar {
  background-image: linear-gradient(180deg, #0b5345, #083f34);
  border-bottom: 1px solid rgba(5, 36, 31, 0.4);
  min-height: 44px;
  box-shadow: 0 6px 20px rgba(5, 36, 31, 0.25);
  color: #f7f2e3;
}
headerbar .now-title { color: #fbf4e2; }
headerbar button { color: #f4f8f5; }
.sidebar {
  background-color: rgba(255, 255, 255, 0.6);
  border-right: 1px solid rgba(11, 83, 69, 0.14);
  padding: 8px;
}
.sidebar row {
  border-radius: 10px;
  padding: 8px 10px;
  margin: 2px 0;
  color: #10322b;
  transition: background-color 160ms ease;
}
.sidebar row:hover { background-color: rgba(11, 83, 69, 0.08); }
.sidebar row:selected {
  background-image: linear-gradient(90deg, #0b5345, #12705d);
  color: #fbf4e2;
  box-shadow: 0 4px 12px rgba(11, 83, 69, 0.28);
}
.song-row {
  padding: 6px 10px;
  margin: 2px 6px;
  border-radius: 10px;
  transition: background-color 160ms ease;
}
.song-row:hover { background-color: rgba(11, 83, 69, 0.07); }
.song-row:selected { background-color: rgba(11, 83, 69, 0.12); }
.song-row.playing {
  background-image: linear-gradient(90deg, rgba(11, 83, 69, 0.14), rgba(223, 177, 91, 0.16));
  box-shadow: inset 0 0 0 1px rgba(11, 83, 69, 0.18);
}
.row-cover { border-radius: 8px; }
.cover-box { border-radius: 8px; background-color: rgba(11, 83, 69, 0.08); }
.cover-art { border-radius: 8px; }
.row-cover-icon { color: rgba(16, 50, 43, 0.5); }
.accent { color: #0b5345; font-weight: 700; }
.song-title { font-weight: 600; color: #10322b; }
.song-subtitle { color: rgba(16, 50, 43, 0.68); font-size: 12px; }
.song-duration { color: rgba(16, 50, 43, 0.55); font-size: 12px; }
.song-star { color: #b98a2c; }
.player-bar {
  background-color: rgba(255, 255, 255, 0.78);
  border-top: 1px solid rgba(11, 83, 69, 0.14);
  padding: 8px 12px;
  box-shadow: 0 -8px 24px rgba(11, 83, 69, 0.1);
}
.view-title { font-size: 16px; font-weight: 700; padding: 10px 12px 4px 12px; color: #0b5345; }
.view-subtitle { color: rgba(16, 50, 43, 0.6); font-size: 12px; }
.album-cover { background-color: rgba(11, 83, 69, 0.1); border-radius: 10px; }
.empty-state { color: rgba(16, 50, 43, 0.5); padding: 24px; }
scale.seek trough { min-height: 3px; border-radius: 2px; background-image: none; background-color: rgba(11, 83, 69, 0.16); }
scale.seek highlight, scale.seek > trough > highlight { border-color: transparent; border-radius: 2px; background: #0b5345; }
scale.seek slider { background-image: none; background-color: #12705d; border: none; box-shadow: none; }
.speed-button { min-width: 40px; font-size: 11px; font-weight: 600; padding: 2px 6px; color: #0b5345; }
.speed-button:hover { color: #083f34; }
progressbar.row-progress { min-height: 2px; margin: 2px 16px 0 16px; }
progressbar.row-progress trough { min-height: 2px; border-radius: 2px; background-color: rgba(11, 83, 69, 0.12); }
progressbar.row-progress progress { min-height: 2px; border-radius: 2px; background-color: #0b5345; }
scale.volume trough { min-height: 3px; border-radius: 2px; background-image: none; background-color: rgba(11, 83, 69, 0.16); }
scale.volume highlight, scale.volume > trough > highlight { border-color: transparent; border-radius: 2px; background: #0b5345; }
scale.volume slider { background-image: none; background-color: #12705d; border: none; box-shadow: none; }
zoomable, listview, list, columnview, gridview, viewport, stack {
  background: transparent;
}
entry, searchentry {
  background-color: rgba(255, 255, 255, 0.85);
  color: #10322b;
  border-radius: 8px;
}
button.flat { background: none; border: none; box-shadow: none; padding: 5px; border-radius: 8px; }
button.flat:hover { background-color: rgba(11, 83, 69, 0.1); }
.player-bar button { color: #0b5345; }
.player-bar button image { color: #0b5345; }
.player-bar button:hover { color: #083f34; }
button.toggle:checked {
  color: #fbf4e2;
  background-color: #0b5345;
  border-radius: 8px;
}
.player-bar button.toggle:checked { color: #fbf4e2; }
.toast {
  background-color: rgba(255, 255, 255, 0.92);
  color: #0b5345;
  border: 1px solid rgba(11, 83, 69, 0.2);
  border-radius: 999px;
  padding: 8px 18px;
  font-size: 12px;
  box-shadow: 0 12px 28px rgba(11, 83, 69, 0.22);
}
.popover, popover { background-color: #ffffff; color: #10322b; }
popover row { border-radius: 6px; padding: 4px 6px; }
list { background: transparent; }
scrolledwindow { background: transparent; }
"#;

/// CSS applied to every window.
pub const BASE: &str = r#"
.small { font-size: 11px; }
.mono { font-feature-settings: "tnum"; }
.dim { opacity: 0.65; }
.now-title { font-weight: 700; }
.now-artist { font-size: 12px; opacity: 0.72; }
.equalizer { margin-right: 4px; }
"#;

/// Complete stylesheet for a theme.
pub fn stylesheet(light: bool) -> String {
    let mut css = String::with_capacity(8192);
    css.push_str(BASE);
    css.push_str(if light { LIGHT } else { DARK });
    css
}

/// Ask the toolkit for the light or the dark variant of its own theme.
///
/// Without this the widgets that GTK draws itself (lists, entries, menus, icon
/// colours) keep the system theme, which is dark on many desktops and hides the
/// text of the light theme.
pub fn prefer_dark(light: bool) {
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(!light);
        // Some desktops force a dark theme by name, and then the preference is
        // ignored. Adwaita is built into GTK and has both variants, so the app
        // always starts from a known base.
        settings.set_gtk_theme_name(Some("Adwaita"));
    }
}

/// Install the stylesheet on the default display.
pub fn apply(light: bool) {
    prefer_dark(light);
    let provider = gtk::CssProvider::new();
    provider.load_from_data(&stylesheet(light));
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}
