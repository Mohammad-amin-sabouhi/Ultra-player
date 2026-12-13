//! GTK4 user interface: main window, sidebar, views and the player bar.
//!
//! The UI owns the player and the database handle. Callbacks that outlive a
//! single call capture a `Weak<App>` where possible, so widgets and the
//! application object do not form reference cycles.

pub mod effects;
pub mod prompt;
pub mod settings;
pub mod songs;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::config::{Paths, Settings, StartupBehavior, Theme};
use crate::db::Database;
use crate::library::{self, ScanEvent, ScanSummary};
use crate::model::{sort_songs, RepeatMode, Song, SongPage, SortOrder};use crate::mpris::{MprisCommand, MprisHandle};
use crate::player::{self, PlaybackState, Player, PlayerEvent, SPEEDS};
use crate::tray::PlayerTray;
use crate::{style, APP_NAME, APP_VERSION};

use effects::Equalizer;
use ksni::blocking::TrayMethods;
use songs::{Loader, SongList, SongListHandlers};

/// Pages of the main stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Library,
    Artists,
    Albums,
    Favorites,
    Recent,
    History,
    Playlists,
    Queue,
    ArtistDetail,
    AlbumDetail,
    PlaylistDetail,
}

impl View {
    fn page(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Artists => "artists",
            Self::Albums => "albums",
            Self::Favorites => "favorites",
            Self::Recent => "recent",
            Self::History => "history",
            Self::Playlists => "playlists",
            Self::Queue => "queue",
            Self::ArtistDetail => "artist",
            Self::AlbumDetail => "album",
            Self::PlaylistDetail => "playlist",
        }
    }

    fn is_song_view(self) -> bool {
        matches!(
            self,
            Self::Library
                | Self::Favorites
                | Self::Recent
                | Self::History
                | Self::Queue
                | Self::ArtistDetail
                | Self::AlbumDetail
                | Self::PlaylistDetail
        )
    }
}

/// Every list widget of the window.
pub struct Views {
    pub library: Rc<SongList>,
    pub favorites: Rc<SongList>,
    pub recent: Rc<SongList>,
    pub history: Rc<SongList>,
    pub queue: Rc<SongList>,
    pub artist_songs: Rc<SongList>,
    pub album_songs: Rc<SongList>,
    pub playlist_songs: Rc<SongList>,
    pub artists: gtk::ListBox,
    pub albums: gtk::ListBox,
    pub playlists: gtk::ListBox,
}

pub struct App {
    pub app: gtk::Application,
    pub window: gtk::ApplicationWindow,
    pub paths: Paths,
    pub settings: RefCell<Settings>,
    pub db: Rc<Database>,
    pub player: Rc<Player>,
    pub player_events: async_channel::Receiver<PlayerEvent>,
    pub mpris: RefCell<Option<MprisHandle>>,
    pub mpris_tx: async_channel::Sender<MprisCommand>,
    /// The top bar icon, when the desktop has a tray.
    pub tray: RefCell<Option<ksni::blocking::Handle<PlayerTray>>>,
    pub tray_state: RefCell<Option<PlayerTray>>,
    pub speed_button: gtk::MenuButton,
    pub css: gtk::CssProvider,
    pub search: gtk::SearchEntry,
    pub status: gtk::Label,
    /// One message at a time, shown as a toast over the window.
    pub toast: gtk::Revealer,
    pub equalizer: Equalizer,
    pub stack: gtk::Stack,
    pub sidebar: gtk::ListBox,
    pub views: Views,
    pub view: Cell<View>,
    pub search_text: Rc<RefCell<String>>,
    pub scanning: Cell<bool>,
    pub scan_cancel: RefCell<Option<Arc<AtomicBool>>>,
    pub seek: gtk::Scale,
    pub seek_adjustment: gtk::Adjustment,
    pub time_now: gtk::Label,
    pub time_total: gtk::Label,
    pub play_button: gtk::Button,
    pub prev_button: gtk::Button,
    pub next_button: gtk::Button,
    pub favorite_button: gtk::ToggleButton,
    pub updating_favorite: Cell<bool>,
    pub shuffle_button: gtk::ToggleButton,
    pub repeat_button: gtk::ToggleButton,
    pub volume_scale: gtk::Scale,
    pub volume_button: gtk::Button,
    pub cover: gtk::Picture,
    pub now_title: gtk::Label,
    pub now_artist: gtk::Label,
    pub artist_name: RefCell<String>,
    pub album_key: RefCell<(String, String)>,
    pub playlist_id: Cell<Option<i64>>,
    pub position_timer: RefCell<Option<glib::SourceId>>,
    pub last_seek: Cell<Option<Instant>>,
    pub last_volume_save: Cell<Option<Instant>>,
    pub resume_at: Cell<Option<i64>>,
    pub status_timer: Rc<RefCell<Option<glib::SourceId>>>,
    /// Bumped when the library content changes, so pages reload only then.
    pub data_version: Cell<u64>,
    pub artists_version: Cell<u64>,
    pub albums_version: Cell<u64>,
    pub playlists_version: Cell<u64>,
}

impl App {
    /// Build the whole window. The player must already exist so its bus watch is
    /// listening before the first track is loaded.
    pub fn new(
        app: gtk::Application,
        paths: Paths,
        db: Database,
        settings: Settings,
        player: Rc<Player>,
        player_events: async_channel::Receiver<PlayerEvent>,
    ) -> Rc<Self> {
        let db = Rc::new(db);
        let (mpris_tx, mpris_rx) = async_channel::unbounded();

        let window = gtk::ApplicationWindow::builder()
            .application(&app)
            .title(APP_NAME)
            .default_width(settings.window_width)
            .default_height(settings.window_height)
            .build();

        let light = settings.theme == Theme::Light;
        style::prefer_dark(light);
        let css = gtk::CssProvider::new();
        css.load_from_data(&style::stylesheet(light));
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search songs")
            .width_chars(22)
            .build();
        let status = gtk::Label::builder()
            .xalign(0.5)
            .max_width_chars(70)
            .build();
        status.set_ellipsize(gtk::pango::EllipsizeMode::End);

        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::None);
        stack.set_hexpand(true);
        stack.set_vexpand(true);

        let sidebar = gtk::ListBox::new();
        sidebar.add_css_class("sidebar");
        sidebar.set_selection_mode(gtk::SelectionMode::Single);
        sidebar.set_size_request(172, -1);

        let bar = PlayerBar::build();

