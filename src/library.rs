//! Library scanning, metadata extraction and artwork caching.
//!
//! Scanning runs on a worker thread with its own database handle. Progress is
//! reported over a channel so the GTK main thread never blocks.
//! Scanning is incremental: a file is only parsed again when its modification
//! time or size changed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use lofty::prelude::*;
use lofty::probe::Probe;

use crate::db::Database;
use crate::error::{Error, Result};
use crate::model::ScannedSong;

/// Audio file extensions the library accepts.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "wav", "wave", "ogg", "oga", "opus", "m4a", "aac", "m4b", "aiff", "aif", "wv",
    "ape", "mpc",
];

/// Names of sidecar artwork files, checked from top to bottom.
const SIDECAR_ARTWORK: &[&str] = &[
    "cover.jpg",
    "folder.jpg",
    "front.jpg",
    "album.jpg",
    "cover.png",
    "folder.png",
    "front.png",
    "album.png",
];

/// Largest embedded picture that is written to the cache.
const MAX_ARTWORK_BYTES: usize = 4 * 1024 * 1024;

/// How many tracks are written per database transaction.
const BATCH_SIZE: usize = 64;

/// Events sent from the scanner thread to the user interface.
#[derive(Debug)]
pub enum ScanEvent {
    /// Number of files looked at, and number of new or changed tracks.
    Progress { seen: usize, changed: usize },
    Done(ScanSummary),
    Failed(String),
}

/// Result of one full scan.
#[derive(Debug, Default, Clone)]
pub struct ScanSummary {
    pub folders: usize,
    pub files_seen: usize,
    pub changed: usize,
    pub removed: usize,
    pub skipped_errors: usize,
    pub elapsed_ms: u128,
    pub cancelled: bool,
}

impl ScanSummary {
    pub fn message(&self) -> String {
        if self.cancelled {
            return format!(
                "Scan stopped. {} songs updated, {} removed.",
                self.changed, self.removed
            );
        }
        format!(
            "{} new or changed, {} removed, {} skipped",
            self.changed, self.removed, self.skipped_errors
        )
    }
}

/// True when the path looks like a supported audio file.
pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            AUDIO_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Scan every library folder. Blocking: call it from a worker thread.
pub fn scan_library(
    db: &Database,
    artwork_dir: &Path,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(ScanEvent),
) -> Result<ScanSummary> {
    let started = Instant::now();
    let mut summary = ScanSummary::default();
    let folders = db.folders()?;
    summary.folders = folders.len();
    let _ = std::fs::create_dir_all(artwork_dir);
    let mut batch: Vec<ScannedSong> = Vec::with_capacity(BATCH_SIZE);
    let mut last_report = Instant::now();

    for (folder_id, folder_path) in folders {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        db.begin_scan()?;
        let root = PathBuf::from(&folder_path);
        if !root.is_dir() {
            // The folder is gone. Keep the songs but tell the user through the summary.
            summary.skipped_errors += 1;
            continue;
        }
        for path in walk(&root, cancel) {
            if cancel.load(Ordering::Relaxed) {
                summary.cancelled = true;
                break;
            }
            if !is_audio_file(&path) {
                continue;
            }
            summary.files_seen += 1;
            let key = path.to_string_lossy().to_string();
            let meta = match std::fs::metadata(&path) {
                Ok(meta) => meta,
                Err(_) => {
                    summary.skipped_errors += 1;
                    continue;
                }
            };
            let mtime = mtime_seconds(&meta);
            let size = meta.len() as i64;
            if let Ok(Some(stamp)) = db.song_stamp(&key) {
                if stamp.0 == mtime && stamp.1 == size {
                    // Unchanged: only mark the file as still present.
                    db.mark_seen(std::slice::from_ref(&key))?;
                    continue;
                }
            }
            match read_track(&path, artwork_dir) {
                Ok(mut song) => {
                    song.mtime = mtime;
                    song.size = size;
                    batch.push(song);
                }
                Err(_) => {
                    // A broken file is skipped, never fatal. Keep the name so the
                    // user still sees the track and can try to play it.
                    batch.push(fallback_song(&path, mtime, size));
                    summary.skipped_errors += 1;
                }
            }
            if batch.len() >= BATCH_SIZE {
                summary.changed += db.upsert_songs(folder_id, &batch)?;
                batch.clear();
                if last_report.elapsed().as_millis() >= 150 {
                    last_report = Instant::now();
                    report(ScanEvent::Progress {
                        seen: summary.files_seen,
                        changed: summary.changed,
                    });
                }
            }
        }
        if !batch.is_empty() {
            summary.changed += db.upsert_songs(folder_id, &batch)?;
            batch.clear();
        }
        if summary.cancelled {
            break;
        }
        summary.removed += db.remove_missing(folder_id)?;
    }

    summary.elapsed_ms = started.elapsed().as_millis();
    Ok(summary)
}

