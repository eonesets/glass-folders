# Glass Folders

English · [Русский](README.ru.md)

[![Latest release](https://img.shields.io/github/v/release/eonesets/glass-folders)](https://github.com/eonesets/glass-folders/releases/latest) [![Downloads](https://img.shields.io/github/downloads/eonesets/glass-folders/total)](https://github.com/eonesets/glass-folders/releases) [![CI](https://github.com/eonesets/glass-folders/actions/workflows/ci.yml/badge.svg)](https://github.com/eonesets/glass-folders/actions/workflows/ci.yml)

Phone-style folders for the Windows desktop.
Every folder on your desktop becomes a glass tile with app icons. Click it, and a panel opens with your shortcuts sorted into groups.

![Opening a folder](docs/media/en/open.gif)

## Why

A plain folder icon tells you nothing until you open it. On a phone, four small icons are enough to know what is inside. Glass Folders brings that to Windows.

## Features

**Tiles.** Each desktop folder becomes a tile that shows its most used apps. Resize it to see more icons, move it anywhere, snap it to a grid. Click an icon on the tile to launch the app right away.

![Tiles](docs/media/en/tiles.gif)

**Groups.** Inside a folder, shortcuts live in groups. Drag a shortcut to an empty spot to make a new group, name it, give it a color. Move and resize groups, and the rest make room.

![Groups](docs/media/en/groups.gif)

**Settings.** Hide names and labels for an icons-only look, pull groups to a corner, choose glass density and icon size.

![Settings](docs/media/en/settings.gif)

**Pin.** Keep a folder open on the desktop as a widget. Pinned folders collapse to a slim frame and wake when you point at them.

![Pin](docs/media/en/pin.gif)

**Notes and photos.** Pin Markdown notes (tables, task lists, links, TeX math, formatting toolbar) and photos right on the desktop. Create them from the `+` button in any folder or from the tray menu.

**Right-click a shortcut** (in a folder or on a tile) to rename it, change its icon, delete it, or uninstall the whole app. Uninstall finds the app's own uninstaller and asks first.

![Shortcut menu](docs/media/en/menu.gif)

**Drag shortcuts in and out.** Drop files or shortcuts from the desktop or File Explorer onto a tile or straight into a group (hold Ctrl to copy). Drag a shortcut out onto another folder's tile to move it there, or onto the free desktop to put it back.

![Drag out](docs/media/en/dragout.gif)

**Stays in sync.** Create, rename, or delete folders and shortcuts on the desktop while the app is running — tiles and open panels update automatically.

**Tray icon, autostart, and Win+D.** Toggle **Start with Windows** in settings or from the system tray menu. Tiles and pinned folders stay on your desktop even when you press **Win+D**.

**Smooth and fast.** Folders open instantly, even with hundreds of shortcuts. Animations follow your screen's refresh rate.

## Your files stay yours

There is no database. A tile is a real folder on your desktop, a group is a real subfolder inside it. Layout and colors are kept in a small hidden `.glassfolder.json` in each folder.
Close the app and you have the same plain folders as before. This holds even if the app crashes or is ended in Task Manager: a tiny helper process puts the folders back.

## Install

1. Download `glass-folders.zip` from [Releases](https://github.com/eonesets/glass-folders/releases/latest) and unzip it. Each release also ships `glass-folders.zip.sha256` if you want to verify the download.
2. Run `glass-folders.exe`.
3. To quit, right-click the tray icon and choose **Quit**, or open any folder → gear → **Quit app**.

Requirements: Windows 11 with Transparency effects on (Settings → Personalization → Colors).
The interface is in English and Russian (picked from your Windows language; switch it in settings). The exe is not signed, so Windows SmartScreen may ask you to confirm the first launch.
See [CHANGELOG.md](CHANGELOG.md) for what changed in each version.

## Light by design

Written in Rust with [Slint](https://slint.dev) and a small custom Win32 layer.
About 10 MB on disk, 20–30 MB of memory, no CPU use while idle.

## Build

Requirements: Windows 11 x64, [Rust](https://rustup.rs/) (stable, `rust-toolchain.toml` adds `rustfmt` and `clippy`),
and Visual Studio Build Tools with the **Desktop development with C++** workload.

```
cd app
cargo build --release   # -> app/target/release/glass-folders.exe
cargo test --release    # Rust unit tests
```

Headless UI scenarios (safe to run while you work; the `testing` feature enables the `GF_*` test hooks):

```
cd app
cargo build --release --features testing
cd ..
powershell -File tests/ui/run.ps1
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the code map, guidelines and release process.

## License

[MIT](LICENSE)
