//! MPRIS media controls over D-Bus.
//!
//! The interfaces are exported on the session bus with `GDBus` from Gio, so the
//! desktop, the media keys and applets can control playback. Property reads and
//! method calls come back on the GTK main loop; the handlers only send
//! [`MprisCommand`] values to the user interface or read a small snapshot.

use std::sync::{Arc, Mutex};

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::model::Song;

const BUS_NAME: &str = "org.mpris.MediaPlayer2.ultraplayer";
const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
const ROOT_INTERFACE: &str = "org.mpris.MediaPlayer2";
const PLAYER_INTERFACE: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";

const XML: &str = r#"
<node>
  <interface name="org.mpris.MediaPlayer2">
    <method name="Raise"/>
    <method name="Quit"/>
    <property name="CanQuit" type="b" access="read"/>
    <property name="CanRaise" type="b" access="read"/>
    <property name="HasTrackList" type="b" access="read"/>
    <property name="Identity" type="s" access="read"/>
    <property name="DesktopEntry" type="s" access="read"/>
    <property name="SupportedUriSchemes" type="as" access="read"/>
    <property name="SupportedMimeTypes" type="as" access="read"/>
  </interface>
  <interface name="org.mpris.MediaPlayer2.Player">
    <method name="Next"/>
    <method name="Previous"/>
    <method name="Pause"/>
    <method name="PlayPause"/>
    <method name="Stop"/>
    <method name="Play"/>
    <method name="Seek">
      <arg direction="in" name="Offset" type="x"/>
    </method>
    <method name="SetPosition">
      <arg direction="in" name="TrackId" type="o"/>
      <arg direction="in" name="Position" type="x"/>
    </method>
    <method name="OpenUri">
      <arg direction="in" name="Uri" type="s"/>
    </method>
    <signal name="Seeked">
      <arg name="Position" type="x"/>
    </signal>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="LoopStatus" type="s" access="readwrite"/>
    <property name="Rate" type="d" access="readwrite"/>
    <property name="Shuffle" type="b" access="readwrite"/>
    <property name="Metadata" type="a{sv}" access="read"/>
    <property name="Volume" type="d" access="readwrite"/>
    <property name="Position" type="x" access="read"/>
    <property name="MinimumRate" type="d" access="read"/>
    <property name="MaximumRate" type="d" access="read"/>
    <property name="CanGoNext" type="b" access="read"/>
    <property name="CanGoPrevious" type="b" access="read"/>
    <property name="CanPlay" type="b" access="read"/>
    <property name="CanPause" type="b" access="read"/>
    <property name="CanSeek" type="b" access="read"/>
    <property name="CanControl" type="b" access="read"/>
  </interface>
</node>
"#;

/// Commands the player sends from D-Bus to the GTK thread.
#[derive(Debug, Clone)]
pub enum MprisCommand {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Relative seek in microseconds.
    Seek(i64),
    /// Absolute position in microseconds.
    SetPosition(i64),
    SetVolume(f64),
    /// Playback speed, 1.0 is normal.
    SetRate(f64),
    SetShuffle(bool),
    /// "None", "Track" or "Playlist".
    SetLoop(String),
    Raise,
    Quit,
}

/// Snapshot of the playback state that MPRIS reports.
#[derive(Debug, Clone)]
pub struct MprisState {
    pub playing: bool,
    pub shuffled: bool,
    pub loop_status: &'static str,
    pub volume: f64,
    pub rate: f64,
    pub position_us: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub length_us: i64,
    pub track_path: String,
    pub art_url: String,
    pub url: String,
}

impl Default for MprisState {
    fn default() -> Self {
        Self {
            playing: false,
            shuffled: false,
            loop_status: "None",
            volume: 1.0,
            rate: 1.0,
            position_us: 0,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            length_us: 0,
            track_path: "/org/ultraplayer/track/none".to_string(),
            art_url: String::new(),
            url: String::new(),
        }
    }
}

/// Handle used by the user interface to publish state.
pub struct MprisHandle {
    connection: gio::DBusConnection,
    state: Arc<Mutex<MprisState>>,
    registrations: Vec<gio::RegistrationId>,
}

