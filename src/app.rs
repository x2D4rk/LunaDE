use super::config::{config_dir, Config, Layout};
use super::helpers::nearest_free;
use gtk::gdk_pixbuf::prelude::*;
use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use gtk4 as gtk;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

// ───────────────────────────── app state ─────────────────────────────

pub(crate) struct Item {
    pub(crate) name: String,
    pub(crate) file: gio::File,
    pub(crate) cell: (i32, i32),
    pub(crate) widget: gtk::Box,
    pub(crate) label: gtk::Label,
    pub(crate) rename_editor: gtk::TextView,
    pub(crate) folder_icon: Option<gtk::Image>,
    pub(crate) selected: bool,
}

pub(crate) enum DragMode {
    None,
    /// Dragging one or more selected icons.
    Move {
        anchor: usize,
        moved: bool,
        ctrl: bool,
        orig: Vec<(usize, (i32, i32))>,
    },
    /// Rubber-band selection.
    Rubber {
        x0: f64,
        y0: f64,
        base: Vec<bool>,
    },
}

pub(crate) struct State {
    pub(crate) items: Vec<Item>,
    pub(crate) positions: BTreeMap<String, (i32, i32)>,
    pub(crate) cols: i32,
    pub(crate) rows: i32,
    pub(crate) drag: DragMode,
    pub(crate) click_cell: (i32, i32),
    pub(crate) reload_pending: bool,
    pub(crate) icons_hidden: bool,
    pub(crate) show_grid: bool,
    pub(crate) monitor: Option<gio::FileMonitor>,
}

pub(crate) struct App {
    pub(crate) cfg: Config,
    pub(crate) dir: PathBuf,
    pub(crate) root: gtk::Overlay,
    pub(crate) canvas: gtk::Fixed,
    pub(crate) grid: gtk::DrawingArea,
    pub(crate) rubber: gtk::Box,
    pub(crate) accent_color: RefCell<gdk::RGBA>,
    pub(crate) st: RefCell<State>,
}

const FOLDER_ICON_PNG: &[u8] = include_bytes!("../assets/folder-icon.png");

fn tint_pixel(red: u8, green: u8, blue: u8, alpha: u8, color: &gdk::RGBA) -> [u8; 4] {
    let luminance = (0.2126 * red as f32 + 0.7152 * green as f32 + 0.0722 * blue as f32) / 255.0;
    let channel = |value: f32| (value * luminance * 255.0).round() as u8;
    [
        channel(color.red()),
        channel(color.green()),
        channel(color.blue()),
        alpha,
    ]
}

fn tinted_folder_pixbuf(color: &gdk::RGBA, size: i32) -> Result<gtk::gdk_pixbuf::Pixbuf, String> {
    let loader =
        gtk::gdk_pixbuf::PixbufLoader::with_type("png").map_err(|error| error.to_string())?;
    loader
        .write(FOLDER_ICON_PNG)
        .map_err(|error| error.to_string())?;
    loader.close().map_err(|error| error.to_string())?;
    let source = loader
        .pixbuf()
        .ok_or_else(|| "PNG loader produced no image".to_string())?
        .scale_simple(
            size.max(1),
            size.max(1),
            gtk::gdk_pixbuf::InterpType::Bilinear,
        )
        .ok_or_else(|| "could not scale folder icon PNG".to_string())?;
    if source.n_channels() != 4 || !source.has_alpha() {
        return Err("folder icon PNG must have an alpha channel".to_string());
    }

    let width = source.width();
    let height = source.height();
    let source_stride = source.rowstride() as usize;
    let source_pixels = source.read_pixel_bytes();
    let source_pixels = source_pixels.as_ref();
    let target_stride = width as usize * 4;
    let mut target_pixels = vec![0; target_stride * height as usize];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let source_offset = y * source_stride + x * 4;
            let target_offset = y * target_stride + x * 4;
            target_pixels[target_offset..target_offset + 4].copy_from_slice(&tint_pixel(
                source_pixels[source_offset],
                source_pixels[source_offset + 1],
                source_pixels[source_offset + 2],
                source_pixels[source_offset + 3],
                color,
            ));
        }
    }

    let tinted = gtk::gdk_pixbuf::Pixbuf::from_mut_slice(
        target_pixels,
        gtk::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        width,
        height,
        target_stride as i32,
    );
    Ok(tinted)
}

fn render_folder_icon(color: &gdk::RGBA, size: i32) -> Result<gdk::Texture, String> {
    tinted_folder_pixbuf(color, size).map(|pixbuf| gdk::Texture::for_pixbuf(&pixbuf))
}

#[cfg(test)]
mod tests {
    use super::{gtk, tint_pixel, tinted_folder_pixbuf};

    #[test]
    fn tint_preserves_shading_and_alpha() {
        let accent = gtk::gdk::RGBA::parse("#336699").expect("valid test color");

        assert_eq!(tint_pixel(255, 255, 255, 127, &accent), [51, 102, 153, 127]);
        assert_eq!(tint_pixel(128, 128, 128, 255, &accent), [26, 51, 77, 255]);
    }

    #[test]
    fn supplied_folder_png_loads_at_configured_size() {
        let accent = gtk::gdk::RGBA::parse("#336699").expect("valid test color");
        let icon = tinted_folder_pixbuf(&accent, 48).expect("folder PNG should load");

        assert_eq!((icon.width(), icon.height()), (48, 48));
        assert!(icon.has_alpha());
    }
}

