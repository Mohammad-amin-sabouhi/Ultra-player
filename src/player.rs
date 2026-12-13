//! GStreamer playback engine.
//!
//! A single `playbin3` element plays every track. The bus watch runs on the GTK
//! main context, so no GTK call ever blocks on audio work and no extra thread is
//! needed for bus messages. All decoding and output is done by GStreamer.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gstreamer as gst;
use gstreamer::prelude::*;

use crate::config::EQ_BANDS;
use crate::error::{Error, Result};
use crate::library::path_to_uri;
use crate::model::{RepeatMode, Song};

/// Playback state as seen by the user interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Paused,
    Playing,
}

/// Events the engine reports to the user interface.
#[derive(Debug, Clone)]
pub enum PlayerEvent {
    StateChanged(PlaybackState),
    TrackStarted(Song),
    DurationChanged(i64),
    /// A track failed to play. The engine skips it automatically.
    Error(String),
    /// The queue finished and playback stopped.
    QueueEnded,
    /// A seek finished; argument is the new position in milliseconds.
    Seeked(i64),
}

impl PlaybackState {
    pub fn is_playing(self) -> bool {
        matches!(self, Self::Playing)
    }
}

/// Factories used for the audio output, best first.
const SINK_CANDIDATES: &[&str] = &[
    "pipewiresink",
    "pulsesink",
    "alsasink",
    "jackaudiosink",
    "autoaudiosink",
];

/// Equalizer factory provided by gst-plugins-good.
const EQ_FACTORY: &str = "equalizer-10bands";

/// Built-in equalizer presets.
pub const EQ_PRESETS: &[(&str, [f64; EQ_BANDS])] = &[
    ("Flat", [0.0; EQ_BANDS]),
    ("Rock", [5.0, 4.0, 2.0, -1.0, -2.0, 0.0, 2.0, 3.0, 4.0, 4.0]),
    ("Pop", [-1.0, 1.0, 3.0, 4.0, 3.0, 0.0, -1.0, -1.0, 0.0, 1.0]),
    ("Jazz", [3.0, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0]),
    ("Classical", [4.0, 3.0, 2.0, 1.0, -1.0, -1.0, 0.0, 2.0, 3.0, 4.0]),
    ("Bass", [7.0, 6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 5.0, 6.0, 7.0]),
    ("Vocal", [-2.0, -1.0, 0.0, 2.0, 4.0, 4.0, 3.0, 1.0, 0.0, -1.0]),
];

/// Return the preset with that name, if it exists.
pub fn eq_preset(name: &str) -> Option<[f64; EQ_BANDS]> {
    EQ_PRESETS
        .iter()
        .find(|(preset, _)| preset.eq_ignore_ascii_case(name))
        .map(|(_, gains)| *gains)
}

/// True when the system has the equalizer element.
pub fn equalizer_available() -> bool {
    let _ = gst::init();
    gst::ElementFactory::find(EQ_FACTORY).is_some()
}

/// Audio sinks that exist on this system, with a readable label.
pub fn available_sinks() -> Vec<(String, String)> {
    let _ = gst::init();
    let mut out = Vec::new();
    for factory in SINK_CANDIDATES {
        if let Some(feature) = gst::ElementFactory::find(factory) {
            let long = feature
                .metadata("long-name")
                .unwrap_or(factory)
                .to_string();
            out.push(((*factory).to_string(), format!("{factory} — {long}")));
        }
    }
    out
}

