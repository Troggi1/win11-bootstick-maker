//! Persistent idempotency state (`state.json`) tracking completed phases,
//! completed task IDs, and automatic retry attempts across reboots.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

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
    /// The ad tiles were removed from the Start menu once; from then on it belongs to the user.
    #[serde(default)]
    pub start_menu_done: bool,
    /// The Windows page for startup apps was opened once.
    #[serde(default)]
    pub startup_apps_shown: bool,
}

impl AgentState {
    /// Returns the `state.json` path inside `dir`.
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join("state.json")
    }

    /// Loads saved state from `dir`, falling back to a fresh default if missing or unreadable.
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(Self::path_in(dir))
            .ok()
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
            if std::fs::write(&tmp, json).is_ok()
                && std::fs::rename(&tmp, Self::path_in(dir)).is_err()
            {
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