        let this = Rc::new_cyclic(|weak: &Weak<App>| {
            let weak = weak.clone();
            let views = build_views(&weak);
            let artists_page = list_page(&views.artists, "Artists", None);
            let albums_page = list_page(&views.albums, "Albums", None);
            let playlists_page = playlist_page(&views.playlists);

            stack.add_named(&views.library.widget, Some(View::Library.page()));
            stack.add_named(&artists_page, Some(View::Artists.page()));
            stack.add_named(&albums_page, Some(View::Albums.page()));
            stack.add_named(&views.favorites.widget, Some(View::Favorites.page()));
            stack.add_named(&views.recent.widget, Some(View::Recent.page()));
            stack.add_named(&views.history.widget, Some(View::History.page()));
            stack.add_named(&playlists_page, Some(View::Playlists.page()));
            stack.add_named(&views.queue.widget, Some(View::Queue.page()));
            stack.add_named(&views.artist_songs.widget, Some(View::ArtistDetail.page()));
            stack.add_named(&views.album_songs.widget, Some(View::AlbumDetail.page()));
            stack.add_named(
                &views.playlist_songs.widget,
                Some(View::PlaylistDetail.page()),
            );

            build_sidebar(&sidebar);

            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            panes.append(&sidebar);
            panes.append(&stack);
            panes.set_vexpand(true);
            content.append(&panes);
            content.append(&bar.root);

            // Messages live in one toast, so a scan never stacks up bubbles.
            let toast = gtk::Revealer::builder()
                .transition_type(gtk::RevealerTransitionType::SlideUp)
                .transition_duration(180)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::End)
                .build();
            let toast_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            toast_box.add_css_class("toast");
            toast_box.set_can_target(false);
            toast_box.append(&status);
            toast.set_child(Some(&toast_box));
            toast.set_margin_bottom(96);
            toast.add_css_class("toast-host");

            let overlay = gtk::Overlay::new();
            overlay.set_child(Some(&content));
            overlay.add_overlay(&toast);
            overlay.set_measure_overlay(&toast, false);
            window.set_child(Some(&overlay));

            let header = gtk::HeaderBar::new();
            header.set_show_title_buttons(true);
            let title_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
            title_box.set_valign(gtk::Align::Center);
            let app_title = gtk::Label::builder().label(APP_NAME).xalign(0.0).build();
            app_title.add_css_class("now-title");
            title_box.append(&app_title);
            header.set_title_widget(Some(&title_box));
            header.pack_end(&search);

            let menu_button = gtk::MenuButton::builder()
                .icon_name("open-menu-symbolic")
                .has_frame(false)
                .build();
            menu_button.set_menu_model(Some(&build_menu()));
            menu_button.set_tooltip_text(Some("Menu"));
            header.pack_end(&menu_button);
            window.set_titlebar(Some(&header));

            Self {
                app,
                window,
                paths,
                settings: RefCell::new(settings),
                toast,
                equalizer: bar.equalizer,
                db: db.clone(),
                player: player.clone(),
                player_events,
                mpris: RefCell::new(None),
                mpris_tx: mpris_tx.clone(),
                tray: RefCell::new(None),
                tray_state: RefCell::new(None),
                speed_button: bar.speed,
                css,
                search,
                status,
                stack,
                sidebar,
                views,
                view: Cell::new(View::Library),
                search_text: Rc::new(RefCell::new(String::new())),
                scanning: Cell::new(false),
                scan_cancel: RefCell::new(None),
                seek: bar.seek,
                seek_adjustment: bar.adjustment,
                time_now: bar.time_now,
                time_total: bar.time_total,
                play_button: bar.play,
                prev_button: bar.previous,
                next_button: bar.next,
                favorite_button: bar.favorite,
                updating_favorite: Cell::new(false),
                shuffle_button: bar.shuffle,
                repeat_button: bar.repeat,
                volume_scale: bar.volume,
                volume_button: bar.volume_button,
                cover: bar.cover,
                now_title: bar.title,
                now_artist: bar.artist,
                artist_name: RefCell::new(String::new()),
                album_key: RefCell::new((String::new(), String::new())),
                playlist_id: Cell::new(None),
                position_timer: RefCell::new(None),
                last_seek: Cell::new(None),
                last_volume_save: Cell::new(None),
                resume_at: Cell::new(None),
                status_timer: Rc::new(RefCell::new(None)),
                data_version: Cell::new(0),
                artists_version: Cell::new(u64::MAX),
                albums_version: Cell::new(u64::MAX),
                playlists_version: Cell::new(u64::MAX),
            }
        });

        this.equalizer
            .set_light(this.settings.borrow().theme == Theme::Light);
        this.connect(mpris_rx);
        this
    }

    // --------------------------------------------------------------- wiring

    fn connect(self: &Rc<Self>, mpris_rx: async_channel::Receiver<MprisCommand>) {
        // Sidebar selection.
        {
            let this = Rc::clone(self);
            self.sidebar.connect_row_selected(move |_, row| {
                let Some(row) = row else { return };
                let view = match row.index() {
                    0 => View::Library,
                    1 => View::Artists,
                    2 => View::Albums,
                    3 => View::Favorites,
                    4 => View::Recent,
                    5 => View::History,
                    6 => View::Playlists,
                    _ => View::Queue,
                };
                this.show_view(view);
            });
        }

        // Debounced search.
        {
            let this = Rc::clone(self);
            let generation = Rc::new(Cell::new(0u32));
            self.search.connect_search_changed(move |entry| {
                let text = entry.text().trim().to_string();
                let next = generation.get() + 1;
                generation.set(next);
                let this = Rc::clone(&this);
                let generation = Rc::clone(&generation);
                glib::timeout_add_local_once(Duration::from_millis(140), move || {
                    if generation.get() != next {
                        return;
                    }
                    *this.search_text.borrow_mut() = text.clone();
                    this.reload_current_view();
                });
            });
        }

        // Transport.
        {
            let this = Rc::clone(self);
            self.play_button.connect_clicked(move |_| this.toggle_play());
        }
        {
            let this = Rc::clone(self);
            self.prev_button.connect_clicked(move |_| this.player.previous());
        }
        {
            let this = Rc::clone(self);
            self.next_button.connect_clicked(move |_| this.player.next(false));
        }
        {
            let this = Rc::clone(self);
            self.shuffle_button.connect_clicked(move |button| {
                this.player.set_shuffle(button.is_active());
                this.publish_mpris();
            });
        }
        {
            let this = Rc::clone(self);
            self.repeat_button.connect_clicked(move |button| {
                let next = this.player.repeat().next();
                this.player.set_repeat(next);
                button.set_active(next != RepeatMode::Off);
                button.set_tooltip_text(Some(repeat_label(next)));
                this.publish_mpris();
            });
        }

        // Seek bar: user changes only, so the timer can move it freely.
        {
            let this = Rc::clone(self);
            self.seek.connect_change_value(move |_, _, value| {
                this.last_seek.set(Some(Instant::now()));
                this.time_now.set_label(&player::format_time(value as i64));
                this.player.seek_ms(value as i64);
                glib::Propagation::Proceed
            });
        }

        // Favorite toggle for the playing song.
        {
            let this = Rc::clone(self);
            self.favorite_button.connect_toggled(move |button| {
                if this.updating_favorite.get() {
                    return;
                }
                let Some(song) = this.player.current() else {
                    this.set_favorite_button(false);
                    return;
                };
                let wanted = button.is_active();
                match this.db.set_favorite(song.id, wanted) {
                    Ok(()) => {
                        let mut updated = song;
                        updated.favorite = wanted;
                        for list in this.song_lists() {
                            list.update_song(&updated);
                        }
                        this.set_status(if wanted {
                            "Added to favorites"
                        } else {
                            "Removed from favorites"
                        });
                    }
                    Err(err) => {
                        this.set_favorite_button(!wanted);
                        this.show_error("Cannot change favorites", &err.to_string());
                    }
                }
            });
        }

        // Volume.
        {
            let this = Rc::clone(self);
            self.volume_scale.connect_value_changed(move |scale| {
                let volume = (scale.value() / 100.0).clamp(0.0, 1.0);
                this.player.set_volume(volume);
                this.update_volume_icon();
                this.settings.borrow_mut().volume = volume;
                let now = Instant::now();
                let due = this
                    .last_volume_save
                    .get()
                    .map(|last| now.duration_since(last) > Duration::from_secs(1))
                    .unwrap_or(true);
                if due {
                    this.last_volume_save.set(Some(now));
                    this.save_settings();
                }
            });
        }
        {
            let this = Rc::clone(self);
            self.volume_button.connect_clicked(move |_| {
                let muted = !this.player.is_muted();
                this.player.set_muted(muted);
                this.update_volume_icon();
            });
        }

        // Artist, album and playlist rows open a detail page.
        {
            let this = Rc::clone(self);
            self.views.artists.connect_row_activated(move |_, row| {
                let name = row.widget_name().to_string();
                this.open_artist(&name);
            });
        }
        {
            let this = Rc::clone(self);
            self.views.albums.connect_row_activated(move |_, row| {
                let name = row.widget_name().to_string();
                this.open_album(&name);
            });
        }
        {
            let this = Rc::clone(self);
            self.views.playlists.connect_row_activated(move |_, row| {
                if let Ok(id) = row.widget_name().parse::<i64>() {
                    this.open_playlist(id);
                }
            });
        }

        // Playlist management menu.
        self.connect_playlist_menu();

        // Window actions.
        self.add_action("settings", {
            let this = Rc::clone(self);
            move || this.open_settings()
        });
        self.add_action("add-folder", {
            let this = Rc::clone(self);
            move || this.add_folder_dialog()
        });
        self.add_action("rescan", {
            let this = Rc::clone(self);
            move || this.start_scan()
        });
        self.add_action("about", {
            let window = self.window.clone();
            move || prompt::about(&window, APP_VERSION)
        });
        self.add_action("play-pause", {
            let this = Rc::clone(self);
            move || this.toggle_play()
        });
        self.add_action("next", {
            let this = Rc::clone(self);
            move || this.player.next(false)
        });
        self.add_action("previous", {
            let this = Rc::clone(self);
            move || this.player.previous()
        });
        self.add_action("focus-search", {
            let search = self.search.clone();
            move || {
                search.grab_focus();
            }
        });
        self.add_action("quit", {
            let app = self.app.clone();
            move || app.quit()
        });
        self.add_action("new-playlist", {
            let this = Rc::clone(self);
            move || this.new_playlist_dialog()
        });
        {
            let this = Rc::clone(self);
            let sort = gio::SimpleAction::new("sort", Some(glib::VariantTy::STRING));
            sort.connect_activate(move |_, parameter| {
                let Some(value) = parameter.and_then(|value| value.get::<String>()) else {
                    return;
                };
                let sort = SortOrder::from_str(&value);
                this.settings.borrow_mut().sort_order = sort.as_str().to_string();
                this.save_settings();
                this.set_status(&format!("Sorted by {}", sort_label(sort).to_lowercase()));
                this.reload_current_view();
            });
            self.window.add_action(&sort);
        }

        {
            let this = Rc::clone(self);
            let rate = gio::SimpleAction::new("rate", Some(glib::VariantTy::STRING));
            rate.connect_activate(move |_, parameter| {
                let Some(value) = parameter.and_then(|value| value.get::<String>()) else {
                    return;
                };
                if let Ok(rate) = value.parse::<f64>() {
                    this.set_speed(rate);
                }
            });
            self.window.add_action(&rate);
        }
        self.add_action("speed-up", {
            let this = Rc::clone(self);
            move || this.nudge_speed(true)
        });
        self.add_action("speed-down", {
            let this = Rc::clone(self);
            move || this.nudge_speed(false)
        });

        self.app
            .set_accels_for_action("win.play-pause", &["space", "<Control>space"]);
        self.app
            .set_accels_for_action("win.speed-up", &["<Control>Up"]);
        self.app
            .set_accels_for_action("win.speed-down", &["<Control>Down"]);
        self.app
            .set_accels_for_action("win.next", &["<Control>Right"]);
        self.app
            .set_accels_for_action("win.previous", &["<Control>Left"]);
        self.app
            .set_accels_for_action("win.focus-search", &["<Control>f"]);
        self.app
            .set_accels_for_action("win.settings", &["<Control>comma"]);
        self.app.set_accels_for_action("win.rescan", &["<Control>r"]);

        // Engine events and MPRIS commands arrive over channels.
        {
            let this = Rc::clone(self);
            glib::spawn_future_local(async move {
                while let Ok(event) = this.player_events.recv().await {
                    this.handle_player_event(event);
                }
            });
        }
        {
            let this = Rc::clone(self);
            glib::spawn_future_local(async move {
                while let Ok(command) = mpris_rx.recv().await {
                    this.handle_mpris_command(command);
                }
            });
        }

        // Save geometry and state on close; keep the last position.
        {
            let this = Rc::clone(self);
            self.window.connect_close_request(move |window| {
                let (width, height) = window.default_size();
                {
                    let mut settings = this.settings.borrow_mut();
                    settings.window_width = width.max(640);
                    settings.window_height = height.max(420);
                }
                this.save_settings();
                this.save_playback_state();
                glib::Propagation::Proceed
            });
        }

        self.initial_state();
        if let Some(row) = self.sidebar.row_at_index(0) {
            self.sidebar.select_row(Some(&row));
        }
        self.migrate_artwork();
        self.use_default_folder();
        // Incremental scan on every start: new files show up without a click.
        if self.db.folders().unwrap_or_default().is_empty() {
            self.set_status("Add a music folder from the menu to start.");
        } else {
            self.start_scan();
        }
        self.window.present();

        // D-Bus registration needs a bus round trip. Do it after the window is
        // on screen so it never delays the first frame.
        {
            let this = Rc::clone(self);
            glib::idle_add_local_once(move || {
                if std::env::var_os("ULTRA_PLAYER_NO_MPRIS").is_none() {
                    if let Some(mpris) = MprisHandle::start(this.mpris_tx.clone()) {
                        *this.mpris.borrow_mut() = Some(mpris);
                        this.publish_mpris();
                    }
                }
                this.start_tray();
            });
        }
    }

    fn add_action<F>(&self, name: &str, callback: F)
    where
        F: Fn() + 'static,
    {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| callback());
        self.window.add_action(&action);
    }

    // ------------------------------------------------------------ view logic

    pub fn show_view(self: &Rc<Self>, view: View) {
        self.view.set(view);
        self.stack.set_visible_child_name(view.page());
        self.search.set_sensitive(view.is_song_view());
        match view {
            View::Artists => {
                if self.artists_version.get() != self.data_version.get() {
                    self.reload_artists();
                }
            }
            View::Albums => {
                if self.albums_version.get() != self.data_version.get() {
                    self.reload_albums();
                }
            }
            View::Playlists => {
                if self.playlists_version.get() != self.data_version.get() {
                    self.reload_playlists();
                }
            }
            View::Queue => self.reload_queue_view(),
            other => {
                let list = self.list_for(other);
                if let Some(list) = list {
                    // Same data, same search and same order: keep the rows, so
                    // switching pages is instant.
                    let sort = SortOrder::from_str(&self.settings.borrow().sort_order);
                    list.set_sort_label(sort_label(sort));
                    let key = self.view_key(other);
                    list.set_loader_keyed(self.loader_for(other), key);
                    list.set_current(self.player.current().map(|song| song.id));
                }
            }
        }
    }

    /// Everything that can change what a list shows.
    fn view_key(&self, view: View) -> u64 {
        let mut key = fnv_hash(view.page().as_bytes());
        key ^= self.data_version.get().wrapping_mul(0x9e37_79b9_7f4a_7c15);
        key = key.rotate_left(7) ^ fnv_hash(self.search_text.borrow().as_bytes());
        // The order is part of the key: without it a new order kept old rows.
        key = key.rotate_left(11) ^ fnv_hash(self.settings.borrow().sort_order.as_bytes());
        match view {
            View::ArtistDetail => key ^= fnv_hash(self.artist_name.borrow().as_bytes()),
            View::AlbumDetail => {
                let (album, artist) = self.album_key.borrow().clone();
                key ^= fnv_hash(album.as_bytes()) ^ fnv_hash(artist.as_bytes()).rotate_left(13);
            }
            View::PlaylistDetail => key ^= self.playlist_id.get().unwrap_or(0) as u64,
            _ => {}
        }
        key
    }

    fn song_lists(&self) -> Vec<Rc<SongList>> {
        vec![
            Rc::clone(&self.views.library),
            Rc::clone(&self.views.favorites),
            Rc::clone(&self.views.recent),
            Rc::clone(&self.views.history),
            Rc::clone(&self.views.queue),
            Rc::clone(&self.views.artist_songs),
            Rc::clone(&self.views.album_songs),
            Rc::clone(&self.views.playlist_songs),
        ]
    }

    fn list_for(&self, view: View) -> Option<Rc<SongList>> {
        Some(match view {
            View::Library => Rc::clone(&self.views.library),
            View::Favorites => Rc::clone(&self.views.favorites),
            View::Recent => Rc::clone(&self.views.recent),
            View::History => Rc::clone(&self.views.history),
            View::Queue => Rc::clone(&self.views.queue),
            View::ArtistDetail => Rc::clone(&self.views.artist_songs),
            View::AlbumDetail => Rc::clone(&self.views.album_songs),
            View::PlaylistDetail => Rc::clone(&self.views.playlist_songs),
            _ => return None,
        })
    }

    fn reload_current_view(self: &Rc<Self>) {
        let view = self.view.get();
        if view.is_song_view() {
            self.show_view(view);
        }
    }

    /// Mark the library as changed, then show the current page again.
    pub fn reload_all(self: &Rc<Self>) {
        self.data_version.set(self.data_version.get() + 1);
        self.show_view(self.view.get());
    }

    fn reload_queue_view(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.views.queue.set_loader(Some(Rc::new(move |offset, limit| {
            let Some(app) = weak.upgrade() else {
                return SongPage::default();
            };
            page_of(app.player.queue(), offset, limit)
        })));
        self.views
            .queue
            .set_current(self.player.current().map(|song| song.id));
    }

    fn open_artist(self: &Rc<Self>, name: &str) {
        self.artist_name.replace(if name.is_empty() {
            "Unknown artist".to_string()
        } else {
            name.to_string()
        });
        self.views.artist_songs.set_title(&format!(
            "{}",
            if name.is_empty() { "Unknown artist" } else { name }
        ));
        self.show_view(View::ArtistDetail);
    }

    fn open_album(self: &Rc<Self>, encoded: &str) {
        let mut parts = encoded.split('\u{1}');
        let album = parts.next().unwrap_or_default().to_string();
        let artist = parts.next().unwrap_or_default().to_string();
        self.album_key.replace((album.clone(), artist.clone()));
        let title = format!(
            "{} — {}",
            if album.is_empty() { "Unknown album" } else { &album },
            if artist.is_empty() {
                "Unknown artist"
            } else {
                &artist
            }
        );
        self.views.album_songs.set_title(&title);
        self.show_view(View::AlbumDetail);
    }

    fn open_playlist(self: &Rc<Self>, id: i64) {
        self.playlist_id.set(Some(id));
        let name = self
            .db
            .playlist(id)
            .ok()
            .flatten()
            .map(|(name, _)| name)
            .unwrap_or_else(|| "Playlist".to_string());
        self.views.playlist_songs.set_title(&name);
        self.show_view(View::PlaylistDetail);
    }

    fn loader_for(self: &Rc<Self>, view: View) -> Loader {
        let weak = Rc::downgrade(self);
        match view {
            View::Library => Rc::new(move |offset, limit| {
                let Some(app) = weak.upgrade() else {
                    return SongPage::default();
                };
                let query = app.search_text.borrow().clone();
                let sort = SortOrder::from_str(&app.settings.borrow().sort_order);
                app.db
                    .songs(&query, sort, clamp_limit(limit), offset.max(0))
                    .unwrap_or_default()
            }),
            View::Favorites => Rc::new(move |offset, limit| {
                let Some(app) = weak.upgrade() else {
                    return SongPage::default();
                };
                let query = app.search_text.borrow().clone().to_lowercase();
                let sort = SortOrder::from_str(&app.settings.borrow().sort_order);
                let mut songs = app
                    .db
                    .favorites()
                    .map(|page| filter_songs(page.songs, &query))
                    .unwrap_or_default();
                sort_songs(&mut songs, sort);
                page_of(songs, offset, limit)
            }),
            View::Recent => Rc::new(move |offset, limit| {
                let Some(app) = weak.upgrade() else {
                    return SongPage::default();
                };
                let query = app.search_text.borrow().clone().to_lowercase();
                let sort = SortOrder::from_str(&app.settings.borrow().sort_order);
                let mut songs = app
                    .db
                    .recently_added(i64::MAX)
                    .map(|page| filter_songs(page.songs, &query))
                    .unwrap_or_default();
                sort_songs(&mut songs, sort);
                page_of(songs, offset, limit)
            }),
            View::History => Rc::new(move |offset, limit| {
                let Some(app) = weak.upgrade() else {
                    return SongPage::default();
                };
                let query = app.search_text.borrow().clone().to_lowercase();
                let sort = SortOrder::from_str(&app.settings.borrow().sort_order);
                let mut songs = app
                    .db
                    .recently_played(i64::MAX)
                    .map(|page| filter_songs(page.songs, &query))
                    .unwrap_or_default();
                sort_songs(&mut songs, sort);
                page_of(songs, offset, limit)
            }),
            View::ArtistDetail => Rc::new(move |offset, limit| {
                let Some(app) = weak.upgrade() else {
                    return SongPage::default();
                };
                let artist = app.artist_name.borrow().clone();
                let sort = SortOrder::from_str(&app.settings.borrow().sort_order);
                let query = app.search_text.borrow().clone().to_lowercase();
                let songs = app
                    .db
                    .songs_of_artist(&artist, sort)
                    .map(|page| filter_songs(page.songs, &query))
                    .unwrap_or_default();
                page_of(songs, offset, limit)
            }),
            View::AlbumDetail => Rc::new(move |offset, limit| {
                let Some(app) = weak.upgrade() else {
                    return SongPage::default();
                };
                let (album, artist) = app.album_key.borrow().clone();
                let query = app.search_text.borrow().clone().to_lowercase();
                let sort = SortOrder::from_str(&app.settings.borrow().sort_order);
                let songs = app
                    .db
                    .songs_of_album(&album, &artist, sort)
                    .map(|page| filter_songs(page.songs, &query))
                    .unwrap_or_default();
                page_of(songs, offset, limit)
            }),
            View::PlaylistDetail => Rc::new(move |offset, limit| {
                let Some(app) = weak.upgrade() else {
                    return SongPage::default();
                };
                let Some(id) = app.playlist_id.get() else {
                    return SongPage::default();
                };
                let query = app.search_text.borrow().clone().to_lowercase();
                let sort = SortOrder::from_str(&app.settings.borrow().sort_order);
                let mut songs = app
                    .db
                    .playlist(id)
                    .ok()
                    .flatten()
                    .map(|(_, songs)| filter_songs(songs, &query))
                    .unwrap_or_default();
                sort_songs(&mut songs, sort);
                page_of(songs, offset, limit)
            }),
            _ => Rc::new(|_, _| SongPage::default()),
        }
    }

    fn reload_artists(&self) {
        self.artists_version.set(self.data_version.get());
        clear_listbox(&self.views.artists);
        for entry in self.db.artists().unwrap_or_default() {
            let row = gtk::ListBoxRow::new();
            let box_ = row_box();
            let label = gtk::Label::builder()
                .label(if entry.name.is_empty() {
                    "Unknown artist"
                } else {
                    &entry.name
                })
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            let count = gtk::Label::new(Some(&entry.song_count.to_string()));
            count.add_css_class("song-duration");
            box_.append(&label);
            box_.append(&count);
            row.set_child(Some(&box_));
            row.set_widget_name(&entry.name);
            self.views.artists.append(&row);
        }
    }

    fn reload_albums(&self) {
        self.albums_version.set(self.data_version.get());
        clear_listbox(&self.views.albums);
        for entry in self.db.albums().unwrap_or_default() {
            let row = gtk::ListBoxRow::new();
            let box_ = row_box();
            if let Some(path) = entry.artwork.as_ref().filter(|p| p.exists()) {
                let picture = gtk::Picture::for_filename(path);
                picture.set_size_request(34, 34);
                picture.set_can_shrink(true);
                box_.append(&picture);
            } else {
                let icon = gtk::Image::from_icon_name("media-optical-symbolic");
                icon.set_pixel_size(24);
                box_.append(&icon);
            }
            let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
            text.set_hexpand(true);
            let title = gtk::Label::builder()
                .label(if entry.name.is_empty() {
                    "Unknown album"
                } else {
                    &entry.name
                })
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            title.add_css_class("song-title");
            let artist = gtk::Label::builder()
                .label(format!(
                    "{} · {}",
                    if entry.artist.is_empty() {
                        "Unknown artist"
                    } else {
                        &entry.artist
                    },
                    if entry.song_count == 1 {
                        "1 song".to_string()
                    } else {
                        format!("{} songs", entry.song_count)
                    }
                ))
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            artist.add_css_class("song-subtitle");
            text.append(&title);
            text.append(&artist);
            box_.append(&text);
            row.set_child(Some(&box_));
            row.set_widget_name(&entry.encode());
            self.views.albums.append(&row);
        }
    }

    fn reload_playlists(&self) {
        self.playlists_version.set(self.data_version.get());
        clear_listbox(&self.views.playlists);
        let playlists = self.db.playlists().unwrap_or_default();
        if playlists.is_empty() {
            let row = gtk::ListBoxRow::new();
            row.set_selectable(false);
            row.set_activatable(false);
            let label = gtk::Label::builder()
                .label("No playlists yet")
                .xalign(0.0)
                .margin_top(10)
                .margin_bottom(10)
                .margin_start(12)
                .build();
            label.add_css_class("dim");
            row.set_child(Some(&label));
            self.views.playlists.append(&row);
            return;
        }
        for playlist in playlists {
            let row = gtk::ListBoxRow::new();
            let box_ = row_box();
            let label = gtk::Label::builder()
                .label(&playlist.name)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            let count = gtk::Label::new(Some(&playlist.song_count.to_string()));
            count.add_css_class("song-duration");
            box_.append(&label);
            box_.append(&count);
            row.set_child(Some(&box_));
            row.set_widget_name(&playlist.id.to_string());
            self.views.playlists.append(&row);
        }
    }

    fn connect_playlist_menu(self: &Rc<Self>) {
        let selected: Rc<Cell<i64>> = Rc::new(Cell::new(0));
        let group = gio::SimpleActionGroup::new();

        let rename = gio::SimpleAction::new("rename", None);
        {
            let this = Rc::clone(self);
            let selected = Rc::clone(&selected);
            rename.connect_activate(move |_, _| {
                let id = selected.get();
                if id != 0 {
                    this.rename_playlist_dialog(id);
                }
            });
        }
        group.add_action(&rename);

        let delete = gio::SimpleAction::new("delete", None);
        {
            let this = Rc::clone(self);
            let selected = Rc::clone(&selected);
            delete.connect_activate(move |_, _| {
                let id = selected.get();
                if id != 0 {
                    this.delete_playlist_dialog(id);
                }
            });
        }
        group.add_action(&delete);
        self.views
            .playlists
            .insert_action_group("playlists", Some(&group));

        let menu = gio::Menu::new();
        menu.append(Some("Rename playlist"), Some("playlists.rename"));
        menu.append(Some("Delete playlist"), Some("playlists.delete"));
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(&self.views.playlists);

        let gesture = gtk::GestureClick::new();
        gesture.set_button(gdk::BUTTON_SECONDARY);
        {
            let selected = Rc::clone(&selected);
            let popover = popover.clone();
            let list = self.views.playlists.clone();
            gesture.connect_pressed(move |gesture, _, x, y| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                if let Some(row) = list.row_at_y(y as i32) {
                    if let Ok(id) = row.widget_name().parse::<i64>() {
                        selected.set(id);
                        let rect = gdk::Rectangle::new(x as i32, y as i32, 1, 1);
                        popover.set_pointing_to(Some(&rect));
                        popover.popup();
                    }
                }
            });
        }
        self.views.playlists.add_controller(gesture);
    }

    // ------------------------------------------------------------- playback

    pub fn toggle_play(self: &Rc<Self>) {
        if self.player.state() == PlaybackState::Stopped {
            if let Some(index) = self.player.index() {
                let resume = self.resume_at.take();
                self.player.play_index_at(index, true, resume);
                return;
            }
            let songs = self.views.library.all_songs();
            if !songs.is_empty() {
                self.play_songs(songs, 0);
            }
            return;
        }
        self.player.toggle();
    }

    /// Change the playback speed. The player bar, the toast, the top bar icon
    /// and MPRIS all show the new value.
    pub fn set_speed(self: &Rc<Self>, rate: f64) {
        let rate = rate.clamp(0.25, 3.0);
        self.player.set_rate(rate);
        let label = player::speed_label(rate);
        self.speed_button.set_label(&label);
        self.speed_button
            .set_tooltip_text(Some(&format!("Playback speed {label}")));
        self.set_status(&format!("Playback speed {label}"));
        if let Some(mpris) = self.mpris.borrow().as_ref() {
            mpris.set_rate(rate);
        }
        self.update_tray();
    }

    /// One step faster or slower in the list of speeds.
    fn nudge_speed(self: &Rc<Self>, faster: bool) {
        let current = self.player.rate();
        let index = SPEEDS
            .iter()
            .position(|rate| (rate - current).abs() < 0.01)
            .unwrap_or(2);
        let next = if faster {
            (index + 1).min(SPEEDS.len() - 1)
        } else {
            index.saturating_sub(1)
        };
        self.set_speed(SPEEDS[next]);
    }

    /// Play `songs` from `index`; the list becomes the queue.
    pub fn play_songs(self: &Rc<Self>, songs: Vec<Song>, index: usize) {
        if songs.is_empty() {
            return;
        }
        let index = index.min(songs.len() - 1);
        self.player.set_queue(songs);
        self.player.play_index_at(index, true, None);
        if self.view.get() == View::Queue {
            self.reload_queue_view();
        }
    }

    fn play_from_view(self: &Rc<Self>, song: Song, songs: Vec<Song>) {
        if songs.is_empty() {
            self.play_songs(vec![song], 0);
            return;
        }
        let index = songs.iter().position(|s| s.id == song.id).unwrap_or(0);
        self.play_songs(songs, index);
    }

    pub fn enqueue_songs(self: &Rc<Self>, songs: Vec<Song>) {
        if songs.is_empty() {
            return;
        }
        self.player.enqueue(songs);
        if self.view.get() == View::Queue {
            self.reload_queue_view();
        }
        self.save_playback_state();
    }

    fn toggle_favorite(self: &Rc<Self>, song: Song) {
        match self.db.toggle_favorite(song.id) {
            Ok(favorite) => {
                let mut updated = song.clone();
                updated.favorite = favorite;
                for list in self.song_lists() {
                    list.update_song(&updated);
                }
                if self.player.current().map(|current| current.id) == Some(song.id) {
                    self.set_favorite_button(favorite);
                }
                self.set_status(if favorite {
                    "Added to favorites"
                } else {
                    "Removed from favorites"
                });
            }
            Err(err) => self.show_error("Cannot change favorites", &err.to_string()),
        }
    }

    fn set_favorite_button(&self, active: bool) {
        self.updating_favorite.set(true);
        self.favorite_button.set_active(active);
        self.updating_favorite.set(false);
        self.favorite_button.set_tooltip_text(Some(if active {
            "Remove from favorites"
        } else {
            "Add to favorites"
        }));
    }

    fn remove_from_queue(self: &Rc<Self>, song: Song) {
        if let Some(index) = self.player.queue().iter().position(|s| s.id == song.id) {
            self.player.remove_from_queue(index);
            self.reload_queue_view();
            self.save_playback_state();
        }
    }

    fn remove_from_playlist(self: &Rc<Self>, song: Song) {
        let Some(id) = self.playlist_id.get() else {
            return;
        };
        match self.db.remove_from_playlist(id, song.id) {
            Ok(()) => {
                self.set_status("Removed from playlist");
                self.show_view(View::PlaylistDetail);
                self.reload_playlists();
            }
            Err(err) => self.show_error("Cannot remove the song", &err.to_string()),
        }
    }

    fn add_to_playlist_dialog(self: &Rc<Self>, song: Song) {
        let playlists = self
            .db
            .playlists()
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect::<Vec<_>>();
        let weak = Rc::downgrade(self);
        let song_id = song.id;
        prompt::choose_playlist(
            &self.window,
            playlists,
            {
                let weak = weak.clone();
                move |id| {
                    let Some(app) = weak.upgrade() else { return };
                    match app.db.add_to_playlist(id, &[song_id]) {
                        Ok(1) => app.set_status("Added to playlist"),
                        Ok(_) => app.set_status("Already in that playlist"),
                        Err(err) => app.show_error("Cannot add to playlist", &err.to_string()),
                    }
                    app.reload_playlists();
                }
            },
            move |name| {
                let Some(app) = weak.upgrade() else { return };
                match app.db.create_playlist(&name) {
                    Ok(id) => {
                        if let Err(err) = app.db.add_to_playlist(id, &[song_id]) {
                            app.show_error("Cannot add to playlist", &err.to_string());
                        } else {
                            app.set_status("Playlist created");
                        }
                        app.reload_playlists();
                    }
                    Err(err) => app.show_error("Cannot create playlist", &err.to_string()),
                }
            },
        );
    }

    pub fn new_playlist_dialog(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        prompt::text_prompt(&self.window, "New playlist", "New playlist", move |name| {
            let Some(app) = weak.upgrade() else { return };
            match app.db.create_playlist(&name) {
                Ok(id) => {
                    app.reload_playlists();
                    app.open_playlist(id);
                }
                Err(err) => app.show_error("Cannot create the playlist", &err.to_string()),
            }
        });
    }

    fn rename_playlist_dialog(self: &Rc<Self>, id: i64) {
        let current = self
            .db
            .playlist(id)
            .ok()
            .flatten()
            .map(|(name, _)| name)
            .unwrap_or_default();
        let weak = Rc::downgrade(self);
        prompt::text_prompt(&self.window, "Rename playlist", &current, move |name| {
            let Some(app) = weak.upgrade() else { return };
            match app.db.rename_playlist(id, &name) {
                Ok(()) => {
                    app.reload_playlists();
                    if app.playlist_id.get() == Some(id) && app.view.get() == View::PlaylistDetail
                    {
                        app.open_playlist(id);
                    }
                }
                Err(err) => app.show_error("Cannot rename the playlist", &err.to_string()),
            }
        });
    }

    fn delete_playlist_dialog(self: &Rc<Self>, id: i64) {
        let name = self
            .db
            .playlist(id)
            .ok()
            .flatten()
            .map(|(name, _)| name)
            .unwrap_or_default();
        let weak = Rc::downgrade(self);
        prompt::confirm(
            &self.window,
            "Delete playlist?",
            &format!("\"{name}\" will be removed. Your music files are not touched."),
            "Delete",
            move |confirmed| {
                if !confirmed {
                    return;
                }
                let Some(app) = weak.upgrade() else { return };
                if let Err(err) = app.db.delete_playlist(id) {
                    app.show_error("Cannot delete the playlist", &err.to_string());
                    return;
                }
                app.reload_playlists();
                app.show_view(View::Playlists);
            },
        );
    }

    fn handle_player_event(self: &Rc<Self>, event: PlayerEvent) {
        match event {
            PlayerEvent::TrackStarted(song) => {
                self.now_title.set_label(song.display_title());
                self.now_artist.set_label(&format!(
                    "{} · {}",
                    song.display_artist(),
                    song.display_album()
                ));
                self.cover
                    .set_filename(song.artwork.as_deref().filter(|path| path.exists()));
                self.set_favorite_button(song.favorite);
                let _ = self.db.record_play(song.id);
                for list in [
                    Rc::clone(&self.views.library),
                    Rc::clone(&self.views.favorites),
                    Rc::clone(&self.views.recent),
                    Rc::clone(&self.views.history),
                    Rc::clone(&self.views.artist_songs),
                    Rc::clone(&self.views.album_songs),
                    Rc::clone(&self.views.playlist_songs),
                ] {
                    list.set_current(Some(song.id));
                }
                if self.view.get() == View::Queue {
                    self.reload_queue_view();
                } else {
                    self.views.queue.set_current(Some(song.id));
                }
                self.publish_mpris();
                self.save_playback_state();
                self.update_tray();
                self.update_progress(0, 1);
            }
            PlayerEvent::StateChanged(state) => {
                let playing = state == PlaybackState::Playing;
                self.play_button.set_icon_name(if playing {
                    "media-playback-pause-symbolic"
                } else {
                    "media-playback-start-symbolic"
                });
                self.play_button
                    .set_tooltip_text(Some(if playing { "Pause" } else { "Play" }));
                self.equalizer.set_playing(playing);
                if playing {
                    self.start_position_timer();
                } else {
                    self.stop_position_timer();
                    if state == PlaybackState::Stopped {
                        self.save_playback_state();
                    }
                }
                self.publish_mpris();
                self.update_tray();
            }
            PlayerEvent::DurationChanged(duration) => {
                self.seek_adjustment.set_upper(duration.max(1) as f64);
                self.time_total.set_label(&player::format_time(duration));
            }
            PlayerEvent::Seeked(position) => {
                self.seek_adjustment.set_value(position as f64);
                self.time_now.set_label(&player::format_time(position));
                self.update_progress(position, self.player.duration_ms());
                if let Some(mpris) = self.mpris.borrow().as_ref() {
                    mpris.seeked(position * 1000);
                }
            }
            PlayerEvent::Error(message) => {
                eprintln!("Playback error: {message}");
                self.set_status(&format!("Playback error: {message}"));
            }
            PlayerEvent::QueueEnded => {
                self.resume_at.set(None);
                self.save_playback_state();
            }
        }
    }

    fn start_position_timer(self: &Rc<Self>) {
        if self.position_timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let mut tick: u32 = 0;
        let source = glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(app) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if app.player.state() != PlaybackState::Playing {
                // The source ends itself here; forget the id so the stop path
                // never removes a dead source.
                app.position_timer.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            tick = tick.wrapping_add(1);
            let position = app.player.position_ms();
            let duration = app.player.duration_ms();
            let dragging = app
                .last_seek
                .get()
                .map(|time| time.elapsed() < Duration::from_millis(700))
                .unwrap_or(false);
            if !dragging {
                app.seek_adjustment.set_upper(duration.max(1) as f64);
                app.seek_adjustment.set_value(position as f64);
                app.time_now.set_label(&player::format_time(position));
                app.time_total.set_label(&player::format_time(duration));
                app.update_progress(position, duration);
            }
            if tick % 4 == 0 {
                app.publish_mpris();
            }
            glib::ControlFlow::Continue
        });
        *self.position_timer.borrow_mut() = Some(source);
    }

    fn stop_position_timer(&self) {
        if let Some(source) = self.position_timer.borrow_mut().take() {
            source.remove();
        }
    }

    fn update_volume_icon(&self) {
        let icon = if self.player.is_muted() || self.player.volume() <= 0.001 {
            "audio-volume-muted-symbolic"
        } else if self.player.volume() < 0.34 {
            "audio-volume-low-symbolic"
        } else if self.player.volume() < 0.67 {
            "audio-volume-medium-symbolic"
        } else {
            "audio-volume-high-symbolic"
        };
        self.volume_button.set_icon_name(icon);
        let muted = self.player.is_muted();
        self.volume_button
            .set_tooltip_text(Some(if muted { "Unmute" } else { "Mute" }));
    }

    // ------------------------------------------------------------------ tray

    /// Put the application icon in the top bar, when the desktop has a tray.
    fn start_tray(self: &Rc<Self>) {
        if std::env::var_os("ULTRA_PLAYER_NO_TRAY").is_some() {
            return;
        }
        let tray = PlayerTray::new(self.mpris_tx.clone());
        if let Some(song) = self.player.current() {
            tray.set_track(&song.display_title(), &song.display_artist());
        }
        tray.set_playing(self.player.state() == PlaybackState::Playing);
        tray.set_rate(self.player.rate());
        match tray.clone().spawn() {
            Ok(handle) => {
                *self.tray.borrow_mut() = Some(handle);
                *self.tray_state.borrow_mut() = Some(tray);
            }
            Err(err) => eprintln!("Top bar icon unavailable: {err}"),
        }
    }

    /// Copy the current track, state and speed into the shared tray snapshot.
    /// This is a plain memory write, so the window never waits for D-Bus.
    fn update_tray(&self) {
        let tray_ref = self.tray_state.borrow();
        let Some(tray) = tray_ref.as_ref() else {
            return;
        };
        if let Some(song) = self.player.current() {
            tray.set_track(&song.display_title(), &song.display_artist());
        }
        tray.set_playing(self.player.state() == PlaybackState::Playing);
        tray.set_rate(self.player.rate());
    }

    /// Move the thin line under the playing row of every list.
    fn update_progress(&self, position: i64, duration: i64) {
        let fraction = if duration > 0 {
            position as f64 / duration as f64
        } else {
            0.0
        };
        for list in self.song_lists() {
            list.set_progress(fraction);
        }
    }

    // ---------------------------------------------------------------- MPRIS

    pub fn publish_mpris(&self) {
        let mpris_ref = self.mpris.borrow();
        let Some(mpris) = mpris_ref.as_ref() else {
            return;
        };
        let current = self.player.current();
        let duration = self.player.duration_ms() * 1000;
        let position = self.player.position_ms() * 1000;
        mpris.set_track(current.as_ref(), duration, position);
        let loop_status = match self.player.repeat() {
            RepeatMode::Off => "None",
            RepeatMode::All => "Playlist",
            RepeatMode::One => "Track",
        };
        mpris.set_playback(
            self.player.state() == PlaybackState::Playing,
            self.player.shuffle(),
            loop_status,
            position,
        );
        mpris.set_volume(self.player.volume());
        mpris.set_rate(self.player.rate());
    }

    fn handle_mpris_command(self: &Rc<Self>, command: MprisCommand) {
        match command {
            MprisCommand::PlayPause => self.toggle_play(),
            MprisCommand::Play => {
                if self.player.state() != PlaybackState::Playing {
                    self.toggle_play();
                }
            }
            MprisCommand::Pause => self.player.pause(),
            MprisCommand::Stop => {
                self.player.stop();
                self.save_playback_state();
            }
            MprisCommand::Next => self.player.next(false),
            MprisCommand::Previous => self.player.previous(),
            MprisCommand::Seek(offset_us) => {
                let target = self.player.position_ms() + offset_us / 1000;
                self.player.seek_ms(target);
            }
            MprisCommand::SetPosition(position_us) => self.player.seek_ms(position_us / 1000),
            MprisCommand::SetVolume(volume) => {
                self.player.set_volume(volume);
                self.settings.borrow_mut().volume = volume;
                self.volume_scale.set_value(volume * 100.0);
                self.update_volume_icon();
                self.save_settings();
            }
            MprisCommand::SetShuffle(shuffle) => {
                self.player.set_shuffle(shuffle);
                self.shuffle_button.set_active(shuffle);
                self.publish_mpris();
            }
            MprisCommand::SetLoop(mode) => {
                let repeat = match mode.as_str() {
                    "Track" => RepeatMode::One,
                    "Playlist" => RepeatMode::All,
                    _ => RepeatMode::Off,
                };
                self.player.set_repeat(repeat);
                self.repeat_button.set_active(repeat != RepeatMode::Off);
                self.repeat_button.set_tooltip_text(Some(repeat_label(repeat)));
                self.publish_mpris();
            }
            MprisCommand::SetRate(rate) => self.set_speed(rate),
            MprisCommand::Raise => self.window.present(),
            MprisCommand::Quit => self.app.quit(),
        }
    }

    // ------------------------------------------------------------ state i/o

    pub fn save_settings(&self) {
        let settings = self.settings.borrow().clone();
        if let Err(err) = settings.save(&self.paths.config_file) {
            eprintln!("Cannot save settings: {err}");
        }
    }

    pub fn save_playback_state(&self) {
        if !self.settings.borrow().remember_playback_state {
            return;
        }
        let queue: Vec<i64> = self.player.queue().iter().map(|song| song.id).collect();
        if queue.is_empty() {
            let _ = self.db.clear_state();
            return;
        }
        if let Err(err) = self.db.save_queue(&queue, self.player.index()) {
            eprintln!("Cannot save the queue: {err}");
        }
        if let Some(song) = self.player.current() {
            let _ = self.db.set_setting("last_song", &song.id.to_string());
            let _ = self
                .db
                .set_setting("last_position_ms", &self.player.position_ms().to_string());
        }
    }

    fn initial_state(self: &Rc<Self>) {
        let settings = self.settings.borrow().clone();
        self.seek_adjustment.set_upper(1.0);
        self.volume_scale.set_value(settings.volume * 100.0);
        self.update_volume_icon();
        self.shuffle_button.set_active(false);
        self.repeat_button.set_active(false);
        self.repeat_button.set_tooltip_text(Some(repeat_label(RepeatMode::Off)));
        self.status.set_label("");

        if let StartupBehavior::RestoreQueue = settings.startup_behavior {
            self.restore_queue(&settings);
        }
        self.views
            .queue
            .set_current(self.player.current().map(|song| song.id));
    }

    fn restore_queue(&self, settings: &Settings) {
        let (ids, index) = self.db.load_queue().unwrap_or_default();
        if ids.is_empty() {
            return;
        }
        let songs = self.db.songs_by_ids(&ids).unwrap_or_default();
        if songs.is_empty() {
            return;
        }
        self.player.set_queue(songs);
        let index = index.min(self.player.queue_len().saturating_sub(1));
        if let Some(song) = self.player.queue().get(index).cloned() {
            self.now_title.set_label(song.display_title());
            self.now_artist.set_label(&format!(
                "{} · {}",
                song.display_artist(),
                song.display_album()
            ));
            self.cover
                .set_filename(song.artwork.as_deref().filter(|path| path.exists()));
            self.set_favorite_button(song.favorite);
            self.views.queue.set_current(Some(song.id));
        }
        if !settings.remember_playback_state {
            return;
        }
        let position = self
            .db
            .get_setting("last_position_ms")
            .ok()
            .flatten()
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|position| *position > 3000);
        if let Some(position) = position {
            self.resume_at.set(Some(position));
            self.seek_adjustment.set_value(position as f64);
            self.time_now.set_label(&player::format_time(position));
            // Preroll the saved track so that pressing Play resumes at once.
            if let Some(index) = self.player.index() {
                self.player.play_index_at(index, false, Some(position));
            }
        }
    }

    // -------------------------------------------------------------- library

    /// Show one short message. A new message replaces the old one, so the user
    /// never gets a stack of them.
    pub fn set_status(&self, text: &str) {
        if let Some(source) = self.status_timer.borrow_mut().take() {
            source.remove();
        }
        self.status.set_label(text);
        self.toast.set_reveal_child(!text.is_empty());
        if text.is_empty() {
            return;
        }
        let label = self.status.clone();
        let toast = self.toast.clone();
        let holder = Rc::clone(&self.status_timer);
        let source = glib::timeout_add_local_once(Duration::from_secs(4), move || {
            // A one-shot source removes itself; forget it before it fires.
            *holder.borrow_mut() = None;
            label.set_label("");
            toast.set_reveal_child(false);
        });
        *self.status_timer.borrow_mut() = Some(source);
    }

    /// One-time refresh after the artwork cache layout changed: drop the old
    /// files and re-read every track, so each row gets its own cover.
    fn migrate_artwork(&self) {
        if self.settings.borrow().artwork_version >= crate::config::ARTWORK_REV {
            return;
        }
        let _ = library::clear_artwork_cache(&self.paths.artwork_dir);
        let _ = self.db.invalidate_artwork();
        self.settings.borrow_mut().artwork_version = crate::config::ARTWORK_REV;
        self.save_settings();
    }

    pub fn show_error(&self, title: &str, body: &str) {
        eprintln!("{title}: {body}");
        prompt::message(&self.window, title, body);
    }

    pub fn start_scan(self: &Rc<Self>) {
        if self.scanning.get() {
            self.set_status("A scan is already running");
            return;
        }
        if self.db.folders().unwrap_or_default().is_empty() {
            prompt::message(
                &self.window,
                "No music folders",
                "Add a music folder first, from the menu or from Settings.",
            );
            return;
        }
        self.scanning.set(true);
        self.set_status("Scanning the library…");
        let cancel = Arc::new(AtomicBool::new(false));
        *self.scan_cancel.borrow_mut() = Some(Arc::clone(&cancel));
        let (sender, receiver) = async_channel::unbounded();
        let db_path = self.paths.database.clone();
        let artwork_dir = self.paths.artwork_dir.clone();
        let spawned = std::thread::Builder::new()
            .name("library-scan".to_string())
            .spawn(move || library::run_scan(db_path, artwork_dir, cancel, sender));
        if spawned.is_err() {
            self.scanning.set(false);
            self.show_error(
                "Cannot start the scan",
                "The worker thread could not be created.",
            );
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(event) = receiver.recv().await {
                let Some(app) = weak.upgrade() else { break };
                match event {
                    ScanEvent::Progress { seen, changed } => {
                        if app.scanning.get() {
                            app.set_status(&format!(
                                "Scanning… {seen} files, {changed} new or changed"
                            ));
                        }
                    }
                    ScanEvent::Done(summary) => {
                        app.finish_scan(&summary);
                        break;
                    }
                    ScanEvent::Failed(err) => {
                        app.scanning.set(false);
                        app.show_error("Library scan failed", &err);
                        break;
                    }
                }
            }
            if let Some(app) = weak.upgrade() {
                app.scanning.set(false);
                *app.scan_cancel.borrow_mut() = None;
            }
        });
    }

    fn finish_scan(self: &Rc<Self>, summary: &ScanSummary) {
        self.scanning.set(false);
        *self.scan_cancel.borrow_mut() = None;
        self.set_status(&format!(
            "{} — {} ms",
            summary.message(),
            summary.elapsed_ms
        ));
        let count = self.db.song_count().unwrap_or(0);
        let _ = self.db.set_setting("song_count", &count.to_string());
        self.reload_all();
    }

    pub fn add_folder_dialog(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title("Add a music folder")
            .modal(true)
            .build();
        let weak = Rc::downgrade(self);
        dialog.select_folder(
            Some(&self.window),
            None::<&gio::Cancellable>,
            move |result| {
                let Some(app) = weak.upgrade() else { return };
                match result {
                    Ok(file) => {
                        let Some(path) = file.path() else { return };
                        if !path.is_dir() {
                            app.show_error("Cannot add the folder", "That path is not a folder.");
                            return;
                        }
                        match app.db.add_folder(&path.to_string_lossy()) {
                            Ok(_) => {
                                app.set_status(&format!("Added {}", path.display()));
                                app.start_scan();
                            }
                            Err(err) => app.show_error("Cannot add the folder", &err.to_string()),
                        }
                    }
                    Err(err) => {
                        if !err.matches(gio::IOErrorEnum::Cancelled) {
                            app.show_error("Cannot open the folder chooser", &err.to_string());
                        }
                    }
                }
            },
        );
    }

    /// Use `~/Music` on the first start, so the library fills without a click.
    fn use_default_folder(&self) {
        if std::env::var_os("ULTRA_PLAYER_SKIP_AUTOFOLDER").is_some() {
            return;
        }
        if !self.db.folders().unwrap_or_default().is_empty() {
            return;
        }
        let Some(dir) = crate::config::music_dir() else {
            return;
        };
        if let Err(err) = self.db.add_folder(&dir.to_string_lossy()) {
            eprintln!("Cannot add the music folder: {err}");
            return;
        }
        self.set_status(&format!("Using {}", dir.display()));
    }

    /// Play files given on the command line or by the file manager.
    pub fn open_files(self: &Rc<Self>, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut first: Option<Song> = None;
        let mut added_folder = false;
        for path in paths {
            if path.is_dir() {
                if let Err(err) = self.db.add_folder(&path.to_string_lossy()) {
                    self.show_error("Cannot add the folder", &err.to_string());
                    continue;
                }
                added_folder = true;
                continue;
            }
            if !library::is_audio_file(&path) {
                self.set_status("Not a supported audio file");
                continue;
            }
            let key = path.to_string_lossy().to_string();
            let song = match self.db.song_by_path(&key) {
                Ok(Some(song)) => Some(song),
                Ok(None) => self.import_file(&path),
                Err(err) => {
                    self.show_error("Cannot read the library", &err.to_string());
                    None
                }
            };
            if first.is_none() {
                first = song;
            }
        }
        let imported = first.is_some();
        if let Some(song) = first {
            // Use the whole library as the queue, so Next and Previous move
            // through the other songs of the folder.
            let sort = SortOrder::from_str(&self.settings.borrow().sort_order);
            let library_songs = self
                .db
                .songs("", sort, -1, 0)
                .map(|page| page.songs)
                .unwrap_or_default();
            match library_songs.iter().position(|entry| entry.id == song.id) {
                Some(index) => self.play_songs(library_songs, index),
                None => self.play_songs(vec![song], 0),
            }
        }
        if added_folder || imported {
            self.start_scan();
        }
    }

    /// Add one file to the library without a full scan.
    fn import_file(self: &Rc<Self>, path: &Path) -> Option<Song> {
        let parent = path.parent()?;
        let folder_id = match self.db.add_folder(&parent.to_string_lossy()) {
            Ok(id) => id,
            Err(err) => {
                self.show_error("Cannot add the file", &err.to_string());
                return None;
            }
        };
        let scanned = library::scanned_song(path, &self.paths.artwork_dir);
        if let Err(err) = self.db.upsert_songs(folder_id, &[scanned]) {
            self.show_error("Cannot add the file", &err.to_string());
            return None;
        }
        match self.db.song_by_path(&path.to_string_lossy()) {
            Ok(song) => song,
            Err(err) => {
                self.show_error("Cannot read the file", &err.to_string());
                None
            }
        }
    }
}

