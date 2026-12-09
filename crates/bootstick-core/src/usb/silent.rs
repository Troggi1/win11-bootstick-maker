use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const AUTOPLAY_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers";
const AUTORUN_POLICY_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct AutoplayRecoveryState {
    prev_disable_autoplay: Option<u32>,
    prev_no_drive_autorun: Option<u32>,
}

fn recovery_file_path() -> PathBuf {
    std::env::temp_dir().join("bootstick_autoplay_recovery.json")
}

/// Process-wide nesting state. Only the OUTERMOST guard records the user's original values and
/// only the LAST guard to drop restores them — regardless of nesting order or threads (e.g. an ISO
/// inspection running while a build is active). Registry access happens while the lock is held,
/// so a "last drop" and a "first activate" can never interleave.
struct SuppressionState {
    depth: usize,
    original: Option<AutoplayRecoveryState>,
}

static STATE: Mutex<SuppressionState> = Mutex::new(SuppressionState {
    depth: 0,
    original: None,
});

impl SuppressionState {
    fn enter(
        &mut self,
        read_original: impl FnOnce() -> AutoplayRecoveryState,
        suppress: impl FnOnce(&AutoplayRecoveryState),
    ) {
        if self.depth == 0 {
            let original = read_original();
            suppress(&original);
            self.original = Some(original);
        }
        self.depth += 1;
    }

    fn leave(&mut self, restore: impl FnOnce(&AutoplayRecoveryState)) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 {
            if let Some(original) = self.original.take() {
                restore(&original);
            }
        }
    }
}

/// RAII guard that temporarily suppresses Windows Shell AutoPlay / Explorer popup windows
/// while mounting ISOs and creating USB partitions, restoring the user's exact previous
/// registry state when the last guard is dropped — AND persisting a recovery file so even after a
/// hard crash or power loss the next startup restores AutoPlay automatically.
///
/// Guards may be nested and used from several threads. Separate processes are not coordinated
/// (the recovery file is only written if none exists yet).
pub struct AutoplaySuppressor {
    _private: (),
}

impl AutoplaySuppressor {
    /// Restores AutoPlay registry keys if a previous run terminated unexpectedly without dropping.
    pub fn recover_if_crashed() {
        let path = recovery_file_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(saved) = serde_json::from_str::<AutoplayRecoveryState>(&raw) {
                restore_registry(&saved);
            }
            let _ = std::fs::remove_file(&path);
        }
    }

    pub fn activate() -> Self {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        state.enter(read_registry, |original| {
            // Persist recovery state only if no other process already wrote one
            let rec_path = recovery_file_path();
            if !rec_path.is_file() {
                if let Ok(json) = serde_json::to_string(original) {
                    let _ = std::fs::write(&rec_path, json);
                }
            }
            suppress_registry();
        });
        Self { _private: () }
    }
}

impl Drop for AutoplaySuppressor {
    fn drop(&mut self) {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        state.leave(|original| {
            restore_registry(original);
            let _ = std::fs::remove_file(recovery_file_path());
        });
    }
}

#[cfg(windows)]
fn read_registry() -> AutoplayRecoveryState {
    AutoplayRecoveryState {
        prev_disable_autoplay: read_hkcu_dword(AUTOPLAY_KEY, "DisableAutoplay"),
        prev_no_drive_autorun: read_hkcu_dword(AUTORUN_POLICY_KEY, "NoDriveTypeAutoRun"),
    }
}

#[cfg(windows)]
fn suppress_registry() {
    let _ = write_hkcu_dword(AUTOPLAY_KEY, "DisableAutoplay", 1);
    let _ = write_hkcu_dword(AUTORUN_POLICY_KEY, "NoDriveTypeAutoRun", 0xFF);
}

#[cfg(windows)]
fn restore_registry(original: &AutoplayRecoveryState) {
    restore_hkcu_dword(AUTOPLAY_KEY, "DisableAutoplay", original.prev_disable_autoplay);
    restore_hkcu_dword(AUTORUN_POLICY_KEY, "NoDriveTypeAutoRun", original.prev_no_drive_autorun);
}

#[cfg(not(windows))]
fn read_registry() -> AutoplayRecoveryState {
    AutoplayRecoveryState {
        prev_disable_autoplay: None,
        prev_no_drive_autorun: None,
    }
}

#[cfg(not(windows))]
fn suppress_registry() {}

#[cfg(not(windows))]
fn restore_registry(_original: &AutoplayRecoveryState) {}

#[cfg(windows)]
fn read_hkcu_dword(subkey: &str, name: &str) -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };

    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let mut val = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok { Some(val) } else { None }
    }
}

#[cfg(windows)]
fn write_hkcu_dword(subkey: &str, name: &str, value: u32) -> Result<(), ()> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_DWORD, REG_OPTION_NON_VOLATILE,
    };

    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return Err(());
        }
        let bytes = value.to_le_bytes();
        let ok = RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_DWORD, Some(&bytes)).is_ok();
        let _ = RegCloseKey(hkey);
        if ok { Ok(()) } else { Err(()) }
    }
}

#[cfg(windows)]
fn restore_hkcu_dword(subkey: &str, name: &str, prev: Option<u32>) {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    };

    if let Some(v) = prev {
        let _ = write_hkcu_dword(subkey, name, v);
        return;
    }

    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
        .is_ok()
        {
            let _ = RegDeleteValueW(hkey, PCWSTR(name_w.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_guards_keep_the_users_original_values() {
        let user_values = AutoplayRecoveryState {
            prev_disable_autoplay: Some(0),
            prev_no_drive_autorun: None,
        };
        let mut st = SuppressionState { depth: 0, original: None };
        let mut suppress_calls = 0;
        let mut restored = Vec::new();

        // Outer guard reads the real user values and suppresses
        st.enter(|| user_values, |_| suppress_calls += 1);
        // Inner guard must NOT re-read (registry is already suppressed) nor suppress again
        st.enter(|| panic!("inner guard must not read the suppressed values"), |_| suppress_calls += 1);
        assert_eq!(suppress_calls, 1);

        // Inner drop must not restore yet
        st.leave(|o| restored.push(*o));
        assert!(restored.is_empty());

        // Last drop restores exactly the user's original values
        st.leave(|o| restored.push(*o));
        assert_eq!(restored, vec![user_values]);

        // Extra leave (defensive) must not underflow or restore twice
        st.leave(|o| restored.push(*o));
        assert_eq!(restored.len(), 1);
        assert_eq!(st.depth, 0);
    }
}
