use super::app::{App, DragMode};
use super::helpers::{action, open_file, prompt, set_enabled, unique_name, valid_name};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use std::rc::Rc;

// ───────────────────────────── input ─────────────────────────────

pub(crate) fn make_menu(hidden: bool, show_grid: bool) -> gio::Menu {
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

pub(crate) fn setup_mouse(
    app: &Rc<App>,
    window: &gtk::ApplicationWindow,
    group: &gio::SimpleActionGroup,
) {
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
                        app.rubber
                            .set_size_request(dx.abs() as i32 + 1, dy.abs() as i32 + 1);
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
            pop.add_css_class("lunade-context-menu");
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

pub(crate) fn setup_actions(
    app: &Rc<App>,
    window: &gtk::ApplicationWindow,
) -> gio::SimpleActionGroup {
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

pub(crate) fn setup_keys(
    app: &Rc<App>,
    window: &gtk::ApplicationWindow,
    group: &gio::SimpleActionGroup,
) {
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
