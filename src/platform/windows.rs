//! Windows locations. See docs/CLEANING_RULES.md for the reasoning behind each one.

use std::path::{Path, PathBuf};

use super::{env_dir, JunkKind, JunkSource, StartupSource};
use crate::scan::{Item, Removal};

pub const TRASH_NAME: &str = "Recycle Bin";
pub const JUNK_SUMMARY: &str = "Temporary files, crash dumps and error reports";
pub const TRASH_REMOVAL: Removal = Removal::Purge;
pub const LARGE_FILES_SKIP: &[&str] = &["AppData"];

pub fn junk_sources(home: &Path) -> Vec<JunkSource> {
    let local = env_dir("LOCALAPPDATA", home, "AppData/Local");
    vec![
        JunkSource {
            title: "Temporary Files",
            description: "Files apps and installers leave in your temp folder. Ones still in use are skipped.",
            dir: std::env::temp_dir(),
            kind: JunkKind::TopLevel,
            detail: "Temporary file",
            unselected_prefix: None,
        },
        JunkSource {
            title: "Crash Dumps",
            description: "Memory snapshots saved when an app crashed, only useful for debugging.",
            dir: local.join("CrashDumps"),
            kind: JunkKind::TopLevel,
            detail: "Crash dump",
            unselected_prefix: None,
        },
        JunkSource {
            title: "Error Reports",
            description: "Windows Error Reporting files that were already sent or archived.",
            dir: local.join("Microsoft/Windows/WER/ReportArchive"),
            kind: JunkKind::TopLevel,
            detail: "Error report",
            unselected_prefix: None,
        },
    ]
}

/// The Recycle Bin of every drive. A bin entry's id is its path inside `$Recycle.Bin`.
pub fn trash_items() -> Vec<Item> {
    super::bin_items(|t| PathBuf::from(&t.id))
}

/// Shortcuts in the per-user Startup folder. Registry "Run" entries are not listed.
pub fn startup_source(home: &Path) -> StartupSource {
    StartupSource {
        dir: env_dir("APPDATA", home, "AppData/Roaming").join("Microsoft/Windows/Start Menu/Programs/Startup"),
        extension: "lnk",
        detail: "Starts when you sign in",
    }
}

/// Windows apps are removed through their own uninstallers, so Tidy has no Uninstaller here.
pub fn app_dirs(_home: &Path) -> Vec<PathBuf> {
    Vec::new()
}

pub fn config_dir(home: &Path) -> PathBuf {
    env_dir("APPDATA", home, "AppData/Roaming").join("Tidy")
}