/// Playback engine.
pub struct Player {
    playbin: gst::Element,
    bus_guard: RefCell<Option<gst::bus::BusWatchGuard>>,
    on_event: RefCell<Box<dyn Fn(PlayerEvent)>>,
    queue: RefCell<Vec<Song>>,
    index: Cell<Option<usize>>,
    shuffle: Cell<bool>,
    repeat: Cell<RepeatMode>,
    state: Cell<PlaybackState>,
    volume: Cell<f64>,
    muted: Cell<bool>,
    eq: RefCell<Option<gst::Element>>,
    eq_enabled: Cell<bool>,
    eq_gains: Cell<[f64; EQ_BANDS]>,
    sink_factory: RefCell<String>,
    pending_seek_ms: Cell<Option<i64>>,
    autoplay: Cell<bool>,
    error_streak: Cell<usize>,
    shuffle_history: RefCell<Vec<usize>>,
    duration_ms: Cell<i64>,
    rate: Cell<f64>,
    /// Speed the current stream already runs at. A new stream starts at 1.0.
    applied_rate: Cell<f64>,
}

impl Player {
    /// Build the engine. `on_event` is called on the main thread for every change.
    pub fn new(
        volume: f64,
        equalizer_enabled: bool,
        eq_gains: [f64; EQ_BANDS],
        sink_factory: &str,
        on_event: impl Fn(PlayerEvent) + 'static,
    ) -> Result<Rc<Self>> {
        gst::init()?;
        let playbin = gst::ElementFactory::make("playbin3").build()?;
        // Audio only: no video, and volume changes stay in GStreamer.
        playbin.set_property_from_str("flags", "audio+soft-volume");
        // Audio only: never open a window for embedded video streams.
        if let Ok(fakesink) = gst::ElementFactory::make("fakesink").build() {
            fakesink.set_property("sync", false);
            playbin.set_property("video-sink", &fakesink);
        }
        playbin.set_property("volume", volume.clamp(0.0, 1.0));
        apply_sink(&playbin, sink_factory);

        let player = Rc::new_cyclic(|weak: &Weak<Player>| {
            let mut guard = None;
            if let Some(bus) = playbin.bus() {
                let weak = weak.clone();
                guard = bus
                    .add_watch_local(move |_, message| {
                        if let Some(player) = weak.upgrade() {
                            player.handle_message(message);
                        }
                        gst::glib::ControlFlow::Continue
                    })
                    .ok();
            }
            Self {
                playbin,
                bus_guard: RefCell::new(guard),
                on_event: RefCell::new(Box::new(on_event)),
                queue: RefCell::new(Vec::new()),
                index: Cell::new(None),
                shuffle: Cell::new(false),
                repeat: Cell::new(RepeatMode::Off),
                state: Cell::new(PlaybackState::Stopped),
                volume: Cell::new(volume.clamp(0.0, 1.0)),
                muted: Cell::new(false),
                eq: RefCell::new(None),
                eq_enabled: Cell::new(equalizer_enabled),
                eq_gains: Cell::new(eq_gains),
                sink_factory: RefCell::new(sink_factory.to_string()),
                pending_seek_ms: Cell::new(None),
                autoplay: Cell::new(true),
                error_streak: Cell::new(0),
                shuffle_history: RefCell::new(Vec::new()),
                duration_ms: Cell::new(0),
                rate: Cell::new(1.0),
                applied_rate: Cell::new(1.0),
            }
        });
        if player.eq_enabled.get() {
            player.apply_equalizer(true);
        }
        Ok(player)
    }

    fn emit(&self, event: PlayerEvent) {
        let callback = self.on_event.borrow();
        callback(event);
    }

    // ------------------------------------------------------------------ queue

    pub fn set_queue(&self, songs: Vec<Song>) {
        *self.queue.borrow_mut() = songs;
        self.shuffle_history.borrow_mut().clear();
        if self.index.get().is_none() {
            self.index.set(if self.queue.borrow().is_empty() {
                None
            } else {
                Some(0)
            });
        }
    }

    pub fn queue(&self) -> Vec<Song> {
        self.queue.borrow().clone()
    }

    pub fn queue_len(&self) -> usize {
        self.queue.borrow().len()
    }

    pub fn index(&self) -> Option<usize> {
        self.index.get()
    }

    pub fn current(&self) -> Option<Song> {
        let index = self.index.get()?;
        self.queue.borrow().get(index).cloned()
    }

    pub fn state(&self) -> PlaybackState {
        self.state.get()
    }

