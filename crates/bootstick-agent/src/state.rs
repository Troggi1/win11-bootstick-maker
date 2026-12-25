//! Persistent idempotency state (`state.json`) tracking completed phases,
//! completed task IDs, and automatic retry attempts across reboots.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const RETRY_PAUSE: Duration = Duration::from_millis(100);

/// Persistent agent progress stored in `<work_dir>/state.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentState {
    pub specialize_completed: bool,
    pub first_logon_completed: bool,
    pub completed_tasks: BTreeSet<String>,
    pub updated_at: Option<DateTime<Utc>>,
    /// Number of `first-logon` runs that ended with at least one unfinished task (drives the
    /// automatic retry at the next sign-in; see `report::decide_auto_retry`).
    #[serde(default)]
    pub failed_runs: u32,
    /// Settings the user switched on later with "Bootstick Setup".
    #[serde(default)]
    pub added_tweaks: BTreeSet<String>,
    /// The taskbar was tidied once; from then on it belongs to the user.
    #[serde(default)]
    pub taskbar_done: bool,
    /// The Start menu tiles were tidied once; from then on they belong to the user.
    #[serde(default)]
    pub start_menu_done: bool,
    /// Apps that already got their desktop shortcut; a deleted one never comes back.
    #[serde(default)]
    pub desktop_icons: BTreeSet<String>,
    /// Whether Windows was activated at the end of the setup; `None` if nobody looked.
    #[serde(default)]
    pub windows_active: Option<bool>,
    /// Location requests of apps are held back while they are being installed.
    #[serde(default)]
    pub location_requests_paused: bool,
    /// The setup is finished and Bootstick is on its way off this PC.
    #[serde(default)]
    pub leaving: bool,
}

impl AgentState {
    /// Returns the `state.json` path inside `dir`.
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join("state.json")
    }

    /// Loads saved state from `dir`, falling back to a fresh default if missing or unreadable.
    pub fn load(dir: &Path) -> Self {
        let read = || std::fs::read_to_string(Self::path_in(dir));
        // A virus scanner can hold the file for a moment.
        let text = read().or_else(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                return Err(e);
            }
            std::thread::sleep(RETRY_PAUSE);
            read()
        });
        text.ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Returns `true` if `id` was already recorded as completed in a prior step or run.
    pub fn is_done(&self, id: &str) -> bool {
        self.completed_tasks.contains(id)
    }

    /// Records `id` as completed so subsequent retries skip it.
    pub fn mark_done(&mut self, id: impl Into<String>) {
        self.completed_tasks.insert(id.into());
    }

    /// Saves state atomically via a temporary sibling file + `rename` so an abrupt reboot or
    /// power loss never leaves a half-written, unparseable `state.json`.
    pub fn save(&mut self, dir: &Path, dry_run: bool) {
        if dry_run {
            return;
        }
        self.updated_at = Some(Utc::now());
        let _ = std::fs::create_dir_all(dir);
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = dir.join(format!("state.{}.tmp", std::process::id()));
            // Written to the disk before it replaces the old file, so a power cut cannot empty it.
            let written = std::fs::File::create(&tmp).and_then(|mut f| {
                f.write_all(json.as_bytes())?;
                f.sync_all()
            });
            let saved = written.is_ok()
                && (0..5).any(|n| {
                    if n > 0 {
                        std::thread::sleep(RETRY_PAUSE);
                    }
                    std::fs::rename(&tmp, Self::path_in(dir)).is_ok()
                });
            if !saved {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_atomically_without_leaving_temp_files() {
        let dir = std::env::temp_dir().join(format!("bootstick_state_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut st = AgentState::default();
        st.mark_done("tweak_dark-mode");
        st.save(&dir, false);

        assert!(AgentState::path_in(&dir).is_file());
        assert!(!dir
            .join(format!("state.{}.tmp", std::process::id()))
            .exists());
        assert!(AgentState::load(&dir).is_done("tweak_dark-mode"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
