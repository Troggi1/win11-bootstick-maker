//! Installs missing device drivers through the official Windows Update Agent API
//! (`Microsoft.Update.Session`) during `first-logon`.
//!
//! Selection rules (never replace drivers that already work):
//! - A driver offer whose `DriverHardwareID` matches a device without a driver (Code 28) is installed.
//! - Only for "Bootstick for another Computer": every other non-optional offer (`BrowseOnly = false`)
//!   is installed too. Optional offers are skipped unless they fix a Code 28 device.
//! - Offers that require accepting a license (EULA) are skipped and listed, never auto-accepted.
//!
//! No automatic restart: `RebootRequired` only sets `restart_recommended`.

use std::time::Duration;

use serde::{Deserialize, Deserializer};

use bootstick_core::hardware::pnp_check::ProblemDevice;
use bootstick_core::system::{hidden_command, ps, run_with_timeout};

/// Upper bound for search + download + install (the first scan on a fresh install alone can take
/// several minutes, GPU drivers are often several hundred MB).
const WINDOWS_UPDATE_TIMEOUT: Duration = Duration::from_secs(45 * 60);
const SCAN_DEVICES_TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// Windows Update Agent HRESULTs that mean "no usable internet connection".
const NETWORK_HRESULTS: [&str; 7] = [
    "0x8024402C", // WU_E_PT_WINHTTP_NAME_NOT_RESOLVED
    "0x80244022", // WU_E_PT_HTTP_STATUS_SERVICE_UNAVAIL
    "0x8024401C", // WU_E_PT_HTTP_STATUS_REQUEST_TIMEOUT
    "0x80072EE7", // ERROR_WINHTTP_NAME_NOT_RESOLVED
    "0x80072EFD", // ERROR_WINHTTP_CANNOT_CONNECT
    "0x80072EFE", // ERROR_WINHTTP_CONNECTION_ERROR
    "0x80072F8F", // ERROR_WINHTTP_SECURE_FAILURE (wrong clock / captive portal)
];
/// `ERROR_SERVICE_DISABLED`: the Windows Update service was disabled (e.g. by policy).
const SERVICE_DISABLED_HRESULT: &str = "0x80070422";

