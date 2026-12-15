pub mod builder;
pub mod discovery;
pub mod eta;
pub mod iso;
pub mod partition;
pub mod safety;
pub mod silent;
pub mod verify;
pub mod volume_lock;
pub mod wim;

pub use builder::{
    build_bootstick, cleanup_stale_dism_staging_dirs, locate_agent_binary, BuildProgress,
    BuildSummary, BuildTarget,
};
pub use discovery::{list_usb_drives, UsbDriveInfo, EXTERNAL_DRIVE_WARN_BYTES};
pub use eta::{
    format_duration_compact, format_transfer_estimate, format_transfer_remaining,
    format_transfer_speed, TransferEstimate, TransferProgress, TransferRateEstimator,
};
pub use iso::{
    find_edition_by_id, inspect_windows_iso, BootloaderCertAuthority, BootloaderCertInfo,
    IsoEdition, IsoInspection,
};
pub use safety::{validate_usb_target, MIN_USB_SIZE_BYTES};

use crate::error::{BootstickError, Result};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const MIB: u64 = 1024 * 1024;
pub(crate) const GIB: u64 = 1024 * MIB;

pub(crate) fn to_gib(bytes: u64) -> f64 {
    bytes as f64 / GIB as f64
}

pub(crate) fn check_cancelled(cancel: &AtomicBool, msg: &str) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(BootstickError::UsbOperationFailed(msg.into()))
    } else {
        Ok(())
    }
}

// Without a UniqueId (WMI fallback) only the size can be compared: Win32_DiskDrive.Size is rounded down to whole
// cylinders (up to ~8 MB below Get-Disk.Size), so an exact comparison would reject every drive.
const PS_VERIFY_USB_DISK: &str = r#"$ErrorActionPreference = 'Stop'
$diskNum = [uint32]$env:BOOTSTICK_DISK_NUM
$expectedUid = "$($env:BOOTSTICK_UNIQUE_ID)".Trim()
$expectedSize = [uint64]($(if ($env:BOOTSTICK_DISK_SIZE) { $env:BOOTSTICK_DISK_SIZE } else { 0 }))
$disk = Get-Disk -Number $diskNum
if ($expectedUid -and "$($disk.UniqueId)".Trim() -ne $expectedUid) { throw "Safety abort: Disk $diskNum changed (was another USB drive plugged in?)." }
if (-not $expectedUid -and $expectedSize -gt 0 -and [math]::Abs([int64]$disk.Size - [int64]$expectedSize) -gt 16MB) { throw "Safety abort: Disk $diskNum size changed (was another USB drive plugged in?)." }
if ($disk.BusType -ne 'USB' -or $disk.IsSystem -or $disk.IsBoot) { throw "Safety abort: Disk $diskNum is not a safe removable USB drive." }"#;

pub(crate) fn run_verified_usb_ps(
    d: &UsbDriveInfo,
    body: &str,
    timeout: std::time::Duration,
    cancel: &AtomicBool,
) -> Result<String> {
    let (script, num, sz) = (
        format!("{PS_VERIFY_USB_DISK}\n{body}"),
        d.disk_number.to_string(),
        d.size_bytes.to_string(),
    );
    crate::system::ps::run_with_timeout_cancel(
        &script,
        &[
            ("BOOTSTICK_DISK_NUM", num.as_str()),
            ("BOOTSTICK_UNIQUE_ID", d.unique_id.trim()),
            ("BOOTSTICK_DISK_SIZE", sz.as_str()),
        ],
        timeout,
        Some(cancel),
    )
}

#[cfg(test)]
pub(crate) struct TestDir(pub std::path::PathBuf);
#[cfg(test)]
impl TestDir {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bootstick_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_script_tolerates_wmi_size_rounding_but_rejects_other_disks() {
        const GET_DISK: u64 = 31_457_280_000;
        const WMI: u64 = 31_453_470_720;
        let check = |uid: &str, expected: u64, bus: &str, is_system: bool| {
            // A function shadows the real cmdlet, so no actual disk is queried.
            let mock = format!("function Get-Disk($Number) {{ [pscustomobject]@{{ UniqueId='UID-1:HOST'; Size=[uint64]{GET_DISK}; BusType='{bus}'; IsSystem=${is_system}; IsBoot=$false }} }}");
            let size = expected.to_string();
            crate::system::ps::run(
                &format!("{mock}\n{PS_VERIFY_USB_DISK}\nWrite-Output 'verified'"),
                &[
                    ("BOOTSTICK_DISK_NUM", "2"),
                    ("BOOTSTICK_UNIQUE_ID", uid),
                    ("BOOTSTICK_DISK_SIZE", size.as_str()),
                ],
            )
            .map_err(|e| e.to_string())
        };
        for ok in [
            check("", WMI, "USB", false),
            check("", GET_DISK, "USB", false),
            check("UID-1:HOST", GET_DISK, "USB", false),
        ] {
            assert!(ok.as_ref().is_ok_and(|o| o.contains("verified")), "{ok:?}");
        }
        for (res, msg) in [
            (check("", 62_000_000_000, "USB", false), "size changed"),
            (check("", GET_DISK - 17 * MIB, "USB", false), "size changed"),
            (check("UID-2:HOST", GET_DISK, "USB", false), "changed"),
            (check("", WMI, "NVMe", false), "not a safe"),
            (check("", WMI, "USB", true), "not a safe"),
        ] {
            assert!(
                res.as_ref()
                    .is_err_and(|e| e.contains("Safety abort:") && e.contains(msg)),
                "{msg}: {res:?}"
            );
        }
    }
}
