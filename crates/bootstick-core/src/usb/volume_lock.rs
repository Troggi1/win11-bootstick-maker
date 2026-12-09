//! Locks and dismounts existing volumes on a USB drive before partitioning (`FSCTL_LOCK_VOLUME` +
//! `FSCTL_DISMOUNT_VOLUME`). If a volume cannot be locked, uses the Windows Restart Manager API
//! (`rstrtmgr.dll`) as **best effort** to identify applications holding open files on the drive,
//! always paired with a general fallback hint (Restart Manager detects open file handles reliably
//! but may not report processes holding raw volume handles).

use std::time::Duration;

use crate::error::{BootstickError, Result};
use crate::system::ps;
use crate::usb::discovery::UsbDriveInfo;

const FALLBACK_HINT: &str =
    "Please close all programs and File Explorer windows accessing the USB drive and try again.";

/// Number of attempts and pause between `FSCTL_LOCK_VOLUME` tries (handles transient Defender /
/// Explorer / indexer locks without immediately failing the build).
const LOCK_RETRY_ATTEMPTS: usize = 5;
const LOCK_RETRY_DELAY: Duration = Duration::from_secs(1);

const QUERY_DISK_DRIVE_LETTERS_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$diskNum = [uint32]$env:BOOTSTICK_DISK_NUM
$expectedUid = $env:BOOTSTICK_UNIQUE_ID
$disk = Get-Disk -Number $diskNum
if ($expectedUid -and $disk.UniqueId -and $disk.UniqueId.Trim() -ne $expectedUid.Trim()) {
    throw "Safety abort: Disk $diskNum changed (was another USB drive plugged in?)."
}
if ($disk.BusType -ne 'USB' -or $disk.IsSystem -or $disk.IsBoot) {
    throw "Safety abort: Disk $diskNum is not a safe removable USB drive."
}
@(Get-Partition -DiskNumber $diskNum -ErrorAction SilentlyContinue |
    Where-Object { $_.DriveLetter } |
    ForEach-Object { "$($_.DriveLetter)" }) -join "`n"
"#;

/// Queries the currently mounted drive letters for `drive.disk_number` freshly from Windows
/// (instead of relying on potentially stale `drive.drive_letters` captured earlier in the UI).
/// Also re-verifies `UniqueId`, `BusType == USB`, and `!IsSystem && !IsBoot` before touching any
/// volume handle.
#[cfg(windows)]
fn query_current_drive_letters(drive: &UsbDriveInfo) -> Result<Vec<String>> {
    let disk_num = drive.disk_number.to_string();
    match ps::run(
        QUERY_DISK_DRIVE_LETTERS_SCRIPT,
        &[
            ("BOOTSTICK_DISK_NUM", disk_num.as_str()),
            ("BOOTSTICK_UNIQUE_ID", drive.unique_id.trim()),
        ],
    ) {
        Ok(stdout) => Ok(parse_drive_letters(&stdout)),
        Err(err) => {
            let msg = err.to_string();
            if msg.contains("Safety abort:") {
                Err(BootstickError::UsbSafetyViolation(msg))
            } else {
                // If PowerShell Storage cmdlets are unavailable, fall back to the letters already known.
                Ok(parse_drive_letters(&drive.drive_letters.join("\n")))
            }
        }
    }
}

fn parse_drive_letters(raw: &str) -> Vec<String> {
    let mut letters = Vec::new();
    for line in raw.lines() {
        let clean = line
            .trim()
            .trim_end_matches('\\')
            .trim_end_matches(':')
            .to_ascii_uppercase();
        if clean.len() == 1
            && clean.chars().all(|c| c.is_ascii_alphabetic())
            && !letters.contains(&clean)
        {
            letters.push(clean);
        }
    }
    letters
}

