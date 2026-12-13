//! Reusable, paged song list.
//!
//! Rows are virtualised by `GtkListView`, and pages of [`PAGE_SIZE`] rows are
//! loaded on demand, so a very large library is never held in memory at once.
//! A right click opens a small action menu.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};

use crate::model::{Song, SongPage};
use crate::player::format_time;

/// Rows loaded per database call.
pub const PAGE_SIZE: i64 = 250;

/// Size of the artwork shown in front of a row, in pixels.
const ROW_ART: i32 = 40;

/// Query that fills a page. `limit < 0` means "every matching row".
pub type Loader = Rc<dyn Fn(i64, i64) -> SongPage>;

/// What the list does with a song when the user asks for it.
#[derive(Clone)]
pub struct SongListHandlers {
    /// Play now: the song, plus every song of the view (the new queue).
    pub on_play: Rc<dyn Fn(Song, Vec<Song>)>,
    pub on_queue: Rc<dyn Fn(Song)>,
    pub on_favorite: Rc<dyn Fn(Song)>,
    pub on_add_to_playlist: Rc<dyn Fn(Song)>,
    /// Extra context menu entry, for example "Remove from playlist".
    pub extra: Option<(String, Rc<dyn Fn(Song)>)>,
}

pub struct SongList {
    pub widget: gtk::Box,
    pub header: gtk::Box,
    pub list_view: gtk::ListView,
    sort_button: gtk::MenuButton,
    store: gio::ListStore,
    loader: RefCell<Option<Loader>>,
    /// Identifies the loader that is currently loaded, to skip reloads.
    key: RefCell<Option<u64>>,
    handlers: SongListHandlers,
    title_label: gtk::Label,
    count_label: gtk::Label,
    stack: gtk::Stack,
    empty_label: gtk::Label,
    total: Cell<i64>,
    loading: Cell<bool>,
    current_id: Cell<Option<i64>>,
    /// Visible row of each song, so the playing highlight can move without a
    /// full reload of the list.
    rows: RefCell<std::collections::HashMap<i64, glib::WeakRef<gtk::Box>>>,
}

impl SongList {
    pub fn new(title: &str, handlers: SongListHandlers) -> Rc<Self> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let list_view = gtk::ListView::builder()
            .model(&selection)
            .single_click_activate(false)
            .show_separators(false)
            .build();
        list_view.add_css_class("song-list");

        let title_label = gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .build();
        title_label.add_css_class("view-title");
        let count_label = gtk::Label::builder().xalign(1.0).build();
        count_label.add_css_class("view-subtitle");

        let sort_button = sort_button();
        sort_button.set_visible(false);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        header.append(&title_label);
        header.append(&count_label);
        header.append(&sort_button);

