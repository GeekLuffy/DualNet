use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

fn default_cap_period() -> String {
    "daily".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AdapterUsage {
    #[serde(default)]
    pub day_key: String,
    #[serde(default)]
    pub month_key: String,
    #[serde(default)]
    pub daily_bytes: u64,
    #[serde(default)]
    pub monthly_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
}

impl AdapterUsage {
    pub fn rollover(&mut self, day: &str, month: &str) -> bool {
        let mut changed = false;
        if self.day_key != day {
            self.day_key = day.to_string();
            self.daily_bytes = 0;
            changed = true;
        }
        if self.month_key != month {
            self.month_key = month.to_string();
            self.monthly_bytes = 0;
            changed = true;
        }
        changed
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageStore {
    #[serde(default = "default_cap_period")]
    pub cap_period: String, // "daily" | "monthly"
    #[serde(default)]
    pub adapters: HashMap<String, AdapterUsage>,
}

impl Default for UsageStore {
    fn default() -> Self {
        Self {
            cap_period: default_cap_period(),
            adapters: HashMap::new(),
        }
    }
}

impl UsageStore {
    pub fn load(path: &Path) -> Self {
        let mut store: Self = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if store.cap_period != "monthly" {
            store.cap_period = "daily".to_string();
        }
        let (day, month) = current_day_month();
        store.rollover_all(&day, &month);
        store
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn rollover_all(&mut self, day: &str, month: &str) -> bool {
        let mut changed = false;
        for entry in self.adapters.values_mut() {
            if entry.rollover(day, month) {
                changed = true;
            }
        }
        changed
    }

    pub fn prior_bytes_for(&self, adapter: &str) -> u64 {
        self.adapters
            .get(adapter)
            .map(|u| {
                if self.cap_period == "monthly" {
                    u.monthly_bytes
                } else {
                    u.daily_bytes
                }
            })
            .unwrap_or(0)
    }

    pub fn prior_map(&self) -> HashMap<String, u64> {
        self.adapters
            .keys()
            .map(|k| (k.clone(), self.prior_bytes_for(k)))
            .collect()
    }

    pub fn add_delta(&mut self, adapter: &str, delta: u64, day: &str, month: &str) {
        let entry = self.adapters.entry(adapter.to_string()).or_default();
        entry.rollover(day, month);
        entry.daily_bytes = entry.daily_bytes.saturating_add(delta);
        entry.monthly_bytes = entry.monthly_bytes.saturating_add(delta);
        entry.total_bytes = entry.total_bytes.saturating_add(delta);
    }

    pub fn reset(&mut self, adapter: Option<&str>, day: &str, month: &str) {
        match adapter {
            Some(name) => {
                if let Some(entry) = self.adapters.get_mut(name) {
                    entry.day_key = day.to_string();
                    entry.month_key = month.to_string();
                    entry.daily_bytes = 0;
                    entry.monthly_bytes = 0;
                }
            }
            None => {
                for entry in self.adapters.values_mut() {
                    entry.day_key = day.to_string();
                    entry.month_key = month.to_string();
                    entry.daily_bytes = 0;
                    entry.monthly_bytes = 0;
                }
            }
        }
    }
}

/// Returns `(YYYY-MM-DD, YYYY-MM)` in local time on Windows (for local midnight rollover),
/// falling back to UTC civil date on non-Windows targets.
pub fn current_day_month() -> (String, String) {
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct SystemTimeWin {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLocalTime(st: *mut SystemTimeWin);
        }
        let mut st = SystemTimeWin {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        unsafe { GetLocalTime(&mut st) };
        if st.year >= 2000 && (1..=12).contains(&st.month) && (1..=31).contains(&st.day) {
            return (
                format!("{:04}-{:02}-{:02}", st.year, st.month, st.day),
                format!("{:04}-{:02}", st.year, st.month),
            );
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    civil_from_unix_secs(secs)
}

pub fn civil_from_unix_secs(secs: u64) -> (String, String) {
    let z = (secs / 86_400) as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (format!("{year:04}-{m:02}-{d:02}"), format!("{year:04}-{m:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_date_and_rollover_work() {
        assert_eq!(
            civil_from_unix_secs(1_700_000_000),
            ("2023-11-14".to_string(), "2023-11".to_string())
        );

        let mut store = UsageStore::default();
        store.add_delta("Wi-Fi 2", 500_000, "2026-12-11", "2026-12");
        assert_eq!(store.prior_bytes_for("Wi-Fi 2"), 500_000);

        // Next day in same month: daily resets, monthly & total persist.
        store.rollover_all("2026-12-12", "2026-12");
        assert_eq!(store.prior_bytes_for("Wi-Fi 2"), 0);
        store.cap_period = "monthly".to_string();
        assert_eq!(store.prior_bytes_for("Wi-Fi 2"), 500_000);

        // Next month: monthly also resets, total persists.
        store.rollover_all("2027-01-01", "2027-01");
        assert_eq!(store.prior_bytes_for("Wi-Fi 2"), 0);
        assert_eq!(store.adapters["Wi-Fi 2"].total_bytes, 500_000);
    }

    #[test]
    fn usage_store_persists_to_disk() {
        let dir = std::env::temp_dir().join(format!("dualnet_usage_test_{}", std::process::id()));
        let path = dir.join("usage.json");
        let mut store = UsageStore::default();
        let (d, m) = current_day_month();
        store.add_delta("Ethernet 2", 1_073_741_824, &d, &m);
        store.save(&path);

        let loaded = UsageStore::load(&path);
        assert_eq!(loaded.prior_bytes_for("Ethernet 2"), 1_073_741_824);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
