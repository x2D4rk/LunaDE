# LunaDE

LunaDE is a lightweight desktop-icons layer for Linux Wayland sessions. It
shows icons from your Desktop folder above the wallpaper and below application
windows and panels.

## Features

- Drag icons to arrange them; their positions are saved between runs.
- Select multiple icons with rubber-band selection or Ctrl-click.
- Double-click an icon to open it.
- Right-click for common file actions, including creating, renaming, and
  moving items to the trash.
- Choose an accent color from the context menu and preview it live on the
  bundled folder icon without changing selection styling.
- Configure the displayed folder, icon size, grid spacing, and hidden-file
  visibility; optional GTK CSS can customize the appearance.

LunaDE uses the Wayland layer-shell protocol when the compositor supports it.
Otherwise, it falls back to a fullscreen window.

## Requirements

- Linux running a Wayland session.
- Rust and Cargo.
- GTK 4.12 or newer development files and `gtk4-layer-shell` development
  files. Install these with your distribution's package manager; package names
  vary between distributions.

## Build, install, and run

Clone the repository and build the optimized application:

```sh
git clone https://github.com/x2D4rk/LunaDE.git
cd LunaDE
cargo build --release
```

Run LunaDE from the project directory:

```sh
cargo run --release
```

Cargo compiles the application on the first run. Subsequent runs reuse the
build. You can also use `cargo run` while developing for a faster, unoptimized
build.

## Configuration

LunaDE displays your XDG Desktop folder by default, falling back to
`~/Desktop`. A TOML settings file can customize the folder, icon and label
sizes, grid-cell dimensions, padding, hidden-file visibility, and software
rendering. Software rendering is enabled by default to reduce GPU memory use;
set `software_renderer = false` in `~/.config/lunade/config.toml` to use the
GPU renderer instead. The folder icon tint is saved in
`~/.config/lunade/theme.toml`, while icon positions are saved automatically.
A GTK CSS file can provide additional styling.
