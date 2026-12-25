//! Setup report generation, automatic next-sign-in retry policy, Winlogon
//! credential cleanup, and Panther/USB `unattend.xml` password sanitization.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use bootstick_core::hardware::pnp_check::{problem_code_description, ProblemDevice};
use bootstick_core::model::config::SetupConfig;
use bootstick_core::system::registry::read_hklm_string;
use bootstick_core::system::{clear_readonly_recursive, hidden_command, read_text_auto};
use chrono::Local;

use crate::leave::REPORT;
use crate::tasks::desktop::START_MENU_NAME;
use crate::tasks::registry::UNDO_SCRIPT_NAME;

/// Execution state of an individual post-install task shown in the UI and setup report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Pending,
    Running,
    Success,
    Skipped,
    Failed,
    /// Could not run without an internet connection.
    NoInternet,
}

impl TaskStatus {
    pub fn is_done(self) -> bool {
        matches!(self, Self::Success | Self::Skipped)
    }
}

/// Automatic retries at the next sign-in after runs that ended with unfinished tasks.
pub const MAX_AUTOMATIC_RETRIES: u32 = 3;

/// What happens with the `BootstickPostInstall` scheduled task after this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoRetry {
    /// Everything succeeded (or dry-run): the task is removed.
    NotNeeded,
    /// Unfinished tasks remain: the task stays and the agent retries them at the next sign-in.
    NextSignIn { attempt: u32, max: u32 },
    /// Unfinished tasks remain but the retry budget is used up: the task is removed.
    Exhausted { max: u32 },
    /// The user stopped the setup: the task is removed, nothing continues on its own.
    Cancelled,
    /// Something added later did not work; Bootstick is no longer on the PC to try again itself.
    FromStick,
}

/// Decides the automatic retry policy from the previous count of failed runs and returns
/// `(new_failed_runs, AutoRetry)`.
///
/// Only increments the across-reboots counter when `count_new_run` is `true`; in-session retries
/// (`count_new_run == false`) keep the existing budget without burning another sign-in attempt.
pub fn decide_auto_retry(prev: u32, has_failures: bool, count_new_run: bool) -> (u32, AutoRetry) {
    if !has_failures {
        return (0, AutoRetry::NotNeeded);
    }
    let n = if count_new_run {
        prev.saturating_add(1)
    } else {
        prev.max(1)
    };
    (
        n,
        if n <= MAX_AUTOMATIC_RETRIES {
            AutoRetry::NextSignIn {
                attempt: n,
                max: MAX_AUTOMATIC_RETRIES,
            }
        } else {
            AutoRetry::Exhausted {
                max: MAX_AUTOMATIC_RETRIES,
            }
        },
    )
}

/// Report line describing the automatic retry decision (empty when nothing failed).
pub fn auto_retry_note(retry: AutoRetry) -> String {
    match retry {
        AutoRetry::NotNeeded => String::new(),
        AutoRetry::Cancelled => format!("Notice:        Setup was stopped by the user; remaining steps were not run. To continue later, open '{START_MENU_NAME}' in the Start menu.\n"),
        AutoRetry::FromStick => format!("Notice:        To try the rest again, open '{START_MENU_NAME}' on the USB stick.\n"),
        AutoRetry::NextSignIn { attempt, max } => format!("Auto-Retry:    Failed steps will be retried automatically at your next sign-in (attempt {attempt} of {max}).\n"),
        AutoRetry::Exhausted { max } => format!("Auto-Retry:    Stopped after {max} automatic attempts. To try again, open '{START_MENU_NAME}' in the Start menu.\n"),
    }
}

/// Summary record for a single post-install task in the UI and final text report.
#[derive(Debug, Clone)]
pub struct TaskRecord {
    pub id: String,
    pub label: String,
    pub category: String,
    pub status: TaskStatus,
    pub detail: String,
    /// The task succeeded but asked for a restart (e.g. MSI 3010); survives "Try again".
    pub restart_recommended: bool,
}

