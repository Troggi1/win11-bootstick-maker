use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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
    hidden_command, is_process_alive, run_with_timeout, to_wide_z, OwnedHandle, TempGuard,
};
use crate::unattend::{generate_autounattend_xml, STAGE_SPECIALIZE_CMD};
use crate::usb::discovery::UsbDriveInfo;
use crate::usb::eta::TransferProgress;
use crate::usb::iso::{
    collect_swm_parts, find_install_images, is_volume_guid_path, read_iso_wim_info,
    InstallImageKind, MountedIso, FAT32_MAX_FILE_SIZE,
};
use crate::usb::partition::prepare_usb_partitions;
use crate::usb::safety::{validate_usb_target, MIN_USB_SIZE_BYTES};
use crate::usb::silent::AutoplaySuppressor;
use crate::usb::verify::{sha256_bytes, verify_entries, VerifyEntry};
use crate::usb::wim::DetectedIsoOs;
use crate::usb::{check_cancelled, to_gib, MIB};

const DISM_PREFIX: &str = "bootstick_dism_";
const CANCEL_MSG: &str = "Operation cancelled by user.";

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

fn required_dism_staging_bytes(wim_size: u64) -> u64 {
    wim_size
        .saturating_add(wim_size / 10)
        .saturating_add(512 * MIB)
}

fn available_free_bytes(dir: &Path) -> Option<u64> {
    let (w, mut free) = (to_wide_z(dir), 0u64);
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), Some(&mut free), None, None)
            .ok()
            .map(|()| free)
    }
}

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
    if let Ok(h) = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    } {
        if h != INVALID_HANDLE_VALUE {
            let g = OwnedHandle(h);
            unsafe {
                let _ = FlushFileBuffers(g.0);
            }
        }
    }
}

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

