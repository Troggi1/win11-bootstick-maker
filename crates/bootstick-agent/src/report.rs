use std::path::{Path, PathBuf};

use chrono::Local;

use bootstick_core::hardware::pnp_check::{problem_code_description, ProblemDevice};
use bootstick_core::model::config::SetupConfig;
use bootstick_core::system::hidden_command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Pending,
    Running,
    Success,
    Skipped,
    Failed,
}

/// Automatic retries at the next sign-in after runs that ended with failed tasks.
pub const MAX_AUTOMATIC_RETRIES: u32 = 3;

/// What happens with the `BootstickPostInstall` scheduled task after this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoRetry {
    /// Everything succeeded (or dry-run): the task is removed.
    NotNeeded,
    /// Failed tasks remain: the task stays and the agent retries them at the next sign-in.
    NextSignIn { attempt: u32, max: u32 },
    /// Failed tasks remain but the retry budget is used up: the task is removed.
    Exhausted { max: u32 },
}

/// Decides the automatic retry from the previous count of failed runs; returns the new count.
pub fn decide_auto_retry(previous_failed_runs: u32, has_failures: bool) -> (u32, AutoRetry) {
    if !has_failures {
        return (0, AutoRetry::NotNeeded);
    }
    let failed_runs = previous_failed_runs.saturating_add(1);
    if failed_runs <= MAX_AUTOMATIC_RETRIES {
        (
            failed_runs,
            AutoRetry::NextSignIn {
                attempt: failed_runs,
                max: MAX_AUTOMATIC_RETRIES,
            },
        )
    } else {
        (
            failed_runs,
            AutoRetry::Exhausted {
                max: MAX_AUTOMATIC_RETRIES,
            },
        )
    }
}

/// Report line describing the automatic retry decision (empty when nothing failed).
pub fn auto_retry_note(retry: AutoRetry) -> String {
    match retry {
        AutoRetry::NotNeeded => String::new(),
        AutoRetry::NextSignIn { attempt, max } => format!(
            "Auto-Retry:    Failed steps will be retried automatically at your next sign-in (attempt {attempt} of {max}).\n"
        ),
        AutoRetry::Exhausted { max } => format!(
            "Auto-Retry:    Stopped after {max} automatic attempts. To retry manually, run C:\\ProgramData\\Bootstick\\bootstick-agent.exe --phase first-logon as Administrator.\n"
        ),
    }
}

#[derive(Debug, Clone)]
pub struct TaskRecord {
    pub id: String,
    pub label: String,
    pub category: String,
    pub status: TaskStatus,
    pub detail: String,
    /// The task succeeded but asked for a restart (e.g. MSI 3010); survives "Retry Failed".
    pub restart_recommended: bool,
}

/// Immediately clears `AutoAdminLogon` and `DefaultPassword` from Winlogon at the very beginning
/// of `first-logon` so no plaintext password stays in Registry even if setup is interrupted.
pub fn clear_autologon_credentials(dry_run: bool) {
    if dry_run {
        return;
    }
    let key = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
    let _ = hidden_command("reg.exe")
        .args(["add", key, "/v", "AutoAdminLogon", "/t", "REG_SZ", "/d", "0", "/f"])
        .output();
    let _ = hidden_command("reg.exe")
        .args(["delete", key, "/v", "DefaultPassword", "/f"])
        .output();
}

/// Strips any `<Password>...</Password>` contents from an unattend XML string.
/// Returns `Some(sanitized)` if changes were made, or `None` if already empty/no passwords.
pub fn strip_xml_passwords(xml: &str) -> Option<String> {
    const OPEN: &str = "<Password>";
    const CLOSE: &str = "</Password>";
    const EMPTY: &str = "<Value></Value><PlainText>true</PlainText>";

    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    let mut changed = false;

    while let Some(start) = rest.find(OPEN) {
        let after_open = start + OPEN.len();
        let Some(end_rel) = rest[after_open..].find(CLOSE) else {
            break;
        };
        let inner = &rest[after_open..after_open + end_rel];
        let compact: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
        out.push_str(&rest[..after_open]);
        if compact.contains("<Value></Value>") || compact.contains("<Value/>") {
            out.push_str(inner);
        } else {
            out.push_str(EMPTY);
            changed = true;
        }
        rest = &rest[after_open + end_rel..];
    }

    out.push_str(rest);
    changed.then_some(out)
}

