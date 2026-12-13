use std::collections::HashSet;
use std::path::Path;

use crate::error::Result;
use crate::model::tweaks::{BiosHotkeyEntry, BloatwareCatalogItem, TweakCatalogItem};
use crate::model::software::SoftwareCatalogItem;
use crate::system::hidden_command;

const EMBEDDED_SOFTWARE_JSON: &str = include_str!("../../../../assets/catalogs/software.json");
const EMBEDDED_BLOATWARE_JSON: &str = include_str!("../../../../assets/catalogs/bloatware.json");
const EMBEDDED_TWEAKS_JSON: &str = include_str!("../../../../assets/catalogs/tweaks.json");
const EMBEDDED_BIOS_HOTKEYS_JSON: &str =
    include_str!("../../../../assets/catalogs/bios_hotkeys.json");

/// Critical Windows system AppX packages that must NEVER be removed.
pub const PROTECTED_APPX_PREFIXES: &[&str] = &[
    "Microsoft.DesktopAppInstaller",
    "Microsoft.WindowsStore",
    "Microsoft.SecHealthUI",
    "Microsoft.VCLibs",
    "Microsoft.UI.Xaml",
    "Microsoft.NET.Native",
    "Microsoft.Services.Store",
    "Microsoft.StorePurchaseApp",
    "Microsoft.WebView2",
    "Microsoft.WindowsTerminal",
    "Microsoft.WindowsNotepad",
    "Microsoft.WindowsCalculator",
    "Microsoft.ScreenSketch",
    "Microsoft.Paint",
    "Microsoft.Windows.Photos",
    "Microsoft.HEIFImageExtension",
    "Microsoft.VP9VideoExtensions",
    "Microsoft.WebMediaExtensions",
    "Microsoft.WebpImageExtension",
];

#[derive(Debug, Clone)]
pub struct CatalogBundle {
    pub software: Vec<SoftwareCatalogItem>,
    pub bloatware: Vec<BloatwareCatalogItem>,
    pub tweaks: Vec<TweakCatalogItem>,
    pub bios_hotkeys: Vec<BiosHotkeyEntry>,
    /// Problems with override files that were replaced by the embedded catalog (shown in the UI).
    pub warnings: Vec<String>,
}

/// Parses an override catalog if present and valid, otherwise the embedded one.
fn parse_catalog<T: serde::de::DeserializeOwned>(
    file_name: &str,
    override_raw: Option<String>,
    embedded: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<T>> {
    if let Some(raw) = override_raw {
        match serde_json::from_str(raw.trim_start_matches('\u{feff}')) {
            Ok(items) => return Ok(items),
            Err(e) => warnings.push(format!(
                "assets/catalogs/{file_name} is invalid ({e}) - the built-in catalog is used instead."
            )),
        }
    }
    Ok(serde_json::from_str(embedded.trim_start_matches('\u{feff}'))?)
}

impl CatalogBundle {
    /// Loads embedded catalogs and optionally overrides them if `assets/catalogs/*.json` exists
    /// next to the running binary or current working directory.
    ///
    /// A broken override file never prevents the app from starting: it falls back to the embedded
    /// catalog and the problem is reported in [`CatalogBundle::warnings`].
    pub fn load() -> Result<Self> {
        let mut warnings = Vec::new();
        let software: Vec<SoftwareCatalogItem> = parse_catalog(
            "software.json",
            Self::read_override("software.json"),
            EMBEDDED_SOFTWARE_JSON,
            &mut warnings,
        )?;
        let mut bloatware: Vec<BloatwareCatalogItem> = parse_catalog(
            "bloatware.json",
            Self::read_override("bloatware.json"),
            EMBEDDED_BLOATWARE_JSON,
            &mut warnings,
        )?;
        let tweaks: Vec<TweakCatalogItem> = parse_catalog(
            "tweaks.json",
            Self::read_override("tweaks.json"),
            EMBEDDED_TWEAKS_JSON,
            &mut warnings,
        )?;
        let bios_hotkeys: Vec<BiosHotkeyEntry> = parse_catalog(
            "bios_hotkeys.json",
            Self::read_override("bios_hotkeys.json"),
            EMBEDDED_BIOS_HOTKEYS_JSON,
            &mut warnings,
        )?;

        // Enforce safety guard even if an external catalog override tried to include a protected,
        // overly broad, or ';'-delimited pattern (the agent joins patterns with ';' for PowerShell).
        bloatware.retain(|item| is_safe_bloatware_pattern(&item.package_pattern));

        Ok(Self {
            software,
            bloatware,
            tweaks,
            bios_hotkeys,
            warnings,
        })
    }

    fn read_override(filename: &str) -> Option<String> {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("assets").join("catalogs").join(filename));
            }
        }
        candidates.push(Path::new("assets").join("catalogs").join(filename));

        for path in candidates {
            if path.is_file() {
                if let Ok(content) = std::fs::read_to_string(&path) {
                    return Some(content);
                }
            }
        }
        None
    }

    pub fn software_categories(&self) -> Vec<String> {
        let mut cats = Vec::new();
        for item in &self.software {
            if !cats.contains(&item.category) {
                cats.push(item.category.clone());
            }
        }
        cats
    }

    pub fn tweak_categories(&self) -> Vec<String> {
        let mut cats = Vec::new();
        for item in &self.tweaks {
            if !cats.contains(&item.category) {
                cats.push(item.category.clone());
            }
        }
        cats
    }

    pub fn find_bios_hotkey(&self, motherboard_vendor: &str, bios_vendor: &str) -> Option<&BiosHotkeyEntry> {
        let combined = format!(
            "{} {}",
            motherboard_vendor.to_lowercase(),
            bios_vendor.to_lowercase()
        );
        self.bios_hotkeys.iter().find(|entry| {
            entry
                .vendor_keywords
                .iter()
                .any(|kw| combined.contains(&kw.to_lowercase()))
        })
    }
}