impl MprisHandle {
    /// Connect to the session bus and export the MPRIS interfaces.
    ///
    /// Returns `None` when there is no session bus; MPRIS is optional.
    pub fn start(commands: async_channel::Sender<MprisCommand>) -> Option<Self> {
        let connection = match gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>)
        {
            Ok(connection) => connection,
            Err(err) => {
                eprintln!("MPRIS disabled: {err}");
                return None;
            }
        };
        let node = match gio::DBusNodeInfo::for_xml(XML) {
            Ok(node) => node,
            Err(err) => {
                eprintln!("MPRIS disabled: bad interface XML: {err}");
                return None;
            }
        };
        if let Err(err) = request_name(&connection) {
            eprintln!("MPRIS disabled: {err}");
            return None;
        }

        let state = Arc::new(Mutex::new(MprisState::default()));
        let mut registrations = Vec::new();

        // org.mpris.MediaPlayer2
        if let Some(info) = node.lookup_interface(ROOT_INTERFACE) {
            let commands = commands.clone();
            let registration = connection
                .register_object(OBJECT_PATH, &info)
                .method_call(move |_, _, _, _, method, _, invocation| {
                    match method {
                        "Raise" => {
                            let _ = commands.send_blocking(MprisCommand::Raise);
                        }
                        "Quit" => {
                            let _ = commands.send_blocking(MprisCommand::Quit);
                        }
                        _ => {}
                    }
                    invocation.return_value(None);
                })
                .property(|_, _, _, _, property| match property {
                    "Identity" => "Ultra Player".to_variant(),
                    "DesktopEntry" => "io.github.ultraplayer.UltraPlayer".to_variant(),
                    "CanQuit" | "CanRaise" | "CanControl" => true.to_variant(),
                    "HasTrackList" => false.to_variant(),
                    "SupportedUriSchemes" => vec!["file".to_string()].to_variant(),
                    "SupportedMimeTypes" => vec![
                        "audio/mpeg".to_string(),
                        "audio/flac".to_string(),
                        "audio/x-flac".to_string(),
                        "audio/ogg".to_string(),
                        "audio/opus".to_string(),
                        "audio/mp4".to_string(),
                        "audio/x-wav".to_string(),
                    ]
                    .to_variant(),
                    _ => ().to_variant(),
                })
                .build();
            match registration {
                Ok(id) => registrations.push(id),
                Err(err) => eprintln!("MPRIS root interface failed: {err}"),
            }
        }

        // org.mpris.MediaPlayer2.Player
        if let Some(info) = node.lookup_interface(PLAYER_INTERFACE) {
            let get_state = Arc::clone(&state);
            let set_state = Arc::clone(&state);
            let set_commands = commands.clone();
            let registration = connection
                .register_object(OBJECT_PATH, &info)
                .method_call(move |_, _, _, _, method, parameters, invocation| {
                    let command = match method {
                        "Next" => Some(MprisCommand::Next),
                        "Previous" => Some(MprisCommand::Previous),
                        "Pause" => Some(MprisCommand::Pause),
                        "PlayPause" => Some(MprisCommand::PlayPause),
                        "Stop" => Some(MprisCommand::Stop),
                        "Play" => Some(MprisCommand::Play),
                        "Seek" => parameters
                            .get::<(i64,)>()
                            .map(|(offset,)| MprisCommand::Seek(offset)),
                        "SetPosition" => parameters
                            .get::<(String, i64)>()
                            .map(|(_, position)| MprisCommand::SetPosition(position)),
                        "OpenUri" => None,
                        _ => None,
                    };
                    if let Some(command) = command {
                        let _ = commands.send_blocking(command);
                    }
                    invocation.return_value(None);
                })
                .property(move |_, _, _, _, property| {
                    let snapshot = get_state
                        .lock()
                        .map(|state| state.clone())
                        .unwrap_or_default();
                    match property {
                        "PlaybackStatus" => {
                            if snapshot.playing {
                                "Playing"
                            } else if snapshot.position_us > 0 || !snapshot.url.is_empty()
                            {
                                "Paused"
                            } else {
                                "Stopped"
                            }
                            .to_variant()
                        }
                        "LoopStatus" => snapshot.loop_status.to_variant(),
                        "Rate" => snapshot.rate.to_variant(),
                        "MinimumRate" => 0.25f64.to_variant(),
                        "MaximumRate" => 3.0f64.to_variant(),
                        "Shuffle" => snapshot.shuffled.to_variant(),
                        "Volume" => snapshot.volume.to_variant(),
                        "Position" => snapshot.position_us.to_variant(),
                        "CanGoNext" | "CanGoPrevious" | "CanPlay" | "CanPause"
                        | "CanSeek" | "CanControl" => true.to_variant(),
                        "Metadata" => metadata_variant(&snapshot),
                        _ => ().to_variant(),
                    }
                })
                .set_property(move |_, _, _, _, property, value| {
                    let changed = match property {
                        "Volume" => value
                            .get::<f64>()
                            .map(|volume| MprisCommand::SetVolume(volume.clamp(0.0, 1.0))),
                        "Shuffle" => value.get::<bool>().map(MprisCommand::SetShuffle),
                        "LoopStatus" => value.get::<String>().map(MprisCommand::SetLoop),
                        "Rate" => value
                            .get::<f64>()
                            .map(|rate| MprisCommand::SetRate(rate.clamp(0.25, 3.0))),
                        _ => None,
                    };
                    let Some(command) = changed else {
                        return false;
                    };
                    if let Some(mut state) = set_state.lock().ok() {
                        match &command {
                            MprisCommand::SetVolume(volume) => state.volume = *volume,
                            MprisCommand::SetRate(rate) => state.rate = *rate,
                            MprisCommand::SetShuffle(shuffle) => state.shuffled = *shuffle,
                            MprisCommand::SetLoop(mode) => match mode.as_str() {
                                "Track" => state.loop_status = "Track",
                                "Playlist" => state.loop_status = "Playlist",
                                _ => state.loop_status = "None",
                            },
                            _ => {}
                        }
                    }
                    let _ = set_commands.send_blocking(command);
                    true
                })
                .build();
            match registration {
                Ok(id) => registrations.push(id),
                Err(err) => eprintln!("MPRIS player interface failed: {err}"),
            }
        }

