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

use crate::tasks::TaskOutcome;
use bootstick_core::hardware::pnp_check::ProblemDevice;
use bootstick_core::system::{hidden_command, ps, run_with_timeout};
use serde::Deserialize;
use std::time::Duration;

/// Upper bound for search + download + install (the first scan on a fresh install alone can take
/// several minutes, and GPU drivers are often several hundred MB).
const WINDOWS_UPDATE_TIMEOUT: Duration = Duration::from_secs(45 * 60);

/// Uppercase Windows Update Agent HRESULTs that indicate "no usable internet connection"
/// (matched case-insensitively via [`has_net_hr`]).
const NETWORK_HRESULTS: [&str; 7] = [
    "0X8024402C", // WU_E_PT_WINHTTP_NAME_NOT_RESOLVED
    "0X80244022", // WU_E_PT_HTTP_STATUS_SERVICE_UNAVAIL
    "0X8024401C", // WU_E_PT_HTTP_STATUS_REQUEST_TIMEOUT
    "0X80072EE7", // ERROR_WINHTTP_NAME_NOT_RESOLVED
    "0X80072EFD", // ERROR_WINHTTP_CANNOT_CONNECT
    "0X80072EFE", // ERROR_WINHTTP_CONNECTION_ERROR
    "0X80072F8F", // ERROR_WINHTTP_SECURE_FAILURE (wrong clock / captive portal)
];

