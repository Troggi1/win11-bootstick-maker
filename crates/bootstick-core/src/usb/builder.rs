use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::catalog::CatalogBundle;
use crate::error::{BootstickError, Result};
use crate::guide::{generate_guide, GeneratedGuide};
use crate::hardware::{
    export_drivers, export_drivers_for_categories, measure_driver_export_bytes, DriverExportResult,
};
use crate::model::config::{
    generate_build_id, DriverExportMode, DriverExportPlan, PartitionStrategy, SetupConfig,
};
use crate::model::hardware::DriverCategory;
use crate::model::software::{
    make_staged_filenames_unique, CustomSoftwareItem, CustomSoftwareSource,
};
use crate::system::{hidden_command, run_with_timeout};
use crate::unattend::{generate_autounattend_xml, STAGE_SPECIALIZE_CMD};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::iso::{
    find_install_images, is_volume_guid_path, InstallImageKind, MountedIso, FAT32_MAX_FILE_SIZE,
};
use crate::usb::partition::{hide_uefi_boot_drive_letter, prepare_usb_partitions};
use crate::usb::safety::{validate_usb_target, MIN_USB_SIZE_BYTES};
use crate::usb::silent::AutoplaySuppressor;
use crate::usb::verify::{sha256_bytes, verify_entries, VerifyEntry};

const MIB: u64 = 1024 * 1024;
/// FAT32 boot partition size created for Dual-Partition GPT (see `partition.rs`).
const DUAL_BOOT_PARTITION_BYTES: u64 = 1536 * MIB;
/// Headroom on the boot partition for FAT32 overhead, autounattend.xml and ei.cfg.
const DUAL_BOOT_PARTITION_RESERVE: u64 = 64 * MIB;
/// Upper bound for `dism /Split-Image` before considering it hung.
const DISM_SPLIT_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Reserve added on top of `install.wim` + 10% when deciding whether `%TEMP%` has enough free
/// space to stage `DISM /Split-Image` locally on the host SSD before copying to USB.
const DISM_STAGING_RESERVE_BYTES: u64 = 512 * MIB;

/// RAII cleanup guard for a temporary local staging directory (guarantees removal on normal exit,
/// error, cancellation, or panic).
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Returns the minimum free bytes required in `%TEMP%` to split `install.wim` locally on SSD:
/// `wim_size + 10% + 512 MiB` reserve.
fn required_dism_staging_bytes(wim_size_bytes: u64) -> u64 {
    wim_size_bytes
        .saturating_add(wim_size_bytes / 10)
        .saturating_add(DISM_STAGING_RESERVE_BYTES)
}

fn should_use_local_dism_staging(wim_size_bytes: u64, free_temp_bytes: Option<u64>) -> bool {
    free_temp_bytes.is_some_and(|free| free >= required_dism_staging_bytes(wim_size_bytes))
}

#[cfg(windows)]
fn available_free_bytes(dir: &Path) -> Option<u64> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let mut wide: Vec<u16> = dir.as_os_str().to_string_lossy().encode_utf16().collect();
    wide.push(0);
    let mut free_for_caller = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut free_for_caller),
            None,
            None,
        )
        .is_ok()
    };
    if ok {
        Some(free_for_caller)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn available_free_bytes(_dir: &Path) -> Option<u64> {
    None
}

/// Collects `install*.swm` files created by `dism /Split-Image` in numeric order
/// (`install.swm`, `install2.swm`, ..., `install10.swm`).
fn collect_sorted_swm_parts(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut parts: Vec<(u32, PathBuf)> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let Some(middle) = lower
            .strip_prefix("install")
            .and_then(|rest| rest.strip_suffix(".swm"))
        else {
            continue;
        };
        let idx = if middle.is_empty() {
            1
        } else if let Ok(n) = middle.parse::<u32>() {
            n
        } else {
            continue;
        };
        parts.push((idx, path));
    }
    parts.sort_by_key(|(idx, _)| *idx);
    Ok(parts.into_iter().map(|(_, p)| p).collect())
}

fn run_dism_split(image_path: &Path, swm_dest: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut dism = hidden_command("dism.exe");
    dism.args([
        "/Split-Image",
        &format!("/ImageFile:{}", image_path.display()),
        &format!("/SWMFile:{}", swm_dest.display()),
        "/FileSize:3800",
    ]);
    let out = run_with_timeout(dism, DISM_SPLIT_TIMEOUT, Some(cancel));
    if out.cancelled {
        return Err(BootstickError::UsbOperationFailed(
            "Operation cancelled by user during DISM /Split-Image.".into(),
        ));
    }
    if out.timed_out {
        return Err(BootstickError::ExternalCommandFailed {
            command: "dism /Split-Image".into(),
            code: None,
            details: "Timed out after 30 minutes.".into(),
        });
    }
    if !out.success() {
        return Err(BootstickError::ExternalCommandFailed {
            command: "dism /Split-Image".into(),
            code: out.exit_code,
            details: out.combined_output(),
        });
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct BuildProgress {
    pub fraction: f32,
    pub stage: String,
    pub log_line: String,
}

#[derive(Debug, Clone)]
pub enum BuildTarget {
    /// Destructive creation of a real bootable USB stick.
    UsbStick {
        drive: UsbDriveInfo,
        iso_path: PathBuf,
    },
    /// Safe simulation: generates all XML, JSON, agent, custom installers & guide into a local folder
    /// without formatting any drive.
    DryRunFolder {
        output_dir: PathBuf,
        iso_path: Option<PathBuf>,
    },
}

#[derive(Debug, Clone)]
pub struct BuildSummary {
    pub is_dry_run: bool,
    pub boot_root: PathBuf,
    pub data_root: PathBuf,
    pub guide: GeneratedGuide,
    pub html_guide_path: PathBuf,
    pub desktop_guide_path: Option<PathBuf>,
    pub warnings: Vec<String>,
}

struct PreflightResult {
    autounattend_xml: String,
    agent_binary: Option<PathBuf>,
    warnings: Vec<String>,
}

struct PreparedMedia {
    boot_root: PathBuf,
    data_root: PathBuf,
    is_dry_run: bool,
    /// Optional mounted ISO kept alive only until `verify_media` finishes if `SourceCopy` checks
    /// need to hash the original ISO install image files.
    _mounted_iso: Option<MountedIso>,
    verify_entries: Vec<VerifyEntry>,
}

fn check_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(BootstickError::UsbOperationFailed(
            "Operation cancelled by user.".into(),
        ))
    } else {
        Ok(())
    }
}

/// Validates that every configured local installer exists and returns their combined size in bytes.
fn local_custom_installers_bytes(config: &SetupConfig) -> Result<u64> {
    let mut total = 0u64;
    for custom in &config.custom_software {
        if let CustomSoftwareSource::LocalInstaller { source_path, .. } = &custom.source {
            if !source_path.is_file() {
                return Err(BootstickError::Validation(format!(
                    "Custom installer '{}' does not exist: {}",
                    custom.name,
                    source_path.display()
                )));
            }
            total = total.saturating_add(fs::metadata(source_path)?.len());
        }
    }
    Ok(total)
}

