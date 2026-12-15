use super::config::read_user_file;
use gtk::gdk;
use gtk4 as gtk;

// ───────────────────────────── styling ─────────────────────────────

pub(crate) fn load_css() {
    let default_css = r#"
window.lunade, window.lunade overlay { background: transparent; }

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
.desk-item textview.rename-editor,
.desk-item textview.rename-editor text {
    background-color: transparent;
    color: white;
    font: inherit;
    text-shadow: 0 1px 3px rgba(0,0,0,0.9);
    border: none;
    box-shadow: none;
    padding: 0;
    caret-color: white;
}

/* Near-invisible backdrop: guarantees the window always has something to paint,
   so GTK keeps repainting (and clearing old icons) when icons are hidden. */
.lunade-backdrop { background-color: rgba(0, 0, 0, 0.02); }

.lunade-rubber {
    background: alpha(#4cc2ff, 0.20);
    border: 1px solid #4cc2ff;
}

popover.lunade-context-menu {
    background-color: transparent;
    border: none;
    box-shadow: none;
    padding: 0;
}
popover.lunade-context-menu > contents {
    background-color: alpha(#181a20, 0.92);
    border: none;
    border-radius: 14px;
    box-shadow: 0 7px 20px alpha(black, 0.48);
    padding: 5px;
}
popover.lunade-context-menu modelbutton:hover {
    background-color: alpha(#4cc2ff, 0.42);
    color: white;
}
popover.lunade-context-menu .lunade-menu-first:hover {
    border-radius: 9px 9px 0 0;
}
popover.lunade-context-menu .lunade-menu-last:hover {
    border-radius: 0 0 9px 9px;
}

window.lunade-theme-picker {
    background-color: alpha(#181a20, 0.96);
    color: white;
    border: 1px solid alpha(#4cc2ff, 0.20);
    border-radius: 14px;
}
window.lunade-theme-picker headerbar {
    background-color: #181a20;
    box-shadow: none;
}
.lunade-theme-picker .theme-picker-content {
    background-color: transparent;
}
.lunade-theme-picker .theme-picker-chooser {
    background-color: alpha(#181a20, 0.55);
    border-radius: 10px;
    padding: 6px;
}
.lunade-theme-picker .theme-picker-error {
    color: #ff8c9b;
}
.lunade-theme-picker .theme-picker-cancel {
    background-color: alpha(white, 0.07);
    color: white;
    border-radius: 8px;
}
.lunade-theme-picker .theme-picker-cancel:hover {
    background-color: alpha(#4cc2ff, 0.24);
}
.lunade-theme-picker .theme-picker-apply {
    background-color: #4cc2ff;
    color: #101820;
    border-radius: 8px;
    font-weight: 700;
}
.lunade-theme-picker .theme-picker-apply:hover {
    background-color: alpha(#4cc2ff, 0.82);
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

    if let Some(user_css) = read_user_file("style.css") {
        let user = gtk::CssProvider::new();
        user.load_from_string(&user_css);
        gtk::style_context_add_provider_for_display(
            &display,
            &user,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
}
