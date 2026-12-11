//! Device Manager problem-device check (`Win32_PnPEntity.ConfigManagerErrorCode`) plus helpers that
//! turn a Windows hardware ID into a short, searchable Microsoft Update Catalog query.
//!
//! Used by the agent at the end of `first-logon` (report section + Windows Update driver targeting)
//! and by the GUI's hardware check ("Search Update Catalog" button).

/// Device Manager code 28: no driver is installed for the device.
pub const CODE_NO_DRIVER: u32 = 28;
/// Device Manager code 22: the device was disabled on purpose (never reported as a problem).
const CODE_DISABLED_BY_USER: u32 = 22;
/// Device Manager code 45: the device is not connected right now (phantom entry).
const CODE_NOT_PRESENT: u32 = 45;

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
            .chain(self.compatible_ids.iter())
            .map(String::as_str)
    }

    /// Short hardware ID suitable for a catalog search, preferring the first `HardwareID`.
    pub fn catalog_hwid(&self) -> Option<String> {
        let source = self
            .hardware_ids
            .first()
            .map(String::as_str)
            .unwrap_or(self.pnp_device_id.as_str());
        normalize_hwid_for_catalog(source)
    }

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

/// Returns true for codes that should be reported (skips healthy, user-disabled and absent devices).
pub fn is_reportable_problem_code(code: u32) -> bool {
    !matches!(code, 0 | CODE_DISABLED_BY_USER | CODE_NOT_PRESENT)
}

/// Queries all present devices with a reportable Device Manager problem code.
/// Returns an empty list if WMI is unavailable.
#[cfg(windows)]
pub fn query_problem_devices() -> Vec<ProblemDevice> {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32PnPEntity {
        name: Option<String>,
        #[serde(rename = "PNPDeviceID")]
        pnp_device_id: Option<String>,
        config_manager_error_code: Option<u32>,
        #[serde(rename = "HardwareID")]
        hardware_id: Option<Vec<String>>,
        #[serde(rename = "CompatibleID")]
        compatible_id: Option<Vec<String>>,
    }

    let Some(wmi_con) = crate::system::wmi_helper::connect_wmi() else {
        return Vec::new();
    };
    let Ok(items) = wmi_con.raw_query::<Win32PnPEntity>(
        "SELECT Name, PNPDeviceID, ConfigManagerErrorCode, HardwareID, CompatibleID FROM Win32_PnPEntity WHERE ConfigManagerErrorCode != 0",
    ) else {
        return Vec::new();
    };

    let clean = |ids: Option<Vec<String>>| -> Vec<String> {
        ids.unwrap_or_default()
            .into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };

    items
        .into_iter()
        .filter_map(|dev| {
            let code = dev.config_manager_error_code.unwrap_or(0);
            if !is_reportable_problem_code(code) {
                return None;
            }
            Some(ProblemDevice {
                name: dev
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Unknown device")
                    .to_string(),
                pnp_device_id: dev.pnp_device_id.unwrap_or_default().trim().to_string(),
                error_code: code,
                hardware_ids: clean(dev.hardware_id),
                compatible_ids: clean(dev.compatible_id),
            })
        })
        .collect()
}

#[cfg(not(windows))]
pub fn query_problem_devices() -> Vec<ProblemDevice> {
    Vec::new()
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
    let trimmed = raw.trim().to_ascii_uppercase();
    let mut segments = trimmed.split('\\');
    let enumerator = segments.next()?.trim();
    let device = segments.next()?.trim();
    if enumerator.is_empty() || device.is_empty() {
        return None;
    }
    if matches!(enumerator, "ROOT" | "SWD" | "SW" | "DISPLAY" | "STORAGE" | "UMB" | "HTREE") {
        return None;
    }

    let tokens: Vec<&str> = device.split('&').filter(|t| !t.is_empty()).collect();
    let find = |prefix: &str| tokens.iter().copied().find(|t| t.starts_with(prefix));

    let short = match enumerator {
        "PCI" => match (find("VEN_"), find("DEV_")) {
            (Some(v), Some(d)) => format!("{v}&{d}"),
            _ => strip_rev(&tokens),
        },
        "HDAUDIO" => match (find("FUNC_"), find("VEN_"), find("DEV_")) {
            (Some(f), Some(v), Some(d)) => format!("{f}&{v}&{d}"),
            _ => strip_rev(&tokens),
        },
        _ => match (find("VID_"), find("PID_")) {
            (Some(v), Some(p)) => format!("{v}&{p}"),
            _ => strip_rev(&tokens),
        },
    };
    if short.is_empty() {
        return None;
    }
    Some(format!("{enumerator}\\{short}"))
}

fn strip_rev(tokens: &[&str]) -> String {
    tokens
        .iter()
        .copied()
        .filter(|t| !t.starts_with("REV_"))
        .collect::<Vec<_>>()
        .join("&")
}

/// Microsoft Update Catalog search URL for an already shortened hardware ID (percent-encoded,
/// including `\` and `&`).
pub fn update_catalog_search_url(hwid: &str) -> String {
    format!("{UPDATE_CATALOG_SEARCH}{}", percent_encode(hwid))
}

