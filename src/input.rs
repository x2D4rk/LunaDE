use super::app::{schedule_reload, App, DragMode};
use super::config::save_accent_color;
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
    let theme_ops = gio::Menu::new();
    theme_ops.append(Some("Customize Theme..."), Some("desk.customize-theme"));
    menu.append_section(None, &theme_ops);
    menu
}

fn collect_menu_buttons(widget: &gtk::Widget, buttons: &mut Vec<gtk::Widget>) {
    if widget.type_().name() == "GtkModelButton" {
        buttons.push(widget.clone());
    }

    let mut child = widget.first_child();
    while let Some(current) = child {
        collect_menu_buttons(&current, buttons);
        child = current.next_sibling();
    }
}

fn finish_inline_rename(app: &Rc<App>, old_name: &str, editor: &gtk::TextView, commit: bool) {
    if !gtk::prelude::WidgetExt::is_visible(editor) {
        return;
    }

    if !commit {
        editor.remove_css_class("error");
        editor.set_cursor_visible(false);
        editor.set_visible(false);
        editor.set_can_target(false);
        editor.queue_draw();
        if let Some(item) = app
            .st
            .borrow()
            .items
            .iter()
            .find(|item| item.name == old_name)
        {
            item.label.set_opacity(1.0);
        }
        return;
    }

    let buffer = editor.buffer();
    let new_name = buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string();
    let show_error = |message: &str| {
        editor.add_css_class("error");
        eprintln!("lunade: {message}");
        editor.grab_focus();
    };
    editor.remove_css_class("error");
    if !valid_name(&new_name) {
        show_error("Enter a valid file name.");
        return;
    }
    if new_name != old_name {
        let destination = app.dir.join(&new_name);
        if destination.exists() {
            show_error("An item with that name already exists.");
            return;
        }
        if let Err(error) = std::fs::rename(app.dir.join(old_name), &destination) {
            show_error(&format!("Could not rename item: {error}"));
            return;
        }

        {
            let mut st = app.st.borrow_mut();
            if let Some(cell) = st.positions.remove(old_name) {
                st.positions.insert(new_name.clone(), cell);
            }
            if let Some(item) = st.items.iter_mut().find(|item| item.name == old_name) {
                item.name = new_name.clone();
                item.file = gio::File::for_path(destination);
                item.label.set_text(&new_name);
            }
        }
        app.save_positions();
        schedule_reload(app);
    }

    editor.set_visible(false);
    editor.set_cursor_visible(false);
    editor.set_can_target(false);
    editor.queue_draw();
    if let Some(item) = app
        .st
        .borrow()
        .items
        .iter()
        .find(|item| item.name == new_name)
    {
        item.label.set_opacity(1.0);
    }
}

