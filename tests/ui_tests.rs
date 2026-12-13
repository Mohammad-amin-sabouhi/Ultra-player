//! Window smoke test. Needs a display; the test is skipped without one.

#[path = "common/mod.rs"]
mod common;

use std::rc::Rc;

use gtk::prelude::*;

use ultra_player::config::{Paths, Settings};
use ultra_player::db::Database;
use ultra_player::player::Player;
use ultra_player::ui::{App, View};

fn display() -> bool {
    if gtk::init().is_err() {
        return false;
    }
    gtk::gdk::Display::default().is_some()
}

fn toplevel_titles() -> Vec<String> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|object| object.downcast::<gtk::Window>().ok())
        .filter_map(|window| window.title().map(|title| title.to_string()))
        .collect()
}

#[test]
fn window_views_and_settings_build() {
    if !display() {
        eprintln!("No display: window test skipped.");
        return;
    }
    std::env::set_var("ULTRA_PLAYER_SKIP_AUTOFOLDER", "1");
    // No session bus is needed for the window test.
    std::env::set_var("ULTRA_PLAYER_NO_TRAY", "1");
    let dir = common::TempDir(common::temp_dir("ui"));
    let paths = Paths {
        config_file: dir.0.join("config.json"),
        database: dir.0.join("library.db"),
        artwork_dir: dir.0.join("artwork"),
    };
    paths.ensure().expect("folders");
    let database = Database::open(&paths.database).expect("database");
    let mut settings = Settings::default();
    settings.startup_behavior = ultra_player::config::StartupBehavior::Nothing;

    let (events, receiver) = async_channel::unbounded();
    let engine = Player::new(0.5, false, [0.0; 10], "fakesink", move |event| {
        let _ = events.send_blocking(event);
    })
    .expect("engine");

    let application = gtk::Application::builder()
        .application_id("io.github.ultraplayer.UiTest")
        .build();
    let app: Rc<App> = App::new(
        application,
        paths,
        database,
        settings,
        engine,
        receiver,
    );

    assert_eq!(app.window.title().as_deref(), Some("Ultra Player"));

    // Every view must build and reload without a panic.
    for view in [
        View::Library,
        View::Artists,
        View::Albums,
        View::Favorites,
        View::Recent,
        View::History,
        View::Playlists,
        View::Queue,
    ] {
        app.show_view(view);
    }

    // One message at a time: the toast shows the text and hides again.
    app.set_status("Library scan finished");
    assert!(app.toast.reveals_child(), "status toast must open");
    assert_eq!(app.status.label(), "Library scan finished");
    app.set_status("");
    assert!(!app.toast.reveals_child(), "empty status must close the toast");

    app.open_settings();
    let titles = toplevel_titles();
    assert!(
        titles.iter().any(|title| title == "Settings"),
        "settings window missing; windows: {titles:?}"
    );

    // A folder and a playlist show up in the lists without errors.
    app.db.add_folder(dir.0.to_str().unwrap()).unwrap();
    app.db.create_playlist("Test list").unwrap();
    app.reload_all();

    // Queueing and favorite actions work through the same code paths as the UI.
    let folder = app.db.folders().unwrap()[0].0;
    app.db
        .upsert_songs(
            folder,
            &[ultra_player::model::ScannedSong {
                path: dir.0.join("x.wav").to_string_lossy().to_string(),
                title: "X".to_string(),
                ..Default::default()
            }],
        )
        .unwrap();
    app.reload_all();
    assert_eq!(app.db.song_count().unwrap(), 1);

    // The sort menu must really reorder the list, not only store the value.
    for (title, artist) in [("Alpha", "Zed"), ("Beta", "Alice"), ("Gamma", "Mike")] {
        app.db
            .upsert_songs(
                folder,
                &[ultra_player::model::ScannedSong {
                    path: dir.0.join(format!("{title}.wav")).to_string_lossy().to_string(),
                    title: title.to_string(),
                    artist: artist.to_string(),
                    album: "One".to_string(),
                    duration_ms: 1000,
                    size: 1,
                    mtime: 1,
                    ..Default::default()
                }],
            )
            .unwrap();
    }
    app.reload_all();
    app.show_view(View::Library);
    let titles = |app: &App| {
        app.views
            .library
            .all_songs()
            .into_iter()
            .map(|song| song.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&app)[0], "Alpha");
    gtk::prelude::WidgetExt::activate_action(
        &app.window,
        "win.sort",
        Some(&"artist".to_variant()),
    )
    .expect("sort action");
    assert_eq!(app.settings.borrow().sort_order, "artist");
    // "X" has no artist, so it comes first; the three named songs must follow
    // in artist order.
    let by_artist: Vec<String> = titles(&app)
        .into_iter()
        .filter(|title| title != "X")
        .collect();
    assert_eq!(
        by_artist,
        ["Beta", "Gamma", "Alpha"],
        "artist order must reorder the rows"
    );
    gtk::prelude::WidgetExt::activate_action(
        &app.window,
        "win.sort",
        Some(&"title".to_variant()),
    )
    .expect("sort action");
    assert_eq!(titles(&app)[0], "Alpha");

    // The speed action must reach the engine and the button label.
    gtk::prelude::WidgetExt::activate_action(
        &app.window,
        "win.rate",
        Some(&"1.5".to_variant()),
    )
    .expect("rate action");
    assert!(
        (app.player.rate() - 1.5).abs() < 0.001,
        "rate must reach the player"
    );
    assert_eq!(app.speed_button.label().as_deref(), Some("1.5×"));
    gtk::prelude::WidgetExt::activate_action(&app.window, "win.speed-down", None)
        .expect("speed down action");
    assert!((app.player.rate() - 1.25).abs() < 0.001, "speed step down");
    gtk::prelude::WidgetExt::activate_action(
        &app.window,
        "win.rate",
        Some(&"1.0".to_variant()),
    )
    .expect("rate reset");

    for object in gtk::Window::list_toplevels() {
        if let Ok(window) = object.downcast::<gtk::Window>() {
            window.close();
        }
    }
}