        Some(Self {
            connection,
            state,
            registrations,
        })
    }

    /// Replace the current track information and emit `PropertiesChanged`.
    pub fn set_track(&self, song: Option<&Song>, length_us: i64, position_us: i64) {
        let mut changed = false;
        if let Ok(mut state) = self.state.lock() {
            let (title, artist, album, art_url, url, path) = match song {
                Some(song) => (
                    song.display_title().to_string(),
                    song.display_artist().to_string(),
                    song.display_album().to_string(),
                    song.artwork
                        .as_ref()
                        .map(|path| format!("file://{}", path.display()))
                        .unwrap_or_default(),
                    format!("file://{}", song.path.display()),
                    format!("/org/ultraplayer/track/{}", song.id.max(1)),
                ),
                None => Default::default(),
            };
            changed = state.title != title
                || state.artist != artist
                || state.album != album
                || state.length_us != length_us
                || state.url != url;
            state.title = title;
            state.artist = artist;
            state.album = album;
            state.length_us = length_us;
            state.art_url = art_url;
            state.url = url;
            state.track_path = if path.is_empty() {
                "/org/ultraplayer/track/none".to_string()
            } else {
                path
            };
            state.position_us = position_us.max(0);
        }
        if changed {
            self.emit_changed(&["Metadata", "PlaybackStatus"]);
        }
    }

    /// Publish the playback flags and emit the matching changes.
    pub fn set_playback(
        &self,
        playing: bool,
        shuffled: bool,
        loop_status: &'static str,
        position_us: i64,
    ) {
        let mut fields: Vec<&str> = Vec::new();
        if let Ok(mut state) = self.state.lock() {
            if state.playing != playing {
                state.playing = playing;
                fields.push("PlaybackStatus");
            }
            if state.shuffled != shuffled {
                state.shuffled = shuffled;
                fields.push("Shuffle");
            }
            if state.loop_status != loop_status {
                state.loop_status = loop_status;
                fields.push("LoopStatus");
            }
            state.position_us = position_us.max(0);
        }
        if !fields.is_empty() {
            self.emit_changed(&fields);
        }
    }

    /// The position changed by a seek. MPRIS wants a `Seeked` signal.
    pub fn seeked(&self, position_us: i64) {
        if let Ok(mut state) = self.state.lock() {
            state.position_us = position_us.max(0);
        }
        let _ = self.connection.emit_signal(
            None,
            OBJECT_PATH,
            PLAYER_INTERFACE,
            "Seeked",
            Some(&(position_us.max(0),).to_variant()),
        );
    }

    /// Publish the volume and emit a change when it moved.
    pub fn set_volume(&self, volume: f64) {
        let mut changed = false;
        if let Ok(mut state) = self.state.lock() {
            let volume = volume.clamp(0.0, 1.0);
            if (state.volume - volume).abs() > 0.001 {
                state.volume = volume;
                changed = true;
            }
        }
        if changed {
            self.emit_changed(&["Volume"]);
        }
    }

    /// Publish the playback speed and emit a change when it moved.
    pub fn set_rate(&self, rate: f64) {
        let mut changed = false;
        if let Ok(mut state) = self.state.lock() {
            let rate = rate.clamp(0.25, 3.0);
            if (state.rate - rate).abs() > 0.001 {
                state.rate = rate;
                changed = true;
            }
        }
        if changed {
            self.emit_changed(&["Rate"]);
        }
    }

    fn emit_changed(&self, fields: &[&str]) {
        let dict = glib::VariantDict::new(None);
        {
            let Ok(state) = self.state.lock() else {
                return;
            };
            for field in fields {
                match *field {
                    "PlaybackStatus" => {
                        let status = if state.playing {
                            "Playing"
                        } else if state.position_us > 0 || !state.url.is_empty() {
                            "Paused"
                        } else {
                            "Stopped"
                        };
                        dict.insert_value("PlaybackStatus", &status.to_variant());
                    }
                    "LoopStatus" => {
                        dict.insert_value("LoopStatus", &state.loop_status.to_variant());
                    }
                    "Shuffle" => {
                        dict.insert_value("Shuffle", &state.shuffled.to_variant());
                    }
                    "Volume" => {
                        dict.insert_value("Volume", &state.volume.to_variant());
                    }
                    "Rate" => {
                        dict.insert_value("Rate", &state.rate.to_variant());
                    }
                    "Metadata" => {
                        dict.insert_value("Metadata", &metadata_variant(&state));
                    }
                    _ => {}
                }
            }
        }
        let changed = dict.end();
        let invalidated: Vec<String> = Vec::new();
        let parameters = (PLAYER_INTERFACE, changed, invalidated).to_variant();
        let _ = self.connection.emit_signal(
            None,
            OBJECT_PATH,
            PROPERTIES_INTERFACE,
            "PropertiesChanged",
            Some(&parameters),
        );
    }
}

