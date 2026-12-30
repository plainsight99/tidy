# Cleaning rules

What Tidy scans on each operating system, what it selects for you, and how it removes things.
The folders are defined in `src/platform/<os>.rs` and the rules in `src/scan.rs`.

## General rules (all platforms)

- **Scope:** Tidy only touches the current user's folders. It never needs or asks for admin rights,
  and system-wide locations (`/Library/Logs`, `C:\Windows\Temp`, `/var/log`, …) are left alone.
- **Sizes** are the space a file takes on disk: allocated blocks on macOS and Linux, logical length
  on Windows. Symlinks are never followed. Sizes are shown in decimal units (1 MB = 1,000,000 bytes),
  as Finder and Explorer show them.
- **`.DS_Store`** files are never listed.
- **Removal:**
  - *Junk* (caches, logs, temp files, crash data) is **deleted for good**, since apps rebuild it.
  - *Trash* contents are **deleted for good**, because emptying the trash is the point.
  - *Large files, startup items and apps* are **moved to the system trash**, so a mistake can be undone.
- **Failures:** a file an app still holds open can't be removed. It's skipped and counted, and the
  finish screen says how many items failed. An item made of several files (a log folder) counts as
  failed if any one of them failed, but every file is still tried.
- **Selected by default:** junk and trash, yes. Large files, startup items and apps, never.

## Large Files (all platforms)

- Walks the home folder for **regular files of at least 52,428,800 bytes (50 MiB)**.
- Skips hidden entries (names starting with `.`), package-like folders that are really a single
  document (`.app`, `.photoslibrary`, `.xcodeproj`, `.git`, …), and build output (`node_modules`, `target`).
- Also skips some top-level home folders per OS (below).
- Stops after 400,000 entries so the scan always finishes.
- The **Last opened** filter (1 week, 1 month, 6 months, 1 year) uses the file's last access time.
  Files without one always show.

## Quick Clean reminder (all platforms)

Intervals: every 3 days (259,200 s), weekly (604,800 s), every 2 weeks (1,209,600 s) or monthly
(2,592,000 s). Weekly is the default when nothing is saved. When the interval has passed since the
last Quick Clean scan (or it has never run), the Quick Clean screen shows a note.

---

## macOS

| Group | Location | Rule |
|---|---|---|
| User Cache Files | `~/Library/Caches` | Each top-level entry is one item. Entries named `com.apple.*` are listed but **start unticked**, because they belong to macOS itself. |
| User Log Files | `~/Library/Logs` | Only files **larger than 10,240 bytes**. Smaller logs free almost nothing and are often still open. Grouped by top-level folder. |
| Xcode Junk | `~/Library/Developer/Xcode/DerivedData` | Each project folder is one item. Xcode rebuilds it on the next build. |
| Trash | `~/.Trash` and `/Volumes/*/.Trashes/<uid>` | Each entry is one item, deleted for good. |
| Startup Items | `~/Library/LaunchAgents/*.plist` | Per-user launch agents. |
| Applications | `/Applications`, `~/Applications` | Top-level `.app` bundles. |
| Large Files skip | `~/Library`, `~/Applications` | |

## Windows

| Group | Location | Rule |
|---|---|---|
| Temporary Files | `%TEMP%` | Each top-level entry is one item. Files still in use fail harmlessly and are reported. |
| Crash Dumps | `%LOCALAPPDATA%\CrashDumps` | Each dump is one item. |
| Error Reports | `%LOCALAPPDATA%\Microsoft\Windows\WER\ReportArchive` | Reports Windows already sent or archived. |
| Recycle Bin | All drives, via the Windows shell API | Each entry is one item and is purged from the bin. |
| Startup Items | `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup\*.lnk` | Startup-folder shortcuts. Registry `Run` keys and Task Manager startup entries are **not** listed. |
| Applications | not available | Windows apps are removed through their own uninstallers (Settings → Apps). |
| Large Files skip | `%USERPROFILE%\AppData` | |

## Linux (and other freedesktop.org desktops)

| Group | Location | Rule |
|---|---|---|
| User Cache Files | `$XDG_CACHE_HOME` (default `~/.cache`) | Each top-level entry is one item (this includes `thumbnails`). |
| Trash | Every freedesktop.org trash: `~/.local/share/Trash` and per-drive `.Trash-<uid>` | Each entry is one item. It's purged along with its `.trashinfo` file. |
| Startup Items | `$XDG_CONFIG_HOME/autostart/*.desktop` (default `~/.config/autostart`) | XDG autostart entries. systemd user units are **not** listed. |
| Applications | not available | Linux apps are removed through the package manager. |
| Large Files skip | `~/snap` | Plus every hidden folder, as on all platforms. |

## Not covered (by design)

- Anything that needs admin rights: system logs, system caches, other users' files.
- Malware scanning, app updates, duplicate finding, memory "cleaning".
- Browser data (history, cookies). These are personal data, not junk.
