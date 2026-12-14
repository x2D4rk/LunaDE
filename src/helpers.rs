use gtk::gio;
use gtk::prelude::*;
use gtk4 as gtk;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

// ───────────────────────────── helpers ─────────────────────────────

pub(crate) fn valid_name(n: &str) -> bool {
    !n.is_empty() && !n.contains('/') && n != "." && n != ".."
}

pub(crate) fn unique_name(dir: &Path, base: &str) -> String {
    if !dir.join(base).exists() {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|n| !dir.join(n).exists())
        .unwrap()
}

pub(crate) fn open_file(file: &gio::File) {
    if let Some(p) = file.path() {
        if p.extension().map_or(false, |e| e == "desktop") {
            if let Some(app) = gio::DesktopAppInfo::from_filename(&p) {
                let _ = app.launch(&[], gio::AppLaunchContext::NONE);
                return;
            }
        }
    }
    let _ = gio::AppInfo::launch_default_for_uri(&file.uri(), gio::AppLaunchContext::NONE);
}

/// Closest unoccupied cell to `want`.
pub(crate) fn nearest_free(
    occ: &HashSet<(i32, i32)>,
    want: (i32, i32),
    cols: i32,
    rows: i32,
) -> (i32, i32) {
    if !occ.contains(&want) {
        return want;
    }
    (0..cols)
        .flat_map(|c| (0..rows).map(move |r| (c, r)))
        .filter(|c| !occ.contains(c))
        .min_by_key(|c| (c.0 - want.0).pow(2) + (c.1 - want.1).pow(2))
        .unwrap_or(want)
}

/// Small name-entry window used for "New folder", "New file" and "Rename".
pub(crate) fn prompt(title: &str, initial: &str, cb: impl Fn(String) + 'static) {
    let win = gtk::Window::builder()
        .title(title)
        .default_width(360)
        .resizable(false)
        .build();

    let entry = gtk::Entry::builder().text(initial).hexpand(true).build();
    let ok = gtk::Button::with_label("OK");
    ok.add_css_class("suggested-action");
    let cancel = gtk::Button::with_label("Cancel");

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_halign(gtk::Align::End);
    row.append(&cancel);
    row.append(&ok);

    let col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    col.append(&entry);
    col.append(&row);
    win.set_child(Some(&col));

    let cb = Rc::new(cb);
    let submit: Rc<dyn Fn()> = {
        let (w, e) = (win.clone(), entry.clone());
        Rc::new(move || {
            cb(e.text().to_string());
            w.close();
        })
    };
    {
        let s = submit.clone();
        ok.connect_clicked(move |_| s());
    }
    {
        let s = submit.clone();
        entry.connect_activate(move |_| s());
    }
    {
        let w = win.clone();
        cancel.connect_clicked(move |_| w.close());
    }

    win.present();
    entry.grab_focus();
}

pub(crate) fn action(group: &gio::SimpleActionGroup, name: &str, f: impl Fn() + 'static) {
    let a = gio::SimpleAction::new(name, None);
    a.connect_activate(move |_, _| f());
    group.add_action(&a);
}

pub(crate) fn set_enabled(group: &gio::SimpleActionGroup, name: &str, on: bool) {
    if let Some(a) = group
        .lookup_action(name)
        .and_downcast::<gio::SimpleAction>()
    {
        a.set_enabled(on);
    }
}
