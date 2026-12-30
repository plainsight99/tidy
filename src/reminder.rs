//! Quick Clean reminder: how often to suggest running Quick Clean again.
//!
//! The setting is a tiny `key=value` text file in the platform's config folder
//! (see [`crate::platform::config_dir`]). The reminder is an in-app note on the
//! Quick Clean screen, not a system notification.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Interval {
    ThreeDays,
    Weekly,
    Biweekly,
    Monthly,
}

impl Interval {
    pub const ALL: [Interval; 4] = [Interval::ThreeDays, Interval::Weekly, Interval::Biweekly, Interval::Monthly];

    /// Seconds between reminders: 259200, 604800, 1209600, 2592000.
    pub fn seconds(self) -> u64 {
        match self {
            Interval::ThreeDays => 3 * 86_400,
            Interval::Weekly => 7 * 86_400,
            Interval::Biweekly => 14 * 86_400,
            Interval::Monthly => 30 * 86_400,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Interval::ThreeDays => "Every 3 days",
            Interval::Weekly => "Weekly",
            Interval::Biweekly => "Every 2 weeks",
            Interval::Monthly => "Monthly",
        }
    }
    fn raw(self) -> u8 {
        Interval::ALL.iter().position(|i| *i == self).unwrap() as u8
    }
    /// Missing or unknown values fall back to weekly.
    fn from_raw(v: Option<u8>) -> Interval {
        v.and_then(|v| Interval::ALL.get(v as usize).copied()).unwrap_or(Interval::Weekly)
    }
}

pub struct Reminder {
    pub enabled: bool,
    pub interval: Interval,
    pub last_run: Option<u64>,
}

fn file() -> PathBuf {
    crate::platform::config_dir(&crate::platform::home()).join("reminder.txt")
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Reminder {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(file()).unwrap_or_default();
        let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()));
        Reminder {
            enabled: get("enabled=").map(|v| v != "false").unwrap_or(true),
            interval: Interval::from_raw(get("interval=").and_then(|v| v.parse().ok())),
            last_run: get("last_run=").and_then(|v| v.parse().ok()),
        }
    }

    pub fn save(&self) {
        let path = file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut text = format!("enabled={}\ninterval={}\n", self.enabled, self.interval.raw());
        if let Some(t) = self.last_run {
            text.push_str(&format!("last_run={}\n", t));
        }
        let _ = std::fs::write(path, text);
    }

    pub fn mark_run(&mut self) {
        self.last_run = Some(now_secs());
        self.save();
    }

    /// A short note for the Quick Clean screen when it's time to run it again.
    pub fn due_message(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        match self.last_run {
            None => Some("You haven't run Quick Clean yet. One scan covers junk, large files and startup items.".into()),
            Some(t) => {
                let elapsed = now_secs().saturating_sub(t);
                if elapsed >= self.interval.seconds() {
                    let days = elapsed / 86_400;
                    Some(format!("It's been {} day{} since your last Quick Clean. Time for another one.", days, crate::scan::plural(days as usize)))
                } else {
                    None
                }
            }
        }
    }

    pub fn last_run_text(&self) -> String {
        match self.last_run {
            None => "Never run".into(),
            Some(t) => {
                let days = now_secs().saturating_sub(t) / 86_400;
                match days {
                    0 => "Last run today".into(),
                    1 => "Last run yesterday".into(),
                    d => format!("Last run {} days ago", d),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_and_weekly_default() {
        let secs: Vec<u64> = Interval::ALL.iter().map(|i| i.seconds()).collect();
        assert_eq!(secs, vec![259_200, 604_800, 1_209_600, 2_592_000]);
        assert_eq!(Interval::from_raw(None), Interval::Weekly);
        assert_eq!(Interval::from_raw(Some(9)), Interval::Weekly);
    }
}
