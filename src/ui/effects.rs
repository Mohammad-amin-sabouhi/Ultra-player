//! Small playback effects.
//!
//! The equalizer is a plain `GtkDrawingArea`: four rounded bars that move with
//! a sine wave while a track plays and rest while it is paused. It uses one
//! timer that stops itself, so it cannot keep the window alive.

use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{cairo, glib};

/// Animated level meter shown next to the playing cover.
pub struct Equalizer {
    pub widget: gtk::DrawingArea,
    state: Rc<State>,
}

struct State {
    playing: Cell<bool>,
    phase: Cell<f64>,
    color: Cell<(f64, f64, f64)>,
    timer: RefCell<Option<glib::SourceId>>,
}

impl Equalizer {
    pub fn new(width: i32, height: i32) -> Self {
        let area = gtk::DrawingArea::new();
        area.set_content_width(width);
        area.set_content_height(height);
        area.set_valign(gtk::Align::Center);
        area.set_can_target(false);
        area.add_css_class("equalizer");

        let state = Rc::new(State {
            playing: Cell::new(false),
            phase: Cell::new(0.0),
            color: Cell::new((223.0 / 255.0, 177.0 / 255.0, 91.0 / 255.0)),
            timer: RefCell::new(None),
        });

        {
            let state = Rc::clone(&state);
            area.set_draw_func(move |_, cr, w, h| draw(cr, w, h, &state));
        }

        Self {
            widget: area,
            state,
        }
    }

    /// Bars take the champagne tone on the dark theme and the emerald tone on
    /// the light theme, so they always stay visible.
    pub fn set_light(&self, light: bool) {
        let rgb = if light {
            (11.0 / 255.0, 83.0 / 255.0, 69.0 / 255.0)
        } else {
            (223.0 / 255.0, 177.0 / 255.0, 91.0 / 255.0)
        };
        self.state.color.set(rgb);
        self.widget.queue_draw();
    }

    pub fn set_playing(&self, playing: bool) {
        if self.state.playing.get() == playing {
            return;
        }
        self.state.playing.set(playing);
        if playing {
            self.start();
        } else {
            self.stop();
            self.state.phase.set(0.0);
            self.widget.queue_draw();
        }
    }

    fn start(&self) {
        if self.state.timer.borrow().is_some() {
            return;
        }
        let state = Rc::clone(&self.state);
        let weak = self.widget.downgrade();
        let id = glib::timeout_add_local(Duration::from_millis(70), move || {
            if !state.playing.get() {
                *state.timer.borrow_mut() = None;
                return glib::ControlFlow::Break;
            }
            let Some(area) = weak.upgrade() else {
                *state.timer.borrow_mut() = None;
                return glib::ControlFlow::Break;
            };
            state.phase.set(state.phase.get() + 0.34);
            area.queue_draw();
            glib::ControlFlow::Continue
        });
        *self.state.timer.borrow_mut() = Some(id);
    }

    fn stop(&self) {
        if let Some(id) = self.state.timer.borrow_mut().take() {
            id.remove();
        }
    }
}

fn draw(cr: &cairo::Context, width: i32, height: i32, state: &State) {
    let (r, g, b) = state.color.get();
    let bars = 4usize;
    let w = width as f64;
    let h = height as f64;
    let gap = 3.0;
    let bar_width = ((w - gap * (bars as f64 - 1.0)) / bars as f64).max(2.0);
    let phase = state.phase.get();
    let playing = state.playing.get();

    for index in 0..bars {
        let wobble = (phase + index as f64 * 1.7).sin() * 0.5 + 0.5;
        let level = if playing {
            0.2 + 0.8 * wobble
        } else {
            0.12 + 0.05 * index as f64
        };
        let bar_height = (h * level).max(3.0);
        let x = index as f64 * (bar_width + gap);
        let y = h - bar_height;
        let alpha = if playing { 0.55 + 0.45 * wobble } else { 0.4 };
        cr.set_source_rgba(r, g, b, alpha);
        rounded_rect(cr, x, y, bar_width, bar_height);
        let _ = cr.fill();
    }
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    let radius = (w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - radius, y + radius, radius, -PI / 2.0, 0.0);
    cr.arc(x + w - radius, y + h - radius, radius, 0.0, PI / 2.0);
    cr.arc(x + radius, y + h - radius, radius, PI / 2.0, PI);
    cr.arc(x + radius, y + radius, radius, PI, 3.0 * PI / 2.0);
    cr.close_path();
}