#[derive(Debug, Clone)]
pub struct BuildProgress {
    pub fraction: f32,
    pub stage: String,
    pub log_line: String,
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

#[derive(Debug, Clone)]
pub enum BuildTarget {
    UsbStick {
        drive: UsbDriveInfo,
        iso_path: PathBuf,
    },
    DryRunFolder {
        output_dir: PathBuf,
    },
}

#[derive(Debug, Clone)]
pub struct BuildSummary {
    pub is_dry_run: bool,
    pub root: PathBuf,
    pub guide: GeneratedGuide,
    pub html_guide_path: PathBuf,
    pub desktop_guide_path: Option<PathBuf>,
    pub warnings: Vec<String>,
}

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

pub fn estimate_required_bytes(cfg: &SetupConfig, iso_size: u64) -> Result<u64> {
    Ok(iso_size
        .saturating_add(local_custom_installers_bytes(cfg, false)?)
        .saturating_add(estimated_driver_bytes(cfg))
        .saturating_add(512 * MIB))
}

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

pub fn resolve_config(cfg: &SetupConfig) -> SetupConfig {
    let mut eff = cfg.clone();
    eff.build_id = generate_build_id();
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

pub fn build_bootstick<F: FnMut(BuildProgress)>(
    cfg: &SetupConfig,
    catalogs: &CatalogBundle,
    target: &BuildTarget,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<BuildSummary> {
    let _autoplay =
        matches!(target, BuildTarget::UsbStick { .. }).then(AutoplaySuppressor::activate);
    check_cancel(cancel)?;
    let eff = resolve_config(cfg);

    on_progress(step(
        0.03,
        "Pre-flight checks (before erasing)",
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
            local_custom_installers_bytes(&eff, false)?;
        }
        BuildTarget::UsbStick { drive, iso_path } => {
            validate_usb_target(drive, MIN_USB_SIZE_BYTES)?;
            local_custom_installers_bytes(&eff, true)?;
            let iso_sz = fs::metadata(iso_path)
                .map_err(|e| iso_err(format!("Cannot read ISO file: {e}")))?
                .len();
            let (req, usable) = (
                estimate_required_bytes(&eff, iso_sz)?,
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

    let (root, mut verify) = prepare_media(&eff, target, cancel, &mut on_progress, &mut warnings)?;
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
    export_selected_drivers(&eff, &root, cancel, &mut on_progress, &mut warnings)?;
    check_cancel(cancel)?;

    on_progress(step(
        0.95,
        "Creating installation guide",
        "Generating personalized Windows reinstall guide...",
    ));
    let (bs_dir, guide) = (root.join("bootstick"), generate_guide(&eff, catalogs));
    let html_guide_path = bs_dir.join("Reinstall_Guide.html");
    fs::write(&html_guide_path, &guide.html)?;
    fs::write(bs_dir.join("Reinstall_Guide.txt"), &guide.plain_text)?;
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

fn prepare_media<F: FnMut(BuildProgress)>(
    eff: &SetupConfig,
    target: &BuildTarget,
    cancel: &AtomicBool,
    on_progress: &mut F,
    warnings: &mut Vec<String>,
) -> Result<(PathBuf, Vec<VerifyEntry>)> {
    match target {
        BuildTarget::DryRunFolder { output_dir } => {
            let boot = output_dir.join("BOOTSTICK_ROOT");
            if boot.is_dir() {
                fs::remove_dir_all(&boot)?;
            }
            fs::create_dir_all(&boot)?;
            on_progress(step(
                0.15,
                "Preparing dry-run folder",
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
                "Mounting Windows ISO silently",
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
            check_cancel(cancel)?;
            on_progress(step(
                0.14,
                "Partitioning USB drive",
                format!(
                    "Partitioning and formatting {} (Single FAT32 GPT)...",
                    drive.friendly_name
                ),
            ));
            let boot_root = prepare_usb_partitions(drive, cancel)?;

            check_cancel(cancel)?;
            on_progress(step(
                0.20,
                "Copying ISO files",
                "Copying Windows installation files to the USB drive in the background...",
            ));
            let needs_split = images.kind == InstallImageKind::Wim
                && images.max_part_size_bytes > FAT32_MAX_FILE_SIZE;
            let mut verify = copy_dir_with_progress(
                &iso_root,
                &boot_root,
                if needs_split { &rels } else { &[] },
                if !needs_split && eff.verify_after_copy {
                    &rels
                } else {
                    &[]
                },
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
    let local_stage =
        available_free_bytes(&tmp).is_some_and(|f| f >= required_dism_staging_bytes(wim_sz));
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
            "Splitting install.wim on local drive (fast)",
            format!(
                "Splitting install.wim ({:.2} GB) locally before copying to USB...",
                to_gib(wim_sz)
            ),
        ));
        d
    } else {
        on_progress(step(
            0.58,
            "Splitting install.wim (DISM — takes a few minutes)",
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
            let (f0, f1) = (
                0.60 + 0.17 * i as f32 / parts.len() as f32,
                0.60 + 0.17 * (i + 1) as f32 / parts.len() as f32,
            );
            let lbl = format!("Copying {fname} ({}/{}) to USB", i + 1, parts.len());
            on_progress(xfer(
                f0,
                &lbl,
                format!(
                    "Copying {fname} ({:.2} GB, part {}/{}) to USB...",
                    to_gib(psz),
                    i + 1,
                    parts.len()
                ),
                off,
                total_sz,
            ));
            let (mut done, mut last_pct, eff_tot) =
                (0u64, 0u64, total_sz.max(off.saturating_add(psz)));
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
                    (f0 + (f1 - f0) * (done as f32 / psz as f32)).min(f1),
                    &lbl,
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
        "Writing autounattend.xml",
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
            "Writing edition config",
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
        "Copying configuration & agent",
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
        let dst = bs.join("bootstick-agent.exe");
        let (sz, sha) = stream_copy_file(src, &dst, &mut buf, true, Some(cancel), |_| {})?;
        verify.push(VerifyEntry::hashed(
            "bootstick/bootstick-agent.exe",
            dst,
            sz,
            sha.unwrap(),
        ));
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
                "Copying custom installers",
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

fn export_selected_drivers<F: FnMut(BuildProgress)>(
    cfg: &SetupConfig,
    root: &Path,
    cancel: &AtomicBool,
    on_progress: &mut F,
    warnings: &mut Vec<String>,
) -> Result<()> {
    let plan = cfg.driver_export_plan();
    if plan.is_empty() {
        return Ok(());
    }
    let bs_drv = root.join(r"bootstick\drivers");
    type ExportFn<'a> = &'a mut dyn FnMut(&mut dyn FnMut(String)) -> Result<DriverExportResult>;
    let mut run = |f: f32, stage: &str, msg: &str, skip: &str, func: ExportFn<'_>| -> Result<()> {
        check_cancel(cancel)?;
        on_progress(step(f, stage, msg));
        let mut cb = |m: String| on_progress(step(f + 0.01, stage, m));
        match func(&mut cb) {
            Ok(res) => {
                for n in res.notes {
                    on_progress(step(f + 0.02, stage, n));
                }
                for w in res.warnings {
                    on_progress(step(f + 0.02, stage, format!("Warning: {w}")));
                    warnings.push(w);
                }
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(e);
                }
                let m = format!("{skip} ({e}).");
                on_progress(step(f + 0.02, stage, format!("Warning: {m}")));
                warnings.push(m);
            }
        }
        Ok(())
    };
    if !plan.winpe_boot.is_empty() {
        run(
            0.88,
            "Backing up boot drivers ($WinPEDriver$)",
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
            0.91,
            "Exporting all third-party drivers",
            "Backing up all third-party drivers into \\bootstick\\drivers\\...",
            "Driver export skipped",
            &mut |log| export_drivers(DriverExportMode::AllThirdParty, &bs_drv, Some(cancel), log),
        )?;
    } else if !plan.post_specialize.is_empty() {
        run(
            0.91,
            "Backing up device drivers (specialize)",
            "Backing up Graphics, Motherboard & Audio drivers into \\bootstick\\drivers\\...",
            "Device driver export skipped",
            &mut |log| {
                export_drivers_for_categories(&plan.post_specialize, &bs_drv, Some(cancel), log)
            },
        )?;
    }
    Ok(())
}

fn verify_media<F: FnMut(BuildProgress)>(
    cfg: &SetupConfig,
    root: &Path,
    entries: &[VerifyEntry],
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<()> {
    on_progress(step(
        0.96,
        "Verifying",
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
                "Verifying (unbuffered SHA-256)",
                log,
                vp.bytes_done,
                vp.bytes_total,
            ));
        })?;
        on_progress(step(
            0.99,
            "Verifying (unbuffered SHA-256)",
            format!("All {n} key files verified cleanly (no corruption detected)."),
        ));
    }
    Ok(())
}

fn check_agent_presence(found: bool, is_dry_run: bool) -> Result<Option<String>> {
    if found {
        return Ok(None);
    }
    let msg = "bootstick-agent.exe was not found next to the application. Make sure both binaries are in the same folder.";
    if is_dry_run {
        Ok(Some(msg.into()))
    } else {
        Err(val_err(format!("{msg} The USB drive was NOT formatted.")))
    }
}

pub fn locate_agent_binary() -> Option<PathBuf> {
    let mut cands = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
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
            if copied.saturating_sub(tick) >= 4 * MIB {
                tick = copied;
                on_progress(xfer(
                    (f0 + (f1 - f0) * (copied as f32 / total as f32)).min(f1),
                    "Copying ISO files",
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
            "Copying ISO files",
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

    #[test]
    fn cleanup_staging_space_resolve_and_verified_dry_run_work() {
        let base = TestDir::new("builder_all");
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
        assert!(
            !base.0.join("bootstick_dism_99999999_old").exists()
                && base.0.join(&live).is_dir()
                && base.0.join("unrelated_dir").is_dir()
                && base.0.join("bootstick_dism_file.txt").is_file()
        );

        let wim = 6 * 1024 * MIB;
        assert_eq!(required_dism_staging_bytes(wim), wim + wim / 10 + 512 * MIB);
        let stage = base.0.join("stage");
        fs::create_dir_all(&stage).unwrap();
        {
            let _g = TempGuard(stage.clone());
            for f in ["install10.swm", "install2.swm", "install.swm", "other.txt"] {
                fs::write(stage.join(f), b"part").unwrap();
            }
            assert_eq!(
                collect_swm_parts(&stage)
                    .unwrap()
                    .into_iter()
                    .map(|(n, _)| n)
                    .collect::<Vec<_>>(),
                vec!["install.swm", "install2.swm", "install10.swm"]
            );
        }
        assert!(!stage.exists());

        let cat = CatalogBundle::load().unwrap();
        let mut cfg = SetupConfig::default_recommended(&cat);
        cfg.driver_export = DriverExportMode::None;
        assert_eq!(
            (
                estimated_driver_bytes(&cfg),
                estimate_required_bytes(&cfg, 0).unwrap()
            ),
            (0, 512 * MIB)
        );
        cfg.driver_export = DriverExportMode::AllThirdParty;
        assert_eq!(
            fallback_estimated_driver_bytes(&cfg.driver_export_plan()),
            3072 * MIB
        );

        let drv = |id: &str, category, sw: Option<&str>| RecommendedDriver {
            id: id.into(),
            component_label: id.into(),
            driver_name: id.into(),
            reason: String::new(),
            category,
            winget_id: None,
            catalog_software_id: sw.map(String::from),
            default_selected: true,
        };
        let mut hw = test_profile("PC");
        hw.recommended_drivers = vec![
            drv("gpu", DriverCategory::GpuDisplay, None),
            drv("net", DriverCategory::Network, None),
            drv("nv", DriverCategory::CompanionTool, Some("nvidia-app")),
        ];
        cfg.hardware_profile = Some(hw);
        cfg.selected_driver_ids = ["gpu".into(), "net".into(), "nv".into()]
            .into_iter()
            .collect();
        assert_eq!(
            fallback_estimated_driver_bytes(&cfg.driver_export_plan()),
            2048 * MIB + 256 * MIB
        );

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

        cfg.target_scope = TargetScope::AnotherPc;
        let other = resolve_config(&cfg);
        assert!(
            other.hardware_profile.is_none()
                && other.disk_install_plan.is_empty()
                && other.selected_driver_ids.is_empty()
        );
        assert!(
            check_agent_presence(true, false).unwrap().is_none()
                && check_agent_presence(false, true).unwrap().is_some()
                && check_agent_presence(false, false).is_err()
        );

        let sources = base.0.join("src");
        fs::create_dir_all(&sources).unwrap();
        let payload = b"bootstick-swm-verification-payload-1234567890";
        fs::write(sources.join("boot.wim"), payload).unwrap();
        fs::write(sources.join("install.swm"), vec![0u8; 100]).unwrap();
        let (mut files, mut bytes) = (Vec::new(), 0u64);
        collect_files(
            &sources,
            &sources,
            &[PathBuf::from("INSTALL.SWM")],
            &mut files,
            &mut bytes,
        )
        .unwrap();
        assert_eq!((files.len(), bytes), (1, payload.len() as u64));

        let (mut buf, cancel) = (vec![0u8; 4096], AtomicBool::new(false));
        let (n, sha) = stream_copy_file(
            &sources.join("boot.wim"),
            &base.0.join("dst.bin"),
            &mut buf,
            true,
            Some(&cancel),
            |_| {},
        )
        .unwrap();
        assert_eq!(
            (n, sha.as_deref()),
            (payload.len() as u64, Some(sha256_bytes(payload).as_str()))
        );
        assert!(stream_copy_file(
            &sources.join("boot.wim"),
            &base.0.join("c.bin"),
            &mut buf,
            true,
            Some(&AtomicBool::new(true)),
            |_| {}
        )
        .is_err());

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
        assert!(
            hashed.len() == 1
                && cp_events >= 1
                && !copy_dst.join("install.swm").exists()
                && verify_entries(&hashed, &cancel, |_| {}).unwrap() == 1
        );

        let mut cfg2 = SetupConfig::default_recommended(&cat);
        cfg2.driver_export = DriverExportMode::None;
        cfg2.verify_after_copy = true;
        cfg2.windows.edition_id = Some("Professional".into());
        let mut logs = Vec::new();
        let summary = build_bootstick(
            &cfg2,
            &cat,
            &BuildTarget::DryRunFolder {
                output_dir: base.0.join("out"),
            },
            &cancel,
            |p| logs.push(p.log_line),
        )
        .unwrap();
        assert!(summary.is_dry_run && logs.iter().any(|l| l.contains("verified cleanly")));
        let ei = fs::read_to_string(summary.root.join(r"sources\ei.cfg")).unwrap();
        assert_eq!(
            ei,
            "[EditionID]\r\nProfessional\r\n[Channel]\r\nRetail\r\n[VL]\r\n0\r\n"
        );
    }
}
