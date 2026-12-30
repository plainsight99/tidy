# Tidy

A small disk cleaner for **macOS, Windows and Linux**, written in pure Rust.

Tidy is a native desktop app: one compiled binary per platform, with the UI drawn by
[egui](https://github.com/emilk/egui) through OpenGL. There is no Electron, no browser engine
and no web view, and the app needs no runtime. The release binary is about 7 MB.

![Tidy's Quick Clean screen](docs/screenshot.png)

## What it does

| Module | What it finds | How it removes it |
|---|---|---|
| **Quick Clean** | Runs Cleanup, Large Files and Startup Items in one scan | Cleans whatever is ticked across all three |
| **Cleanup** | Caches, logs, temp files and the contents of the trash | Deleted for good (it is all regenerable or already thrown away) |
| **Large Files** | Files of 50 MiB or more in your home folder, filterable by last-opened date | Moved to the trash, so it can be undone |
| **Startup Items** | Per-user helpers that start at login | Moved to the trash |
| **Applications** (macOS only) | Installed `.app` bundles and their sizes | Moved to the trash |

Nothing is removed without a confirmation. Junk that's safe to delete starts ticked. Your own files,
startup items and apps always start unticked. A reminder in the sidebar suggests running
Quick Clean again every 3 days, weekly, every 2 weeks or monthly.

Exactly which folders are scanned on each OS, and why, is in **[docs/CLEANING_RULES.md](docs/CLEANING_RULES.md)**.

## Build and run

You need a [Rust toolchain](https://rustup.rs) (stable, 1.95 or newer, as required by egui 0.37).

```sh
cargo run --release          # build and start
cargo test                   # unit tests (one test runs the real scans read-only)
cargo build --release        # binary in target/release/tidy (tidy.exe on Windows)
```

### Platform notes

- **macOS**: nothing extra is needed. Tidy only reads your own folders and never asks for admin rights.
  For full coverage of `~/Library`, you may need to grant Full Disk Access in System Settings → Privacy & Security.
- **Windows**: builds with the MSVC toolchain (the default). Release builds are GUI apps, so no console window opens.
- **Linux**: build on Linux with the default `x86_64-unknown-linux-gnu` target. At runtime Tidy needs
  OpenGL and either X11 or Wayland. To build, install the windowing headers, e.g. on Debian/Ubuntu:
  ```sh
  sudo apt install libxkbcommon-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libgl1-mesa-dev
  ```
  Don't use a static `musl` build for the desktop app: the window system libraries are loaded at runtime.

### Command-line flags

| Flag | Effect |
|---|---|
| `--screenshot <file.png>` | Opens without taking focus, saves one frame to `file.png`, then quits. Used for docs and automated checks; no settings are saved. |

## Project layout

```
src/
  main.rs            window setup, --screenshot flag
  ui.rs              all screens: sidebar, intro, scanning, results, confirm, done
  scan.rs            portable scan + clean engine (rules, sizes, removal)
  reminder.rs        Quick Clean reminder setting
  platform/
    mod.rs           shared types; trash handling for Windows/Linux
    macos.rs         macOS folders
    windows.rs       Windows folders
    linux.rs         Linux / freedesktop.org folders
docs/
  ARCHITECTURE.md    how the pieces fit together
  CLEANING_RULES.md  what is scanned on each OS and why
```

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains the threading model, the module/phase state
machine, and how to add a platform or a new kind of scan.

## Dependencies

| Crate | Why |
|---|---|
| `eframe` (egui) | Native window + immediate-mode UI over OpenGL (`glow`), X11 and Wayland on Linux |
| `trash` | Moves files to the system trash; lists and empties the Recycle Bin / freedesktop Trash |
| `image` | Encodes the `--screenshot` PNG |
| `winit` (macOS only) | Lets `--screenshot` open without stealing focus |

## Settings

Tidy stores only the reminder setting, as a small text file:

| OS | Path |
|---|---|
| macOS | `~/Library/Application Support/Tidy/reminder.txt` |
| Windows | `%APPDATA%\Tidy\reminder.txt` |
| Linux | `$XDG_CONFIG_HOME/tidy/reminder.txt` (default `~/.config/tidy/`) |

## License

[MIT](LICENSE)
