//! LunaDE - a tiny, fast desktop-icons layer for Wayland compositors.
//!
//! * Shows ~/Desktop (or any folder) as icons on the BOTTOM layer
//!   (above your wallpaper, below windows and bars).
//! * Drag icons to any cell; positions are remembered between runs.
//! * Right-click and keyboard actions provide common file operations.
//! * Config: ~/.config/lunade/config.toml
//!   Styling: ~/.config/lunade/style.css
//!   Layout: ~/.config/lunade/positions.toml

mod app;
mod config;
mod helpers;
mod input;
mod style;
mod window;

use config::load_config;
use gtk::glib;
use gtk::prelude::*;
use gtk4 as gtk;

fn main() -> glib::ExitCode {
    let cfg = load_config();
    if cfg.software_renderer && std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }
    let gapp = gtk::Application::builder()
        .application_id("dev.local.lunade")
        .build();
    gapp.connect_startup(|_| style::load_css());
    gapp.connect_activate(move |gapp| window::build_ui(gapp, &cfg));
    gapp.run()
}