        let empty_label = gtk::Label::builder()
            .label("No songs yet")
            .wrap(true)
            .build();
        empty_label.add_css_class("empty-state");

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list_view)
            .build();

        let stack = gtk::Stack::new();
        stack.add_named(&empty_label, Some("empty"));
        stack.add_named(&scroller, Some("list"));
        stack.set_visible_child_name("empty");

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.append(&header);
        widget.append(&stack);
        widget.set_vexpand(true);

        let this = Rc::new(Self {
            widget,
            header,
            list_view: list_view.clone(),
            sort_button,
            store: store.clone(),
            loader: RefCell::new(None),
            key: RefCell::new(None),
            handlers: handlers.clone(),
            title_label,
            count_label,
            stack,
            empty_label,
            total: Cell::new(0),
            loading: Cell::new(false),
            current_id: Cell::new(None),
            rows: RefCell::new(std::collections::HashMap::new()),
        });

        // Context menu, shared by every row.
        let selected: Rc<RefCell<Option<Song>>> = Rc::new(RefCell::new(None));
        let menu = build_context_menu(&handlers);
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        // Parent the menu to the page, not to the list: GtkListView manages its
        // own children and must not hold an extra one.
        popover.set_parent(&this.widget);
        popover.set_has_arrow(true);
        let group = action_group(&selected, &handlers);
        list_view.insert_action_group("row", Some(&group));

        let factory = gtk::SignalListItemFactory::new();
        {
            let container = this.widget.clone();
            let selected = Rc::clone(&selected);
            let popover = popover.clone();
            factory.connect_setup(move |_, object| {
                setup_row(object, &selected, &popover, &container);
            });
        }
        let weak_bind = Rc::downgrade(&this);
        factory.connect_bind(move |_, object| {
            bind_row(object, &weak_bind);
        });
        list_view.set_factory(Some(&factory));

        {
            let this = Rc::clone(&this);
            list_view.connect_activate(move |_, position| {
                if let Some(song) = this.song_at(position) {
                    let songs = this.all_songs();
                    (this.handlers.on_play)(song, songs);
                }
            });
        }

        this
    }

    /// Show the sort menu in the page header.
    pub fn enable_sort(&self) {
        self.sort_button.set_visible(true);
    }

    pub fn set_loader(&self, loader: Option<Loader>) {
        *self.key.borrow_mut() = None;
        *self.loader.borrow_mut() = loader;
        self.reload();
    }

    /// Keep the current rows when `key` matches the loaded set.
    pub fn set_loader_keyed(&self, loader: Loader, key: u64) {
        if self.key.borrow().as_ref() == Some(&key) {
            return;
        }
        *self.key.borrow_mut() = Some(key);
        *self.loader.borrow_mut() = Some(loader);
        self.reload();
    }

    pub fn set_title(&self, text: &str) {
        self.title_label.set_label(text);
    }

    pub fn set_empty_text(&self, text: &str) {
        self.empty_label.set_label(text);
    }

    /// Show the active order in the sort button tooltip.
    pub fn set_sort_label(&self, text: &str) {
        self.sort_button
            .set_tooltip_text(Some(&format!("Sort: {text}")));
    }

    /// Clear the list and load the first page again.
    pub fn reload(&self) {
        self.store.remove_all();
        self.total.set(0);
        self.update_count();
        self.stack.set_visible_child_name("empty");
        self.load_more();
    }

    fn load_more(&self) {
        if self.loading.get() {
            return;
        }
        let loader = match self.loader.borrow().as_ref() {
            Some(loader) => Rc::clone(loader),
            None => return,
        };
        let offset = self.store.n_items() as i64;
        if offset > 0 && offset >= self.total.get() {
            return;
        }
        self.loading.set(true);
        let page = loader(offset, PAGE_SIZE);
        self.loading.set(false);
        for song in page.songs {
            self.store.append(&glib::BoxedAnyObject::new(song));
        }
        self.total.set(page.total);
        if self.store.n_items() == 0 {
            self.stack.set_visible_child_name("empty");
        } else {
            self.stack.set_visible_child_name("list");
        }
        self.update_count();
    }

    fn update_count(&self) {
        let total = self.total.get();
        let shown = self.store.n_items() as i64;
        if total > shown {
            self.count_label
                .set_label(&format!("{shown} of {total} songs"));
        } else if total == 1 {
            self.count_label.set_label("1 song");
        } else if total > 0 {
            self.count_label.set_label(&format!("{total} songs"));
        } else {
            self.count_label.set_label("");
        }
    }

    fn song_at(&self, position: u32) -> Option<Song> {
        let item = self.store.item(position)?;
        let boxed = item.downcast::<glib::BoxedAnyObject>().ok()?;
        let song = boxed.borrow::<Song>().clone();
        Some(song)
    }

    /// Every song of the view, in the current order.
    pub fn all_songs(&self) -> Vec<Song> {
        let loader = match self.loader.borrow().as_ref() {
            Some(loader) => Rc::clone(loader),
            None => return Vec::new(),
        };
        if self.total.get() as u32 <= self.store.n_items() {
            return (0..self.store.n_items())
                .filter_map(|position| self.song_at(position))
                .collect();
        }
        loader(0, -1).songs
    }

    /// Replace one row in place, for example after a favorite change.
    pub fn update_song(&self, song: &Song) {
        for position in 0..self.store.n_items() {
            let Some(item) = self.store.item(position) else {
                continue;
            };
            let Ok(boxed) = item.downcast::<glib::BoxedAnyObject>() else {
                continue;
            };
            if boxed.borrow::<Song>().id == song.id {
                self.store.splice(
                    position,
                    1,
                    &[glib::BoxedAnyObject::new(song.clone())],
                );
                break;
            }
        }
    }

    /// Move the thin progress line under the playing row.
    pub fn set_progress(&self, fraction: f64) {
        let Some(id) = self.current_id.get() else {
            return;
        };
        let row = self
            .rows
            .borrow()
            .get(&id)
            .and_then(|weak| weak.upgrade());
        let Some(row) = row else { return };
        if let Some(bar) = row
            .last_child()
            .and_then(|child| child.downcast::<gtk::ProgressBar>().ok())
        {
            bar.set_fraction(fraction.clamp(0.0, 1.0));
        }
    }

    /// The song the list is currently playing, if any.
    pub fn set_current(&self, id: Option<i64>) {
        if self.current_id.get() == id {
            return;
        }
        let previous = self.current_id.replace(id);
        // Move the highlight on the rows that are on screen now. A model
        // change would rebuild the whole store.
        for target in [previous, id].into_iter().flatten() {
            let row = self
                .rows
                .borrow()
                .get(&target)
                .and_then(|weak| weak.upgrade());
            if let Some(row) = row {
                highlight_row(&row, id == Some(target));
            }
        }
    }

    /// Remember which widget shows a song, for the playing highlight.
    pub fn remember_row(&self, id: i64, row: &gtk::Box) {
        let mut rows = self.rows.borrow_mut();
        if rows.len() > 4096 {
            rows.retain(|_, weak| weak.upgrade().is_some());
        }
        rows.retain(|_, weak| weak.upgrade().map(|other| other != *row).unwrap_or(false));
        rows.insert(id, row.downgrade());
    }
}

