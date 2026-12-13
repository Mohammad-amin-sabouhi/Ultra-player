//! Ultra Player: a small, fast GTK4 music player.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::gio;

use ultra_player::config::{Paths, Settings};
use ultra_player::db::Database;
use ultra_player::player::{self, Player, PlayerEvent};
use ultra_player::ui::App;
use ultra_player::{APP_ID, APP_NAME, APP_VERSION};

fn main() {
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--version" | "-V" => {
                println!("{APP_NAME} {APP_VERSION}");
                return;
            }
            "--help" | "-h" => {
                println!(
                    "{APP_NAME} {APP_VERSION}\n\n\
                     A small, fast music player for Ubuntu.\n\n\
                     Usage: ultra-player [OPTIONS] [FILES…]\n\n\
                     Options:\n  \
                       -h, --help       Show this help\n  \
                       -V, --version    Show the version\n\n\
                     Settings: ~/.config/ultra-player/config.json\n\
                     Library:  ~/.local/share/ultra-player/library.db"
                );
                return;
            }
            _ => {}
        }
    }

    // The id can be overridden, so a test build can run next to an installed
    // copy without taking over its single-instance name.
    let app_id = std::env::var("ULTRA_PLAYER_APP_ID").unwrap_or_else(|_| APP_ID.to_string());
    let application = gtk::Application::builder()
        .application_id(app_id)
        // Accept files from the command line and from the file manager.
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    let holder: Rc<RefCell<Option<Rc<App>>>> = Rc::new(RefCell::new(None));

    {
        let holder = Rc::clone(&holder);
        application.connect_activate(move |application| {
            let Some(app) = ensure_app(application, &holder) else {
                application.quit();
                return;
            };
            app.window.present();
        });
    }

    {
        let holder = Rc::clone(&holder);
        application.connect_open(move |application, files, _hint| {
            let Some(app) = ensure_app(application, &holder) else {
                application.quit();
                return;
            };
            let paths: Vec<PathBuf> = files.iter().filter_map(|file| file.path()).collect();
            app.open_files(paths);
            app.window.present();
        });
    }

    application.run();
}

fn ensure_app(
    application: &gtk::Application,
    holder: &Rc<RefCell<Option<Rc<App>>>>,
) -> Option<Rc<App>> {
    if let Some(app) = holder.borrow().as_ref() {
        return Some(Rc::clone(app));
    }
    let app = bootstrap(application)?;
    application.add_window(&app.window);
    *holder.borrow_mut() = Some(Rc::clone(&app));
    Some(app)
}

/// Create the database, the playback engine and the window.
fn bootstrap(application: &gtk::Application) -> Option<Rc<App>> {
    let paths = Paths::resolve();
    if let Err(err) = paths.ensure() {
        eprintln!("Cannot create the application folders: {err}");
        return None;
    }
    let mut settings = match Settings::load(&paths.config_file) {
        Ok(settings) => settings,
        Err(err) => {
            eprintln!("Cannot read the settings: {err}");
            Settings::default()
        }
    };
    settings.sanitize();

    let database = match Database::open(&paths.database) {
        Ok(database) => database,
        Err(err) => {
            eprintln!("Cannot open the library database: {err}");
            return None;
        }
    };

    if let Err(err) = player::check_engine() {
        eprintln!("{err}");
        return None;
    }

    let (event_sender, event_receiver) = async_channel::unbounded::<PlayerEvent>();
    let engine = match Player::new(
        settings.volume,
        settings.equalizer_enabled,
        settings.equalizer_bands(),
        &settings.audio_sink,
        move |event| {
            let _ = event_sender.send_blocking(event);
        },
    ) {
        Ok(engine) => engine,
        Err(err) => {
            eprintln!("Cannot start the audio engine: {err}");
            return None;
        }
    };

    Some(App::new(
        application.clone(),
        paths,
        database,
        settings,
        engine,
        event_receiver,
    ))
}
