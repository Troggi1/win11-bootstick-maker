use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{BootstickError, Result};
use crate::model::os::TargetOs;
use crate::system::{hidden_command, is_elevated};

/// FAT32 single-file limit (4 GiB - 1 byte).
pub const FAT32_MAX_FILE_SIZE: u64 = 4_294_967_295;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallImageKind {
    Wim,
    Esd,
    Swm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallImageSet {
    pub kind: InstallImageKind,
    /// Relative path to the primary install image (e.g. `sources\install.wim`, `sources\install.esd`,
    /// or `sources\install.swm` — the first part of a pre-split WIM).
    pub primary_rel: String,
    /// Full path to the primary install image (used to read WIM XML metadata).
    pub primary_path: PathBuf,
    /// All install image files as `(full_path, relative_path)` pairs. For `Swm`, contains
    /// `install.swm`, `install2.swm`, `install3.swm`, ... in numeric order.
    pub parts: Vec<(PathBuf, PathBuf)>,
    pub total_size_bytes: u64,
    pub max_part_size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsoEdition {
    pub index: u32,
    pub name: String,
    #[serde(default)]
    pub edition_id: String,
    #[serde(default)]
    pub architecture: Option<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub version_major: Option<u32>,
    #[serde(default)]
    pub version_build: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IsoInspection {
    pub iso_path: PathBuf,
    pub iso_size_bytes: u64,
    pub detected_os: Option<TargetOs>,
    pub install_image_kind: InstallImageKind,
    pub install_image_rel: String,
    pub install_image_size_bytes: u64,
    pub needs_split_for_fat32: bool,
    pub has_uefi_bootloader: bool,
    pub editions: Vec<IsoEdition>,
    /// Union of all Windows display languages detected in the ISO (deduplicated, order preserved).
    #[serde(default)]
    pub available_languages: Vec<String>,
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

/// Locates `sources\install.wim`, `sources\install.esd`, or pre-split `sources\install*.swm`
/// files inside a mounted Windows ISO.
pub fn find_install_images(iso_root: &Path) -> Result<InstallImageSet> {
    let sources_dir = iso_root.join("sources");
    let wim_path = sources_dir.join("install.wim");
    if wim_path.is_file() {
        let size = std::fs::metadata(&wim_path)?.len();
        let rel = PathBuf::from("sources").join("install.wim");
        return Ok(InstallImageSet {
            kind: InstallImageKind::Wim,
            primary_rel: "sources\\install.wim".to_string(),
            primary_path: wim_path.clone(),
            parts: vec![(wim_path, rel)],
            total_size_bytes: size,
            max_part_size_bytes: size,
        });
    }

    let esd_path = sources_dir.join("install.esd");
    if esd_path.is_file() {
        let size = std::fs::metadata(&esd_path)?.len();
        let rel = PathBuf::from("sources").join("install.esd");
        return Ok(InstallImageSet {
            kind: InstallImageKind::Esd,
            primary_rel: "sources\\install.esd".to_string(),
            primary_path: esd_path.clone(),
            parts: vec![(esd_path, rel)],
            total_size_bytes: size,
            max_part_size_bytes: size,
        });
    }

    let swm_primary = sources_dir.join("install.swm");
    if swm_primary.is_file() {
        let mut numbered: Vec<(u32, String, PathBuf)> = Vec::new();
        for entry in std::fs::read_dir(&sources_dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Some(part_num) = parse_swm_part_number(name) {
                numbered.push((part_num, name.to_string(), path));
            }
        }
        numbered.sort_by_key(|(num, _, _)| *num);

        let mut parts = Vec::with_capacity(numbered.len());
        let mut total_size_bytes = 0u64;
        let mut max_part_size_bytes = 0u64;
        for (_, name, path) in numbered {
            let size = std::fs::metadata(&path)?.len();
            total_size_bytes = total_size_bytes.saturating_add(size);
            max_part_size_bytes = max_part_size_bytes.max(size);
            parts.push((path, PathBuf::from("sources").join(name)));
        }

        return Ok(InstallImageSet {
            kind: InstallImageKind::Swm,
            primary_rel: "sources\\install.swm".to_string(),
            primary_path: swm_primary,
            parts,
            total_size_bytes,
            max_part_size_bytes,
        });
    }

    Err(BootstickError::IsoInvalid(
        "Neither 'sources\\install.wim', 'sources\\install.esd', nor 'sources\\install.swm' was found in the ISO."
            .into(),
    ))
}

/// Parses `install.swm` -> `Some(1)`, `install2.swm` -> `Some(2)`, `install10.swm` -> `Some(10)`.
fn parse_swm_part_number(filename: &str) -> Option<u32> {
    let lower = filename.to_ascii_lowercase();
    let stem = lower.strip_prefix("install")?.strip_suffix(".swm")?;
    if stem.is_empty() {
        Some(1)
    } else if stem.chars().all(|c| c.is_ascii_digit()) {
        stem.parse::<u32>().ok().filter(|&n| n >= 2)
    } else {
        None
    }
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

    let install_images = find_install_images(&root)?;
    let install_rel = install_images.primary_rel.clone();
    let install_path = install_images.primary_path.clone();
    let install_size = install_images.total_size_bytes;
    let needs_split_for_fat32 = install_images.kind == InstallImageKind::Wim
        && install_images.max_part_size_bytes > FAT32_MAX_FILE_SIZE;

    let mut editions = Vec::new();
    let mut available_languages: Vec<String> = Vec::new();
    let mut detected_os = detect_os_from_filename(iso_path);

    // 1. Primary: Read WIM/ESD/SWM binary header directly in pure Rust (NO admin rights, NO DISM needed!)
    if let Ok(wim_images) = crate::usb::wim::read_wim_images(&install_path) {
        if let Some(os) = crate::usb::wim::detect_target_os_from_images(&wim_images) {
            detected_os = Some(os);
        }
        for img in &wim_images {
            for lang in &img.languages {
                if !available_languages
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(lang))
                {
                    available_languages.push(lang.clone());
                }
            }
        }
        editions = wim_images
            .into_iter()
            .map(|img| IsoEdition {
                index: img.index,
                name: img.name,
                edition_id: img.edition_id,
                architecture: img.architecture,
                languages: img.languages,
                version_major: img.version_major,
                version_build: img.version_build,
            })
            .collect();
    }

    // Fallback: if install image header had no languages (e.g. compressed XML), read from boot.wim
    if available_languages.is_empty() {
        if let Ok(boot_images) = crate::usb::wim::read_wim_images(&boot_wim) {
            for img in &boot_images {
                for lang in &img.languages {
                    if !available_languages
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(lang))
                    {
                        available_languages.push(lang.clone());
                    }
                }
            }
        }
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
        install_image_kind: install_images.kind,
        install_image_rel: install_rel,
        install_image_size_bytes: install_size,
        needs_split_for_fat32,
        has_uefi_bootloader,
        editions,
        available_languages,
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
                    edition_id: String::new(),
                    architecture: None,
                    languages: Vec::new(),
                    version_major: None,
                    version_build: None,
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

    #[test]
    fn finds_and_sorts_presplit_swm_parts() {
        let dir = std::env::temp_dir().join(format!("bootstick_swm_test_{}", std::process::id()));
        let sources = dir.join("sources");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&sources).unwrap();
        std::fs::write(sources.join("install.swm"), vec![0u8; 100]).unwrap();
        std::fs::write(sources.join("install2.swm"), vec![0u8; 200]).unwrap();
        std::fs::write(sources.join("install10.swm"), vec![0u8; 50]).unwrap();
        std::fs::write(sources.join("install_other.swm"), vec![0u8; 10]).unwrap();

        let set = find_install_images(&dir).expect("should find pre-split SWM set");
        assert_eq!(set.kind, InstallImageKind::Swm);
        assert_eq!(set.total_size_bytes, 350);
        assert_eq!(set.max_part_size_bytes, 200);
        let rels: Vec<String> = set
            .parts
            .iter()
            .map(|(_, rel)| rel.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            rels,
            vec![
                r"sources\install.swm",
                r"sources\install2.swm",
                r"sources\install10.swm"
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
