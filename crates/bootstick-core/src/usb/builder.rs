//! End-to-end bootable Windows 11 USB stick (and safe Dry-Run folder) builder.
//!
//! Orchestrates configuration resolution, pre-format safety and capacity validation, ISO mounting
//! and file transfer, local SSD or direct-USB `DISM /Split-Image` for `>4 GiB` `install.wim`
//! files, `autounattend.xml` / `sources\ei.cfg` / agent / custom-installer staging, driver
//! export, personalized guide generation, volume flushing, and unbuffered SHA-256 verification.

use std::cell::Cell;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use sha2::{Digest, Sha256};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, GetDiskFreeSpaceExW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};

use crate::catalog::CatalogBundle;
use crate::error::{BootstickError, Result};
use crate::guide::{generate_guide, GeneratedGuide};
use crate::hardware::{
    export_drivers, export_drivers_for_categories, measure_driver_export_bytes, DriverExportResult,
};
use crate::model::config::{
    generate_build_id, DriverExportMode, DriverExportPlan, SetupConfig, TargetScope,
};
use crate::model::hardware::DriverCategory;
use crate::model::software::{
    make_staged_filenames_unique, CustomSoftwareItem, CustomSoftwareSource,
};
use crate::system::{
    hidden_command, is_process_alive, run_with_timeout, to_wide_z, wifi, KeepAwake, OwnedHandle,
    TempGuard,
};
use crate::unattend::{generate_autounattend_xml, STAGE_SPECIALIZE_CMD};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::eta::TransferProgress;
use crate::usb::iso::{
    collect_swm_parts, find_install_images, is_volume_guid_path, read_iso_wim_info,
    InstallImageKind, MountedIso, FAT32_MAX_FILE_SIZE,
};
use crate::usb::partition::prepare_usb_partitions;
use crate::usb::safety::{ensure_not_on_target, validate_usb_target, MIN_USB_SIZE_BYTES};
use crate::usb::silent::AutoplaySuppressor;
use crate::usb::timeline::{BuildWork, Timeline};
use crate::usb::verify::{sha256_bytes, verify_entries, VerifyEntry};
use crate::usb::wim::DetectedIsoOs;
use crate::usb::{check_cancelled, to_gib, MIB};

/// Prefix used for temporary local SSD staging directories during `DISM /Split-Image`.
const DISM_PREFIX: &str = "bootstick_dism_";
const CANCEL_MSG: &str = "Operation cancelled by user.";
/// Files the firmware and boot manager need to start Windows Setup from the stick. Always part of
/// the optional verification, because a damaged copy means the stick does not boot.
const BOOT_FILES: [&str; 4] = [
    r"efi\boot\bootx64.efi",
    r"efi\microsoft\boot\bcd",
    r"boot\boot.sdi",
    r"sources\boot.wim",
];

fn check_cancel(c: &AtomicBool) -> Result<()> {
    check_cancelled(c, CANCEL_MSG)
}
fn usb_err(m: impl Into<String>) -> BootstickError {
    BootstickError::UsbOperationFailed(m.into())
}
fn iso_err(m: impl Into<String>) -> BootstickError {
    BootstickError::IsoInvalid(m.into())
}
fn val_err(m: impl Into<String>) -> BootstickError {
    BootstickError::Validation(m.into())
}
fn step(f: f32, s: impl Into<String>, l: impl Into<String>) -> BuildProgress {
    BuildProgress::step(f, s, l)
}
fn xfer(f: f32, s: impl Into<String>, l: impl Into<String>, d: u64, t: u64) -> BuildProgress {
    BuildProgress::xfer(f, s, l, d, t)
}

/// Removes leftover `bootstick_dism_*` staging folders in `%TEMP%` from earlier crashed or
/// forcefully terminated builds, while leaving folders owned by any still-running instance untouched.
pub fn cleanup_stale_dism_staging_dirs() {
    cleanup_stale_dism_staging_dirs_in(&std::env::temp_dir());
}

fn cleanup_stale_dism_staging_dirs_in(base: &Path) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    for p in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        if let Some(rest) = p
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|n| n.strip_prefix(DISM_PREFIX))
        {
            if !rest
                .split('_')
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(is_process_alive)
            {
                let _ = fs::remove_dir_all(&p);
            }
        }
    }
}

/// Returns the minimum free bytes required in `%TEMP%` to split `install.wim` locally on SSD:
/// `wim_size + 10% + 512 MiB` reserve.
fn required_dism_staging_bytes(wim_size: u64) -> u64 {
    wim_size
        .saturating_add(wim_size / 10)
        .saturating_add(512 * MIB)
}

/// Decides whether `%TEMP%` has enough free space (`wim_size + 10% + 512 MiB`) to stage
/// `DISM /Split-Image` locally before streaming the `.swm` parts to USB.
fn should_stage_dism_locally(free: Option<u64>, wim_size: u64) -> bool {
    free.is_some_and(|f| f >= required_dism_staging_bytes(wim_size))
}

fn available_free_bytes(dir: &Path) -> Option<u64> {
    let (w, mut free) = (to_wide_z(dir), 0u64);
    // SAFETY: `w` is a NUL-terminated UTF-16 directory path alive for the duration of the call,
    // and `free` is a valid stack-local out-pointer for `GetDiskFreeSpaceExW`.
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), Some(&mut free), None, None)
            .ok()
            .map(|()| free)
    }
}

/// Flushes Windows filesystem write buffers for the target USB volume (`\\.\X:`) before
/// unbuffered read-back verification so cached writes are committed to flash media.
fn flush_usb_volume(root: &Path) {
    let s = root.to_string_lossy();
    let Some(ch) = s
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic() && s[1..].starts_with(':'))
    else {
        return;
    };
    let w = to_wide_z(format!(r"\\.\{ch}:"));
    // SAFETY: `w` is a NUL-terminated UTF-16 volume device path (`\\.\X:`) alive across the call;
    // optional security attributes and template handle are `None`. Valid handles are owned by `OwnedHandle`.
    let open_res = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    if let Ok(h) = open_res {
        if h != INVALID_HANDLE_VALUE {
            let g = OwnedHandle(h);
            // SAFETY: `g.0` is a valid open volume handle with `GENERIC_WRITE` owned by `g`.
            unsafe {
                let _ = FlushFileBuffers(g.0);
            }
        }
    }
}

/// Runs `dism.exe /Split-Image` with a 30-minute upper timeout and cooperative cancellation.
fn run_dism_split(src: &Path, swm: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut cmd = hidden_command("dism.exe");
    cmd.args([
        "/Split-Image",
        &format!("/ImageFile:{}", src.display()),
        &format!("/SWMFile:{}", swm.display()),
        "/FileSize:3800",
    ]);
    let out = run_with_timeout(cmd, Duration::from_secs(30 * 60), Some(cancel));
    if out.cancelled {
        return Err(usb_err(
            "Operation cancelled by user during DISM /Split-Image.",
        ));
    }
    if out.timed_out || !out.success() {
        return Err(BootstickError::ExternalCommandFailed {
            command: "dism /Split-Image".into(),
            code: (!out.timed_out).then_some(out.exit_code).flatten(),
            details: if out.timed_out {
                "Timed out after 30 minutes.".into()
            } else {
                out.combined_output()
            },
        });
    }
    Ok(())
}