    pub fn volume(&self) -> f64 {
        self.volume.get()
    }

    pub fn is_muted(&self) -> bool {
        self.muted.get()
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle.get()
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat.get()
    }

    pub fn set_shuffle(&self, shuffle: bool) {
        self.shuffle.set(shuffle);
        if shuffle {
            self.shuffle_history.borrow_mut().clear();
        }
    }

    pub fn set_repeat(&self, repeat: RepeatMode) {
        self.repeat.set(repeat);
    }

    /// Playback speed, 1.0 is normal.
    pub fn rate(&self) -> f64 {
        self.rate.get()
    }

    /// Change the playback speed. The pitch stays the same, because the audio
    /// sink resamples the stream. The value is kept for the next track too.
    pub fn set_rate(&self, rate: f64) {
        let rate = rate.clamp(0.25, 3.0);
        self.rate.set(rate);
        if self.state.get() != PlaybackState::Stopped {
            self.apply_rate();
        }
    }

    /// Send one rate change to the pipeline.
    ///
    /// The seek runs from the current position with the new rate. playbin3 does
    /// not keep playing after a rate-only seek on every format, so the flushing
    /// form is used; the track continues from the same place.
    fn apply_rate(&self) {
        let rate = self.rate.get();
        if (self.applied_rate.get() - rate).abs() < 0.001 {
            return;
        }
        let position = self.position_ms().max(0) as u64;
        if self
            .playbin
            .seek(
                rate,
                gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
                gst::SeekType::Set,
                gst::ClockTime::from_mseconds(position),
                gst::SeekType::None,
                gst::ClockTime::ZERO,
            )
            .is_ok()
        {
            self.applied_rate.set(rate);
        }
    }

    pub fn position_ms(&self) -> i64 {
        self.playbin
            .query_position::<gst::ClockTime>()
            .map(|t| t.mseconds())
            .filter(|ms| *ms != u64::MAX)
            .map(|ms| ms as i64)
            .unwrap_or(0)
    }

    pub fn duration_ms(&self) -> i64 {
        self.playbin
            .query_duration::<gst::ClockTime>()
            .map(|t| t.mseconds())
            .filter(|ms| *ms != u64::MAX)
            .map(|ms| ms as i64)
            .unwrap_or_else(|| self.duration_ms.get())
    }

