//! macOS locations. See docs/CLEANING_RULES.md for the reasoning behind each one.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{JunkKind, JunkSource, StartupSource};
use crate::scan::{top_level_items, Item, Removal};

pub const TRASH_NAME: &str = "Trash";
pub const JUNK_SUMMARY: &str = "App caches, logs and Xcode leftovers";
pub const TRASH_REMOVAL: Removal = Removal::Delete;
pub const LARGE_FILES_SKIP: &[&str] = &["Library", "Applications"];

pub fn junk_sources(home: &Path) -> Vec<JunkSource> {
    vec![
        JunkSource {
            title: "User Cache Files",
            description: "Caches that apps keep to start faster. They pile up over time and are rebuilt when needed.",
            dir: home.join("Library/Caches"),
            kind: JunkKind::TopLevel,
            detail: "Cache folder",
            unselected_prefix: Some("com.apple."),
        },
        JunkSource {
            title: "User Log Files",
            description: "Records of app activity, only useful for debugging. Files over 10 KB are listed.",
            dir: home.join("Library/Logs"),
            kind: JunkKind::LogFiles,
            detail: "",
            unselected_prefix: None,
        },
        JunkSource {
            title: "Xcode Junk",
            description: "Build data and indexes Xcode makes for projects. It is rebuilt the next time you build.",
            dir: home.join("Library/Developer/Xcode/DerivedData"),
            kind: JunkKind::TopLevel,
            detail: "Derived data",
            unselected_prefix: None,
        },
    ]
}

/// `~/.Trash` plus the per-user trash folder on every mounted volume.
pub fn trash_items() -> Vec<Item> {
    let home = super::home();
    let mut items = top_level_items(&home.join(".Trash"), true, "In the Trash");
    let uid = std::fs::metadata(&home).map(|m| m.uid()).unwrap_or(501);
    let volumes = std::fs::read_dir("/Volumes").map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_else(|_| Vec::<PathBuf>::new());
    for vol in volumes {
        let name = vol.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        for mut item in top_level_items(&vol.join(".Trashes").join(uid.to_string()), true, "") {
            item.detail = format!("Trash on {name}");
            items.push(item);
        }
    }
    items
}

/// Per-user launch agents: one `.plist` per background helper started at login.
pub fn startup_source(home: &Path) -> StartupSource {
    StartupSource { dir: home.join("Library/LaunchAgents"), extension: "plist", detail: "Starts in the background when you log in" }
}

pub fn app_dirs(home: &Path) -> Vec<PathBuf> {
    vec![PathBuf::from("/Applications"), home.join("Applications")]
}

pub fn config_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Tidy")
}
