//! Linux (and other freedesktop.org systems). See docs/CLEANING_RULES.md for the reasoning.

use std::path::{Path, PathBuf};

use super::{env_dir, JunkKind, JunkSource, StartupSource};
use crate::scan::{Item, Removal};

pub const TRASH_NAME: &str = "Trash";
pub const JUNK_SUMMARY: &str = "App caches and thumbnails";
pub const TRASH_REMOVAL: Removal = Removal::Purge;
pub const LARGE_FILES_SKIP: &[&str] = &["snap"];

pub fn junk_sources(home: &Path) -> Vec<JunkSource> {
    vec![JunkSource {
        title: "User Cache Files",
        description: "Caches that apps keep in your cache folder. They are rebuilt when needed.",
        dir: env_dir("XDG_CACHE_HOME", home, ".cache"),
        kind: JunkKind::TopLevel,
        detail: "Cache folder",
        unselected_prefix: None,
    }]
}

/// Every freedesktop.org trash the user can see (home and mounted drives).
/// A bin entry's id is `<trash>/info/<name>.trashinfo`; its data is `<trash>/files/<name>`.
pub fn trash_items() -> Vec<Item> {
    super::bin_items(|t| {
        let info = PathBuf::from(&t.id);
        let name = info.file_stem().map(|s| s.to_owned()).unwrap_or_default();
        info.parent().and_then(Path::parent).map(|root| root.join("files").join(name)).unwrap_or_default()
    })
}

/// XDG autostart entries: one `.desktop` file per app started at login.
pub fn startup_source(home: &Path) -> StartupSource {
    StartupSource {
        dir: env_dir("XDG_CONFIG_HOME", home, ".config").join("autostart"),
        extension: "desktop",
        detail: "Starts when you log in",
    }
}

/// Linux apps are removed through the package manager, so Tidy has no Uninstaller here.
pub fn app_dirs(_home: &Path) -> Vec<PathBuf> {
    Vec::new()
}

pub fn config_dir(home: &Path) -> PathBuf {
    env_dir("XDG_CONFIG_HOME", home, ".config").join("tidy")
}
