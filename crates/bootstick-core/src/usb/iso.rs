use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{BootstickError, Result};
use crate::model::os::TargetOs;
use crate::system::{hidden_command, is_elevated};

/// FAT32 single-file limit (4 GiB - 1 byte).
pub const FAT32_MAX_FILE_SIZE: u64 = 4_294_967_295;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IsoEdition {
    pub index: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IsoInspection {
    pub iso_path: PathBuf,
    pub iso_size_bytes: u64,
    pub detected_os: Option<TargetOs>,
    pub install_image_rel: String,
    pub install_image_size_bytes: u64,
    pub needs_split_for_fat32: bool,
    pub has_uefi_bootloader: bool,
    pub editions: Vec<IsoEdition>,
}

/// RAII handle for a mounted Windows ISO image. Automatically dismounts on drop.
pub struct MountedIso {
    iso_path: PathBuf,
    mount_root: PathBuf,
}

impl MountedIso {
    /// Mounts the ISO silently WITHOUT assigning a drive letter (when possible) using its
    /// Win32 Volume GUID path (`\\?\Volume{...}\`), preventing Windows Explorer AutoPlay popups.
    /// Set `need_drive_letter = true` only when external tools like `dism.exe` require a drive letter.
    pub fn mount(iso_path: &Path) -> Result<Self> {
        Self::mount_with_options(iso_path, false)
    }

    pub fn mount_with_options(iso_path: &Path, need_drive_letter: bool) -> Result<Self> {
        let abs_iso = std::path::absolute(iso_path).unwrap_or_else(|_| iso_path.to_path_buf());
        if !abs_iso.is_file() {
            return Err(BootstickError::IsoInvalid(format!(
                "ISO file does not exist: {}",
                abs_iso.display()
            )));
        }

        let escaped = abs_iso.to_string_lossy().replace('\'', "''");
        let ps = if need_drive_letter {
            format!(
                "$img = Mount-DiskImage -ImagePath '{escaped}' -StorageType ISO -PassThru -ErrorAction Stop; \
                 Start-Sleep -Milliseconds 350; \
                 $vol = ($img | Get-Volume | Where-Object {{ $_.DriveLetter }} | Select-Object -First 1); \
                 if (-not $vol) {{ Dismount-DiskImage -ImagePath '{escaped}' -ErrorAction SilentlyContinue | Out-Null; throw 'Failed to obtain drive letter for mounted ISO.' }}; \
                 Write-Output \"$($vol.DriveLetter):\\\""
            )
        } else {
            // Try silent -NoDriveLetter mount first (zero Explorer popup!); fallback to normal mount if needed
            format!(
                "$volPath = ''; \
                 try {{ \
                   $img = Mount-DiskImage -ImagePath '{escaped}' -StorageType ISO -NoDriveLetter -PassThru -ErrorAction Stop; \
                   Start-Sleep -Milliseconds 350; \
                   $vol = ($img | Get-Volume | Select-Object -First 1); \
                   if ($vol -and $vol.UniqueId) {{ $volPath = $vol.UniqueId }} \
                 }} catch {{ }}; \
                 if (-not $volPath) {{ \
                   $img = Mount-DiskImage -ImagePath '{escaped}' -StorageType ISO -PassThru -ErrorAction Stop; \
                   Start-Sleep -Milliseconds 350; \
                   $vol = ($img | Get-Volume | Where-Object {{ $_.DriveLetter }} | Select-Object -First 1); \
                   if ($vol) {{ $volPath = \"$($vol.DriveLetter):\\\" }} \
                 }}; \
                 if (-not $volPath) {{ Dismount-DiskImage -ImagePath '{escaped}' -ErrorAction SilentlyContinue | Out-Null; throw 'Failed to obtain volume path for mounted ISO.' }}; \
                 Write-Output $volPath"
            )
        };

        let output = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
            .output()?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(BootstickError::IsoInvalid(format!(
                "Could not mount Windows ISO: {}",
                err.trim()
            )));
        }

        let mount_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if mount_str.len() < 2 {
            return Err(BootstickError::IsoInvalid(
                "Mounted ISO returned an invalid path.".into(),
            ));
        }

        Ok(Self {
            iso_path: abs_iso,
            mount_root: PathBuf::from(mount_str),
        })
    }

    pub fn root(&self) -> &Path {
        &self.mount_root
    }
}

impl Drop for MountedIso {
    fn drop(&mut self) {
        let escaped = self.iso_path.to_string_lossy().replace('\'', "''");
        let ps = format!(
            "Dismount-DiskImage -ImagePath '{escaped}' -ErrorAction SilentlyContinue | Out-Null"
        );
        let _ = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
            .output();
    }
}