/// Progress update emitted by [`build_bootstick`] for UI progress bars, log views, and ETA estimation.
#[derive(Debug, Clone)]
pub struct BuildProgress {
    /// Progress of the whole build, proportional to the expected time (see [`Timeline`]).
    pub fraction: f32,
    pub stage: String,
    pub log_line: String,
    /// Optional byte-level progress for streaming phases (ISO copy, `.swm` copy, SHA-256 verify)
    /// used by the UI to compute the average `MB/s` of this step.
    pub transfer: Option<TransferProgress>,
}

impl BuildProgress {
    fn step(fraction: f32, stage: impl Into<String>, log_line: impl Into<String>) -> Self {
        Self {
            fraction,
            stage: stage.into(),
            log_line: log_line.into(),
            transfer: None,
        }
    }
    fn xfer(
        fraction: f32,
        stage: impl Into<String>,
        log_line: impl Into<String>,
        bytes_done: u64,
        bytes_total: u64,
    ) -> Self {
        Self {
            fraction,
            stage: stage.into(),
            log_line: log_line.into(),
            transfer: Some(TransferProgress {
                bytes_done,
                bytes_total,
            }),
        }
    }
}

/// Destination for [`build_bootstick`]: either a real removable USB stick or a non-destructive
/// local simulation folder.
#[derive(Debug, Clone)]
pub enum BuildTarget {
    /// Destructive creation of a real bootable USB stick.
    UsbStick {
        drive: UsbDriveInfo,
        iso_path: PathBuf,
    },
    /// Safe simulation: generates all XML, JSON, agent, custom installers, and guide into a
    /// local folder without formatting any drive.
    DryRunFolder { output_dir: PathBuf },
}

/// Final artifacts and non-fatal warnings produced by a completed [`build_bootstick`] run.
#[derive(Debug, Clone)]
pub struct BuildSummary {
    pub is_dry_run: bool,
    pub root: PathBuf,
    pub guide: GeneratedGuide,
    pub html_guide_path: PathBuf,
    pub desktop_guide_path: Option<PathBuf>,
    pub warnings: Vec<String>,
}

/// Streams `src` to `dst` using the caller-provided buffer with cooperative cancellation and
/// optional on-the-fly SHA-256 hashing (avoiding a second disk read during verification).
fn stream_copy_file<F: FnMut(u64)>(
    src: &Path,
    dst: &Path,
    buf: &mut [u8],
    want_hash: bool,
    cancel: Option<&AtomicBool>,
    mut on_chunk: F,
) -> Result<(u64, Option<String>)> {
    let (mut r, mut w, mut hasher, mut total) = (
        File::open(src)?,
        File::create(dst)?,
        want_hash.then(Sha256::new),
        0u64,
    );
    loop {
        if let Some(c) = cancel {
            check_cancel(c)?;
        }
        let n = r.read(buf)?;
        if n == 0 {
            break;
        }
        if let Some(h) = hasher.as_mut() {
            h.update(&buf[..n]);
        }
        w.write_all(&buf[..n])?;
        total += n as u64;
        on_chunk(n as u64);
    }
    Ok((total, hasher.map(|h| format!("{:x}", h.finalize()))))
}

/// Validates that every configured local installer exists (and fits within the 4 GiB FAT32 limit
/// when `enforce_fat32` is `true`) and returns their combined size in bytes.
fn local_custom_installers_bytes(cfg: &SetupConfig, enforce_fat32: bool) -> Result<u64> {
    let mut total = 0u64;
    for c in &cfg.custom_software {
        if let CustomSoftwareSource::LocalInstaller { source_path, .. } = &c.source {
            if !source_path.is_file() {
                return Err(val_err(format!(
                    "Custom installer '{}' does not exist: {}",
                    c.name,
                    source_path.display()
                )));
            }
            let len = fs::metadata(source_path)?.len();
            if enforce_fat32 && len > FAT32_MAX_FILE_SIZE {
                return Err(val_err(format!("Custom installer '{}' ({:.2} GB) exceeds the 4 GB FAT32 file limit. The USB drive was NOT formatted.", c.name, to_gib(len))));
            }
            total = total.saturating_add(len);
        }
    }
    Ok(total)
}

/// Refuses to erase a drive that still holds the ISO or a custom installer: installers are only
/// copied after formatting, so the user's file would be lost and the build would fail.
fn ensure_sources_survive_format(
    cfg: &SetupConfig,
    drive: &UsbDriveInfo,
    iso_path: &Path,
) -> Result<()> {
    ensure_not_on_target(drive, iso_path, "The Windows ISO")?;
    for c in &cfg.custom_software {
        if let CustomSoftwareSource::LocalInstaller { source_path, .. } = &c.source {
            ensure_not_on_target(
                drive,
                source_path,
                &format!("Custom installer '{}'", c.name),
            )?;
        }
    }
    Ok(())
}

/// Files of the ISO to hash while copying: the boot files, plus the install image unless it is
/// split separately. Empty when the user did not ask for verification.
fn iso_files_to_hash(verify: bool, needs_split: bool, install_images: &[PathBuf]) -> Vec<PathBuf> {
    if !verify {
        return Vec::new();
    }
    let mut out: Vec<PathBuf> = BOOT_FILES.iter().map(PathBuf::from).collect();
    if !needs_split {
        out.extend_from_slice(install_images);
    }
    out
}

/// Computes required bytes for ISO + local custom installers + exported drivers + 512 MiB
/// safety margin for agent, FAT32 cluster overhead, and guide.
fn estimate_required_bytes(cfg: &SetupConfig, iso_size: u64, driver_bytes: u64) -> Result<u64> {
    Ok(iso_size
        .saturating_add(local_custom_installers_bytes(cfg, false)?)
        .saturating_add(driver_bytes)
        .saturating_add(512 * MIB))
}

/// Estimates exported driver bytes by measuring the actual `DriverStore\FileRepository` packages
/// selected on this PC, falling back to conservative per-category estimates if measurement fails.
fn estimated_driver_bytes(cfg: &SetupConfig) -> u64 {
    let plan = cfg.driver_export_plan();
    if plan.is_empty() {
        0
    } else {
        measure_driver_export_bytes(&plan).unwrap_or_else(|| fallback_estimated_driver_bytes(&plan))
    }
}

fn fallback_estimated_driver_bytes(plan: &DriverExportPlan) -> u64 {
    if plan.legacy_all_third_party {
        return 3072 * MIB;
    }
    plan.winpe_boot
        .iter()
        .chain(&plan.post_specialize)
        .map(|c| match c {
            DriverCategory::GpuDisplay => 2048 * MIB,
            DriverCategory::ChipsetAndAudio => 512 * MIB,
            DriverCategory::Network | DriverCategory::Storage => 256 * MIB,
            DriverCategory::CompanionTool => 0,
        })
        .sum()
}