fn start_inline_rename(app: &Rc<App>, old_name: &str) {
    let editor = {
        let st = app.st.borrow();
        let Some(item) = st.items.iter().find(|item| item.name == old_name) else {
            return;
        };
        item.label.set_opacity(0.0);
        item.rename_editor.buffer().set_text(old_name);
        item.rename_editor.set_cursor_visible(true);
        item.rename_editor.set_visible(true);
        item.rename_editor.set_can_target(true);
        item.rename_editor.clone()
    };

    {
        let app = app.clone();
        let old_name = old_name.to_string();
        let editor_for_focus = editor.clone();
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(move |_| {
            finish_inline_rename(&app, &old_name, &editor_for_focus, true);
        });
        editor.add_controller(focus);
    }
    {
        let app = app.clone();
        let old_name = old_name.to_string();
        let editor_for_key = editor.clone();
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, _| match key {
            gdk::Key::Escape => {
                finish_inline_rename(&app, &old_name, &editor_for_key, false);
                glib::Propagation::Stop
            }
            gdk::Key::Return | gdk::Key::KP_Enter => {
                finish_inline_rename(&app, &old_name, &editor_for_key, true);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        editor.add_controller(keys);
    }

    editor.grab_focus();
    let buffer = editor.buffer();
    let end = buffer.end_iter();
    buffer.place_cursor(&end);
}

#[allow(deprecated)]
fn open_theme_picker(parent: &gtk::ApplicationWindow, app: &Rc<App>) {
    let initial_color = app.accent_color();
    let window = gtk::Window::builder()
        .title("Customize Theme")
        .transient_for(parent)
        .modal(true)
        .default_width(420)
        .resizable(false)
        .build();
    window.add_css_class("lunade-theme-picker");

    let chooser = gtk::ColorChooserWidget::new();
    chooser.set_use_alpha(false);
    chooser.set_show_editor(true);
    chooser.set_rgba(&initial_color);
    chooser.add_css_class("theme-picker-chooser");

    let error_label = gtk::Label::new(None);
    error_label.add_css_class("theme-picker-error");
    error_label.set_visible(false);
    {
        let app = app.clone();
        let error_label = error_label.clone();
        chooser.connect_rgba_notify(move |chooser| {
            match app.update_accent_color(&chooser.rgba()) {
                Ok(()) => error_label.set_visible(false),
                Err(error) => {
                    error_label.set_text(&format!("Could not preview theme: {error}"));
                    error_label.set_visible(true);
                }
            }
        });
    }

    let cancel = gtk::Button::with_label("Cancel");
    cancel.add_css_class("theme-picker-cancel");
    let apply = gtk::Button::with_label("Apply");
    apply.add_css_class("suggested-action");
    apply.add_css_class("theme-picker-apply");
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    buttons.add_css_class("theme-picker-actions");
    buttons.append(&cancel);
    buttons.append(&apply);

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    content.add_css_class("theme-picker-content");
    content.append(&chooser);
    content.append(&error_label);
    content.append(&buttons);
    window.set_child(Some(&content));

    let applied = Rc::new(std::cell::Cell::new(false));
    {
        let window = window.clone();
        cancel.connect_clicked(move |_| window.close());
    }
    {
        let window = window.clone();
        let app = app.clone();
        let chooser = chooser.clone();
        let error_label = error_label.clone();
        let applied = applied.clone();
        apply.connect_clicked(move |_| {
            let color = chooser.rgba();
            match app.update_accent_color(&color) {
                Ok(()) => match save_accent_color(&color) {
                    Ok(()) => {
                        applied.set(true);
                        window.close();
                    }
                    Err(error) => {
                        error_label.set_text(&format!("Could not save theme: {error}"));
                        error_label.set_visible(true);
                    }
                },
                Err(error) => {
                    error_label.set_text(&format!("Could not preview theme: {error}"));
                    error_label.set_visible(true);
                }
            }
        });
    }
    {
        let app = app.clone();
        let initial_color = initial_color.clone();
        window.connect_close_request(move |_| {
            if !applied.get() {
                if let Err(error) = app.update_accent_color(&initial_color) {
                    eprintln!("lunade: could not restore theme preview: {error}");
                }
            }
            glib::Propagation::Proceed
        });
    }

    window.present();
}

pub(crate) fn setup_mouse(
    app: &Rc<App>,
    window: &gtk::ApplicationWindow,
    group: &gio::SimpleActionGroup,
) {
    // Clicks on the desktop do not always move keyboard focus away from the editor.
    // End editing explicitly when a click lands outside the active title.
    let desktop_click = gtk::GestureClick::new();
    desktop_click.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let app = app.clone();
        let canvas = app.canvas.clone();
        desktop_click.connect_pressed(move |_, _, x, y| {
            let active = {
                let st = app.st.borrow();
                st.items
                    .iter()
                    .find(|item| gtk::prelude::WidgetExt::is_visible(&item.rename_editor))
                    .map(|item| (item.name.clone(), item.rename_editor.clone()))
            };
            let Some((name, editor)) = active else {
                return;
            };
            let inside_editor = canvas
                .compute_point(&editor, &gtk::graphene::Point::new(x as f32, y as f32))
                .map(|point| {
                    point.x() >= 0.0
                        && point.y() >= 0.0
                        && point.x() < editor.width() as f32
                        && point.y() < editor.height() as f32
                })
                .unwrap_or(false);
            if !inside_editor {
                finish_inline_rename(&app, &name, &editor, true);
            }
        });
    }
    app.canvas.add_controller(desktop_click);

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
            let mut menu_buttons = Vec::new();
            collect_menu_buttons(pop.upcast_ref(), &mut menu_buttons);
            if let Some(first) = menu_buttons.first() {
                first.add_css_class("lunade-menu-first");
            }
            if let Some(last) = menu_buttons.last() {
                last.add_css_class("lunade-menu-last");
            }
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
            start_inline_rename(&a, &items[0].1);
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
    {
        let app = app.clone();
        let parent = window.clone();
        action(&group, "customize-theme", move || {
            open_theme_picker(&parent, &app);
        });
    }
    window.insert_action_group("desk", Some(&group));
    group
}
