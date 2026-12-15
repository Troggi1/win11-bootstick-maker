use std::fmt::Write;
use std::path::{Path, PathBuf};

use bootstick_core::hardware::pnp_check::{problem_code_description, ProblemDevice};
use bootstick_core::model::config::SetupConfig;
use bootstick_core::system::{clear_readonly_recursive, hidden_command, read_text_auto};
use chrono::Local;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Pending,
    Running,
    Success,
    Skipped,
    Failed,
}

pub const MAX_AUTOMATIC_RETRIES: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoRetry {
    NotNeeded,
    NextSignIn { attempt: u32, max: u32 },
    Exhausted { max: u32 },
}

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

pub fn auto_retry_note(retry: AutoRetry) -> String {
    match retry {
        AutoRetry::NotNeeded => String::new(),
        AutoRetry::NextSignIn { attempt, max } => format!("Auto-Retry:    Failed steps will be retried automatically at your next sign-in (attempt {attempt} of {max}).\n"),
        AutoRetry::Exhausted { max } => format!("Auto-Retry:    Stopped after {max} automatic attempts. To retry manually, run C:\\ProgramData\\Bootstick\\bootstick-agent.exe --phase first-logon as Administrator.\n"),
    }
}

#[derive(Debug, Clone)]
pub struct TaskRecord {
    pub id: String,
    pub label: String,
    pub category: String,
    pub status: TaskStatus,
    pub detail: String,
    pub restart_recommended: bool,
}

pub fn clear_autologon_credentials(dry_run: bool) {
    if dry_run {
        return;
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
}

const CACHED_UNATTEND_FILES: [&str; 6] = [
    r"C:\Windows\Panther\unattend.xml",
    r"C:\Windows\Panther\unattend-original.xml",
    r"C:\Windows\Panther\autounattend.xml",
    r"C:\Windows\Panther\Unattend\unattend.xml",
    r"C:\Windows\Panther\UnattendGC\unattend.xml",
    r"C:\Windows\System32\Sysprep\unattend.xml",
];

pub fn scrub_cached_unattend_files(dry_run: bool) {
    if dry_run {
        return;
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
}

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
    rep.push_str("\n------------------------------------------------------------\nYou can now safely unplug your USB drive.\n");
    if !config.enabled_tweak_ids.is_empty() {
        rep.push_str("To undo applied registry tweaks anytime, run C:\\ProgramData\\Bootstick\\Undo_Bootstick_Tweaks.ps1 as Administrator.\n");
    }
    if fail > 0 {
        rep.push_str("Tip: Any failed apps can be retried in the setup window or manually via 'winget install <ID>'.\n");
    }

    let _ = std::fs::create_dir_all(work_dir);
    let write_at = |p: PathBuf| std::fs::write(&p, &rep).is_ok().then_some(p);
    if dry_run {
        return write_at(work_dir.join("Setup_Report_DryRun.txt"));
    }

    let prog = write_at(work_dir.join("Setup_Report.txt"));
    let desk =
        bootstick_core::system::desktop_dir().and_then(|d| write_at(d.join("Setup_Report.txt")));
    if !matches!(auto_retry, AutoRetry::NextSignIn { .. }) {
        let _ = hidden_command("schtasks.exe")
            .args(["/Delete", "/TN", "BootstickPostInstall", "/F"])
            .output();
    }
    scrub_cached_unattend_files(false);
    if config.windows.erase_usb_password_after_setup {
        if let Some(xml) = usb_dir
            .and_then(Path::parent)
            .map(|r| r.join("autounattend.xml"))
            .filter(|p| p.is_file())
        {
            let _ = sanitize_unattend_xml_file(&xml);
        }
    }
    desk.or(prog)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_retry_driver_check_and_password_sanitization_work() {
        assert!(CACHED_UNATTEND_FILES
            .iter()
            .any(|p| p.eq_ignore_ascii_case(r"C:\Windows\Panther\unattend-original.xml")));
        assert_eq!(decide_auto_retry(2, false, true), (0, AutoRetry::NotNeeded));
        assert_eq!(
            decide_auto_retry(0, true, true),
            (1, AutoRetry::NextSignIn { attempt: 1, max: 3 })
        );
        assert_eq!(
            decide_auto_retry(3, true, true),
            (4, AutoRetry::Exhausted { max: 3 })
        );
        assert_eq!(
            decide_auto_retry(1, true, false),
            (1, AutoRetry::NextSignIn { attempt: 1, max: 3 })
        );
        assert!(
            auto_retry_note(AutoRetry::NotNeeded).is_empty()
                && auto_retry_note(AutoRetry::NextSignIn { attempt: 2, max: 3 })
                    .contains("attempt 2 of 3")
        );
        assert!(auto_retry_note(AutoRetry::Exhausted { max: 3 }).contains("Stopped after 3"));

        assert!(
            render_driver_check_section(None).is_empty()
                && render_driver_check_section(Some(&[])).contains("working driver")
        );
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

        let xml = r#"<unattend><Password wcm:action="add"><Value>SuperSecret123</Value><PlainText>true</PlainText></Password></unattend>"#;
        let clean = strip_xml_passwords(xml).unwrap();
        assert!(
            !clean.contains("SuperSecret123")
                && clean.contains("<Value></Value>")
                && strip_xml_passwords(&clean).is_none()
        );

        let tmp = std::env::temp_dir().join(format!("bootstick_utf16_{}.xml", std::process::id()));
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&tmp, &utf16).unwrap();
        assert!(sanitize_unattend_xml_file(&tmp));
        let bytes = std::fs::read(&tmp).unwrap();
        let decoded =
            String::from_utf16(&bootstick_core::system::utf16_le_to_u16(&bytes[2..])).unwrap();
        assert!(
            bytes.starts_with(&[0xFF, 0xFE])
                && !decoded.contains("SuperSecret123")
                && decoded.contains("<Value></Value>")
        );
        let _ = std::fs::remove_file(&tmp);
    }
}