/// Phase 1 (pure): creates the effective build config with a fresh unique `build_id`, safe unique
/// staged installer filenames, and expanded driver companion tools (e.g. NVIDIA App).
/// When `target_scope == TargetScope::AnotherPc`, all creator-PC-specific hardware, driver, and
/// disk-plan data is stripped so the resulting stick is cleanly generic.
pub fn resolve_config(cfg: &SetupConfig) -> SetupConfig {
    let mut eff = cfg.clone();
    eff.build_id = generate_build_id();
    // Safe, unique installer names (also repairs older profiles with duplicate "setup.exe").
    make_staged_filenames_unique(&mut eff.custom_software);
    if eff.target_scope == TargetScope::AnotherPc {
        eff.hardware_profile = None;
        eff.disk_install_plan.clear();
        eff.selected_driver_ids.clear();
        eff.driver_export = DriverExportMode::None;
        return eff;
    }
    if let Some(ref hw) = eff.hardware_profile {
        for d in hw.recommended_drivers.iter().filter(|d| {
            d.category == DriverCategory::CompanionTool && eff.selected_driver_ids.contains(&d.id)
        }) {
            if let Some(ref id) = d.catalog_software_id {
                eff.selected_software_ids.insert(id.clone());
            } else if let Some(ref wid) = d.winget_id {
                if !eff.custom_software.iter().any(|c| c.id == d.id) {
                    eff.custom_software.push(CustomSoftwareItem {
                        id: d.id.clone(),
                        name: d.driver_name.clone(),
                        source: CustomSoftwareSource::WingetId {
                            package_id: wid.clone(),
                        },
                        silent_args: String::new(),
                        interactive_fallback: false,
                    });
                }
            }
        }
    }
    eff
}

/// Orchestrates the complete USB bootstick (or Dry-Run) creation end to end:
/// `resolve_config` -> pre-flight checks -> `prepare_media` -> `write_payload` ->
/// `export_selected_drivers` -> guide generation -> volume flush -> `verify_media`.
pub fn build_bootstick<F: FnMut(BuildProgress)>(
    cfg: &SetupConfig,
    catalogs: &CatalogBundle,
    target: &BuildTarget,
    cancel: &AtomicBool,
    mut report: F,
) -> Result<BuildSummary> {
    // Only real USB builds mount ISOs and create partitions; a dry-run must not touch HKCU.
    let is_usb = matches!(target, BuildTarget::UsbStick { .. });
    // The steps below report progress on a fixed scale; the timeline weights it by the real work
    // as soon as the sizes are known.
    let timeline = Cell::new(if is_usb {
        Timeline::new(&BuildWork::default())
    } else {
        Timeline::unchanged()
    });
    let mut on_progress = |mut p: BuildProgress| {
        p.fraction = timeline.get().overall(p.fraction);
        report(p);
    };
    let mut driver_bytes = 0;
    let _autoplay = is_usb.then(AutoplaySuppressor::activate);
    // A build takes 5-15+ minutes; sleep would interrupt the copy and can corrupt the stick.
    let _awake = is_usb.then(KeepAwake::activate);
    check_cancel(cancel)?;
    let eff = resolve_config(cfg);

    on_progress(step(
        0.03,
        "Checking everything first",
        "Validating configuration, custom installers, disk space & autounattend.xml...",
    ));
    let xml = generate_autounattend_xml(&eff)?;
    let agent = locate_agent_binary();
    let is_dry_run = matches!(target, BuildTarget::DryRunFolder { .. });
    let mut warnings: Vec<String> = check_agent_presence(agent.is_some(), is_dry_run)?
        .into_iter()
        .collect();

    match target {
        BuildTarget::DryRunFolder { .. } => {
            // Only validate custom installer paths in Dry-Run (no need to scan DriverStore).
            local_custom_installers_bytes(&eff, false)?;
        }
        BuildTarget::UsbStick { drive, iso_path } => {
            validate_usb_target(drive, MIN_USB_SIZE_BYTES)?;
            local_custom_installers_bytes(&eff, true)?;
            ensure_sources_survive_format(&eff, drive, iso_path)?;
            let iso_sz = fs::metadata(iso_path)
                .map_err(|e| iso_err(format!("Cannot read ISO file: {e}")))?
                .len();
            driver_bytes = estimated_driver_bytes(&eff);
            let (req, usable) = (
                estimate_required_bytes(&eff, iso_sz, driver_bytes)?,
                drive.size_bytes.min(31_000 * MIB),
            );
            if req > usable {
                return Err(BootstickError::UsbSafetyViolation(format!(
                    "Insufficient space on USB drive: requires ~{:.1} GB, available {:.1} GB.",
                    to_gib(req),
                    to_gib(usable)
                )));
            }
        }
    }

    let payload_work = BuildWork {
        payload: agent
            .as_ref()
            .and_then(|a| fs::metadata(a).ok())
            .map_or(0, |m| m.len().saturating_mul(2))
            .saturating_add(local_custom_installers_bytes(&eff, false)?),
        drivers: driver_bytes,
        ..Default::default()
    };
    let (root, mut verify) = prepare_media(
        &eff,
        target,
        cancel,
        &mut on_progress,
        &mut warnings,
        |media| {
            timeline.set(Timeline::new(&BuildWork {
                payload: payload_work.payload,
                drivers: payload_work.drivers,
                ..media
            }))
        },
    )?;
    check_cancel(cancel)?;
    write_payload(
        &eff,
        &xml,
        agent.as_deref(),
        &root,
        cancel,
        &mut on_progress,
        &mut verify,
    )?;
    // The network contains the Wi-Fi password, so it never goes into a test folder.
    if is_usb && eff.brings_wifi() {
        if let Some(net) = wifi::current_network(true) {
            fs::write(
                root.join("bootstick").join(wifi::WIFI_PROFILE_FILE),
                &net.xml,
            )?;
            on_progress(step(
                0.84,
                "Saving your settings",
                format!(
                    "Saved the Wi-Fi network '{}' for the new Windows.",
                    net.name
                ),
            ));
        } else {
            warnings.push("This PC's Wi-Fi network could not be saved on the stick. Connect to Wi-Fi yourself on the new Windows; the setup then goes on by itself.".into());
        }
    }
    export_selected_drivers(
        &eff,
        &root,
        driver_bytes,
        cancel,
        &mut on_progress,
        &mut warnings,
    )?;
    check_cancel(cancel)?;

    on_progress(step(
        0.95,
        "Writing your guide",
        "Generating personalized Windows reinstall guide...",
    ));
    let stick = match target {
        BuildTarget::UsbStick { drive, .. } => Some(drive),
        BuildTarget::DryRunFolder { .. } => None,
    };
    let (bs_dir, guide) = (
        root.join("bootstick"),
        generate_guide(&eff, catalogs, stick),
    );
    let html_guide_path = bs_dir.join("Reinstall_Guide.html");
    fs::write(&html_guide_path, &guide.html)?;
    fs::write(bs_dir.join("Reinstall_Guide.txt"), &guide.plain_text)?;
    // Copy the HTML guide to the real Desktop only for real USB builds (Dry-Run never touches Desktop).
    let desktop_guide_path = (!is_dry_run)
        .then(crate::system::desktop_dir)
        .flatten()
        .and_then(|d| {
            let p = d.join("Bootstick_Reinstall_Guide.html");
            fs::write(&p, &guide.html).is_ok().then_some(p)
        });

    if !is_dry_run {
        flush_usb_volume(&root);
    }
    check_cancel(cancel)?;
    verify_media(&eff, &root, &verify, cancel, &mut on_progress)?;

    on_progress(step(
        1.0,
        "Done",
        if is_dry_run {
            "Dry-Run completed successfully!"
        } else {
            "Bootable USB drive created successfully!"
        },
    ));
    Ok(BuildSummary {
        is_dry_run,
        root,
        guide,
        html_guide_path,
        desktop_guide_path,
        warnings,
    })
}

