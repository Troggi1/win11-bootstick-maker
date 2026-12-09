use std::path::PathBuf;

use serde::Deserialize;

use crate::error::{BootstickError, Result};
use crate::model::config::PartitionStrategy;
use crate::system::{hidden_command, is_elevated};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::safety::{validate_usb_target, MIN_USB_SIZE_BYTES};

#[derive(Debug, Clone)]
pub struct PreparedPartitions {
    /// FAT32 UEFI boot partition root (e.g. `E:\` or `\\?\Volume{...}\`)
    pub boot_root: PathBuf,
    /// Data partition root (NTFS in DualPartitionGpt, or same as boot_root in SingleFat32Split)
    pub data_root: PathBuf,
}

#[derive(Deserialize)]
struct PartitionPsOutput {
    boot_path: String,
    data_path: String,
}

/// Formats and partitions the selected USB stick silently in the background.
///
/// Key UX & robustness safeguards:
/// - Retries `diskpart clean` once after 5 seconds + `Update-Disk` if the stick reports "device is not ready".
/// - Creates partitions WITHOUT drive letters first (`New-Partition` without `-AssignDriveLetter`).
/// - Formats partitions directly via `Format-Volume` while invisible to Windows Explorer,
///   eliminating the Windows *"You need to format the disk in drive X:"* popup.
/// - Assigns drive letters ONLY after formatting has completely finished.
pub fn prepare_usb_partitions(
    drive: &UsbDriveInfo,
    strategy: PartitionStrategy,
) -> Result<PreparedPartitions> {
    if !is_elevated() {
        return Err(BootstickError::AdminRequired(
            "Administrator privileges are required to partition and format the USB drive.".into(),
        ));
    }

    validate_usb_target(drive, MIN_USB_SIZE_BYTES)?;

    let disk_num = drive.disk_number;
    let unique_check = if !drive.unique_id.trim().is_empty() {
        let escaped_uid = drive.unique_id.replace('\'', "''");
        format!(
            "if ($disk.UniqueId -and $disk.UniqueId.Trim() -ne '{escaped_uid}') {{ throw 'Safety abort: Disk {disk_num} changed (was another USB drive plugged in?).' }}"
        )
    } else {
        String::new()
    };
    let partition_creation_block = match strategy {
        PartitionStrategy::DualPartitionGpt => format!(
            r#"
# 1. Create boot partition WITHOUT drive letter and format FAT32 immediately (prevents Format popup!)
$pBoot = New-Partition -DiskNumber {disk_num} -Size 1536MB
Start-Sleep -Milliseconds 300
$pBoot | Format-Volume -FileSystem FAT32 -NewFileSystemLabel 'UEFI_BOOT' -Confirm:$false | Out-Null

# 2. Create data partition WITHOUT drive letter and format NTFS immediately
$pData = New-Partition -DiskNumber {disk_num} -UseMaximumSize
Start-Sleep -Milliseconds 300
$pData | Format-Volume -FileSystem NTFS -NewFileSystemLabel 'WIN_INSTALL' -Confirm:$false | Out-Null

# 3. Assign drive letters ONLY after formatting finishes (or use Volume GUID as fallback)
$pBoot | Add-PartitionAccessPath -AssignDriveLetter -ErrorAction SilentlyContinue
$pData | Add-PartitionAccessPath -AssignDriveLetter -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500

$pBoot = Get-Partition -DiskNumber {disk_num} -PartitionNumber $pBoot.PartitionNumber
$pData = Get-Partition -DiskNumber {disk_num} -PartitionNumber $pData.PartitionNumber

$bootPath = if ($pBoot.DriveLetter) {{ "$($pBoot.DriveLetter):\" }} else {{ ($pBoot | Get-Volume).UniqueId }}
$dataPath = if ($pData.DriveLetter) {{ "$($pData.DriveLetter):\" }} else {{ ($pData | Get-Volume).UniqueId }}

if (-not $bootPath -or -not $dataPath) {{
    throw "Could not resolve valid volume paths for the new USB partitions."
}}
[PSCustomObject]@{{
    boot_path = $bootPath
    data_path = $dataPath
}} | ConvertTo-Json -Compress
"#
        ),
        PartitionStrategy::SingleFat32Split => {
            let max_fat32_bytes: u64 = 31_000 * 1024 * 1024;
            let use_max = drive.size_bytes <= max_fat32_bytes;
            let part_cmd = if use_max {
                format!("New-Partition -DiskNumber {disk_num} -UseMaximumSize")
            } else {
                format!("New-Partition -DiskNumber {disk_num} -Size 31000MB")
            };
            format!(
                r#"
$pBoot = {part_cmd}
Start-Sleep -Milliseconds 300
$pBoot | Format-Volume -FileSystem FAT32 -NewFileSystemLabel 'WIN_SETUP' -Confirm:$false | Out-Null
$pBoot | Add-PartitionAccessPath -AssignDriveLetter -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500

$pBoot = Get-Partition -DiskNumber {disk_num} -PartitionNumber $pBoot.PartitionNumber
$bootPath = if ($pBoot.DriveLetter) {{ "$($pBoot.DriveLetter):\" }} else {{ ($pBoot | Get-Volume).UniqueId }}
if (-not $bootPath) {{
    throw "Could not resolve a valid volume path for the new USB partition."
}}
[PSCustomObject]@{{
    boot_path = $bootPath
    data_path = $bootPath
}} | ConvertTo-Json -Compress
"#
            )
        }
    };

    let ps_script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$disk = Get-Disk -Number {disk_num}
{unique_check}
if ($disk.BusType -ne 'USB' -or $disk.IsSystem -or $disk.IsBoot) {{
    throw "Safety abort: Disk {disk_num} is not a safe removable USB drive."
}}
if ($disk.IsReadOnly) {{
    Set-Disk -Number {disk_num} -IsReadOnly $false -ErrorAction SilentlyContinue
}}
if ($disk.IsOffline) {{
    Set-Disk -Number {disk_num} -IsOffline $false -ErrorAction SilentlyContinue
}}

# Wipe partition table cleanly via diskpart (retry once if drive reports 'not ready')
$dpLines = @(
    "select disk {disk_num}",
    "clean",
    "convert gpt"
)
$dpOut = $dpLines | diskpart.exe 2>&1
if ($LASTEXITCODE -ne 0 -or (($dpOut -join ' ') -match 'not ready|nicht bereit')) {{
    Start-Sleep -Seconds 5
    Update-Disk -Number {disk_num} -ErrorAction SilentlyContinue
    $dpOut = $dpLines | diskpart.exe 2>&1
    if ($LASTEXITCODE -ne 0) {{
        throw "diskpart clean/convert gpt failed (exit code $LASTEXITCODE): $($dpOut -join ' ')"
    }}
}}

Start-Sleep -Milliseconds 900
Update-Disk -Number {disk_num} -ErrorAction SilentlyContinue

# Remove any auto-created MSR partition so full space is cleanly available
Get-Partition -DiskNumber {disk_num} -ErrorAction SilentlyContinue | Remove-Partition -Confirm:$false -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

{partition_creation_block}
"#
    );

    let output = hidden_command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(BootstickError::UsbOperationFailed(format!(
            "USB partitioning failed: {}",
            format!("{stdout}\n{stderr}").trim()
        )));
    }

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let json_line = stdout
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or(&stdout);

    let parsed: PartitionPsOutput = serde_json::from_str(json_line).map_err(|e| {
        BootstickError::UsbOperationFailed(format!(
            "Could not parse partitioning output ({e}): {stdout}"
        ))
    })?;

    Ok(PreparedPartitions {
        boot_root: PathBuf::from(parsed.boot_path),
        data_root: PathBuf::from(parsed.data_path),
    })
}

/// Removes the Windows drive letter from the `UEFI_BOOT` partition after all files are copied
/// so Windows Explorer only shows a single clean `WIN_INSTALL` drive while keeping the stick
/// 100 % UEFI-bootable.
pub fn hide_uefi_boot_drive_letter(disk_number: u32) {
    let ps = format!(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
$parts = Get-Partition -DiskNumber {disk_number} | Where-Object {{ $_.DriveLetter }}
foreach ($p in $parts) {{
    $v = $p | Get-Volume
    if ($v -and $v.FileSystemLabel -eq 'UEFI_BOOT') {{
        Remove-PartitionAccessPath -DiskNumber {disk_number} -PartitionNumber $p.PartitionNumber -AccessPath "$($p.DriveLetter):\"
    }}
}}
"#
    );
    let _ = hidden_command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
        .output();
}