    pub fn set_volume(&self, volume: f64) {
        let volume = volume.clamp(0.0, 1.0);
        self.volume.set(volume);
        self.playbin.set_property("volume", volume);
        if volume > 0.0 && self.muted.get() {
            self.playbin.set_property("mute", false);
            self.muted.set(false);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.set(muted);
        self.playbin.set_property("mute", muted);
    }

    /// Load the queue entry at `index`.
    ///
    /// `autoplay` false only prerolls the track, so duration and seek work while
    /// the player stays silent.
    pub fn play_index_at(&self, index: usize, autoplay: bool, start_ms: Option<i64>) {
        let song = match self.queue.borrow().get(index).cloned() {
            Some(song) => song,
            None => return,
        };
        if !song.path.exists() {
            self.emit(PlayerEvent::Error(format!(
                "File not found: {}",
                song.path.display()
            )));
            self.skip_after_error();
            return;
        }
        self.index.set(Some(index));
        // A freshly opened stream always runs at 1.0x.
        self.applied_rate.set(1.0);
        self.autoplay.set(autoplay);
        self.pending_seek_ms.set(start_ms.filter(|ms| *ms > 500));
        self.duration_ms.set(0);
        // Go back to READY first. playbin3 does not always replace a stream
        // while it is PLAYING, which left next/previous on the same song.
        let _ = self.playbin.set_state(gst::State::Ready);
        self.playbin.set_property("uri", path_to_uri(&song.path));
        // Paused prerolls the stream; the state change handler starts playback
        // once the pipeline is ready and the pending seek is done.
        if let Err(err) = self.playbin.set_state(gst::State::Paused) {
            self.emit(PlayerEvent::Error(format!("Audio output error: {err}")));
            self.state.set(PlaybackState::Stopped);
            self.emit(PlayerEvent::StateChanged(PlaybackState::Stopped));
            return;
        }
        self.emit(PlayerEvent::TrackStarted(song));
    }

    pub fn play(&self) {
        if self.index.get().is_none() {
            if self.queue.borrow().is_empty() {
                return;
            }
            self.play_index_at(0, true, None);
            return;
        }
        self.autoplay.set(true);
        match self.playbin.set_state(gst::State::Playing) {
            Ok(_) => {}
            Err(err) => self.emit(PlayerEvent::Error(format!("Cannot play: {err}"))),
        }
    }

    pub fn pause(&self) {
        self.autoplay.set(false);
        let _ = self.playbin.set_state(gst::State::Paused);
    }

    pub fn toggle(&self) {
        match self.state.get() {
            PlaybackState::Playing => self.pause(),
            _ => self.play(),
        }
    }

    pub fn stop(&self) {
        self.autoplay.set(false);
        let _ = self.playbin.set_state(gst::State::Null);
        self.state.set(PlaybackState::Stopped);
        self.duration_ms.set(0);
        self.emit(PlayerEvent::StateChanged(PlaybackState::Stopped));
    }

    /// Advance to the next track. `automatic` is true when the previous track ended.
    pub fn next(&self, automatic: bool) {
        let len = self.queue.borrow().len();
        if len == 0 {
            return;
        }
        if automatic && self.repeat.get() == RepeatMode::One {
            let _ = self.playbin.seek_simple(
                gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
                gst::ClockTime::ZERO,
            );
            return;
        }
        let Some(current) = self.index.get() else {
            self.play_index_at(0, true, None);
            return;
        };
        let next_index = self.next_index(current, len, automatic);
        match next_index {
            Some(next) => {
                self.error_streak.set(0);
                self.play_index_at(next, true, None);
            }
            None => {
                self.autoplay.set(false);
                let _ = self.playbin.set_state(gst::State::Null);
                self.state.set(PlaybackState::Stopped);
                self.emit(PlayerEvent::StateChanged(PlaybackState::Stopped));
                self.emit(PlayerEvent::QueueEnded);
            }
        }
    }

    fn next_index(&self, current: usize, len: usize, automatic: bool) -> Option<usize> {
        if self.shuffle.get() && len > 1 {
            let mut history = self.shuffle_history.borrow_mut();
            history.push(current);
            if history.len() > len {
                history.remove(0);
            }
            let mut candidate = pseudo_random(len);
            let mut tries = 0;
            while candidate == current && tries < 8 {
                candidate = pseudo_random(len);
                tries += 1;
            }
            return Some(candidate);
        }
        if current + 1 < len {
            return Some(current + 1);
        }
        if self.repeat.get() == RepeatMode::All || !automatic {
            return Some(0);
        }
        None
    }

    pub fn previous(&self) {
        let len = self.queue.borrow().len();
        if len == 0 {
            return;
        }
        let Some(current) = self.index.get() else {
            self.play_index_at(0, true, None);
            return;
        };
        let previous = if self.shuffle.get() {
            self.shuffle_history
                .borrow_mut()
                .pop()
                .filter(|index| *index < len)
                .unwrap_or_else(|| (current + len - 1) % len)
        } else if current == 0 {
            if self.repeat.get() == RepeatMode::All {
                len - 1
            } else {
                0
            }
        } else {
            current - 1
        };
        self.play_index_at(previous, true, None);
    }

    /// Jump to a position in milliseconds.
    pub fn seek_ms(&self, ms: i64) {
        let duration = self.duration_ms();
        let target = ms.clamp(0, duration.max(1));
        let clock = gst::ClockTime::from_mseconds(target as u64);
        match self
            .playbin
            .seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT, clock)
        {
            Ok(()) => self.emit(PlayerEvent::Seeked(target)),
            Err(err) => self.emit(PlayerEvent::Error(format!("Cannot seek: {err}"))),
        }
    }

