//! Settings window: small, grouped, and only the options that matter.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;

use crate::config::{StartupBehavior, Theme, EQ_BANDS, EQ_FREQUENCIES};
use crate::library;
use crate::player::{self, EQ_PRESETS};
use crate::{style, ui::prompt, APP_VERSION};

use super::App;

impl App {
    /// Open (or re-focus) the settings window.
    pub fn open_settings(self: &Rc<Self>) {
        let window = gtk::Window::builder()
            .title("Settings")
            .transient_for(&self.window)
            .modal(false)
            .default_width(520)
            .default_height(640)
            .build();

        let header = gtk::HeaderBar::new();
        window.set_titlebar(Some(&header));

        let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
        content.set_margin_top(14);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);

        // ---------------------------------------------------------- appearance
        let settings = self.settings.borrow().clone();
        let theme = gtk::DropDown::from_strings(&["Dark", "Light"]);
        theme.set_selected(if settings.theme == Theme::Light { 1 } else { 0 });
        {
            let app = Rc::clone(self);
            theme.connect_selected_notify(move |dropdown| {
                let theme = if dropdown.selected() == 1 {
                    Theme::Light
                } else {
                    Theme::Dark
                };
                {
                    let mut settings = app.settings.borrow_mut();
                    if settings.theme == theme {
                        return;
                    }
                    settings.theme = theme;
                }
                style::prefer_dark(theme == Theme::Light);
                app.css
                    .load_from_data(&style::stylesheet(theme == Theme::Light));
                app.equalizer.set_light(theme == Theme::Light);
                app.save_settings();
            });
        }
        content.append(&section(
            "Appearance",
            &[row_with("Theme", &theme)],
        ));

        // ----------------------------------------------------------- playback
        let startup = gtk::DropDown::from_strings(&[
            "Do nothing",
            "Restore the queue (paused)",
        ]);
        startup.set_selected(match settings.startup_behavior {
            StartupBehavior::Nothing => 0,
            StartupBehavior::RestoreQueue => 1,
        });
        {
            let app = Rc::clone(self);
            startup.connect_selected_notify(move |dropdown| {
                let behavior = if dropdown.selected() == 1 {
                    StartupBehavior::RestoreQueue
                } else {
                    StartupBehavior::Nothing
                };
                app.settings.borrow_mut().startup_behavior = behavior;
                app.save_settings();
            });
        }

        let remember = gtk::Switch::new();
        remember.set_active(settings.remember_playback_state);
        remember.set_valign(gtk::Align::Center);
        {
            let app = Rc::clone(self);
            remember.connect_active_notify(move |switch| {
                app.settings.borrow_mut().remember_playback_state = switch.is_active();
                app.save_settings();
            });
        }

        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        volume.set_draw_value(false);
        volume.set_hexpand(true);
        volume.set_value(settings.volume * 100.0);
        volume.set_size_request(160, -1);
        {
            let app = Rc::clone(self);
            let volume_scale = self.volume_scale.clone();
            volume.connect_value_changed(move |scale| {
                let value = scale.value() / 100.0;
                app.settings.borrow_mut().volume = value;
                volume_scale.set_value(scale.value());
                app.player.set_volume(value);
                app.save_settings();
            });
        }

        content.append(&section(
            "Playback",
            &[
                row_with("Startup behaviour", &startup),
                row_with("Remember playback state", &remember),
                row_with("Default volume", &volume),
            ],
        ));

        // -------------------------------------------------------- audio output
        let mut sinks = vec![("".to_string(), "Automatic".to_string())];
        sinks.extend(player::available_sinks());
        let labels: Vec<String> = sinks.iter().map(|(_, label)| label.clone()).collect();
        let label_refs: Vec<&str> = labels.iter().map(|label| label.as_str()).collect();
        let output = gtk::DropDown::from_strings(&label_refs);
        let current = sinks
            .iter()
            .position(|(factory, _)| *factory == settings.audio_sink)
            .unwrap_or(0);
        output.set_selected(current as u32);
        {
            let app = Rc::clone(self);
            let sinks = sinks.clone();
            output.connect_selected_notify(move |dropdown| {
                let index = dropdown.selected() as usize;
                if let Some((factory, _)) = sinks.get(index) {
                    app.settings.borrow_mut().audio_sink = factory.clone();
                    let _ = app.player.set_audio_sink(factory);
                    app.save_settings();
                }
            });
        }
        let sink_hint = gtk::Label::builder()
            .label("Audio output uses the system sink list.")
            .xalign(0.0)
            .build();
        sink_hint.add_css_class("dim");
        sink_hint.add_css_class("small");
        content.append(&section(
            "Audio output",
            &[row_with("Device", &output), sink_hint.clone().upcast()],
        ));

