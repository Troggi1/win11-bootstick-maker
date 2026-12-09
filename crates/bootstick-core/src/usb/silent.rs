use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
struct AutoplayRecoveryState {
    prev_disable_autoplay: Option<u32>,
    prev_no_drive_autorun: Option<u32>,
}

fn recovery_file_path() -> PathBuf {
    std::env::temp_dir().join("bootstick_autoplay_recovery.json")
}

/// RAII guard that temporarily suppresses Windows Shell AutoPlay / Explorer popup windows
/// while mounting ISOs and creating USB partitions, restoring the user's exact previous
/// registry state automatically on drop — AND persisting a recovery file so even after a
/// hard crash or power loss the next startup restores AutoPlay automatically.
pub struct AutoplaySuppressor {
    #[cfg(windows)]
    prev_disable_autoplay: Option<u32>,
    #[cfg(windows)]
    prev_no_drive_autorun: Option<u32>,
}

impl AutoplaySuppressor {
    /// Restores AutoPlay registry keys if a previous run terminated unexpectedly without dropping.
    pub fn recover_if_crashed() {
        let path = recovery_file_path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(saved) = serde_json::from_str::<AutoplayRecoveryState>(&raw) {
                #[cfg(windows)]
                {
                    restore_hkcu_dword(
                        r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers",
                        "DisableAutoplay",
                        saved.prev_disable_autoplay,
                    );
                    restore_hkcu_dword(
                        r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
                        "NoDriveTypeAutoRun",
                        saved.prev_no_drive_autorun,
                    );
                }
                #[cfg(not(windows))]
                let _ = saved;
            }
            let _ = std::fs::remove_file(&path);
        }
    }

    pub fn activate() -> Self {
        #[cfg(windows)]
        {
            let prev_disable_autoplay = read_hkcu_dword(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers",
                "DisableAutoplay",
            );
            let prev_no_drive_autorun = read_hkcu_dword(
                r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
                "NoDriveTypeAutoRun",
            );

            // Persist recovery state only if no outer suppressor already wrote one
            let rec_path = recovery_file_path();
            if !rec_path.is_file() {
                if let Ok(json) = serde_json::to_string(&AutoplayRecoveryState {
                    prev_disable_autoplay,
                    prev_no_drive_autorun,
                }) {
                    let _ = std::fs::write(&rec_path, json);
                }
            }

            let _ = write_hkcu_dword(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers",
                "DisableAutoplay",
                1,
            );
            let _ = write_hkcu_dword(
                r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
                "NoDriveTypeAutoRun",
                0xFF,
            );

            Self {
                prev_disable_autoplay,
                prev_no_drive_autorun,
            }
        }
        #[cfg(not(windows))]
        {
            Self {}
        }
    }
}

impl Drop for AutoplaySuppressor {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            restore_hkcu_dword(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers",
                "DisableAutoplay",
                self.prev_disable_autoplay,
            );
            restore_hkcu_dword(
                r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer",
                "NoDriveTypeAutoRun",
                self.prev_no_drive_autorun,
            );
            let _ = std::fs::remove_file(recovery_file_path());
        }
    }
}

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
