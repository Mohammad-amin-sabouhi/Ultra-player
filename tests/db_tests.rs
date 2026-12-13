//! Database: folders, search, paging, playlists, favorites, history, queue.

#[path = "common/mod.rs"]
mod common;

use ultra_player::db::Database;
use ultra_player::model::{ScannedSong, SortOrder};

fn song(title: &str, artist: &str, album: &str) -> ScannedSong {
    ScannedSong {
        path: format!("/music/{artist}/{album}/{title}.flac"),
        title: title.to_string(),
        artist: artist.to_string(),
        album: album.to_string(),
        duration_ms: 180_000,
        track_no: Some(1),
        size: 1024,
        mtime: 1,
        ..ScannedSong::default()
    }
}

fn seeded() -> (Database, i64) {
    let db = Database::open_in_memory().expect("open db");
    let folder = db.add_folder("/music").expect("add folder");
    db.upsert_songs(
        folder,
        &[
            song("Alpha", "Artist A", "First"),
            song("Beta", "Artist A", "First"),
            song("Gamma", "Artist B", "Second"),
        ],
    )
    .expect("insert");
    (db, folder)
}

#[test]
fn folders_are_unique() {
    let db = Database::open_in_memory().unwrap();
    let first = db.add_folder("/music").unwrap();
    let second = db.add_folder("/music").unwrap();
    assert_eq!(first, second);
    assert_eq!(db.folders().unwrap().len(), 1);
}

#[test]
fn removing_a_folder_removes_its_songs_only() {
    let db = Database::open_in_memory().unwrap();
    let music = db.add_folder("/music").unwrap();
    let other = db.add_folder("/other").unwrap();
    db.upsert_songs(music, &[song("A", "X", "Y")]).unwrap();
    db.upsert_songs(other, &[song("B", "X", "Y")]).unwrap();
    assert_eq!(db.song_count().unwrap(), 2);
    db.remove_folder(music).unwrap();
    assert_eq!(db.song_count().unwrap(), 1);
}

#[test]
fn upsert_updates_instead_of_duplicating() {
    let (db, folder) = seeded();
    let mut updated = song("Alpha", "Artist A", "First");
    updated.title = "Alpha (Remaster)".to_string();
    db.upsert_songs(folder, &[updated]).unwrap();
    assert_eq!(db.song_count().unwrap(), 3);
    let page = db.songs("Remaster", SortOrder::Title, 50, 0).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.songs[0].title, "Alpha (Remaster)");
}

#[test]
fn search_matches_title_artist_and_album() {
    let (db, _) = seeded();
    assert_eq!(db.songs("Artist B", SortOrder::Title, 50, 0).unwrap().total, 1);
    assert_eq!(db.songs("Second", SortOrder::Title, 50, 0).unwrap().total, 1);
    assert_eq!(db.songs("Alpha", SortOrder::Title, 50, 0).unwrap().total, 1);
    assert_eq!(db.songs("", SortOrder::Title, 50, 0).unwrap().total, 3);
    // A wildcard in a search must not match everything.
    assert_eq!(db.songs("%", SortOrder::Title, 50, 0).unwrap().total, 0);
}

#[test]
fn paging_and_sorting() {
    let (db, _) = seeded();
    let first = db.songs("", SortOrder::Title, 2, 0).unwrap();
    assert_eq!(first.songs.len(), 2);
    assert_eq!(first.total, 3);
    assert_eq!(first.songs[0].title, "Alpha");
    let second = db.songs("", SortOrder::Title, 2, 2).unwrap();
    assert_eq!(second.songs.len(), 1);
    assert_eq!(second.songs[0].title, "Gamma");

    let ids = db.song_ids("", SortOrder::Title).unwrap();
    assert_eq!(ids.len(), 3);
    let empty = db.songs("nothing here", SortOrder::Title, 10, 0).unwrap();
    assert!(empty.songs.is_empty());
}

#[test]
fn artists_and_albums_group_rows() {
    let (db, _) = seeded();
    let artists = db.artists().unwrap();
    assert_eq!(artists.len(), 2);
    assert_eq!(artists[0].name, "Artist A");
    assert_eq!(artists[0].song_count, 2);
    let albums = db.albums().unwrap();
    assert_eq!(albums.len(), 2);
    assert_eq!(albums[0].name, "First");
    assert_eq!(albums[0].encode(), "First\u{1}Artist A");
}