/// Mounts the ISO temporarily, verifies Windows 10/11 Setup files, detects OS version & editions,
/// and cleanly dismounts afterwards.
pub fn inspect_windows_iso(iso_path: &Path) -> Result<IsoInspection> {
    let _autoplay_guard = crate::usb::silent::AutoplaySuppressor::activate();
    let iso_meta = std::fs::metadata(iso_path)?;
    // Silent -NoDriveLetter mount works even WITHOUT Administrator rights!
    let mounted = MountedIso::mount_with_options(iso_path, false)?;
    let root = mounted.root();

    let boot_wim = root.join("sources").join("boot.wim");
    if !boot_wim.is_file() {
        return Err(BootstickError::IsoInvalid(
            "ISO is missing 'sources\\boot.wim'. Please select an official Windows 10 or Windows 11 ISO.".into(),
        ));
    }

    let uefi_loader = root.join("efi").join("boot").join("bootx64.efi");
    let has_uefi_bootloader = uefi_loader.is_file();
    if !has_uefi_bootloader {
        return Err(BootstickError::IsoInvalid(
            "ISO is missing 'efi\\boot\\bootx64.efi' (not a 64-bit UEFI Windows ISO).".into(),
        ));
    }

    let (install_rel, install_path) = if root.join("sources").join("install.wim").is_file() {
        (
            "sources\\install.wim".to_string(),
            root.join("sources").join("install.wim"),
        )
    } else if root.join("sources").join("install.esd").is_file() {
        (
            "sources\\install.esd".to_string(),
            root.join("sources").join("install.esd"),
        )
    } else {
        return Err(BootstickError::IsoInvalid(
            "Neither 'sources\\install.wim' nor 'sources\\install.esd' was found in the ISO.".into(),
        ));
    };

    let install_size = std::fs::metadata(&install_path)?.len();
    let needs_split_for_fat32 = install_size > FAT32_MAX_FILE_SIZE;

    let mut editions = Vec::new();
    let mut detected_os = detect_os_from_filename(iso_path);

    // 1. Primary: Read WIM/ESD binary header directly in pure Rust (NO admin rights, NO DISM needed!)
    if let Ok(wim_images) = crate::usb::wim::read_wim_images(&install_path) {
        if let Some(os) = crate::usb::wim::detect_target_os_from_images(&wim_images) {
            detected_os = Some(os);
        }
        editions = wim_images
            .into_iter()
            .map(|img| IsoEdition {
                index: img.index,
                name: img.name,
            })
            .collect();
    }

    // 2. Fallback to DISM only if native WIM header was compressed and we have admin rights
    if editions.is_empty() && is_elevated() {
        if let Ok(dism_editions) = read_editions_via_dism(&install_path) {
            if dism_editions
                .iter()
                .any(|e| e.name.to_lowercase().contains("windows 11"))
            {
                detected_os = Some(TargetOs::Windows11);
            } else if dism_editions
                .iter()
                .any(|e| e.name.to_lowercase().contains("windows 10"))
            {
                detected_os = Some(TargetOs::Windows10);
            }
            editions = dism_editions;
        }
    }

    Ok(IsoInspection {
        iso_path: iso_path.to_path_buf(),
        iso_size_bytes: iso_meta.len(),
        detected_os,
        install_image_rel: install_rel,
        install_image_size_bytes: install_size,
        needs_split_for_fat32,
        has_uefi_bootloader,
        editions,
    })
}

fn detect_os_from_filename(path: &Path) -> Option<TargetOs> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    if name.contains("win11") || name.contains("windows11") || name.contains("windows_11") || name.contains("windows 11") {
        Some(TargetOs::Windows11)
    } else if name.contains("win10") || name.contains("windows10") || name.contains("windows_10") || name.contains("windows 10") {
        Some(TargetOs::Windows10)
    } else {
        None
    }
}

fn read_editions_via_dism(wim_path: &Path) -> Result<Vec<IsoEdition>> {
    let output = hidden_command("dism.exe")
        .args([
            "/English",
            "/Get-WimInfo",
            &format!("/WimFile:{}", wim_path.display()),
        ])
        .output()?;

    if !output.status.success() {
        return Ok(Vec::new());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut editions = Vec::new();
    let mut current_index: Option<u32> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Index :") {
            current_index = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = trimmed.strip_prefix("Name :") {
            if let Some(idx) = current_index.take() {
                editions.push(IsoEdition {
                    index: idx,
                    name: rest.trim().to_string(),
                });
            }
        }
    }

    Ok(editions)
}