// ------------------------------------------------------------------ helpers

fn fnv_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn sort_label(sort: SortOrder) -> &'static str {
    match sort {
        SortOrder::Title => "Title (A–Z)",
        SortOrder::Artist => "Artist (A–Z)",
        SortOrder::Album => "Album (A–Z)",
        SortOrder::ReleaseYear => "Release year (newest)",
        SortOrder::Duration => "Duration (shortest)",
        SortOrder::AddedAt => "Date added (newest)",
    }
}

fn repeat_label(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "Repeat off",
        RepeatMode::All => "Repeat all",
        RepeatMode::One => "Repeat one",
    }
}

fn clamp_limit(limit: i64) -> i64 {
    if limit < 0 {
        i64::MAX
    } else {
        limit
    }
}

fn page_of(songs: Vec<Song>, offset: i64, limit: i64) -> SongPage {
    let total = songs.len() as i64;
    let offset = offset.max(0) as usize;
    if limit < 0 {
        return SongPage {
            songs: songs.into_iter().skip(offset).collect(),
            total,
        };
    }
    SongPage {
        songs: songs
            .into_iter()
            .skip(offset)
            .take(limit.max(0) as usize)
            .collect(),
        total,
    }
}

fn filter_songs(songs: Vec<Song>, query: &str) -> Vec<Song> {
    if query.is_empty() {
        return songs;
    }
    songs
        .into_iter()
        .filter(|song| {
            song.title.to_lowercase().contains(query)
                || song.artist.to_lowercase().contains(query)
                || song.album.to_lowercase().contains(query)
        })
        .collect()
}

