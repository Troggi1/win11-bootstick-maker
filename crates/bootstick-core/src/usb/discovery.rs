//! Discovery of connected USB flash drives via PowerShell Storage CIM (`Get-Disk`),
//! with an automatic WMI (`Win32_DiskDrive`) fallback when Storage cmdlets are unavailable.

use crate::error::Result;
use crate::system::{ps, wmi_helper};
use crate::usb::{to_gib, GIB};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// Drives larger than 128 GB are very likely external HDDs/SSDs rather than USB flash sticks.
pub const EXTERNAL_DRIVE_WARN_BYTES: u64 = 128 * GIB;

/// Metadata describing a connected USB disk candidate for bootstick creation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct UsbDriveInfo {
    pub disk_number: u32,
    pub friendly_name: String,
    pub serial_number: String,
    #[serde(default)]
    pub unique_id: String,
    pub size_bytes: u64,
    #[serde(deserialize_with = "ps::deserialize_string_or_vec")]
    pub drive_letters: Vec<String>,
    pub bus_type: String,
    pub is_system_or_boot: bool,
    pub is_removable: bool,
    #[serde(default)]
    pub media_type: String,
    /// Shown behind the name in many boot menus.
    #[serde(default)]
    pub firmware_version: String,
}

impl UsbDriveInfo {
    /// The name the boot menu shows for this stick, or `None` if the stick has none.
    pub fn boot_name(&self) -> Option<&str> {
        Some(self.friendly_name.trim()).filter(|n| !n.is_empty() && *n != UNNAMED)
    }

    /// Returns the drive capacity in GiB.
    pub fn size_gb(&self) -> f64 {
        to_gib(self.size_bytes)
    }

    /// Heuristic warning check: returns `true` if the drive looks like an external HDD/SSD
    /// rather than a typical USB flash stick (capacity > 128 GiB, non-removable, or fixed/external
    /// media type).
    pub fn looks_like_external_drive(&self) -> bool {
        let mt = self.media_type.to_ascii_lowercase();
        self.size_bytes > EXTERNAL_DRIVE_WARN_BYTES
            || !self.is_removable
            || mt.contains("fixed")
            || mt.contains("external")
    }

    /// Formats a human-readable label for drive selectors and confirmation prompts.
    pub fn display_label(&self) -> String {
        let l = if self.drive_letters.is_empty() {
            "no drive letter".into()
        } else {
            self.drive_letters.join(", ")
        };
        format!(
            "Disk {} — {} ({:.1} GB) [{l}]",
            self.disk_number,
            self.friendly_name,
            self.size_gb()
        )
    }
}

/// Used for sticks that do not report a name.
const UNNAMED: &str = "USB Drive";

// PowerShell `Get-Disk` returns authoritative BusType, IsSystem, IsBoot, UniqueId, and partitions;
// `Win32_DiskDrive` adds MediaType ("Removable Media" vs "External/Fixed hard disk media").
// Every PC has at least its system disk, so an empty `Get-Disk` means that the Storage cmdlets do
// not work here. Exiting with 1 then triggers the WMI fallback instead of reporting "no USB drive".
const LIST_USB_PS: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
$w = @{}; Get-CimInstance Win32_DiskDrive | ForEach-Object { $w[[uint32]$_.Index] = "$($_.MediaType)" }
$disks = @(Get-Disk)
if ($disks.Count -eq 0) { [Console]::Error.WriteLine("Get-Disk returned no disks. $($Error[0])"); exit 1 }
$r = @(foreach ($d in ($disks | Where-Object { $_.BusType -eq 'USB' -and -not $_.IsSystem -and -not $_.IsBoot -and $_.Size -gt 0 })) {
    $l = @(Get-Partition -DiskNumber $d.Number | Where-Object { $_.DriveLetter } | ForEach-Object { "$($_.DriveLetter):" })
    $m = if ($w.ContainsKey([uint32]$d.Number)) { $w[[uint32]$d.Number].Trim() } else { '' }
    [PSCustomObject]@{ disk_number=[uint32]$d.Number; friendly_name=if($d.FriendlyName){$d.FriendlyName.Trim()}else{'USB Drive'}; serial_number=if($d.SerialNumber){$d.SerialNumber.Trim()}else{''}; unique_id=if($d.UniqueId){$d.UniqueId.Trim()}else{''}; size_bytes=[uint64]$d.Size; drive_letters=$l; bus_type="$($d.BusType)"; is_system_or_boot=[bool]($d.IsSystem -or $d.IsBoot); is_removable=[bool](-not ($m -match 'Fixed|External')); media_type=$m; firmware_version="$($d.FirmwareVersion)".Trim() }
})
ConvertTo-Json -InputObject @($r) -Depth 3 -Compress"#;

