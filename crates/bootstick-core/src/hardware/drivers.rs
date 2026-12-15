use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;

use crate::error::{BootstickError, Result};
use crate::model::{
    config::{DriverExportMode, DriverExportPlan},
    hardware::DriverCategory,
};
use crate::system::{
    dir_size_bytes, hidden_command, is_elevated, read_text_auto, run_with_timeout, ProcessOutcome,
};

#[derive(Debug, Clone)]
pub struct DriverExportResult {
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

fn is_inf(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("inf"))
}

fn is_published_oem_inf(v: &str) -> bool {
    v.strip_prefix("oem")
        .and_then(|r| r.strip_suffix(".inf"))
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn package_subdir_name(inf: &str) -> String {
    let clean: String = Path::new(inf)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(inf)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() {
        "driver_pkg".into()
    } else {
        clean
    }
}

fn device_classes_for_categories(cats: &[DriverCategory]) -> Vec<&'static str> {
    use DriverCategory::*;
    cats.iter()
        .flat_map(|c| match c {
            Network => ["NET", "NETTRANS", "NETSERVICE"].as_slice(),
            Storage => ["SCSIADAPTER", "HDC", "DISKDRIVE", "NVME"].as_slice(),
            GpuDisplay => ["DISPLAY"].as_slice(),
            ChipsetAndAudio => ["SYSTEM", "MEDIA", "BLUETOOTH", "USB", "HIDCLASS"].as_slice(),
            CompanionTool => &[],
        })
        .copied()
        .collect()
}

pub fn measure_driver_export_bytes(plan: &DriverExportPlan) -> Option<u64> {
    if plan.is_empty() {
        return Some(0);
    }
    let mut cmd = hidden_command("pnputil.exe");
    cmd.arg("/enum-drivers");
    let out = run_with_timeout(cmd, Duration::from_secs(15), None);
    let map = out
        .success()
        .then(|| parse_pnputil_oem_original_map(&out.stdout))?;
    if map.is_empty() {
        return None;
    }
    let orig: BTreeSet<String> = if plan.legacy_all_third_party {
        map.values().cloned().collect()
    } else {
        let cats: Vec<_> = plan
            .winpe_boot
            .iter()
            .chain(&plan.post_specialize)
            .copied()
            .collect();
        let classes = device_classes_for_categories(&cats);
        if classes.is_empty() {
            return Some(0);
        }
        let infs = collect_oem_infs_for_classes(&classes);
        if infs.is_empty() {
            return Some(0);
        }
        let mapped: BTreeSet<String> = infs.iter().filter_map(|o| map.get(o).cloned()).collect();
        if mapped.is_empty() {
            return None;
        }
        mapped
    };
    let win = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let b = measure_file_repository_bytes(
        &Path::new(&win).join(r"System32\DriverStore\FileRepository"),
        &orig,
    );
    (b > 0).then_some(b)
}

fn parse_pnputil_oem_original_map(stdout: &str) -> HashMap<String, String> {
    let (mut map, mut oem) = (HashMap::new(), None::<String>);
    for line in stdout.lines().map(str::trim) {
        if line.is_empty() {
            oem = None;
            continue;
        }
        let Some((_, raw)) = line.split_once(':') else {
            continue;
        };
        let v = raw.trim().to_ascii_lowercase();
        if oem.is_none() && is_published_oem_inf(&v) {
            oem = Some(v);
        } else if let Some(o) = oem.take() {
            if v.ends_with(".inf") && !v.contains(['\\', '/']) {
                map.insert(o, v);
            }
        }
    }
    map
}

fn measure_file_repository_bytes(repo: &Path, orig: &BTreeSet<String>) -> u64 {
    let Ok(entries) = std::fs::read_dir(repo) else {
        return 0;
    };
    let mut best: HashMap<String, u64> = HashMap::new();
    for e in entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
    {
        let Some(name) = e.file_name().to_str().map(str::to_ascii_lowercase) else {
            continue;
        };
        if let Some(o) = orig.iter().find(|o| name.starts_with(&format!("{o}_"))) {
            let slot = best.entry(o.clone()).or_insert(0);
            *slot = (*slot).max(dir_size_bytes(&e.path()));
        }
    }
    best.values().copied().sum()
}

fn require_admin() -> Result<()> {
    if is_elevated() {
        Ok(())
    } else {
        Err(BootstickError::AdminRequired(
            "Administrator privileges are required to export system drivers via pnputil.".into(),
        ))
    }
}

