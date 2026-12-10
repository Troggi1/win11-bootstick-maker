use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{BootstickError, Result};
use crate::model::os::TargetOs;
use crate::system::{hidden_command, is_elevated, ps};
use crate::usb::wim::DetectedIsoOs;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BootloaderCertAuthority {
    WindowsPca2011,
    WindowsUefiCa2023,
    Other,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootloaderCertInfo {
    pub authority: BootloaderCertAuthority,
    pub issuer: String,
    pub subject: String,
    /// `Some(true/false)` when running elevated and the creator PC's UEFI Secure Boot `db`
    /// variable could be read; `None` otherwise (non-admin, Legacy BIOS, or unreadable).
    pub host_db_has_ca2023: Option<bool>,
    /// `Some(true/false)` when running elevated and the creator PC's UEFI Secure Boot `dbx`
    /// variable could be read (true = `Windows Production PCA 2011` is actively revoked).
    #[serde(default)]
    pub host_dbx_revokes_pca2011: Option<bool>,
}

impl BootloaderCertInfo {
    /// Returns an optional `(is_warning, message)` notice for Step 1 covering BOTH directions
    /// of the 2026 Microsoft Secure Boot CA 2011 -> CA 2023 transition.
    ///
    /// Pass `for_this_pc = true` only when creating a stick for the creator PC; host Secure Boot
    /// `db`/`dbx` checks are only asserted for `ThisPc` when they could actually be read.
    pub fn user_notice(&self, for_this_pc: bool) -> Option<(bool, String)> {
        match self.authority {
            BootloaderCertAuthority::WindowsPca2011 => {
                if for_this_pc && self.host_dbx_revokes_pca2011 == Some(true) {
                    Some((
                        true,
                        "Secure Boot warning: This ISO uses the 2011 certificate (Windows Production PCA 2011), which is ALREADY REVOKED in this PC's Secure Boot dbx! Download a current ISO from Microsoft — this PC will refuse to boot it with Secure Boot enabled.".into(),
                    ))
                } else if for_this_pc && self.host_dbx_revokes_pca2011 == Some(false) {
                    Some((
                        false,
                        "ISO bootloader signature: Standard Microsoft 2011 certificate — compatible with this PC. If another PC refuses to boot with Secure Boot on, download a newer ISO from Microsoft.".into(),
                    ))
                } else {
                    Some((
                        false,
                        "ISO bootloader signature: Standard Microsoft 2011 certificate. If a PC refuses to boot with Secure Boot on, download a newer ISO from Microsoft.".into(),
                    ))
                }
            }
            BootloaderCertAuthority::WindowsUefiCa2023 => {
                if for_this_pc && self.host_db_has_ca2023 == Some(false) {
                    Some((
                        true,
                        "Secure Boot warning: This ISO uses the new 'Windows UEFI CA 2023' certificate, which is NOT yet present in this PC's Secure Boot database! Update BIOS / Windows Secure Boot keys first or use a 2011-signed ISO if this PC refuses to boot.".into(),
                    ))
                } else if for_this_pc && self.host_db_has_ca2023 == Some(true) {
                    Some((
                        false,
                        "ISO bootloader signature: Current Microsoft certificate (Windows UEFI CA 2023) — compatible with this PC.".into(),
                    ))
                } else {
                    Some((
                        false,
                        "ISO bootloader signature: Current Microsoft certificate (Windows UEFI CA 2023). Older PCs without a BIOS / Secure Boot DB update may require an update before booting with Secure Boot enabled.".into(),
                    ))
                }
            }
            BootloaderCertAuthority::Other => Some((
                true,
                format!(
                    "Secure Boot notice: Bootloader is signed by an unrecognized issuer ('{}'). Secure Boot may block it.",
                    self.issuer
                ),
            )),
            BootloaderCertAuthority::Unknown => None,
        }
    }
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
    /// Secure Boot certificate authority detected on `efi\boot\bootx64.efi`.
    #[serde(default)]
    pub bootloader_cert: Option<BootloaderCertInfo>,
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

        let need_str = if need_drive_letter { "1" } else { "0" };
        let stdout = ps::run(
            MOUNT_ISO_SCRIPT,
            &[
                ("BOOTSTICK_ISO", abs_iso.as_os_str()),
                ("BOOTSTICK_NEED_LETTER", std::ffi::OsStr::new(need_str)),
            ],
        )
        .map_err(|e| BootstickError::IsoInvalid(format!("Could not mount Windows ISO: {e}")))?;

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
        let _ = ps::run(
            DISMOUNT_ISO_SCRIPT,
            &[("BOOTSTICK_ISO", self.iso_path.as_os_str())],
        );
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

/// Finds an edition inside an inspected ISO by its canonical Windows `EditionID`
/// (case-insensitive, e.g. `"Professional"`, `"Core"`).
pub fn find_edition_by_id<'a>(editions: &'a [IsoEdition], edition_id: &str) -> Option<&'a IsoEdition> {
    let target = edition_id.trim();
    if target.is_empty() {
        return None;
    }
    editions
        .iter()
        .find(|e| e.edition_id.eq_ignore_ascii_case(target))
}

