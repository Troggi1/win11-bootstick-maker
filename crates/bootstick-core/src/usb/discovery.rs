use crate::error::Result;
use crate::system::{ps, wmi_helper};
use crate::usb::{to_gib, GIB};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

pub const EXTERNAL_DRIVE_WARN_BYTES: u64 = 128 * GIB;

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
}

impl UsbDriveInfo {
    pub fn size_gb(&self) -> f64 {
        to_gib(self.size_bytes)
    }
    pub fn looks_like_external_drive(&self) -> bool {
        let mt = self.media_type.to_ascii_lowercase();
        self.size_bytes > EXTERNAL_DRIVE_WARN_BYTES
            || !self.is_removable
            || mt.contains("fixed")
            || mt.contains("external")
    }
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

const LIST_USB_PS: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
$w = @{}; Get-CimInstance Win32_DiskDrive | ForEach-Object { $w[[uint32]$_.Index] = "$($_.MediaType)" }
$r = @(foreach ($d in (Get-Disk | Where-Object { $_.BusType -eq 'USB' -and -not $_.IsSystem -and -not $_.IsBoot -and $_.Size -gt 0 })) {
    $l = @(Get-Partition -DiskNumber $d.Number | Where-Object { $_.DriveLetter } | ForEach-Object { "$($_.DriveLetter):" })
    $m = if ($w.ContainsKey([uint32]$d.Number)) { $w[[uint32]$d.Number].Trim() } else { '' }
    [PSCustomObject]@{ disk_number=[uint32]$d.Number; friendly_name=if($d.FriendlyName){$d.FriendlyName.Trim()}else{'USB Drive'}; serial_number=if($d.SerialNumber){$d.SerialNumber.Trim()}else{''}; unique_id=if($d.UniqueId){$d.UniqueId.Trim()}else{''}; size_bytes=[uint64]$d.Size; drive_letters=$l; bus_type="$($d.BusType)"; is_system_or_boot=[bool]($d.IsSystem -or $d.IsBoot); is_removable=[bool](-not ($m -match 'Fixed|External')); media_type=$m }
})
ConvertTo-Json -InputObject @($r) -Depth 3 -Compress"#;

pub fn list_usb_drives() -> Result<Vec<UsbDriveInfo>> {
    if let Ok(mut d) = ps::run_json::<Vec<UsbDriveInfo>, _, _>(LIST_USB_PS, ps::NO_ENV) {
        d.sort_by_key(|x| x.disk_number);
        return Ok(d);
    }
    Ok(list_usb_drives_wmi_fallback())
}

// WMI fallback leaves unique_id empty because Win32_DiskDrive.PNPDeviceID omits Get-Disk's ':HOST' suffix; size+bus+system guards still run.
fn list_usb_drives_wmi_fallback() -> Vec<UsbDriveInfo> {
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
    let Some(wmi) = wmi_helper::connect_wmi() else {
        return Vec::new();
    };
    let (mut p2d, mut boot, mut letters) = (
        HashMap::new(),
        HashSet::new(),
        HashMap::<u32, Vec<String>>::new(),
    );
    for p in wmi
        .raw_query::<Part>("SELECT DiskIndex, DeviceID, BootPartition FROM Win32_DiskPartition")
        .unwrap_or_default()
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
        .unwrap_or_default()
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
        .unwrap_or_default().into_iter().filter_map(|d| {
            let (num, sz) = (d.index?, d.size.unwrap_or(0));
            if !d.interface_type.as_deref().is_some_and(|i| i.eq_ignore_ascii_case("USB")) || sz == 0 { return None; }
            let dl = letters.remove(&num).unwrap_or_default();
            if boot.contains(&num) || dl.iter().any(|l| l.eq_ignore_ascii_case(&sys) || l.eq_ignore_ascii_case("C:")) { return None; }
            let mt = d.media_type.unwrap_or_default().trim().to_string();
            Some(UsbDriveInfo {
                disk_number: num, friendly_name: d.model.unwrap_or_else(|| "USB Drive".into()).trim().into(),
                serial_number: d.serial_number.unwrap_or_default().trim().into(), unique_id: String::new(),
                size_bytes: sz, drive_letters: dl, bus_type: "USB".into(), is_system_or_boot: false,
                is_removable: mt.to_ascii_lowercase().contains("removable"), media_type: mt,
            })
        }).collect();
    drives.sort_by_key(|d| d.disk_number);
    drives
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_external_drives_by_size_and_fixed_media_type() {
        let mk = |gb: u64, rem: bool, mt: &str| UsbDriveInfo {
            disk_number: 2,
            friendly_name: "USB".into(),
            serial_number: String::new(),
            unique_id: String::new(),
            size_bytes: gb * GIB,
            drive_letters: vec!["E:".into()],
            bus_type: "USB".into(),
            is_system_or_boot: false,
            is_removable: rem,
            media_type: mt.into(),
        };
        assert!(
            !mk(32, true, "Removable Media").looks_like_external_drive()
                && mk(256, true, "Removable Media").looks_like_external_drive()
        );
        assert!(
            mk(64, false, "External hard disk media").looks_like_external_drive()
                && mk(64, true, "Fixed hard disk media").looks_like_external_drive()
        );
    }
}