/// Searches Windows Update for drivers, installs the selected ones and prints one JSON line.
/// `0x80240016` (another installation in progress) and `0x8024001E` (service shutting down) are
/// typical right after the first sign-in and are retried with a pause.
const WU_DRIVER_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$installAll = $env:BOOTSTICK_WU_INSTALL_ALL -eq '1'
$missing = @{}
foreach ($id in ($env:BOOTSTICK_WU_MISSING_IDS -split '\|')) {
    $t = $id.Trim()
    if ($t) { $missing[$t.ToUpperInvariant()] = $true }
}
$out = [ordered]@{
    found = 0; selected = 0; installed = @(); failed = @(); skipped_eula = @()
    reboot_required = $false; error = $null; hresult = $null
}
function Get-InnermostException($err) {
    $e = $err.Exception
    while ($e.InnerException) { $e = $e.InnerException }
    $e
}
# Unwraps MethodInvocationException/RuntimeException so the real WUA HRESULT is used
function Get-HResultHex($err) { '0x{0:X8}' -f ((Get-InnermostException $err).HResult -band 0xFFFFFFFF) }
$retryable = @('0x80240016', '0x8024001E')
function Invoke-WithRetry([scriptblock]$action) {
    for ($attempt = 1; ; $attempt++) {
        try { return (& $action) }
        catch {
            $hr = Get-HResultHex $_
            if ($attempt -lt 3 -and $retryable -contains $hr) { Start-Sleep -Seconds 45 } else { throw }
        }
    }
}
try {
    $session = New-Object -ComObject Microsoft.Update.Session
    $session.ClientApplicationID = 'Bootstick Maker'
    $searcher = $session.CreateUpdateSearcher()
    $searcher.ServerSelection = 2
    $result = Invoke-WithRetry { $searcher.Search("IsInstalled=0 and Type='Driver' and IsHidden=0") }
    $out.found = $result.Updates.Count
    $toInstall = New-Object -ComObject Microsoft.Update.UpdateColl
    foreach ($u in $result.Updates) {
        $hwid = [string]$u.DriverHardwareID
        $fixesMissing = $hwid -and $missing.ContainsKey($hwid.Trim().ToUpperInvariant())
        $wanted = $fixesMissing -or ($installAll -and -not $u.BrowseOnly)
        if (-not $wanted) { continue }
        if (-not $u.EulaAccepted) { $out.skipped_eula += [string]$u.Title; continue }
        [void]$toInstall.Add($u)
    }
    $out.selected = $toInstall.Count
    if ($toInstall.Count -gt 0) {
        $downloader = $session.CreateUpdateDownloader()
        $downloader.Updates = $toInstall
        [void](Invoke-WithRetry { $downloader.Download() })
        $notInstalled = @()
        # Only install what actually finished downloading; the rest counts as failed
        $pending = New-Object -ComObject Microsoft.Update.UpdateColl
        for ($i = 0; $i -lt $toInstall.Count; $i++) {
            $u = $toInstall.Item($i)
            if ($u.IsDownloaded) { [void]$pending.Add($u) }
            else { $notInstalled += [pscustomobject]@{ Id = [string]$u.Identity.UpdateID; Title = [string]$u.Title; HResult = 'download' } }
        }
        # Right after the first sign-in Windows installs its own updates in parallel: a single update
        # may then come back with 0x80240016 (no exception) and is installed again after a pause.
        for ($round = 1; $round -le 3 -and $pending.Count -gt 0; $round++) {
            $installer = $session.CreateUpdateInstaller()
            $waited = 0
            while ($installer.IsBusy -and $waited -lt 600) { Start-Sleep -Seconds 15; $waited += 15 }
            $installer.Updates = $pending
            $ir = Invoke-WithRetry { $installer.Install() }
            if ($ir.RebootRequired) { $out.reboot_required = $true }
            $again = New-Object -ComObject Microsoft.Update.UpdateColl
            for ($i = 0; $i -lt $pending.Count; $i++) {
                $res = $ir.GetUpdateResult($i)
                $u = $pending.Item($i)
                $hr = '0x{0:X8}' -f ($res.HResult -band 0xFFFFFFFF)
                if ($res.ResultCode -eq 2 -or $res.ResultCode -eq 3) {
                    $out.installed += [string]$u.Title
                    if ($res.RebootRequired) { $out.reboot_required = $true }
                } elseif ($round -lt 3 -and $retryable -contains $hr) {
                    [void]$again.Add($u)
                } else {
                    $notInstalled += [pscustomobject]@{ Id = [string]$u.Identity.UpdateID; Title = [string]$u.Title; HResult = $hr }
                }
            }
            $pending = $again
            if ($pending.Count -gt 0) { Start-Sleep -Seconds 45 }
        }
        # Reconcile: an update Windows Update no longer offers was installed by Windows itself meanwhile
        if ($notInstalled.Count -gt 0) {
            $stillOffered = $null
            try {
                $stillOffered = @{}
                $recheck = Invoke-WithRetry { $searcher.Search("IsInstalled=0 and Type='Driver' and IsHidden=0") }
                foreach ($u in $recheck.Updates) { $stillOffered[[string]$u.Identity.UpdateID] = $true }
            } catch { $stillOffered = $null }
            foreach ($f in $notInstalled) {
                if ($null -ne $stillOffered -and -not $stillOffered.ContainsKey($f.Id)) { $out.installed += ('{0} (installed by Windows Update in parallel)' -f $f.Title) }
                else { $out.failed += ('{0} ({1})' -f $f.Title, $f.HResult) }
            }
        }
    }
} catch {
    $out.error = (Get-InnermostException $_).Message
    $out.hresult = Get-HResultHex $_
}
$out | ConvertTo-Json -Compress -Depth 3
"#;

/// JSON summary printed by [`WU_DRIVER_SCRIPT`].
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct WuDriverReport {
    #[serde(default)]
    pub found: u32,
    #[serde(default)]
    pub selected: u32,
    #[serde(default, deserialize_with = "one_or_many")]
    pub installed: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub failed: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub skipped_eula: Vec<String>,
    #[serde(default)]
    pub reboot_required: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub hresult: Option<String>,
}

/// Windows PowerShell 5.1 may serialize a one-element array as a bare string.
fn one_or_many<'de, D>(de: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        Many(Vec<String>),
        One(String),
        Null,
    }
    Ok(match OneOrMany::deserialize(de)? {
        OneOrMany::Many(v) => v,
        OneOrMany::One(s) => vec![s],
        OneOrMany::Null => Vec::new(),
    })
}