fn row_box() -> gtk::Box {
    let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    box_.set_margin_top(6);
    box_.set_margin_bottom(6);
    box_.set_margin_start(10);
    box_.set_margin_end(10);
    box_
}

fn clear_listbox(list: &gtk::ListBox) {
    let mut child = list.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if let Ok(row) = widget.clone().downcast::<gtk::ListBoxRow>() {
            list.remove(&row);
        } else {
            widget.unparent();
        }
    }
}

fn list_page(list: &gtk::ListBox, title_text: &str, action: Option<(&str, &str)>) -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.set_margin_top(8);
    header.set_margin_bottom(6);
    header.set_margin_start(10);
    header.set_margin_end(10);
    let title = gtk::Label::builder()
        .label(title_text)
        .xalign(0.0)
        .hexpand(true)
        .build();
    title.add_css_class("view-title");
    header.append(&title);
    if let Some((label, action_name)) = action {
        let button = gtk::Button::with_label(label);
        button.set_action_name(Some(action_name));
        header.append(&button);
    }
    page.append(&header);
    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(list)
        .build();
    page.append(&scroller);
    page
}

fn playlist_page(list: &gtk::ListBox) -> gtk::Box {
    list.set_selection_mode(gtk::SelectionMode::Single);
    list_page(list, "Playlists", Some(("New playlist", "win.new-playlist")))
}

