//! Device Manager problem-device check (`Win32_PnPEntity.ConfigManagerErrorCode`) plus helpers that
//! turn a Windows hardware ID into a short, searchable Microsoft Update Catalog query.
//!
//! Used by the agent at the end of `first-logon` (report section + Windows Update driver targeting)
//! and by the GUI's hardware check ("Search Update Catalog" button).

use serde::Deserialize;

/// Device Manager code 28: no driver is installed for the device.
pub const CODE_NO_DRIVER: u32 = 28;
const UPDATE_CATALOG_SEARCH: &str = "https://www.catalog.update.microsoft.com/Search.aspx?q=";

/// A present device that Device Manager reports with a problem code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemDevice {
    pub name: String,
    pub pnp_device_id: String,
    pub error_code: u32,
    /// `HardwareID` list, most specific first (may be empty).
    pub hardware_ids: Vec<String>,
    /// `CompatibleID` list (may be empty).
    pub compatible_ids: Vec<String>,
}

impl ProblemDevice {
    /// True for "no driver installed" (code 28) as opposed to other driver/device problems.
    pub fn is_missing_driver(&self) -> bool {
        self.error_code == CODE_NO_DRIVER
    }

    /// Every hardware and compatible ID of this device (used to match Windows Update driver offers).
    pub fn all_ids(&self) -> impl Iterator<Item = &str> {
        self.hardware_ids
            .iter()
            .chain(&self.compatible_ids)
            .map(String::as_str)
    }

    /// Short hardware ID suitable for a catalog search, returning the first normalizable entry
    /// from `hardware_ids` and falling back to `pnp_device_id`.
    pub fn catalog_hwid(&self) -> Option<String> {
        self.hardware_ids
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.pnp_device_id.as_str()))
            .find_map(normalize_hwid_for_catalog)
    }

    /// Microsoft Update Catalog search URL for this device, if it has a searchable hardware ID.
    pub fn catalog_url(&self) -> Option<String> {
        self.catalog_hwid().map(|h| update_catalog_search_url(&h))
    }
}

/// Plain-language description of a Device Manager problem code.
pub fn problem_code_description(code: u32) -> String {
    match code {
        CODE_NO_DRIVER => "No driver installed (Device Manager Code 28).".into(),
        1 => "Device is not configured properly (Code 1).".into(),
        10 => "Device cannot start (Code 10).".into(),
        18 => "Driver needs to be reinstalled (Code 18).".into(),
        31 => "Driver failed to load properly (Code 31).".into(),
        43 => "Windows stopped this device after it reported problems (Code 43).".into(),
        _ => format!("Device reported a driver error (Code {code})."),
    }
}

/// Returns true for codes that should be reported — skipping healthy (0), user-disabled (22),
/// and currently disconnected / phantom (45) devices.
pub fn is_reportable_problem_code(code: u32) -> bool {
    !matches!(code, 0 | 22 | 45)
}

/// Queries all present devices with a reportable Device Manager problem code.
/// Returns an empty list if WMI is unavailable.
pub fn query_problem_devices() -> Vec<ProblemDevice> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Ent {
        name: Option<String>,
        #[serde(rename = "PNPDeviceID")]
        pnp: Option<String>,
        config_manager_error_code: Option<u32>,
        #[serde(rename = "HardwareID")]
        hwid: Option<Vec<String>>,
        #[serde(rename = "CompatibleID")]
        cid: Option<Vec<String>>,
    }
    let Some(wmi) = crate::system::wmi_helper::connect_wmi() else {
        return Vec::new();
    };
    let Ok(items) = wmi.raw_query::<Ent>("SELECT Name, PNPDeviceID, ConfigManagerErrorCode, HardwareID, CompatibleID FROM Win32_PnPEntity WHERE ConfigManagerErrorCode != 0") else { return Vec::new() };
    let clean = |v: Option<Vec<String>>| {
        v.unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().into())
            .filter(|s: &String| !s.is_empty())
            .collect()
    };
    items
        .into_iter()
        .filter_map(|d| {
            let code = d.config_manager_error_code.unwrap_or(0);
            is_reportable_problem_code(code).then(|| ProblemDevice {
                name: d
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Unknown device")
                    .into(),
                pnp_device_id: d.pnp.unwrap_or_default().trim().into(),
                error_code: code,
                hardware_ids: clean(d.hwid),
                compatible_ids: clean(d.cid),
            })
        })
        .collect()
}

/// Shortens a hardware ID (or a full device instance path) to the form the Microsoft Update
/// Catalog finds reliably:
/// - `PCI\VEN_xxxx&DEV_xxxx`
/// - `USB\VID_xxxx&PID_xxxx` (also `HID\…` and any other bus using `VID_`/`PID_`)
/// - `HDAUDIO\FUNC_xx&VEN_xxxx&DEV_xxxx`
/// - `ACPI\…` unchanged (apart from `REV_`)
/// - anything else: the first ID without `REV_` tokens
///
/// Returns `None` for software/root-enumerated or pseudo devices that have no catalog entry.
pub fn normalize_hwid_for_catalog(raw: &str) -> Option<String> {
    let up = raw.trim().to_ascii_uppercase();
    let mut parts = up.split('\\');
    let (bus, dev) = (parts.next()?.trim(), parts.next()?.trim());
    if bus.is_empty()
        || dev.is_empty()
        || matches!(
            bus,
            "ROOT" | "SWD" | "SW" | "DISPLAY" | "STORAGE" | "UMB" | "HTREE"
        )
    {
        return None;
    }
    let toks: Vec<&str> = dev.split('&').filter(|t| !t.is_empty()).collect();
    let find = |p: &str| toks.iter().copied().find(|t| t.starts_with(p));
    let no_rev = || {
        toks.iter()
            .copied()
            .filter(|t| !t.starts_with("REV_"))
            .collect::<Vec<_>>()
            .join("&")
    };
    let short = match bus {
        "PCI" => match (find("VEN_"), find("DEV_")) {
            (Some(v), Some(d)) => format!("{v}&{d}"),
            _ => no_rev(),
        },
        "HDAUDIO" => match (find("FUNC_"), find("VEN_"), find("DEV_")) {
            (Some(f), Some(v), Some(d)) => format!("{f}&{v}&{d}"),
            _ => no_rev(),
        },
        _ => match (find("VID_"), find("PID_")) {
            (Some(v), Some(p)) => format!("{v}&{p}"),
            _ => no_rev(),
        },
    };
    (!short.is_empty()).then(|| format!("{bus}\\{short}"))
}

