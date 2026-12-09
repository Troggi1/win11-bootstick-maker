use std::path::PathBuf;

use serde::Deserialize;

use crate::error::{BootstickError, Result};
use crate::system::{is_elevated, ps};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::safety::{validate_usb_target, MIN_USB_SIZE_BYTES};
use crate::usb::volume_lock::dismount_usb_volumes;

#[derive(Debug, Clone)]
pub struct PreparedPartitions {
    /// Single FAT32 UEFI boot & setup partition root (e.g. `E:\` or `\\?\Volume{...}\`)
    pub boot_root: PathBuf,
    /// Same as `boot_root` on single-partition FAT32 sticks.
    pub data_root: PathBuf,
}

#[derive(Deserialize)]
struct PartitionPsOutput {
    boot_path: String,
    data_path: String,
}

const PREPARE_USB_PARTITIONS_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$diskNum = [uint32]$env:BOOTSTICK_DISK_NUM
$expectedUid = $env:BOOTSTICK_UNIQUE_ID
$useMaxFat32 = $env:BOOTSTICK_USE_MAX_FAT32 -eq '1'

$disk = Get-Disk -Number $diskNum
if ($expectedUid -and $disk.UniqueId -and $disk.UniqueId.Trim() -ne $expectedUid.Trim()) {
    throw "Safety abort: Disk $diskNum changed (was another USB drive plugged in?)."
}
if ($disk.BusType -ne 'USB' -or $disk.IsSystem -or $disk.IsBoot) {
    throw "Safety abort: Disk $diskNum is not a safe removable USB drive."
}
if ($disk.IsReadOnly) {
    Set-Disk -Number $diskNum -IsReadOnly $false -ErrorAction SilentlyContinue
}
if ($disk.IsOffline) {
    Set-Disk -Number $diskNum -IsOffline $false -ErrorAction SilentlyContinue
}

# Wipe partition table cleanly via diskpart (retry once if drive reports 'not ready')
$dpLines = @(
    "select disk $diskNum",
    "clean",
    "convert gpt"
)
$dpOut = $dpLines | diskpart.exe 2>&1
if ($LASTEXITCODE -ne 0 -or (($dpOut -join ' ') -match 'not ready|nicht bereit')) {
    Start-Sleep -Seconds 5
    Update-Disk -Number $diskNum -ErrorAction SilentlyContinue
    $dpOut = $dpLines | diskpart.exe 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "diskpart clean/convert gpt failed (exit code $LASTEXITCODE): $($dpOut -join ' ')"
    }
}

Start-Sleep -Milliseconds 900
Update-Disk -Number $diskNum -ErrorAction SilentlyContinue

# Remove any auto-created MSR partition so full space is cleanly available
Get-Partition -DiskNumber $diskNum -ErrorAction SilentlyContinue | Remove-Partition -Confirm:$false -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

$pBoot = if ($useMaxFat32) {
    New-Partition -DiskNumber $diskNum -UseMaximumSize
} else {
    New-Partition -DiskNumber $diskNum -Size 31000MB
}
Start-Sleep -Milliseconds 300
$pBoot | Format-Volume -FileSystem FAT32 -NewFileSystemLabel 'WIN_SETUP' -Confirm:$false | Out-Null
$pBoot | Add-PartitionAccessPath -AssignDriveLetter -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500

$pBoot = Get-Partition -DiskNumber $diskNum -PartitionNumber $pBoot.PartitionNumber
$bootPath = if ($pBoot.DriveLetter) { "$($pBoot.DriveLetter):\" } else { ($pBoot | Get-Volume).UniqueId }
if (-not $bootPath) {
    throw "Could not resolve a valid volume path for the new USB partition."
}
[PSCustomObject]@{ boot_path = $bootPath; data_path = $bootPath } | ConvertTo-Json -Compress
"#;

/// Formats and partitions the selected USB stick silently in the background as a single GPT FAT32
/// volume (`WIN_SETUP`, up to 31 GB — maximum UEFI compatibility across all motherboards).
///
/// Key UX & robustness safeguards:
/// - Locks and dismounts existing USB volumes via `FSCTL_LOCK_VOLUME` + `FSCTL_DISMOUNT_VOLUME`
///   first (reporting blocking apps via Restart Manager as best effort if locked).
/// - Retries `diskpart clean` once after 5 seconds + `Update-Disk` if the stick reports "device is not ready".
/// - Creates the partition WITHOUT a drive letter first (`New-Partition` without `-AssignDriveLetter`)
///   and formats it while invisible to Windows Explorer to avoid Format popups.
pub fn prepare_usb_partitions(drive: &UsbDriveInfo) -> Result<PreparedPartitions> {
    if !is_elevated() {
        return Err(BootstickError::AdminRequired(
            "Administrator privileges are required to partition and format the USB drive.".into(),
        ));
    }

    validate_usb_target(drive, MIN_USB_SIZE_BYTES)?;
    dismount_usb_volumes(drive)?;

    let disk_num = drive.disk_number.to_string();
    let max_fat32_bytes: u64 = 31_000 * 1024 * 1024;
    let use_max = if drive.size_bytes <= max_fat32_bytes {
        "1"
    } else {
        "0"
    };

    let parsed: PartitionPsOutput = ps::run_json(
        PREPARE_USB_PARTITIONS_SCRIPT,
        &[
            ("BOOTSTICK_DISK_NUM", disk_num.as_str()),
            ("BOOTSTICK_UNIQUE_ID", drive.unique_id.trim()),
            ("BOOTSTICK_USE_MAX_FAT32", use_max),
        ],
    )
    .map_err(|e| BootstickError::UsbOperationFailed(format!("USB partitioning failed: {e}")))?;

    Ok(PreparedPartitions {
        boot_root: PathBuf::from(parsed.boot_path),
        data_root: PathBuf::from(parsed.data_path),
    })
}