struct PlayerBar {
    root: gtk::Box,
    cover: gtk::Picture,
    equalizer: Equalizer,
    title: gtk::Label,
    artist: gtk::Label,
    favorite: gtk::ToggleButton,
    seek: gtk::Scale,
    adjustment: gtk::Adjustment,
    time_now: gtk::Label,
    time_total: gtk::Label,
    play: gtk::Button,
    previous: gtk::Button,
    next: gtk::Button,
    shuffle: gtk::ToggleButton,
    repeat: gtk::ToggleButton,
    volume: gtk::Scale,
    volume_button: gtk::Button,
    speed: gtk::MenuButton,
}

impl PlayerBar {
    /// Two lines: the cover and the controls on top, one thin progress line
    /// below. The old one-line bar gave the progress bar only the space that a
    /// long title left over, which turned it into a small circle.
    fn build() -> Self {
        // A fixed 52x52 square. The picture crops instead of growing.
        let (cover_frame, cover) = songs::square_cover(52);
        cover_frame.add_css_class("album-cover");
        let equalizer = Equalizer::new(26, 32);

        let title = gtk::Label::builder()
            .label("Nothing playing")
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(30)
            .build();
        title.add_css_class("now-title");
        let artist = gtk::Label::builder()
            .label("")
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(30)
            .build();
        artist.add_css_class("now-artist");
        let info = gtk::Box::new(gtk::Orientation::Vertical, 0);
        info.set_valign(gtk::Align::Center);
        info.set_hexpand(true);
        info.set_size_request(150, -1);
        info.append(&title);
        info.append(&artist);

        let favorite = gtk::ToggleButton::new();
        favorite.set_icon_name("emblem-favorite-symbolic");
        favorite.add_css_class("flat");
        favorite.set_valign(gtk::Align::Center);
        favorite.set_tooltip_text(Some("Add to favorites"));

        let adjustment = gtk::Adjustment::new(0.0, 0.0, 1.0, 0.0, 0.0, 0.0);
        let seek = gtk::Scale::new(gtk::Orientation::Horizontal, Some(&adjustment));
        seek.set_draw_value(false);
        seek.set_hexpand(true);
        seek.set_size_request(140, -1);
        seek.add_css_class("seek");
        seek.set_tooltip_text(Some("Seek"));

        let time_now = gtk::Label::new(Some("0:00"));
        time_now.add_css_class("song-duration");
        time_now.add_css_class("mono");
        time_now.set_width_chars(5);
        let time_total = gtk::Label::new(Some("0:00"));
        time_total.add_css_class("song-duration");
        time_total.add_css_class("mono");
        time_total.set_width_chars(5);

        let shuffle = gtk::ToggleButton::new();
        shuffle.set_icon_name("media-playlist-shuffle-symbolic");
        shuffle.add_css_class("flat");
        shuffle.set_tooltip_text(Some("Shuffle"));
        let previous = gtk::Button::from_icon_name("media-skip-backward-symbolic");
        previous.add_css_class("flat");
        previous.set_tooltip_text(Some("Previous track"));
        let play = gtk::Button::from_icon_name("media-playback-start-symbolic");
        play.add_css_class("flat");
        play.set_tooltip_text(Some("Play"));
        let next = gtk::Button::from_icon_name("media-skip-forward-symbolic");
        next.add_css_class("flat");
        next.set_tooltip_text(Some("Next track"));
        let repeat = gtk::ToggleButton::new();
        repeat.set_icon_name("media-playlist-repeat-symbolic");
        repeat.add_css_class("flat");
        repeat.set_tooltip_text(Some("Repeat off"));

        let transport = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        transport.set_valign(gtk::Align::Center);
        transport.append(&shuffle);
        transport.append(&previous);
        transport.append(&play);
        transport.append(&next);
        transport.append(&repeat);

        let speed = speed_button();

        // First line: cover, meter, title, heart, transport and speed.
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        top.set_valign(gtk::Align::Center);
        top.append(&cover_frame);
        top.append(&equalizer.widget);
        top.append(&info);
        top.append(&favorite);
        top.append(&transport);
        top.append(&speed);

        // Second line: the thin progress bar gets the whole width.
        let volume_button = gtk::Button::from_icon_name("audio-volume-high-symbolic");
        volume_button.add_css_class("flat");
        volume_button.set_tooltip_text(Some("Mute"));
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        volume.set_draw_value(false);
        volume.set_size_request(90, -1);
        volume.add_css_class("volume");
        volume.set_tooltip_text(Some("Volume"));
        let volume_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        volume_box.set_valign(gtk::Align::Center);
        volume_box.append(&volume_button);
        volume_box.append(&volume);

        let progress_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        progress_row.add_css_class("seek-row");
        progress_row.set_valign(gtk::Align::Center);
        progress_row.append(&time_now);
        progress_row.append(&seek);
        progress_row.append(&time_total);
        progress_row.append(&volume_box);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.add_css_class("player-bar");
        root.append(&top);
        root.append(&progress_row);

        Self {
            root,
            cover,
            equalizer,
            title,
            artist,
            favorite,
            seek,
            adjustment,
            time_now,
            time_total,
            play,
            previous,
            next,
            shuffle,
            repeat,
            volume,
            volume_button,
            speed,
        }
    }
}