/// Mounts the ISO temporarily, verifies Windows 11 Setup files, rejects unsupported Windows 10
/// ISOs clearly, detects editions & languages, and cleanly dismounts afterwards.
pub fn inspect_windows_iso(iso_path: &Path) -> Result<IsoInspection> {
    let _autoplay_guard = crate::usb::silent::AutoplaySuppressor::activate();
    let iso_meta = std::fs::metadata(iso_path)?;
    // Silent -NoDriveLetter mount works even WITHOUT Administrator rights!
    let mounted = MountedIso::mount_with_options(iso_path, false)?;
    let root = mounted.root().to_path_buf();

    let boot_wim = root.join("sources").join("boot.wim");
    if !boot_wim.is_file() {
        return Err(BootstickError::IsoInvalid(
            "ISO is missing 'sources\\boot.wim'. Please select an official Windows 11 ISO.".into(),
        ));
    }

    let uefi_loader = root.join("efi").join("boot").join("bootx64.efi");
    let has_uefi_bootloader = uefi_loader.is_file();
    if !has_uefi_bootloader {
        return Err(BootstickError::IsoInvalid(
            "ISO is missing 'efi\\boot\\bootx64.efi' (not a 64-bit UEFI Windows ISO).".into(),
        ));
    }

    let bootloader_cert = inspect_bootloader_cert(&uefi_loader);

    let install_images = find_install_images(&root)?;
    let install_rel = install_images.primary_rel.clone();
    let install_path = install_images.primary_path.clone();
    let install_size = install_images.total_size_bytes;
    let needs_split_for_fat32 = install_images.kind == InstallImageKind::Wim
        && install_images.max_part_size_bytes > FAT32_MAX_FILE_SIZE;

    let mut editions = Vec::new();
    let mut available_languages: Vec<String> = Vec::new();
    let mut detected_iso_os = detect_os_from_filename(iso_path);

    // 1. Primary: Read WIM/ESD/SWM binary header directly in pure Rust (NO admin rights, NO DISM needed!)
    if let Ok(wim_images) = crate::usb::wim::read_wim_images(&install_path) {
        if let Some(os) = crate::usb::wim::detect_iso_os_from_images(&wim_images) {
            detected_iso_os = Some(os);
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
                detected_iso_os = Some(DetectedIsoOs::Windows11);
            } else if dism_editions
                .iter()
                .any(|e| e.name.to_lowercase().contains("windows 10"))
            {
                detected_iso_os = Some(DetectedIsoOs::Windows10);
            }
            editions = dism_editions;
        }
        drop(letter_mount);
    }

    if detected_iso_os == Some(DetectedIsoOs::Windows10) {
        return Err(BootstickError::IsoInvalid(
            "Windows 10 ISO detected. Bootstick Maker supports Windows 11 (64-bit UEFI) only, as Windows 10 mainstream support ended in October 2025. Please select an official Windows 11 ISO.".into(),
        ));
    }

    let detected_os = match detected_iso_os {
        Some(DetectedIsoOs::Windows11) => Some(TargetOs::Windows11),
        _ => None,
    };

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
        bootloader_cert,
    })
}

