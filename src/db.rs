//! SQLite persistence: library, playlists, favorites, history, queue and state.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::error::Result;
use crate::model::{AlbumEntry, ArtistEntry, Playlist, ScannedSong, Song, SongPage, SortOrder};

/// Current schema version, stored in `PRAGMA user_version`.
const SCHEMA_VERSION: i32 = 1;

const SONG_COLUMNS: &str = "s.id, s.path, s.title, s.artist, s.album, s.genre, s.duration_ms, \
     s.track_no, s.year, s.artwork, s.added_at, (f.song_id IS NOT NULL)";

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn row_to_song(row: &Row<'_>) -> rusqlite::Result<Song> {
    let artwork: Option<String> = row.get(9)?;
    Ok(Song {
        id: row.get(0)?,
        path: PathBuf::from(row.get::<_, String>(1)?),
        title: row.get(2)?,
        artist: row.get(3)?,
        album: row.get(4)?,
        genre: row.get(5)?,
        duration_ms: row.get(6)?,
        track_no: row.get::<_, Option<i64>>(7)?.map(|v| v as u32),
        year: row.get::<_, Option<i64>>(8)?.map(|v| v as u32),
        artwork: artwork.map(PathBuf::from).filter(|p| p.exists()),
        added_at: row.get(10)?,
        favorite: row.get::<_, i64>(11)? != 0,
    })
}

