//! Shared data types used by the library, the database and the UI.

use std::path::PathBuf;

/// A single track as stored in the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Song {
    pub id: i64,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub duration_ms: i64,
    pub track_no: Option<u32>,
    pub year: Option<u32>,
    /// Cached artwork file, if the track or its album has a picture.
    pub artwork: Option<PathBuf>,
    pub added_at: i64,
    pub favorite: bool,
}

impl Song {
    /// Text used when the metadata has no title.
    pub fn display_title(&self) -> &str {
        if self.title.is_empty() {
            self.path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown title")
        } else {
            &self.title
        }
    }

    pub fn display_artist(&self) -> &str {
        if self.artist.is_empty() {
            "Unknown artist"
        } else {
            &self.artist
        }
    }

    pub fn display_album(&self) -> &str {
        if self.album.is_empty() {
            "Unknown album"
        } else {
            &self.album
        }
    }
}

/// A track read from a file during a library scan.
#[derive(Debug, Clone, Default)]
pub struct ScannedSong {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub duration_ms: i64,
    pub track_no: Option<u32>,
    pub year: Option<u32>,
    pub size: i64,
    pub mtime: i64,
    pub artwork: Option<String>,
}

/// An artist with the number of tracks in the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistEntry {
    pub name: String,
    pub song_count: i64,
}

/// An album with the number of tracks and a representative artwork path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumEntry {
    pub name: String,
    pub artist: String,
    pub song_count: i64,
    pub artwork: Option<PathBuf>,
}

impl AlbumEntry {
    /// Put the album and the artist in one row label: `album\u{1}artist`.
    pub fn encode(&self) -> String {
        format!("{}\u{1}{}", self.name, self.artist)
    }
}

/// A playlist row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub song_count: i64,
}

/// Query result: a page of songs plus the total number of matches.
#[derive(Debug, Clone, Default)]
pub struct SongPage {
    pub songs: Vec<Song>,
    pub total: i64,
}

/// Sort order of the song list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Title,
    Artist,
    Album,
    ReleaseYear,
    Duration,
    AddedAt,
}

impl SortOrder {
    pub fn from_str(value: &str) -> Self {
        match value {
            "artist" => Self::Artist,
            "album" => Self::Album,
            "duration" => Self::Duration,
            "year" => Self::ReleaseYear,
            "added" => Self::AddedAt,
            _ => Self::Title,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::ReleaseYear => "year",
            Self::Duration => "duration",
            Self::AddedAt => "added",
        }
    }

    /// SQL fragment appended to `ORDER BY`. Values are compile-time constants.
    pub fn order_sql(self) -> &'static str {
        match self {
            Self::Title => "s.title COLLATE NOCASE, s.artist COLLATE NOCASE",
            Self::Artist => "s.artist COLLATE NOCASE, s.album COLLATE NOCASE, s.track_no",
            Self::Album => "s.album COLLATE NOCASE, s.track_no, s.title COLLATE NOCASE",
            Self::ReleaseYear => "s.year IS NULL, s.year DESC, s.album COLLATE NOCASE, s.track_no",
            Self::Duration => "s.duration_ms, s.title COLLATE NOCASE",
            Self::AddedAt => "s.added_at DESC, s.title COLLATE NOCASE",
        }
    }
}

/// Sort `songs` in place, the same way [`SortOrder::order_sql`] sorts in SQL.
///
/// Views that build their song list in Rust (favorites, history, playlists)
/// use this, so the sort menu changes every page, not only the library.
pub fn sort_songs(songs: &mut [Song], sort: SortOrder) {
    let title = |song: &Song| song.title.to_lowercase();
    let artist = |song: &Song| song.artist.to_lowercase();
    let album = |song: &Song| song.album.to_lowercase();
    match sort {
        SortOrder::Title => songs.sort_by(|a, b| title(a).cmp(&title(b)).then(artist(a).cmp(&artist(b)))),
        SortOrder::Artist => songs.sort_by(|a, b| {
            artist(a)
                .cmp(&artist(b))
                .then(album(a).cmp(&album(b)))
                .then(a.track_no.cmp(&b.track_no))
        }),
        SortOrder::Album => songs.sort_by(|a, b| {
            album(a)
                .cmp(&album(b))
                .then(a.track_no.cmp(&b.track_no))
                .then(title(a).cmp(&title(b)))
        }),
        SortOrder::ReleaseYear => songs.sort_by(|a, b| {
            b.year
                .unwrap_or(0)
                .cmp(&a.year.unwrap_or(0))
                .then(album(a).cmp(&album(b)))
                .then(a.track_no.cmp(&b.track_no))
        }),
        SortOrder::Duration => {
            songs.sort_by(|a, b| a.duration_ms.cmp(&b.duration_ms).then(title(a).cmp(&title(b))))
        }
        SortOrder::AddedAt => {
            songs.sort_by(|a, b| b.added_at.cmp(&a.added_at).then(title(a).cmp(&title(b))))
        }
    }
}

/// Repeat mode of the playback queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    pub fn from_str(value: &str) -> Self {
        match value {
            "all" => Self::All,
            "one" => Self::One,
            _ => Self::Off,
        }
    }
}
