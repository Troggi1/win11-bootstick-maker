use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::error::{BootstickError, Result};
use crate::model::config::{DriverExportMode, DriverExportPlan};
use crate::model::hardware::DriverCategory;
use crate::system::{hidden_command, is_elevated, run_with_timeout};

/// Upper bound for exporting a single driver package (GPU drivers can exceed 1 GB and take
/// several minutes on slower USB 3.0 flash drives).
const SINGLE_DRIVER_EXPORT_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Upper bound for legacy `pnputil /export-driver *`.
const ALL_DRIVERS_EXPORT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone)]
pub struct DriverExportResult {
    pub exported_packages: usize,
    pub mode: DriverExportMode,
    pub notes: Vec<String>,
    /// Non-fatal per-package export failures or timeouts surfaced in the build summary.
    pub warnings: Vec<String>,
}

/// Converts a driver INF identifier (e.g. `"oem42.inf"`) into a safe per-package subfolder name
/// (`"oem42"`) so `pnputil /export-driver <oemXX.inf> <pkg_dir>` never collides with other
/// packages and can be cleanly removed if an export fails or times out.
fn package_subdir_name(inf: &str) -> String {
    let stem = Path::new(inf)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(inf);
    let sanitized: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "driver_pkg".into()
    } else {
        sanitized
    }
}

fn device_classes_for_categories(categories: &[DriverCategory]) -> Vec<&'static str> {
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
    device_classes
}

/// Measures the actual disk size in bytes of the driver packages in
/// `C:\Windows\System32\DriverStore\FileRepository` that will be exported for `plan`.
/// Returns `None` if enumeration or measurement fails so the caller can fall back to static estimates.
pub fn measure_driver_export_bytes(plan: &DriverExportPlan) -> Option<u64> {
    if plan.is_empty() {
        return Some(0);
    }

    #[cfg(windows)]
    {
        let mut cmd = hidden_command("pnputil.exe");
        cmd.arg("/enum-drivers");
        let out = run_with_timeout(cmd, Duration::from_secs(15), None);
        if !out.success() {
            return None;
        }
        let oem_to_original = parse_pnputil_oem_original_map(&out.stdout);
        if oem_to_original.is_empty() {
            return None;
        }

        let original_infs: BTreeSet<String> = if plan.legacy_all_third_party {
            oem_to_original.values().cloned().collect()
        } else {
            let all_cats: Vec<DriverCategory> = plan
                .winpe_boot
                .iter()
                .chain(plan.post_specialize.iter())
                .copied()
                .collect();
            let classes = device_classes_for_categories(&all_cats);
            if classes.is_empty() {
                return Some(0);
            }
            let infs = collect_oem_infs_for_classes(&classes);
            if infs.is_empty() {
                return Some(0);
            }
            let mapped: BTreeSet<String> = infs
                .iter()
                .filter_map(|oem| oem_to_original.get(oem).cloned())
                .collect();
            if mapped.is_empty() {
                return None;
            }
            mapped
        };

        let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let file_repo = Path::new(&windir)
            .join("System32")
            .join("DriverStore")
            .join("FileRepository");
        let bytes = measure_file_repository_bytes(&file_repo, &original_infs);
        if bytes > 0 {
            Some(bytes)
        } else {
            None
        }
    }

    #[cfg(not(windows))]
    {
        let _ = plan;
        None
    }
}

/// Language-independent parser for `pnputil /enum-drivers`: maps each published `oemXX.inf`
/// (lowercase) to its original `.inf` filename (lowercase, e.g. `nv_dispi.inf`).
fn parse_pnputil_oem_original_map(stdout: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut pending_oem: Option<String> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            pending_oem = None;
            continue;
        }
        let Some((_label, raw_val)) = trimmed.split_once(':') else {
            continue;
        };
        let val = raw_val.trim().to_ascii_lowercase();
        if val.starts_with("oem") && val.ends_with(".inf") {
            pending_oem = Some(val);
        } else if let Some(oem) = pending_oem.take() {
            if val.ends_with(".inf") && !val.contains('\\') && !val.contains('/') {
                map.insert(oem, val);
            }
        }
    }

    map
}