/// Lists connected USB flash/removable disks cleanly using Windows Storage CIM / PowerShell,
/// falling back to direct WMI (`Win32_DiskDrive`) if the Storage PowerShell module is restricted.
/// Internal, boot, and system disks are explicitly filtered out (and also blocked in `safety.rs`).
/// Returns the PowerShell error only if both ways to list the drives failed.
pub fn list_usb_drives() -> Result<Vec<UsbDriveInfo>> {
    match ps::run_json::<Vec<UsbDriveInfo>, _, _>(LIST_USB_PS, ps::NO_ENV) {
        Ok(mut d) => {
            d.sort_by_key(|x| x.disk_number);
            Ok(d)
        }
        Err(e) => list_usb_drives_wmi_fallback().ok_or(e),
    }
}

// WMI fallback resolves partition drive letters and filters boot/system disks via
// `Win32_DiskPartition` + `Win32_LogicalDiskToPartition`. It intentionally leaves `unique_id`
// empty because `Win32_DiskDrive.PNPDeviceID` omits `Get-Disk`'s `:HOST` suffix; downstream
// scripts fall back to the 16 MB size tolerance + USB bus + non-system/non-boot guards.
// `None` means that WMI could not list the disks either, or not tell which one Windows runs from.
fn list_usb_drives_wmi_fallback() -> Option<Vec<UsbDriveInfo>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Disk {
        index: Option<u32>,
        model: Option<String>,
        serial_number: Option<String>,
        size: Option<u64>,
        interface_type: Option<String>,
        media_type: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Part {
        disk_index: Option<u32>,
        device_id: Option<String>,
        boot_partition: Option<bool>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Link {
        antecedent: Option<String>,
        dependent: Option<String>,
    }
    let wmi = wmi_helper::connect_wmi()?;
    let (mut p2d, mut boot, mut letters) = (
        HashMap::new(),
        HashSet::new(),
        HashMap::<u32, Vec<String>>::new(),
    );
    for p in wmi
        .raw_query::<Part>("SELECT DiskIndex, DeviceID, BootPartition FROM Win32_DiskPartition")
        .ok()?
    {
        if let (Some(i), Some(id)) = (p.disk_index, p.device_id) {
            if p.boot_partition == Some(true) {
                boot.insert(i);
            }
            p2d.insert(id.to_ascii_lowercase(), i);
        }
    }
    let q = |s: &str| s.split('"').nth(1).map(str::to_string);
    for l in wmi
        .raw_query::<Link>("SELECT Antecedent, Dependent FROM Win32_LogicalDiskToPartition")
        .ok()?
    {
        if let (Some(p), Some(ld)) = (
            l.antecedent.as_deref().and_then(q),
            l.dependent.as_deref().and_then(q),
        ) {
            if let Some(&i) = p2d.get(&p.to_ascii_lowercase()) {
                letters.entry(i).or_default().push(ld);
            }
        }
    }
    let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let mut drives: Vec<_> = wmi.raw_query::<Disk>("SELECT Index, Model, SerialNumber, Size, InterfaceType, MediaType FROM Win32_DiskDrive")
        .ok()?.into_iter().filter_map(|d| {
            let (num, sz) = (d.index?, d.size.unwrap_or(0));
            if !d.interface_type.as_deref().is_some_and(|i| i.eq_ignore_ascii_case("USB")) || sz == 0 { return None; }
            let dl = letters.remove(&num).unwrap_or_default();
            if boot.contains(&num) || dl.iter().any(|l| l.eq_ignore_ascii_case(&sys) || l.eq_ignore_ascii_case("C:")) { return None; }
            let mt = d.media_type.unwrap_or_default().trim().to_string();
            Some(UsbDriveInfo {
                disk_number: num, friendly_name: d.model.unwrap_or_else(|| UNNAMED.into()).trim().into(),
                serial_number: d.serial_number.unwrap_or_default().trim().into(), unique_id: String::new(),
                size_bytes: sz, drive_letters: dl, bus_type: "USB".into(), is_system_or_boot: false,
                is_removable: mt.to_ascii_lowercase().contains("removable"), media_type: mt,
                firmware_version: String::new(),
            })
        }).collect();
    drives.sort_by_key(|d| d.disk_number);
    Some(drives)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usb(gb: u64, is_removable: bool, media_type: &str) -> UsbDriveInfo {
        UsbDriveInfo {
            disk_number: 2,
            friendly_name: "USB".into(),
            serial_number: String::new(),
            unique_id: String::new(),
            size_bytes: gb * GIB,
            drive_letters: vec!["E:".into()],
            bus_type: "USB".into(),
            is_system_or_boot: false,
            is_removable,
            media_type: media_type.into(),
            firmware_version: String::new(),
        }
    }

    /// Runs the real script with `get_disk` as the body of a mocked `Get-Disk`.
    fn list_mocked(get_disk: &str) -> Result<Vec<UsbDriveInfo>> {
        let mock = format!(
            "function Get-Disk {{ {get_disk} }}
function Get-CimInstance {{ [pscustomobject]@{{ Index=2; MediaType='Removable Media' }} }}
function Get-Partition {{ [pscustomobject]@{{ DriveLetter='E' }} }}"
        );
        ps::run_json(&format!("{mock}\n{LIST_USB_PS}"), ps::NO_ENV)
    }

    #[test]
    fn a_failing_get_disk_is_an_error_instead_of_an_empty_drive_list() {
        for broken in [
            "Write-Error 'Invalid class'",
            "throw 'Invalid class'",
            "Get-BootstickMissingCmdlet",
        ] {
            assert!(list_mocked(broken).is_err(), "{broken}");
        }

        const SYSTEM: &str = "[pscustomobject]@{ Number=0; BusType='NVMe'; IsSystem=$true; IsBoot=$true; Size=[uint64]1TB }";
        const STICK: &str = "[pscustomobject]@{ Number=2; BusType='USB'; IsSystem=$false; IsBoot=$false; Size=[uint64]32GB; FriendlyName='Stick'; SerialNumber='1'; UniqueId='U' }";
        assert!(list_mocked(SYSTEM).unwrap().is_empty());
        let found = list_mocked(&format!("{SYSTEM}; {STICK}")).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].disk_number, 2);
        assert_eq!(found[0].drive_letters, ["E:"]);
        assert!(found[0].is_removable);
    }

    #[test]
    fn flags_external_drives_above_size_threshold() {
        assert!(!usb(32, true, "Removable Media").looks_like_external_drive());
        assert!(usb(256, true, "Removable Media").looks_like_external_drive());
    }

    #[test]
    fn flags_non_removable_and_fixed_media_as_external_drives() {
        assert!(usb(64, false, "External hard disk media").looks_like_external_drive());
        assert!(usb(64, true, "Fixed hard disk media").looks_like_external_drive());
    }
}