    /// Remove the track at `index` from the queue, keeping the current position.
    pub fn remove_from_queue(&self, index: usize) {
        let mut queue = self.queue.borrow_mut();
        if index >= queue.len() {
            return;
        }
        queue.remove(index);
        drop(queue);
        match self.index.get() {
            Some(current) if current > index => self.index.set(Some(current - 1)),
            Some(current) if current == index => {
                if index >= self.queue.borrow().len() {
                    self.index.set(None);
                    self.stop();
                } else {
                    self.play_index_at(index, self.state.get().is_playing(), None);
                }
            }
            _ => {}
        }
    }

    /// Append tracks to the queue.
    pub fn enqueue(&self, songs: Vec<Song>) {
        if songs.is_empty() {
            return;
        }
        self.queue.borrow_mut().extend(songs);
        if self.index.get().is_none() && !self.queue.borrow().is_empty() {
            self.index.set(Some(0));
        }
    }

    // ------------------------------------------------------------- equalizer

    pub fn equalizer_enabled(&self) -> bool {
        self.eq_enabled.get()
    }

    pub fn set_equalizer_enabled(&self, enabled: bool) {
        if enabled && !equalizer_available() {
            self.emit(PlayerEvent::Error(
                "The equalizer plugin (gst-plugins-good) is not installed".to_string(),
            ));
            return;
        }
        self.eq_enabled.set(enabled);
        self.apply_equalizer(enabled);
    }

    pub fn set_equalizer_gains(&self, gains: [f64; EQ_BANDS]) {
        self.eq_gains.set(gains);
        if let Some(eq) = self.eq.borrow().as_ref() {
            for (band, gain) in gains.iter().enumerate() {
                eq.set_property(&format!("band{band}"), *gain);
            }
        }
    }

    fn apply_equalizer(&self, enabled: bool) {
        if !enabled {
            self.playbin.set_property("audio-filter", None::<gst::Element>);
            *self.eq.borrow_mut() = None;
            return;
        }
        if !equalizer_available() {
            return;
        }
        if self.eq.borrow().is_none() {
            let eq = match gst::ElementFactory::make(EQ_FACTORY).build() {
                Ok(eq) => eq,
                Err(err) => {
                    self.emit(PlayerEvent::Error(format!(
                        "Cannot create the equalizer: {err}"
                    )));
                    return;
                }
            };
            for (band, gain) in self.eq_gains.get().iter().enumerate() {
                eq.set_property(&format!("band{band}"), *gain);
            }
            eq.set_property("preamp", 0.0f64);
            self.playbin.set_property("audio-filter", &eq);
            *self.eq.borrow_mut() = Some(eq);
        }
    }

    // ------------------------------------------------------------- audio sink

    pub fn audio_sink(&self) -> String {
        self.sink_factory.borrow().clone()
    }

    pub fn set_audio_sink(&self, factory: &str) -> Result<()> {
        self.playbin.set_property("audio-sink", None::<gst::Element>);
        apply_sink(&self.playbin, factory);
        *self.sink_factory.borrow_mut() = factory.to_string();
        Ok(())
    }

    // ------------------------------------------------------------ bus events

    fn handle_message(&self, message: &gst::Message) {
        use gst::MessageView;
        match message.view() {
            MessageView::Eos(_) => {
                self.next(true);
            }
            MessageView::Error(error) => {
                let text = error.error().to_string();
                let debug = error.debug().map(|d| d.to_string()).unwrap_or_default();
                let details = if debug.is_empty() {
                    text.clone()
                } else {
                    format!("{text} ({debug})")
                };
                let friendly = if text.contains("Could not decode") || text.contains("not-linked")
                {
                    "Missing codec or unsupported file".to_string()
                } else {
                    details
                };
                self.emit(PlayerEvent::Error(friendly));
                self.skip_after_error();
            }
            MessageView::Warning(warning) => {
                eprintln!("GStreamer warning: {}", warning.error());
            }
            MessageView::DurationChanged(_) => {
                let duration = self.duration_ms();
                self.duration_ms.set(duration);
                self.emit(PlayerEvent::DurationChanged(duration));
            }
            MessageView::StateChanged(changed) => {
                if message
                    .src()
                    .map(|src| src == self.playbin.upcast_ref::<gst::Object>())
                    .unwrap_or(false)
                {
                    self.on_state_changed(changed.current(), changed.pending());
                }
            }
            _ => {}
        }
    }