/// Checks the Authenticode signer of `efi\boot\bootx64.efi` (CA 2011 vs. CA 2023) and, when
/// elevated, checks whether the host PC's UEFI Secure Boot `db` trusts CA 2023 and whether `dbx`
/// already revokes `Windows Production PCA 2011`.
const BOOTLOADER_CERT_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$sig = Get-AuthenticodeSignature -LiteralPath $env:BOOTSTICK_EFI_PATH
$issuer = if ($sig -and $sig.SignerCertificate) { "$($sig.SignerCertificate.Issuer)" } else { '' }
$subject = if ($sig -and $sig.SignerCertificate) { "$($sig.SignerCertificate.Subject)" } else { '' }
$dbHas2023 = $null
$dbxRevokes2011 = $null
if ($env:BOOTSTICK_CHECK_DB -eq '1') {
    try {
        $db = Get-SecureBootUEFI -Name db -ErrorAction Stop
        if ($db -and $db.Bytes) {
            $ascii = [System.Text.Encoding]::ASCII.GetString($db.Bytes)
            $dbHas2023 = ($ascii -match 'Windows UEFI CA 2023')
        }
    } catch { $dbHas2023 = $null }
    try {
        $dbx = Get-SecureBootUEFI -Name dbx -ErrorAction Stop
        if ($dbx -and $dbx.Bytes) {
            $asciiDbx = [System.Text.Encoding]::ASCII.GetString($dbx.Bytes)
            $dbxRevokes2011 = ($asciiDbx -match 'Windows Production PCA 2011')
        }
    } catch { $dbxRevokes2011 = $null }
}
[PSCustomObject]@{
    issuer = $issuer
    subject = $subject
    host_db_has_ca2023 = $dbHas2023
    host_dbx_revokes_pca2011 = $dbxRevokes2011
} | ConvertTo-Json -Compress
"#;

