//! Top bar tray icon.
//!
//! The icon follows the StatusNotifierItem protocol, so the panel of the
//! desktop (XFCE, KDE, GNOME with the appindicator extension) shows it in its
//! top bar. A left click opens a small menu with play/pause, stop, previous,
//! next, the speed and a link back to the window. The menu belongs to the
//! panel, so the panel closes it again when the pointer moves away or the user
//! clicks elsewhere.
//!
//! The icon is drawn here as an ARGB pixmap, so it looks the same before the
//! application is installed, when the icon theme has no matching file yet.

use std::sync::{Arc, Mutex};

use async_channel::Sender;
use ksni::menu::{MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Icon, ToolTip, Tray};

use crate::mpris::MprisCommand;
use crate::player::{speed_label, SPEEDS};

/// What the tray shows, written by the GTK thread and read by the tray thread.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub has_track: bool,
    pub rate: f64,
}

/// The tray item.
///
/// The GTK thread never waits for D-Bus: it only writes this snapshot. The menu
/// and the tooltip read the snapshot when the panel asks for them, so no call
/// from the window can block the main loop.
#[derive(Debug, Clone)]
pub struct PlayerTray {
    pub state: Arc<Mutex<Snapshot>>,
    pub tx: Sender<MprisCommand>,
}

impl PlayerTray {
    pub fn new(tx: Sender<MprisCommand>) -> Self {
        Self {
            state: Arc::new(Mutex::new(Snapshot {
                title: String::new(),
                artist: String::new(),
                playing: false,
                has_track: false,
                rate: 1.0,
            })),
            tx,
        }
    }

    fn snapshot(&self) -> Snapshot {
        self.state
            .lock()
            .map(|state| state.clone())
            .unwrap_or(Snapshot {
                title: String::new(),
                artist: String::new(),
                playing: false,
                has_track: false,
                rate: 1.0,
            })
    }

    pub fn set_track(&self, title: &str, artist: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.title = title.to_string();
            state.artist = artist.to_string();
            state.has_track = true;
        }
    }

    pub fn set_playing(&self, playing: bool) {
        if let Ok(mut state) = self.state.lock() {
            state.playing = playing;
        }
    }

    pub fn set_rate(&self, rate: f64) {
        if let Ok(mut state) = self.state.lock() {
            state.rate = rate;
        }
    }
}