/// Searches Microsoft Update (`ServerSelection = 2`) for drivers, downloads and installs the
/// selected offers, and prints one compact JSON summary.
///
/// VM-verified behaviors:
/// - Unwraps `InnerException` so the real WUA HRESULT is read instead of PowerShell wrapper codes.
/// - Retries `0x80240016` (another installation in progress) and `0x8024001E` (service shutting
///   down) both when thrown and when returned per-update by `GetUpdateResult`.
/// - Captures the real per-update download HRESULT (`$dr.GetUpdateResult($i).HResult`) when a
///   driver fails to download, so network errors are classified accurately.
/// - Reconciles failed items against a final search: any update Windows Update installed in
///   parallel is reported as installed instead of failed.
/// - Never auto-accepts EULAs and never triggers a reboot.
const WU_DRIVER_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$all = $env:BOOTSTICK_WU_INSTALL_ALL -eq '1'; $miss = @{}
foreach ($id in ($env:BOOTSTICK_WU_MISSING_IDS -split '\|')) { $t = $id.Trim(); if ($t) { $miss[$t.ToUpperInvariant()] = $true } }
$out = [ordered]@{ found=0; selected=0; installed=@(); failed=@(); skipped_eula=@(); reboot_required=$false; error=$null; hresult=$null }
function Get-In($err) { $e = $err.Exception; while ($e.InnerException) { $e = $e.InnerException }; $e }
function Get-Hr($e) { '0x{0:X8}' -f ((Get-In $e).HResult -band 0xFFFFFFFF) }
$retryable = @('0x80240016', '0x8024001E')
function Invoke-WithRetry([scriptblock]$a) { for ($k = 1; ; $k++) { try { return (& $a) } catch { if ($k -lt 3 -and $retryable -contains (Get-Hr $_)) { Start-Sleep -Seconds 45 } else { throw } } } }
try {
 $s = New-Object -ComObject Microsoft.Update.Session; $s.ClientApplicationID = 'Bootstick Maker'
 $searcher = $s.CreateUpdateSearcher(); $searcher.ServerSelection = 2
 $res = Invoke-WithRetry { $searcher.Search("IsInstalled=0 and Type='Driver' and IsHidden=0") }
 $out.found = $res.Updates.Count; $sel = New-Object -ComObject Microsoft.Update.UpdateColl
 foreach ($u in $res.Updates) {
  $h = [string]$u.DriverHardwareID
  if (-not (($h -and $miss.ContainsKey($h.Trim().ToUpperInvariant())) -or ($all -and -not $u.BrowseOnly))) { continue }
  if (-not $u.EulaAccepted) { $out.skipped_eula += [string]$u.Title; continue }
  [void]$sel.Add($u)
 }
 $out.selected = $sel.Count
 if ($sel.Count -gt 0) {
  $downloader = $s.CreateUpdateDownloader(); $downloader.Updates = $sel
  $dr = Invoke-WithRetry { $downloader.Download() }
  $fail = @(); $pend = New-Object -ComObject Microsoft.Update.UpdateColl
  for ($i = 0; $i -lt $sel.Count; $i++) {
   $u = $sel.Item($i)
   if ($u.IsDownloaded) { [void]$pend.Add($u) } else {
    $dhr = 'download'; try { $dhr = '0x{0:X8}' -f ($dr.GetUpdateResult($i).HResult -band 0xFFFFFFFF) } catch {}
    $fail += [pscustomobject]@{ Id=[string]$u.Identity.UpdateID; Title=[string]$u.Title; HResult=$dhr }
   }
  }
  for ($rd = 1; $rd -le 3 -and $pend.Count -gt 0; $rd++) {
   $installer = $s.CreateUpdateInstaller(); $w = 0
   while ($installer.IsBusy -and $w -lt 600) { Start-Sleep -Seconds 15; $w += 15 }
   $installer.Updates = $pend; $ir = Invoke-WithRetry { $installer.Install() }
   if ($ir.RebootRequired) { $out.reboot_required = $true }
   $ag = New-Object -ComObject Microsoft.Update.UpdateColl
   for ($i = 0; $i -lt $pend.Count; $i++) {
    $res = $ir.GetUpdateResult($i); $u = $pend.Item($i); $hr = '0x{0:X8}' -f ($res.HResult -band 0xFFFFFFFF)
    if ($res.ResultCode -eq 2 -or $res.ResultCode -eq 3) { $out.installed += [string]$u.Title; if ($res.RebootRequired) { $out.reboot_required = $true } }
    elseif ($rd -lt 3 -and $retryable -contains $hr) { [void]$ag.Add($u) }
    else { $fail += [pscustomobject]@{ Id=[string]$u.Identity.UpdateID; Title=[string]$u.Title; HResult=$hr } }
   }
   $pend = $ag; if ($pend.Count -gt 0) { Start-Sleep -Seconds 45 }
  }
  if ($fail.Count -gt 0) {
   $stillOffered = $null
   try { $stillOffered = @{}; foreach ($u in (Invoke-WithRetry { $searcher.Search("IsInstalled=0 and Type='Driver' and IsHidden=0") }).Updates) { $stillOffered[[string]$u.Identity.UpdateID] = $true } } catch { $stillOffered = $null }
   foreach ($f in $fail) {
    if ($null -ne $stillOffered -and -not $stillOffered.ContainsKey($f.Id)) { $out.installed += ('{0} (installed by Windows Update in parallel)' -f $f.Title) }
    else { $out.failed += ('{0} ({1})' -f $f.Title, $f.HResult) }
   }
  }
 }
} catch { $out.error = (Get-In $_).Message; $out.hresult = Get-Hr $_ }
$out | ConvertTo-Json -Compress -Depth 3"#;

/// JSON summary printed by [`WU_DRIVER_SCRIPT`].
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct WuDriverReport {
    #[serde(default)]
    pub found: u32,
    #[serde(default)]
    pub selected: u32,
    #[serde(default, deserialize_with = "ps::deserialize_string_or_vec")]
    pub installed: Vec<String>,
    #[serde(default, deserialize_with = "ps::deserialize_string_or_vec")]
    pub failed: Vec<String>,
    #[serde(default, deserialize_with = "ps::deserialize_string_or_vec")]
    pub skipped_eula: Vec<String>,
    #[serde(default)]
    pub reboot_required: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub hresult: Option<String>,
}