/// Result of the Windows Update driver step as shown in the task list and report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WuDriverOutcome {
    pub success: bool,
    pub message: String,
    pub restart_recommended: bool,
    /// True when the failure looks like a missing internet connection ("Retry Failed" helps).
    pub needs_network: bool,
}

/// Every hardware/compatible ID of the devices without a driver, for targeted matching.
pub fn missing_driver_ids(devices: &[ProblemDevice]) -> Vec<String> {
    let mut ids: Vec<String> = devices
        .iter()
        .filter(|d| d.is_missing_driver())
        .flat_map(|d| d.all_ids().map(str::to_string))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Runs the Windows Update driver search/installation. `install_all = true` only for
/// "Bootstick for another Computer"; otherwise only drivers for `missing_ids` are installed.
pub fn install_drivers_from_windows_update(
    install_all: bool,
    missing_ids: &[String],
) -> WuDriverOutcome {
    let joined_ids = missing_ids.join("|");
    let env = [
        ("BOOTSTICK_WU_INSTALL_ALL", if install_all { "1" } else { "0" }),
        ("BOOTSTICK_WU_MISSING_IDS", joined_ids.as_str()),
    ];
    match ps::run_json_with_timeout::<WuDriverReport, _, _>(
        WU_DRIVER_SCRIPT,
        &env,
        WINDOWS_UPDATE_TIMEOUT,
    ) {
        Ok(report) => summarize(&report),
        Err(e) => WuDriverOutcome {
            success: false,
            message: format!("Windows Update driver step failed: {e}"),
            restart_recommended: false,
            needs_network: false,
        },
    }
}

/// Lets Plug and Play re-enumerate devices so newly installed drivers bind before the final check.
pub fn rescan_devices() {
    let mut cmd = hidden_command("pnputil.exe");
    cmd.arg("/scan-devices");
    let _ = run_with_timeout(cmd, SCAN_DEVICES_TIMEOUT, None);
}

/// Turns the script's JSON report into a task outcome (pure, testable offline).
pub fn summarize(report: &WuDriverReport) -> WuDriverOutcome {
    let eula_note = if report.skipped_eula.is_empty() {
        String::new()
    } else {
        format!(
            " Skipped (license must be accepted manually in Windows Update): {}.",
            report.skipped_eula.join(", ")
        )
    };

    if let Some(ref err) = report.error {
        let hr = report.hresult.as_deref().unwrap_or("").to_ascii_uppercase();
        let needs_network = NETWORK_HRESULTS.iter().any(|h| h.eq_ignore_ascii_case(&hr));
        let message = if hr.eq_ignore_ascii_case(SERVICE_DISABLED_HRESULT) {
            "Windows Update service is disabled on this PC — drivers could not be searched.".into()
        } else if needs_network {
            format!("Windows Update could not be reached ({hr}). Connect to the internet and click 'Retry Failed'.")
        } else {
            format!("Windows Update driver search failed ({hr}): {}", err.trim())
        };
        return WuDriverOutcome {
            success: false,
            message,
            restart_recommended: false,
            needs_network,
        };
    }

    if report.selected == 0 {
        return WuDriverOutcome {
            success: true,
            message: format!(
                "No additional drivers needed from Windows Update ({} offer(s) checked).{eula_note}",
                report.found
            ),
            restart_recommended: false,
            needs_network: false,
        };
    }

    if !report.failed.is_empty() {
        return WuDriverOutcome {
            success: false,
            message: format!(
                "Installed {} of {} driver(s) from Windows Update; failed: {}.{eula_note}",
                report.installed.len(),
                report.selected,
                report.failed.join(", ")
            ),
            restart_recommended: report.reboot_required,
            needs_network: false,
        };
    }

    let restart_note = if report.reboot_required {
        " Restart your PC to finish."
    } else {
        ""
    };
    WuDriverOutcome {
        success: true,
        message: format!(
            "Installed {} driver(s) from Windows Update: {}.{restart_note}{eula_note}",
            report.installed.len(),
            report.installed.join(", ")
        ),
        restart_recommended: report.reboot_required,
        needs_network: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_targets_drivers_from_windows_update_without_auto_reboot_or_eula_accept() {
        let s = WU_DRIVER_SCRIPT;
        assert!(s.contains("Microsoft.Update.Session"));
        assert!(s.contains("IsInstalled=0 and Type='Driver' and IsHidden=0"));
        assert!(s.contains("$searcher.ServerSelection = 2"));
        assert!(s.contains("$u.BrowseOnly"));
        assert!(s.contains("DriverHardwareID"));
        assert!(s.contains("'0x80240016', '0x8024001E'"));
        // Real WUA HRESULT must be read from the innermost exception (PowerShell wraps some calls)
        assert!(s.contains("while ($e.InnerException)"));
        // Download and install are retried; only downloaded updates are installed
        assert!(s.contains("Invoke-WithRetry { $downloader.Download() }"));
        assert!(s.contains("Invoke-WithRetry { $installer.Install() }"));
        assert!(s.contains("$u.IsDownloaded"));
        // Per-update 0x80240016 (returned, not thrown) is retried; updates Windows installed in
        // parallel are reconciled as installed instead of reported as failed (VM test finding)
        assert!(s.contains("$res = $ir.GetUpdateResult($i)"));
        assert!(s.contains("$retryable -contains $hr"));
        assert!(s.contains("$stillOffered.ContainsKey($f.Id)"));
        assert!(s.contains("$env:BOOTSTICK_WU_MISSING_IDS"));
        assert!(!s.contains("AcceptEula"));
        assert!(!s.to_ascii_lowercase().contains("restart-computer"));
        assert!(!s.contains("shutdown"));
    }

    #[test]
    fn parses_powershell_json_including_single_string_arrays() {
        let raw = r#"{"found":3,"selected":1,"installed":"Realtek - Net - 10.68.0","failed":[],"skipped_eula":null,"reboot_required":true,"error":null,"hresult":null}"#;
        let report: WuDriverReport = ps::parse_json_stdout(raw).unwrap();
        assert_eq!(report.installed, vec!["Realtek - Net - 10.68.0".to_string()]);
        assert!(report.failed.is_empty());
        assert!(report.skipped_eula.is_empty());

        let outcome = summarize(&report);
        assert!(outcome.success);
        assert!(outcome.restart_recommended);
        assert!(outcome.message.contains("Installed 1 driver(s)"));
    }

    #[test]
    fn classifies_network_disabled_service_and_partial_failures() {
        let offline = WuDriverReport {
            error: Some("not resolved".into()),
            hresult: Some("0x8024402c".into()),
            ..Default::default()
        };
        let o = summarize(&offline);
        assert!(!o.success && o.needs_network);
        assert!(o.message.contains("Retry Failed"));

        let disabled = WuDriverReport {
            error: Some("service disabled".into()),
            hresult: Some("0x80070422".into()),
            ..Default::default()
        };
        let d = summarize(&disabled);
        assert!(!d.success && !d.needs_network);
        assert!(d.message.contains("disabled"));

        let partial = WuDriverReport {
            found: 4,
            selected: 2,
            installed: vec!["Intel - Net".into()],
            failed: vec!["NVIDIA - Display".into()],
            ..Default::default()
        };
        let p = summarize(&partial);
        assert!(!p.success);
        assert!(p.message.contains("Installed 1 of 2"));

        let nothing = WuDriverReport {
            found: 5,
            skipped_eula: vec!["Vendor Tool".into()],
            ..Default::default()
        };
        let n = summarize(&nothing);
        assert!(n.success);
        assert!(n.message.contains("5 offer(s) checked"));
        assert!(n.message.contains("Vendor Tool"));
    }

    #[test]
    fn collects_ids_only_from_devices_without_driver() {
        let missing = ProblemDevice {
            name: "Wi-Fi".into(),
            pnp_device_id: r"PCI\VEN_8086&DEV_2725\4&1".into(),
            error_code: 28,
            hardware_ids: vec![r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086".into()],
            compatible_ids: vec![r"PCI\VEN_8086&CC_028000".into()],
        };
        let broken = ProblemDevice {
            name: "Webcam".into(),
            pnp_device_id: r"USB\VID_046D&PID_085C\1".into(),
            error_code: 10,
            hardware_ids: vec![r"USB\VID_046D&PID_085C".into()],
            compatible_ids: Vec::new(),
        };
        let ids = missing_driver_ids(&[missing.clone(), broken, missing]);
        assert_eq!(
            ids,
            vec![
                r"PCI\VEN_8086&CC_028000".to_string(),
                r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086".to_string()
            ]
        );
    }
}