/// The speed menu of the player bar: a small label such as `1.25×` with the
/// list of speeds.
fn speed_button() -> gtk::MenuButton {
    let menu = gio::Menu::new();
    for rate in SPEEDS {
        let item = gio::MenuItem::new(Some(&player::speed_label(rate)), None);
        item.set_action_and_target_value(Some("win.rate"), Some(&rate.to_string().to_variant()));
        menu.append_item(&item);
    }
    let button = gtk::MenuButton::builder()
        .label(player::speed_label(1.0))
        .tooltip_text("Playback speed")
        .menu_model(&menu)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    button.add_css_class("speed-button");
    button
}

fn build_sidebar(sidebar: &gtk::ListBox) {
    let entries: [(&str, &str); 8] = [
        ("Library", "audio-x-generic-symbolic"),
        ("Artists", "system-users-symbolic"),
        ("Albums", "media-optical-symbolic"),
        ("Favorites", "emblem-favorite-symbolic"),
        ("Recently added", "document-open-recent-symbolic"),
        ("Recently played", "document-revert-symbolic"),
        ("Playlists", "view-list-symbolic"),
        ("Play queue", "media-playlist-consecutive-symbolic"),
    ];
    for (label, icon) in entries {
        let row = gtk::ListBoxRow::new();
        let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        box_.set_margin_top(4);
        box_.set_margin_bottom(4);
        box_.set_margin_start(4);
        let image = gtk::Image::from_icon_name(icon);
        let text = gtk::Label::builder().label(label).xalign(0.0).build();
        box_.append(&image);
        box_.append(&text);
        row.set_child(Some(&box_));
        sidebar.append(&row);
    }
}