/// Returns true if the package name matches a critical Windows system component.
pub fn is_protected_appx(package_name: &str) -> bool {
    let lower = package_name.to_lowercase();
    PROTECTED_APPX_PREFIXES
        .iter()
        .any(|prefix| lower.contains(&prefix.to_lowercase()))
}

/// Validates a bloatware pattern before catalog acceptance or removal.
/// Rejects `;` (used as batch delimiter in the agent), control characters, overly broad
/// patterns (`< 3` non-wildcard chars), and protected Windows components.
pub fn is_safe_bloatware_pattern(pattern: &str) -> bool {
    if pattern.contains(';') || pattern.chars().any(|c| c.is_control()) {
        return false;
    }
    let trimmed = pattern.trim();
    if trimmed == "__SPECIAL_ONEDRIVE__" {
        return true;
    }
    let core = trimmed.trim_matches(['*', '?']);
    core.chars().count() >= 3 && !is_protected_appx(trimmed)
}

/// Suggests silent installer switches based on file extension and lightweight binary inspection.
pub fn suggest_silent_args(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();

    if ext == "msi" {
        return "/qn /norestart".to_string();
    }

    if ext == "exe" {
        // Read first 512 KB to detect common installer frameworks (Inno Setup, NSIS, WiX Burn)
        if let Ok(mut file) = std::fs::File::open(path) {
            use std::io::Read;
            let mut buf = vec![0u8; 512 * 1024];
            if let Ok(n) = file.read(&mut buf) {
                let slice = &buf[..n];
                let ascii = String::from_utf8_lossy(slice);
                if ascii.contains("Inno Setup") {
                    return "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART".to_string();
                }
                if ascii.contains("Nullsoft") || ascii.contains("NSIS") {
                    return "/S".to_string();
                }
                // ".wixburn" is the WiX Burn section name; a bare "Burn" matches far too much
                if ascii.contains("WixBundle") || ascii.contains(".wixburn") {
                    return "/quiet /norestart".to_string();
                }
            }
        }
    }

    String::new()
}

/// Scans the current Windows PC and returns ONLY the `id`s of apps from our built-in
/// `catalogs.software` catalog that are already installed (via WinGet IDs + Uninstall registry).
pub fn detect_installed_catalog_apps(catalogs: &CatalogBundle) -> Vec<String> {
    let winget_output = query_winget_list();
    let reg_names = query_installed_display_names();
    match_installed_catalog_apps(catalogs, &winget_output, &reg_names)
}

