use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Deserialize;

use crate::error::{BootstickError, Result};
use crate::system::{hidden_command, is_elevated, ps, run_with_timeout, TempGuard};
pub use crate::usb::wim::IsoEdition;
use crate::usb::wim::{
    collect_wim_languages, detect_iso_os_from_images, read_wim_images, DetectedIsoOs,
};

pub const FAT32_MAX_FILE_SIZE: u64 = 4_294_967_295;
fn iso_err(m: impl Into<String>) -> BootstickError {
    BootstickError::IsoInvalid(m.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallImageKind {
    Wim,
    Esd,
    Swm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallImageSet {
    pub kind: InstallImageKind,
    pub parts: Vec<(PathBuf, PathBuf)>,
    pub max_part_size_bytes: u64,
}

impl InstallImageSet {
    pub fn primary_path(&self) -> &Path {
        &self.parts[0].0
    }
    pub fn primary_rel(&self) -> &Path {
        &self.parts[0].1
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootloaderCertAuthority {
    WindowsPca2011,
    WindowsUefiCa2023,
    Other,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootloaderCertInfo {
    pub authority: BootloaderCertAuthority,
    pub issuer: String,
    pub host_db_has_ca2023: Option<bool>,
    pub host_dbx_revokes_pca2011: Option<bool>,
}

impl BootloaderCertInfo {
    pub fn user_notice(&self, this_pc: bool) -> Option<(bool, String)> {
        use BootloaderCertAuthority::*;
        const SIG11: &str = "ISO bootloader signature: Standard Microsoft 2011 certificate";
        const SIG23: &str =
            "ISO bootloader signature: Current Microsoft certificate (Windows UEFI CA 2023)";
        match self.authority {
            WindowsPca2011 => Some(match (this_pc, self.host_dbx_revokes_pca2011) {
                (true, Some(true)) => (true, "Secure Boot warning: This ISO uses the 2011 certificate (Windows Production PCA 2011), which is ALREADY REVOKED in this PC's Secure Boot dbx! Download a current ISO from Microsoft — this PC will refuse to boot it with Secure Boot enabled.".into()),
                (true, Some(false)) => (false, format!("{SIG11} — compatible with this PC. If another PC refuses to boot with Secure Boot on, download a newer ISO from Microsoft.")),
                _ => (false, format!("{SIG11}. If a PC refuses to boot with Secure Boot on, download a newer ISO from Microsoft.")),
            }),
            WindowsUefiCa2023 => Some(match (this_pc, self.host_db_has_ca2023) {
                (true, Some(false)) => (true, "Secure Boot warning: This ISO uses the new 'Windows UEFI CA 2023' certificate, which is NOT yet present in this PC's Secure Boot database! Update BIOS / Windows Secure Boot keys first or use a 2011-signed ISO if this PC refuses to boot.".into()),
                (true, Some(true)) => (false, format!("{SIG23} — compatible with this PC.")),
                _ => (false, format!("{SIG23}. Older PCs without a BIOS / Secure Boot DB update may require an update before booting with Secure Boot enabled.")),
            }),
            Other => Some((true, format!("Secure Boot notice: Bootloader is signed by an unrecognized issuer ('{}'). Secure Boot may block it.", self.issuer))),
            Unknown => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct IsoInspection {
    pub iso_path: PathBuf,
    pub iso_size_bytes: u64,
    pub editions: Vec<IsoEdition>,
    pub available_languages: Vec<String>,
    pub bootloader_cert: Option<BootloaderCertInfo>,
}

const MOUNT_ISO_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$p = $env:BOOTSTICK_ISO; $need = $env:BOOTSTICK_NEED_LETTER -eq '1'; $owned = $true
$img = Get-DiskImage -ImagePath $p
if ($img.Attached) {
    $v0 = $img | Get-Volume -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($need -and (-not $v0 -or -not $v0.DriveLetter)) {
        Dismount-DiskImage -ImagePath $p -ErrorAction SilentlyContinue | Out-Null
        Mount-DiskImage -ImagePath $p -StorageType ISO | Out-Null
    } else { $owned = $false }
} elseif ($need) { Mount-DiskImage -ImagePath $p -StorageType ISO | Out-Null }
else { try { Mount-DiskImage -ImagePath $p -StorageType ISO -NoDriveLetter | Out-Null } catch { Mount-DiskImage -ImagePath $p -StorageType ISO | Out-Null } }
$vp = $null
for ($i = 0; $i -lt 20 -and -not $vp; $i++) {
    Start-Sleep -Milliseconds 250
    $v = Get-DiskImage -ImagePath $p | Get-Volume -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($v) { if ($v.DriveLetter) { $vp = "$($v.DriveLetter):\" } elseif (-not $need -and $v.UniqueId) { $vp = $v.UniqueId } }
}
if (-not $vp) { if ($owned) { Dismount-DiskImage -ImagePath $p -ErrorAction SilentlyContinue | Out-Null }; throw 'Failed to obtain a volume path for the mounted ISO.' }
Write-Output "$vp|$owned""#;

fn active_mounts() -> &'static Mutex<HashMap<PathBuf, (usize, bool)>> {
    static MOUNTS: OnceLock<Mutex<HashMap<PathBuf, (usize, bool)>>> = OnceLock::new();
    MOUNTS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct MountedIso {
    iso_path: PathBuf,
    mount_root: PathBuf,
}

impl MountedIso {
    pub fn mount_with_options(iso_path: &Path, need_letter: bool) -> Result<Self> {
        let abs = std::path::absolute(iso_path).unwrap_or_else(|_| iso_path.to_path_buf());
        if !abs.is_file() {
            return Err(iso_err(format!(
                "ISO file does not exist: {}",
                abs.display()
            )));
        }
        let mut tbl = active_mounts().lock().unwrap_or_else(|e| e.into_inner());
        let out = ps::run(
            MOUNT_ISO_SCRIPT,
            &[
                ("BOOTSTICK_ISO", abs.as_os_str()),
                (
                    "BOOTSTICK_NEED_LETTER",
                    std::ffi::OsStr::new(if need_letter { "1" } else { "0" }),
                ),
            ],
        )
        .map_err(|e| iso_err(format!("Could not mount Windows ISO: {e}")))?;
        let (mount_root, owns) = parse_mount_output(&out)
            .ok_or_else(|| iso_err("Mounted ISO returned an invalid path."))?;
        let e = tbl.entry(abs.clone()).or_insert((0, false));
        e.0 += 1;
        e.1 |= owns;
        Ok(Self {
            iso_path: abs,
            mount_root,
        })
    }
    pub fn root(&self) -> &Path {
        &self.mount_root
    }
}

impl Drop for MountedIso {
    fn drop(&mut self) {
        let dismount = {
            let mut tbl = active_mounts().lock().unwrap_or_else(|e| e.into_inner());
            if let Some((c, owns)) = tbl.get_mut(&self.iso_path) {
                *c = c.saturating_sub(1);
                if *c == 0 {
                    let o = *owns;
                    tbl.remove(&self.iso_path);
                    o
                } else {
                    false
                }
            } else {
                false
            }
        };
        if dismount {
            let _ = ps::run("Dismount-DiskImage -ImagePath $env:BOOTSTICK_ISO -ErrorAction SilentlyContinue | Out-Null", &[("BOOTSTICK_ISO", self.iso_path.as_os_str())]);
        }
    }
}

fn parse_mount_output(stdout: &str) -> Option<(PathBuf, bool)> {
    let (p, o) = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.contains('|'))?
        .rsplit_once('|')?;
    (p.len() >= 2).then(|| (PathBuf::from(p), !o.trim().eq_ignore_ascii_case("false")))
}

pub(crate) fn collect_swm_parts(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut list = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let p = entry?.path();
        if let Some(name) = p.is_file().then(|| p.file_name()?.to_str()).flatten() {
            if let Some(n) = parse_swm_part_number(name) {
                list.push((n, name.to_string(), p));
            }
        }
    }
    list.sort_by_key(|(n, _, _)| *n);
    Ok(list.into_iter().map(|(_, n, p)| (n, p)).collect())
}

pub fn find_install_images(iso_root: &Path) -> Result<InstallImageSet> {
    let src = iso_root.join("sources");
    for (f, kind) in [
        ("install.wim", InstallImageKind::Wim),
        ("install.esd", InstallImageKind::Esd),
    ] {
        let p = src.join(f);
        if p.is_file() {
            let sz = std::fs::metadata(&p)?.len();
            return Ok(InstallImageSet {
                kind,
                parts: vec![(p, PathBuf::from("sources").join(f))],
                max_part_size_bytes: sz,
            });
        }
    }
    if src.join("install.swm").is_file() {
        let (mut parts, mut max_p) = (Vec::new(), 0u64);
        for (name, p) in collect_swm_parts(&src)? {
            max_p = max_p.max(std::fs::metadata(&p)?.len());
            parts.push((p, PathBuf::from("sources").join(name)));
        }
        return Ok(InstallImageSet {
            kind: InstallImageKind::Swm,
            parts,
            max_part_size_bytes: max_p,
        });
    }
    Err(iso_err("Neither 'sources\\install.wim', 'sources\\install.esd', nor 'sources\\install.swm' was found in the ISO."))
}

fn parse_swm_part_number(name: &str) -> Option<u32> {
    let l = name.to_ascii_lowercase();
    let stem = l.strip_prefix("install")?.strip_suffix(".swm")?;
    if stem.is_empty() {
        Some(1)
    } else if stem.chars().all(|c| c.is_ascii_digit()) {
        stem.parse::<u32>().ok().filter(|&n| n >= 2)
    } else {
        None
    }
}

pub fn find_edition_by_id<'a>(
    editions: &'a [IsoEdition],
    edition_id: &str,
) -> Option<&'a IsoEdition> {
    let t = edition_id.trim();
    (!t.is_empty())
        .then(|| {
            editions
                .iter()
                .find(|e| e.edition_id.eq_ignore_ascii_case(t))
        })
        .flatten()
}

pub(crate) fn read_iso_wim_info(
    install_primary: &Path,
    boot_wim: &Path,
) -> (Vec<IsoEdition>, Vec<String>, Option<DetectedIsoOs>) {
    let (mut eds, mut langs, mut os) = (Vec::new(), Vec::new(), None);
    if let Ok(imgs) = read_wim_images(install_primary) {
        os = detect_iso_os_from_images(&imgs);
        langs = collect_wim_languages(&imgs);
        eds = imgs;
    }
    if langs.is_empty() {
        if let Ok(b) = read_wim_images(boot_wim) {
            langs = collect_wim_languages(&b);
        }
    }
    (eds, langs, os)
}

pub fn inspect_windows_iso(iso_path: &Path) -> Result<IsoInspection> {
    let _autoplay = crate::usb::silent::AutoplaySuppressor::activate();
    let iso_size_bytes = std::fs::metadata(iso_path)?.len();
    let mounted = MountedIso::mount_with_options(iso_path, false)?;
    let root = mounted.root().to_path_buf();

    let (boot_wim, uefi) = (
        root.join(r"sources\boot.wim"),
        root.join(r"efi\boot\bootx64.efi"),
    );
    if !boot_wim.is_file() {
        return Err(iso_err(
            "ISO is missing 'sources\\boot.wim'. Please select an official Windows 11 ISO.",
        ));
    }
    if !uefi.is_file() {
        return Err(iso_err(
            "ISO is missing 'efi\\boot\\bootx64.efi' (not a 64-bit UEFI Windows ISO).",
        ));
    }

    let bootloader_cert = inspect_bootloader_cert(&uefi);
    let images = find_install_images(&root)?;
    let (mut editions, available_languages, wim_os) =
        read_iso_wim_info(images.primary_path(), &boot_wim);
    let mut detected_os = wim_os.or_else(|| detect_os_from_filename(iso_path));

    if editions.is_empty() && is_elevated() {
        let mut lm = None;
        let dism_img = if is_volume_guid_path(&root) {
            drop(mounted);
            MountedIso::mount_with_options(iso_path, true)
                .ok()
                .map(|m| {
                    let p = m.root().join(images.primary_rel());
                    lm = Some(m);
                    p
                })
        } else {
            Some(images.primary_path().to_path_buf())
        };
        if let Some(Ok(d)) = dism_img.as_deref().map(read_editions_via_dism) {
            if d.iter()
                .any(|e| e.name.to_lowercase().contains("windows 11"))
            {
                detected_os = Some(DetectedIsoOs::Windows11);
            } else if d
                .iter()
                .any(|e| e.name.to_lowercase().contains("windows 10"))
            {
                detected_os = Some(DetectedIsoOs::Windows10);
            }
            editions = d;
        }
        drop(lm);
    }

    if detected_os == Some(DetectedIsoOs::Windows10) {
        return Err(iso_err("Windows 10 ISO detected. Bootstick Maker supports Windows 11 (64-bit UEFI) only, as Windows 10 mainstream support ended in October 2025. Please select an official Windows 11 ISO."));
    }
    Ok(IsoInspection {
        iso_path: iso_path.to_path_buf(),
        iso_size_bytes,
        editions,
        available_languages,
        bootloader_cert,
    })
}

const BOOTLOADER_CERT_SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
$s = Get-AuthenticodeSignature -LiteralPath $env:BOOTSTICK_EFI_PATH
$i = if ($s -and $s.SignerCertificate) { "$($s.SignerCertificate.Issuer)" } else { '' }
$sub = if ($s -and $s.SignerCertificate) { "$($s.SignerCertificate.Subject)" } else { '' }
$d23 = $null; $r11 = $null
if ($env:BOOTSTICK_CHECK_DB -eq '1') {
    try { $b = (Get-SecureBootUEFI -Name db -ErrorAction Stop).Bytes; if ($b) { $d23 = ([Text.Encoding]::ASCII.GetString($b) -match 'Windows UEFI CA 2023') } } catch {}
    try { $b = (Get-SecureBootUEFI -Name dbx -ErrorAction Stop).Bytes; if ($b) { $r11 = ([Text.Encoding]::ASCII.GetString($b) -match 'Windows Production PCA 2011') } } catch {}
}
[PSCustomObject]@{ issuer=$i; subject=$sub; host_db_has_ca2023=$d23; host_dbx_revokes_pca2011=$r11 } | ConvertTo-Json -Compress"#;

fn inspect_bootloader_cert(uefi: &Path) -> Option<BootloaderCertInfo> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        issuer: String,
        #[serde(default)]
        subject: String,
        host_db_has_ca2023: Option<bool>,
        host_dbx_revokes_pca2011: Option<bool>,
    }
    let mut _guard = None;
    let p = if is_volume_guid_path(uefi) {
        let tmp = std::env::temp_dir().join(format!(
            "bootstick_efi_{}_{}.efi",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        if std::fs::copy(uefi, &tmp).is_ok() {
            _guard = Some(TempGuard(tmp.clone()));
            tmp
        } else {
            uefi.to_path_buf()
        }
    } else {
        uefi.to_path_buf()
    };
    let r: Raw = ps::run_json(
        BOOTLOADER_CERT_SCRIPT,
        &[
            ("BOOTSTICK_EFI_PATH", p.as_os_str()),
            (
                "BOOTSTICK_CHECK_DB",
                std::ffi::OsStr::new(if is_elevated() { "1" } else { "0" }),
            ),
        ],
    )
    .ok()?;
    Some(classify_bootloader_cert(
        &r.issuer,
        &r.subject,
        r.host_db_has_ca2023,
        r.host_dbx_revokes_pca2011,
    ))
}

fn classify_bootloader_cert(
    issuer: &str,
    subject: &str,
    db23: Option<bool>,
    rev11: Option<bool>,
) -> BootloaderCertInfo {
    use BootloaderCertAuthority::*;
    let c = format!("{issuer} {subject}").to_ascii_lowercase();
    let authority = if c.contains("windows uefi ca 2023") {
        WindowsUefiCa2023
    } else if c.contains("windows production pca 2011") {
        WindowsPca2011
    } else if issuer.trim().is_empty() && subject.trim().is_empty() {
        Unknown
    } else {
        Other
    };
    BootloaderCertInfo {
        authority,
        issuer: issuer.trim().into(),
        host_db_has_ca2023: db23,
        host_dbx_revokes_pca2011: rev11,
    }
}

pub fn is_volume_guid_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with(r"\\?\Volume{")
}

fn detect_os_from_filename(path: &Path) -> Option<DetectedIsoOs> {
    let n = path.file_name()?.to_str()?.to_lowercase();
    if ["win11", "windows11", "windows_11", "windows 11"]
        .iter()
        .any(|k| n.contains(k))
    {
        Some(DetectedIsoOs::Windows11)
    } else if ["win10", "windows10", "windows_10", "windows 10"]
        .iter()
        .any(|k| n.contains(k))
    {
        Some(DetectedIsoOs::Windows10)
    } else {
        None
    }
}

fn read_editions_via_dism(wim: &Path) -> Result<Vec<IsoEdition>> {
    let mut cmd = hidden_command("dism.exe");
    cmd.args([
        "/English",
        "/Get-WimInfo",
        &format!("/WimFile:{}", wim.display()),
    ]);
    let out = run_with_timeout(cmd, Duration::from_secs(60), None);
    if !out.success() {
        return Ok(Vec::new());
    }
    let (mut eds, mut idx) = (Vec::new(), None);
    for line in out.stdout.lines().map(str::trim) {
        if let Some(r) = line.strip_prefix("Index :") {
            idx = r.trim().parse().ok();
        } else if let (Some(r), Some(index)) = (line.strip_prefix("Name :"), idx) {
            idx = None;
            let name = r.trim().to_string();
            let edition_id = fallback_edition_id_from_name(&name)
                .unwrap_or_default()
                .into();
            eds.push(IsoEdition {
                index,
                name,
                edition_id,
                ..Default::default()
            });
        }
    }
    Ok(eds)
}

fn fallback_edition_id_from_name(name: &str) -> Option<&'static str> {
    let (l, is_n) = (
        name.to_lowercase(),
        name.to_lowercase().split_whitespace().any(|w| w == "n"),
    );
    const MAP: &[(&str, &str, &str)] = &[
        (
            "workstation",
            "ProfessionalWorkstation",
            "ProfessionalWorkstationN",
        ),
        (
            "pro education",
            "ProfessionalEducation",
            "ProfessionalEducationN",
        ),
        ("pro", "Professional", "ProfessionalN"),
        (
            "home single language",
            "CoreSingleLanguage",
            "CoreSingleLanguage",
        ),
        ("home", "Core", "CoreN"),
        ("education", "Education", "EducationN"),
        ("enterprise ltsc", "EnterpriseS", "EnterpriseSN"),
        ("enterprise", "Enterprise", "EnterpriseN"),
    ];
    MAP.iter()
        .find(|(k, _, _)| l.contains(k))
        .map(|(_, s, n)| if is_n { *n } else { *s })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::TestDir;

    #[test]
    fn parses_mounts_swm_certs_and_editions() {
        assert_eq!(
            parse_mount_output("noise\r\nE:\\|True\r\n"),
            Some((PathBuf::from(r"E:\"), true))
        );
        assert_eq!(
            parse_mount_output(r"\\?\Volume{abc}\|False"),
            Some((PathBuf::from(r"\\?\Volume{abc}\"), false))
        );
        assert_eq!(
            (parse_mount_output(""), parse_mount_output("|True")),
            (None, None)
        );
        assert!(
            is_volume_guid_path(Path::new(r"\\?\Volume{abc}\sources\install.wim"))
                && !is_volume_guid_path(Path::new(r"E:\sources\install.wim"))
        );
        assert!(
            MOUNT_ISO_SCRIPT.contains("$img.Attached")
                && MOUNT_ISO_SCRIPT.contains("for ($i = 0; $i -lt 20")
        );

        let dir = TestDir::new("swm");
        let src = dir.0.join("sources");
        std::fs::create_dir_all(&src).unwrap();
        for (f, sz) in [
            ("install.swm", 100),
            ("install2.swm", 200),
            ("install10.swm", 50),
            ("install_other.swm", 10),
            ("install0.swm", 10),
            ("install1.swm", 10),
        ] {
            std::fs::write(src.join(f), vec![0u8; sz]).unwrap();
        }
        let set = find_install_images(&dir.0).unwrap();
        assert_eq!(
            (set.kind, set.max_part_size_bytes),
            (InstallImageKind::Swm, 200)
        );
        assert_eq!(
            set.parts
                .iter()
                .map(|(_, r)| r.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            vec![
                r"sources\install.swm",
                r"sources\install2.swm",
                r"sources\install10.swm"
            ]
        );

        const PCA: &str = "CN=Microsoft Windows Production PCA 2011, O=Microsoft";
        const CA23: &str = "CN=Windows UEFI CA 2023, O=Microsoft";
        for (iss, d23, r11, pc, warn, ok, no) in [
            (
                PCA,
                Some(true),
                Some(false),
                true,
                false,
                "compatible with this PC",
                "",
            ),
            (
                PCA,
                Some(true),
                Some(false),
                false,
                false,
                "2011",
                "compatible with this PC",
            ),
            (
                PCA,
                None,
                None,
                true,
                false,
                "2011",
                "compatible with this PC",
            ),
            (PCA, Some(true), Some(true), true, true, "REVOKED", ""),
            (PCA, Some(true), Some(true), false, false, "2011", "REVOKED"),
            (
                CA23,
                Some(false),
                Some(false),
                true,
                true,
                "NOT yet present",
                "",
            ),
            (
                CA23,
                Some(false),
                Some(false),
                false,
                false,
                "Older PCs without a BIOS",
                "",
            ),
            (
                CA23,
                None,
                None,
                true,
                false,
                "Older PCs without a BIOS",
                "",
            ),
            (
                CA23,
                Some(true),
                Some(false),
                true,
                false,
                "compatible with this PC",
                "",
            ),
        ] {
            let (w, m) = classify_bootloader_cert(iss, "CN=Microsoft Windows", d23, r11)
                .user_notice(pc)
                .unwrap();
            assert!(
                w == warn && m.contains(ok) && (no.is_empty() || !m.contains(no)),
                "{m}"
            );
        }
        let eds = vec![
            IsoEdition {
                index: 1,
                name: "Home".into(),
                edition_id: "Core".into(),
                ..Default::default()
            },
            IsoEdition {
                index: 6,
                name: "Pro".into(),
                edition_id: "Professional".into(),
                ..Default::default()
            },
        ];
        assert_eq!(
            (
                find_edition_by_id(&eds, "professional").map(|e| e.index),
                find_edition_by_id(&eds, "Enterprise")
            ),
            (Some(6), None)
        );
        for (n, id) in [
            ("Windows 11 Home", Some("Core")),
            (
                "Windows 11 Home Single Language",
                Some("CoreSingleLanguage"),
            ),
            ("Windows 11 Pro", Some("Professional")),
            ("Windows 11 Pro N", Some("ProfessionalN")),
            (
                "Windows 11 Pro für Workstations",
                Some("ProfessionalWorkstation"),
            ),
        ] {
            assert_eq!(fallback_edition_id_from_name(n), id, "{n}");
        }
    }
}