/// Prepares either the clean Dry-Run folder or the real USB drive (mounts ISO, validates OS,
/// display language, and FAT32 constraints before formatting, partitions/formats USB, copies ISO
/// files with on-the-fly hashing, and splits `install.wim` when `>4 GiB`). `on_work_known` receives
/// the size of these steps before the drive is formatted.
fn prepare_media<F: FnMut(BuildProgress)>(
    eff: &SetupConfig,
    target: &BuildTarget,
    cancel: &AtomicBool,
    on_progress: &mut F,
    warnings: &mut Vec<String>,
    on_work_known: impl FnOnce(BuildWork),
) -> Result<(PathBuf, Vec<VerifyEntry>)> {
    match target {
        BuildTarget::DryRunFolder { output_dir } => {
            let boot = output_dir.join("BOOTSTICK_ROOT");
            // Start clean: markers, ei.cfg, and installers of an earlier dry-run must not linger.
            // Only our own subfolder is removed, never the folder the user picked.
            if boot.is_dir() {
                fs::remove_dir_all(&boot)?;
            }
            fs::create_dir_all(&boot)?;
            on_progress(step(
                0.15,
                "Preparing the test folder",
                format!(
                    "Simulation mode: output folder '{}' prepared (no USB formatted).",
                    output_dir.display()
                ),
            ));
            Ok((boot, Vec::new()))
        }
        BuildTarget::UsbStick { drive, iso_path } => {
            check_cancel(cancel)?;
            on_progress(step(
                0.08,
                "Opening the Windows file",
                format!(
                    "Mounting Windows ISO '{}' in the background...",
                    iso_path.display()
                ),
            ));
            let mounted = MountedIso::mount_with_options(iso_path, true)?;
            let iso_root = mounted.root().to_path_buf();
            let boot_wim = iso_root.join(r"sources\boot.wim");
            if !boot_wim.is_file() || !iso_root.join(r"efi\boot\bootx64.efi").is_file() {
                return Err(iso_err("ISO is missing 'sources\\boot.wim' or 'efi\\boot\\bootx64.efi'. The USB drive was NOT formatted."));
            }
            let images = find_install_images(&iso_root)?;
            let (_, iso_langs, detected_os) = read_iso_wim_info(images.primary_path(), &boot_wim);
            if detected_os == Some(DetectedIsoOs::Windows10) {
                return Err(iso_err("Windows 10 ISO detected. Bootstick Maker supports Windows 11 (64-bit UEFI) only. The USB drive was NOT formatted."));
            }
            if !iso_langs.is_empty()
                && !iso_langs
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(eff.windows.ui_language.trim()))
            {
                return Err(val_err(format!("Windows display language '{}' is not included in the selected ISO (available: {}). The USB drive was NOT formatted.", eff.windows.ui_language, iso_langs.join(", "))));
            }
            if matches!(images.kind, InstallImageKind::Esd | InstallImageKind::Swm)
                && images.max_part_size_bytes > FAT32_MAX_FILE_SIZE
            {
                let kind = if images.kind == InstallImageKind::Esd {
                    "install.esd"
                } else {
                    "One of the pre-split install*.swm parts"
                };
                return Err(iso_err(format!("{kind} exceeds the 4 GB FAT32 file limit. Please use an official Windows 11 ISO from Microsoft (which uses install.wim).")));
            }

            let rels: Vec<PathBuf> = images.parts.iter().map(|(_, rel)| rel.clone()).collect();
            let needs_split = images.kind == InstallImageKind::Wim
                && images.max_part_size_bytes > FAT32_MAX_FILE_SIZE;
            let skip: &[PathBuf] = if needs_split { &rels } else { &[] };
            let to_hash = iso_files_to_hash(eff.verify_after_copy, needs_split, &rels);
            on_work_known(media_work(
                &iso_root,
                skip,
                &to_hash,
                if needs_split {
                    images.max_part_size_bytes
                } else {
                    0
                },
                eff.verify_after_copy,
            )?);
            check_cancel(cancel)?;
            on_progress(step(
                0.14,
                "Erasing the stick",
                format!(
                    "Partitioning and formatting {} (Single FAT32 GPT)...",
                    drive.friendly_name
                ),
            ));
            let boot_root = prepare_usb_partitions(drive, cancel)?;

            check_cancel(cancel)?;
            on_progress(step(
                0.20,
                "Copying Windows",
                "Copying Windows installation files to the USB drive in the background...",
            ));
            let mut verify = copy_dir_with_progress(
                &iso_root,
                &boot_root,
                skip,
                &to_hash,
                0.20,
                0.55,
                cancel,
                on_progress,
            )?;
            check_cancel(cancel)?;
            if needs_split {
                split_and_copy_wim(
                    eff,
                    images.primary_path(),
                    images.max_part_size_bytes,
                    &boot_root.join("sources"),
                    cancel,
                    on_progress,
                    &mut verify,
                    warnings,
                )?;
            }
            Ok((boot_root, verify))
        }
    }
}

/// Sizes of the copy, split, and check steps for the opened ISO. `split_size` is the size of the
/// `install.wim` that has to be split, or 0.
fn media_work(
    iso_root: &Path,
    skip: &[PathBuf],
    to_hash: &[PathBuf],
    split_size: u64,
    verify: bool,
) -> Result<BuildWork> {
    let (mut files, mut iso_files) = (Vec::new(), 0);
    collect_files(iso_root, iso_root, skip, &mut files, &mut iso_files)?;
    let hashed: u64 = to_hash
        .iter()
        .filter_map(|rel| fs::metadata(iso_root.join(rel)).ok())
        .map(|m| m.len())
        .sum();
    let on_stick =
        !should_stage_dism_locally(available_free_bytes(&std::env::temp_dir()), split_size);
    Ok(BuildWork {
        iso_files,
        split: split_size,
        split_on_stick: on_stick,
        split_parts: if on_stick { 0 } else { split_size },
        verify: if verify {
            hashed.saturating_add(split_size)
        } else {
            0
        },
        ..Default::default()
    })
}

