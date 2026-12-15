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

// VM-verified: single GPT FAT32 partition <=31 GB (Windows Format-Volume FAT32 limit); diskpart runs with Continue + retry for slow/not-ready sticks.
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