/// Catalog search URL for a device instance path or hardware ID, if one makes sense.
pub fn update_catalog_url_for(raw_id: &str) -> Option<String> {
    normalize_hwid_for_catalog(raw_id).map(|h| update_catalog_search_url(&h))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_real_world_hardware_ids_per_bus() {
        // NVIDIA RTX 3060 Ti (full instance path incl. SUBSYS, REV and instance suffix)
        assert_eq!(
            normalize_hwid_for_catalog(
                r"PCI\VEN_10DE&DEV_2489&SUBSYS_88AD1043&REV_A1\4&2E0B1D3A&0&0019"
            )
            .as_deref(),
            Some(r"PCI\VEN_10DE&DEV_2489")
        );
        // Intel Wi-Fi hardware ID (lowercase input)
        assert_eq!(
            normalize_hwid_for_catalog(r"pci\ven_8086&dev_2725&subsys_00248086&rev_1a").as_deref(),
            Some(r"PCI\VEN_8086&DEV_2725")
        );
        // USB composite interface
        assert_eq!(
            normalize_hwid_for_catalog(r"USB\VID_0BDA&PID_8771&REV_0200&MI_00").as_deref(),
            Some(r"USB\VID_0BDA&PID_8771")
        );
        // HID device uses VID/PID too
        assert_eq!(
            normalize_hwid_for_catalog(r"HID\VID_046D&PID_C52B&MI_02&COL01").as_deref(),
            Some(r"HID\VID_046D&PID_C52B")
        );
        // Realtek HD Audio codec
        assert_eq!(
            normalize_hwid_for_catalog(r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897&SUBSYS_10438882&REV_1003")
                .as_deref(),
            Some(r"HDAUDIO\FUNC_01&VEN_10EC&DEV_0897")
        );
        // ACPI IDs stay as they are
        assert_eq!(
            normalize_hwid_for_catalog(r"ACPI\INT33A0").as_deref(),
            Some(r"ACPI\INT33A0")
        );
        assert_eq!(
            normalize_hwid_for_catalog(r"ACPI\VEN_INT&DEV_33A0").as_deref(),
            Some(r"ACPI\VEN_INT&DEV_33A0")
        );
        // Unknown bus: only REV_ is dropped
        assert_eq!(
            normalize_hwid_for_catalog(r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}_VID&0001005D&REV_0100")
                .as_deref(),
            Some(r"BTHENUM\{0000110B-0000-1000-8000-00805F9B34FB}_VID&0001005D")
        );
    }

    #[test]
    fn rejects_pseudo_and_software_devices() {
        assert_eq!(normalize_hwid_for_catalog(r"DISPLAY\BASIC"), None);
        assert_eq!(normalize_hwid_for_catalog(r"ROOT\BasicDisplay\0000"), None);
        assert_eq!(normalize_hwid_for_catalog(r"SWD\MMDEVAPI\{0.0.0.00000000}"), None);
        assert_eq!(normalize_hwid_for_catalog("garbage"), None);
        assert_eq!(normalize_hwid_for_catalog(""), None);
    }

    #[test]
    fn builds_percent_encoded_catalog_url() {
        assert_eq!(
            update_catalog_search_url(r"PCI\VEN_10DE&DEV_2489"),
            "https://www.catalog.update.microsoft.com/Search.aspx?q=PCI%5CVEN_10DE%26DEV_2489"
        );
        assert_eq!(
            update_catalog_url_for(r"USB\VID_0BDA&PID_8771&REV_0200").as_deref(),
            Some("https://www.catalog.update.microsoft.com/Search.aspx?q=USB%5CVID_0BDA%26PID_8771")
        );
    }

    #[cfg(windows)]
    #[test]
    fn live_wmi_query_returns_only_reportable_devices() {
        for dev in query_problem_devices() {
            assert!(is_reportable_problem_code(dev.error_code), "{dev:?}");
            assert!(!dev.name.is_empty());
        }
    }

    #[test]
    fn problem_device_prefers_first_hardware_id_and_classifies_codes() {
        let dev = ProblemDevice {
            name: "Network Controller".into(),
            pnp_device_id: r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086&REV_1A\4&1&0".into(),
            error_code: 28,
            hardware_ids: vec![
                r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086&REV_1A".into(),
                r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086".into(),
            ],
            compatible_ids: vec![r"PCI\VEN_8086&CC_028000".into()],
        };
        assert!(dev.is_missing_driver());
        assert_eq!(dev.catalog_hwid().as_deref(), Some(r"PCI\VEN_8086&DEV_2725"));
        assert_eq!(dev.all_ids().count(), 3);

        assert!(is_reportable_problem_code(28));
        assert!(is_reportable_problem_code(10));
        assert!(!is_reportable_problem_code(0));
        assert!(!is_reportable_problem_code(22));
        assert!(!is_reportable_problem_code(45));
        assert!(problem_code_description(28).contains("No driver"));
    }
}
