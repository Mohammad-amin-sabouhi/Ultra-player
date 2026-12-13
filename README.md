# Ultra Player

A small, fast music player for Ubuntu. It is a native GTK4 application written
in Rust, with GStreamer for playback, Lofty for tags and SQLite for the library.
It has no web view, no JavaScript and no runtime theme engine.

![icon](data/icons/hicolor/scalable/apps/io.github.ultraplayer.UltraPlayer.svg)

## Features

- **Playback:** play, pause, stop, previous, next, seek, volume, mute,
  shuffle, repeat off/all/one, queue, automatic advance.
- **Speed:** 0.5× to 2× from the speed button in the player bar, from the menu
  of the top bar icon, or with `Ctrl+Up` and `Ctrl+Down`. The pitch stays the
  same, the speed is kept for the next track, and MPRIS reports it as `Rate`.
- **Top bar icon:** while the player runs, an icon sits in the panel. A click
  opens a small menu with the current track, play/pause, stop, previous, next,
  the speed, *Show window* and *Quit*. The labels are refreshed each time the
  menu opens, so they always match the player. The icon is drawn by the
  application, so it looks right before the package is installed.
- **Library:** add and remove music folders, recursive scan, incremental
  rescan, MP3/FLAC/WAV/OGG/OPUS/AAC/M4A, tag reading, embedded and sidecar
  artwork, search, sorting, "Recently added". `~/Music` is used on the first
  start, and every start runs a quick incremental scan, so new files appear
  without a click.
- **Open with:** double-clicking a song in the file manager, or running
  `ultra-player song.mp3`, plays it in the running window and adds its folder
  to the library.
- **Sorting:** title, artist, album, release year, date added and duration,
  from the sort button in the list header. The order applies to every list:
  library, favorites, recently added, recently played, artist, album and
  playlist pages. The button tooltip shows the order in use.
- **Views:** songs, artists, albums, playlists, favorites, history, queue.
- **Playlists:** create, rename, delete, add, remove, reorder.
- **Favorites and history:** a heart in the player bar and a right-click
  entry add or remove a favorite. Stored in the database and kept between
  sessions.
- **One message at a time:** status messages (scan result, favorites, sort
  order) appear as a single toast at the bottom of the window and replace each
  other. There are no per-track desktop notifications, so a long scan cannot
  fill the screen with bubbles.
- **Artwork:** every row shows the cover of that file: its embedded picture
  first, then the `cover.jpg`/`folder.png` next to it. Cached covers are named
  after the picture bytes, so two songs never show each other's art.
- **Equalizer:** 10 bands, ±12 dB, six presets, saved per user. If the
  `equalizer-10bands` GStreamer element is missing, the panel says so and the
  player still works.
- **MPRIS:** media keys, desktop integration and `playerctl` work. See
  `org.mpris.MediaPlayer2.ultraplayer` on the session bus.
- **Saved state:** window size, theme, volume, sort order, queue and current
  position.
- **Themes:** dark by default, light in Settings. Both use one palette
  (forest `#05241F`, emerald `#0B5345`, champagne `#DFB15B`, icy mint
  `#F4F8F5`). Sidebar, player bar, rows and popovers are translucent with a
  thin border and a soft shadow, so panels look like glass.
- **Playback effect:** four rounded equalizer bars next to the playing cover
  move while a track plays and rest when it is paused. The playing row carries
  a thin progress line, so the place in the song is visible in the list too.
- **Player bar:** two lines. The cover and the controls sit on the first one,
  the thin progress bar and the volume on the second one. A long title can no
  longer squeeze the progress bar into a small circle.

Your music files are only read. The player never changes or deletes them.

## Requirements

- Ubuntu 24.04 or newer (tested on Ubuntu 26.04, GTK 4.22, GStreamer 1.28)
- Rust 1.85 or newer
- Development packages for building:

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libgstreamer1.0-dev \
    libgstreamer-plugins-base1.0-dev
```

Runtime packages (installed automatically by the `.deb`):

```sh
sudo apt install libgtk-4-1 libgstreamer1.0-0 libgstreamer-plugins-base1.0-0 \
    gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
    gstreamer1.0-plugins-ugly gstreamer1.0-libav gstreamer1.0-pulseaudio