/// Handle to the library database. Each thread opens its own handle.
pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::prepare(&conn)?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    /// In-memory database, used by the tests.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::prepare(&conn)?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn prepare(conn: &Connection) -> Result<()> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -4000;",
        )?;
        Ok(())
    }

    fn migrate(&self) -> Result<()> {
        let version: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version >= SCHEMA_VERSION {
            return Ok(());
        }
        if version < 1 {
            self.conn.execute_batch(
                r#"
                BEGIN;
                CREATE TABLE IF NOT EXISTS folders (
                    id INTEGER PRIMARY KEY,
                    path TEXT NOT NULL UNIQUE,
                    added_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS songs (
                    id INTEGER PRIMARY KEY,
                    path TEXT NOT NULL UNIQUE,
                    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                    title TEXT NOT NULL DEFAULT '',
                    artist TEXT NOT NULL DEFAULT '',
                    album TEXT NOT NULL DEFAULT '',
                    genre TEXT NOT NULL DEFAULT '',
                    duration_ms INTEGER NOT NULL DEFAULT 0,
                    track_no INTEGER,
                    disc_no INTEGER,
                    year INTEGER,
                    size INTEGER NOT NULL DEFAULT 0,
                    mtime INTEGER NOT NULL DEFAULT 0,
                    added_at INTEGER NOT NULL,
                    artwork TEXT,
                    play_count INTEGER NOT NULL DEFAULT 0
                );
                CREATE INDEX IF NOT EXISTS idx_songs_folder ON songs(folder_id);
                CREATE INDEX IF NOT EXISTS idx_songs_title ON songs(title COLLATE NOCASE);
                CREATE INDEX IF NOT EXISTS idx_songs_artist ON songs(artist COLLATE NOCASE);
                CREATE INDEX IF NOT EXISTS idx_songs_album ON songs(album COLLATE NOCASE);
                CREATE INDEX IF NOT EXISTS idx_songs_added ON songs(added_at DESC);
                CREATE TABLE IF NOT EXISTS playlists (
                    id INTEGER PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                    created_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS playlist_items (
                    id INTEGER PRIMARY KEY,
                    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                    song_id INTEGER NOT NULL REFERENCES songs(id) ON DELETE CASCADE,
                    position INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_playlist_items ON playlist_items(playlist_id, position);
                CREATE TABLE IF NOT EXISTS favorites (
                    song_id INTEGER PRIMARY KEY REFERENCES songs(id) ON DELETE CASCADE,
                    added_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS history (
                    id INTEGER PRIMARY KEY,
                    song_id INTEGER NOT NULL REFERENCES songs(id) ON DELETE CASCADE,
                    played_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_history_time ON history(played_at DESC);
                CREATE TABLE IF NOT EXISTS queue (
                    position INTEGER PRIMARY KEY,
                    song_id INTEGER NOT NULL REFERENCES songs(id) ON DELETE CASCADE
                );
                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                PRAGMA user_version = 1;
                COMMIT;
                "#,
            )?;
        }
        Ok(())
    }

    // ---------------------------------------------------------------- folders

    pub fn add_folder(&self, path: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO folders(path, added_at) VALUES(?1, ?2)
             ON CONFLICT(path) DO NOTHING",
            params![path, now()],
        )?;
        let id = self.conn.query_row(
            "SELECT id FROM folders WHERE path = ?1",
            params![path],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn remove_folder(&self, id: i64) -> Result<()> {
        // Foreign keys remove the songs of this folder too. Files are never touched.
        self.conn
            .execute("DELETE FROM folders WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn folders(&self) -> Result<Vec<(i64, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path FROM folders ORDER BY path")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ---------------------------------------------------------------- scanning

    /// Modification time and size of a track that is already in the library.
    pub fn song_stamp(&self, path: &str) -> Result<Option<(i64, i64)>> {
        let value = self
            .conn
            .query_row(
                "SELECT mtime, size FROM songs WHERE path = ?1",
                params![path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(value)
    }

    /// Mark every track for a full re-read and drop its cached artwork.
    ///
    /// Used once when the artwork cache layout changes, so old and possibly
    /// mixed-up covers are replaced by the picture of each file.
    pub fn invalidate_artwork(&self) -> Result<()> {
        self.conn
            .execute("UPDATE songs SET mtime = -1, artwork = NULL", [])?;
        Ok(())
    }

    /// Start a scan of one folder: creates a temporary table of seen files.
    pub fn begin_scan(&self) -> Result<()> {
        self.conn
            .execute_batch("CREATE TEMP TABLE IF NOT EXISTS scan_seen(path TEXT PRIMARY KEY); DELETE FROM scan_seen;")?;
        Ok(())
    }

    /// Record that a file still exists (used for deleted-file detection).
    pub fn mark_seen(&self, paths: &[String]) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare("INSERT OR IGNORE INTO scan_seen(path) VALUES(?1)")?;
        for path in paths {
            stmt.execute(params![path])?;
        }
        Ok(())
    }

    /// Insert or update tracks in a single transaction.
    ///
    /// Returns the number of rows that were added or changed.
    pub fn upsert_songs(&self, folder_id: i64, songs: &[ScannedSong]) -> Result<usize> {
        if songs.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "CREATE TEMP TABLE IF NOT EXISTS scan_seen(path TEXT PRIMARY KEY)",
            [],
        )?;
        let mut changed = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO songs(path, folder_id, title, artist, album, genre, duration_ms,
                                   track_no, year, size, mtime, added_at, artwork)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(path) DO UPDATE SET
                    folder_id = excluded.folder_id, title = excluded.title,
                    artist = excluded.artist, album = excluded.album, genre = excluded.genre,
                    duration_ms = excluded.duration_ms, track_no = excluded.track_no,
                    year = excluded.year, size = excluded.size, mtime = excluded.mtime,
                    artwork = excluded.artwork",
            )?;
            let mut seen = tx.prepare("INSERT OR IGNORE INTO scan_seen(path) VALUES(?1)")?;
            for song in songs {
                stmt.execute(params![
                    song.path,
                    folder_id,
                    song.title,
                    song.artist,
                    song.album,
                    song.genre,
                    song.duration_ms,
                    song.track_no,
                    song.year,
                    song.size,
                    song.mtime,
                    now(),
                    song.artwork,
                ])?;
                seen.execute(params![song.path])?;
                changed += 1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Delete tracks of a folder that the last scan did not see. Returns the count.
    pub fn remove_missing(&self, folder_id: i64) -> Result<usize> {
        let removed = self.conn.execute(
            "DELETE FROM songs WHERE folder_id = ?1
             AND path NOT IN (SELECT path FROM scan_seen)",
            params![folder_id],
        )?;
        Ok(removed)
    }

    /// Drop tracks whose file no longer exists anywhere in the library.
    pub fn prune_missing_files(&self) -> Result<usize> {
        let mut missing = Vec::new();
        {
            let mut stmt = self.conn.prepare("SELECT id, path FROM songs")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, path) = row?;
                if !Path::new(&path).exists() {
                    missing.push(id);
                }
            }
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare("DELETE FROM songs WHERE id = ?1")?;
            for id in &missing {
                stmt.execute(params![id])?;
            }
        }
        tx.commit()?;
        Ok(missing.len())
    }

    // ------------------------------------------------------------------- songs

    pub fn song_count(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM songs", [], |row| row.get(0))?)
    }

    pub fn song_paths(&self) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT path FROM songs")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = HashSet::new();
        for row in rows {
            out.insert(row?);
        }
        Ok(out)
    }

    pub fn song(&self, id: i64) -> Result<Option<Song>> {
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM songs s LEFT JOIN favorites f ON f.song_id = s.id WHERE s.id = ?1"
        );
        let song = self
            .conn
            .query_row(&sql, params![id], row_to_song)
            .optional()?;
        Ok(song)
    }

    pub fn song_by_path(&self, path: &str) -> Result<Option<Song>> {
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM songs s LEFT JOIN favorites f ON f.song_id = s.id WHERE s.path = ?1"
        );
        let song = self
            .conn
            .query_row(&sql, params![path], row_to_song)
            .optional()?;
        Ok(song)
    }

    pub fn songs_by_ids(&self, ids: &[i64]) -> Result<Vec<Song>> {
        let mut out = Vec::new();
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SONG_COLUMNS} FROM songs s LEFT JOIN favorites f ON f.song_id = s.id WHERE s.id = ?1"
        ))?;
        for id in ids {
            if let Some(song) = stmt.query_row(params![id], row_to_song).optional()? {
                out.push(song);
            }
        }
        Ok(out)
    }

    /// Search, sort and page through the library.
    ///
    /// `query` matches title, artist and album. An empty query matches everything.
    pub fn songs(
        &self,
        query: &str,
        sort: SortOrder,
        limit: i64,
        offset: i64,
    ) -> Result<SongPage> {
        let like = format!("%{}%", escape_like(query));
        let filter = "WHERE (?1 = '%%' OR s.title LIKE ?1 ESCAPE '\\' OR s.artist LIKE ?1 ESCAPE '\\'
                       OR s.album LIKE ?1 ESCAPE '\\')";
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM songs s {filter}"),
            params![like],
            |row| row.get(0),
        )?;
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM songs s LEFT JOIN favorites f ON f.song_id = s.id {filter}
             ORDER BY {} LIMIT ?2 OFFSET ?3",
            sort.order_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![like, limit, offset], row_to_song)?;
        let mut songs = Vec::new();
        for row in rows {
            songs.push(row?);
        }
        Ok(SongPage { songs, total })
    }

    /// All song ids that match a filter, in the current sort order.
    pub fn song_ids(&self, query: &str, sort: SortOrder) -> Result<Vec<i64>> {
        let like = format!("%{}%", escape_like(query));
        let filter = "WHERE (?1 = '%%' OR s.title LIKE ?1 ESCAPE '\\' OR s.artist LIKE ?1 ESCAPE '\\'
                       OR s.album LIKE ?1 ESCAPE '\\')";
        let sql = format!(
            "SELECT s.id FROM songs s {filter} ORDER BY {}",
            sort.order_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![like], |row| row.get::<_, i64>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn songs_of_artist(&self, artist: &str, sort: SortOrder) -> Result<SongPage> {
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM songs s LEFT JOIN favorites f ON f.song_id = s.id
             WHERE s.artist = ?1 ORDER BY {}",
            sort.order_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![artist], row_to_song)?;
        let mut songs = Vec::new();
        for row in rows {
            songs.push(row?);
        }
        Ok(SongPage {
            total: songs.len() as i64,
            songs,
        })
    }

    pub fn songs_of_album(&self, album: &str, artist: &str, sort: SortOrder) -> Result<SongPage> {
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM songs s LEFT JOIN favorites f ON f.song_id = s.id
             WHERE s.album = ?1 AND s.artist = ?2 ORDER BY {}",
            sort.order_sql()
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![album, artist], row_to_song)?;
        let mut songs = Vec::new();
        for row in rows {
            songs.push(row?);
        }
        Ok(SongPage {
            total: songs.len() as i64,
            songs,
        })
    }

    pub fn recently_added(&self, limit: i64) -> Result<SongPage> {
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM songs s LEFT JOIN favorites f ON f.song_id = s.id
             ORDER BY s.added_at DESC, s.id DESC LIMIT ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![limit], row_to_song)?;
        let mut songs = Vec::new();
        for row in rows {
            songs.push(row?);
        }
        Ok(SongPage {
            total: songs.len() as i64,
            songs,
        })
    }

    pub fn artists(&self) -> Result<Vec<ArtistEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT artist, COUNT(*) FROM songs GROUP BY artist
             ORDER BY artist COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ArtistEntry {
                name: row.get(0)?,
                song_count: row.get(1)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn albums(&self) -> Result<Vec<AlbumEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT album, artist, COUNT(*), MAX(artwork) FROM songs
             GROUP BY album, artist ORDER BY album COLLATE NOCASE, artist COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |row| {
            let artwork: Option<String> = row.get(3)?;
            Ok(AlbumEntry {
                name: row.get(0)?,
                artist: row.get(1)?,
                song_count: row.get(2)?,
                artwork: artwork.map(PathBuf::from).filter(|p| p.exists()),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ------------------------------------------------------------- playlists

    pub fn create_playlist(&self, name: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO playlists(name, created_at) VALUES(?1, ?2)",
            params![name, now()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE playlists SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;
        Ok(())
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.name, (SELECT COUNT(*) FROM playlist_items i WHERE i.playlist_id = p.id)
             FROM playlists p ORDER BY p.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Playlist {
                id: row.get(0)?,
                name: row.get(1)?,
                song_count: row.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn playlist(&self, id: i64) -> Result<Option<(String, Vec<Song>)>> {
        let name = self
            .conn
            .query_row(
                "SELECT name FROM playlists WHERE id = ?1",
                params![id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let Some(name) = name else {
            return Ok(None);
        };
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM playlist_items i
             JOIN songs s ON s.id = i.song_id
             LEFT JOIN favorites f ON f.song_id = s.id
             WHERE i.playlist_id = ?1 ORDER BY i.position"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![id], row_to_song)?;
        let mut songs = Vec::new();
        for row in rows {
            songs.push(row?);
        }
        Ok(Some((name, songs)))
    }

    /// Append songs to a playlist, skipping duplicates.
    pub fn add_to_playlist(&self, playlist_id: i64, song_ids: &[i64]) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let next: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_items WHERE playlist_id = ?1",
            params![playlist_id],
            |row| row.get(0),
        )?;
        let mut added = 0usize;
        {
            let mut exists = tx.prepare(
                "SELECT 1 FROM playlist_items WHERE playlist_id = ?1 AND song_id = ?2 LIMIT 1",
            )?;
            let mut insert = tx.prepare(
                "INSERT INTO playlist_items(playlist_id, song_id, position) VALUES(?1, ?2, ?3)",
            )?;
            let mut position = next;
            for song_id in song_ids {
                if exists
                    .exists(params![playlist_id, song_id])?
                {
                    continue;
                }
                insert.execute(params![playlist_id, song_id, position])?;
                position += 1;
                added += 1;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn remove_from_playlist(&self, playlist_id: i64, song_id: i64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM playlist_items WHERE playlist_id = ?1 AND song_id = ?2",
            params![playlist_id, song_id],
        )?;
        renumber(&tx, playlist_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Move one item inside a playlist. `to` is the new zero-based index.
    pub fn move_playlist_item(&self, playlist_id: i64, from: i64, to: i64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT song_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position",
            )?;
            let rows = stmt.query_map(params![playlist_id], |row| row.get(0))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out
        };
        let from_usize = from.max(0) as usize;
        let to_usize = (to.max(0) as usize).min(ids.len().saturating_sub(1));
        if from_usize >= ids.len() || from_usize == to_usize {
            return Ok(());
        }
        let mut ids = ids;
        let moved = ids.remove(from_usize);
        ids.insert(to_usize, moved);
        {
            let mut stmt = tx.prepare(
                "UPDATE playlist_items SET position = ?1 WHERE playlist_id = ?2 AND song_id = ?3",
            )?;
            for (index, song_id) in ids.iter().enumerate() {
                stmt.execute(params![index as i64, playlist_id, song_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ------------------------------------------------------------- favorites

    pub fn set_favorite(&self, song_id: i64, favorite: bool) -> Result<()> {
        if favorite {
            self.conn.execute(
                "INSERT INTO favorites(song_id, added_at) VALUES(?1, ?2)
                 ON CONFLICT(song_id) DO NOTHING",
                params![song_id, now()],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM favorites WHERE song_id = ?1",
                params![song_id],
            )?;
        }
        Ok(())
    }

    pub fn toggle_favorite(&self, song_id: i64) -> Result<bool> {
        let is_favorite: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM favorites WHERE song_id = ?1)",
                params![song_id],
                |row| Ok(row.get::<_, i64>(0)? != 0),
            )?;
        self.set_favorite(song_id, !is_favorite)?;
        Ok(!is_favorite)
    }

    pub fn favorites(&self) -> Result<SongPage> {
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM favorites fav JOIN songs s ON s.id = fav.song_id
             LEFT JOIN favorites f ON f.song_id = s.id
             ORDER BY fav.added_at DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_song)?;
        let mut songs = Vec::new();
        for row in rows {
            songs.push(row?);
        }
        Ok(SongPage {
            total: songs.len() as i64,
            songs,
        })
    }

    // --------------------------------------------------------------- history

    pub fn record_play(&self, song_id: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO history(song_id, played_at) VALUES(?1, ?2)",
            params![song_id, now()],
        )?;
        self.conn.execute(
            "UPDATE songs SET play_count = play_count + 1 WHERE id = ?1",
            params![song_id],
        )?;
        // Keep the history table small.
        self.conn.execute(
            "DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY played_at DESC LIMIT 2000)",
            [],
        )?;
        Ok(())
    }

    /// Distinct songs ordered by their most recent play.
    pub fn recently_played(&self, limit: i64) -> Result<SongPage> {
        let sql = format!(
            "SELECT {SONG_COLUMNS} FROM songs s
             LEFT JOIN favorites f ON f.song_id = s.id
             JOIN (SELECT song_id, MAX(played_at) AS last FROM history GROUP BY song_id) h
                  ON h.song_id = s.id
             ORDER BY h.last DESC LIMIT ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![limit], row_to_song)?;
        let mut songs = Vec::new();
        for row in rows {
            songs.push(row?);
        }
        Ok(SongPage {
            total: songs.len() as i64,
            songs,
        })
    }

    /// Full history with timestamps, newest first.
    pub fn history(&self, limit: i64) -> Result<Vec<(i64, Song)>> {
        let sql = format!(
            "SELECT {SONG_COLUMNS}, h.played_at FROM history h
             JOIN songs s ON s.id = h.song_id
             LEFT JOIN favorites f ON f.song_id = s.id
             ORDER BY h.played_at DESC LIMIT ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![limit], |row| {
            Ok((row.get::<_, i64>(12)?, row_to_song(row)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ----------------------------------------------------------------- queue

    pub fn save_queue(&self, song_ids: &[i64], current_index: Option<usize>) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM queue", [])?;
        {
            let mut stmt = tx.prepare("INSERT INTO queue(position, song_id) VALUES(?1, ?2)")?;
            for (position, song_id) in song_ids.iter().enumerate() {
                stmt.execute(params![position as i64, song_id])?;
            }
        }
        tx.commit()?;
        self.set_setting("queue_index", &current_index.unwrap_or(0).to_string())?;
        Ok(())
    }

    pub fn load_queue(&self) -> Result<(Vec<i64>, usize)> {
        let mut stmt = self
            .conn
            .prepare("SELECT song_id FROM queue ORDER BY position")?;
        let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row?);
        }
        let index = self
            .get_setting("queue_index")?
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        Ok((ids, index))
    }

    pub fn clear_queue(&self) -> Result<()> {
        self.conn.execute("DELETE FROM queue", [])?;
        Ok(())
    }

    // -------------------------------------------------------------- settings

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let value = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Remove the queue and the last playback position.
    pub fn clear_state(&self) -> Result<()> {
        self.conn.execute("DELETE FROM queue", [])?;
        self.conn
            .execute("DELETE FROM settings WHERE key IN ('queue_index', 'last_song', 'last_position_ms')", [])?;
        Ok(())
    }
}

fn renumber(conn: &Connection, playlist_id: i64) -> rusqlite::Result<()> {
    let ids: Vec<i64> = {
        let mut stmt =
            conn.prepare("SELECT song_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position")?;
        let rows = stmt.query_map(params![playlist_id], |row| row.get(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out
    };
    let mut stmt = conn.prepare(
        "UPDATE playlist_items SET position = ?1 WHERE playlist_id = ?2 AND song_id = ?3",
    )?;
    for (index, song_id) in ids.iter().enumerate() {
        stmt.execute(params![index as i64, playlist_id, song_id])?;
    }
    Ok(())
}

/// Escape the LIKE wildcards so a search for `%` does not match everything.
fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch == '%' || ch == '_' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}