/// Pure matching helper (testable offline without touching the system).
pub fn match_installed_catalog_apps(
    catalogs: &CatalogBundle,
    winget_list_stdout: &str,
    installed_display_names: &[String],
) -> Vec<String> {
    let winget_tokens: HashSet<String> = winget_list_stdout
        .split_whitespace()
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    // WinGet sometimes truncates very long package IDs in narrow consoles with '…' (U+2026)
    let truncated_prefixes: Vec<String> = winget_tokens
        .iter()
        .filter_map(|t| {
            t.strip_suffix('…')
                .filter(|p| p.len() >= 14 && p.contains('.'))
                .map(str::to_string)
        })
        .collect();

    let norm_display_names: Vec<String> = installed_display_names
        .iter()
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect();

    let mut matched = Vec::new();
    for sw in &catalogs.software {
        let wid_lower = sw.winget_id.to_ascii_lowercase();
        let hit_winget = winget_tokens.contains(&wid_lower)
            || truncated_prefixes
                .iter()
                .any(|prefix| wid_lower.starts_with(prefix));

        let hit_reg = if !hit_winget {
            matches_display_names(sw, &norm_display_names)
        } else {
            false
        };

        if (hit_winget || hit_reg) && !matched.contains(&sw.id) {
            matched.push(sw.id.clone());
        }
    }
    matched
}

fn matches_display_names(sw: &SoftwareCatalogItem, display_names: &[String]) -> bool {
    let name_lower = sw.name.to_ascii_lowercase();
    let aliases_lower: Vec<String> = sw
        .aliases
        .iter()
        .map(|a| a.trim().to_ascii_lowercase())
        .filter(|a| !a.is_empty())
        .collect();

    for dn in display_names {
        if dn == &name_lower
            || dn.starts_with(&format!("{name_lower} "))
            || dn.starts_with(&format!("{name_lower}("))
            || dn.starts_with(&format!("{name_lower}-"))
        {
            return true;
        }
        for alias in &aliases_lower {
            if dn == alias
                || dn.starts_with(&format!("{alias} "))
                || dn.starts_with(&format!("{alias}("))
            {
                return true;
            }
        }
    }
    false
}

fn query_winget_list() -> String {
    let mut candidates = Vec::new();
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            std::path::PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("WindowsApps")
                .join("winget.exe"),
        );
    }
    candidates.push(std::path::PathBuf::from("winget.exe"));

    for exe in candidates {
        if let Ok(out) = hidden_command(&exe.to_string_lossy())
            .args(["list", "--accept-source-agreements", "--disable-interactivity"])
            .output()
        {
            if out.status.success() {
                return String::from_utf8_lossy(&out.stdout).into_owned();
            }
        }
    }
    String::new()
}