fn retry_until_ok<F>(attempts: usize, delay: Duration, mut op: F) -> bool
where
    F: FnMut() -> bool,
{
    let total = attempts.max(1);
    for attempt in 0..total {
        if op() {
            return true;
        }
        if attempt + 1 < total && !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    false
}

/// Attempts to cleanly lock and dismount every currently mounted drive letter on `drive` before
/// `diskpart clean` runs. Releases the volume handles immediately after dismounting so
/// `diskpart.exe` can access the disk without conflict.
pub fn dismount_usb_volumes(drive: &UsbDriveInfo) -> Result<()> {
    #[cfg(windows)]
    {
        let letters = query_current_drive_letters(drive)?;
        for letter in letters {
            lock_and_dismount_letter(&letter)?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = drive;
        Ok(())
    }
}

#[cfg(windows)]
fn lock_and_dismount_letter(letter: &str) -> Result<()> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Ioctl::{FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME};
    use windows::Win32::System::IO::DeviceIoControl;

    let vol_device = format!(r"\\.\{letter}:");
    let mut wide: Vec<u16> = vol_device.encode_utf16().collect();
    wide.push(0);

    unsafe {
        let handle = match CreateFileW(
            PCWSTR(wide.as_ptr()),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) {
            Ok(h) if h != INVALID_HANDLE_VALUE => h,
            // Volume may already be unmounted/raw; let diskpart handle it
            _ => return Ok(()),
        };

        let mut bytes_returned = 0u32;
        let lock_ok = retry_until_ok(LOCK_RETRY_ATTEMPTS, LOCK_RETRY_DELAY, || {
            DeviceIoControl(
                handle,
                FSCTL_LOCK_VOLUME,
                None,
                0,
                None,
                0,
                Some(&mut bytes_returned),
                None,
            )
            .is_ok()
        });

        if !lock_ok {
            let _ = CloseHandle(handle);
            let blockers = find_blocking_apps_best_effort(&format!(r"{letter}:\"));
            return Err(BootstickError::UsbOperationFailed(format_lock_error(
                letter, &blockers,
            )));
        }

        // Dismount flushes and invalidates file system handles cleanly; ignore error if already raw
        let _ = DeviceIoControl(
            handle,
            FSCTL_DISMOUNT_VOLUME,
            None,
            0,
            None,
            0,
            Some(&mut bytes_returned),
            None,
        );
        let _ = CloseHandle(handle);
    }

    Ok(())
}

/// Best-effort Restart Manager query against top-level files on the drive root (plus subdirectories
/// up to a small cap) so we can name apps holding open files on the USB stick.
#[cfg(windows)]
fn find_blocking_apps_best_effort(drive_root: &str) -> Vec<String> {
    use std::path::PathBuf;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::ERROR_MORE_DATA;
    use windows::Win32::System::RestartManager::{
        RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
        RM_PROCESS_INFO,
    };

    // Collect up to 64 files on the USB drive to probe with Restart Manager
    let mut files: Vec<PathBuf> = Vec::new();
    collect_sample_files(std::path::Path::new(drive_root), 2, 64, &mut files);
    if files.is_empty() {
        return Vec::new();
    }

    let wide_paths: Vec<Vec<u16>> = files
        .iter()
        .map(|p| {
            let mut w: Vec<u16> = p.to_string_lossy().encode_utf16().collect();
            w.push(0);
            w
        })
        .collect();
    let ptrs: Vec<PCWSTR> = wide_paths.iter().map(|w| PCWSTR(w.as_ptr())).collect();

    unsafe {
        let mut session = 0u32;
        let mut key_buf = [0u16; (CCH_RM_SESSION_KEY + 1) as usize];
        if RmStartSession(&mut session, 0, PWSTR(key_buf.as_mut_ptr())).is_err() {
            return Vec::new();
        }

        let mut names = Vec::new();
        if RmRegisterResources(session, Some(&ptrs), None, None).is_ok() {
            let mut needed = 0u32;
            let mut count = 0u32;
            let mut reboot_reasons = 0u32;
            let err = RmGetList(
                session,
                &mut needed,
                &mut count,
                None,
                &mut reboot_reasons,
            );
            if err == ERROR_MORE_DATA && needed > 0 {
                let mut infos = vec![RM_PROCESS_INFO::default(); needed as usize];
                count = needed;
                if RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    Some(infos.as_mut_ptr()),
                    &mut reboot_reasons,
                )
                .is_ok()
                {
                    for info in infos.iter().take(count as usize) {
                        let app_name = utf16_z(&info.strAppName);
                        if !app_name.is_empty() && !names.contains(&app_name) {
                            names.push(app_name);
                        }
                    }
                }
            }
        }

        let _ = RmEndSession(session);
        names
    }
}

#[cfg(windows)]
fn collect_sample_files(
    dir: &std::path::Path,
    depth: usize,
    limit: usize,
    out: &mut Vec<std::path::PathBuf>,
) {
    if out.len() >= limit {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= limit {
            break;
        }
        let path = entry.path();
        if path.is_file() {
            out.push(path);
        } else if depth > 0 && path.is_dir() {
            collect_sample_files(&path, depth - 1, limit, out);
        }
    }
}

#[cfg(windows)]
fn utf16_z(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}

fn format_lock_error(letter: &str, blockers: &[String]) -> String {
    if blockers.is_empty() {
        format!("USB volume {letter}: is currently in use by another program. {FALLBACK_HINT}")
    } else {
        format!(
            "USB volume {letter}: is currently in use by: {}. {FALLBACK_HINT}",
            blockers.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_lock_error_with_and_without_restart_manager_matches() {
        let with_apps = format_lock_error("E", &["Notepad".into(), "7-Zip".into()]);
        assert!(with_apps.contains("Notepad, 7-Zip"));
        assert!(with_apps.contains("Please close all programs"));

        let fallback = format_lock_error("E", &[]);
        assert!(fallback.contains("volume E:"));
        assert!(fallback.contains("Please close all programs"));
    }

    #[test]
    fn parses_fresh_drive_letters_and_deduplicates() {
        let parsed = parse_drive_letters("e:\r\nF:\\\n  e \ninvalid\n\nG");
        assert_eq!(parsed, vec!["E", "F", "G"]);
        assert!(parse_drive_letters("").is_empty());
    }

    #[test]
    fn retry_until_ok_retries_transient_failures_up_to_limit() {
        let mut calls = 0usize;
        assert!(retry_until_ok(5, Duration::ZERO, || {
            calls += 1;
            calls >= 3
        }));
        assert_eq!(calls, 3);

        let mut fail_calls = 0usize;
        assert!(!retry_until_ok(5, Duration::ZERO, || {
            fail_calls += 1;
            false
        }));
        assert_eq!(fail_calls, 5);
    }
}
