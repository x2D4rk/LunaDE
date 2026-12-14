use super::app::{schedule_reload, App, DragMode, State};
use super::config::{desktop_dir, load_accent_color, load_layout, Config};
use super::input::{setup_actions, setup_mouse};
use gtk::prelude::*;
use gtk::{gio, glib};
use gtk4 as gtk;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::rc::Rc;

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
        eprintln!("lunade: compositor lacks wlr-layer-shell, using a fullscreen window instead");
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

pub(crate) fn build_ui(gapp: &gtk::Application, cfg: &Config) {
    let dir = desktop_dir(cfg);
    let layout = load_layout();

    let window = gtk::ApplicationWindow::builder()
        .application(gapp)
        .title("LunaDE")
        .build();
    window.add_css_class("lunade");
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
    rubber.add_css_class("lunade-rubber");
    rubber.set_halign(gtk::Align::Start);
    rubber.set_valign(gtk::Align::Start);
    rubber.set_can_target(false);
    rubber.set_visible(false);

    // Always-present, almost invisible backdrop (see CSS). GTK skips repainting a
    // window with nothing to draw, which left stale icons frozen on screen.
    let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
    backdrop.add_css_class("lunade-backdrop");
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
        accent_color: RefCell::new(load_accent_color()),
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
