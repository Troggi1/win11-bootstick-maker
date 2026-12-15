use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_MORE_DATA, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME};
use windows::Win32::System::RestartManager::{
    RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
    RM_PROCESS_INFO,
};
use windows::Win32::System::IO::DeviceIoControl;

use crate::error::{BootstickError, Result};
use crate::system::{to_wide_z, utf16_z_to_string, OwnedHandle};
use crate::usb::{check_cancelled, discovery::UsbDriveInfo, run_verified_usb_ps};

const FALLBACK_HINT: &str =
    "Please close all programs and File Explorer windows accessing the USB drive and try again.";

fn query_current_drive_letters(d: &UsbDriveInfo, cancel: &AtomicBool) -> Result<Vec<String>> {
    const BODY: &str = r#"@(Get-Partition -DiskNumber $diskNum -ErrorAction SilentlyContinue | Where-Object { $_.DriveLetter } | ForEach-Object { "$($_.DriveLetter)" }) -join "`n""#;
    match run_verified_usb_ps(d, BODY, Duration::from_secs(30), cancel) {
        Ok(out) => Ok(parse_drive_letters(&out)),
        Err(err) => {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(err);
            }
            let msg = err.to_string();
            if msg.contains("Safety abort:") {
                Err(BootstickError::UsbSafetyViolation(msg))
            } else {
                Ok(parse_drive_letters(&d.drive_letters.join("\n")))
            }
        }
    }
}

fn parse_drive_letters(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for c in raw
        .lines()
        .map(|l| l.trim().trim_end_matches(['\\', ':']).to_ascii_uppercase())
    {
        if c.len() == 1 && c.bytes().all(|b| b.is_ascii_alphabetic()) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

fn retry_until_ok(
    attempts: usize,
    delay: Duration,
    cancel: &AtomicBool,
    mut op: impl FnMut() -> bool,
) -> Result<bool> {
    let n = attempts.max(1);
    for i in 0..n {
        check_cancelled(cancel, "Operation cancelled by user.")?;
        if op() {
            return Ok(true);
        }
        if i + 1 < n && !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    Ok(false)
}

pub fn dismount_usb_volumes(drive: &UsbDriveInfo, cancel: &AtomicBool) -> Result<()> {
    for l in query_current_drive_letters(drive, cancel)? {
        let w = to_wide_z(format!(r"\\.\{l}:"));
        let Ok(h) = (unsafe {
            CreateFileW(
                PCWSTR(w.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }) else {
            continue;
        };
        if h == INVALID_HANDLE_VALUE {
            continue;
        }
        let (handle, mut ret) = (OwnedHandle(h), 0u32);
        if !retry_until_ok(5, Duration::from_secs(1), cancel, || unsafe {
            DeviceIoControl(
                handle.0,
                FSCTL_LOCK_VOLUME,
                None,
                0,
                None,
                0,
                Some(&mut ret),
                None,
            )
            .is_ok()
        })? {
            drop(handle);
            return Err(BootstickError::UsbOperationFailed(format_lock_error(
                &l,
                &find_blocking_apps(&format!(r"{l}:\")),
            )));
        }
        unsafe {
            let _ = DeviceIoControl(
                handle.0,
                FSCTL_DISMOUNT_VOLUME,
                None,
                0,
                None,
                0,
                Some(&mut ret),
                None,
            );
        }
    }
    Ok(())
}

fn find_blocking_apps(root: &str) -> Vec<String> {
    fn collect(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if out.len() >= 64 {
            return;
        }
        let Ok(es) = std::fs::read_dir(dir) else {
            return;
        };
        for p in es.flatten().map(|e| e.path()) {
            if out.len() >= 64 {
                break;
            }
            if p.is_file() {
                out.push(p);
            } else if depth > 0 && p.is_dir() {
                collect(&p, depth - 1, out);
            }
        }
    }
    let mut files = Vec::new();
    collect(Path::new(root), 2, &mut files);
    if files.is_empty() {
        return Vec::new();
    }
    let wide: Vec<_> = files.iter().map(to_wide_z).collect();
    let ptrs: Vec<_> = wide.iter().map(|w| PCWSTR(w.as_ptr())).collect();
    unsafe {
        let (mut sess, mut key, mut names) =
            (0u32, [0u16; (CCH_RM_SESSION_KEY + 1) as usize], Vec::new());
        if RmStartSession(&mut sess, 0, PWSTR(key.as_mut_ptr())).is_err() {
            return names;
        }
        if RmRegisterResources(sess, Some(&ptrs), None, None).is_ok() {
            let (mut need, mut cnt, mut rsn) = (0u32, 0u32, 0u32);
            if RmGetList(sess, &mut need, &mut cnt, None, &mut rsn) == ERROR_MORE_DATA && need > 0 {
                let mut infos = vec![RM_PROCESS_INFO::default(); need as usize];
                cnt = need;
                if RmGetList(
                    sess,
                    &mut need,
                    &mut cnt,
                    Some(infos.as_mut_ptr()),
                    &mut rsn,
                )
                .is_ok()
                {
                    for app in infos
                        .iter()
                        .take(cnt as usize)
                        .filter_map(|i| utf16_z_to_string(&i.strAppName))
                    {
                        if !names.contains(&app) {
                            names.push(app);
                        }
                    }
                }
            }
        }
        let _ = RmEndSession(sess);
        names
    }
}

fn format_lock_error(l: &str, blockers: &[String]) -> String {
    if blockers.is_empty() {
        format!("USB volume {l}: is currently in use by another program. {FALLBACK_HINT}")
    } else {
        format!(
            "USB volume {l}: is currently in use by: {}. {FALLBACK_HINT}",
            blockers.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_letters_formats_errors_and_retries_until_ok_or_cancel() {
        assert!(
            format_lock_error("E", &["Notepad".into(), "7-Zip".into()]).contains("Notepad, 7-Zip")
                && format_lock_error("E", &[]).contains("volume E:")
        );
        assert_eq!(
            parse_drive_letters("e:\r\nF:\\\n  e \ninvalid\n\nG"),
            vec!["E", "F", "G"]
        );
        assert!(parse_drive_letters("").is_empty());
        let (cancel, mut calls, mut fails) = (AtomicBool::new(false), 0, 0);
        assert!(
            retry_until_ok(5, Duration::ZERO, &cancel, || {
                calls += 1;
                calls >= 3
            })
            .unwrap()
                && calls == 3
        );
        assert!(
            !retry_until_ok(5, Duration::ZERO, &cancel, || {
                fails += 1;
                false
            })
            .unwrap()
                && fails == 5
        );
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(retry_until_ok(5, Duration::ZERO, &cancel, || true).is_err());
    }
}
