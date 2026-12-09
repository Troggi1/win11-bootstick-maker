use std::path::{Path, PathBuf};

use chrono::Local;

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

/// Finds `autounattend.xml` on every `UEFI_BOOT` volume that lives on the same physical disk as
/// `usb_root` (e.g. `E:\`). The boot partition has no drive letter after the build, so it is
/// addressed via its `\\?\Volume{GUID}\` path. Returns an empty list on any error.
fn uefi_boot_xml_paths_on_same_disk(usb_root: &Path) -> Vec<PathBuf> {
    let Some(letter) = drive_letter_of(usb_root) else {
        return Vec::new();
    };
    // The drive letter is passed via environment variable, never interpolated into the script.
    let script = r#"
$ErrorActionPreference = 'Stop'
$disk = (Get-Partition -DriveLetter $env:BOOTSTICK_DRIVE_LETTER).DiskNumber
# Partitions without a volume (MSR, unformatted) must not abort the whole lookup
Get-Partition -DiskNumber $disk | Get-Volume -ErrorAction SilentlyContinue |
    Where-Object { $_.FileSystemLabel -eq 'UEFI_BOOT' } |
    ForEach-Object { $_.UniqueId }
"#;
    let Ok(out) = hidden_command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("BOOTSTICK_DRIVE_LETTER", letter.to_string())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_volume_xml_paths(&String::from_utf8_lossy(&out.stdout))
}

fn drive_letter_of(root: &Path) -> Option<char> {
    let s = root.to_str()?;
    let mut chars = s.chars();
    let letter = chars.next()?;
    (letter.is_ascii_alphabetic() && chars.next() == Some(':')).then(|| letter.to_ascii_uppercase())
}

/// Turns `Get-Volume` UniqueId lines (`\\?\Volume{GUID}\`) into autounattend.xml paths.
fn parse_volume_xml_paths(stdout: &str) -> Vec<PathBuf> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(r"\\?\Volume{") && l.ends_with('\\'))
        .map(|l| PathBuf::from(l).join("autounattend.xml"))
        .collect()
}

/// Writes a clean summary report to the user's Desktop and ProgramData, sanitizes cached
/// unattend XML credentials in Panther AND on the USB stick, and removes the one-time scheduled task.
pub fn finalize_and_write_report(
    config: &SetupConfig,
    records: &[TaskRecord],
    work_dir: &Path,
    usb_bootstick_dir: Option<&Path>,
    restart_recommended: bool,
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

    let desktop_report = std::env::var("USERPROFILE")
        .ok()
        .map(|u| PathBuf::from(u).join("Desktop").join("Setup_Report.txt"));

    if let Some(ref p) = desktop_report {
        let _ = std::fs::write(p, &report);
    }

    // Remove one-time scheduled task if registered (MSA mode)
    let _ = hidden_command("schtasks.exe")
        .args(["/Delete", "/TN", "BootstickPostInstall", "/F"])
        .output();

    // Sanitize cached unattend XML copies in Panther (handles both UTF-8 and UTF-16LE!)
    let panther_files = [
        r"C:\Windows\Panther\unattend.xml",
        r"C:\Windows\Panther\UnattendGC\unattend.xml",
        r"C:\Windows\System32\Sysprep\unattend.xml",
    ];
    for pf in panther_files {
        let p = Path::new(pf);
        if p.is_file() {
            let _ = sanitize_unattend_xml_file(p);
            let _ = std::fs::remove_file(p);
        }
    }

    // Also strip password from autounattend.xml on the USB stick if still plugged in
    if let Some(usb_dir) = usb_bootstick_dir {
        if let Some(usb_root) = usb_dir.parent() {
            let usb_xml = usb_root.join("autounattend.xml");
            if usb_xml.is_file() {
                let _ = sanitize_unattend_xml_file(&usb_xml);
            }
            // Dual-Partition GPT sticks keep a second copy on the hidden UEFI_BOOT partition
            // (no drive letter), so reach it via its volume GUID path on the same disk.
            for boot_xml in uefi_boot_xml_paths_on_same_disk(usb_root) {
                if boot_xml.is_file() {
                    let _ = sanitize_unattend_xml_file(&boot_xml);
                }
            }
        }
    }

    desktop_report.or(Some(prog_report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_uefi_boot_xml_via_volume_guid_paths() {
        let out = "\r\n\\\\?\\Volume{1234abcd-0000-0000-0000-000000000001}\\\r\nnoise\r\n";
        let paths = parse_volume_xml_paths(out);
        assert_eq!(
            paths,
            vec![PathBuf::from(
                r"\\?\Volume{1234abcd-0000-0000-0000-000000000001}\autounattend.xml"
            )]
        );
        assert!(parse_volume_xml_paths("").is_empty());

        assert_eq!(drive_letter_of(Path::new(r"e:\")), Some('E'));
        assert_eq!(drive_letter_of(Path::new(r"\\?\Volume{x}\")), None);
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
