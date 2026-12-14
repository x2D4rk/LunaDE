//! WinDesk - a tiny, fast desktop-icons layer for Wayland compositors.
//!
//! * Shows ~/Desktop (or any folder) as icons on the BOTTOM layer
//!   (above your wallpaper, below windows and bars).
//! * Drag icons to any cell; positions are remembered between runs.
//! * Rubber-band + Ctrl-click multi-select, double-click to open.
//! * Right-click: New Folder / New File / Open / Rename / Move to Trash.
//! * Keys: F2 rename, Delete trash, Ctrl+A select all, Esc deselect.
//! * Config:  ~/.config/windesk/config.toml
//!   Styling: ~/.config/windesk/style.css  (plain GTK CSS, loaded last)
//!   Layout:  ~/.config/windesk/positions.toml (written automatically)

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use gtk4 as gtk;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

// ───────────────────────────── config ─────────────────────────────

#[derive(Deserialize, Clone)]
#[serde(default)]
struct Config {
    /// Icon size in pixels.
    icon_size: i32,
    /// Max label width in characters before it wraps.
    label_chars: i32,
    /// Width / height of one grid cell in pixels.
    cell_width: i32,
    cell_height: i32,
    /// Show dotfiles.
    show_hidden: bool,
    /// Folder to display. Defaults to your XDG Desktop directory.
    desktop_dir: Option<String>,
    /// Padding around the whole grid, px.
    padding: i32,
    /// Use GTK's software renderer (less RAM, no GPU). Off by default.
    software_renderer: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            icon_size: 48,
            label_chars: 11,
            cell_width: 92,
            cell_height: 88,
            show_hidden: false,
            desktop_dir: None,
            padding: 16,
            software_renderer: false,
        }
    }
}

fn config_dir() -> PathBuf {
    glib::user_config_dir().join("windesk")
}

fn load_config() -> Config {
    std::fs::read_to_string(config_dir().join("config.toml"))
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}