fn inspect_bootloader_cert(uefi_loader: &Path) -> Option<BootloaderCertInfo> {
    #[derive(Deserialize)]
    struct RawCert {
        #[serde(default)]
        issuer: String,
        #[serde(default)]
        subject: String,
        host_db_has_ca2023: Option<bool>,
        host_dbx_revokes_pca2011: Option<bool>,
    }

    // PowerShell's Get-AuthenticodeSignature does not reliably accept `\\?\Volume{GUID}\` paths.
    // Copy the small (~1.5 MB) EFI loader to a temporary file when mounted without a drive letter.
    let mut temp_copy: Option<PathBuf> = None;
    let check_path = if is_volume_guid_path(uefi_loader) {
        let tmp = std::env::temp_dir().join(format!(
            "bootstick_efi_check_{}_{}.efi",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        if std::fs::copy(uefi_loader, &tmp).is_ok() {
            temp_copy = Some(tmp.clone());
            tmp
        } else {
            uefi_loader.to_path_buf()
        }
    } else {
        uefi_loader.to_path_buf()
    };

    let check_db = if is_elevated() { "1" } else { "0" };
    let res: Result<RawCert> = ps::run_json(
        BOOTLOADER_CERT_SCRIPT,
        &[
            ("BOOTSTICK_EFI_PATH", check_path.as_os_str()),
            ("BOOTSTICK_CHECK_DB", std::ffi::OsStr::new(check_db)),
        ],
    );

    if let Some(tmp) = temp_copy {
        let _ = std::fs::remove_file(tmp);
    }

    let raw = res.ok()?;
    Some(classify_bootloader_cert(
        &raw.issuer,
        &raw.subject,
        raw.host_db_has_ca2023,
        raw.host_dbx_revokes_pca2011,
    ))
}

fn classify_bootloader_cert(
    issuer: &str,
    subject: &str,
    host_db_has_ca2023: Option<bool>,
    host_dbx_revokes_pca2011: Option<bool>,
) -> BootloaderCertInfo {
    let combined = format!("{issuer} {subject}").to_ascii_lowercase();
    let authority = if combined.contains("windows uefi ca 2023") {
        BootloaderCertAuthority::WindowsUefiCa2023
    } else if combined.contains("windows production pca 2011") {
        BootloaderCertAuthority::WindowsPca2011
    } else if issuer.trim().is_empty() && subject.trim().is_empty() {
        BootloaderCertAuthority::Unknown
    } else {
        BootloaderCertAuthority::Other
    };

    BootloaderCertInfo {
        authority,
        issuer: issuer.trim().to_string(),
        subject: subject.trim().to_string(),
        host_db_has_ca2023,
        host_dbx_revokes_pca2011,
    }
}

/// True for `\\?\Volume{GUID}\...` paths, which dism.exe does not accept.
/// Plain verbatim drive paths like `\\?\E:\...` (e.g. from `canonicalize`) are NOT matched.
pub fn is_volume_guid_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with(r"\\?\Volume{")
}

fn detect_os_from_filename(path: &Path) -> Option<DetectedIsoOs> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    if name.contains("win11") || name.contains("windows11") || name.contains("windows_11") || name.contains("windows 11") {
        Some(DetectedIsoOs::Windows11)
    } else if name.contains("win10") || name.contains("windows10") || name.contains("windows_10") || name.contains("windows 10") {
        Some(DetectedIsoOs::Windows10)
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
                let name = rest.trim().to_string();
                let edition_id = fallback_edition_id_from_name(&name)
                    .unwrap_or_default()
                    .to_string();
                editions.push(IsoEdition {
                    index: idx,
                    name,
                    edition_id,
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

/// Fallback EditionID mapping used ONLY when native WIM XML reading failed (compressed XML)
/// and editions came from `dism /Get-WimInfo`, which reports only Index + Name.
fn fallback_edition_id_from_name(edition_name: &str) -> Option<&'static str> {
    let lower = edition_name.to_lowercase();
    let is_n = lower.split_whitespace().any(|w| w == "n");
    if lower.contains("for workstations") {
        Some(if is_n { "ProfessionalWorkstationN" } else { "ProfessionalWorkstation" })
    } else if lower.contains("pro education") {
        Some(if is_n { "ProfessionalEducationN" } else { "ProfessionalEducation" })
    } else if lower.contains("pro") {
        Some(if is_n { "ProfessionalN" } else { "Professional" })
    } else if lower.contains("home single language") {
        Some("CoreSingleLanguage")
    } else if lower.contains("home") {
        Some(if is_n { "CoreN" } else { "Core" })
    } else if lower.contains("education") {
        Some(if is_n { "EducationN" } else { "Education" })
    } else if lower.contains("enterprise ltsc") {
        Some(if is_n { "EnterpriseSN" } else { "EnterpriseS" })
    } else if lower.contains("enterprise") {
        Some(if is_n { "EnterpriseN" } else { "Enterprise" })
    } else {
        None
    }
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

    #[test]
    fn classifies_secure_boot_ca_2011_and_2023_and_warns_both_ways() {
        // CA 2011 on ThisPc when dbx does NOT revoke it -> neutral info saying compatible with this PC
        let c2011_ok = classify_bootloader_cert(
            "CN=Microsoft Windows Production PCA 2011, O=Microsoft Corporation",
            "CN=Microsoft Windows",
            Some(true),
            Some(false),
        );
        assert_eq!(c2011_ok.authority, BootloaderCertAuthority::WindowsPca2011);
        let (warn, msg) = c2011_ok.user_notice(true).unwrap();
        assert!(!warn);
        assert!(msg.contains("2011"));
        assert!(msg.contains("compatible with this PC"));

        // CA 2011 on AnotherPc or unreadable dbx (None) -> must NOT claim compatible with this PC
        let (warn, msg) = c2011_ok.user_notice(false).unwrap();
        assert!(!warn);
        assert!(!msg.contains("compatible with this PC"));

        let c2011_unknown = classify_bootloader_cert(
            "CN=Microsoft Windows Production PCA 2011, O=Microsoft Corporation",
            "CN=Microsoft Windows",
            None,
            None,
        );
        let (warn, msg) = c2011_unknown.user_notice(true).unwrap();
        assert!(!warn);
        assert!(!msg.contains("compatible with this PC"));

        // CA 2011 on ThisPc when dbx actively revokes it -> yellow warning (neutral for AnotherPc)
        let c2011_revoked = classify_bootloader_cert(
            "CN=Microsoft Windows Production PCA 2011, O=Microsoft Corporation",
            "CN=Microsoft Windows",
            Some(true),
            Some(true),
        );
        let (warn, msg) = c2011_revoked.user_notice(true).unwrap();
        assert!(warn);
        assert!(msg.contains("REVOKED"));
        let (warn_other, _) = c2011_revoked.user_notice(false).unwrap();
        assert!(!warn_other);

        // CA 2023 on ThisPc when host db does not yet trust CA 2023 -> yellow warning
        let c2023_missing = classify_bootloader_cert(
            "CN=Windows UEFI CA 2023, O=Microsoft Corporation",
            "CN=Microsoft Windows",
            Some(false),
            Some(false),
        );
        assert_eq!(
            c2023_missing.authority,
            BootloaderCertAuthority::WindowsUefiCa2023
        );
        let (warn, msg) = c2023_missing.user_notice(true).unwrap();
        assert!(warn);
        assert!(msg.contains("NOT yet present"));

        // CA 2023 on AnotherPc or unreadable db -> neutral note mentioning older PCs / BIOS update
        let (warn, msg) = c2023_missing.user_notice(false).unwrap();
        assert!(!warn);
        assert!(msg.contains("Older PCs without a BIOS"));

        let c2023_unknown = classify_bootloader_cert(
            "CN=Windows UEFI CA 2023, O=Microsoft Corporation",
            "CN=Microsoft Windows",
            None,
            None,
        );
        let (warn, msg) = c2023_unknown.user_notice(true).unwrap();
        assert!(!warn);
        assert!(msg.contains("Older PCs without a BIOS"));

        // CA 2023 on ThisPc when host db already trusts CA 2023 -> neutral info
        let c2023_ok = classify_bootloader_cert(
            "CN=Windows UEFI CA 2023, O=Microsoft Corporation",
            "CN=Microsoft Windows",
            Some(true),
            Some(false),
        );
        let (warn, msg) = c2023_ok.user_notice(true).unwrap();
        assert!(!warn);
        assert!(msg.contains("Windows UEFI CA 2023"));
        assert!(msg.contains("compatible with this PC"));
    }

    #[test]
    fn find_edition_by_id_matches_case_insensitively() {
        let editions = vec![
            IsoEdition {
                index: 1,
                name: "Windows 11 Home".into(),
                edition_id: "Core".into(),
                architecture: Some("x64".into()),
                languages: vec!["de-DE".into()],
                version_major: Some(10),
                version_build: Some(26100),
            },
            IsoEdition {
                index: 6,
                name: "Windows 11 Pro".into(),
                edition_id: "Professional".into(),
                architecture: Some("x64".into()),
                languages: vec!["de-DE".into()],
                version_major: Some(10),
                version_build: Some(26100),
            },
        ];
        assert_eq!(find_edition_by_id(&editions, "professional").map(|e| e.index), Some(6));
        assert_eq!(find_edition_by_id(&editions, "Core").map(|e| e.index), Some(1));
        assert_eq!(find_edition_by_id(&editions, "Enterprise"), None);
        assert_eq!(find_edition_by_id(&editions, ""), None);
    }

    #[test]
    fn dism_fallback_maps_edition_names_to_canonical_ids() {
        assert_eq!(fallback_edition_id_from_name("Windows 11 Home"), Some("Core"));
        assert_eq!(
            fallback_edition_id_from_name("Windows 11 Home Single Language"),
            Some("CoreSingleLanguage")
        );
        assert_eq!(
            fallback_edition_id_from_name("Windows 11 Pro"),
            Some("Professional")
        );
        assert_eq!(
            fallback_edition_id_from_name("Windows 11 Pro N"),
            Some("ProfessionalN")
        );
    }
}
