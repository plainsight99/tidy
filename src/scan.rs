//! Finding junk, large files, startup items and apps, and removing them.
//!
//! Scans run on a background thread and report progress over a channel ([`Msg`]).
//! Each scan returns [`Group`]s of [`Item`]s; the UI lets the user tick items,
//! then [`clean`] removes the ticked ones according to the group's [`Removal`].
//! The rules are described in docs/CLEANING_RULES.md; the folders come from [`crate::platform`].

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::SystemTime;

use crate::platform::{self, JunkKind, JunkSource};

/// A log file counts as junk only when it is larger than this (10 KB).
/// Smaller logs are usually still in use and free almost nothing.
pub const LOG_MIN_BYTES: u64 = 10_240;
/// Large Files lists regular files of at least this size (50 MiB).
pub const LARGE_FILE_MIN_BYTES: u64 = 50 * 1024 * 1024;
/// The large-file scan stops after checking this many entries, so it can't run for ever.
const LARGE_SCAN_LIMIT: usize = 400_000;
/// Folders that are really single documents or rebuildable build output; never entered.
const PACKAGE_EXT: &[&str] =
    &["app", "photoslibrary", "musiclibrary", "tvlibrary", "photolibrary", "xcodeproj", "xcworkspace", "framework", "bundle", "git"];
const BUILD_DIRS: &[&str] = &["node_modules", "target"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Removal {
    /// Deleted for good (regenerable junk, trash contents on macOS).
    Delete,
    /// Moved to the system trash (user files, apps, startup items), so it can be restored.
    ToTrash,
    /// Windows and Linux: purged from the system bin. The item's `paths` hold bin ids.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Purge,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    /// Second line under the name (where it is, what it is).
    pub detail: String,
    /// Everything removed when this item is cleaned (one folder, or several log files).
    pub paths: Vec<PathBuf>,
    pub size: u64,
    /// Last access time, for the "last opened" filter.
    pub accessed: Option<SystemTime>,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub title: String,
    pub description: String,
    pub items: Vec<Item>,
    pub removal: Removal,
    pub expanded: bool,
}

impl Group {
    pub fn size(&self) -> u64 {
        self.items.iter().map(|i| i.size).sum()
    }
    pub fn selected_size(&self) -> u64 {
        self.items.iter().filter(|i| i.selected).map(|i| i.size).sum()
    }
}

/// One kind of scan. A module runs one or more jobs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    Junk,
    Large,
    Startup,
    Apps,
}

/// Sent from the scan thread to the UI.
pub enum Msg {
    Progress { text: String },
    Done { job: Job, groups: Vec<Group> },
}

fn is_ds_store(p: &Path) -> bool {
    p.file_name().map(|n| n == ".DS_Store").unwrap_or(false)
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The entries of `dir`, sorted; empty if it can't be read.
fn children(dir: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(rd) => {
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            v.sort();
            v
        }
        Err(_) => Vec::new(),
    }
}

/// Space a single file takes on disk: allocated blocks on Unix, logical length on Windows.
fn file_bytes(md: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        md.blocks() * 512
    }
    #[cfg(not(unix))]
    {
        md.len()
    }
}

/// Size of everything under `p`. Symlinks are not followed.
pub fn disk_size(p: &Path) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(p) else { return 0 };
    let own = file_bytes(&md);
    if md.is_dir() {
        own + children(p).iter().map(|c| disk_size(c)).sum::<u64>()
    } else {
        own
    }
}

/// Every file under `dir` (recursively) for which `keep` holds, with its size.
fn files_where(dir: &Path, keep: &dyn Fn(&Path, &std::fs::Metadata) -> bool, out: &mut Vec<(PathBuf, u64)>) {
    for c in children(dir) {
        let Ok(md) = std::fs::symlink_metadata(&c) else { continue };
        if md.is_dir() {
            files_where(&c, keep, out);
        } else if md.is_file() && keep(&c, &md) {
            out.push((c, file_bytes(&md)));
        }
    }
}