fn build_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let section = gio::Menu::new();
    section.append(Some("Add music folder…"), Some("win.add-folder"));
    section.append(Some("Rescan library"), Some("win.rescan"));
    section.append(Some("New playlist"), Some("win.new-playlist"));
    section.append(Some("Settings"), Some("win.settings"));
    menu.append_section(None, &section);
    let other = gio::Menu::new();
    other.append(Some("About"), Some("win.about"));
    other.append(Some("Quit"), Some("win.quit"));
    menu.append_section(None, &other);
    menu
}

fn build_views(weak: &Weak<App>) -> Views {
    let library = SongList::new("Library", song_handlers(weak, None));
    library.set_empty_text("Your library is empty. Add a music folder to start.");
    library.enable_sort();
    let favorites = SongList::new("Favorites", song_handlers(weak, None));
    favorites.set_empty_text("No favorites yet. Use the heart next to a song.");
    favorites.enable_sort();
    let recent = SongList::new("Recently added", song_handlers(weak, None));
    recent.set_empty_text("No songs added yet.");
    recent.enable_sort();
    let history = SongList::new("Recently played", song_handlers(weak, None));
    history.set_empty_text("Nothing played yet.");
    history.enable_sort();
    let queue = SongList::new(
        "Play queue",
        song_handlers(
            weak,
            Some((
                "Remove from queue".to_string(),
                {
                    let weak = weak.clone();
                    Rc::new(move |song: Song| {
                        if let Some(app) = weak.upgrade() {
                            app.remove_from_queue(song);
                        }
                    }) as Rc<dyn Fn(Song)>
                },
            )),
        ),
    );
    queue.set_empty_text("The queue is empty.");
    let artist_songs = SongList::new("Artist", song_handlers(weak, None));
    artist_songs.set_empty_text("No songs for this artist.");
    artist_songs.enable_sort();
    let album_songs = SongList::new("Album", song_handlers(weak, None));
    album_songs.set_empty_text("No songs for this album.");
    album_songs.enable_sort();
    let playlist_songs = SongList::new(
        "Playlist",
        song_handlers(
            weak,
            Some((
                "Remove from playlist".to_string(),
                {
                    let weak = weak.clone();
                    Rc::new(move |song: Song| {
                        if let Some(app) = weak.upgrade() {
                            app.remove_from_playlist(song);
                        }
                    }) as Rc<dyn Fn(Song)>
                },
            )),
        ),
    );
    playlist_songs.set_empty_text("This playlist is empty.");

    let artists = gtk::ListBox::new();
    artists.set_selection_mode(gtk::SelectionMode::Single);
    let albums = gtk::ListBox::new();
    albums.set_selection_mode(gtk::SelectionMode::Single);
    let playlists = gtk::ListBox::new();
    playlists.set_selection_mode(gtk::SelectionMode::Single);

    Views {
        library,
        favorites,
        recent,
        history,
        queue,
        artist_songs,
        album_songs,
        playlist_songs,
        artists,
        albums,
        playlists,
    }
}

fn song_handlers(weak: &Weak<App>, extra: Option<(String, Rc<dyn Fn(Song)>)>) -> SongListHandlers {
    SongListHandlers {
        on_play: {
            let weak = weak.clone();
            Rc::new(move |song: Song, songs: Vec<Song>| {
                if let Some(app) = weak.upgrade() {
                    app.play_from_view(song, songs);
                }
            })
        },
        on_queue: {
            let weak = weak.clone();
            Rc::new(move |song: Song| {
                if let Some(app) = weak.upgrade() {
                    app.enqueue_songs(vec![song]);
                    app.set_status("Added to the queue");
                }
            })
        },
        on_favorite: {
            let weak = weak.clone();
            Rc::new(move |song: Song| {
                if let Some(app) = weak.upgrade() {
                    app.toggle_favorite(song);
                }
            })
        },
        on_add_to_playlist: {
            let weak = weak.clone();
            Rc::new(move |song: Song| {
                if let Some(app) = weak.upgrade() {
                    app.add_to_playlist_dialog(song);
                }
            })
        },
        extra,
    }
}