fn run_pnputil_export(
    target: &str,
    dest: &Path,
    timeout_mins: u64,
    cancel: Option<&AtomicBool>,
) -> ProcessOutcome {
    let mut cmd = hidden_command("pnputil.exe");
    cmd.args(["/export-driver", target]).arg(dest);
    run_with_timeout(cmd, Duration::from_secs(timeout_mins * 60), cancel)
}

fn cancel_err() -> BootstickError {
    BootstickError::UsbOperationFailed("Operation cancelled by user during driver export.".into())
}

pub fn export_drivers_for_categories<F: FnMut(String)>(
    cats: &[DriverCategory],
    dst: &Path,
    cancel: Option<&AtomicBool>,
    mut log: F,
) -> Result<DriverExportResult> {
    let classes = device_classes_for_categories(cats);
    if classes.is_empty() {
        return Ok(DriverExportResult {
            notes: vec!["No local driver categories selected.".into()],
            warnings: Vec::new(),
        });
    }
    require_admin()?;
    std::fs::create_dir_all(dst)?;
    let infs = collect_oem_infs_for_classes(&classes);
    if infs.is_empty() {
        return Ok(DriverExportResult { notes: vec!["No separate third-party drivers (oem*.inf) found for the selected categories — Windows will use built-in inbox drivers.".into()], warnings: Vec::new() });
    }
    let (total, mut exported, mut warnings) = (infs.len(), 0usize, Vec::new());
    log(format!(
        "Exporting {total} matching driver packages into isolated subfolders..."
    ));
    for (i, inf) in infs.iter().enumerate() {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(cancel_err());
        }
        let pkg = dst.join(package_subdir_name(inf));
        let _ = std::fs::remove_dir_all(&pkg);
        std::fs::create_dir_all(&pkg)?;
        log(format!("Exporting driver {}/{total} ({inf})...", i + 1));
        let out = run_pnputil_export(inf, &pkg, 20, cancel);
        if out.cancelled {
            let _ = std::fs::remove_dir_all(&pkg);
            return Err(cancel_err());
        }
        if out.timed_out || !out.success() || count_inf_files(&pkg) == 0 {
            let _ = std::fs::remove_dir_all(&pkg);
            warnings.push(if out.timed_out { format!("Driver export for '{inf}' timed out after 20 minutes and was removed (not exported).") }
                else if !out.success() { let d = out.combined_output(); if d.is_empty() { format!("Driver export for '{inf}' failed (exit code {:?}) and was skipped.", out.exit_code) } else { format!("Driver export for '{inf}' failed (exit code {:?}): {d}", out.exit_code) } }
                else { format!("Driver export for '{inf}' produced no .inf file and was removed.") });
            continue;
        }
        exported += 1;
    }
    let name = dst
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "drivers".into());
    Ok(DriverExportResult {
        notes: vec![format!(
            "Exported {exported} of {total} driver packages into '{name}'."
        )],
        warnings,
    })
}

