use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use std::time::Duration;

use crate::error::{BootstickError, Result};
use crate::model::config::DriverExportMode;
use crate::model::hardware::DriverCategory;
use crate::system::{hidden_command, is_elevated, run_with_timeout};

#[derive(Debug, Clone)]
pub struct DriverExportResult {
    pub exported_packages: usize,
    pub mode: DriverExportMode,
    pub notes: Vec<String>,
}

/// Exports only the third-party driver categories selected by the user (e.g. Network, Storage,
/// GPU Display, Chipset/Audio) via `pnputil /export-driver` and deduplicates older versions
/// by comparing `DriverVer` dates & versions inside `.inf` files.
pub fn export_drivers_for_categories<F>(
    categories: &[DriverCategory],
    destination: &Path,
    mut on_log: F,
) -> Result<DriverExportResult>
where
    F: FnMut(String),
{
    let mut device_classes: Vec<&'static str> = Vec::new();
    for cat in categories {
        match cat {
            DriverCategory::Network => device_classes.extend(["NET", "NETTRANS", "NETSERVICE"]),
            DriverCategory::Storage => {
                device_classes.extend(["SCSIADAPTER", "HDC", "DISKDRIVE", "NVME"])
            }
            DriverCategory::GpuDisplay => device_classes.push("DISPLAY"),
            DriverCategory::ChipsetAndAudio => {
                device_classes.extend(["SYSTEM", "MEDIA", "BLUETOOTH", "USB", "HIDCLASS"])
            }
            DriverCategory::CompanionTool => {}
        }
    }

    if device_classes.is_empty() {
        return Ok(DriverExportResult {
            exported_packages: 0,
            mode: DriverExportMode::None,
            notes: vec!["No local driver categories selected.".into()],
        });
    }

    if !is_elevated() {
        return Err(BootstickError::AdminRequired(
            "Administrator privileges are required to export system drivers via pnputil.".into(),
        ));
    }

    std::fs::create_dir_all(destination)?;
    let infs = collect_oem_infs_for_classes(&device_classes);
    let mut notes = Vec::new();

    if infs.is_empty() {
        notes.push(
            "No separate third-party drivers (oem*.inf) found for the selected categories — Windows will use built-in inbox drivers."
                .into(),
        );
        return Ok(DriverExportResult {
            exported_packages: 0,
            mode: DriverExportMode::NetworkAndStorage,
            notes,
        });
    }

    on_log(format!(
        "Exporting {} matching driver packages in the background...",
        infs.len()
    ));

    let mut exported = 0usize;
    for inf in &infs {
        let mut cmd = hidden_command("pnputil.exe");
        cmd.args(["/export-driver", inf.as_str()]).arg(destination);
        let out = run_with_timeout(cmd, Duration::from_secs(120), None);
        if out.success() {
            exported += 1;
        }
    }

    let removed_dups = deduplicate_exported_drivers(destination);
    let kept = exported.saturating_sub(removed_dups);
    if removed_dups > 0 {
        notes.push(format!(
            "Exported {kept} driver packages ({removed_dups} older duplicate versions removed to save space)."
        ));
    } else {
        notes.push(format!(
            "Exported {exported} of {} driver packages into '{}'.",
            infs.len(),
            destination
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "drivers".into())
        ));
    }

    Ok(DriverExportResult {
        exported_packages: kept,
        mode: DriverExportMode::NetworkAndStorage,
        notes,
    })
}