/// Mark a row as the playing one, or clear the mark.
fn highlight_row(row: &gtk::Box, playing: bool) {
    if playing {
        row.add_css_class("playing");
    } else {
        row.remove_css_class("playing");
    }
    let title = row
        .first_child()
        .and_then(|c| c.downcast::<gtk::Box>().ok())
        .and_then(|inner| inner.first_child())
        .and_then(|c| c.downcast::<gtk::Stack>().ok())
        .and_then(|cover| cover.next_sibling())
        .and_then(|c| c.downcast::<gtk::Box>().ok())
        .and_then(|text| text.first_child())
        .and_then(|c| c.downcast::<gtk::Label>().ok());
    if let Some(title) = title {
        if playing {
            title.add_css_class("accent");
        } else {
            title.remove_css_class("accent");
        }
    }
    // The progress line only belongs to the playing row.
    if let Some(progress) = row
        .last_child()
        .and_then(|c| c.downcast::<gtk::ProgressBar>().ok())
    {
        progress.set_visible(playing);
        if !playing {
            progress.set_fraction(0.0);
        }
    }
}

/// A square picture with `size` pixels, cropped to fill the square.
///
/// `GtkPicture` reports its full image as its natural size, so a plain size
/// request is ignored inside a box. The scroll frame gives it a real, fixed
/// allocation; it has nothing to scroll, so the wheel still reaches the list.
pub fn square_cover(size: i32) -> (gtk::ScrolledWindow, gtk::Picture) {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .build();
    picture.set_size_request(size, size);
    picture.add_css_class("cover-art");
    let frame = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .has_frame(false)
        .kinetic_scrolling(false)
        .width_request(size)
        .height_request(size)
        .vexpand(false)
        .valign(gtk::Align::Center)
        .child(&picture)
        .build();
    frame.add_css_class("cover-box");
    frame.set_overflow(gtk::Overflow::Hidden);
    // Never take clicks or wheel events: the row and the list need them.
    frame.set_can_target(false);
    (frame, picture)
}

/// The picture somewhere below `widget`, used because a scrolled window adds a
/// viewport of its own.
fn inner_picture(widget: &gtk::Widget) -> Option<gtk::Picture> {
    if let Ok(picture) = widget.clone().downcast::<gtk::Picture>() {
        return Some(picture);
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(picture) = inner_picture(&current) {
            return Some(picture);
        }
        child = current.next_sibling();
    }
    None
}

fn sort_button() -> gtk::MenuButton {
    let menu = gio::Menu::new();
    for (label, value) in [
        ("Title (A–Z)", "title"),
        ("Artist (A–Z)", "artist"),
        ("Album (A–Z)", "album"),
        ("Release year (newest)", "year"),
        ("Date added (newest)", "added"),
        ("Duration (shortest)", "duration"),
    ] {
        let item = gio::MenuItem::new(Some(label), None);
        item.set_action_and_target_value(Some("win.sort"), Some(&value.to_variant()));
        menu.append_item(&item);
    }
    gtk::MenuButton::builder()
        .icon_name("view-sort-descending-symbolic")
        .tooltip_text("Sort songs")
        .menu_model(&menu)
        .build()
}

