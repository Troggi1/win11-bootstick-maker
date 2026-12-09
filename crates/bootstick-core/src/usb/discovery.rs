use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::system::hidden_command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbDriveInfo {
    pub disk_number: u32,
    pub friendly_name: String,
    pub serial_number: String,
    #[serde(default)]
    pub unique_id: String,
    pub size_bytes: u64,
    #[serde(deserialize_with = "deserialize_string_or_vec")]
    pub drive_letters: Vec<String>,
    pub bus_type: String,
    pub is_system_or_boot: bool,
    pub is_removable: bool,
    #[serde(default)]
    pub media_type: String,
}

/// Drives larger than 128 GB are very likely external HDDs/SSDs rather than USB flash sticks.
pub const EXTERNAL_DRIVE_WARN_BYTES: u64 = 128 * 1024 * 1024 * 1024;

impl UsbDriveInfo {
    pub fn size_gb(&self) -> f64 {
        (self.size_bytes as f64) / (1024.0 * 1024.0 * 1024.0)
    }

    pub fn looks_like_external_drive(&self) -> bool {
        let mt = self.media_type.to_ascii_lowercase();
        self.size_bytes > EXTERNAL_DRIVE_WARN_BYTES
            || !self.is_removable
            || mt.contains("fixed")
            || mt.contains("external")
    }

    pub fn display_label(&self) -> String {
        let letters = if self.drive_letters.is_empty() {
            "no drive letter".to_string()
        } else {
            self.drive_letters.join(", ")
        };
        format!(
            "Disk {} — {} ({:.1} GB) [{}]",
            self.disk_number,
            self.friendly_name,
            self.size_gb(),
            letters
        )
    }
}

/// Lists connected USB flash/removable disks cleanly using Windows Storage CIM / PowerShell.
/// Internal, boot, and system disks are explicitly filtered out (and also blocked in `safety.rs`).
pub fn list_usb_drives() -> Result<Vec<UsbDriveInfo>> {
    #[cfg(windows)]
    {
        // PowerShell Get-Disk returns authoritative BusType, IsSystem, IsBoot, and partitions;
        // Win32_DiskDrive adds MediaType ("Removable Media" vs "External/Fixed hard disk media").
        let ps_script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$wmiMedia = @{}
Get-CimInstance Win32_DiskDrive | ForEach-Object { $wmiMedia[[uint32]$_.Index] = "$($_.MediaType)" }
$disks = Get-Disk | Where-Object { $_.BusType -eq 'USB' -and -not $_.IsSystem -and -not $_.IsBoot }
$result = @()
foreach ($d in $disks) {
    $letters = @(Get-Partition -DiskNumber $d.Number | Where-Object { $_.DriveLetter } | ForEach-Object { "$($_.DriveLetter):" })
    $mt = if ($wmiMedia.ContainsKey([uint32]$d.Number)) { $wmiMedia[[uint32]$d.Number].Trim() } else { "" }
    $isRemovable = -not ($mt -match 'Fixed|External')
    $result += [PSCustomObject]@{
        disk_number = [uint32]$d.Number
        friendly_name = if ($d.FriendlyName) { $d.FriendlyName.Trim() } else { "USB Drive" }
        serial_number = if ($d.SerialNumber) { $d.SerialNumber.Trim() } else { "" }
        unique_id = if ($d.UniqueId) { $d.UniqueId.Trim() } else { "" }
        size_bytes = [uint64]$d.Size
        drive_letters = $letters
        bus_type = "$($d.BusType)"
        is_system_or_boot = [bool]($d.IsSystem -or $d.IsBoot)
        is_removable = [bool]$isRemovable
        media_type = $mt
    }
}
if ($result.Count -eq 0) { '[]' } else { ConvertTo-Json -InputObject @($result) -Depth 3 -Compress }
"#;

        let output = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps_script])
            .output()?;

        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !stdout.is_empty() {
                if let Ok(mut drives) = serde_json::from_str::<Vec<UsbDriveInfo>>(&stdout) {
                    drives.sort_by_key(|d| d.disk_number);
                    return Ok(drives);
                } else if let Ok(single) = serde_json::from_str::<UsbDriveInfo>(&stdout) {
                    return Ok(vec![single]);
                }
            }
        }

        // Fallback via WMI Win32_DiskDrive if PowerShell Storage module is restricted
        Ok(list_usb_drives_wmi_fallback())
    }

    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