/// Computes required bytes for ISO + local custom installers + exported drivers + 512 MiB buffer.
pub fn estimate_required_bytes(config: &SetupConfig, iso_size_bytes: u64) -> Result<u64> {
    let mut total = iso_size_bytes.saturating_add(local_custom_installers_bytes(config)?);
    if let Some(ref offline_src) = config.offline_appinstaller_path {
        let p = Path::new(offline_src);
        if p.is_file() {
            total = total.saturating_add(fs::metadata(p)?.len());
        }
    }
    total = total.saturating_add(estimated_driver_bytes(config));
    // Add 512 MiB safety margin for agent, FAT32 cluster overhead & guide
    Ok(total.saturating_add(512 * MIB))
}

/// Estimates exported driver bytes by measuring the actual `DriverStore\FileRepository` packages
/// selected on this PC, falling back to conservative per-category estimates if measurement fails.
fn estimated_driver_bytes(config: &SetupConfig) -> u64 {
    let plan = config.driver_export_plan();
    if plan.is_empty() {
        return 0;
    }
    measure_driver_export_bytes(&plan).unwrap_or_else(|| fallback_estimated_driver_bytes(&plan))
}

fn fallback_estimated_driver_bytes(plan: &DriverExportPlan) -> u64 {
    if plan.legacy_all_third_party {
        return 3072 * MIB;
    }
    let per_category = |cat: DriverCategory| match cat {
        DriverCategory::GpuDisplay => 2048 * MIB,
        DriverCategory::ChipsetAndAudio => 512 * MIB,
        DriverCategory::Network | DriverCategory::Storage => 256 * MIB,
        DriverCategory::CompanionTool => 0,
    };
    plan.winpe_boot
        .iter()
        .chain(plan.post_specialize.iter())
        .copied()
        .map(per_category)
        .sum()
}

/// Dual-Partition GPT copies the whole ISO except the install image onto the fixed-size FAT32
/// boot partition. Checked BEFORE formatting so an oversized ISO never leaves a half-built stick.
fn check_dual_boot_partition_fits(boot_files_bytes: u64) -> Result<()> {
    let usable = DUAL_BOOT_PARTITION_BYTES - DUAL_BOOT_PARTITION_RESERVE;
    if boot_files_bytes > usable {
        return Err(BootstickError::UsbSafetyViolation(format!(
            "The Windows setup files (without the install image) need {:.0} MB, but the Dual-Partition boot partition only holds {:.0} MB. Please choose 'Single FAT32 Partition + WIM Split' under Advanced Options. The USB drive was NOT formatted.",
            boot_files_bytes as f64 / MIB as f64,
            usable as f64 / MIB as f64
        )));
    }
    Ok(())
}

/// Phase 1 (pure): creates the effective build config with a fresh unique `build_id`, safe unique
/// staged installer filenames, and expanded driver companion tools (e.g. NVIDIA App).
pub fn resolve_config(config: &SetupConfig) -> SetupConfig {
    let mut effective = config.clone();
    effective.build_id = generate_build_id();
    // Safe, unique installer names (also repairs older profiles with duplicate "setup.exe")
    make_staged_filenames_unique(&mut effective.custom_software);

    if let Some(ref hw) = effective.hardware_profile {
        for drv in &hw.recommended_drivers {
            if !effective.selected_driver_ids.contains(&drv.id) {
                continue;
            }
            if drv.category == DriverCategory::CompanionTool {
                if let Some(ref cat_id) = drv.catalog_software_id {
                    effective.selected_software_ids.insert(cat_id.clone());
                } else if let Some(ref winget_id) = drv.winget_id {
                    if !effective.custom_software.iter().any(|c| c.id == drv.id) {
                        effective.custom_software.push(CustomSoftwareItem {
                            id: drv.id.clone(),
                            name: drv.driver_name.clone(),
                            source: CustomSoftwareSource::WingetId {
                                package_id: winget_id.clone(),
                            },
                            silent_args: String::new(),
                            interactive_fallback: false,
                        });
                    }
                }
            }
        }
    }

    effective
}

/// Phase 2: runs all pre-format validations (XML generation, agent binary check, USB target safety,
/// and disk capacity estimate) BEFORE touching any disk or output directory.
fn preflight(effective_config: &SetupConfig, target: &BuildTarget) -> Result<PreflightResult> {
    let mut warnings = Vec::new();
    let autounattend_xml = generate_autounattend_xml(effective_config)?;
    let agent_binary = locate_agent_binary();
    let is_dry_run = matches!(target, BuildTarget::DryRunFolder { .. });
    if let Some(warning) = check_agent_presence(agent_binary.is_some(), is_dry_run)? {
        warnings.push(warning);
    }

    match target {
        BuildTarget::DryRunFolder { .. } => {
            // Only validate custom installer paths in Dry-Run (no need to scan DriverStore).
            let _ = local_custom_installers_bytes(effective_config)?;
        }
        BuildTarget::UsbStick { drive, iso_path } => {
            validate_usb_target(drive, MIN_USB_SIZE_BYTES)?;
            let iso_size = fs::metadata(iso_path)
                .map_err(|e| BootstickError::IsoInvalid(format!("Cannot read ISO file: {e}")))?
                .len();
            let required_bytes = estimate_required_bytes(effective_config, iso_size)?;
            let usable_capacity = match effective_config.partition_strategy {
                PartitionStrategy::SingleFat32Split => drive.size_bytes.min(31_000 * 1024 * 1024),
                PartitionStrategy::DualPartitionGpt => drive.size_bytes,
            };
            if required_bytes > usable_capacity {
                return Err(BootstickError::UsbSafetyViolation(format!(
                    "Insufficient space on USB drive: requires ~{:.1} GB, available {:.1} GB.",
                    required_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    usable_capacity as f64 / (1024.0 * 1024.0 * 1024.0)
                )));
            }
        }
    }

    Ok(PreflightResult {
        autounattend_xml,
        agent_binary,
        warnings,
    })
}

