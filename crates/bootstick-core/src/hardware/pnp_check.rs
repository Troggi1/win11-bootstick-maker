use serde::Deserialize;

pub const CODE_NO_DRIVER: u32 = 28;
const UPDATE_CATALOG_SEARCH: &str = "https://www.catalog.update.microsoft.com/Search.aspx?q=";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemDevice {
    pub name: String,
    pub pnp_device_id: String,
    pub error_code: u32,
    pub hardware_ids: Vec<String>,
    pub compatible_ids: Vec<String>,
}

impl ProblemDevice {
    pub fn is_missing_driver(&self) -> bool {
        self.error_code == CODE_NO_DRIVER
    }
    pub fn all_ids(&self) -> impl Iterator<Item = &str> {
        self.hardware_ids
            .iter()
            .chain(&self.compatible_ids)
            .map(String::as_str)
    }
    pub fn catalog_hwid(&self) -> Option<String> {
        self.hardware_ids
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(self.pnp_device_id.as_str()))
            .find_map(normalize_hwid_for_catalog)
    }
    pub fn catalog_url(&self) -> Option<String> {
        self.catalog_hwid().map(|h| update_catalog_search_url(&h))
    }
}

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

pub fn is_reportable_problem_code(code: u32) -> bool {
    !matches!(code, 0 | 22 | 45)
}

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

pub fn update_catalog_url_for(raw: &str) -> Option<String> {
    normalize_hwid_for_catalog(raw).map(|h| update_catalog_search_url(&h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_hwids_builds_urls_and_queries_wmi() {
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
            (r"DISPLAY\BASIC", None),
            (r"ROOT\BasicDisplay\0000", None),
            (r"SWD\MMDEVAPI\{0.0.0.00000000}", None),
            ("garbage", None),
            ("", None),
        ] {
            assert_eq!(normalize_hwid_for_catalog(raw).as_deref(), exp, "{raw}");
        }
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

        let dev = ProblemDevice {
            name: "EC".into(),
            pnp_device_id: r"ACPI\PNP0C09\0".into(),
            error_code: 28,
            hardware_ids: vec!["*PNP0C09".into(), r"ACPI\PNP0C09".into()],
            compatible_ids: vec![r"PCI\VEN_8086&CC_028000".into()],
        };
        assert!(
            dev.is_missing_driver()
                && dev.all_ids().count() == 3
                && dev.catalog_hwid().as_deref() == Some(r"ACPI\PNP0C09")
        );
        assert!(
            is_reportable_problem_code(28)
                && is_reportable_problem_code(10)
                && !is_reportable_problem_code(0)
                && !is_reportable_problem_code(22)
                && !is_reportable_problem_code(45)
                && problem_code_description(28).contains("No driver")
        );
        for d in query_problem_devices() {
            assert!(is_reportable_problem_code(d.error_code) && !d.name.is_empty());
        }
    }
}