/// Returns every deduplicated hardware/compatible ID of devices missing a driver (Code 28),
/// for targeted matching against Windows Update driver offers.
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
/// "Bootstick for another Computer"; otherwise only drivers matching `missing_ids` are installed.
pub fn install_drivers_from_windows_update(
    install_all: bool,
    missing_ids: &[String],
) -> TaskOutcome {
    let joined = missing_ids.join("|");
    let env = [
        (
            "BOOTSTICK_WU_INSTALL_ALL",
            if install_all { "1" } else { "0" },
        ),
        ("BOOTSTICK_WU_MISSING_IDS", joined.as_str()),
    ];
    match ps::run_json_with_timeout::<WuDriverReport, _, _>(
        WU_DRIVER_SCRIPT,
        &env,
        WINDOWS_UPDATE_TIMEOUT,
    ) {
        Ok(r) => summarize(&r),
        Err(e) => TaskOutcome::err(format!("Windows Update driver step failed: {e}")),
    }
}

/// Lets Plug and Play re-enumerate devices so newly installed drivers bind before the final check.
pub fn rescan_devices() {
    let mut cmd = hidden_command("pnputil.exe");
    cmd.arg("/scan-devices");
    let _ = run_with_timeout(cmd, Duration::from_secs(120), None);
}

fn has_net_hr(text: &str) -> bool {
    let up = text.to_ascii_uppercase();
    NETWORK_HRESULTS.iter().any(|h| up.contains(h))
}