/// Sanitizes passwords in an XML file supporting both UTF-8 (with/without BOM) and UTF-16LE (with BOM),
/// since Windows Setup frequently writes cached Panther copies in UTF-16LE.
pub fn sanitize_unattend_xml_file(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };

    let (text, is_utf16) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        match String::from_utf16(&units) {
            Ok(s) => (s, true),
            Err(_) => return false,
        }
    } else {
        let rest = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
        match std::str::from_utf8(rest) {
            Ok(s) => (s.to_string(), false),
            Err(_) => return false,
        }
    };

    let Some(clean) = strip_xml_passwords(&text) else {
        return false;
    };

    if is_utf16 {
        let mut out = vec![0xFF, 0xFE];
        out.extend(clean.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(path, out).is_ok()
    } else {
        std::fs::write(path, clean.as_bytes()).is_ok()
    }
}

/// Renders the "Driver Check" report section from the final Device Manager scan.
/// `None` means the check did not run (dry-run).
pub fn render_driver_check_section(devices: Option<&[ProblemDevice]>) -> String {
    let Some(devices) = devices else {
        return String::new();
    };
    let mut out = String::from("\nDriver Check (Device Manager)\n-----------------------------\n");
    if devices.is_empty() {
        out.push_str("All detected devices have a working driver.\n");
        return out;
    }
    let missing = devices.iter().filter(|d| d.is_missing_driver()).count();
    out.push_str(&format!(
        "{} device(s) still need attention ({missing} without a driver):\n",
        devices.len()
    ));
    for dev in devices {
        out.push_str(&format!(
            "  - {}\n    {}\n",
            dev.name,
            problem_code_description(dev.error_code)
        ));
        if let Some(hwid) = dev.catalog_hwid() {
            out.push_str(&format!("    Hardware ID: {hwid}\n"));
        }
        if let Some(url) = dev.catalog_url() {
            out.push_str(&format!("    Search driver: {url}\n"));
        }
    }
    out.push_str(
        "Tip: Check Windows Update > Advanced options > Optional updates, or the manufacturer's support page.\n",
    );
    out
}

/// Cached unattend copies Windows Setup leaves on the installed PC. All of them can contain the
/// plaintext account password, so they are always cleaned and deleted after setup.
const CACHED_UNATTEND_FILES: [&str; 6] = [
    r"C:\Windows\Panther\unattend.xml",
    r"C:\Windows\Panther\unattend-original.xml",
    r"C:\Windows\Panther\autounattend.xml",
    r"C:\Windows\Panther\Unattend\unattend.xml",
    r"C:\Windows\Panther\UnattendGC\unattend.xml",
    r"C:\Windows\System32\Sysprep\unattend.xml",
];