```

## Build and run

```sh
cargo build --release
./target/release/ultra-player
```

`ultra-player --help` and `--version` print the command line help and the
version.

## Install

Debian package (recommended):

```sh
./packaging/build-deb.sh
sudo apt install ./release/ultra-player_1.1.0_amd64.deb
```

The package installs `/usr/bin/ultra-player`, the desktop entry, the icon and
the AppStream metadata. Remove it with `sudo apt remove ultra-player`.

AppImage: `./packaging/build-appimage.sh` builds one when `appimagetool` is in
`PATH`. This image is **not tested** in this release (see "Test report").

## Use

1. Open **Settings** (menu or `Ctrl+,`) and add a music folder.
2. The first scan starts automatically. Later scans only read new or changed
   files.
3. Double-click a song to play it. Right-click for queue, playlist and favorite
   actions.
4. Add a folder by drag and drop is not supported; use Settings.

Keyboard shortcuts:

| Key | Action |
| --- | --- |
| `Space` | Play or pause |
| `Ctrl+Right` | Next song |
| `Ctrl+Left` | Previous song |
| `Ctrl+Up` | Faster: next speed |
| `Ctrl+Down` | Slower: previous speed |
| `Ctrl+F` | Search |
| `Ctrl+R` | Rescan the library |
| `Ctrl+,` | Settings |

## Data locations

| Data | Path |
| --- | --- |
| Settings | `~/.config/ultra-player/config.json` |
| Library | `~/.local/share/ultra-player/library.db` |
| Artwork cache | `~/.cache/ultra-player/artwork` |

The paths follow the XDG base directory specification. The settings file is
written atomically: a crash never leaves a half-written file. The artwork
cache can be cleared from Settings.

## Architecture

```
src/main.rs      start-up, command line, error messages
src/config.rs    settings and paths
src/db.rs        SQLite schema, migrations, all queries
src/library.rs   folder walk, tag reading, incremental scan, artwork cache
src/player.rs    playbin3 engine, queue, shuffle, repeat, equalizer
src/mpris.rs     MPRIS interfaces over GDBus
src/tray.rs      top bar icon and its menu (StatusNotifierItem)
src/ui/          window, views, song list, settings, dialogs
```

Rules the code follows:

- The GTK main thread never blocks. Folder scans run on a worker thread with
  their own database connection; results come back over a channel.
- The audio engine never calls GTK. It sends events over a channel.
- Song lists are virtualised and loaded in pages of 250 rows.
- A broken or unreadable file is kept in the library under its file name and is
  skipped by playback with a message. It never stops a scan and never crashes
  the player.
- The database has a schema version in `PRAGMA user_version`; future versions
  can migrate old libraries.

## Performance

Measured on the build machine (Ubuntu 26.04, Intel Haswell, no GPU driver
acceleration, 13th Gen i7 host) with an empty library and the release binary:

| Measurement | Result |
| --- | --- |
| Release binary | 2.4 MB (stripped) |
| Start to visible window, warm cache | 278 ms, 637 ms, 724 ms (3 runs) |
| Start to visible window, cold cache | 1.87 s |
| Idle CPU, 5 s window | 0.00 % |
| Open file descriptors | 17–19 |
| Threads | 13–14 |
| Idle memory, GTK GL renderer (llvmpipe) | 217 MB |
| Idle memory, GTK cairo renderer | 120 MB |

How to reproduce:

```sh
./scripts/measure.sh
```

Memory context: a bare GTK4 window with one label measures 131 MB with the GL
renderer and 106 MB with the cairo renderer on the same machine. Most of the
memory is the GTK4 stack, the software OpenGL driver (`libLLVM`, 47 MB) and
Mesa, not the player: the player adds about 14 MB over the bare window.

The initial target of less than 40 MB idle cannot be met with GTK4 on this
system; the toolkit alone uses more than 100 MB here. The player does keep its
own share small, uses no extra threads while idle and does no work while
paused.

## Test report

`cargo test` runs 34 tests. All pass.

| Suite | Tests | What is covered |
| --- | --- | --- |
| `tests/db_tests.rs` | 13 | unique folders, cascade delete, upsert, search with `%`, paging, sorting, sorting of album and favorite pages, artist/album groups, playlist add/reorder/remove/rename/delete, favorites, history, queue round trip, missing files, database reopen |
| `tests/library_tests.rs` | 8 | extension filter, URI escaping, WAV duration and size, broken file error, incremental scan (new/changed/deleted), broken file skipped, cancel, one cache name per picture |
| `tests/config_tests.rs` | 6 | defaults, save/load round trip, missing file, broken file backup, value repair, XDG paths |
| `tests/player_tests.rs` | 4 | real GStreamer playback through `fakesink`: Playing state, position advance, duration, pause, seek, stop, next/previous, missing file error, equalizer presets |
| `src/tray.rs` | 2 | the drawn icon has the right size, a transparent corner and an opaque centre |
| `tests/ui_tests.rs` | 1 | builds the window, switches every view, opens the settings window, adds a folder, a playlist and a song, reloads, runs the real `win.sort` action and checks that the rows change order, opens and closes the status toast (skipped when no display is available) |

Manual checks done on the build machine:

- The application starts, shows the window and stays at 0 % CPU when idle.
- The window, all eight views and the settings window build in the UI test.
- A folder with two WAV files is scanned on start: 2 songs, 3000 ms each.
- MPRIS: `busctl --user introspect org.mpris.MediaPlayer2.ultraplayer
  /org/mpris/MediaPlayer2` lists both interfaces; `Play` starts playback and
  `Position` advances; `Metadata` reports the file name, URL, length and an
  object-path track id.
- Speed: MPRIS `Rate` was set to 2.0 on a running track. `PlaybackStatus`
  stayed `Playing` and `Position` moved 3834 ms in 2 s, against 1998 ms in 2 s
  at 1.0×.
- Top bar icon: `org.kde.StatusNotifierWatcher` lists the item, its title and
  tooltip show the current song, and its menu has the track, play/pause, stop,
  previous, next, the speed submenu, *Show window* and *Quit*. Sending a click
  to that menu paused and resumed playback, and the speed radio moved to 1.5×.
  The panel itself was not viewed on screen.
- The `.deb` was built with `packaging/build-deb.sh`, checked with
  `dpkg-deb --info` and `dpkg-deb --contents`, unpacked into a temporary folder
  and run from there: `--version` prints the version and the window opens.
  The package was not installed system-wide.
- The AppImage was **not** built or tested: `appimagetool` is not installed on
  the build machine.

## Known limits

- The AppImage script exists but its output is untested.
- The top bar icon needs a StatusNotifier host: the appindicator extension on
  GNOME, or the panel of KDE, XFCE or Cinnamon. Without one the player still
  works and only the icon is missing.
- The menu labels of the top bar icon are read when the menu opens. A click
  changes the song at once; the label inside the still open menu catches up on
  the next open.
- There is no drag-and-drop of folders.
- Cover art is cached on disk, not inside the database. The cache is rebuilt
  once when the cache layout changes; the music files are never touched.
- The equalizer needs `gstreamer1.0-plugins-good`; the panel stays usable when
  it is missing.

## License

MIT. See [LICENSE](LICENSE).