/// One item per top-level entry of `dir` (skipping `.DS_Store` and empty entries), largest first.
pub fn top_level_items(dir: &Path, selected: bool, detail: &str) -> Vec<Item> {
    let mut items: Vec<Item> = children(dir)
        .into_iter()
        .filter(|p| !is_ds_store(p))
        .map(|p| {
            let size = disk_size(&p);
            Item { name: name_of(&p), detail: detail.to_string(), paths: vec![p], size, accessed: None, selected }
        })
        .filter(|i| i.size > 0)
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.size));
    items
}

/// Log files over [`LOG_MIN_BYTES`], one item per top-level entry of `dir`.
fn log_items(dir: &Path) -> Vec<Item> {
    let keep = |p: &Path, md: &std::fs::Metadata| !is_ds_store(p) && md.len() > LOG_MIN_BYTES;
    let mut items = Vec::new();
    for top in children(dir) {
        let mut files = Vec::new();
        match std::fs::symlink_metadata(&top) {
            Ok(md) if md.is_dir() => files_where(&top, &keep, &mut files),
            Ok(md) if md.is_file() && keep(&top, &md) => files.push((top.clone(), file_bytes(&md))),
            _ => {}
        }
        if files.is_empty() {
            continue;
        }
        items.push(Item {
            name: name_of(&top),
            detail: format!("{} log file{}", files.len(), plural(files.len())),
            size: files.iter().map(|f| f.1).sum(),
            paths: files.into_iter().map(|f| f.0).collect(),
            accessed: None,
            selected: true,
        });
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.size));
    items
}

fn junk_group(src: JunkSource) -> Group {
    let mut items = match src.kind {
        JunkKind::TopLevel => top_level_items(&src.dir, true, src.detail),
        JunkKind::LogFiles => log_items(&src.dir),
    };
    if let Some(prefix) = src.unselected_prefix {
        for item in items.iter_mut().filter(|i| i.name.starts_with(prefix)) {
            item.selected = false;
            item.detail = "System cache (not selected by default)".into();
        }
    }
    Group { title: src.title.into(), description: src.description.into(), items, removal: Removal::Delete, expanded: false }
}

fn send(tx: &Sender<Msg>, text: impl Into<String>) {
    let _ = tx.send(Msg::Progress { text: text.into() });
}

pub fn scan_junk(tx: &Sender<Msg>) -> Vec<Group> {
    let mut groups: Vec<Group> = platform::junk_sources(&platform::home())
        .into_iter()
        .map(|src| {
            send(tx, src.title);
            junk_group(src)
        })
        .collect();
    send(tx, platform::TRASH_NAME);
    groups.push(Group {
        title: platform::TRASH_NAME.into(),
        description: format!("Everything already in your {}. Emptying it removes these files for good.", platform::TRASH_NAME),
        items: platform::trash_items(),
        removal: platform::TRASH_REMOVAL,
        expanded: false,
    });
    groups
}

pub fn scan_large(tx: &Sender<Msg>) -> Vec<Group> {
    let home = platform::home();
    let mut found = Vec::new();
    let mut seen = 0usize;
    let mut stack = vec![home.clone()];
    'walk: while let Some(dir) = stack.pop() {
        for c in children(&dir) {
            let n = name_of(&c);
            if n.starts_with('.') || (dir == home && platform::LARGE_FILES_SKIP.contains(&n.as_str())) {
                continue;
            }
            let Ok(md) = std::fs::symlink_metadata(&c) else { continue };
            seen += 1;
            if seen.is_multiple_of(2000) {
                send(tx, format!("{seen} files checked"));
            }
            if md.is_dir() {
                let ext = c.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if !PACKAGE_EXT.contains(&ext.as_str()) && !BUILD_DIRS.contains(&n.as_str()) {
                    stack.push(c);
                }
            } else if md.is_file() && md.len() >= LARGE_FILE_MIN_BYTES {
                let folder = c.parent().map(|p| p.strip_prefix(&home).unwrap_or(p).display().to_string()).unwrap_or_default();
                found.push(Item {
                    name: n,
                    detail: if folder.is_empty() { "Home".into() } else { folder },
                    size: md.len(),
                    accessed: md.accessed().ok(),
                    paths: vec![c],
                    selected: false,
                });
            }
            if seen > LARGE_SCAN_LIMIT {
                break 'walk;
            }
        }
    }
    found.sort_by_key(|i| std::cmp::Reverse(i.size));
    vec![Group {
        title: "Large Files".into(),
        description: format!(
            "Big files you may not need any more. Look them over before removing; they go to the {}.",
            platform::TRASH_NAME
        ),
        items: found,
        removal: Removal::ToTrash,
        expanded: true,
    }]
}