/// Legacy mode-based driver export (used when no hardware profile / per-component selection exists).
pub fn export_drivers<F>(
    mode: DriverExportMode,
    destination: &Path,
    mut on_log: F,
) -> Result<DriverExportResult>
where
    F: FnMut(String),
{
    match mode {
        DriverExportMode::None => Ok(DriverExportResult {
            exported_packages: 0,
            mode,
            notes: vec!["Driver export disabled.".into()],
        }),
        DriverExportMode::NetworkAndStorage => export_drivers_for_categories(
            &[DriverCategory::Network, DriverCategory::Storage],
            destination,
            on_log,
        ),
        DriverExportMode::AllThirdParty => {
            if !is_elevated() {
                return Err(BootstickError::AdminRequired(
                    "Administrator privileges are required to export system drivers via pnputil."
                        .into(),
                ));
            }
            std::fs::create_dir_all(destination)?;
            on_log("Exporting all third-party drivers via pnputil...".into());
            let mut cmd = hidden_command("pnputil.exe");
            cmd.args(["/export-driver", "*"]).arg(destination);
            let out = run_with_timeout(cmd, Duration::from_secs(10 * 60), None);

            if out.timed_out {
                return Err(BootstickError::ExternalCommandFailed {
                    command: "pnputil /export-driver *".into(),
                    code: None,
                    details: "Timed out after 10 minutes.".into(),
                });
            }
            if !out.success() {
                return Err(BootstickError::ExternalCommandFailed {
                    command: "pnputil /export-driver *".into(),
                    code: out.exit_code,
                    details: out.combined_output(),
                });
            }

            let removed_dups = deduplicate_exported_drivers(destination);
            let count = count_inf_files(destination);
            let note = if removed_dups > 0 {
                format!("{count} driver INF files exported ({removed_dups} older duplicates pruned).")
            } else {
                format!("{count} driver INF files exported.")
            };
            Ok(DriverExportResult {
                exported_packages: count,
                mode,
                notes: vec![note],
            })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct DriverVer {
    year: u32,
    month: u32,
    day: u32,
    version: [u32; 4],
}

/// Parses an INF `DriverVer = MM/DD/YYYY[,major.minor.build.rev]` line (date-only entries valid).
fn parse_driver_ver(inf_text: &str) -> Option<DriverVer> {
    for line in inf_text.lines() {
        let trimmed = line.split(';').next().unwrap_or("").trim();
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        if !lhs.trim().eq_ignore_ascii_case("DriverVer") {
            continue;
        }
        let mut parts = rhs.split(',');
        let date_str = parts.next()?.trim();
        let ver_str = parts.next().map(|s| s.trim()).unwrap_or("");

        let date_parts: Vec<&str> = date_str.split('/').collect();
        if date_parts.len() != 3 {
            continue;
        }
        let month: u32 = date_parts[0].trim().parse().ok()?;
        let day: u32 = date_parts[1].trim().parse().ok()?;
        let year: u32 = date_parts[2].trim().parse().ok()?;

        let mut version = [0u32; 4];
        if !ver_str.is_empty() {
            for (i, seg) in ver_str.split('.').take(4).enumerate() {
                version[i] = seg.trim().parse().unwrap_or(0);
            }
        }
        return Some(DriverVer {
            year,
            month,
            day,
            version,
        });
    }
    None
}

fn parse_provider(inf_text: &str) -> String {
    for line in inf_text.lines() {
        let trimmed = line.split(';').next().unwrap_or("").trim();
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        if lhs.trim().eq_ignore_ascii_case("Provider") {
            return rhs.trim().trim_matches('"').to_lowercase();
        }
    }
    String::new()
}

/// Splits an exported pnputil driver folder name `<infname>_<arch>_<16-hex-hash>` into `(infname, arch)`.
fn parse_exported_folder_key(folder_name: &str) -> Option<(String, String)> {
    let lower = folder_name.to_lowercase();
    let (prefix, hash) = lower.rsplit_once('_')?;
    if hash.len() != 16 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let (infname, arch) = prefix.rsplit_once('_')?;
    if matches!(arch, "x86" | "amd64" | "arm64" | "arm" | "wow") && !infname.is_empty() {
        Some((infname.to_string(), arch.to_string()))
    } else {
        None
    }
}

/// Removes older duplicate driver folders exported by `pnputil` when multiple versions of the
/// same `<infname>_<arch>_<provider>` package exist in the Windows DriverStore.
/// Returns the number of pruned duplicate folders.
pub fn deduplicate_exported_drivers(root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };

    let mut groups: HashMap<String, Vec<(PathBuf, Option<DriverVer>)>> = HashMap::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some((inf_base, arch)) = parse_exported_folder_key(name) else {
            continue;
        };

        let mut best_ver: Option<DriverVer> = None;
        let mut provider = String::new();
        if let Ok(sub_entries) = std::fs::read_dir(&path) {
            for sub in sub_entries.flatten() {
                let p = sub.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("inf"))
                    .unwrap_or(false)
                {
                    if let Ok(bytes) = std::fs::read(&p) {
                        let text = decode_inf_text(&bytes);
                        if provider.is_empty() {
                            provider = parse_provider(&text);
                        }
                        if let Some(v) = parse_driver_ver(&text) {
                            best_ver = Some(match best_ver {
                                Some(cur) if cur >= v => cur,
                                _ => v,
                            });
                        }
                    }
                }
            }
        }

        let key = format!("{inf_base}_{arch}_{provider}");
        groups.entry(key).or_default().push((path, best_ver));
    }

    let mut removed = 0usize;
    for (_key, mut candidates) in groups {
        if candidates.len() <= 1 {
            continue;
        }
        // Keep the entry with the highest DriverVer (newest date & version).
        candidates.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (older_path, _) in candidates.into_iter().skip(1) {
            if std::fs::remove_dir_all(&older_path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

fn decode_inf_text(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[cfg(windows)]
fn collect_oem_infs_for_classes(classes: &[&str]) -> BTreeSet<String> {
    use serde::Deserialize;
    use wmi::{COMLibrary, WMIConnection};

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32PnPSignedDriver {
        device_class: Option<String>,
        inf_name: Option<String>,
    }

    let mut result = BTreeSet::new();
    let com = match COMLibrary::new() {
        Ok(c) => c,
        Err(_) => unsafe { COMLibrary::assume_initialized() },
    };

    let wmi_con = match WMIConnection::new(com) {
        Ok(c) => c,
        Err(_) => return result,
    };

    if let Ok(drivers) = wmi_con.raw_query::<Win32PnPSignedDriver>(
        "SELECT DeviceClass, InfName FROM Win32_PnPSignedDriver",
    ) {
        for drv in drivers {
            let class = drv
                .device_class
                .unwrap_or_default()
                .trim()
                .to_uppercase();
            let inf = drv.inf_name.unwrap_or_default().trim().to_lowercase();
            if classes.contains(&class.as_str())
                && inf.starts_with("oem")
                && inf.ends_with(".inf")
            {
                result.insert(inf);
            }
        }
    }

    result
}

#[cfg(not(windows))]
fn collect_oem_infs_for_classes(_classes: &[&str]) -> BTreeSet<String> {
    BTreeSet::new()
}

fn count_inf_files(dir: &Path) -> usize {
    let mut count = 0;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                count += count_inf_files(&p);
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("inf"))
                .unwrap_or(false)
            {
                count += 1;
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_driver_ver_and_deduplicates_older_packages() {
        let base = std::env::temp_dir().join(format!("bootstick_drv_dedup_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let old_dir = base.join("nv_dispig.inf_amd64_1111111111111111");
        let new_dir = base.join("nv_dispig.inf_amd64_2222222222222222");
        let other_dir = base.join("netrtwlane.inf_amd64_3333333333333333");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();

        std::fs::write(
            old_dir.join("nv_dispig.inf"),
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 01/15/2025, 32.0.15.6636\n",
        )
        .unwrap();
        std::fs::write(
            new_dir.join("nv_dispig.inf"),
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 09/10/2026, 32.0.15.8100\n",
        )
        .unwrap();
        std::fs::write(
            other_dir.join("netrtwlane.inf"),
            "[Version]\nProvider = %Realtek%\nDriverVer = 05/01/2025, 2024.10.228.3\n",
        )
        .unwrap();

        let removed = deduplicate_exported_drivers(&base);
        assert_eq!(removed, 1);
        assert!(!old_dir.exists());
        assert!(new_dir.exists());
        assert!(other_dir.exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