/// Splits a `>4 GiB` `install.wim` into FAT32-compatible `install*.swm` parts via
/// `DISM /Split-Image`: stages locally in `%TEMP%` (fast SSD split + hashed streaming copy)
/// when free space suffices, or splits directly onto the USB drive when `%TEMP%` is low on space.
#[allow(clippy::too_many_arguments)]
fn split_and_copy_wim<F: FnMut(BuildProgress)>(
    eff: &SetupConfig,
    wim: &Path,
    wim_sz: u64,
    dest_sources: &Path,
    cancel: &AtomicBool,
    on_progress: &mut F,
    verify: &mut Vec<VerifyEntry>,
    warnings: &mut Vec<String>,
) -> Result<()> {
    fs::create_dir_all(dest_sources)?;
    let tmp = std::env::temp_dir();
    let local_stage = should_stage_dism_locally(available_free_bytes(&tmp), wim_sz);
    let mut _guard = None;
    let split_dir = if local_stage {
        let d = tmp.join(format!(
            "{DISM_PREFIX}{}_{}",
            std::process::id(),
            eff.build_id
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d)?;
        _guard = Some(TempGuard(d.clone()));
        on_progress(step(
            0.56,
            "Preparing the Windows files",
            format!(
                "Splitting install.wim ({:.2} GB) locally before copying to USB...",
                to_gib(wim_sz)
            ),
        ));
        d
    } else {
        on_progress(step(
            0.58,
            "Preparing the Windows files",
            "Low %TEMP% space — splitting install.wim directly onto USB via DISM /Split-Image...",
        ));
        if is_volume_guid_path(dest_sources) {
            return Err(usb_err("The new USB partition did not receive a drive letter, so DISM cannot split install.wim onto it. Please free up a drive letter and try again."));
        }
        dest_sources.to_path_buf()
    };

    run_dism_split(wim, &split_dir.join("install.swm"), cancel)?;
    let parts = collect_swm_parts(&split_dir)?;
    if parts.is_empty() {
        return Err(usb_err(
            "DISM /Split-Image finished without producing any install*.swm parts.",
        ));
    }

    if local_stage {
        let total_sz: u64 = parts
            .iter()
            .map(|(_, p)| fs::metadata(p).map(|m| m.len()).unwrap_or(0))
            .sum();
        let (mut off, mut buf) = (0u64, vec![0u8; 4 * MIB as usize]);
        for (i, (fname, src)) in parts.iter().enumerate() {
            check_cancel(cancel)?;
            let (dst, psz) = (dest_sources.join(fname), fs::metadata(src)?.len().max(1));
            let eff_tot = total_sz.max(off.saturating_add(psz));
            let frac = |bytes: u64| 0.60 + 0.17 * (bytes as f64 / eff_tot as f64).min(1.0) as f32;
            let lbl = format!("Copying {fname} ({}/{}) to USB", i + 1, parts.len());
            let stage = format!("Copying Windows, part {} of {}", i + 1, parts.len());
            on_progress(xfer(
                frac(off),
                &stage,
                format!(
                    "Copying {fname} ({:.2} GB, part {}/{}) to USB...",
                    to_gib(psz),
                    i + 1,
                    parts.len()
                ),
                off,
                total_sz,
            ));
            let (mut done, mut last_pct) = (0u64, 0u64);
            let (copied, sha) = stream_copy_file(src, &dst, &mut buf, true, Some(cancel), |n| {
                done += n;
                let pct = (done * 100) / psz;
                let log = if pct >= last_pct + 5 || done == psz {
                    last_pct = pct;
                    format!("{lbl}: {pct}%")
                } else {
                    String::new()
                };
                on_progress(xfer(
                    frac(off.saturating_add(done)),
                    &stage,
                    log,
                    off.saturating_add(done),
                    eff_tot,
                ));
            })?;
            off = off.saturating_add(copied);
            verify.push(VerifyEntry::hashed(
                format!("sources/{fname}"),
                dst,
                copied,
                sha.unwrap(),
            ));
        }
    } else if eff.verify_after_copy {
        warnings.push("install.wim was split directly onto USB due to low %TEMP% space; install*.swm files were verified for unbuffered readability rather than against a pre-split SHA-256.".into());
        for (fname, dst) in parts {
            verify.push(VerifyEntry::readable(format!("sources/{fname}"), dst));
        }
    }
    Ok(())
}

/// Writes `autounattend.xml`, `sources\ei.cfg`, `build-<id>.marker`, `bootstick\stage.cmd`,
/// redacted `bootstick-config.json`, `hardware-profile.json`, `bootstick-agent.exe`, and
/// custom local installers, queuing SHA-256 verification entries for each critical file.
fn write_payload<F: FnMut(BuildProgress)>(
    cfg: &SetupConfig,
    xml: &str,
    agent: Option<&Path>,
    root: &Path,
    cancel: &AtomicBool,
    on_progress: &mut F,
    verify: &mut Vec<VerifyEntry>,
) -> Result<()> {
    let mut write_v = |lbl: &str, dst: PathBuf, b: &[u8]| -> Result<()> {
        fs::write(&dst, b)?;
        verify.push(VerifyEntry::hashed(
            lbl,
            dst,
            b.len() as u64,
            sha256_bytes(b),
        ));
        Ok(())
    };
    on_progress(step(
        0.78,
        "Saving your settings",
        "Writing Windows answer file (autounattend.xml)...",
    ));
    write_v(
        "autounattend.xml",
        root.join("autounattend.xml"),
        xml.as_bytes(),
    )?;

    // VM-verified: remove PID.txt and use Retail channel so Windows Setup honors [EditionID].
    if let Some(ed) = cfg
        .windows
        .edition_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let clean: String = ed.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
        let src = root.join("sources");
        fs::create_dir_all(&src)?;
        let _ = fs::remove_file(src.join("PID.txt"));
        fs::write(
            src.join("ei.cfg"),
            format!("[EditionID]\r\n{clean}\r\n[Channel]\r\nRetail\r\n[VL]\r\n0\r\n"),
        )?;
        on_progress(step(
            0.79,
            "Saving your settings",
            format!("Written sources\\ei.cfg for edition '{ed}'."),
        ));
    }

    let bs = root.join("bootstick");
    fs::create_dir_all(&bs)?;
    fs::write(
        bs.join(format!("build-{}.marker", cfg.build_id)),
        cfg.build_id.as_bytes(),
    )?;
    write_v(
        "bootstick/stage.cmd",
        bs.join("stage.cmd"),
        STAGE_SPECIALIZE_CMD.as_bytes(),
    )?;

    on_progress(step(
        0.82,
        "Saving your settings",
        "Saving bootstick-config.json (password redacted) and post-install agent...",
    ));
    write_v(
        "bootstick/bootstick-config.json",
        bs.join("bootstick-config.json"),
        serde_json::to_string_pretty(&cfg.redacted_clone())?.as_bytes(),
    )?;
    if let Some(ref hw) = cfg.hardware_profile {
        fs::write(
            bs.join("hardware-profile.json"),
            serde_json::to_string_pretty(hw)?,
        )?;
    }

    let mut buf = vec![0u8; MIB as usize];
    if let Some(src) = agent {
        for (label, dst) in [
            (
                "bootstick/bootstick-agent.exe",
                bs.join("bootstick-agent.exe"),
            ),
            (SETUP_ON_STICK, root.join(SETUP_ON_STICK)),
        ] {
            let (sz, sha) = stream_copy_file(src, &dst, &mut buf, true, Some(cancel), |_| {})?;
            verify.push(VerifyEntry::hashed(label, dst, sz, sha.unwrap()));
        }
    }
    let inst_dir = bs.join("installers");
    for c in &cfg.custom_software {
        check_cancel(cancel)?;
        if let CustomSoftwareSource::LocalInstaller {
            source_path,
            staged_filename,
        } = &c.source
        {
            fs::create_dir_all(&inst_dir)?;
            on_progress(step(
                0.85,
                "Copying your installers",
                format!("Copying '{}' to USB stick...", c.name),
            ));
            let dst = inst_dir.join(staged_filename);
            let (sz, sha) =
                stream_copy_file(source_path, &dst, &mut buf, true, Some(cancel), |_| {})?;
            verify.push(VerifyEntry::hashed(
                format!("bootstick/installers/{staged_filename}"),
                dst,
                sz,
                sha.unwrap(),
            ));
        }
    }
    Ok(())
}

