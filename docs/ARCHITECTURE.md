# Architecture

Tidy is about 1,600 lines of Rust in five parts:

```
main.rs ──► ui.rs ──► scan.rs ──► platform/{macos,windows,linux}.rs
               │
               └──► reminder.rs ──► platform::config_dir
```

## Why egui

The goal is a real native binary on three operating systems from one codebase, without bundling a
browser. egui is an immediate-mode GUI: every frame, `ui.rs` describes the whole window from the
current state, and `eframe` draws it with OpenGL through `winit`. This means:

- No retained widget tree to keep in sync. State lives in plain structs (`App`, `ModuleState`).
- The same code and the same look on every OS. The trade-off is that controls are drawn by egui
  rather than being AppKit / Win32 / GTK widgets.
- A redraw happens only on input, or every 16 ms while a scan or clean is running.

## UI state machine (`ui.rs`)

Each sidebar `Module` has its own `ModuleState` with a `Phase`:

```
Intro ──Scan──► Scanning ──results──► Results ──confirm──► Cleaning ──► Done ──► Intro
                                         └──Start Over──► Intro
```

- **Jobs:** a module runs one or more `scan::Job`s (`Junk`, `Large`, `Startup`, `Apps`).
  `Module::owner_of(job)` says which module's results a job fills in.
- **Quick Clean** runs three jobs and puts each result into its owner module (Cleanup, Large Files,
  Startup Items). Its own screen is a summary of those three. Its **Run** button cleans what is
  ticked in all three.
- **Availability:** `Module::available()` hides a module that does nothing on this OS
  (today only Applications, which is macOS-only).

## Threads

The UI thread never touches the disk for scanning or cleaning:

1. `App::start_scan` spawns a thread that calls `scan::run(job, &tx)` for each job.
   Scans send `Msg::Progress` while walking and `Msg::Done { job, groups }` at the end.
2. `App::start_clean` clones the ticked groups and spawns a thread that calls `scan::clean`,
   which sends back a `CleanReport { freed, failed }`.
3. Every frame, `App::poll` drains both channels without blocking and moves phases forward.

There is no shared mutable state between threads, only channels.

## Scan engine (`scan.rs`)

- A scan returns `Vec<Group>`. A `Group` is one card in the results list (title, description,
  `Removal` mode, items). An `Item` is one checkbox row and may cover several paths: a log item
  holds every log file over 10 KB inside one folder.
- `Removal` decides what `clean` does:
  - `Delete`: `remove_dir_all` / `remove_file`.
  - `ToTrash`: `trash::delete`, so the file can be restored.
  - `Purge` (Windows and Linux only): the item's paths are bin ids, and `platform::purge_bin`
    empties them through `trash::os_limited`.
- Nothing in `scan.rs` names an OS folder. It asks `platform` for them.

## Platform layer (`platform/`)

`platform/mod.rs` compiles in exactly one of `macos.rs`, `windows.rs` or `linux.rs` and re-exports
it. Each file provides the same items: `TRASH_NAME`, `JUNK_SUMMARY`, `TRASH_REMOVAL`,
`LARGE_FILES_SKIP`, `junk_sources`, `trash_items`, `startup_source`, `app_dirs` and `config_dir`.

A junk folder is described as data (`JunkSource`): its title, its folder, `JunkKind::TopLevel`
(each entry is one item) or `JunkKind::LogFiles` (only files over 10 KB), and an optional prefix
for entries that start unticked.

### Adding a platform

1. Copy `platform/linux.rs` to `platform/<os>.rs` and fill in the folders.
2. Add the `#[cfg(target_os = "<os>")] mod …; pub use …::*;` pair in `platform/mod.rs`.
3. `cargo clippy --all-targets --target <triple>` must pass with no warnings.

### Adding a junk folder

Add a `JunkSource` to that OS's `junk_sources()`. It shows up in Cleanup and Quick Clean with no UI changes.

## Tests

`cargo test` runs:

- Rule tests on throwaway folders in the temp dir: the 10 KB log cutoff, `.DS_Store` skipping,
  unticked prefixes, and that `clean` removes only ticked items.
- `scans_run_without_removing_anything`: runs the real Junk and Startup scans on this machine and
  prints a summary. It never removes anything.
- Reminder intervals and the weekly default.

CI (`.github/workflows/ci.yml`) runs clippy, the tests and a release build on macOS, Windows and Linux.
