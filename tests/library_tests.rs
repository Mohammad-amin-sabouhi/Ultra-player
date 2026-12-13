//! Library: file detection, metadata reading, incremental scan, bad files.

#[path = "common/mod.rs"]
mod common;

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use ultra_player::db::Database;
use ultra_player::library::{is_audio_file, path_to_uri, read_track, scan_library};
use ultra_player::model::SortOrder;

#[test]
fn audio_extensions_are_recognised() {
    for name in ["a.mp3", "b.FLAC", "c.wav", "d.ogg", "e.opus", "f.m4a", "g.aac"] {
        assert!(is_audio_file(Path::new(name)), "{name} must be audio");
    }
    for name in ["cover.jpg", "notes.txt", "song.mp3.part"] {
        assert!(!is_audio_file(Path::new(name)), "{name} must not be audio");
    }
}

#[test]
fn uri_escapes_special_characters() {
    assert_eq!(path_to_uri(Path::new("/music/a b.mp3")), "file:///music/a%20b.mp3");
    assert_eq!(
        path_to_uri(Path::new("/music/Öl/1#2.flac")),
        "file:///music/%C3%96l/1%232.flac"
    );
}

#[test]
fn metadata_of_a_wav_file_has_a_duration() {
    let dir = common::TempDir(common::temp_dir("meta"));
    let file = common::write_wav(&dir.0.join("track.wav"), 1.0);
    let song = read_track(&file, &dir.0.join("art")).expect("read wav");
    assert!(song.duration_ms >= 900 && song.duration_ms <= 1100, "got {}", song.duration_ms);
    assert!(song.size > 44);
    assert!(song.mtime > 0);
}

#[test]
fn a_broken_file_returns_an_error_and_does_not_panic() {
    let dir = common::TempDir(common::temp_dir("broken"));
    let file = common::write_broken(&dir.0.join("bad.mp3"));
    let result = read_track(&file, &dir.0.join("art"));
    assert!(result.is_err(), "broken file must give an error");
}

#[test]
fn scan_adds_new_files_once_and_removes_missing_ones() {
    let dir = common::TempDir(common::temp_dir("scan"));
    let music = dir.0.join("music");
    fs::create_dir_all(music.join("album")).unwrap();
    common::write_wav(&music.join("one.wav"), 0.5);
    common::write_wav(&music.join("album/two.wav"), 0.5);
    common::write_wav(&music.join("album/three.wav"), 0.5);
    fs::write(music.join("cover.jpg"), b"junk").unwrap();

    let db = Database::open_in_memory().unwrap();
    db.add_folder(music.to_str().unwrap()).unwrap();
    let artwork = dir.0.join("artwork");
    let cancel = AtomicBool::new(false);
    let mut events = 0;

    let summary = scan_library(&db, &artwork, &cancel, &mut |event| {
        if matches!(event, ultra_player::library::ScanEvent::Done(_)) {
            events += 1;
        }
    })
    .unwrap();
    assert_eq!(summary.files_seen, 3, "cover.jpg must be ignored");
    assert_eq!(summary.changed, 3);
    assert_eq!(db.song_count().unwrap(), 3);

    // A second scan reads the stamps and changes nothing.
    let summary = scan_library(&db, &artwork, &cancel, &mut |_| {}).unwrap();
    assert_eq!(summary.changed, 0);
    assert_eq!(summary.removed, 0);
    assert_eq!(db.song_count().unwrap(), 3);

    // A new file is picked up.
    common::write_wav(&music.join("four.wav"), 0.5);
    let summary = scan_library(&db, &artwork, &cancel, &mut |_| {}).unwrap();
    assert_eq!(summary.changed, 1);
    assert_eq!(db.song_count().unwrap(), 4);

    // A deleted file is removed from the library.
    fs::remove_file(music.join("one.wav")).unwrap();
    let summary = scan_library(&db, &artwork, &cancel, &mut |_| {}).unwrap();
    assert_eq!(summary.removed, 1);
    assert_eq!(db.song_count().unwrap(), 3);
    assert!(events <= 1);
}

#[test]
fn scan_skips_broken_files_without_stopping() {
    let dir = common::TempDir(common::temp_dir("scan-broken"));
    let music = dir.0.join("music");
    fs::create_dir_all(&music).unwrap();
    common::write_wav(&music.join("good.wav"), 0.5);
    common::write_broken(&music.join("bad.flac"));

    let db = Database::open_in_memory().unwrap();
    db.add_folder(music.to_str().unwrap()).unwrap();
    let cancel = AtomicBool::new(false);
    let summary = scan_library(&db, &dir.0.join("art"), &cancel, &mut |_| {}).unwrap();
    assert_eq!(summary.files_seen, 2);
    assert_eq!(summary.changed, 2);
    assert_eq!(summary.skipped_errors, 1);
    // The broken file stays in the library under its file name, so the user can
    // see it and try to play it; a scan never stops because of it.
    assert_eq!(db.song_count().unwrap(), 2);
    let page = db.songs("bad", SortOrder::Title, 10, 0).unwrap();
    assert_eq!(page.songs.len(), 1);
}

#[test]
fn every_picture_gets_its_own_cache_name() {
    use ultra_player::library::artwork_key;
    assert_eq!(artwork_key(b"cover-one"), artwork_key(b"cover-one"));
    assert_ne!(artwork_key(b"cover-one"), artwork_key(b"cover-two"));
}

#[test]
fn a_cancelled_scan_stops_early() {
    let dir = common::TempDir(common::temp_dir("scan-cancel"));
    let music = dir.0.join("music");
    fs::create_dir_all(&music).unwrap();
    common::write_wav(&music.join("one.wav"), 0.5);
    let db = Database::open_in_memory().unwrap();
    db.add_folder(music.to_str().unwrap()).unwrap();
    let cancel = AtomicBool::new(true);
    let summary = scan_library(&db, &dir.0.join("art"), &cancel, &mut |_| {}).unwrap();
    assert!(summary.cancelled);
        assert_eq!(db.song_count().unwrap(), 0);
}
