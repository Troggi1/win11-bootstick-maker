use crate::system::{is_process_alive, registry};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, REG_VALUE_TYPE};

const AUTOPLAY_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers";
const AUTORUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct SavedRegValue {
    ty: u32,
    data: Vec<u8>,
}

impl<'de> Deserialize<'de> for SavedRegValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Full { ty: u32, data: Vec<u8> },
            LegacyDword(u32),
        }
        Ok(match Raw::deserialize(d)? {
            Raw::Full { ty, data } => Self { ty, data },
            Raw::LegacyDword(v) => Self {
                ty: REG_DWORD.0,
                data: v.to_le_bytes().to_vec(),
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct AutoplayRecoveryState {
    #[serde(default)]
    owner_pid: u32,
    prev_disable_autoplay: Option<SavedRegValue>,
    prev_no_drive_autorun: Option<SavedRegValue>,
}

fn recovery_file() -> PathBuf {
    std::env::temp_dir().join("bootstick_autoplay_recovery.json")
}

struct SuppressionState {
    depth: usize,
    original: Option<AutoplayRecoveryState>,
    owns_file: bool,
}
static STATE: Mutex<SuppressionState> = Mutex::new(SuppressionState {
    depth: 0,
    original: None,
    owns_file: false,
});

impl SuppressionState {
    fn enter(
        &mut self,
        read_orig: impl FnOnce() -> (AutoplayRecoveryState, bool),
        suppress: impl FnOnce(&AutoplayRecoveryState, bool),
    ) {
        if self.depth == 0 {
            let (orig, owns) = read_orig();
            suppress(&orig, owns);
            (self.original, self.owns_file) = (Some(orig), owns);
        }
        self.depth += 1;
    }
    fn leave(&mut self, restore: impl FnOnce(&AutoplayRecoveryState, bool)) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 {
            if let Some(orig) = self.original.take() {
                restore(&orig, std::mem::take(&mut self.owns_file));
            }
        }
    }
}

pub struct AutoplaySuppressor {
    _private: (),
}

impl AutoplaySuppressor {
    pub fn recover_if_crashed() {
        let p = recovery_file();
        let Ok(raw) = std::fs::read_to_string(&p) else {
            return;
        };
        if let Ok(saved) = serde_json::from_str::<AutoplayRecoveryState>(&raw) {
            if saved.owner_pid != 0 && is_process_alive(saved.owner_pid) {
                return;
            }
            restore_registry(&saved);
        }
        let _ = std::fs::remove_file(&p);
    }

    pub fn activate() -> Self {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.enter(
            || {
                if let Ok(mut saved) = std::fs::read_to_string(recovery_file())
                    .ok()
                    .and_then(|s| serde_json::from_str::<AutoplayRecoveryState>(&s).ok())
                    .ok_or(())
                {
                    if saved.owner_pid != 0 && is_process_alive(saved.owner_pid) {
                        return (saved, false);
                    }
                    saved.owner_pid = std::process::id();
                    return (saved, true);
                }
                (read_registry(), true)
            },
            |orig, owns| {
                if owns {
                    if let Ok(j) = serde_json::to_string(orig) {
                        let _ = std::fs::write(recovery_file(), j);
                    }
                }
                let _ = registry::write_reg_dword(
                    HKEY_CURRENT_USER,
                    AUTOPLAY_KEY,
                    "DisableAutoplay",
                    1,
                );
                let _ = registry::write_reg_dword(
                    HKEY_CURRENT_USER,
                    AUTORUN_KEY,
                    "NoDriveTypeAutoRun",
                    0xFF,
                );
            },
        );
        Self { _private: () }
    }
}

impl Drop for AutoplaySuppressor {
    fn drop(&mut self) {
        let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.leave(|orig, owns| {
            if owns {
                restore_registry(orig);
                let _ = std::fs::remove_file(recovery_file());
            }
        });
    }
}

fn read_saved(k: &str, n: &str) -> Option<SavedRegValue> {
    registry::read_reg_raw(HKEY_CURRENT_USER, k, n).map(|(t, data)| SavedRegValue { ty: t.0, data })
}

fn restore_saved(k: &str, n: &str, prev: &Option<SavedRegValue>) {
    match prev {
        Some(v) => {
            let _ = registry::write_reg_raw(HKEY_CURRENT_USER, k, n, REG_VALUE_TYPE(v.ty), &v.data);
        }
        None => registry::delete_reg_value(HKEY_CURRENT_USER, k, n),
    }
}

fn read_registry() -> AutoplayRecoveryState {
    AutoplayRecoveryState {
        owner_pid: std::process::id(),
        prev_disable_autoplay: read_saved(AUTOPLAY_KEY, "DisableAutoplay"),
        prev_no_drive_autorun: read_saved(AUTORUN_KEY, "NoDriveTypeAutoRun"),
    }
}

fn restore_registry(orig: &AutoplayRecoveryState) {
    restore_saved(AUTOPLAY_KEY, "DisableAutoplay", &orig.prev_disable_autoplay);
    restore_saved(
        AUTORUN_KEY,
        "NoDriveTypeAutoRun",
        &orig.prev_no_drive_autorun,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_guards_keep_the_users_original_values() {
        let orig = AutoplayRecoveryState {
            owner_pid: 42,
            prev_disable_autoplay: Some(SavedRegValue {
                ty: 4,
                data: 0u32.to_le_bytes().into(),
            }),
            prev_no_drive_autorun: None,
        };
        let (mut st, mut calls, mut restored) = (
            SuppressionState {
                depth: 0,
                original: None,
                owns_file: false,
            },
            0,
            Vec::new(),
        );
        st.enter(|| (orig.clone(), true), |_, _| calls += 1);
        st.enter(|| panic!("must not re-read"), |_, _| calls += 1);
        assert_eq!(calls, 1);
        st.leave(|o, _| restored.push(o.clone()));
        assert!(restored.is_empty());
        st.leave(|o, _| restored.push(o.clone()));
        assert_eq!(restored, vec![orig]);
        st.leave(|o, _| restored.push(o.clone()));
        assert_eq!((restored.len(), st.depth), (1, 0));

        let legacy: AutoplayRecoveryState =
            serde_json::from_str(r#"{"prev_disable_autoplay":0,"prev_no_drive_autorun":null}"#)
                .unwrap();
        assert_eq!(
            (
                legacy.owner_pid,
                legacy.prev_disable_autoplay,
                legacy.prev_no_drive_autorun
            ),
            (
                0,
                Some(SavedRegValue {
                    ty: REG_DWORD.0,
                    data: 0u32.to_le_bytes().into()
                }),
                None
            )
        );
    }
}