        // ----------------------------------------------------------- equalizer
        let mut eq_rows: Vec<gtk::Widget> = Vec::new();
        let eq_available = player::equalizer_available();
        let eq_switch = gtk::Switch::new();
        eq_switch.set_active(settings.equalizer_enabled && eq_available);
        eq_switch.set_valign(gtk::Align::Center);
        eq_switch.set_sensitive(eq_available);
        let eq_hint = gtk::Label::builder()
            .label(if eq_available {
                "10 bands, ±12 dB. Settings are saved."
            } else {
                "Equalizer unavailable: install gstreamer1.0-plugins-good."
            })
            .xalign(0.0)
            .build();
        eq_hint.add_css_class("dim");
        eq_hint.add_css_class("small");
        eq_rows.push(eq_hint.clone().upcast());

        let presets: Vec<&str> = EQ_PRESETS.iter().map(|(name, _)| *name).collect();
        let preset_dropdown = gtk::DropDown::from_strings(&presets);
        let preset_index = EQ_PRESETS
            .iter()
            .position(|(name, _)| *name == settings.equalizer_preset)
            .unwrap_or(0);
        preset_dropdown.set_selected(preset_index as u32);
        preset_dropdown.set_sensitive(eq_available);
        eq_rows.push(row_with("Preset", &preset_dropdown));

        let gains = settings.equalizer_bands();
        let band_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        band_box.set_homogeneous(true);
        let mut scales = Vec::new();
        for (index, gain) in gains.iter().enumerate() {
            let column = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let scale = gtk::Scale::with_range(gtk::Orientation::Vertical, -12.0, 12.0, 0.5);
            scale.set_inverted(true);
            scale.set_draw_value(false);
            scale.set_value(*gain);
            scale.set_size_request(20, 84);
            scale.set_tooltip_text(Some(&format!(
                "{} Hz",
                EQ_FREQUENCIES[index % EQ_FREQUENCIES.len()]
            )));
            let frequency = gtk::Label::new(Some(EQ_FREQUENCIES[index]));
            frequency.add_css_class("small");
            frequency.add_css_class("dim");
            column.append(&scale);
            column.append(&frequency);
            band_box.append(&column);
            scales.push(scale);
        }
        eq_rows.push(band_box.upcast());
        eq_rows.push(eq_switch.clone().upcast());

        let save_timer: Rc<RefCell<Option<gtk::glib::SourceId>>> = Rc::new(RefCell::new(None));
        for scale in &scales {
            let app = Rc::clone(self);
            let scales = scales.clone();
            let save_timer = Rc::clone(&save_timer);
            scale.connect_value_changed(move |_| {
                let mut gains = [0.0f64; EQ_BANDS];
                for (index, scale) in scales.iter().enumerate().take(EQ_BANDS) {
                    gains[index] = scale.value();
                }
                app.player.set_equalizer_gains(gains);
                app.settings.borrow_mut().equalizer_gains = gains.to_vec();
                if let Some(timer) = save_timer.borrow_mut().take() {
                    timer.remove();
                }
                let app_save = app.clone();
                let holder = Rc::clone(&save_timer);
                let timer = gtk::glib::timeout_add_local_once(Duration::from_millis(400), move || {
                    *holder.borrow_mut() = None;
                    app_save.save_settings();
                });
                *save_timer.borrow_mut() = Some(timer);
            });
        }
        {
            let app = Rc::clone(self);
            let scales = scales.clone();
            eq_switch.connect_active_notify(move |switch| {
                let enabled = switch.is_active();
                app.player.set_equalizer_enabled(enabled);
                app.settings.borrow_mut().equalizer_enabled = enabled && eq_available;
                app.save_settings();
                for scale in &scales {
                    scale.set_sensitive(enabled);
                }
            });
        }
        {
            let app = Rc::clone(self);
            let scales = scales.clone();
            let eq_switch = eq_switch.clone();
            preset_dropdown.connect_selected_notify(move |dropdown| {
                let index = dropdown.selected() as usize;
                let Some((name, gains)) = EQ_PRESETS.get(index) else {
                    return;
                };
                for (scale, gain) in scales.iter().zip(gains.iter()) {
                    scale.set_value(*gain);
                }
                app.player.set_equalizer_gains(*gains);
                {
                    let mut settings = app.settings.borrow_mut();
                    settings.equalizer_preset = (*name).to_string();
                    settings.equalizer_gains = gains.to_vec();
                }
                eq_switch.set_active(true);
                app.save_settings();
            });
        }
        content.append(&section("Equalizer", &eq_rows));

        // -------------------------------------------------------- music folders
        let folders_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let songs = self.db.song_count().unwrap_or(0);
        let library_hint = gtk::Label::builder()
            .label(format!("{songs} songs in the library"))
            .xalign(0.0)
            .build();
        library_hint.add_css_class("dim");
        library_hint.add_css_class("small");
        content.append(&section("MUSIC FOLDERS", &[library_hint.clone().upcast()]));
        content.append(&folders_box);

