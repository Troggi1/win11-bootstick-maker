//! Temporary Windows Shell AutoPlay / AutoRun suppression during ISO mounts and USB
//! partitioning, with reference-counted nesting and crash-safe registry restoration.

use crate::system::{is_process_alive, registry};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, REG_VALUE_TYPE};

const AUTOPLAY_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers";
const AUTORUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

/// Captures the exact raw registry value type (`REG_VALUE_TYPE`) and bytes so non-DWORD
/// user values are restored losslessly; also deserializes legacy bare `u32` DWORD files.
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

/// Process-wide nesting state. Only the outermost guard records the user's original values and
/// only the last guard to drop restores them — regardless of nesting order or threads (e.g. an ISO
/// inspection running while a build is active). Registry access happens while the lock is held,
/// so a "last drop" and a "first activate" can never interleave.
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

/// RAII guard that temporarily suppresses Windows Shell AutoPlay / Explorer popup windows
/// while mounting ISOs and creating USB partitions, restoring the user's exact previous
/// registry values (raw type + bytes) when the last guard is dropped.
///
/// Persists a PID-tagged recovery file (`bootstick_autoplay_recovery.json`, backwards-compatible
/// with legacy bare `u32` recovery files) so even after a hard crash or power loss the next
/// startup restores AutoPlay automatically — while avoiding clobbering another live process's
/// active suppression.
///
/// Guards may be nested and used concurrently across threads.
pub struct AutoplaySuppressor {
    _private: (),
}

impl AutoplaySuppressor {
    /// Restores AutoPlay registry keys if a previous run terminated unexpectedly without dropping,
    /// leaving active recovery files owned by a still-running process untouched.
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

    /// Activates AutoPlay suppression until the returned guard (and any nested guards) are dropped.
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
                        // Another live Bootstick process owns the recovery file; suppress without
                        // overwriting its backup or prematurely restoring on our drop.
                        return (saved, false);
                    }
                    // Adopt the orphaned crash-recovery backup under our own PID so the user's
                    // original pre-crash values are restored when we finish.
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
        // Outer guard reads the real user values and suppresses.
        st.enter(|| (orig.clone(), true), |_, _| calls += 1);
        // Inner guard must NOT re-read (registry is already suppressed) nor suppress again.
        st.enter(
            || panic!("inner guard must not read the suppressed values"),
            |_, _| calls += 1,
        );
        assert_eq!(calls, 1);

        // Inner drop must not restore yet.
        st.leave(|o, _| restored.push(o.clone()));
        assert!(restored.is_empty());

        // Last drop restores exactly the user's original values.
        st.leave(|o, _| restored.push(o.clone()));
        assert_eq!(restored, vec![orig]);

        // Extra leave (defensive) must not underflow or restore twice.
        st.leave(|o, _| restored.push(o.clone()));
        assert_eq!(restored.len(), 1);
        assert_eq!(st.depth, 0);
    }

    #[test]
    fn deserializes_legacy_dword_recovery_state() {
        let legacy: AutoplayRecoveryState =
            serde_json::from_str(r#"{"prev_disable_autoplay":0,"prev_no_drive_autorun":null}"#)
                .unwrap();
        assert_eq!(legacy.owner_pid, 0);
        assert_eq!(
            legacy.prev_disable_autoplay,
            Some(SavedRegValue {
                ty: REG_DWORD.0,
                data: 0u32.to_le_bytes().into(),
            })
        );
        assert_eq!(legacy.prev_no_drive_autorun, None);
    }
}
