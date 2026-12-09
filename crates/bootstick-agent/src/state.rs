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

    pub fn save(&mut self, work_dir: &Path, dry_run: bool) {
        if dry_run {
            return;
        }
        self.updated_at = Some(Utc::now());
        let _ = std::fs::create_dir_all(work_dir);
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::path_in(work_dir), json);
        }
    }

    pub fn is_done(&self, task_id: &str) -> bool {
        self.completed_tasks.contains(task_id)
    }

    pub fn mark_done(&mut self, task_id: impl Into<String>) {
        self.completed_tasks.insert(task_id.into());
    }
}