/// Microsoft Update Catalog search URL for an already shortened hardware ID (percent-encoded,
/// including `\` and `&`).
pub fn update_catalog_search_url(hwid: &str) -> String {
    use std::fmt::Write;
    let mut out = String::from(UPDATE_CATALOG_SEARCH);
    for b in hwid.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Catalog search URL for a device instance path or hardware ID, if one makes sense.
pub fn update_catalog_url_for(raw: &str) -> Option<String> {
    normalize_hwid_for_catalog(raw).map(|h| update_catalog_search_url(&h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_real_world_hardware_ids_per_bus() {
        for (raw, exp) in [
            (
                r"PCI\VEN_10DE&DEV_2489&SUBSYS_88AD1043&REV_A1\4&2E0B1D3A&0&0019",
                Some(r"PCI\VEN_10DE&DEV_2489"),
            ),
            (
                r"pci\ven_8086&dev_2725&subsys_00248086&rev_1a",
                Some(r"PCI\VEN_8086&DEV_2725"),
            ),
            (
                r"USB\VID_0BDA&PID_8771&REV_0200&MI_00",
                Some(r"USB\VID_0BDA&PID_8771"),
            ),
            (
                r"HID\VID_046D&PID_C52B&MI_02&COL01",
                Some(r"HID\VID_046D&PID_C52B"),
            ),
            (
                r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897&SUBSYS_10438882&REV_1003",
                Some(r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897"),
            ),
            (r"ACPI\INT33A0", Some(r"ACPI\INT33A0")),
            (r"ACPI\VEN_INT&DEV_33A0", Some(r"ACPI\VEN_INT&DEV_33A0")),
            (
                r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}_VID&0001005D&REV_0100",
                Some(r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}_VID&0001005D"),
            ),
        ] {
            assert_eq!(normalize_hwid_for_catalog(raw).as_deref(), exp, "{raw}");
        }
    }

    #[test]
    fn rejects_pseudo_and_software_devices() {
        for raw in [
            r"DISPLAY\BASIC",
            r"ROOT\BasicDisplay\0000",
            r"SWD\MMDEVAPI\{0.0.0.00000000}",
            "garbage",
            "",
        ] {
            assert_eq!(normalize_hwid_for_catalog(raw), None, "{raw}");
        }
    }

    #[test]
    fn builds_percent_encoded_catalog_url() {
        assert_eq!(
            update_catalog_search_url(r"PCI\VEN_10DE&DEV_2489"),
            "https://www.catalog.update.microsoft.com/Search.aspx?q=PCI%5CVEN_10DE%26DEV_2489"
        );
        assert_eq!(
            update_catalog_url_for(r"USB\VID_0BDA&PID_8771&REV_0200").as_deref(),
            Some(
                "https://www.catalog.update.microsoft.com/Search.aspx?q=USB%5CVID_0BDA%26PID_8771"
            )
        );
    }

    #[test]
    fn problem_device_skips_unnormalizable_hwids_and_classifies_codes() {
        let dev = ProblemDevice {
            name: "EC".into(),
            pnp_device_id: r"ACPI\PNP0C09\0".into(),
            error_code: 28,
            hardware_ids: vec!["*PNP0C09".into(), r"ACPI\PNP0C09".into()],
            compatible_ids: vec![r"PCI\VEN_8086&CC_028000".into()],
        };
        assert!(dev.is_missing_driver());
        assert_eq!(dev.all_ids().count(), 3);
        assert_eq!(dev.catalog_hwid().as_deref(), Some(r"ACPI\PNP0C09"));

        let nic = ProblemDevice {
            name: "Network Controller".into(),
            pnp_device_id: r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086&REV_1A\4&1&0".into(),
            error_code: 28,
            hardware_ids: vec![
                r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086&REV_1A".into(),
                r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086".into(),
            ],
            compatible_ids: vec![r"PCI\VEN_8086&CC_028000".into()],
        };
        assert_eq!(
            nic.catalog_hwid().as_deref(),
            Some(r"PCI\VEN_8086&DEV_2725")
        );
        assert_eq!(nic.all_ids().count(), 3);

        assert!(is_reportable_problem_code(28));
        assert!(is_reportable_problem_code(10));
        assert!(!is_reportable_problem_code(0));
        assert!(!is_reportable_problem_code(22));
        assert!(!is_reportable_problem_code(45));
        assert!(problem_code_description(28).contains("No driver"));
    }

    #[test]
    fn live_wmi_query_returns_only_reportable_devices() {
        for d in query_problem_devices() {
            assert!(is_reportable_problem_code(d.error_code), "{d:?}");
            assert!(!d.name.is_empty());
        }
    }
}
