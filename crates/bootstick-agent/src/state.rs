use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentState {
    pub specialize_completed: bool,
    pub first_logon_completed: bool,
    pub completed_tasks: BTreeSet<String>,
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub failed_runs: u32,
}

impl AgentState {
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join("state.json")
    }
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(Self::path_in(dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn is_done(&self, id: &str) -> bool {
        self.completed_tasks.contains(id)
    }
    pub fn mark_done(&mut self, id: impl Into<String>) {
        self.completed_tasks.insert(id.into());
    }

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
        assert!(
            AgentState::path_in(&dir).is_file()
                && !dir
                    .join(format!("state.{}.tmp", std::process::id()))
                    .exists()
                && AgentState::load(&dir).is_done("tweak_dark-mode")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
