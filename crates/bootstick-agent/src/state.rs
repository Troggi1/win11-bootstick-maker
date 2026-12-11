use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentState {
    pub specialize_completed: bool,
    pub first_logon_completed: bool,
    pub completed_tasks: BTreeSet<String>,
    pub updated_at: Option<DateTime<Utc>>,
    /// Number of `first-logon` runs that ended with at least one failed task (drives the
    /// automatic retry at the next sign-in, see `report::decide_auto_retry`).
    #[serde(default)]
    pub failed_runs: u32,
}

impl AgentState {
    pub fn path_in(work_dir: &Path) -> PathBuf {
        work_dir.join("state.json")
    }

    pub fn load(work_dir: &Path) -> Self {
        let p = Self::path_in(work_dir);
        std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Saves state atomically via a temporary sibling file + `rename` so an abrupt reboot or
    /// power loss never leaves a half-written, unparseable `state.json`.
    pub fn save(&mut self, work_dir: &Path, dry_run: bool) {
        if dry_run {
            return;
        }
        self.updated_at = Some(Utc::now());
        let _ = std::fs::create_dir_all(work_dir);
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let target = Self::path_in(work_dir);
            let tmp = work_dir.join(format!("state.{}.tmp", std::process::id()));
            if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, &target).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }

    pub fn is_done(&self, task_id: &str) -> bool {
        self.completed_tasks.contains(task_id)
    }

    pub fn mark_done(&mut self, task_id: impl Into<String>) {
        self.completed_tasks.insert(task_id.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_atomically_without_leaving_temp_files() {
        let dir = std::env::temp_dir().join(format!("bootstick_state_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut st = AgentState::default();
        st.mark_done("tweak_dark-mode");
        st.save(&dir, false);

        assert!(AgentState::path_in(&dir).is_file());
        assert!(!dir.join(format!("state.{}.tmp", std::process::id())).exists());

        let reloaded = AgentState::load(&dir);
        assert!(reloaded.is_done("tweak_dark-mode"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