fn query_installed_display_names() -> Vec<String> {
    #[cfg(windows)]
    {
        let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$paths = @(
    'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
)
$names = Get-ItemProperty $paths | Where-Object { $_.DisplayName } | Select-Object -ExpandProperty DisplayName
$appx = Get-AppxPackage | Select-Object -ExpandProperty Name
@($names; $appx) | Where-Object { $_ } | Sort-Object -Unique
"#;
        if let Ok(out) = hidden_command("powershell.exe")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script])
            .output()
        {
            if out.status.success() {
                return String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalogs_parse_cleanly() {
        let bundle = CatalogBundle::load().expect("catalogs should load");
        assert!(bundle.software.len() >= 20);
        assert!(bundle.bloatware.len() >= 15);
        assert!(bundle.tweaks.len() >= 10);
        assert!(bundle.bios_hotkeys.len() >= 10);

        // Ensure core requested examples are present
        assert!(bundle.software.iter().any(|s| s.winget_id == "Discord.Discord"));
        assert!(bundle.software.iter().any(|s| s.winget_id == "Valve.Steam"));
        assert!(bundle.software.iter().any(|s| s.winget_id == "Bitwarden.Bitwarden"));

        // AI coding tools (WinGet IDs verified against the official winget source)
        for (id, winget_id) in [
            ("claude-desktop", "Anthropic.Claude"),
            ("claude-code", "Anthropic.ClaudeCode"),
            ("codex-cli", "OpenAI.Codex"),
            ("antigravity", "Google.AntigravityIDE"),
        ] {
            let item = bundle
                .software
                .iter()
                .find(|s| s.id == id)
                .unwrap_or_else(|| panic!("catalog entry '{id}' missing"));
            assert_eq!(item.winget_id, winget_id);
            assert_eq!(item.category, "Development");
        }

        // Requested additions (IDs verified with `winget show --exact --source winget`)
        for (id, winget_id) in [
            ("nanazip", "M2Team.NanaZip"),
            ("malwarebytes", "Malwarebytes.Malwarebytes"),
            ("qbittorrent", "qBittorrent.qBittorrent"),
        ] {
            let item = bundle
                .software
                .iter()
                .find(|s| s.id == id)
                .unwrap_or_else(|| panic!("catalog entry '{id}' missing"));
            assert_eq!(item.winget_id, winget_id);
        }
        // Battle.net's manifest has InstallLocationRequired: true -> winget needs --location
        let bnet = bundle.software.iter().find(|s| s.id == "battlenet").unwrap();
        assert_eq!(bnet.install_location.as_deref(), Some(r"%PROGRAMFILES(X86)%\Battle.net"));

        // Removed on request: Rufus, Element, TreeSize Free, Joplin
        for id in ["rufus", "element", "treesize", "joplin"] {
            assert!(bundle.software.iter().all(|s| s.id != id), "'{id}' should be gone");
        }
        // Catalog IDs stay unique
        let mut ids: Vec<_> = bundle.software.iter().map(|s| s.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), bundle.software.len());
    }

    #[test]
    fn broken_override_falls_back_to_embedded_catalog() {
        let mut warnings = Vec::new();
        let items: Vec<SoftwareCatalogItem> = parse_catalog(
            "software.json",
            Some("{ this is not json".into()),
            EMBEDDED_SOFTWARE_JSON,
            &mut warnings,
        )
        .expect("must fall back instead of failing");
        assert!(items.len() >= 20);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("software.json"));

        // A valid override is used as-is without a warning
        let mut warnings = Vec::new();
        let items: Vec<BiosHotkeyEntry> =
            parse_catalog("bios_hotkeys.json", Some("[]".into()), "[]", &mut warnings).unwrap();
        assert!(items.is_empty());
        assert!(warnings.is_empty());
    }

    #[test]
    fn protected_appx_cannot_be_removed() {
        assert!(is_protected_appx("Microsoft.DesktopAppInstaller"));
        assert!(is_protected_appx("Microsoft.WindowsStore_22401.1401.0.0_x64"));
        assert!(is_protected_appx("Microsoft.SecHealthUI"));
        assert!(!is_protected_appx("Microsoft.BingNews"));
        assert!(!is_protected_appx("Clipchamp.Clipchamp"));
    }

    #[test]
    fn bloatware_catalog_rejects_semicolon_injection_and_broad_patterns() {
        assert!(is_safe_bloatware_pattern("Microsoft.BingNews"));
        assert!(is_safe_bloatware_pattern("__SPECIAL_ONEDRIVE__"));
        assert!(!is_safe_bloatware_pattern("Microsoft.Foo;a"));
        assert!(!is_safe_bloatware_pattern(";Microsoft.BingNews"));
        assert!(!is_safe_bloatware_pattern("Microsoft.BingNews;"));
        assert!(!is_safe_bloatware_pattern("Microsoft.Foo\na"));
        assert!(!is_safe_bloatware_pattern(""));
        assert!(!is_safe_bloatware_pattern("ab"));
        assert!(!is_safe_bloatware_pattern("Microsoft.WindowsStore"));
    }

    #[test]
    fn bios_hotkey_lookup_works() {
        let bundle = CatalogBundle::load().unwrap();
        let msi = bundle.find_bios_hotkey("Micro-Star International Co., Ltd.", "AMI");
        assert!(msi.is_some());
        assert_eq!(msi.unwrap().boot_menu_key, "F11");
    }

    #[test]
    fn matches_only_installed_catalog_apps_without_false_positives() {
        let bundle = CatalogBundle::load().unwrap();
        let fake_winget = r#"
Name                   Id                             Version   Source
----------------------------------------------------------------------
Discord                Discord.Discord                1.0.9162  winget
Steam                  Valve.Steam                    2.10.91   winget
Random Unlisted App    SomeVendor.NotInCatalog        1.2.3     winget
PDF24 Creator          geeksoftwareGmbH.PDF24Cre…     11.20.0   winget
"#;
        let fake_reg = vec![
            "Mozilla Firefox (x64 de)".to_string(),
            "GitHub Desktop".to_string(),
            "7-Zip 24.09 (x64)".to_string(),
        ];

        let hits = match_installed_catalog_apps(&bundle, fake_winget, &fake_reg);
        assert!(hits.contains(&"discord".to_string()));
        assert!(hits.contains(&"steam".to_string()));
        assert!(hits.contains(&"pdf24".to_string()));
        assert!(hits.contains(&"firefox".to_string()));
        assert!(hits.contains(&"7zip".to_string()));
        // Must NOT false-positive "GitHub Desktop" as "git"
        assert!(!hits.contains(&"git".to_string()));
        // Must ONLY contain IDs from our catalog
        assert!(hits
            .iter()
            .all(|id| bundle.software.iter().any(|s| &s.id == id)));
    }
}