pub fn export_drivers<F: FnMut(String)>(
    mode: DriverExportMode,
    dst: &Path,
    cancel: Option<&AtomicBool>,
    mut log: F,
) -> Result<DriverExportResult> {
    match mode {
        DriverExportMode::None => Ok(DriverExportResult {
            notes: vec!["Driver export disabled.".into()],
            warnings: Vec::new(),
        }),
        DriverExportMode::NetworkAndStorage => export_drivers_for_categories(
            &[DriverCategory::Network, DriverCategory::Storage],
            dst,
            cancel,
            log,
        ),
        DriverExportMode::AllThirdParty => {
            require_admin()?;
            std::fs::create_dir_all(dst)?;
            log("Exporting all third-party drivers via pnputil...".into());
            let out = run_pnputil_export("*", dst, 30, cancel);
            if out.cancelled {
                let _ = std::fs::remove_dir_all(dst);
                return Err(cancel_err());
            }
            if out.timed_out || !out.success() {
                if out.timed_out {
                    let _ = std::fs::remove_dir_all(dst);
                }
                return Err(BootstickError::ExternalCommandFailed {
                    command: "pnputil /export-driver *".into(),
                    code: (!out.timed_out).then_some(out.exit_code).flatten(),
                    details: if out.timed_out {
                        "Timed out after 30 minutes.".into()
                    } else {
                        out.combined_output()
                    },
                });
            }
            let (dups, n) = (deduplicate_exported_drivers(dst), count_inf_files(dst));
            Ok(DriverExportResult {
                notes: vec![if dups > 0 {
                    format!("{n} driver INF files exported ({dups} older duplicates pruned).")
                } else {
                    format!("{n} driver INF files exported.")
                }],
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

fn parse_inf_meta(text: &str) -> (String, Option<DriverVer>) {
    let (mut prov, mut ver) = (String::new(), None);
    for line in text.lines() {
        let Some((lhs, rhs)) = line.split(';').next().unwrap_or("").trim().split_once('=') else {
            continue;
        };
        let k = lhs.trim();
        if prov.is_empty() && k.eq_ignore_ascii_case("Provider") {
            prov = rhs.trim().trim_matches('"').to_lowercase();
        } else if ver.is_none() && k.eq_ignore_ascii_case("DriverVer") {
            let mut parts = rhs.split(',');
            let dp: Vec<&str> = parts
                .next()
                .unwrap_or("")
                .trim()
                .split(['/', '-'])
                .collect();
            if dp.len() != 3 {
                continue;
            }
            let (Ok(month), Ok(day), Ok(year)) = (
                dp[0].trim().parse(),
                dp[1].trim().parse(),
                dp[2].trim().parse(),
            ) else {
                continue;
            };
            let mut version = [0u32; 4];
            for (i, s) in parts
                .next()
                .unwrap_or("")
                .trim()
                .split('.')
                .take(4)
                .enumerate()
            {
                version[i] = s.trim().parse().unwrap_or(0);
            }
            ver = Some(DriverVer {
                year,
                month,
                day,
                version,
            });
        }
    }
    (prov, ver)
}

fn parse_exported_folder_key(name: &str) -> Option<(String, String)> {
    let l = name.to_lowercase();
    let (pre, hash) = l.rsplit_once('_')?;
    if hash.len() != 16 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let (inf, arch) = pre.rsplit_once('_')?;
    (matches!(arch, "x86" | "amd64" | "arm64" | "arm" | "wow") && !inf.is_empty())
        .then(|| (inf.into(), arch.into()))
}

pub fn deduplicate_exported_drivers(root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut groups: HashMap<String, Vec<(PathBuf, Option<DriverVer>)>> = HashMap::new();
    for path in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let (mut best, mut prov, mut stems) = (None, String::new(), Vec::new());
        if let Ok(subs) = std::fs::read_dir(&path) {
            for p in subs.flatten().map(|e| e.path()).filter(|p| is_inf(p)) {
                if let Some(st) = p.file_stem().and_then(|s| s.to_str()) {
                    stems.push(st.to_ascii_lowercase());
                }
                let text = read_text_auto(&p).map(|(t, _)| t).or_else(|| {
                    std::fs::read(&p)
                        .ok()
                        .map(|b| String::from_utf8_lossy(&b).into_owned())
                });
                if let Some(t) = text {
                    let (pr, v) = parse_inf_meta(&t);
                    if prov.is_empty() {
                        prov = pr;
                    }
                    if let Some(v) = v {
                        best = Some(best.map_or(v, |c: DriverVer| c.max(v)));
                    }
                }
            }
        }
        let key = if let Some((inf, arch)) = parse_exported_folder_key(name) {
            format!("{inf}_{arch}_{prov}")
        } else if !stems.is_empty() {
            stems.sort();
            format!("pkg:{}_{prov}", stems[0])
        } else {
            continue;
        };
        groups.entry(key).or_default().push((path, best));
    }
    let mut removed = 0;
    for (_, mut cands) in groups {
        if cands.len() <= 1 || !cands.iter().any(|(_, v)| v.is_some()) {
            continue;
        }
        cands.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (old, _) in cands.into_iter().skip(1) {
            if std::fs::remove_dir_all(&old).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

fn collect_oem_infs_for_classes(classes: &[&str]) -> BTreeSet<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Drv {
        device_class: Option<String>,
        inf_name: Option<String>,
    }
    crate::system::wmi_helper::connect_wmi()
        .and_then(|w| {
            w.raw_query::<Drv>("SELECT DeviceClass, InfName FROM Win32_PnPSignedDriver")
                .ok()
        })
        .unwrap_or_default()
        .into_iter()
        .filter_map(|d| {
            let (c, i) = (
                d.device_class?.trim().to_uppercase(),
                d.inf_name?.trim().to_lowercase(),
            );
            (classes.contains(&c.as_str()) && is_published_oem_inf(&i)).then_some(i)
        })
        .collect()
}

fn count_inf_files(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|es| {
            es.flatten()
                .map(|e| {
                    let p = e.path();
                    if p.is_dir() {
                        count_inf_files(&p)
                    } else {
                        usize::from(is_inf(&p))
                    }
                })
                .sum()
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::TestDir;

    fn write_inf(dir: &Path, sub: &str, name: &str, body: &str) -> PathBuf {
        let p = dir.join(sub);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join(name), body).unwrap();
        p
    }

    #[test]
    fn parses_driver_ver_deduplicates_and_measures_repo() {
        assert_eq!(
            (
                package_subdir_name("oem42.inf"),
                package_subdir_name("OEM7.INF"),
                package_subdir_name("../weird name.inf")
            ),
            ("oem42".into(), "oem7".into(), "weird_name".into())
        );
        let base = TestDir::new("drv_all");
        let old = write_inf(
            &base.0,
            "nv_dispig.inf_amd64_1111111111111111",
            "nv_dispig.inf",
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 01-15-2025, 32.0.15.6636\n",
        );
        let new = write_inf(&base.0, "nv_dispig.inf_amd64_2222222222222222", "nv_dispig.inf", "[Version]\nProvider = %NVIDIA%\nDriverVer = not-a-date\nDriverVer = 09/10/2026, 32.0.15.8100\n");
        let other = write_inf(
            &base.0,
            "netrtwlane.inf_amd64_3333333333333333",
            "netrtwlane.inf",
            "[Version]\nProvider = %Realtek%\nDriverVer = 05/01/2025, 2024.10.228.3\n",
        );
        let u1 = write_inf(
            &base.0,
            "unk.inf_amd64_4444444444444444",
            "unk.inf",
            "[Version]\nProvider = X\n",
        );
        let u2 = write_inf(
            &base.0,
            "unk.inf_amd64_5555555555555555",
            "unk.inf",
            "[Version]\nProvider = X\n",
        );
        assert_eq!(deduplicate_exported_drivers(&base.0), 1);
        assert!(!old.exists() && new.exists() && other.exists() && u1.exists() && u2.exists());

        let oem = TestDir::new("drv_oem");
        let o1 = write_inf(
            &oem.0,
            "oem12",
            "nv_dispig.inf",
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 01/15/2025, 32.0.15.6636\n",
        );
        let o2 = write_inf(
            &oem.0,
            "oem37",
            "nv_dispig.inf",
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 09/10/2026, 32.0.15.8100\n",
        );
        let o3 = write_inf(
            &oem.0,
            "oem18",
            "nvhda.inf",
            "[Version]\nProvider = %NVIDIA%\nDriverVer = 06/01/2026, 1.4.0.1\n",
        );
        assert_eq!(
            (
                deduplicate_exported_drivers(&oem.0),
                count_inf_files(&oem.0)
            ),
            (1, 2)
        );
        assert!(!o1.exists() && o2.exists() && o3.exists());

        let map = parse_pnputil_oem_original_map("Veröffentlichter Name: oem0.inf\r\nOriginalname: nv_dispi.inf\r\n\r\nPublished Name: oem81.inf\r\nOriginal Name: OemVista.inf\r\n");
        assert_eq!(
            (
                map.get("oem0.inf").map(String::as_str),
                map.get("oem81.inf").map(String::as_str)
            ),
            (Some("nv_dispi.inf"), Some("oemvista.inf"))
        );

        let repo = TestDir::new("drv_repo");
        for (sub, sz) in [
            ("nv_dispi.inf_amd64_1111111111111111", 100usize),
            ("nv_dispi.inf_amd64_2222222222222222", 400),
            ("oemvista.inf_amd64_3333333333333333", 250),
            ("other.inf_amd64_4444444444444444", 999),
        ] {
            std::fs::create_dir_all(repo.0.join(sub)).unwrap();
            std::fs::write(repo.0.join(sub).join("f.bin"), vec![0u8; sz]).unwrap();
        }
        assert_eq!(
            measure_file_repository_bytes(
                &repo.0,
                &["nv_dispi.inf".into(), "oemvista.inf".into()]
                    .into_iter()
                    .collect()
            ),
            650
        );
    }
}