#[cfg(windows)]
fn list_usb_drives_wmi_fallback() -> Vec<UsbDriveInfo> {
    use serde::Deserialize;
    use wmi::{COMLibrary, WMIConnection};

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32DiskDrive {
        index: Option<u32>,
        model: Option<String>,
        serial_number: Option<String>,
        size: Option<u64>,
        interface_type: Option<String>,
        media_type: Option<String>,
    }

    let com = match COMLibrary::new() {
        Ok(c) => c,
        Err(_) => unsafe { COMLibrary::assume_initialized() },
    };

    let Ok(wmi_con) = WMIConnection::new(com) else {
        return Vec::new();
    };

    let mut drives = Vec::new();
    if let Ok(items) = wmi_con.raw_query::<Win32DiskDrive>(
        "SELECT Index, Model, SerialNumber, Size, InterfaceType, MediaType FROM Win32_DiskDrive",
    ) {
        for d in items {
            let iface = d.interface_type.unwrap_or_default();
            if !iface.eq_ignore_ascii_case("USB") {
                continue;
            }
            let raw_media = d.media_type.unwrap_or_default().trim().to_string();
            let media = raw_media.to_lowercase();
            let is_removable = media.contains("removable");
            if let Some(num) = d.index {
                drives.push(UsbDriveInfo {
                    disk_number: num,
                    friendly_name: d
                        .model
                        .unwrap_or_else(|| "USB Drive".into())
                        .trim()
                        .to_string(),
                    serial_number: d.serial_number.unwrap_or_default().trim().to_string(),
                    unique_id: String::new(),
                    size_bytes: d.size.unwrap_or(0),
                    drive_letters: Vec::new(),
                    bus_type: "USB".into(),
                    is_system_or_boot: false,
                    is_removable,
                    media_type: raw_media,
                });
            }
        }
    }
    drives.sort_by_key(|d| d.disk_number);
    drives
}

fn deserialize_string_or_vec<'de, D>(deserializer: D) -> std::result::Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StringOrVec {
        Null,
        One(String),
        Many(Vec<String>),
    }

    match Option::<StringOrVec>::deserialize(deserializer)? {
        None | Some(StringOrVec::Null) => Ok(Vec::new()),
        Some(StringOrVec::One(s)) if s.trim().is_empty() => Ok(Vec::new()),
        Some(StringOrVec::One(s)) => Ok(vec![s]),
        Some(StringOrVec::Many(v)) => Ok(v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(size_gb: u64, is_removable: bool, media_type: &str) -> UsbDriveInfo {
        UsbDriveInfo {
            disk_number: 2,
            friendly_name: "USB Test".into(),
            serial_number: String::new(),
            unique_id: String::new(),
            size_bytes: size_gb * 1024 * 1024 * 1024,
            drive_letters: vec!["E:".into()],
            bus_type: "USB".into(),
            is_system_or_boot: false,
            is_removable,
            media_type: media_type.into(),
        }
    }

    #[test]
    fn detects_external_drives_by_size_and_fixed_media_type() {
        assert!(!usb(32, true, "Removable Media").looks_like_external_drive());
        assert!(usb(256, true, "Removable Media").looks_like_external_drive());
        assert!(usb(64, false, "External hard disk media").looks_like_external_drive());
        assert!(usb(64, true, "Fixed hard disk media").looks_like_external_drive());
    }
}