impl Drop for MprisHandle {
    fn drop(&mut self) {
        for id in self.registrations.drain(..) {
            let _ = self.connection.unregister_object(id);
        }
    }
}

fn metadata_variant(state: &MprisState) -> glib::Variant {
    let metadata = glib::VariantDict::new(None);
    let track_id = match glib::variant::ObjectPath::try_from(state.track_path.clone()) {
        Ok(path) => path.to_variant(),
        Err(_) => glib::variant::ObjectPath::try_from("/org/ultraplayer/track/none")
            .expect("valid object path")
            .to_variant(),
    };
    metadata.insert_value("mpris:trackid", &track_id);
    metadata.insert_value("mpris:length", &state.length_us.to_variant());
    metadata.insert_value("xesam:title", &state.title.to_variant());
    let artists = vec![state.artist.clone()];
    metadata.insert_value("xesam:artist", &artists.to_variant());
    metadata.insert_value("xesam:album", &state.album.to_variant());
    if !state.url.is_empty() {
        metadata.insert_value("xesam:url", &state.url.to_variant());
    }
    if !state.art_url.is_empty() {
        metadata.insert_value("mpris:artUrl", &state.art_url.to_variant());
    }
    metadata.end()
}

fn request_name(connection: &gio::DBusConnection) -> Result<(), glib::Error> {
    // ALLOW_REPLACEMENT (1) | REPLACE_EXISTING (2)
    let parameters = (BUS_NAME, 3u32).to_variant();
    connection.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
        Some(&parameters),
        Some(glib::VariantTy::new("(u)").expect("valid type")),
        gio::DBusCallFlags::NONE,
        2_000,
        None::<&gio::Cancellable>,
    )?;
    Ok(())
}