impl Tray for PlayerTray {
    /// A left click opens the menu, the same way as a click on a media icon of
    /// the desktop. The menu has its own entry to show the window.
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "ultra-player".into()
    }

    fn icon_name(&self) -> String {
        "io.github.ultraplayer.UltraPlayer".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![render_icon(22), render_icon(32), render_icon(48)]
    }

    fn title(&self) -> String {
        let snapshot = self.snapshot();
        if snapshot.title.is_empty() {
            "Ultra Player".into()
        } else {
            snapshot.title
        }
    }

    fn tool_tip(&self) -> ToolTip {
        let snapshot = self.snapshot();
        ToolTip {
            title: if snapshot.title.is_empty() {
                "Ultra Player".to_string()
            } else {
                snapshot.title
            },
            description: if snapshot.artist.is_empty() {
                "Ultra Player".to_string()
            } else {
                snapshot.artist
            },
            icon_name: String::new(),
            icon_pixmap: vec![render_icon(32)],
        }
    }

    /// The panel calls this before it shows the menu. Doing nothing tells ksni
    /// to send fresh properties and a fresh menu, so the labels always match
    /// the player at the moment the menu opens.
    fn menu_about_to_show(&mut self) {}

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let snapshot = self.snapshot();
        let play_label = if snapshot.playing { "Pause" } else { "Play" };
        let play_icon = if snapshot.playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        };
        let rate_index = SPEEDS
            .iter()
            .position(|rate| (rate - snapshot.rate).abs() < 0.01)
            .unwrap_or(2);

        vec![
            StandardItem {
                label: if snapshot.title.is_empty() {
                    "Nothing playing".to_string()
                } else {
                    snapshot.title.clone()
                },
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: snapshot.artist.clone(),
                enabled: false,
                visible: !snapshot.artist.is_empty(),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: play_label.into(),
                icon_name: play_icon.into(),
                activate: send(MprisCommand::PlayPause),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Stop".into(),
                icon_name: "media-playback-stop-symbolic".into(),
                enabled: snapshot.has_track,
                activate: send(MprisCommand::Stop),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Previous".into(),
                icon_name: "media-skip-backward-symbolic".into(),
                activate: send(MprisCommand::Previous),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Next".into(),
                icon_name: "media-skip-forward-symbolic".into(),
                activate: send(MprisCommand::Next),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "Speed".into(),
                icon_name: "media-playback-start-symbolic".into(),
                submenu: vec![RadioGroup {
                    selected: rate_index,
                    select: Box::new(|tray: &mut Self, index: usize| {
                        let Some(rate) = SPEEDS.get(index).copied() else {
                            return;
                        };
                        tray.set_rate(rate);
                        let _ = tray.tx.send_blocking(MprisCommand::SetRate(rate));
                    }),
                    options: SPEEDS
                        .iter()
                        .map(|rate| RadioItem {
                            label: speed_label(*rate),
                            ..Default::default()
                        })
                        .collect(),
                }
                .into()],
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Show window".into(),
                icon_name: "window-new-symbolic".into(),
                activate: send(MprisCommand::Raise),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: send(MprisCommand::Quit),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// A menu callback that only sends one command to the GTK main loop, so the
/// menu never blocks on the player.
fn send(command: MprisCommand) -> Box<dyn Fn(&mut PlayerTray) + Send> {
    Box::new(move |tray: &mut PlayerTray| {
        let _ = tray.tx.send_blocking(command.clone());
    })
}

/// A round emerald icon with a champagne play mark, in ARGB32 network byte
/// order. `size` is one of 22, 32 or 48 pixels.
fn render_icon(size: i32) -> Icon {
    let size = size.clamp(8, 128);
    let mut data = vec![0u8; (size * size * 4) as usize];
    let samples = [0.25f64, 0.75];
    for y in 0..size {
        for x in 0..size {
            let mut red = 0.0f64;
            let mut green = 0.0f64;
            let mut blue = 0.0f64;
            let mut covered = 0.0f64;
            for dy in samples {
                for dx in samples {
                    let px = (x as f64 + dx) / size as f64;
                    let py = (y as f64 + dy) / size as f64;
                    if !inside_circle(px, py) {
                        continue;
                    }
                    covered += 1.0;
                    if inside_triangle(px, py) {
                        red += 223.0;
                        green += 177.0;
                        blue += 91.0;
                    } else {
                        red += 11.0;
                        green += 83.0;
                        blue += 69.0;
                    }
                }
            }
            let alpha = covered / 4.0;
            if alpha <= 0.0 {
                continue;
            }
            red /= covered;
            green /= covered;
            blue /= covered;
            let index = ((y * size + x) * 4) as usize;
            data[index] = (alpha * 255.0).round() as u8;
            data[index + 1] = red.round() as u8;
            data[index + 2] = green.round() as u8;
            data[index + 3] = blue.round() as u8;
        }
    }
    Icon {
        width: size,
        height: size,
        data,
    }
}

fn inside_circle(x: f64, y: f64) -> bool {
    let dx = x - 0.5;
    let dy = y - 0.5;
    dx * dx + dy * dy <= 0.46 * 0.46
}

fn inside_triangle(x: f64, y: f64) -> bool {
    // Three edges of the play mark, counter clockwise.
    let ax = 0.40;
    let ay = 0.31;
    let bx = 0.40;
    let by = 0.69;
    let cx = 0.70;
    let cy = 0.50;
    let side = |px: f64, py: f64, qx: f64, qy: f64| (qx - px) * (y - py) - (qy - py) * (x - px);
    let d1 = side(ax, ay, bx, by);
    let d2 = side(bx, by, cx, cy);
    let d3 = side(cx, cy, ax, ay);
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_the_requested_size_and_a_center() {
        let icon = render_icon(32);
        assert_eq!(icon.width, 32);
        assert_eq!(icon.height, 32);
        assert_eq!(icon.data.len(), 32 * 32 * 4);
        // The center of the play mark is opaque, the corner is empty.
        let center = ((16 * 32 + 16) * 4) as usize;
        assert_eq!(icon.data[center], 255);
        assert_eq!(icon.data[0], 0);
    }

    #[test]
    fn play_mark_does_not_change_the_corner() {
        let small = render_icon(22);
        assert_eq!(small.data[0], 0);
        assert!(small.data.iter().step_by(4).any(|alpha| *alpha == 255));
    }
}
