use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::catalog::CatalogBundle;
use crate::error::{BootstickError, Result};
use crate::guide::{generate_guide, GeneratedGuide};
use crate::hardware::{export_drivers, export_drivers_for_categories};
use crate::model::config::{generate_build_id, DriverExportMode, PartitionStrategy, SetupConfig};
use crate::model::hardware::DriverCategory;
use crate::model::software::{
    make_staged_filenames_unique, CustomSoftwareItem, CustomSoftwareSource,
};
use crate::system::hidden_command;
use crate::unattend::generate_autounattend_xml;
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::iso::{
    find_install_images, is_volume_guid_path, InstallImageKind, MountedIso, FAT32_MAX_FILE_SIZE,
};
use crate::usb::partition::{hide_uefi_boot_drive_letter, prepare_usb_partitions};
use crate::usb::safety::{validate_usb_target, MIN_USB_SIZE_BYTES};
use crate::usb::silent::AutoplaySuppressor;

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

fn check_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(BootstickError::UsbOperationFailed(
            "Operation cancelled by user.".into(),
        ))
    } else {
        Ok(())
    }
}

/// Computes required bytes for ISO + local custom installers + safety buffer (512 MiB).
pub fn estimate_required_bytes(config: &SetupConfig, iso_size_bytes: u64) -> Result<u64> {
    let mut total = iso_size_bytes;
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

const MIB: u64 = 1024 * 1024;

/// Conservative space estimate for exported drivers. The real size is only known after the
/// export (which happens after formatting), and GPU driver packages alone often take 1–2 GB.
fn estimated_driver_bytes(config: &SetupConfig) -> u64 {
    let per_category = |cat: DriverCategory| match cat {
        DriverCategory::GpuDisplay => 2048 * MIB,
        DriverCategory::ChipsetAndAudio => 512 * MIB,
        DriverCategory::Network | DriverCategory::Storage => 256 * MIB,
        DriverCategory::CompanionTool => 0,
    };

    match config.hardware_profile.as_ref() {
        // Per-component selection (always the case in the GUI)
        Some(hw) if !hw.recommended_drivers.is_empty() => {
            let mut cats: Vec<DriverCategory> = hw
                .recommended_drivers
                .iter()
                .filter(|d| config.selected_driver_ids.contains(&d.id))
                .map(|d| d.category)
                .collect();
            cats.sort_by_key(|c| *c as u8);
            cats.dedup();
            cats.into_iter().map(per_category).sum()
        }
        // Legacy mode-based export
        _ => match config.driver_export {
            DriverExportMode::None => 0,
            DriverExportMode::NetworkAndStorage => 512 * MIB,
            DriverExportMode::AllThirdParty => 3072 * MIB,
        },
    }
}

/// FAT32 boot partition size created for Dual-Partition GPT (see `partition.rs`).
const DUAL_BOOT_PARTITION_BYTES: u64 = 1536 * MIB;
/// Headroom on the boot partition for FAT32 overhead, autounattend.xml and ei.cfg.
const DUAL_BOOT_PARTITION_RESERVE: u64 = 64 * MIB;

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

/// Orchestrates the complete USB bootstick (or Dry-Run) creation with:
/// - Full pre-format validation (XML, local installers, exact capacity check) BEFORE touching the stick
/// - Live cancellation via `cancel` flag
/// - Clean driver split: boot-critical (Network/Storage) in `$WinPEDriver$`, GPU/Chipset/Audio in
///   `\bootstick\drivers\` (installed during `specialize` instead of WinPE!)
/// - Unique `build_id` marker so setup/agent always match THIS exact USB stick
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
    let mut warnings = Vec::new();
    // Only real USB builds mount ISOs and create partitions; a dry-run must not touch HKCU
    let _autoplay_guard =
        matches!(target, BuildTarget::UsbStick { .. }).then(AutoplaySuppressor::activate);

    check_cancelled(cancel)?;

    // Build effective config with fresh unique build_id and companion driver tools (e.g. NVIDIA App)
    let mut effective_config = config.clone();
    effective_config.build_id = generate_build_id();
    // Safe, unique installer names (also repairs older profiles with duplicate "setup.exe")
    make_staged_filenames_unique(&mut effective_config.custom_software);

    if let Some(ref hw) = effective_config.hardware_profile {
        for drv in &hw.recommended_drivers {
            if !effective_config.selected_driver_ids.contains(&drv.id) {
                continue;
            }
            if drv.category == DriverCategory::CompanionTool {
                if let Some(ref cat_id) = drv.catalog_software_id {
                    if !effective_config.selected_software_ids.contains(cat_id) {
                        effective_config.selected_software_ids.push(cat_id.clone());
                    }
                } else if let Some(ref winget_id) = drv.winget_id {
                    if !effective_config.custom_software.iter().any(|c| c.id == drv.id) {
                        effective_config.custom_software.push(CustomSoftwareItem {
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

    on_progress(BuildProgress {
        fraction: 0.03,
        stage: "Pre-flight checks (before erasing)".into(),
        log_line: "Validating configuration, custom installers, disk space & autounattend.xml...".into(),
    });

    // ALL pre-checks run BEFORE any destructive disk operation!
    let autounattend_xml = generate_autounattend_xml(&effective_config)?;
    let agent_binary = locate_agent_binary();
    let is_dry_run_target = matches!(target, BuildTarget::DryRunFolder { .. });
    if let Some(warning) = check_agent_presence(agent_binary.is_some(), is_dry_run_target)? {
        warnings.push(warning);
    }

    let (boot_root, data_root, is_dry_run) = match target {
        BuildTarget::DryRunFolder { output_dir, .. } => {
            let _ = estimate_required_bytes(&effective_config, 0)?;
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
            (boot.clone(), boot, true)
        }
        BuildTarget::UsbStick { drive, iso_path } => {
            validate_usb_target(drive, MIN_USB_SIZE_BYTES)?;

            let iso_size = fs::metadata(iso_path)
                .map_err(|e| BootstickError::IsoInvalid(format!("Cannot read ISO file: {e}")))?
                .len();
            let required_bytes = estimate_required_bytes(&effective_config, iso_size)?;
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

            check_cancelled(cancel)?;
            on_progress(BuildProgress {
                fraction: 0.08,
                stage: "Mounting Windows ISO silently".into(),
                log_line: format!("Mounting Windows ISO '{}' in the background...", iso_path.display()),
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

            match effective_config.partition_strategy {
                PartitionStrategy::DualPartitionGpt => {
                    copy_dir_with_progress(
                        &iso_root,
                        &parts.boot_root,
                        &install_rel_paths,
                        0.20,
                        0.40,
                        cancel,
                        &mut on_progress,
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
                            &mut on_progress,
                        )?;
                    }
                }
                PartitionStrategy::SingleFat32Split => {
                    // Already-split install*.swm files are copied as-is without running DISM again.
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
                        &mut on_progress,
                    )?;

                    check_cancelled(cancel)?;
                    if needs_split {
                        on_progress(BuildProgress {
                            fraction: 0.58,
                            stage: "Splitting install.wim (DISM — takes a few minutes)".into(),
                            log_line: "Splitting install.wim (> 4 GB) via DISM /Split-Image for FAT32 compatibility...".into(),
                        });
                        let swm_dest = parts.boot_root.join("sources").join("install.swm");
                        if is_volume_guid_path(&swm_dest) {
                            // dism.exe cannot write to \\?\Volume{GUID}\ paths
                            return Err(BootstickError::UsbOperationFailed(
                                "The new USB partition did not receive a drive letter, so DISM cannot split install.wim onto it. Free up a drive letter (e.g. unplug other drives) and try again, or choose 'Dual-Partition GPT (Experimental)' under Advanced Options.".into(),
                            ));
                        }
                        let out = hidden_command("dism.exe")
                            .args([
                                "/Split-Image",
                                &format!("/ImageFile:{}", install_images.primary_path.display()),
                                &format!("/SWMFile:{}", swm_dest.display()),
                                "/FileSize:3800",
                            ])
                            .output()?;
                        if !out.status.success() {
                            let details = format!(
                                "{}\n{}",
                                String::from_utf8_lossy(&out.stdout),
                                String::from_utf8_lossy(&out.stderr)
                            );
                            return Err(BootstickError::ExternalCommandFailed {
                                command: "dism /Split-Image".into(),
                                code: out.status.code(),
                                details: details.trim().to_string(),
                            });
                        }
                    }
                }
            }

            (parts.boot_root, parts.data_root, false)
        }
    };

    check_cancelled(cancel)?;

    // Write autounattend.xml (UTF-8 without BOM)
    on_progress(BuildProgress {
        fraction: 0.78,
        stage: "Writing autounattend.xml".into(),
        log_line: "Writing Windows answer file (autounattend.xml)...".into(),
    });
    fs::write(boot_root.join("autounattend.xml"), autounattend_xml.as_bytes())?;
    if data_root != boot_root {
        fs::write(data_root.join("autounattend.xml"), autounattend_xml.as_bytes())?;
    }

    // Write sources\ei.cfg (and remove any stale sources\PID.txt) when an explicit edition was chosen.
    // Prevents OEM BIOS product keys from overriding the user's selected Windows edition.
    if let Some(ref edition_id) = effective_config.windows.edition_id {
        let trimmed = edition_id.trim();
        if !trimmed.is_empty() {
            write_edition_config(&boot_root, trimmed)?;
            if data_root != boot_root {
                write_edition_config(&data_root, trimmed)?;
            }
            on_progress(BuildProgress {
                fraction: 0.79,
                stage: "Writing edition config".into(),
                log_line: format!("Written sources\\ei.cfg for edition '{trimmed}'."),
            });
        }
    }

    // Populate \bootstick\ directory + unique build_id marker
    let bootstick_dir = data_root.join("bootstick");
    fs::create_dir_all(&bootstick_dir)?;
    fs::write(
        bootstick_dir.join(format!("build-{}.marker", effective_config.build_id)),
        effective_config.build_id.as_bytes(),
    )?;

    on_progress(BuildProgress {
        fraction: 0.82,
        stage: "Copying configuration & agent".into(),
        log_line: "Saving bootstick-config.json (password redacted) and post-install agent...".into(),
    });
    effective_config.save_redacted_to_file(&bootstick_dir.join("bootstick-config.json"))?;

    if let Some(ref hw) = effective_config.hardware_profile {
        let hw_json = serde_json::to_string_pretty(hw)?;
        fs::write(bootstick_dir.join("hardware-profile.json"), hw_json)?;
    }

    if let Some(ref agent_src) = agent_binary {
        fs::copy(agent_src, bootstick_dir.join("bootstick-agent.exe"))?;
    }

    // Stage custom local installers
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
                fs::copy(source_path, installers_dir.join(staged_filename))?;
            }
        }
    }

    // Stage optional offline AppInstaller bundle
    if let Some(ref offline_src) = effective_config.offline_appinstaller_path {
        let src = Path::new(offline_src);
        if src.is_file() {
            let offline_dir = bootstick_dir.join("offline");
            fs::create_dir_all(&offline_dir)?;
            if let Some(fname) = src.file_name() {
                fs::copy(src, offline_dir.join(fname))?;
            }
        }
    }

    // Clean Driver Split:
    // 1. Boot-critical drivers (Network + Storage) -> `$WinPEDriver$` (loaded in WinPE!)
    // 2. Non-boot drivers (GPU Display + Chipset/Audio) -> `\bootstick\drivers\` (installed later in `specialize`!)
    let selected_categories: Vec<DriverCategory> = effective_config
        .hardware_profile
        .as_ref()
        .map(|hw| {
            hw.recommended_drivers
                .iter()
                .filter(|d| {
                    effective_config.selected_driver_ids.contains(&d.id)
                        && d.category != DriverCategory::CompanionTool
                })
                .map(|d| d.category)
                .collect()
        })
        .unwrap_or_default();

    let has_per_component_selection = effective_config
        .hardware_profile
        .as_ref()
        .map(|hw| !hw.recommended_drivers.is_empty())
        .unwrap_or(false);

    if has_per_component_selection {
        let winpe_cats: Vec<DriverCategory> = selected_categories
            .iter()
            .copied()
            .filter(|c| matches!(c, DriverCategory::Network | DriverCategory::Storage))
            .collect();
        let post_cats: Vec<DriverCategory> = selected_categories
            .iter()
            .copied()
            .filter(|c| matches!(c, DriverCategory::GpuDisplay | DriverCategory::ChipsetAndAudio))
            .collect();

        if !winpe_cats.is_empty() {
            check_cancelled(cancel)?;
            on_progress(BuildProgress {
                fraction: 0.88,
                stage: "Backing up boot drivers ($WinPEDriver$)".into(),
                log_line: "Backing up Network & Storage drivers for Windows Setup ($WinPEDriver$)...".into(),
            });
            match export_drivers_for_categories(&winpe_cats, &data_root.join("$WinPEDriver$"), |msg| {
                on_progress(BuildProgress {
                    fraction: 0.89,
                    stage: "Backing up boot drivers ($WinPEDriver$)".into(),
                    log_line: msg,
                });
            }) {
                Ok(res) => {
                    for note in res.notes {
                        on_progress(BuildProgress {
                            fraction: 0.90,
                            stage: "Backing up boot drivers ($WinPEDriver$)".into(),
                            log_line: note,
                        });
                    }
                }
                Err(e) => warnings.push(format!("Boot driver export skipped ({e}).")),
            }
        }

        if !post_cats.is_empty() {
            check_cancelled(cancel)?;
            on_progress(BuildProgress {
                fraction: 0.91,
                stage: "Backing up device drivers (specialize)".into(),
                log_line: "Backing up Graphics, Motherboard & Audio drivers into \\bootstick\\drivers\\...".into(),
            });
            match export_drivers_for_categories(&post_cats, &bootstick_dir.join("drivers"), |msg| {
                on_progress(BuildProgress {
                    fraction: 0.92,
                    stage: "Backing up device drivers (specialize)".into(),
                    log_line: msg,
                });
            }) {
                Ok(res) => {
                    for note in res.notes {
                        on_progress(BuildProgress {
                            fraction: 0.93,
                            stage: "Backing up device drivers (specialize)".into(),
                            log_line: note,
                        });
                    }
                }
                Err(e) => warnings.push(format!("Device driver export skipped ({e}).")),
            }
        }
    } else if effective_config.driver_export != DriverExportMode::None {
        check_cancelled(cancel)?;
        let driver_dest = if effective_config.driver_export == DriverExportMode::AllThirdParty {
            bootstick_dir.join("drivers")
        } else {
            data_root.join("$WinPEDriver$")
        };
        match export_drivers(effective_config.driver_export, &driver_dest, |msg| {
            on_progress(BuildProgress {
                fraction: 0.90,
                stage: "Exporting drivers".into(),
                log_line: msg,
            });
        }) {
            Ok(res) => {
                for note in res.notes {
                    on_progress(BuildProgress {
                        fraction: 0.92,
                        stage: "Exporting drivers".into(),
                        log_line: note,
                    });
                }
            }
            Err(e) => warnings.push(format!("Driver export skipped ({e}).")),
        }

        // "All third-party" lands in \bootstick\drivers\ (installed in specialize). Windows Setup
        // itself only loads $WinPEDriver$, so boot-critical drivers (VMD/RAID storage, network)
        // must ALSO go there — otherwise Setup cannot see the target SSD.
        if effective_config.driver_export == DriverExportMode::AllThirdParty {
            check_cancelled(cancel)?;
            match export_drivers_for_categories(
                &[DriverCategory::Network, DriverCategory::Storage],
                &data_root.join("$WinPEDriver$"),
                |msg| {
                    on_progress(BuildProgress {
                        fraction: 0.93,
                        stage: "Backing up boot drivers ($WinPEDriver$)".into(),
                        log_line: msg,
                    });
                },
            ) {
                Ok(res) => {
                    for note in res.notes {
                        on_progress(BuildProgress {
                            fraction: 0.94,
                            stage: "Backing up boot drivers ($WinPEDriver$)".into(),
                            log_line: note,
                        });
                    }
                }
                Err(e) => warnings.push(format!("Boot driver export skipped ({e}).")),
            }
        }
    }

    // Generate personalized installation guide (HTML + TXT)
    on_progress(BuildProgress {
        fraction: 0.95,
        stage: "Creating installation guide".into(),
        log_line: "Generating personalized Windows reinstall guide...".into(),
    });
    let guide = generate_guide(&effective_config, catalogs);
    let html_guide_path = bootstick_dir.join("Reinstall_Guide.html");
    let txt_guide_path = bootstick_dir.join("Reinstall_Guide.txt");
    fs::write(&html_guide_path, &guide.html)?;
    fs::write(&txt_guide_path, &guide.plain_text)?;

    // A dry-run (incl. tests) must not touch the real Desktop
    let desktop_guide_path = if is_dry_run {
        None
    } else {
        crate::system::desktop_dir().and_then(|desktop| {
            let p = desktop.join("Bootstick_Reinstall_Guide.html");
            fs::write(&p, &guide.html).is_ok().then_some(p)
        })
    };

    // Final verification
    on_progress(BuildProgress {
        fraction: 0.98,
        stage: "Verifying".into(),
        log_line: "Verifying generated files...".into(),
    });
    if !boot_root.join("autounattend.xml").is_file()
        || !bootstick_dir.join("bootstick-config.json").is_file()
    {
        return Err(BootstickError::UsbOperationFailed(
            "Verification failed: required files are missing on the target drive.".into(),
        ));
    }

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
    let total = fs::metadata(src)?.len().max(1);
    let mut reader = File::open(src)?;
    let mut writer = File::create(dst)?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    let mut copied = 0u64;
    let mut last_percent = 0u64;

    loop {
        check_cancelled(cancel)?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        copied += n as u64;
        let percent = (copied * 100) / total;
        if percent >= last_percent + 5 || copied == total {
            last_percent = percent;
            let frac = start_frac + (end_frac - start_frac) * (copied as f32 / total as f32);
            on_progress(BuildProgress {
                fraction: frac.min(end_frac),
                stage: "Copying Windows image".into(),
                log_line: format!("Copying Windows image: {percent}%"),
            });
        }
    }

    writer.flush()?;
    Ok(())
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

        // Legacy mode-based export (no hardware profile)
        cfg.driver_export = DriverExportMode::None;
        assert_eq!(estimated_driver_bytes(&cfg), 0);
        cfg.driver_export = DriverExportMode::AllThirdParty;
        assert_eq!(estimated_driver_bytes(&cfg), 3072 * MIB);

        // Per-component selection: only selected categories count, each once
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
        cfg.selected_driver_ids = vec!["gpu".into(), "net".into()];
        assert_eq!(estimated_driver_bytes(&cfg), 2048 * MIB + 256 * MIB);

        let base = estimate_required_bytes(&cfg, 0).unwrap();
        assert_eq!(base, 2048 * MIB + 256 * MIB + 512 * MIB);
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
}