/// Immediately clears `AutoAdminLogon` and `DefaultPassword` from Winlogon at the very beginning
/// of `first-logon` so no plaintext password stays in Registry even if setup is interrupted.
/// Returns `false` if the password is still there.
pub fn clear_autologon_credentials(dry_run: bool) -> bool {
    if dry_run {
        return true;
    }
    let k = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
    let _ = hidden_command("reg.exe")
        .args([
            "add",
            k,
            "/v",
            "AutoAdminLogon",
            "/t",
            "REG_SZ",
            "/d",
            "0",
            "/f",
        ])
        .output();
    let _ = hidden_command("reg.exe")
        .args(["delete", k, "/v", "DefaultPassword", "/f"])
        .output();
    read_hklm_string(k.trim_start_matches(r"HKLM\"), "DefaultPassword").is_none_or(|p| p.is_empty())
}

/// Cached unattend copies Windows Setup leaves on the installed PC (VM-verified: Setup leaves
/// `Panther\unattend-original.xml` with the plaintext password). All of them can contain the
/// plaintext account password, so they are scrubbed at the start and end of `first-logon`.
const CACHED_UNATTEND_FILES: [&str; 6] = [
    r"C:\Windows\Panther\unattend.xml",
    r"C:\Windows\Panther\unattend-original.xml",
    r"C:\Windows\Panther\autounattend.xml",
    r"C:\Windows\Panther\Unattend\unattend.xml",
    r"C:\Windows\Panther\UnattendGC\unattend.xml",
    r"C:\Windows\System32\Sysprep\unattend.xml",
];

/// Clears read-only attributes, strips any `<Password>` elements, and removes every cached
/// Windows Setup unattend XML copy on the local system. Returns the files that could not be removed.
pub fn scrub_cached_unattend_files(dry_run: bool) -> Vec<&'static str> {
    if dry_run {
        return Vec::new();
    }
    for p in CACHED_UNATTEND_FILES
        .iter()
        .map(Path::new)
        .filter(|p| p.is_file())
    {
        clear_readonly_recursive(p);
        let _ = sanitize_unattend_xml_file(p);
        let _ = std::fs::remove_file(p);
    }
    CACHED_UNATTEND_FILES
        .into_iter()
        .filter(|p| Path::new(p).is_file())
        .collect()
}

/// Strips any `<Password>...</Password>` or `<Password ...>...</Password>` contents from an
/// unattend XML string while preserving the opening tag's attributes.
/// Returns `Some(sanitized)` if changes were made, or `None` if already empty/no passwords.
pub fn strip_xml_passwords(xml: &str) -> Option<String> {
    let (mut out, mut rest, mut changed) = (String::with_capacity(xml.len()), xml, false);
    while let Some(pos) = rest.find("<Password") {
        let after = pos + 9;
        if !matches!(
            rest[after..].chars().next(),
            Some('>' | ' ' | '\t' | '\r' | '\n')
        ) {
            out.push_str(&rest[..after]);
            rest = &rest[after..];
            continue;
        }
        let Some(gt) = rest[after..].find('>') else {
            break;
        };
        let open_end = after + gt + 1;
        // Empty element: nothing in it, and the next closing tag belongs to another one.
        if rest[..open_end].ends_with("/>") {
            out.push_str(&rest[..open_end]);
            rest = &rest[open_end..];
            continue;
        }
        let Some(end) = rest[open_end..].find("</Password>") else {
            break;
        };
        let inner = &rest[open_end..open_end + end];
        let compact: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
        out.push_str(&rest[..open_end]);
        if compact.contains("<Value></Value>") || compact.contains("<Value/>") {
            out.push_str(inner);
        } else {
            out.push_str("<Value></Value><PlainText>true</PlainText>");
            changed = true;
        }
        rest = &rest[open_end + end..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// Sanitizes passwords in an XML file supporting both UTF-8 (with/without BOM) and UTF-16LE
/// (with BOM), since Windows Setup frequently writes cached Panther copies in UTF-16LE.
pub fn sanitize_unattend_xml_file(path: &Path) -> bool {
    let Some((text, utf16)) = read_text_auto(path) else {
        return false;
    };
    let Some(clean) = strip_xml_passwords(&text) else {
        return false;
    };
    clear_readonly_recursive(path);
    if utf16 {
        let mut out = vec![0xFF, 0xFE];
        out.extend(clean.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(path, out).is_ok()
    } else {
        std::fs::write(path, clean.as_bytes()).is_ok()
    }
}

/// Cleans the file and checks the result. `false` also if it cannot be read (stick unplugged).
fn password_removed(xml: &Path) -> bool {
    sanitize_unattend_xml_file(xml);
    read_text_auto(xml).is_some_and(|(text, _)| strip_xml_passwords(&text).is_none())
}

/// Renders the "Driver Check" report section from the final Device Manager scan.
/// `None` means the check did not run (dry-run).
pub fn render_driver_check_section(devices: Option<&[ProblemDevice]>) -> String {
    let Some(devs) = devices else {
        return String::new();
    };
    let mut out = String::from("\nDriver Check (Device Manager)\n-----------------------------\n");
    if devs.is_empty() {
        out.push_str("All detected devices have a working driver.\n");
        return out;
    }
    let missing = devs.iter().filter(|d| d.is_missing_driver()).count();
    let _ = writeln!(
        out,
        "{} device(s) still need attention ({missing} without a driver):",
        devs.len()
    );
    for d in devs {
        let _ = writeln!(
            out,
            "  - {}\n    {}",
            d.name,
            problem_code_description(d.error_code)
        );
        if let Some(h) = d.catalog_hwid() {
            let _ = writeln!(out, "    Hardware ID: {h}");
        }
        if let Some(u) = d.catalog_url() {
            let _ = writeln!(out, "    Search driver: {u}");
        }
    }
    out.push_str("Tip: Check Windows Update > Advanced options > Optional updates, or the manufacturer's support page.\n");
    out
}

/// Writes the summary report next to the agent (opened from the setup window, so nothing lands on
/// the user's desktop), scrubs cached unattend
/// XML credentials in Panther (always) and on the USB stick (only when
/// `erase_usb_password_after_setup` is enabled), and removes the one-time scheduled task unless
/// automatic next-sign-in retry is active.
///
/// Any task that did not finish as `Success` or `Skipped` (i.e. `Failed`, `Pending`, or `Running`)
/// is counted as unfinished/failed in the report summary.
#[allow(clippy::too_many_arguments)]
pub fn finalize_and_write_report(
    config: &SetupConfig,
    records: &[TaskRecord],
    work_dir: &Path,
    usb_dir: Option<&Path>,
    restart_rec: bool,
    driver_check: Option<&[ProblemDevice]>,
    auto_retry: AutoRetry,
    dry_run: bool,
) -> Option<PathBuf> {
    let ok = records
        .iter()
        .filter(|r| matches!(r.status, TaskStatus::Success | TaskStatus::Skipped))
        .count();
    let fail = records.len() - ok;
    let mut rep = format!(
        "============================================================\n  BOOTSTICK — AUTOMATED PC SETUP REPORT\n============================================================\n\
         Timestamp:     {}\nTarget OS:     {}\nComputer Name: {}\nResult:        {ok} succeeded / {fail} failed (total {})\n",
        Local::now().format("%Y-%m-%d %H:%M:%S"), config.windows.target_os.display_name(), config.windows.computer_name, records.len(),
    );
    if restart_rec {
        rep.push_str("Notice:        One or more apps recommend restarting your PC.\n");
    }
    let _ = writeln!(rep, "{}", auto_retry_note(auto_retry));
    for r in records {
        let tag = match r.status {
            TaskStatus::Success => "[OK]     ",
            TaskStatus::Skipped => "[SKIPPED]",
            TaskStatus::Failed => "[FAILED] ",
            TaskStatus::NoInternet => "[OFFLINE]",
            TaskStatus::Running => "[RUNNING]",
            TaskStatus::Pending => "[PENDING]",
        };
        let _ = writeln!(
            rep,
            "{tag} [{}] {}\n          {}",
            r.category, r.label, r.detail
        );
    }
    rep.push_str(&render_driver_check_section(driver_check));
    rep.push_str("\n------------------------------------------------------------\nClose Bootstick, then you can unplug the USB stick.\n");
    // Only mention the script if it was really written (no undoable tweaks, stopped early, ...).
    let undo = work_dir.join(UNDO_SCRIPT_NAME);
    if undo.is_file() {
        let _ = writeln!(
            rep,
            "To undo the changed settings anytime, run {UNDO_SCRIPT_NAME} as Administrator. It is in the same folder as this report."
        );
    }
    if fail > 0 && auto_retry != AutoRetry::FromStick {
        rep.push_str(&format!(
            "Tip: To try failed apps again, open '{START_MENU_NAME}' in the Start menu.\n"
        ));
    }

    // Strip the password from autounattend.xml on the USB stick only when the user opted in
    // (otherwise the stick stays reusable for another installation with the same password).
    if config.windows.erase_usb_password_after_setup && !dry_run {
        let xml = usb_dir
            .and_then(Path::parent)
            .map(|r| r.join("autounattend.xml"));
        if !xml.is_some_and(|x| password_removed(&x)) {
            rep.push_str("[WARN] Your password could not be removed from the stick. Erase the stick if you give it away.\n");
        }
    }

    let _ = std::fs::create_dir_all(work_dir);
    let write_at = |p: PathBuf| std::fs::write(&p, &rep).is_ok().then_some(p);
    if dry_run {
        return write_at(work_dir.join("Setup_Report_DryRun.txt"));
    }

    let prog = write_at(work_dir.join(REPORT));
    // Remove the one-time scheduled task (MSA logon / LocalAccount resume) unless unfinished steps
    // should be retried automatically at the next sign-in.
    if !matches!(auto_retry, AutoRetry::NextSignIn { .. }) {
        let _ = hidden_command("schtasks.exe")
            .args(["/Delete", "/TN", "BootstickPostInstall", "/F"])
            .output();
    }
    scrub_cached_unattend_files(false);
    prog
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
        assert_eq!(decide_auto_retry(0, false, true), (0, AutoRetry::NotNeeded));
        assert_eq!(decide_auto_retry(2, false, true), (0, AutoRetry::NotNeeded));
        assert_eq!(
            decide_auto_retry(0, true, true),
            (1, AutoRetry::NextSignIn { attempt: 1, max: 3 })
        );
        assert_eq!(
            decide_auto_retry(2, true, true),
            (3, AutoRetry::NextSignIn { attempt: 3, max: 3 })
        );
        assert_eq!(
            decide_auto_retry(3, true, true),
            (4, AutoRetry::Exhausted { max: 3 })
        );
        // In-session retries do not consume another sign-in retry attempt
        assert_eq!(
            decide_auto_retry(1, true, false),
            (1, AutoRetry::NextSignIn { attempt: 1, max: 3 })
        );

        assert!(auto_retry_note(AutoRetry::NotNeeded).is_empty());
        assert!(
            auto_retry_note(AutoRetry::NextSignIn { attempt: 2, max: 3 })
                .contains("attempt 2 of 3")
        );
        let exhausted = auto_retry_note(AutoRetry::Exhausted { max: 3 });
        assert!(exhausted.contains("Stopped after 3"));
        assert!(exhausted.contains("'Bootstick Setup' in the Start menu"));
    }

    #[test]
    fn report_mentions_the_undo_script_only_if_it_exists() {
        let cat = bootstick_core::catalog::CatalogBundle::load().unwrap();
        let cfg = SetupConfig::default_recommended(&cat);
        let dir = std::env::temp_dir().join(format!("bootstick_report_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let report = || {
            let p = finalize_and_write_report(
                &cfg,
                &[],
                &dir,
                None,
                false,
                None,
                AutoRetry::NotNeeded,
                true,
            );
            std::fs::read_to_string(p.unwrap()).unwrap()
        };
        assert!(!report().contains("To undo"));
        let script = dir.join(UNDO_SCRIPT_NAME);
        std::fs::write(&script, "# undo").unwrap();
        assert!(report().contains(&format!("run {UNDO_SCRIPT_NAME} as")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn driver_check_section_lists_devices_with_catalog_links() {
        assert!(render_driver_check_section(None).is_empty());
        assert!(render_driver_check_section(Some(&[]))
            .contains("All detected devices have a working driver"));

        let dev = [ProblemDevice {
            name: "PCI Device".into(),
            pnp_device_id: r"PCI\VEN_8086&DEV_A0E8&SUBSYS_00000000&REV_20\3&11583659&0&A8".into(),
            error_code: 28,
            hardware_ids: vec![r"PCI\VEN_8086&DEV_A0E8&SUBSYS_00000000&REV_20".into()],
            compatible_ids: Vec::new(),
        }];
        let sec = render_driver_check_section(Some(&dev));
        for s in [
            "1 device(s) still need attention (1 without a driver)",
            "PCI Device",
            "Code 28",
            r"Hardware ID: PCI\VEN_8086&DEV_A0E8",
            "Search.aspx?q=PCI%5CVEN_8086%26DEV_A0E8",
        ] {
            assert!(sec.contains(s), "{sec}");
        }
    }

    #[test]
    fn strip_xml_passwords_handles_attributes_and_is_idempotent() {
        let xml = r#"<unattend><Password wcm:action="add"><Value>SuperSecret123</Value><PlainText>true</PlainText></Password></unattend>"#;
        let clean = strip_xml_passwords(xml).expect("should sanitize password");
        assert!(!clean.contains("SuperSecret123"));
        assert!(clean.contains("<Value></Value>"));
        assert!(strip_xml_passwords(&clean).is_none());

        // An empty element before the real one must not swallow what is in between.
        let mixed = format!("<a><Password /><Name>x</Name>{xml}</a>");
        let clean = strip_xml_passwords(&mixed).unwrap();
        assert!(clean.contains("<Password /><Name>x</Name>") && !clean.contains("SuperSecret123"));
    }

    #[test]
    fn sanitize_unattend_xml_file_roundtrips_utf16le_bom() {
        let xml = r#"<unattend><Password wcm:action="add"><Value>SuperSecret123</Value><PlainText>true</PlainText></Password></unattend>"#;
        let tmp = std::env::temp_dir().join(format!("bootstick_utf16_{}.xml", std::process::id()));
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&tmp, &utf16).unwrap();

        assert!(password_removed(&tmp));
        let bytes = std::fs::read(&tmp).unwrap();
        assert!(bytes.starts_with(&[0xFF, 0xFE]));
        let decoded =
            String::from_utf16(&bootstick_core::system::utf16_le_to_u16(&bytes[2..])).unwrap();
        assert!(!decoded.contains("SuperSecret123"));
        assert!(decoded.contains("<Value></Value>"));
        assert!(password_removed(&tmp), "nothing left to do is fine too");
        let _ = std::fs::remove_file(&tmp);
        assert!(!password_removed(&tmp), "stick is gone");
    }
}