fn build_item(
    info: &gio::FileInfo,
    cfg: &Config,
    folder_texture: Option<&gdk::Texture>,
) -> (gtk::Box, gtk::Label, gtk::TextView, Option<gtk::Image>) {
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    outer.set_size_request(cfg.cell_width, cfg.cell_height);
    outer.add_css_class("desk-item");

    let inner = gtk::Box::new(gtk::Orientation::Vertical, 2);
    inner.set_halign(gtk::Align::Center);
    inner.set_valign(gtk::Align::Start);
    inner.set_margin_top(2);

    let img = gtk::Image::new();
    img.set_pixel_size(cfg.icon_size);
    let folder_icon = match (info.file_type() == gio::FileType::Directory, folder_texture) {
        (true, Some(texture)) => {
            img.set_paintable(Some(texture));
            Some(img.clone())
        }
        _ => {
            if let Some(icon) = info.icon() {
                img.set_from_gicon(&icon);
            }
            None
        }
    };

    let lbl = gtk::Label::new(Some(&info.display_name()));
    lbl.set_wrap(true);
    lbl.set_wrap_mode(pango::WrapMode::WordChar);
    lbl.set_lines(2);
    lbl.set_ellipsize(pango::EllipsizeMode::End);
    lbl.set_justify(gtk::Justification::Center);
    lbl.set_max_width_chars(cfg.label_chars);

    let label_overlay = gtk::Overlay::new();
    label_overlay.set_child(Some(&lbl));

    let rename_editor = gtk::TextView::new();
    rename_editor.set_wrap_mode(gtk::WrapMode::WordChar);
    rename_editor.set_justification(gtk::Justification::Center);
    rename_editor.set_left_margin(0);
    rename_editor.set_right_margin(0);
    rename_editor.set_top_margin(0);
    rename_editor.set_bottom_margin(0);
    rename_editor.set_cursor_visible(false);
    rename_editor.set_visible(false);
    rename_editor.set_can_target(false);
    rename_editor.add_css_class("rename-editor");
    label_overlay.add_overlay(&rename_editor);

    inner.append(&img);
    inner.append(&label_overlay);
    outer.append(&inner);
    (outer, lbl, rename_editor, folder_icon)
}

impl App {
    pub(crate) fn accent_color(&self) -> gdk::RGBA {
        self.accent_color.borrow().clone()
    }

    pub(crate) fn update_accent_color(&self, color: &gdk::RGBA) -> Result<(), String> {
        let texture = render_folder_icon(color, self.cfg.icon_size)?;
        self.accent_color.replace(color.clone());
        let icons: Vec<gtk::Image> = self
            .st
            .borrow()
            .items
            .iter()
            .filter_map(|item| item.folder_icon.clone())
            .collect();
        for icon in icons {
            icon.set_paintable(Some(&texture));
        }
        Ok(())
    }

    pub(crate) fn cell_px(&self, c: (i32, i32)) -> (f64, f64) {
        (
            (self.cfg.padding + c.0 * self.cfg.cell_width) as f64,
            (self.cfg.padding + c.1 * self.cfg.cell_height) as f64,
        )
    }

    pub(crate) fn px_cell(&self, x: f64, y: f64) -> (i32, i32) {
        (
            ((x - self.cfg.padding as f64) / self.cfg.cell_width as f64).floor() as i32,
            ((y - self.cfg.padding as f64) / self.cfg.cell_height as f64).floor() as i32,
        )
    }

    pub(crate) fn grid_size(&self) -> (i32, i32) {
        let w = self.canvas.width() - 2 * self.cfg.padding;
        let h = self.canvas.height() - 2 * self.cfg.padding;
        (
            (w / self.cfg.cell_width).max(1),
            (h / self.cfg.cell_height).max(1),
        )
    }

    pub(crate) fn item_at(&self, x: f64, y: f64) -> Option<usize> {
        let c = self.px_cell(x, y);
        let st = self.st.borrow();
        if st.icons_hidden {
            return None;
        }
        st.items.iter().position(|i| i.cell == c)
    }

    pub(crate) fn refresh_selection_css(&self) {
        for it in &self.st.borrow().items {
            if it.selected {
                it.widget.add_css_class("selected");
            } else {
                it.widget.remove_css_class("selected");
            }
        }
    }

    pub(crate) fn selected_files(&self) -> Vec<(gio::File, String)> {
        self.st
            .borrow()
            .items
            .iter()
            .filter(|i| i.selected)
            .map(|i| (i.file.clone(), i.name.clone()))
            .collect()
    }

    pub(crate) fn save_positions(&self) {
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

    pub(crate) fn place_all(&self) {
        for it in &self.st.borrow().items {
            let (x, y) = self.cell_px(it.cell);
            self.canvas.move_(&it.widget, x, y);
        }
    }

    /// Re-read the folder and rebuild all icons.
    pub(crate) fn reload(&self) {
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

        let folder_texture = if infos
            .iter()
            .any(|info| info.file_type() == gio::FileType::Directory)
        {
            match render_folder_icon(&self.accent_color.borrow(), self.cfg.icon_size) {
                Ok(texture) => Some(texture),
                Err(error) => {
                    eprintln!("lunade: could not render custom folder icon: {error}");
                    None
                }
            }
        } else {
            None
        };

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
            let (widget, label, rename_editor, folder_icon) =
                build_item(info, &self.cfg, folder_texture.as_ref());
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
                label,
                rename_editor,
                folder_icon,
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
    pub(crate) fn reserve_cell(&self, name: &str) {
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
    pub(crate) fn drop_items(
        &self,
        anchor: usize,
        orig: Vec<(usize, (i32, i32))>,
        dx: f64,
        dy: f64,
    ) {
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

pub(crate) fn schedule_reload(app: &Rc<App>) {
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