#[test]
fn playlists_support_add_reorder_and_remove() {
    let (db, _) = seeded();
    let ids = db.song_ids("", SortOrder::Title).unwrap();
    let playlist = db.create_playlist("Road trip").unwrap();
    assert_eq!(db.add_to_playlist(playlist, &ids).unwrap(), 3);
    // Duplicates are skipped.
    assert_eq!(db.add_to_playlist(playlist, &ids).unwrap(), 0);

    let (name, songs) = db.playlist(playlist).unwrap().unwrap();
    assert_eq!(name, "Road trip");
    assert_eq!(songs.len(), 3);
    let first_id = songs[0].id;

    db.move_playlist_item(playlist, 0, 2).unwrap();
    let (_, songs) = db.playlist(playlist).unwrap().unwrap();
    assert_eq!(songs[2].id, first_id);

    db.remove_from_playlist(playlist, first_id).unwrap();
    let (_, songs) = db.playlist(playlist).unwrap().unwrap();
    assert_eq!(songs.len(), 2);
    assert!(songs.iter().all(|song| song.id != first_id));

    db.rename_playlist(playlist, "Long drive").unwrap();
    assert_eq!(db.playlists().unwrap()[0].name, "Long drive");
    db.delete_playlist(playlist).unwrap();
    assert!(db.playlists().unwrap().is_empty());
}

#[test]
fn favorites_toggle() {
    let (db, _) = seeded();
    let id = db.song_ids("Alpha", SortOrder::Title).unwrap()[0];
    assert!(db.toggle_favorite(id).unwrap());
    assert_eq!(db.favorites().unwrap().total, 1);
    assert!(db.favorites().unwrap().songs[0].favorite);
    assert!(!db.toggle_favorite(id).unwrap());
    assert_eq!(db.favorites().unwrap().total, 0);
}

#[test]
fn history_keeps_the_newest_plays() {
    let (db, _) = seeded();
    let ids = db.song_ids("", SortOrder::Title).unwrap();
    db.record_play(ids[0]).unwrap();
    db.record_play(ids[1]).unwrap();
    let recent = db.recently_played(10).unwrap();
    assert_eq!(recent.songs.len(), 2);
    let mut played: Vec<i64> = recent.songs.iter().map(|song| song.id).collect();
    played.sort();
    assert_eq!(played, ids[..2].to_vec());
    assert_eq!(db.history(10).unwrap().len(), 2);
}

#[test]
fn queue_round_trip() {
    let (db, _) = seeded();
    let ids = db.song_ids("", SortOrder::Title).unwrap();
    db.save_queue(&ids, Some(1)).unwrap();
    let (loaded, index) = db.load_queue().unwrap();
    assert_eq!(loaded, ids);
    assert_eq!(index, 1);
    db.clear_queue().unwrap();
    assert!(db.load_queue().unwrap().0.is_empty());
}

#[test]
fn missing_files_are_pruned() {
    let (db, folder) = seeded();
    db.begin_scan().unwrap();
    db.mark_seen(&["/music/Artist A/First/Beta.flac".to_string()])
        .unwrap();
    assert_eq!(db.remove_missing(folder).unwrap(), 2);
    assert_eq!(db.song_count().unwrap(), 1);
}

#[test]
fn sorting_reorders_artist_album_and_favorite_pages() {
    use ultra_player::model::sort_songs;
    let (db, _) = seeded();

    let mut by_title = db.songs("", SortOrder::Title, 50, 0).unwrap().songs;
    let titles: Vec<String> = by_title.iter().map(|song| song.title.clone()).collect();
    assert_eq!(titles, ["Alpha", "Beta", "Gamma"]);

    sort_songs(&mut by_title, SortOrder::Artist);
    let artists: Vec<String> = by_title.iter().map(|song| song.artist.clone()).collect();
    assert_eq!(artists, ["Artist A", "Artist A", "Artist B"]);

    sort_songs(&mut by_title, SortOrder::Album);
    let albums: Vec<String> = by_title.iter().map(|song| song.album.clone()).collect();
    assert_eq!(albums, ["First", "First", "Second"]);

    // The album page follows the order the user picked.
    let page = db
        .songs_of_album("First", "Artist A", SortOrder::Album)
        .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(
        page.songs.iter().map(|s| s.title.clone()).collect::<Vec<_>>(),
        ["Alpha", "Beta"]
    );
}

#[test]
fn database_file_is_created_and_reopened() {
    let dir = common::TempDir(common::temp_dir("db-file"));
    let path = dir.0.join("library.db");
    {
        let db = Database::open(&path).unwrap();
        let folder = db.add_folder("/music").unwrap();
        db.upsert_songs(folder, &[song("A", "B", "C")]).unwrap();
    }
    assert!(path.exists());
    let db = Database::open(&path).unwrap();
    assert_eq!(db.song_count().unwrap(), 1);
}
