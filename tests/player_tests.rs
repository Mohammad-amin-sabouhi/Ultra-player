//! Playback engine: real GStreamer playback with a fake output.
//!
//! The tests play a generated WAV file through `fakesink`, so they need no
//! speakers and no sound server. Every test uses a private main context, so the
//! tests do not block each other.

#[path = "common/mod.rs"]
mod common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;

use ultra_player::model::Song;
use ultra_player::player::{equalizer_available, PlaybackState, Player, EQ_PRESETS};

fn song_from(path: PathBuf) -> Song {
    Song {
        id: 1,
        path,
        title: "Test".to_string(),
        artist: "Test".to_string(),
        album: "Test".to_string(),
        genre: String::new(),
        duration_ms: 0,
        track_no: None,
        year: None,
        artwork: None,
        added_at: 0,
        favorite: false,
    }
}

/// Build a player on its own main context and take the context for pumping.
fn setup(log: Rc<RefCell<Vec<String>>>) -> (Rc<Player>, glib::MainContext) {
    let context = glib::MainContext::new();
    let engine = context
        .with_thread_default(|| {
            Player::new(0.8, false, [0.0; 10], "fakesink", move |event| {
                log.borrow_mut().push(format!("{event:?}"));
            })
            .expect("engine")
        })
        .expect("context");
    (engine, context)
}

fn pump(context: &glib::MainContext, check: impl Fn() -> bool, seconds: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        while context.iteration(false) {}
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn playback_reaches_playing_and_moves_the_position() {
    let dir = common::TempDir(common::temp_dir("play"));
    let path = common::write_wav(&dir.0.join("tone.wav"), 3.0);
    let log = Rc::new(RefCell::new(Vec::new()));
    let (engine, context) = setup(Rc::clone(&log));
    let _guard = context.acquire().expect("context");

    engine.set_queue(vec![song_from(path)]);
    assert_eq!(engine.queue_len(), 1);
    engine.play_index_at(0, true, None);

    assert!(
        pump(&context, || engine.state() == PlaybackState::Playing, 8),
        "state stayed {:?}; events {:?}",
        engine.state(),
        log.borrow()
    );
    assert!(
        pump(&context, || engine.position_ms() > 300, 8),
        "position did not move; events {:?}",
        log.borrow()
    );
    assert!(engine.duration_ms() >= 2500);

    engine.pause();
    assert!(pump(&context, || engine.state() == PlaybackState::Paused, 5));

    engine.seek_ms(1500);
    assert!(
        pump(&context, || engine.position_ms() > 1200, 5),
        "seek did not move the position"
    );

    engine.stop();
    assert!(pump(&context, || engine.state() == PlaybackState::Stopped, 5));
}

#[test]
fn next_and_previous_follow_the_queue() {
    let dir = common::TempDir(common::temp_dir("queue"));
    let one = common::write_wav(&dir.0.join("one.wav"), 3.0);
    let two = common::write_wav(&dir.0.join("two.wav"), 3.0);
    let log = Rc::new(RefCell::new(Vec::new()));
    let (engine, context) = setup(Rc::clone(&log));
    let _guard = context.acquire().expect("context");

    engine.set_queue(vec![song_from(one), song_from(two)]);
    engine.play_index_at(0, true, None);
    assert!(pump(&context, || engine.state() == PlaybackState::Playing, 8));
    assert_eq!(engine.index(), Some(0));

    engine.next(false);
    assert!(pump(&context, || engine.index() == Some(1), 5));
    assert!(
        pump(&context, || engine.position_ms() > 200, 8),
        "the second track did not start; events {:?}",
        log.borrow()
    );
    // The engine must really load the second file, not keep the first one.
    assert!(
        pump(
            &context,
            || log.borrow().iter().any(|line| line.contains("two.wav")),
            5
        ),
        "the second track never reached the player: {:?}",
        log.borrow()
    );

    engine.previous();
    assert!(pump(&context, || engine.index() == Some(0), 5));
    assert!(
        pump(
            &context,
            || log
                .borrow()
                .iter()
                .filter(|line| line.contains("one.wav"))
                .count()
                >= 2,
            5
        ),
        "previous did not load the first track again: {:?}",
        log.borrow()
    );
    engine.stop();
}

#[test]
fn a_missing_file_reports_an_error_and_does_not_crash() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let (engine, context) = setup(Rc::clone(&log));
    let _guard = context.acquire().expect("context");

    engine.set_queue(vec![song_from(PathBuf::from("/does/not/exist.mp3"))]);
    engine.play_index_at(0, true, None);
    let _ = context.iteration(false);
    let errors = log
        .borrow()
        .iter()
        .filter(|line| line.starts_with("Error"))
        .count();
    assert!(errors >= 1, "events: {:?}", log.borrow());
    assert_eq!(engine.state(), PlaybackState::Stopped);
}

#[test]
fn equalizer_presets_are_complete() {
    gstreamer::init().expect("gstreamer");
    assert!(EQ_PRESETS.len() >= 5);
    for (name, gains) in EQ_PRESETS {
        assert!(!name.is_empty());
        assert_eq!(gains.len(), 10);
        assert!(gains.iter().all(|gain| (-12.0..=12.0).contains(gain)));
    }
    // The equalizer flag tells the UI whether the plugin exists.
    let _ = equalizer_available();
}