/// Sums the largest matching `<original_inf>_*` package directory in `file_repo` for each
/// original INF name (skipping sibling `.ini` files).
fn measure_file_repository_bytes(file_repo: &Path, original_infs: &BTreeSet<String>) -> u64 {
    let Ok(entries) = std::fs::read_dir(file_repo) else {
        return 0;
    };

    let mut largest_per_inf: HashMap<String, u64> = HashMap::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Some(dir_name) = entry.file_name().to_str().map(|s| s.to_ascii_lowercase()) else {
            continue;
        };
        for orig in original_infs {
            let prefix = format!("{orig}_");
            if dir_name.starts_with(&prefix) {
                let sz = dir_size_bytes(&entry.path());
                let slot = largest_per_inf.entry(orig.clone()).or_insert(0);
                if sz > *slot {
                    *slot = sz;
                }
                break;
            }
        }
    }

    largest_per_inf.values().copied().sum()
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        } else if ft.is_file() {
            if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// Exports only the third-party driver categories selected by the user (e.g. Network, Storage,
/// GPU Display, Chipset/Audio) via `pnputil /export-driver` into one isolated subfolder per
/// package, cleaning up any incomplete export on failure/timeout, and deduplicates older versions
/// by comparing `DriverVer` dates & versions inside `.inf` files.
pub fn export_drivers_for_categories<F>(
    categories: &[DriverCategory],
    destination: &Path,
    cancel: Option<&AtomicBool>,
    mut on_log: F,
) -> Result<DriverExportResult>
where
    F: FnMut(String),
{
    let device_classes = device_classes_for_categories(categories);

    if device_classes.is_empty() {
        return Ok(DriverExportResult {
            exported_packages: 0,
            mode: DriverExportMode::None,
            notes: vec!["No local driver categories selected.".into()],
            warnings: Vec::new(),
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
    let mut warnings = Vec::new();

    if infs.is_empty() {
        notes.push(
            "No separate third-party drivers (oem*.inf) found for the selected categories — Windows will use built-in inbox drivers."
                .into(),
        );
        return Ok(DriverExportResult {
            exported_packages: 0,
            mode: DriverExportMode::NetworkAndStorage,
            notes,
            warnings,
        });
    }

    let total = infs.len();
    on_log(format!(
        "Exporting {total} matching driver packages into isolated subfolders..."
    ));

    let mut exported = 0usize;
    for (idx, inf) in infs.iter().enumerate() {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(BootstickError::UsbOperationFailed(
                "Operation cancelled by user during driver export.".into(),
            ));
        }

        let pkg_dir = destination.join(package_subdir_name(inf));
        let _ = std::fs::remove_dir_all(&pkg_dir);
        std::fs::create_dir_all(&pkg_dir)?;

        on_log(format!("Exporting driver {}/{total} ({inf})...", idx + 1));

        let mut cmd = hidden_command("pnputil.exe");
        cmd.args(["/export-driver", inf.as_str()]).arg(&pkg_dir);
        let out = run_with_timeout(cmd, SINGLE_DRIVER_EXPORT_TIMEOUT, cancel);

        if out.cancelled {
            let _ = std::fs::remove_dir_all(&pkg_dir);
            return Err(BootstickError::UsbOperationFailed(
                "Operation cancelled by user during driver export.".into(),
            ));
        }

        if out.timed_out {
            let _ = std::fs::remove_dir_all(&pkg_dir);
            warnings.push(format!(
                "Driver export for '{inf}' timed out after {} minutes and was removed (not exported).",
                SINGLE_DRIVER_EXPORT_TIMEOUT.as_secs() / 60
            ));
            continue;
        }

        if !out.success() {
            let _ = std::fs::remove_dir_all(&pkg_dir);
            let details = out.combined_output();
            warnings.push(if details.is_empty() {
                format!(
                    "Driver export for '{inf}' failed (exit code {:?}) and was skipped.",
                    out.exit_code
                )
            } else {
                format!(
                    "Driver export for '{inf}' failed (exit code {:?}): {details}",
                    out.exit_code
                )
            });
            continue;
        }

        if count_inf_files(&pkg_dir) == 0 {
            let _ = std::fs::remove_dir_all(&pkg_dir);
            warnings.push(format!(
                "Driver export for '{inf}' produced no .inf file and was removed."
            ));
            continue;
        }

        exported += 1;
    }

    let removed_dups = deduplicate_exported_drivers(destination);
    let kept = exported.saturating_sub(removed_dups);
    if removed_dups > 0 {
        notes.push(format!(
            "Exported {kept} driver packages ({removed_dups} older duplicate versions removed to save space)."
        ));
    } else {
        notes.push(format!(
            "Exported {exported} of {total} driver packages into '{}'.",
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
        warnings,
    })
}

/// Legacy mode-based driver export (used when no hardware profile / per-component selection exists).
pub fn export_drivers<F>(
    mode: DriverExportMode,
    destination: &Path,
    cancel: Option<&AtomicBool>,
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
            warnings: Vec::new(),
        }),
        DriverExportMode::NetworkAndStorage => export_drivers_for_categories(
            &[DriverCategory::Network, DriverCategory::Storage],
            destination,
            cancel,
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
            let out = run_with_timeout(cmd, ALL_DRIVERS_EXPORT_TIMEOUT, cancel);

            if out.cancelled {
                return Err(BootstickError::UsbOperationFailed(
                    "Operation cancelled by user during driver export.".into(),
                ));
            }
            if out.timed_out {
                return Err(BootstickError::ExternalCommandFailed {
                    command: "pnputil /export-driver *".into(),
                    code: None,
                    details: format!(
                        "Timed out after {} minutes.",
                        ALL_DRIVERS_EXPORT_TIMEOUT.as_secs() / 60
                    ),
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
                warnings: Vec::new(),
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
/// same package exist in the Windows DriverStore.
///
/// Works for BOTH:
/// - `pnputil /export-driver *` folder layout (`<infname>_<arch>_<16-hex-hash>`)
/// - isolated per-package subfolders (`oemXX/`) created by [`export_drivers_for_categories`]
///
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

        let mut best_ver: Option<DriverVer> = None;
        let mut provider = String::new();
        let mut inf_stems: Vec<String> = Vec::new();
        if let Ok(sub_entries) = std::fs::read_dir(&path) {
            for sub in sub_entries.flatten() {
                let p = sub.path();
                if p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("inf"))
                    .unwrap_or(false)
                {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        inf_stems.push(stem.to_ascii_lowercase());
                    }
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

        let key = if let Some((inf_base, arch)) = parse_exported_folder_key(name) {
            format!("{inf_base}_{arch}_{provider}")
        } else if !inf_stems.is_empty() {
            inf_stems.sort();
            format!("pkg:{}_{provider}", inf_stems[0])
        } else {
            continue;
        };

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

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Win32PnPSignedDriver {
        device_class: Option<String>,
        inf_name: Option<String>,
    }

    let mut result = BTreeSet::new();
    let Some(wmi_con) = crate::system::wmi_helper::connect_wmi() else {
        return result;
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

    #[test]
    fn deduplicates_isolated_oem_package_subfolders_and_sanitizes_names() {
        assert_eq!(package_subdir_name("oem42.inf"), "oem42");
        assert_eq!(package_subdir_name("OEM7.INF"), "oem7");
        assert_eq!(package_subdir_name("../weird name.inf"), "weird_name");

        let base =
            std::env::temp_dir().join(format!("bootstick_drv_oem_dedup_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let old_oem = base.join("oem12");
        let new_oem = base.join("oem37");
        let audio_oem = base.join("oem18");
        let partial_no_inf = base.join("B026794");
        for dir in [&old_oem, &new_oem, &audio_oem, &partial_no_inf] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            old_oem.join("nv_dispig.inf"),
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 01/15/2025, 32.0.15.6636\n",
        )
        .unwrap();
        std::fs::write(
            new_oem.join("nv_dispig.inf"),
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 09/10/2026, 32.0.15.8100\n",
        )
        .unwrap();
        std::fs::write(
            audio_oem.join("nvhda.inf"),
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 06/01/2026, 1.4.0.1\n",
        )
        .unwrap();

        let removed = deduplicate_exported_drivers(&base);
        assert_eq!(removed, 1);
        assert!(!old_oem.exists());
        assert!(new_oem.exists());
        assert!(audio_oem.exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn isolated_package_subfolders_prevent_same_filename_collisions() {
        let base = std::env::temp_dir().join(format!(
            "bootstick_drv_collision_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);

        let dir_a = base.join(package_subdir_name("oem10.inf"));
        let dir_b = base.join(package_subdir_name("oem20.inf"));
        assert_ne!(dir_a, dir_b);

        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::write(dir_a.join("coinstaller.dll"), b"pkg-a-v1").unwrap();
        std::fs::write(dir_b.join("coinstaller.dll"), b"pkg-b-v2").unwrap();
        std::fs::write(dir_a.join("e2fn.inf"), "[Version]\nProvider = Intel\n").unwrap();
        std::fs::write(dir_b.join("mtkwl6ex.inf"), "[Version]\nProvider = MediaTek\n").unwrap();

        assert_eq!(std::fs::read(dir_a.join("coinstaller.dll")).unwrap(), b"pkg-a-v1");
        assert_eq!(std::fs::read(dir_b.join("coinstaller.dll")).unwrap(), b"pkg-b-v2");
        assert_eq!(count_inf_files(&base), 2);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_pnputil_enum_drivers_and_measures_file_repository_sizes() {
        let sample = "\
Veröffentlichter Name:     oem0.inf\r\n\
Originalname:              nv_dispi.inf\r\n\
Anbietername:              NVIDIA\r\n\
\r\n\
Published Name:            oem81.inf\r\n\
Original Name:             u0206089.inf\r\n\
Provider Name:             Advanced Micro Devices, Inc.\r\n";

        let map = parse_pnputil_oem_original_map(sample);
        assert_eq!(map.get("oem0.inf").map(String::as_str), Some("nv_dispi.inf"));
        assert_eq!(map.get("oem81.inf").map(String::as_str), Some("u0206089.inf"));

        let repo = std::env::temp_dir().join(format!(
            "bootstick_filerepo_measure_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&repo);
        let nv_old = repo.join("nv_dispi.inf_amd64_1111111111111111");
        let nv_new = repo.join("nv_dispi.inf_amd64_2222222222222222");
        let amd = repo.join("u0206089.inf_amd64_3333333333333333");
        let unrelated = repo.join("other.inf_amd64_4444444444444444");
        for d in [&nv_old, &nv_new, &amd, &unrelated] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(nv_old.join("old.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(nv_new.join("new.bin"), vec![0u8; 400]).unwrap();
        std::fs::write(amd.join("amd.bin"), vec![0u8; 250]).unwrap();
        std::fs::write(unrelated.join("skip.bin"), vec![0u8; 999]).unwrap();
        // Sibling .ini file in FileRepository must not crash or double-count
        std::fs::write(repo.join("nv_dispi.inf_amd64_2222222222222222.ini"), b"ini").unwrap();

        let wanted: BTreeSet<String> = ["nv_dispi.inf".into(), "u0206089.inf".into()]
            .into_iter()
            .collect();
        assert_eq!(measure_file_repository_bytes(&repo, &wanted), 650);

        let _ = std::fs::remove_dir_all(&repo);
    }
}