/// Exports selected drivers into `$WinPEDriver$` (boot-critical Network/Storage) and
/// `\bootstick\drivers\` (GPU/Chipset/Audio for `specialize`).
fn export_selected_drivers<F: FnMut(BuildProgress)>(
    cfg: &SetupConfig,
    root: &Path,
    expected_bytes: u64,
    cancel: &AtomicBool,
    on_progress: &mut F,
    warnings: &mut Vec<String>,
) -> Result<()> {
    const STAGE: &str = "Adding your drivers";
    let plan = cfg.driver_export_plan();
    if plan.is_empty() {
        return Ok(());
    }
    let bs_drv = root.join(r"bootstick\drivers");
    // `pnputil` reports no progress, so watch how fast the stick fills up instead.
    let free_before = available_free_bytes(root);
    let progress = || {
        let written = free_before
            .zip(available_free_bytes(root))
            .map_or(0, |(before, now)| before.saturating_sub(now));
        0.86 + 0.08 * (written as f64 / expected_bytes.max(1) as f64).min(1.0) as f32
    };
    type ExportFn<'a> =
        &'a mut (dyn FnMut(&mut dyn FnMut(String)) -> Result<DriverExportResult> + Send);
    let mut run = |msg: &str, skip: &str, func: ExportFn<'_>| -> Result<()> {
        check_cancel(cancel)?;
        on_progress(step(progress(), STAGE, msg));
        let (tx, rx) = mpsc::channel();
        let result = std::thread::scope(|s| {
            let worker = s.spawn(move || {
                func(&mut |m| {
                    let _ = tx.send(m);
                })
            });
            // Ends when the worker is done and drops its sender.
            loop {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(m) => on_progress(step(progress(), STAGE, m)),
                    Err(RecvTimeoutError::Timeout) => on_progress(step(progress(), STAGE, "")),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            worker.join()
        })
        .unwrap_or_else(|_| Err(usb_err("The driver export stopped unexpectedly")));
        match result {
            Ok(res) => {
                for n in res.notes {
                    on_progress(step(progress(), STAGE, n));
                }
                for w in res.warnings {
                    on_progress(step(progress(), STAGE, format!("Warning: {w}")));
                    warnings.push(w);
                }
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(e);
                }
                let m = format!("{skip} ({e}).");
                on_progress(step(progress(), STAGE, format!("Warning: {m}")));
                warnings.push(m);
            }
        }
        Ok(())
    };
    if !plan.winpe_boot.is_empty() {
        run(
            "Backing up Network & Storage drivers for Windows Setup ($WinPEDriver$)...",
            "Boot driver export skipped",
            &mut |log| {
                export_drivers_for_categories(
                    &plan.winpe_boot,
                    &root.join("$WinPEDriver$"),
                    Some(cancel),
                    log,
                )
            },
        )?;
    }
    if plan.legacy_all_third_party {
        run(
            "Backing up all third-party drivers into \\bootstick\\drivers\\...",
            "Driver export skipped",
            &mut |log| export_drivers(DriverExportMode::AllThirdParty, &bs_drv, Some(cancel), log),
        )?;
    } else if !plan.post_specialize.is_empty() {
        run(
            "Backing up Graphics, Motherboard & Audio drivers into \\bootstick\\drivers\\...",
            "Device driver export skipped",
            &mut |log| {
                export_drivers_for_categories(&plan.post_specialize, &bs_drv, Some(cancel), log)
            },
        )?;
    }
    Ok(())
}

/// Verifies required files exist on target and, if `verify_after_copy` is enabled, performs
/// an unbuffered SHA-256 read-back check bypassing Windows' file cache.
fn verify_media<F: FnMut(BuildProgress)>(
    cfg: &SetupConfig,
    root: &Path,
    entries: &[VerifyEntry],
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<()> {
    on_progress(step(
        0.96,
        "Checking the stick",
        if cfg.verify_after_copy {
            format!(
                "Verifying {} written files unbuffered (SHA-256 directly from storage)...",
                entries.len()
            )
        } else {
            "Verifying generated files...".into()
        },
    ));
    if !root.join("autounattend.xml").is_file()
        || !root.join(r"bootstick\bootstick-config.json").is_file()
    {
        return Err(usb_err(
            "Verification failed: required files are missing on the target drive.",
        ));
    }
    if cfg.verify_after_copy && !entries.is_empty() {
        let n = verify_entries(entries, cancel, |vp| {
            let ratio = if vp.bytes_total > 0 {
                vp.bytes_done as f32 / vp.bytes_total as f32
            } else {
                vp.item_index as f32 / vp.item_total.max(1) as f32
            };
            let log = if vp.is_item_start {
                format!(
                    "Verifying ({}/{}): {}",
                    vp.item_index + 1,
                    vp.item_total,
                    vp.label
                )
            } else {
                String::new()
            };
            on_progress(xfer(
                0.96 + 0.03 * ratio.clamp(0.0, 1.0),
                "Checking the stick",
                log,
                vp.bytes_done,
                vp.bytes_total,
            ));
        })?;
        on_progress(step(
            0.99,
            "Checking the stick",
            format!("All {n} key files verified cleanly (no corruption detected)."),
        ));
    }
    Ok(())
}

/// The generated `autounattend.xml` always launches `C:\ProgramData\Bootstick\bootstick-agent.exe`.
/// A real USB stick without the agent would install Windows but silently skip all automation,
/// so this must abort before the drive is formatted. Dry-runs only get a warning.
fn check_agent_presence(found: bool, is_dry_run: bool) -> Result<Option<String>> {
    if found {
        return Ok(None);
    }
    let msg = "The \"files\" folder next to BootstickMaker.exe is missing. Please extract the whole ZIP file and start the app from there.";
    if is_dry_run {
        Ok(Some(msg.into()))
    } else {
        Err(val_err(format!("{msg} The USB drive was NOT formatted.")))
    }
}

/// The agent once more in the main folder of the stick: opened there on the new PC, it adds apps or
/// changes settings later. Nothing of it stays on the PC itself.
pub const SETUP_ON_STICK: &str = "Bootstick Setup.exe";

/// Where the release ZIP keeps the agent. It has its own name and folder there, so that
/// `BootstickMaker.exe` is the only program people see.
const PACKAGED_AGENT: &str = r"files\setup-helper.exe";

/// Locates the agent of the release ZIP, or `bootstick-agent.exe` next to the running executable
/// (and additionally in parent and Cargo `target/` folders during debug builds).
pub fn locate_agent_binary() -> Option<PathBuf> {
    let mut cands = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        cands.push(dir.join(PACKAGED_AGENT));
        cands.push(dir.join("bootstick-agent.exe"));
        #[cfg(debug_assertions)]
        if let Some(p) = dir.parent() {
            cands.push(p.join("bootstick-agent.exe"));
        }
    }
    #[cfg(debug_assertions)]
    cands.extend([
        PathBuf::from("target/release/bootstick-agent.exe"),
        PathBuf::from("target/debug/bootstick-agent.exe"),
    ]);
    cands.into_iter().find(|p| p.is_file())
}