fn desktop_dir(cfg: &Config) -> PathBuf {
    let dir = cfg
        .desktop_dir
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| glib::user_special_dir(glib::UserDirectory::Desktop))
        .unwrap_or_else(|| glib::home_dir().join("Desktop"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

// ───────────────────────────── saved layout ─────────────────────────────

#[derive(Serialize, Deserialize, Default)]
struct Layout {
    /// True when the user chose "Hide Desktop Icons".
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    show_grid: bool,
    #[serde(default)]
    positions: BTreeMap<String, (i32, i32)>,
}

fn load_layout() -> Layout {
    std::fs::read_to_string(config_dir().join("positions.toml"))
        .ok()
        .and_then(|s| toml::from_str::<Layout>(&s).ok())
        .unwrap_or_default()
}

// ───────────────────────────── styling ─────────────────────────────

fn load_css() {
    let default_css = r#"
window.windesk, window.windesk overlay { background: transparent; }

/* Selection fills the fixed-size grid cell, regardless of the label length. */
.desk-item {
    border-radius: 4px;
}
.desk-item:hover { background: alpha(white, 0.10); }
.desk-item.selected {
    background: alpha(#4cc2ff, 0.28);
    box-shadow: inset 0 0 0 1px alpha(#4cc2ff, 0.70);
}
.desk-item label { color: white; text-shadow: 0 1px 3px rgba(0,0,0,0.9); }

/* Near-invisible backdrop: guarantees the window always has something to paint,
   so GTK keeps repainting (and clearing old icons) when icons are hidden. */
.windesk-backdrop { background-color: rgba(0, 0, 0, 0.02); }

.windesk-rubber {
    background: alpha(#4cc2ff, 0.20);
    border: 1px solid #4cc2ff;
}

popover.windesk-context-menu {
    background-color: transparent;
    border: none;
    box-shadow: none;
    padding: 0;
}
popover.windesk-context-menu > contents {
    background-color: alpha(#181a20, 0.92);
    border: none;
    border-radius: 14px;
    box-shadow: 0 7px 20px alpha(black, 0.48);
    padding: 5px;
}
"#;

    let display = gdk::Display::default().expect("no display");

    let base = gtk::CssProvider::new();
    base.load_from_string(default_css);
    gtk::style_context_add_provider_for_display(
        &display,
        &base,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    if let Ok(user_css) = std::fs::read_to_string(config_dir().join("style.css")) {
        let user = gtk::CssProvider::new();
        user.load_from_string(&user_css);
        gtk::style_context_add_provider_for_display(
            &display,
            &user,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
}

// ───────────────────────────── helpers ─────────────────────────────

fn valid_name(n: &str) -> bool {
    !n.is_empty() && !n.contains('/') && n != "." && n != ".."
}

fn unique_name(dir: &Path, base: &str) -> String {
    if !dir.join(base).exists() {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|n| !dir.join(n).exists())
        .unwrap()
}

fn open_file(file: &gio::File) {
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
fn nearest_free(occ: &HashSet<(i32, i32)>, want: (i32, i32), cols: i32, rows: i32) -> (i32, i32) {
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
fn prompt(title: &str, initial: &str, cb: impl Fn(String) + 'static) {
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

fn action(group: &gio::SimpleActionGroup, name: &str, f: impl Fn() + 'static) {
    let a = gio::SimpleAction::new(name, None);
    a.connect_activate(move |_, _| f());
    group.add_action(&a);
}

fn set_enabled(group: &gio::SimpleActionGroup, name: &str, on: bool) {
    if let Some(a) = group.lookup_action(name).and_downcast::<gio::SimpleAction>() {
        a.set_enabled(on);
    }
}

// ───────────────────────────── app state ─────────────────────────────

struct Item {
    name: String,
    file: gio::File,
    cell: (i32, i32),
    widget: gtk::Box,
    selected: bool,
}

enum DragMode {
    None,
    /// Dragging one or more selected icons.
    Move {
        anchor: usize,
        moved: bool,
        ctrl: bool,
        orig: Vec<(usize, (i32, i32))>,
    },
    /// Rubber-band selection.
    Rubber { x0: f64, y0: f64, base: Vec<bool> },
}

struct State {
    items: Vec<Item>,
    positions: BTreeMap<String, (i32, i32)>,
    cols: i32,
    rows: i32,
    drag: DragMode,
    click_cell: (i32, i32),
    reload_pending: bool,
    icons_hidden: bool,
    show_grid: bool,
    monitor: Option<gio::FileMonitor>,
}

struct App {
    cfg: Config,
    dir: PathBuf,
    root: gtk::Overlay,
    canvas: gtk::Fixed,
    grid: gtk::DrawingArea,
    rubber: gtk::Box,
    st: RefCell<State>,
}

fn build_item(info: &gio::FileInfo, cfg: &Config) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.set_size_request(cfg.cell_width, cfg.cell_height);
    outer.add_css_class("desk-item");

    let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
    inner.set_halign(gtk::Align::Center);
    inner.set_valign(gtk::Align::Start);
    inner.set_margin_top(2);

    let img = gtk::Image::new();
    img.set_pixel_size(cfg.icon_size);
    if let Some(icon) = info.icon() {
        img.set_from_gicon(&icon);
    }

    let lbl = gtk::Label::new(Some(&info.display_name()));
    lbl.set_wrap(true);
    lbl.set_wrap_mode(pango::WrapMode::WordChar);
    lbl.set_lines(2);
    lbl.set_ellipsize(pango::EllipsizeMode::End);
    lbl.set_justify(gtk::Justification::Center);
    lbl.set_max_width_chars(cfg.label_chars);

    inner.append(&img);
    inner.append(&lbl);
    outer.append(&inner);
    outer
}

impl App {
    fn cell_px(&self, c: (i32, i32)) -> (f64, f64) {
        (
            (self.cfg.padding + c.0 * self.cfg.cell_width) as f64,
            (self.cfg.padding + c.1 * self.cfg.cell_height) as f64,
        )
    }

    fn px_cell(&self, x: f64, y: f64) -> (i32, i32) {
        (
            ((x - self.cfg.padding as f64) / self.cfg.cell_width as f64).floor() as i32,
            ((y - self.cfg.padding as f64) / self.cfg.cell_height as f64).floor() as i32,
        )
    }

    fn grid_size(&self) -> (i32, i32) {
        let w = self.canvas.width() - 2 * self.cfg.padding;
        let h = self.canvas.height() - 2 * self.cfg.padding;
        (
            (w / self.cfg.cell_width).max(1),
            (h / self.cfg.cell_height).max(1),
        )
    }

    fn item_at(&self, x: f64, y: f64) -> Option<usize> {
        let c = self.px_cell(x, y);
        let st = self.st.borrow();
        if st.icons_hidden {
            return None;
        }
        st.items.iter().position(|i| i.cell == c)
    }

    fn refresh_selection_css(&self) {
        for it in &self.st.borrow().items {
            if it.selected {
                it.widget.add_css_class("selected");
            } else {
                it.widget.remove_css_class("selected");
            }
        }
    }

    fn select_all(&self) {
        if self.st.borrow().icons_hidden {
            return;
        }
        for it in self.st.borrow_mut().items.iter_mut() {
            it.selected = true;
        }
        self.refresh_selection_css();
    }

    fn clear_selection(&self) {
        for it in self.st.borrow_mut().items.iter_mut() {
            it.selected = false;
        }
        self.refresh_selection_css();
    }

    fn selected_files(&self) -> Vec<(gio::File, String)> {
        self.st
            .borrow()
            .items
            .iter()
            .filter(|i| i.selected)
            .map(|i| (i.file.clone(), i.name.clone()))
            .collect()
    }

    fn save_positions(&self) {
        let layout = {
            let st = self.st.borrow();
            Layout {
                hidden: st.icons_hidden,
                show_grid: st.show_grid,
                positions: st.positions.clone(),
            }
        };
        let _ = std::fs::create_dir_all(config_dir());
        if let Ok(s) = toml::to_string(&layout) {
            let _ = std::fs::write(config_dir().join("positions.toml"), s);
        }
    }

    fn place_all(&self) {
        for it in &self.st.borrow().items {
            let (x, y) = self.cell_px(it.cell);
            self.canvas.move_(&it.widget, x, y);
        }
    }

    /// Re-read the folder and rebuild all icons.
    fn reload(&self) {
        let file = gio::File::for_path(&self.dir);
        let mut infos: Vec<gio::FileInfo> = Vec::new();
        if let Ok(en) = file.enumerate_children(
            "standard::name,standard::display-name,standard::icon,standard::is-hidden,standard::type",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        ) {
            for info in en.flatten() {
                if self.cfg.show_hidden || !info.is_hidden() {
                    infos.push(info);
                }
            }
        }
        // folders first, then by name (used for initial placement only)
        infos.sort_by(|a, b| {
            let da = a.file_type() == gio::FileType::Directory;
            let db = b.file_type() == gio::FileType::Directory;
            db.cmp(&da).then_with(|| {
                a.display_name()
                    .to_lowercase()
                    .cmp(&b.display_name().to_lowercase())
            })
        });

        let (cols, rows) = self.grid_size();
        let mut guard = self.st.borrow_mut();
        let st = &mut *guard;

        let prev_sel: HashSet<String> = st
            .items
            .iter()
            .filter(|i| i.selected)
            .map(|i| i.name.clone())
            .collect();
        for it in &st.items {
            self.canvas.remove(&it.widget);
        }
        st.items.clear();
        st.drag = DragMode::None;
        st.cols = cols;
        st.rows = rows;
        if st.icons_hidden {
            // Icons hidden: nothing is built or drawn, saved positions are kept.
            return;
        }

        let names: HashSet<String> = infos
            .iter()
            .map(|i| i.name().to_string_lossy().to_string())
            .collect();
        st.positions.retain(|k, _| names.contains(k));

        let mut occupied: HashSet<(i32, i32)> = HashSet::new();
        let mut items: Vec<Item> = Vec::new();
        let mut unplaced: Vec<usize> = Vec::new();

        for info in &infos {
            let name = info.name().to_string_lossy().to_string();
            let widget = build_item(info, &self.cfg);
            let mut cell = (-1, -1);
            match st.positions.get(&name).copied() {
                Some(c)
                    if c.0 >= 0 && c.1 >= 0 && c.0 < cols && c.1 < rows && occupied.insert(c) =>
                {
                    cell = c;
                }
                _ => unplaced.push(items.len()),
            }
            items.push(Item {
                file: file.child(info.name()),
                selected: prev_sel.contains(&name),
                name,
                cell,
                widget,
            });
        }

        // auto-place new items: first free cell, top→bottom then left→right
        let free: Vec<(i32, i32)> = (0..cols)
            .flat_map(|c| (0..rows).map(move |r| (c, r)))
            .filter(|c| !occupied.contains(c))
            .collect();
        let mut free = free.into_iter();
        let mut changed = false;
        for k in unplaced {
            let cell = free.next().unwrap_or((cols - 1, rows - 1));
            items[k].cell = cell;
            st.positions.insert(items[k].name.clone(), cell);
            changed = true;
        }

        for it in &items {
            let (x, y) = self.cell_px(it.cell);
            self.canvas.put(&it.widget, x, y);
            if it.selected {
                it.widget.add_css_class("selected");
            }
        }
        st.items = items;
        drop(guard);
        if changed {
            self.save_positions();
        }
    }

    /// Reserve a spot near the last right-click for a brand-new file/folder.
    fn reserve_cell(&self, name: &str) {
        {
            let mut guard = self.st.borrow_mut();
            let st = &mut *guard;
            let occ: HashSet<(i32, i32)> = st.positions.values().copied().collect();
            let want = (
                st.click_cell.0.clamp(0, st.cols - 1),
                st.click_cell.1.clamp(0, st.rows - 1),
            );
            let cell = nearest_free(&occ, want, st.cols, st.rows);
            st.positions.insert(name.to_string(), cell);
        }
        self.save_positions();
    }

    /// Finish a drag: snap the dragged group to the grid, avoiding collisions.
    fn drop_items(&self, anchor: usize, orig: Vec<(usize, (i32, i32))>, dx: f64, dy: f64) {
        let d = (
            (dx / self.cfg.cell_width as f64).round() as i32,
            (dy / self.cfg.cell_height as f64).round() as i32,
        );
        {
            let mut guard = self.st.borrow_mut();
            let st = &mut *guard;
            let moving: HashSet<usize> = orig.iter().map(|(k, _)| *k).collect();
            let mut occ: HashSet<(i32, i32)> = st
                .items
                .iter()
                .enumerate()
                .filter(|(k, _)| !moving.contains(k))
                .map(|(_, i)| i.cell)
                .collect();
            let mut order = orig.clone();
            order.sort_by_key(|(k, _)| if *k == anchor { 0 } else { 1 });
            for (k, c) in order {
                let want = (
                    (c.0 + d.0).clamp(0, st.cols - 1),
                    (c.1 + d.1).clamp(0, st.rows - 1),
                );
                let cell = nearest_free(&occ, want, st.cols, st.rows);
                occ.insert(cell);
                st.items[k].cell = cell;
                let name = st.items[k].name.clone();
                st.positions.insert(name, cell);
            }
        }
        self.place_all();
        self.save_positions();
    }
}

fn schedule_reload(app: &Rc<App>) {
    if app.st.borrow().reload_pending {
        return;
    }
    app.st.borrow_mut().reload_pending = true;
    let app = app.clone();
    glib::timeout_add_local_once(Duration::from_millis(80), move || {
        app.st.borrow_mut().reload_pending = false;
        app.reload();
    });
}

// ───────────────────────────── input ─────────────────────────────

fn make_menu(hidden: bool, show_grid: bool) -> gio::Menu {
    let menu = gio::Menu::new();
    let create = gio::Menu::new();
    create.append(Some("New Folder"), Some("desk.new-folder"));
    create.append(Some("New File"), Some("desk.new-file"));
    let item_ops = gio::Menu::new();
    item_ops.append(Some("Open"), Some("desk.open"));
    item_ops.append(Some("Rename"), Some("desk.rename"));
    item_ops.append(Some("Move to Trash"), Some("desk.trash"));
    let view_ops = gio::Menu::new();
    view_ops.append(
        Some(if hidden {
            "Show Desktop Icons"
        } else {
            "Hide Desktop Icons"
        }),
        Some("desk.toggle-icons"),
    );
    view_ops.append(
        Some(if show_grid {
            "Hide Grid Lines"
        } else {
            "Show Grid Lines"
        }),
        Some("desk.toggle-grid"),
    );
    if !hidden {
        view_ops.append(Some("Reset Icon Layout"), Some("desk.reset-layout"));
        menu.append_section(None, &create);
        menu.append_section(None, &item_ops);
    }
    menu.append_section(None, &view_ops);
    menu
}

fn setup_mouse(app: &Rc<App>, window: &gtk::ApplicationWindow, group: &gio::SimpleActionGroup) {
    // ---- left button: select / drag icons / rubber-band
    let drag = gtk::GestureDrag::builder().button(1).build();

    {
        let app = app.clone();
        drag.connect_drag_begin(move |g, x, y| {
            let ctrl = g
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK);
            let hit = app.item_at(x, y);
            {
                let mut st = app.st.borrow_mut();
                match hit {
                    Some(i) => {
                        if ctrl {
                            st.items[i].selected = !st.items[i].selected;
                            st.drag = DragMode::None;
                        } else {
                            if !st.items[i].selected {
                                for it in st.items.iter_mut() {
                                    it.selected = false;
                                }
                                st.items[i].selected = true;
                            }
                            let orig: Vec<(usize, (i32, i32))> = st
                                .items
                                .iter()
                                .enumerate()
                                .filter(|(_, it)| it.selected)
                                .map(|(k, it)| (k, it.cell))
                                .collect();
                            st.drag = DragMode::Move {
                                anchor: i,
                                moved: false,
                                ctrl,
                                orig,
                            };
                        }
                    }
                    None => {
                        if st.icons_hidden {
                            st.drag = DragMode::None;
                            return;
                        }
                        if !ctrl {
                            for it in st.items.iter_mut() {
                                it.selected = false;
                            }
                        }
                        let base: Vec<bool> = st.items.iter().map(|i| i.selected).collect();
                        st.drag = DragMode::Rubber { x0: x, y0: y, base };
                    }
                }
            }
            app.refresh_selection_css();
        });
    }

    {
        let app = app.clone();
        drag.connect_drag_update(move |_, dx, dy| {
            {
                let mut guard = app.st.borrow_mut();
                let st = &mut *guard;
                match &mut st.drag {
                    DragMode::Move { moved, orig, .. } => {
                        if !*moved && dx.hypot(dy) < 5.0 {
                            return;
                        }
                        *moved = true;
                        for (k, c) in orig.iter() {
                            let (px, py) = app.cell_px(*c);
                            app.canvas.move_(&st.items[*k].widget, px + dx, py + dy);
                        }
                    }
                    DragMode::Rubber { x0, y0, base } => {
                        let (x0, y0) = (*x0, *y0);
                        let (ax, ay) = (x0.min(x0 + dx), y0.min(y0 + dy));
                        let (bx, by) = (ax + dx.abs(), ay + dy.abs());
                        let (cw, ch) = (app.cfg.cell_width as f64, app.cfg.cell_height as f64);
                        for (k, it) in st.items.iter_mut().enumerate() {
                            let (px, py) = app.cell_px(it.cell);
                            let (l, t, r, b) = (px + 14.0, py + 4.0, px + cw - 14.0, py + ch - 8.0);
                            let hit = l < bx && r > ax && t < by && b > ay;
                            it.selected = base[k] || hit;
                        }
                        app.rubber.set_margin_start(ax as i32);
                        app.rubber.set_margin_top(ay as i32);
                        app.rubber.set_size_request(dx.abs() as i32 + 1, dy.abs() as i32 + 1);
                        app.rubber.set_visible(true);
                    }
                    DragMode::None => {}
                }
            }
            app.refresh_selection_css();
        });
    }

    {
        let app = app.clone();
        drag.connect_drag_end(move |_, dx, dy| {
            app.rubber.set_visible(false);
            let mode = std::mem::replace(&mut app.st.borrow_mut().drag, DragMode::None);
            if let DragMode::Move {
                anchor,
                moved,
                ctrl,
                orig,
            } = mode
            {
                if !moved {
                    // plain click on an icon inside a multi-selection → select just it
                    if !ctrl {
                        for (k, it) in app.st.borrow_mut().items.iter_mut().enumerate() {
                            it.selected = k == anchor;
                        }
                        app.refresh_selection_css();
                    }
                    return;
                }
                app.drop_items(anchor, orig, dx, dy);
            }
        });
    }
    app.canvas.add_controller(drag);

    // ---- double-click to open
    let dbl = gtk::GestureClick::builder().button(1).build();
    {
        let app = app.clone();
        dbl.connect_pressed(move |_, n, x, y| {
            if n == 2 {
                if let Some(i) = app.item_at(x, y) {
                    let f = app.st.borrow().items[i].file.clone();
                    open_file(&f);
                }
            }
        });
    }
    app.canvas.add_controller(dbl);

    // ---- right-click context menu (built on every click)

    let rc = gtk::GestureClick::builder().button(3).build();
    {
        let app = app.clone();
        let group = group.clone();
        let _ = window;
        rc.connect_pressed(move |_, _, x, y| {
            let hit = app.item_at(x, y);
            {
                let mut st = app.st.borrow_mut();
                match hit {
                    Some(i) => {
                        if !st.items[i].selected {
                            for it in st.items.iter_mut() {
                                it.selected = false;
                            }
                            st.items[i].selected = true;
                        }
                    }
                    None => {
                        for it in st.items.iter_mut() {
                            it.selected = false;
                        }
                    }
                }
                st.click_cell = app.px_cell(x, y);
            }
            app.refresh_selection_css();

            let n = app.selected_files().len();
            set_enabled(&group, "open", n > 0);
            set_enabled(&group, "rename", n == 1);
            set_enabled(&group, "trash", n > 0);

            // Parent is the overlay (not the canvas) so clicks inside the menu
            // never reach the canvas gestures and clear the selection.
            let (icons_hidden, show_grid) = {
                let st = app.st.borrow();
                (st.icons_hidden, st.show_grid)
            };
            let menu = make_menu(icons_hidden, show_grid);
            let pop = gtk::PopoverMenu::from_model(Some(&menu));
            pop.add_css_class("windesk-context-menu");
            pop.set_parent(&app.root);
            pop.set_has_arrow(false);
            pop.set_halign(gtk::Align::Start);
            pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            pop.connect_closed(|p| {
                let p = p.clone();
                glib::idle_add_local_once(move || p.unparent());
            });
            pop.popup();
        });
    }
    app.canvas.add_controller(rc);
}

fn setup_actions(app: &Rc<App>, window: &gtk::ApplicationWindow) -> gio::SimpleActionGroup {
    let group = gio::SimpleActionGroup::new();

    {
        let a = app.clone();
        action(&group, "new-folder", move || {
            let name = unique_name(&a.dir, "New Folder");
            let a2 = a.clone();
            prompt("New folder", &name, move |n| {
                if valid_name(&n) {
                    a2.reserve_cell(&n);
                    let _ = std::fs::create_dir(a2.dir.join(&n));
                }
            });
        });
    }
    {
        let a = app.clone();
        action(&group, "new-file", move || {
            let name = unique_name(&a.dir, "New File.txt");
            let a2 = a.clone();
            prompt("New file", &name, move |n| {
                if valid_name(&n) {
                    a2.reserve_cell(&n);
                    let _ = std::fs::File::create_new(a2.dir.join(&n));
                }
            });
        });
    }
    {
        let a = app.clone();
        action(&group, "open", move || {
            for (f, _) in a.selected_files() {
                open_file(&f);
            }
        });
    }
    {
        let a = app.clone();
        action(&group, "rename", move || {
            let items = a.selected_files();
            if items.len() != 1 {
                return;
            }
            let old_name = items[0].1.clone();
            let a2 = a.clone();
            let initial = old_name.clone();
            prompt("Rename", &initial, move |n| {
                if valid_name(&n) && n != old_name {
                    let old = a2.dir.join(&old_name);
                    if std::fs::rename(&old, a2.dir.join(&n)).is_ok() {
                        {
                            let mut st = a2.st.borrow_mut();
                            if let Some(c) = st.positions.remove(&old_name) {
                                st.positions.insert(n.clone(), c);
                            }
                        }
                        a2.save_positions();
                    }
                }
            });
        });
    }
    {
        let a = app.clone();
        action(&group, "trash", move || {
            for (f, _) in a.selected_files() {
                let _ = f.trash(gio::Cancellable::NONE);
            }
        });
    }
    {
        let a = app.clone();
        action(&group, "reset-layout", move || {
            a.st.borrow_mut().positions.clear();
            a.reload();
        });
    }
    {
        let a = app.clone();
        action(&group, "toggle-icons", move || {
            {
                let mut st = a.st.borrow_mut();
                st.icons_hidden = !st.icons_hidden;
            }
            a.save_positions();
            a.reload();
            a.canvas.queue_draw();
            a.root.queue_draw();
        });
    }
    {
        let a = app.clone();
        action(&group, "toggle-grid", move || {
            let show_grid = {
                let mut st = a.st.borrow_mut();
                st.show_grid = !st.show_grid;
                st.show_grid
            };
            a.grid.set_visible(show_grid);
            a.grid.queue_draw();
            a.save_positions();
        });
    }
    window.insert_action_group("desk", Some(&group));
    group
}

fn setup_keys(app: &Rc<App>, window: &gtk::ApplicationWindow, group: &gio::SimpleActionGroup) {
    let key = gtk::EventControllerKey::new();
    let app = app.clone();
    let group = group.clone();
    key.connect_key_pressed(move |_, k, _, state| {
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        if k == gdk::Key::Delete {
            group.activate_action("trash", None);
        } else if k == gdk::Key::F2 {
            group.activate_action("rename", None);
        } else if k == gdk::Key::Escape {
            app.clear_selection();
        } else if ctrl && (k == gdk::Key::a || k == gdk::Key::A) {
            app.select_all();
        } else {
            return glib::Propagation::Proceed;
        }
        glib::Propagation::Stop
    });
    window.add_controller(key);
}

// ───────────────────────────── window ─────────────────────────────

fn setup_layer(window: &gtk::ApplicationWindow) {
    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        // BOTTOM sits above the wallpaper (BACKGROUND) but below windows/bars.
        window.set_layer(Layer::Bottom);
        window.set_keyboard_mode(KeyboardMode::OnDemand);
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            window.set_anchor(edge, true);
        }
    } else {
        eprintln!("windesk: compositor lacks wlr-layer-shell, using a fullscreen window instead");
        window.fullscreen();
    }
}

fn draw_grid_lines(cr: &gtk::cairo::Context, width: i32, height: i32, cfg: &Config) {
    let cols = ((width - 2 * cfg.padding) / cfg.cell_width).max(1);
    let rows = ((height - 2 * cfg.padding) / cfg.cell_height).max(1);
    let left = cfg.padding as f64 + 0.5;
    let top = cfg.padding as f64 + 0.5;
    let right = (cfg.padding + cols * cfg.cell_width) as f64 - 0.5;
    let bottom = (cfg.padding + rows * cfg.cell_height) as f64 - 0.5;

    cr.set_source_rgba(1.0, 1.0, 1.0, 0.28);
    cr.set_line_width(1.0);
    for col in 0..=cols {
        let x = (cfg.padding + col * cfg.cell_width) as f64 + 0.5;
        cr.move_to(x, top);
        cr.line_to(x, bottom);
    }
    for row in 0..=rows {
        let y = (cfg.padding + row * cfg.cell_height) as f64 + 0.5;
        cr.move_to(left, y);
        cr.line_to(right, y);
    }
    cr.stroke().expect("failed to draw desktop grid");
}

fn build_ui(gapp: &gtk::Application, cfg: &Config) {
    let dir = desktop_dir(cfg);
    let layout = load_layout();

    let window = gtk::ApplicationWindow::builder()
        .application(gapp)
        .title("WinDesk")
        .build();
    window.add_css_class("windesk");
    setup_layer(&window);

    let canvas = gtk::Fixed::new();
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);

    let grid = gtk::DrawingArea::new();
    grid.set_hexpand(true);
    grid.set_vexpand(true);
    grid.set_can_target(false);
    grid.set_visible(layout.show_grid);
    let grid_cfg = cfg.clone();
    grid.set_draw_func(move |_, cr, width, height| {
        draw_grid_lines(cr, width, height, &grid_cfg);
    });

    let rubber = gtk::Box::new(gtk::Orientation::Vertical, 0);
    rubber.add_css_class("windesk-rubber");
    rubber.set_halign(gtk::Align::Start);
    rubber.set_valign(gtk::Align::Start);
    rubber.set_can_target(false);
    rubber.set_visible(false);

    // Always-present, almost invisible backdrop (see CSS). GTK skips repainting a
    // window with nothing to draw, which left stale icons frozen on screen.
    let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
    backdrop.add_css_class("windesk-backdrop");
    backdrop.set_hexpand(true);
    backdrop.set_vexpand(true);
    backdrop.set_can_target(false);

    let root = gtk::Overlay::new();
    root.set_child(Some(&backdrop));
    root.add_overlay(&grid);
    root.add_overlay(&canvas);
    root.add_overlay(&rubber);
    window.set_child(Some(&root));

    let app = Rc::new(App {
        cfg: cfg.clone(),
        dir: dir.clone(),
        root,
        canvas,
        grid,
        rubber,
        st: RefCell::new(State {
            items: Vec::new(),
            positions: layout.positions,
            icons_hidden: layout.hidden,
            show_grid: layout.show_grid,
            cols: 1,
            rows: 1,
            drag: DragMode::None,
            click_cell: (0, 0),
            reload_pending: false,
            monitor: None,
        }),
    });

    let group = setup_actions(&app, &window);
    setup_mouse(&app, &window, &group);
    setup_keys(&app, &window, &group);

    // watch the folder for changes made elsewhere
    let monitor = gio::File::for_path(&dir)
        .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        .ok();
    if let Some(m) = &monitor {
        let a = app.clone();
        m.connect_changed(move |_, _, _, ev| {
            use gio::FileMonitorEvent as E;
            if matches!(
                ev,
                E::Created | E::Deleted | E::Renamed | E::MovedIn | E::MovedOut
            ) {
                schedule_reload(&a);
            }
        });
    }
    app.st.borrow_mut().monitor = monitor;

    // first load once the surface has a real size
    {
        let a = app.clone();
        app.canvas.add_tick_callback(move |w, _| {
            if w.width() > 0 && w.height() > 0 {
                a.reload();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    window.present();
}

fn main() -> glib::ExitCode {
    let cfg = load_config();
    if cfg.software_renderer && std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    let gapp = gtk::Application::builder()
        .application_id("dev.local.windesk")
        .build();
    gapp.connect_startup(|_| load_css());
    gapp.connect_activate(move |gapp| build_ui(gapp, &cfg));
    gapp.run()
}