fn setup_row(
    object: &glib::Object,
    selected: &Rc<RefCell<Option<Song>>>,
    popover: &gtk::PopoverMenu,
    container: &gtk::Box,
) {
    let Some(list_item) = object.downcast_ref::<gtk::ListItem>() else {
        return;
    };
    // One row is a horizontal line of cover, text and duration, with a thin
    // progress line of its own below. The line shows how far the playing track
    // has come, and it never squeezes the row above it.
    let root = gtk::Box::new(gtk::Orientation::Vertical, 2);
    root.add_css_class("song-row");
    root.set_height_request(52);
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    inner.add_css_class("song-row-inner");

    // Fixed-size cover, cropped to a square, with an icon when there is none.
    let cover = gtk::Stack::builder()
        .width_request(ROW_ART)
        .height_request(ROW_ART)
        .valign(gtk::Align::Center)
        .build();
    cover.add_css_class("row-cover");
    cover.set_can_target(false);
    let (art, _picture) = square_cover(ROW_ART);
    let icon = gtk::Image::from_icon_name("audio-x-generic-symbolic");
    icon.set_pixel_size(18);
    icon.add_css_class("row-cover-icon");
    cover.add_named(&art, Some("art"));
    cover.add_named(&icon, Some("icon"));
    cover.set_visible_child_name("icon");

    let title = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    title.add_css_class("song-title");
    let subtitle = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    subtitle.add_css_class("song-subtitle");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(&title);
    text.append(&subtitle);

    let star = gtk::Image::from_icon_name("emblem-favorite-symbolic");
    star.set_pixel_size(12);
    star.add_css_class("song-star");
    star.set_valign(gtk::Align::Center);

    let duration = gtk::Label::builder().xalign(1.0).build();
    duration.add_css_class("song-duration");
    duration.add_css_class("mono");
    duration.set_valign(gtk::Align::Center);

    let progress = gtk::ProgressBar::new();
    progress.add_css_class("row-progress");
    progress.set_show_text(false);
    progress.set_valign(gtk::Align::End);
    progress.set_can_target(false);
    progress.set_visible(false);

    inner.append(&cover);
    inner.append(&text);
    inner.append(&star);
    inner.append(&duration);
    root.append(&inner);
    root.append(&progress);
    list_item.set_child(Some(&root));

    let gesture = gtk::GestureClick::new();
    gesture.set_button(gdk::BUTTON_SECONDARY);
    {
        let selected = Rc::clone(selected);
        let popover = popover.clone();
        let container = container.clone();
        let root = root.clone();
        let list_item = list_item.clone();
        gesture.connect_released(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(song) = list_item
                .item()
                .and_then(|item| item.downcast::<glib::BoxedAnyObject>().ok())
                .map(|boxed| boxed.borrow::<Song>().clone())
            {
                *selected.borrow_mut() = Some(song);
            }
            if let Some(point) = root.compute_point(
                &container,
                &gtk::graphene::Point::new(x as f32, y as f32),
            ) {
                let rect = gdk::Rectangle::new(point.x() as i32, point.y() as i32, 1, 1);
                popover.set_pointing_to(Some(&rect));
            }
            popover.popup();
        });
    }
    root.add_controller(gesture);
}