#[allow(clippy::too_many_arguments)]
fn copy_dir_with_progress<F: FnMut(BuildProgress)>(
    src_root: &Path,
    dst_root: &Path,
    skip: &[PathBuf],
    hash: &[PathBuf],
    f0: f32,
    f1: f32,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<Vec<VerifyEntry>> {
    let (mut files, mut total) = (Vec::new(), 0u64);
    collect_files(src_root, src_root, skip, &mut files, &mut total)?;
    // One buffer for all files instead of a fresh 1 MiB allocation per file.
    let (total, mut copied, mut tick, mut buf, mut hashed) = (
        total.max(1),
        0u64,
        0u64,
        vec![0u8; MIB as usize],
        Vec::new(),
    );

    for (src, rel) in files {
        check_cancel(cancel)?;
        let dst = dst_root.join(&rel);
        if let Some(p) = dst.parent() {
            fs::create_dir_all(p)?;
        }
        let want = hash.iter().any(|h| {
            rel.to_string_lossy()
                .eq_ignore_ascii_case(&h.to_string_lossy())
        });
        let (sz, sha) = stream_copy_file(&src, &dst, &mut buf, want, Some(cancel), |n| {
            copied += n;
            // Emit smooth mid-file transfer ticks every 4 MiB (e.g. during boot.wim) without spamming logs.
            if copied.saturating_sub(tick) >= 4 * MIB {
                tick = copied;
                on_progress(xfer(
                    (f0 + (f1 - f0) * (copied as f32 / total as f32)).min(f1),
                    "Copying Windows",
                    String::new(),
                    copied,
                    total,
                ));
            }
        })?;
        if let Some(s) = sha {
            hashed.push(VerifyEntry::hashed(rel.to_string_lossy(), dst, sz, s));
        }
        on_progress(xfer(
            (f0 + (f1 - f0) * (copied as f32 / total as f32)).min(f1),
            "Copying Windows",
            format!("Copied: {}", rel.display()),
            copied,
            total,
        ));
    }
    Ok(hashed)
}

fn collect_files(
    root: &Path,
    cur: &Path,
    skip: &[PathBuf],
    out: &mut Vec<(PathBuf, PathBuf)>,
    total: &mut u64,
) -> Result<()> {
    for entry in fs::read_dir(cur)? {
        let entry = entry?;
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
        if skip.iter().any(|s| {
            rel.to_string_lossy()
                .eq_ignore_ascii_case(&s.to_string_lossy())
        }) {
            continue;
        }
        if path.is_dir() {
            collect_files(root, &path, skip, out, total)?;
        } else if path.is_file() {
            *total += entry.metadata()?.len();
            out.push((path, rel));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::hardware::{test_profile, RecommendedDriver};
    use crate::usb::TestDir;

    fn sample_driver(
        id: &str,
        category: DriverCategory,
        catalog_sw: Option<&str>,
    ) -> RecommendedDriver {
        RecommendedDriver {
            id: id.into(),
            component_label: id.into(),
            driver_name: id.into(),
            reason: String::new(),
            category,
            winget_id: None,
            catalog_software_id: catalog_sw.map(String::from),
            default_selected: true,
        }
    }

    #[test]
    fn cleanup_stale_dism_staging_dirs_only_removes_matching_dead_folders() {
        let base = TestDir::new("builder_cleanup");
        let live = format!("{DISM_PREFIX}{}_live", std::process::id());
        for d in [
            "bootstick_dism_99999999_old",
            live.as_str(),
            "unrelated_dir",
        ] {
            fs::create_dir_all(base.0.join(d)).unwrap();
        }
        fs::write(base.0.join("bootstick_dism_file.txt"), b"keep").unwrap();

        cleanup_stale_dism_staging_dirs_in(&base.0);

        assert!(!base.0.join("bootstick_dism_99999999_old").exists());
        assert!(base.0.join(&live).is_dir());
        assert!(base.0.join("unrelated_dir").is_dir());
        assert!(base.0.join("bootstick_dism_file.txt").is_file());
    }

    #[test]
    fn dism_staging_space_check_requires_wim_plus_ten_percent_and_reserve() {
        let wim_6gb = 6 * 1024 * MIB;
        let needed = required_dism_staging_bytes(wim_6gb);
        assert_eq!(needed, wim_6gb + wim_6gb / 10 + 512 * MIB);
        assert!(!should_stage_dism_locally(None, wim_6gb));
        assert!(!should_stage_dism_locally(Some(needed - 1), wim_6gb));
        assert!(should_stage_dism_locally(Some(needed), wim_6gb));
        assert!(should_stage_dism_locally(Some(needed + MIB), wim_6gb));
    }

    #[test]
    fn temp_guard_cleans_up_on_drop_and_swm_parts_sort_numerically() {
        let base = TestDir::new("builder_stage");
        let stage = base.0.join("stage");
        fs::create_dir_all(&stage).unwrap();
        {
            let _g = TempGuard(stage.clone());
            for f in ["install10.swm", "install2.swm", "install.swm", "other.txt"] {
                fs::write(stage.join(f), b"part").unwrap();
            }
            let names: Vec<String> = collect_swm_parts(&stage)
                .unwrap()
                .into_iter()
                .map(|(n, _)| n)
                .collect();
            assert_eq!(names, vec!["install.swm", "install2.swm", "install10.swm"]);
        }
        assert!(!stage.exists());
    }

    #[test]
    fn space_estimate_includes_exported_drivers() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);

        cfg.driver_export = DriverExportMode::None;
        assert_eq!(estimated_driver_bytes(&cfg), 0);
        assert_eq!(estimate_required_bytes(&cfg, 0, 0).unwrap(), 512 * MIB);

        cfg.driver_export = DriverExportMode::AllThirdParty;
        assert_eq!(
            fallback_estimated_driver_bytes(&cfg.driver_export_plan()),
            3072 * MIB
        );

        let mut hw = test_profile("PC");
        hw.recommended_drivers = vec![
            sample_driver("gpu", DriverCategory::GpuDisplay, None),
            sample_driver("net", DriverCategory::Network, None),
            sample_driver("nv", DriverCategory::CompanionTool, Some("nvidia-app")),
        ];
        cfg.hardware_profile = Some(hw);
        cfg.selected_driver_ids = ["gpu".into(), "net".into(), "nv".into()]
            .into_iter()
            .collect();
        assert_eq!(
            fallback_estimated_driver_bytes(&cfg.driver_export_plan()),
            2048 * MIB + 256 * MIB
        );
    }

    #[test]
    fn resolve_config_deduplicates_installers_expands_companions_and_strips_for_another_pc() {
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        let mut hw = test_profile("PC");
        hw.recommended_drivers = vec![sample_driver(
            "nv",
            DriverCategory::CompanionTool,
            Some("nvidia-app"),
        )];
        cfg.hardware_profile = Some(hw);
        cfg.selected_driver_ids = ["nv".into()].into_iter().collect();
        for (id, src) in [("a", "a/setup.exe"), ("b", "b/setup.exe")] {
            cfg.custom_software.push(CustomSoftwareItem {
                id: id.into(),
                name: id.into(),
                source: CustomSoftwareSource::LocalInstaller {
                    source_path: src.into(),
                    staged_filename: "setup.exe".into(),
                },
                silent_args: String::new(),
                interactive_fallback: true,
            });
        }

        let resolved = resolve_config(&cfg);
        assert!(resolved.selected_software_ids.contains("nvidia-app"));
        let staged: Vec<_> = resolved
            .custom_software
            .iter()
            .filter_map(|c| match &c.source {
                CustomSoftwareSource::LocalInstaller {
                    staged_filename, ..
                } => Some(staged_filename.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(staged, vec!["setup.exe", "b_setup.exe"]);

        // Switching to AnotherPc must strip creator-PC hardware, drivers, and drive plan.
        cfg.target_scope = TargetScope::AnotherPc;
        cfg.selected_software_ids.clear();
        let other = resolve_config(&cfg);
        assert!(other.hardware_profile.is_none());
        assert!(other.disk_install_plan.is_empty());
        assert!(other.selected_driver_ids.is_empty());
        assert_eq!(other.driver_export, DriverExportMode::None);
        assert!(!other.selected_software_ids.contains("nvidia-app"));
    }

    #[test]
    fn iso_and_installers_on_the_target_drive_are_rejected_before_formatting() {
        let base = TestDir::new("builder_sources");
        let (iso, setup) = (base.0.join("win.iso"), base.0.join("setup.exe"));
        fs::write(&iso, b"x").unwrap();
        fs::write(&setup, b"x").unwrap();
        // Unassigned letters: neither file exists there, so only the drive letter decides.
        let free = |skip: usize| {
            ('A'..='Z')
                .filter(|c| !Path::new(&format!("{c}:\\")).exists())
                .nth(skip)
                .expect("a free drive letter")
        };
        let (stick, other) = (free(0), free(1));
        let drive = UsbDriveInfo {
            disk_number: u32::MAX,
            friendly_name: "USB".into(),
            serial_number: String::new(),
            unique_id: String::new(),
            size_bytes: 32 * 1024 * MIB,
            drive_letters: vec![format!("{stick}:")],
            bus_type: "USB".into(),
            is_system_or_boot: false,
            is_removable: true,
            media_type: String::new(),
            firmware_version: String::new(),
        };
        let with_installer = |path: PathBuf| {
            let mut cfg = SetupConfig::default_recommended(&CatalogBundle::load().unwrap());
            cfg.custom_software.push(CustomSoftwareItem {
                id: "tool".into(),
                name: "My Tool".into(),
                source: CustomSoftwareSource::LocalInstaller {
                    source_path: path,
                    staged_filename: "setup.exe".into(),
                },
                silent_args: String::new(),
                interactive_fallback: true,
            });
            cfg
        };
        let on = |c: char| PathBuf::from(format!("{c}:\\setup.exe"));

        assert!(
            ensure_sources_survive_format(&with_installer(setup.clone()), &drive, &iso).is_ok()
        );
        assert!(ensure_sources_survive_format(&with_installer(on(other)), &drive, &iso).is_ok());
        let err = ensure_sources_survive_format(&with_installer(on(stick)), &drive, &iso)
            .unwrap_err()
            .to_string();
        assert!(err.contains("My Tool"), "{err}");
        let err = ensure_sources_survive_format(&with_installer(setup), &drive, &on(stick))
            .unwrap_err()
            .to_string();
        assert!(err.contains("Windows ISO"), "{err}");
    }

    #[test]
    fn verification_always_covers_the_boot_files() {
        let images = [PathBuf::from(r"sources\install.wim")];
        assert!(iso_files_to_hash(false, false, &images).is_empty());

        let split = iso_files_to_hash(true, true, &images);
        assert_eq!(split, BOOT_FILES.map(PathBuf::from));
        let whole = iso_files_to_hash(true, false, &images);
        assert!(whole.starts_with(&split) && whole.ends_with(&images));

        // Copying hashes them regardless of the upper/lower case used inside the ISO.
        let base = TestDir::new("builder_boot_files");
        let (iso, usb) = (base.0.join("iso"), base.0.join("usb"));
        for f in ["EFI/BOOT/BOOTX64.EFI", "sources/boot.wim", "setup.exe"] {
            let p = iso.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, f).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut hashed =
            copy_dir_with_progress(&iso, &usb, &[], &split, 0.2, 0.5, &cancel, &mut |_| {})
                .unwrap();
        hashed.sort_by(|a, b| a.label.cmp(&b.label));
        let labels: Vec<_> = hashed.iter().map(|e| e.label.to_lowercase()).collect();
        assert_eq!(labels, [BOOT_FILES[0], BOOT_FILES[3]]);
        assert_eq!(verify_entries(&hashed, &cancel, |_| {}).unwrap(), 2);

        // A damaged boot file on the stick must fail the verification.
        fs::write(usb.join(r"sources\boot.wim"), "sources/b00t.wim").unwrap();
        assert!(verify_entries(&hashed, &cancel, |_| {}).is_err());
    }

    #[test]
    fn release_zip_has_the_agent_where_the_app_looks() {
        let (dir, exe) = PACKAGED_AGENT.split_once('\\').unwrap();
        let script = include_str!("../../../../build.ps1");
        assert!(script.contains(&format!("Join-Path $stageDir '{dir}'")));
        assert!(script.contains(&format!(
            "Copy-Item $agentExe -Destination (Join-Path $filesDir '{exe}')"
        )));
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
    fn collect_files_skips_matching_paths_case_insensitively() {
        let base = TestDir::new("builder_collect");
        let payload = b"bootstick-swm-verification-payload-1234567890";
        fs::write(base.0.join("boot.wim"), payload).unwrap();
        fs::write(base.0.join("install.swm"), vec![0u8; 100]).unwrap();

        let (mut files, mut bytes) = (Vec::new(), 0u64);
        collect_files(
            &base.0,
            &base.0,
            &[PathBuf::from("INSTALL.SWM")],
            &mut files,
            &mut bytes,
        )
        .unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(bytes, payload.len() as u64);
    }

    #[test]
    fn stream_copy_file_hashes_on_the_fly_and_honors_cancel() {
        let base = TestDir::new("builder_stream_copy");
        let payload = b"bootstick-swm-verification-payload-1234567890";
        let src = base.0.join("boot.wim");
        fs::write(&src, payload).unwrap();

        let (mut buf, cancel) = (vec![0u8; 4096], AtomicBool::new(false));
        let (n, sha) = stream_copy_file(
            &src,
            &base.0.join("dst.bin"),
            &mut buf,
            true,
            Some(&cancel),
            |_| {},
        )
        .unwrap();
        assert_eq!(n, payload.len() as u64);
        assert_eq!(sha.as_deref(), Some(sha256_bytes(payload).as_str()));

        assert!(stream_copy_file(
            &src,
            &base.0.join("c.bin"),
            &mut buf,
            true,
            Some(&AtomicBool::new(true)),
            |_| {}
        )
        .is_err());
    }

    #[test]
    fn copy_dir_with_progress_skips_and_hashes_selected_files() {
        let base = TestDir::new("builder_copy_dir");
        let sources = base.0.join("src");
        fs::create_dir_all(&sources).unwrap();
        let payload = b"bootstick-swm-verification-payload-1234567890";
        fs::write(sources.join("boot.wim"), payload).unwrap();
        fs::write(sources.join("install.swm"), vec![0u8; 100]).unwrap();

        let cancel = AtomicBool::new(false);
        let (copy_dst, mut cp_events) = (base.0.join("copy_dst"), 0usize);
        let hashed = copy_dir_with_progress(
            &sources,
            &copy_dst,
            &[PathBuf::from("install.swm")],
            &[PathBuf::from("boot.wim")],
            0.2,
            0.5,
            &cancel,
            &mut |_| cp_events += 1,
        )
        .unwrap();
        assert_eq!(hashed.len(), 1);
        assert!(cp_events >= 1);
        assert!(!copy_dst.join("install.swm").exists());
        assert_eq!(verify_entries(&hashed, &cancel, |_| {}).unwrap(), 1);
    }

    #[test]
    fn dry_run_with_verify_after_copy_verifies_files_and_writes_ei_cfg() {
        let base = TestDir::new("builder_dry_run");
        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.driver_export = DriverExportMode::None;
        cfg.verify_after_copy = true;
        cfg.windows.edition_id = Some("Professional".into());

        let cancel = AtomicBool::new(false);
        let mut logs = Vec::new();
        let summary = build_bootstick(
            &cfg,
            &cat,
            &BuildTarget::DryRunFolder {
                output_dir: base.0.join("out"),
            },
            &cancel,
            |p| logs.push(p.log_line),
        )
        .unwrap();
        assert!(summary.is_dry_run);
        assert!(logs.iter().any(|l| l.contains("verified cleanly")));
        let ei = fs::read_to_string(summary.root.join(r"sources\ei.cfg")).unwrap();
        assert_eq!(
            ei,
            "[EditionID]\r\nProfessional\r\n[Channel]\r\nRetail\r\n[VL]\r\n0\r\n"
        );
    }
}