        let folder_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let add_folder = gtk::Button::with_label("Add folder…");
        let rescan = gtk::Button::with_label("Rescan library");
        folder_buttons.append(&add_folder);
        folder_buttons.append(&rescan);
        content.append(&folder_buttons);
        {
            let app = Rc::clone(self);
            add_folder.connect_clicked(move |_| app.add_folder_dialog());
        }
        {
            let app = Rc::clone(self);
            let folders_box = folders_box.clone();
            rescan.connect_clicked(move |_| {
                app.start_scan();
                let _ = &folders_box;
            });
        }
        refresh_folders(self, &folders_box);

        // --------------------------------------------------------------- cache
        let cache_size = library::artwork_cache_size(&self.paths.artwork_dir);
        let cache_label = gtk::Label::builder()
            .label(&format!("Album artwork cache: {}", human_bytes(cache_size)))
            .xalign(0.0)
            .build();
        cache_label.add_css_class("dim");
        cache_label.add_css_class("small");
        let clear_cache = gtk::Button::with_label("Clear artwork cache");
        {
            let app = Rc::clone(self);
            let cache_label = cache_label.clone();
            clear_cache.connect_clicked(move |_| {
                match library::clear_artwork_cache(&app.paths.artwork_dir) {
                    Ok(removed) => {
                        cache_label.set_label(&format!(
                            "Album artwork cache: {} after clearing {removed} files",
                            human_bytes(library::artwork_cache_size(&app.paths.artwork_dir))
                        ));
                        app.set_status(&format!("Removed {removed} cached artwork files"));
                        app.reload_all();
                    }
                    Err(err) => app.show_error("Cannot clear the cache", &err.to_string()),
                }
            });
        }
        content.append(&section(
            "Cache",
            &[cache_label.clone().upcast(), clear_cache.clone().upcast()],
        ));

        // --------------------------------------------------------------- about
        let about_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let about_label = gtk::Label::builder()
            .label(format!("Ultra Player {APP_VERSION} — GTK4, GStreamer, Rust"))
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build();
        about_label.add_css_class("small");
        let about_button = gtk::Button::with_label("About");
        about_row.append(&about_label);
        about_row.append(&about_button);
        {
            let parent = self.window.clone();
            about_button.connect_clicked(move |_| prompt::about(&parent, APP_VERSION));
        }
        content.append(&section("About", &[about_row.upcast()]));

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&content)
            .build();
        window.set_child(Some(&scroller));
        window.present();
    }
}

fn refresh_folders(app: &Rc<App>, container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    let folders = app.db.folders().unwrap_or_default();
    if folders.is_empty() {
        let hint = gtk::Label::builder()
            .label("No folders yet. Add one below.")
            .xalign(0.0)
            .build();
        hint.add_css_class("dim");
        hint.add_css_class("small");
        container.append(&hint);
        return;
    }
    for (id, path) in folders {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let label = gtk::Label::builder()
            .label(&path)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .tooltip_text(&path)
            .build();
        label.add_css_class("small");
        let remove = gtk::Button::with_label("Remove");
        remove.add_css_class("flat");
        row.append(&label);
        row.append(&remove);
        {
            let app = Rc::clone(app);
            let container = container.clone();
            let path = path.clone();
            remove.connect_clicked(move |_| {
                let confirmed = gtk::AlertDialog::builder()
                    .modal(true)
                    .message("Remove this folder?")
                    .detail(format!(
                        "{path}\n\nThe songs are removed from the library. Your files stay on disk."
                    ))
                    .buttons(["Cancel", "Remove"])
                    .cancel_button(0)
                    .default_button(0)
                    .build();
                let app = Rc::clone(&app);
                let container = container.clone();
                let window = app.window.clone();
                confirmed.choose(
                    Some(&window),
                    None::<&gtk::gio::Cancellable>,
                    move |result| {
                        if !matches!(result, Ok(1)) {
                            return;
                        }
                        if let Err(err) = app.db.remove_folder(id) {
                            app.show_error("Cannot remove the folder", &err.to_string());
                            return;
                        }
                        refresh_folders(&app, &container);
                        app.reload_all();
                    },
                );
            });
        }
        container.append(&row);
    }
}

fn section(title: &str, rows: &[gtk::Widget]) -> gtk::Box {
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let label = gtk::Label::builder()
        .label(title.to_uppercase())
        .xalign(0.0)
        .build();
    label.add_css_class("view-subtitle");
    box_.append(&label);
    for row in rows {
        if let Some(inner) = row.downcast_ref::<gtk::Box>() {
            inner.set_margin_start(2);
        }
        box_.append(row);
    }
    box_
}

fn row_with(label: &str, widget: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let text = gtk::Label::builder()
        .label(label)
        .xalign(0.0)
        .hexpand(true)
        .build();
    row.append(&text);
    row.append(widget);
    row.upcast()
}

fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let size = bytes as f64;
    if size < KB {
        format!("{bytes} B")
    } else if size < KB * KB {
        format!("{:.1} KB", size / KB)
    } else {
        format!("{:.1} MB", size / (KB * KB))
    }
}