fn bind_row(object: &glib::Object, list: &Weak<SongList>) {
    let Some(list_item) = object.downcast_ref::<gtk::ListItem>() else {
        return;
    };
    let Some(song) = list_item
        .item()
        .and_then(|item| item.downcast::<glib::BoxedAnyObject>().ok())
        .map(|boxed| boxed.borrow::<Song>().clone())
    else {
        return;
    };
    let Some(root) = list_item.child().and_then(|c| c.downcast::<gtk::Box>().ok()) else {
        return;
    };
    let Some(cover) = root
        .first_child()
        .and_then(|c| c.downcast::<gtk::Box>().ok())
        .and_then(|inner| inner.first_child())
        .and_then(|c| c.downcast::<gtk::Stack>().ok())
    else {
        return;
    };
    let Some(text) = cover
        .next_sibling()
        .and_then(|c| c.downcast::<gtk::Box>().ok())
    else {
        return;
    };
    let Some(title) = text.first_child().and_then(|c| c.downcast::<gtk::Label>().ok()) else {
        return;
    };
    let Some(subtitle) = title
        .next_sibling()
        .and_then(|c| c.downcast::<gtk::Label>().ok())
    else {
        return;
    };
    title.set_label(song.display_title());
    subtitle.set_label(&format!(
        "{} · {}",
        song.display_artist(),
        song.display_album()
    ));

    if let Some(art) = song.artwork.as_ref().filter(|path| path.exists()) {
        // The scrolled window wraps the picture in a viewport.
        let picture = cover
            .child_by_name("art")
            .and_then(|art| inner_picture(&art));
        if let Some(picture) = picture {
            picture.set_filename(Some(art));
            cover.set_visible_child_name("art");
        }
    } else {
        cover.set_visible_child_name("icon");
    }

    let mut node = text.next_sibling();
    if let Some(star) = node.clone().and_then(|c| c.downcast::<gtk::Image>().ok()) {
        star.set_visible(song.favorite);
        node = star.next_sibling();
    }
    if let Some(duration) = node.and_then(|c| c.downcast::<gtk::Label>().ok()) {
        duration.set_label(&format_time(song.duration_ms));
    }

    // Read the live value: a cloned `Cell` would keep the value it had when
    // the factory was built, so the highlight never moved.
    let owner = list.upgrade();
    let current = owner.as_ref().and_then(|list| list.current_id.get());
    highlight_row(&root, current == Some(song.id));
    if let Some(list) = owner {
        list.remember_row(song.id, &root);
        // Fetch the next page just before the user reaches the end.
        if (list_item.position() as i64) + 40 >= list.store.n_items() as i64 {
            list.load_more();
        }
    }
}

fn build_context_menu(handlers: &SongListHandlers) -> gio::Menu {
    let menu = gio::Menu::new();
    let section = gio::Menu::new();
    section.append(Some("Play now"), Some("row.play"));
    section.append(Some("Add to queue"), Some("row.queue"));
    section.append(Some("Add to favorites / remove"), Some("row.favorite"));
    section.append(Some("Add to playlist…"), Some("row.playlist"));
    menu.append_section(None, &section);
    if handlers.extra.is_some() {
        let extra = gio::Menu::new();
        if let Some((label, _)) = &handlers.extra {
            extra.append(Some(label), Some("row.extra"));
        }
        menu.append_section(None, &extra);
    }
    menu
}

fn action_group(
    selected: &Rc<RefCell<Option<Song>>>,
    handlers: &SongListHandlers,
) -> gio::SimpleActionGroup {
    let group = gio::SimpleActionGroup::new();
    let take = |selected: &Rc<RefCell<Option<Song>>>| selected.borrow().clone();

    let play = gio::SimpleAction::new("play", None);
    {
        let selected = Rc::clone(selected);
        let on_play = Rc::clone(&handlers.on_play);
        play.connect_activate(move |_, _| {
            if let Some(song) = take(&selected) {
                on_play(song.clone(), vec![song]);
            }
        });
    }
    group.add_action(&play);

    let queue = gio::SimpleAction::new("queue", None);
    {
        let selected = Rc::clone(selected);
        let on_queue = Rc::clone(&handlers.on_queue);
        queue.connect_activate(move |_, _| {
            if let Some(song) = take(&selected) {
                on_queue(song);
            }
        });
    }
    group.add_action(&queue);

    let favorite = gio::SimpleAction::new("favorite", None);
    {
        let selected = Rc::clone(selected);
        let on_favorite = Rc::clone(&handlers.on_favorite);
        favorite.connect_activate(move |_, _| {
            if let Some(song) = take(&selected) {
                on_favorite(song);
            }
        });
    }
    group.add_action(&favorite);

    let playlist = gio::SimpleAction::new("playlist", None);
    {
        let selected = Rc::clone(selected);
        let on_add = Rc::clone(&handlers.on_add_to_playlist);
        playlist.connect_activate(move |_, _| {
            if let Some(song) = take(&selected) {
                on_add(song);
            }
        });
    }
    group.add_action(&playlist);

    if let Some((_, action)) = &handlers.extra {
        let extra = gio::SimpleAction::new("extra", None);
        let action = Rc::clone(action);
        let selected = Rc::clone(selected);
        extra.connect_activate(move |_, _| {
            if let Some(song) = take(&selected) {
                action(song);
            }
        });
        group.add_action(&extra);
    }
    group
}
