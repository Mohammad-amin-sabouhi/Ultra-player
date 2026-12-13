//! Small modal dialogs: text input and playlist selection.

use std::rc::Rc;

use gtk::prelude::*;

/// Ask for one line of text. `on_ok` runs only when the user confirms.
pub fn text_prompt<F>(
    parent: &impl IsA<gtk::Window>,
    title: &str,
    initial: &str,
    on_ok: F,
) where
    F: Fn(String) + 'static,
{
    let window = gtk::Window::builder()
        .title(title)
        .transient_for(parent.upcast_ref::<gtk::Window>())
        .modal(true)
        .resizable(false)
        .default_width(360)
        .build();

    let entry = gtk::Entry::builder()
        .text(initial)
        .activates_default(true)
        .hexpand(true)
        .build();
    let label = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .build();
    label.add_css_class("dim");

    let cancel = gtk::Button::with_label("Cancel");
    let ok = gtk::Button::with_label("OK");
    ok.add_css_class("suggested-action");
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    buttons.set_halign(gtk::Align::End);
    buttons.append(&cancel);
    buttons.append(&ok);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_margin_top(14);
    content.set_margin_bottom(14);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.append(&label);
    content.append(&entry);
    content.append(&buttons);
    window.set_child(Some(&content));

    let close: Rc<dyn Fn()> = Rc::new({
        let window = window.clone();
        move || window.close()
    });
    {
        let close = Rc::clone(&close);
        cancel.connect_clicked(move |_| close());
    }

    let on_ok = Rc::new(on_ok);
    {
        let entry_for_ok = entry.clone();
        let on_ok_ok = Rc::clone(&on_ok);
        let close_clicked = Rc::clone(&close);
        ok.connect_clicked(move |_| {
            let text = entry_for_ok.text().trim().to_string();
            if !text.is_empty() {
                on_ok_ok(text);
                close_clicked();
            }
        });
        let on_ok_activate = Rc::clone(&on_ok);
        let close_activate = Rc::clone(&close);
        entry.connect_activate(move |entry| {
            let text = entry.text().trim().to_string();
            if !text.is_empty() {
                on_ok_activate(text);
                close_activate();
            }
        });
        window.set_default_widget(Some(&ok));
    }

    window.present();
    entry.grab_focus();
}

/// Show the playlist picker. `on_pick` gets the chosen playlist id, `on_new`
/// gets the name of a playlist the user wants to create first.
pub fn choose_playlist<P, N>(
    parent: &impl IsA<gtk::Window>,
    playlists: Vec<(i64, String)>,
    on_pick: P,
    on_new: N,
) where
    P: Fn(i64) + 'static,
    N: Fn(String) + 'static,
{
    let window = gtk::Window::builder()
        .title("Add to playlist")
        .transient_for(parent.upcast_ref::<gtk::Window>())
        .modal(true)
        .default_width(340)
        .default_height(420)
        .build();

    let list = gtk::ListBox::new();
    list.add_css_class("sidebar");
    list.set_selection_mode(gtk::SelectionMode::Single);

    for (id, name) in &playlists {
        let row = gtk::ListBoxRow::new();
        let label = gtk::Label::builder().label(name).xalign(0.0).margin_top(8).margin_bottom(8).build();
        row.set_child(Some(&label));
        row.set_widget_name(&id.to_string());
        list.append(&row);
    }

    let on_pick = Rc::new(on_pick);
    {
        let window = window.clone();
        let on_pick = Rc::clone(&on_pick);
        list.connect_row_activated(move |_, row| {
            if let Ok(id) = row.widget_name().parse::<i64>() {
                on_pick(id);
                window.close();
            }
        });
    }

    let new_entry = gtk::Entry::builder()
        .placeholder_text("New playlist name")
        .build();
    let new_button = gtk::Button::with_label("Create");
    let new_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    new_row.append(&new_entry);
    new_row.append(&new_button);

    let on_new = Rc::new(on_new);
    {
        let window = window.clone();
        let entry_for_new = new_entry.clone();
        let create: Rc<dyn Fn()> = Rc::new(move || {
            let name = entry_for_new.text().trim().to_string();
            if !name.is_empty() {
                on_new(name);
                window.close();
            }
        });
        {
            let create = Rc::clone(&create);
            new_button.connect_clicked(move |_| create());
        }
        new_entry.connect_activate(move |_| create());
    }

    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&list)
        .build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    if playlists.is_empty() {
        let hint = gtk::Label::builder()
            .label("No playlists yet. Create one below.")
            .xalign(0.0)
            .build();
        hint.add_css_class("dim");
        content.append(&hint);
    }
    content.append(&scroller);
    content.append(&new_row);
    window.set_child(Some(&content));
    window.present();
}

/// Show a simple message dialog with one Close button.
pub fn message(parent: &impl IsA<gtk::Window>, title: &str, body: &str) {
    let dialog = gtk::AlertDialog::builder()
        .modal(true)
        .message(title)
        .detail(body)
        .buttons(["Close"])
        .build();
    dialog.show(Some(parent.upcast_ref::<gtk::Window>()));
}

/// Ask a yes/no question. The callback receives true for the confirm button.
pub fn confirm<F>(
    parent: &impl IsA<gtk::Window>,
    title: &str,
    body: &str,
    confirm: &str,
    on_answer: F,
) where
    F: Fn(bool) + 'static,
{
    let dialog = gtk::AlertDialog::builder()
        .modal(true)
        .message(title)
        .detail(body)
        .buttons(["Cancel", confirm])
        .cancel_button(0)
        .default_button(0)
        .build();
    let parent = parent.upcast_ref::<gtk::Window>().clone();
    dialog.choose(Some(&parent), None::<&gtk::gio::Cancellable>, move |result| {
        on_answer(matches!(result, Ok(1)));
    });
}

/// Read-only information dialog.
pub fn about(parent: &impl IsA<gtk::Window>, version: &str) {
    let dialog = gtk::AboutDialog::builder()
        .transient_for(parent.upcast_ref::<gtk::Window>())
        .modal(true)
        .program_name("Ultra Player")
        .version(version)
        .comments(
            "A small, fast music player for Ubuntu.\n\
             Built with GTK4, GStreamer, Lofty and SQLite.",
        )
        .website("https://github.com/ultraplayer/ultra-player")
        .license_type(gtk::License::MitX11)
        .authors(vec!["Ultra Player contributors".to_string()])
        .logo_icon_name("io.github.ultraplayer.UltraPlayer")
        .build();
    dialog.present();
}