/// Turns the script's JSON report into a [`TaskOutcome`] (pure, testable offline).
pub fn summarize(r: &WuDriverReport) -> TaskOutcome {
    let eula = if r.skipped_eula.is_empty() {
        String::new()
    } else {
        format!(
            " Skipped (license must be accepted manually in Windows Update): {}.",
            r.skipped_eula.join(", ")
        )
    };
    if let Some(ref err) = r.error {
        let hr = r.hresult.as_deref().unwrap_or("").to_ascii_uppercase();
        let net = has_net_hr(&hr);
        // 0x80070422 = ERROR_SERVICE_DISABLED (Windows Update service disabled by policy)
        let message = if hr == "0X80070422" {
            "Windows Update service is disabled on this PC — drivers could not be searched.".into()
        } else if net {
            format!("Windows Update could not be reached ({hr}). Connect to the internet and click 'Retry Failed'.")
        } else {
            format!("Windows Update driver step failed ({hr}): {}", err.trim())
        };
        return TaskOutcome {
            success: false,
            message,
            restart_recommended: r.reboot_required,
            needs_network: net,
        };
    }
    if r.selected == 0 {
        return TaskOutcome::ok(format!(
            "No additional drivers needed from Windows Update ({} offer(s) checked).{eula}",
            r.found
        ));
    }
    if !r.failed.is_empty() {
        return TaskOutcome {
            success: false,
            message: format!(
                "Installed {} of {} driver(s) from Windows Update; failed: {}.{eula}",
                r.installed.len(),
                r.selected,
                r.failed.join(", ")
            ),
            restart_recommended: r.reboot_required,
            needs_network: r.failed.iter().any(|f| has_net_hr(f)),
        };
    }
    let rb = if r.reboot_required {
        " Restart your PC to finish."
    } else {
        ""
    };
    TaskOutcome {
        success: true,
        message: format!(
            "Installed {} driver(s) from Windows Update: {}.{rb}{eula}",
            r.installed.len(),
            r.installed.join(", ")
        ),
        restart_recommended: r.reboot_required,
        needs_network: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_targets_drivers_from_windows_update_without_auto_reboot_or_eula_accept() {
        // Real WUA HRESULT must be read from the innermost exception; download/install are
        // retried; per-update download/install HRESULTs are captured; updates installed by
        // Windows in parallel are reconciled as installed (VM test finding).
        for n in [
            "Microsoft.Update.Session",
            "IsInstalled=0 and Type='Driver' and IsHidden=0",
            "$searcher.ServerSelection = 2",
            "$u.BrowseOnly",
            "DriverHardwareID",
            "'0x80240016', '0x8024001E'",
            "while ($e.InnerException)",
            "Invoke-WithRetry { $downloader.Download() }",
            "Invoke-WithRetry { $installer.Install() }",
            "$u.IsDownloaded",
            "$dr.GetUpdateResult($i)",
            "$res = $ir.GetUpdateResult($i)",
            "$retryable -contains $hr",
            "$stillOffered.ContainsKey($f.Id)",
            "$env:BOOTSTICK_WU_MISSING_IDS",
        ] {
            assert!(WU_DRIVER_SCRIPT.contains(n), "missing {n}");
        }
        assert!(!WU_DRIVER_SCRIPT.contains("AcceptEula"));
        assert!(!WU_DRIVER_SCRIPT
            .to_ascii_lowercase()
            .contains("restart-computer"));
        assert!(!WU_DRIVER_SCRIPT.contains("shutdown"));
    }

    #[test]
    fn parses_powershell_json_including_single_string_arrays() {
        let raw = r#"{"found":3,"selected":1,"installed":"Realtek - Net","failed":[],"skipped_eula":null,"reboot_required":true,"error":null,"hresult":null}"#;
        let rep: WuDriverReport = ps::parse_json_stdout(raw).unwrap();
        assert_eq!(rep.installed, vec!["Realtek - Net".to_string()]);
        assert!(rep.failed.is_empty());
        assert!(rep.skipped_eula.is_empty());

        let ok = summarize(&rep);
        assert!(ok.success);
        assert!(ok.restart_recommended);
        assert!(ok.message.contains("Installed 1 driver(s)"));
    }

    #[test]
    fn classifies_network_disabled_service_and_partial_failures() {
        let o = summarize(&WuDriverReport {
            error: Some("err".into()),
            hresult: Some("0x8024402c".into()),
            reboot_required: true,
            ..Default::default()
        });
        assert!(!o.success);
        assert!(o.needs_network);
        assert!(o.restart_recommended);
        assert!(o.message.contains("Retry Failed"));

        let d = summarize(&WuDriverReport {
            error: Some("disabled".into()),
            hresult: Some("0x80070422".into()),
            ..Default::default()
        });
        assert!(!d.success);
        assert!(!d.needs_network);
        assert!(d.message.contains("disabled"));

        let p = summarize(&WuDriverReport {
            found: 4,
            selected: 2,
            installed: vec!["Intel".into()],
            failed: vec!["NVIDIA (0x80072EFD)".into()],
            ..Default::default()
        });
        assert!(!p.success);
        assert!(p.needs_network);
        assert!(p.message.contains("Installed 1 of 2"));

        let n = summarize(&WuDriverReport {
            found: 5,
            skipped_eula: vec!["Vendor".into()],
            ..Default::default()
        });
        assert!(n.success);
        assert!(n.message.contains("5 offer(s) checked"));
        assert!(n.message.contains("Vendor"));
    }

    #[test]
    fn collects_ids_only_from_devices_without_driver() {
        let m = ProblemDevice {
            name: "Wi-Fi".into(),
            pnp_device_id: r"PCI\VEN_8086&DEV_2725\4&1".into(),
            error_code: 28,
            hardware_ids: vec![r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086".into()],
            compatible_ids: vec![r"PCI\VEN_8086&CC_028000".into()],
        };
        let b = ProblemDevice {
            name: "Cam".into(),
            pnp_device_id: r"USB\VID_046D&PID_085C\1".into(),
            error_code: 10,
            hardware_ids: vec![r"USB\VID_046D&PID_085C".into()],
            compatible_ids: Vec::new(),
        };
        assert_eq!(
            missing_driver_ids(&[m.clone(), b, m]),
            vec![
                r"PCI\VEN_8086&CC_028000",
                r"PCI\VEN_8086&DEV_2725&SUBSYS_00248086"
            ]
        );
    }
}