pub fn scan_startup(_tx: &Sender<Msg>) -> Vec<Group> {
    let src = platform::startup_source(&platform::home());
    let items = children(&src.dir)
        .into_iter()
        .filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case(src.extension)).unwrap_or(false))
        .map(|p| {
            let size = disk_size(&p);
            let label = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            Item { name: label, detail: src.detail.into(), paths: vec![p], size, accessed: None, selected: false }
        })
        .collect();
    vec![Group {
        title: "Startup Items".into(),
        description: "Helpers that apps set to start automatically. Removing ones you don't use can speed up login.".into(),
        items,
        removal: Removal::ToTrash,
        expanded: true,
    }]
}

pub fn scan_apps(tx: &Sender<Msg>) -> Vec<Group> {
    let mut items = Vec::new();
    for dir in platform::app_dirs(&platform::home()) {
        for p in children(&dir) {
            if p.extension().map(|e| e == "app").unwrap_or(false) {
                send(tx, name_of(&p));
                items.push(Item {
                    name: p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    detail: dir.display().to_string(),
                    size: disk_size(&p),
                    accessed: std::fs::metadata(&p).and_then(|m| m.accessed()).ok(),
                    paths: vec![p],
                    selected: false,
                });
            }
        }
    }
    items.sort_by_key(|i| i.name.to_lowercase());
    vec![Group {
        title: "Applications".into(),
        description: format!("Installed apps. Uninstalling moves the app to the {}.", platform::TRASH_NAME),
        items,
        removal: Removal::ToTrash,
        expanded: true,
    }]
}

pub fn run(job: Job, tx: &Sender<Msg>) -> Vec<Group> {
    match job {
        Job::Junk => scan_junk(tx),
        Job::Large => scan_large(tx),
        Job::Startup => scan_startup(tx),
        Job::Apps => scan_apps(tx),
    }
}

pub struct CleanReport {
    pub freed: u64,
    pub failed: usize,
}

fn remove(p: &Path, how: Removal) -> bool {
    match how {
        Removal::Delete => match std::fs::symlink_metadata(p) {
            Ok(md) if md.is_dir() => std::fs::remove_dir_all(p).is_ok(),
            Ok(_) => std::fs::remove_file(p).is_ok(),
            Err(_) => false,
        },
        Removal::ToTrash => trash::delete(p).is_ok(),
        Removal::Purge => unreachable!("bin entries are purged in bulk"),
    }
}

/// Removes every selected item; returns what was freed and how many items failed.
/// An item counts as failed if any one of its paths could not be removed.
pub fn clean(groups: &[Group]) -> CleanReport {
    let mut report = CleanReport { freed: 0, failed: 0 };
    for g in groups {
        let selected: Vec<&Item> = g.items.iter().filter(|i| i.selected).collect();
        let results: Vec<bool> = match g.removal {
            #[cfg(not(target_os = "macos"))]
            Removal::Purge => {
                let ids: Vec<PathBuf> = selected.iter().flat_map(|i| i.paths.iter().cloned()).collect();
                platform::purge_bin(&ids)
            }
            // Try every path of an item, even after one fails, so as much as possible is freed.
            how => selected.iter().map(|i| i.paths.iter().map(|p| remove(p, how)).fold(true, |a, b| a & b)).collect(),
        };
        for (item, ok) in selected.iter().zip(results) {
            if ok {
                report.freed += item.size;
            } else {
                report.failed += 1;
            }
        }
    }
    report
}

