//! Where things live on each operating system.
//!
//! `scan.rs` knows *how* to find and remove things; this module says *where* to look.
//! Each OS file (`macos.rs`, `windows.rs`, `linux.rs`) exposes the same set of items,
//! and exactly one of them is compiled in. Supporting another OS means adding one file.
//!
//! Every OS module provides:
//!
//! | Item | Meaning |
//! |---|---|
//! | `TRASH_NAME` | What the OS calls its trash ("Trash", "Recycle Bin") |
//! | `JUNK_SUMMARY` | One line describing the junk sources, for the Cleanup intro |
//! | `LARGE_FILES_SKIP` | Top-level home folders the large-file scan never enters |
//! | `junk_sources(home)` | Folders whose contents are safe-to-delete junk |
//! | `trash_items()` | What is currently in the trash, and how to empty it |
//! | `startup_source(home)` | The folder holding per-user startup entries |
//! | `app_dirs(home)` | Folders of installed apps; empty means no Uninstaller on this OS |
//! | `config_dir(home)` | Where Tidy keeps its own settings |

use std::path::PathBuf;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(all(unix, not(target_os = "macos")))]
mod linux;
#[cfg(all(unix, not(target_os = "macos")))]
pub use linux::*;

/// How the contents of a junk folder become list items.
pub enum JunkKind {
    /// Each top-level entry is one item (a cache folder, a temp file, a crash dump).
    TopLevel,
    /// Only files larger than [`crate::scan::LOG_MIN_BYTES`], grouped by top-level entry.
    /// Used for macOS `~/Library/Logs`; Windows and Linux have no per-user log folder like it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    LogFiles,
}

/// One folder of junk, shown as one group in Cleanup.
pub struct JunkSource {
    pub title: &'static str,
    pub description: &'static str,
    pub dir: PathBuf,
    pub kind: JunkKind,
    /// Second line shown under each item.
    pub detail: &'static str,
    /// Items whose name starts with this prefix are listed but start unticked,
    /// e.g. the operating system's own caches.
    pub unselected_prefix: Option<&'static str>,
}

/// A folder of per-user startup entries (one file per entry).
pub struct StartupSource {
    pub dir: PathBuf,
    /// File extension of an entry, without the dot.
    pub extension: &'static str,
    /// Second line shown under each item.
    pub detail: &'static str,
}

/// The current user's home folder.
pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// Reads an environment variable as a path, falling back to `home/default`.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn env_dir(var: &str, home: &std::path::Path, default: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home.join(default))
}

/// Windows and Linux: the trash is read and emptied through the `trash` crate,
/// which speaks the Recycle Bin shell API and the freedesktop.org Trash spec.
/// `data_path` maps a bin entry to the file on disk, so its real size can be measured.
#[cfg(not(target_os = "macos"))]
fn bin_items(data_path: fn(&trash::TrashItem) -> PathBuf) -> Vec<crate::scan::Item> {
    use crate::scan::{disk_size, Item};
    let Ok(list) = trash::os_limited::list() else { return Vec::new() };
    let mut items: Vec<Item> = list
        .into_iter()
        .map(|t| {
            let measured = disk_size(&data_path(&t));
            let size = if measured > 0 {
                measured
            } else {
                trash::os_limited::metadata(&t).ok().and_then(|m| m.size.size()).unwrap_or(0)
            };
            Item {
                name: t.name.to_string_lossy().into_owned(),
                detail: format!("From {}", t.original_parent.display()),
                // For bin entries the "path" is the bin's own id, used to purge it.
                paths: vec![PathBuf::from(&t.id)],
                size,
                accessed: None,
                selected: true,
            }
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.size));
    items
}

/// Windows and Linux: permanently removes the bin entries with these ids.
/// Returns whether each one was removed, in the same order.
#[cfg(not(target_os = "macos"))]
pub fn purge_bin(ids: &[PathBuf]) -> Vec<bool> {
    let list = trash::os_limited::list().unwrap_or_default();
    ids.iter()
        .map(|id| match list.iter().find(|t| t.id == id.as_os_str()) {
            Some(t) => trash::os_limited::purge_all([t]).is_ok(),
            None => false,
        })
        .collect()
}