    fn on_state_changed(&self, current: gst::State, pending: gst::State) {
        if pending != gst::State::VoidPending {
            return;
        }
        match current {
            gst::State::Paused => {
                if let Some(seek_ms) = self.pending_seek_ms.take() {
                    let _ = self.playbin.seek_simple(
                        gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
                        gst::ClockTime::from_mseconds(seek_ms.max(0) as u64),
                    );
                }
                let duration = self.duration_ms();
                self.duration_ms.set(duration);
                if self.autoplay.get() {
                    let _ = self.playbin.set_state(gst::State::Playing);
                } else {
                    self.set_state(PlaybackState::Paused);
                }
            }
            gst::State::Playing => {
                self.error_streak.set(0);
                // A new stream always starts at 1.0x; put the user's speed back.
                self.apply_rate();
                self.set_state(PlaybackState::Playing);
            }
            gst::State::Null => {
                self.set_state(PlaybackState::Stopped);
            }
            _ => {}
        }
    }

    fn set_state(&self, state: PlaybackState) {
        if self.state.get() != state {
            self.state.set(state);
            self.emit(PlayerEvent::StateChanged(state));
        }
    }

    /// Skip a track that cannot be played, without looping forever.
    fn skip_after_error(&self) {
        let len = self.queue.borrow().len();
        let streak = self.error_streak.get() + 1;
        self.error_streak.set(streak);
        if len == 0 || streak >= len {
            self.error_streak.set(0);
            self.autoplay.set(false);
            let _ = self.playbin.set_state(gst::State::Null);
            self.set_state(PlaybackState::Stopped);
            self.emit(PlayerEvent::QueueEnded);
            return;
        }
        self.next(true);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.playbin.set_state(gst::State::Null);
        if let Some(guard) = self.bus_guard.borrow_mut().take() {
            drop(guard);
        }
    }
}

fn apply_sink(playbin: &gst::Element, factory: &str) {
    if factory.is_empty() {
        return;
    }
    if let Ok(sink) = gst::ElementFactory::make(factory).build() {
        playbin.set_property("audio-sink", &sink);
    }
}

/// Cheap pseudo random number without pulling in a dependency.
fn pseudo_random(modulus: usize) -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    (nanos ^ (nanos >> 7)).wrapping_mul(2654435761) % modulus.max(1)
}

/// Playback speeds offered by the menu, the tray and the shortcuts.
pub const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// Short text for a speed, for example `1.25×`.
pub fn speed_label(rate: f64) -> String {
    if (rate - 1.0).abs() < 0.001 {
        "1×".to_string()
    } else if (rate.fract() * 100.0).round() as i64 % 10 == 0 {
        format!("{rate:.1}×")
    } else {
        format!("{rate:.2}×")
    }
}

/// Format milliseconds as `m:ss` or `h:mm:ss`.
pub fn format_time(ms: i64) -> String {
    if ms < 0 {
        return "--:--".to_string();
    }
    let total_seconds = ms / 1000;
    let seconds = total_seconds % 60;
    let minutes = (total_seconds / 60) % 60;
    let hours = total_seconds / 3600;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Return an error when GStreamer cannot be used at all.
pub fn check_engine() -> Result<()> {
    gst::init()?;
    if gst::ElementFactory::find("playbin3").is_none() {
        return Err(Error::Audio(
            "GStreamer plugin playbin3 is missing. Install gstreamer1.0-plugins-base.".to_string(),
        ));
    }
    Ok(())
}