/// Recursive directory walk without extra dependencies.
///
/// Symbolic links to directories are followed once: the canonical path is
/// remembered to avoid loops.
fn walk(root: &Path, cancel: &AtomicBool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut visited = std::collections::HashSet::new();
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let canonical = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !visited.insert(canonical) {
            continue;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(path),
                Ok(kind) if kind.is_file() => out.push(path),
                Ok(kind) if kind.is_symlink() => {
                    // Follow file and directory links, but keep them out of loops.
                    if let Ok(target) = std::fs::metadata(&path) {
                        if target.is_dir() {
                            stack.push(path);
                        } else if target.is_file() {
                            out.push(path);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn mtime_seconds(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Read tags from one file and cache its artwork.
///
/// Returns an error when the file cannot be parsed at all, so the caller can
/// store a fallback entry.
pub fn read_track(path: &Path, artwork_dir: &Path) -> Result<ScannedSong> {
    let tagged = lofty::read_from_path(path)?;
    let properties = tagged.properties();
    let duration_ms = properties.duration().as_millis() as i64;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

    let meta = std::fs::metadata(path).ok();
    let mut song = ScannedSong {
        path: path.to_string_lossy().to_string(),
        duration_ms,
        size: meta.as_ref().map(|meta| meta.len() as i64).unwrap_or(0),
        mtime: meta.as_ref().map(mtime_seconds).unwrap_or(0),
        ..Default::default()
    };

    if let Some(tag) = tag {
        song.title = tag.title().map(|s| s.to_string()).unwrap_or_default();
        song.artist = tag.artist().map(|s| s.to_string()).unwrap_or_default();
        song.album = tag.album().map(|s| s.to_string()).unwrap_or_default();
        song.genre = tag.genre().map(|s| s.to_string()).unwrap_or_default();
        song.track_no = tag.track();
        song.year = tag
            .get_string(lofty::tag::ItemKey::Year)
            .or_else(|| tag.get_string(lofty::tag::ItemKey::RecordingDate))
            .and_then(|value| value.get(..4).and_then(|year| year.parse::<u32>().ok()));

        if let Some(picture) = pick_picture(tag.pictures()) {
            if picture.data().len() <= MAX_ARTWORK_BYTES {
                let extension = match picture.mime_type().map(|m| m.as_str()) {
                    Some("image/png") => "png",
                    Some("image/webp") => "webp",
                    _ => "jpg",
                };
                // The cache name comes from the picture itself, so two songs
                // never show each other's cover.
                let key = artwork_key(picture.data());
                let target = artwork_dir.join(format!("{key}.{extension}"));
                if !target.exists() && std::fs::write(&target, picture.data()).is_ok() {
                    song.artwork = Some(target.to_string_lossy().to_string());
                } else if target.exists() {
                    song.artwork = Some(target.to_string_lossy().to_string());
                }
            }
        }
    }

    if song.artwork.is_none() {
        if let Some(sidecar) = find_sidecar_artwork(path) {
            song.artwork = Some(sidecar.to_string_lossy().to_string());
        }
    }
    Ok(song)
}

fn pick_picture(pictures: &[lofty::picture::Picture]) -> Option<&lofty::picture::Picture> {
    use lofty::picture::PictureType;
    pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.first())
}

fn find_sidecar_artwork(path: &Path) -> Option<PathBuf> {
    let dir = path.parent()?;
    for name in SIDECAR_ARTWORK {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Read one file for the library, with a fallback entry for a broken file.
pub fn scanned_song(path: &Path, artwork_dir: &Path) -> ScannedSong {
    match read_track(path, artwork_dir) {
        Ok(song) => song,
        Err(_) => {
            let meta = std::fs::metadata(path).ok();
            let mtime = meta.as_ref().map(mtime_seconds).unwrap_or(0);
            let size = meta.as_ref().map(|m| m.len() as i64).unwrap_or(0);
            fallback_song(path, mtime, size)
        }
    }
}

fn fallback_song(path: &Path, mtime: i64, size: i64) -> ScannedSong {
    ScannedSong {
        path: path.to_string_lossy().to_string(),
        title: path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Unknown title")
            .to_string(),
        duration_ms: 0,
        mtime,
        size,
        ..Default::default()
    }
}

/// Stable file name for cached artwork, derived from the picture bytes.
///
/// Keying on the album would show one cover for every track of that album,
/// even when the tracks carry different pictures.
pub fn artwork_key(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in data {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{:016x}-{}", hash, data.len())
}

/// File name shown in error messages.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Unknown file")
        .to_string()
}

/// Convert a local path to a `file://` URI usable by GStreamer.
pub fn path_to_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().as_bytes() {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => out.push(*byte as char),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => out.push(*byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Parse the track number out of a "03/12" style value, used by the tests.
pub fn parse_track_pair(value: &str) -> Option<u32> {
    value.split('/').next()?.trim().parse().ok()
}

/// Remove every cached artwork file. Used by "Cache management" in settings.
pub fn clear_artwork_cache(dir: &Path) -> Result<u64> {
    let mut removed = 0u64;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.path().is_file() && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// Size of the artwork cache in bytes.
pub fn artwork_cache_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Read the whole library from disk and send the events. Used by the UI thread pool.

pub fn run_scan(db_path: PathBuf, artwork_dir: PathBuf, cancel: Arc<AtomicBool>, sender: async_channel::Sender<ScanEvent>) {
    let result = (|| -> Result<ScanSummary> {
        let db = Database::open(&db_path)?;
        scan_library(&db, &artwork_dir, &cancel, &mut |event| {
            let _ = sender.send_blocking(event);
        })
    })();
    let event = match result {
        Ok(summary) => ScanEvent::Done(summary),
        Err(err) => ScanEvent::Failed(err.to_string()),
    };
    let _ = sender.send_blocking(event);
}

/// Helper used by tests and the settings panel: number of supported files in a folder.
pub fn count_audio_files(root: &Path) -> Result<usize> {
    let cancel = AtomicBool::new(false);
    if !root.is_dir() {
        return Err(Error::Other(format!("{} is not a folder", root.display())));
    }
    Ok(walk(root, &cancel).iter().filter(|p| is_audio_file(p)).count())
}

/// Open one file for reading, used to check permission errors early.
pub fn check_readable(path: &Path) -> Result<()> {
    std::fs::File::open(path)?;
    Ok(())
}

/// Ensure the `Probe` type stays reachable for callers that need it.
pub fn probe_file(path: &Path) -> Result<lofty::file::TaggedFile> {
    Ok(Probe::open(path)?.read()?)
}