/// Writes a clean summary report to the user's Desktop and ProgramData, sanitizes cached
/// unattend XML credentials in Panther (always) and on the USB stick (only when
/// `erase_usb_password_after_setup` is enabled), and removes the one-time scheduled task.
#[allow(clippy::too_many_arguments)]
pub fn finalize_and_write_report(
    config: &SetupConfig,
    records: &[TaskRecord],
    work_dir: &Path,
    usb_bootstick_dir: Option<&Path>,
    restart_recommended: bool,
    driver_check: Option<&[ProblemDevice]>,
    auto_retry: AutoRetry,
    dry_run: bool,
) -> Option<PathBuf> {
    let timestamp = Local::now().format("%Y-%m-%d %H:%M:%S");
    let ok_count = records
        .iter()
        .filter(|r| matches!(r.status, TaskStatus::Success | TaskStatus::Skipped))
        .count();
    let fail_count = records
        .iter()
        .filter(|r| r.status == TaskStatus::Failed)
        .count();

    let mut report = String::new();
    report.push_str("============================================================\n");
    report.push_str("  BOOTSTICK — AUTOMATED PC SETUP REPORT\n");
    report.push_str("============================================================\n");
    report.push_str(&format!("Timestamp:     {timestamp}\n"));
    report.push_str(&format!(
        "Target OS:     {}\n",
        config.windows.target_os.display_name()
    ));
    report.push_str(&format!("Computer Name: {}\n", config.windows.computer_name));
    report.push_str(&format!(
        "Result:        {ok_count} succeeded / {fail_count} failed (total {})\n",
        records.len()
    ));
    if restart_recommended {
        report.push_str("Notice:        One or more apps recommend restarting your PC.\n");
    }
    report.push_str(&auto_retry_note(auto_retry));
    report.push('\n');

    for rec in records {
        let tag = match rec.status {
            TaskStatus::Success => "[OK]     ",
            TaskStatus::Skipped => "[SKIPPED]",
            TaskStatus::Failed => "[FAILED] ",
            TaskStatus::Running => "[RUNNING]",
            TaskStatus::Pending => "[PENDING]",
        };
        report.push_str(&format!(
            "{tag} [{}] {}\n          {}\n",
            rec.category, rec.label, rec.detail
        ));
    }

    report.push_str(&render_driver_check_section(driver_check));

    report.push_str("\n------------------------------------------------------------\n");
    report.push_str("You can now safely unplug your USB drive.\n");
    report.push_str(
        "To undo applied registry tweaks anytime, run C:\\ProgramData\\Bootstick\\Undo_Bootstick_Tweaks.ps1 as Administrator.\n",
    );
    if fail_count > 0 {
        report.push_str(
            "Tip: Any failed apps can be retried in the setup window or manually via 'winget install <ID>'.\n",
        );
    }

    if dry_run {
        let p = work_dir.join("Setup_Report_DryRun.txt");
        let _ = std::fs::write(&p, &report);
        return Some(p);
    }

    let _ = std::fs::create_dir_all(work_dir);
    let prog_report = work_dir.join("Setup_Report.txt");
    let _ = std::fs::write(&prog_report, &report);

    let desktop_report =
        bootstick_core::system::desktop_dir().map(|d| d.join("Setup_Report.txt"));

    if let Some(ref p) = desktop_report {
        let _ = std::fs::write(p, &report);
    }

    // Remove the one-time scheduled task (MSA logon / LocalAccount resume) unless failed steps
    // should be retried automatically at the next sign-in
    if !matches!(auto_retry, AutoRetry::NextSignIn { .. }) {
        let _ = hidden_command("schtasks.exe")
            .args(["/Delete", "/TN", "BootstickPostInstall", "/F"])
            .output();
    }

    // Sanitize cached unattend XML copies in Panther (handles both UTF-8 and UTF-16LE!)
    for pf in CACHED_UNATTEND_FILES {
        let p = Path::new(pf);
        if p.is_file() {
            let _ = sanitize_unattend_xml_file(p);
            let _ = std::fs::remove_file(p);
        }
    }

    // Strip the password from autounattend.xml on the USB stick only when the user opted in
    // (otherwise the stick stays reusable for another installation with the same password)
    if !config.windows.erase_usb_password_after_setup {
        return desktop_report.or(Some(prog_report));
    }
    if let Some(usb_dir) = usb_bootstick_dir {
        if let Some(usb_root) = usb_dir.parent() {
            let usb_xml = usb_root.join("autounattend.xml");
            if usb_xml.is_file() {
                let _ = sanitize_unattend_xml_file(&usb_xml);
            }
        }
    }

    desktop_report.or(Some(prog_report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_unattend_cleanup_covers_setup_original_copy() {
        // Windows Setup leaves Panther\unattend-original.xml with the plaintext password (VM test)
        assert!(CACHED_UNATTEND_FILES
            .iter()
            .any(|p| p.eq_ignore_ascii_case(r"C:\Windows\Panther\unattend-original.xml")));
    }

    #[test]
    fn auto_retry_keeps_task_for_three_failed_runs_then_gives_up() {
        assert_eq!(decide_auto_retry(0, false), (0, AutoRetry::NotNeeded));
        assert_eq!(decide_auto_retry(2, false), (0, AutoRetry::NotNeeded));
        assert_eq!(
            decide_auto_retry(0, true),
            (1, AutoRetry::NextSignIn { attempt: 1, max: 3 })
        );
        assert_eq!(
            decide_auto_retry(2, true),
            (3, AutoRetry::NextSignIn { attempt: 3, max: 3 })
        );
        assert_eq!(decide_auto_retry(3, true), (4, AutoRetry::Exhausted { max: 3 }));

        assert!(auto_retry_note(AutoRetry::NotNeeded).is_empty());
        assert!(auto_retry_note(AutoRetry::NextSignIn { attempt: 2, max: 3 }).contains("attempt 2 of 3"));
        let exhausted = auto_retry_note(AutoRetry::Exhausted { max: 3 });
        assert!(exhausted.contains("Stopped after 3"));
        assert!(exhausted.contains(r"C:\ProgramData\Bootstick\bootstick-agent.exe --phase first-logon"));
    }

    #[test]
    fn driver_check_section_lists_devices_with_catalog_links() {
        assert!(render_driver_check_section(None).is_empty());
        assert!(render_driver_check_section(Some(&[])).contains("All detected devices have a working driver"));

        let devices = [ProblemDevice {
            name: "PCI Device".into(),
            pnp_device_id: r"PCI\VEN_8086&DEV_A0E8&SUBSYS_00000000&REV_20\3&11583659&0&A8".into(),
            error_code: 28,
            hardware_ids: vec![r"PCI\VEN_8086&DEV_A0E8&SUBSYS_00000000&REV_20".into()],
            compatible_ids: Vec::new(),
        }];
        let section = render_driver_check_section(Some(&devices));
        assert!(section.contains("1 device(s) still need attention (1 without a driver)"));
        assert!(section.contains("PCI Device"));
        assert!(section.contains("Code 28"));
        assert!(section.contains(r"Hardware ID: PCI\VEN_8086&DEV_A0E8"));
        assert!(section.contains("Search.aspx?q=PCI%5CVEN_8086%26DEV_A0E8"));
    }

    #[test]
    fn strips_passwords_in_utf8_and_utf16le_files() {
        let xml = r#"<unattend><Password><Value>SuperSecret123</Value><PlainText>true</PlainText></Password></unattend>"#;
        let cleaned = strip_xml_passwords(xml).expect("should sanitize password");
        assert!(!cleaned.contains("SuperSecret123"));
        assert!(cleaned.contains("<Value></Value>"));
        assert!(strip_xml_passwords(&cleaned).is_none());

        // Test UTF-16LE BOM roundtrip on disk
        let tmp = std::env::temp_dir().join(format!("bootstick_utf16_test_{}.xml", std::process::id()));
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&tmp, &utf16).unwrap();

        assert!(sanitize_unattend_xml_file(&tmp));
        let bytes = std::fs::read(&tmp).unwrap();
        assert!(bytes.starts_with(&[0xFF, 0xFE]));
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let decoded = String::from_utf16(&units).unwrap();
        assert!(!decoded.contains("SuperSecret123"));
        assert!(decoded.contains("<Value></Value>"));
        let _ = std::fs::remove_file(&tmp);
    }
}
