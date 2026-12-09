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

/// Mounts the ISO (path in `$env:BOOTSTICK_ISO`) and prints `<volume path>|<owned>`.
///
/// - Reuses an ISO the user already mounted instead of failing, and reports `owned = False` so
///   it is NOT dismounted afterwards.
/// - Polls for the volume instead of mounting a second time when `Get-Volume` is slow.
/// - `$env:BOOTSTICK_NEED_LETTER = '1'` demands a drive letter (dism.exe cannot read
///   `\\?\Volume{GUID}\` paths); otherwise a silent `-NoDriveLetter` mount is preferred.
const MOUNT_ISO_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$path = $env:BOOTSTICK_ISO
$needLetter = $env:BOOTSTICK_NEED_LETTER -eq '1'
$owned = $true
$img = Get-DiskImage -ImagePath $path
if ($img.Attached) {
    $owned = $false
} elseif ($needLetter) {
    Mount-DiskImage -ImagePath $path -StorageType ISO | Out-Null
} else {
    try { Mount-DiskImage -ImagePath $path -StorageType ISO -NoDriveLetter | Out-Null }
    catch { Mount-DiskImage -ImagePath $path -StorageType ISO | Out-Null }
}
# Poll for the final PATH, not just the volume: the volume object often exists before the mount
# manager has assigned its drive letter.
$volPath = $null
for ($i = 0; $i -lt 20 -and -not $volPath; $i++) {
    Start-Sleep -Milliseconds 250
    $vol = Get-DiskImage -ImagePath $path | Get-Volume -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($vol) {
        if ($vol.DriveLetter) { $volPath = "$($vol.DriveLetter):\" }
        elseif (-not $needLetter -and $vol.UniqueId) { $volPath = $vol.UniqueId }
    }
}
if (-not $volPath) {
    if ($owned) { Dismount-DiskImage -ImagePath $path -ErrorAction SilentlyContinue | Out-Null }
    if ($needLetter -and -not $owned) { throw 'The ISO is already mounted without a drive letter. Please eject it in File Explorer and try again.' }
    throw 'Failed to obtain a volume path for the mounted ISO.'
}
Write-Output "$volPath|$owned"
"#;

const DISMOUNT_ISO_SCRIPT: &str =
    "Dismount-DiskImage -ImagePath $env:BOOTSTICK_ISO -ErrorAction SilentlyContinue | Out-Null";

/// RAII handle for a mounted Windows ISO image. Dismounts on drop — but only if this handle
/// mounted it (an ISO the user had already opened in Explorer stays mounted).
pub struct MountedIso {
    iso_path: PathBuf,
    mount_root: PathBuf,
    owns_mount: bool,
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

        let output = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", MOUNT_ISO_SCRIPT])
            .env("BOOTSTICK_ISO", &abs_iso)
            .env("BOOTSTICK_NEED_LETTER", if need_drive_letter { "1" } else { "0" })
            .output()?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(BootstickError::IsoInvalid(format!(
                "Could not mount Windows ISO: {}",
                err.trim()
            )));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let (mount_root, owns_mount) = parse_mount_output(&stdout).ok_or_else(|| {
            BootstickError::IsoInvalid("Mounted ISO returned an invalid path.".into())
        })?;

        Ok(Self {
            iso_path: abs_iso,
            mount_root,
            owns_mount,
        })
    }

    pub fn root(&self) -> &Path {
        &self.mount_root
    }
}

impl Drop for MountedIso {
    fn drop(&mut self) {
        if !self.owns_mount {
            return;
        }
        let _ = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", DISMOUNT_ISO_SCRIPT])
            .env("BOOTSTICK_ISO", &self.iso_path)
            .output();
    }
}

/// Parses the last `<volume path>|<True|False>` line printed by [`MOUNT_ISO_SCRIPT`].
fn parse_mount_output(stdout: &str) -> Option<(PathBuf, bool)> {
    let line = stdout.lines().rev().map(str::trim).find(|l| l.contains('|'))?;
    let (path, owned) = line.rsplit_once('|')?;
    if path.len() < 2 {
        return None;
    }
    Some((PathBuf::from(path), !owned.trim().eq_ignore_ascii_case("false")))
}

/// Mounts the ISO temporarily, verifies Windows 10/11 Setup files, detects OS version & editions,
/// and cleanly dismounts afterwards.
pub fn inspect_windows_iso(iso_path: &Path) -> Result<IsoInspection> {
    let _autoplay_guard = crate::usb::silent::AutoplaySuppressor::activate();
    let iso_meta = std::fs::metadata(iso_path)?;
    // Silent -NoDriveLetter mount works even WITHOUT Administrator rights!
    let mounted = MountedIso::mount_with_options(iso_path, false)?;
    let root = mounted.root().to_path_buf();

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

    // 2. Fallback to DISM only if native WIM header was compressed and we have admin rights.
    //    dism.exe cannot read `\\?\Volume{GUID}\` paths, so remount with a drive letter first.
    if editions.is_empty() && is_elevated() {
        let mut letter_mount = None;
        let dism_image = if is_volume_guid_path(&root) {
            drop(mounted);
            match MountedIso::mount_with_options(iso_path, true) {
                Ok(m) => {
                    let p = m.root().join(&install_rel);
                    letter_mount = Some(m);
                    Some(p)
                }
                Err(_) => None,
            }
        } else {
            Some(install_path.clone())
        };

        if let Some(Ok(dism_editions)) = dism_image.as_deref().map(read_editions_via_dism) {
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
        drop(letter_mount);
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

/// True for `\\?\Volume{GUID}\...` paths, which dism.exe does not accept.
/// Plain verbatim drive paths like `\\?\E:\...` (e.g. from `canonicalize`) are NOT matched.
pub fn is_volume_guid_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with(r"\\?\Volume{")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mount_output_and_ownership() {
        assert_eq!(
            parse_mount_output("noise\r\nE:\\|True\r\n"),
            Some((PathBuf::from(r"E:\"), true))
        );
        // ISO the user had already mounted: must not be dismounted later
        assert_eq!(
            parse_mount_output(r"\\?\Volume{abc}\|False"),
            Some((PathBuf::from(r"\\?\Volume{abc}\"), false))
        );
        assert_eq!(parse_mount_output(""), None);
        assert_eq!(parse_mount_output("|True"), None);
    }

    #[test]
    fn detects_volume_guid_paths_for_dism() {
        assert!(is_volume_guid_path(Path::new(r"\\?\Volume{abc}\sources\install.wim")));
        assert!(!is_volume_guid_path(Path::new(r"E:\sources\install.wim")));
        assert!(!is_volume_guid_path(Path::new(r"\\?\E:\sources\install.wim")));
    }

    #[test]
    fn mount_script_reuses_existing_mounts_and_never_mounts_twice() {
        assert!(MOUNT_ISO_SCRIPT.contains("$img.Attached"));
        assert!(MOUNT_ISO_SCRIPT.contains("$env:BOOTSTICK_ISO"));
        // Polls for the volume instead of a second Mount-DiskImage fallback after a slow Get-Volume
        assert!(MOUNT_ISO_SCRIPT.contains("for ($i = 0; $i -lt 20 -and -not $volPath"));
    }
}