pub fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Bytes in decimal units, as Finder and Explorer show them.
pub fn human(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{bytes} bytes")
    }
}

/// "opened 3 days ago" style text for a last-access time.
pub fn ago(t: Option<SystemTime>) -> String {
    let Some(t) = t else { return String::new() };
    let Ok(d) = SystemTime::now().duration_since(t) else { return "just now".into() };
    let days = d.as_secs() / 86_400;
    match days {
        0 => "opened today".into(),
        1 => "opened yesterday".into(),
        2..=30 => format!("opened {days} days ago"),
        31..=364 => format!("opened {} months ago", days / 30),
        _ => format!("opened {} years ago", days / 365),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tidy-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn log_rule_keeps_only_files_over_10_kb() {
        let d = temp_dir("logs");
        std::fs::create_dir(d.join("App")).unwrap();
        std::fs::write(d.join("App/small.log"), vec![0u8; LOG_MIN_BYTES as usize]).unwrap();
        std::fs::write(d.join("App/big.log"), vec![0u8; LOG_MIN_BYTES as usize + 1]).unwrap();
        std::fs::write(d.join("tiny.log"), b"x").unwrap();
        let items = log_items(&d);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "App");
        assert_eq!(items[0].paths, vec![d.join("App/big.log")]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn unselected_prefix_starts_unticked() {
        let d = temp_dir("caches");
        std::fs::create_dir(d.join("com.apple.Safari")).unwrap();
        std::fs::write(d.join("com.apple.Safari/c"), b"data").unwrap();
        std::fs::create_dir(d.join("org.example")).unwrap();
        std::fs::write(d.join("org.example/c"), b"data").unwrap();
        std::fs::write(d.join(".DS_Store"), b"data").unwrap();
        let g = junk_group(JunkSource {
            title: "t",
            description: "d",
            dir: d.clone(),
            kind: JunkKind::TopLevel,
            detail: "",
            unselected_prefix: Some("com.apple."),
        });
        let picked: Vec<(&str, bool)> = g.items.iter().map(|i| (i.name.as_str(), i.selected)).collect();
        assert!(picked.contains(&("com.apple.Safari", false)));
        assert!(picked.contains(&("org.example", true)));
        assert_eq!(picked.len(), 2, ".DS_Store is never listed");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn delete_removes_selected_items_only() {
        let d = temp_dir("clean");
        std::fs::write(d.join("a"), b"a").unwrap();
        std::fs::write(d.join("b"), b"b").unwrap();
        let mut g = junk_group(JunkSource { title: "t", description: "d", dir: d.clone(), kind: JunkKind::TopLevel, detail: "", unselected_prefix: None });
        g.items.iter_mut().for_each(|i| i.selected = i.name == "a");
        let report = clean(&[g]);
        assert_eq!(report.failed, 0);
        assert!(!d.join("a").exists() && d.join("b").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Read-only: runs the real scans on this machine and prints what they found.
    #[test]
    fn scans_run_without_removing_anything() {
        let (tx, _rx) = std::sync::mpsc::channel();
        for job in [Job::Junk, Job::Startup] {
            for g in run(job, &tx) {
                println!("{:<20} {:>4} items {:>10}  selected {}", g.title, g.items.len(), human(g.size()), human(g.selected_size()));
            }
        }
    }

    #[test]
    fn human_uses_decimal_units() {
        assert_eq!(human(10_240), "10 KB");
        assert_eq!(human(52_428_800), "52.4 MB");
        assert_eq!(human(999), "999 bytes");
    }
}