/// Phase 3: prepares either the clean Dry-Run folder or the real USB drive (mounts ISO, checks
/// ISO language & boot partition fit, partitions/formats USB, copies ISO files & splits WIM).
fn prepare_media<F>(
    effective_config: &SetupConfig,
    target: &BuildTarget,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<PreparedMedia>
where
    F: FnMut(BuildProgress),
{
    match target {
        BuildTarget::DryRunFolder { output_dir, .. } => {
            let boot = output_dir.join("BOOTSTICK_ROOT");
            // Start clean: markers, ei.cfg and installers of an earlier dry-run must not linger.
            // Only our own subfolder is removed, never the folder the user picked.
            if boot.is_dir() {
                fs::remove_dir_all(&boot)?;
            }
            fs::create_dir_all(&boot)?;
            on_progress(BuildProgress {
                fraction: 0.15,
                stage: "Preparing dry-run folder".into(),
                log_line: format!(
                    "Simulation mode: output folder '{}' prepared (no USB formatted).",
                    output_dir.display()
                ),
            });
            Ok(PreparedMedia {
                boot_root: boot.clone(),
                data_root: boot,
                is_dry_run: true,
                _mounted_iso: None,
                verify_entries: Vec::new(),
            })
        }
        BuildTarget::UsbStick { drive, iso_path } => {
            check_cancelled(cancel)?;
            on_progress(BuildProgress {
                fraction: 0.08,
                stage: "Mounting Windows ISO silently".into(),
                log_line: format!(
                    "Mounting Windows ISO '{}' in the background...",
                    iso_path.display()
                ),
            });
            let need_letter =
                effective_config.partition_strategy == PartitionStrategy::SingleFat32Split;
            let mounted = MountedIso::mount_with_options(iso_path, need_letter)?;
            let iso_root = mounted.root().to_path_buf();

            let install_images = find_install_images(&iso_root)?;
            if effective_config.windows.iso_languages.is_empty() {
                if let Ok(wim_imgs) = crate::usb::wim::read_wim_images(&install_images.primary_path)
                {
                    let mut iso_langs = Vec::new();
                    for img in &wim_imgs {
                        for lang in &img.languages {
                            if !iso_langs
                                .iter()
                                .any(|e: &String| e.eq_ignore_ascii_case(lang))
                            {
                                iso_langs.push(lang.clone());
                            }
                        }
                    }
                    if !iso_langs.is_empty()
                        && !iso_langs.iter().any(|l| {
                            l.eq_ignore_ascii_case(effective_config.windows.ui_language.trim())
                        })
                    {
                        return Err(BootstickError::Validation(format!(
                            "Windows display language '{}' is not included in the selected ISO (available: {}). The USB drive was NOT formatted.",
                            effective_config.windows.ui_language,
                            iso_langs.join(", ")
                        )));
                    }
                }
            }

            if effective_config.partition_strategy == PartitionStrategy::SingleFat32Split {
                match install_images.kind {
                    InstallImageKind::Esd
                        if install_images.max_part_size_bytes > FAT32_MAX_FILE_SIZE =>
                    {
                        return Err(BootstickError::IsoInvalid(
                            "install.esd is larger than 4 GB and cannot be split with DISM. Please select 'Dual-Partition GPT (Experimental)' under Advanced Options.".into(),
                        ));
                    }
                    InstallImageKind::Swm
                        if install_images.max_part_size_bytes > FAT32_MAX_FILE_SIZE =>
                    {
                        return Err(BootstickError::IsoInvalid(
                            "One of the pre-split install*.swm parts exceeds the 4 GB FAT32 file limit. Please select 'Dual-Partition GPT (Experimental)' under Advanced Options.".into(),
                        ));
                    }
                    _ => {}
                }
            }

            let install_rel_paths: Vec<PathBuf> = install_images
                .parts
                .iter()
                .map(|(_, rel)| rel.clone())
                .collect();

            if effective_config.partition_strategy == PartitionStrategy::DualPartitionGpt {
                let mut boot_files = Vec::new();
                let mut boot_files_bytes = 0u64;
                collect_files(
                    &iso_root,
                    &iso_root,
                    &install_rel_paths,
                    &mut boot_files,
                    &mut boot_files_bytes,
                )?;
                check_dual_boot_partition_fits(boot_files_bytes)?;
            }

            check_cancelled(cancel)?;
            on_progress(BuildProgress {
                fraction: 0.14,
                stage: "Partitioning USB drive".into(),
                log_line: format!(
                    "Partitioning and formatting {} ({})...",
                    drive.friendly_name,
                    effective_config.partition_strategy.label()
                ),
            });

            let parts = prepare_usb_partitions(drive, effective_config.partition_strategy)?;

            check_cancelled(cancel)?;
            on_progress(BuildProgress {
                fraction: 0.20,
                stage: "Copying ISO files".into(),
                log_line: "Copying Windows installation files to the USB drive in the background..."
                    .into(),
            });

            let mut verify_entries = Vec::new();
            match effective_config.partition_strategy {
                PartitionStrategy::DualPartitionGpt => {
                    copy_dir_with_progress(
                        &iso_root,
                        &parts.boot_root,
                        &install_rel_paths,
                        0.20,
                        0.40,
                        cancel,
                        on_progress,
                    )?;

                    check_cancelled(cancel)?;
                    let dest_sources = parts.data_root.join("sources");
                    fs::create_dir_all(&dest_sources)?;

                    let total_parts = install_images.parts.len().max(1);
                    for (idx, (src_part, rel_part)) in install_images.parts.iter().enumerate() {
                        check_cancelled(cancel)?;
                        let part_name = rel_part
                            .file_name()
                            .unwrap_or_else(|| std::ffi::OsStr::new("install.wim"));
                        let dest_img = dest_sources.join(part_name);
                        let part_size = fs::metadata(src_part)?.len();
                        let frac_start = 0.42 + (0.34 * idx as f32 / total_parts as f32);
                        let frac_end = 0.42 + (0.34 * (idx + 1) as f32 / total_parts as f32);
                        on_progress(BuildProgress {
                            fraction: frac_start,
                            stage: "Copying Windows image".into(),
                            log_line: format!(
                                "Copying {} ({:.2} GB) to the NTFS partition...",
                                dest_img.display(),
                                part_size as f64 / (1024.0 * 1024.0 * 1024.0)
                            ),
                        });
                        copy_single_file_progress(
                            src_part,
                            &dest_img,
                            frac_start,
                            frac_end,
                            cancel,
                            on_progress,
                        )?;
                        verify_entries.push(VerifyEntry::SourceCopy {
                            label: rel_part.to_string_lossy().to_string(),
                            source: src_part.clone(),
                            dest: dest_img,
                        });
                    }
                }
                PartitionStrategy::SingleFat32Split => {
                    let needs_split = install_images.kind == InstallImageKind::Wim
                        && install_images.max_part_size_bytes > FAT32_MAX_FILE_SIZE;
                    let skip_list: &[PathBuf] = if needs_split { &install_rel_paths } else { &[] };
                    copy_dir_with_progress(
                        &iso_root,
                        &parts.boot_root,
                        skip_list,
                        0.20,
                        0.55,
                        cancel,
                        on_progress,
                    )?;

                    check_cancelled(cancel)?;
                    if needs_split {
                        let temp_root = std::env::temp_dir();
                        let free_temp = available_free_bytes(&temp_root);
                        let wim_size = install_images.max_part_size_bytes;
                        let dest_sources = parts.boot_root.join("sources");
                        fs::create_dir_all(&dest_sources)?;

                        if should_use_local_dism_staging(wim_size, free_temp) {
                            let stage_dir = temp_root.join(format!(
                                "bootstick_dism_{}_{}",
                                std::process::id(),
                                effective_config.build_id
                            ));
                            let _ = fs::remove_dir_all(&stage_dir);
                            fs::create_dir_all(&stage_dir)?;
                            let _stage_guard = TempDirGuard(stage_dir.clone());

                            on_progress(BuildProgress {
                                fraction: 0.56,
                                stage: "Splitting install.wim on local drive (fast)".into(),
                                log_line: format!(
                                    "Splitting install.wim ({:.2} GB) locally in temp folder before copying to USB...",
                                    wim_size as f64 / (1024.0 * 1024.0 * 1024.0)
                                ),
                            });
                            let stage_swm = stage_dir.join("install.swm");
                            run_dism_split(&install_images.primary_path, &stage_swm, cancel)?;

                            let swm_parts = collect_sorted_swm_parts(&stage_dir)?;
                            if swm_parts.is_empty() {
                                return Err(BootstickError::UsbOperationFailed(
                                    "DISM /Split-Image finished without producing any install*.swm parts.".into(),
                                ));
                            }

                            let total_parts = swm_parts.len();
                            for (idx, src_swm) in swm_parts.iter().enumerate() {
                                check_cancelled(cancel)?;
                                let fname = src_swm
                                    .file_name()
                                    .unwrap_or_else(|| std::ffi::OsStr::new("install.swm"));
                                let fname_str = fname.to_string_lossy().to_string();
                                let dst_swm = dest_sources.join(fname);
                                let part_size = fs::metadata(src_swm)?.len();
                                let frac_start = 0.60 + (0.17 * idx as f32 / total_parts as f32);
                                let frac_end =
                                    0.60 + (0.17 * (idx + 1) as f32 / total_parts as f32);
                                let stage_label = format!(
                                    "Copying {fname_str} ({}/{total_parts}) to USB",
                                    idx + 1
                                );
                                on_progress(BuildProgress {
                                    fraction: frac_start,
                                    stage: stage_label.clone(),
                                    log_line: format!(
                                        "Copying {fname_str} ({:.2} GB, part {}/{total_parts}) to USB...",
                                        part_size as f64 / (1024.0 * 1024.0 * 1024.0),
                                        idx + 1
                                    ),
                                });
                                let (copied_bytes, sha256_hex) = copy_single_file_progress_hashed(
                                    src_swm,
                                    &dst_swm,
                                    &stage_label,
                                    frac_start,
                                    frac_end,
                                    cancel,
                                    on_progress,
                                )?;
                                verify_entries.push(VerifyEntry::ExpectedHash {
                                    label: format!("sources/{fname_str}"),
                                    dest: dst_swm,
                                    expected_size: copied_bytes,
                                    expected_sha256: sha256_hex,
                                });
                            }
                        } else {
                            on_progress(BuildProgress {
                                fraction: 0.58,
                                stage: "Splitting install.wim (DISM — takes a few minutes)".into(),
                                log_line: "Not enough free space in %TEMP% for local SSD staging — splitting install.wim directly onto USB via DISM /Split-Image...".into(),
                            });
                            let swm_dest = dest_sources.join("install.swm");
                            if is_volume_guid_path(&swm_dest) {
                                return Err(BootstickError::UsbOperationFailed(
                                    "The new USB partition did not receive a drive letter, so DISM cannot split install.wim onto it. Free up a drive letter (e.g. unplug other drives) and try again, or choose 'Dual-Partition GPT (Experimental)' under Advanced Options.".into(),
                                ));
                            }
                            run_dism_split(&install_images.primary_path, &swm_dest, cancel)?;
                        }
                    } else {
                        for (src_part, rel_part) in &install_images.parts {
                            verify_entries.push(VerifyEntry::SourceCopy {
                                label: rel_part.to_string_lossy().to_string(),
                                source: src_part.clone(),
                                dest: parts.boot_root.join(rel_part),
                            });
                        }
                    }
                }
            }

            let keep_iso = if effective_config.verify_after_copy {
                Some(mounted)
            } else {
                drop(mounted);
                None
            };

            Ok(PreparedMedia {
                boot_root: parts.boot_root,
                data_root: parts.data_root,
                is_dry_run: false,
                _mounted_iso: keep_iso,
                verify_entries,
            })
        }
    }
}

/// Phase 4: writes `autounattend.xml`, `sources\ei.cfg`, `build-<id>.marker`, redacted
/// `bootstick-config.json`, `hardware-profile.json`, `bootstick-agent.exe`, custom installers,
/// and optional offline AppInstaller bundle.
fn write_payload<F>(
    effective_config: &SetupConfig,
    pre: &PreflightResult,
    media: &PreparedMedia,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<Vec<VerifyEntry>>
where
    F: FnMut(BuildProgress),
{
    let mut verify = Vec::new();
    let xml_bytes = pre.autounattend_xml.as_bytes();
    let xml_hash = sha256_bytes(xml_bytes);

    on_progress(BuildProgress {
        fraction: 0.78,
        stage: "Writing autounattend.xml".into(),
        log_line: "Writing Windows answer file (autounattend.xml)...".into(),
    });
    let boot_xml = media.boot_root.join("autounattend.xml");
    fs::write(&boot_xml, xml_bytes)?;
    verify.push(VerifyEntry::ExpectedHash {
        label: "autounattend.xml".into(),
        dest: boot_xml,
        expected_size: xml_bytes.len() as u64,
        expected_sha256: xml_hash.clone(),
    });
    if media.data_root != media.boot_root {
        let data_xml = media.data_root.join("autounattend.xml");
        fs::write(&data_xml, xml_bytes)?;
        verify.push(VerifyEntry::ExpectedHash {
            label: "data/autounattend.xml".into(),
            dest: data_xml,
            expected_size: xml_bytes.len() as u64,
            expected_sha256: xml_hash,
        });
    }

    if let Some(ref edition_id) = effective_config.windows.edition_id {
        let trimmed = edition_id.trim();
        if !trimmed.is_empty() {
            write_edition_config(&media.boot_root, trimmed)?;
            if media.data_root != media.boot_root {
                write_edition_config(&media.data_root, trimmed)?;
            }
            on_progress(BuildProgress {
                fraction: 0.79,
                stage: "Writing edition config".into(),
                log_line: format!("Written sources\\ei.cfg for edition '{trimmed}'."),
            });
        }
    }

    let bootstick_dir = media.data_root.join("bootstick");
    fs::create_dir_all(&bootstick_dir)?;
    fs::write(
        bootstick_dir.join(format!("build-{}.marker", effective_config.build_id)),
        effective_config.build_id.as_bytes(),
    )?;
    let stage_cmd_path = bootstick_dir.join("stage.cmd");
    let stage_cmd_bytes = STAGE_SPECIALIZE_CMD.as_bytes();
    fs::write(&stage_cmd_path, stage_cmd_bytes)?;
    verify.push(VerifyEntry::ExpectedHash {
        label: "bootstick/stage.cmd".into(),
        dest: stage_cmd_path,
        expected_size: stage_cmd_bytes.len() as u64,
        expected_sha256: sha256_bytes(stage_cmd_bytes),
    });

    on_progress(BuildProgress {
        fraction: 0.82,
        stage: "Copying configuration & agent".into(),
        log_line: "Saving bootstick-config.json (password redacted) and post-install agent...".into(),
    });
    let cfg_path = bootstick_dir.join("bootstick-config.json");
    let cfg_json = serde_json::to_string_pretty(&effective_config.redacted_clone())?;
    fs::write(&cfg_path, cfg_json.as_bytes())?;
    verify.push(VerifyEntry::ExpectedHash {
        label: "bootstick/bootstick-config.json".into(),
        dest: cfg_path,
        expected_size: cfg_json.len() as u64,
        expected_sha256: sha256_bytes(cfg_json.as_bytes()),
    });

    if let Some(ref hw) = effective_config.hardware_profile {
        let hw_json = serde_json::to_string_pretty(hw)?;
        fs::write(bootstick_dir.join("hardware-profile.json"), hw_json)?;
    }

    if let Some(ref agent_src) = pre.agent_binary {
        let agent_dst = bootstick_dir.join("bootstick-agent.exe");
        fs::copy(agent_src, &agent_dst)?;
        verify.push(VerifyEntry::SourceCopy {
            label: "bootstick/bootstick-agent.exe".into(),
            source: agent_src.clone(),
            dest: agent_dst,
        });
    }

    let installers_dir = bootstick_dir.join("installers");
    for custom in &effective_config.custom_software {
        check_cancelled(cancel)?;
        if let CustomSoftwareSource::LocalInstaller {
            source_path,
            staged_filename,
        } = &custom.source
        {
            fs::create_dir_all(&installers_dir)?;
            if source_path.is_file() {
                on_progress(BuildProgress {
                    fraction: 0.85,
                    stage: "Copying custom installers".into(),
                    log_line: format!("Copying '{}' to USB stick...", custom.name),
                });
                let dest = installers_dir.join(staged_filename);
                fs::copy(source_path, &dest)?;
                verify.push(VerifyEntry::SourceCopy {
                    label: format!("bootstick/installers/{staged_filename}"),
                    source: source_path.clone(),
                    dest,
                });
            }
        }
    }

    if let Some(ref offline_src) = effective_config.offline_appinstaller_path {
        let src = Path::new(offline_src);
        if src.is_file() {
            let offline_dir = bootstick_dir.join("offline");
            fs::create_dir_all(&offline_dir)?;
            if let Some(fname) = src.file_name() {
                let dest = offline_dir.join(fname);
                fs::copy(src, &dest)?;
            }
        }
    }

    Ok(verify)
}

/// Phase 5: exports selected drivers into `$WinPEDriver$` (boot-critical Network/Storage) and
/// `\bootstick\drivers\` (GPU/Chipset/Audio for `specialize`) via a single deduplicated helper.
fn export_selected_drivers<F>(
    effective_config: &SetupConfig,
    media: &PreparedMedia,
    cancel: &AtomicBool,
    on_progress: &mut F,
    warnings: &mut Vec<String>,
) -> Result<()>
where
    F: FnMut(BuildProgress),
{
    let plan = effective_config.driver_export_plan();
    if plan.is_empty() {
        return Ok(());
    }

    let bootstick_dir = media.data_root.join("bootstick");
    if !plan.winpe_boot.is_empty() {
        check_cancelled(cancel)?;
        run_driver_export_step(
            0.88,
            "Backing up boot drivers ($WinPEDriver$)",
            "Backing up Network & Storage drivers for Windows Setup ($WinPEDriver$)...",
            "Boot driver export skipped",
            cancel,
            on_progress,
            warnings,
            |log| {
                export_drivers_for_categories(
                    &plan.winpe_boot,
                    &media.data_root.join("$WinPEDriver$"),
                    Some(cancel),
                    log,
                )
            },
        )?;
    }

    if plan.legacy_all_third_party {
        check_cancelled(cancel)?;
        run_driver_export_step(
            0.91,
            "Exporting all third-party drivers",
            "Backing up all third-party drivers into \\bootstick\\drivers\\...",
            "Driver export skipped",
            cancel,
            on_progress,
            warnings,
            |log| {
                export_drivers(
                    DriverExportMode::AllThirdParty,
                    &bootstick_dir.join("drivers"),
                    Some(cancel),
                    log,
                )
            },
        )?;
    } else if !plan.post_specialize.is_empty() {
        check_cancelled(cancel)?;
        run_driver_export_step(
            0.91,
            "Backing up device drivers (specialize)",
            "Backing up Graphics, Motherboard & Audio drivers into \\bootstick\\drivers\\...",
            "Device driver export skipped",
            cancel,
            on_progress,
            warnings,
            |log| {
                export_drivers_for_categories(
                    &plan.post_specialize,
                    &bootstick_dir.join("drivers"),
                    Some(cancel),
                    log,
                )
            },
        )?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_driver_export_step<F, E>(
    base_frac: f32,
    stage: &str,
    start_msg: &str,
    skip_prefix: &str,
    cancel: &AtomicBool,
    on_progress: &mut F,
    warnings: &mut Vec<String>,
    export_fn: E,
) -> Result<()>
where
    F: FnMut(BuildProgress),
    E: FnOnce(&mut dyn FnMut(String)) -> Result<DriverExportResult>,
{
    on_progress(BuildProgress {
        fraction: base_frac,
        stage: stage.into(),
        log_line: start_msg.into(),
    });
    let mut log_cb = |msg: String| {
        on_progress(BuildProgress {
            fraction: base_frac + 0.01,
            stage: stage.into(),
            log_line: msg,
        });
    };
    match export_fn(&mut log_cb) {
        Ok(res) => {
            for note in res.notes {
                on_progress(BuildProgress {
                    fraction: base_frac + 0.02,
                    stage: stage.into(),
                    log_line: note,
                });
            }
            for warn in res.warnings {
                on_progress(BuildProgress {
                    fraction: base_frac + 0.02,
                    stage: stage.into(),
                    log_line: format!("Warning: {warn}"),
                });
                warnings.push(warn);
            }
        }
        Err(e) => {
            if cancel.load(Ordering::Relaxed) {
                return Err(e);
            }
            warnings.push(format!("{skip_prefix} ({e})."));
        }
    }
    Ok(())
}

/// Phase 6: verifies required files exist on target and, if `verify_after_copy` is enabled,
/// performs an unbuffered SHA-256 read-back check bypassing Windows' file cache.
fn verify_media<F>(
    effective_config: &SetupConfig,
    media: &PreparedMedia,
    entries: &[VerifyEntry],
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(BuildProgress),
{
    let bootstick_dir = media.data_root.join("bootstick");
    on_progress(BuildProgress {
        fraction: 0.96,
        stage: "Verifying".into(),
        log_line: if effective_config.verify_after_copy {
            format!(
                "Verifying {} written files unbuffered (SHA-256 directly from storage)...",
                entries.len()
            )
        } else {
            "Verifying generated files...".into()
        },
    });

    if !media.boot_root.join("autounattend.xml").is_file()
        || !bootstick_dir.join("bootstick-config.json").is_file()
    {
        return Err(BootstickError::UsbOperationFailed(
            "Verification failed: required files are missing on the target drive.".into(),
        ));
    }

    if effective_config.verify_after_copy && !entries.is_empty() {
        let count = verify_entries(entries, cancel, |idx, total, label| {
            let frac = 0.96 + 0.03 * (idx as f32 / total.max(1) as f32);
            on_progress(BuildProgress {
                fraction: frac,
                stage: "Verifying (unbuffered SHA-256)".into(),
                log_line: format!("Verified ({}/{total}): {label}", idx + 1),
            });
        })?;
        on_progress(BuildProgress {
            fraction: 0.99,
            stage: "Verifying (unbuffered SHA-256)".into(),
            log_line: format!("All {count} key files verified cleanly (no corruption detected)."),
        });
    }

    Ok(())
}

/// Phase 7: generates the personalized reinstall guide (HTML + TXT) and copies it to Desktop
/// for real USB builds (Dry-Run never touches the real Desktop).
fn write_guide<F>(
    effective_config: &SetupConfig,
    catalogs: &CatalogBundle,
    media: &PreparedMedia,
    on_progress: &mut F,
) -> Result<(GeneratedGuide, PathBuf, Option<PathBuf>)>
where
    F: FnMut(BuildProgress),
{
    on_progress(BuildProgress {
        fraction: 0.95,
        stage: "Creating installation guide".into(),
        log_line: "Generating personalized Windows reinstall guide...".into(),
    });
    let bootstick_dir = media.data_root.join("bootstick");
    let guide = generate_guide(effective_config, catalogs);
    let html_guide_path = bootstick_dir.join("Reinstall_Guide.html");
    let txt_guide_path = bootstick_dir.join("Reinstall_Guide.txt");
    fs::write(&html_guide_path, &guide.html)?;
    fs::write(&txt_guide_path, &guide.plain_text)?;

    let desktop_guide_path = if media.is_dry_run {
        None
    } else {
        crate::system::desktop_dir().and_then(|desktop| {
            let p = desktop.join("Bootstick_Reinstall_Guide.html");
            fs::write(&p, &guide.html).is_ok().then_some(p)
        })
    };

    Ok((guide, html_guide_path, desktop_guide_path))
}

/// Orchestrates the complete USB bootstick (or Dry-Run) creation through 7 focused phases:
/// `resolve_config` -> `preflight` -> `prepare_media` -> `write_payload` -> `export_selected_drivers`
/// -> `write_guide` -> `verify_media`.
pub fn build_bootstick<F>(
    config: &SetupConfig,
    catalogs: &CatalogBundle,
    target: &BuildTarget,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<BuildSummary>
where
    F: FnMut(BuildProgress),
{
    // Only real USB builds mount ISOs and create partitions; a dry-run must not touch HKCU
    let _autoplay_guard =
        matches!(target, BuildTarget::UsbStick { .. }).then(AutoplaySuppressor::activate);

    check_cancelled(cancel)?;
    let effective_config = resolve_config(config);

    on_progress(BuildProgress {
        fraction: 0.03,
        stage: "Pre-flight checks (before erasing)".into(),
        log_line: "Validating configuration, custom installers, disk space & autounattend.xml...".into(),
    });
    let pre = preflight(&effective_config, target)?;
    let mut warnings = pre.warnings.clone();

    let media = prepare_media(&effective_config, target, cancel, &mut on_progress)?;
    check_cancelled(cancel)?;

    let mut all_verify_entries = media.verify_entries.clone();
    let payload_verify =
        write_payload(&effective_config, &pre, &media, cancel, &mut on_progress)?;
    all_verify_entries.extend(payload_verify);

    export_selected_drivers(&effective_config, &media, cancel, &mut on_progress, &mut warnings)?;

    let (guide, html_guide_path, desktop_guide_path) =
        write_guide(&effective_config, catalogs, &media, &mut on_progress)?;

    verify_media(
        &effective_config,
        &media,
        &all_verify_entries,
        cancel,
        &mut on_progress,
    )?;

    if let BuildTarget::UsbStick { drive, .. } = target {
        if effective_config.partition_strategy == PartitionStrategy::DualPartitionGpt {
            on_progress(BuildProgress {
                fraction: 0.99,
                stage: "Finishing up".into(),
                log_line: "Hiding boot partition (UEFI_BOOT) in File Explorer (remains fully bootable)...".into(),
            });
            hide_uefi_boot_drive_letter(drive.disk_number);
        }
    }

    let is_dry_run = media.is_dry_run;
    let boot_root = media.boot_root.clone();
    let data_root = media.data_root.clone();
    drop(media);

    on_progress(BuildProgress {
        fraction: 1.0,
        stage: "Done".into(),
        log_line: if is_dry_run {
            "Dry-Run completed successfully!".into()
        } else {
            "Bootable USB drive created successfully!".into()
        },
    });

    Ok(BuildSummary {
        is_dry_run,
        boot_root,
        data_root,
        guide,
        html_guide_path,
        desktop_guide_path,
        warnings,
    })
}

/// The generated autounattend.xml always launches `C:\ProgramData\Bootstick\bootstick-agent.exe`.
/// A real USB stick without the agent would install Windows but silently skip ALL automation,
/// so this must abort BEFORE the drive is formatted. Dry-runs only get a warning.
fn check_agent_presence(agent_found: bool, is_dry_run: bool) -> Result<Option<String>> {
    if agent_found {
        return Ok(None);
    }
    let msg = "bootstick-agent.exe was not found next to the application. Make sure both binaries are in the same folder.";
    if is_dry_run {
        Ok(Some(msg.into()))
    } else {
        Err(BootstickError::Validation(format!(
            "{msg} The USB drive was NOT formatted."
        )))
    }
}

fn write_edition_config(root: &Path, edition_id: &str) -> Result<()> {
    let sources_dir = root.join("sources");
    fs::create_dir_all(&sources_dir)?;
    let pid_path = sources_dir.join("PID.txt");
    if pid_path.is_file() {
        let _ = fs::remove_file(pid_path);
    }
    let content = format!(
        "[EditionID]\r\n{edition_id}\r\n[Channel]\r\nRetail\r\n[VL]\r\n0\r\n"
    );
    fs::write(sources_dir.join("ei.cfg"), content.as_bytes())?;
    Ok(())
}

pub fn locate_agent_binary() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("bootstick-agent.exe"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("bootstick-agent.exe"));
            }
        }
    }
    candidates.push(PathBuf::from("target/release/bootstick-agent.exe"));
    candidates.push(PathBuf::from("target/debug/bootstick-agent.exe"));

    candidates.into_iter().find(|p| p.is_file())
}

#[allow(clippy::too_many_arguments)]
fn copy_dir_with_progress<F>(
    src_root: &Path,
    dst_root: &Path,
    skip_relatives: &[PathBuf],
    start_frac: f32,
    end_frac: f32,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(BuildProgress),
{
    let mut files = Vec::new();
    let mut total_bytes = 0u64;
    collect_files(src_root, src_root, skip_relatives, &mut files, &mut total_bytes)?;

    let total_bytes = total_bytes.max(1);
    let mut copied_bytes = 0u64;
    // One buffer for all files instead of a fresh 1 MiB allocation per file
    let mut buf = vec![0u8; 1024 * 1024];

    for (src_file, rel_path) in files {
        check_cancelled(cancel)?;
        let dst_file = dst_root.join(&rel_path);
        if let Some(parent) = dst_file.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut reader = File::open(&src_file)?;
        let mut writer = File::create(&dst_file)?;
        loop {
            check_cancelled(cancel)?;
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
            copied_bytes += n as u64;
        }
        let frac = start_frac + (end_frac - start_frac) * (copied_bytes as f32 / total_bytes as f32);
        on_progress(BuildProgress {
            fraction: frac.min(end_frac),
            stage: "Copying ISO files".into(),
            log_line: format!("Copied: {}", rel_path.display()),
        });
    }

    Ok(())
}

fn copy_single_file_progress<F>(
    src: &Path,
    dst: &Path,
    start_frac: f32,
    end_frac: f32,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(BuildProgress),
{
    let _ = copy_single_file_progress_hashed(
        src,
        dst,
        "Copying Windows image",
        start_frac,
        end_frac,
        cancel,
        on_progress,
    )?;
    Ok(())
}

/// Copies a large file in 4 MiB chunks with live progress + cancellation while computing its
/// SHA-256 digest on the fly (zero extra disk reads needed for post-copy verification).
fn copy_single_file_progress_hashed<F>(
    src: &Path,
    dst: &Path,
    stage_label: &str,
    start_frac: f32,
    end_frac: f32,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<(u64, String)>
where
    F: FnMut(BuildProgress),
{
    let total = fs::metadata(src)?.len().max(1);
    let mut reader = File::open(src)?;
    let mut writer = File::create(dst)?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut hasher = Sha256::new();
    let mut copied = 0u64;
    let mut last_percent = 0u64;

    loop {
        check_cancelled(cancel)?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
        copied += n as u64;
        let percent = (copied * 100) / total;
        if percent >= last_percent + 5 || copied == total {
            last_percent = percent;
            let frac = start_frac + (end_frac - start_frac) * (copied as f32 / total as f32);
            on_progress(BuildProgress {
                fraction: frac.min(end_frac),
                stage: stage_label.to_string(),
                log_line: format!("{stage_label}: {percent}%"),
            });
        }
    }

    writer.flush()?;
    Ok((copied, format!("{:x}", hasher.finalize())))
}

fn collect_files(
    root: &Path,
    current: &Path,
    skip_relatives: &[PathBuf],
    out: &mut Vec<(PathBuf, PathBuf)>,
    total_bytes: &mut u64,
) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();

        let rel_str = rel.to_string_lossy();
        if skip_relatives
            .iter()
            .any(|skip| rel_str.eq_ignore_ascii_case(&skip.to_string_lossy()))
        {
            continue;
        }

        if path.is_dir() {
            collect_files(root, &path, skip_relatives, out, total_bytes)?;
        } else if path.is_file() {
            *total_bytes += entry.metadata()?.len();
            out.push((path, rel));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dual_partition_rejects_setup_files_larger_than_the_boot_partition() {
        assert!(check_dual_boot_partition_fits(1200 * MIB).is_ok());
        assert!(check_dual_boot_partition_fits(1472 * MIB).is_ok());
        assert!(matches!(
            check_dual_boot_partition_fits(1473 * MIB),
            Err(BootstickError::UsbSafetyViolation(_))
        ));
    }

    #[test]
    fn space_estimate_includes_exported_drivers() {
        use crate::model::hardware::RecommendedDriver;
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(
            &catalogs,
            crate::model::os::TargetOs::Windows11,
        );

        cfg.driver_export = DriverExportMode::None;
        assert_eq!(estimated_driver_bytes(&cfg), 0);
        assert_eq!(estimate_required_bytes(&cfg, 0).unwrap(), 512 * MIB);

        cfg.driver_export = DriverExportMode::AllThirdParty;
        assert_eq!(
            fallback_estimated_driver_bytes(&cfg.driver_export_plan()),
            3072 * MIB
        );

        let drv = |id: &str, category| RecommendedDriver {
            id: id.into(),
            component_label: id.into(),
            driver_name: id.into(),
            reason: String::new(),
            category,
            winget_id: None,
            catalog_software_id: None,
            default_selected: true,
        };
        let mut hw: crate::model::hardware::HardwareProfile =
            serde_json::from_str(&sample_hw_json()).unwrap();
        hw.recommended_drivers = vec![
            drv("gpu", DriverCategory::GpuDisplay),
            drv("net", DriverCategory::Network),
            drv("chip", DriverCategory::ChipsetAndAudio),
        ];
        cfg.hardware_profile = Some(hw);
        cfg.selected_driver_ids = ["gpu".into(), "net".into()].into_iter().collect();

        assert_eq!(
            fallback_estimated_driver_bytes(&cfg.driver_export_plan()),
            2048 * MIB + 256 * MIB
        );
    }

    #[test]
    fn resolve_config_deduplicates_installers_and_expands_companion_tools() {
        use crate::model::hardware::RecommendedDriver;
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(
            &catalogs,
            crate::model::os::TargetOs::Windows11,
        );
        cfg.custom_software.push(CustomSoftwareItem {
            id: "a".into(),
            name: "A".into(),
            source: CustomSoftwareSource::LocalInstaller {
                source_path: "a/setup.exe".into(),
                staged_filename: "setup.exe".into(),
            },
            silent_args: String::new(),
            interactive_fallback: true,
        });
        cfg.custom_software.push(CustomSoftwareItem {
            id: "b".into(),
            name: "B".into(),
            source: CustomSoftwareSource::LocalInstaller {
                source_path: "b/setup.exe".into(),
                staged_filename: "setup.exe".into(),
            },
            silent_args: String::new(),
            interactive_fallback: true,
        });
        let mut hw: crate::model::hardware::HardwareProfile =
            serde_json::from_str(&sample_hw_json()).unwrap();
        hw.recommended_drivers.push(RecommendedDriver {
            id: "drv_nvidia_app".into(),
            component_label: "GPU".into(),
            driver_name: "NVIDIA App".into(),
            reason: String::new(),
            category: DriverCategory::CompanionTool,
            winget_id: None,
            catalog_software_id: Some("nvidia-app".into()),
            default_selected: true,
        });
        cfg.hardware_profile = Some(hw);
        cfg.selected_driver_ids = ["drv_nvidia_app".into()].into_iter().collect();

        let resolved = resolve_config(&cfg);
        assert!(resolved.selected_software_ids.contains("nvidia-app"));
        let staged: Vec<&str> = resolved
            .custom_software
            .iter()
            .filter_map(|c| match &c.source {
                CustomSoftwareSource::LocalInstaller { staged_filename, .. } => {
                    Some(staged_filename.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(staged, vec!["setup.exe", "b_setup.exe"]);
    }

    #[test]
    fn dry_run_with_verify_after_copy_verifies_written_files_unbuffered() {
        let catalogs = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(
            &catalogs,
            crate::model::os::TargetOs::Windows11,
        );
        cfg.driver_export = DriverExportMode::None;
        cfg.verify_after_copy = true;

        let out_dir =
            std::env::temp_dir().join(format!("bootstick_verify_build_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out_dir);
        let cancel = AtomicBool::new(false);
        let mut logs = Vec::new();
        let summary = build_bootstick(
            &cfg,
            &catalogs,
            &BuildTarget::DryRunFolder {
                output_dir: out_dir.clone(),
                iso_path: None,
            },
            &cancel,
            |p| logs.push(p.log_line),
        )
        .expect("verified dry-run should succeed");
        assert!(summary.is_dry_run);
        assert!(logs.iter().any(|l| l.contains("verified cleanly")));

        let _ = fs::remove_dir_all(&out_dir);
    }

    fn sample_hw_json() -> String {
        serde_json::json!({
            "detected_at": "2026-12-09T12:00:00Z",
            "hostname": "PC",
            "current_os_name": "Windows",
            "cpu": { "name": "CPU", "manufacturer": "Vendor", "physical_cores": 4,
                     "logical_cores": 8, "architecture": "x86_64" },
            "gpus": [],
            "total_memory_gb": 16.0,
            "motherboard": { "manufacturer": "ASUSTeK", "product": "BOARD",
                             "bios_vendor": "AMI", "bios_version": "1" },
            "firmware": { "mode": "uefi", "secure_boot_enabled": true },
            "tpm": { "present": true, "version": "2.0", "note": null },
            "storage_devices": [],
            "storage_controllers": [],
            "network_adapters": [],
            "is_laptop": false,
            "win11_compatibility": { "is_compatible": true, "uefi_ok": true,
                "secure_boot_enabled": true, "tpm2_ok": true, "ram_ok": true, "warnings": [] },
            "recommendations": []
        })
        .to_string()
    }

    #[test]
    fn missing_agent_aborts_real_usb_build_but_only_warns_in_dry_run() {
        assert!(check_agent_presence(true, false).unwrap().is_none());
        assert!(check_agent_presence(true, true).unwrap().is_none());
        assert!(check_agent_presence(false, true).unwrap().is_some());
        assert!(matches!(
            check_agent_presence(false, false),
            Err(BootstickError::Validation(_))
        ));
    }

    #[test]
    fn collect_files_skips_all_swm_parts_case_insensitively() {
        let dir = std::env::temp_dir().join(format!("bootstick_collect_swm_{}", std::process::id()));
        let sources = dir.join("sources");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&sources).unwrap();
        fs::write(sources.join("boot.wim"), vec![0u8; 50]).unwrap();
        fs::write(sources.join("install.swm"), vec![0u8; 100]).unwrap();
        fs::write(sources.join("install2.swm"), vec![0u8; 200]).unwrap();

        let skip = vec![
            PathBuf::from("sources").join("INSTALL.SWM"),
            PathBuf::from("sources").join("install2.swm"),
        ];
        let mut files = Vec::new();
        let mut bytes = 0u64;
        collect_files(&dir, &dir, &skip, &mut files, &mut bytes).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(bytes, 50);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dism_staging_space_check_requires_wim_plus_ten_percent_and_reserve() {
        let wim_6gb = 6 * 1024 * MIB;
        let needed = required_dism_staging_bytes(wim_6gb);
        assert_eq!(needed, wim_6gb + wim_6gb / 10 + 512 * MIB);
        assert!(!should_use_local_dism_staging(wim_6gb, None));
        assert!(!should_use_local_dism_staging(wim_6gb, Some(needed - 1)));
        assert!(should_use_local_dism_staging(wim_6gb, Some(needed)));
    }

    #[test]
    fn temp_dir_guard_cleans_up_on_drop_and_swm_parts_sort_numerically() {
        let base = std::env::temp_dir().join(format!("bootstick_stage_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        {
            let _guard = TempDirGuard(base.clone());
            for name in ["install10.swm", "install2.swm", "install.swm", "other.txt"] {
                fs::write(base.join(name), b"part").unwrap();
            }
            let sorted = collect_sorted_swm_parts(&base).unwrap();
            let names: Vec<String> = sorted
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
                .collect();
            assert_eq!(names, vec!["install.swm", "install2.swm", "install10.swm"]);
        }

        // TempDirGuard must have removed the staging folder on drop
        assert!(!base.exists());
    }

    #[test]
    fn copy_single_file_progress_hashed_matches_sha256_and_honors_cancel() {
        let base = std::env::temp_dir().join(format!("bootstick_copyhash_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let src = base.join("src.swm");
        let dst = base.join("dst.swm");
        let payload = b"bootstick-swm-verification-payload-1234567890";
        fs::write(&src, payload).unwrap();

        let cancel = AtomicBool::new(false);
        let mut updates = Vec::new();
        let (copied, hash) = copy_single_file_progress_hashed(
            &src,
            &dst,
            "Copying install.swm",
            0.60,
            0.70,
            &cancel,
            &mut |p| updates.push(p),
        )
        .unwrap();
        assert_eq!(copied, payload.len() as u64);
        assert_eq!(hash, sha256_bytes(payload));
        assert_eq!(fs::read(&dst).unwrap(), payload);
        assert!(!updates.is_empty());

        let cancelled = AtomicBool::new(true);
        assert!(copy_single_file_progress_hashed(
            &src,
            &base.join("dst_cancel.swm"),
            "Copying",
            0.60,
            0.70,
            &cancelled,
            &mut |_| {},
        )
        .is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
