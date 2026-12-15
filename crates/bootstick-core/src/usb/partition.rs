//! GPT FAT32 partitioning and formatting of the target USB flash drive.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::error::{BootstickError, Result};
use crate::system::is_elevated;
use crate::usb::{
    discovery::UsbDriveInfo,
    run_verified_usb_ps,
    safety::{validate_usb_target, MIN_USB_SIZE_BYTES},
    volume_lock::dismount_usb_volumes,
};

const PARTITION_TIMEOUT: Duration = Duration::from_secs(10 * 60);

// VM-verified partitioning flow:
// - Single GPT FAT32 partition capped at 31,000 MB (Windows `Format-Volume` FAT32 limit) for
//   maximum UEFI compatibility across motherboards.
// - Runs `diskpart clean` + `convert gpt` under `ErrorActionPreference = 'Continue'` so a
//   non-terminating stderr error on slow sticks does not bypass the 5 s + `Update-Disk` retry.
// - Removes any auto-created MSR partition, formats the partition *before* assigning a drive
//   letter so Windows Explorer never flashes a "Format disk" dialog, then polls up to 5 s for
//   the drive letter and falls back to the volume GUID path (`\\?\Volume{...}\`) if unassigned.
const PREPARE_USB_PARTITIONS_BODY: &str = r#"if ($disk.IsReadOnly) { Set-Disk -Number $diskNum -IsReadOnly $false -ErrorAction SilentlyContinue }
if ($disk.IsOffline) { Set-Disk -Number $diskNum -IsOffline $false -ErrorAction SilentlyContinue }
$dpLines = @("select disk $diskNum", "clean", "convert gpt")
$ErrorActionPreference = 'Continue'
$dpOut = $dpLines | diskpart.exe 2>&1
$dpFailed = ($LASTEXITCODE -ne 0) -or (($dpOut -join ' ') -match 'not ready|nicht bereit')
if ($dpFailed) {
    Start-Sleep -Seconds 5; Update-Disk -Number $diskNum -ErrorAction SilentlyContinue
    $dpOut = $dpLines | diskpart.exe 2>&1
    $dpFailed = ($LASTEXITCODE -ne 0) -or (($dpOut -join ' ') -match 'not ready|nicht bereit')
}
$ErrorActionPreference = 'Stop'
if ($dpFailed) { throw "diskpart clean/convert gpt failed (exit code $LASTEXITCODE): $($dpOut -join ' ')" }
Start-Sleep -Milliseconds 900; Update-Disk -Number $diskNum -ErrorAction SilentlyContinue
Get-Partition -DiskNumber $diskNum -ErrorAction SilentlyContinue | Remove-Partition -Confirm:$false -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400
$free = (Get-Disk -Number $diskNum).LargestFreeExtent
$pBoot = if ($free -le 31000MB) { New-Partition -DiskNumber $diskNum -UseMaximumSize } else { New-Partition -DiskNumber $diskNum -Size 31000MB }
Start-Sleep -Milliseconds 300
$pBoot | Format-Volume -FileSystem FAT32 -NewFileSystemLabel 'WIN_SETUP' -Confirm:$false | Out-Null
$pBoot | Add-PartitionAccessPath -AssignDriveLetter -ErrorAction SilentlyContinue
$bootPath = $null
for ($i = 0; $i -lt 20 -and -not $bootPath; $i++) {
    Start-Sleep -Milliseconds 250
    $pNow = Get-Partition -DiskNumber $diskNum -PartitionNumber $pBoot.PartitionNumber -ErrorAction SilentlyContinue
    if ($pNow -and $pNow.DriveLetter) { $bootPath = "$($pNow.DriveLetter):\" }
}
if (-not $bootPath) {
    $vol = Get-Partition -DiskNumber $diskNum -PartitionNumber $pBoot.PartitionNumber -ErrorAction SilentlyContinue | Get-Volume -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($vol -and $vol.UniqueId) { $bootPath = $vol.UniqueId }
}
if (-not $bootPath) { throw "Could not resolve a valid volume path for the new USB partition." }
Write-Output $bootPath"#;

/// Formats and partitions the selected USB stick silently in the background as a single GPT FAT32
/// volume (`WIN_SETUP`, up to 31 GB — maximum UEFI compatibility across all motherboards),
/// returning the mounted root path (e.g. `E:\` or `\\?\Volume{...}\`).
///
/// Key UX and robustness safeguards:
/// - Re-verifies elevation, [`validate_usb_target`], and PowerShell-side disk identity (`UniqueId`
///   or 16 MB size tolerance, USB bus, non-system/non-boot) before modifying the disk.
/// - Locks and dismounts existing USB volumes via `FSCTL_LOCK_VOLUME` + `FSCTL_DISMOUNT_VOLUME`
///   first (reporting blocking apps via Restart Manager as best effort if locked).
/// - Retries `diskpart clean` once after 5 seconds + `Update-Disk` if the stick reports "device is not ready".
/// - Creates the partition without a drive letter first (`New-Partition` without `-AssignDriveLetter`)
///   and formats it while invisible to Windows Explorer to avoid Format popups.
/// - Enforces a bounded timeout (`PARTITION_TIMEOUT`) and cooperative cancellation via `cancel`.
pub fn prepare_usb_partitions(drive: &UsbDriveInfo, cancel: &AtomicBool) -> Result<PathBuf> {
    if !is_elevated() {
        return Err(BootstickError::AdminRequired(
            "Administrator privileges are required to partition and format the USB drive.".into(),
        ));
    }
    validate_usb_target(drive, MIN_USB_SIZE_BYTES)?;
    dismount_usb_volumes(drive, cancel)?;
    let stdout = run_verified_usb_ps(
        drive,
        PREPARE_USB_PARTITIONS_BODY,
        PARTITION_TIMEOUT,
        cancel,
    )
    .map_err(|e| match e {
        BootstickError::UsbOperationFailed(_) => e,
        other => BootstickError::UsbOperationFailed(format!("USB partitioning failed: {other}")),
    })?;
    let path = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .ok_or_else(|| {
            BootstickError::UsbOperationFailed(
                "USB partitioning returned an empty volume path.".into(),
            )
        })?;
    Ok(PathBuf::from(path))
}
